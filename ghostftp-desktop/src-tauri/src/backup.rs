//! Encrypted backup / restore (Plan 12 Phase 4).
//!
//! Ghost FTP holds real value on a machine: thirteen backends' worth of connection
//! profiles, their keychain secrets, and the `ghostftp.db` state. Moving to a new
//! machine shouldn't mean re-entering everything. This module packs it all into
//! a single password-protected container that's safe to email or drop on a USB
//! stick.
//!
//! ## Container format
//!
//! ```text
//! ┌───────────────────────────────────────────────────────────────┐
//! │ MAGIC   12 bytes  b"GHOSTFTPBAK\x01"                                 │
//! │ VERSION 1 byte   schema version (1)                            │  ── AEAD
//! │ SALT    16 bytes Argon2id salt                                 │   associated
//! │ NONCE   12 bytes AES-GCM nonce                                 │   data (AAD)
//! ├───────────────────────────────────────────────────────────────┤
//! │ CIPHERTEXT  AES-256-GCM( gzip(archive JSON) )  + 16-byte tag   │
//! └───────────────────────────────────────────────────────────────┘
//! ```
//!
//! The key is Argon2id(password, salt) with m=64 MiB, t=3, p=1. The whole
//! header is the AEAD's associated data, so a wrong password (or a tampered
//! header) fails the GCM tag cleanly — the archive never partially decrypts.
//!
//! ## Contents
//! - `profiles.json` — connection profiles (secrets already live in the keychain)
//! - `ghostftp.db` — a WAL-safe snapshot of the state DB (settings, sync index, …)
//! - `bridge.json`, `foldersync.json` — subsystem configs
//! - every keychain credential — the app's service keys (via the `ghostftp.db`
//!   manifest) plus each cloud profile's OAuth tokens, so the restored machine
//!   works without re-authorizing anything.
//!
//! ## Restore
//! Restore stages the files (writing `<name>.restore` next to each) and injects
//! the credentials straight into the keychain; [`apply_pending_restore`] swaps
//! the staged files in at the next startup, before anything opens them. The CLI
//! path applies immediately (no running app to coordinate with).

use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use anyhow::{anyhow, bail, Context, Result};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::db::Db;

const MAGIC: &[u8; 12] = b"GHOSTFTPBAK\x01";
const VERSION: u8 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
/// Argon2id memory cost in KiB (64 MiB).
const ARGON_MEM_KIB: u32 = 65_536;
const ARGON_TIME: u32 = 3;
const ARGON_LANES: u32 = 1;
const MAX_BACKUP_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_DECOMPRESSED_BYTES: usize = 768 * 1024 * 1024;
const MAX_CREDENTIALS: usize = 4_096;
const MAX_CREDENTIAL_SERVICE_BYTES: usize = 256;
const MAX_CREDENTIAL_ACCOUNT_BYTES: usize = 1_024;
const MIN_EXPORT_PASSWORD_BYTES: usize = 12;
const MAX_BACKUP_PASSWORD_BYTES: usize = 1_024;

/// The config files carried in a backup, in the app data dir. `ghostftp.db` is
/// handled separately (it needs a WAL-safe snapshot on export and staging on
/// restore).
const CONFIG_FILES: &[&str] = &["profiles.json", "bridge.json", "foldersync.json"];

/// What a backup contains — shown in the UI's "what's inside" summary and
/// returned after an import so the caller can report what was restored.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSummary {
    pub profiles: usize,
    pub credentials: usize,
    pub has_bridge: bool,
    pub has_sync: bool,
    pub db_bytes: usize,
}

#[derive(Serialize, Deserialize)]
struct Cred {
    service: String,
    account: String,
    secret: String,
}

/// Authenticated by the archive's existing AEAD envelope, not by its filename.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryManifest {
    generation: uuid::Uuid,
    source: String,
    target: String,
}

impl RecoveryManifest {
    fn validate(&self) -> Result<()> {
        let source = crate::manual_update::version_parts(&self.source)
            .context("invalid recovery source version")?;
        let target = crate::manual_update::version_parts(&self.target)
            .context("invalid recovery target version")?;
        anyhow::ensure!(!self.generation.is_nil(), "invalid recovery generation");
        anyhow::ensure!(source < target, "invalid recovery version lineage");
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Archive {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recovery: Option<RecoveryManifest>,
    created_ms: i64,
    #[serde(default)]
    profiles_json: Option<String>,
    #[serde(default)]
    bridge_json: Option<String>,
    #[serde(default)]
    foldersync_json: Option<String>,
    /// base64 of the `ghostftp.db` snapshot bytes.
    ghostftp_db_b64: String,
    #[serde(default)]
    credentials: Vec<Cred>,
}

impl Archive {
    fn summary(&self) -> BackupSummary {
        let profiles = self
            .profiles_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
            .and_then(|v| v.as_array().map(|a| a.len()))
            .unwrap_or(0);
        BackupSummary {
            profiles,
            credentials: self.credentials.len(),
            has_bridge: self.bridge_json.is_some(),
            has_sync: self.foldersync_json.is_some(),
            db_bytes: self.ghostftp_db_b64.len(),
        }
    }
}

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Never stream an encrypted backup or restore payload directly into an
/// existing destination. A failed write must preserve its last complete bytes;
/// a symbolic link must never redirect writes into unrelated user files.
fn write_private_file(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path.parent().context("private file path has no parent")?;
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => {
            anyhow::ensure!(
                metadata.file_type().is_file(),
                "refusing to overwrite a non-regular backup or restore target"
            );
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("inspect backup or restore target"),
    }

    // A private, unpredictable sibling temp ensures all platforms write a
    // complete file before replacing an existing backup or staged restore.
    // Atomic rename replaces the *link itself*, never its referent, even if a
    // second process swaps the destination after the metadata check.
    let temporary = parent.join(format!(".ghostftp-private-{}.tmp", uuid::Uuid::new_v4()));
    let _guard = RemoveOnDrop(temporary.clone());
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options
        .open(&temporary)
        .context("create private temporary backup file")?;
    #[cfg(unix)]
    file.set_permissions(std::fs::Permissions::from_mode(0o600))
        .context("secure temporary backup permissions")?;
    file.write_all(data)
        .context("write private temporary backup file")?;
    file.sync_all()
        .context("sync private temporary backup file")?;
    drop(file);
    std::fs::rename(&temporary, path).context("atomically promote complete private backup file")?;
    Ok(())
}

/// Keep the last successful encrypted export recoverable before replacing it.
/// An export is first persisted and read back through authenticated decryption;
/// the prior on-disk backup is copied to a new private recovery file using
/// create_new, then the verified staging file is promoted. Recovery copies are
/// intentionally retained rather than silently discarding the last good copy.
fn write_verified_export(path: &Path, bytes: &[u8], password: &str) -> Result<()> {
    let parent = path
        .parent()
        .context("backup export destination has no parent")?;
    let staged = parent.join(format!(
        ".ghostftp-verified-export-{}.tmp",
        uuid::Uuid::new_v4()
    ));
    let _staged_guard = RemoveOnDrop(staged.clone());
    write_private_file(&staged, bytes).context("persist encrypted backup candidate")?;
    let verified =
        decrypt(password, &staged).context("verify encrypted backup candidate from disk")?;
    drop(verified);

    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            anyhow::ensure!(
                meta.file_type().is_file(),
                "refusing to replace non-regular encrypted backup destination"
            );
            anyhow::ensure!(
                meta.len() <= MAX_BACKUP_FILE_BYTES,
                "existing backup is too large to preserve safely"
            );
            let recovery = parent.join(format!(
                ".ghostftp-previous-export-{}.ghostftpbak",
                uuid::Uuid::new_v4()
            ));
            let mut read_options = OpenOptions::new();
            read_options.read(true);
            #[cfg(unix)]
            read_options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
            let mut old = read_options
                .open(path)
                .context("open previous encrypted backup")?;
            let source_meta = old.metadata().context("inspect opened previous backup")?;
            anyhow::ensure!(
                source_meta.is_file() && source_meta.len() <= MAX_BACKUP_FILE_BYTES,
                "previous encrypted backup changed or is not a regular file"
            );
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            options.mode(0o600);
            let mut saved = options
                .open(&recovery)
                .context("create private backup recovery copy")?;
            #[cfg(unix)]
            saved
                .set_permissions(std::fs::Permissions::from_mode(0o600))
                .context("restrict recovery copy permissions")?;
            let copied = std::io::copy(&mut old, &mut saved)
                .context("copy previous backup before replacement")?;
            anyhow::ensure!(
                copied == source_meta.len(),
                "previous backup changed during recovery copy; replacement refused"
            );
            saved
                .sync_all()
                .context("sync previous backup recovery copy")?;
            drop(saved);
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("inspect existing encrypted backup"),
    }

    std::fs::rename(&staged, path)
        .context("promote verified encrypted backup (previous recovery copy is retained)")?;
    #[cfg(unix)]
    std::fs::File::open(parent)
        .and_then(|directory| directory.sync_all())
        .context("sync encrypted backup directory metadata")?;
    Ok(())
}

/// Optional does not mean best effort: an unreadable or redirected file
/// must abort the export rather than create a seemingly complete backup that
/// silently omits the user's profiles, bridge or sync configuration.
fn read_backup_config_if_present(dir: &Path, name: &str) -> Result<Option<String>> {
    let path = dir.join(name);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("inspect backup config {name}")),
    };
    anyhow::ensure!(
        meta.file_type().is_file(),
        "refusing non-regular or symlinked backup configuration {name}"
    );
    let content =
        std::fs::read_to_string(&path).with_context(|| format!("read backup config {name}"))?;
    Ok(Some(content))
}

fn credential_target_allowed(service: &str, account: &str) -> bool {
    let allowed_services = [
        crate::credentials::SERVICE,
        crate::session::dropbox::DROPBOX_SERVICE,
        crate::session::onedrive::ONEDRIVE_SERVICE,
        crate::session::gdrive::GDRIVE_SERVICE,
        crate::session::boxdrive::BOX_SERVICE,
    ];
    allowed_services.contains(&service)
        && !service.is_empty()
        && service.len() <= MAX_CREDENTIAL_SERVICE_BYTES
        && !account.is_empty()
        && account.len() <= MAX_CREDENTIAL_ACCOUNT_BYTES
        && !service.chars().any(char::is_control)
        && !account.chars().any(char::is_control)
}

pub(crate) fn validate_export_password(password: &str) -> Result<()> {
    let len = password.len();
    if len < MIN_EXPORT_PASSWORD_BYTES {
        bail!("backup password must be at least {MIN_EXPORT_PASSWORD_BYTES} bytes");
    }
    if len > MAX_BACKUP_PASSWORD_BYTES {
        bail!("backup password exceeds the maximum supported length");
    }
    Ok(())
}

fn validate_decrypt_password(password: &str) -> Result<()> {
    if password.is_empty() {
        bail!("a backup password is required");
    }
    if password.len() > MAX_BACKUP_PASSWORD_BYTES {
        bail!("backup password exceeds the maximum supported length");
    }
    Ok(())
}

fn wipe_string(value: &mut String) {
    let mut bytes = std::mem::take(value).into_bytes();
    bytes.fill(0);
}

fn clear_archive_memory(archive: &mut Archive) {
    if let Some(value) = archive.profiles_json.as_mut() {
        wipe_string(value);
    }
    if let Some(value) = archive.bridge_json.as_mut() {
        wipe_string(value);
    }
    if let Some(value) = archive.foldersync_json.as_mut() {
        wipe_string(value);
    }
    wipe_string(&mut archive.ghostftp_db_b64);
    for credential in &mut archive.credentials {
        wipe_string(&mut credential.secret);
    }
}

fn validate_archive(archive: &Archive) -> Result<()> {
    if let Some(manifest) = &archive.recovery {
        manifest.validate()?;
    }
    if archive.credentials.len() > MAX_CREDENTIALS {
        bail!("backup contains too many credential records");
    }
    let mut seen = HashSet::new();
    for credential in &archive.credentials {
        if !credential_target_allowed(&credential.service, &credential.account) {
            bail!("backup contains an unsupported credential target");
        }
        if !seen.insert((&credential.service, &credential.account)) {
            bail!("backup contains duplicate credential targets");
        }
    }
    // Metadata must not re-introduce secrets from an older or crafted archive.
    // Passwords and key passphrases belong exclusively in the encrypted
    // credential collection and are restored through the OS keychain.
    if let Some(ref json) = archive.profiles_json {
        let profiles: Vec<crate::profiles::ConnectionProfile> =
            serde_json::from_str(json).context("invalid profile metadata in backup")?;
        for profile in profiles {
            let plaintext = match profile.auth {
                crate::profiles::AuthMethod::Password { password } => !password.is_empty(),
                crate::profiles::AuthMethod::Key { passphrase, .. } => {
                    passphrase.as_deref().is_some_and(|s| !s.is_empty())
                }
                _ => false,
            };
            if plaintext {
                bail!("backup contains plaintext profile credentials");
            }
        }
    }
    Ok(())
}

