//! Edit-in-place: download a remote file to a temp dir, open it in the
//! user's default editor, watch for saves, and upload back. Modelled on the
//! FileZilla "View/Edit" flow.
//!
//! Lifecycle:
//!   1. Frontend calls `start_edit(session_id, remote_path)`.
//!   2. Backend downloads into a persistent app-data recovery workspace.
//!   3. Backend opens the tempfile with the OS default editor.
//!   4. The watcher conditionally saves only supported remote revisions.
//!      Other connections keep local copies; ambiguous saves stop the watcher.
//!   5. Closing stops watching but deliberately retains the recovery workspace.

use crate::session::Session;
use anyhow::{Context, Result};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Mutex;
use uuid::Uuid;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditSavedEvent {
    pub edit_id: String,
    pub remote_path: String,
    pub bytes: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditStartedEvent {
    pub edit_id: String,
    pub session_id: String,
    pub remote_path: String,
    pub local_temp_path: String,
    pub conditional_remote_save: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditErrorEvent {
    pub edit_id: String,
    pub remote_path: String,
    pub message: String,
}

const MAX_BUILTIN_EDITOR_BYTES: usize = 2 * 1024 * 1024;
const MAX_EDITOR_FINGERPRINT_BYTES: u64 = 8 * 1024 * 1024;

/// Bounded content fingerprints detect rapid edits even on filesystems whose
/// modification timestamps do not advance for same-size writes. Files larger
/// than the limit retain the existing size+mtime fallback.
#[derive(Clone, Debug, PartialEq, Eq)]
struct EditorFingerprint {
    modified: SystemTime,
    size: u64,
    digest: Option<[u8; 32]>,
}

fn editor_fingerprint(path: &std::path::Path) -> Result<EditorFingerprint> {
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("lstat editor copy {}", path.display()))?;
    anyhow::ensure!(
        meta.file_type().is_file(),
        "editor refuses symbolic links and special files"
    );
    let digest = if meta.len() <= MAX_EDITOR_FINGERPRINT_BYTES {
        let mut file = std::fs::File::open(path).context("read editor copy fingerprint")?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let count = file.read(&mut buf).context("hash editor copy")?;
            if count == 0 {
                break;
            }
            hasher.update(&buf[..count]);
        }
        Some(hasher.finalize().into())
    } else {
        None
    };
    Ok(EditorFingerprint {
        modified: meta.modified().context("stat editor modification time")?,
        size: meta.len(),
        digest,
    })
}

/// A failed local write must never truncate the only editable copy.
/// Create a unique sibling, sync its bytes, then atomically replace the real
/// file; a failed rename retains staging as possible recovery evidence.
fn write_editor_copy_atomically(path: &std::path::Path, content: &[u8]) -> Result<()> {
    let meta = std::fs::symlink_metadata(path).context("lstat local edit target")?;
    anyhow::ensure!(
        meta.file_type().is_file(),
        "editor target is not a regular file"
    );
    let parent = path.parent().context("editor target has no directory")?;
    let staged = parent.join(format!(".ghostftp-edit-{}.tmp", Uuid::new_v4()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    // Never delete a pathname after failed exclusive creation or promotion:
    // ownership could be ambiguous, and staging may contain unsaved text.
    let mut temp = options
        .open(&staged)
        .context("create editor staging copy")?;
    #[cfg(unix)]
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o600))
        .context("secure editor staging copy")?;
    temp.write_all(content)
        .context("write editor staging copy")?;
    temp.sync_all().context("flush edited data to disk")?;
    // Windows may forbid a rename while the staging handle is open.
    // Close the handle before attempting the atomic promotion.
    drop(temp);
    // Fail closed if the original became a symlink while staging.
    let current = std::fs::symlink_metadata(path).context("recheck edited target")?;
    anyhow::ensure!(
        current.file_type().is_file(),
        "editor target changed file type"
    );
    std::fs::rename(&staged, path).context("commit edited copy")?;
    #[cfg(unix)]
    std::fs::File::open(parent)?.sync_all()?;
    Ok(())
}

/// Keep the owned gate in the blocking worker: cancellation of the IPC
/// future must not admit another write while the first write is still running.
async fn run_serialized_editor_write(
    gate: Arc<Mutex<()>>,
    write: impl FnOnce() -> Result<()> + Send + 'static,
) -> Result<()> {
    let guard = gate.lock_owned().await;
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        write()
    })
    .await
    .context("join atomic editor write")?
}

struct EditorDraft {
    path: PathBuf,
    // This state is live-session-only; disk contents are recovery data,
    // never an authorization to replay a write after restart.
    generation: Arc<std::sync::Mutex<u64>>,
}

impl EditorDraft {
    async fn persist(
        &self,
        generation: u64,
        content: String,
        hold: impl Send + 'static,
    ) -> Result<()> {
        anyhow::ensure!(
            generation > 0 && content.len() <= MAX_BUILTIN_EDITOR_BYTES,
            "Invalid editor recovery draft"
        );
        let path = self.path.clone();
        let state = Arc::clone(&self.generation);
        // Keep the ordering lock inside the blocking operation. Dropping
        // the IPC future must not unlock an unfinished filesystem write.
        tokio::task::spawn_blocking(move || {
            let _hold = hold;
            let mut current = state
                .lock()
                .map_err(|_| anyhow::anyhow!("Editor draft ordering lock unavailable"))?;
            if generation <= *current {
                return Ok(());
            }
            write_editor_copy_atomically(&path, content.as_bytes())?;
            *current = generation;
            Ok(())
        })
        .await
        .context("join editor draft write")?
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorSaveReceipt {
    remote_confirmed: bool,
    remote_error: Option<String>,
}

struct BuiltinSaveRequest {
    content: String,
    reply: tokio::sync::oneshot::Sender<Result<EditorSaveReceipt>>,
}

/// Execute admitted Save requests in order. The worker, not the caller,
/// owns the local copy and remote mutation until a final outcome is known.
async fn run_builtin_save_worker(
    mut requests: tokio::sync::mpsc::Receiver<BuiltinSaveRequest>,
    store: Option<&dyn object_store::ObjectStore>,
    remote_path: &str,
    local_path: PathBuf,
    gate: Arc<Mutex<()>>,
    closing: Arc<AtomicBool>,
    mut revision: Option<object_store::UpdateVersion>,
) {
    let mut remote_error = None;
    while let Some(request) = requests.recv().await {
        if closing.load(Ordering::Acquire) {
            let _ = request
                .reply
                .send(Err(anyhow::anyhow!("editing session is closing")));
            continue;
        }
        let payload = request.content.into_bytes();
        let local = local_path.clone();
        let local_bytes = payload.clone();
        let write_closing = Arc::clone(&closing);
        let local_result = run_serialized_editor_write(Arc::clone(&gate), move || {
            anyhow::ensure!(
                !write_closing.load(Ordering::Acquire),
                "editing session is closing"
            );
            write_editor_copy_atomically(&local, &local_bytes)
        })
        .await;
        if let Err(error) = local_result {
            let _ = request.reply.send(Err(error));
            continue;
        }
        let receipt = confirm_builtin_remote_save(
            store,
            remote_path,
            payload,
            &mut revision,
            &mut remote_error,
        )
        .await;
        let _ = request.reply.send(Ok(receipt));
    }
}

type EditorWorker = Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>;

// Await by reference, not by taking ownership out of the slot. A canceled
// stop request leaves the original worker available for a later stop call.
async fn join_editor_worker(worker: &EditorWorker) -> Result<()> {
    let mut slot = worker.lock().await;
    if let Some(task) = slot.as_mut() {
        let result = task.await;
        *slot = None;
        result.context("join editor upload worker")?;
    }
    Ok(())
}

struct EditState {
    // Shared with the upload task and atomic writes until their actual completion.
    _maintenance: Arc<tokio::sync::OwnedRwLockReadGuard<()>>,
    watcher: Option<RecommendedWatcher>,
    builtin_saves: Option<tokio::sync::mpsc::Sender<BuiltinSaveRequest>>,
    closing: Arc<AtomicBool>,
    worker: EditorWorker,
    local_path: PathBuf,
    draft: Option<Arc<EditorDraft>>,
    write_gate: Arc<Mutex<()>>,
}

pub struct EditManager {
    sessions: Mutex<HashMap<String, EditState>>,
}

impl EditManager {
    pub fn new() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
        }
    }

