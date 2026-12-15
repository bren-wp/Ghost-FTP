//! `ghostftp.db` — one shared SQLite database for every subsystem that needs a
//! persisted per-connection index (see `docs/plans/3_scan-index-foundation.md`).
//!
//! The win is deliberately modest: **one** connection + **one** migration runner,
//! with **per-feature tables** in the same file. No grand unified schema. This
//! plan lands the `sync_state` table (folder-sync's per-file memory); Plans 6/7/8
//! add `scan_cache` / `search_index` / `diff_hash` as *additive* migrations —
//! never a rewrite.
//!
//! Migrations are forward-only and versioned via SQLite's `user_version` pragma:
//! append a statement to [`MIGRATIONS`] and bump nothing else. All pending
//! steps commit together, or the prior schema is preserved. `rusqlite`'s
//! `bundled` feature compiles SQLite from source, so there's no system dependency.
//!
//! The connection is guarded by a `std::sync::Mutex`. Every query runs to
//! completion under the lock and returns owned data — the guard is never held
//! across an `.await`, so callers stay `Send`.

use std::collections::HashMap;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

mod continuous_sync_archive;
mod continuous_sync_delta;
mod continuous_sync_operations;
mod continuous_sync_results;

/// A single bounded snapshot row, including its reservation from the same SQL read.
pub(crate) struct DownloadRecoverySnapshot {
    pub(crate) id: String,
    pub(crate) phase: String,
    pub(crate) payload: String,
    pub(crate) destination_key: Option<String>,
}

/// Milliseconds since the Unix epoch — the timestamp unit every `ghostftp.db` row
/// uses. Monotonic enough for ordering; not security-sensitive.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Forward-only schema migrations. Index = target `user_version - 1`; appending
/// a statement is the *only* supported schema change. Never edit or reorder an
/// existing entry — a shipped `ghostftp.db` has already run it.
const MIGRATIONS: &[&str] = &[
    // v1 — folder-sync per-file index. Keyed by (pair_id, rel_path). `size`/
    // `mtime` are the *source-side* values captured at last sync; `remote_signal`
    // is the backend's opaque change token (ETag/hash) when it has one, else NULL.
    "CREATE TABLE sync_state (
        pair_id        TEXT    NOT NULL,
        rel_path       TEXT    NOT NULL,
        size           INTEGER NOT NULL,
        mtime          INTEGER NOT NULL,
        remote_signal  TEXT,
        last_synced_ms INTEGER NOT NULL,
        state          TEXT    NOT NULL DEFAULT 'synced',
        PRIMARY KEY (pair_id, rel_path)
    ) WITHOUT ROWID;",
    // v2 — command snippets (Plan 11 Phase 4). The low-friction, single-session
    // counterpart to Fleet Skills: a saved command line with optional
    // `{{variable}}` placeholders, insertable into a live shell with one
    // keystroke. `folder` groups them; `use_count` feeds palette ordering.
    "CREATE TABLE snippets (
        id         TEXT    PRIMARY KEY,
        name       TEXT    NOT NULL,
        body       TEXT    NOT NULL,
        folder     TEXT,
        use_count  INTEGER NOT NULL DEFAULT 0,
        created_ms INTEGER NOT NULL,
        updated_ms INTEGER NOT NULL
    );",
    // v3 — keychain manifest (Plan 12 Phase 1). The OS keychain (Windows DPAPI /
    // Linux Keychain) can't *enumerate* its entries, so Ghost FTP records every
    // service-credential it writes here (service + account). The encrypted
    // backup (Phase 4) reads this to know which secrets to pull. OAuth tokens
    // are derived from profiles instead, so this table only holds the app's own
    // service keys.
    "CREATE TABLE keychain_manifest (
        service TEXT NOT NULL,
        account TEXT NOT NULL,
        PRIMARY KEY (service, account)
    ) WITHOUT ROWID;",
    // v4 — settings (Plan 12 Phase 2). One row per key; value is JSON. The
    // single source of truth for app preferences, replacing the webview-private
    // localStorage blob. `updated_ms` lets a later surface reconcile writes.
    "CREATE TABLE settings (
        key        TEXT PRIMARY KEY,
        value      TEXT NOT NULL,
        updated_ms INTEGER NOT NULL
    ) WITHOUT ROWID;",
    // v5 — remote image thumbnail cache index (Plan 13 Phase 1). One row per
    // cached thumbnail file. `key` is the hex hash of
    // (session_id, path, dim, change-signal) and also names the `<key>.png` file
    // in the thumbnails cache dir; including the change-signal means a re-uploaded
    // file yields a fresh key, so edits invalidate. `bytes` + `used_ms` drive the
    // LRU eviction that keeps the cache under its disk budget. `session_id` lets a
    // disconnected/removed connection's thumbnails be dropped wholesale.
    "CREATE TABLE thumb_cache (
        key        TEXT PRIMARY KEY,
        session_id TEXT NOT NULL,
        bytes      INTEGER NOT NULL,
        created_ms INTEGER NOT NULL,
        used_ms    INTEGER NOT NULL
    ) WITHOUT ROWID;",
    // v6 — environment-value backup (Plan 16 Phase 4, one-click PATH install).
    // Before the *first* time we append Ghost FTP's bin dir to the per-user Windows
    // `Path` (HKCU\Environment), we snapshot the exact prior value here so a later
    // "Remove from PATH" can restore it faithfully — including its registry value
    // type (REG_EXPAND_SZ must stay REG_EXPAND_SZ). `raw_value` is the value as a
    // UTF-8 string (NULL if the value was absent); `vtype` is the winreg RegType
    // discriminant so we rewrite with the original type. One row per key
    // ('windows_user_path' today). Insert-once semantics preserve the true
    // original across repeated add/remove cycles.
    "CREATE TABLE env_backup (
        key          TEXT PRIMARY KEY,
        raw_value    TEXT,
        vtype        INTEGER NOT NULL,
        backed_up_ms INTEGER NOT NULL
    ) WITHOUT ROWID;",
    // v7 — durable transfer ledger. Payload JSON contains only transfer
    // metadata plus profile ids/resolved paths; credentials and OAuth tokens
    // remain exclusively in the OS credential store.
    "CREATE TABLE transfer_ledger (
        id         TEXT PRIMARY KEY,
        payload    TEXT    NOT NULL,
        updated_ms INTEGER NOT NULL
    ) WITHOUT ROWID;
    CREATE INDEX transfer_ledger_updated_idx
        ON transfer_ledger(updated_ms DESC);",
    // v8 — authoritative config for continuous synchronization. The legacy
    // foldersync.json is imported once and remains as a recovery snapshot.
    // SQLite transactions ensure interrupted writes cannot lose a sync pair.
    "CREATE TABLE folder_sync_config (
        id         INTEGER PRIMARY KEY CHECK (id = 1),
        payload    TEXT    NOT NULL,
        updated_ms INTEGER NOT NULL
    );",
    // v9 — filesystem recovery intents, separate from prunable transfer history.
    // Pending entries are never deleted by the history retention policy.
    "CREATE TABLE download_recovery (
        id         TEXT PRIMARY KEY,
        payload    TEXT    NOT NULL,
        updated_ms INTEGER NOT NULL
    ) WITHOUT ROWID;",
    // v10 — explicit filesystem transaction phases. A v9 intent has unknown
    // progress and must never be treated as a newly prepared transaction.
    "ALTER TABLE download_recovery ADD COLUMN phase TEXT NOT NULL DEFAULT 'legacy_unknown'
        CHECK (phase IN ('legacy_unknown', 'prepared', 'backup_saved', 'promoted',
                         'rollback_pending', 'rolled_back', 'cleanup_pending'));
     ALTER TABLE download_recovery ADD COLUMN destination_key TEXT;
     CREATE UNIQUE INDEX download_recovery_destination_idx
        ON download_recovery(destination_key) WHERE destination_key IS NOT NULL;",
    // v11 — terminal result evidence. Never authorizes network replay.
    "CREATE TABLE transfer_terminal_journal (
        id         TEXT PRIMARY KEY,
        payload    TEXT NOT NULL,
        created_ms INTEGER NOT NULL
    ) WITHOUT ROWID;",
    // v12 — independent, content-verified two-sided sync checkpoints.
    // The existing one-way sync_state rows remain intact.
    "CREATE TABLE sync_three_way_baseline (
        scope       TEXT PRIMARY KEY,
        revision    TEXT NOT NULL,
        payload     TEXT NOT NULL,
        updated_ms  INTEGER NOT NULL
    ) WITHOUT ROWID;",
    // v13 — authenticated reviewed download evidence. An unfinished intent
    // is retained across restart, never an authorization to replay a write.
    "CREATE TABLE sync_download_journal (
        id                  TEXT PRIMARY KEY,
        scope               TEXT NOT NULL,
        payload             TEXT NOT NULL,
        proof               TEXT NOT NULL,
        completion_revision TEXT,
        completion_proof    TEXT,
        created_ms          INTEGER NOT NULL,
        CHECK ((completion_revision IS NULL) = (completion_proof IS NULL))
    ) WITHOUT ROWID;
    CREATE INDEX sync_download_journal_scope_idx ON sync_download_journal(scope);",
    // v14 — individual reviewed file evidence, never a recovery admission.
    "CREATE TABLE sync_download_file (
        intent_id TEXT NOT NULL REFERENCES sync_download_journal(id),
        path TEXT NOT NULL,
        prepared_proof TEXT NOT NULL,
        transfer_id TEXT,
        confirmed_proof TEXT,
        PRIMARY KEY (intent_id, path),
        CHECK ((transfer_id IS NULL) = (confirmed_proof IS NULL))
    ) WITHOUT ROWID;",
    // v15 — immutable completed-batch archives. Preserve the exact source
    // records and authenticate them before removing active journal rows.
    "CREATE TABLE sync_download_archive (
        id TEXT PRIMARY KEY,
        scope TEXT NOT NULL,
        payload TEXT NOT NULL,
        proof TEXT NOT NULL
    ) WITHOUT ROWID;
    CREATE INDEX sync_download_archive_scope_idx ON sync_download_archive(scope);",
    // v16 — durable redo for a baseline transition. The vault authorizes
    // the exact next digest, never an old digest or an unauthenticated redo.
    "CREATE TABLE sync_baseline_redo (
        scope TEXT PRIMARY KEY,
        payload TEXT NOT NULL,
        proof TEXT NOT NULL
    ) WITHOUT ROWID;",
    // v17 — independent continuous-sync admission evidence. Retain the last
    // completed generation so rollback of an unresolved batch is detectable.
    "CREATE TABLE continuous_sync_journal (
        pair_id TEXT PRIMARY KEY,
        payload TEXT NOT NULL,
        proof TEXT NOT NULL
    ) WITHOUT ROWID;",
    // v18 — authenticate the exact metadata transition before publishing
    // its independent vault witness. Never replay filesystem operations.
    "CREATE TABLE continuous_sync_redo (
        pair_id TEXT PRIMARY KEY,
        payload TEXT NOT NULL,
        proof TEXT NOT NULL
    ) WITHOUT ROWID;",
    // v19 — append-only completed continuous-sync generations. The current
    // witnessed record links to the digest of its immediate predecessor.
    "CREATE TABLE continuous_sync_archive (
        pair_id TEXT NOT NULL,
        digest TEXT NOT NULL,
        payload TEXT NOT NULL,
        proof TEXT NOT NULL,
        PRIMARY KEY (pair_id, digest)
    ) WITHOUT ROWID;",
    // v20 — separate mutable results from the admitted manifest. The existing
    // exact record seal and external witness continue to bind both together.
    "CREATE TABLE continuous_sync_results (
        pair_id TEXT PRIMARY KEY,
        payload TEXT NOT NULL,
        proof TEXT NOT NULL
    ) WITHOUT ROWID;",
    // v21 — append-only authenticated operation acknowledgements and retained
    // initial generation records for independent archive reconstruction.
    "CREATE TABLE continuous_sync_operations (
        pair_id TEXT NOT NULL,
        generation TEXT NOT NULL,
        kind INTEGER NOT NULL CHECK(kind BETWEEN 0 AND 2),
        op_index INTEGER NOT NULL CHECK(op_index >= 0),
        proof TEXT NOT NULL,
        PRIMARY KEY (pair_id, generation, kind, op_index)
    ) WITHOUT ROWID;
    CREATE TABLE continuous_sync_operation_seeds (
        pair_id TEXT NOT NULL,
        generation TEXT NOT NULL,
        payload TEXT NOT NULL,
        proof TEXT NOT NULL,
        PRIMARY KEY (pair_id, generation)
    ) WITHOUT ROWID;",
    // v22 — authenticated copy-content receipts, without rewriting v21 rows.
    "ALTER TABLE continuous_sync_operations ADD COLUMN content_sha256 TEXT;",
];

/// Live execution token. Not deserializable from the UI or from disk.
pub(crate) struct SyncDownloadIntent {
    id: String,
    scope: String,
    baseline_revision: Option<String>,
    expected_digest: String,
    files: std::collections::BTreeMap<String, crate::sync::three_way::Node>,
    payload: String,
    proof: String,
}

/// Not deserializable by a frontend or reconstructed from a pending record.
pub(crate) struct ContinuousSyncIntent {
    pair_id: String,
    record: ContinuousSyncRecord,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ContinuousSyncRecord {
    generation: String,
    plan_digest: String,
    completed: bool,
    // Omit for legacy authenticated records to preserve their witness digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    copy_count: Option<u64>,
    // Legacy records omit this field and retain their original witness bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    manifest: Option<ContinuousSyncManifest>,
    // Omit for earlier journal formats, including manifest-only generations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    results: Option<ContinuousSyncResults>,
    // One fixed-position observation per copy; old records omit this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    copy_observations: Option<Vec<bool>>,
    // The exact previous completed generation's digest. Omission preserves
    // every earlier authenticated record and redo encoding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_generation_digest: Option<String>,
    // Absence preserves every legacy record and its independent witness bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    operation_log: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    copy_hashes: Option<std::collections::BTreeMap<usize, String>>,
}

/// Acknowledgements refer to the exact authenticated manifest order.
/// They describe live executor observations, not independent content proof.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ContinuousSyncResults {
    copies: u64,
    deletes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ContinuousSyncManifest {
    profile_id: String,
    plan: crate::sync::SyncPlan,
}

// The manifest shares the authenticated journal/redo and vault witness.
// Bound serialized records before writing either durable transition.
const MAX_CONTINUOUS_SYNC_RECORD_BYTES: usize = 64 * 1024 * 1024;

/// Refuse oversized JSON during serialization, not after allocating the
/// complete string. Reserve geometrically without exceeding the logical cap.
struct ContinuousSyncJsonBuffer {
    bytes: Vec<u8>,
    limit: usize,
}

impl std::io::Write for ContinuousSyncJsonBuffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let needed = self
            .bytes
            .len()
            .checked_add(buf.len())
            .filter(|needed| *needed <= self.limit)
            .ok_or_else(|| std::io::Error::other("Oversized continuous sync JSON"))?;
        if needed > self.bytes.capacity() {
            let capacity = self
                .bytes
                .capacity()
                .saturating_mul(2)
                .max(needed)
                .max(1024)
                .min(self.limit);
            self.bytes
                .try_reserve_exact(capacity - self.bytes.len())
                .map_err(std::io::Error::other)?;
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn continuous_sync_json<T: Serialize>(value: &T, limit: usize) -> Result<String> {
    let mut buffer = ContinuousSyncJsonBuffer {
        bytes: Vec::new(),
        limit,
    };
    serde_json::to_writer(&mut buffer, value)?;
    Ok(String::from_utf8(buffer.bytes)?)
}

/// Count the exact JSON encoding without retaining a full serialized manifest.
struct ContinuousSyncJsonLength {
    bytes: usize,
    limit: usize,
}

impl std::io::Write for ContinuousSyncJsonLength {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.bytes = self
            .bytes
            .checked_add(buf.len())
            .filter(|needed| *needed <= self.limit)
            .ok_or_else(|| std::io::Error::other("Oversized continuous sync JSON"))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn continuous_sync_json_len<T: Serialize>(value: &T, limit: usize) -> Result<usize> {
    let mut counter = ContinuousSyncJsonLength { bytes: 0, limit };
    serde_json::to_writer(&mut counter, value)?;
    Ok(counter.bytes)
}

impl ContinuousSyncRecord {
    fn validate(&self) -> Result<()> {
        uuid::Uuid::parse_str(&self.generation)?;
        crate::sync::three_way::validate_scope(&self.plan_digest)?;
        if let Some(digest) = &self.previous_generation_digest {
            crate::sync::three_way::validate_scope(digest)?;
        }
        if self.operation_log.is_some() {
            anyhow::ensure!(
                matches!(self.operation_log, Some(1 | 2))
                    && self.manifest.is_some()
                    && self.results.is_some()
                    && self.copy_observations.is_some(),
                "Invalid continuous sync operation log format"
            );
        }
        if let Some(manifest) = &self.manifest {
            anyhow::ensure!(
                !manifest.profile_id.is_empty()
                    && self.copy_count == Some(u64::try_from(manifest.plan.copies.len())?),
                "Invalid continuous sync operation manifest"
            );
        }
        if let Some(results) = self.results {
            let (copies, deletes) = self.operation_counts()?;
            anyhow::ensure!(
                results.copies <= copies
                    && (self.copy_observations.is_some()
                        || results.copies == 0
                        || results.copies == copies)
                    && results.deletes <= deletes
                    && (results.deletes == 0 || results.copies == copies)
                    && (!self.completed
                        || (results.copies == copies && results.deletes == deletes)),
                "Invalid continuous sync operation acknowledgements"
            );
        }
        if let Some(observations) = &self.copy_observations {
            let (copies, _) = self.operation_counts()?;
            anyhow::ensure!(
                u64::try_from(observations.len())? == copies
                    && self.results.is_some_and(|results| {
                        usize::try_from(results.copies).ok()
                            == Some(observations.iter().filter(|done| **done).count())
                    }),
                "Invalid continuous sync copy observations"
            );
        }
        match (self.operation_log, &self.copy_hashes) {
            (Some(2), Some(hashes)) => {
                let observations = self
                    .copy_observations
                    .as_ref()
                    .context("Missing verified copy observations")?;
                anyhow::ensure!(
                    self.results.is_some_and(|results| {
                        usize::try_from(results.copies).ok() == Some(hashes.len())
                    }),
                    "Incomplete continuous sync content evidence"
                );
                for (index, digest) in hashes {
                    anyhow::ensure!(
                        observations.get(*index) == Some(&true),
                        "Content evidence is outside the acknowledged copy set"
                    );
                    crate::sync::three_way::validate_scope(digest)?;
                }
            }
            (Some(2), None) | (_, Some(_)) => {
                anyhow::bail!("Invalid continuous sync content evidence format")
            }
            _ => {}
        }
        Ok(())
    }

    fn operation_counts(&self) -> Result<(u64, u64)> {
        let manifest = self
            .manifest
            .as_ref()
            .context("Continuous sync operation manifest is missing")?;
        Ok((
            u64::try_from(manifest.plan.copies.len())?,
            u64::try_from(manifest.plan.deletes.len())?,
        ))
    }

    fn validate_plan(&self, profile_id: &str, plan: &crate::sync::SyncPlan) -> Result<()> {
        self.validate()?;
        anyhow::ensure!(
            !self.completed,
            "Continuous sync generation already completed"
        );
        let manifest = self
            .manifest
            .as_ref()
            .context("Continuous sync operation manifest is missing")?;
        anyhow::ensure!(
            manifest.profile_id == profile_id && &manifest.plan == plan,
            "Continuous sync operation manifest changed"
        );
        Ok(())
    }

    fn transfer_id(&self, index: usize) -> Result<String> {
        use sha2::{Digest, Sha256};

        let index = u64::try_from(index)?;
        anyhow::ensure!(
            self.copy_count.is_some_and(|count| index < count),
            "Continuous sync copy is outside the authenticated plan"
        );
        let generation = uuid::Uuid::parse_str(&self.generation)?;
        let mut hash = Sha256::new();
        hash.update(b"ghostftp-continuous-transfer-id-v1");
        hash.update(generation.as_bytes());
        hash.update(self.plan_digest.as_bytes());
        hash.update(index.to_be_bytes());
        let digest = hash.finalize();
        let mut bytes = [0; 16];
        bytes.copy_from_slice(&digest[..16]);
        // RFC 9562 custom UUID version 8, RFC variant.
        bytes[6] = (bytes[6] & 0x0f) | 0x80;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        Ok(uuid::Uuid::from_bytes(bytes).to_string())
    }
}

impl ContinuousSyncIntent {
    pub(crate) fn validate_plan(
        &self,
        profile_id: &str,
        plan: &crate::sync::SyncPlan,
    ) -> Result<()> {
        self.record.validate_plan(profile_id, plan)
    }

    pub(crate) fn transfer_id(&self, index: usize) -> Result<String> {
        self.record.transfer_id(index)
    }

    pub(crate) fn requires_content_evidence(&self) -> bool {
        self.record.operation_log == Some(2)
    }

    pub(crate) fn has_verified_copy(&self, index: usize) -> bool {
        self.record
            .copy_hashes
            .as_ref()
            .is_some_and(|hashes| hashes.contains_key(&index))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ContinuousSyncRedo {
    old_digest: Option<String>,
    next: ContinuousSyncRecord,
}

/// Identical serialized fields to the owned redo; avoid cloning its manifest.
#[derive(Serialize)]
struct ContinuousSyncRedoRef<'a> {
    old_digest: Option<String>,
    next: &'a ContinuousSyncRecord,
}

const SYNC_WITNESS_SERVICE: &str = "com.ghostftp.sync-journal-witness.v1";
const MAX_SYNC_ACTIVE_ROWS: usize = 8192;
const MAX_SYNC_ARCHIVE_ROWS: usize = 8192;
const MAX_SYNC_ARCHIVE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SyncBaselineRedo {
    old_digest: Option<String>,
    next_digest: String,
    expected_revision: Option<String>,
    revision: String,
    baseline: String,
}

/// Hash the complete ordered journal and baseline state, including revision
/// and exact inventory payload. The digest lives outside SQLite, in the vault.
/// The current format covers every archive. Legacy formats are only accepted
/// for an exact, non-lossy upgrade of the state they actually protected.
fn sync_journal_digest(conn: &Connection, scope: &str) -> Result<Option<String>> {
    sync_journal_digest_version(conn, scope, 3)
}

fn sync_journal_digest_version(
    conn: &Connection,
    scope: &str,
    version: u8,
) -> Result<Option<String>> {
    use rusqlite::OptionalExtension;
    use sha2::{Digest, Sha256};

    let mut digest = Sha256::new();
    match version {
        1 => digest.update(b"ghostftp-sync-journal-witness-v1"),
        2 => digest.update(b"ghostftp-sync-journal-witness-v2"),
        3 => digest.update(b"ghostftp-sync-journal-witness-v3"),
        _ => anyhow::bail!("Unknown synchronization witness format"),
    }
    digest.update(scope.as_bytes());
    let baseline: Option<(String, String)> = conn
        .query_row(
            "SELECT revision, payload FROM sync_three_way_baseline WHERE scope = ?1",
            [scope],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let has_baseline = baseline.is_some();
    if version == 1 {
        anyhow::ensure!(!has_baseline, "Legacy witness did not protect the baseline");
    } else {
        match baseline {
            Some((revision, payload)) => {
                anyhow::ensure!(
                    uuid::Uuid::parse_str(&revision).is_ok()
                        && payload.len() <= crate::sync::three_way::MAX_BASELINE_BYTES,
                    "Invalid witnessed synchronization baseline"
                );
                digest.update([1]);
                digest.update((revision.len() as u64).to_le_bytes());
                digest.update(revision.as_bytes());
                digest.update((payload.len() as u64).to_le_bytes());
                digest.update(payload.as_bytes());
            }
            None => digest.update([0]),
        }
    }
    let mut count = 0usize;
    for (domain, sql) in [
        (
            "batch",
            "SELECT id, payload, proof, completion_revision, completion_proof
             FROM sync_download_journal WHERE scope = ?1 ORDER BY id",
        ),
        (
            "file",
            "SELECT f.intent_id, f.path, f.prepared_proof, f.transfer_id, f.confirmed_proof
             FROM sync_download_file f JOIN sync_download_journal j ON j.id = f.intent_id
             WHERE j.scope = ?1 ORDER BY f.intent_id, f.path",
        ),
    ] {
        let mut stmt = conn.prepare(sql)?;
        let mut rows = stmt.query([scope])?;
        while let Some(row) = rows.next()? {
            count += 1;
            anyhow::ensure!(
                count <= MAX_SYNC_ACTIVE_ROWS,
                "Synchronization journal capacity reached"
            );
            let values: [Option<String>; 5] = [
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ];
            anyhow::ensure!(
                values.iter().flatten().all(|value| value.len() <= 65536),
                "Oversized synchronization journal record"
            );
            let bytes = serde_json::to_vec(&(domain, values))?;
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
        }
    }
    if version < 3 {
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_download_archive WHERE scope = ?1)",
            [scope],
            |row| row.get(0),
        )?;
        anyhow::ensure!(!exists, "Legacy witness did not protect archives");
        return Ok((has_baseline || count > 0).then(|| format!("{:x}", digest.finalize())));
    }
    let mut stmt = conn.prepare(
        "SELECT id, payload, proof FROM sync_download_archive WHERE scope = ?1 ORDER BY id",
    )?;
    let mut rows = stmt.query([scope])?;
    let mut archived = 0usize;
    while let Some(row) = rows.next()? {
        archived += 1;
        let id: String = row.get(0)?;
        let payload: String = row.get(1)?;
        let proof: String = row.get(2)?;
        anyhow::ensure!(
            archived <= MAX_SYNC_ARCHIVE_ROWS
                && uuid::Uuid::parse_str(&id).is_ok()
                && payload.len() <= MAX_SYNC_ARCHIVE_BYTES
                && proof.len() <= 4096,
            "Invalid or oversized synchronization archive"
        );
        let bytes = serde_json::to_vec(&("archive", id, payload, proof))?;
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(bytes);
    }
    Ok((has_baseline || count > 0 || archived > 0).then(|| format!("{:x}", digest.finalize())))
}

fn sync_snapshot_digest(snapshot: &crate::sync::three_way::Snapshot) -> Result<String> {
    use sha2::{Digest, Sha256};

    crate::sync::three_way::validate_snapshot(snapshot)?;
    let bytes = serde_json::to_vec(snapshot)?;
    anyhow::ensure!(
        bytes.len() <= crate::sync::three_way::MAX_BASELINE_BYTES,
        "Synchronization journal inventory exceeds size limit"
    );
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

/// A persisted per-file sync record — what the source looked like the last time
/// this pair synced it. The reconciler diffs the *current* source against this to
/// catch same-size edits the live size+mtime comparison would miss.
#[derive(Debug, Clone)]
pub struct SyncStateRow {
    pub size: u64,
    pub mtime: i64,
    pub remote_signal: Option<String>,
    pub last_synced_ms: i64,
}

/// A saved command snippet (Plan 11 Phase 4). `body` may contain `{{variable}}`
/// placeholders the UI resolves before inserting into a shell. Serialized to the
/// frontend as-is; `id` is a client-minted UUID.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    pub id: String,
    pub name: String,
    pub body: String,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub use_count: i64,
    #[serde(default)]
    pub created_ms: i64,
    #[serde(default)]
    pub updated_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecoveryPhase {
    Prepared,
    BackupSaved,
    Promoted,
    RollbackPending,
    RolledBack,
    CleanupPending,
}

impl RecoveryPhase {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Prepared => "prepared",
            Self::BackupSaved => "backup_saved",
            Self::Promoted => "promoted",
            Self::RollbackPending => "rollback_pending",
            Self::RolledBack => "rolled_back",
            Self::CleanupPending => "cleanup_pending",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "prepared" => Some(Self::Prepared),
            "backup_saved" => Some(Self::BackupSaved),
            "promoted" => Some(Self::Promoted),
            "rollback_pending" => Some(Self::RollbackPending),
            "rolled_back" => Some(Self::RolledBack),
            "cleanup_pending" => Some(Self::CleanupPending),
            _ => None,
        }
    }

    pub(crate) fn permits(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Prepared, Self::BackupSaved)
                | (Self::BackupSaved, Self::Promoted)
                | (Self::BackupSaved, Self::RollbackPending)
                | (Self::RollbackPending, Self::RolledBack)
                | (Self::Promoted, Self::CleanupPending)
        )
    }
}

