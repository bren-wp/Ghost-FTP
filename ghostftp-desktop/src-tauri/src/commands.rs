use crate::error::{ErrorKind, GhostFTPError};
use crate::profiles::{AuthMethod, ConnectionProfile};
use crate::remotefs::{Capabilities, DirEntry, RemoteFs};
use crate::session::{HostDecision, JobHandle, Session, SshSession};
use crate::transfer::{OverwritePolicy, Transfer, TransferStatus};
use crate::AppState;
use base64::Engine as _;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use uuid::Uuid;

pub const LOCAL_SESSION: &str = "local";

/// Convert any error to a string for crossing the IPC boundary. The frontend
/// surfaces these directly to the user, so the Display message must be useful.
fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

mod ftp_session_health;
mod profile_security;
use ftp_session_health::check_ftp_session;
use profile_security::{
    delete_profile_secret, hydrate_profile_secrets, profile_key_passphrase_key,
    profile_password_key, protect_profile_secrets, write_private_profile_export,
};

// ---------- Profiles ----------

#[tauri::command]
pub async fn list_profiles(state: State<'_, AppState>) -> Result<Vec<ConnectionProfile>, String> {
    let profiles = state.profiles.list().await.map_err(err)?;
    let mut sanitized = Vec::with_capacity(profiles.len());
    for mut profile in profiles {
        if protect_profile_secrets(&mut profile, &state)? {
            state.profiles.upsert(profile.clone()).await.map_err(err)?;
        }
        sanitized.push(profile);
    }
    Ok(sanitized)
}

#[tauri::command]
pub async fn export_profiles(path: String, state: State<'_, AppState>) -> Result<usize, String> {
    let destination = Path::new(&path);
    if path.trim().is_empty() || destination.file_name().is_none() {
        return Err("export destination must identify a file".into());
    }
    // write_private_profile_export owns destination setup and validation.
    let profiles = state.profiles.list().await.map_err(err)?;
    let mut sanitized = Vec::with_capacity(profiles.len());
    for mut profile in profiles {
        if protect_profile_secrets(&mut profile, &state)? {
            state.profiles.upsert(profile.clone()).await.map_err(err)?;
        }
        sanitized.push(profile);
    }
    let bytes = serde_json::to_vec_pretty(&sanitized).map_err(err)?;
    write_private_profile_export(destination, &bytes)?;
    Ok(sanitized.len())
}

#[tauri::command]
pub async fn save_profile(
    mut profile: ConnectionProfile,
    state: State<'_, AppState>,
) -> Result<(), String> {
    // If a key file changed and the editor intentionally supplied no new
    // passphrase, defer removal of the old key's passphrase until metadata has
    // committed. Otherwise a failed profiles.json write would leave the still-
    // saved old key path without the credential it needs.
    let clear_key_passphrase_after_save =
        if let Some(existing) = state.profiles.get(&profile.id).await.map_err(err)? {
            matches!(
                (&existing.auth, &profile.auth),
                (
                    AuthMethod::Key { path: old_path, .. },
                    AuthMethod::Key {
                        path: new_path,
                        passphrase: None,
                    }
                ) if old_path != new_path
            )
        } else {
            false
        };
    protect_profile_secrets(&mut profile, &state)?;
    // Commit secret-free metadata before removing credentials that belong to
    // the previous auth method. If persistence fails, the old saved profile
    // remains usable instead of being left without its credential.
    state.profiles.upsert(profile.clone()).await.map_err(err)?;
    match &profile.auth {
        AuthMethod::Password { .. } => {
            delete_profile_secret(&profile_key_passphrase_key(&profile.id), &state)?;
        }
        AuthMethod::Key { .. } => {
            delete_profile_secret(&profile_password_key(&profile.id), &state)?;
            if clear_key_passphrase_after_save {
                delete_profile_secret(&profile_key_passphrase_key(&profile.id), &state)?;
            }
        }
        AuthMethod::Agent | AuthMethod::KeyRef { .. } => {
            delete_profile_secret(&profile_password_key(&profile.id), &state)?;
            delete_profile_secret(&profile_key_passphrase_key(&profile.id), &state)?;
        }
    }
    Ok(())
}

/// Organization-only updates must not deserialize or rewrite credentials.
#[tauri::command]
pub async fn update_site_organization(
    id: String,
    change: crate::profiles::SiteOrganizationChange,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .profiles
        .update_organization(&id, change)
        .await
        .map_err(err)
}

/// Persist the rail's drag-and-drop order: `ids` is every profile id in the
/// desired display order; each gets `sort_order` = its index in one write.
#[tauri::command]
pub async fn reorder_profiles(
    ids: Vec<String>,
    group_change: Option<crate::profiles::SiteGroupChange>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    match group_change {
        Some(change) => state
            .profiles
            .reorder_with_group(&ids, Some(change))
            .await
            .map_err(err),
        None => state.profiles.reorder(&ids).await.map_err(err),
    }
}

#[tauri::command]
pub async fn duplicate_profile(
    id: String,
    state: State<'_, AppState>,
) -> Result<ConnectionProfile, String> {
    let mut profile = state
        .profiles
        .get(&id)
        .await
        .map_err(err)?
        .ok_or_else(|| format!("profile {id} not found"))?;

    if !matches!(profile.protocol.as_str(), "sftp" | "ssh" | "ftp" | "ftps") {
        return Err(format!(
            "Duplicate is not available for {} profiles because their authorization is account-bound. Create a new profile instead.",
            profile.protocol.to_uppercase()
        ));
    }
    if matches!(&profile.auth, AuthMethod::KeyRef { .. }) {
        return Err(
            "Duplicate is not available for grant-managed key profiles. Import or grant a separate profile instead."
                .to_string(),
        );
    }

    // Hydrate the original only inside Rust, then move the copied secret into a
    // brand-new keychain entry before the duplicate metadata is persisted.
    hydrate_profile_secrets(&mut profile).map_err(err)?;

    let existing = state.profiles.list().await.map_err(err)?;
    let base = format!("{} Copy", profile.name);
    let mut name = base.clone();
    let mut suffix = 2usize;
    while existing
        .iter()
        .any(|candidate| candidate.name.eq_ignore_ascii_case(&name))
    {
        name = format!("{base} {suffix}");
        suffix += 1;
    }

    profile.id = Uuid::new_v4().to_string();
    profile.name = name;
    profile.last_used = None;
    profile.sort_order = None;
    profile.favorite = Some(false);

    protect_profile_secrets(&mut profile, &state)?;
    if let Err(error) = state.profiles.upsert(profile.clone()).await {
        // The duplicate id is new, so any secrets written above belong only to
        // this failed copy and can be removed without touching the source.
        let cleanup_password = delete_profile_secret(&profile_password_key(&profile.id), &state);
        let cleanup_key = delete_profile_secret(&profile_key_passphrase_key(&profile.id), &state);
        if cleanup_password.is_err() || cleanup_key.is_err() {
            return Err("Could not save copied profile, and vault cleanup needs recovery".into());
        }
        return Err(err(error));
    }
    Ok(profile)
}

#[tauri::command]
pub async fn delete_profile(id: String, state: State<'_, AppState>) -> Result<(), String> {
    // Delete durable profile metadata first. If that write fails, keep all
    // credentials intact so the saved profile remains usable/recoverable.
    let profile = state.profiles.get(&id).await.map_err(err)?;
    state.profiles.delete(&id).await.map_err(err)?;

    // Metadata is gone; keep unresolved credential records in the manifest and
    // return a non-success status if vault cleanup is rejected.
    if let Some(p) = profile {
        match p.protocol.as_str() {
            "dropbox" => {
                crate::oauth::delete_tokens_checked(crate::session::dropbox::DROPBOX_SERVICE, &id)
                    .map_err(|_| "Dropbox vault token cleanup failed".to_string())?
            }
            "onedrive" => {
                crate::oauth::delete_tokens_checked(
                    crate::session::onedrive::ONEDRIVE_SERVICE,
                    &id,
                )
                .map_err(|_| "OneDrive vault token cleanup failed".to_string())?;
            }
            "gdrive" => {
                crate::oauth::delete_tokens_checked(crate::session::gdrive::GDRIVE_SERVICE, &id)
                    .map_err(|_| "Google Drive vault token cleanup failed".to_string())?
            }
            "box" => {
                crate::oauth::delete_tokens_checked(crate::session::boxdrive::BOX_SERVICE, &id)
                    .map_err(|_| "Box vault token cleanup failed".to_string())?
            }
            "shopify" => {
                // Keychain-stored Admin credential (never in profiles.json).
                let key = crate::session::shopify::credential_key(&id);
                delete_profile_secret(&key, &state)?;
            }
            _ => {}
        }
        let oauth_service = match p.protocol.as_str() {
            "dropbox" => Some(crate::session::dropbox::DROPBOX_SERVICE),
            "onedrive" => Some(crate::session::onedrive::ONEDRIVE_SERVICE),
            "gdrive" => Some(crate::session::gdrive::GDRIVE_SERVICE),
            "box" => Some(crate::session::boxdrive::BOX_SERVICE),
            _ => None,
        };
        if let Some(service) = oauth_service {
            // Only reachable after verified OAuth token deletion.
            state.db.forget_keychain(service, &id).map_err(err)?;
        }
        // Grant-imported profiles hold their private key in the OS keychain
        // under `grant-key:<profile-id>` — remove it with the profile.
        if let AuthMethod::KeyRef { key_ref } = &p.auth {
            delete_profile_secret(key_ref, &state)?;
        }
    }
    delete_profile_secret(&profile_password_key(&id), &state)?;
    delete_profile_secret(&profile_key_passphrase_key(&id), &state)?;
    Ok(())
}

// ---------- SSH key generation ----------

/// Suggested defaults for the in-app key generator: the `~/.ssh` dir and a
/// non-colliding filename under it.
#[tauri::command]
pub fn ssh_key_defaults() -> crate::keys::SshKeyDefaults {
    crate::keys::defaults()
}

/// Generate a new SSH keypair, write the private key (PKCS#8 PEM, encrypted when
/// a passphrase is given) plus a `.pub` beside it, and return the public-key line
/// to install on the server. Key generation is CPU-bound (RSA-4096 especially),
/// so it runs on the blocking pool rather than the async runtime.
#[tauri::command]
pub async fn generate_ssh_key(
    req: crate::keys::GenerateKeyRequest,
) -> Result<crate::keys::GeneratedKey, String> {
    tokio::task::spawn_blocking(move || crate::keys::generate(&req))
        .await
        .map_err(err)?
        .map_err(err)
}

/// Derive the public-key line + fingerprint for an existing private key path, so
/// the user can copy it without regenerating. Needs the passphrase if the key is
/// encrypted.
#[tauri::command]
pub async fn ssh_public_key_for(
    path: String,
    passphrase: Option<String>,
) -> Result<crate::keys::GeneratedKey, String> {
    tokio::task::spawn_blocking(move || crate::keys::public_key_for(&path, passphrase.as_deref()))
        .await
        .map_err(err)?
        .map_err(err)
}

// ---------- Sessions ----------

#[tauri::command]
pub async fn test_profile_connection(
    profile_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), GhostFTPError> {
    let mut profile = state
        .profiles
        .get(&profile_id)
        .await
        .map_err(GhostFTPError::from)?
        .ok_or_else(|| {
            GhostFTPError::new(
                ErrorKind::NotFound,
                format!("profile {profile_id} not found"),
            )
        })?;

    hydrate_profile_secrets(&mut profile)?;
    let session_id = state
        .sessions
        .connect(profile, app)
        .await
        .map_err(GhostFTPError::from)?;

    // A successful connection is enough for the probe. Disconnect cleanup is
    // best-effort because SessionManager removes the session from its live map
    // before transport shutdown; a server that drops during QUIT must not turn
    // a successful connection test into a false failure.
    let _ = state.sessions.disconnect(&session_id).await;
    Ok(())
}