    pub async fn start(
        &self,
        session: Arc<Session>,
        session_id: String,
        remote_path: String,
        editor: Option<String>,
        builtin: bool,
        app: AppHandle,
    ) -> Result<EditStartedEvent> {
        let maintenance = Arc::new(
            app.state::<crate::AppState>()
                .transfers
                .background_admission()?,
        );
        let name = editor_local_leaf(&remote_path)?;
        let edit_id = Uuid::new_v4().to_string();
        let parent = editor_recovery_dir(&app.path().app_data_dir()?)?;
        let base = parent.join(&edit_id);
        std::fs::create_dir(&base).context("create unique editor workspace")?;
        #[cfg(unix)]
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700))
            .context("secure editor workspace")?;

        // Separate metadata from the arbitrary server-controlled filename.
        let content_dir = base.join("content");
        std::fs::create_dir(&content_dir)?;
        let local_path = content_dir.join(name);
        let conditional_remote_save = matches!(
            &*session,
            Session::Object(obj) if obj.profile.protocol == "azure"
                && !obj.profile.endpoint.as_ref().is_some_and(|value| !value.is_empty())
        );
        let revision = if conditional_remote_save {
            let Session::Object(obj) = &*session else {
                anyhow::bail!("Editor connection changed");
            };
            let (bytes, revision) =
                read_object_editor_revision(obj.store.as_ref(), &remote_path).await?;
            let mut file = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&local_path)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            Some(revision)
        } else {
            download_to(&session, &remote_path, &local_path)
                .await
                .with_context(|| format!("downloading {remote_path}"))?;
            std::fs::OpenOptions::new()
                .write(true)
                .open(&local_path)?
                .sync_all()?;
            None
        };
        // A built-in draft is outside the watched content directory. Typing
        // recovery must not trigger a network save before the user chooses Save.
        let draft = if builtin
            && std::fs::metadata(&local_path)?.len() <= MAX_BUILTIN_EDITOR_BYTES as u64
        {
            let path = base.join("draft.txt");
            let mut initial = std::fs::File::open(&local_path)?;
            let mut file = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)?;
            #[cfg(unix)]
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            std::io::copy(
                &mut (&mut initial).take(MAX_BUILTIN_EDITOR_BYTES as u64 + 1),
                &mut file,
            )?;
            anyhow::ensure!(
                file.metadata()?.len() <= MAX_BUILTIN_EDITOR_BYTES as u64,
                "Editor recovery draft exceeds size limit"
            );
            file.sync_all()?;
            Some(Arc::new(EditorDraft {
                path,
                generation: Arc::new(std::sync::Mutex::new(0)),
            }))
        } else {
            None
        };
        // Recovery metadata is descriptive only, never a remote-write grant.
        let mut manifest = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(base.join("recovery.json"))?;
        serde_json::to_writer(
            &mut manifest,
            &serde_json::json!({
                "version": 1,
                "editId": edit_id,
                "profileId": session.profile().id,
                "remotePath": remote_path,
                "fileName": name,
                "draftFile": draft.as_ref().map(|_| "draft.txt"),
                "remoteSaveRequiresFreshReview": true
            }),
        )?;
        manifest.sync_all()?;
        #[cfg(unix)]
        {
            std::fs::File::open(&content_dir)?.sync_all()?;
            std::fs::File::open(&base)?.sync_all()?;
            std::fs::File::open(&parent)?.sync_all()?;
        }

        // A content-aware baseline prevents our initial download from being
        // uploaded again, and catches equal-mtime edits from native editors.
        let initial_fingerprint =
            editor_fingerprint(&local_path).context("fingerprint remote editor copy")?;

        // A bounded wake-up slot prevents file editors with very noisy
        // filesystem events from allocating unbounded notification memory.
        // Filter sibling .swp/lock files on the notify thread and coalesce
        // writes. A lost watcher event gets a periodic 10s reconciliation.
        let (tx, mut rx) = tokio::sync::mpsc::channel::<()>(1);
        let target_file = local_path
            .file_name()
            .map(|s| s.to_owned())
            .unwrap_or_default();
        let watched_name = target_file.clone();
        let watcher = if builtin {
            None
        } else {
            let mut watcher: RecommendedWatcher = RecommendedWatcher::new(
                move |res: notify::Result<Event>| match res {
                    Ok(event)
                        if is_write_event(&event)
                            && event
                                .paths
                                .iter()
                                .any(|p| p.file_name() == Some(&watched_name)) =>
                    {
                        let _ = tx.try_send(());
                    }
                    Err(error) => {
                        tracing::warn!("remote edit watcher error, scheduling rescan: {error}");
                        let _ = tx.try_send(());
                    }
                    _ => {}
                },
                notify::Config::default(),
            )
            .context("creating notify watcher")?;
            // Watch the parent dir so atomic-rename saves (write to .swp, rename
            // over) still trigger us.
            watcher
                .watch(&content_dir, RecursiveMode::NonRecursive)
                .context("watching tempdir")?;
            Some(watcher)
        };

        // Spawn the debounce + upload task. Lives as long as the watcher
        // sends events; exits cleanly when the watcher is dropped.
        let upload_session = session.clone();
        let upload_remote = remote_path.clone();
        let upload_local = local_path.clone();
        let edit_id_for_task = edit_id.clone();
        let app_for_task = app.clone();
        let task_maintenance = Arc::clone(&maintenance);
        let closing = Arc::new(AtomicBool::new(false));
        let worker_closing = Arc::clone(&closing);
        let write_gate = Arc::new(Mutex::new(()));
        let worker_gate = Arc::clone(&write_gate);
        let (save_tx, save_rx) = tokio::sync::mpsc::channel::<BuiltinSaveRequest>(1);
        let worker = tokio::spawn(async move {
            let _maintenance = task_maintenance;
            let mut last_uploaded = initial_fingerprint;
            let mut revision = revision;
            if builtin {
                let store: Option<&dyn object_store::ObjectStore> = match &*upload_session {
                    Session::Object(obj) => Some(obj.store.as_ref()),
                    _ => None,
                };
                run_builtin_save_worker(
                    save_rx,
                    store,
                    &upload_remote,
                    upload_local,
                    worker_gate,
                    worker_closing,
                    revision,
                )
                .await;
                return;
            }
            let debounce = Duration::from_millis(500);

            loop {
                // Periodic catch-up also retries an upload after a transient
                // server failure with no further editor save event.
                match tokio::time::timeout(Duration::from_secs(10), rx.recv()).await {
                    Ok(Some(())) => {
                        let started = tokio::time::Instant::now();
                        loop {
                            if started.elapsed() >= Duration::from_secs(5) {
                                break;
                            }
                            match tokio::time::timeout(debounce, rx.recv()).await {
                                Ok(Some(())) => continue,
                                Ok(None) => return,
                                Err(_) => break,
                            }
                        }
                    }
                    Ok(None) => return,
                    Err(_) => {} // idle retry/reconciliation
                }

                if worker_closing.load(Ordering::Acquire) {
                    return;
                }
                // Never auto-upload symbolic links, special nodes or missing
                // targets. A digest catches a same-size edit with unchanged
                // timestamp; a failed remote upload retains the old baseline.
                let fingerprint = match editor_fingerprint(&upload_local) {
                    Ok(value) => value,
                    Err(error) => {
                        tracing::warn!("editor fingerprint unavailable: {error:#}");
                        continue;
                    }
                };
                if fingerprint == last_uploaded {
                    continue;
                }

                // A close request may arrive during fingerprinting. Do not
                // admit a fresh remote save after observing that request.
                if worker_closing.load(Ordering::Acquire) {
                    return;
                }
                let result = match (&*upload_session, revision.as_ref()) {
                    (Session::Object(obj), Some(expected)) => {
                        save_object_editor_revision(
                            obj.store.as_ref(),
                            &upload_remote,
                            &upload_local,
                            &fingerprint,
                            expected,
                        )
                        .await
                    }
                    _ => Err(anyhow::anyhow!(
                        "Local recovery copy retained; this connection has no verified conditional remote save"
                    )),
                };
                match result {
                    Ok((bytes, next_revision)) => {
                        revision = Some(next_revision);
                        // Only successful uploads acknowledge a local version.
                        // A failed remote write must stay dirty for the next
                        // periodic retry; never claim the save is complete.
                        last_uploaded = fingerprint;
                        let _ = app_for_task.emit(
                            "editor://saved",
                            EditSavedEvent {
                                edit_id: edit_id_for_task.clone(),
                                remote_path: upload_remote.clone(),
                                bytes,
                            },
                        );
                    }
                    Err(e) => {
                        let _ = app_for_task.emit(
                            "editor://error",
                            EditErrorEvent {
                                edit_id: edit_id_for_task.clone(),
                                remote_path: upload_remote.clone(),
                                message: e.to_string(),
                            },
                        );
                        // A conflict or ambiguous acknowledgement is never
                        // automatically retried against a newer revision.
                        return;
                    }
                }
            }
        });

        // A failed external editor launch still leaves a recoverable copy.
        // Never remove data merely because a process launch failed.
        if !builtin {
            if let Err(error) = spawn_editor(&local_path, editor.as_deref()) {
                closing.store(true, Ordering::Release);
                drop(watcher);
                // The workspace remains on disk; wait for any admitted
                // operation rather than canceling a potentially committed PUT.
                if let Err(join_error) = worker.await {
                    tracing::warn!("editor worker shutdown failed: {join_error}");
                }
                return Err(error.context(format!(
                    "Recovery copy retained at {}",
                    local_path.display()
                )));
            }
        }

        let started = EditStartedEvent {
            edit_id: edit_id.clone(),
            session_id,
            remote_path,
            local_temp_path: local_path.to_string_lossy().into_owned(),
            conditional_remote_save,
        };

        self.sessions.lock().await.insert(
            edit_id,
            EditState {
                _maintenance: maintenance,
                watcher,
                builtin_saves: builtin.then_some(save_tx),
                closing,
                worker: Arc::new(Mutex::new(Some(worker))),
                local_path,
                draft,
                write_gate,
            },
        );
        Ok(started)
    }

    /// Only the current edit session's local temp copy may be read through IPC.
    pub async fn read_text(&self, edit_id: &str) -> Result<String> {
        let path = self
            .sessions
            .lock()
            .await
            .get(edit_id)
            .context("editing session is no longer active")?
            .local_path
            .clone();
        let meta = tokio::fs::symlink_metadata(&path)
            .await
            .context("stat edit copy")?;
        anyhow::ensure!(
            meta.file_type().is_file(),
            "edit copy is not a regular file"
        );
        anyhow::ensure!(
            meta.len() <= MAX_BUILTIN_EDITOR_BYTES as u64,
            "file is too large for the built-in editor"
        );
        let bytes = tokio::fs::read(&path).await.context("read edit copy")?;
        anyhow::ensure!(
            bytes.len() <= MAX_BUILTIN_EDITOR_BYTES,
            "file is too large for the built-in editor"
        );
        String::from_utf8(bytes).context("file is not UTF-8 text; use an external editor")
    }

    /// One request, one native receipt. The worker owns an admitted save
    /// even if the caller drops the IPC future before receiving its result.
    pub async fn write_text(&self, edit_id: &str, content: String) -> Result<EditorSaveReceipt> {
        anyhow::ensure!(
            content.len() <= MAX_BUILTIN_EDITOR_BYTES,
            "edited content exceeds the 2 MiB built-in editor limit"
        );
        let sender = {
            let sessions = self.sessions.lock().await;
            let session = sessions
                .get(edit_id)
                .context("editing session is no longer active")?;
            anyhow::ensure!(
                !session.closing.load(Ordering::Acquire),
                "editing session is closing"
            );
            session
                .builtin_saves
                .clone()
                .context("Not a built-in editor session")?
        };
        let (reply, result) = tokio::sync::oneshot::channel();
        // Never allow an unbounded number of waiting IPC payloads to
        // accumulate behind the single active and single queued request.
        sender
            .try_send(BuiltinSaveRequest { content, reply })
            .map_err(|_| anyhow::anyhow!("editor save worker busy or unavailable"))?;
        drop(sender);
        result.await.context("editor save outcome unavailable")?
    }

    pub async fn write_draft(&self, edit_id: &str, generation: u64, content: String) -> Result<()> {
        let (draft, maintenance, gate, closing) = {
            let sessions = self.sessions.lock().await;
            let session = sessions
                .get(edit_id)
                .context("editing session is no longer active")?;
            (
                session
                    .draft
                    .clone()
                    .context("No built-in recovery draft")?,
                Arc::clone(&session._maintenance),
                Arc::clone(&session.write_gate),
                Arc::clone(&session.closing),
            )
        };
        let guard = gate.lock_owned().await;
        anyhow::ensure!(
            !closing.load(Ordering::Acquire),
            "editing session is closing"
        );
        // Keep both the maintenance admission and the session write gate in
        // the disk worker until the recovery transaction actually completes.
        draft
            .persist(generation, content, (maintenance, guard))
            .await
    }

    pub async fn stop(&self, edit_id: &str) -> Result<()> {
        let (worker, gate) = {
            let mut sessions = self.sessions.lock().await;
            let Some(session) = sessions.get_mut(edit_id) else {
                return Ok(());
            };
            session.closing.store(true, Ordering::Release);
            // Dropping the producer wakes the idle/debouncing worker.
            drop(session.watcher.take());
            drop(session.builtin_saves.take());
            (Arc::clone(&session.worker), Arc::clone(&session.write_gate))
        };
        // Do not hold the global sessions lock while waiting for the network
        // or disk. Closing remains recorded if this IPC request is canceled.
        let result = join_editor_worker(&worker).await;
        let _guard = gate.lock().await;
        // External editors may keep writing locally. Never delete recovery.
        self.sessions.lock().await.remove(edit_id);
        result
    }
}

