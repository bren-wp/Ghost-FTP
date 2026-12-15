//! Result-only persistence for the active continuous-sync generation.
//!
//! The admitted journal row stays byte-for-byte unchanged during result
//! updates. Its seal is checked before reconstructing the exact full record
//! authenticated by the existing result seal and external vault witness.
//! Legacy rows and already armed redo records retain their original format.

use super::{
    continuous_sync_json, Connection, ContinuousSyncRecord, ContinuousSyncResults, Db, Result,
    MAX_CONTINUOUS_SYNC_RECORD_BYTES,
};
use anyhow::Context;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ResultSnapshot {
    generation: String,
    completed: bool,
    results: Option<ContinuousSyncResults>,
    copy_observations: Option<Vec<bool>>,
}

impl Db {
    pub(super) fn read_continuous_sync_results(
        &self,
        conn: &Connection,
        pair_id: &str,
    ) -> Result<Option<(ResultSnapshot, String)>> {
        let row: Option<(Option<String>, Option<String>)> = conn
            .query_row(
                "SELECT CASE WHEN length(CAST(payload AS BLOB)) <= ?2 THEN payload END,
                        CASE WHEN length(CAST(proof AS BLOB)) <= 4096 THEN proof END
                 FROM continuous_sync_results WHERE pair_id = ?1",
                rusqlite::params![pair_id, MAX_CONTINUOUS_SYNC_RECORD_BYTES as i64],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        row.map(|(payload, proof)| {
            let payload = payload.context("Oversized or missing continuous sync results")?;
            let proof = proof.context("Oversized or missing continuous sync result proof")?;
            Ok((serde_json::from_str(&payload)?, proof))
        })
        .transpose()
    }

    pub(super) fn merge_continuous_sync_results(
        &self,
        conn: &Connection,
        pair_id: &str,
        base: Option<(ContinuousSyncRecord, String)>,
    ) -> Result<Option<(ContinuousSyncRecord, String)>> {
        let Some((snapshot, proof)) = self.read_continuous_sync_results(conn, pair_id)? else {
            return Ok(base);
        };
        let (mut record, _) = base.context("Missing continuous sync result manifest")?;
        anyhow::ensure!(
            !record.completed && record.generation == snapshot.generation,
            "Continuous sync result generation mismatch"
        );
        record.completed = snapshot.completed;
        record.results = snapshot.results;
        record.copy_observations = snapshot.copy_observations;
        record.validate()?;
        let payload = continuous_sync_json(&record, MAX_CONTINUOUS_SYNC_RECORD_BYTES)?;
        let digest = self.verify_continuous_sync_payload(pair_id, &payload, &proof)?;
        Ok(Some((record, digest)))
    }

    pub(super) fn write_continuous_sync_results(
        &self,
        conn: &Connection,
        pair_id: &str,
        record: &ContinuousSyncRecord,
        proof: &str,
    ) -> Result<()> {
        let snapshot = ResultSnapshot {
            generation: record.generation.clone(),
            completed: record.completed,
            results: record.results,
            copy_observations: record.copy_observations.clone(),
        };
        let payload = continuous_sync_json(&snapshot, MAX_CONTINUOUS_SYNC_RECORD_BYTES)?;
        conn.execute(
            "INSERT INTO continuous_sync_results (pair_id, payload, proof)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(pair_id) DO UPDATE SET payload = excluded.payload, proof = excluded.proof",
            rusqlite::params![pair_id, payload, proof],
        )?;
        Ok(())
    }
}