impl Drop for Archive {
    fn drop(&mut self) {
        clear_archive_memory(self);
    }
}

trait RestoreVault {
    fn get(&mut self, service: &str, account: &str) -> Result<Option<String>>;
    fn put(&mut self, service: &str, account: &str, secret: &str) -> Result<()>;
    fn remove(&mut self, service: &str, account: &str) -> Result<()>;
}

struct OsVault;

impl RestoreVault for OsVault {
    fn get(&mut self, service: &str, account: &str) -> Result<Option<String>> {
        crate::credentials::vault_get(service, account)
            .map_err(|_| anyhow!("OS credential vault is unavailable for reading"))
    }

    fn put(&mut self, service: &str, account: &str, secret: &str) -> Result<()> {
        crate::credentials::vault_set(service, account, secret)
            .map_err(|_| anyhow!("OS credential vault refused a secret write"))
    }

    fn remove(&mut self, service: &str, account: &str) -> Result<()> {
        crate::credentials::vault_delete(service, account)
            .map_err(|_| anyhow!("OS credential vault refused rollback"))
    }
}

struct PreviousSecret(Option<String>);

impl Drop for PreviousSecret {
    fn drop(&mut self) {
        if let Some(secret) = self.0.as_mut() {
            wipe_string(secret);
        }
    }
}

/// Read every existing value before the first write. Never announce a
/// successful restore if the keychain is locked/unavailable or a write fails.
/// Revert touched records to their pre-restore values on partial failure.
fn restore_credentials_with_vault(
    credentials: &[Cred],
    vault: &mut impl RestoreVault,
) -> Result<Vec<PreviousSecret>> {
    let mut previous = Vec::with_capacity(credentials.len());
    for c in credentials {
        previous.push(PreviousSecret(vault.get(&c.service, &c.account)?));
    }

    for (index, credential) in credentials.iter().enumerate() {
        if vault
            .put(&credential.service, &credential.account, &credential.secret)
            .is_err()
        {
            let mut rollback_failed = false;
            // Include the failing entry: some OS backends may have written
            // successfully before reporting an error.
            for restored in (0..=index).rev() {
                let c = &credentials[restored];
                let old = &previous[restored].0;
                let result = match old {
                    Some(secret) => vault.put(&c.service, &c.account, secret),
                    None => vault.remove(&c.service, &c.account),
                };
                if result.is_err() {
                    rollback_failed = true;
                }
            }
            if rollback_failed {
                bail!("OS vault restore failed and credential rollback was incomplete");
            }
            bail!("OS vault restore failed; original credentials were restored");
        }
    }

    Ok(previous)
}

// ---- Export ----

/// Revert all values read before the restore. This is used both when a
/// vault write fails and when staging the encrypted archive fails afterwards.
fn rollback_restored_credentials(
    credentials: &[Cred],
    previous: &[PreviousSecret],
    vault: &mut impl RestoreVault,
) -> Result<()> {
    let mut failed = false;
    for (credential, prior) in credentials.iter().zip(previous).rev() {
        let result = match &prior.0 {
            Some(secret) => vault.put(&credential.service, &credential.account, secret),
            None => vault.remove(&credential.service, &credential.account),
        };
        if result.is_err() {
            failed = true;
        }
    }
    if failed {
        bail!("OS vault rollback incomplete; review credential recovery before retrying");
    }
    Ok(())
}

/// Build an encrypted backup of everything under `dir` (+ its keychain
/// credentials) and write it to `dest`.
pub fn export(dir: &Path, db: &Db, password: &str, dest: &Path) -> Result<BackupSummary> {
    export_with_vault(dir, db, password, dest, &mut OsVault)
}

fn export_with_vault(
    dir: &Path,
    db: &Db,
    password: &str,
    dest: &Path,
    vault: &mut impl RestoreVault,
) -> Result<BackupSummary> {
    export_with_manifest(dir, db, password, dest, vault, None)
}

fn export_with_manifest(
    dir: &Path,
    db: &Db,
    password: &str,
    dest: &Path,
    vault: &mut impl RestoreVault,
    recovery: Option<RecoveryManifest>,
) -> Result<BackupSummary> {
    validate_export_password(password)?;

    // WAL-safe DB snapshot into a temp file. The guard removes it on every
    // return path, including snapshot/read/encryption failures.
    let tmp = dir.join(format!(".ghostftp-db-backup-{}.tmp", uuid::Uuid::new_v4()));
    let _tmp_guard = RemoveOnDrop(tmp.clone());
    db.snapshot_to(&tmp).context("snapshot ghostftp.db")?;
    let mut db_bytes = std::fs::read(&tmp).context("read ghostftp.db snapshot")?;

    let mut archive = Archive {
        recovery,
        created_ms: crate::db::now_ms(),
        profiles_json: read_backup_config_if_present(dir, "profiles.json")?,
        bridge_json: read_backup_config_if_present(dir, "bridge.json")?,
        foldersync_json: read_backup_config_if_present(dir, "foldersync.json")?,
        ghostftp_db_b64: base64::engine::general_purpose::STANDARD.encode(&db_bytes),
        credentials: collect_credentials(dir, db, vault)?,
    };
    validate_archive(&archive)?;
    let summary = archive.summary();

    let mut plaintext = serde_json::to_vec(&archive).context("serialize archive")?;
    db_bytes.fill(0);
    clear_archive_memory(&mut archive);
    let mut gz = gzip(&plaintext).context("gzip archive")?;

    // Fresh random salt + nonce for every export.
    let mut salt = [0u8; SALT_LEN];
    let mut nonce = [0u8; NONCE_LEN];
    rand::rngs::OsRng.fill_bytes(&mut salt);
    rand::rngs::OsRng.fill_bytes(&mut nonce);

    let header = build_header(&salt, &nonce);
    let mut key = derive_key(password, &salt)?;
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key));
    let encrypted = cipher.encrypt(
        Nonce::from_slice(&nonce),
        Payload {
            msg: &gz,
            aad: &header,
        },
    );
    drop(cipher);
    key.fill(0);
    plaintext.fill(0);
    gz.fill(0);
    let ciphertext = encrypted.map_err(|_| anyhow!("encryption failed"))?;

    let mut out = header;
    out.extend_from_slice(&ciphertext);
    write_verified_export(dest, &out, password)
        .with_context(|| format!("write verified backup to {}", dest.display()))?;

    Ok(summary)
}

// The persistent OS vault, not SQLite, is the authority for the latest
// verified recovery archive. It holds a bounded receipt rather than a password.
const UPDATE_HEAD_SERVICE: &str = "com.ghostftp.update-recovery-head.v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryHead {
    manifest: RecoveryManifest,
    sha256: String,
    #[serde(default)]
    counter: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_digest: Option<String>,
}

// One persistent vault record holds both phases, so replacing a pending
// publication never discards the previous committed identity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryPublication {
    committed: Option<RecoveryHead>,
    pending: Option<RecoveryHead>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    merkle_root: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredRecoveryPublication {
    Publication(RecoveryPublication),
    Legacy(RecoveryHead),
}

const UPDATE_HISTORY_SERVICE: &str = "com.ghostftp.update-recovery-history.v1";
const RECOVERY_CHECKPOINT_INTERVAL: u64 = 256;

// Complete aligned binary subtrees are immutable vault entries. A prefix root
// is the canonical binary tree over counters 1..=count; its root lives in the
// same trusted publication as the committed head. Receipt hashes are leaves.
fn merkle_account(scope: &str, start: u64, width: u64) -> String {
    format!("{scope}:merkle:{start}:{width}")
}

fn merkle_pair(scope: &str, left: &str, right: &str) -> String {
    use sha2::{Digest, Sha256};

    let mut digest = Sha256::new();
    digest.update(b"ghostftp:update-recovery:merkle-node:v1\0");
    digest.update(scope.as_bytes());
    digest.update([0]);
    digest.update(left.as_bytes());
    digest.update(right.as_bytes());
    format!("{:x}", digest.finalize())
}

fn valid_merkle_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn read_merkle_node(scope: &str, start: u64, width: u64) -> Result<String> {
    let account = merkle_account(scope, start, width);
    let value = crate::credentials::vault_get_strict(UPDATE_HISTORY_SERVICE, &account)?
        .context("missing recovery Merkle node")?;
    anyhow::ensure!(valid_merkle_digest(&value), "invalid recovery Merkle node");
    Ok(value)
}

fn write_merkle_node(scope: &str, start: u64, width: u64, value: &str) -> Result<()> {
    anyhow::ensure!(valid_merkle_digest(value), "invalid recovery Merkle digest");
    let account = merkle_account(scope, start, width);
    match crate::credentials::vault_get_strict(UPDATE_HISTORY_SERVICE, &account)? {
        Some(existing) => {
            anyhow::ensure!(existing == value, "recovery Merkle node conflict");
        }
        None => crate::credentials::vault_set(UPDATE_HISTORY_SERVICE, &account, value)?,
    }
    anyhow::ensure!(
        read_merkle_node(scope, start, width)? == value,
        "recovery Merkle node readback failed"
    );
    Ok(())
}

// Greatest power of two strictly smaller than width (width >= 2).
fn merkle_split(width: u64) -> u64 {
    1u64 << (63 - (width - 1).leading_zeros())
}

fn merkle_range_root(scope: &str, start: u64, width: u64) -> Result<String> {
    anyhow::ensure!(width > 0, "empty Merkle range");
    if width.is_power_of_two() {
        return read_merkle_node(scope, start, width);
    }
    let split = merkle_split(width);
    let left = read_merkle_node(scope, start, split)?;
    let right = merkle_range_root(scope, start + split, width - split)?;
    Ok(merkle_pair(scope, &left, &right))
}

fn append_merkle_receipt(scope: &str, head: &RecoveryHead) -> Result<String> {
    let count = head.counter;
    anyhow::ensure!(count > 0, "invalid Merkle leaf counter");
    write_merkle_node(scope, count - 1, 1, &receipt_digest(scope, head)?)?;
    let mut width = 1u64;
    while let Some(parent_width) = width.checked_mul(2) {
        if !count.is_multiple_of(parent_width) {
            break;
        }
        let start = count - parent_width;
        let left = read_merkle_node(scope, start, width)?;
        let right = read_merkle_node(scope, start + width, width)?;
        write_merkle_node(
            scope,
            start,
            parent_width,
            &merkle_pair(scope, &left, &right),
        )?;
        width = parent_width;
    }
    merkle_range_root(scope, 0, count)
}

// Recompute a proof path from the actual receipt, never its stored leaf hash.
// Each sibling is a complete subtree or a canonical suffix of complete trees.
// The path and total reads are logarithmic; recursion is bounded by u64 bits.
fn merkle_inclusion_root(
    scope: &str,
    start: u64,
    width: u64,
    index: u64,
    leaf: &str,
) -> Result<String> {
    anyhow::ensure!(width > 0 && index < width, "invalid Merkle proof index");
    if width == 1 {
        return Ok(leaf.to_owned());
    }
    let split = merkle_split(width);
    if index < split {
        let left = merkle_inclusion_root(scope, start, split, index, leaf)?;
        let right = merkle_range_root(scope, start + split, width - split)?;
        Ok(merkle_pair(scope, &left, &right))
    } else {
        let left = read_merkle_node(scope, start, split)?;
        let right =
            merkle_inclusion_root(scope, start + split, width - split, index - split, leaf)?;
        Ok(merkle_pair(scope, &left, &right))
    }
}

fn verify_merkle_inclusion(scope: &str, count: u64, root: &str, head: &RecoveryHead) -> Result<()> {
    validate_receipt_shape(head)?;
    anyhow::ensure!(
        head.counter > 0 && head.counter <= count && valid_merkle_digest(root),
        "invalid recovery Merkle inclusion parameters"
    );
    let leaf = receipt_digest(scope, head)?;
    let observed = merkle_inclusion_root(scope, 0, count, head.counter - 1, &leaf)?;
    anyhow::ensure!(observed == root, "recovery Merkle inclusion mismatch");
    Ok(())
}

// Reconstruct both prefix roots from shared subtrees. Using the same
// subtree digest for both roots is essential: two unrelated inclusion
// checks would not establish append-only consistency.
fn merkle_consistency_roots(
    scope: &str,
    start: u64,
    old_count: u64,
    new_count: u64,
    read: &mut impl FnMut(u64, u64) -> Result<String>,
) -> Result<(String, String)> {
    anyhow::ensure!(
        old_count > 0 && old_count <= new_count,
        "invalid Merkle consistency range"
    );
    if old_count == new_count {
        let root = read(start, new_count)?;
        return Ok((root.clone(), root));
    }
    let split = merkle_split(new_count);
    if old_count <= split {
        let (old, left) = merkle_consistency_roots(scope, start, old_count, split, read)?;
        let right = read(start + split, new_count - split)?;
        Ok((old, merkle_pair(scope, &left, &right)))
    } else {
        let left = read(start, split)?;
        let (old, new) = merkle_consistency_roots(
            scope,
            start + split,
            old_count - split,
            new_count - split,
            read,
        )?;
        Ok((
            merkle_pair(scope, &left, &old),
            merkle_pair(scope, &left, &new),
        ))
    }
}