/// Owns the recovery lock until the entire protected operation finishes.
/// Explicit unlock also releases a Unix flock when a concurrent fork has
/// temporarily inherited the open file description before exec.
pub(crate) struct RecoveryLock(std::fs::File);

impl Drop for RecoveryLock {
    fn drop(&mut self) {
        if let Err(error) = self.0.unlock() {
            tracing::warn!(%error, "explicit recovery lock release failed");
        }
    }
}

pub struct Db {
    conn: Mutex<Connection>,
    recovery_root: Option<std::path::PathBuf>,
}

/// SQLite is not encryption: keep secrets in the Windows/Linux keyring.
/// Local SQLite data (including filenames, connection IDs and sync state)
/// still needs private permissions. Reject symlinked database and sidecars.
fn secure_local_database_files(path: &Path) -> Result<()> {
    for suffix in ["-wal", "-shm"] {
        let sidecar = std::path::PathBuf::from(format!("{}{suffix}", path.display()));
        match std::fs::symlink_metadata(&sidecar) {
            Ok(meta) => {
                anyhow::ensure!(
                    meta.file_type().is_file(),
                    "SQLite sidecar is not a regular file"
                );
                #[cfg(unix)]
                std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o600))
                    .with_context(|| format!("secure SQLite sidecar {}", sidecar.display()))?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("inspect SQLite sidecar {}", sidecar.display()))
            }
        }
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            anyhow::ensure!(
                meta.file_type().is_file(),
                "SQLite database is not a regular file"
            );
            #[cfg(unix)]
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .with_context(|| format!("secure SQLite database {}", path.display()))?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut options = std::fs::OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            options.mode(0o600);
            match options.open(path) {
                Ok(mut file) => {
                    use std::io::Write;
                    file.flush().context("flush new SQLite database")?;
                    file.sync_all().context("sync new SQLite database")?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let meta = std::fs::symlink_metadata(path)
                        .context("inspect existing SQLite database")?;
                    anyhow::ensure!(
                        meta.file_type().is_file(),
                        "SQLite database is not a regular file"
                    );
                    #[cfg(unix)]
                    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                        .context("secure concurrent SQLite database")?;
                }
                Err(e) => {
                    return Err(e).with_context(|| {
                        format!("create protected SQLite database {}", path.display())
                    })
                }
            }
        }
        Err(e) => {
            return Err(e).with_context(|| format!("inspect SQLite database {}", path.display()))
        }
    }
    Ok(())
}

impl Db {
    /// Open (creating if absent) `ghostftp.db` at `path` and run pending migrations.
    pub fn open(path: &Path) -> Result<Self> {
        secure_local_database_files(path)?;
        let conn = Connection::open(path)
            .with_context(|| format!("open ghostftp.db at {}", path.display()))?;
        conn.busy_timeout(Duration::from_secs(5))
            .context("configure SQLite write contention timeout")?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .context("enable SQLite WAL")?;
        let mode: String = conn
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .context("verify SQLite WAL mode")?;
        anyhow::ensure!(
            mode.eq_ignore_ascii_case("wal"),
            "SQLite WAL mode is unavailable"
        );
        conn.pragma_update(None, "synchronous", "FULL")
            .context("enable durable SQLite commits")?;
        let synchronous: i64 = conn
            .pragma_query_value(None, "synchronous", |row| row.get(0))
            .context("verify SQLite durability mode")?;
        anyhow::ensure!(synchronous >= 2, "SQLite FULL durability is unavailable");
        conn.pragma_update(None, "foreign_keys", "ON")
            .context("enable SQLite foreign keys")?;
        let foreign: i64 = conn
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .context("verify SQLite foreign-key enforcement")?;
        anyhow::ensure!(foreign == 1, "SQLite foreign-key protection is disabled");
        conn.pragma_update(None, "secure_delete", "ON")
            .context("enable SQLite secure delete")?;
        migrate(&conn).context("running ghostftp.db migrations")?;
        let recovery_root = path
            .canonicalize()?
            .parent()
            .context("database has no parent directory")?
            .to_path_buf();
        Ok(Self {
            conn: Mutex::new(conn),
            recovery_root: Some(recovery_root),
        })
    }