impl Default for EditManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Only a fixed application-owned directory is exposed for manual recovery.
/// It is never accepted from the webview and does not authorize an upload.
fn editor_recovery_dir(data_dir: &std::path::Path) -> Result<PathBuf> {
    let parent = data_dir.join("editor-recovery");
    std::fs::create_dir_all(&parent).context("create private editor directory")?;
    let meta = std::fs::symlink_metadata(&parent).context("lstat editor directory")?;
    anyhow::ensure!(
        meta.file_type().is_dir(),
        "editor directory is not a real directory"
    );
    let canonical = std::fs::canonicalize(&parent)?;
    anyhow::ensure!(
        canonical == std::fs::canonicalize(data_dir)?.join("editor-recovery"),
        "Editor recovery directory was redirected"
    );
    #[cfg(unix)]
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700))
        .context("secure editor parent directory")?;
    Ok(parent)
}

pub(crate) async fn open_recovery_folder(app: AppHandle) -> Result<()> {
    let data_dir = app.path().app_data_dir()?;
    tokio::task::spawn_blocking(move || {
        let dir = editor_recovery_dir(&data_dir)?;
        #[cfg(windows)]
        crate::windows_process::open_with_shell(dir.as_os_str())?;
        #[cfg(unix)]
        {
            std::process::Command::new("xdg-open")
                .arg(&dir)
                .spawn()
                .context("open editor recovery directory")?;
        }
        Ok(())
    })
    .await
    .context("join editor recovery directory operation")?
}