#[tauri::command]
pub async fn diagnose_ftp_connection(
    profile_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<crate::network_diagnostics::FtpNetworkDiagnostic, String> {
    let mut profile = state
        .profiles
        .get(&profile_id)
        .await
        .map_err(err)?
        .ok_or_else(|| "Selected FTP profile was not found".to_string())?;
    if !matches!(profile.protocol.as_str(), "ftp" | "ftps") {
        return Err("Network diagnostics currently support saved FTP/FTPS sites only".to_string());
    }
    hydrate_profile_secrets(&mut profile).map_err(err)?;
    Ok(crate::network_diagnostics::diagnose(profile, app, &state).await)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionHealth {
    pub healthy: bool,
    pub protocol: String,
}

#[tauri::command]
pub async fn check_session_health(
    session_id: String,
    state: State<'_, AppState>,
) -> Result<SessionHealth, String> {
    let session = state
        .sessions
        .get(&session_id)
        .await
        .ok_or_else(|| format!("session {session_id} not found"))?;

    match &*session {
        Session::Ftp(ftp) => {
            // Do not discard a live session on an idle socket timeout.
            // Reconnect once, then verify the new authenticated transport.
            check_ftp_session(ftp).await.map_err(|_| {
                "FTP/FTPS transport unavailable; automatic reconnect failed".to_string()
            })?;
        }
        Session::Ssh(ssh) => {
            if !ssh.sftp_available().await {
                return Err("SFTP health check failed to establish a live SFTP channel".into());
            }
        }
        other => {
            return Err(format!(
                "live transport health check is not implemented for {} sessions",
                other.protocol()
            ));
        }
    }

    Ok(SessionHealth {
        healthy: true,
        protocol: session.protocol().to_string(),
    })
}

#[tauri::command]
pub async fn connect(
    profile_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, GhostFTPError> {
    let mut profile = state
        .profiles
        .get(&profile_id)
        .await
        .map_err(GhostFTPError::from)?
        .ok_or_else(|| {
            GhostFTPError::new(
                ErrorKind::NotFound,
                format!("profile {profile_id} not found"),
            )
        })?;
    // Hydrate and establish the transport first. A failed connection attempt
    // must not be recorded as "last used" because the UI sorts and labels sites
    // from this value.
    hydrate_profile_secrets(&mut profile)?;
    let session_id = state
        .sessions
        .connect(profile.clone(), app)
        .await
        .map_err(GhostFTPError::from)?;
    // Persist only secret-free metadata after connection succeeds.
    let mut persisted = profile.clone();
    persisted.last_used = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs());
    protect_profile_secrets(&mut persisted, &state)?;
    if let Err(error) = state.profiles.upsert(persisted).await {
        // The live transport is valid even if recency persistence fails; close
        // it before returning the storage error so frontend/backend state stays
        // consistent.
        let _ = state.sessions.disconnect(&session_id).await;
        return Err(GhostFTPError::from(error));
    }
    // Re-apply a previously-granted Agent Bridge access for this profile (session
    // ids are per-connect, so the bridge tracks the persistent grant by profile).
    state
        .bridge
        .on_session_connected(&session_id, &profile_id)
        .await;
    Ok(session_id)
}

#[tauri::command]
pub async fn test_ephemeral_connection(
    profile: ConnectionProfile,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), GhostFTPError> {
    let session_id = state
        .sessions
        .connect(profile, app)
        .await
        .map_err(GhostFTPError::from)?;

    // See test_profile_connection: probe success is determined by connect, not
    // by the remote transport's response while the temporary session closes.
    let _ = state.sessions.disconnect(&session_id).await;
    Ok(())
}

#[tauri::command]
pub async fn connect_ephemeral(
    profile: ConnectionProfile,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, GhostFTPError> {
    let profile_id = profile.id.clone();
    let session_id = state
        .sessions
        .connect(profile, app)
        .await
        .map_err(GhostFTPError::from)?;
    // Ephemeral Quick Connect sessions deliberately bypass profile persistence
    // and credential storage. They live only for the lifetime of this session.
    state
        .bridge
        .on_session_connected(&session_id, &profile_id)
        .await;
    Ok(session_id)
}

#[tauri::command]
pub async fn disconnect(session_id: String, state: State<'_, AppState>) -> Result<(), String> {
    state.sessions.disconnect(&session_id).await.map_err(err)
}

// ---------- Ghost FTP Agent (Ghost FTP-to-Ghost FTP remote control) ----------

/// A discovered daemon plus what this Ghost FTP already knows about it, so the UI
/// can label machines that are already paired instead of offering to re-pair.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredAgent {
    #[serde(flatten)]
    pub agent: crate::session::agent::discovery::Discovered,
    /// Id of a saved profile whose pinned key matches this machine, if any.
    pub paired_profile_id: Option<String>,
}

/// Discover `ghostftp-agentd` daemons on the local network over mDNS. Best-effort;
/// returns an empty list on a network without multicast rather than erroring.
#[tauri::command]
pub async fn discover_agents(state: State<'_, AppState>) -> Result<Vec<DiscoveredAgent>, String> {
    let found = crate::session::agent::discovery::browse(Duration::from_millis(1500)).await;
    // Map the pinned keys of saved profiles to the fingerprints daemons advertise.
    let mut fp_to_profile = std::collections::HashMap::new();
    for p in state.profiles.list().await.map_err(err)? {
        if let Some(key) = &p.agent_key {
            if let Ok(raw) = ghostftp_agent_proto::decode_public(key) {
                fp_to_profile.insert(ghostftp_agent_proto::fingerprint_of(&raw), p.id.clone());
            }
        }
    }
    Ok(found
        .into_iter()
        .map(|agent| DiscoveredAgent {
            paired_profile_id: fp_to_profile.get(&agent.fingerprint).cloned(),
            agent,
        })
        .collect())
}

/// This controller's own agent public key (base64). Shown in the pairing UI so a
/// user can eyeball which controller a daemon just pinned.
#[tauri::command]
pub async fn agent_public_key() -> Result<String, String> {
    crate::session::agent::controller_public_key().map_err(err)
}

/// Result of pairing, surfaced to the UI to confirm the machine. Carries the
/// daemon's pinned key; the frontend stores it into the profile it saves.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPairResult {
    pub server_key: String,
    pub fingerprint: String,
    pub hostname: String,
    pub os: String,
}

/// Pair with a `ghostftp-agentd` at `host:port` using a one-time `code`. Persists
/// nothing — the connection editor keeps the returned key and only saves a
/// profile once pairing has succeeded, so a failed attempt leaves no
/// half-configured connection behind.
#[tauri::command]
pub async fn pair_agent(host: String, port: u16, code: String) -> Result<AgentPairResult, String> {
    let outcome = crate::session::agent_pair(host.trim(), port, &code)
        .await
        .map_err(err)?;
    Ok(AgentPairResult {
        server_key: outcome.server_key,
        fingerprint: outcome.fingerprint,
        hostname: outcome.system_info.hostname,
        os: outcome.system_info.os,
    })
}

// ---------- Read-only storage access probe for cloud setup ----------

/// Object-store constructors do not contact the provider. An explicit
/// read-only list is required before claiming that credentials work.
#[tauri::command]
pub async fn probe_cloud_storage(profile: ConnectionProfile) -> Result<(), String> {
    let result = tokio::time::timeout(Duration::from_secs(40), async {
        match profile.protocol.as_str() {
            "s3" | "gcs" | "azure" => {
                use futures::TryStreamExt;
                let session = crate::session::object::object_connect(&profile).await?;
                // Streaming the first object (or an empty first listing page)
                // checks real bucket access without materializing every object
                // in accounts containing millions of keys.
                let mut listing = session.store.list(None);
                let _ = listing.try_next().await?;
            }
            "webdav" => {
                crate::session::webdav::webdav_connect(&profile).await?;
            }
            _ => anyhow::bail!("Unsupported cloud storage probe"),
        }
        Ok::<(), anyhow::Error>(())
    })
    .await;
    match result {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => Err(
            "Cloud connection test failed. Check the HTTPS endpoint, access credentials, bucket and listing permissions.".into(),
        ),
        Err(_) => Err("Cloud connection test timed out after 40 seconds".into()),
    }
}

// ---------- Cloud account connection (desktop-only OAuth) ----------

/// Reports whether this build has a public OAuth client ID for each cloud
/// service. A missing ID is a setup requirement, not a user password prompt.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudOAuthAvailability {
    pub dropbox: bool,
    pub onedrive: bool,
    pub gdrive: bool,
    pub box_drive: bool,
}

#[tauri::command]
pub fn cloud_oauth_availability() -> CloudOAuthAvailability {
    CloudOAuthAvailability {
        dropbox: !crate::session::dropbox::dropbox_config()
            .client_id
            .trim()
            .is_empty(),
        onedrive: !crate::session::onedrive::onedrive_config()
            .client_id
            .trim()
            .is_empty(),
        gdrive: !crate::session::gdrive::gdrive_config()
            .client_id
            .trim()
            .is_empty(),
        box_drive: !crate::session::boxdrive::box_config()
            .client_id
            .trim()
            .is_empty(),
    }
}

/// Clean up a newly authorized account if profile persistence subsequently
/// fails. Provider names are strictly allowlisted to avoid arbitrary vault access.
#[tauri::command]
pub async fn cloud_oauth_discard(
    profile_id: String,
    provider: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if uuid::Uuid::parse_str(&profile_id).is_err() {
        return Err("Invalid temporary cloud profile ID".into());
    }
    let service = match provider.as_str() {
        "gdrive" => crate::session::gdrive::GDRIVE_SERVICE,
        "onedrive" => crate::session::onedrive::ONEDRIVE_SERVICE,
        "dropbox" => crate::session::dropbox::DROPBOX_SERVICE,
        "box" => crate::session::boxdrive::BOX_SERVICE,
        _ => return Err("Unsupported cloud provider".into()),
    };
    // Never remove tokens for a saved account, even if the UI has stale state.
    if state
        .profiles
        .get(&profile_id)
        .await
        .map_err(err)?
        .is_some()
    {
        return Err("Cannot discard credentials of a saved cloud account".into());
    }
    crate::oauth::delete_tokens_checked(service, &profile_id)
        .map_err(|_| "OS credential store refused to clear temporary OAuth tokens".to_string())?;
    state.db.forget_keychain(service, &profile_id).map_err(err)
}

// ---------- Dropbox (OAuth cloud) ----------

/// Result of a Dropbox authorization, shown to the user to confirm the account.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DropboxAuthResult {
    pub account_label: String,
}