fn verify_merkle_consistency(
    scope: &str,
    old_count: u64,
    old_root: &str,
    new_count: u64,
    new_root: &str,
) -> Result<()> {
    anyhow::ensure!(
        valid_merkle_digest(old_root) && valid_merkle_digest(new_root),
        "invalid Merkle consistency digest"
    );
    let (observed_old, observed_new) =
        merkle_consistency_roots(scope, 0, old_count, new_count, &mut |start, width| {
            merkle_range_root(scope, start, width)
        })?;
    anyhow::ensure!(
        observed_old == old_root && observed_new == new_root,
        "recovery Merkle consistency mismatch"
    );
    Ok(())
}

// Portable proof carries only scoped digests and counters, never credentials,
// paths, database contents or backup passwords. The receiver must pin its
// old root independently; the JSON document is not a trusted anchor.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PortableConsistencyProof {
    format: u8,
    scope: String,
    old_count: u64,
    old_root: String,
    new_count: u64,
    new_root: String,
    nodes: Vec<String>,
}

fn portable_consistency_proof(
    scope: &str,
    old_count: u64,
    old_root: &str,
    new_count: u64,
    new_root: &str,
) -> Result<PortableConsistencyProof> {
    let mut nodes = Vec::new();
    let (observed_old, observed_new) =
        merkle_consistency_roots(scope, 0, old_count, new_count, &mut |start, width| {
            let digest = merkle_range_root(scope, start, width)?;
            nodes.push(digest.clone());
            Ok(digest)
        })?;
    anyhow::ensure!(
        observed_old == old_root && observed_new == new_root && nodes.len() <= 65,
        "portable recovery consistency mismatch"
    );
    Ok(PortableConsistencyProof {
        format: 1,
        scope: scope.into(),
        old_count,
        old_root: old_root.into(),
        new_count,
        new_root: new_root.into(),
        nodes,
    })
}

fn verify_portable_consistency(proof: &PortableConsistencyProof) -> Result<()> {
    anyhow::ensure!(
        proof.format == 1
            && valid_merkle_digest(&proof.scope)
            && valid_merkle_digest(&proof.old_root)
            && valid_merkle_digest(&proof.new_root)
            && proof.nodes.len() <= 65,
        "invalid portable consistency proof"
    );
    let mut nodes = proof.nodes.iter();
    let (old, new) = merkle_consistency_roots(
        &proof.scope,
        0,
        proof.old_count,
        proof.new_count,
        &mut |_, _| {
            let digest = nodes.next().context("missing portable proof node")?;
            anyhow::ensure!(valid_merkle_digest(digest), "invalid portable proof node");
            Ok(digest.clone())
        },
    )?;
    anyhow::ensure!(
        nodes.next().is_none() && old == proof.old_root && new == proof.new_root,
        "portable consistency proof mismatch"
    );
    Ok(())
}

// Export on the same recovery transaction path, before committing the head.
// An interrupted retry writes exactly the same proof; a conflicting existing
// proof must never be replaced. The witness operator still authorizes import.
fn persist_portable_consistency(
    dir: &Path,
    generation: uuid::Uuid,
    proof: &PortableConsistencyProof,
) -> Result<()> {
    verify_portable_consistency(proof)?;
    let path = dir
        .join(format!("pre-update-{generation}"))
        .join("consistency-proof-v1.json");
    let bytes = serde_json::to_vec(proof)?;
    match std::fs::symlink_metadata(&path) {
        Ok(meta) => {
            anyhow::ensure!(
                meta.file_type().is_file() && meta.len() == bytes.len() as u64,
                "existing portable proof is not the expected file"
            );
            anyhow::ensure!(std::fs::read(&path)? == bytes, "portable proof conflict");
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            write_private_file(&path, &bytes)?;
        }
        Err(error) => return Err(error.into()),
    }
    #[cfg(unix)]
    std::fs::File::open(path.parent().context("missing proof directory")?)?.sync_all()?;
    Ok(())
}

// Only legacy publications without a root use this migration path. The full
// receipt chain must already have been verified against the trusted head.
fn rebuild_merkle_index(scope: &str, count: u64) -> Result<String> {
    let mut root = String::new();
    for counter in 1..=count {
        let head =
            read_history_receipt(scope, counter)?.context("missing Merkle migration receipt")?;
        root = append_merkle_receipt(scope, &head)?;
    }
    anyhow::ensure!(!root.is_empty(), "empty Merkle migration");
    Ok(root)
}

fn receipt_digest(scope: &str, head: &RecoveryHead) -> Result<String> {
    use sha2::{Digest, Sha256};

    let mut digest = Sha256::new();
    digest.update(b"ghostftp:update-recovery:receipt:v1\0");
    digest.update(scope.as_bytes());
    digest.update([0]);
    digest.update(serde_json::to_vec(head)?);
    Ok(format!("{:x}", digest.finalize()))
}

fn previous_receipt_digest(scope: &str, previous: Option<&RecoveryHead>) -> Result<Option<String>> {
    // A legacy counter-zero head predates the receipt ledger.
    previous
        .filter(|head| head.counter != 0)
        .map(|head| receipt_digest(scope, head))
        .transpose()
}

fn validate_receipt_shape(head: &RecoveryHead) -> Result<()> {
    head.manifest.validate()?;
    let is_digest = |value: &str| {
        value.len() == 64
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    };
    anyhow::ensure!(is_digest(&head.sha256), "invalid recovery archive digest");
    match (head.counter, head.previous_digest.as_deref()) {
        (0 | 1, None) => Ok(()),
        (2.., Some(digest)) if is_digest(digest) => Ok(()),
        _ => anyhow::bail!("invalid recovery receipt predecessor"),
    }
}

fn read_history_receipt(scope: &str, counter: u64) -> Result<Option<RecoveryHead>> {
    let account = history_account(scope, counter);
    let Some(encoded) = crate::credentials::vault_get_strict(UPDATE_HISTORY_SERVICE, &account)?
    else {
        return Ok(None);
    };
    anyhow::ensure!(encoded.len() <= 1024, "oversized history receipt");
    let head: RecoveryHead = serde_json::from_str(&encoded)?;
    validate_receipt_shape(&head)?;
    anyhow::ensure!(head.counter == counter, "history receipt counter mismatch");
    anyhow::ensure!(
        serde_json::to_string(&head)? == encoded,
        "noncanonical recovery history receipt"
    );
    Ok(Some(head))
}

// Checkpoints are immutable-by-policy vault records for complete segments.
// The receipt chain commits to every preceding receipt; the checkpoint chain
// additionally commits to every preceding complete segment. The full audit
// still reads every receipt, so missing historical evidence cannot be skipped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryCheckpoint {
    counter: u64,
    receipt_digest: String,
    previous_checkpoint_digest: Option<String>,
}

fn checkpoint_account(scope: &str, counter: u64) -> String {
    format!("{scope}:checkpoint:{counter}")
}

fn checkpoint_digest(scope: &str, checkpoint: &RecoveryCheckpoint) -> Result<String> {
    use sha2::{Digest, Sha256};

    let mut digest = Sha256::new();
    digest.update(b"ghostftp:update-recovery:checkpoint:v1\0");
    digest.update(scope.as_bytes());
    digest.update([0]);
    digest.update(serde_json::to_vec(checkpoint)?);
    Ok(format!("{:x}", digest.finalize()))
}

fn read_checkpoint(scope: &str, counter: u64) -> Result<RecoveryCheckpoint> {
    let account = checkpoint_account(scope, counter);
    let encoded = crate::credentials::vault_get_strict(UPDATE_HISTORY_SERVICE, &account)?
        .context("missing recovery segment checkpoint")?;
    anyhow::ensure!(encoded.len() <= 1024, "oversized recovery checkpoint");
    let checkpoint: RecoveryCheckpoint = serde_json::from_str(&encoded)?;
    anyhow::ensure!(
        counter > 0
            && counter.is_multiple_of(RECOVERY_CHECKPOINT_INTERVAL)
            && checkpoint.counter == counter,
        "invalid recovery checkpoint counter"
    );
    anyhow::ensure!(
        serde_json::to_string(&checkpoint)? == encoded,
        "noncanonical recovery checkpoint"
    );
    Ok(checkpoint)
}

fn publish_checkpoint(scope: &str, head: &RecoveryHead) -> Result<()> {
    if head.counter == 0 || !head.counter.is_multiple_of(RECOVERY_CHECKPOINT_INTERVAL) {
        return Ok(());
    }
    let previous_checkpoint_digest = if head.counter == RECOVERY_CHECKPOINT_INTERVAL {
        None
    } else {
        let previous = read_checkpoint(scope, head.counter - RECOVERY_CHECKPOINT_INTERVAL)?;
        Some(checkpoint_digest(scope, &previous)?)
    };
    let checkpoint = RecoveryCheckpoint {
        counter: head.counter,
        receipt_digest: receipt_digest(scope, head)?,
        previous_checkpoint_digest,
    };
    let account = checkpoint_account(scope, head.counter);
    let encoded = serde_json::to_string(&checkpoint)?;
    match crate::credentials::vault_get_strict(UPDATE_HISTORY_SERVICE, &account)? {
        Some(existing) => {
            anyhow::ensure!(existing == encoded, "recovery checkpoint conflict");
        }
        None => crate::credentials::vault_set(UPDATE_HISTORY_SERVICE, &account, &encoded)?,
    }
    anyhow::ensure!(
        read_checkpoint(scope, head.counter)? == checkpoint,
        "recovery checkpoint readback failed"
    );
    Ok(())
}

fn verify_checkpoint(
    scope: &str,
    head: &RecoveryHead,
    later: Option<&RecoveryCheckpoint>,
) -> Result<RecoveryCheckpoint> {
    let checkpoint = read_checkpoint(scope, head.counter)?;
    anyhow::ensure!(
        checkpoint.receipt_digest == receipt_digest(scope, head)?,
        "recovery checkpoint receipt digest mismatch"
    );
    if let Some(later) = later {
        anyhow::ensure!(
            later.previous_checkpoint_digest.as_deref()
                == Some(checkpoint_digest(scope, &checkpoint)?.as_str()),
            "recovery checkpoint chain mismatch"
        );
    }
    if head.counter == RECOVERY_CHECKPOINT_INTERVAL {
        anyhow::ensure!(
            checkpoint.previous_checkpoint_digest.is_none(),
            "invalid first recovery checkpoint"
        );
    }
    Ok(checkpoint)
}

// Stream backwards from the trusted head, retaining only one predecessor.
// Verify every historical receipt, not just the current counter.
fn verify_recovery_chain(scope: &str, head: &RecoveryHead) -> Result<()> {
    validate_receipt_shape(head)?;
    if head.counter == 0 {
        return Ok(());
    }
    verify_history_receipt(scope, head)?;
    let mut current = head.clone();
    let mut checkpoint = None;
    loop {
        if current.counter.is_multiple_of(RECOVERY_CHECKPOINT_INTERVAL) {
            checkpoint = Some(verify_checkpoint(scope, &current, checkpoint.as_ref())?);
        }
        if current.counter == 1 {
            break;
        }
        let previous = read_history_receipt(scope, current.counter - 1)?
            .context("missing recovery history predecessor")?;
        anyhow::ensure!(
            current.previous_digest.as_deref() == Some(receipt_digest(scope, &previous)?.as_str()),
            "recovery history chain digest mismatch"
        );
        anyhow::ensure!(
            current.manifest.generation != previous.manifest.generation,
            "repeated adjacent recovery generation"
        );
        current = previous;
    }
    Ok(())
}

// The next write-once receipt is a local rollback witness, independent of the
// mutable head and SQLite, but not independent of a full OS-vault rollback.
fn verify_next_receipt(scope: &str, publication: &RecoveryPublication) -> Result<()> {
    let next = next_recovery_counter(publication.committed.as_ref())?;
    if let Some(receipt) = read_history_receipt(scope, next)? {
        anyhow::ensure!(
            publication.pending.as_ref() == Some(&receipt),
            "recovery head is stale or history publication conflicts"
        );
    }
    Ok(())
}

fn next_recovery_counter(previous: Option<&RecoveryHead>) -> Result<u64> {
    previous
        .map_or(0, |head| head.counter)
        .checked_add(1)
        .context("recovery generation counter exhausted")
}

