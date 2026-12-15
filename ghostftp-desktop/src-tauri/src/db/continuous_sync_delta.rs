//! Compact authenticated redo for changes to an admitted continuous-sync plan.
//!
//! The full witnessed journal and completed-generation archives retain their
//! original encoding. A delta references the exact authenticated predecessor;
//! its proof uses the existing pair- and database-scoped redo domain.

use super::{
    continuous_sync_json, Connection, ContinuousSyncRecord, ContinuousSyncRedo, Db, Result,
};
use anyhow::Context;
use serde::{Deserialize, Serialize};

const MAX_COMPACT_OBSERVATIONS: usize = 4096;
const MAX_COMPACT_REDO_BYTES: usize = 64 * 1024;
const COMPACT_PREFIX: &str = "{\"compact_v1\":";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompactRedoEnvelope {
    compact_v1: CompactRedo,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompactRedo {
    old_digest: String,
    observed: Vec<usize>,
    deletes: u64,
    completed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    content_hashes: Vec<(usize, String)>,
}

impl Db {
    /// Called only after validating the full proposed transition. A bounded
    /// sparse delta avoids repeating paths and unchanged manifest entries.
    pub(super) fn encode_compact_continuous_sync_redo(
        previous: Option<&(ContinuousSyncRecord, String)>,
        next: &ContinuousSyncRecord,
    ) -> Result<Option<String>> {
        let Some((previous, digest)) = previous else {
            return Ok(None);
        };
        if previous.generation != next.generation || previous.results.is_none() {
            return Ok(None);
        }
        let (Some(old), Some(new), Some(results)) = (
            &previous.copy_observations,
            &next.copy_observations,
            next.results,
        ) else {
            return Ok(None);
        };
        let mut observed = Vec::new();
        for (index, (old, new)) in old.iter().zip(new).enumerate() {
            if !*old && *new {
                if observed.len() == MAX_COMPACT_OBSERVATIONS {
                    return Ok(None);
                }
                observed.push(index);
            }
        }
        let mut content_hashes = Vec::new();
        if let Some(hashes) = &next.copy_hashes {
            if observed.len() > 512 {
                return Ok(None);
            }
            for index in &observed {
                let digest = hashes.get(index).context("Missing compact copy digest")?;
                content_hashes.push((*index, digest.clone()));
            }
        }
        let delta = CompactRedoEnvelope {
            compact_v1: CompactRedo {
                old_digest: digest.clone(),
                observed,
                deletes: results.deletes,
                completed: next.completed,
                content_hashes,
            },
        };
        Ok(Some(continuous_sync_json(&delta, MAX_COMPACT_REDO_BYTES)?))
    }

    /// The caller verifies the exact redo payload's seal before decoding.
    /// Read the authenticated predecessor without consulting the external
    /// witness: an armed redo may already have advanced that witness.
    pub(super) fn decode_compact_continuous_sync_redo(
        &self,
        conn: &Connection,
        pair_id: &str,
        payload: &str,
    ) -> Result<Option<ContinuousSyncRedo>> {
        if !payload.starts_with(COMPACT_PREFIX) {
            return Ok(None);
        }
        anyhow::ensure!(
            payload.len() <= MAX_COMPACT_REDO_BYTES,
            "Oversized compact continuous sync redo"
        );
        let CompactRedoEnvelope { compact_v1: delta } = serde_json::from_str(payload)?;
        crate::sync::three_way::validate_scope(&delta.old_digest)?;
        anyhow::ensure!(
            delta.observed.len() <= MAX_COMPACT_OBSERVATIONS
                && delta.observed.windows(2).all(|pair| pair[0] < pair[1]),
            "Invalid compact continuous sync observation order"
        );
        let (mut next, digest) = self
            .read_continuous_sync_row(conn, pair_id)?
            .context("Missing compact continuous sync predecessor")?;
        anyhow::ensure!(
            digest == delta.old_digest && !next.completed,
            "Compact continuous sync predecessor mismatch"
        );
        match &mut next.copy_hashes {
            Some(hashes) => {
                anyhow::ensure!(
                    delta.content_hashes.len() == delta.observed.len()
                        && delta.content_hashes.len() <= 512,
                    "Incomplete compact copy content evidence"
                );
                for (expected, (index, digest)) in delta.observed.iter().zip(delta.content_hashes) {
                    anyhow::ensure!(
                        *expected == index && !hashes.contains_key(&index),
                        "Invalid compact copy content evidence order"
                    );
                    crate::sync::three_way::validate_scope(&digest)?;
                    hashes.insert(index, digest);
                }
            }
            None => anyhow::ensure!(
                delta.content_hashes.is_empty(),
                "Unexpected legacy compact content evidence"
            ),
        }
        let observations = next
            .copy_observations
            .as_mut()
            .context("Missing compact continuous sync observations")?;
        for index in delta.observed {
            let observation = observations
                .get_mut(index)
                .context("Compact continuous sync observation outside manifest")?;
            anyhow::ensure!(
                !*observation,
                "Repeated compact continuous sync observation"
            );
            *observation = true;
        }
        let results = next
            .results
            .as_mut()
            .context("Missing compact continuous sync results")?;
        results.copies = u64::try_from(observations.iter().filter(|done| **done).count())?;
        results.deletes = delta.deletes;
        next.completed = delta.completed;
        next.validate()?;
        Ok(Some(ContinuousSyncRedo {
            old_digest: Some(digest),
            next,
        }))
    }
}