/// Use the same portable name policy as ordinary downloads. Never resolve a
/// server-controlled device name, alternate data stream or parent segment.
fn editor_local_leaf(remote_path: &str) -> Result<&str> {
    let name = remote_path.rsplit(['/', '\\']).next().unwrap_or("");
    anyhow::ensure!(
        crate::transfer::safe_local_download_leaf(name),
        "Remote file name cannot be safely edited on this device"
    );
    Ok(name)
}

fn verify_editor_agent_write(
    response: ghostftp_agent_proto::msg::Response,
    expected: u64,
) -> Result<()> {
    use ghostftp_agent_proto::msg::Response;
    match response {
        Response::Written { bytes } => {
            anyhow::ensure!(
                bytes == expected,
                "Agent acknowledged an incomplete editor write"
            );
            Ok(())
        }
        Response::Error { .. } => anyhow::bail!("Agent refused editor write"),
        _ => anyhow::bail!("Agent did not acknowledge editor write"),
    }
}

fn is_write_event(event: &Event) -> bool {
    matches!(
        event.kind,
        EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
    )
}

#[cfg(target_os = "windows")]
fn spawn_editor(path: &std::path::Path, editor: Option<&str>) -> Result<()> {
    if let Some(cmd) = editor.map(str::trim).filter(|c| !c.is_empty()) {
        // Never pass a configured editor through cmd.exe: Settings is
        // user-controlled and shell metacharacters must not become executable
        // syntax. Direct CreateProcess/PATH lookup keeps the editor value an
        // executable name/path and the file path a separate argument.
        let mut command = std::process::Command::new(cmd);
        crate::windows_process::hide_console(&mut command);
        command
            .arg(path)
            .spawn()
            .with_context(|| format!("spawn configured editor for {}", path.display()))?;
        return Ok(());
    }
    // Use the Windows file association directly: never search PATH/CWD for a
    // runnable helper or let a console-subsystem process flash on screen.
    crate::windows_process::open_with_shell(path.as_os_str())
        .context("open the registered editor with the Windows shell")?;
    Ok(())
}

#[cfg(unix)]
fn spawn_editor(path: &std::path::Path, editor: Option<&str>) -> Result<()> {
    // Explicit setting wins, then $EDITOR, else xdg-open for the desktop.
    let chosen = editor
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_owned)
        .or_else(|| std::env::var("EDITOR").ok().filter(|e| !e.is_empty()));
    if let Some(cmd) = chosen {
        std::process::Command::new(&cmd)
            .arg(path)
            .spawn()
            .with_context(|| format!("spawn editor `{cmd}` for {}", path.display()))?;
        return Ok(());
    }
    std::process::Command::new("xdg-open")
        .arg(path)
        .spawn()
        .with_context(|| format!("xdg-open {}", path.display()))?;
    Ok(())
}