/// Run the interactive Dropbox OAuth flow (opens the browser, catches the
/// loopback redirect), store the tokens in the OS keychain keyed by `profile_id`,
/// and return the account label. Mirrors agent pairing: the editor persists the
/// profile once this succeeds, so a cancelled flow leaves no saved connection.
#[tauri::command]
pub async fn dropbox_authorize(
    profile_id: String,
    client_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<DropboxAuthResult, String> {
    let mut config = crate::session::dropbox::dropbox_config();
    crate::oauth::use_client_id(&mut config, client_id.as_deref()).map_err(err)?;
    let (tokens, _raw) = crate::oauth::authorize_loopback(&config)
        .await
        .map_err(err)?;
    // Track tokens before touching the OS vault. Even if profile saving
    // later fails, recovery can find the orphaned service/account key.
    state
        .db
        .record_keychain(crate::session::dropbox::DROPBOX_SERVICE, &profile_id)
        .map_err(err)?;
    crate::oauth::store_tokens(
        crate::session::dropbox::DROPBOX_SERVICE,
        &profile_id,
        &tokens,
    )
    .map_err(err)?;

    // Fetch the account label with a throwaway session over the fresh tokens.
    let probe = ConnectionProfile {
        id: profile_id.clone(),
        name: String::new(),
        protocol: "dropbox".into(),
        host: "dropbox.com".into(),
        port: 443,
        username: String::new(),
        auth: AuthMethod::Password {
            password: String::new(),
        },
        default_remote_path: None,
        description: None,
        color: None,
        auto_connect: None,
        bucket: None,
        region: None,
        endpoint: None,
        account: None,
        agent_key: None,
        group: None,
        favorite: None,
        bookmarked: None,
        tags: None,
        last_used: None,
        sort_order: None,
        icon: None,
        jump_host: None,
        jump_port: None,
        jump_username: None,
        keep_alive_seconds: None,
        reconnect_attempts: None,
    };
    let account_label = match crate::session::dropbox_connect(&probe).await {
        Ok(session) => session.account_label().await.unwrap_or_default(),
        Err(_) => String::new(),
    };
    Ok(DropboxAuthResult { account_label })
}

/// Run the interactive OneDrive OAuth flow, store tokens in the keychain keyed by
/// `profile_id`, and return the account label. Same shape as `dropbox_authorize`.
#[tauri::command]
pub async fn onedrive_authorize(
    profile_id: String,
    client_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<DropboxAuthResult, String> {
    let mut config = crate::session::onedrive::onedrive_config();
    crate::oauth::use_client_id(&mut config, client_id.as_deref()).map_err(err)?;
    let (tokens, _raw) = crate::oauth::authorize_loopback(&config)
        .await
        .map_err(err)?;
    // Track tokens before touching the OS vault. Even if profile saving
    // later fails, recovery can find the orphaned service/account key.
    state
        .db
        .record_keychain(crate::session::onedrive::ONEDRIVE_SERVICE, &profile_id)
        .map_err(err)?;
    crate::oauth::store_tokens(
        crate::session::onedrive::ONEDRIVE_SERVICE,
        &profile_id,
        &tokens,
    )
    .map_err(err)?;

    let probe = ConnectionProfile {
        id: profile_id.clone(),
        name: String::new(),
        protocol: "onedrive".into(),
        host: "onedrive.com".into(),
        port: 443,
        username: String::new(),
        auth: AuthMethod::Password {
            password: String::new(),
        },
        default_remote_path: None,
        description: None,
        color: None,
        auto_connect: None,
        bucket: None,
        region: None,
        endpoint: None,
        account: None,
        agent_key: None,
        group: None,
        favorite: None,
        bookmarked: None,
        tags: None,
        last_used: None,
        sort_order: None,
        icon: None,
        jump_host: None,
        jump_port: None,
        jump_username: None,
        keep_alive_seconds: None,
        reconnect_attempts: None,
    };
    let account_label = match crate::session::onedrive_connect(&probe).await {
        Ok(session) => session.account_label().await.unwrap_or_default(),
        Err(_) => String::new(),
    };
    Ok(DropboxAuthResult { account_label })
}

/// Run the interactive Dynamics 365 (delegated) OAuth flow — the OneDrive
/// pattern with the org's `user_impersonation` scope — store tokens in the
/// keychain keyed by `profile_id`, and return the account label. `host` is
/// the environment URL the editor collected (`{org}.crm.dynamics.com`).
#[tauri::command]
pub async fn dynamics_authorize(
    profile_id: String,
    host: String,
) -> Result<DropboxAuthResult, String> {
    let host = host
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string();
    let config = crate::session::dynamics::dynamics_config(&host);
    let (tokens, _raw) = crate::oauth::authorize_loopback(&config)
        .await
        .map_err(err)?;
    crate::oauth::store_tokens(
        crate::session::dynamics::DYNAMICS_TOKEN_SERVICE,
        &profile_id,
        &tokens,
    )
    .map_err(err)?;

    let probe = ConnectionProfile {
        id: profile_id.clone(),
        name: String::new(),
        protocol: "dynamics".into(),
        host: host.clone(),
        port: 443,
        username: String::new(),
        auth: AuthMethod::Password {
            password: String::new(),
        },
        default_remote_path: None,
        description: None,
        color: None,
        auto_connect: None,
        bucket: None,
        region: None,
        endpoint: None,
        account: None,
        agent_key: None,
        group: None,
        favorite: None,
        bookmarked: None,
        tags: None,
        last_used: None,
        sort_order: None,
        icon: None,
        jump_host: None,
        jump_port: None,
        jump_username: None,
        keep_alive_seconds: None,
        reconnect_attempts: None,
    };
    let account_label = match crate::session::dynamics_connect(&probe).await {
        Ok(session) => session.account_label().await.unwrap_or_default(),
        Err(_) => String::new(),
    };
    Ok(DropboxAuthResult { account_label })
}

/// Run the interactive Google Drive OAuth flow, store tokens, return the label.
#[tauri::command]
pub async fn gdrive_authorize(
    profile_id: String,
    client_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<DropboxAuthResult, String> {
    let mut config = crate::session::gdrive::gdrive_config();
    crate::oauth::use_client_id(&mut config, client_id.as_deref()).map_err(err)?;
    let (tokens, _raw) = crate::oauth::authorize_loopback(&config)
        .await
        .map_err(err)?;
    // Track tokens before touching the OS vault. Even if profile saving
    // later fails, recovery can find the orphaned service/account key.
    state
        .db
        .record_keychain(crate::session::gdrive::GDRIVE_SERVICE, &profile_id)
        .map_err(err)?;
    crate::oauth::store_tokens(crate::session::gdrive::GDRIVE_SERVICE, &profile_id, &tokens)
        .map_err(err)?;

    let probe = ConnectionProfile {
        id: profile_id.clone(),
        name: String::new(),
        protocol: "gdrive".into(),
        host: "drive.google.com".into(),
        port: 443,
        username: String::new(),
        auth: AuthMethod::Password {
            password: String::new(),
        },
        default_remote_path: None,
        description: None,
        color: None,
        auto_connect: None,
        bucket: None,
        region: None,
        endpoint: None,
        account: None,
        agent_key: None,
        group: None,
        favorite: None,
        bookmarked: None,
        tags: None,
        last_used: None,
        sort_order: None,
        icon: None,
        jump_host: None,
        jump_port: None,
        jump_username: None,
        keep_alive_seconds: None,
        reconnect_attempts: None,
    };
    let account_label = match crate::session::gdrive_connect(&probe).await {
        Ok(session) => session.account_label().await.unwrap_or_default(),
        Err(_) => String::new(),
    };
    Ok(DropboxAuthResult { account_label })
}

/// Run the interactive Box OAuth flow, store tokens, return the label.
#[tauri::command]
pub async fn box_authorize(
    profile_id: String,
    client_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<DropboxAuthResult, String> {
    let mut config = crate::session::boxdrive::box_config();
    crate::oauth::use_client_id(&mut config, client_id.as_deref()).map_err(err)?;
    let (tokens, _raw) = crate::oauth::authorize_loopback(&config)
        .await
        .map_err(err)?;
    // Track tokens before touching the OS vault. Even if profile saving
    // later fails, recovery can find the orphaned service/account key.
    state
        .db
        .record_keychain(crate::session::boxdrive::BOX_SERVICE, &profile_id)
        .map_err(err)?;
    crate::oauth::store_tokens(crate::session::boxdrive::BOX_SERVICE, &profile_id, &tokens)
        .map_err(err)?;

    let probe = ConnectionProfile {
        id: profile_id.clone(),
        name: String::new(),
        protocol: "box".into(),
        host: "box.com".into(),
        port: 443,
        username: String::new(),
        auth: AuthMethod::Password {
            password: String::new(),
        },
        default_remote_path: None,
        description: None,
        color: None,
        auto_connect: None,
        bucket: None,
        region: None,
        endpoint: None,
        account: None,
        agent_key: None,
        group: None,
        favorite: None,
        bookmarked: None,
        tags: None,
        last_used: None,
        sort_order: None,
        icon: None,
        jump_host: None,
        jump_port: None,
        jump_username: None,
        keep_alive_seconds: None,
        reconnect_attempts: None,
    };
    let account_label = match crate::session::box_connect(&probe).await {
        Ok(session) => session.account_label().await.unwrap_or_default(),
        Err(_) => String::new(),
    };
    Ok(DropboxAuthResult { account_label })
}

/// List the in-flight tracked commands (agent/bridge `exec`s, tails) running on a
/// session, so the UI can show a Jobs panel with a Kill button. Returns an empty
/// list for a non-SSH or unknown session rather than erroring.
#[tauri::command]
pub async fn list_agent_jobs(
    session_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<JobHandle>, String> {
    match state.sessions.get_ssh(&session_id).await {
        Some(ssh) => Ok(ssh.list_jobs().await),
        None => Ok(Vec::new()),
    }
}

/// Terminate a running tracked job (by op_id) on a session — the user-facing
/// "stop this" for a long background command. Returns `true` if a matching live
/// job was found and signalled.
#[tauri::command]
pub async fn kill_agent_job(
    session_id: String,
    op_id: String,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    let Some(ssh) = state.sessions.get_ssh(&session_id).await else {
        return Err(format!("session {session_id} is not a live SSH connection"));
    };
    ssh.kill_job(&op_id).await.map_err(err)
}

#[tauri::command]
pub async fn respond_to_host_prompt(
    request_id: String,
    decision: HostDecision,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .sessions
        .prompts
        .resolve(&request_id, decision)
        .await
        .map_err(err)
}

/// Answer a keyboard-interactive auth prompt (e.g. a forced password change for
/// an expired/temp password). `responses` is one string per prompt, or `null`
/// when the user cancelled the dialog (which aborts the connection).
#[tauri::command]
pub async fn respond_to_auth_prompt(
    request_id: String,
    responses: Option<Vec<String>>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .sessions
        .auth_prompts
        .resolve(&request_id, responses)
        .await
        .map_err(err)
}

// ---------- File system ----------

#[tauri::command]
pub async fn list_directory(
    session_id: String,
    path: String,
    state: State<'_, AppState>,
) -> Result<Vec<DirEntry>, String> {
    let fs = fs_for(&session_id, &state).await?;
    fs.list_dir(&path).await.map_err(err)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileCapabilities {
    #[serde(flatten)]
    capabilities: Capabilities,
    can_recursive_chmod: bool,
}

#[tauri::command]
pub async fn capabilities(
    session_id: String,
    state: State<'_, AppState>,
) -> Result<FileCapabilities, String> {
    let fs = fs_for(&session_id, &state).await?;
    let can_recursive_chmod = if session_id == LOCAL_SESSION {
        cfg!(target_os = "linux")
    } else {
        state
            .sessions
            .get_agent(&session_id)
            .await
            .is_some_and(|agent| agent.system_info.secure_recursive_chmod)
    };
    Ok(FileCapabilities {
        capabilities: fs.capabilities(),
        can_recursive_chmod,
    })
}

/// Largest local file we'll slurp for an image thumbnail. Beyond this the grid
/// falls back to a type icon rather than reading a huge file into memory.
const MAX_PREVIEW_BYTES: u64 = 4 * 1024 * 1024; // 4 MiB

/// Read a small **local** file and return it base64-encoded, so the grid view
/// can render a real image preview instead of a generic icon. Local-only and
/// size-capped: remote previews would need a per-protocol read primitive, which
/// the `RemoteFs` trait doesn't expose yet — the frontend treats an error here
/// as "no preview" and shows the icon.
#[tauri::command]
pub async fn read_file_preview(session_id: String, path: String) -> Result<String, String> {
    if session_id != LOCAL_SESSION {
        return Err("preview is only supported for local files".into());
    }
    let data = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<u8>> {
        use std::io::Read;
        let meta = std::fs::metadata(&path)?;
        if !meta.is_file() || meta.len() > MAX_PREVIEW_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid or oversized preview file",
            ));
        }
        let file = std::fs::File::open(&path)?;
        if !file.metadata()?.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid preview file",
            ));
        }
        let mut data = Vec::new();
        file.take(MAX_PREVIEW_BYTES + 1).read_to_end(&mut data)?;
        if data.len() as u64 > MAX_PREVIEW_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "file too large for preview",
            ));
        }
        Ok(data)
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(data))
}

// ---------- Terminal ----------

