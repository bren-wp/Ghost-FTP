use std::sync::Arc;
use tauri::Manager;

// Native shared libraries expose the authenticated client functionality to the GUI.
mod agent_host;
pub mod backup;
pub mod bridge;
pub mod commands;
pub mod credentials;
pub mod db;
pub mod dedupe;
mod deeplink;
pub mod diff;
mod diskscan;
mod editor;
pub mod error;
mod foldersync;
pub mod grant;
pub mod importers;
pub mod keys;
mod known_hosts;
mod manual_update;
mod native_update;
mod network_diagnostics;
pub mod oauth;
mod preview;
pub mod profiles;
pub mod remotefs;
pub mod scan;
pub mod scp;
pub mod search;
pub mod session;
pub mod sync;
mod terminal;
mod transfer;
mod transfer_scheduler;
mod virtualfs;
mod windows_process;
pub mod witness_receipt;

pub struct AppState {
    pub sessions: Arc<session::SessionManager>,
    pub ptys: Arc<terminal::PtyManager>,
    pub profiles: Arc<profiles::ProfileStore>,
    pub transfers: Arc<transfer::TransferManager>,
    pub editors: Arc<editor::EditManager>,
    pub bridge: Arc<bridge::BridgeState>,
    pub agent_host: Arc<agent_host::AgentHost>,
    pub foldersync: Arc<foldersync::FolderSync>,
    /// On-demand virtual folders (Plan 9) — OneDrive-style placeholders. Owns
    /// the OS sync-root registrations; inert on non-Windows / non-`virtualfs`
    /// builds.
    pub virtualfs: Arc<virtualfs::VirtualFs>,
    /// Running disk-usage scans (Plan 4). Ephemeral — not persisted.
    pub diskscan: Arc<diskscan::ScanManager>,
    /// Running directory diffs (Plan 6). Ephemeral — not persisted.
    pub diff: Arc<diff::DiffManager>,
    /// Running duplicate scans. Ephemeral — not persisted.
    pub dedupe: Arc<dedupe::DedupeManager>,
    /// Running fleet searches (Plan 7). Ephemeral — not persisted.
    pub search: Arc<search::SearchManager>,
    /// Shared `ghostftp.db` — the per-connection index (sync_state today; scan/search
    /// caches later). See `db.rs`.
    pub db: Arc<db::Db>,
    /// Remote image thumbnail previews (Plan 13 Phase 1) — bounded reads, a
    /// per-connection concurrency cap, and an LRU disk cache. See `preview.rs`.
    pub preview: Arc<preview::PreviewManager>,
}

/// Build the pre-paint JS injected into the main window (Plan 12 Phase 2). It
/// reads every setting from `ghostftp.db`, exposes them on `window.__GHOSTFTP_SETTINGS__`
/// for the frontend store to seed from, and sets `data-theme` on `<html>` before
/// the first paint so there's no theme flash on reload.
/// Choose the native window/WebView canvas before any page is loaded.
/// Treat unrecognized or corrupted settings as the safe dark default.
fn startup_background_color(theme: Option<&str>) -> tauri::webview::Color {
    match theme {
        Some("light") => tauri::webview::Color(250, 250, 252, 255),
        Some("ghost-ice") => tauri::webview::Color(246, 248, 250, 255),
        _ => tauri::webview::Color(4, 17, 30, 255),
    }
}

fn build_settings_init_script(db: &db::Db) -> String {
    let mut map = db.settings_get_all().unwrap_or_default();
    map.retain(|key, _| manual_update::ensure_public_setting(key).is_ok());
    // A fresh install has no rows yet — default the theme so the window still
    // paints dark (matching the frontend DEFAULTS), not the bare CSS default.
    map.entry("appTheme".to_string())
        .or_insert_with(|| "\"dark\"".to_string());

    // Build a JS object literal `{ "key": <rawJson>, ... }`. Each stored value is
    // already a JSON string; skip any that don't parse so one bad row can't break
    // the whole injection (which would leave the window unthemed).
    let mut pairs: Vec<String> = Vec::new();
    for (k, v) in &map {
        if serde_json::from_str::<serde_json::Value>(v).is_ok() {
            if let Ok(key) = serde_json::to_string(k) {
                pairs.push(format!("{key}:{v}"));
            }
        }
    }
    let obj = format!("{{{}}}", pairs.join(","));
    let qa_view = std::env::var("GHOSTFTP_QA_VIEW")
        .ok()
        .filter(|view| {
            matches!(
                view.as_str(),
                "main"
                    | "siteManager"
                    | "settings"
                    | "transferCenter"
                    | "sync"
                    | "about"
                    | "newConnection"
                    | "properties"
            )
        })
        .unwrap_or_default();
    let qa_view_json = serde_json::to_string(&qa_view).unwrap_or_else(|_| "\"\"".to_string());

    format!(
        "(function(){{try{{\
           var s={obj};\
           window.__GHOSTFTP_SETTINGS__=s;\
           window.__GHOSTFTP_QA_VIEW__={qa_view_json};\
           var el=document.documentElement;\
           if(el&&typeof s.appTheme==='string'){{el.setAttribute('data-theme',s.appTheme);}}\
         }}catch(e){{}}}})();"
    )
}