/// Download from any backend to a local path. Mirrors the streaming logic in
/// transfer.rs but writes to a known destination instead of emitting progress.
async fn download_to(
    session: &Session,
    remote_path: &str,
    local_path: &std::path::Path,
) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    if let Some(parent) = local_path.parent() {
        std::fs::create_dir_all(parent).ok();
    }

    match session {
        Session::Ssh(ssh) => {
            let cell = ssh.ensure_sftp().await?;
            let sftp = cell.lock().await;
            let mut remote = sftp
                .open(remote_path)
                .await
                .with_context(|| format!("open sftp {remote_path}"))?;
            let mut local = tokio::fs::File::create(local_path).await?;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = remote.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                local.write_all(&buf[..n]).await?;
            }
            local.flush().await?;
        }
        Session::Ftp(ftp) => {
            let ftp = ftp.clone();
            let remote = remote_path.to_string();
            let dest = local_path.to_path_buf();
            ftp.with_stream(move |stream| {
                let file = std::fs::File::create(&dest)
                    .with_context(|| format!("create {}", dest.display()))?;
                stream.retr_to_writer(&remote, std::io::BufWriter::new(file))?;
                Ok(())
            })
            .await?;
        }
        Session::Object(obj) => {
            use futures::StreamExt;
            let key = remote_path.trim_start_matches('/');
            let p = object_store::path::Path::from(key);
            let get = obj
                .store
                .get(&p)
                .await
                .with_context(|| format!("object get {key}"))?;
            let mut file = tokio::fs::File::create(local_path).await?;
            let mut stream = get.into_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                file.write_all(&chunk).await?;
            }
            file.flush().await?;
        }
        Session::Webdav(dav) => {
            use futures::StreamExt;
            let url = dav.url_for(remote_path, false);
            let resp = dav
                .request(reqwest::Method::GET, url)
                .send()
                .await
                .with_context(|| format!("webdav get {remote_path}"))?;
            if !resp.status().is_success() {
                return Err(anyhow::anyhow!(
                    "webdav get {remote_path}: HTTP {}",
                    resp.status().as_u16()
                ));
            }
            let mut file = tokio::fs::File::create(local_path).await?;
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                file.write_all(&chunk).await?;
            }
            file.flush().await?;
        }
        Session::Http(http) => {
            use futures::StreamExt;
            let url = http.url_for(remote_path, false);
            let resp = http
                .request(reqwest::Method::GET, url)
                .send()
                .await
                .with_context(|| format!("http get {remote_path}"))?;
            if !resp.status().is_success() {
                return Err(anyhow::anyhow!(
                    "http get {remote_path}: HTTP {}",
                    resp.status().as_u16()
                ));
            }
            let mut file = tokio::fs::File::create(local_path).await?;
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                file.write_all(&chunk).await?;
            }
            file.flush().await?;
        }
        Session::Dropbox(dbx) => {
            use futures::StreamExt;
            let arg = serde_json::json!({
                "path": crate::remotefs::dropbox::dropbox_api_path(remote_path)
            })
            .to_string();
            let resp = dbx.content_get("/2/files/download", &arg).await?;
            let mut file = tokio::fs::File::create(local_path).await?;
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                file.write_all(&chunk).await?;
            }
            file.flush().await?;
        }
        Session::OneDrive(od) => {
            use futures::StreamExt;
            let resp = od
                .get_stream(&crate::remotefs::onedrive::content_ref(remote_path))
                .await?;
            let mut file = tokio::fs::File::create(local_path).await?;
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                file.write_all(&chunk).await?;
            }
            file.flush().await?;
        }
        Session::GDrive(gd) => {
            use futures::StreamExt;
            let (file_id, _) = gd
                .resolve_item(remote_path)
                .await?
                .ok_or_else(|| anyhow::anyhow!("{remote_path}: not found"))?;
            let resp = gd
                .get_stream(&format!("/files/{file_id}?alt=media"))
                .await?;
            let mut file = tokio::fs::File::create(local_path).await?;
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                file.write_all(&chunk).await?;
            }
            file.flush().await?;
        }
        Session::Box(bx) => {
            use futures::StreamExt;
            let (file_id, _) = bx
                .resolve_item(remote_path)
                .await?
                .ok_or_else(|| anyhow::anyhow!("{remote_path}: not found"))?;
            let resp = bx.get_stream(&format!("/files/{file_id}/content")).await?;
            let mut file = tokio::fs::File::create(local_path).await?;
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                file.write_all(&chunk).await?;
            }
            file.flush().await?;
        }
        Session::Shopify(sh) => {
            let data = crate::remotefs::shopify::read_asset(sh, remote_path).await?;
            let mut file = tokio::fs::File::create(local_path).await?;
            file.write_all(&data).await?;
            file.flush().await?;
        }
        Session::HubSpot(hs) => {
            let data = crate::remotefs::hubspot::read_file(hs, remote_path).await?;
            let mut file = tokio::fs::File::create(local_path).await?;
            file.write_all(&data).await?;
            file.flush().await?;
        }
        Session::Dynamics(dynm) => {
            let data = crate::remotefs::dynamics::read_file(dynm, remote_path).await?;
            let mut file = tokio::fs::File::create(local_path).await?;
            file.write_all(&data).await?;
            file.flush().await?;
        }
        Session::Agent(agent) => {
            use base64::Engine as _;
            use ghostftp_agent_proto::msg::{Request, Response};
            let mut file = tokio::fs::File::create(local_path).await?;
            let mut offset: u64 = 0;
            loop {
                let resp = agent
                    .request(Request::ReadChunk {
                        path: remote_path.to_string(),
                        offset,
                        len: 0,
                    })
                    .await?;
                let (data, eof) = match resp {
                    Response::Chunk { data, eof } => (data, eof),
                    Response::Error { message, .. } => {
                        return Err(anyhow::anyhow!("read {remote_path}: {message}"))
                    }
                    other => {
                        return Err(anyhow::anyhow!("read {remote_path}: unexpected {other:?}"))
                    }
                };
                let bytes = base64::engine::general_purpose::STANDARD.decode(&data)?;
                if !bytes.is_empty() {
                    file.write_all(&bytes).await?;
                    offset += bytes.len() as u64;
                }
                if eof {
                    break;
                }
            }
            file.flush().await?;
        }
    }
    Ok(())
}

/// The revision comes from the same GET as the downloaded bytes, not a
/// separate HEAD which could observe a different object.
async fn read_object_editor_revision(
    store: &dyn object_store::ObjectStore,
    remote_path: &str,
) -> Result<(bytes::Bytes, object_store::UpdateVersion)> {
    let path = object_store::path::Path::from(remote_path.trim_start_matches('/'));
    let result = store.get(&path).await?;
    anyhow::ensure!(
        result.meta.size as u64 <= MAX_EDITOR_FINGERPRINT_BYTES,
        "Remote file exceeds the conditional editor size limit"
    );
    let revision = object_store::UpdateVersion {
        e_tag: result.meta.e_tag.clone(),
        version: result.meta.version.clone(),
    };
    anyhow::ensure!(
        revision.e_tag.is_some(),
        "Remote editor revision unavailable"
    );
    use futures::StreamExt;

    let expected_size = result.meta.size as u64;
    let mut stream = result.into_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        anyhow::ensure!(
            (bytes.len() as u64).saturating_add(chunk.len() as u64) <= MAX_EDITOR_FINGERPRINT_BYTES,
            "Remote file exceeds the conditional editor size limit"
        );
        bytes.extend_from_slice(&chunk);
    }
    anyhow::ensure!(
        bytes.len() as u64 == expected_size,
        "Remote editor read length changed"
    );
    Ok((bytes::Bytes::from(bytes), revision))
}

async fn save_object_editor_revision(
    store: &dyn object_store::ObjectStore,
    remote_path: &str,
    local_path: &std::path::Path,
    fingerprint: &EditorFingerprint,
    revision: &object_store::UpdateVersion,
) -> Result<(u64, object_store::UpdateVersion)> {
    use tokio::io::AsyncReadExt;

    let expected = fingerprint
        .digest
        .context("Edited file exceeds the conditional save limit")?;
    let file = tokio::fs::File::open(local_path).await?;
    let mut buffer = Vec::new();
    file.take(MAX_EDITOR_FINGERPRINT_BYTES + 1)
        .read_to_end(&mut buffer)
        .await?;
    let digest: [u8; 32] = Sha256::digest(&buffer).into();
    anyhow::ensure!(
        buffer.len() as u64 == fingerprint.size && digest == expected,
        "Local editor content changed during save"
    );
    save_object_editor_bytes(store, remote_path, buffer, revision).await
}

async fn confirm_builtin_remote_save(
    store: Option<&dyn object_store::ObjectStore>,
    remote_path: &str,
    payload: Vec<u8>,
    revision: &mut Option<object_store::UpdateVersion>,
    remote_error: &mut Option<String>,
) -> EditorSaveReceipt {
    // Consume the prior revision before a network mutation. An uncertain
    // outcome must never authorize another PUT, even with new local text.
    let mut remote_confirmed = false;
    if let (Some(store), Some(expected)) = (store, revision.take()) {
        match save_object_editor_bytes(store, remote_path, payload, &expected).await {
            Ok((_, next)) => {
                *revision = Some(next);
                remote_confirmed = true;
            }
            Err(error) => *remote_error = Some(error.to_string()),
        }
    }
    EditorSaveReceipt {
        remote_confirmed,
        remote_error: remote_error.clone(),
    }
}

