//! Authenticated append-only completed generation history.
//!
//! The external witness authenticates the current record, whose predecessor
//! digest links to the previous exact sealed record. Archive insertion and
//! current-record replacement share the existing redo SQLite transaction.

use super::{Connection, ContinuousSyncRecord, Db, Result, MAX_CONTINUOUS_SYNC_RECORD_BYTES};
use anyhow::Context;
use rusqlite::OptionalExtension;

impl Db {
    /// Walk one bounded record at a time; missing, altered or extraneous
    /// history is never accepted as a fresh empty journal.
    pub(super) fn verify_continuous_sync_archive(
        &self,
        conn: &Connection,
        pair_id: &str,
        head: Option<&str>,
    ) -> Result<()> {
        let count: u64 = conn.query_row(
            "SELECT count(*) FROM continuous_sync_archive WHERE pair_id = ?1",
            [pair_id],
            |row| row.get(0),
        )?;
        let mut next = head.map(str::to_owned);
        let mut visited = 0u64;
        while let Some(digest) = next {
            anyhow::ensure!(visited < count, "Continuous sync archive chain is invalid");
            crate::sync::three_way::validate_scope(&digest)?;
            let (payload, proof): (Option<String>, Option<String>) = conn
                .query_row(
                    "SELECT CASE WHEN length(CAST(payload AS BLOB)) <= ?3 THEN payload END,
                            CASE WHEN length(CAST(proof AS BLOB)) <= 4096 THEN proof END
                     FROM continuous_sync_archive WHERE pair_id = ?1 AND digest = ?2",
                    rusqlite::params![pair_id, digest, MAX_CONTINUOUS_SYNC_RECORD_BYTES as i64],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?
                .context("Continuous sync archived predecessor is missing")?;
            let (record, actual) = self.decode_continuous_sync_record(pair_id, payload, proof)?;
            anyhow::ensure!(
                actual == digest && record.completed,
                "Invalid continuous sync archived generation"
            );
            next = record.previous_generation_digest;
            visited += 1;
        }
        anyhow::ensure!(
            visited == count,
            "Unexpected continuous sync archive records"
        );
        Ok(())
    }

    /// Check the chain before any generation boundary or completion. During
    /// ordinary result updates its head is immutable. Old pre-v19 armed redo
    /// can still recover without manufacturing history it never authenticated.
    pub(super) fn validate_continuous_sync_archive_transition(
        &self,
        conn: &Connection,
        pair_id: &str,
        previous: Option<&(ContinuousSyncRecord, String)>,
        next: &ContinuousSyncRecord,
        allow_legacy_redo: bool,
    ) -> Result<()> {
        if let Some((record, digest)) = previous {
            if record.generation == next.generation {
                anyhow::ensure!(
                    record.previous_generation_digest == next.previous_generation_digest,
                    "Continuous sync archive head changed within a generation"
                );
                if next.completed {
                    self.verify_continuous_sync_archive(
                        conn,
                        pair_id,
                        record.previous_generation_digest.as_deref(),
                    )?;
                }
                return Ok(());
            }
            anyhow::ensure!(
                record.completed,
                "Cannot archive an incomplete generation"
            );
            let legacy = allow_legacy_redo
                && record.previous_generation_digest.is_none()
                && next.previous_generation_digest.is_none();
            anyhow::ensure!(
                next.previous_generation_digest.as_ref() == Some(digest) || legacy,
                "Continuous sync archive predecessor changed"
            );
            self.verify_continuous_sync_archive(
                conn,
                pair_id,
                record.previous_generation_digest.as_deref(),
            )?;
        } else {
            anyhow::ensure!(
                next.previous_generation_digest.is_none(),
                "Initial continuous sync generation has an archive predecessor"
            );
            self.verify_continuous_sync_archive(conn, pair_id, None)?;
        }
        Ok(())
    }

    /// Preserve the original bytes and seal, not a reconstructed equivalent.
    /// No UPDATE, DELETE, or replace is used for archive entries.
    pub(super) fn append_continuous_sync_archive(
        &self,
        conn: &Connection,
        pair_id: &str,
        digest: &str,
    ) -> Result<()> {
        let inserted = conn.execute(
            "INSERT INTO continuous_sync_archive (pair_id, digest, payload, proof)
             SELECT pair_id, ?2, payload, proof FROM continuous_sync_journal
             WHERE pair_id = ?1",
            rusqlite::params![pair_id, digest],
        )?;
        anyhow::ensure!(
            inserted == 1,
            "Continuous sync archive predecessor disappeared"
        );
        Ok(())
    }
}