fn is_approved_external_url(parsed: &url::Url) -> bool {
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    let path = parsed.path();
    // Exact, verified public help routes. No generic prefix matching or
    // arbitrary URL forwarding, even on the official host.
    let official_help_page = host == "ghostftp.com"
        && matches!(
            path,
            "/hr/support" | "/hr/contact" | "/hr/how-to-download" | "/hr/privacy" | "/hr/terms"
        );
    // Only the update center root is allowed; never arbitrary download or redirect URLs.
    let official_update_center = host == "update.ghostftp.com" && path == "/";
    // Only these exact provider help pages. Do not permit generic provider
    // URLs, user-submitted file links or token-bearing redirect queries.
    let official_provider_docs = (host == "mega.nz" && path == "/cmd")
        || (host == "proton.me" && path == "/blog/proton-drive-cli");
    parsed.scheme() == "https"
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.port().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none()
        && (official_help_page || official_update_center || official_provider_docs)
}

#[tauri::command]
async fn open_external_url(url: String) -> Result<(), String> {
    let parsed = url::Url::parse(&url).map_err(|_| "Invalid external URL".to_string())?;
    // Compare the original input as well: URL parsers normalize dot segments,
    // percent-encoded path segments and host casing before path verification.
    if parsed.as_str() != url || !is_approved_external_url(&parsed) {
        return Err("Ghost FTP only opens approved official product links".to_string());
    }

    #[cfg(windows)]
    {
        // Windows ShellExecuteW opens the registered browser without running an
        // executable found through PATH/CWD; keep COM/Shell on a blocking worker.
        return tokio::task::spawn_blocking(move || {
            crate::windows_process::open_with_shell(std::ffi::OsStr::new(&url))
        })
        .await
        .map_err(|_| "Windows shell worker failed".to_string())?
        .map_err(|_| "Could not open the default browser".to_string());
    }

    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(parsed.as_str())
            .spawn()
            .map(|_| ())
            .map_err(|_| "Could not open the default browser".to_string())
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Err("Opening external links is unsupported on this platform".to_string())
    }
}