    /// Open an in-memory database (tests).
    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        migrate(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            recovery_root: None,
        })
    }

    /// Scope the independent ledger to the canonical application data directory.
    pub(crate) fn recovery_scope(&self) -> Result<String> {
        use sha2::{Digest, Sha256};

        let root = self
            .recovery_root
            .as_ref()
            .context("missing recovery root")?;
        #[cfg(windows)]
        let bytes = root.to_string_lossy().to_uppercase().into_bytes();
        #[cfg(not(windows))]
        let bytes = root.as_os_str().as_encoded_bytes();
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    /// A conservative bootstrap sentinel, independent of SQLite and vault.
    /// It never authorizes recovery; it only prevents reinitialization after
    /// a previously initialized vault disappears. Caller holds recovery_lock.
    pub(crate) fn recovery_vault_initialized(&self, create: bool) -> Result<bool> {
        self.trust_marker(
            "ghostftp.recovery.initialized",
            b"ghostftp-recovery-vault-initialized-v1",
            create,
        )
    }

    /// Independent, non-authorizing witness enrollment sentinel.
    /// Caller holds recovery_lock. Never delete on enrollment failure.
    pub(crate) fn witness_vault_initialized(&self, create: bool) -> Result<bool> {
        self.trust_marker(
            "ghostftp.witness.initialized",
            b"ghostftp-witness-vault-initialized-v1",
            create,
        )
    }

    fn trust_marker(&self, name: &str, marker: &[u8], create: bool) -> Result<bool> {
        use std::io::{Read, Write};

        let root = self
            .recovery_root
            .as_ref()
            .context("missing recovery root")?;
        let path = root.join(name);
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
            options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        match options.open(&path) {
            Ok(file) => {
                let metadata = file.metadata()?;
                anyhow::ensure!(
                    metadata.is_file() && metadata.len() == marker.len() as u64,
                    "invalid recovery initialization marker"
                );
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    anyhow::ensure!(
                        metadata.nlink() == 1 && metadata.mode() & 0o077 == 0,
                        "unsafe recovery initialization marker"
                    );
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                    anyhow::ensure!(
                        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                        "reparse recovery initialization marker"
                    );
                }
                let mut bytes = Vec::new();
                file.take(marker.len() as u64 + 1).read_to_end(&mut bytes)?;
                anyhow::ensure!(bytes == marker, "invalid recovery initialization marker");
                Ok(true)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !create => Ok(false),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                options.write(true).create_new(true);
                #[cfg(unix)]
                options.mode(0o600);
                let mut file = options.open(&path)?;
                file.write_all(marker)?;
                file.sync_all()?;
                #[cfg(unix)]
                std::fs::File::open(root)?.sync_all()?;
                Ok(true)
            }
            Err(error) => Err(error).context("open recovery initialization marker"),
        }
    }

    /// Keep this file open through the entire promotion, including blocking
    /// workers. Never unlink the lock file on release.
    pub(crate) fn recovery_lock(&self) -> Result<RecoveryLock> {
        let root = self
            .recovery_root
            .as_ref()
            .context("missing recovery root")?;
        Self::private_native_lock(&root.join("ghostftp.recovery.lock"))
    }

    /// Independent, lifetime ownership of the desktop transfer engine and
    /// scheduler. Acquire before applying staged restores or opening the DB.
    pub(crate) fn transfer_engine_lock_at(root: &Path) -> Result<RecoveryLock> {
        let root = root
            .canonicalize()
            .context("resolve transfer data directory")?;
        Self::private_native_lock(&root.join("ghostftp.transfer-engine.lock"))
            .context("Could not acquire exclusive Ghost FTP transfer engine ownership")
    }

    fn private_native_lock(path: &Path) -> Result<RecoveryLock> {
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
            options
                .share_mode(3)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let file = options.open(path).context("open recovery lock")?;
        let metadata = file.metadata()?;
        anyhow::ensure!(metadata.is_file(), "recovery lock is not a regular file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            anyhow::ensure!(
                metadata.nlink() == 1 && metadata.mode() & 0o077 == 0,
                "recovery lock has unsafe links or permissions"
            );
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
            anyhow::ensure!(
                metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                "recovery lock is a reparse point"
            );
        }
        file.try_lock()
            .context("another recovery operation is active")?;
        let lock = RecoveryLock(file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let current = std::fs::symlink_metadata(path)?;
            anyhow::ensure!(
                current.is_file()
                    && current.nlink() == 1
                    && current.dev() == metadata.dev()
                    && current.ino() == metadata.ino(),
                "recovery lock entry changed"
            );
        }
        Ok(lock)
    }

    /// SQLite is the authoritative persisted configuration for watched
    /// folder-sync pairs. A missing row means this installation has not yet
    /// imported its older foldersync.json data.
    pub fn folder_sync_config_get(&self) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        match conn.query_row(
            "SELECT payload FROM folder_sync_config WHERE id = 1",
            [],
            |row| row.get(0),
        ) {
            Ok(value) => Ok(Some(value)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(error) => Err(error).context("read SQLite folder sync configuration"),
        }
    }

    /// One transactional, replace-in-place configuration snapshot. Never
    /// truncate a JSON file or write fallback plaintext credentials.
    pub fn folder_sync_config_set(&self, payload: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO folder_sync_config (id, payload, updated_ms)
             VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET
               payload = excluded.payload,
               updated_ms = excluded.updated_ms",
            rusqlite::params![payload, now_ms()],
        )
        .context("commit SQLite folder sync configuration")?;
        Ok(())
    }

    fn continuous_sync_account(&self, pair_id: &str) -> Result<String> {
        use sha2::{Digest, Sha256};

        anyhow::ensure!(!pair_id.is_empty(), "Missing continuous sync pair identity");
        let bytes = serde_json::to_vec(&(
            "ghostftp-continuous-sync-witness-v1",
            self.recovery_scope()?,
            pair_id,
        ))?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    fn continuous_sync_evidence(&self, pair_id: &str, payload: &str) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(
            "ghostftp-continuous-sync-record-v1",
            self.recovery_scope()?,
            pair_id,
            payload,
        ))?)
    }

    fn continuous_sync_digest(&self, pair_id: &str, payload: &str) -> Result<String> {
        use sha2::{Digest, Sha256};

        let mut sink = crate::diff::HashSink(Sha256::new());
        serde_json::to_writer(
            &mut sink,
            &(
                "ghostftp-continuous-sync-record-v1",
                self.recovery_scope()?,
                pair_id,
                payload,
            ),
        )?;
        Ok(format!("{:x}", sink.0.finalize()))
    }

    fn read_continuous_sync_row(
        &self,
        conn: &Connection,
        pair_id: &str,
    ) -> Result<Option<(ContinuousSyncRecord, String)>> {
        use rusqlite::OptionalExtension;

        // Reject oversized fields before copying their contents into Rust.
        // A present but invalid row must never be treated as an absent row.
        let row: Option<(Option<String>, Option<String>)> = conn
            .query_row(
                "SELECT CASE WHEN length(CAST(payload AS BLOB)) <= ?2 THEN payload END,
                        CASE WHEN length(CAST(proof AS BLOB)) <= 4096 THEN proof END
                 FROM continuous_sync_journal WHERE pair_id = ?1",
                rusqlite::params![pair_id, MAX_CONTINUOUS_SYNC_RECORD_BYTES as i64],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let base = row
            .map(|(payload, proof)| self.decode_continuous_sync_record(pair_id, payload, proof))
            .transpose()?;
        match base {
            Some((record, _)) if record.operation_log.is_some() => {
                anyhow::ensure!(
                    self.read_continuous_sync_results(conn, pair_id)?.is_none(),
                    "Unexpected legacy continuous sync result snapshot"
                );
                self.replay_continuous_sync_operations(conn, pair_id, record)
                    .map(Some)
            }
            legacy => self.merge_continuous_sync_results(conn, pair_id, legacy),
        }
    }

    fn decode_continuous_sync_record(
        &self,
        pair_id: &str,
        payload: Option<String>,
        proof: Option<String>,
    ) -> Result<(ContinuousSyncRecord, String)> {
        let payload = payload.context("Oversized or missing continuous sync journal payload")?;
        let proof = proof.context("Oversized or missing continuous sync journal proof")?;
        let digest = self.verify_continuous_sync_payload(pair_id, &payload, &proof)?;
        let record: ContinuousSyncRecord = serde_json::from_str(&payload)?;
        record.validate()?;
        Ok((record, digest))
    }

    fn verify_continuous_sync_payload(
        &self,
        pair_id: &str,
        payload: &str,
        proof: &str,
    ) -> Result<String> {
        use sha2::{Digest, Sha256};
        let evidence = self.continuous_sync_evidence(pair_id, payload)?;
        crate::transfer::verify_sync_journal(&evidence, proof)?;
        Ok(format!("{:x}", Sha256::digest(&evidence)))
    }

    fn read_witnessed_continuous_sync_row(
        &self,
        conn: &Connection,
        pair_id: &str,
    ) -> Result<Option<(ContinuousSyncRecord, String)>> {
        let account = self.continuous_sync_account(pair_id)?;
        let witness = crate::credentials::vault_get_strict(SYNC_WITNESS_SERVICE, &account)?;
        let row = self.read_continuous_sync_row(conn, pair_id)?;
        anyhow::ensure!(
            row.as_ref().map(|(_, digest)| digest) == witness.as_ref(),
            "Continuous sync journal witness mismatch"
        );
        Ok(row)
    }

    fn read_continuous_sync(
        &self,
        conn: &Connection,
        pair_id: &str,
    ) -> Result<Option<ContinuousSyncRecord>> {
        Ok(self
            .read_witnessed_continuous_sync_row(conn, pair_id)?
            .map(|(record, _)| record))
    }

    fn continuous_sync_redo_evidence(&self, pair_id: &str, payload: &str) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(
            "ghostftp-continuous-sync-redo-v1",
            self.recovery_scope()?,
            pair_id,
            payload,
        ))?)
    }

    fn read_continuous_sync_redo(
        &self,
        conn: &Connection,
        pair_id: &str,
    ) -> Result<Option<ContinuousSyncRedo>> {
        use rusqlite::OptionalExtension;

        // Reject oversized fields before copying their contents into Rust.
        // A present but invalid row must never be treated as an absent row.
        let row: Option<(Option<String>, Option<String>)> = conn
            .query_row(
                "SELECT CASE WHEN length(CAST(payload AS BLOB)) <= ?2 THEN payload END,
                        CASE WHEN length(CAST(proof AS BLOB)) <= 4096 THEN proof END
                 FROM continuous_sync_redo WHERE pair_id = ?1",
                rusqlite::params![pair_id, MAX_CONTINUOUS_SYNC_RECORD_BYTES as i64],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        row.map(|(payload, proof)| {
            let payload = payload.context("Oversized or missing continuous sync redo payload")?;
            let proof = proof.context("Oversized or missing continuous sync redo proof")?;
            let evidence = self.continuous_sync_redo_evidence(pair_id, &payload)?;
            crate::transfer::verify_sync_journal(&evidence, &proof)?;
            drop(evidence);
            if let Some(redo) = self.decode_compact_continuous_sync_redo(conn, pair_id, &payload)? {
                return Ok(redo);
            }
            let redo: ContinuousSyncRedo = serde_json::from_str(&payload)?;
            redo.next.validate()?;
            if let Some(old) = &redo.old_digest {
                crate::sync::three_way::validate_scope(old)?;
            }
            Ok(redo)
        })
        .transpose()
    }

    fn prepare_continuous_sync_redo(
        &self,
        conn: &Connection,
        pair_id: &str,
        expected: Option<&ContinuousSyncRecord>,
        next: &ContinuousSyncRecord,
    ) -> Result<()> {
        // The authenticated predecessor and its digest come from the same
        // witnessed read. The caller holds the immediate write transaction.
        let row = self.read_witnessed_continuous_sync_row(conn, pair_id)?;
        anyhow::ensure!(
            row.as_ref().map(|(record, _)| record) == expected,
            "Continuous sync predecessor changed"
        );
        next.validate()?;
        self.validate_continuous_sync_archive_transition(conn, pair_id, row.as_ref(), next, false)?;
        let compact = Self::encode_compact_continuous_sync_redo(row.as_ref(), next)?;
        let old_digest = row.map(|(_, digest)| digest);
        let redo = ContinuousSyncRedoRef { old_digest, next };
        // The first generation can have no predecessor digest. Reserve space
        // for its completion redo, which must include that digest.
        let limit = if next.completed {
            MAX_CONTINUOUS_SYNC_RECORD_BYTES
        } else if next.results == Some(ContinuousSyncResults::default()) {
            MAX_CONTINUOUS_SYNC_RECORD_BYTES - 256
        } else {
            MAX_CONTINUOUS_SYNC_RECORD_BYTES - 128
        };
        // Keep the same full-record size/headroom contract without allocating
        // the full JSON when a compact delta is smaller.
        let compact = match compact {
            Some(payload) => {
                let full_len = continuous_sync_json_len(&redo, limit)
                    .context("Measure continuous sync redo")?;
                (payload.len() < full_len).then_some(payload)
            }
            None => None,
        };
        let payload = match compact {
            Some(payload) => payload,
            None => continuous_sync_json(&redo, limit).context("Serialize continuous sync redo")?,
        };
        let evidence = self.continuous_sync_redo_evidence(pair_id, &payload)?;
        let proof = crate::transfer::seal_sync_journal(&evidence)?;
        conn.execute(
            "INSERT INTO continuous_sync_redo (pair_id, payload, proof) VALUES (?1, ?2, ?3)",
            rusqlite::params![pair_id, payload, proof],
        )?;
        Ok(())
    }

    fn apply_continuous_sync_redo(
        &self,
        conn: &Connection,
        pair_id: &str,
        redo: &ContinuousSyncRedo,
    ) -> Result<()> {
        let previous = self.read_continuous_sync_row(conn, pair_id)?;
        anyhow::ensure!(
            previous.as_ref().map(|(_, digest)| digest) == redo.old_digest.as_ref(),
            "Continuous sync redo predecessor mismatch"
        );
        self.validate_continuous_sync_archive_transition(
            conn,
            pair_id,
            previous.as_ref(),
            &redo.next,
            true,
        )?;
        if let Some((record, digest)) = previous.as_ref() {
            if record.generation != redo.next.generation
                && redo.next.previous_generation_digest.as_ref() == Some(digest)
            {
                self.append_continuous_sync_archive(conn, pair_id, record, digest)?;
            }
        }
        if let Some((record, _)) = previous
            .as_ref()
            .filter(|(record, _)| record.generation == redo.next.generation)
        {
            if record.operation_log.is_some() {
                self.append_continuous_sync_operations(conn, pair_id, record, &redo.next)?;
            } else {
                let payload = continuous_sync_json(&redo.next, MAX_CONTINUOUS_SYNC_RECORD_BYTES)?;
                let evidence = self.continuous_sync_evidence(pair_id, &payload)?;
                let proof = crate::transfer::seal_sync_journal(&evidence)?;
                self.write_continuous_sync_results(conn, pair_id, &redo.next, &proof)?;
            }
        } else {
            let payload = continuous_sync_json(&redo.next, MAX_CONTINUOUS_SYNC_RECORD_BYTES)
                .context("Serialize continuous sync journal")?;
            let evidence = self.continuous_sync_evidence(pair_id, &payload)?;
            let proof = crate::transfer::seal_sync_journal(&evidence)?;
            // Archive and replace the base, and retire its result snapshot, in
            // this same transaction. An interrupted write cannot mix generations.
            conn.execute(
                "DELETE FROM continuous_sync_results WHERE pair_id = ?1",
                [pair_id],
            )?;
            conn.execute(
                "INSERT INTO continuous_sync_journal (pair_id, payload, proof)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(pair_id) DO UPDATE SET payload = excluded.payload, proof = excluded.proof",
                rusqlite::params![pair_id, payload, proof],
            )?;
        }
        anyhow::ensure!(
            self.read_continuous_sync(conn, pair_id)?.as_ref() == Some(&redo.next),
            "Continuous sync journal readback failed"
        );
        let removed = conn.execute(
            "DELETE FROM continuous_sync_redo WHERE pair_id = ?1",
            [pair_id],
        )?;
        anyhow::ensure!(removed == 1, "Continuous sync redo disappeared");
        Ok(())
    }

    // Only the authenticated metadata transition is recovered. A pending
    // generation remains pending: no live execution token is reconstructed.
    fn recover_continuous_sync(&self, pair_id: &str) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let Some(redo) = self.read_continuous_sync_redo(&tx, pair_id)? else {
            return Ok(());
        };
        let account = self.continuous_sync_account(pair_id)?;
        let witness = crate::credentials::vault_get_strict(SYNC_WITNESS_SERVICE, &account)?;
        let next_digest = self.continuous_sync_digest(
            pair_id,
            &continuous_sync_json(&redo.next, MAX_CONTINUOUS_SYNC_RECORD_BYTES)?,
        )?;
        anyhow::ensure!(
            redo.old_digest.as_deref() != Some(next_digest.as_str()),
            "Continuous sync redo is not a transition"
        );
        if witness == redo.old_digest {
            self.read_continuous_sync(&tx, pair_id)?;
            tx.execute(
                "DELETE FROM continuous_sync_redo WHERE pair_id = ?1",
                [pair_id],
            )?;
        } else {
            anyhow::ensure!(
                witness.as_deref() == Some(next_digest.as_str()),
                "Continuous sync redo witness mismatch"
            );
            self.apply_continuous_sync_redo(&tx, pair_id, &redo)?;
        }
        tx.commit()?;
        Ok(())
    }

    fn persist_continuous_sync(
        &self,
        pair_id: &str,
        expected: Option<&ContinuousSyncRecord>,
        next: &ContinuousSyncRecord,
    ) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        self.prepare_continuous_sync_redo(&tx, pair_id, expected, next)?;
        tx.commit()?;
        #[cfg(test)]
        crate::credentials::recovery_test_checkpoint("continuous-sync-redo-before-witness");

        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let redo = self
            .read_continuous_sync_redo(&tx, pair_id)?
            .context("Continuous sync redo was interrupted")?;
        let previous = self.read_witnessed_continuous_sync_row(&tx, pair_id)?;
        anyhow::ensure!(
            &redo.next == next
                && previous.as_ref().map(|(record, _)| record) == expected
                && previous.as_ref().map(|(_, digest)| digest) == redo.old_digest.as_ref(),
            "Continuous sync redo changed"
        );
        // A separate writer could alter archive history between prepare
        // and witness publication. Reject it before advancing the vault.
        self.validate_continuous_sync_archive_transition(
            &tx,
            pair_id,
            previous.as_ref(),
            &redo.next,
            false,
        )?;
        let digest = self.continuous_sync_digest(
            pair_id,
            &continuous_sync_json(next, MAX_CONTINUOUS_SYNC_RECORD_BYTES)?,
        )?;
        let account = self.continuous_sync_account(pair_id)?;
        self.write_sync_witness(&account, &digest)?;
        #[cfg(test)]
        crate::credentials::recovery_test_checkpoint("continuous-sync-witness-before-commit");
        self.apply_continuous_sync_redo(&tx, pair_id, &redo)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn ensure_continuous_sync_idle(&self, pair_id: &str) -> Result<()> {
        self.recover_continuous_sync(pair_id)?;
        let conn = self.conn.lock().unwrap();
        let record = self.read_continuous_sync(&conn, pair_id)?;
        anyhow::ensure!(
            record.as_ref().is_none_or(|record| record.completed),
            "Interrupted folder sync requires recovery review; automatic replay is blocked"
        );
        self.verify_continuous_sync_archive(
            &conn,
            pair_id,
            record
                .as_ref()
                .and_then(|record| record.previous_generation_digest.as_deref()),
            record.as_ref(),
        )
    }

    #[cfg(test)]
    pub(crate) fn begin_continuous_sync(
        &self,
        pair_id: &str,
        plan_digest: &str,
        profile_id: &str,
        plan: &crate::sync::SyncPlan,
    ) -> Result<ContinuousSyncIntent> {
        self.begin_continuous_sync_record(
            pair_id,
            plan_digest,
            u64::try_from(plan.copies.len())?,
            Some(ContinuousSyncManifest {
                profile_id: profile_id.to_string(),
                plan: plan.clone(),
            }),
        )
    }

    pub(crate) fn begin_verified_continuous_sync(
        &self,
        pair_id: &str,
        plan_digest: &str,
        profile_id: &str,
        plan: &crate::sync::SyncPlan,
    ) -> Result<ContinuousSyncIntent> {
        self.begin_continuous_sync_record_with_evidence(
            pair_id,
            plan_digest,
            u64::try_from(plan.copies.len())?,
            Some(ContinuousSyncManifest {
                profile_id: profile_id.to_string(),
                plan: plan.clone(),
            }),
            true,
        )
    }

    #[cfg(test)]
    fn begin_continuous_sync_record(
        &self,
        pair_id: &str,
        plan_digest: &str,
        copy_count: u64,
        manifest: Option<ContinuousSyncManifest>,
    ) -> Result<ContinuousSyncIntent> {
        self.begin_continuous_sync_record_with_evidence(
            pair_id,
            plan_digest,
            copy_count,
            manifest,
            false,
        )
    }

    fn begin_continuous_sync_record_with_evidence(
        &self,
        pair_id: &str,
        plan_digest: &str,
        copy_count: u64,
        manifest: Option<ContinuousSyncManifest>,
        verified: bool,
    ) -> Result<ContinuousSyncIntent> {
        crate::sync::three_way::validate_scope(plan_digest)?;
        anyhow::ensure!(
            !verified || manifest.is_some(),
            "Verified sync requires a manifest"
        );
        self.recover_continuous_sync(pair_id)?;
        let previous = {
            let conn = self.conn.lock().unwrap();
            self.read_witnessed_continuous_sync_row(&conn, pair_id)?
        };
        anyhow::ensure!(
            previous.as_ref().is_none_or(|(record, _)| record.completed),
            "Previous continuous sync journal remains unresolved"
        );
        // Even a boolean JSON array consumes at least five bytes per entry.
        // Bound allocation before creating the observation vector.
        anyhow::ensure!(
            copy_count <= (MAX_CONTINUOUS_SYNC_RECORD_BYTES / 6) as u64,
            "Oversized continuous sync copy inventory"
        );
        let copy_observations = manifest
            .as_ref()
            .map(|_| usize::try_from(copy_count).map(|count| vec![false; count]))
            .transpose()?;
        let record = ContinuousSyncRecord {
            generation: uuid::Uuid::new_v4().to_string(),
            plan_digest: plan_digest.to_string(),
            completed: false,
            copy_count: Some(copy_count),
            results: manifest.as_ref().map(|_| ContinuousSyncResults::default()),
            operation_log: manifest.as_ref().map(|_| if verified { 2 } else { 1 }),
            copy_hashes: verified.then(std::collections::BTreeMap::new),
            manifest,
            copy_observations,
            previous_generation_digest: previous.as_ref().map(|(_, digest)| digest.clone()),
        };
        if verified {
            // Reserve canonical-record space for every future digest before
            // any transfer admission, including map keys and punctuation.
            let initial = continuous_sync_json_len(&record, MAX_CONTINUOUS_SYNC_RECORD_BYTES)?;
            let reserve = usize::try_from(copy_count)?
                .checked_mul(96)
                .context("Continuous sync hash inventory overflow")?;
            anyhow::ensure!(
                initial.saturating_add(reserve).saturating_add(512)
                    <= MAX_CONTINUOUS_SYNC_RECORD_BYTES,
                "Continuous sync content evidence exceeds journal capacity"
            );
        }
        self.persist_continuous_sync(
            pair_id,
            previous.as_ref().map(|(record, _)| record),
            &record,
        )?;
        Ok(ContinuousSyncIntent {
            pair_id: pair_id.to_string(),
            record,
        })
    }

    fn verify_live_continuous_sync(
        &self,
        conn: &Connection,
        intent: &ContinuousSyncIntent,
    ) -> Result<()> {
        anyhow::ensure!(
            !intent.record.completed
                && self
                    .read_continuous_sync_redo(conn, &intent.pair_id)?
                    .is_none()
                && self.read_continuous_sync(conn, &intent.pair_id)?.as_ref()
                    == Some(&intent.record),
            "Continuous sync live intent no longer matches durable evidence"
        );
        Ok(())
    }

    pub(crate) fn verify_continuous_sync_admission(
        &self,
        intent: &ContinuousSyncIntent,
    ) -> Result<()> {
        anyhow::ensure!(
            intent.record.results == Some(ContinuousSyncResults::default()),
            "Continuous sync admission already has operation acknowledgements"
        );
        let conn = self.conn.lock().unwrap();
        self.verify_live_continuous_sync(&conn, intent)
    }

    /// Persist newly observed Done states, including out-of-order completions.
    /// Missing, pending and failed states never become positive observations.
    pub(crate) fn observe_continuous_sync_copies(
        &self,
        intent: &mut ContinuousSyncIntent,
        ids: &[String],
        done: &[bool],
    ) -> Result<()> {
        anyhow::ensure!(
            !intent.requires_content_evidence(),
            "Status alone cannot acknowledge a verified copy"
        );
        let (copies, _) = intent.record.operation_counts()?;
        anyhow::ensure!(
            !intent.record.completed
                && u64::try_from(ids.len())? == copies
                && done.len() == ids.len(),
            "Incomplete continuous sync copy observation set"
        );
        let mut results = intent
            .record
            .results
            .context("Continuous sync acknowledgement state is missing")?;
        let observed = intent
            .record
            .copy_observations
            .as_ref()
            .context("Continuous sync copy observation state is missing")?;
        for (index, id) in ids.iter().enumerate() {
            anyhow::ensure!(
                intent.transfer_id(index)? == *id,
                "Continuous sync copy acknowledgement identity mismatch"
            );
        }
        if !observed.iter().zip(done).any(|(old, new)| !*old && *new) {
            return Ok(());
        }
        let mut record = intent.record.clone();
        let observations = record
            .copy_observations
            .as_mut()
            .context("Continuous sync copy observation state is missing")?;
        for (old, new) in observations.iter_mut().zip(done) {
            *old |= *new;
        }
        results.copies = u64::try_from(observations.iter().filter(|done| **done).count())?;
        record.results = Some(results);
        self.persist_continuous_sync_result_record(intent, record)
    }

    /// Admit matching source and independently read destination digests.
    /// The live executor also rechecks source bytes after the transfer.
    pub(crate) fn observe_verified_continuous_copy(
        &self,
        intent: &mut ContinuousSyncIntent,
        index: usize,
        id: &str,
        source: &str,
        destination: &str,
    ) -> Result<()> {
        crate::sync::three_way::validate_scope(source)?;
        crate::sync::three_way::validate_scope(destination)?;
        anyhow::ensure!(
            intent.requires_content_evidence()
                && !intent.record.completed
                && intent.transfer_id(index)? == id
                && source == destination,
            "Continuous sync copy content evidence mismatch"
        );
        let mut record = intent.record.clone();
        let hashes = record
            .copy_hashes
            .as_mut()
            .context("Missing copy content evidence")?;
        if let Some(previous) = hashes.get(&index) {
            anyhow::ensure!(
                previous == source,
                "Continuous sync content evidence changed"
            );
            return Ok(());
        }
        hashes.insert(index, source.to_string());
        let observations = record
            .copy_observations
            .as_mut()
            .context("Missing copy observations")?;
        let observed = observations
            .get_mut(index)
            .context("Copy evidence outside admitted manifest")?;
        anyhow::ensure!(
            !*observed,
            "Copy was already acknowledged without content evidence"
        );
        *observed = true;
        let results = record.results.as_mut().context("Missing copy results")?;
        results.copies += 1;
        self.persist_continuous_sync_result_record(intent, record)
    }

    /// The live manager must report Done for the entire ordered identity set.
    /// This final check cannot manufacture missing observations.
    pub(crate) fn acknowledge_continuous_sync_copies(
        &self,
        intent: &ContinuousSyncIntent,
        ids: &[String],
    ) -> Result<()> {
        let (copies, _) = intent.record.operation_counts()?;
        anyhow::ensure!(
            u64::try_from(ids.len())? == copies
                && intent
                    .record
                    .results
                    .is_some_and(|results| results.copies == copies)
                && intent
                    .record
                    .copy_observations
                    .as_ref()
                    .is_some_and(|observations| {
                        observations.len() == ids.len() && observations.iter().all(|done| *done)
                    }),
            "Incomplete continuous sync copy acknowledgements"
        );
        for (index, id) in ids.iter().enumerate() {
            anyhow::ensure!(
                intent.transfer_id(index)? == *id,
                "Continuous sync copy acknowledgement identity mismatch"
            );
        }
        let conn = self.conn.lock().unwrap();
        self.verify_live_continuous_sync(&conn, intent)
    }

    fn next_continuous_sync_delete_results(
        intent: &ContinuousSyncIntent,
        index: usize,
    ) -> Result<ContinuousSyncResults> {
        let (copies, deletes) = intent.record.operation_counts()?;
        let results = intent
            .record
            .results
            .context("Continuous sync acknowledgement state is missing")?;
        let index = u64::try_from(index)?;
        anyhow::ensure!(
            !intent.record.completed
                && results.copies == copies
                && results.deletes == index
                && index < deletes,
            "Unexpected continuous sync delete index"
        );
        Ok(results)
    }

    /// Check the exact next destructive operation against the current
    /// authenticated journal before issuing it. This is not a distributed
    /// lock: a remote response can still be ambiguous after admission.
    pub(crate) fn verify_continuous_sync_delete(
        &self,
        intent: &ContinuousSyncIntent,
        index: usize,
    ) -> Result<()> {
        Self::next_continuous_sync_delete_results(intent, index)?;
        let conn = self.conn.lock().unwrap();
        self.verify_live_continuous_sync(&conn, intent)
    }

    /// The caller has just received a successful delete response. Record
    /// only the next manifest index; an interrupted response remains unknown.
    pub(crate) fn acknowledge_continuous_sync_delete(
        &self,
        intent: &mut ContinuousSyncIntent,
        index: usize,
    ) -> Result<()> {
        let mut results = Self::next_continuous_sync_delete_results(intent, index)?;
        results.deletes += 1;
        let record = ContinuousSyncRecord {
            results: Some(results),
            ..intent.record.clone()
        };
        self.persist_continuous_sync_result_record(intent, record)
    }

    fn persist_continuous_sync_result_record(
        &self,
        intent: &mut ContinuousSyncIntent,
        record: ContinuousSyncRecord,
    ) -> Result<()> {
        self.recover_continuous_sync(&intent.pair_id)?;
        self.persist_continuous_sync(&intent.pair_id, Some(&intent.record), &record)?;
        intent.record = record;
        Ok(())
    }

    pub(crate) fn complete_continuous_sync(&self, intent: ContinuousSyncIntent) -> Result<()> {
        self.recover_continuous_sync(&intent.pair_id)?;
        if intent.record.manifest.is_some() {
            let (copies, deletes) = intent.record.operation_counts()?;
            anyhow::ensure!(
                intent.record.results == Some(ContinuousSyncResults { copies, deletes }),
                "Continuous sync operation acknowledgements are incomplete"
            );
        }
        let record = ContinuousSyncRecord {
            completed: true,
            ..intent.record.clone()
        };
        self.persist_continuous_sync(&intent.pair_id, Some(&intent.record), &record)
    }

    /// Load every remembered file for a pair, keyed by relative path.
    pub fn load_sync_state(&self, pair_id: &str) -> Result<HashMap<String, SyncStateRow>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT rel_path, size, mtime, remote_signal, last_synced_ms
               FROM sync_state WHERE pair_id = ?1",
        )?;
        let rows = stmt.query_map([pair_id], |r| {
            // Treat corrupt/legacy negative SQLite sizes as errors, never
            // reinterpret them as impossibly large unsigned files.
            let size: i64 = r.get(1)?;
            let size = u64::try_from(size)
                .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(1, size))?;
            Ok((
                r.get::<_, String>(0)?,
                SyncStateRow {
                    size,
                    mtime: r.get(2)?,
                    remote_signal: r.get(3)?,
                    last_synced_ms: r.get(4)?,
                },
            ))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (k, v) = row?;
            out.insert(k, v);
        }
        Ok(out)
    }

    /// Record (insert or replace) one file's synced state.
    pub fn upsert_sync_state(
        &self,
        pair_id: &str,
        rel_path: &str,
        size: u64,
        mtime: i64,
        remote_signal: Option<&str>,
        last_synced_ms: i64,
    ) -> Result<()> {
        let size = i64::try_from(size).context("sync source file size exceeds SQLite INTEGER")?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO sync_state
                 (pair_id, rel_path, size, mtime, remote_signal, last_synced_ms, state)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'synced')
             ON CONFLICT(pair_id, rel_path) DO UPDATE SET
                 size = excluded.size,
                 mtime = excluded.mtime,
                 remote_signal = excluded.remote_signal,
                 last_synced_ms = excluded.last_synced_ms,
                 state = 'synced'",
            rusqlite::params![
                pair_id,
                rel_path,
                size,
                mtime,
                remote_signal,
                last_synced_ms
            ],
        )?;
        Ok(())
    }

    /// Forget one file (it's gone from the source and has been mirrored away).
    pub fn delete_sync_state(&self, pair_id: &str, rel_path: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM sync_state WHERE pair_id = ?1 AND rel_path = ?2",
            rusqlite::params![pair_id, rel_path],
        )?;
        Ok(())
    }

    /// Replace a pair's entire source snapshot transactionally. A crash,
    /// SQLite I/O failure, or malformed source entry must never leave an
    /// inventory half-updated (or delete a previous row from a failed scan).
    /// Keep the other sync pairs completely untouched.
    pub fn replace_sync_state_snapshot(
        &self,
        pair_id: &str,
        files: &std::collections::BTreeMap<String, crate::scan::ScanEntry>,
        last_synced_ms: i64,
    ) -> Result<()> {
        self.replace_sync_state_snapshot_inner(pair_id, files, last_synced_ms, None)
    }

    pub(crate) fn replace_continuous_sync_state_snapshot(
        &self,
        intent: &ContinuousSyncIntent,
        files: &std::collections::BTreeMap<String, crate::scan::ScanEntry>,
        last_synced_ms: i64,
    ) -> Result<()> {
        let (copies, deletes) = intent.record.operation_counts()?;
        anyhow::ensure!(
            intent.record.results == Some(ContinuousSyncResults { copies, deletes }),
            "Continuous sync operation acknowledgements are incomplete"
        );
        self.replace_sync_state_snapshot_inner(&intent.pair_id, files, last_synced_ms, Some(intent))
    }

    fn replace_sync_state_snapshot_inner(
        &self,
        pair_id: &str,
        files: &std::collections::BTreeMap<String, crate::scan::ScanEntry>,
        last_synced_ms: i64,
        intent: Option<&ContinuousSyncIntent>,
    ) -> Result<()> {
        anyhow::ensure!(!pair_id.is_empty(), "sync pair id cannot be empty");
        // Validate before the first destructive SQL statement. A corrupt
        // source-size conversion must never wrap to a negative SQLite INTEGER.
        for (path, entry) in files {
            anyhow::ensure!(!path.is_empty(), "sync index contains an empty path");
            i64::try_from(entry.size)
                .with_context(|| format!("sync index file size exceeds SQLite INTEGER: {path}"))?;
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("begin atomic SQLite sync inventory snapshot")?;
        if let Some(intent) = intent {
            self.verify_live_continuous_sync(&tx, intent)?;
            // Reject missing or corrupted history before replacing the baseline.
            self.verify_continuous_sync_archive(
                &tx,
                pair_id,
                intent.record.previous_generation_digest.as_deref(),
                Some(&intent.record),
            )?;
        }
        tx.execute("DELETE FROM sync_state WHERE pair_id = ?1", [pair_id])
            .context("replace old sync inventory")?;
        {
            let mut statement = tx.prepare_cached(
                "INSERT INTO sync_state
                     (pair_id, rel_path, size, mtime, remote_signal, last_synced_ms, state)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'synced')",
            )?;
            for (path, entry) in files {
                let size = i64::try_from(entry.size)?;
                statement
                    .execute(rusqlite::params![
                        pair_id,
                        path,
                        size,
                        entry.modified,
                        entry.etag.as_deref(),
                        last_synced_ms
                    ])
                    .with_context(|| format!("write atomic sync inventory entry {path}"))?;
            }
        }
        tx.commit()
            .context("commit atomic SQLite sync inventory snapshot")?;
        Ok(())
    }

    /// Drop a pair's entire index (the pair was deleted).
    pub fn clear_pair(&self, pair_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM sync_state WHERE pair_id = ?1", [pair_id])?;
        Ok(())
    }

    /// Read a content-verified checkpoint without treating a corrupt row as absent.
    pub fn load_three_way_baseline(
        &self,
        scope: &str,
    ) -> Result<Option<crate::sync::three_way::Checkpoint>> {
        use crate::sync::three_way::{validate_scope, Checkpoint, Snapshot, MAX_BASELINE_BYTES};
        use rusqlite::OptionalExtension;
        validate_scope(scope)?;
        self.recover_sync_baseline(scope)?;
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        self.verify_sync_witness(&tx, scope)?;
        let row: Option<(String, String)> = tx
            .query_row(
                "SELECT revision, payload FROM sync_three_way_baseline WHERE scope = ?1",
                [scope],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        row.map(|(revision, payload)| {
            anyhow::ensure!(
                payload.len() <= MAX_BASELINE_BYTES,
                "three-way baseline exceeds size limit"
            );
            let (local, remote): (Snapshot, Snapshot) = serde_json::from_str(&payload)
                .context("corrupt three-way baseline; refusing to discard history")?;
            Checkpoint::new(revision, local, remote)
        })
        .transpose()
    }

    /// Store both sides in one SQLite statement. Only a verified equal pair
    /// can become a checkpoint. Compare-and-swap prevents a stale dry-run
    /// from replacing a newer checkpoint.
    pub fn commit_three_way_baseline(
        &self,
        scope: &str,
        expected_revision: Option<&str>,
        local: crate::sync::three_way::Snapshot,
        remote: crate::sync::three_way::Snapshot,
    ) -> Result<crate::sync::three_way::Checkpoint> {
        use crate::sync::three_way::{validate_scope, Checkpoint, MAX_BASELINE_BYTES};
        validate_scope(scope)?;
        let checkpoint = Checkpoint::new(uuid::Uuid::new_v4().to_string(), local, remote)?;
        let payload = serde_json::to_string(&(&checkpoint.local, &checkpoint.remote))?;
        anyhow::ensure!(
            payload.len() <= MAX_BASELINE_BYTES,
            "three-way baseline exceeds size limit"
        );
        self.recover_sync_baseline(scope)?;
        // Persist the authenticated redo before touching the independent
        // witness. A competing operation may abandon the unarmed redo,
        // but cannot authorize a different baseline.
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        self.verify_sync_witness(&tx, scope)?;
        let old_digest = sync_journal_digest(&tx, scope)?;
        tx.execute_batch("SAVEPOINT sync_baseline_preview")?;
        Self::write_three_way_baseline(
            &tx,
            scope,
            expected_revision,
            &checkpoint.revision,
            &payload,
        )?;
        let next_digest =
            sync_journal_digest(&tx, scope)?.context("Missing next synchronization digest")?;
        tx.execute_batch("ROLLBACK TO sync_baseline_preview; RELEASE sync_baseline_preview")?;
        let redo = SyncBaselineRedo {
            old_digest,
            next_digest,
            expected_revision: expected_revision.map(str::to_string),
            revision: checkpoint.revision.clone(),
            baseline: payload,
        };
        let encoded = serde_json::to_string(&redo)?;
        let proof = crate::transfer::seal_sync_journal(&self.sync_redo_evidence(scope, &encoded)?)?;
        tx.execute(
            "INSERT INTO sync_baseline_redo (scope, payload, proof) VALUES (?1, ?2, ?3)",
            rusqlite::params![scope, encoded, proof],
        )?;
        tx.commit()?;
        #[cfg(test)]
        crate::credentials::recovery_test_checkpoint("sync-redo-before-witness");
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (stored, stored_proof) = Self::read_sync_redo(&tx, scope)?
            .context("Synchronization redo was abandoned; compare again")?;
        anyhow::ensure!(
            stored == encoded && stored_proof == proof,
            "Synchronization redo changed"
        );
        let account = self.sync_witness_account(scope)?;
        anyhow::ensure!(
            crate::credentials::vault_get_strict(SYNC_WITNESS_SERVICE, &account)?
                == redo.old_digest
                && sync_journal_digest(&tx, scope)? == redo.old_digest,
            "Synchronization baseline changed before witness publication"
        );
        self.write_sync_witness(&account, &redo.next_digest)?;
        #[cfg(test)]
        crate::credentials::recovery_test_checkpoint("sync-witness-before-sqlite-commit");
        self.apply_sync_baseline_redo(&tx, scope, &redo)?;
        tx.commit()?;
        Ok(checkpoint)
    }

    fn write_three_way_baseline(
        conn: &Connection,
        scope: &str,
        expected_revision: Option<&str>,
        revision: &str,
        payload: &str,
    ) -> Result<()> {
        let changed = match expected_revision {
            Some(expected) => conn.execute(
                "UPDATE sync_three_way_baseline SET revision = ?2, payload = ?3, updated_ms = ?4
                 WHERE scope = ?1 AND revision = ?5",
                rusqlite::params![scope, revision, payload, now_ms(), expected],
            )?,
            None => conn.execute(
                "INSERT INTO sync_three_way_baseline (scope, revision, payload, updated_ms)
                 VALUES (?1, ?2, ?3, ?4) ON CONFLICT(scope) DO NOTHING",
                rusqlite::params![scope, revision, payload, now_ms()],
            )?,
        };
        anyhow::ensure!(
            changed == 1,
            "three-way baseline changed; create a new preview"
        );
        Ok(())
    }

    fn sync_witness_account(&self, scope: &str) -> Result<String> {
        use sha2::{Digest, Sha256};

        crate::sync::three_way::validate_scope(scope)?;
        let bytes = serde_json::to_vec(&(SYNC_WITNESS_SERVICE, self.recovery_scope()?, scope))?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    fn sync_redo_evidence(&self, scope: &str, payload: &str) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(
            "ghostftp-sync-baseline-redo-v1",
            self.recovery_scope()?,
            scope,
            payload,
        ))?)
    }

    fn read_sync_redo(conn: &Connection, scope: &str) -> Result<Option<(String, String)>> {
        use rusqlite::OptionalExtension;

        Ok(conn
            .query_row(
                "SELECT payload, proof FROM sync_baseline_redo WHERE scope = ?1",
                [scope],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    fn write_sync_witness(&self, account: &str, digest: &str) -> Result<()> {
        crate::credentials::vault_set(SYNC_WITNESS_SERVICE, account, digest)?;
        anyhow::ensure!(
            crate::credentials::vault_get_strict(SYNC_WITNESS_SERVICE, account)?.as_deref()
                == Some(digest),
            "Synchronization witness publication readback failed"
        );
        Ok(())
    }

    fn apply_sync_baseline_redo(
        &self,
        conn: &Connection,
        scope: &str,
        redo: &SyncBaselineRedo,
    ) -> Result<()> {
        anyhow::ensure!(
            sync_journal_digest(conn, scope)? == redo.old_digest,
            "Synchronization redo predecessor mismatch"
        );
        Self::write_three_way_baseline(
            conn,
            scope,
            redo.expected_revision.as_deref(),
            &redo.revision,
            &redo.baseline,
        )?;
        anyhow::ensure!(
            sync_journal_digest(conn, scope)?.as_deref() == Some(redo.next_digest.as_str()),
            "Synchronization redo target mismatch"
        );
        let removed = conn.execute("DELETE FROM sync_baseline_redo WHERE scope = ?1", [scope])?;
        anyhow::ensure!(removed == 1, "Synchronization redo disappeared");
        self.verify_sync_witness(conn, scope)
    }

    // Only metadata is replayed. A prepared-but-unarmed redo may be
    // abandoned when the old state still matches the vault. An armed redo
    // can only move forward to the exact independently witnessed digest.
    fn recover_sync_baseline(&self, scope: &str) -> Result<()> {
        crate::sync::three_way::validate_scope(scope)?;
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let Some((payload, proof)) = Self::read_sync_redo(&tx, scope)? else {
            return Ok(());
        };
        anyhow::ensure!(
            payload.len() <= crate::sync::three_way::MAX_BASELINE_BYTES.saturating_mul(2) + 4096
                && proof.len() <= 4096,
            "Oversized synchronization redo"
        );
        crate::transfer::verify_sync_journal(&self.sync_redo_evidence(scope, &payload)?, &proof)?;
        let redo: SyncBaselineRedo = serde_json::from_str(&payload)?;
        crate::sync::three_way::validate_scope(&redo.next_digest)?;
        anyhow::ensure!(
            redo.old_digest.as_deref() != Some(redo.next_digest.as_str())
                && uuid::Uuid::parse_str(&redo.revision).is_ok()
                && redo.baseline.len() <= crate::sync::three_way::MAX_BASELINE_BYTES,
            "Invalid synchronization redo"
        );
        let account = self.sync_witness_account(scope)?;
        let witnessed = crate::credentials::vault_get_strict(SYNC_WITNESS_SERVICE, &account)?;
        if witnessed == redo.old_digest && sync_journal_digest(&tx, scope)? == redo.old_digest {
            tx.execute("DELETE FROM sync_baseline_redo WHERE scope = ?1", [scope])?;
        } else {
            anyhow::ensure!(
                witnessed.as_deref() == Some(redo.next_digest.as_str()),
                "Synchronization redo does not match the independent witness"
            );
            self.apply_sync_baseline_redo(&tx, scope, &redo)?;
        }
        tx.commit()?;
        Ok(())
    }

    fn verify_sync_witness(&self, conn: &Connection, scope: &str) -> Result<()> {
        anyhow::ensure!(
            Self::read_sync_redo(conn, scope)?.is_none(),
            "Synchronization baseline transaction pending; compare again"
        );
        let account = self.sync_witness_account(scope)?;
        let witnessed = crate::credentials::vault_get_strict(SYNC_WITNESS_SERVICE, &account)?;
        let actual = sync_journal_digest(conn, scope)?;
        if witnessed == actual {
            return Ok(());
        }
        // Never bootstrap a nonempty unwitnessed database. A v1 witness
        // cannot endorse an existing baseline, and v1/v2 cannot endorse
        // archives. Only exact previously protected state may migrate.
        if let (Some(witnessed), Some(actual)) = (&witnessed, &actual) {
            for version in [2, 1] {
                if let Ok(Some(legacy)) = sync_journal_digest_version(conn, scope, version) {
                    if legacy == *witnessed {
                        self.write_sync_witness(&account, actual)?;
                        return Ok(());
                    }
                }
            }
        }
        anyhow::bail!("Synchronization journal witness mismatch; recovery review required")
    }

    // Advance the independent witness before committing SQLite. Interruption
    // in the publication gap fails closed; never restore an old witness.
    fn publish_sync_witness(&self, conn: &Connection, scope: &str) -> Result<()> {
        let account = self.sync_witness_account(scope)?;
        let digest =
            sync_journal_digest(conn, scope)?.context("Missing synchronization journal")?;
        self.write_sync_witness(&account, &digest)?;
        self.verify_sync_witness(conn, scope)?;
        #[cfg(test)]
        crate::credentials::recovery_test_checkpoint("sync-witness-before-sqlite-commit");
        Ok(())
    }

    /// Authenticate retained records on a fresh comparison or after restart.
    /// Evidence never reconstructs an executable intent or permits cleanup.
    /// The independent witness detects deletion and rollback of SQLite rows.
    pub(crate) fn verify_sync_download_journal(&self, scope: &str) -> Result<usize> {
        use crate::sync::three_way::validate_scope;

        validate_scope(scope)?;
        self.recover_sync_baseline(scope)?;
        let db_scope = self.recovery_scope()?;
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        self.verify_sync_witness(&tx, scope)?;
        let mut stmt = tx.prepare(
            "SELECT id, payload, proof, completion_revision, completion_proof
             FROM sync_download_journal WHERE scope = ?1 ORDER BY id",
        )?;
        let mut rows = stmt.query([scope])?;
        let mut pending = 0usize;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let payload: String = row.get(1)?;
            let proof: String = row.get(2)?;
            let completion_revision: Option<String> = row.get(3)?;
            let completion_proof: Option<String> = row.get(4)?;
            anyhow::ensure!(
                payload.len() <= crate::sync::three_way::MAX_BASELINE_BYTES
                    && proof.len() <= 4096
                    && uuid::Uuid::parse_str(&id).is_ok(),
                "Invalid synchronization journal record"
            );
            crate::transfer::verify_sync_journal(payload.as_bytes(), &proof)?;
            let fields: serde_json::Value = serde_json::from_str(&payload)?;
            let fields = fields
                .as_array()
                .context("Invalid synchronization journal payload")?;
            anyhow::ensure!(
                ((fields.len() == 8
                    && fields[0].as_str() == Some("ghostftp-sync-download-intent-v1"))
                    || (fields.len() == 9
                        && fields[0].as_str() == Some("ghostftp-sync-download-intent-v2")))
                    && fields[1].as_str() == Some(db_scope.as_str())
                    && fields[2].as_str() == Some(id.as_str())
                    && fields[3].as_str() == Some(scope),
                "Synchronization journal identity mismatch"
            );
            match (completion_revision, completion_proof) {
                (Some(revision), Some(completion)) => {
                    anyhow::ensure!(
                        uuid::Uuid::parse_str(&revision).is_ok() && completion.len() <= 4096,
                        "Invalid synchronization journal completion"
                    );
                    let receipt = serde_json::to_vec(&(
                        "ghostftp-sync-download-completion-v1",
                        &db_scope,
                        &id,
                        &payload,
                        &proof,
                        &revision,
                    ))?;
                    crate::transfer::verify_sync_journal(&receipt, &completion)?;
                }
                (None, None) => pending += 1,
                _ => anyhow::bail!("Incomplete synchronization journal completion"),
            }
        }
        Ok(pending)
    }

    /// Move only completed batches into authenticated, immutable archives.
    /// Caller holds an immediate SQLite transaction and has verified the
    /// independent witness. Archive publication and active-row removal are
    /// one SQL transaction; no filesystem or remote deletion is performed.
    fn archive_completed_sync_downloads(&self, conn: &Connection, scope: &str) -> Result<()> {
        let archived: usize = conn.query_row(
            "SELECT count(*) FROM sync_download_archive WHERE scope = ?1",
            [scope],
            |row| row.get(0),
        )?;
        let limit = MAX_SYNC_ARCHIVE_ROWS.saturating_sub(archived).min(64);
        if limit == 0 {
            return Ok(());
        }
        let mut stmt = conn.prepare(
            "SELECT id, payload, proof, completion_revision, completion_proof, created_ms
             FROM sync_download_journal WHERE scope = ?1 AND completion_revision IS NOT NULL
             ORDER BY created_ms, id LIMIT ?2",
        )?;
        let batches = stmt
            .query_map(rusqlite::params![scope, limit as i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        for batch in batches {
            let mut stmt = conn.prepare(
                "SELECT path, prepared_proof, transfer_id, confirmed_proof
                 FROM sync_download_file WHERE intent_id = ?1 ORDER BY path",
            )?;
            let files = stmt
                .query_map([&batch.0], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);
            anyhow::ensure!(
                !files.is_empty()
                    && files.len() <= 32
                    && files
                        .iter()
                        .all(|file| file.2.is_some() && file.3.is_some()),
                "Completed synchronization batch lacks file evidence"
            );
            let payload = serde_json::to_string(&(
                "ghostftp-sync-download-archive-v1",
                self.recovery_scope()?,
                scope,
                &batch,
                &files,
            ))?;
            anyhow::ensure!(
                payload.len() <= MAX_SYNC_ARCHIVE_BYTES,
                "Synchronization archive exceeds size limit"
            );
            let proof = crate::transfer::seal_sync_journal(payload.as_bytes())?;
            conn.execute(
                "INSERT INTO sync_download_archive (id, scope, payload, proof)
                 VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![batch.0, scope, payload, proof],
            )?;
            let stored: (String, String) = conn.query_row(
                "SELECT payload, proof FROM sync_download_archive WHERE id = ?1",
                [&batch.0],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            anyhow::ensure!(
                stored.0 == payload && stored.1 == proof,
                "Synchronization archive readback mismatch"
            );
            crate::transfer::verify_sync_journal(stored.0.as_bytes(), &stored.1)?;
            let removed_files = conn.execute(
                "DELETE FROM sync_download_file WHERE intent_id = ?1",
                [&batch.0],
            )?;
            anyhow::ensure!(removed_files == files.len(), "Archive file count mismatch");
            let removed = conn.execute(
                "DELETE FROM sync_download_journal WHERE id = ?1 AND scope = ?2
                 AND completion_revision IS NOT NULL",
                rusqlite::params![batch.0, scope],
            )?;
            anyhow::ensure!(removed == 1, "Archive batch changed");
        }
        Ok(())
    }

    /// Persist authenticated intent before any reviewed transfer is queued.
    /// No recovery admission is issued; interrupted runs need fresh review.
    pub(crate) fn begin_sync_download(
        &self,
        scope: &str,
        reviewed: &crate::sync::three_way::Preview,
        expected: &crate::sync::three_way::Snapshot,
        paths: &[String],
    ) -> Result<SyncDownloadIntent> {
        use crate::sync::three_way::{validate_scope, Decision, Node};
        use rusqlite::OptionalExtension;

        validate_scope(scope)?;
        validate_scope(&reviewed.fingerprint)?;
        self.verify_sync_download_journal(scope)?;
        anyhow::ensure!(
            !paths.is_empty()
                && paths.len() <= 32
                && paths.len() == reviewed.decisions.len()
                && paths.iter().all(|path| {
                    matches!(
                        reviewed.decisions.get(path),
                        Some(Decision::CopyRemoteToLocal | Decision::CopyLocalToRemote)
                    ) && matches!(expected.get(path), Some(Node::File { .. }))
                        && crate::transfer::safe_local_download_leaf(path)
                }),
            "Invalid synchronization journal plan"
        );
        let id = uuid::Uuid::new_v4().to_string();
        let expected_digest = sync_snapshot_digest(expected)?;
        let payload = serde_json::to_string(&(
            "ghostftp-sync-download-intent-v2",
            self.recovery_scope()?,
            &id,
            scope,
            &reviewed.baseline_revision,
            &reviewed.fingerprint,
            &expected_digest,
            paths,
            &reviewed.decisions,
        ))?;
        let proof = crate::transfer::seal_sync_journal(payload.as_bytes())?;
        let files = paths
            .iter()
            .map(|path| {
                Ok((
                    path.clone(),
                    expected.get(path).context("Missing reviewed file")?.clone(),
                ))
            })
            .collect::<Result<std::collections::BTreeMap<_, _>>>()?;
        anyhow::ensure!(files.len() == paths.len(), "Duplicate reviewed file");
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        self.verify_sync_witness(&tx, scope)?;
        let current: Option<String> = tx
            .query_row(
                "SELECT revision FROM sync_three_way_baseline WHERE scope = ?1",
                [scope],
                |row| row.get(0),
            )
            .optional()?;
        anyhow::ensure!(
            current == reviewed.baseline_revision,
            "Synchronization baseline changed; compare again"
        );
        self.archive_completed_sync_downloads(&tx, scope)?;
        // Reserve room for the entire batch before starting any transfer.
        // Count every pending batch's remaining capacity as well.
        let (active, pending): (usize, usize) = tx.query_row(
            "SELECT
                 (SELECT count(*) FROM sync_download_journal WHERE scope = ?1)
                 + (SELECT count(*) FROM sync_download_file f
                    JOIN sync_download_journal j ON j.id = f.intent_id WHERE j.scope = ?1),
                 (SELECT count(*) FROM sync_download_journal
                    WHERE scope = ?1 AND completion_revision IS NULL)",
            [scope],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        anyhow::ensure!(
            active
                .saturating_add(pending.saturating_mul(32))
                .saturating_add(paths.len() + 1)
                <= MAX_SYNC_ACTIVE_ROWS,
            "Synchronization journal capacity reached before transfer"
        );
        tx.execute(
            "INSERT INTO sync_download_journal (id, scope, payload, proof, created_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![id, scope, payload, proof, now_ms()],
        )?;
        self.publish_sync_witness(&tx, scope)?;
        tx.commit()?;
        Ok(SyncDownloadIntent {
            id,
            scope: scope.to_string(),
            baseline_revision: reviewed.baseline_revision.clone(),
            expected_digest,
            files,
            payload,
            proof,
        })
    }

    fn sync_file_evidence(
        &self,
        intent: &SyncDownloadIntent,
        path: &str,
        transfer_id: Option<&str>,
    ) -> Result<Vec<u8>> {
        let node = intent.files.get(path).context("File was not reviewed")?;
        Ok(serde_json::to_vec(&(
            "ghostftp-sync-file-evidence-v1",
            self.recovery_scope()?,
            &intent.id,
            &intent.scope,
            &intent.proof,
            path,
            node,
            transfer_id,
        ))?)
    }

    pub(crate) fn prepare_sync_download_file(
        &self,
        intent: &SyncDownloadIntent,
        path: &str,
    ) -> Result<()> {
        self.record_sync_download_file(intent, path, None)
    }

    /// Authenticate the reviewed content only after independent readback from
    /// both sides matches it. The existing proof already binds the exact node
    /// and transfer ID, so no legacy witness format needs to change.
    pub(crate) fn confirm_sync_download_file(
        &self,
        intent: &SyncDownloadIntent,
        path: &str,
        transfer_id: &str,
        local: &crate::sync::three_way::Node,
        remote: &crate::sync::three_way::Node,
    ) -> Result<()> {
        let expected = intent.files.get(path).context("File was not reviewed")?;
        anyhow::ensure!(
            local == expected && remote == expected,
            "Reviewed file content differs from authenticated intent"
        );
        self.record_sync_download_file(intent, path, Some(transfer_id))
    }

    /// Persist before queue admission, then record the verified transfer ID.
    /// A duplicate preparation or confirmation never authorizes a replay.
    fn record_sync_download_file(
        &self,
        intent: &SyncDownloadIntent,
        path: &str,
        transfer_id: Option<&str>,
    ) -> Result<()> {
        use rusqlite::OptionalExtension;

        self.recover_sync_baseline(&intent.scope)?;
        crate::transfer::verify_sync_journal(intent.payload.as_bytes(), &intent.proof)?;
        let evidence = self.sync_file_evidence(intent, path, transfer_id)?;
        if let Some(id) = transfer_id {
            anyhow::ensure!(uuid::Uuid::parse_str(id).is_ok(), "Invalid transfer ID");
        }
        let proof = crate::transfer::seal_sync_journal(&evidence)?;
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        self.verify_sync_witness(&tx, &intent.scope)?;
        let live: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_download_journal
             WHERE id = ?1 AND scope = ?2 AND payload = ?3 AND proof = ?4
             AND completion_revision IS NULL)",
            rusqlite::params![intent.id, intent.scope, intent.payload, intent.proof],
            |row| row.get(0),
        )?;
        anyhow::ensure!(live, "Synchronization intent is no longer active");
        if let Some(id) = transfer_id {
            let prepared: String = tx
                .query_row(
                    "SELECT prepared_proof FROM sync_download_file
                     WHERE intent_id = ?1 AND path = ?2 AND transfer_id IS NULL",
                    rusqlite::params![intent.id, path],
                    |row| row.get(0),
                )
                .optional()?
                .context("Missing or already confirmed file intent")?;
            crate::transfer::verify_sync_journal(
                &self.sync_file_evidence(intent, path, None)?,
                &prepared,
            )?;
            let changed = tx.execute(
                "UPDATE sync_download_file SET transfer_id = ?1, confirmed_proof = ?2
                 WHERE intent_id = ?3 AND path = ?4 AND transfer_id IS NULL",
                rusqlite::params![id, proof, intent.id, path],
            )?;
            anyhow::ensure!(changed == 1, "File confirmation changed");
        } else {
            tx.execute(
                "INSERT INTO sync_download_file (intent_id, path, prepared_proof)
                 VALUES (?1, ?2, ?3)",
                rusqlite::params![intent.id, path, proof],
            )?;
        }
        self.publish_sync_witness(&tx, &intent.scope)?;
        tx.commit()?;
        Ok(())
    }

    fn verify_sync_file_completion(
        &self,
        conn: &Connection,
        intent: &SyncDownloadIntent,
    ) -> Result<()> {
        for path in intent.files.keys() {
            let (prepared, transfer_id, confirmed): (String, String, String) = conn
                .query_row(
                    "SELECT prepared_proof, transfer_id, confirmed_proof FROM sync_download_file
                 WHERE intent_id = ?1 AND path = ?2 AND transfer_id IS NOT NULL",
                    rusqlite::params![intent.id, path],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .context("Reviewed file completion is missing")?;
            crate::transfer::verify_sync_journal(
                &self.sync_file_evidence(intent, path, None)?,
                &prepared,
            )?;
            crate::transfer::verify_sync_journal(
                &self.sync_file_evidence(intent, path, Some(&transfer_id))?,
                &confirmed,
            )?;
        }
        Ok(())
    }

    /// The baseline and authenticated terminal receipt commit together or
    /// neither does. A stale, missing or tampered intent cannot advance it.
    pub(crate) fn commit_sync_download(
        &self,
        intent: &SyncDownloadIntent,
        local: crate::sync::three_way::Snapshot,
        remote: crate::sync::three_way::Snapshot,
    ) -> Result<crate::sync::three_way::Checkpoint> {
        use crate::sync::three_way::{Checkpoint, MAX_BASELINE_BYTES};

        self.recover_sync_baseline(&intent.scope)?;
        crate::transfer::verify_sync_journal(intent.payload.as_bytes(), &intent.proof)?;
        anyhow::ensure!(
            sync_snapshot_digest(&local)? == intent.expected_digest && local == remote,
            "Synchronization result differs from the authenticated intent"
        );
        let checkpoint = Checkpoint::new(uuid::Uuid::new_v4().to_string(), local, remote)?;
        let payload = serde_json::to_string(&(&checkpoint.local, &checkpoint.remote))?;
        anyhow::ensure!(
            payload.len() <= MAX_BASELINE_BYTES,
            "three-way baseline exceeds size limit"
        );
        let receipt = serde_json::to_vec(&(
            "ghostftp-sync-download-completion-v1",
            self.recovery_scope()?,
            &intent.id,
            &intent.payload,
            &intent.proof,
            &checkpoint.revision,
        ))?;
        let proof = crate::transfer::seal_sync_journal(&receipt)?;
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        self.verify_sync_witness(&tx, &intent.scope)?;
        self.verify_sync_file_completion(&tx, intent)?;
        let changed = tx.execute(
            "UPDATE sync_download_journal SET completion_revision = ?1, completion_proof = ?2
             WHERE id = ?3 AND scope = ?4 AND payload = ?5 AND proof = ?6
             AND completion_revision IS NULL",
            rusqlite::params![
                checkpoint.revision,
                proof,
                intent.id,
                intent.scope,
                intent.payload,
                intent.proof,
            ],
        )?;
        anyhow::ensure!(
            changed == 1,
            "Synchronization journal intent changed or is missing"
        );
        Self::write_three_way_baseline(
            &tx,
            &intent.scope,
            intent.baseline_revision.as_deref(),
            &checkpoint.revision,
            &payload,
        )?;
        self.publish_sync_witness(&tx, &intent.scope)?;
        tx.commit()?;
        Ok(checkpoint)
    }

    // ---- Command snippets (Plan 11 Phase 4) ----

    /// Every snippet, most-used first (ties broken by most-recently-edited).
    /// The palette and panel both consume this ordering directly.
    pub fn list_snippets(&self) -> Result<Vec<Snippet>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, body, folder, use_count, created_ms, updated_ms
               FROM snippets
              ORDER BY use_count DESC, updated_ms DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Snippet {
                id: r.get(0)?,
                name: r.get(1)?,
                body: r.get(2)?,
                folder: r.get(3)?,
                use_count: r.get(4)?,
                created_ms: r.get(5)?,
                updated_ms: r.get(6)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Insert or update a snippet. An update preserves `use_count`/`created_ms`
    /// (they're the snippet's history, not part of the edit) and refreshes
    /// `updated_ms`. Returns the full, re-ordered list so callers stay in sync.
    pub fn upsert_snippet(
        &self,
        id: &str,
        name: &str,
        body: &str,
        folder: Option<&str>,
    ) -> Result<Vec<Snippet>> {
        let now = now_ms();
        {
            let conn = self.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO snippets (id, name, body, folder, use_count, created_ms, updated_ms)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5, ?5)
                 ON CONFLICT(id) DO UPDATE SET
                     name = excluded.name,
                     body = excluded.body,
                     folder = excluded.folder,
                     updated_ms = excluded.updated_ms",
                rusqlite::params![id, name, body, folder, now],
            )?;
        }
        self.list_snippets()
    }

    /// Delete one snippet; returns the surviving list.
    pub fn delete_snippet(&self, id: &str) -> Result<Vec<Snippet>> {
        {
            let conn = self.conn.lock().unwrap();
            conn.execute("DELETE FROM snippets WHERE id = ?1", [id])?;
        }
        self.list_snippets()
    }

    /// Record one use of a snippet (its text was inserted into a shell) so it
    /// floats up the ordering. Returns the re-ordered list.
    pub fn touch_snippet(&self, id: &str) -> Result<Vec<Snippet>> {
        {
            let conn = self.conn.lock().unwrap();
            conn.execute(
                "UPDATE snippets SET use_count = use_count + 1 WHERE id = ?1",
                [id],
            )?;
        }
        self.list_snippets()
    }

    // ---- Keychain manifest (Plan 12 Phase 1) ----

    /// Remember that a `(service, account)` keychain entry exists (idempotent).
    pub fn record_keychain(&self, service: &str, account: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO keychain_manifest (service, account) VALUES (?1, ?2)",
            rusqlite::params![service, account],
        )?;
        Ok(())
    }

    /// Forget a `(service, account)` entry (its secret was cleared).
    pub fn forget_keychain(&self, service: &str, account: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM keychain_manifest WHERE service = ?1 AND account = ?2",
            rusqlite::params![service, account],
        )?;
        Ok(())
    }

    /// Every recorded `(service, account)` — the list of app service-credentials
    /// the backup should pull from the keychain.
    pub fn list_keychain(&self) -> Result<Vec<(String, String)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT service, account FROM keychain_manifest ORDER BY service, account")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    // ---- Settings (Plan 12 Phase 2) ----

    /// Every setting as `key -> raw JSON value`. Seeds the frontend store on boot.
    pub fn settings_get_all(&self) -> Result<HashMap<String, String>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT key, value FROM settings")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = HashMap::new();
        for row in rows {
            let (k, v) = row?;
            out.insert(k, v);
        }
        Ok(out)
    }

    /// One setting's raw JSON value, or `None`. Used by the pre-paint injector
    /// to read theme/accent before the window's first paint.
    pub fn settings_get(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let v = conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get::<_, String>(0)
            })
            .ok();
        Ok(v)
    }

    // Stroga pohrana rasporeda: pogreška čitanja nije nepostojeći zapis.
    pub(crate) fn scheduler_record(&self, key: &str) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub(crate) fn scheduler_compare_and_set(
        &self,
        key: &str,
        expected: Option<&str>,
        next: &str,
    ) -> Result<bool> {
        self.scheduler_compare_and_set_with_receipts(key, expected, next, &[])
    }

    /// The schedule claim and its independent admission receipt must commit
    /// together. A failed receipt insert/update rolls back the claim.
    pub(crate) fn scheduler_compare_and_set_with_receipts(
        &self,
        key: &str,
        expected: Option<&str>,
        next: &str,
        receipts: &[(String, Option<String>, String)],
    ) -> Result<bool> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let now = now_ms();
        let changed = match expected {
            Some(previous) => tx.execute(
                "UPDATE settings SET value = ?2, updated_ms = ?3 WHERE key = ?1 AND value = ?4",
                rusqlite::params![key, next, now, previous],
            )?,
            None => tx.execute(
                "INSERT OR IGNORE INTO settings (key, value, updated_ms) VALUES (?1, ?2, ?3)",
                rusqlite::params![key, next, now],
            )?,
        };
        if changed != 1 {
            return Ok(false);
        }
        for (receipt_key, previous, payload) in receipts {
            let changed = match previous {
                Some(previous) => tx.execute(
                    "UPDATE settings SET value = ?2, updated_ms = ?3 WHERE key = ?1 AND value = ?4",
                    rusqlite::params![receipt_key, payload, now, previous],
                )?,
                None => tx.execute(
                    "INSERT OR IGNORE INTO settings (key, value, updated_ms) VALUES (?1, ?2, ?3)",
                    rusqlite::params![receipt_key, payload, now],
                )?,
            };
            anyhow::ensure!(changed == 1, "Schedule execution receipt conflict");
        }
        tx.commit()?;
        Ok(true)
    }

    /// Upsert one setting (`value` is a raw JSON string).
    pub fn settings_set(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO settings (key, value, updated_ms) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_ms = excluded.updated_ms",
            rusqlite::params![key, value, now_ms()],
        )?;
        Ok(())
    }

    /// Delete one setting row. Used by "reset to default" flows (e.g. clearing a
    /// keyboard-shortcut override so the built-in binding applies again). Removing
    /// the row is what makes "default" distinct from an explicit stored value.
    pub fn settings_delete(&self, key: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM settings WHERE key = ?1", [key])?;
        Ok(())
    }

    // ---- Durable filesystem recovery intents ----

    /// Insert once: an unresolved transaction must not be overwritten by Retry.
    pub(crate) fn download_recovery_begin(
        &self,
        id: &str,
        payload: &str,
        destination_key: &str,
    ) -> Result<()> {
        anyhow::ensure!(
            payload.len() <= 65536,
            "download recovery record exceeds size limit"
        );
        let conn = self.conn.lock().unwrap();
        anyhow::ensure!(
            !destination_key.is_empty(),
            "missing recovery destination key"
        );
        // A legacy record has no reliable reservation key. Preserve it and
        // stop new backup transactions until it can be reviewed.
        let changed = conn.execute(
            "INSERT INTO download_recovery (id, payload, updated_ms, phase, destination_key)
             SELECT ?1, ?2, ?3, 'prepared', ?4
             WHERE NOT EXISTS (
                 SELECT 1 FROM download_recovery WHERE destination_key IS NULL
             )",
            rusqlite::params![id, payload, now_ms(), destination_key],
        )?;
        anyhow::ensure!(changed == 1, "legacy recovery intent requires review");
        Ok(())
    }

    /// Restore an absent, independently authenticated recovery record only.
    /// Caller validates the manifest, phase chain and vault anchor under the
    /// recovery lock. A conflicting ID or destination is never overwritten.
    pub(crate) fn download_recovery_restore_missing(
        &self,
        id: &str,
        phase: RecoveryPhase,
        destination: &str,
        payload: &str,
    ) -> Result<()> {
        anyhow::ensure!(
            !id.is_empty() && !destination.is_empty() && payload.len() <= 65536,
            "invalid redundant recovery record"
        );
        let conn = self.conn.lock().unwrap();
        let changed = conn.execute(
            "INSERT INTO download_recovery (id, payload, updated_ms, phase, destination_key)
             SELECT ?1, ?2, ?3, ?4, ?5
             WHERE NOT EXISTS (
                 SELECT 1 FROM download_recovery WHERE destination_key IS NULL
             )",
            rusqlite::params![id, payload, now_ms(), phase.as_str(), destination],
        )?;
        anyhow::ensure!(changed == 1, "recovery restore requires manual review");
        Ok(())
    }

    /// Compare-and-set used by migration and state-machine tests.
    #[cfg(test)]
    pub(crate) fn download_recovery_transition(
        &self,
        id: &str,
        from: RecoveryPhase,
        to: RecoveryPhase,
    ) -> Result<()> {
        anyhow::ensure!(from.permits(to), "invalid download recovery transition");
        let conn = self.conn.lock().unwrap();
        let changed = conn.execute(
            "UPDATE download_recovery SET phase = ?3, updated_ms = ?4
             WHERE id = ?1 AND phase = ?2",
            rusqlite::params![id, from.as_str(), to.as_str(), now_ms()],
        )?;
        anyhow::ensure!(changed == 1, "download recovery phase changed");
        Ok(())
    }

    /// Confirm the exact live transaction immediately before a filesystem mutation.
    pub(crate) fn download_recovery_check_current(
        &self,
        id: &str,
        phase: RecoveryPhase,
        destination: &str,
        payload: &str,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let matches: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM download_recovery
             WHERE id = ?1 AND phase = ?2 AND destination_key = ?3 AND payload = ?4)",
            rusqlite::params![id, phase.as_str(), destination, payload],
            |row| row.get(0),
        )?;
        anyhow::ensure!(matches, "download recovery state changed");
        Ok(())
    }

    /// Persist the signed phase chain and SQL phase together; reject a changed
    /// reservation, stale phase or replaced envelope.
    pub(crate) fn download_recovery_transition_checked(
        &self,
        id: &str,
        from: RecoveryPhase,
        to: RecoveryPhase,
        destination: &str,
        previous: &str,
        next: &str,
    ) -> Result<()> {
        anyhow::ensure!(from.permits(to), "invalid download recovery transition");
        anyhow::ensure!(
            next.len() <= 65536,
            "download recovery record exceeds size limit"
        );
        let conn = self.conn.lock().unwrap();
        let changed = conn.execute(
            "UPDATE download_recovery SET phase = ?3, updated_ms = ?4, payload = ?7
             WHERE id = ?1 AND phase = ?2 AND destination_key = ?5 AND payload = ?6",
            rusqlite::params![
                id,
                from.as_str(),
                to.as_str(),
                now_ms(),
                destination,
                previous,
                next
            ],
        )?;
        anyhow::ensure!(changed == 1, "download recovery state changed");
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn download_recovery_phase(&self, id: &str) -> Result<String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT phase FROM download_recovery WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .map_err(Into::into)
    }

    /// Prevent a different transfer from knowingly publishing into an
    /// unresolved backup transaction's destination. This is a preflight
    /// check; the unique index separately serializes journal insertion.
    pub(crate) fn download_recovery_check_destination(&self, key: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let pending: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM download_recovery WHERE destination_key = ?1)",
            [key],
            |row| row.get(0),
        )?;
        anyhow::ensure!(!pending, "destination has an unresolved recovery intent");
        Ok(())
    }

    /// Bounded, read-only snapshot for filesystem reconciliation. The phase
    /// is deliberately returned separately from the immutable intent payload.
    pub(crate) fn download_recovery_snapshot(&self) -> Result<Vec<DownloadRecoverySnapshot>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, phase, CASE WHEN length(CAST(payload AS BLOB)) <= 65536
                THEN payload ELSE '' END,
                CASE WHEN length(CAST(destination_key AS BLOB)) <= 65536
                THEN destination_key ELSE NULL END
             FROM download_recovery ORDER BY updated_ms, id LIMIT 129",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(DownloadRecoverySnapshot {
                id: r.get(0)?,
                phase: r.get(1)?,
                payload: r.get(2)?,
                destination_key: r.get(3)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Never use transfer-history pruning for recovery intents.
    pub fn download_recovery_list(&self) -> Result<Vec<(String, String)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt =
            conn.prepare("SELECT id, payload FROM download_recovery ORDER BY updated_ms, id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Only a conclusively finished transaction may remove its intent.
    #[cfg(test)]
    pub fn download_recovery_finish(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let changed = conn.execute(
            "DELETE FROM download_recovery WHERE id = ?1 AND phase = 'cleanup_pending'",
            [id],
        )?;
        anyhow::ensure!(
            changed == 1,
            "download recovery is not ready for completion"
        );
        Ok(())
    }

    pub(crate) fn download_recovery_finish_checked(
        &self,
        id: &str,
        destination: &str,
        payload: &str,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let changed = conn.execute(
            "DELETE FROM download_recovery WHERE id = ?1 AND phase = 'cleanup_pending'
             AND destination_key = ?2 AND payload = ?3",
            rusqlite::params![id, destination, payload],
        )?;
        anyhow::ensure!(
            changed == 1,
            "download recovery is not ready for completion"
        );
        Ok(())
    }

    // ---- Durable transfer ledger (cross-restart recovery) ----

    /// Persist one credential-free transfer snapshot. `payload` is opaque,
    /// versioned JSON owned by TransferManager.
    pub fn transfer_ledger_upsert(&self, id: &str, payload: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let written = conn.execute(
            "INSERT INTO transfer_ledger (id, payload, updated_ms)
             SELECT ?1, ?2, ?3 WHERE NOT EXISTS
                 (SELECT 1 FROM transfer_terminal_journal WHERE id = ?1)
             ON CONFLICT(id) DO UPDATE SET
                 payload = excluded.payload,
                 updated_ms = excluded.updated_ms",
            rusqlite::params![id, payload, now_ms()],
        )?;
        anyhow::ensure!(written == 1, "Unresolved terminal journal evidence");
        Ok(())
    }

    /// Preserve the first terminal intent. A conflicting result must never
    /// replace an unresolved result, even if another writer races this one.
    pub(crate) fn terminal_journal_begin(&self, id: &str, payload: &str) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM transfer_ledger WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?;
        anyhow::ensure!(exists, "Original transfer ledger row is unavailable");
        tx.execute(
            "INSERT INTO transfer_terminal_journal (id, payload, created_ms)
             VALUES (?1, ?2, ?3) ON CONFLICT(id) DO NOTHING",
            rusqlite::params![id, payload, now_ms()],
        )?;
        let existing: String = tx.query_row(
            "SELECT payload FROM transfer_terminal_journal WHERE id = ?1",
            [id],
            |row| row.get(0),
        )?;
        anyhow::ensure!(existing == payload, "Conflicting terminal journal evidence");
        tx.commit()?;
        Ok(())
    }

    /// The terminal snapshot and retirement of its exact journal intent
    /// commit together or neither does. Only called for live process results.
    pub(crate) fn terminal_journal_commit(&self, id: &str, payload: &str) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM transfer_ledger WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?;
        anyhow::ensure!(exists, "Original transfer ledger row is unavailable");
        anyhow::ensure!(
            tx.execute(
                "DELETE FROM transfer_terminal_journal WHERE id = ?1 AND payload = ?2",
                rusqlite::params![id, payload],
            )? == 1,
            "Terminal journal evidence changed"
        );
        tx.execute(
            "INSERT INTO transfer_ledger (id, payload, updated_ms) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET
                 payload = excluded.payload,
                 updated_ms = excluded.updated_ms",
            rusqlite::params![id, payload, now_ms()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn terminal_journal_ids(&self) -> Result<Vec<String>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id FROM transfer_terminal_journal ORDER BY id")?;
        let ids = stmt.query_map([], |row| row.get(0))?;
        ids.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub(crate) fn terminal_journal_contains(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM transfer_terminal_journal WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )
        .map_err(Into::into)
    }

    /// Inject an SQLite write failure without deleting the previous ledger row.
    #[cfg(test)]
    pub(crate) fn set_test_transfer_ledger_write_failure(&self, fail: bool) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        if fail {
            conn.execute_batch(
                "CREATE TEMP TRIGGER fail_transfer_ledger_insert BEFORE INSERT ON transfer_ledger
                 BEGIN SELECT RAISE(ABORT, 'injected ledger write failure'); END;",
            )?;
        } else {
            conn.execute_batch("DROP TRIGGER IF EXISTS fail_transfer_ledger_insert;")?;
        }
        Ok(())
    }

    /// Load every durable transfer snapshot, newest first.
    pub fn transfer_ledger_list(&self) -> Result<Vec<(String, String, i64)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, payload, updated_ms
               FROM transfer_ledger
              ORDER BY updated_ms DESC, id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn transfer_ledger_delete(&self, id: &str) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let pending: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM transfer_terminal_journal WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?;
        anyhow::ensure!(!pending, "Unresolved terminal journal evidence");
        tx.execute("DELETE FROM transfer_ledger WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// Bound local transfer history so long-running clients cannot grow the
    /// ledger indefinitely.
    pub fn transfer_ledger_prune(&self, keep: usize) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id FROM transfer_ledger
              WHERE NOT EXISTS (SELECT 1 FROM transfer_terminal_journal
                                WHERE transfer_terminal_journal.id = transfer_ledger.id)
              ORDER BY updated_ms DESC, id ASC
              LIMIT -1 OFFSET ?1",
        )?;
        let stale: Vec<String> = stmt
            .query_map([keep as i64], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        for id in stale {
            conn.execute(
                "DELETE FROM transfer_ledger WHERE id = ?1
                 AND NOT EXISTS (SELECT 1 FROM transfer_terminal_journal WHERE id = ?1)",
                [id],
            )?;
        }
        Ok(())
    }

    // ---- Environment-value backup (Plan 16 Phase 4, PATH install) ----

    /// Snapshot the prior environment value **once**, before Ghost FTP's first write.
    /// Idempotent: a second call with the same `key` is a no-op, so the stored
    /// value always reflects the true pre-Ghost FTP state across add/remove cycles.
    /// `vtype` is the winreg `RegType` discriminant; `raw_value` is `None` when the
    /// value didn't exist yet.
    pub fn env_backup_set_once(
        &self,
        key: &str,
        raw_value: Option<&str>,
        vtype: u32,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO env_backup (key, raw_value, vtype, backed_up_ms)
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![key, raw_value, vtype, now_ms()],
        )?;
        Ok(())
    }

    /// The backed-up `(raw_value, vtype)` for `key`, or `None` if never captured.
    pub fn env_backup_get(&self, key: &str) -> Result<Option<(Option<String>, u32)>> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(
                "SELECT raw_value, vtype FROM env_backup WHERE key = ?1",
                [key],
                |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)? as u32)),
            )
            .ok();
        Ok(row)
    }

    /// Read only the bounded native recovery record, without loading unrelated
    /// settings or treating SQLite errors as a missing record.
    pub(crate) fn bounded_update_record(
        &self,
        key: &str,
        max_bytes: usize,
    ) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let limit = i64::try_from(max_bytes).context("invalid recovery record limit")?;
        let row = conn.query_row(
            "SELECT CASE WHEN length(CAST(value AS BLOB)) <= ?2 THEN value ELSE NULL END
             FROM settings WHERE key = ?1",
            rusqlite::params![key, limit],
            |row| row.get::<_, Option<String>>(0),
        );
        match row {
            Ok(Some(value)) => Ok(Some(value)),
            Ok(None) => anyhow::bail!("update recovery record exceeds size limit"),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(error) => Err(error).context("read update recovery record"),
        }
    }

    /// Read-only database health check after observing a new installed version.
    /// This does not certify the executable, vault, or installer transaction.
    pub(crate) fn check_update_database_health(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let integrity: String = conn
            .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
            .context("check SQLite after update")?;
        anyhow::ensure!(integrity == "ok", "SQLite integrity check failed");
        Ok(())
    }

    /// Persist the native update intent and check that SQLite is safe to close.
    /// No destructive migration, database replacement or plaintext copy occurs.
    /// A busy external reader or failed integrity check prevents installation.
    pub(crate) fn prepare_for_update(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let integrity: String = conn
            .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
            .context("check SQLite before update")?;
        anyhow::ensure!(integrity == "ok", "SQLite integrity check failed");
        let synchronous: i64 = conn
            .pragma_query_value(None, "synchronous", |row| row.get(0))
            .context("verify update journal durability")?;
        anyhow::ensure!(synchronous >= 2, "SQLite FULL durability is unavailable");
        // Refuse an already-blocked WAL before replacing prior recovery intent.
        // Another process may still race the final checkpoint; if so the new
        // durable record is retained as conservative evidence, not success.
        Self::update_checkpoint(&conn)?;
        conn.execute(
            "INSERT INTO settings (key, value, updated_ms) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_ms = excluded.updated_ms",
            rusqlite::params![key, value, now_ms()],
        )
        .context("record durable update intent")?;
        Self::update_checkpoint(&conn)
    }

    fn update_checkpoint(conn: &Connection) -> Result<()> {
        let (busy, log, checkpointed): (i64, i64, i64) = conn
            .query_row("PRAGMA wal_checkpoint(FULL)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .context("checkpoint SQLite before installation")?;
        anyhow::ensure!(
            busy == 0 && log >= 0 && log == checkpointed,
            "SQLite checkpoint is incomplete; close other Ghost FTP instances"
        );
        Ok(())
    }

    /// Write a consistent, fully-checkpointed snapshot of the database to
    /// `dest` (Plan 12 Phase 4 backup). `VACUUM INTO` folds any WAL into the
    /// copy, so the snapshot reflects all committed data even while the live DB
    /// is open in WAL mode. `dest` must not already exist.
    pub fn snapshot_to(&self, dest: &std::path::Path) -> Result<()> {
        // VACUUM INTO requires a fresh destination. Never delete a prior
        // snapshot (or a user's unrelated file) to make room: a failed VACUUM
        // must not destroy the last verified backup.
        match std::fs::symlink_metadata(dest) {
            Ok(_) => anyhow::bail!("SQLite snapshot destination already exists"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("inspect SQLite snapshot destination"),
        }
        let escaped = dest.to_string_lossy().replace('\'', "''");
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(&format!("VACUUM INTO '{escaped}'"))
            .with_context(|| format!("VACUUM INTO {}", dest.display()))?;
        Ok(())
    }

    // ---- Remote thumbnail cache index (Plan 13 Phase 1) ----

    /// True if a live cache row exists for `key`, bumping its `used_ms` so the LRU
    /// keeps recently-viewed thumbnails. The caller still confirms the `<key>.png`
    /// file is on disk before trusting a `true` (index and files can drift if the
    /// cache dir is cleared out-of-band).
    pub fn thumb_touch(&self, key: &str) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE thumb_cache SET used_ms = ?2 WHERE key = ?1",
            rusqlite::params![key, now_ms()],
        )?;
        Ok(n > 0)
    }

    /// Record a freshly-written thumbnail, then evict least-recently-used rows
    /// until the total cached bytes fall under `budget_bytes`. Returns the `key`s
    /// whose files the caller must delete from disk (the index row is already
    /// gone). The just-inserted row is never evicted — it's the most-recently-used.
    pub fn thumb_record(
        &self,
        key: &str,
        session_id: &str,
        bytes: u64,
        budget_bytes: u64,
    ) -> Result<Vec<String>> {
        anyhow::ensure!(bytes <= budget_bytes, "thumbnail exceeds cache budget");
        let bytes = i64::try_from(bytes).context("thumbnail size exceeds SQLite range")?;
        let now = now_ms();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO thumb_cache (key, session_id, bytes, created_ms, used_ms)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(key) DO UPDATE SET bytes = excluded.bytes, used_ms = excluded.used_ms",
            rusqlite::params![key, session_id, bytes, now],
        )?;

        let total: i64 =
            tx.query_row("SELECT COALESCE(SUM(bytes), 0) FROM thumb_cache", [], |r| {
                r.get(0)
            })?;
        let total = u64::try_from(total).context("negative thumbnail cache total")?;
        if total <= budget_bytes {
            tx.commit()?;
            return Ok(Vec::new());
        }

        // Evict oldest-used first, but never the row we just wrote.
        let mut over = total - budget_bytes;
        let mut evicted = Vec::new();
        let mut stmt = tx.prepare(
            "SELECT key, bytes FROM thumb_cache WHERE key != ?1 ORDER BY used_ms ASC, key ASC",
        )?;
        let victims: Vec<(String, i64)> = stmt
            .query_map([key], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        for (k, b) in victims {
            if over == 0 {
                break;
            }
            tx.execute("DELETE FROM thumb_cache WHERE key = ?1", [&k])?;
            over = over.saturating_sub(u64::try_from(b).context("negative thumbnail size")?);
            evicted.push(k);
        }
        anyhow::ensure!(over == 0, "thumbnail cache budget could not be satisfied");
        tx.commit()?;
        Ok(evicted)
    }

    /// Bounded snapshot in retention order for startup cache reconciliation.
    pub(crate) fn thumb_inventory(&self, limit: u32) -> Result<Vec<(String, i64)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT key, bytes FROM thumb_cache ORDER BY used_ms DESC, key ASC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([i64::from(limit) + 1], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        anyhow::ensure!(
            rows.len() <= limit as usize,
            "thumbnail inventory limit exceeded"
        );
        Ok(rows)
    }

    /// Remove invalid index rows together. The files are disposable cache
    /// artifacts; only delete them after this transaction commits.
    pub(crate) fn thumb_remove_keys(&self, keys: &[String]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare("DELETE FROM thumb_cache WHERE key = ?1")?;
            for key in keys {
                stmt.execute([key])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Drop the index rows for a session's thumbnails, returning their `key`s so
    /// the caller can delete the files. Used when a connection is removed.
    pub fn thumb_clear_session(&self, session_id: &str) -> Result<Vec<String>> {
        let conn = self.conn.lock().unwrap();
        let keys: Vec<String> = {
            let mut stmt = conn.prepare("SELECT key FROM thumb_cache WHERE session_id = ?1")?;
            let rows = stmt
                .query_map([session_id], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        conn.execute(
            "DELETE FROM thumb_cache WHERE session_id = ?1",
            [session_id],
        )?;
        Ok(keys)
    }

    /// Bulk-upsert settings in one transaction (the one-time localStorage import).
    pub fn settings_set_many(&self, entries: &[(String, String)]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let now = now_ms();
        let tx = conn.transaction()?;
        for (k, v) in entries {
            tx.execute(
                "INSERT INTO settings (key, value, updated_ms) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_ms = excluded.updated_ms",
                rusqlite::params![k, v, now],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

/// Apply one migration inside the caller's transaction.
fn apply_migration_step(conn: &Connection, target_version: i64, sql: &str) -> Result<()> {
    conn.execute_batch(sql)
        .with_context(|| format!("apply migration v{target_version}"))?;
    conn.pragma_update(None, "user_version", target_version)
        .with_context(|| format!("mark migration v{target_version}"))?;
    Ok(())
}

/// Test helper for constructing historical schema fixtures.
#[cfg(test)]
fn apply_migration(conn: &Connection, target_version: i64, sql: &str) -> Result<()> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    apply_migration_step(&tx, target_version, sql)?;
    tx.commit()
        .with_context(|| format!("commit migration v{target_version}"))
}

/// Apply all pending migrations atomically. Acquire the write reservation
/// before reading user_version so another process cannot advance the schema
/// between the version check and migration execution.
fn migrate_steps(conn: &Connection, migrations: &[&str]) -> Result<()> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)
        .context("begin atomic schema upgrade")?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    anyhow::ensure!(version >= 0, "SQLite user_version is invalid");
    anyhow::ensure!(
        version <= migrations.len() as i64,
        "SQLite schema is newer than this Ghost FTP build; refusing a downgrade"
    );
    for (i, sql) in migrations.iter().enumerate().skip(version as usize) {
        apply_migration_step(&tx, (i + 1) as i64, sql)?;
    }
    tx.commit().context("commit atomic schema upgrade")
}

/// A failed or interrupted later step must not leave the database at an
/// intermediate schema version that the previous installation cannot open.
fn migrate(conn: &Connection) -> Result<()> {
    migrate_steps(conn, MIGRATIONS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_checkpoint_preserves_user_settings_and_durable_intent() {
        let dir = std::env::temp_dir().join(format!("ghostftp-update-db-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("ghostftp.db");
        {
            let db = Db::open(&path).unwrap();
            db.settings_set("theme", "\"dark\"").unwrap();
            db.prepare_for_update(
                "nativeUpdateAttemptV1",
                r#"{"source":"0.99.91","target":"0.99.92"}"#,
            )
            .unwrap();
        }
        {
            let db = Db::open(&path).unwrap();
            assert_eq!(
                db.settings_get("theme").unwrap().as_deref(),
                Some("\"dark\"")
            );
            assert!(db.settings_get("nativeUpdateAttemptV1").unwrap().is_some());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn blocked_update_checkpoint_preserves_previous_intent() {
        let dir = std::env::temp_dir().join(format!("ghostftp-update-db-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("ghostftp.db");
        {
            let db = Db::open(&path).unwrap();
            let key = "nativeUpdateAttemptV1";
            db.prepare_for_update(key, "prior-intent").unwrap();
            db.conn
                .lock()
                .unwrap()
                .busy_timeout(Duration::ZERO)
                .unwrap();
            let reader = Connection::open(&path).unwrap();
            reader.execute_batch("BEGIN").unwrap();
            let prior: String = reader
                .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(prior, "prior-intent");
            db.settings_set("theme", "\"dark\"").unwrap();
            assert!(db.prepare_for_update(key, "new-intent").is_err());
            assert_eq!(
                db.settings_get(key).unwrap().as_deref(),
                Some("prior-intent")
            );
            reader.execute_batch("ROLLBACK").unwrap();
            db.prepare_for_update(key, "new-intent").unwrap();
            assert_eq!(db.settings_get(key).unwrap().as_deref(), Some("new-intent"));
            assert_eq!(
                db.settings_get("theme").unwrap().as_deref(),
                Some("\"dark\"")
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn update_recovery_record_is_bounded_in_bytes() {
        let db = Db::open_in_memory().unwrap();
        let key = "nativeUpdateAttemptV1";
        assert_eq!(db.bounded_update_record(key, 4).unwrap(), None);
        db.settings_set("unrelated", &"x".repeat(8192)).unwrap();
        db.settings_set(key, "žž").unwrap();
        assert_eq!(
            db.bounded_update_record(key, 4).unwrap().as_deref(),
            Some("žž")
        );
        assert!(db.bounded_update_record(key, 3).is_err());
        db.conn
            .lock()
            .unwrap()
            .execute_batch("DROP TABLE settings")
            .unwrap();
        assert!(db.bounded_update_record(key, 4).is_err());
    }

    #[test]
    fn update_checkpoint_rejects_weakened_durability() {
        let db = Db::open_in_memory().unwrap();
        db.conn
            .lock()
            .unwrap()
            .pragma_update(None, "synchronous", "OFF")
            .unwrap();
        assert!(db
            .prepare_for_update("nativeUpdateAttemptV1", "{}")
            .is_err());
        assert!(db.settings_get("nativeUpdateAttemptV1").unwrap().is_none());
    }

    #[test]
    fn sqlite_folder_sync_config_round_trips_and_preserves_previous_value_on_error() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.folder_sync_config_get().unwrap(), None);
        db.folder_sync_config_set(r#"{"pairs":[]}"#).unwrap();
        assert_eq!(
            db.folder_sync_config_get().unwrap().as_deref(),
            Some(r#"{"pairs":[]}"#)
        );
        db.folder_sync_config_set(r#"{"pairs":[{"id":"a"}]}"#)
            .unwrap();
        assert_eq!(
            db.folder_sync_config_get().unwrap().as_deref(),
            Some(r#"{"pairs":[{"id":"a"}]}"#)
        );
    }

    #[cfg(unix)]
    #[test]
    fn private_sqlite_database_rejects_symlinks_and_insecure_permissions() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("ghostftp-secure-db-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("ghostftp.db");
        {
            let db = Db::open(&path).unwrap();
            db.settings_set("theme", "\"dark\"").unwrap();
        }
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let symlinked = dir.join("link.db");
        symlink(&path, &symlinked).unwrap();
        assert!(secure_local_database_files(&symlinked).is_err());
        let sidecar_db = dir.join("sidecar.db");
        symlink(
            &path,
            std::path::PathBuf::from(format!("{}-wal", sidecar_db.display())),
        )
        .unwrap();
        assert!(secure_local_database_files(&sidecar_db).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn snapshot_never_deletes_existing_backup_or_symlink() {
        let dir = std::env::temp_dir().join(format!(
            "ghostftp-snapshot-preserve-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&dir).unwrap();
        let db = Db::open(&dir.join("live.db")).unwrap();
        db.settings_set("snapshot_test", "\"kept\"").unwrap();

        let existing = dir.join("existing.db");
        std::fs::write(&existing, b"PREVIOUS_VALID_BACKUP").unwrap();
        assert!(db.snapshot_to(&existing).is_err());
        assert_eq!(std::fs::read(&existing).unwrap(), b"PREVIOUS_VALID_BACKUP");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let link = dir.join("snapshot-link.db");
            symlink(&existing, &link).unwrap();
            assert!(db.snapshot_to(&link).is_err());
            assert_eq!(std::fs::read(&existing).unwrap(), b"PREVIOUS_VALID_BACKUP");
            assert!(std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink());
        }

        let fresh = dir.join("fresh.db");
        db.snapshot_to(&fresh).unwrap();
        let snapshot = rusqlite::Connection::open(&fresh).unwrap();
        let saved: String = snapshot
            .query_row(
                "SELECT value FROM settings WHERE key = 'snapshot_test'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(saved, "\"kept\"");
        drop(snapshot);
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sqlite_storage_enables_integrity_pragmas() {
        let dir =
            std::env::temp_dir().join(format!("ghostftp-db-pragmas-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let db = Db::open(&dir.join("ghostftp.db")).unwrap();
        let conn = db.conn.lock().unwrap();
        let secure: i64 = conn
            .query_row("PRAGMA secure_delete", [], |row| row.get(0))
            .unwrap();
        let foreign: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .unwrap();
        let busy_ms: i64 = conn
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .unwrap();
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(secure, 1);
        assert_eq!(foreign, 1);
        assert!(busy_ms >= 5_000);
        assert_eq!(mode, "wal");
        drop(conn);
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn migrates_and_round_trips_sync_state() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.load_sync_state("p1").unwrap().is_empty());

        db.upsert_sync_state("p1", "a/b.txt", 42, 1000, Some("etag-1"), 5000)
            .unwrap();
        db.upsert_sync_state("p1", "c.txt", 7, 2000, None, 5001)
            .unwrap();
        db.upsert_sync_state("p2", "a/b.txt", 99, 3000, None, 5002)
            .unwrap();

        let p1 = db.load_sync_state("p1").unwrap();
        assert_eq!(p1.len(), 2);
        let row = &p1["a/b.txt"];
        assert_eq!(row.size, 42);
        assert_eq!(row.mtime, 1000);
        assert_eq!(row.remote_signal.as_deref(), Some("etag-1"));
        assert_eq!(row.last_synced_ms, 5000);

        // upsert replaces in place
        db.upsert_sync_state("p1", "a/b.txt", 43, 1500, None, 6000)
            .unwrap();
        let p1 = db.load_sync_state("p1").unwrap();
        assert_eq!(p1.len(), 2);
        assert_eq!(p1["a/b.txt"].size, 43);
        assert_eq!(p1["a/b.txt"].remote_signal, None);

        db.delete_sync_state("p1", "a/b.txt").unwrap();
        assert_eq!(db.load_sync_state("p1").unwrap().len(), 1);

        // p2 is untouched by p1 operations
        assert_eq!(db.load_sync_state("p2").unwrap().len(), 1);
        db.clear_pair("p2").unwrap();
        assert!(db.load_sync_state("p2").unwrap().is_empty());
    }

    #[test]
    fn source_snapshot_replaces_one_pair_atomically() {
        use crate::scan::ScanEntry;
        use std::collections::BTreeMap;
        let db = Db::open_in_memory().unwrap();
        db.upsert_sync_state("pair-a", "obsolete.php", 15, 1, None, 100)
            .unwrap();
        db.upsert_sync_state("pair-b", "untouched.js", 22, 2, None, 200)
            .unwrap();
        let mut files = BTreeMap::new();
        files.insert(
            "src/app.php".to_string(),
            ScanEntry {
                absolute: "/work/src/app.php".to_string(),
                size: 41,
                modified: 303,
                etag: Some("etag-new".to_string()),
            },
        );
        db.replace_sync_state_snapshot("pair-a", &files, 500)
            .unwrap();
        let a = db.load_sync_state("pair-a").unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(a["src/app.php"].size, 41);
        assert_eq!(a["src/app.php"].last_synced_ms, 500);
        assert_eq!(a["src/app.php"].remote_signal.as_deref(), Some("etag-new"));
        assert!(!a.contains_key("obsolete.php"));
        assert_eq!(
            db.load_sync_state("pair-b").unwrap()["untouched.js"].size,
            22
        );

        // An unrepresentable source file size is rejected before the DELETE,
        // preserving the last known-good SQLite snapshot.
        files.get_mut("src/app.php").unwrap().size = u64::MAX;
        assert!(db
            .replace_sync_state_snapshot("pair-a", &files, 600)
            .is_err());
        assert_eq!(
            db.load_sync_state("pair-a").unwrap()["src/app.php"].size,
            41
        );

        // Simulate a SQL failure after the DELETE but before INSERT.
        // The transaction must roll back all changes.
        files.get_mut("src/app.php").unwrap().size = 42;
        {
            let conn = db.conn.lock().unwrap();
            conn.execute_batch(
                "CREATE TRIGGER reject_sync_snapshot BEFORE INSERT ON sync_state
                 BEGIN SELECT RAISE(FAIL, 'simulated SQLite write failure'); END;",
            )
            .unwrap();
        }
        assert!(db
            .replace_sync_state_snapshot("pair-a", &files, 700)
            .is_err());
        assert_eq!(
            db.load_sync_state("pair-a").unwrap()["src/app.php"].size,
            41
        );
        assert_eq!(
            db.load_sync_state("pair-b").unwrap()["untouched.js"].size,
            22
        );
    }

    #[test]
    fn sqlite_sync_history_rejects_corrupt_negative_sizes_without_unsigned_wrap() {
        let db = Db::open_in_memory().unwrap();
        db.upsert_sync_state("pair", "a.js", 23, 11, None, 3)
            .unwrap();
        assert!(db
            .upsert_sync_state("pair", "b.js", u64::MAX, 11, None, 3)
            .is_err());
        {
            let conn = db.conn.lock().unwrap();
            conn.execute("UPDATE sync_state SET size = -1 WHERE pair_id = 'pair'", [])
                .unwrap();
        }
        assert!(db.load_sync_state("pair").is_err());
    }

    #[test]
    fn snippets_crud_and_ordering() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.list_snippets().unwrap().is_empty());

        db.upsert_snippet("a", "List sites", "ls {{dir}}", Some("wp"))
            .unwrap();
        let list = db
            .upsert_snippet("b", "Restart nginx", "sudo systemctl restart nginx", None)
            .unwrap();
        assert_eq!(list.len(), 2);

        // Using `a` twice floats it above `b` — use_count is the primary sort key.
        db.touch_snippet("a").unwrap();
        let list = db.touch_snippet("a").unwrap();
        assert_eq!(list[0].id, "a");
        assert_eq!(list[0].use_count, 2);

        // Editing preserves use_count and created_ms, refreshes body.
        let created = list[0].created_ms;
        let list = db
            .upsert_snippet("a", "List a dir", "ls -la {{dir}}", Some("wp"))
            .unwrap();
        let a = list.iter().find(|s| s.id == "a").unwrap();
        assert_eq!(a.use_count, 2, "edit must not reset usage");
        assert_eq!(a.created_ms, created, "edit must not reset created_ms");
        assert_eq!(a.body, "ls -la {{dir}}");
        assert_eq!(a.name, "List a dir");

        let list = db.delete_snippet("b").unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "a");
    }

    #[test]
    fn open_creates_file_and_persists_across_reopen() {
        // Exercises the exact code path startup uses: Db::open on a real path,
        // WAL pragma, migrations, and durability across a reopen.
        let mut path = std::env::temp_dir();
        path.push(format!("ghostftp_db_open_test_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);

        {
            let db = Db::open(&path).unwrap();
            db.upsert_sync_state("p", "f.txt", 1, 2, None, 3).unwrap();
        }
        assert!(path.exists(), "Db::open must create the file");

        // Reopen: migrations don't re-run destructively and data survives.
        let db = Db::open(&path).unwrap();
        let rows = db.load_sync_state("p").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows["f.txt"].size, 1);

        drop(db);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn keychain_manifest_round_trips() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.list_keychain().unwrap().is_empty());

        db.record_keychain("com.ghostftp.credentials", "anthropic-api-key")
            .unwrap();
        // Idempotent: a second record of the same pair is a no-op.
        db.record_keychain("com.ghostftp.credentials", "anthropic-api-key")
            .unwrap();
        db.record_keychain("com.ghostftp.credentials", "openai-api-key")
            .unwrap();
        let list = db.list_keychain().unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.contains(&(
            "com.ghostftp.credentials".to_string(),
            "anthropic-api-key".to_string()
        )));

        db.forget_keychain("com.ghostftp.credentials", "anthropic-api-key")
            .unwrap();
        let list = db.list_keychain().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].1, "openai-api-key");
    }

    #[test]
    fn settings_round_trip_and_bulk_import() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.settings_get_all().unwrap().is_empty());
        assert!(db.settings_get("appTheme").unwrap().is_none());

        db.settings_set("appTheme", "\"dracula\"").unwrap();
        db.settings_set("terminalFontSize", "13").unwrap();
        assert_eq!(
            db.settings_get("appTheme").unwrap().as_deref(),
            Some("\"dracula\"")
        );

        // Upsert replaces in place.
        db.settings_set("appTheme", "\"nord\"").unwrap();
        assert_eq!(
            db.settings_get("appTheme").unwrap().as_deref(),
            Some("\"nord\"")
        );

        // Bulk import merges/overwrites.
        db.settings_set_many(&[
            ("appTheme".into(), "\"tokyo\"".into()),
            ("accentColor".into(), "\"#ff0000\"".into()),
        ])
        .unwrap();
        let all = db.settings_get_all().unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all["appTheme"], "\"tokyo\"");
        assert_eq!(all["accentColor"], "\"#ff0000\"");
        assert_eq!(all["terminalFontSize"], "13");
    }

    #[test]
    fn thumbnail_eviction_failure_rolls_back_insert_and_preserves_old_rows() {
        let db = Db::open_in_memory().unwrap();
        db.thumb_record("old", "session", 60, 100).unwrap();
        {
            let conn = db.conn.lock().unwrap();
            conn.execute_batch(
                "CREATE TRIGGER reject_thumb_delete BEFORE DELETE ON thumb_cache
                 BEGIN SELECT RAISE(ABORT, 'injected eviction failure'); END;",
            )
            .unwrap();
        }
        assert!(db.thumb_record("new", "session", 60, 100).is_err());
        assert!(db.thumb_touch("old").unwrap());
        assert!(!db.thumb_touch("new").unwrap());
        assert!(db.thumb_record("oversize", "session", 101, 100).is_err());
        assert!(!db.thumb_touch("oversize").unwrap());
    }

    #[test]
    fn thumb_cache_touch_record_and_lru_evict() {
        // `used_ms` has millisecond resolution; space the ordered operations out
        // so the LRU tiebreak is deterministic (real views are seconds apart).
        let gap = || std::thread::sleep(std::time::Duration::from_millis(2));
        let db = Db::open_in_memory().unwrap();
        // Nothing cached yet.
        assert!(!db.thumb_touch("k1").unwrap());

        // Budget of 100 bytes. Three 40-byte thumbnails overflow it.
        assert!(db.thumb_record("k1", "s1", 40, 100).unwrap().is_empty());
        gap();
        assert!(db.thumb_record("k2", "s1", 40, 100).unwrap().is_empty());
        gap();

        // Touch k1 so it's more-recently-used than k2 — k2 becomes the LRU victim.
        assert!(db.thumb_touch("k1").unwrap());
        gap();
        let evicted = db.thumb_record("k3", "s1", 40, 100).unwrap();
        assert_eq!(
            evicted,
            vec!["k2".to_string()],
            "least-recently-used is evicted first"
        );
        // The just-written row is never a victim.
        assert!(db.thumb_touch("k3").unwrap());
        assert!(db.thumb_touch("k1").unwrap());
        assert!(!db.thumb_touch("k2").unwrap());

        // Clearing a session returns its surviving keys and empties the index.
        let mut cleared = db.thumb_clear_session("s1").unwrap();
        cleared.sort();
        assert_eq!(cleared, vec!["k1".to_string(), "k3".to_string()]);
        assert!(!db.thumb_touch("k1").unwrap());
    }

    #[test]
    fn recovery_lock_rejects_concurrent_handles_and_releases_on_drop() {
        let root =
            std::env::temp_dir().join(format!("ghostftp-recovery-lock-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let first = Db::open(&root.join("ghostftp.db")).unwrap();
        let second = Db::open(&root.join("ghostftp.db")).unwrap();
        let lock = first.recovery_lock().unwrap();
        assert!(second.recovery_lock().is_err());
        drop(lock);
        assert!(second.recovery_lock().is_ok());
        drop(first);
        drop(second);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn transfer_owner_is_exclusive_but_allows_independent_recovery_transactions() {
        let root =
            std::env::temp_dir().join(format!("ghostftp-transfer-owner-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let owner = Db::transfer_engine_lock_at(&root).unwrap();
        assert!(Db::transfer_engine_lock_at(&root).is_err());
        let db = Db::open(&root.join("ghostftp.db")).unwrap();
        assert!(db.recovery_lock().is_ok());
        drop(owner);
        assert!(Db::transfer_engine_lock_at(&root).is_ok());
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn recovery_lock_releases_even_with_inherited_file_description() {
        let root = std::env::temp_dir().join(format!(
            "ghostftp-recovery-inherited-lock-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let db = Db::open(&root.join("ghostftp.db")).unwrap();
        let lock = db.recovery_lock().unwrap();
        // A duplicated descriptor shares the open file description, just
        // like a descriptor temporarily inherited by a fork before exec.
        let inherited = lock.0.try_clone().unwrap();
        assert!(db.recovery_lock().is_err());
        drop(lock);
        let next = db.recovery_lock().unwrap();
        assert!(db.recovery_lock().is_err());
        drop(inherited);
        assert!(db.recovery_lock().is_err());
        drop(next);
        assert!(db.recovery_lock().is_ok());
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn recovery_lock_released_after_child_process_kill() {
        const CHILD_ROOT: &str = "GHOSTFTP_RECOVERY_LOCK_TEST_ROOT";
        if let Some(root) = std::env::var_os(CHILD_ROOT) {
            let root = std::path::PathBuf::from(root);
            let db = Db::open(&root.join("ghostftp.db")).unwrap();
            let _lock = db.recovery_lock().unwrap();
            let _engine = Db::transfer_engine_lock_at(&root).unwrap();
            std::fs::write(root.join("ready"), b"locked").unwrap();
            std::thread::sleep(Duration::from_secs(30));
            return;
        }
        let root = std::env::temp_dir().join(format!(
            "ghostftp-recovery-process-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let db = Db::open(&root.join("ghostftp.db")).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("recovery_lock_released_after_child_process_kill")
            .env(CHILD_ROOT, &root)
            .spawn()
            .unwrap();
        let mut ready = false;
        for _ in 0..100 {
            if root.join("ready").exists() {
                ready = true;
                break;
            }
            if child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let blocked = db.recovery_lock().is_err();
        let engine_blocked = Db::transfer_engine_lock_at(&root).is_err();
        let killed = child.kill().is_ok();
        let status = child.wait().unwrap();
        assert!(ready && blocked && engine_blocked && killed && !status.success());
        assert!(db.recovery_lock().is_ok());
        assert!(Db::transfer_engine_lock_at(&root).is_ok());
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recovery_restore_missing_never_overwrites_existing_reservations() {
        let db = Db::open_in_memory().unwrap();
        db.download_recovery_restore_missing(
            "id",
            RecoveryPhase::BackupSaved,
            "destination",
            "signed",
        )
        .unwrap();
        assert!(db
            .download_recovery_restore_missing("id", RecoveryPhase::Prepared, "other", "stale",)
            .is_err());
        assert!(db
            .download_recovery_restore_missing(
                "other",
                RecoveryPhase::Prepared,
                "destination",
                "stale",
            )
            .is_err());
        let rows = db.download_recovery_snapshot().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].phase, "backup_saved");
        assert_eq!(rows[0].payload, "signed");
    }

    #[test]
    fn recovery_transition_cas_rejects_replaced_envelopes_and_reservations() {
        let root =
            std::env::temp_dir().join(format!("ghostftp-phase-cas-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let db = Db::open(&root.join("ghostftp.db")).unwrap();
        db.download_recovery_begin("id", "prepared-proof", "destination")
            .unwrap();
        let advance = |destination: &str, previous: &str| {
            db.download_recovery_transition_checked(
                "id",
                RecoveryPhase::Prepared,
                RecoveryPhase::BackupSaved,
                destination,
                previous,
                "backup-proof",
            )
        };
        assert!(db
            .download_recovery_check_current(
                "id",
                RecoveryPhase::Prepared,
                "destination",
                "prepared-proof",
            )
            .is_ok());
        assert!(advance("other", "prepared-proof").is_err());
        assert!(advance("destination", "forged").is_err());
        advance("destination", "prepared-proof").unwrap();
        assert!(db
            .download_recovery_check_current(
                "id",
                RecoveryPhase::Prepared,
                "destination",
                "prepared-proof",
            )
            .is_err());
        assert!(advance("destination", "prepared-proof").is_err());
        let rows = db.download_recovery_snapshot().unwrap();
        assert_eq!(rows[0].phase, "backup_saved");
        assert_eq!(rows[0].payload, "backup-proof");
        assert!(db
            .download_recovery_finish_checked("id", "destination", "backup-proof")
            .is_err());
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn download_recovery_intents_survive_reopen_and_history_pruning() {
        let root =
            std::env::temp_dir().join(format!("ghostftp-recovery-db-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("ghostftp.db");
        {
            let db = Db::open(&path).unwrap();
            db.download_recovery_begin("pending", "original", "destination")
                .unwrap();
            assert!(db
                .download_recovery_begin("pending", "replacement", "other")
                .is_err());
            assert!(db
                .download_recovery_begin("different", "replacement", "destination")
                .is_err());
            assert!(db
                .download_recovery_check_destination("destination")
                .is_err());
            assert!(db.download_recovery_check_destination("other").is_ok());
            assert!(db.download_recovery_finish("pending").is_err());
            assert!(db
                .download_recovery_transition(
                    "pending",
                    RecoveryPhase::Prepared,
                    RecoveryPhase::Promoted,
                )
                .is_err());
            db.download_recovery_transition(
                "pending",
                RecoveryPhase::Prepared,
                RecoveryPhase::BackupSaved,
            )
            .unwrap();
            db.transfer_ledger_upsert("old", "{}").unwrap();
            db.transfer_ledger_prune(0).unwrap();
        }
        {
            let db = Db::open(&path).unwrap();
            assert_eq!(
                db.download_recovery_list().unwrap(),
                vec![("pending".to_string(), "original".to_string())]
            );
            assert_eq!(
                db.download_recovery_phase("pending").unwrap(),
                "backup_saved"
            );
            let snapshot = db.download_recovery_snapshot().unwrap();
            assert_eq!(snapshot.len(), 1);
            assert_eq!(snapshot[0].id, "pending");
            assert_eq!(snapshot[0].phase, "backup_saved");
            assert_eq!(snapshot[0].payload, "original");
            assert_eq!(snapshot[0].destination_key.as_deref(), Some("destination"));
            assert!(db
                .download_recovery_transition(
                    "pending",
                    RecoveryPhase::Prepared,
                    RecoveryPhase::BackupSaved,
                )
                .is_err());
            db.download_recovery_transition(
                "pending",
                RecoveryPhase::BackupSaved,
                RecoveryPhase::Promoted,
            )
            .unwrap();
            db.download_recovery_transition(
                "pending",
                RecoveryPhase::Promoted,
                RecoveryPhase::CleanupPending,
            )
            .unwrap();
            db.download_recovery_finish("pending").unwrap();
            assert!(db.download_recovery_list().unwrap().is_empty());
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recovery_v9_migration_preserves_unknown_phase_and_blocks_new_backup() {
        let conn = Connection::open_in_memory().unwrap();
        for (index, sql) in MIGRATIONS.iter().take(9).enumerate() {
            apply_migration(&conn, (index + 1) as i64, sql).unwrap();
        }
        conn.execute(
            "INSERT INTO download_recovery (id, payload, updated_ms) VALUES ('legacy', 'old', 1)",
            [],
        )
        .unwrap();
        migrate(&conn).unwrap();
        let db = Db {
            conn: Mutex::new(conn),
            recovery_root: None,
        };
        assert_eq!(
            db.download_recovery_phase("legacy").unwrap(),
            "legacy_unknown"
        );
        assert!(db.download_recovery_begin("new", "data", "target").is_err());
        assert!(db.download_recovery_finish("legacy").is_err());
        assert_eq!(
            db.download_recovery_list().unwrap(),
            vec![("legacy".to_string(), "old".to_string())]
        );
    }

    #[test]
    fn recovery_phases_survive_each_database_reopen() {
        let root = std::env::temp_dir().join(format!("ghostftp-phases-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("ghostftp.db");
        for (id, sequence) in [
            (
                "success",
                vec![
                    RecoveryPhase::Prepared,
                    RecoveryPhase::BackupSaved,
                    RecoveryPhase::Promoted,
                    RecoveryPhase::CleanupPending,
                ],
            ),
            (
                "rollback",
                vec![
                    RecoveryPhase::Prepared,
                    RecoveryPhase::BackupSaved,
                    RecoveryPhase::RollbackPending,
                    RecoveryPhase::RolledBack,
                ],
            ),
        ] {
            {
                let db = Db::open(&path).unwrap();
                db.download_recovery_begin(id, "payload", id).unwrap();
            }
            for (i, phase) in sequence.iter().copied().enumerate() {
                let db = Db::open(&path).unwrap();
                assert_eq!(db.download_recovery_phase(id).unwrap(), phase.as_str());
                if let Some(next) = sequence.get(i + 1) {
                    db.download_recovery_transition(id, phase, *next).unwrap();
                }
            }
        }
        let db = Db::open(&path).unwrap();
        assert!(db.download_recovery_finish("rollback").is_err());
        db.download_recovery_finish("success").unwrap();
        assert_eq!(
            db.download_recovery_phase("rollback").unwrap(),
            "rolled_back"
        );
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn transfer_ledger_round_trips_updates_and_prunes() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.transfer_ledger_list().unwrap().is_empty());

        db.transfer_ledger_upsert("a", r#"{"state":"queued"}"#)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        db.transfer_ledger_upsert("b", r#"{"state":"done"}"#)
            .unwrap();

        let rows = db.transfer_ledger_list().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, "b");
        assert_eq!(rows[1].0, "a");

        std::thread::sleep(std::time::Duration::from_millis(2));
        db.transfer_ledger_upsert("a", r#"{"state":"error"}"#)
            .unwrap();
        let rows = db.transfer_ledger_list().unwrap();
        assert_eq!(rows[0].0, "a");
        assert_eq!(rows[0].1, r#"{"state":"error"}"#);

        db.transfer_ledger_prune(1).unwrap();
        let rows = db.transfer_ledger_list().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "a");

        db.transfer_ledger_delete("a").unwrap();
        assert!(db.transfer_ledger_list().unwrap().is_empty());
    }

    #[test]
    fn env_backup_captures_once() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.env_backup_get("windows_user_path").unwrap().is_none());

        // First capture wins and sticks.
        db.env_backup_set_once("windows_user_path", Some("C:\\A;C:\\B"), 2)
            .unwrap();
        // A second capture (after Ghost FTP already modified PATH) must NOT overwrite —
        // the backup has to stay the true pre-Ghost FTP value.
        db.env_backup_set_once(
            "windows_user_path",
            Some("C:\\A;C:\\B;C:\\Ghost FTP\\bin"),
            2,
        )
        .unwrap();

        let (val, vtype) = db.env_backup_get("windows_user_path").unwrap().unwrap();
        assert_eq!(val.as_deref(), Some("C:\\A;C:\\B"));
        assert_eq!(vtype, 2);

        // A NULL prior value (the value didn't exist) round-trips as None.
        db.env_backup_set_once("other_key", None, 1).unwrap();
        let (val, vtype) = db.env_backup_get("other_key").unwrap().unwrap();
        assert_eq!(val, None);
        assert_eq!(vtype, 1);
    }

    #[test]
    fn entire_upgrade_rolls_back_when_later_migration_fails() {
        let conn = Connection::open_in_memory().unwrap();
        apply_migration(
            &conn,
            1,
            "CREATE TABLE preserved (value TEXT NOT NULL);
             INSERT INTO preserved VALUES ('original');",
        )
        .unwrap();
        let broken = [
            "unused historical migration",
            "ALTER TABLE preserved ADD COLUMN added TEXT;
             UPDATE preserved SET value = 'changed';",
            "CREATE TABLE partial (id INTEGER);
             THIS IS INVALID SQL;",
        ];
        assert!(migrate_steps(&conn, &broken).is_err());
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 1);
        let value: String = conn
            .query_row("SELECT value FROM preserved", [], |row| row.get(0))
            .unwrap();
        assert_eq!(value, "original");
        assert!(conn.prepare("SELECT added FROM preserved").is_err());
        assert!(conn.prepare("SELECT id FROM partial").is_err());

        let repaired = [
            "unused historical migration",
            "ALTER TABLE preserved ADD COLUMN added TEXT;",
            "CREATE TABLE completed (id INTEGER);",
        ];
        migrate_steps(&conn, &repaired).unwrap();
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            3
        );
        assert_eq!(
            conn.query_row("SELECT value FROM preserved", [], |row| {
                row.get::<_, String>(0)
            })
            .unwrap(),
            "original"
        );
    }

    #[test]
    fn migration_step_rolls_back_schema_and_version_on_failure() {
        let conn = Connection::open_in_memory().unwrap();

        let error = apply_migration(
            &conn,
            1,
            "CREATE TABLE should_rollback (id INTEGER PRIMARY KEY);
             THIS IS INTENTIONALLY INVALID SQL;",
        )
        .unwrap_err();
        assert!(error.to_string().contains("apply migration v1"));

        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                  WHERE type = 'table' AND name = 'should_rollback'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(exists, 0, "failed migration must roll back its DDL");

        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 0, "failed migration must not advance user_version");

        apply_migration(
            &conn,
            1,
            "CREATE TABLE should_commit (id INTEGER PRIMARY KEY);",
        )
        .unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 1);
    }

    #[test]
    fn migrate_rejects_newer_and_negative_schema_without_modifying_user_data() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE preserved_user_data (value TEXT NOT NULL); INSERT INTO preserved_user_data VALUES ('keep');").unwrap();
        for unsupported in [-1, MIGRATIONS.len() as i64 + 1] {
            conn.pragma_update(None, "user_version", unsupported)
                .unwrap();
            assert!(migrate(&conn).is_err());
            let after: String = conn
                .query_row("SELECT value FROM preserved_user_data", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(after, "keep");
            let version: i64 = conn
                .query_row("PRAGMA user_version", [], |row| row.get(0))
                .unwrap();
            assert_eq!(version, unsupported);
        }
    }

    #[test]
    fn terminal_journal_rejects_conflicts_and_commits_atomically() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.terminal_journal_begin("missing", "terminal").is_err());
        db.transfer_ledger_upsert("a", "active").unwrap();
        db.transfer_ledger_upsert("b", "unrelated").unwrap();
        db.terminal_journal_begin("a", "terminal").unwrap();
        db.terminal_journal_begin("a", "terminal").unwrap();
        assert!(db.terminal_journal_begin("a", "conflict").is_err());
        assert!(db.terminal_journal_commit("a", "conflict").is_err());
        assert!(db.transfer_ledger_upsert("a", "stale").is_err());
        assert!(db.transfer_ledger_delete("a").is_err());
        db.transfer_ledger_prune(0).unwrap();
        let before = db.transfer_ledger_list().unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].1, "active");
        db.set_test_transfer_ledger_write_failure(true).unwrap();
        assert!(db.terminal_journal_commit("a", "terminal").is_err());
        assert_eq!(db.transfer_ledger_list().unwrap(), before);
        assert_eq!(db.terminal_journal_ids().unwrap(), vec!["a".to_string()]);
        db.set_test_transfer_ledger_write_failure(false).unwrap();
        db.terminal_journal_commit("a", "terminal").unwrap();
        assert!(!db.terminal_journal_contains("a").unwrap());
        assert_eq!(db.transfer_ledger_list().unwrap()[0].1, "terminal");
        assert!(db.terminal_journal_commit("a", "terminal").is_err());
    }

    #[test]
    fn continuous_sync_verified_copy_evidence_survives_armed_redo_and_archive() {
        use crate::sync::{SyncDirection, SyncFile, SyncPlan, SyncReason, SyncStrategy};
        use sha2::{Digest, Sha256};

        let root = std::env::temp_dir().join(format!(
            "ghostftp-continuous-content-{}",
            uuid::Uuid::new_v4()
        ));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let path = root.join("ghostftp.db");
        let plan = SyncPlan {
            direction: SyncDirection::LocalToRemote,
            strategy: SyncStrategy::Additive,
            local_root: "/local".into(),
            remote_root: "/remote".into(),
            copies: vec![SyncFile {
                relative: "data.txt".into(),
                source_path: "/local/data.txt".into(),
                destination_path: "/remote/data.txt".into(),
                size: 3,
                reason: SyncReason::Missing,
            }],
            deletes: Vec::new(),
            total_bytes: 3,
            inventory_fingerprint: String::new(),
            preview_session_id: None,
        };
        let pair = "verified-copy";
        let db = Db::open(&path).unwrap();

        // Simulate an existing v21 generation before the additive migration.
        let mut legacy = db
            .begin_continuous_sync("legacy-copy", &"a".repeat(64), "profile", &plan)
            .unwrap();
        let legacy_id = legacy.transfer_id(0).unwrap();
        db.observe_continuous_sync_copies(&mut legacy, &[legacy_id], &[true])
            .unwrap();
        db.complete_continuous_sync(legacy).unwrap();
        let legacy_record = {
            let conn = db.conn.lock().unwrap();
            let record = db
                .read_witnessed_continuous_sync_row(&conn, "legacy-copy")
                .unwrap()
                .unwrap();
            conn.execute(
                "ALTER TABLE continuous_sync_operations DROP COLUMN content_sha256",
                [],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 21).unwrap();
            record
        };
        drop(db);
        let db = Db::open(&path).unwrap();
        {
            let conn = db.conn.lock().unwrap();
            assert_eq!(
                db.read_witnessed_continuous_sync_row(&conn, "legacy-copy")
                    .unwrap()
                    .unwrap(),
                legacy_record
            );
        }

        let mut intent = db
            .begin_verified_continuous_sync(pair, &"b".repeat(64), "profile", &plan)
            .unwrap();
        let id = intent.transfer_id(0).unwrap();
        let digest = format!("{:x}", Sha256::digest(b"abc"));
        let wrong = format!("{:x}", Sha256::digest(b"xyz"));
        assert!(db
            .observe_continuous_sync_copies(&mut intent, std::slice::from_ref(&id), &[true])
            .is_err());
        assert!(db
            .observe_verified_continuous_copy(&mut intent, 0, &id, &digest, &wrong)
            .is_err());
        assert!(db
            .observe_verified_continuous_copy(&mut intent, 0, "wrong-id", &digest, &digest)
            .is_err());
        assert!(!intent.has_verified_copy(0));
        assert!(db
            .acknowledge_continuous_sync_copies(&intent, std::slice::from_ref(&id))
            .is_err());

        // Arm a compact content-evidence redo, then restart before SQLite apply.
        let mut next = intent.record.clone();
        next.copy_hashes.as_mut().unwrap().insert(0, digest.clone());
        next.copy_observations.as_mut().unwrap()[0] = true;
        next.results.as_mut().unwrap().copies = 1;
        let generation = next.generation.clone();
        let base_payload: String = {
            let conn = db.conn.lock().unwrap();
            let base = conn
                .query_row(
                    "SELECT payload FROM continuous_sync_journal WHERE pair_id = ?1",
                    [pair],
                    |row| row.get(0),
                )
                .unwrap();
            db.prepare_continuous_sync_redo(&conn, pair, Some(&intent.record), &next)
                .unwrap();
            let payload: String = conn
                .query_row(
                    "SELECT payload FROM continuous_sync_redo WHERE pair_id = ?1",
                    [pair],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(payload.starts_with("{\"compact_v1\":"));
            assert!(payload.contains(&digest));
            assert!(!payload.contains("/remote/data.txt"));
            base
        };
        let payload = continuous_sync_json(&next, MAX_CONTINUOUS_SYNC_RECORD_BYTES).unwrap();
        let witness = db.continuous_sync_digest(pair, &payload).unwrap();
        db.write_sync_witness(&db.continuous_sync_account(pair).unwrap(), &witness)
            .unwrap();
        drop(db);

        let db = Db::open(&path).unwrap();
        db.recover_continuous_sync(pair).unwrap();
        db.recover_continuous_sync(pair).unwrap();
        {
            let mut conn = db.conn.lock().unwrap();
            let recovered = db
                .read_witnessed_continuous_sync_row(&conn, pair)
                .unwrap()
                .unwrap();
            assert_eq!(recovered, (next.clone(), witness));
            let original: String = conn
                .query_row(
                    "SELECT payload FROM continuous_sync_journal WHERE pair_id = ?1",
                    [pair],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(original, base_payload);
            let stored: String = conn
                .query_row(
                    "SELECT content_sha256 FROM continuous_sync_operations
                     WHERE pair_id = ?1 AND generation = ?2 AND kind = 0 AND op_index = 0",
                    rusqlite::params![pair, generation],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(stored, digest);
            let tx = conn.transaction().unwrap();
            tx.execute(
                "UPDATE continuous_sync_operations SET content_sha256 = ?1 WHERE pair_id = ?2",
                rusqlite::params![wrong, pair],
            )
            .unwrap();
            assert!(db.read_continuous_sync(&tx, pair).is_err());
            tx.rollback().unwrap();
            let tx = conn.transaction().unwrap();
            tx.execute(
                "UPDATE continuous_sync_operations SET content_sha256 = NULL WHERE pair_id = ?1",
                [pair],
            )
            .unwrap();
            assert!(db.read_continuous_sync(&tx, pair).is_err());
            tx.rollback().unwrap();
        }

        // Test-only token reconstruction; production never resumes an
        // interrupted executor from a deserialized live intent.
        let mut intent = ContinuousSyncIntent {
            pair_id: pair.into(),
            record: next,
        };
        db.observe_verified_continuous_copy(&mut intent, 0, &id, &digest, &digest)
            .unwrap();
        assert!(db
            .observe_verified_continuous_copy(&mut intent, 0, &id, &wrong, &wrong)
            .is_err());
        db.acknowledge_continuous_sync_copies(&intent, &[id])
            .unwrap();
        db.complete_continuous_sync(intent).unwrap();
        let active = db
            .begin_verified_continuous_sync(pair, &"c".repeat(64), "profile", &plan)
            .unwrap();
        {
            let mut conn = db.conn.lock().unwrap();
            let head = active.record.previous_generation_digest.as_deref();
            db.verify_continuous_sync_archive(&conn, pair, head, Some(&active.record))
                .unwrap();
            let tx = conn.transaction().unwrap();
            tx.execute(
                "UPDATE continuous_sync_operations SET content_sha256 = ?1
                 WHERE pair_id = ?2 AND generation = ?3 AND kind = 0",
                rusqlite::params![wrong, pair, generation],
            )
            .unwrap();
            assert!(db
                .verify_continuous_sync_archive(&tx, pair, head, Some(&active.record))
                .is_err());
            tx.rollback().unwrap();
        }
        drop(db);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn continuous_sync_manifest_binds_plan_and_profile_across_reopen() {
        use crate::remotefs::FileKind;
        use crate::sync::{
            SyncDelete, SyncDirection, SyncFile, SyncPlan, SyncReason, SyncStrategy,
        };

        let root = std::env::temp_dir().join(format!(
            "ghostftp-continuous-manifest-{}",
            uuid::Uuid::new_v4()
        ));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let path = root.join("ghostftp.db");
        let mut plan = SyncPlan {
            direction: SyncDirection::LocalToRemote,
            strategy: SyncStrategy::Mirror,
            local_root: "/local".into(),
            remote_root: "/remote".into(),
            copies: vec![SyncFile {
                relative: "data.txt".into(),
                source_path: "/local/data.txt".into(),
                destination_path: "/remote/data.txt".into(),
                size: 3,
                reason: SyncReason::Missing,
            }],
            deletes: vec![SyncDelete {
                relative: "obsolete.txt".into(),
                path: "/remote/obsolete.txt".into(),
                kind: FileKind::File,
                size: 2,
                modified: 123,
                etag: Some("reviewed".into()),
            }],
            total_bytes: 3,
            inventory_fingerprint: String::new(),
            preview_session_id: None,
        };
        let mut second_copy = plan.copies[0].clone();
        second_copy.relative = "second.txt".into();
        second_copy.source_path = "/local/second.txt".into();
        second_copy.destination_path = "/remote/second.txt".into();
        plan.copies.push(second_copy);
        plan.total_bytes = 6;
        let db = Db::open(&path).unwrap();
        let mut intent = db
            .begin_continuous_sync("pair", &"a".repeat(64), "profile", &plan)
            .unwrap();
        intent.validate_plan("profile", &plan).unwrap();
        db.verify_continuous_sync_admission(&intent).unwrap();
        db.upsert_sync_state("pair", "previous.txt", 1, 1, None, 1)
            .unwrap();
        let empty = std::collections::BTreeMap::new();
        assert!(db
            .replace_continuous_sync_state_snapshot(&intent, &empty, 2)
            .is_err());
        assert_eq!(db.load_sync_state("pair").unwrap().len(), 1);
        assert!(intent.validate_plan("other", &plan).is_err());
        let mut changed = plan.clone();
        changed.copies[0].destination_path = "/remote/other.txt".into();
        assert!(intent.validate_plan("profile", &changed).is_err());
        let mut changed_delete = plan.clone();
        changed_delete.deletes[0].etag = Some("different".into());
        assert!(intent.validate_plan("profile", &changed_delete).is_err());
        let id = intent.transfer_id(0).unwrap();
        let second = intent.transfer_id(1).unwrap();
        let ids = vec![id.clone(), second.clone()];
        assert!(db
            .observe_continuous_sync_copies(&mut intent, &ids, &[true])
            .is_err());
        assert!(db
            .observe_continuous_sync_copies(
                &mut intent,
                &[second.clone(), id.clone()],
                &[true, true],
            )
            .is_err());
        // Exercise both witness outcomes for a compact redo independently
        // of the ordinary live copy-observation path below.
        let compact_pair = "compact-pair";
        let compact_intent = db
            .begin_continuous_sync(compact_pair, &"a".repeat(64), "profile", &plan)
            .unwrap();
        let mut compact_next = compact_intent.record.clone();
        compact_next.copy_observations = Some(vec![false, true]);
        compact_next.results = Some(ContinuousSyncResults {
            copies: 1,
            deletes: 0,
        });
        for armed in [false, true] {
            {
                let mut conn = db.conn.lock().unwrap();
                let tx = conn
                    .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                    .unwrap();
                db.prepare_continuous_sync_redo(
                    &tx,
                    compact_pair,
                    Some(&compact_intent.record),
                    &compact_next,
                )
                .unwrap();
                let payload: String = tx
                    .query_row(
                        "SELECT payload FROM continuous_sync_redo WHERE pair_id = ?1",
                        [compact_pair],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert!(payload.starts_with("{\"compact_v1\":"));
                let redo = db
                    .read_continuous_sync_redo(&tx, compact_pair)
                    .unwrap()
                    .unwrap();
                assert_eq!(redo.next, compact_next);
                assert!(payload.len() < serde_json::to_string(&redo).unwrap().len());
                for invalid_indices in ["[1,1]", "[2]"] {
                    let invalid = payload.replace("[1]", invalid_indices);
                    assert_ne!(invalid, payload);
                    assert!(db
                        .decode_compact_continuous_sync_redo(&tx, compact_pair, &invalid)
                        .is_err());
                }
                tx.commit().unwrap();
            }
            if armed {
                let digest = db
                    .continuous_sync_digest(
                        compact_pair,
                        &serde_json::to_string(&compact_next).unwrap(),
                    )
                    .unwrap();
                db.write_sync_witness(&db.continuous_sync_account(compact_pair).unwrap(), &digest)
                    .unwrap();
            }
            db.recover_continuous_sync(compact_pair).unwrap();
            db.recover_continuous_sync(compact_pair).unwrap();
            let conn = db.conn.lock().unwrap();
            assert!(db
                .read_continuous_sync_redo(&conn, compact_pair)
                .unwrap()
                .is_none());
            let expected = if armed {
                &compact_next
            } else {
                &compact_intent.record
            };
            assert_eq!(
                db.read_continuous_sync(&conn, compact_pair)
                    .unwrap()
                    .as_ref(),
                Some(expected)
            );
        }
        let base_payload: String = db
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT payload FROM continuous_sync_journal WHERE pair_id = 'pair'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        db.observe_continuous_sync_copies(&mut intent, &ids, &[false, true])
            .unwrap();
        {
            let mut conn = db.conn.lock().unwrap();
            let tx = conn.transaction().unwrap();
            let unchanged: String = tx
                .query_row(
                    "SELECT payload FROM continuous_sync_journal WHERE pair_id = 'pair'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(base_payload, unchanged);
            assert!(db
                .read_continuous_sync_results(&tx, "pair")
                .unwrap()
                .is_none());
            let operation: (i64, i64, String) = tx
                .query_row(
                    "SELECT kind, op_index, proof FROM continuous_sync_operations
                     WHERE pair_id = 'pair'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!((operation.0, operation.1), (0, 1));
            assert!(!operation.2.contains("/remote/data.txt"));
            tx.execute(
                "DELETE FROM continuous_sync_operations WHERE pair_id = 'pair'",
                [],
            )
            .unwrap();
            assert!(db.read_continuous_sync(&tx, "pair").is_err());
            tx.rollback().unwrap();
            let tx = conn.transaction().unwrap();
            tx.execute(
                "UPDATE continuous_sync_operations SET proof = 'tampered' WHERE pair_id = 'pair'",
                [],
            )
            .unwrap();
            assert!(db.read_continuous_sync(&tx, "pair").is_err());
            tx.rollback().unwrap();
        }
        assert!(db.verify_continuous_sync_admission(&intent).is_err());
        {
            let mut conn = db.conn.lock().unwrap();
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .unwrap();
            let mut changed_plan = intent.record.clone();
            changed_plan.manifest.as_mut().unwrap().plan = changed.clone();
            let mut changed_profile = intent.record.clone();
            changed_profile.manifest.as_mut().unwrap().profile_id = "other".into();
            let mut changed_digest = intent.record.clone();
            changed_digest.plan_digest = "b".repeat(64);
            let mut downgraded = intent.record.clone();
            downgraded.operation_log = None;
            let mut regressed = intent.record.clone();
            regressed.copy_observations = Some(vec![false, false]);
            regressed.results = Some(ContinuousSyncResults::default());
            let mut swapped = intent.record.clone();
            swapped.copy_observations = Some(vec![true, false]);
            let mut synthesized = intent.record.clone();
            synthesized.copy_observations = Some(vec![true, true]);
            synthesized.results = Some(ContinuousSyncResults {
                copies: 2,
                deletes: 1,
            });
            synthesized.completed = true;
            for invalid in [
                changed_plan,
                changed_profile,
                changed_digest,
                downgraded,
                regressed,
                swapped,
                synthesized,
            ] {
                invalid.validate().unwrap();
                assert!(db
                    .prepare_continuous_sync_redo(
                        &tx,
                        &intent.pair_id,
                        Some(&intent.record),
                        &invalid,
                    )
                    .is_err());
                assert!(db
                    .read_continuous_sync_redo(&tx, &intent.pair_id)
                    .unwrap()
                    .is_none());
            }
            assert_eq!(
                db.read_continuous_sync(&tx, &intent.pair_id)
                    .unwrap()
                    .as_ref(),
                Some(&intent.record)
            );
            tx.rollback().unwrap();
        }
        drop(db);

        let db = Db::open(&path).unwrap();
        assert!(db.ensure_continuous_sync_idle("pair").is_err());
        {
            let conn = db.conn.lock().unwrap();
            let record = db.read_continuous_sync(&conn, "pair").unwrap().unwrap();
            record.validate_plan("profile", &plan).unwrap();
            assert!(record.validate_plan("profile", &changed).is_err());
            assert_eq!(record.transfer_id(0).unwrap(), id);
            assert_eq!(record.copy_observations, Some(vec![false, true]));
            assert_eq!(
                record.results,
                Some(ContinuousSyncResults {
                    copies: 1,
                    deletes: 0,
                })
            );
            assert!(record.validate_plan("profile", &changed_delete).is_err());
        }
        assert!(db.verify_continuous_sync_delete(&intent, 0).is_err());
        assert!(db
            .acknowledge_continuous_sync_delete(&mut intent, 0)
            .is_err());
        assert!(db.acknowledge_continuous_sync_copies(&intent, &[]).is_err());
        assert!(db
            .acknowledge_continuous_sync_copies(&intent, &["wrong".into()])
            .is_err());
        db.observe_continuous_sync_copies(&mut intent, &ids, &[false, false])
            .unwrap();
        assert_eq!(intent.record.copy_observations, Some(vec![false, true]));
        assert!(db
            .acknowledge_continuous_sync_copies(&intent, &ids)
            .is_err());
        db.observe_continuous_sync_copies(&mut intent, &ids, &[true, true])
            .unwrap();
        assert!(db
            .acknowledge_continuous_sync_copies(&intent, &[second.clone(), id.clone()])
            .is_err());
        db.acknowledge_continuous_sync_copies(&intent, &ids)
            .unwrap();
        assert!(db.verify_continuous_sync_admission(&intent).is_err());
        assert!(db
            .replace_continuous_sync_state_snapshot(&intent, &empty, 2)
            .is_err());
        assert_eq!(db.load_sync_state("pair").unwrap().len(), 1);
        drop(db);

        let db = Db::open(&path).unwrap();
        {
            let conn = db.conn.lock().unwrap();
            let record = db.read_continuous_sync(&conn, "pair").unwrap().unwrap();
            assert_eq!(record.copy_observations, Some(vec![true, true]));
            assert_eq!(
                record.results,
                Some(ContinuousSyncResults {
                    copies: 2,
                    deletes: 0,
                })
            );
        }
        assert!(db.verify_continuous_sync_delete(&intent, 1).is_err());
        assert!(db
            .acknowledge_continuous_sync_delete(&mut intent, 1)
            .is_err());
        db.verify_continuous_sync_delete(&intent, 0).unwrap();
        let stale = ContinuousSyncIntent {
            pair_id: intent.pair_id.clone(),
            record: intent.record.clone(),
        };
        db.acknowledge_continuous_sync_delete(&mut intent, 0)
            .unwrap();
        assert!(db.verify_continuous_sync_delete(&stale, 0).is_err());
        assert!(db.verify_continuous_sync_delete(&intent, 0).is_err());
        {
            let mut conn = db.conn.lock().unwrap();
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .unwrap();
            assert!(db
                .prepare_continuous_sync_redo(
                    &tx,
                    &intent.pair_id,
                    Some(&stale.record),
                    &intent.record,
                )
                .is_err());
            assert!(db
                .read_continuous_sync_redo(&tx, &intent.pair_id)
                .unwrap()
                .is_none());
            assert_eq!(
                db.read_continuous_sync(&tx, &intent.pair_id)
                    .unwrap()
                    .as_ref(),
                Some(&intent.record)
            );
            tx.rollback().unwrap();
        }
        assert!(db
            .acknowledge_continuous_sync_delete(&mut intent, 0)
            .is_err());
        db.replace_continuous_sync_state_snapshot(&intent, &empty, 2)
            .unwrap();
        assert!(db.load_sync_state("pair").unwrap().is_empty());
        let completed_generation = intent.record.generation.clone();
        db.complete_continuous_sync(intent).unwrap();
        drop(db);

        let db = Db::open(&path).unwrap();
        db.ensure_continuous_sync_idle("pair").unwrap();
        let pending = db
            .begin_continuous_sync("pair", &"a".repeat(64), "profile", &plan)
            .unwrap();
        {
            let mut conn = db.conn.lock().unwrap();
            let tx = conn.transaction().unwrap();
            let count: u64 = tx
                .query_row(
                    "SELECT count(*) FROM continuous_sync_operations
                     WHERE pair_id = 'pair' AND generation = ?1",
                    [&completed_generation],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 4);
            let seed: String = tx
                .query_row(
                    "SELECT payload FROM continuous_sync_operation_seeds
                     WHERE pair_id = 'pair' AND generation = ?1",
                    [&completed_generation],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(seed, base_payload);
            let head = pending.record.previous_generation_digest.as_deref();
            db.verify_continuous_sync_archive(&tx, "pair", head, Some(&pending.record))
                .unwrap();
            tx.execute(
                "DELETE FROM continuous_sync_operations
                 WHERE pair_id = 'pair' AND generation = ?1 AND kind = 0 AND op_index = 1",
                [&completed_generation],
            )
            .unwrap();
            assert!(db
                .verify_continuous_sync_archive(&tx, "pair", head, Some(&pending.record))
                .is_err());
            tx.rollback().unwrap();

            let tx = conn.transaction().unwrap();
            tx.execute(
                "UPDATE continuous_sync_operation_seeds SET proof = 'tampered'
                 WHERE pair_id = 'pair' AND generation = ?1",
                [&completed_generation],
            )
            .unwrap();
            assert!(db
                .verify_continuous_sync_archive(&tx, "pair", head, Some(&pending.record))
                .is_err());
            tx.rollback().unwrap();

            let tx = conn.transaction().unwrap();
            tx.execute(
                "INSERT INTO continuous_sync_operations (pair_id, generation, kind, op_index, proof)
                 SELECT pair_id, ?1, kind, op_index, proof FROM continuous_sync_operations
                 WHERE pair_id = 'pair' AND generation = ?2 AND kind = 0 AND op_index = 1",
                rusqlite::params![pending.record.generation, completed_generation],
            )
            .unwrap();
            assert!(db.read_continuous_sync(&tx, "pair").is_err());
            tx.rollback().unwrap();

            let detached = uuid::Uuid::new_v4().to_string();
            let tx = conn.transaction().unwrap();
            tx.execute(
                "INSERT INTO continuous_sync_operations (pair_id, generation, kind, op_index, proof)
                 SELECT pair_id, ?1, kind, op_index, proof FROM continuous_sync_operations
                 WHERE pair_id = 'pair' AND generation = ?2 AND kind = 0 AND op_index = 1",
                rusqlite::params![detached, completed_generation],
            )
            .unwrap();
            assert!(db
                .verify_continuous_sync_archive(&tx, "pair", head, Some(&pending.record))
                .is_err());
            tx.rollback().unwrap();

            let tx = conn.transaction().unwrap();
            tx.execute(
                "INSERT INTO continuous_sync_operation_seeds (pair_id, generation, payload, proof)
                 SELECT pair_id, ?1, payload, proof FROM continuous_sync_operation_seeds
                 WHERE pair_id = 'pair' AND generation = ?2",
                rusqlite::params![detached, completed_generation],
            )
            .unwrap();
            assert!(db
                .verify_continuous_sync_archive(&tx, "pair", head, Some(&pending.record))
                .is_err());
            tx.rollback().unwrap();
            db.verify_continuous_sync_archive(&conn, "pair", head, Some(&pending.record))
                .unwrap();
        }
        assert_ne!(pending.transfer_id(0).unwrap(), id);
        // No acknowledgement can be synthesized from a live token alone.
        assert!(db
            .replace_continuous_sync_state_snapshot(&pending, &empty, 3)
            .is_err());
        assert!(db.ensure_continuous_sync_idle("pair").is_err());
        {
            let mut conn = db.conn.lock().unwrap();
            {
                let tx = conn.transaction().unwrap();
                tx.execute(
                    "UPDATE continuous_sync_journal SET proof = ?1 WHERE pair_id = 'pair'",
                    ["x".repeat(4097)],
                )
                .unwrap();
                assert!(db.read_continuous_sync(&tx, "pair").is_err());
                tx.rollback().unwrap();
            }
            {
                let tx = conn.transaction().unwrap();
                tx.execute(
                    "UPDATE continuous_sync_journal SET payload = replace(payload, ?1, ?2)
                     WHERE pair_id = 'pair'",
                    ["[false,false]", "[true,true]"],
                )
                .unwrap();
                assert!(db.read_continuous_sync(&tx, "pair").is_err());
                tx.rollback().unwrap();
            }
            conn.execute(
                "UPDATE continuous_sync_journal SET payload = replace(payload, ?1, ?2)
                 WHERE pair_id = 'pair'",
                ["/remote/data.txt", "/remote/other.txt"],
            )
            .unwrap();
            assert!(db.read_continuous_sync(&conn, "pair").is_err());
        }
        assert!(db.verify_continuous_sync_admission(&pending).is_err());
        assert!(db.complete_continuous_sync(pending).is_err());
        drop(db);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn continuous_sync_json_enforces_encoded_byte_limit() {
        let value = ("escaped \" quote", "line\nŽ");
        let expected = serde_json::to_string(&value).unwrap();
        assert_eq!(
            continuous_sync_json(&value, expected.len()).unwrap(),
            expected
        );
        assert!(continuous_sync_json(&value, expected.len() - 1).is_err());
        assert!(continuous_sync_json(&value, 0).is_err());
        assert_eq!(
            continuous_sync_json_len(&value, expected.len()).unwrap(),
            expected.len()
        );
        assert!(continuous_sync_json_len(&value, expected.len() - 1).is_err());
        assert!(continuous_sync_json_len(&value, 0).is_err());
        let inventory = vec!["folder/Ž\\\"\nfile"; 4096];
        let serialized = serde_json::to_string(&inventory).unwrap();
        assert_eq!(
            continuous_sync_json_len(&inventory, serialized.len()).unwrap(),
            serialized.len()
        );
        assert!(continuous_sync_json_len(&inventory, serialized.len() - 1).is_err());
    }

    #[test]
    fn legacy_continuous_sync_record_preserves_authenticated_bytes() {
        let payload = r#"{"generation":"d85367c0-0377-4250-bc7b-9b0cd60ee147","plan_digest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","completed":false}"#;
        let record: ContinuousSyncRecord = serde_json::from_str(payload).unwrap();
        assert_eq!(serde_json::to_string(&record).unwrap(), payload);
        assert!(record.transfer_id(0).is_err());

        let counted = payload.replace(
            r#""completed":false}"#,
            r#""completed":false,"copy_count":2}"#,
        );
        let record: ContinuousSyncRecord = serde_json::from_str(&counted).unwrap();
        assert_eq!(serde_json::to_string(&record).unwrap(), counted);
        assert_eq!(
            continuous_sync_json(&record, counted.len()).unwrap(),
            counted
        );
        let redo = ContinuousSyncRedo {
            old_digest: Some("b".repeat(64)),
            next: record.clone(),
        };
        let borrowed = ContinuousSyncRedoRef {
            old_digest: redo.old_digest.clone(),
            next: &record,
        };
        let owned_bytes = serde_json::to_string(&redo).unwrap();
        assert_eq!(
            continuous_sync_json(&borrowed, owned_bytes.len()).unwrap(),
            owned_bytes
        );
        assert!(record.transfer_id(0).is_ok());
        assert!(record.transfer_id(2).is_err());
    }

    #[test]
    fn continuous_sync_redo_recovers_only_witnessed_metadata() {
        let root =
            std::env::temp_dir().join(format!("ghostftp-continuous-redo-{}", uuid::Uuid::new_v4()));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let path = root.join("ghostftp.db");
        let db = Db::open(&path).unwrap();
        let next = ContinuousSyncRecord {
            generation: uuid::Uuid::new_v4().to_string(),
            plan_digest: "a".repeat(64),
            completed: false,
            copy_count: None,
            manifest: None,
            results: None,
            copy_observations: None,
            previous_generation_digest: None,
            operation_log: None,
            copy_hashes: None,
        };
        {
            let conn = db.conn.lock().unwrap();
            db.prepare_continuous_sync_redo(&conn, "unarmed", None, &next)
                .unwrap();
            db.prepare_continuous_sync_redo(&conn, "armed", None, &next)
                .unwrap();
        }
        let account = db.continuous_sync_account("armed").unwrap();
        let payload = serde_json::to_string(&next).unwrap();
        let digest = db.continuous_sync_digest("armed", &payload).unwrap();
        {
            use sha2::{Digest, Sha256};
            let evidence = db.continuous_sync_evidence("armed", &payload).unwrap();
            assert_eq!(digest, format!("{:x}", Sha256::digest(&evidence)));
        }
        db.write_sync_witness(&account, &digest).unwrap();
        drop(db);

        let db = Db::open(&path).unwrap();
        db.ensure_continuous_sync_idle("unarmed").unwrap();
        assert!(db.ensure_continuous_sync_idle("armed").is_err());
        {
            let conn = db.conn.lock().unwrap();
            assert!(db
                .read_continuous_sync_redo(&conn, "armed")
                .unwrap()
                .is_none());
            assert_eq!(db.read_continuous_sync(&conn, "armed").unwrap(), Some(next));
        }
        assert!(db
            .begin_continuous_sync_record("armed", &"b".repeat(64), 2, None)
            .is_err());

        drop(db);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn continuous_sync_process_kill_recovers_only_authorized_state() {
        const CHILD_ROOT: &str = "GHOSTFTP_CONTINUOUS_SYNC_KILL_ROOT";
        const CHILD_POINT: &str = "GHOSTFTP_CONTINUOUS_SYNC_KILL_POINT";
        const PAIR: &str = "crash-test-pair";
        let digest = "a".repeat(64);

        if let Some(root) = std::env::var_os(CHILD_ROOT) {
            let root = std::path::PathBuf::from(root);
            let point = std::env::var(CHILD_POINT).unwrap();
            crate::credentials::configure_recovery_test_vault(root.join("vault"), Some(point));
            let db = Db::open(&root.join("ghostftp.db")).unwrap();
            let intent = db
                .begin_continuous_sync_record(PAIR, &digest, 2, None)
                .unwrap();
            db.complete_continuous_sync(intent).unwrap();
            panic!("Child did not reach continuous sync checkpoint");
        }

        for (point, expected_completed) in [
            ("continuous-sync-redo-before-witness", None),
            ("continuous-sync-witness-before-commit", Some(false)),
            ("continuous-sync-redo-before-witness@2", Some(false)),
            ("continuous-sync-witness-before-commit@2", Some(true)),
        ] {
            let root = std::env::temp_dir()
                .join(format!("ghostftp-continuous-kill-{}", uuid::Uuid::new_v4()));
            crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
            let path = root.join("ghostftp.db");
            let db = Db::open(&path).unwrap();
            db.ensure_continuous_sync_idle(PAIR).unwrap();
            drop(db);

            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("continuous_sync_process_kill_recovers_only_authorized_state")
                .env(CHILD_ROOT, &root)
                .env(CHILD_POINT, point)
                .spawn()
                .unwrap();
            let mut ready = false;
            for _ in 0..100 {
                if root.join("vault/checkpoint").exists() {
                    ready = true;
                    break;
                }
                if child.try_wait().unwrap().is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let killed = child.kill().is_ok();
            let status = child.wait().unwrap();
            assert!(ready && killed && !status.success(), "{point}");
            assert_eq!(
                std::fs::read_to_string(root.join("vault/checkpoint")).unwrap(),
                point
            );

            let db = Db::open(&path).unwrap();
            db.recover_continuous_sync(PAIR).unwrap();
            {
                let conn = db.conn.lock().unwrap();
                assert!(db.read_continuous_sync_redo(&conn, PAIR).unwrap().is_none());
                let recovered = db.read_continuous_sync(&conn, PAIR).unwrap();
                assert_eq!(
                    recovered.as_ref().map(|record| record.completed),
                    expected_completed,
                    "{point}"
                );
                if let Some(record) = recovered {
                    assert_eq!(record.plan_digest, digest);
                }
            }
            let idle = expected_completed != Some(false);
            assert_eq!(db.ensure_continuous_sync_idle(PAIR).is_ok(), idle);
            // Repeated recovery must neither create a live execution token
            // nor clear a pending generation.
            assert_eq!(db.ensure_continuous_sync_idle(PAIR).is_ok(), idle);
            if !idle {
                assert!(db
                    .begin_continuous_sync_record(PAIR, &digest, 2, None)
                    .is_err());
            }

            drop(db);
            crate::credentials::clear_recovery_test_vault();
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn continuous_sync_v19_armed_redo_upgrades_without_changing_witness() {
        let root = std::env::temp_dir().join(format!(
            "ghostftp-continuous-v19-upgrade-{}",
            uuid::Uuid::new_v4()
        ));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let path = root.join("ghostftp.db");
        let pair = "legacy-upgrade";
        let db = Db::open(&path).unwrap();
        let intent = db
            .begin_continuous_sync_record(pair, &"a".repeat(64), 0, None)
            .unwrap();
        let mut completed = intent.record.clone();
        completed.completed = true;
        let payload = continuous_sync_json(&completed, MAX_CONTINUOUS_SYNC_RECORD_BYTES).unwrap();
        let digest = db.continuous_sync_digest(pair, &payload).unwrap();
        let original: String = {
            let conn = db.conn.lock().unwrap();
            let original = conn
                .query_row(
                    "SELECT payload FROM continuous_sync_journal WHERE pair_id = ?1",
                    [pair],
                    |row| row.get(0),
                )
                .unwrap();
            db.prepare_continuous_sync_redo(&conn, pair, Some(&intent.record), &completed)
                .unwrap();
            // The old schema has the base and redo tables, but no split results.
            conn.execute_batch(
                "DROP TABLE continuous_sync_operations;
                 DROP TABLE continuous_sync_operation_seeds;
                 DROP TABLE continuous_sync_results;",
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 19).unwrap();
            original
        };
        db.write_sync_witness(&db.continuous_sync_account(pair).unwrap(), &digest)
            .unwrap();
        drop(db);

        let db = Db::open(&path).unwrap();
        db.recover_continuous_sync(pair).unwrap();
        db.recover_continuous_sync(pair).unwrap();
        db.ensure_continuous_sync_idle(pair).unwrap();
        {
            let conn = db.conn.lock().unwrap();
            assert_eq!(
                db.read_witnessed_continuous_sync_row(&conn, pair)
                    .unwrap()
                    .unwrap(),
                (completed.clone(), digest.clone())
            );
            let unchanged: String = conn
                .query_row(
                    "SELECT payload FROM continuous_sync_journal WHERE pair_id = ?1",
                    [pair],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(original, unchanged);
            assert!(db
                .read_continuous_sync_results(&conn, pair)
                .unwrap()
                .is_some());
        }
        let next = db
            .begin_continuous_sync_record(pair, &"b".repeat(64), 0, None)
            .unwrap();
        {
            let conn = db.conn.lock().unwrap();
            let archived: String = conn
                .query_row(
                    "SELECT payload FROM continuous_sync_archive WHERE pair_id = ?1 AND digest = ?2",
                    rusqlite::params![pair, digest],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(archived, payload);
            assert!(db
                .read_continuous_sync_results(&conn, pair)
                .unwrap()
                .is_none());
        }
        db.complete_continuous_sync(next).unwrap();
        drop(db);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn continuous_sync_archive_recovers_and_rejects_missing_history() {
        let root = std::env::temp_dir().join(format!(
            "ghostftp-continuous-archive-{}",
            uuid::Uuid::new_v4()
        ));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let path = root.join("ghostftp.db");
        let pair = "archive-pair";
        let db = Db::open(&path).unwrap();
        let first = db
            .begin_continuous_sync_record(pair, &"a".repeat(64), 0, None)
            .unwrap();
        db.complete_continuous_sync(first).unwrap();
        let (previous, digest) = {
            let conn = db.conn.lock().unwrap();
            db.read_witnessed_continuous_sync_row(&conn, pair)
                .unwrap()
                .unwrap()
        };
        let next = ContinuousSyncRecord {
            generation: uuid::Uuid::new_v4().to_string(),
            completed: false,
            previous_generation_digest: Some(digest.clone()),
            ..previous.clone()
        };
        // A prepared but unwitnessed generation must not archive anything.
        {
            let conn = db.conn.lock().unwrap();
            db.prepare_continuous_sync_redo(&conn, pair, Some(&previous), &next)
                .unwrap();
        }
        db.recover_continuous_sync(pair).unwrap();
        db.ensure_continuous_sync_idle(pair).unwrap();
        // Once the vault authorizes the next record, recovery must atomically
        // retain the exact old generation and install its successor.
        {
            let conn = db.conn.lock().unwrap();
            db.prepare_continuous_sync_redo(&conn, pair, Some(&previous), &next)
                .unwrap();
        }
        let next_digest = db
            .continuous_sync_digest(pair, &serde_json::to_string(&next).unwrap())
            .unwrap();
        db.write_sync_witness(&db.continuous_sync_account(pair).unwrap(), &next_digest)
            .unwrap();
        drop(db);
        let db = Db::open(&path).unwrap();
        db.recover_continuous_sync(pair).unwrap();
        db.recover_continuous_sync(pair).unwrap();
        {
            let conn = db.conn.lock().unwrap();
            let recovered = db.read_continuous_sync(&conn, pair).unwrap().unwrap();
            assert_eq!(recovered, next);
            db.verify_continuous_sync_archive(&conn, pair, Some(&digest), Some(&recovered))
                .unwrap();
        }
        db.complete_continuous_sync(ContinuousSyncIntent {
            pair_id: pair.into(),
            record: next,
        })
        .unwrap();
        let third = db
            .begin_continuous_sync_record(pair, &"b".repeat(64), 0, None)
            .unwrap();
        db.complete_continuous_sync(third).unwrap();
        db.ensure_continuous_sync_idle(pair).unwrap();
        {
            let mut conn = db.conn.lock().unwrap();
            let tx = conn.transaction().unwrap();
            let count: u64 = tx
                .query_row(
                    "SELECT count(*) FROM continuous_sync_archive WHERE pair_id = ?1",
                    [pair],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 2);
            let current = db.read_continuous_sync(&tx, pair).unwrap().unwrap();
            tx.execute(
                "UPDATE continuous_sync_archive SET proof = 'tampered'
                 WHERE pair_id = ?1 AND digest = ?2",
                rusqlite::params![pair, digest],
            )
            .unwrap();
            assert!(db
                .verify_continuous_sync_archive(
                    &tx,
                    pair,
                    current.previous_generation_digest.as_deref(),
                    Some(&current),
                )
                .is_err());
            tx.rollback().unwrap();
        }
        db.conn
            .lock()
            .unwrap()
            .execute(
                "DELETE FROM continuous_sync_archive WHERE pair_id = ?1 AND digest = ?2",
                rusqlite::params![pair, digest],
            )
            .unwrap();
        assert!(db.ensure_continuous_sync_idle(pair).is_err());
        assert!(db
            .begin_continuous_sync_record(pair, &"c".repeat(64), 0, None)
            .is_err());
        drop(db);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn continuous_sync_baseline_rejects_missing_archive_history() {
        use crate::sync::{SyncDirection, SyncPlan, SyncStrategy};

        let root = std::env::temp_dir().join(format!(
            "ghostftp-continuous-baseline-{}",
            uuid::Uuid::new_v4()
        ));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let db = Db::open(&root.join("ghostftp.db")).unwrap();
        let pair = "baseline-pair";
        let plan = SyncPlan {
            direction: SyncDirection::LocalToRemote,
            strategy: SyncStrategy::Mirror,
            local_root: "/local".into(),
            remote_root: "/remote".into(),
            copies: vec![],
            deletes: vec![],
            total_bytes: 0,
            inventory_fingerprint: String::new(),
            preview_session_id: None,
        };
        let empty = std::collections::BTreeMap::new();
        let first = db
            .begin_continuous_sync(pair, &"a".repeat(64), "profile", &plan)
            .unwrap();
        db.replace_continuous_sync_state_snapshot(&first, &empty, 1)
            .unwrap();
        db.complete_continuous_sync(first).unwrap();
        db.upsert_sync_state(pair, "previous.txt", 1, 1, None, 1)
            .unwrap();
        let next = db
            .begin_continuous_sync(pair, &"b".repeat(64), "profile", &plan)
            .unwrap();
        assert_eq!(
            db.conn
                .lock()
                .unwrap()
                .execute(
                    "DELETE FROM continuous_sync_archive WHERE pair_id = ?1",
                    [pair],
                )
                .unwrap(),
            1
        );
        assert!(db
            .replace_continuous_sync_state_snapshot(&next, &empty, 2)
            .is_err());
        assert!(db
            .load_sync_state(pair)
            .unwrap()
            .contains_key("previous.txt"));
        assert!(db.complete_continuous_sync(next).is_err());
        drop(db);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn continuous_sync_journal_blocks_restart_replay_and_detects_missing_record() {
        let root =
            std::env::temp_dir().join(format!("ghostftp-continuous-sync-{}", uuid::Uuid::new_v4()));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let path = root.join("ghostftp.db");
        let plan = "a".repeat(64);
        let db = Db::open(&path).unwrap();
        db.ensure_continuous_sync_idle("pair").unwrap();
        let intent = db
            .begin_continuous_sync_record("pair", &plan, 2, None)
            .unwrap();
        let first = intent.transfer_id(0).unwrap();
        let second = intent.transfer_id(1).unwrap();
        assert_ne!(first, second);
        assert!(uuid::Uuid::parse_str(&first).is_ok());
        assert!(intent.transfer_id(2).is_err());
        assert!(db
            .begin_continuous_sync_record("pair", &plan, 2, None)
            .is_err());
        drop(db);

        let db = Db::open(&path).unwrap();
        assert!(db.ensure_continuous_sync_idle("pair").is_err());
        assert!(db
            .begin_continuous_sync_record("pair", &plan, 2, None)
            .is_err());
        {
            let conn = db.conn.lock().unwrap();
            let persisted = db.read_continuous_sync(&conn, "pair").unwrap().unwrap();
            assert_eq!(persisted.transfer_id(0).unwrap(), first);
            assert_eq!(persisted.transfer_id(1).unwrap(), second);
            assert!(persisted.transfer_id(2).is_err());
        }
        // The original live token can finish the exact generation; reopening
        // the database alone never reconstructs that capability.
        db.complete_continuous_sync(intent).unwrap();
        db.ensure_continuous_sync_idle("pair").unwrap();
        let pending = db
            .begin_continuous_sync_record("pair", &plan, 2, None)
            .unwrap();
        assert_ne!(pending.transfer_id(0).unwrap(), first);
        db.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM continuous_sync_journal", [])
            .unwrap();
        assert!(db.ensure_continuous_sync_idle("pair").is_err());
        assert!(db
            .begin_continuous_sync_record("pair", &plan, 2, None)
            .is_err());

        drop(db);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sync_download_journal_survives_restart_and_commits_atomically() {
        use crate::sync::three_way::{preview, Node, Snapshot};
        use sha2::{Digest, Sha256};

        let root =
            std::env::temp_dir().join(format!("ghostftp-sync-journal-{}", uuid::Uuid::new_v4()));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let path = root.join("ghostftp.db");
        let scope = "a".repeat(64);
        let local = Snapshot::new();
        let remote = Snapshot::from([(
            "data.txt".into(),
            Node::File {
                size: 3,
                sha256: format!("{:x}", Sha256::digest(b"new")),
            },
        )]);
        let reviewed = preview(&scope, "session", None, &local, &remote).unwrap();
        let paths = vec!["data.txt".to_string()];
        let db = Db::open(&path).unwrap();
        let intent = db
            .begin_sync_download(&scope, &reviewed, &remote, &paths)
            .unwrap();
        let stale = db
            .begin_sync_download(&scope, &reviewed, &remote, &paths)
            .unwrap();
        drop(db);
        let db = Db::open(&path).unwrap();
        assert_eq!(db.verify_sync_download_journal(&scope).unwrap(), 2);
        let unfinished: i64 = db
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM sync_download_journal WHERE completion_revision IS NULL",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(unfinished, 2);
        assert!(db.load_three_way_baseline(&scope).unwrap().is_none());
        assert!(db
            .commit_sync_download(&intent, local.clone(), remote.clone())
            .is_err());
        assert!(db
            .commit_sync_download(&intent, remote.clone(), remote.clone())
            .is_err());
        let transfer = uuid::Uuid::new_v4().to_string();
        for token in [&intent, &stale] {
            db.prepare_sync_download_file(token, "data.txt").unwrap();
            assert!(db.prepare_sync_download_file(token, "data.txt").is_err());
            let expected = &remote["data.txt"];
            let wrong = Node::File {
                size: 3,
                sha256: format!("{:x}", Sha256::digest(b"old")),
            };
            for (local_node, remote_node) in [(expected, &wrong), (&wrong, expected)] {
                assert!(db
                    .confirm_sync_download_file(
                        token,
                        "data.txt",
                        &transfer,
                        local_node,
                        remote_node,
                    )
                    .is_err());
            }
            assert!(db
                .commit_sync_download(token, remote.clone(), remote.clone())
                .is_err());
            db.confirm_sync_download_file(token, "data.txt", &transfer, expected, expected)
                .unwrap();
            assert!(db
                .confirm_sync_download_file(token, "data.txt", &transfer, expected, expected)
                .is_err());
        }
        let checkpoint = db
            .commit_sync_download(&intent, remote.clone(), remote.clone())
            .unwrap();
        assert!(db
            .commit_sync_download(&intent, remote.clone(), remote.clone())
            .is_err());
        assert!(db
            .commit_sync_download(&stale, remote.clone(), remote.clone())
            .is_err());
        let completion: Option<String> = db
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT completion_revision FROM sync_download_journal WHERE id = ?1",
                [&stale.id],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            completion.is_none(),
            "stale baseline must roll back completion"
        );
        assert_eq!(db.verify_sync_download_journal(&scope).unwrap(), 1);
        // Archival must leave pending evidence untouched and retain the exact
        // completed intent, receipt and file proofs in the witnessed archive.
        {
            let mut conn = db.conn.lock().unwrap();
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .unwrap();
            db.verify_sync_witness(&tx, &scope).unwrap();
            db.archive_completed_sync_downloads(&tx, &scope).unwrap();
            let archived: String = tx
                .query_row(
                    "SELECT payload FROM sync_download_archive WHERE id = ?1",
                    [&intent.id],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(archived.contains("data.txt"));
            assert!(archived.contains(&checkpoint.revision));
            db.publish_sync_witness(&tx, &scope).unwrap();
            tx.commit().unwrap();
        }
        assert_eq!(db.verify_sync_download_journal(&scope).unwrap(), 1);
        let next_scope = "b".repeat(64);
        let reviewed = preview(&next_scope, "session", None, &local, &remote).unwrap();
        let tampered = db
            .begin_sync_download(&next_scope, &reviewed, &remote, &paths)
            .unwrap();
        db.conn
            .lock()
            .unwrap()
            .execute(
                "UPDATE sync_download_journal SET payload = 'tampered' WHERE id = ?1",
                [&tampered.id],
            )
            .unwrap();
        assert!(db.verify_sync_download_journal(&next_scope).is_err());
        assert!(db
            .commit_sync_download(&tampered, remote.clone(), remote)
            .is_err());
        assert!(db.load_three_way_baseline(&next_scope).is_err());
        assert_eq!(
            db.load_three_way_baseline(&scope).unwrap().unwrap(),
            checkpoint
        );
        db.conn
            .lock()
            .unwrap()
            .execute(
                "UPDATE sync_download_archive SET proof = 'tampered' WHERE id = ?1",
                [&intent.id],
            )
            .unwrap();
        assert!(db.verify_sync_download_journal(&scope).is_err());
        // Removing the entire independent SQLite history must not be accepted
        // as a new empty journal while the vault witness still exists.
        db.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM sync_download_file", [])
            .unwrap();
        db.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM sync_download_journal", [])
            .unwrap();
        db.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM sync_download_archive", [])
            .unwrap();
        assert!(db.verify_sync_download_journal(&scope).is_err());
        drop(db);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sync_baseline_witness_detects_independent_rollback_and_deletion() {
        use crate::sync::three_way::Snapshot;

        let root = std::env::temp_dir().join(format!(
            "ghostftp-sync-baseline-witness-{}",
            uuid::Uuid::new_v4()
        ));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let db = Db::open(&root.join("ghostftp.db")).unwrap();
        let scope = "c".repeat(64);
        let empty = Snapshot::new();
        let first = db
            .commit_three_way_baseline(&scope, None, empty.clone(), empty.clone())
            .unwrap();
        let next = db
            .commit_three_way_baseline(&scope, Some(&first.revision), empty.clone(), empty)
            .unwrap();
        assert_eq!(
            db.load_three_way_baseline(&scope).unwrap(),
            Some(next.clone())
        );
        {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "UPDATE sync_three_way_baseline SET revision = ?1 WHERE scope = ?2",
                rusqlite::params![first.revision, scope],
            )
            .unwrap();
        }
        assert!(db.load_three_way_baseline(&scope).is_err());
        assert!(db.verify_sync_download_journal(&scope).is_err());
        {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "UPDATE sync_three_way_baseline SET revision = ?1, payload = '[]' WHERE scope = ?2",
                rusqlite::params![next.revision, scope],
            )
            .unwrap();
        }
        assert!(db.load_three_way_baseline(&scope).is_err());
        db.conn
            .lock()
            .unwrap()
            .execute(
                "DELETE FROM sync_three_way_baseline WHERE scope = ?1",
                [&scope],
            )
            .unwrap();
        assert!(db.load_three_way_baseline(&scope).is_err());
        assert!(db
            .commit_three_way_baseline(&scope, None, Snapshot::new(), Snapshot::new())
            .is_err());
        drop(db);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sync_witness_migration_requires_exact_legacy_coverage() {
        use crate::sync::three_way::Snapshot;

        let root = std::env::temp_dir().join(format!(
            "ghostftp-sync-witness-migration-{}",
            uuid::Uuid::new_v4()
        ));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let db = Db::open(&root.join("ghostftp.db")).unwrap();
        let scope = "e".repeat(64);
        let checkpoint = db
            .commit_three_way_baseline(&scope, None, Snapshot::new(), Snapshot::new())
            .unwrap();
        let account = db.sync_witness_account(&scope).unwrap();
        let (legacy, current) = {
            let conn = db.conn.lock().unwrap();
            assert!(sync_journal_digest_version(&conn, &scope, 1).is_err());
            (
                sync_journal_digest_version(&conn, &scope, 2)
                    .unwrap()
                    .unwrap(),
                sync_journal_digest(&conn, &scope).unwrap().unwrap(),
            )
        };
        db.write_sync_witness(&account, &legacy).unwrap();
        assert_eq!(
            db.load_three_way_baseline(&scope).unwrap().unwrap(),
            checkpoint
        );
        assert_eq!(
            crate::credentials::vault_get_strict(SYNC_WITNESS_SERVICE, &account).unwrap(),
            Some(current)
        );
        db.write_sync_witness(&account, &legacy).unwrap();
        db.conn
            .lock()
            .unwrap()
            .execute(
                "UPDATE sync_three_way_baseline SET revision = ?1 WHERE scope = ?2",
                rusqlite::params![uuid::Uuid::new_v4().to_string(), scope],
            )
            .unwrap();
        assert!(db.load_three_way_baseline(&scope).is_err());
        assert_eq!(
            crate::credentials::vault_get_strict(SYNC_WITNESS_SERVICE, &account).unwrap(),
            Some(legacy)
        );
        drop(db);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn sync_witness_process_kill_recovers_exact_authorized_baseline() {
        use crate::sync::three_way::Snapshot;

        const CHILD_ROOT: &str = "GHOSTFTP_SYNC_WITNESS_KILL_TEST_ROOT";
        let scope = "d".repeat(64);
        if let Some(root) = std::env::var_os(CHILD_ROOT) {
            let root = std::path::PathBuf::from(root);
            crate::credentials::configure_recovery_test_vault(
                root.join("vault"),
                Some("sync-witness-before-sqlite-commit".into()),
            );
            let db = Db::open(&root.join("ghostftp.db")).unwrap();
            let old = db.load_three_way_baseline(&scope).unwrap().unwrap();
            db.commit_three_way_baseline(
                &scope,
                Some(&old.revision),
                Snapshot::new(),
                Snapshot::new(),
            )
            .unwrap();
            panic!("Child did not reach witness publication checkpoint");
        }
        let root = std::env::temp_dir().join(format!(
            "ghostftp-sync-witness-kill-{}",
            uuid::Uuid::new_v4()
        ));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let db = Db::open(&root.join("ghostftp.db")).unwrap();
        let old = db
            .commit_three_way_baseline(&scope, None, Snapshot::new(), Snapshot::new())
            .unwrap();
        drop(db);
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("sync_witness_process_kill_recovers_exact_authorized_baseline")
            .env(CHILD_ROOT, &root)
            .spawn()
            .unwrap();
        let mut ready = false;
        for _ in 0..100 {
            if root.join("vault/checkpoint").exists() {
                ready = true;
                break;
            }
            if child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let killed = child.kill().is_ok();
        let status = child.wait().unwrap();
        assert!(ready && killed && !status.success());
        let db = Db::open(&root.join("ghostftp.db")).unwrap();
        let revision: String = db
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT revision FROM sync_three_way_baseline WHERE scope = ?1",
                [&scope],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(revision, old.revision);
        let recovered = db.load_three_way_baseline(&scope).unwrap().unwrap();
        assert_ne!(recovered.revision, old.revision);
        assert!(db
            .commit_three_way_baseline(
                &scope,
                Some(&old.revision),
                Snapshot::new(),
                Snapshot::new(),
            )
            .is_err());
        assert_eq!(
            db.load_three_way_baseline(&scope).unwrap().unwrap(),
            recovered
        );
        drop(db);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migrate_is_idempotent_across_opens() {
        // Running migrate twice on the same connection must not error or duplicate.
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        migrate(&conn).unwrap();
        let v: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v as usize, MIGRATIONS.len());
    }
}
