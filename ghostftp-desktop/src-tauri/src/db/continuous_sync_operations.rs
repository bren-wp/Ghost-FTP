//! Append-only acknowledgements for newly admitted continuous-sync plans.
//!
//! Each row is scoped to the database, pair, immutable generation, plan digest
//! and exact operation index. The reconstructed canonical record must still
//! match the independent vault witness. v1 receipts retain executor-only
//! observations; v2 copy receipts also authenticate matching content hashes.

use super::{
    continuous_sync_json, Connection, ContinuousSyncRecord, ContinuousSyncResults, Db, Result,
    MAX_CONTINUOUS_SYNC_RECORD_BYTES,
};
use crate::transfer::SyncJournalAuthenticator;
use anyhow::Context;
use rusqlite::OptionalExtension;

const COPY: i64 = 0;
const DELETE: i64 = 1;
const COMPLETE: i64 = 2;

impl Db {
    fn continuous_sync_operation_evidence(
        &self,
        pair_id: &str,
        record: &ContinuousSyncRecord,
        kind: i64,
        index: i64,
        content_sha256: Option<&str>,
    ) -> Result<Vec<u8>> {
        if record.operation_log == Some(2) {
            anyhow::ensure!(
                (kind == COPY) == content_sha256.is_some(),
                "Missing or unexpected copy content digest"
            );
            if let Some(digest) = content_sha256 {
                crate::sync::three_way::validate_scope(digest)?;
            }
            return Ok(serde_json::to_vec(&(
                "ghostftp-continuous-sync-operation-v2",
                self.recovery_scope()?,
                pair_id,
                &record.generation,
                &record.plan_digest,
                kind,
                index,
                content_sha256,
            ))?);
        }
        anyhow::ensure!(content_sha256.is_none(), "Unexpected legacy content digest");
        Ok(serde_json::to_vec(&(
            "ghostftp-continuous-sync-operation-v1",
            self.recovery_scope()?,
            pair_id,
            &record.generation,
            &record.plan_digest,
            kind,
            index,
        ))?)
    }