fn history_account(scope: &str, counter: u64) -> String {
    format!("{scope}:{counter}")
}

// Receipts are write-once by application policy. The committed vault head
// authenticates the latest counter and its receipt; no SQLite state is trusted.
fn publish_history_receipt(scope: &str, head: &RecoveryHead) -> Result<()> {
    validate_receipt_shape(head)?;
    anyhow::ensure!(head.counter != 0, "cannot publish legacy recovery receipt");
    let account = history_account(scope, head.counter);
    let encoded = serde_json::to_string(head)?;
    match crate::credentials::vault_get_strict(UPDATE_HISTORY_SERVICE, &account)? {
        Some(existing) => {
            anyhow::ensure!(
                existing == encoded,
                "recovery history counter already occupied"
            );
        }
        None => crate::credentials::vault_set(UPDATE_HISTORY_SERVICE, &account, &encoded)?,
    }
    anyhow::ensure!(
        crate::credentials::vault_get_strict(UPDATE_HISTORY_SERVICE, &account)?.as_deref()
            == Some(encoded.as_str()),
        "recovery history receipt readback failed"
    );
    Ok(())
}

fn verify_history_receipt(scope: &str, head: &RecoveryHead) -> Result<()> {
    // Counter zero is the legacy single-head format.
    if head.counter == 0 {
        return Ok(());
    }
    let account = history_account(scope, head.counter);
    let encoded = serde_json::to_string(head)?;
    anyhow::ensure!(
        crate::credentials::vault_get_strict(UPDATE_HISTORY_SERVICE, &account)?.as_deref()
            == Some(encoded.as_str()),
        "recovery history receipt missing or changed"
    );
    Ok(())
}

fn recovery_archive_digest(dir: &Path, generation: uuid::Uuid) -> Result<String> {
    use sha2::{Digest, Sha256};

    let root = dir.join(format!("pre-update-{generation}"));
    anyhow::ensure!(
        std::fs::symlink_metadata(&root)?.file_type().is_dir(),
        "invalid recovery directory"
    );
    let path = root.join("recovery.ghostftpbak");
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    anyhow::ensure!(
        metadata.is_file() && metadata.len() <= MAX_BACKUP_FILE_BYTES,
        "invalid recovery archive"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        anyhow::ensure!(metadata.nlink() == 1, "linked recovery archive");
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        anyhow::ensure!(
            metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "redirected recovery archive"
        );
    }
    let mut reader = file.take(MAX_BACKUP_FILE_BYTES + 1);
    let mut digest = Sha256::new();
    let mut total = 0u64;
    let mut buffer = [0u8; 65536];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        digest.update(&buffer[..count]);
    }
    anyhow::ensure!(total == metadata.len(), "recovery archive size changed");
    Ok(format!("{:x}", digest.finalize()))
}

fn validate_recovery_head(dir: &Path, encoded: &str) -> Result<RecoveryHead> {
    anyhow::ensure!(encoded.len() <= 1024, "oversized recovery head");
    let head: RecoveryHead = serde_json::from_str(encoded)?;
    validate_receipt_shape(&head)?;
    anyhow::ensure!(
        recovery_archive_digest(dir, head.manifest.generation)? == head.sha256,
        "recovery archive disagrees with persistent trust anchor"
    );
    Ok(head)
}

fn load_recovery_publication(dir: &Path, scope: &str) -> Result<RecoveryPublication> {
    match crate::credentials::vault_get_strict(UPDATE_HEAD_SERVICE, scope)? {
        Some(encoded) => {
            anyhow::ensure!(encoded.len() <= 2048, "oversized recovery publication");
            let publication = match serde_json::from_str(&encoded)? {
                StoredRecoveryPublication::Publication(value) => value,
                StoredRecoveryPublication::Legacy(head) => RecoveryPublication {
                    committed: Some(head),
                    pending: None,
                    merkle_root: None,
                },
            };
            for head in publication
                .committed
                .iter()
                .chain(publication.pending.iter())
            {
                validate_recovery_head(dir, &serde_json::to_string(head)?)?;
            }
            if let Some(head) = &publication.committed {
                verify_recovery_chain(scope, head)?;
                if let Some(root) = &publication.merkle_root {
                    anyhow::ensure!(
                        merkle_range_root(scope, 0, head.counter)? == *root,
                        "recovery Merkle root mismatch"
                    );
                    verify_merkle_inclusion(scope, head.counter, root, head)?;
                }
            } else {
                anyhow::ensure!(publication.merkle_root.is_none(), "orphan Merkle root");
            }
            if let Some(pending) = &publication.pending {
                anyhow::ensure!(
                    pending.counter == next_recovery_counter(publication.committed.as_ref())?,
                    "invalid pending recovery counter"
                );
                anyhow::ensure!(
                    pending.previous_digest
                        == previous_receipt_digest(scope, publication.committed.as_ref())?,
                    "pending recovery predecessor digest mismatch"
                );
                anyhow::ensure!(
                    publication.committed.as_ref().is_none_or(|head| {
                        head.manifest.generation != pending.manifest.generation
                    }),
                    "duplicate recovery generation"
                );
            }
            anyhow::ensure!(
                publication.committed.is_some() || publication.pending.is_some(),
                "empty persistent recovery publication"
            );
            verify_next_receipt(scope, &publication)?;
            Ok(publication)
        }
        None => {
            verify_next_receipt(scope, &RecoveryPublication::default())?;
            // Missing anchor is not first use when generation evidence exists.
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                anyhow::ensure!(
                    !entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("pre-update-"),
                    "recovery anchor missing; preserve existing generations for review"
                );
            }
            Ok(RecoveryPublication::default())
        }
    }
}

fn store_recovery_publication(scope: &str, publication: &RecoveryPublication) -> Result<()> {
    let encoded = serde_json::to_string(publication)?;
    anyhow::ensure!(encoded.len() <= 2048, "oversized recovery publication");
    crate::credentials::vault_set(UPDATE_HEAD_SERVICE, scope, &encoded)?;
    anyhow::ensure!(
        crate::credentials::vault_get_strict(UPDATE_HEAD_SERVICE, scope)?.as_deref()
            == Some(encoded.as_str()),
        "recovery publication readback failed"
    );
    Ok(())
}

// Reconcile only the two journal identities authorized by the persistent
// publication. Never install, restore user data or accept an unrelated journal.
fn reconcile_recovery_publication(dir: &Path, db: &Db, scope: &str) -> Result<RecoveryPublication> {
    let mut publication = load_recovery_publication(dir, scope)?;
    if let Some(head) = publication
        .committed
        .as_ref()
        .filter(|head| head.counter > 0 && publication.merkle_root.is_none())
    {
        publication.merkle_root = Some(rebuild_merkle_index(scope, head.counter)?);
        store_recovery_publication(scope, &publication)?;
    }
    if let Some(pending) = publication.pending.clone() {
        if ensure_head_matches_journal(Some(&pending), db).is_err() {
            ensure_head_matches_journal(publication.committed.as_ref(), db)?;
        }
        // Repeat the checkpoint even if a prior attempt wrote the journal
        // before reporting a busy WAL. This operation is idempotent.
        crate::manual_update::record_attempt(
            db,
            &pending.manifest.source,
            &pending.manifest.target,
            pending.manifest.generation,
        )
        .map_err(anyhow::Error::msg)?;
        ensure_head_matches_journal(Some(&pending), db)?;
        publish_history_receipt(scope, &pending)?;
        publish_checkpoint(scope, &pending)?;
        let root = append_merkle_receipt(scope, &pending)?;
        verify_merkle_inclusion(scope, pending.counter, &root, &pending)?;
        if let Some(previous) = &publication.committed {
            if previous.counter > 0 {
                let old_root = publication
                    .merkle_root
                    .as_deref()
                    .context("missing committed Merkle root")?;
                verify_merkle_consistency(
                    scope,
                    previous.counter,
                    old_root,
                    pending.counter,
                    &root,
                )?;
                let proof = portable_consistency_proof(
                    scope,
                    previous.counter,
                    old_root,
                    pending.counter,
                    &root,
                )?;
                persist_portable_consistency(dir, pending.manifest.generation, &proof)?;
            }
        }
        publication.merkle_root = Some(root);
        publication.committed = Some(pending);
        publication.pending = None;
        store_recovery_publication(scope, &publication)?;
    }
    ensure_head_matches_journal(publication.committed.as_ref(), db)?;
    Ok(publication)
}

fn ensure_head_matches_journal(head: Option<&RecoveryHead>, db: &Db) -> Result<()> {
    let identity = crate::manual_update::recovery_identity(db)?;
    match (head, identity) {
        (None, None) => Ok(()),
        (Some(head), Some((generation, source, target)))
            if head.manifest.generation.to_string() == generation
                && head.manifest.source == source
                && head.manifest.target == target =>
        {
            Ok(())
        }
        _ => anyhow::bail!("update journal disagrees with persistent recovery head"),
    }
}

pub(crate) fn check_update_catalog(dir: &Path, db: &Db) -> Result<()> {
    let _lock = db.recovery_lock()?;
    reconcile_recovery_publication(dir, db, &db.recovery_scope()?)?;
    Ok(())
}

/// Create a new, independently decryptable recovery generation. The caller
/// supplies a recovery password; no password is written to app settings.
pub(crate) fn prepare_update_backup(
    dir: &Path,
    db: &Db,
    password: &str,
    source: &str,
    target: &str,
) -> Result<uuid::Uuid> {
    let _lock = db.recovery_lock()?;
    let scope = db.recovery_scope()?;
    let mut publication = reconcile_recovery_publication(dir, db, &scope)?;
    let counter = next_recovery_counter(publication.committed.as_ref())?;
    let previous_digest = previous_receipt_digest(&scope, publication.committed.as_ref())?;
    let generation =
        prepare_update_backup_with_vault(dir, db, password, source, target, &mut OsVault)?;
    let head = RecoveryHead {
        manifest: RecoveryManifest {
            generation,
            source: source.into(),
            target: target.into(),
        },
        sha256: recovery_archive_digest(dir, generation)?,
        counter,
        previous_digest,
    };
    publication.pending = Some(head);
    store_recovery_publication(&scope, &publication)?;
    // The same recovery path is used after a crash. Retain the cross-process
    // lock through durable journal checkpoint and committed vault publication.
    reconcile_recovery_publication(dir, db, &scope)?;
    Ok(generation)
}

fn prepare_update_backup_with_vault(
    dir: &Path,
    db: &Db,
    password: &str,
    source: &str,
    target: &str,
    vault: &mut impl RestoreVault,
) -> Result<uuid::Uuid> {
    validate_export_password(password)?;
    let generation = uuid::Uuid::new_v4();
    let manifest = RecoveryManifest {
        generation,
        source: source.into(),
        target: target.into(),
    };
    manifest.validate()?;
    let root = dir.join(format!("pre-update-{generation}"));
    let builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder
        .create(&root)
        .context("create new recovery generation")?;
    let destination = root.join("recovery.ghostftpbak");
    export_with_manifest(
        dir,
        db,
        password,
        &destination,
        vault,
        Some(manifest.clone()),
    )?;
    verify_update_generation(&root, password, &manifest)?;
    #[cfg(unix)]
    std::fs::File::open(dir)
        .and_then(|directory| directory.sync_all())
        .context("sync recovery generation directory metadata")?;
    Ok(generation)
}

/// Read-only restore preflight for an expected generation. A different valid
/// backup encrypted with the same password must never satisfy this identity.
fn verify_update_generation(
    root: &Path,
    password: &str,
    expected: &RecoveryManifest,
) -> Result<()> {
    expected.validate()?;
    let destination = root.join("recovery.ghostftpbak");
    anyhow::ensure!(
        std::fs::symlink_metadata(&destination)?
            .file_type()
            .is_file(),
        "recovery archive must be a regular file"
    );
    let archive = decrypt(password, &destination)?;
    anyhow::ensure!(
        archive.recovery.as_ref() == Some(expected),
        "recovery generation identity or version lineage mismatch"
    );
    let bytes = zeroize::Zeroizing::new(
        base64::engine::general_purpose::STANDARD
            .decode(&archive.ghostftp_db_b64)
            .context("decode recovery snapshot")?,
    );
    validate_sqlite_restore_bytes(root, &bytes)
}

/// Inspect an existing backup without applying it — decrypts + returns the
/// summary (used by the UI to show "what's inside" before restoring).
pub fn inspect(password: &str, src: &Path) -> Result<BackupSummary> {
    Ok(decrypt(password, src)?.summary())
}

