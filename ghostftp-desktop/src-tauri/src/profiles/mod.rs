use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Manager};
use tokio::sync::Mutex;

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AuthMethod {
    Password {
        password: String,
    },
    Key {
        path: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        passphrase: Option<String>,
    },
    Agent,
    /// A reference to private-key material stored in the OS keychain (under
    /// `key_ref`, e.g. `grant-key:<profile-id>`), never on disk. The connect
    /// path resolves it via `credentials::get_secret` at connect time.
    #[serde(rename_all = "camelCase")]
    KeyRef {
        key_ref: String,
    },
}

// A ConnectionProfile is often included in structured error contexts.
// Never allow deriving Debug to print passwords, SSH key passphrases, or
// references to sensitive key material during diagnostics or panic reporting.
// Serde compatibility for historical migrations remains unchanged.
impl std::fmt::Debug for AuthMethod {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Password { .. } => formatter.write_str("Password { password: [REDACTED] }"),
            Self::Key { .. } => {
                formatter.write_str("Key { path: [REDACTED], passphrase: [REDACTED] }")
            }
            Self::Agent => formatter.write_str("Agent"),
            Self::KeyRef { .. } => formatter.write_str("KeyRef { key_ref: [REDACTED] }"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionProfile {
    pub id: String,
    pub name: String,
    pub protocol: String, // "sftp" | "ftp" | "ftps" | "s3"
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: AuthMethod,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_remote_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    // Connect automatically on app launch. Optional so existing profile JSON
    // files (written before this field existed) keep loading as `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_connect: Option<bool>,
    // SFTP-only reliability policy. Optional keeps existing profile JSON
    // compatible; transport defaults are applied at connect time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_alive_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reconnect_attempts: Option<u8>,
    // Object-store-specific fields. Unused for sftp/ftp protocols. We keep
    // them optional so existing profile JSON files keep loading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bucket: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    // Azure Blob specific. `account` is the Azure storage account name,
    // and `bucket` doubles as the container. For S3, both stay absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    // Ghost FTP Agent (protocol "ghostftp-agent") specific: the daemon's pinned static
    // public key (base64), learned at pairing time. Its presence means this
    // profile is paired; absence means the user still needs to pair with a code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_key: Option<String>,
    // Rail organisation. `group` is a free-form folder name (absent = ungrouped);
    // `sort_order` is the manual drag-and-drop position. Profiles without one
    // sort after ordered ones, by protocol/name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favorite: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bookmarked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_used: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort_order: Option<u32>,
    // Custom bubble glyph for the rail: an emoji (any short string without a
    // colon) or a bundled Iconify key ("prefix:name"). Absent = the name
    // monogram. Optional so existing profile JSON files keep loading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    // Single-hop bastion (ProxyJump). When `jump_host` is set, the SSH connect
    // path first connects there with the SAME auth material, then tunnels to
    // `host:port` over a direct-tcpip channel. `jump_port` defaults to 22,
    // `jump_username` defaults to `username`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jump_host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jump_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jump_username: Option<String>,
}

/// Narrow, credential-free changes to existing saved-site organization.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum SiteOrganizationChange {
    Favorite { value: bool },
    Bookmark { value: bool },
    AddTag { value: String },
    AssignGroup { value: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteGroupChange {
    pub id: String,
    pub group: Option<String>,
}

fn organization_label(value: &str) -> Result<String> {
    let value = value.trim();
    anyhow::ensure!(
        !value.is_empty() && value.len() <= 512 && !value.chars().any(char::is_control),
        "Invalid site organization label"
    );
    Ok(value.to_string())
}

// JSON metadata file in the app data dir. Passwords and private-key passphrases
// are stripped by the command layer into the OS credential store before writes.
pub struct ProfileStore {
    path: PathBuf,
    inner: Arc<Mutex<Vec<ConnectionProfile>>>,
    // Preserve the last recoverable snapshot until the user explicitly
    // repairs storage; never silently replace malformed files with [].
    recovery_required: Option<String>,
    // Once promotion starts, an error may mean disk and memory differ.
    // Block reads and further writes in this instance until reopened.
    promotion_unconfirmed: AtomicBool,
    #[cfg(test)]
    fail_after_promotion: AtomicBool,
}

/// A crash after moving profiles.json aside, but before installing the new
/// primary, leaves a full predecessor snapshot. Prefer that last committed
/// primary to an older .bak and never silently start with an empty profile set.
fn interrupted_profile_predecessor(dir: &Path) -> Result<Option<PathBuf>> {
    let mut candidates = Vec::new();
    for entry in std::fs::read_dir(dir).context("enumerate profile recovery snapshots")? {
        let entry = entry.context("inspect profile recovery entry")?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(".profiles.json.") && name.ends_with(".previous") {
            let path = entry.path();
            let metadata = std::fs::symlink_metadata(&path)
                .with_context(|| format!("inspect profile recovery {}", path.display()))?;
            anyhow::ensure!(
                metadata.file_type().is_file(),
                "refusing an unsafe non-file profile recovery snapshot"
            );
            candidates.push(path);
        }
    }
    anyhow::ensure!(
        candidates.len() <= 1,
        "multiple interrupted profile snapshots require manual recovery"
    );
    Ok(candidates.pop())
}

impl ProfileStore {
    pub fn load_or_create(app: &AppHandle) -> Result<Self> {
        let dir = app
            .path()
            .app_data_dir()
            .context("resolving app_data_dir")?;
        Self::from_dir(&dir)
    }

    /// Load (or initialise) the profile store from a known directory. Used by
    /// the CLI binary, which doesn't have a Tauri AppHandle. Resolves to the
    /// same on-disk path the GUI uses — see `default_data_dir`.
    pub fn from_dir(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        #[cfg(unix)]
        {
            // Connection metadata contains server names and usernames even after
            // secrets are stripped. Keep the per-user app-data directory private.
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
                .with_context(|| format!("securing {}", dir.display()))?;
        }
        let path = dir.join("profiles.json");
        let backup = dir.join("profiles.json.bak");
        // A dangling symlink is not a missing store. Refuse to start with an
        // apparently empty list and risk hiding the user's saved profiles.
        for candidate in [&path, &backup] {
            if std::fs::symlink_metadata(candidate).is_ok_and(|meta| meta.file_type().is_symlink())
            {
                bail!(
                    "profile storage contains an unsafe symbolic link at {}; existing profiles were not replaced",
                    candidate.display()
                );
            }
        }
        let predecessor = if path.exists() {
            None
        } else {
            interrupted_profile_predecessor(dir)?
        };
        let mut recovery_required = None;
        let profiles: Vec<ConnectionProfile> = if path.exists() {
            let bytes =
                std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
            match serde_json::from_slice(&bytes) {
                Ok(v) => v,
                Err(main_error) => {
                    // Keep corrupt bytes in a private, uniquely named snapshot,
                    // never reusing a recovery filename for the backup.
                    preserve_corrupt_copy(&path, &bytes)?;
                    recovery_required = Some(format!(
                        "profiles.json is damaged ({main_error}); profile changes are disabled until storage is repaired from its recovery copies"
                    ));
                    if backup.exists() {
                        let backup_bytes = std::fs::read(&backup)
                            .with_context(|| format!("reading {}", backup.display()))?;
                        match serde_json::from_slice(&backup_bytes) {
                            Ok(v) => v,
                            Err(_) => {
                                preserve_corrupt_copy(&backup, &backup_bytes)?;
                                Vec::new()
                            }
                        }
                    } else {
                        Vec::new()
                    }
                }
            }
        } else if let Some(predecessor) = predecessor {
            // The latest previous primary was moved aside when a profile
            // update began. Return it read-only; never delete it or silently
            // load a potentially older backup and lose newer saved profiles.
            let bytes = std::fs::read(&predecessor)
                .with_context(|| format!("reading {}", predecessor.display()))?;
            recovery_required = Some(format!(
                "profiles.json is missing after an interrupted save; recover the saved profile snapshot at {} before making changes",
                predecessor.display()
            ));
            match serde_json::from_slice(&bytes) {
                Ok(v) => v,
                Err(_) => {
                    preserve_corrupt_copy(&predecessor, &bytes)?;
                    if backup.exists() {
                        let backup_bytes = std::fs::read(&backup)?;
                        match serde_json::from_slice(&backup_bytes) {
                            Ok(v) => v,
                            Err(_) => {
                                preserve_corrupt_copy(&backup, &backup_bytes)?;
                                Vec::new()
                            }
                        }
                    } else {
                        Vec::new()
                    }
                }
            }
        } else if backup.exists() {
            // An interrupted file promotion can leave only profiles.json.bak.
            // Expose recoverable data but do not delete the last valid copy.
            let bytes =
                std::fs::read(&backup).with_context(|| format!("reading {}", backup.display()))?;
            recovery_required = Some(
                "profiles.json is missing but profiles.json.bak exists; changes are disabled until the primary file is restored"
                    .to_string(),
            );
            match serde_json::from_slice(&bytes) {
                Ok(v) => v,
                Err(_) => {
                    preserve_corrupt_copy(&backup, &bytes)?;
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };
        Ok(Self {
            path,
            inner: Arc::new(Mutex::new(profiles)),
            recovery_required,
            promotion_unconfirmed: AtomicBool::new(false),
            #[cfg(test)]
            fail_after_promotion: AtomicBool::new(false),
        })
    }

    fn ensure_promotion_confirmed(&self) -> Result<()> {
        anyhow::ensure!(
            !self.promotion_unconfirmed.load(Ordering::Acquire),
            "Profile save could not be confirmed. Restart Ghost FTP and verify saved sites before making further changes."
        );
        Ok(())
    }

    pub async fn list(&self) -> Result<Vec<ConnectionProfile>> {
        let current = self.inner.lock().await;
        self.ensure_promotion_confirmed()?;
        Ok(current.clone())
    }

    pub async fn get(&self, id: &str) -> Result<Option<ConnectionProfile>> {
        let current = self.inner.lock().await;
        self.ensure_promotion_confirmed()?;
        Ok(current.iter().find(|p| p.id == id).cloned())
    }

    pub async fn upsert(&self, profile: ConnectionProfile) -> Result<()> {
        let mut g = self.inner.lock().await;
        let previous = g.clone();
        if let Some(existing) = g.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile;
        } else {
            g.push(profile);
        }
        if let Err(error) = self.write(&g) {
            *g = previous;
            return Err(error);
        }
        Ok(())
    }

    /// Modify only organization fields on the latest native snapshot. Never
    /// replace connection identity or invoke credential-vault operations.
    pub async fn update_organization(
        &self,
        id: &str,
        change: SiteOrganizationChange,
    ) -> Result<()> {
        let mut current = self.inner.lock().await;
        let mut next = current.clone();
        let profile = next
            .iter_mut()
            .find(|profile| profile.id == id)
            .context("Saved site no longer exists")?;
        match change {
            SiteOrganizationChange::Favorite { value } => profile.favorite = Some(value),
            SiteOrganizationChange::Bookmark { value } => profile.bookmarked = Some(value),
            SiteOrganizationChange::AddTag { value } => {
                let value = organization_label(&value)?;
                let tags = profile.tags.get_or_insert_with(Vec::new);
                if !tags.contains(&value) {
                    tags.push(value);
                }
            }
            SiteOrganizationChange::AssignGroup { value } => {
                profile.group = Some(organization_label(&value)?);
            }
        }
        self.write(&next)?;
        *current = next;
        Ok(())
    }

    /// Persist order and optional re-homing together, without touching auth.
    pub async fn reorder(&self, ids: &[String]) -> Result<()> {
        self.reorder_with_group(ids, None).await
    }

    pub async fn reorder_with_group(
        &self,
        ids: &[String],
        group_change: Option<SiteGroupChange>,
    ) -> Result<()> {
        let mut current = self.inner.lock().await;
        let mut next = current.clone();
        let mut seen = std::collections::HashSet::new();
        for (index, id) in ids.iter().enumerate() {
            anyhow::ensure!(seen.insert(id), "Duplicate site in requested order");
            let profile = next
                .iter_mut()
                .find(|profile| &profile.id == id)
                .context("Saved site no longer exists")?;
            profile.sort_order = Some(u32::try_from(index)?);
        }
        if let Some(change) = group_change {
            anyhow::ensure!(seen.contains(&change.id), "Moved site missing from order");
            let profile = next
                .iter_mut()
                .find(|profile| profile.id == change.id)
                .context("Saved site no longer exists")?;
            profile.group = change
                .group
                .as_deref()
                .map(organization_label)
                .transpose()?;
        }
        self.write(&next)?;
        *current = next;
        Ok(())
    }

    pub async fn delete(&self, id: &str) -> Result<()> {
        let mut g = self.inner.lock().await;
        let previous = g.clone();
        g.retain(|p| p.id != id);
        if let Err(error) = self.write(&g) {
            *g = previous;
            return Err(error);
        }
        Ok(())
    }

    fn write(&self, profiles: &[ConnectionProfile]) -> Result<()> {
        self.ensure_promotion_confirmed()?;
        if let Some(reason) = &self.recovery_required {
            bail!("{reason}");
        }
        // Defense in depth: no code path (CLI, import, reorder or future
        // command) may accidentally persist plaintext credentials. Callers
        // must migrate password/passphrase values into the OS keychain first.
        for profile in profiles {
            let unsafe_secret = match &profile.auth {
                AuthMethod::Password { password } => !password.is_empty(),
                AuthMethod::Key { passphrase, .. } => {
                    passphrase.as_deref().is_some_and(|s| !s.is_empty())
                }
                _ => false,
            };
            if unsafe_secret {
                bail!("refusing to write plaintext profile credentials; store secrets in the OS keychain first");
            }
        }
        let bytes = serde_json::to_vec_pretty(profiles)?;
        let parent = self.path.parent().context("profile path has no parent")?;
        // Never truncate a predictable temporary filename: a stale file or a
        // symlink must not redirect profile metadata writes outside app data.
        let tmp = parent.join(format!(".profiles.json.{}.tmp", uuid::Uuid::new_v4()));
        let backup = parent.join("profiles.json.bak");

        // Write + fsync a sibling temp file first, so a process/power failure
        // never leaves a half-written profiles.json.
        {
            let mut options = std::fs::OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            options.mode(0o600);
            let mut file = options
                .open(&tmp)
                .with_context(|| format!("opening {}", tmp.display()))?;
            #[cfg(unix)]
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
                .with_context(|| format!("securing {}", tmp.display()))?;
            file.write_all(&bytes)
                .with_context(|| format!("writing {}", tmp.display()))?;
            file.sync_all()
                .with_context(|| format!("syncing {}", tmp.display()))?;
        }

        // Preserve the *existing* backup until the new primary has been
        // durably staged and promoted. Moving .bak away before the primary is
        // ready previously destroyed the last recovery copy on a failed save.
        let previous = parent.join(format!(".profiles.json.{}.previous", uuid::Uuid::new_v4()));
        let retired = parent.join(format!(
            ".profiles.json.{}.retired-backup",
            uuid::Uuid::new_v4()
        ));
        let primary_exists = match std::fs::symlink_metadata(&self.path) {
            Ok(meta) => {
                anyhow::ensure!(
                    meta.file_type().is_file(),
                    "refusing to replace a non-regular profile store"
                );
                true
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(error).context("inspect current profile store"),
        };
        let backup_exists = match std::fs::symlink_metadata(&backup) {
            Ok(meta) => {
                anyhow::ensure!(
                    meta.file_type().is_file(),
                    "refusing to replace a non-regular profile backup"
                );
                true
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(error).context("inspect profile backup"),
        };
        // From here, a failed operation may have changed the primary. Do
        // not let another mutation publish a stale in-memory snapshot.
        self.promotion_unconfirmed.store(true, Ordering::Release);
        if primary_exists {
            std::fs::rename(&self.path, &previous)
                .context("preserve previous profile store without touching backup")?;
        }
        if let Err(error) = std::fs::rename(&tmp, &self.path) {
            if primary_exists {
                std::fs::rename(&previous, &self.path)
                    .context("profile promotion failed; previous store requires manual recovery")?;
            }
            return Err(error).context("promote complete profile store");
        }
        #[cfg(test)]
        if self.fail_after_promotion.load(Ordering::Acquire) {
            bail!("injected failure after profile promotion");
        }
        // A successfully promoted current store is now available. Keep the
        // immediate predecessor in .previous until .bak is safely installed.
        if primary_exists {
            if backup_exists {
                std::fs::rename(&backup, &retired)
                    .context("preserve older profile backup during rotation")?;
            }
            if let Err(error) = std::fs::rename(&previous, &backup) {
                if backup_exists {
                    let _ = std::fs::rename(&retired, &backup);
                }
                return Err(error)
                    .context("promote prior profile store to backup; recovery snapshot retained");
            }
            if backup_exists {
                let _ = std::fs::remove_file(&retired);
            }
        }
        #[cfg(unix)]
        {
            std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600))
                .with_context(|| format!("securing {}", self.path.display()))?;
            if backup.exists() {
                std::fs::set_permissions(&backup, std::fs::Permissions::from_mode(0o600))
                    .context("securing previous profile backup")?;
            }
            std::fs::File::open(parent)
                .and_then(|dir| dir.sync_all())
                .context("sync profile directory metadata")?;
        }
        self.promotion_unconfirmed.store(false, Ordering::Release);
        Ok(())
    }
}

/// Never overwrite a recovery file, and never place recovered credentials or
/// connection metadata in a world-readable default-mode file on Unix.
fn preserve_corrupt_copy(path: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let parent = path
        .parent()
        .context("corrupt profile path has no parent")?;
    let source = path
        .file_name()
        .context("corrupt profile path has no filename")?
        .to_string_lossy();
    let recovery = parent.join(format!(
        ".{source}.ghostftp-corrupt-{}.recovery",
        uuid::Uuid::new_v4()
    ));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options
        .open(&recovery)
        .with_context(|| format!("creating private recovery copy {}", recovery.display()))?;
    file.write_all(bytes)
        .with_context(|| format!("writing recovery copy {}", recovery.display()))?;
    file.sync_all()
        .with_context(|| format!("syncing recovery copy {}", recovery.display()))?;
    #[cfg(unix)]
    std::fs::set_permissions(&recovery, std::fs::Permissions::from_mode(0o600))
        .with_context(|| format!("securing recovery copy {}", recovery.display()))?;
    Ok(recovery)
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    fn temp_profile_dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "ghostftp-profile-integrity-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&path).expect("private test directory");
        path
    }

    fn recovery_files(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .expect("read test directory")
            .map(|entry| entry.expect("directory entry").path())
            .filter(|path| path.to_string_lossy().contains(".ghostftp-corrupt-"))
            .collect()
    }

    #[tokio::test]
    async fn profile_save_preserves_backup_when_backup_target_is_unsafe() {
        let dir = std::env::temp_dir().join(format!(
            "ghostftp-profile-backup-guard-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&dir).unwrap();
        let original = dir.join("profiles.json");
        std::fs::write(&original, b"[]").unwrap();
        let backup = dir.join("profiles.json.bak");
        std::fs::create_dir(&backup).unwrap();
        std::fs::write(backup.join("user-file"), b"PRESERVE").unwrap();
        let store = ProfileStore::from_dir(&dir).unwrap();
        assert!(store.delete("nonexistent").await.is_err());
        assert_eq!(std::fs::read(&original).unwrap(), b"[]");
        assert_eq!(
            std::fs::read(backup.join("user-file")).unwrap(),
            b"PRESERVE"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn corrupt_main_and_valid_backup_remain_readable_but_never_get_overwritten() {
        let dir = temp_profile_dir();
        let primary = dir.join("profiles.json");
        let backup = dir.join("profiles.json.bak");
        std::fs::write(&primary, b"{broken-primary").unwrap();
        std::fs::write(&backup, b"[]").unwrap();
        let store = ProfileStore::from_dir(&dir).expect("load backup read-only");
        assert!(store.list().await.unwrap().is_empty());
        assert!(store.delete("any").await.is_err());
        assert_eq!(std::fs::read(&backup).unwrap(), b"[]");
        assert_eq!(std::fs::read(&primary).unwrap(), b"{broken-primary");
        assert_eq!(recovery_files(&dir).len(), 1);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn two_corrupt_copies_are_preserved_separately_and_never_replaced() {
        let dir = temp_profile_dir();
        let primary = dir.join("profiles.json");
        let backup = dir.join("profiles.json.bak");
        std::fs::write(&primary, b"{broken-primary").unwrap();
        std::fs::write(&backup, b"{broken-backup").unwrap();
        let store = ProfileStore::from_dir(&dir).expect("open read-only");
        assert!(store.reorder(&[]).await.is_err());
        let copies = recovery_files(&dir);
        assert_eq!(copies.len(), 2);
        let bytes: Vec<Vec<u8>> = copies
            .iter()
            .map(|path| std::fs::read(path).unwrap())
            .collect();
        assert!(bytes.contains(&b"{broken-primary".to_vec()));
        assert!(bytes.contains(&b"{broken-backup".to_vec()));
        #[cfg(unix)]
        for path in &copies {
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn only_backup_after_interrupted_commit_is_loaded_read_only() {
        let dir = temp_profile_dir();
        let backup = dir.join("profiles.json.bak");
        std::fs::write(&backup, b"[]").unwrap();
        let store = ProfileStore::from_dir(&dir).unwrap();
        assert!(store.list().await.unwrap().is_empty());
        assert!(store.delete("any").await.is_err());
        assert_eq!(std::fs::read(&backup).unwrap(), b"[]");
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn predictable_legacy_staging_file_is_not_overwritten() {
        let dir = temp_profile_dir();
        let legacy = dir.join("profiles.json.tmp");
        std::fs::write(&legacy, b"keep-existing-staging").unwrap();
        let store = ProfileStore::from_dir(&dir).unwrap();
        store.reorder(&[]).await.unwrap();
        assert_eq!(std::fs::read(&legacy).unwrap(), b"keep-existing-staging");
        assert_eq!(std::fs::read(dir.join("profiles.json")).unwrap(), b"[]");
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn auth_debug_and_profile_debug_never_expose_in_memory_secrets() {
        let password = AuthMethod::Password {
            password: "PRIVATE_PASSWORD_SENTINEL".to_string(),
        };
        let key = AuthMethod::Key {
            path: "/private/keys/hidden_ed25519".to_string(),
            passphrase: Some("PRIVATE_PASSPHRASE_SENTINEL".to_string()),
        };
        let key_ref = AuthMethod::KeyRef {
            key_ref: "grant-key:PRIVATE_KEY_REFERENCE".to_string(),
        };
        for method in [&password, &key, &key_ref] {
            let debug = format!("{method:?}");
            assert!(debug.contains("[REDACTED]"));
            for forbidden in [
                "PRIVATE_PASSWORD_SENTINEL",
                "PRIVATE_PASSPHRASE_SENTINEL",
                "/private/keys/hidden_ed25519",
                "PRIVATE_KEY_REFERENCE",
            ] {
                assert!(
                    !debug.contains(forbidden),
                    "Debug emitted a secret or key reference"
                );
            }
        }
        assert_eq!(format!("{:?}", AuthMethod::Agent), "Agent");
        // The legacy serde representation must still deserialize; this is a
        // diagnostic fix, not a destructive profile schema migration.
        let legacy = r#"{"kind":"password","password":"PRIVATE_PASSWORD_SENTINEL"}"#;
        let restored: AuthMethod = serde_json::from_str(legacy).unwrap();
        assert!(!format!("{restored:?}").contains("PRIVATE_PASSWORD_SENTINEL"));
    }

    #[tokio::test]
    async fn profile_store_never_serializes_plaintext_credentials() {
        let dir = temp_profile_dir();
        let store = ProfileStore::from_dir(&dir).unwrap();
        let base = serde_json::json!({
            "id":"id-1","name":"Example","protocol":"sftp","host":"example.invalid",
            "port":22,"username":"user","auth":{"kind":"password","password":"SUPER_SECRET_TEST"}
        });
        let with_password: ConnectionProfile = serde_json::from_value(base.clone()).unwrap();
        let error = store.upsert(with_password).await.unwrap_err();
        assert!(error.to_string().contains("OS keychain"));
        assert!(!dir.join("profiles.json").exists());
        assert!(store.list().await.unwrap().is_empty());

        let mut with_key = base;
        with_key["auth"] = serde_json::json!({
            "kind":"key","path":"/id_ed25519","passphrase":"NEVER_STORE_PASSPHRASE"
        });
        let with_key: ConnectionProfile = serde_json::from_value(with_key).unwrap();
        assert!(store.upsert(with_key).await.is_err());
        assert!(!dir.join("profiles.json").exists());

        let mut safe = serde_json::json!({
            "id":"id-1","name":"Example","protocol":"sftp","host":"example.invalid",
            "port":22,"username":"user","auth":{"kind":"password","password":""}
        });
        store
            .upsert(serde_json::from_value(safe.take()).unwrap())
            .await
            .unwrap();
        let saved = std::fs::read_to_string(dir.join("profiles.json")).unwrap();
        assert!(!saved.contains("SUPER_SECRET_TEST"));
        assert!(!saved.contains("NEVER_STORE_PASSPHRASE"));
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Saved connection metadata survives dropping the store and creating a new
    /// process-level store. Keychain contents are deliberately not serialized.
    #[tokio::test]
    async fn interrupted_profile_promotion_preserves_newer_previous_snapshot() {
        let dir = temp_profile_dir();
        std::fs::write(dir.join("profiles.json.bak"), b"[]").unwrap();
        let previous = dir.join(".profiles.json.staged-commit.previous");
        let profile = serde_json::json!([{
            "id": "retained-from-before-crash",
            "name": "Retained connection",
            "protocol": "sftp",
            "host": "files.example.invalid",
            "port": 22,
            "username": "operator",
            "auth": {"kind": "password", "password": ""}
        }]);
        std::fs::write(&previous, serde_json::to_vec(&profile).unwrap()).unwrap();
        let store = ProfileStore::from_dir(&dir).unwrap();
        assert!(store
            .get("retained-from-before-crash")
            .await
            .unwrap()
            .is_some());
        assert!(store.reorder(&[]).await.is_err());
        assert!(previous.exists());
        assert_eq!(std::fs::read(dir.join("profiles.json.bak")).unwrap(), b"[]");
        assert!(!dir.join("profiles.json").exists());
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn profile_store_refuses_dangling_storage_symlink() {
        use std::os::unix::fs::symlink;
        let dir = temp_profile_dir();
        symlink(dir.join("missing-profile-file"), dir.join("profiles.json")).unwrap();
        let error = ProfileStore::from_dir(&dir)
            .err()
            .expect("reject unsafe primary");
        assert!(error.to_string().contains("unsafe symbolic link"));
        assert!(std::fs::symlink_metadata(dir.join("profiles.json"))
            .unwrap()
            .file_type()
            .is_symlink());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn profiles_and_rail_order_survive_close_and_restart() {
        let dir = temp_profile_dir();
        let sample = |id: &str, name: &str| -> ConnectionProfile {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "name": name,
                "protocol": "sftp",
                "host": "files.example.invalid",
                "port": 22,
                "username": "operator",
                "auth": {"kind": "password", "password": ""},
                "autoConnect": true,
                "favorite": true,
                "defaultRemotePath": "/files",
                "group": "Work"
            }))
            .unwrap()
        };
        {
            let store = ProfileStore::from_dir(&dir).unwrap();
            store
                .upsert(sample("saved-first", "First server"))
                .await
                .unwrap();
            store
                .upsert(sample("saved-second", "Second server"))
                .await
                .unwrap();
            store
                .reorder(&["saved-second".to_string(), "saved-first".to_string()])
                .await
                .unwrap();
            assert_eq!(store.list().await.unwrap().len(), 2);
        }
        // Starting with the same data directory must retain every saved
        // profile, its stable ID, connection address and editor metadata.
        let restarted = ProfileStore::from_dir(&dir).unwrap();
        let profiles = restarted.list().await.unwrap();
        assert_eq!(profiles.len(), 2);
        let first = restarted.get("saved-first").await.unwrap().unwrap();
        let second = restarted.get("saved-second").await.unwrap().unwrap();
        assert_eq!(first.name, "First server");
        assert_eq!(first.host, "files.example.invalid");
        assert_eq!(first.port, 22);
        assert_eq!(first.default_remote_path.as_deref(), Some("/files"));
        assert_eq!(first.auto_connect, Some(true));
        assert_eq!(first.group.as_deref(), Some("Work"));
        assert_eq!(first.sort_order, Some(1));
        assert_eq!(second.sort_order, Some(0));
        match first.auth {
            AuthMethod::Password { password } => assert!(password.is_empty()),
            _ => panic!("saved profile auth method changed"),
        }
        drop(restarted);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn invalid_profile_save_does_not_remove_existing_saved_connections() {
        let dir = temp_profile_dir();
        let valid: ConnectionProfile = serde_json::from_value(serde_json::json!({
            "id": "persisted", "name": "Existing site",
            "protocol": "ftps", "host": "secure.example.invalid",
            "port": 21, "username": "operator",
            "auth": {"kind": "password", "password": ""}
        }))
        .unwrap();
        let invalid: ConnectionProfile = serde_json::from_value(serde_json::json!({
            "id": "do-not-save", "name": "Bad password",
            "protocol": "ftp", "host": "example.invalid",
            "port": 21, "username": "operator",
            "auth": {"kind": "password", "password": "SENSITIVE_SENTINEL"}
        }))
        .unwrap();
        {
            let store = ProfileStore::from_dir(&dir).unwrap();
            store.upsert(valid).await.unwrap();
            assert!(store.upsert(invalid).await.is_err());
        }
        let recovered = ProfileStore::from_dir(&dir).unwrap();
        assert_eq!(recovered.list().await.unwrap().len(), 1);
        assert!(recovered.get("persisted").await.unwrap().is_some());
        assert!(recovered.get("do-not-save").await.unwrap().is_none());
        assert!(!std::fs::read_to_string(dir.join("profiles.json"))
            .unwrap()
            .contains("SENSITIVE_SENTINEL"));
        drop(recovered);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn organization_updates_preserve_connection_metadata_and_reject_failed_writes() {
        let dir = temp_profile_dir();
        let store = ProfileStore::from_dir(&dir).unwrap();
        let original: ConnectionProfile = serde_json::from_value(serde_json::json!({
            "id": "p", "name": "Current site", "protocol": "sftp",
            "host": "current.example.invalid", "port": 2222, "username": "operator",
            "auth": {"kind": "keyref", "keyRef": "grant-key:p"},
            "lastUsed": 123, "tags": ["existing"]
        }))
        .unwrap();
        store.upsert(original).await.unwrap();
        store
            .update_organization("p", SiteOrganizationChange::Favorite { value: true })
            .await
            .unwrap();
        store
            .update_organization(
                "p",
                SiteOrganizationChange::AddTag {
                    value: "  existing  ".into(),
                },
            )
            .await
            .unwrap();
        store
            .update_organization(
                "p",
                SiteOrganizationChange::AssignGroup {
                    value: "Work".into(),
                },
            )
            .await
            .unwrap();
        let before = std::fs::read(dir.join("profiles.json")).unwrap();
        assert!(store
            .update_organization("missing", SiteOrganizationChange::Favorite { value: true })
            .await
            .is_err());
        assert!(store
            .update_organization(
                "p",
                SiteOrganizationChange::AddTag {
                    value: "bad\nlabel".into(),
                },
            )
            .await
            .is_err());
        let backup = dir.join("profiles.json.bak");
        std::fs::remove_file(&backup).unwrap();
        std::fs::create_dir(&backup).unwrap();
        assert!(store
            .update_organization("p", SiteOrganizationChange::Bookmark { value: true })
            .await
            .is_err());
        assert_eq!(std::fs::read(dir.join("profiles.json")).unwrap(), before);
        assert_eq!(store.get("p").await.unwrap().unwrap().bookmarked, None);
        drop(store);
        let reopened = ProfileStore::from_dir(&dir).unwrap();
        let saved = reopened.get("p").await.unwrap().unwrap();
        assert_eq!(saved.host, "current.example.invalid");
        assert_eq!(saved.port, 2222);
        assert_eq!(saved.last_used, Some(123));
        assert_eq!(saved.favorite, Some(true));
        assert_eq!(saved.group.as_deref(), Some("Work"));
        assert_eq!(saved.tags, Some(vec!["existing".to_string()]));
        assert!(matches!(saved.auth, AuthMethod::KeyRef { key_ref } if key_ref == "grant-key:p"));
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn reorder_and_rehome_commit_together_or_preserve_previous_snapshot() {
        let dir = temp_profile_dir();
        let store = ProfileStore::from_dir(&dir).unwrap();
        for id in ["a", "b"] {
            let profile: ConnectionProfile = serde_json::from_value(serde_json::json!({
                "id": id, "name": id, "protocol": "sftp", "host": "files.example.invalid",
                "port": 22, "username": "operator", "auth": {"kind": "agent"},
                "group": "Old"
            }))
            .unwrap();
            store.upsert(profile).await.unwrap();
        }
        let ids = vec!["b".to_string(), "a".to_string()];
        let change = || SiteGroupChange {
            id: "a".into(),
            group: Some("New".into()),
        };
        let before = std::fs::read(dir.join("profiles.json")).unwrap();
        assert!(store
            .reorder_with_group(&["missing".to_string()], Some(change()))
            .await
            .is_err());
        assert!(store
            .reorder_with_group(&["a".to_string(), "a".to_string()], Some(change()))
            .await
            .is_err());
        let backup = dir.join("profiles.json.bak");
        std::fs::remove_file(&backup).unwrap();
        std::fs::create_dir(&backup).unwrap();
        assert!(store
            .reorder_with_group(&ids, Some(change()))
            .await
            .is_err());
        assert_eq!(std::fs::read(dir.join("profiles.json")).unwrap(), before);
        let unchanged = store.get("a").await.unwrap().unwrap();
        assert_eq!(unchanged.group.as_deref(), Some("Old"));
        assert_eq!(unchanged.sort_order, None);
        std::fs::remove_dir(&backup).unwrap();
        store
            .reorder_with_group(&ids, Some(change()))
            .await
            .unwrap();
        drop(store);
        let reopened = ProfileStore::from_dir(&dir).unwrap();
        let a = reopened.get("a").await.unwrap().unwrap();
        let b = reopened.get("b").await.unwrap().unwrap();
        assert_eq!(a.group.as_deref(), Some("New"));
        assert_eq!(a.sort_order, Some(1));
        assert_eq!(b.group.as_deref(), Some("Old"));
        assert_eq!(b.sort_order, Some(0));
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn ambiguous_profile_promotion_blocks_stale_reads_and_writes() {
        let dir = temp_profile_dir();
        let profile: ConnectionProfile = serde_json::from_value(serde_json::json!({
            "id": "p", "name": "Site", "protocol": "sftp",
            "host": "files.example.invalid", "port": 22,
            "username": "operator", "auth": {"kind": "agent"}
        }))
        .unwrap();
        let store = ProfileStore::from_dir(&dir).unwrap();
        store.upsert(profile).await.unwrap();
        let before = std::fs::read(dir.join("profiles.json")).unwrap();
        store.fail_after_promotion.store(true, Ordering::Release);
        assert!(store
            .update_organization("p", SiteOrganizationChange::Favorite { value: true })
            .await
            .is_err());
        let promoted = std::fs::read(dir.join("profiles.json")).unwrap();
        assert_ne!(before, promoted);
        assert!(store.list().await.is_err());
        assert!(store.get("p").await.is_err());
        assert!(store.delete("p").await.is_err());
        assert_eq!(std::fs::read(dir.join("profiles.json")).unwrap(), promoted);
        let previous = interrupted_profile_predecessor(&dir).unwrap().unwrap();
        assert_eq!(std::fs::read(previous).unwrap(), before);
        drop(store);
        let reopened = ProfileStore::from_dir(&dir).unwrap();
        assert_eq!(
            reopened.get("p").await.unwrap().unwrap().favorite,
            Some(true)
        );
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn healthy_store_still_persists_updates() {
        let dir = temp_profile_dir();
        let store = ProfileStore::from_dir(&dir).unwrap();
        store.reorder(&[]).await.unwrap();
        assert_eq!(std::fs::read(dir.join("profiles.json")).unwrap(), b"[]");
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