    fn insert_continuous_sync_operation(
        &self,
        conn: &Connection,
        authenticator: &SyncJournalAuthenticator,
        pair_id: &str,
        record: &ContinuousSyncRecord,
        kind: i64,
        index: i64,
    ) -> Result<()> {
        let content_sha256 = if kind == COPY {
            record
                .copy_hashes
                .as_ref()
                .and_then(|hashes| usize::try_from(index).ok().and_then(|i| hashes.get(&i)))
                .map(String::as_str)
        } else {
            None
        };
        let evidence =
            self.continuous_sync_operation_evidence(pair_id, record, kind, index, content_sha256)?;
        let proof = authenticator.seal(&evidence)?;
        conn.execute(
            "INSERT INTO continuous_sync_operations
             (pair_id, generation, kind, op_index, proof, content_sha256)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                pair_id,
                record.generation,
                kind,
                index,
                proof,
                content_sha256
            ],
        )?;
        Ok(())
    }

    /// The caller validates progression and holds the witnessed redo
    /// transaction. Insert only new acknowledgements, never overwrite a row.
    pub(super) fn append_continuous_sync_operations(
        &self,
        conn: &Connection,
        pair_id: &str,
        old: &ContinuousSyncRecord,
        next: &ContinuousSyncRecord,
    ) -> Result<()> {
        let authenticator = SyncJournalAuthenticator::load_existing()?;
        let old_copies = old
            .copy_observations
            .as_ref()
            .context("Missing copy observations")?;
        let new_copies = next
            .copy_observations
            .as_ref()
            .context("Missing copy observations")?;
        for (index, (old_done, new_done)) in old_copies.iter().zip(new_copies).enumerate() {
            if !old_done && *new_done {
                self.insert_continuous_sync_operation(
                    conn,
                    &authenticator,
                    pair_id,
                    next,
                    COPY,
                    i64::try_from(index)?,
                )?;
            }
        }
        let old_results = old.results.context("Missing operation results")?;
        let new_results = next.results.context("Missing operation results")?;
        if new_results.deletes > old_results.deletes {
            self.insert_continuous_sync_operation(
                conn,
                &authenticator,
                pair_id,
                next,
                DELETE,
                i64::try_from(old_results.deletes)?,
            )?;
        }
        if next.completed {
            self.insert_continuous_sync_operation(
                conn,
                &authenticator,
                pair_id,
                next,
                COMPLETE,
                0,
            )?;
        }
        Ok(())
    }

    fn validate_continuous_sync_operation_seed(record: &ContinuousSyncRecord) -> Result<()> {
        record.validate()?;
        anyhow::ensure!(
            record.operation_log.is_some()
                && !record.completed
                && record.results == Some(ContinuousSyncResults::default()),
            "Invalid continuous sync operation seed"
        );
        Ok(())
    }

    /// Reject a nonempty or reused generation before publishing its witness.
    pub(super) fn validate_new_continuous_sync_operation_seed(
        &self,
        conn: &Connection,
        pair_id: &str,
        record: &ContinuousSyncRecord,
    ) -> Result<()> {
        if record.operation_log.is_none() {
            return Ok(());
        }
        Self::validate_continuous_sync_operation_seed(record)?;
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM continuous_sync_operations
                           WHERE pair_id = ?1 AND generation = ?2)
                 OR EXISTS(SELECT 1 FROM continuous_sync_operation_seeds
                           WHERE pair_id = ?1 AND generation = ?2)",
            rusqlite::params![pair_id, record.generation],
            |row| row.get(0),
        )?;
        anyhow::ensure!(
            !exists,
            "Continuous sync operation generation already exists"
        );
        Ok(())
    }

    /// Stream one bounded receipt at a time. The immutable seed must contain
    /// no progress, so a deleted, duplicated or transplanted operation cannot
    /// be hidden by an already populated snapshot.
    pub(super) fn replay_continuous_sync_operations(
        &self,
        conn: &Connection,
        pair_id: &str,
        mut record: ContinuousSyncRecord,
    ) -> Result<(ContinuousSyncRecord, String)> {
        Self::validate_continuous_sync_operation_seed(&record)?;
        let mut observations = record
            .copy_observations
            .take()
            .context("Missing copy observations")?;
        let (copies, deletes) = record.operation_counts()?;
        let mut results = ContinuousSyncResults::default();
        let mut statement = conn.prepare(
            "SELECT kind, op_index,
                    CASE WHEN length(CAST(proof AS BLOB)) <= 4096 THEN proof END,
                    CASE WHEN length(CAST(content_sha256 AS BLOB)) = 64 THEN content_sha256 END,
                    content_sha256 IS NOT NULL
             FROM continuous_sync_operations
             WHERE pair_id = ?1 AND generation = ?2 ORDER BY kind, op_index",
        )?;
        let mut rows = statement.query(rusqlite::params![pair_id, record.generation])?;
        let authenticator = SyncJournalAuthenticator::load_existing()?;
        while let Some(row) = rows.next()? {
            let kind: i64 = row.get(0)?;
            let index: i64 = row.get(1)?;
            let proof: Option<String> = row.get(2)?;
            let proof = proof.context("Oversized or missing continuous sync operation proof")?;
            let content_sha256: Option<String> = row.get(3)?;
            let digest_present: bool = row.get(4)?;
            anyhow::ensure!(
                digest_present == content_sha256.is_some(),
                "Invalid stored content digest length"
            );
            let evidence = self.continuous_sync_operation_evidence(
                pair_id,
                &record,
                kind,
                index,
                content_sha256.as_deref(),
            )?;
            authenticator.verify(&evidence, &proof)?;
            match kind {
                COPY => {
                    let observed = observations
                        .get_mut(usize::try_from(index)?)
                        .context("Continuous sync copy outside manifest")?;
                    anyhow::ensure!(!*observed, "Repeated continuous sync copy");
                    *observed = true;
                    if let Some(digest) = content_sha256 {
                        record
                            .copy_hashes
                            .as_mut()
                            .context("Missing verified copy evidence")?
                            .insert(usize::try_from(index)?, digest);
                    }
                    results.copies += 1;
                }
                DELETE => {
                    anyhow::ensure!(
                        results.copies == copies
                            && results.deletes < deletes
                            && u64::try_from(index)? == results.deletes,
                        "Invalid continuous sync delete receipt"
                    );
                    results.deletes += 1;
                }
                COMPLETE => {
                    anyhow::ensure!(
                        index == 0
                            && !record.completed
                            && results.copies == copies
                            && results.deletes == deletes,
                        "Invalid continuous sync completion receipt"
                    );
                    record.completed = true;
                }
                _ => anyhow::bail!("Unknown continuous sync operation kind"),
            }
        }
        record.results = Some(results);
        record.copy_observations = Some(observations);
        record.validate()?;
        let payload = continuous_sync_json(&record, MAX_CONTINUOUS_SYNC_RECORD_BYTES)?;
        let digest = self.continuous_sync_digest(pair_id, &payload)?;
        Ok((record, digest))
    }

    /// Retain the exact authenticated initial record before the active
    /// journal row is replaced. No operation receipt is removed.
    pub(super) fn archive_continuous_sync_operation_seed(
        &self,
        conn: &Connection,
        pair_id: &str,
        record: &ContinuousSyncRecord,
    ) -> Result<()> {
        let inserted = conn.execute(
            "INSERT INTO continuous_sync_operation_seeds (pair_id, generation, payload, proof)
             SELECT pair_id, ?2, payload, proof FROM continuous_sync_journal
             WHERE pair_id = ?1",
            rusqlite::params![pair_id, record.generation],
        )?;
        anyhow::ensure!(
            inserted == 1,
            "Missing continuous sync operation archive seed"
        );
        Ok(())
    }

    pub(super) fn verify_continuous_sync_operation_archive(
        &self,
        conn: &Connection,
        pair_id: &str,
        expected: &ContinuousSyncRecord,
        digest: &str,
    ) -> Result<()> {
        let (payload, proof): (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT CASE WHEN length(CAST(payload AS BLOB)) <= ?3 THEN payload END,
                        CASE WHEN length(CAST(proof AS BLOB)) <= 4096 THEN proof END
                 FROM continuous_sync_operation_seeds WHERE pair_id = ?1 AND generation = ?2",
                rusqlite::params![
                    pair_id,
                    expected.generation,
                    MAX_CONTINUOUS_SYNC_RECORD_BYTES as i64
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .context("Missing continuous sync operation archive seed")?;
        let (seed, _) = self.decode_continuous_sync_record(pair_id, payload, proof)?;
        let (actual, actual_digest) =
            self.replay_continuous_sync_operations(conn, pair_id, seed)?;
        anyhow::ensure!(
            actual == *expected && actual_digest == digest,
            "Continuous sync operation archive mismatch"
        );
        Ok(())
    }
}