#[tauri::command]
pub async fn open_terminal(
    session_id: String,
    cols: u32,
    rows: u32,
    request_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    if session_id == LOCAL_SESSION {
        return Err("Local terminal is not supported".into());
    }
    let ssh = state
        .sessions
        .get_ssh(&session_id)
        .await
        .ok_or_else(|| "FTP sessions have no shell".to_string())?;
    state
        .ptys
        .open(&ssh, cols, rows, request_id, app)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn terminal_write(
    terminal_id: String,
    data: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.ptys.write(&terminal_id, data).await.map_err(err)
}

#[tauri::command]
pub async fn terminal_resize(
    terminal_id: String,
    cols: u32,
    rows: u32,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .ptys
        .resize(&terminal_id, cols, rows)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn close_terminal(terminal_id: String, state: State<'_, AppState>) -> Result<(), String> {
    state.ptys.close(&terminal_id).await.map_err(err)
}

// ---------- Command snippets (Plan 11 Phase 4) ----------
//
// The low-friction, single-session counterpart to Fleet Skills: saved command
// lines with optional `{{variable}}` placeholders, inserted into a live shell
// with one keystroke. Backed by the `snippets` table in `ghostftp.db`; every
// mutation returns the fresh, re-ordered list (most-used first) so the store
// stays in lockstep — the same shape the saved-commands / skills IPC uses.

#[tauri::command]
pub async fn snippet_list(state: State<'_, AppState>) -> Result<Vec<crate::db::Snippet>, String> {
    state.db.list_snippets().map_err(err)
}

#[tauri::command]
pub async fn snippet_save(
    snippet: crate::db::Snippet,
    state: State<'_, AppState>,
) -> Result<Vec<crate::db::Snippet>, String> {
    state
        .db
        .upsert_snippet(
            &snippet.id,
            &snippet.name,
            &snippet.body,
            snippet.folder.as_deref().filter(|s| !s.is_empty()),
        )
        .map_err(err)
}

#[tauri::command]
pub async fn snippet_delete(
    id: String,
    state: State<'_, AppState>,
) -> Result<Vec<crate::db::Snippet>, String> {
    state.db.delete_snippet(&id).map_err(err)
}

/// Record that a snippet's text was inserted into a shell (bumps its use count
/// so it floats up the palette ordering). Returns the re-ordered list.
#[tauri::command]
pub async fn snippet_run(
    id: String,
    state: State<'_, AppState>,
) -> Result<Vec<crate::db::Snippet>, String> {
    state.db.touch_snippet(&id).map_err(err)
}

// ---------- Transfers ----------

#[tauri::command]
pub async fn start_download(
    session_id: String,
    remote_path: String,
    local_dir: String,
    overwrite_policy: Option<OverwritePolicy>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let session = state
        .sessions
        .get(&session_id)
        .await
        .ok_or_else(|| format!("session {session_id} not found"))?;
    state
        .transfers
        .start_download(
            session,
            remote_path,
            local_dir,
            overwrite_policy.unwrap_or_default(),
            app,
        )
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn start_upload(
    session_id: String,
    local_path: String,
    remote_dir: String,
    overwrite_policy: Option<OverwritePolicy>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let session = state
        .sessions
        .get(&session_id)
        .await
        .ok_or_else(|| format!("session {session_id} not found"))?;
    state
        .transfers
        .start_upload(
            session,
            local_path,
            remote_dir,
            overwrite_policy.unwrap_or_default(),
            app,
        )
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn cancel_transfer(
    transfer_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .transfers
        .cancel(&transfer_id, &app)
        .await
        .map_err(err)
}

/// Pause a queued or running transfer (Plan 17 Phase 2). A running one parks
/// at the next chunk boundary; resume re-runs its file from byte 0.
#[tauri::command]
pub async fn transfer_pause(
    transfer_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.transfers.pause(&transfer_id, &app).await.map_err(err)
}

#[tauri::command]
pub async fn transfer_resume(
    transfer_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .transfers
        .resume(&transfer_id, &app)
        .await
        .map_err(err)
}

/// Re-enqueue a failed or canceled transfer with its original source/
/// destination (Plan 17 Phase 3). Same id — the panel row resets in place.
#[tauri::command]
pub async fn transfer_retry(
    transfer_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if let Some(profile_id) = state.transfers.recovery_profile_id(&transfer_id).await {
        let session = if let Some(session) = state.sessions.get_by_profile_id(&profile_id).await {
            session
        } else {
            let mut profile = state
                .profiles
                .get(&profile_id)
                .await
                .map_err(err)?
                .ok_or_else(|| {
                    format!(
                        "Saved profile {profile_id} no longer exists; reconnect the destination manually before retrying this interrupted transfer"
                    )
                })?;
            state
                .transfers
                .validate_recovery_destination(&transfer_id, &profile)
                .await
                .map_err(err)?;
            hydrate_profile_secrets(&mut profile).map_err(err)?;
            let session_id = state
                .sessions
                .connect(profile, app.clone())
                .await
                .map_err(err)?;
            state
                .sessions
                .get(&session_id)
                .await
                .ok_or_else(|| "Recovered session disappeared before retry".to_string())?
        };
        state
            .transfers
            .attach_recovered_session(&transfer_id, session)
            .await
            .map_err(err)?;
    }

    state.transfers.retry(&transfer_id, &app).await.map_err(err)
}

/// Reorder a waiting transfer within its priority tier or assign a new tier.
/// Active transfers are untouched. Unknown operations fail closed.
#[tauri::command]
pub async fn transfer_move(
    transfer_id: String,
    direction: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    use crate::transfer::TransferPriority;
    match direction.as_str() {
        "up" | "down" => state
            .transfers
            .move_in_queue(&transfer_id, direction == "up", &app)
            .await
            .map_err(err),
        "high" | "normal" | "low" => {
            let priority = match direction.as_str() {
                "high" => TransferPriority::High,
                "low" => TransferPriority::Low,
                _ => TransferPriority::Normal,
            };
            state
                .transfers
                .set_queue_priority(&transfer_id, priority, &app)
                .await
                .map_err(err)
        }
        _ => Err("Invalid transfer queue operation".into()),
    }
}

/// Pause admission of new transfers; running ones keep going.
#[tauri::command]
pub async fn transfer_pause_all(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.transfers.pause_all(&app).await;
    Ok(())
}

#[tauri::command]
pub async fn transfer_resume_all(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.transfers.resume_all(&app).await;
    Ok(())
}

/// Live-adjust how many transfers may run at once (1..=32).
#[tauri::command]
pub async fn transfer_set_concurrency(
    count: u32,
    state: State<'_, AppState>,
    app: AppHandle,
) -> Result<(), String> {
    if !(1..=32).contains(&count) {
        return Err("transfer concurrency must be between 1 and 32".into());
    }
    state.transfers.set_concurrency(count as usize);
    state.transfers.bump_queue(&app).await;
    Ok(())
}

/// Opt-in retry-feedback control, bounded by the manual concurrency ceiling.
#[tauri::command]
pub async fn transfer_set_adaptive_concurrency(
    enabled: bool,
    state: State<'_, AppState>,
    app: AppHandle,
) -> Result<(), String> {
    state.transfers.set_adaptive_concurrency(enabled);
    state.transfers.bump_queue(&app).await;
    Ok(())
}

/// Live-adjust automatic retries for transient network/timeout failures.
#[tauri::command]
pub async fn transfer_set_max_retries(
    attempts: u32,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if attempts > 8 {
        return Err("automatic retry attempts must be between 0 and 8".into());
    }
    state.transfers.set_max_auto_retries(attempts as usize);
    Ok(())
}

/// Live-adjust the global bandwidth cap in KiB/s (0 = unlimited). Takes
/// effect on the next chunk of every active transfer (Plan 17 Phase 4).
#[tauri::command]
pub async fn transfer_set_throttle(kbps: u64, state: State<'_, AppState>) -> Result<(), String> {
    state.transfers.set_throttle_kbps(kbps);
    Ok(())
}

/// Read or change the independent saved-site cap (KiB/s, 0 = no site cap).
/// Restrict this first UI integration to the streaming desktop file protocols.
#[tauri::command]
pub async fn transfer_profile_throttle(
    profile_id: String,
    kbps: Option<u64>,
    state: State<'_, AppState>,
) -> Result<u64, String> {
    let profile = state
        .profiles
        .get(&profile_id)
        .await
        .map_err(err)?
        .ok_or_else(|| "Saved profile not found".to_string())?;
    if !matches!(profile.protocol.as_str(), "ftp" | "ftps" | "sftp") {
        return Err("Site bandwidth limits require FTP, FTPS or SFTP".into());
    }
    if let Some(rate) = kbps {
        state
            .transfers
            .set_profile_throttle_kbps(&profile_id, rate)
            .map_err(err)?;
    }
    state
        .transfers
        .profile_throttle_kbps(&profile_id)
        .map_err(err)
}

/// Live-adjust the delta-sync switch (Plan 23). Applies to the next transfer
/// decision; `GHOSTFTP_DELTA=0` still force-disables regardless of the setting.
#[tauri::command]
pub async fn transfer_set_delta_sync(
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.transfers.set_delta_enabled(enabled);
    Ok(())
}

/// Queue snapshot for the panel's initial load (waiting FIFO + pause-all +
/// concurrency + throttle).
#[tauri::command]
pub async fn transfer_queue_state(
    state: State<'_, AppState>,
) -> Result<crate::transfer::QueueState, String> {
    Ok(state.transfers.queue_state().await)
}

#[tauri::command]
pub async fn list_transfers(state: State<'_, AppState>) -> Result<Vec<Transfer>, String> {
    Ok(state.transfers.list().await)
}

fn transfer_history_csv_cell(value: &str) -> String {
    let mut safe = value.to_string();
    if matches!(
        safe.chars().next(),
        Some('=' | '+' | '-' | '@' | '\t' | '\r')
    ) {
        safe.insert(0, '\'');
    }

    if safe.chars().any(|ch| matches!(ch, ',' | '"' | '\n' | '\r')) {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

/// Export the persisted transfer ledger to a user-selected CSV file.
///
/// Raw backend error strings are intentionally excluded because they may contain
/// transport/server details that do not belong in a shareable history export.
#[tauri::command]
pub async fn export_transfer_history(
    path: String,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    if path.trim().is_empty() {
        return Err("transfer history export path is empty".into());
    }

    let transfers = state.transfers.list().await;
    let mut csv = String::from(
        "\u{feff}id,started_at_unix,kind,status,source,destination,size_bytes,transferred_bytes,delta_sent_bytes,delta_reused_bytes\n",
    );

    for transfer in &transfers {
        let kind = format!("{:?}", transfer.kind).to_ascii_lowercase();
        let status = format!("{:?}", transfer.status).to_ascii_lowercase();
        let delta_sent = transfer
            .delta
            .as_ref()
            .map(|delta| delta.sent.to_string())
            .unwrap_or_default();
        let delta_reused = transfer
            .delta
            .as_ref()
            .map(|delta| delta.reused.to_string())
            .unwrap_or_default();

        csv.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{}\n",
            transfer_history_csv_cell(&transfer.id),
            transfer.started_at,
            transfer_history_csv_cell(&kind),
            transfer_history_csv_cell(&status),
            transfer_history_csv_cell(&transfer.source),
            transfer_history_csv_cell(&transfer.destination),
            transfer.size,
            transfer.transferred,
            delta_sent,
            delta_reused,
        ));
    }

    std::fs::write(Path::new(&path), csv).map_err(err)?;
    Ok(transfers.len())
}

#[tauri::command]
pub async fn start_directory_download(
    session_id: String,
    remote_dir: String,
    local_dir: String,
    overwrite_policy: Option<OverwritePolicy>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let session = state
        .sessions
        .get(&session_id)
        .await
        .ok_or_else(|| format!("session {session_id} not found"))?;
    state
        .transfers
        .start_directory_download(
            session,
            remote_dir,
            local_dir,
            overwrite_policy.unwrap_or_default(),
            app,
        )
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn start_directory_upload(
    session_id: String,
    local_dir: String,
    remote_dir: String,
    overwrite_policy: Option<OverwritePolicy>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let session = state
        .sessions
        .get(&session_id)
        .await
        .ok_or_else(|| format!("session {session_id} not found"))?;
    state
        .transfers
        .start_directory_upload(
            session,
            local_dir,
            remote_dir,
            overwrite_policy.unwrap_or_default(),
            app,
        )
        .await
        .map_err(err)
}

// ---------- File ops (rename, delete, mkdir, chmod) ----------
//
// Polymorphic dispatch on session type. The UI doesn't need to know whether
// it's talking to SFTP or FTP — RemoteFs hides that.

async fn fs_for(session_id: &str, state: &AppState) -> Result<Box<dyn RemoteFs>, String> {
    if session_id == LOCAL_SESSION {
        return Ok(Box::new(crate::remotefs::local::LocalFs));
    }
    let session = state
        .sessions
        .get(session_id)
        .await
        .ok_or_else(|| format!("session {session_id} not found"))?;
    Ok(fs_for_session(&session))
}

/// `fs_for` for other subsystems (e.g. the disk-usage scanner) that resolve a
/// `RemoteFs` from a session id — same `local`-aware dispatch, exported.
pub async fn fs_for_public(
    session_id: &str,
    state: &AppState,
) -> Result<Box<dyn RemoteFs>, String> {
    fs_for(session_id, state).await
}

pub fn fs_for_session(session: &Arc<Session>) -> Box<dyn RemoteFs> {
    match &**session {
        Session::Ssh(ssh) => Box::new(crate::remotefs::sftp::SftpFs::new(ssh.clone())),
        Session::Ftp(ftp) => Box::new(crate::remotefs::ftp::FtpFs::new(ftp.clone())),
        Session::Object(obj) => Box::new(crate::remotefs::object::ObjectFs::new(obj.clone())),
        Session::Webdav(dav) => Box::new(crate::remotefs::webdav::WebdavFs::new(dav.clone())),
        Session::Http(http) => Box::new(crate::remotefs::http::HttpFs::new(http.clone())),
        Session::Dropbox(dbx) => Box::new(crate::remotefs::dropbox::DropboxFs::new(dbx.clone())),
        Session::OneDrive(od) => Box::new(crate::remotefs::onedrive::OneDriveFs::new(od.clone())),
        Session::GDrive(gd) => Box::new(crate::remotefs::gdrive::GDriveFs::new(gd.clone())),
        Session::Box(bx) => Box::new(crate::remotefs::boxdrive::BoxFs::new(bx.clone())),
        Session::Shopify(sh) => Box::new(crate::remotefs::shopify::ShopifyFs::new(sh.clone())),
        Session::HubSpot(hs) => Box::new(crate::remotefs::hubspot::HubSpotFs::new(hs.clone())),
        Session::Dynamics(dynm) => {
            Box::new(crate::remotefs::dynamics::DynamicsFs::new(dynm.clone()))
        }
        Session::Agent(agent) => Box::new(crate::remotefs::agent::AgentFs::new(agent.clone())),
    }
}

#[tauri::command]
pub async fn rename_path(
    session_id: String,
    from: String,
    to: String,
    state: State<'_, AppState>,
) -> Result<(), GhostFTPError> {
    if from.trim().is_empty() || to.trim().is_empty() {
        return Err(GhostFTPError::new(
            ErrorKind::InvalidInput,
            "rename source and destination must not be empty",
        ));
    }
    if from == to {
        return Ok(());
    }
    let fs = fs_for(&session_id, &state).await?;
    fs.rename(&from, &to).await.map_err(GhostFTPError::from)
}

#[tauri::command]
pub async fn delete_path(
    session_id: String,
    path: String,
    recursive: bool,
    state: State<'_, AppState>,
) -> Result<(), GhostFTPError> {
    let fs = fs_for(&session_id, &state).await?;
    fs.delete(&path, recursive)
        .await
        .map_err(GhostFTPError::from)
}

#[tauri::command]
pub async fn create_directory(
    session_id: String,
    path: String,
    state: State<'_, AppState>,
) -> Result<(), GhostFTPError> {
    if path.trim().is_empty() || matches!(path.trim(), "." | "..") {
        return Err(GhostFTPError::new(
            ErrorKind::InvalidInput,
            "directory path must identify a named directory",
        ));
    }
    let fs = fs_for(&session_id, &state).await?;
    fs.create_dir(&path).await.map_err(GhostFTPError::from)
}

#[tauri::command]
pub async fn chmod_path(
    session_id: String,
    path: String,
    mode: u32,
    state: State<'_, AppState>,
) -> Result<(), GhostFTPError> {
    if path.trim().is_empty() || matches!(path.trim(), "." | "..") || mode > 0o777 {
        return Err(GhostFTPError::new(
            ErrorKind::InvalidInput,
            "permissions require a named path and a POSIX mode between 000 and 777",
        ));
    }
    let fs = fs_for(&session_id, &state).await?;
    fs.chmod(&path, mode).await.map_err(GhostFTPError::from)
}

/// Recursive permissions require a backend with confined native traversal.
/// Udaljeni Agent koristi isti ograničeni nativni obilazak, bez shell fallbacka.
#[tauri::command]
pub async fn chmod_path_recursive(
    session_id: String,
    path: String,
    mode: u32,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if path.trim().is_empty() || matches!(path.trim(), "." | "..") || mode > 0o777 {
        return Err(
            "Recursive permissions require a named path and a POSIX mode between 000 and 777"
                .into(),
        );
    }
    if session_id != LOCAL_SESSION {
        use ghostftp_agent_proto::msg::{Request, Response};

        let agent = state
            .sessions
            .get_agent(&session_id)
            .await
            .filter(|agent| agent.system_info.secure_recursive_chmod)
            .ok_or_else(|| {
                "Secure recursive permissions are not supported by this remote backend".to_string()
            })?;
        let response = agent
            .request_once(Request::ChmodRecursive { path, mode })
            .await
            .map_err(err)?;
        return match response {
            Response::Ok => Ok(()),
            Response::Error { message, .. } => Err(message),
            _ => Err("Unexpected recursive permissions response".into()),
        };
    }
    #[cfg(target_os = "linux")]
    {
        tokio::task::spawn_blocking(move || {
            crate::remotefs::local::chmod_local_recursive(&path, mode).map_err(err)
        })
        .await
        .map_err(err)?
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("Recursive POSIX permissions are not supported on this local platform".into())
    }
}

/// SHA-256 checksum for a local or SFTP/SSH file. This is deliberately honest:
/// protocols without a streaming read primitive return unsupported rather than
/// showing a fabricated digest.
#[tauri::command]
pub async fn checksum_path(
    session_id: String,
    path: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    if session_id == LOCAL_SESSION {
        return tokio::task::spawn_blocking(move || -> Result<String, String> {
            use std::io::Read;
            let mut file = std::fs::File::open(&path).map_err(err)?;
            if file.metadata().map_err(err)?.is_dir() {
                return Err("Checksums are available for files only".into());
            }
            let mut hasher = Sha256::new();
            let mut buffer = [0u8; 1024 * 128];
            loop {
                let n = file.read(&mut buffer).map_err(err)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buffer[..n]);
            }
            Ok(format!("{:x}", hasher.finalize()))
        })
        .await
        .map_err(err)?;
    }
    let session = state
        .sessions
        .get(&session_id)
        .await
        .ok_or_else(|| format!("session {session_id} not found"))?;
    match &*session {
        Session::Ssh(ssh) => {
            let out = ssh
                .exec(&format!("sha256sum -b -- {}", sh_quote(&path)))
                .await
                .map_err(err)?;
            if out.exit_code != Some(0) {
                let message = out.stderr.trim();
                return Err(if message.is_empty() {
                    "checksum failed".into()
                } else {
                    message.into()
                });
            }
            out.stdout
                .split_whitespace()
                .next()
                .map(str::to_string)
                .filter(|value| value.len() == 64)
                .ok_or_else(|| "server returned an invalid SHA-256 result".to_string())
        }
        _ => Err("SHA-256 is currently supported for local files and SFTP/SSH connections".into()),
    }
}

// ---------- Duplicate ----------

/// POSIX single-quote a string so it survives spaces / shell metacharacters when
/// interpolated into a remote command. `'` is closed, escaped, and reopened.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Split a POSIX path into (parent, last-component). "/foo" → ("", "foo"),
/// "/a/b" → ("/a", "b"), "rel" → (".", "rel").
fn split_remote(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(0) => ("", &path[1..]),
        Some(i) => (&path[..i], &path[i + 1..]),
        None => (".", path),
    }
}

/// "foo.txt" + 1 → "foo copy.txt"; + 2 → "foo copy 2.txt". The extension (a dot
/// that isn't the leading char) is preserved; dotfiles / extension-less names
/// just get the suffix appended.
fn copy_name(name: &str, n: usize) -> String {
    let suffix = if n <= 1 {
        " copy".to_string()
    } else {
        format!(" copy {n}")
    };
    match name.rfind('.') {
        Some(i) if i > 0 => format!("{}{}{}", &name[..i], suffix, &name[i..]),
        _ => format!("{name}{suffix}"),
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

fn duplicate_local(path: &str) -> Result<(), String> {
    let src = Path::new(path);
    if !src.exists() {
        return Err(format!("{path} does not exist"));
    }
    let parent = src
        .parent()
        .ok_or_else(|| "can't duplicate this path".to_string())?;
    let name = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "invalid file name".to_string())?;

    let mut n = 1;
    let mut dst = parent.join(copy_name(name, n));
    while dst.exists() {
        n += 1;
        if n > 1000 {
            return Err("too many copies already exist".into());
        }
        dst = parent.join(copy_name(name, n));
    }

    if src.is_dir() {
        copy_dir_recursive(src, &dst).map_err(err)?;
    } else {
        std::fs::copy(src, &dst).map_err(err)?;
    }
    Ok(())
}

async fn duplicate_ssh(ssh: &Arc<SshSession>, path: &str) -> Result<(), String> {
    let path = path.trim_end_matches('/');
    if path.is_empty() || matches!(path, "." | "..") {
        return Err("Duplicate requires a named remote file or directory".into());
    }
    let (parent, name) = split_remote(path);
    if name.is_empty() || matches!(name, "." | "..") {
        return Err("Duplicate requires a named remote file or directory".into());
    }
    let mut n = 1;
    let dst = loop {
        let cand = format!("{parent}/{}", copy_name(name, n));
        let probe = ssh
            .exec(&format!("test -e {}", sh_quote(&cand)))
            .await
            .map_err(err)?;
        if probe.exit_code != Some(0) {
            break cand; // doesn't exist yet
        }
        n += 1;
        if n > 1000 {
            return Err("too many copies already exist".into());
        }
    };
    let out = ssh
        .exec(&format!("cp -a -- {} {}", sh_quote(path), sh_quote(&dst)))
        .await
        .map_err(err)?;
    if out.exit_code != Some(0) {
        let msg = out.stderr.trim();
        return Err(if msg.is_empty() {
            "copy failed".into()
        } else {
            format!("copy failed: {msg}")
        });
    }
    Ok(())
}

/// Copy a file/folder next to the original under a free "… copy" name. Local
/// uses a filesystem copy; SSH uses `cp -a` server-side. FTP/object stores have
/// no copy primitive, so they're refused.
#[tauri::command]
pub async fn duplicate_path(
    session_id: String,
    path: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if session_id == LOCAL_SESSION {
        return duplicate_local(&path);
    }
    let session = state
        .sessions
        .get(&session_id)
        .await
        .ok_or_else(|| format!("session {session_id} not found"))?;
    match &*session {
        Session::Ssh(ssh) => duplicate_ssh(ssh, &path).await,
        _ => Err("Duplicate isn't supported on this connection yet".into()),
    }
}

// ---------- Server-side archive + download ----------

/// Archive a remote directory on the server (a single `tar`/`zip` command) and
/// download the resulting file — far cheaper than walking the tree and pulling
/// each file. The temp archive lives in a unique `/tmp` dir so the downloaded
/// file keeps a friendly name (`<folder>.tar.gz`); it's removed after a
/// confirmed successful download. SSH/SFTP only.
#[tauri::command]
pub async fn start_archive_download(
    session_id: String,
    remote_path: String,
    format: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let maintenance = state.transfers.background_admission().map_err(err)?;
    let ssh = state
        .sessions
        .get_ssh(&session_id)
        .await
        .ok_or_else(|| "Archiving requires an SSH/SFTP connection".to_string())?;
    let session = state
        .sessions
        .get(&session_id)
        .await
        .ok_or_else(|| format!("session {session_id} not found"))?;

    let folder = remote_path.trim_end_matches('/');
    if folder.is_empty() || matches!(folder, "." | "..") {
        return Err("Can't archive a filesystem root or dot path".into());
    }
    let (parent, base) = split_remote(folder);
    if base.is_empty() || matches!(base, "." | "..") {
        return Err("Archive requires a named remote directory".into());
    }
    let parent = if parent.is_empty() { "/" } else { parent };

    let is_zip = format == "zip";
    let ext = if is_zip { "zip" } else { "tar.gz" };
    let tmp_dir = format!("/tmp/ghostftp-archive-{}", Uuid::new_v4());
    let tmp = format!("{tmp_dir}/{base}.{ext}");

    // `cd parent` (zip) / `-C parent` (tar) so paths inside the archive are
    // relative to the folder, not absolute.
    let build = if is_zip {
        format!(
            "umask 077 && mkdir -m 700 {dir} && cd {p} && zip -r -q {out} {b}",
            dir = sh_quote(&tmp_dir),
            p = sh_quote(parent),
            out = sh_quote(&tmp),
            b = sh_quote(&format!("./{base}")),
        )
    } else {
        format!(
            "umask 077 && mkdir -m 700 {dir} && tar -czf {out} -C {p} -- {b}",
            dir = sh_quote(&tmp_dir),
            out = sh_quote(&tmp),
            p = sh_quote(parent),
            b = sh_quote(base),
        )
    };

    let out = ssh.exec(&build).await.map_err(err)?;
    if out.exit_code != Some(0) {
        let _ = ssh.exec(&format!("rm -rf {}", sh_quote(&tmp_dir))).await;
        let stderr = out.stderr.trim();
        let hint =
            if is_zip && (stderr.contains("not found") || stderr.contains("command not found")) {
                "  (the `zip` command may not be installed on the server — try .tar.gz)"
            } else {
                ""
            };
        return Err(format!(
            "Archive failed: {}{}",
            if stderr.is_empty() {
                "non-zero exit"
            } else {
                stderr
            },
            hint
        ));
    }

    let dir = app
        .path()
        .download_dir()
        .or_else(|_| app.path().app_data_dir())
        .map_err(err)?;
    std::fs::create_dir_all(&dir).map_err(err)?;
    let local_dir = dir.to_string_lossy().into_owned();

    let id = state
        .transfers
        .start_download(
            session,
            tmp.clone(),
            local_dir,
            OverwritePolicy::Rename,
            app,
        )
        .await
        .map_err(err)?;

    // Poll the transfer; delete the private server-side temp dir on success only.
    let transfers = Arc::clone(&state.transfers);
    let ssh_cleanup = Arc::clone(&ssh);
    let tmp_dir_cleanup = tmp_dir.clone();
    let id_cleanup = id.clone();
    tokio::spawn(async move {
        let _maintenance = maintenance;
        for _ in 0..14_400u32 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            match transfers.snapshot(&id_cleanup).await {
                Some(t) if archive_cleanup_allowed(t.status) => {
                    match ssh_cleanup
                        .exec(&format!("rm -rf {}", sh_quote(&tmp_dir_cleanup)))
                        .await
                    {
                        Ok(output) if output.exit_code == Some(0) => {}
                        _ => tracing::warn!("Remote archive cleanup failed"),
                    }
                    return;
                }
                Some(t)
                    if matches!(
                        t.status,
                        TransferStatus::Error | TransferStatus::Canceled | TransferStatus::Skipped
                    ) =>
                {
                    break
                }
                Some(_) => {}
                None => break,
            }
        }
        // Keep a private archive on failure, cancellation, missing state or
        // timeout. Deleting it would invalidate a retry or interrupt a slow copy.
        tracing::warn!("Remote archive retained because download completion was not confirmed");
    });

    Ok(id)
}

// A successful transfer is the only evidence that the remote archive can
// safely be removed. Failed or paused transfers may still need the source.
fn archive_cleanup_allowed(status: TransferStatus) -> bool {
    status == TransferStatus::Done
}

#[cfg(test)]
mod archive_cleanup_tests {
    use super::*;

    #[test]
    fn only_successful_download_permits_remote_archive_cleanup() {
        assert!(archive_cleanup_allowed(TransferStatus::Done));
        for status in [
            TransferStatus::Queued,
            TransferStatus::Transferring,
            TransferStatus::Paused,
            TransferStatus::Canceled,
            TransferStatus::Error,
            TransferStatus::Skipped,
        ] {
            assert!(!archive_cleanup_allowed(status));
        }
    }
}

// ---------- Importers (OpenSSH config, FileZilla, PuTTY) ----------

use crate::importers::{self, ProfilePreview};

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImporterPaths {
    pub openssh: Option<String>,
    pub filezilla: Option<String>,
    pub putty: Option<String>,
}

#[tauri::command]
pub fn importer_default_paths() -> ImporterPaths {
    ImporterPaths {
        openssh: importers::openssh::default_path().map(|p| p.display().to_string()),
        filezilla: importers::filezilla::default_path().map(|p| p.display().to_string()),
        putty: importers::putty::default_path().map(|p| p.display().to_string()),
    }
}

#[tauri::command]
pub fn import_openssh(path: Option<String>) -> Result<Vec<ProfilePreview>, String> {
    let path = path
        .map(std::path::PathBuf::from)
        .or_else(importers::openssh::default_path)
        .ok_or_else(|| "could not determine ~/.ssh/config location".to_string())?;
    importers::openssh::parse_file(&path).map_err(err)
}

#[tauri::command]
pub fn import_filezilla(path: Option<String>) -> Result<Vec<ProfilePreview>, String> {
    let path = path
        .map(std::path::PathBuf::from)
        .or_else(importers::filezilla::default_path)
        .ok_or_else(|| "could not determine FileZilla sitemanager.xml location".to_string())?;
    importers::filezilla::parse_file(&path).map_err(err)
}

#[tauri::command]
pub fn import_putty() -> Result<Vec<ProfilePreview>, String> {
    importers::putty::parse_default().map_err(err)
}

#[tauri::command]
pub async fn save_imported_profiles(
    previews: Vec<ProfilePreview>,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    let n = previews.len();
    for preview in previews {
        let mut profile = preview.into_profile();
        protect_profile_secrets(&mut profile, &state)?;
        state.profiles.upsert(profile).await.map_err(err)?;
    }
    Ok(n)
}

// ---------- Sync ----------

use crate::sync::{self, SyncDirection, SyncPlan, SyncStrategy};

#[tauri::command]
pub async fn sync_plan(
    session_id: String,
    local_path: String,
    remote_path: String,
    direction: SyncDirection,
    strategy: SyncStrategy,
    state: State<'_, AppState>,
) -> Result<SyncPlan, String> {
    let local_fs: Box<dyn RemoteFs> = Box::new(crate::remotefs::local::LocalFs);
    let remote_fs = fs_for(&session_id, &state).await?;
    let mut plan = sync::plan(
        local_fs.as_ref(),
        remote_fs.as_ref(),
        &local_path,
        &remote_path,
        direction,
        strategy,
    )
    .await
    .map_err(err)?;
    plan.preview_session_id = Some(session_id);
    Ok(plan)
}

// Default Azure endpoints bind an explicit storage account and container.
// Other object providers/custom endpoints do not inherit that capability.
fn reviewed_object_account(session: &Session) -> Option<String> {
    let Session::Object(obj) = session else {
        return None;
    };
    let profile = &obj.profile;
    if profile.protocol != "azure"
        || profile
            .endpoint
            .as_ref()
            .is_some_and(|endpoint| !endpoint.is_empty())
    {
        return None;
    }
    let account = profile
        .account
        .as_deref()
        .filter(|value| !value.is_empty())
        .unwrap_or(&profile.username);
    if account.is_empty()
        || obj.container.is_empty()
        || !account
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        || !obj
            .container
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return None;
    }
    Some(account.to_string())
}

// Only backends with native content hashing and a stable profile namespace
// are eligible.
async fn three_way_capture(
    session_id: &str,
    local_path: &str,
    remote_path: &str,
    state: &AppState,
) -> anyhow::Result<(String, sync::three_way::Snapshot, sync::three_way::Snapshot)> {
    let session = state
        .sessions
        .get(session_id)
        .await
        .ok_or_else(|| anyhow::anyhow!("Connection is no longer active"))?;
    let object_account = reviewed_object_account(&session);
    anyhow::ensure!(
        matches!(&*session, Session::Ssh(_) | Session::Ftp(_)) || object_account.is_some(),
        "Content comparison is available for FTP, FTPS, SFTP and standard Azure storage"
    );
    let profile = session.profile();
    anyhow::ensure!(
        !profile.id.is_empty() && (!profile.host.is_empty() || object_account.is_some()),
        "Connection identity is missing"
    );
    let root = Path::new(local_path);
    anyhow::ensure!(root.is_absolute(), "Select an absolute local folder");
    let canonical = std::fs::canonicalize(root)?;
    anyhow::ensure!(canonical.is_dir(), "Select an existing local folder");
    let canonical_text = canonical
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Local folder path is not valid UTF-8"))?;
    let pinned = crate::transfer::ReviewedDownloadRoot::new(canonical.clone(), state.db.clone())?;
    anyhow::ensure!(
        remote_path.starts_with('/')
            && !remote_path.contains('\\')
            && !remote_path.chars().any(char::is_control)
            && !remote_path.split('/').any(|p| matches!(p, "." | "..")),
        "Select an absolute remote folder"
    );
    let normalized_remote = remote_path.trim_end_matches('/');
    let normalized_remote = if normalized_remote.is_empty() {
        "/"
    } else {
        normalized_remote
    };
    if object_account.is_some() {
        anyhow::ensure!(
            normalized_remote == "/"
                || normalized_remote.strip_prefix('/').is_some_and(|key| key
                    .split('/')
                    .all(sync::three_way::safe_reviewed_object_leaf)),
            "Select an unambiguous Azure storage prefix"
        );
    }
    // Preserve the established FTP/SFTP scope. Bind the new object scope
    // to the actual storage account, container and pinned local root.
    let identity = if let Some(account) = object_account {
        serde_json::to_string(&(
            "ghostftp-three-way-azure-root-v1",
            pinned.identity()?,
            &profile.id,
            account,
            &profile.bucket,
        ))?
    } else {
        serde_json::to_string(&(
            "ghostftp-three-way-root-v2",
            pinned.identity()?,
            &profile.id,
            &profile.protocol,
            &profile.host,
            profile.port,
            &profile.username,
            &profile.jump_host,
            profile.jump_port,
            &profile.jump_username,
        ))?
    };
    let scope = sync::three_way::scope(&identity, canonical_text, normalized_remote)?;
    let local_fs = crate::remotefs::local::LocalFs;
    let remote_fs = fs_for_session(&session);
    let local = sync::three_way::capture(&local_fs, canonical_text, None).await?;
    let remote =
        sync::three_way::capture(remote_fs.as_ref(), normalized_remote, Some(&session)).await?;
    anyhow::ensure!(
        std::fs::canonicalize(root)? == canonical,
        "Local folder changed during comparison"
    );
    pinned.verify()?;
    // Refuse to publish a preview for a disconnected or replaced session.
    let live = state
        .sessions
        .get(session_id)
        .await
        .ok_or_else(|| anyhow::anyhow!("Connection is no longer active"))?;
    anyhow::ensure!(Arc::ptr_eq(&session, &live), "Connection changed");
    Ok((scope, local, remote))
}

#[tauri::command]
pub async fn sync_three_way_preview(
    session_id: String,
    local_path: String,
    remote_path: String,
    state: State<'_, AppState>,
) -> Result<sync::three_way::Preview, String> {
    let (scope, local, remote) = three_way_capture(&session_id, &local_path, &remote_path, &state)
        .await
        .map_err(err)?;
    let baseline = state.db.load_three_way_baseline(&scope).map_err(err)?;
    let mut preview =
        sync::three_way::preview(&scope, &session_id, baseline.as_ref(), &local, &remote)
            .map_err(err)?;
    preview.pending_journal_count = state.db.verify_sync_download_journal(&scope).map_err(err)?;
    let session = state
        .sessions
        .get(&session_id)
        .await
        .ok_or_else(|| "Connection is no longer active".to_string())?;
    let object = reviewed_object_account(&session).is_some();
    preview.restore_choices =
        sync::three_way::restore_choices(&preview.decisions, &local, &remote, object);
    if let Ok(resolved) = sync::three_way::resolve_restorations(
        &preview.decisions,
        &preview.restore_choices,
        &preview.restore_choices,
    ) {
        preview.can_restore_reviewed = if object {
            sync::three_way::missing_bidirectional_plan(&resolved, &local, &remote).is_ok()
        } else {
            sync::three_way::missing_download_paths(&resolved, &local, &remote).is_ok()
        };
    }
    if object {
        preview.can_sync_missing_both =
            sync::three_way::missing_bidirectional_plan(&preview.decisions, &local, &remote)
                .is_ok();
        // Object-key validation must not be bypassed through the older action.
        preview.can_download_missing = false;
    }
    Ok(preview)
}

#[tauri::command]
pub async fn sync_three_way_checkpoint(
    session_id: String,
    local_path: String,
    remote_path: String,
    fingerprint: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let _maintenance = state.transfers.background_admission().map_err(err)?;
    let (scope, local, remote) = three_way_capture(&session_id, &local_path, &remote_path, &state)
        .await
        .map_err(err)?;
    let baseline = state.db.load_three_way_baseline(&scope).map_err(err)?;
    state.db.verify_sync_download_journal(&scope).map_err(err)?;
    let current = sync::three_way::preview(&scope, &session_id, baseline.as_ref(), &local, &remote)
        .map_err(err)?;
    sync::three_way::verify_checkpoint_preview(&current, &fingerprint).map_err(err)?;
    let saved = state
        .db
        .commit_three_way_baseline(&scope, current.baseline_revision.as_deref(), local, remote)
        .map_err(err)?;
    Ok(saved.revision)
}

/// Execute only the verified non-replacing download subset of a three-way
/// comparison. Do not advance the baseline on partial success or if either
/// inventory differs from the original reviewed remote snapshot.
#[tauri::command]
pub async fn sync_three_way_download_missing(
    session_id: String,
    local_path: String,
    remote_path: String,
    fingerprint: String,
    resolutions: Option<std::collections::BTreeMap<String, sync::three_way::RestoreChoice>>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let _maintenance = state.transfers.background_admission().map_err(err)?;
    let session = state
        .sessions
        .get(&session_id)
        .await
        .ok_or_else(|| "Connection is no longer active".to_string())?;
    let canonical = std::fs::canonicalize(&local_path).map_err(err)?;
    let root = crate::transfer::ReviewedDownloadRoot::new(canonical.clone(), state.db.clone())
        .map_err(err)?;
    let (scope, local, remote) = three_way_capture(&session_id, &local_path, &remote_path, &state)
        .await
        .map_err(err)?;
    root.verify().map_err(err)?;
    let baseline = state.db.load_three_way_baseline(&scope).map_err(err)?;
    let mut reviewed =
        sync::three_way::preview(&scope, &session_id, baseline.as_ref(), &local, &remote)
            .map_err(err)?;
    if reviewed.fingerprint != fingerprint {
        return Err("Folder contents or baseline changed; compare again".into());
    }
    let object = reviewed_object_account(&session).is_some();
    if let Some(selected) = resolutions {
        let allowed =
            sync::three_way::restore_choices(&reviewed.decisions, &local, &remote, object);
        reviewed.decisions =
            sync::three_way::resolve_restorations(&reviewed.decisions, &allowed, &selected)
                .map_err(err)?;
    }
    let (paths, expected) = if object {
        sync::three_way::missing_bidirectional_plan(&reviewed.decisions, &local, &remote)
            .map_err(err)?
    } else {
        (
            sync::three_way::missing_download_paths(&reviewed.decisions, &local, &remote)
                .map_err(err)?,
            remote.clone(),
        )
    };
    let intent = state
        .db
        .begin_sync_download(&scope, &reviewed, &expected, &paths)
        .map_err(err)?;
    for path in paths {
        let live = state
            .sessions
            .get(&session_id)
            .await
            .ok_or_else(|| "Connection is no longer active".to_string())?;
        if !Arc::ptr_eq(&session, &live)
            || std::fs::canonicalize(&local_path).map_err(err)? != canonical
        {
            return Err("Connection or local folder changed; compare again".into());
        }
        let Some(sync::three_way::Node::File { sha256, size }) = expected.get(&path) else {
            return Err("Reviewed source is not a regular file".into());
        };
        root.verify().map_err(err)?;
        let source = format!("{}/{}", remote_path.trim_end_matches('/'), path);
        state
            .db
            .prepare_sync_download_file(&intent, &path)
            .map_err(err)?;
        let id = match reviewed.decisions.get(&path) {
            Some(sync::three_way::Decision::CopyRemoteToLocal) => state
                .transfers
                .start_reviewed_download(
                    session.clone(),
                    source,
                    root.clone(),
                    sha256.clone(),
                    app.clone(),
                )
                .await
                .map_err(err)?,
            Some(sync::three_way::Decision::CopyLocalToRemote) => state
                .transfers
                .start_reviewed_object_upload(
                    session.clone(),
                    source,
                    root.clone(),
                    sync::three_way::Node::File {
                        size: *size,
                        sha256: sha256.clone(),
                    },
                    app.clone(),
                )
                .await
                .map_err(err)?,
            _ => return Err("Unsupported reviewed operation".into()),
        };
        crate::foldersync::wait_for_transfers(&state.transfers, std::slice::from_ref(&id))
            .await
            .map_err(err)?;
        // A terminal transfer status alone is not independent content evidence.
        root.verify().map_err(err)?;
        let local_root = canonical
            .to_str()
            .ok_or_else(|| "Local folder path is not valid UTF-8".to_string())?;
        let remote_root = remote_path.trim_end_matches('/');
        let remote_root = if remote_root.is_empty() {
            "/"
        } else {
            remote_root
        };
        let observed_local = sync::three_way::capture_reviewed_file(
            &crate::remotefs::local::LocalFs,
            local_root,
            &path,
            None,
            *size,
        )
        .await
        .map_err(err)?;
        let remote_fs = fs_for_session(&session);
        let observed_remote = sync::three_way::capture_reviewed_file(
            remote_fs.as_ref(),
            remote_root,
            &path,
            Some(&session),
            *size,
        )
        .await
        .map_err(err)?;
        root.verify().map_err(err)?;
        let live = state
            .sessions
            .get(&session_id)
            .await
            .ok_or_else(|| "Connection is no longer active".to_string())?;
        if !Arc::ptr_eq(&session, &live)
            || std::fs::canonicalize(&local_path).map_err(err)? != canonical
        {
            return Err("Connection or local folder changed; compare again".into());
        }
        state
            .db
            .confirm_sync_download_file(&intent, &path, &id, &observed_local, &observed_remote)
            .map_err(err)?;
    }
    let (current_scope, observed_local, observed_remote) =
        three_way_capture(&session_id, &local_path, &remote_path, &state)
            .await
            .map_err(err)?;
    let live = state
        .sessions
        .get(&session_id)
        .await
        .ok_or_else(|| "Connection is no longer active".to_string())?;
    if current_scope != scope || !Arc::ptr_eq(&session, &live) {
        return Err("Connection or folder changed; compare again".into());
    }
    root.verify().map_err(err)?;
    sync::three_way::verify_download_result(&expected, &observed_local, &observed_remote)
        .map_err(err)?;
    let saved = state
        .db
        .commit_sync_download(&intent, observed_local, observed_remote)
        .map_err(err)?;
    Ok(saved.revision)
}

#[tauri::command]
pub async fn sync_execute(
    session_id: String,
    plan: SyncPlan,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let session = state
        .sessions
        .get(&session_id)
        .await
        .ok_or_else(|| format!("session {session_id} not found"))?;
    let local_fs = crate::remotefs::local::LocalFs;
    let remote_fs = fs_for_session(&session);
    let current = sync::validate_manual_preview(&local_fs, remote_fs.as_ref(), &session_id, &plan)
        .await
        .map_err(err)?;
    execute_sync_plan(session, current, &state.transfers, &app)
        .await
        .map_err(err)
}

/// A missing destination was never approved for replacement. Preserve a file
/// that appears after the preview instead of silently turning a create into
/// an overwrite. Existing one-way replacement semantics remain unchanged.
fn sync_copy_policy(reason: sync::SyncReason) -> crate::transfer::OverwritePolicy {
    match reason {
        sync::SyncReason::Missing => crate::transfer::OverwritePolicy::Skip,
        sync::SyncReason::Newer | sync::SyncReason::SizeChanged | sync::SyncReason::Edited => {
            crate::transfer::OverwritePolicy::Overwrite
        }
    }
}

/// Queue a sync plan's copies through the transfer engine. Mirror deletes
/// require every queued copy to finish successfully before any destructive
/// operation. The no-replacement policy preserves local destinations; remote
/// backends without atomic conditional promotion still have a race window.
/// Shared by the `sync_execute` Tauri command and the Agent Bridge's
/// `ghostftp_sync`, so both paths behave identically.
pub(crate) async fn execute_sync_plan(
    session: Arc<Session>,
    plan: SyncPlan,
    transfers: &Arc<crate::transfer::TransferManager>,
    app: &AppHandle,
) -> anyhow::Result<Vec<String>> {
    let mut ids = Vec::new();
    execute_sync_plan_tracked(session, plan, transfers, app, &mut ids, None).await?;
    Ok(ids)
}

/// Retain every admitted transfer even if a later admission or Mirror
/// operation fails. The continuous reconciler owns this list across polls.
pub(crate) async fn execute_sync_plan_tracked(
    session: Arc<Session>,
    plan: SyncPlan,
    transfers: &Arc<crate::transfer::TransferManager>,
    app: &AppHandle,
    ids: &mut Vec<String>,
    mut intent: Option<(&crate::db::Db, &mut crate::db::ContinuousSyncIntent)>,
) -> anyhow::Result<()> {
    let _maintenance = transfers.background_admission()?;
    anyhow::ensure!(ids.is_empty(), "Previous sync batch has not been verified");
    if let Some((db, intent)) = intent.as_ref() {
        intent.validate_plan(&session.profile().id, &plan)?;
        db.verify_continuous_sync_admission(intent)?;
    }
    anyhow::ensure!(
        plan.deletes.is_empty() || matches!(plan.strategy, SyncStrategy::Mirror),
        "Only a Mirror plan can delete destination files"
    );
    let local_fs: Box<dyn RemoteFs> = Box::new(crate::remotefs::local::LocalFs);
    let remote_fs = fs_for_session(&session);

    // Capture source content before admitting any worker. Manual/bridge
    // Mirror must also verify actual copied bytes before destructive work.
    let manual_mirror = intent.is_none() && !plan.deletes.is_empty();
    let mut source_hashes = Vec::new();
    if manual_mirror
        || intent
            .as_ref()
            .is_some_and(|(_, intent)| intent.requires_content_evidence())
    {
        let source = match plan.direction {
            SyncDirection::LocalToRemote => None,
            SyncDirection::RemoteToLocal => Some(session.as_ref()),
        };
        for copy in &plan.copies {
            let expected = crate::foldersync::sync_content_size(&session, copy, plan.direction);
            source_hashes.push(
                crate::diff::hash_path_independent(source, &copy.source_path, expected).await?,
            );
        }
    }

    for (index, copy) in plan.copies.iter().enumerate() {
        let policy = sync_copy_policy(copy.reason);
        let dest_parent = parent_of(&copy.destination_path);
        let id = match intent.as_ref() {
            Some((_, intent)) => intent.transfer_id(index)?,
            None => Uuid::new_v4().to_string(),
        };
        // Retain the identity before admission can publish or start a worker.
        // A missing row after an interrupted admission is not a successful copy.
        ids.push(id.clone());
        let admitted = match plan.direction {
            SyncDirection::LocalToRemote => {
                transfers
                    .start_sync_upload(
                        session.clone(),
                        copy.source_path.clone(),
                        dest_parent,
                        policy,
                        app.clone(),
                        id.clone(),
                    )
                    .await?
            }
            SyncDirection::RemoteToLocal => {
                transfers
                    .start_sync_download(
                        session.clone(),
                        copy.source_path.clone(),
                        dest_parent,
                        policy,
                        app.clone(),
                        id.clone(),
                    )
                    .await?
            }
        };
        anyhow::ensure!(
            admitted == id,
            "Sync transfer identity changed during admission"
        );
    }

    // Never delete destination files after a failed, canceled, skipped,
    // missing or still-running copy. The same completion predicate is used
    // by the background reconciler before advancing its source index.
    if let Some((db, intent)) = intent.as_mut() {
        crate::foldersync::wait_for_continuous_transfers(
            transfers,
            ids,
            db,
            intent,
            &session,
            &plan,
            &source_hashes,
        )
        .await?;
        db.acknowledge_continuous_sync_copies(intent, ids)?;
    } else if manual_mirror {
        crate::foldersync::wait_for_transfers(transfers, ids).await?;
        crate::foldersync::verify_manual_mirror_copies(
            transfers,
            ids,
            &session,
            &plan,
            &source_hashes,
        )
        .await?;
    }
    if !plan.deletes.is_empty() {
        sync::validate_pending_deletes(
            local_fs.as_ref(),
            remote_fs.as_ref(),
            &plan.local_root,
            &plan.remote_root,
            plan.direction,
            &plan.deletes,
        )
        .await?;
    }
    for (index, d) in plan.deletes.into_iter().enumerate() {
        let fs: &dyn RemoteFs = match plan.direction {
            SyncDirection::LocalToRemote => remote_fs.as_ref(),
            SyncDirection::RemoteToLocal => local_fs.as_ref(),
        };
        if let Some((db, intent)) = intent.as_ref() {
            db.verify_continuous_sync_delete(intent, index)?;
        }
        fs.delete(&d.path, false).await?;
        if let Some((db, intent)) = intent.as_mut() {
            db.acknowledge_continuous_sync_delete(intent, index)?;
        }
    }

    Ok(())
}

fn parent_of(p: &str) -> String {
    let last_slash = p.rfind(['/', '\\']);
    match last_slash {
        Some(0) => "/".to_string(),
        Some(i) => p[..i].to_string(),
        None => ".".to_string(),
    }
}

// ---------- Edit-in-place ----------

#[tauri::command]
pub async fn start_edit(
    session_id: String,
    remote_path: String,
    editor: Option<String>,
    builtin: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<crate::editor::EditStartedEvent, String> {
    let session = state
        .sessions
        .get(&session_id)
        .await
        .ok_or_else(|| format!("session {session_id} not found"))?;
    state
        .editors
        .start(
            session,
            session_id,
            remote_path,
            editor,
            builtin.unwrap_or(false),
            app,
        )
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn editor_open_recovery_folder(app: AppHandle) -> Result<(), String> {
    crate::editor::open_recovery_folder(app).await.map_err(err)
}

#[tauri::command]
pub async fn editor_read_text(
    edit_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    state.editors.read_text(&edit_id).await.map_err(err)
}

#[tauri::command]
pub async fn editor_write_draft(
    edit_id: String,
    generation: u64,
    content: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .editors
        .write_draft(&edit_id, generation, content)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn editor_write_text(
    edit_id: String,
    content: String,
    state: State<'_, AppState>,
) -> Result<crate::editor::EditorSaveReceipt, String> {
    state
        .editors
        .write_text(&edit_id, content)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn stop_edit(edit_id: String, state: State<'_, AppState>) -> Result<(), String> {
    state.editors.stop(&edit_id).await.map_err(err)
}

// ---------- Agent Bridge ----------

use crate::bridge::{
    ActivityEntry, ApprovalDecision, ApprovalPolicy, BridgeStatus, SavedCommand, Skill,
};

#[tauri::command]
pub async fn bridge_start(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<BridgeStatus, String> {
    state.bridge.start(app).await.map_err(err)
}

#[tauri::command]
pub async fn bridge_stop(state: State<'_, AppState>) -> Result<BridgeStatus, String> {
    state.bridge.stop().await;
    Ok(state.bridge.status().await)
}

/// The master on/off switch (persisted, default off). On => start + publish the
/// discovery file + auto-start next launch; off => stop + remove the token/file.
#[tauri::command]
pub async fn bridge_set_enabled(
    enabled: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<BridgeStatus, String> {
    state.bridge.set_enabled(app, enabled).await.map_err(err)
}

#[tauri::command]
pub async fn bridge_status(state: State<'_, AppState>) -> Result<BridgeStatus, String> {
    Ok(state.bridge.status().await)
}

#[tauri::command]
pub async fn bridge_set_session_access(
    session_id: String,
    enabled: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<BridgeStatus, String> {
    state.bridge.set_access(&app, &session_id, enabled).await;
    Ok(state.bridge.status().await)
}

/// Stop the bridge and revoke every persisted and live agent grant.
#[tauri::command]
pub async fn bridge_revoke_all_access(state: State<'_, AppState>) -> Result<BridgeStatus, String> {
    state.bridge.revoke_all_access().await.map_err(err)
}

#[tauri::command]
pub async fn bridge_set_policy(
    policy: ApprovalPolicy,
    state: State<'_, AppState>,
) -> Result<BridgeStatus, String> {
    state.bridge.set_policy(policy).await;
    Ok(state.bridge.status().await)
}

#[tauri::command]
pub async fn respond_to_bridge_approval(
    request_id: String,
    decision: ApprovalDecision,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .bridge
        .resolve_approval(&request_id, decision)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn bridge_activity(state: State<'_, AppState>) -> Result<Vec<ActivityEntry>, String> {
    Ok(state.bridge.recent_activity().await)
}

#[tauri::command]
pub async fn bridge_clear_activity(state: State<'_, AppState>) -> Result<(), String> {
    state.bridge.clear_activity().await;
    Ok(())
}

// ---------- Saved commands (pre-approved; local-UI managed only) ----------

#[tauri::command]
pub async fn bridge_list_commands(state: State<'_, AppState>) -> Result<Vec<SavedCommand>, String> {
    Ok(state.bridge.list_commands().await)
}

#[tauri::command]
pub async fn bridge_save_command(
    command: SavedCommand,
    state: State<'_, AppState>,
) -> Result<Vec<SavedCommand>, String> {
    Ok(state.bridge.upsert_command(command).await)
}

#[tauri::command]
pub async fn bridge_delete_command(
    id: String,
    state: State<'_, AppState>,
) -> Result<Vec<SavedCommand>, String> {
    Ok(state.bridge.delete_command(&id).await)
}

// ---------- Skills (Plan 8; local-UI authoring + fleet runner) ----------

#[tauri::command]
pub async fn bridge_list_skills(state: State<'_, AppState>) -> Result<Vec<Skill>, String> {
    Ok(state.bridge.list_skills().await)
}

/// Create/update a hand-authored Skill (born approved). Keyed by id; a blank id
/// mints a new one. Local-UI only — the agent's write path is `ghostftp_save_skill`,
/// which forces a proposal.
#[tauri::command]
pub async fn bridge_save_skill(
    skill: Skill,
    state: State<'_, AppState>,
) -> Result<Vec<Skill>, String> {
    Ok(state.bridge.upsert_skill(skill).await)
}

#[tauri::command]
pub async fn bridge_delete_skill(
    id: String,
    state: State<'_, AppState>,
) -> Result<Vec<Skill>, String> {
    Ok(state.bridge.delete_skill(&id).await)
}

/// Approve a proposed (AI-authored) Skill so it becomes runnable — the one human
/// gate on the agent's authoring path.
#[tauri::command]
pub async fn bridge_approve_skill(
    id: String,
    state: State<'_, AppState>,
) -> Result<Vec<Skill>, String> {
    Ok(state.bridge.approve_skill(&id).await)
}

/// Run a Skill across its targets from the GUI. Returns the aggregated per-target
/// result on success; a hard failure (proposal not approved, no targets, unknown
/// skill) surfaces as an error.
#[tauri::command]
pub async fn bridge_run_skill(
    name: String,
    params: std::collections::HashMap<String, String>,
    targets: Option<Vec<String>>,
    dry_run: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let (status, body) =
        crate::bridge::op_run_skill(&app, &state.bridge, &name, params, targets, dry_run).await;
    if status == 200 {
        Ok(body)
    } else {
        Err(body
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("skill run failed")
            .to_string())
    }
}

// ---------- Agent console export ----------

/// Write the Agent console's text to the user's Downloads folder (falling back
/// to the app data dir) and return the saved path. Kept plugin-free to match the
/// rest of the app — a direct write, not the dialog/fs plugins. `name` is the
/// caller-suggested filename; path separators are stripped and a name collision
/// gets a " (n)" suffix so an export never clobbers an existing file.
#[tauri::command]
pub async fn export_agent_log(
    content: String,
    name: String,
    app: AppHandle,
) -> Result<String, String> {
    let dir = app
        .path()
        .download_dir()
        .or_else(|_| app.path().app_data_dir())
        .map_err(err)?;
    std::fs::create_dir_all(&dir).map_err(err)?;

    let safe: String = name.chars().filter(|c| !matches!(c, '/' | '\\')).collect();
    let safe = if safe.trim().is_empty() {
        "ghostftp-agent-console.txt".to_string()
    } else {
        safe
    };
    let (stem, ext) = match safe.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), format!(".{e}")),
        None => (safe.clone(), String::new()),
    };
    let mut path = dir.join(&safe);
    let mut n = 1;
    while path.exists() {
        path = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    std::fs::write(&path, content).map_err(err)?;
    Ok(path.to_string_lossy().into_owned())
}

// ---------- Agent Bridge ----------

/// Notify the bridge which session is currently focused in the UI. The bridge
/// exposes this in `ghostftp_context` so agents know what the user is looking at.
#[tauri::command]
pub async fn bridge_set_active_session(
    session_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.bridge.set_active_session(session_id).await;
    Ok(())
}

// ---------- Service credentials (Plan 12 Phase 1) ----------

/// Store (or clear, if `value` is empty) a service credential in the OS
/// keychain, keyed by `purpose`. **One-way** — there is deliberately no command
/// that reads the value back; Rust fetches it at the point of use. Also updates
/// the `ghostftp.db` keychain manifest so the encrypted backup can enumerate it.
#[tauri::command]
pub async fn set_api_key(
    purpose: String,
    value: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let value = WipeOnDrop::new(value);
    if value.as_str().is_empty() {
        crate::credentials::delete_secret_recorded(&purpose, &state.db)
            .map_err(|_| "API-key cleanup failed; check the OS vault and manifest".to_string())?;
    } else {
        // Manifest first: a database write failure must not create an
        // untracked OS secret, which an encrypted backup could silently miss.
        state
            .db
            .record_keychain(crate::credentials::SERVICE, &purpose)
            .map_err(err)?;
        crate::credentials::set_secret(&purpose, value.as_str())
            .map_err(|_| "OS credential store refused the API-key write".to_string())?;
    }
    Ok(())
}

/// Whether a credential exists for `purpose`. The only credential state the
/// frontend gets — enough to render a Set/••••/Clear affordance.
#[tauri::command]
pub async fn api_key_status(purpose: String) -> Result<bool, String> {
    crate::credentials::secret_exists_checked(&purpose).map_err(|_| {
        "OS credential store is unavailable; cannot determine API-key status".to_string()
    })
}

/// Repairs definitively absent vault-manifest rows only after every
/// registered entry was successfully read. Real orphan secrets are preserved
/// for explicit recovery rather than silently destroyed.
#[tauri::command]
pub async fn repair_keychain_manifest(
    state: State<'_, AppState>,
) -> Result<crate::credentials::ManifestRepairSummary, String> {
    let saved: std::collections::HashSet<String> = state
        .profiles
        .list()
        .await
        .map_err(err)?
        .into_iter()
        .map(|profile| profile.id)
        .collect();
    crate::credentials::repair_manifest_with(&state.db, &saved, crate::credentials::vault_get)
        .map_err(|_| {
            "Could not repair credential inventory: OS vault locked or database unavailable"
                .to_string()
        })
}

// ---------- Settings (Plan 12 Phase 2) ----------

/// Every persisted setting as `key -> raw JSON value`. The frontend store seeds
/// itself from the pre-paint injection when it can; this is the async fallback
/// (popout windows, or reconciling after a background write).
#[tauri::command]
pub async fn settings_get_all(
    state: State<'_, AppState>,
) -> Result<std::collections::HashMap<String, String>, String> {
    let mut settings = state.db.settings_get_all().map_err(err)?;
    settings.retain(|key, _| crate::manual_update::ensure_public_setting(key).is_ok());
    Ok(settings)
}

/// Upsert one setting. `value` is a raw JSON string (the frontend stringifies).
#[tauri::command]
pub async fn settings_set(
    key: String,
    value: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    crate::manual_update::ensure_public_setting(&key)?;
    state.db.settings_set(&key, &value).map_err(err)
}

/// Delete one setting row (reset-to-default for shortcut overrides & friends).
#[tauri::command]
pub async fn settings_delete(key: String, state: State<'_, AppState>) -> Result<(), String> {
    crate::manual_update::ensure_public_setting(&key)?;
    state.db.settings_delete(&key).map_err(err)
}

/// Bulk-upsert settings in one transaction — the one-time localStorage import.
#[tauri::command]
pub async fn settings_set_all(
    values: std::collections::HashMap<String, String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    for key in values.keys() {
        crate::manual_update::ensure_public_setting(key)?;
    }
    let entries: Vec<(String, String)> = values.into_iter().collect();
    state.db.settings_set_many(&entries).map_err(err)
}

// ---------- Encrypted backup / restore (Plan 12 Phase 4) ----------

struct WipeOnDrop(String);

impl WipeOnDrop {
    fn new(value: String) -> Self {
        Self(value)
    }

    fn as_str(&self) -> &str {
        &self.0
    }
}

impl Drop for WipeOnDrop {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        bytes.fill(0);
    }
}

fn app_data_dir(app: &AppHandle) -> Result<std::path::PathBuf, GhostFTPError> {
    app.path()
        .app_data_dir()
        .map_err(|e| GhostFTPError::other(format!("resolving app data dir: {e}")))
}

/// Export an encrypted backup (profiles + ghostftp.db + configs + all keychain
/// credentials) to `path`, protected by `password`.
#[tauri::command]
pub async fn backup_export(
    path: String,
    password: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<crate::backup::BackupSummary, GhostFTPError> {
    let password = WipeOnDrop::new(password);
    let _maintenance = state
        .transfers
        .background_admission()
        .map_err(GhostFTPError::from)?;
    let dir = app_data_dir(&app)?;
    crate::backup::export(&dir, &state.db, password.as_str(), Path::new(&path))
        .map_err(GhostFTPError::from)
}

/// Decrypt a backup and report what's inside — without applying it (the UI's
/// "what's inside" confirmation before restoring).
#[tauri::command]
pub async fn backup_inspect(
    path: String,
    password: String,
) -> Result<crate::backup::BackupSummary, GhostFTPError> {
    let password = WipeOnDrop::new(password);
    crate::backup::inspect(password.as_str(), Path::new(&path)).map_err(GhostFTPError::from)
}

/// Restore a backup: stage its files (applied on next launch) and inject its
/// keychain credentials now. The frontend prompts the user to restart.
#[tauri::command]
pub async fn backup_import(
    path: String,
    password: String,
    app: AppHandle,
) -> Result<crate::backup::BackupSummary, GhostFTPError> {
    let password = WipeOnDrop::new(password);
    let _maintenance = app
        .state::<AppState>()
        .transfers
        .background_admission()
        .map_err(GhostFTPError::from)?;
    let dir = app_data_dir(&app)?;
    // defer = true: the GUI has files open, so stage + swap on next startup.
    crate::backup::import(&dir, password.as_str(), Path::new(&path), true)
        .map_err(GhostFTPError::from)
}

/// Register Ghost FTP's MCP server with Claude Code so the user doesn't have to
/// copy/paste the `claude mcp add` command. Best-effort: reports success or
/// the error text so the UI can guide the user.
#[tauri::command]
pub async fn bridge_register_mcp(url: String, token: String) -> Result<String, String> {
    let token = WipeOnDrop::new(token);
    let auth_header = WipeOnDrop::new(format!("Authorization: Bearer {}", token.as_str()));

    // Try the most likely binary names across platforms.
    let candidates: Vec<&str> = if cfg!(windows) {
        vec!["claude.exe", "claude"]
    } else {
        vec!["claude"]
    };

    let args = [
        "mcp",
        "add",
        "--transport",
        "http",
        "ghostftp",
        &url,
        "--header",
        auth_header.as_str(),
    ];

    let mut last_err = String::new();
    for bin in candidates {
        let mut command = std::process::Command::new(bin);
        crate::windows_process::hide_console(&mut command);
        let output = command
            .args(args)
            .output()
            .map_err(|e| format!("couldn't run {bin}: {e}"))?;
        if output.status.success() {
            return Ok(
                "Ghost FTP MCP server registered as 'ghostftp'. Claude Code can now use it."
                    .to_string(),
            );
        }
        // This child process receives a Bearer token in argv. Never propagate
        // its raw stderr because a third-party CLI may echo its arguments and
        // accidentally reflect the credential back into Ghost FTP diagnostics.
        last_err = format!("{} exited with {}", bin, output.status);
    }
    Err(format!(
        "Couldn't register the MCP server automatically. Make sure Claude Code is installed and on your PATH. {last_err}"
    ))
}

#[cfg(test)]
mod sync_copy_policy_tests {
    use super::sync_copy_policy;
    use crate::{sync::SyncReason, transfer::OverwritePolicy};

    #[test]
    fn missing_destination_never_authorizes_replacement() {
        assert_eq!(sync_copy_policy(SyncReason::Missing), OverwritePolicy::Skip);
    }

    #[test]
    fn reviewed_existing_one_way_copies_keep_their_legacy_policy() {
        for reason in [
            SyncReason::Newer,
            SyncReason::SizeChanged,
            SyncReason::Edited,
        ] {
            assert_eq!(sync_copy_policy(reason), OverwritePolicy::Overwrite);
        }
    }
}

#[cfg(test)]
mod transfer_history_export_tests {
    use super::transfer_history_csv_cell;

    #[test]
    fn csv_cell_escapes_delimiters_quotes_and_newlines() {
        assert_eq!(
            transfer_history_csv_cell("folder/a,\"b\"\n.txt"),
            "\"folder/a,\"\"b\"\"\n.txt\""
        );
    }

    #[test]
    fn csv_cell_neutralizes_spreadsheet_formulas() {
        assert_eq!(transfer_history_csv_cell("=SUM(A1:A2)"), "'=SUM(A1:A2)");
        assert_eq!(transfer_history_csv_cell("@cmd"), "'@cmd");
        assert_eq!(transfer_history_csv_cell("/safe/path"), "/safe/path");
    }
}

#[cfg(test)]
mod private_profile_export_tests {
    use super::write_private_profile_export;
    use std::path::PathBuf;

    fn sandbox() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ghostftp-export-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn profile_export_creates_private_complete_file() {
        let dir = sandbox();
        let target = dir.join("profiles.json");
        write_private_profile_export(&target, b"[]").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"[]");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn profile_export_replaces_regular_file_without_residual_staging() {
        let dir = sandbox();
        let target = dir.join("profiles.json");
        std::fs::write(&target, b"old").unwrap();
        write_private_profile_export(&target, b"new-complete-content").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new-complete-content");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn profile_export_rejects_symlink_without_modifying_target() {
        use std::os::unix::fs::symlink;
        let dir = sandbox();
        let protected = dir.join("protected.txt");
        let link = dir.join("profiles.json");
        std::fs::write(&protected, b"do-not-touch").unwrap();
        symlink(&protected, &link).unwrap();
        assert!(write_private_profile_export(&link, b"new-content").is_err());
        assert_eq!(std::fs::read(&protected).unwrap(), b"do-not-touch");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
