//! Authenticated append-only completed generation history.
//!
//! The external witness authenticates the current record, whose predecessor
//! digest links to the previous exact sealed record. Archive insertion and
//! current-record replacement share the existing redo SQLite transaction.

use super::{
    continuous_sync_json, Connection, ContinuousSyncRecord, Db, Result,
    MAX_CONTINUOUS_SYNC_RECORD_BYTES,
};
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
        active: Option<&ContinuousSyncRecord>,
    ) -> Result<()> {
        let count: u64 = conn.query_row(
            "SELECT count(*) FROM continuous_sync_archive WHERE pair_id = ?1",
            [pair_id],
            |row| row.get(0),
        )?;
        let mut next = head.map(str::to_owned);
        let mut visited = 0u64;
        let mut operation_generations = 0u64;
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
            if record.operation_log.is_some() {
                self.verify_continuous_sync_operation_archive(conn, pair_id, &record, &digest)?;
                operation_generations += 1;
            }
            next = record.previous_generation_digest;
            visited += 1;
        }
        anyhow::ensure!(
            visited == count,
            "Unexpected continuous sync archive records"
        );
        // Each verified operation generation has exactly one retained seed.
        // Count the whole partition to reject detached or fabricated seeds.
        let seed_count: u64 = conn.query_row(
            "SELECT count(*) FROM continuous_sync_operation_seeds WHERE pair_id = ?1",
            [pair_id],
            |row| row.get(0),
        )?;
        anyhow::ensure!(
            seed_count == operation_generations,
            "Unexpected continuous sync operation archive seeds"
        );

        // Every receipt must belong to a verified archived generation or the
        // authenticated active seed. Do not silently ignore detached receipts.
        let active_generation = active
            .filter(|record| record.operation_log.is_some())
            .map(|record| record.generation.as_str());
        let orphan: bool = conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM continuous_sync_operations AS op
                WHERE op.pair_id = ?1
                  AND (?2 IS NULL OR op.generation != ?2)
                  AND NOT EXISTS (
                    SELECT 1 FROM continuous_sync_operation_seeds AS seed
                    WHERE seed.pair_id = op.pair_id AND seed.generation = op.generation
                  )
             )",
            rusqlite::params![pair_id, active_generation],
            |row| row.get(0),
        )?;
        anyhow::ensure!(!orphan, "Detached continuous sync operation receipt");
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
                Self::validate_continuous_sync_progress(record, next)?;
                if next.completed {
                    self.verify_continuous_sync_archive(
                        conn,
                        pair_id,
                        record.previous_generation_digest.as_deref(),
                        Some(record),
                    )?;
                }
                return Ok(());
            }
            anyhow::ensure!(record.completed, "Cannot archive an incomplete generation");
            self.validate_new_continuous_sync_operation_seed(conn, pair_id, next)?;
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
                Some(record),
            )?;
        } else {
            self.validate_new_continuous_sync_operation_seed(conn, pair_id, next)?;
            anyhow::ensure!(
                next.previous_generation_digest.is_none(),
                "Initial continuous sync generation has an archive predecessor"
            );
            self.verify_continuous_sync_archive(conn, pair_id, None, None)?;
        }
        Ok(())
    }

    /// Result transitions cannot replace an admitted plan or revoke evidence.
    /// Apply the same rules to freshly prepared and recovered redo records.
    fn validate_continuous_sync_progress(
        previous: &ContinuousSyncRecord,
        next: &ContinuousSyncRecord,
    ) -> Result<()> {
        anyhow::ensure!(
            !previous.completed
                && previous.plan_digest == next.plan_digest
                && previous.copy_count == next.copy_count
                && previous.manifest == next.manifest
                && previous.previous_generation_digest == next.previous_generation_digest
                && previous.operation_log == next.operation_log,
            "Continuous sync immutable generation changed"
        );
        match (previous.results, next.results) {
            (Some(old), Some(new)) => {
                anyhow::ensure!(
                    new.copies >= old.copies
                        && new.deletes >= old.deletes
                        && new.deletes - old.deletes <= 1
                        && (new.deletes == old.deletes || new.copies == old.copies),
                    "Invalid continuous sync result progression"
                );
            }
            (None, None) => {}
            _ => anyhow::bail!("Continuous sync acknowledgement format changed"),
        }
        match (&previous.copy_observations, &next.copy_observations) {
            (Some(old), Some(new)) => {
                anyhow::ensure!(
                    old.len() == new.len() && old.iter().zip(new).all(|(old, new)| !*old || *new),
                    "Continuous sync copy evidence regressed"
                );
            }
            (None, None) => {}
            _ => anyhow::bail!("Continuous sync copy evidence format changed"),
        }
        match (&previous.copy_hashes, &next.copy_hashes) {
            (Some(old), Some(new)) => anyhow::ensure!(
                old.iter()
                    .all(|(index, digest)| new.get(index) == Some(digest)),
                "Continuous sync content evidence regressed"
            ),
            (None, None) => {}
            _ => anyhow::bail!("Continuous sync content evidence format changed"),
        }
        if next.completed {
            anyhow::ensure!(
                previous.results == next.results
                    && previous.copy_observations == next.copy_observations
                    && previous.copy_hashes == next.copy_hashes,
                "Continuous sync completion cannot create operation evidence"
            );
        }
        Ok(())
    }

    /// Preserve the exact authenticated canonical bytes and existing seal.
    /// Legacy rows are copied verbatim; split records are reconstructed and
    /// verified against the original digest. Archive entries are append-only.
    pub(super) fn append_continuous_sync_archive(
        &self,
        conn: &Connection,
        pair_id: &str,
        record: &ContinuousSyncRecord,
        digest: &str,
    ) -> Result<()> {
        if record.operation_log.is_some() {
            self.archive_continuous_sync_operation_seed(conn, pair_id, record)?;
            let payload = continuous_sync_json(record, MAX_CONTINUOUS_SYNC_RECORD_BYTES)?;
            let evidence = self.continuous_sync_evidence(pair_id, &payload)?;
            let proof = crate::transfer::seal_sync_journal(&evidence)?;
            let actual = self.verify_continuous_sync_payload(pair_id, &payload, &proof)?;
            anyhow::ensure!(actual == digest, "Continuous sync archive digest mismatch");
            conn.execute(
                "INSERT INTO continuous_sync_archive (pair_id, digest, payload, proof)
                 VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![pair_id, digest, payload, proof],
            )?;
            return Ok(());
        }
        // Split snapshots retain the seal of the exact canonical full record.
        // Materialize it once at the generation boundary, not per operation.
        if let Some((_, proof)) = self.read_continuous_sync_results(conn, pair_id)? {
            let payload = continuous_sync_json(record, MAX_CONTINUOUS_SYNC_RECORD_BYTES)?;
            let actual = self.verify_continuous_sync_payload(pair_id, &payload, &proof)?;
            anyhow::ensure!(actual == digest, "Continuous sync archive digest mismatch");
            let inserted = conn.execute(
                "INSERT INTO continuous_sync_archive (pair_id, digest, payload, proof)
                 VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![pair_id, digest, payload, proof],
            )?;
            anyhow::ensure!(
                inserted == 1,
                "Continuous sync archive predecessor disappeared"
            );
            return Ok(());
        }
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