/// Verify a decrypted SQLite snapshot *before* changing any OS credentials.
/// Base64 decoding is not evidence that a validly encrypted archive carries
/// a usable SQLite database.
fn validate_sqlite_restore_bytes(dir: &Path, bytes: &[u8]) -> Result<()> {
    anyhow::ensure!(
        bytes.starts_with(b"SQLite format 3\0") && bytes.len() >= 100,
        "backup contains an invalid SQLite database header"
    );
    let path = dir.join(format!(
        ".ghostftp-restore-validation-{}.db",
        uuid::Uuid::new_v4()
    ));
    let _guard = RemoveOnDrop(path.clone());
    // SQLite may create transient WAL/SHM peers even for a read-only
    // connection to a WAL-mode snapshot. None may be left behind containing
    // private state after validation or a failed import.
    let mut wal_path = path.as_os_str().to_os_string();
    wal_path.push("-wal");
    let _wal_guard = RemoveOnDrop(PathBuf::from(wal_path));
    let mut shm_path = path.as_os_str().to_os_string();
    shm_path.push("-shm");
    let _shm_guard = RemoveOnDrop(PathBuf::from(shm_path));
    write_private_file(&path, bytes).context("stage SQLite integrity verification")?;
    let conn =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .context("open SQLite backup for integrity verification")?;
    let integrity: String = conn
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .context("check SQLite backup consistency")?;
    anyhow::ensure!(integrity == "ok", "backup SQLite integrity check failed");
    Ok(())
}

// ---- Import / restore ----

/// Decrypt `src` and restore it into `dir`. When `defer` is true (the GUI, whose
/// app has files open), config + DB files are *staged* as `<name>.restore` and
/// applied at the next startup by [`apply_pending_restore`]; credentials go
/// straight to the keychain. When false (the CLI, no running app), everything is
/// applied immediately.
pub fn import(dir: &Path, password: &str, src: &Path, defer: bool) -> Result<BackupSummary> {
    import_with_vault(dir, password, src, defer, &mut OsVault)
}

fn import_with_vault(
    dir: &Path,
    password: &str,
    src: &Path,
    defer: bool,
    vault: &mut impl RestoreVault,
) -> Result<BackupSummary> {
    let archive = decrypt(password, src)?;
    let summary = archive.summary();

    // Validate the DB payload before modifying credentials or staging anything.
    let mut db_bytes = base64::engine::general_purpose::STANDARD
        .decode(archive.ghostftp_db_b64.as_bytes())
        .context("decode ghostftp.db snapshot")?;
    // Validate the actual database contents, not merely Base64. A malformed
    // snapshot must not alter the keyring or the user's existing local state.
    if let Err(error) = validate_sqlite_restore_bytes(dir, &db_bytes) {
        db_bytes.fill(0);
        return Err(error);
    }

    // A pending restore belongs to a previous operation; never overwrite it
    // or silently delete its staging when the archive omits an optional file.
    for name in [
        "profiles.json",
        "bridge.json",
        "foldersync.json",
        "ghostftp.db",
    ] {
        match std::fs::symlink_metadata(dir.join(format!("{name}.restore"))) {
            Ok(_) => bail!("A staged restore already exists; complete recovery before importing another backup"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("inspect staged restore target"),
        }
    }

    // Read prior secrets before the first mutation; on subsequent staging
    // errors restore the original vault and remove only files staged by us.
    let previous = restore_credentials_with_vault(&archive.credentials, vault)
        .context("restore backup credentials")?;
    let mut staged_paths = Vec::new();
    let stage_result = (|| -> Result<()> {
        for (name, value) in [
            ("profiles.json", archive.profiles_json.as_deref()),
            ("bridge.json", archive.bridge_json.as_deref()),
            ("foldersync.json", archive.foldersync_json.as_deref()),
        ] {
            if let Some(value) = value {
                stage_opt(dir, name, Some(value))?;
                staged_paths.push(dir.join(format!("{name}.restore")));
            }
        }
        write_private_file(&dir.join("ghostftp.db.restore"), &db_bytes)
            .context("stage ghostftp.db")?;
        staged_paths.push(dir.join("ghostftp.db.restore"));
        Ok(())
    })();
    db_bytes.fill(0);
    if stage_result.is_err() {
        let rollback = rollback_restored_credentials(&archive.credentials, &previous, vault);
        for staged_path in staged_paths {
            let _ = std::fs::remove_file(staged_path);
        }
        rollback.context("backup staging failed and OS vault rollback needs recovery")?;
        bail!("Backup staging failed; prior credentials were restored");
    }
    if !defer {
        apply_pending_restore(dir).context("apply restored configuration and SQLite snapshot")?;
    }
    Ok(summary)
}

/// A missing restore file is ordinary; a symlink, directory, or unreadable
/// path is NOT. Never interpret an inaccessible user file as an empty restore.
fn regular_file_if_present(path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => {
            anyhow::ensure!(
                metadata.file_type().is_file(),
                "restore path is not a regular file"
            );
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).context("inspect staged restore file"),
    }
}

fn rollback_database_files(moved: &[(PathBuf, PathBuf)]) -> Result<()> {
    for (original, recovery) in moved.iter().rev() {
        std::fs::rename(recovery, original)
            .context("restore original SQLite file after failed promotion")?;
    }
    Ok(())
}

/// Commit an already-staged SQLite snapshot only after validating it.
/// Previous database, WAL and SHM files are kept in unique recovery siblings;
/// they are NEVER removed before the new snapshot is in place.
/// Pure preflight of a staged SQLite image. No live database file is moved
/// until this succeeds. Retain any user-provided invalid staging for recovery.
fn validate_staged_database(dir: &Path) -> Result<bool> {
    let staged = dir.join("ghostftp.db.restore");
    if !regular_file_if_present(&staged)? {
        return Ok(false);
    }
    for suffix in ["-wal", "-shm"] {
        if regular_file_if_present(&dir.join(format!("ghostftp.db.restore{suffix}")))? {
            anyhow::bail!("staged SQLite restore has unexpected WAL/SHM sidecars");
        }
    }
    // The read-only SQLite integrity check can itself create transient
    // WAL/SHM sidecars for a WAL-mode snapshot. They were absent above, so
    // guard and remove only the sidecars created during this validation.
    let _wal_guard = RemoveOnDrop(dir.join("ghostftp.db.restore-wal"));
    let _shm_guard = RemoveOnDrop(dir.join("ghostftp.db.restore-shm"));
    let candidate =
        rusqlite::Connection::open_with_flags(&staged, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .context("open staged SQLite backup read-only")?;
    let integrity: String = candidate
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .context("validate staged SQLite backup integrity")?;
    anyhow::ensure!(
        integrity == "ok",
        "staged SQLite backup failed integrity check"
    );
    Ok(true)
}

/// Complete the non-mutating checks before any restore file is promoted.
/// A stale corrupt restore must not prevent a healthy installed app from
/// opening, nor be mistaken for authorization to erase existing data.
/// Refuse an application update while a previously staged backup awaits restart.
pub(crate) fn ensure_no_pending_restore(dir: &Path) -> Result<()> {
    for name in CONFIG_FILES
        .iter()
        .copied()
        .chain(std::iter::once("ghostftp.db"))
    {
        match std::fs::symlink_metadata(dir.join(format!("{name}.restore"))) {
            Ok(_) => bail!("Complete the pending backup restore before updating"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("inspect pending restore"),
        }
    }
    Ok(())
}

pub fn preflight_pending_restore(dir: &Path) -> Result<()> {
    validate_staged_database(dir)?;
    for name in CONFIG_FILES {
        let staged = dir.join(format!("{name}.restore"));
        if !regular_file_if_present(&staged)? {
            continue;
        }
        let bytes =
            std::fs::read(&staged).with_context(|| format!("read staged backup config {name}"))?;
        if *name == "profiles.json" {
            let profiles: Vec<crate::profiles::ConnectionProfile> =
                serde_json::from_slice(&bytes).context("invalid staged profile metadata")?;
            for profile in profiles {
                let unsafe_secret = match profile.auth {
                    crate::profiles::AuthMethod::Password { password } => !password.is_empty(),
                    crate::profiles::AuthMethod::Key { passphrase, .. } => {
                        passphrase.as_deref().is_some_and(|value| !value.is_empty())
                    }
                    _ => false,
                };
                anyhow::ensure!(
                    !unsafe_secret,
                    "staged profiles contain unprotected credentials"
                );
            }
        } else {
            serde_json::from_slice::<serde_json::Value>(&bytes)
                .with_context(|| format!("invalid staged configuration {name}"))?;
        }
    }
    Ok(())
}

/// Promote only a valid staged SQLite snapshot, retaining all prior DB files.
fn promote_staged_database(dir: &Path) -> Result<()> {
    if !validate_staged_database(dir)? {
        return Ok(());
    }
    let staged = dir.join("ghostftp.db.restore");

    let recovery_base = format!("ghostftp.db.before-restore-{}", uuid::Uuid::new_v4());
    let mut to_move = Vec::new();
    for suffix in ["", "-wal", "-shm"] {
        let original = dir.join(format!("ghostftp.db{suffix}"));
        if regular_file_if_present(&original)? {
            let recovery = dir.join(format!("{recovery_base}{suffix}"));
            anyhow::ensure!(
                !regular_file_if_present(&recovery)?,
                "database recovery destination already exists"
            );
            to_move.push((original, recovery));
        }
    }

    // Never process orphan WAL/SHM files as disposable leftovers: a damaged
    // SQLite installation may still need those files for manual recovery.
    if !to_move.is_empty() && !to_move.iter().any(|(p, _)| p == &dir.join("ghostftp.db")) {
        anyhow::bail!("orphan SQLite WAL/SHM files require recovery before restoring");
    }

    let mut moved = Vec::new();
    for (original, recovery) in to_move {
        if let Err(error) = std::fs::rename(&original, &recovery) {
            rollback_database_files(&moved)
                .context("could not roll back a partially staged database recovery")?;
            return Err(error).context("preserve original SQLite file before restore");
        }
        moved.push((original, recovery));
    }

    if let Err(error) = std::fs::rename(&staged, dir.join("ghostftp.db")) {
        rollback_database_files(&moved)
            .context("failed restore promotion and could not roll back original database")?;
        return Err(error).context("promote checked SQLite restore snapshot");
    }
    Ok(())
}

/// At startup, before opening SQLite, promote a pending database and then its
/// configs. Never swallow filesystem errors: on failure startup must stop so
/// the user's remaining original/recovery files are not silently replaced.
pub fn apply_pending_restore(dir: &Path) -> Result<()> {
    preflight_pending_restore(dir)?;
    promote_staged_database(dir)?;
    for name in CONFIG_FILES {
        let staged = dir.join(format!("{name}.restore"));
        if regular_file_if_present(&staged)? {
            std::fs::rename(&staged, dir.join(name))
                .with_context(|| format!("promote staged configuration {name}"))?;
        }
    }
    Ok(())
}

fn stage_opt(dir: &Path, name: &str, content: Option<&str>) -> Result<()> {
    let staged = dir.join(format!("{name}.restore"));
    match content {
        Some(c) => {
            write_private_file(&staged, c.as_bytes()).with_context(|| format!("stage {name}"))?
        }
        // Nothing to restore for this file — clear any leftover staging.
        None => {
            let _ = std::fs::remove_file(&staged);
        }
    }
    Ok(())
}

// ---- Crypto helpers ----

fn build_header(salt: &[u8; SALT_LEN], nonce: &[u8; NONCE_LEN]) -> Vec<u8> {
    let mut h = Vec::with_capacity(MAGIC.len() + 1 + SALT_LEN + NONCE_LEN);
    h.extend_from_slice(MAGIC);
    h.push(VERSION);
    h.extend_from_slice(salt);
    h.extend_from_slice(nonce);
    h
}

fn derive_key(password: &str, salt: &[u8]) -> Result<[u8; 32]> {
    let params = Params::new(ARGON_MEM_KIB, ARGON_TIME, ARGON_LANES, Some(32))
        .map_err(|e| anyhow!("argon2 params: {e}"))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; 32];
    argon
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| anyhow!("argon2 key derivation: {e}"))?;
    Ok(key)
}

// Limit bytes on the opened stream, not just the preceding metadata check.
// This preserves the v1 archive format; it is not the chunked AEAD engine.
fn read_bounded_backup(reader: impl Read, max_bytes: u64) -> Result<Vec<u8>> {
    let sentinel = max_bytes
        .checked_add(1)
        .context("invalid backup size limit")?;
    let mut bytes = Vec::new();
    reader.take(sentinel).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 <= max_bytes,
        "Ghost FTP backup exceeds the maximum supported size"
    );
    Ok(bytes)
}