/// A database open failure is not permission to replace the user's state.
/// Lock contention, filesystem permissions, symlink defenses and disk-full
/// errors must leave SQLite, WAL and SHM untouched for intentional recovery.
fn open_db_resilient(path: &std::path::Path) -> anyhow::Result<db::Db> {
    db::Db::open(path).map_err(|error| {
        anyhow::anyhow!(
            "Unable to open Ghost FTP's local SQLite database at {}: {error:#}. Existing database and recovery files were not deleted. Resolve the filesystem error or restore a verified backup.",
            path.display()
        )
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "ghostftp_lib=info,warn".into()),
        )
        .init();

    tauri::Builder::default()
        // single-instance MUST be the first plugin: on Windows/Linux a
        // `ghostftp://` link launches a second process, and this forwards its argv
        // (which carries the URL) to the running instance and focuses it,
        // instead of opening a duplicate window. The `deep-link` feature makes
        // the forwarded URL fire the same on_open_url handler below.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            use tauri::Manager;
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.set_focus();
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            let handle = app.handle().clone();

            // Apply a pending encrypted-backup restore (Plan 12 Phase 4) before
            // anything opens profiles.json / ghostftp.db, so a restore staged by a
            // previous run swaps in atomically on this launch.
            let data_dir = handle.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            // Never normalize a ledger or promote a pending backup while
            // another native engine still owns this installation's queue.
            let engine_owner = db::Db::transfer_engine_lock_at(&data_dir)?;
            match backup::preflight_pending_restore(&data_dir) {
                Ok(()) => backup::apply_pending_restore(&data_dir)?,
                Err(error) => {
                    // A corrupt staged backup must not make a previously working
                    // installation disappear on startup. Preflight has not moved
                    // any files, so it is safe to keep using the existing DB.
                    // No prior DB means we cannot establish a recoverable state.
                    let original = data_dir.join("ghostftp.db");
                    let safe_original = std::fs::symlink_metadata(&original)
                        .is_ok_and(|meta| meta.file_type().is_file());
                    if !safe_original {
                        return Err(error.into());
                    }
                    tracing::warn!(
                        "Pending encrypted-backup restore rejected before any file mutation; \
original user data and staged restore were preserved for repair"
                    );
                }
            }

            let profile_store = Arc::new(profiles::ProfileStore::load_or_create(&handle)?);
            let db = {
                let dir = handle.path().app_data_dir()?;
                std::fs::create_dir_all(&dir)?;
                Arc::new(open_db_resilient(&dir.join("ghostftp.db"))?)
            };
            // Remote thumbnail cache lives under the app data dir alongside ghostftp.db
            // (the codebase keeps everything under app_data_dir; there's no
            // app_cache_dir convention here).
            let preview = {
                let dir = handle.path().app_data_dir()?;
                Arc::new(preview::PreviewManager::new(dir.join("thumbnails")))
            };

            // Create the single main window in code so persisted appearance
            // settings can be applied before the first frontend paint.
            {
                let init_script = build_settings_init_script(&db);
                let saved_theme = db
                    .settings_get("appTheme")
                    .ok()
                    .flatten()
                    .and_then(|value| serde_json::from_str::<String>(&value).ok());
                let startup_background = startup_background_color(saved_theme.as_deref());
                let window_builder =
                    tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::default())
                        .title("Ghost FTP")
                        .inner_size(1290.0, 852.0)
                        .min_inner_size(480.0, 600.0)
                        // Preserve the preferred desktop size, but never let the
                        // first launch overflow the OS working area (taskbar/dock
                        // included). This keeps compact displays usable without
                        // starting maximized or fullscreen.
                        .prevent_overflow_with_margin(tauri::LogicalSize::new(32.0, 32.0))
                        .center()
                        // Do not expose the default WebView2/WebKit surface before
                        // the document, CSS and React shell have mounted. The
                        // frontend explicitly shows this window on first render.
                        .visible(false)
                        // Match the native compositor and WebView background to the
                        // saved palette so the first mapped frame never flips
                        // from white/black into a different theme color.
                        .background_color(startup_background)
                        // Windows/Linux preserve the branded window chrome.
                        .decorations(false)
                        .resizable(true)
                        .maximized(false)
                        .fullscreen(false)
                        .shadow(true)
                        .initialization_script(&init_script);

                #[cfg(windows)]
                let mut window_builder = window_builder;

                // Native Windows screenshot QA must capture the real WebView2
                // compositor, not a screenshot fixture. Apply the QA-only
                // browser arguments programmatically because elevated hosted
                // runners may ignore WebView2 environment/policy overrides.
                // These variables are used only with an allow-listed QA view.
                #[cfg(windows)]
                if std::env::var("GHOSTFTP_QA_VIEW").ok().is_some_and(|view| {
                    matches!(
                        view.as_str(),
                        "main"
                            | "siteManager"
                            | "settings"
                            | "transferCenter"
                            | "about"
                            | "newConnection"
                            | "properties"
                    )
                }) {
                    if let Ok(args) = std::env::var("GHOSTFTP_QA_BROWSER_ARGS") {
                        if !args.trim().is_empty() {
                            window_builder = window_builder.additional_browser_args(&args);
                        }
                    }
                    if let Ok(data_dir) = std::env::var("GHOSTFTP_QA_WEBVIEW_DATA") {
                        if !data_dir.trim().is_empty() {
                            window_builder =
                                window_builder.data_directory(std::path::PathBuf::from(data_dir));
                        }
                    }
                }

                window_builder.build()?;
            }

            let state = AppState {
                sessions: Arc::new(session::SessionManager::new()),
                ptys: Arc::new(terminal::PtyManager::new()),
                profiles: profile_store,
                transfers: Arc::new(transfer::TransferManager::with_engine_owner(
                    db.clone(),
                    engine_owner,
                )),
                editors: Arc::new(editor::EditManager::new()),
                bridge: Arc::new(bridge::BridgeState::load_or_create(&handle).unwrap_or_default()),
                agent_host: Arc::new(agent_host::AgentHost::load(&handle)?),
                foldersync: Arc::new(foldersync::FolderSync::load(&handle, db.clone())?),
                virtualfs: Arc::new(virtualfs::VirtualFs::load(&handle)?),
                diskscan: Arc::new(diskscan::ScanManager::new()),
                diff: Arc::new(diff::DiffManager::new()),
                dedupe: Arc::new(dedupe::DedupeManager::new()),
                search: Arc::new(search::SearchManager::new()),
                db,
                preview,
            };
            app.manage(state);

            // Reconcile disposable preview files without blocking window startup.
            // Preview IPC shares the same once gate and retries on failure.
            let preview = app.state::<AppState>().preview.clone();
            let preview_db = app.state::<AppState>().db.clone();
            tauri::async_runtime::spawn(async move {
                if preview.ensure_reconciled(&preview_db).await.is_err() {
                    tracing::warn!("Thumbnail cache reconciliation failed; preview will retry");
                }
            });

            // Inspect unfinished filesystem intents without delaying the main
            // window or authorizing any post-crash filesystem mutations.
            let recovery_db = app.state::<AppState>().db.clone();
            tauri::async_runtime::spawn_blocking(move || {
                transfer::reconcile_download_recovery(&recovery_db);
            });

            // Apply persisted transfer-queue settings (Plan 17, Plan 23). The
            // frontend writes `transferConcurrency`/`transferThrottleKbps`/
            // `deltaSync` via the settings table; the manager starts from
            // those values.
            {
                let st = app.state::<AppState>();
                if let Ok(Some(raw)) = st.db.settings_get("transferConcurrency") {
                    if let Ok(n) = serde_json::from_str::<usize>(&raw) {
                        st.transfers.set_concurrency(n);
                    }
                }
                if let Ok(Some(raw)) = st.db.settings_get("adaptiveConcurrency") {
                    if let Ok(enabled) = serde_json::from_str::<bool>(&raw) {
                        st.transfers.set_adaptive_concurrency(enabled);
                    }
                }
                if let Ok(Some(raw)) = st.db.settings_get("transferThrottleKbps") {
                    if let Ok(kbps) = serde_json::from_str::<u64>(&raw) {
                        st.transfers.set_throttle_kbps(kbps);
                    }
                }
                // Plan 23: the `deltaSync` toggle (default on). Absent row →
                // the manager's own default already has it enabled.
                if let Ok(Some(raw)) = st.db.settings_get("deltaSync") {
                    if let Ok(on) = serde_json::from_str::<bool>(&raw) {
                        st.transfers.set_delta_enabled(on);
                    }
                }
            }

            let scheduler_handle = app.handle().clone();
            tauri::async_runtime::spawn(transfer_scheduler::run(scheduler_handle));

            let transfers = app.state::<AppState>().transfers.clone();
            let reconciliation_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                transfers
                    .reconcile_terminal_loop(reconciliation_handle)
                    .await;
            });

            // Bring the Agent Bridge back up if the user left its master switch
            // on, so the integrated agent bridge resumes after application restart.
            // Spawned off the async runtime so the sync setup() returns at once.
            let bridge = app.state::<AppState>().bridge.clone();
            let bridge_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                bridge.auto_start_if_enabled(bridge_handle).await;
            });

            // Likewise the Remote-control host (this machine as a Ghost FTP Agent).
            let host = app.state::<AppState>().agent_host.clone();
            let host_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                host.auto_start_if_enabled(host_handle).await;
            });

            // Restart any folder-sync pairs the user left enabled.
            let foldersync = app.state::<AppState>().foldersync.clone();
            let foldersync_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                foldersync.auto_start_if_enabled(foldersync_handle).await;
            });

            // ghostftp:// deep links. `on_open_url` covers the app-already-running
            // case (Linux always; Windows/Linux via single-instance forwarding).
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                let dl_handle = app.handle().clone();
                app.deep_link().on_open_url(move |event| {
                    deeplink::handle_urls(&dl_handle, event.urls().as_slice());
                });
                // Cold start: the OS may have launched us WITH the URL already.
                if let Ok(Some(urls)) = app.deep_link().get_current() {
                    deeplink::handle_urls(&app.handle().clone(), urls.as_slice());
                }
                // On dev/Linux the scheme must be registered at runtime; on a
                // packaged build the installer does it. Best-effort.
                #[cfg(any(windows, target_os = "linux"))]
                {
                    let _ = app.deep_link().register_all();
                }
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            open_external_url,
            manual_update::check_manual_update,
            native_update::check_signed_update,
            native_update::install_signed_update,
            manual_update::update_recovery_notice,
            commands::list_profiles,
            commands::export_profiles,
            commands::save_profile,
            commands::reorder_profiles,
            commands::update_site_organization,
            commands::duplicate_profile,
            commands::delete_profile,
            commands::ssh_key_defaults,
            commands::generate_ssh_key,
            commands::ssh_public_key_for,
            commands::test_profile_connection,
            commands::diagnose_ftp_connection,
            commands::test_ephemeral_connection,
            commands::connect,
            commands::check_session_health,
            commands::connect_ephemeral,
            commands::disconnect,
            commands::discover_agents,
            commands::agent_public_key,
            commands::pair_agent,
            commands::probe_cloud_storage,
            commands::cloud_oauth_availability,
            commands::cloud_oauth_discard,
            commands::dropbox_authorize,
            commands::onedrive_authorize,
            commands::gdrive_authorize,
            commands::box_authorize,
            commands::dynamics_authorize,
            agent_host::agent_host_status,
            agent_host::agent_host_set_enabled,
            agent_host::agent_host_open_pairing,
            agent_host::agent_host_close_pairing,
            agent_host::agent_host_set_policy,
            agent_host::agent_host_set_peer_permissions,
            agent_host::agent_host_revoke_peer,
            foldersync::foldersync_list,
            foldersync::foldersync_upsert,
            foldersync::foldersync_remove,
            foldersync::foldersync_set_enabled,
            foldersync::foldersync_sync_now,
            virtualfs::virtualfs_supported,
            virtualfs::virtualfs_status,
            virtualfs::virtualfs_free_up_space,
            diskscan::diskscan_start,
            diskscan::diskscan_status,
            diskscan::diskscan_tree,
            diskscan::diskscan_cancel,
            diskscan::diskscan_forget,
            diff::diff_start,
            diff::diff_status,
            diff::diff_result,
            diff::diff_cancel,
            diff::diff_forget,
            dedupe::dedupe_start,
            dedupe::dedupe_status,
            dedupe::dedupe_result,
            dedupe::dedupe_cancel,
            dedupe::dedupe_forget,
            dedupe::dedupe_delete,
            search::search_start,
            search::search_status,
            search::search_result,
            search::search_cancel,
            search::search_forget,
            commands::list_agent_jobs,
            commands::kill_agent_job,
            commands::respond_to_host_prompt,
            commands::respond_to_auth_prompt,
            commands::importer_default_paths,
            commands::import_openssh,
            commands::import_filezilla,
            commands::import_putty,
            commands::save_imported_profiles,
            commands::sync_plan,
            commands::sync_three_way_preview,
            commands::sync_three_way_checkpoint,
            commands::sync_three_way_download_missing,
            commands::sync_execute,
            commands::start_edit,
            commands::stop_edit,
            commands::editor_open_recovery_folder,
            commands::editor_read_text,
            commands::editor_write_draft,
            commands::editor_write_text,
            commands::list_directory,
            commands::capabilities,
            commands::read_file_preview,
            preview::preview_thumbnail,
            commands::open_terminal,
            commands::terminal_write,
            commands::terminal_resize,
            commands::close_terminal,
            commands::snippet_list,
            commands::snippet_save,
            commands::snippet_delete,
            commands::snippet_run,
            commands::start_download,
            commands::start_upload,
            commands::start_directory_download,
            commands::start_directory_upload,
            commands::cancel_transfer,
            commands::list_transfers,
            commands::export_transfer_history,
            commands::transfer_move,
            commands::transfer_pause,
            commands::transfer_resume,
            commands::transfer_retry,
            transfer_scheduler::transfer_schedule_get,
            transfer_scheduler::transfer_schedule_save,
            transfer_scheduler::transfer_schedule_delete,
            commands::transfer_pause_all,
            commands::transfer_resume_all,
            commands::transfer_set_concurrency,
            commands::transfer_set_adaptive_concurrency,
            commands::transfer_set_max_retries,
            commands::transfer_set_throttle,
            commands::transfer_profile_throttle,
            commands::transfer_set_delta_sync,
            commands::transfer_queue_state,
            commands::rename_path,
            commands::delete_path,
            commands::create_directory,
            commands::chmod_path,
            commands::chmod_path_recursive,
            commands::checksum_path,
            commands::duplicate_path,
            commands::start_archive_download,
            commands::bridge_start,
            commands::bridge_stop,
            commands::bridge_set_enabled,
            commands::bridge_status,
            commands::bridge_set_session_access,
            commands::bridge_revoke_all_access,
            commands::bridge_set_policy,
            commands::bridge_set_active_session,
            commands::bridge_register_mcp,
            commands::set_api_key,
            commands::repair_keychain_manifest,
            commands::api_key_status,
            commands::settings_get_all,
            commands::settings_set,
            commands::settings_delete,
            commands::settings_set_all,
            grant::fetch_grant_manifest,
            grant::accept_grant,
            commands::backup_export,
            commands::backup_inspect,
            commands::backup_import,
            commands::respond_to_bridge_approval,
            commands::bridge_activity,
            commands::bridge_clear_activity,
            commands::bridge_list_commands,
            commands::bridge_save_command,
            commands::bridge_delete_command,
            commands::bridge_list_skills,
            commands::bridge_save_skill,
            commands::bridge_delete_skill,
            commands::bridge_approve_skill,
            commands::bridge_run_skill,
            commands::export_agent_log,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod init_script_tests {
    use super::*;

    #[test]
    fn approved_external_urls_are_exact_and_fail_closed() {
        for allowed in [
            "https://update.ghostftp.com/",
            "https://ghostftp.com/hr/support",
            "https://ghostftp.com/hr/contact",
            "https://ghostftp.com/hr/how-to-download",
            "https://ghostftp.com/hr/privacy",
            "https://ghostftp.com/hr/terms",
            "https://mega.nz/cmd",
            "https://proton.me/blog/proton-drive-cli",
        ] {
            let parsed = url::Url::parse(allowed).unwrap();
            assert!(
                parsed.as_str() == allowed && is_approved_external_url(&parsed),
                "expected approved URL: {allowed}"
            );
        }

        for blocked in [
            "http://update.ghostftp.com/",
            "https://update.ghostftp.com.evil.example/",
            "https://update.ghostftp.com/?redirect=https://evil.example/",
            "https://update.ghostftp.com/#redirect",
            "https://update.ghostftp.com:444/",
            "https://update.ghostftp.com/downloads/installer.exe",
            "https://user@update.ghostftp.com/",
            "http://github.com/bren-wp/Ghost-FTP",
            "https://github.com/bren-wp/Ghost-FTP",
            "https://github.com/bren-wp/Ghost-FTP/releases",
            "https://mega.nz/cmd?token=secret",
            "https://mega.nz/cmd/../cmd",
            "https://mega.nz/cmd#account",
            "https://www.mega.nz/cmd",
            "https://mega.nz.evil.example/cmd",
            "https://proton.me/blog/proton-drive-cli?redirect=evil",
            "https://proton.me/blog/proton-drive-cli/",
            "https://login.proton.me/blog/proton-drive-cli",
            "https://ghostftp.com/support/",
            "https://ghostftp.com/hr/support/",
            "https://www.ghostftp.com/hr/support",
            "https://ghostftp.com/hr/unknown",
            "https://ghostftp.com/hr/../hr/support",
            "https://ghostftp.com/hr/%2e%2e/hr/support",
            "https://ghostftp.com/hr//support",
            "https://ghostftp.com:444/hr/support",
            "https://ghostftp.com/hr/support?return=https://evil.example",
            "https://ghostftp.com/hr/privacy#redirect",
            "https://evil.example@ghostftp.com/hr/support",
            "https://ghostftp.com.evil.example/hr/support",
            "https://github.com/bren-wp/Ghost-FTP/issues",
            "https://github.com/bren-wp/Ghost-FTP/releases/latest",
            "https://github.com/bren-wp/Ghost-FTP/releases?token=secret",
            "https://github.com/bren-wp/Ghost-FTP/releases/../issues",
            "https://www.github.com/bren-wp/Ghost-FTP/issues",
            "https://github.com.evil.example/bren-wp/Ghost-FTP",
            "https://evil.example/https://github.com/bren-wp/Ghost-FTP",
            "https://evil.example@github.com/bren-wp/Ghost-FTP/issues",
            "https://github.com:444/bren-wp/Ghost-FTP/issues",
            "https://github.com/bren-wp/Ghost-FTP/issues?redirect=evil",
            "https://github.com/bren-wp/Ghost-FTP/issues#redirect",
            "https://github.com/bren-wp/Ghost-FTP/issues/123",
            "https://github.com/bren-wp/Ghost-FTP/tree/dev/docs",
            "https://github.com/bren-wp/OtherProject",
            "https://github.com/bren-wp/Ghost-FTP/blob/dev/EULA.txt",
            "https://github.com/bren-wp/Ghost-FTP/blob/main/EULA.txt?raw=1",
        ] {
            let parsed = url::Url::parse(blocked).unwrap();
            assert!(
                parsed.as_str() != blocked || !is_approved_external_url(&parsed),
                "expected blocked URL: {blocked}"
            );
        }
    }

    #[test]
    fn injects_theme_and_snapshot() {
        let db = db::Db::open_in_memory().unwrap();
        db.settings_set("appTheme", "\"nord\"").unwrap();
        db.settings_set("terminalFontSize", "15").unwrap();
        let script = build_settings_init_script(&db);
        assert!(script.contains("window.__GHOSTFTP_SETTINGS__"));
        assert!(script.contains("setAttribute('data-theme'"));
        assert!(script.contains("\"appTheme\":\"nord\""));
        assert!(script.contains("\"terminalFontSize\":15"));
    }

    #[test]
    fn native_execution_receipts_are_not_injected_into_webview_settings() {
        let db = db::Db::open_in_memory().unwrap();
        let receipt = format!("{}private-id", transfer_scheduler::EXECUTION_KEY_PREFIX);
        for key in [
            receipt.as_str(),
            transfer_scheduler::KEY,
            manual_update::UPDATE_ATTEMPT_KEY,
        ] {
            db.settings_set(key, "\"native-only\"").unwrap();
        }
        db.settings_set("appTheme", "\"light\"").unwrap();
        let script = build_settings_init_script(&db);
        assert!(!script.contains(&receipt));
        assert!(!script.contains(transfer_scheduler::KEY));
        assert!(!script.contains(manual_update::UPDATE_ATTEMPT_KEY));
        assert!(!script.contains("native-only"));
        assert!(script.contains("\"appTheme\":\"light\""));
        assert!(db.settings_get(&receipt).unwrap().is_some());
    }

    #[test]
    fn native_startup_background_matches_saved_theme() {
        assert_eq!(
            startup_background_color(Some("dark")),
            tauri::webview::Color(4, 17, 30, 255)
        );
        assert_eq!(
            startup_background_color(Some("light")),
            tauri::webview::Color(250, 250, 252, 255)
        );
        assert_eq!(
            startup_background_color(Some("ghost-ice")),
            tauri::webview::Color(246, 248, 250, 255)
        );
        assert_eq!(
            startup_background_color(Some("invalid")),
            tauri::webview::Color(4, 17, 30, 255)
        );
    }

    #[test]
    fn defaults_theme_to_dark_on_empty_db() {
        let db = db::Db::open_in_memory().unwrap();
        let script = build_settings_init_script(&db);
        assert!(script.contains("\"appTheme\":\"dark\""));
    }

    #[test]
    fn skips_corrupt_rows_without_breaking() {
        let db = db::Db::open_in_memory().unwrap();
        // A value that isn't valid JSON must be dropped, not emitted raw (which
        // would break the whole object literal and leave the window unthemed).
        db.settings_set("appTheme", "\"dracula\"").unwrap();
        db.settings_set("broken", "not json").unwrap();
        let script = build_settings_init_script(&db);
        assert!(script.contains("\"appTheme\":\"dracula\""));
        assert!(!script.contains("not json"));
    }
}