async fn save_object_editor_bytes(
    store: &dyn object_store::ObjectStore,
    remote_path: &str,
    buffer: Vec<u8>,
    revision: &object_store::UpdateVersion,
) -> Result<(u64, object_store::UpdateVersion)> {
    anyhow::ensure!(
        buffer.len() as u64 <= MAX_EDITOR_FINGERPRINT_BYTES,
        "Edited file exceeds the conditional save limit"
    );
    let size = buffer.len() as u64;
    let expected: [u8; 32] = Sha256::digest(&buffer).into();
    anyhow::ensure!(
        revision.e_tag.is_some(),
        "Remote editor revision unavailable"
    );
    let path = object_store::path::Path::from(remote_path.trim_start_matches('/'));
    let result = store
        .put_opts(
            &path,
            bytes::Bytes::from(buffer).into(),
            object_store::PutOptions {
                mode: object_store::PutMode::Update(revision.clone()),
                ..Default::default()
            },
        )
        .await
        .context("Conditional remote save rejected; recovery copy retained")?;
    let (observed, next) = read_object_editor_revision(store, remote_path).await?;
    let actual: [u8; 32] = Sha256::digest(&observed).into();
    anyhow::ensure!(
        result.e_tag.is_some()
            && next.e_tag == result.e_tag
            && next.version == result.version
            && actual == expected,
        "Remote save acknowledgement or content could not be verified"
    );
    Ok((size, next))
}

/// Upload a local file back to `remote_path`, returning the byte count. Writes
/// in place (replacing whatever is at `remote_path`) on every backend — also the
/// engine behind the Agent Bridge's `write` on protocols with no direct write op.
pub(crate) async fn upload_from(
    session: &Session,
    local_path: &str,
    remote_path: &str,
) -> Result<u64> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let local = std::path::PathBuf::from(local_path);
    let metadata = tokio::fs::symlink_metadata(&local)
        .await
        .with_context(|| format!("lstat edited file {}", local.display()))?;
    anyhow::ensure!(
        metadata.file_type().is_file(),
        "edited file is a symbolic link or special node; refusing automatic upload"
    );
    let size = metadata.len();

    match session {
        Session::Ssh(ssh) => {
            let cell = ssh.ensure_sftp().await?;
            let sftp = cell.lock().await;
            let mut remote = sftp
                .create(remote_path)
                .await
                .with_context(|| format!("create sftp {remote_path}"))?;
            let mut local_f = tokio::fs::File::open(&local).await?;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = local_f.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                remote.write_all(&buf[..n]).await?;
            }
            remote.flush().await?;
        }
        Session::Ftp(ftp) => {
            let ftp = ftp.clone();
            let remote = remote_path.to_string();
            let src = local.clone();
            ftp.with_stream(move |stream| {
                let file =
                    std::fs::File::open(&src).with_context(|| format!("open {}", src.display()))?;
                let mut reader = std::io::BufReader::new(file);
                stream.put_from_reader(&remote, &mut reader)?;
                Ok(())
            })
            .await?;
        }
        Session::Object(obj) => {
            let key = remote_path.trim_start_matches('/');
            let p = object_store::path::Path::from(key);
            let mut file = tokio::fs::File::open(&local).await?;
            let mut buf = Vec::with_capacity(size as usize);
            file.read_to_end(&mut buf).await?;
            obj.store
                .put(&p, bytes::Bytes::from(buf).into())
                .await
                .with_context(|| format!("object put {key}"))?;
        }
        Session::Webdav(dav) => {
            use tokio_util::io::ReaderStream;
            let file = tokio::fs::File::open(&local).await?;
            let body = reqwest::Body::wrap_stream(ReaderStream::new(file));
            let url = dav.url_for(remote_path, false);
            let resp = dav
                .request(reqwest::Method::PUT, url)
                .header(reqwest::header::CONTENT_LENGTH, size)
                .body(body)
                .send()
                .await
                .with_context(|| format!("webdav put {remote_path}"))?;
            if !resp.status().is_success() {
                return Err(anyhow::anyhow!(
                    "webdav put {remote_path}: HTTP {}",
                    resp.status().as_u16()
                ));
            }
        }
        Session::Http(_) => {
            return Err(anyhow::anyhow!(
                "HTTP source is read-only — saving edits is not supported"
            ));
        }
        Session::Dropbox(dbx) => {
            use tokio_util::io::ReaderStream;
            let arg = serde_json::json!({
                "path": crate::remotefs::dropbox::dropbox_api_path(remote_path),
                "mode": "overwrite", "autorename": false, "mute": true
            })
            .to_string();
            let token = dbx.access_token().await?;
            let f = tokio::fs::File::open(&local).await?;
            let body = reqwest::Body::wrap_stream(ReaderStream::new(f));
            let resp = dbx
                .client
                .post(format!("{}/2/files/upload", dbx.content_base))
                .bearer_auth(&token)
                .header("Dropbox-API-Arg", &arg)
                .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                .body(body)
                .send()
                .await
                .with_context(|| format!("dropbox upload {remote_path}"))?;
            if !resp.status().is_success() {
                let code = resp.status().as_u16();
                let text = resp.text().await.unwrap_or_default();
                return Err(anyhow::anyhow!(
                    "dropbox upload {remote_path} ({code}): {text}"
                ));
            }
        }
        Session::OneDrive(od) => {
            use tokio_util::io::ReaderStream;
            let token = od.access_token().await?;
            let f = tokio::fs::File::open(&local).await?;
            let body = reqwest::Body::wrap_stream(ReaderStream::new(f));
            let resp = od
                .client
                .put(format!(
                    "{}{}",
                    od.graph_base,
                    crate::remotefs::onedrive::content_ref(remote_path)
                ))
                .bearer_auth(&token)
                .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                .body(body)
                .send()
                .await
                .with_context(|| format!("onedrive upload {remote_path}"))?;
            if !resp.status().is_success() {
                let code = resp.status().as_u16();
                let text = resp.text().await.unwrap_or_default();
                return Err(anyhow::anyhow!(
                    "onedrive upload {remote_path} ({code}): {text}"
                ));
            }
        }
        Session::GDrive(gd) => {
            // Edit-in-place always targets an existing file: update its media.
            let (file_id, _) = gd
                .resolve_item(remote_path)
                .await?
                .ok_or_else(|| anyhow::anyhow!("{remote_path}: not found"))?;
            let token = gd.access_token().await?;
            let bytes = tokio::fs::read(&local).await?;
            let resp = gd
                .client
                .patch(format!(
                    "{}/files/{file_id}?uploadType=media",
                    gd.upload_base
                ))
                .bearer_auth(&token)
                .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                .body(bytes)
                .send()
                .await
                .with_context(|| format!("gdrive update {remote_path}"))?;
            if !resp.status().is_success() {
                let code = resp.status().as_u16();
                let text = resp.text().await.unwrap_or_default();
                return Err(anyhow::anyhow!(
                    "gdrive upload {remote_path} ({code}): {text}"
                ));
            }
        }
        Session::Box(bx) => {
            // Edit-in-place uploads a new version of the existing file.
            let (file_id, _) = bx
                .resolve_item(remote_path)
                .await?
                .ok_or_else(|| anyhow::anyhow!("{remote_path}: not found"))?;
            let token = bx.access_token().await?;
            let bytes = tokio::fs::read(&local).await?;
            let part = reqwest::multipart::Part::bytes(bytes)
                .file_name(crate::session::boxdrive::basename(remote_path).to_string());
            let form = reqwest::multipart::Form::new().part("file", part);
            let resp = bx
                .client
                .post(format!("{}/files/{file_id}/content", bx.upload_base))
                .bearer_auth(&token)
                .multipart(form)
                .send()
                .await
                .with_context(|| format!("box update {remote_path}"))?;
            if !resp.status().is_success() {
                let code = resp.status().as_u16();
                let text = resp.text().await.unwrap_or_default();
                return Err(anyhow::anyhow!("box upload {remote_path} ({code}): {text}"));
            }
        }
        Session::Shopify(sh) => {
            // Create and update are the same PUT in the Assets API.
            let data = tokio::fs::read(&local).await?;
            crate::remotefs::shopify::write_asset(sh, remote_path, &data).await?;
        }
        Session::HubSpot(hs) => {
            // Create and update are the same multipart PUT in the Source Code
            // API.
            let data = tokio::fs::read(&local).await?;
            crate::remotefs::hubspot::write_file(hs, remote_path, &data).await?;
        }
        Session::Dynamics(dynm) => {
            // Create or update by name lookup, then publish — save = deployed.
            let data = tokio::fs::read(&local).await?;
            crate::remotefs::dynamics::write_file(dynm, remote_path, &data).await?;
        }
        Session::Agent(agent) => {
            use base64::Engine as _;
            use ghostftp_agent_proto::msg::Request;
            let mut file = tokio::fs::File::open(&local).await?;
            let mut buf = vec![0u8; 128 * 1024];
            let mut offset: u64 = 0;
            let mut first = true;
            if size == 0 {
                let response = agent
                    .request(Request::WriteChunk {
                        path: remote_path.to_string(),
                        offset: 0,
                        data: String::new(),
                        truncate: true,
                        done: true,
                    })
                    .await?;
                verify_editor_agent_write(response, 0)?;
            }
            loop {
                let n = file.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                let data = base64::engine::general_purpose::STANDARD.encode(&buf[..n]);
                let response = agent
                    .request(Request::WriteChunk {
                        path: remote_path.to_string(),
                        offset,
                        data,
                        truncate: first,
                        done: false,
                    })
                    .await?;
                verify_editor_agent_write(response, n as u64)?;
                offset += n as u64;
                first = false;
            }
            let source_after = file.metadata().await?.len();
            let (remote_after, exists) = crate::transfer::agent_stat(agent, remote_path).await?;
            anyhow::ensure!(
                exists && offset == size && source_after == size && remote_after == size,
                "Agent editor save could not verify the final file length"
            );
        }
    }
    Ok(size)
}