fn decrypt(password: &str, src: &Path) -> Result<Archive> {
    validate_decrypt_password(password)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC);
    let file = options
        .open(src)
        .with_context(|| format!("open backup {}", src.display()))?;
    let metadata = file.metadata().context("inspect opened backup")?;
    anyhow::ensure!(metadata.is_file(), "backup must be a regular file");
    anyhow::ensure!(
        metadata.len() <= MAX_BACKUP_FILE_BYTES,
        "Ghost FTP backup exceeds the maximum supported size"
    );
    let bytes = read_bounded_backup(file, MAX_BACKUP_FILE_BYTES)
        .with_context(|| format!("read backup {}", src.display()))?;
    anyhow::ensure!(
        bytes.len() as u64 == metadata.len(),
        "backup size changed while reading"
    );
    let header_len = MAGIC.len() + 1 + SALT_LEN + NONCE_LEN;
    if bytes.len() < header_len + 16 {
        bail!("not a Ghost FTP backup file (too short)");
    }
    if &bytes[..MAGIC.len()] != MAGIC {
        bail!("not a Ghost FTP backup file (bad magic)");
    }
    let version = bytes[MAGIC.len()];
    if version != VERSION {
        bail!("unsupported backup version {version}");
    }
    let salt = &bytes[MAGIC.len() + 1..MAGIC.len() + 1 + SALT_LEN];
    let nonce = &bytes[MAGIC.len() + 1 + SALT_LEN..header_len];
    let header = &bytes[..header_len];
    let ciphertext = &bytes[header_len..];

    let mut key = derive_key(password, salt)?;
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key));
    let decrypted = cipher.decrypt(
        Nonce::from_slice(nonce),
        Payload {
            msg: ciphertext,
            aad: header,
        },
    );
    drop(cipher);
    key.fill(0);
    let mut gz = decrypted.map_err(|_| anyhow!("wrong password, or the backup is corrupt"))?;
    let mut plaintext = gunzip_bounded(&gz).context("gunzip archive")?;
    gz.fill(0);
    let parsed = serde_json::from_slice::<Archive>(&plaintext).context("parse archive");
    plaintext.fill(0);
    let archive = parsed?;
    validate_archive(&archive)?;
    Ok(archive)
}

fn gzip(data: &[u8]) -> Result<Vec<u8>> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(data)?;
    Ok(enc.finish()?)
}

fn gunzip_bounded(data: &[u8]) -> Result<Vec<u8>> {
    let dec = flate2::read::GzDecoder::new(data);
    let mut limited = dec.take(MAX_DECOMPRESSED_BYTES as u64 + 1);
    let mut out = Vec::new();
    limited.read_to_end(&mut out)?;
    if out.len() > MAX_DECOMPRESSED_BYTES {
        out.fill(0);
        bail!("Ghost FTP backup expands beyond the maximum supported size");
    }
    Ok(out)
}

// ---- Credential enumeration ----

/// Pull every keychain secret a restore needs: the app's own service keys (from
/// the `ghostftp.db` manifest) plus each profile's OAuth tokens across the known
/// cloud providers. Best-effort — a missing entry is simply skipped.
fn collect_credentials(dir: &Path, db: &Db, vault: &mut impl RestoreVault) -> Result<Vec<Cred>> {
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut out: Vec<Cred> = Vec::new();

    let mut take = |service: &str, account: &str, required: bool| -> Result<()> {
        if !credential_target_allowed(service, account) {
            bail!("backup credential inventory contains an invalid target");
        }
        if !seen.insert((service.to_string(), account.to_string())) {
            return Ok(());
        }
        match vault.get(service, account)? {
            Some(secret) => out.push(Cred {
                service: service.to_string(),
                account: account.to_string(),
                secret,
            }),
            None if required => {
                bail!("OS vault is missing a credential recorded in the backup manifest")
            }
            None => {}
        }
        Ok(())
    };

    // A damaged/unreadable manifest is not proof that no credentials exist.
    for (service, account) in db
        .list_keychain()
        .context("read backup credential manifest")?
    {
        take(&service, &account, true)?;
    }

    // OAuth tokens are optional for profiles without that provider. Absence is
    // normal; a vault read failure is not and must abort the entire backup.
    match std::fs::read(dir.join("profiles.json")) {
        Ok(bytes) => {
            let profiles: Vec<crate::profiles::ConnectionProfile> =
                serde_json::from_slice(&bytes).context("read valid backup profile metadata")?;
            for profile in profiles {
                let service = match profile.protocol.as_str() {
                    "dropbox" => Some(crate::session::dropbox::DROPBOX_SERVICE),
                    "onedrive" => Some(crate::session::onedrive::ONEDRIVE_SERVICE),
                    "gdrive" => Some(crate::session::gdrive::GDRIVE_SERVICE),
                    "box" => Some(crate::session::boxdrive::BOX_SERVICE),
                    _ => None,
                };
                if let Some(service) = service {
                    take(service, &profile.id, false)?;
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).context("read backup profile metadata"),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, content: &str) {
        std::fs::write(dir.join(name), content).unwrap();
    }

    #[test]
    fn round_trips_export_import() {
        let src_dir = std::env::temp_dir().join(format!("ghostftp_bak_src_{}", std::process::id()));
        let dst_dir = std::env::temp_dir().join(format!("ghostftp_bak_dst_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&src_dir);
        let _ = std::fs::remove_dir_all(&dst_dir);
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&dst_dir).unwrap();

        // Seed a source app-data dir with configs + a real ghostftp.db.
        write(
            &src_dir,
            "profiles.json",
            r#"[{"id":"p1","name":"Box A","protocol":"sftp","host":"h","port":22,"username":"u","auth":{"kind":"agent"}}]"#,
        );
        write(&src_dir, "bridge.json", r#"{"enabled":true}"#);
        write(&src_dir, "foldersync.json", r#"{"pairs":[]}"#);
        {
            let db = Db::open(&src_dir.join("ghostftp.db")).unwrap();
            db.settings_set("appTheme", "\"nord\"").unwrap();
            db.upsert_snippet("s1", "List", "ls -la", None).unwrap();
        }

        let backup =
            std::env::temp_dir().join(format!("ghostftp_bak_{}.ghostftpbak", std::process::id()));
        let _ = std::fs::remove_file(&backup);
        let db = Db::open(&src_dir.join("ghostftp.db")).unwrap();
        // Earlier versions used a predictable snapshot name. It might have
        // been left behind by an interrupted run; no fresh export may erase it.
        let legacy_temp = src_dir.join("ghostftp.db.backup.tmp");
        std::fs::write(&legacy_temp, b"pre-existing file must survive").unwrap();
        let summary = export(&src_dir, &db, "correct horse", &backup).unwrap();
        assert_eq!(summary.profiles, 1);
        assert_eq!(
            std::fs::read(&legacy_temp).unwrap(),
            b"pre-existing file must survive"
        );
        assert!(
            std::fs::read_dir(&src_dir).unwrap().all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".ghostftp-db-backup-")),
            "no unique SQLite export snapshot may remain after success"
        );
        assert!(summary.has_bridge && summary.has_sync);
        assert!(summary.db_bytes > 0);
        drop(db);

        // Wrong password must fail cleanly (GCM tag mismatch).
        assert!(import(&dst_dir, "wrong password", &backup, false).is_err());
        // Nothing should have been written on the failed import.
        assert!(!dst_dir.join("profiles.json").exists());

        // Correct password restores everything into the fresh dir.
        let restored = import(&dst_dir, "correct horse", &backup, false).unwrap();
        assert_eq!(restored.profiles, 1);
        assert_eq!(
            std::fs::read_to_string(dst_dir.join("profiles.json")).unwrap(),
            std::fs::read_to_string(src_dir.join("profiles.json")).unwrap()
        );
        assert_eq!(
            std::fs::read_to_string(dst_dir.join("bridge.json")).unwrap(),
            r#"{"enabled":true}"#
        );
        // The restored DB carries the seeded settings + snippet.
        let rdb = Db::open(&dst_dir.join("ghostftp.db")).unwrap();
        assert_eq!(
            rdb.settings_get("appTheme").unwrap().as_deref(),
            Some("\"nord\"")
        );
        assert_eq!(rdb.list_snippets().unwrap().len(), 1);

        drop(rdb);
        let _ = std::fs::remove_dir_all(&src_dir);
        let _ = std::fs::remove_dir_all(&dst_dir);
        let _ = std::fs::remove_file(&backup);
    }

    #[derive(Default)]
    struct TestVault {
        values: std::collections::HashMap<(String, String), String>,
        fail_read: bool,
        fail_write_at: Option<usize>,
        write_count: usize,
    }

    impl RestoreVault for TestVault {
        fn get(&mut self, service: &str, account: &str) -> Result<Option<String>> {
            if self.fail_read {
                bail!("simulated locked OS vault");
            }
            Ok(self
                .values
                .get(&(service.to_string(), account.to_string()))
                .cloned())
        }

        fn put(&mut self, service: &str, account: &str, secret: &str) -> Result<()> {
            self.write_count += 1;
            if self.fail_write_at == Some(self.write_count) {
                bail!("simulated OS vault write fault");
            }
            self.values.insert(
                (service.to_string(), account.to_string()),
                secret.to_string(),
            );
            Ok(())
        }

        fn remove(&mut self, service: &str, account: &str) -> Result<()> {
            self.values
                .remove(&(service.to_string(), account.to_string()));
            Ok(())
        }
    }

    fn test_credential(account: &str, secret: &str) -> Cred {
        Cred {
            service: crate::credentials::SERVICE.to_string(),
            account: account.to_string(),
            secret: secret.to_string(),
        }
    }

    #[test]
    fn pre_update_generation_keeps_previous_recovery_and_requires_password() {
        let dir =
            std::env::temp_dir().join(format!("ghostftp-pre-update-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let db = Db::open(&dir.join("ghostftp.db")).unwrap();
        db.settings_set("theme", "\"before\"").unwrap();
        let mut vault = TestVault::default();
        let source = "0.99.92";
        let target = "0.99.93";
        assert!(
            prepare_update_backup_with_vault(&dir, &db, "short", source, target, &mut vault)
                .is_err()
        );
        assert!(prepare_update_backup_with_vault(
            &dir,
            &db,
            "test recovery password",
            target,
            source,
            &mut vault
        )
        .is_err());
        let password = "test recovery password";
        let first =
            prepare_update_backup_with_vault(&dir, &db, password, source, target, &mut vault)
                .unwrap();
        let first_path = dir
            .join(format!("pre-update-{first}"))
            .join("recovery.ghostftpbak");
        let original = std::fs::read(&first_path).unwrap();
        db.settings_set("theme", "\"after\"").unwrap();
        let second =
            prepare_update_backup_with_vault(&dir, &db, password, source, target, &mut vault)
                .unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read(&first_path).unwrap(), original);
        assert!(inspect(password, &first_path).is_ok());
        assert!(inspect("wrong recovery password", &first_path).is_err());
        let expected = RecoveryManifest {
            generation: first,
            source: source.into(),
            target: target.into(),
        };
        let first_root = first_path.parent().unwrap();
        let second_root = dir.join(format!("pre-update-{second}"));
        assert!(verify_update_generation(first_root, password, &expected).is_ok());
        let head = RecoveryHead {
            manifest: expected.clone(),
            sha256: recovery_archive_digest(&dir, first).unwrap(),
            counter: 1,
            previous_digest: None,
        };
        let encoded = serde_json::to_string(&head).unwrap();
        assert_eq!(validate_recovery_head(&dir, &encoded).unwrap(), head);
        assert!(ensure_head_matches_journal(Some(&head), &db).is_err());
        crate::manual_update::record_attempt(&db, source, target, first).unwrap();
        assert!(ensure_head_matches_journal(Some(&head), &db).is_ok());
        crate::manual_update::record_attempt(&db, source, "0.99.94", first).unwrap();
        assert!(ensure_head_matches_journal(Some(&head), &db).is_err());
        // Substitution with a different valid ciphertext must fail before restore.
        let second_path = second_root.join("recovery.ghostftpbak");
        std::fs::copy(&second_path, &first_path).unwrap();
        assert!(validate_recovery_head(&dir, &encoded).is_err());
        std::fs::write(&first_path, &original).unwrap();
        assert!(validate_recovery_head(&dir, &encoded).is_ok());
        assert!(verify_update_generation(&second_root, password, &expected).is_err());
        let wrong_target = RecoveryManifest {
            target: "0.99.94".into(),
            ..expected
        };
        assert!(verify_update_generation(first_root, password, &wrong_target).is_err());

        // Simulate process interruption at the vault/journal boundaries with
        // an isolated persistent test vault; never access the user's vault.
        crate::credentials::configure_recovery_test_vault(dir.join("test-vault"), None);
        let scope = db.recovery_scope().unwrap();
        let pending = RecoveryPublication {
            committed: None,
            pending: Some(head.clone()),
            merkle_root: None,
        };
        store_recovery_publication(&scope, &pending).unwrap();
        // An unrelated journal is not automatically overwritten.
        assert!(reconcile_recovery_publication(&dir, &db, &scope).is_err());
        db.settings_delete(crate::manual_update::UPDATE_ATTEMPT_KEY)
            .unwrap();
        let committed = reconcile_recovery_publication(&dir, &db, &scope).unwrap();
        assert_eq!(committed.committed.as_ref(), Some(&head));
        assert!(committed.pending.is_none());
        assert_eq!(next_recovery_counter(Some(&head)).unwrap(), 2);
        let second_head = RecoveryHead {
            manifest: RecoveryManifest {
                generation: second,
                source: source.into(),
                target: target.into(),
            },
            sha256: recovery_archive_digest(&dir, second).unwrap(),
            counter: 2,
            previous_digest: Some(receipt_digest(&scope, &head).unwrap()),
        };
        let pending = RecoveryPublication {
            committed: Some(head.clone()),
            pending: Some(second_head.clone()),
            merkle_root: committed.merkle_root.clone(),
        };
        store_recovery_publication(&scope, &pending).unwrap();
        // Simulate a crash after the journal checkpoint but before commit.
        crate::manual_update::record_attempt(&db, source, target, second).unwrap();
        let committed = reconcile_recovery_publication(&dir, &db, &scope).unwrap();
        assert_eq!(committed.committed.as_ref(), Some(&second_head));
        assert!(committed.pending.is_none());
        verify_recovery_chain(&scope, &second_head).unwrap();
        let stale = RecoveryPublication {
            committed: Some(head.clone()),
            pending: None,
            merkle_root: Some(merkle_range_root(&scope, 0, 1).unwrap()),
        };
        store_recovery_publication(&scope, &stale).unwrap();
        assert!(load_recovery_publication(&dir, &scope).is_err());
        store_recovery_publication(&scope, &committed).unwrap();

        let account = history_account(&scope, 1);
        let mut tampered = head.clone();
        tampered.manifest.target = "0.99.94".into();
        crate::credentials::vault_set(
            UPDATE_HISTORY_SERVICE,
            &account,
            &serde_json::to_string(&tampered).unwrap(),
        )
        .unwrap();
        assert!(load_recovery_publication(&dir, &scope).is_err());
        crate::credentials::vault_set(
            UPDATE_HISTORY_SERVICE,
            &account,
            &serde_json::to_string(&head).unwrap(),
        )
        .unwrap();
        assert!(load_recovery_publication(&dir, &scope).is_ok());
        crate::credentials::vault_delete_strict(UPDATE_HISTORY_SERVICE, &account).unwrap();
        assert!(load_recovery_publication(&dir, &scope).is_err());
        assert!(publish_history_receipt(
            &scope,
            &RecoveryHead {
                sha256: "a".repeat(64),
                ..second_head.clone()
            }
        )
        .is_err());
        crate::credentials::clear_recovery_test_vault();
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recovery_segment_checkpoints_preserve_and_verify_history() {
        let dir =
            std::env::temp_dir().join(format!("ghostftp-checkpoints-{}", uuid::Uuid::new_v4()));
        crate::credentials::configure_recovery_test_vault(dir.clone(), None);
        let scope = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let mut previous = None;
        for counter in 1..=RECOVERY_CHECKPOINT_INTERVAL * 2 + 1 {
            let head = RecoveryHead {
                manifest: RecoveryManifest {
                    generation: uuid::Uuid::new_v4(),
                    source: "0.99.92".into(),
                    target: "0.99.93".into(),
                },
                sha256: "a".repeat(64),
                counter,
                previous_digest: previous_receipt_digest(scope, previous.as_ref()).unwrap(),
            };
            publish_history_receipt(scope, &head).unwrap();
            publish_checkpoint(scope, &head).unwrap();
            append_merkle_receipt(scope, &head).unwrap();
            previous = Some(head);
        }
        let head = previous.unwrap();
        verify_recovery_chain(scope, &head).unwrap();
        let root = merkle_range_root(scope, 0, head.counter).unwrap();
        for counter in [1, 255, 256, 257, 512, 513] {
            let receipt = read_history_receipt(scope, counter).unwrap().unwrap();
            verify_merkle_inclusion(scope, head.counter, &root, &receipt).unwrap();
            let altered = RecoveryHead {
                sha256: "b".repeat(64),
                ..receipt
            };
            assert!(verify_merkle_inclusion(scope, head.counter, &root, &altered).is_err());
        }
        // For leaf 513 the proof reads the complete 512-leaf left subtree.
        // Mutating a descendant of that subtree is not the same test.
        let account = merkle_account(scope, 0, 512);
        let original = read_merkle_node(scope, 0, 512).unwrap();
        crate::credentials::vault_set(UPDATE_HISTORY_SERVICE, &account, &"c".repeat(64)).unwrap();
        assert!(verify_merkle_inclusion(scope, head.counter, &root, &head).is_err());
        crate::credentials::vault_set(UPDATE_HISTORY_SERVICE, &account, &original).unwrap();
        assert_eq!(rebuild_merkle_index(scope, head.counter).unwrap(), root);
        for count in [1, 2, 3, 255, 256, 257, 511, 512, 513] {
            let old = merkle_range_root(scope, 0, count).unwrap();
            verify_merkle_consistency(scope, count, &old, head.counter, &root).unwrap();
            let proof =
                portable_consistency_proof(scope, count, &old, head.counter, &root).unwrap();
            let bytes = serde_json::to_vec(&proof).unwrap();
            let mut proof: PortableConsistencyProof = serde_json::from_slice(&bytes).unwrap();
            verify_portable_consistency(&proof).unwrap();
            proof.nodes.push("a".repeat(64));
            assert!(verify_portable_consistency(&proof).is_err());
            assert!(
                verify_merkle_consistency(scope, count, &"b".repeat(64), head.counter, &root)
                    .is_err()
            );
            assert!(
                verify_merkle_consistency(scope, count, &old, head.counter, &"c".repeat(64))
                    .is_err()
            );
        }
        assert!(verify_merkle_consistency(scope, 0, &root, head.counter, &root).is_err());
        assert!(verify_merkle_consistency(scope, 514, &root, head.counter, &root).is_err());
        let old = merkle_range_root(scope, 0, 257).unwrap();
        let account = merkle_account(scope, 0, 256);
        let original = read_merkle_node(scope, 0, 256).unwrap();
        crate::credentials::vault_set(UPDATE_HISTORY_SERVICE, &account, &"d".repeat(64)).unwrap();
        assert!(verify_merkle_consistency(scope, 257, &old, head.counter, &root).is_err());
        crate::credentials::vault_set(UPDATE_HISTORY_SERVICE, &account, &original).unwrap();
        verify_merkle_consistency(scope, 257, &old, head.counter, &root).unwrap();
        let beyond_old_limit = RecoveryHead {
            counter: 4097,
            ..head.clone()
        };
        validate_receipt_shape(&beyond_old_limit).unwrap();
        let account = checkpoint_account(scope, RECOVERY_CHECKPOINT_INTERVAL);
        let checkpoint = read_checkpoint(scope, RECOVERY_CHECKPOINT_INTERVAL).unwrap();
        let mut altered = checkpoint.clone();
        altered.receipt_digest = "b".repeat(64);
        crate::credentials::vault_set(
            UPDATE_HISTORY_SERVICE,
            &account,
            &serde_json::to_string(&altered).unwrap(),
        )
        .unwrap();
        assert!(verify_recovery_chain(scope, &head).is_err());
        crate::credentials::vault_set(
            UPDATE_HISTORY_SERVICE,
            &account,
            &serde_json::to_string(&checkpoint).unwrap(),
        )
        .unwrap();
        verify_recovery_chain(scope, &head).unwrap();
        crate::credentials::vault_delete_strict(UPDATE_HISTORY_SERVICE, &account).unwrap();
        assert!(verify_recovery_chain(scope, &head).is_err());
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn successive_verified_exports_preserve_previous_encrypted_backup() {
        let dir =
            std::env::temp_dir().join(format!("ghostftp-export-recovery-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let db = Db::open(&dir.join("ghostftp.db")).unwrap();
        db.settings_set("theme", "\"before\"").unwrap();
        let dest = dir.join("backup.ghostftpbak");
        let mut vault = TestVault::default();
        export_with_vault(&dir, &db, "old backup password", &dest, &mut vault).unwrap();
        let first = std::fs::read(&dest).unwrap();

        db.settings_set("theme", "\"after\"").unwrap();
        export_with_vault(&dir, &db, "new backup password", &dest, &mut vault).unwrap();
        assert_ne!(std::fs::read(&dest).unwrap(), first);
        assert!(inspect("new backup password", &dest).is_ok());

        let recoveries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".ghostftp-previous-export-")
            })
            .collect();
        assert_eq!(recoveries.len(), 1);
        assert_eq!(std::fs::read(&recoveries[0]).unwrap(), first);
        assert!(inspect("old backup password", &recoveries[0]).is_ok());
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn locked_vault_fails_closed_without_mutating_credentials() {
        let mut vault = TestVault {
            fail_read: true,
            ..Default::default()
        };
        let credentials = vec![test_credential("one", "replacement")];
        assert!(restore_credentials_with_vault(&credentials, &mut vault).is_err());
        assert_eq!(vault.write_count, 0);
        assert!(vault.values.is_empty());
    }

    #[test]
    fn staging_fault_can_restore_old_vault_values_and_remove_new_entries() {
        let service = crate::credentials::SERVICE.to_string();
        let mut vault = TestVault::default();
        vault.values.insert(
            (service.clone(), "existing".into()),
            "ORIGINAL_PRIVATE_SENTINEL".into(),
        );
        let credentials = vec![
            test_credential("existing", "RESTORED_PRIVATE_SENTINEL"),
            test_credential("new", "NEW_PRIVATE_SENTINEL"),
        ];
        let previous = restore_credentials_with_vault(&credentials, &mut vault).unwrap();
        assert_eq!(
            vault
                .values
                .get(&(service.clone(), "existing".into()))
                .map(String::as_str),
            Some("RESTORED_PRIVATE_SENTINEL")
        );
        // Simulate a disk-full or denied-create error after the vault writes.
        rollback_restored_credentials(&credentials, &previous, &mut vault).unwrap();
        assert_eq!(
            vault
                .values
                .get(&(service.clone(), "existing".into()))
                .map(String::as_str),
            Some("ORIGINAL_PRIVATE_SENTINEL")
        );
        assert!(!vault.values.contains_key(&(service, "new".to_string())));
    }

    #[test]
    fn rollback_error_is_reported_without_exposing_sentinel_secrets() {
        let mut vault = TestVault::default();
        vault.values.insert(
            (crate::credentials::SERVICE.into(), "existing".into()),
            "ORIGINAL_PRIVATE_SENTINEL".into(),
        );
        let credentials = vec![test_credential("existing", "NEW_PRIVATE_SENTINEL")];
        let previous = restore_credentials_with_vault(&credentials, &mut vault).unwrap();
        vault.fail_write_at = Some(vault.write_count + 1);
        let error = rollback_restored_credentials(&credentials, &previous, &mut vault)
            .unwrap_err()
            .to_string();
        assert!(error.contains("rollback incomplete"));
        assert!(!error.contains("ORIGINAL_PRIVATE_SENTINEL"));
        assert!(!error.contains("NEW_PRIVATE_SENTINEL"));
    }

    #[test]
    fn partial_vault_restore_rolls_back_existing_and_new_values() {
        let service = crate::credentials::SERVICE.to_string();
        let mut vault = TestVault {
            fail_write_at: Some(2),
            ..Default::default()
        };
        vault
            .values
            .insert((service.clone(), "one".to_string()), "original".to_string());
        let credentials = vec![
            test_credential("one", "replacement"),
            test_credential("two", "new-secret"),
        ];
        assert!(restore_credentials_with_vault(&credentials, &mut vault).is_err());
        assert_eq!(
            vault
                .values
                .get(&(service.clone(), "one".to_string()))
                .map(String::as_str),
            Some("original")
        );
        assert!(!vault.values.contains_key(&(service, "two".to_string())));
    }

    #[test]
    fn malformed_and_legacy_plaintext_profile_backups_are_rejected() {
        let json = r#"[{"id":"legacy","name":"Legacy","protocol":"sftp","host":"host","port":22,"username":"user","auth":{"kind":"password","password":"must-not-persist"}}]"#;
        let archive = Archive {
            recovery: None,
            created_ms: 0,
            profiles_json: Some(json.to_string()),
            bridge_json: None,
            foldersync_json: None,
            ghostftp_db_b64: String::new(),
            credentials: Vec::new(),
        };
        assert!(validate_archive(&archive).is_err());
    }

    #[test]
    fn unreadable_or_special_configuration_aborts_instead_of_silent_omission() {
        let dir =
            std::env::temp_dir().join(format!("ghostftp-export-read-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(read_backup_config_if_present(&dir, "bridge.json")
            .unwrap()
            .is_none());
        std::fs::create_dir(dir.join("bridge.json")).unwrap();
        assert!(read_backup_config_if_present(&dir, "bridge.json").is_err());
        assert!(dir.join("bridge.json").is_dir());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn backup_config_reader_refuses_symlink_to_external_file() {
        use std::os::unix::fs::symlink;
        let dir =
            std::env::temp_dir().join(format!("ghostftp-export-link-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("unrelated-secret");
        std::fs::write(&target, b"never include unrelated secret").unwrap();
        symlink(&target, dir.join("profiles.json")).unwrap();
        assert!(read_backup_config_if_present(&dir, "profiles.json").is_err());
        assert_eq!(
            std::fs::read(&target).unwrap(),
            b"never include unrelated secret"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn backup_export_aborts_on_missing_manifest_secret_or_locked_vault() {
        let db = Db::open_in_memory().unwrap();
        db.record_keychain(crate::credentials::SERVICE, "account")
            .unwrap();
        let dir =
            std::env::temp_dir().join(format!("ghostftp-vault-read-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut missing = TestVault::default();
        assert!(collect_credentials(&dir, &db, &mut missing).is_err());
        let mut locked = TestVault {
            fail_read: true,
            ..Default::default()
        };
        assert!(collect_credentials(&dir, &db, &mut locked).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn authentic_encrypted_backup_with_corrupt_sqlite_never_changes_vault() {
        // GCM authentication can succeed while the archived SQLite bytes
        // are corrupt. Base64-decoding them alone is insufficient.
        let dir = std::env::temp_dir().join(format!(
            "ghostftp-corrupt-decrypted-db-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("profiles.json"), b"original user profiles").unwrap();
        let original_db = dir.join("ghostftp.db");
        std::fs::write(&original_db, b"original database untouched").unwrap();
        let archive = Archive {
            recovery: None,
            created_ms: 0,
            profiles_json: Some("[]".to_string()),
            bridge_json: None,
            foldersync_json: None,
            ghostftp_db_b64: base64::engine::general_purpose::STANDARD
                .encode(b"not a SQLite database"),
            credentials: vec![test_credential("account", "replacement credential")],
        };
        let plaintext = serde_json::to_vec(&archive).unwrap();
        let zipped = gzip(&plaintext).unwrap();
        let salt = [3u8; SALT_LEN];
        let nonce = [5u8; NONCE_LEN];
        let mut key = derive_key("correct horse", &salt).unwrap();
        let header = build_header(&salt, &nonce);
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key));
        let ciphertext = cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &zipped,
                    aad: &header,
                },
            )
            .unwrap();
        key.fill(0);
        let mut payload = header;
        payload.extend_from_slice(&ciphertext);
        let backup = dir.join("crafted.ghostftpbak");
        std::fs::write(&backup, payload).unwrap();
        let mut vault = TestVault::default();
        vault.values.insert(
            (
                crate::credentials::SERVICE.to_string(),
                "account".to_string(),
            ),
            "existing credential".to_string(),
        );
        assert!(import_with_vault(&dir, "correct horse", &backup, true, &mut vault).is_err());
        assert_eq!(
            vault.write_count, 0,
            "no keyring mutation before DB validation"
        );
        assert_eq!(
            vault
                .values
                .get(&(
                    crate::credentials::SERVICE.to_string(),
                    "account".to_string()
                ))
                .map(String::as_str),
            Some("existing credential")
        );
        assert_eq!(
            std::fs::read(dir.join("profiles.json")).unwrap(),
            b"original user profiles"
        );
        assert_eq!(
            std::fs::read(&original_db).unwrap(),
            b"original database untouched"
        );
        assert!(!dir.join("ghostftp.db.restore").exists());
        assert!(!dir.join("profiles.json.restore").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sqlite_restore_preflight_accepts_valid_snapshot_and_cleans_up() {
        let dir = std::env::temp_dir().join(format!(
            "ghostftp-sqlite-validation-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let database = dir.join("ghostftp.db");
        {
            let db = Db::open(&database).unwrap();
            db.settings_set("name", "\"saved\"").unwrap();
        }
        let bytes = std::fs::read(&database).unwrap();
        validate_sqlite_restore_bytes(&dir, &bytes).unwrap();
        assert!(std::fs::read_dir(&dir).unwrap().all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".ghostftp-restore-validation-")));

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_vault_import_does_not_stage_or_replace_profile_or_db() {
        let src_dir =
            std::env::temp_dir().join(format!("ghostftp-vault-src-{}", uuid::Uuid::new_v4()));
        let dst_dir =
            std::env::temp_dir().join(format!("ghostftp-vault-dst-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&dst_dir).unwrap();
        write(&src_dir, "profiles.json", "[]");
        write(&dst_dir, "profiles.json", "old-original");
        let db = Db::open(&src_dir.join("ghostftp.db")).unwrap();
        db.record_keychain(crate::credentials::SERVICE, "account")
            .unwrap();

        let backup = src_dir.join("test.ghostftpbak");
        let mut source_vault = TestVault::default();
        source_vault.values.insert(
            (
                crate::credentials::SERVICE.to_string(),
                "account".to_string(),
            ),
            "from-backup".to_string(),
        );
        export_with_vault(&src_dir, &db, "correct horse", &backup, &mut source_vault).unwrap();

        let mut locked = TestVault {
            fail_read: true,
            ..Default::default()
        };
        assert!(import_with_vault(&dst_dir, "correct horse", &backup, false, &mut locked).is_err());
        assert_eq!(
            std::fs::read_to_string(dst_dir.join("profiles.json")).unwrap(),
            "old-original"
        );
        for staged in [
            "profiles.json.restore",
            "bridge.json.restore",
            "foldersync.json.restore",
            "ghostftp.db.restore",
        ] {
            assert!(
                !dst_dir.join(staged).exists(),
                "unexpected staged restore: {staged}"
            );
        }
        drop(db);
        let _ = std::fs::remove_dir_all(src_dir);
        let _ = std::fs::remove_dir_all(dst_dir);
    }

    #[test]
    fn rejects_unknown_credential_service() {
        let archive = Archive {
            recovery: None,
            created_ms: 0,
            profiles_json: None,
            bridge_json: None,
            foldersync_json: None,
            ghostftp_db_b64: String::new(),
            credentials: vec![Cred {
                service: "com.example.other-app".to_string(),
                account: "user".to_string(),
                secret: "secret".to_string(),
            }],
        };

        assert!(validate_archive(&archive).is_err());
    }

    #[test]
    fn preflight_rejects_invalid_staged_profile_without_touching_live_database() {
        let dir = std::env::temp_dir().join(format!(
            "ghostftp-preflight-config-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let live = dir.join("ghostftp.db");
        std::fs::write(&live, b"original database").unwrap();
        std::fs::write(dir.join("profiles.json.restore"), b"{invalid profile data").unwrap();
        assert!(preflight_pending_restore(&dir).is_err());
        assert_eq!(std::fs::read(&live).unwrap(), b"original database");
        assert_eq!(
            std::fs::read(dir.join("profiles.json.restore")).unwrap(),
            b"{invalid profile data"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_staged_database_never_removes_live_database() {
        let dir =
            std::env::temp_dir().join(format!("ghostftp-corrupt-restore-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let live = dir.join("ghostftp.db");
        let stage = dir.join("ghostftp.db.restore");
        {
            let db = Db::open(&live).unwrap();
            db.settings_set("theme", "\"original\"").unwrap();
        }
        let original = std::fs::read(&live).unwrap();
        std::fs::write(&stage, b"truncated invalid SQLite").unwrap();
        assert!(apply_pending_restore(&dir).is_err());
        assert_eq!(std::fs::read(&live).unwrap(), original);
        assert_eq!(std::fs::read(&stage).unwrap(), b"truncated invalid SQLite");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sqlite_restore_retains_original_in_recoverable_sidecar() {
        let dir =
            std::env::temp_dir().join(format!("ghostftp-restore-retain-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let live = dir.join("ghostftp.db");
        let staged = dir.join("ghostftp.db.restore");
        {
            let old = Db::open(&live).unwrap();
            old.settings_set("theme", "\"old\"").unwrap();
        }
        {
            let replacement = Db::open(&staged).unwrap();
            replacement.settings_set("theme", "\"new\"").unwrap();
        }
        apply_pending_restore(&dir).unwrap();
        assert_eq!(
            Db::open(&live)
                .unwrap()
                .settings_get("theme")
                .unwrap()
                .as_deref(),
            Some("\"new\"")
        );
        let kept: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("ghostftp.db.before-restore-")
                    && !path.to_string_lossy().ends_with("-wal")
                    && !path.to_string_lossy().ends_with("-shm")
            })
            .collect();
        assert_eq!(
            kept.len(),
            1,
            "prior user SQLite database must be recoverable"
        );
        assert_eq!(
            Db::open(&kept[0])
                .unwrap()
                .settings_get("theme")
                .unwrap()
                .as_deref(),
            Some("\"old\"")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn staged_sqlite_wal_sidecar_blocks_unsafe_main_file_promotion() {
        let dir =
            std::env::temp_dir().join(format!("ghostftp-restore-wal-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let live = dir.join("ghostftp.db");
        std::fs::write(&live, b"original stay").unwrap();
        std::fs::write(dir.join("ghostftp.db.restore"), b"staged").unwrap();
        std::fs::write(dir.join("ghostftp.db.restore-wal"), b"uncheckpointed").unwrap();
        assert!(apply_pending_restore(&dir).is_err());
        assert_eq!(std::fs::read(&live).unwrap(), b"original stay");
        assert_eq!(
            std::fs::read(dir.join("ghostftp.db.restore-wal")).unwrap(),
            b"uncheckpointed"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn staged_sqlite_symlink_is_rejected_before_changes() {
        use std::os::unix::fs::symlink;
        let dir =
            std::env::temp_dir().join(format!("ghostftp-restore-symlink-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let live = dir.join("ghostftp.db");
        std::fs::write(&live, b"original must survive").unwrap();
        symlink(&live, dir.join("ghostftp.db.restore")).unwrap();
        assert!(apply_pending_restore(&dir).is_err());
        assert_eq!(std::fs::read(&live).unwrap(), b"original must survive");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn private_file_writer_replaces_existing_content() {
        let path = std::env::temp_dir().join(format!(
            "ghostftp-private-write-{}-{}.tmp",
            std::process::id(),
            crate::db::now_ms()
        ));
        std::fs::write(&path, b"old data that must disappear").unwrap();
        write_private_file(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        let _ = std::fs::remove_file(path);
    }

    #[cfg(unix)]
    #[test]
    fn private_writer_refuses_symlink_and_preserves_its_target() {
        use std::os::unix::fs::symlink;
        let dir =
            std::env::temp_dir().join(format!("ghostftp-private-symlink-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("important.txt");
        let backup = dir.join("export.ghostftpbak");
        std::fs::write(&target, b"keep original").unwrap();
        symlink(&target, &backup).unwrap();
        assert!(write_private_file(&backup, b"must not follow").is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"keep original");
        assert!(std::fs::symlink_metadata(&backup)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn private_writer_refuses_directory_without_leaking_temporary_file() {
        let dir =
            std::env::temp_dir().join(format!("ghostftp-private-dir-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(write_private_file(&dir, b"do not truncate directory").is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn private_writer_atomically_replaces_existing_file_with_private_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("ghostftp-private-mode-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("profiles.json.restore");
        std::fs::write(&path, b"previous-valid-payload").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private_file(&path, b"new verified payload").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new verified payload");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn export_password_policy_rejects_weak_or_pathological_inputs() {
        assert!(validate_export_password("short").is_err());
        assert!(validate_export_password("correct horse").is_ok());
        assert!(validate_export_password(&"x".repeat(MAX_BACKUP_PASSWORD_BYTES + 1)).is_err());
        assert!(validate_decrypt_password("x").is_ok());
        assert!(validate_decrypt_password("").is_err());
    }

    #[test]
    fn backup_stream_limit_is_enforced_without_trusting_metadata() {
        use std::io::Cursor;

        assert_eq!(
            read_bounded_backup(Cursor::new(b"1234"), 4).unwrap(),
            b"1234"
        );
        assert!(read_bounded_backup(Cursor::new(b"12345"), 4).is_err());
        assert!(read_bounded_backup(std::io::repeat(0), 4).is_err());
        assert!(read_bounded_backup(std::io::empty(), 0).unwrap().is_empty());
        assert!(read_bounded_backup(Cursor::new(b"x"), 0).is_err());
    }

    #[test]
    fn rejects_non_backup_and_bad_magic() {
        let f = std::env::temp_dir().join(format!("ghostftp_notbak_{}.bin", std::process::id()));
        std::fs::write(
            &f,
            b"this is not a ghostftp backup at all, just some bytes here",
        )
        .unwrap();
        assert!(inspect("pw", &f).is_err());
        let _ = std::fs::remove_file(&f);
    }
}