#[cfg(test)]
mod builtin_editor_integrity_tests {
    use super::*;

    #[tokio::test]
    async fn builtin_worker_preserves_admitted_save_after_reply_cancellation() {
        use object_store::{memory::InMemory, path::Path, ObjectStore};

        let store = Arc::new(InMemory::new());
        let path = Path::from("index.txt");
        store
            .put(&path, bytes::Bytes::from_static(b"original").into())
            .await
            .unwrap();
        let (_, revision) = read_object_editor_revision(store.as_ref(), "index.txt")
            .await
            .unwrap();
        let dir = std::env::temp_dir().join(format!("ghostftp-save-worker-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let local = dir.join("index.txt");
        std::fs::write(&local, b"original").unwrap();

        let gate = Arc::new(Mutex::new(()));
        let closing = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = tokio::sync::mpsc::channel(1);
        let worker_store = Arc::clone(&store);
        let worker_local = local.clone();
        let worker_gate = Arc::clone(&gate);
        let worker_closing = Arc::clone(&closing);
        let worker = tokio::spawn(async move {
            run_builtin_save_worker(
                receiver,
                Some(worker_store.as_ref()),
                "index.txt",
                worker_local,
                worker_gate,
                worker_closing,
                Some(revision),
            )
            .await;
        });

        let (reply, result) = tokio::sync::oneshot::channel();
        assert!(sender
            .send(BuiltinSaveRequest {
                content: "first".into(),
                reply,
            })
            .await
            .is_ok());
        let receipt = result.await.unwrap().unwrap();
        assert!(receipt.remote_confirmed);
        assert_eq!(std::fs::read(&local).unwrap(), b"first");
        let (reply, result) = tokio::sync::oneshot::channel();
        drop(result);
        assert!(sender
            .send(BuiltinSaveRequest {
                content: "second".into(),
                reply,
            })
            .await
            .is_ok());
        drop(sender);
        tokio::time::timeout(Duration::from_secs(5), worker)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(std::fs::read(&local).unwrap(), b"second");
        let (remote, revision) = read_object_editor_revision(store.as_ref(), "index.txt")
            .await
            .unwrap();
        assert_eq!(remote.as_ref(), b"second");

        closing.store(true, Ordering::Release);
        let (sender, receiver) = tokio::sync::mpsc::channel(1);
        let (reply, result) = tokio::sync::oneshot::channel();
        assert!(sender
            .try_send(BuiltinSaveRequest {
                content: "rejected".into(),
                reply,
            })
            .is_ok());
        drop(sender);
        run_builtin_save_worker(
            receiver,
            Some(store.as_ref()),
            "index.txt",
            local.clone(),
            gate,
            closing,
            Some(revision),
        )
        .await;
        assert!(result.await.unwrap().is_err());
        assert_eq!(std::fs::read(&local).unwrap(), b"second");
        let (remote, _) = read_object_editor_revision(store.as_ref(), "index.txt")
            .await
            .unwrap();
        assert_eq!(remote.as_ref(), b"second");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn builtin_remote_receipt_is_bound_to_payload_and_conflict_stops_writes() {
        use object_store::{memory::InMemory, path::Path, ObjectStore};

        let store = InMemory::new();
        let path = Path::from("index.txt");
        store
            .put(&path, bytes::Bytes::from_static(b"original").into())
            .await
            .unwrap();
        let (_, initial) = read_object_editor_revision(&store, "index.txt")
            .await
            .unwrap();
        let mut revision = Some(initial);
        let mut error = None;
        let receipt = confirm_builtin_remote_save(
            Some(&store),
            "index.txt",
            b"exact".to_vec(),
            &mut revision,
            &mut error,
        )
        .await;
        assert!(receipt.remote_confirmed);
        assert!(receipt.remote_error.is_none());
        let (observed, _) = read_object_editor_revision(&store, "index.txt")
            .await
            .unwrap();
        assert_eq!(observed.as_ref(), b"exact");

        store
            .put(&path, bytes::Bytes::from_static(b"other").into())
            .await
            .unwrap();
        let rejected = confirm_builtin_remote_save(
            Some(&store),
            "index.txt",
            b"draft".to_vec(),
            &mut revision,
            &mut error,
        )
        .await;
        assert!(!rejected.remote_confirmed);
        assert!(rejected.remote_error.is_some());
        assert!(revision.is_none());
        let subsequent = confirm_builtin_remote_save(
            Some(&store),
            "index.txt",
            b"newer".to_vec(),
            &mut revision,
            &mut error,
        )
        .await;
        assert!(!subsequent.remote_confirmed);
        assert_eq!(subsequent.remote_error, rejected.remote_error);
        let (observed, _) = read_object_editor_revision(&store, "index.txt")
            .await
            .unwrap();
        assert_eq!(observed.as_ref(), b"other");
    }

    #[tokio::test]
    async fn conditional_editor_conflict_retains_both_versions() {
        use object_store::{memory::InMemory, path::Path, ObjectStore};

        let store = InMemory::new();
        let path = Path::from("index.txt");
        store
            .put(&path, bytes::Bytes::from_static(b"original").into())
            .await
            .unwrap();
        let (_, revision) = read_object_editor_revision(&store, "index.txt")
            .await
            .unwrap();
        let dir = std::env::temp_dir().join(format!("ghostftp-editor-recovery-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let local = dir.join("index.txt");
        std::fs::write(&local, b"my draft").unwrap();
        let fingerprint = editor_fingerprint(&local).unwrap();
        store
            .put(&path, bytes::Bytes::from_static(b"other writer").into())
            .await
            .unwrap();
        assert!(
            save_object_editor_revision(&store, "index.txt", &local, &fingerprint, &revision)
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(&local).unwrap(), b"my draft");
        assert_eq!(
            store
                .get(&path)
                .await
                .unwrap()
                .bytes()
                .await
                .unwrap()
                .as_ref(),
            b"other writer"
        );
        let (_, current) = read_object_editor_revision(&store, "index.txt")
            .await
            .unwrap();
        save_object_editor_revision(&store, "index.txt", &local, &fingerprint, &current)
            .await
            .unwrap();
        assert_eq!(
            store
                .get(&path)
                .await
                .unwrap()
                .bytes()
                .await
                .unwrap()
                .as_ref(),
            b"my draft"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn canceled_stop_can_join_the_same_worker_again() {
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let worker: EditorWorker = Arc::new(Mutex::new(Some(tokio::spawn(async move {
            release_rx.await.expect("release worker");
        }))));
        let first =
            tokio::time::timeout(Duration::from_millis(20), join_editor_worker(&worker)).await;
        assert!(first.is_err(), "unfinished upload must not report stopped");
        assert!(worker.lock().await.is_some());
        release_tx.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), join_editor_worker(&worker))
            .await
            .expect("worker finishes")
            .unwrap();
        assert!(worker.lock().await.is_none());
        join_editor_worker(&worker).await.unwrap();
    }

    #[tokio::test]
    async fn canceled_editor_write_keeps_gate_until_blocking_worker_finishes() {
        let gate = Arc::new(Mutex::new(()));
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let worker_gate = Arc::clone(&gate);
        let task = tokio::spawn(run_serialized_editor_write(worker_gate, move || {
            started_tx.send(()).expect("signal worker start");
            release_rx.recv().context("release test worker")?;
            Ok(())
        }));
        tokio::time::timeout(Duration::from_secs(5), started_rx)
            .await
            .expect("worker starts")
            .expect("start signal");
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(
            gate.try_lock().is_err(),
            "canceled IPC must not release an active disk write"
        );
        release_tx.send(()).unwrap();
        let guard = tokio::time::timeout(Duration::from_secs(5), gate.lock())
            .await
            .expect("worker releases gate after completion");
        drop(guard);
    }

    #[tokio::test]
    async fn editor_draft_rejects_out_of_order_writes_and_retains_latest_text() {
        let dir = std::env::temp_dir().join(format!("ghostftp-draft-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("draft.txt");
        std::fs::write(&path, b"initial").unwrap();
        let draft = EditorDraft {
            path: path.clone(),
            generation: Arc::new(std::sync::Mutex::new(0)),
        };
        draft.persist(2, "latest".into(), ()).await.unwrap();
        draft.persist(1, "stale".into(), ()).await.unwrap();
        assert!(draft.persist(0, "invalid".into(), ()).await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"latest");
        drop(draft);
        assert_eq!(std::fs::read(&path).unwrap(), b"latest");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn editor_recovery_directory_preserves_drafts_across_reopen() {
        let dir = std::env::temp_dir().join(format!("ghostftp-recovery-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let recovery = editor_recovery_dir(&dir).unwrap();
        let draft = recovery.join("draft.txt");
        std::fs::write(&draft, b"unsaved text").unwrap();
        assert_eq!(editor_recovery_dir(&dir).unwrap(), recovery);
        assert_eq!(std::fs::read(&draft).unwrap(), b"unsaved text");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn editor_recovery_directory_refuses_redirect() {
        use std::os::unix::fs::symlink;

        let dir = std::env::temp_dir().join(format!("ghostftp-recovery-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let target = dir.join("other");
        std::fs::create_dir(&target).unwrap();
        symlink(&target, dir.join("editor-recovery")).unwrap();
        assert!(editor_recovery_dir(&dir).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn editor_rejects_unsafe_local_leaf_names() {
        for path in [
            "/",
            "/folder/..",
            "/folder/.",
            "/folder/CON.txt",
            "/folder/NUL",
            "/folder/file:stream",
            "/folder/trailing.",
            "/folder/trailing ",
            "C:\\folder\\COM1",
            "/folder/control\nname",
        ] {
            assert!(editor_local_leaf(path).is_err(), "{path:?}");
        }
        assert_eq!(editor_local_leaf("/folder/index.php").unwrap(), "index.php");
        assert_eq!(
            editor_local_leaf("/folder/članak.txt").unwrap(),
            "članak.txt"
        );
    }

    #[test]
    fn agent_editor_requires_exact_chunk_acknowledgement() {
        use ghostftp_agent_proto::msg::Response;
        assert!(verify_editor_agent_write(Response::Written { bytes: 0 }, 0).is_ok());
        assert!(verify_editor_agent_write(Response::Written { bytes: 128 }, 128).is_ok());
        assert!(verify_editor_agent_write(Response::Written { bytes: 0 }, 128).is_err());
        assert!(verify_editor_agent_write(Response::Written { bytes: 129 }, 128).is_err());
        assert!(verify_editor_agent_write(Response::Ok, 0).is_err());
        assert!(verify_editor_agent_write(Response::error("denied"), 0).is_err());
    }

    #[test]
    fn same_timestamp_and_length_edit_changes_fingerprint() {
        let dir = std::env::temp_dir().join(format!("ghostftp-fingerprint-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("site.php");
        std::fs::write(&file, b"hello").unwrap();
        let first = editor_fingerprint(&file).unwrap();
        std::fs::write(&file, b"world").unwrap();
        // On Windows setting modification time requires FILE_WRITE_ATTRIBUTES.
        // A read-only std::fs::File::open handle cannot perform this operation.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(first.modified)
            .unwrap();
        let second = editor_fingerprint(&file).unwrap();
        assert_eq!(first.modified, second.modified);
        assert_eq!(first.size, second.size);
        assert_ne!(first.digest, second.digest);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn atomic_editor_save_replaces_content_without_stray_temp_files() {
        let dir = std::env::temp_dir().join(format!("ghostftp-editor-atomic-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let target = dir.join("index.html");
        std::fs::write(&target, b"previous").unwrap();
        write_editor_copy_atomically(&target, b"new content").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new content");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn editor_save_refuses_symbolic_link_target() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("ghostftp-editor-symlink-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let secret = dir.join("secret");
        std::fs::write(&secret, b"protected").unwrap();
        let target = dir.join("edit.php");
        symlink(&secret, &target).unwrap();
        assert!(editor_fingerprint(&target).is_err());
        assert!(write_editor_copy_atomically(&target, b"overwrite").is_err());
        assert_eq!(std::fs::read(&secret).unwrap(), b"protected");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
