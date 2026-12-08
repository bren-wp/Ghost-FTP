pub mod three_way;

use crate::remotefs::{FileKind, RemoteFs};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Direction of a one-way sync. Bidirectional is intentionally out of scope —
/// it needs conflict resolution UI that's a project of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncDirection {
    LocalToRemote,
    RemoteToLocal,
}

/// How aggressive the sync is. Additive only copies missing/newer files;
/// Mirror also deletes files on the destination that don't exist on the
/// source. We default to Additive in the UI since Mirror is destructive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncStrategy {
    Additive,
    Mirror,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncReason {
    Missing,     // not present on destination
    Newer,       // source mtime > destination mtime
    SizeChanged, // same name but bytes differ
    Edited,      // same size, but the sync_state index says the source changed
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncFile {
    pub relative: String,
    pub source_path: String,
    pub destination_path: String,
    pub size: u64,
    pub reason: SyncReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDelete {
    pub relative: String,
    pub path: String,
    pub kind: FileKind,
    pub size: u64,
    #[serde(default)]
    pub modified: i64,
    #[serde(default)]
    pub etag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPlan {
    pub direction: SyncDirection,
    pub strategy: SyncStrategy,
    pub local_root: String,
    pub remote_root: String,
    pub copies: Vec<SyncFile>,
    pub deletes: Vec<SyncDelete>,
    pub total_bytes: u64,
    #[serde(default)]
    pub inventory_fingerprint: String,
    #[serde(default)]
    pub preview_session_id: Option<String>,
}

fn join(base: &str, rel: &str) -> String {
    // Preserve the absolute POSIX root instead of silently turning it into
    // a path relative to the server's working directory.
    let absolute_posix = base.starts_with('/');
    let base = base.trim_end_matches('/').trim_end_matches('\\');
    if base.is_empty() {
        return if absolute_posix {
            format!("/{rel}")
        } else {
            rel.to_string()
        };
    }
    // For local Windows paths, mirror the backslash separator. Everywhere
    // else POSIX `/` is fine.
    if base.len() >= 2 && base.as_bytes()[1] == b':' {
        format!("{base}\\{}", rel.replace('/', "\\"))
    } else {
        format!("{base}/{rel}")
    }
}

/// Stateless one-shot diff (size + mtime), used by the manual Sync dialog.
/// No persistent memory — a same-size in-place edit whose mtime the
/// destination doesn't reflect can be missed. Folder-sync uses [`plan_indexed`]
/// to close that gap.
pub async fn plan(
    local_fs: &dyn RemoteFs,
    remote_fs: &dyn RemoteFs,
    local_root: &str,
    remote_root: &str,
    direction: SyncDirection,
    strategy: SyncStrategy,
) -> Result<SyncPlan> {
    let (plan, _source_tree) = plan_indexed(
        local_fs,
        remote_fs,
        local_root,
        remote_root,
        direction,
        strategy,
        None,
        crate::remotefs::ChangeSignal::MtimeSize,
    )
    .await?;
    Ok(plan)
}

/// Diff with an optional `sync_state` index (the folder-sync path). When a file
/// looks up-to-date by the live size/mtime comparison, the index is consulted:
/// if the *current* source signal differs from what was recorded at last sync,
/// the file is re-copied as [`SyncReason::Edited`] — this catches same-size edits
/// the stateless diff misses. Returns the plan plus the walked **source** tree so
/// the caller can snapshot it back into the index without a second walk.
// The planner deliberately receives both roots, direction, strategy and index metadata explicitly.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn plan_indexed(
    local_fs: &dyn RemoteFs,
    remote_fs: &dyn RemoteFs,
    local_root: &str,
    remote_root: &str,
    direction: SyncDirection,
    strategy: SyncStrategy,
    index: Option<&std::collections::HashMap<String, crate::db::SyncStateRow>>,
    source_signal: crate::remotefs::ChangeSignal,
) -> Result<(SyncPlan, crate::scan::ScanTree)> {
    // A partial directory scan is not authoritative enough to drive a sync
    // plan. In Mirror mode, silently skipping an unreadable subdirectory
    // would incorrectly schedule its destination files for deletion.
    let local_tree = crate::scan::walk_tree_strict(local_fs, local_root).await?;
    let remote_tree = crate::scan::walk_tree_strict(remote_fs, remote_root).await?;
    // Refuse conflicting path types before scheduling copies or Mirror deletes.
    // A destination file may otherwise be deleted just because the source
    // contains an empty directory at the same path.
    for (files, directories) in [(&local_tree, &remote_tree), (&remote_tree, &local_tree)] {
        for path in files.files.keys() {
            anyhow::ensure!(
                !directories.directories.contains(path),
                "Sync file/directory conflict at {path}; resolve it before syncing"
            );
        }
    }
    let inventory_fingerprint = inventory_fingerprint(&local_tree, &remote_tree)?;

    // Borrow both trees only for the diff, then move the source tree out to hand
    // back to the caller (moving while `source`/`dest` still borrow would fail).
    let (copies, deletes, total_bytes) = {
        let (source, dest, dest_root) = match direction {
            SyncDirection::LocalToRemote => (&local_tree, &remote_tree, remote_root),
            SyncDirection::RemoteToLocal => (&remote_tree, &local_tree, local_root),
        };

        let mut copies: Vec<SyncFile> = Vec::new();
        let mut total_bytes: u64 = 0;
        for (rel, src) in &source.files {
            let reason = match dest.files.get(rel) {
                None => Some(SyncReason::Missing),
                Some(d) if src.size != d.size => Some(SyncReason::SizeChanged),
                Some(d) if src.modified > d.modified && src.modified > 0 && d.modified > 0 => {
                    Some(SyncReason::Newer)
                }
                // Live diff says up-to-date. Ask the index whether the source has
                // changed since we last synced this file (same-size edit).
                Some(_) => index
                    .and_then(|ix| ix.get(rel))
                    .filter(|row| source_changed(source_signal, src, row))
                    .map(|_| SyncReason::Edited),
            };
            if let Some(reason) = reason {
                total_bytes = total_bytes.saturating_add(src.size);
                copies.push(SyncFile {
                    relative: rel.clone(),
                    source_path: src.absolute.clone(),
                    destination_path: join(dest_root, rel),
                    size: src.size,
                    reason,
                });
            }
        }

        let mut deletes: Vec<SyncDelete> = Vec::new();
        if matches!(strategy, SyncStrategy::Mirror) {
            for (rel, d) in &dest.files {
                if !source.files.contains_key(rel) {
                    deletes.push(SyncDelete {
                        relative: rel.clone(),
                        path: d.absolute.clone(),
                        kind: FileKind::File,
                        size: d.size,
                        modified: d.modified,
                        etag: d.etag.clone(),
                    });
                }
            }
        }
        (copies, deletes, total_bytes)
    };

    let source_tree = match direction {
        SyncDirection::LocalToRemote => local_tree,
        SyncDirection::RemoteToLocal => remote_tree,
    };

    Ok((
        SyncPlan {
            direction,
            strategy,
            local_root: local_root.to_string(),
            remote_root: remote_root.to_string(),
            copies,
            deletes,
            total_bytes,
            inventory_fingerprint,
            preview_session_id: None,
        },
        source_tree,
    ))
}

// Bind the reviewed operation list to both observed inventories. This is a
// freshness signal, not a content hash or an authentication token.
fn inventory_fingerprint(
    local: &crate::scan::ScanTree,
    remote: &crate::scan::ScanTree,
) -> Result<String> {
    let mut digest = Sha256::new();
    for tree in [local, remote] {
        // Include directory identity so a reviewed dry-run becomes stale even
        // when an empty directory is created, removed, or renamed.
        digest.update((tree.directories.len() as u64).to_le_bytes());
        for relative in &tree.directories {
            digest.update((relative.len() as u64).to_le_bytes());
            digest.update(relative.as_bytes());
        }
        digest.update((tree.files.len() as u64).to_le_bytes());
        for (relative, entry) in &tree.files {
            let encoded = serde_json::to_vec(&(
                relative,
                &entry.absolute,
                entry.size,
                entry.modified,
                &entry.etag,
            ))?;
            digest.update((encoded.len() as u64).to_le_bytes());
            digest.update(encoded);
        }
    }
    Ok(format!("{:x}", digest.finalize()))
}

pub(crate) async fn validate_manual_preview(
    local_fs: &dyn RemoteFs,
    remote_fs: &dyn RemoteFs,
    session_id: &str,
    reviewed: &SyncPlan,
) -> Result<SyncPlan> {
    anyhow::ensure!(
        reviewed.preview_session_id.as_deref() == Some(session_id),
        "The sync connection changed; create a new preview"
    );
    let mut current = plan(
        local_fs,
        remote_fs,
        &reviewed.local_root,
        &reviewed.remote_root,
        reviewed.direction,
        reviewed.strategy,
    )
    .await?;
    current.preview_session_id = Some(session_id.into());
    anyhow::ensure!(
        &current == reviewed,
        "The sync inventory or operation list changed; create a new preview"
    );
    Ok(current)
}

// Revalidate all selected deletes after the copies finish. Folder sync may
// have excluded some candidates; never expand its selected delete set.
pub(crate) async fn validate_pending_deletes(
    local_fs: &dyn RemoteFs,
    remote_fs: &dyn RemoteFs,
    local_root: &str,
    remote_root: &str,
    direction: SyncDirection,
    deletes: &[SyncDelete],
) -> Result<()> {
    let current = plan(
        local_fs,
        remote_fs,
        local_root,
        remote_root,
        direction,
        SyncStrategy::Mirror,
    )
    .await?;
    let by_relative: std::collections::BTreeMap<_, _> = current
        .deletes
        .iter()
        .map(|entry| (&entry.relative, entry))
        .collect();
    for entry in deletes {
        anyhow::ensure!(
            by_relative.get(&entry.relative) == Some(&entry),
            "A pending sync deletion changed; review a new plan"
        );
    }
    Ok(())
}

/// True when the current source entry differs from what the index recorded at
/// last sync. For ETag backends this compares the opaque token (falling back to
/// size+mtime when either side lacks one); otherwise it's size+mtime.
fn source_changed(
    signal: crate::remotefs::ChangeSignal,
    cur: &crate::scan::ScanEntry,
    row: &crate::db::SyncStateRow,
) -> bool {
    use crate::remotefs::ChangeSignal;
    match signal {
        ChangeSignal::Etag => match (&cur.etag, &row.remote_signal) {
            (Some(a), Some(b)) => a != b || cur.size != row.size,
            // Missing a token on either side → fall back to size+mtime.
            _ => cur.size != row.size || cur.modified != row.mtime,
        },
        ChangeSignal::MtimeSize | ChangeSignal::Hash => {
            cur.size != row.size || cur.modified != row.mtime
        }
    }
}

#[cfg(test)]
mod index_tests {
    use super::*;
    use crate::db::Db;
    use crate::remotefs::{local::LocalFs, ChangeSignal};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, UNIX_EPOCH};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    #[test]
    fn sync_destination_retains_absolute_root_and_relative_paths() {
        assert_eq!(join("/", "nested/file.txt"), "/nested/file.txt");
        assert_eq!(join("/srv/", "file.txt"), "/srv/file.txt");
        assert_eq!(join(".", "file.txt"), "./file.txt");
        assert_eq!(join("", "file.txt"), "file.txt");
        assert_eq!(join("C:\\", "nested/file.txt"), "C:\\nested\\file.txt");
    }

    fn scratch(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut d = std::env::temp_dir();
        d.push(format!(
            "ghostftp_idx_test_{}_{tag}_{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Pin a file's mtime so the diff is deterministic (no sleeps). Requires
    /// write access to the handle, which is why we reopen it writable.
    fn set_mtime(p: &Path, secs: u64) {
        let f = std::fs::OpenOptions::new().write(true).open(p).unwrap();
        f.set_modified(UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }

    async fn plan_stateless(src: &Path, dst: &Path) -> SyncPlan {
        let fs = LocalFs;
        plan(
            &fs,
            &fs,
            src.to_str().unwrap(),
            dst.to_str().unwrap(),
            SyncDirection::LocalToRemote,
            SyncStrategy::Additive,
        )
        .await
        .unwrap()
    }

    async fn plan_with(
        src: &Path,
        dst: &Path,
        index: &std::collections::HashMap<String, crate::db::SyncStateRow>,
    ) -> (SyncPlan, crate::scan::ScanTree) {
        let fs = LocalFs;
        plan_indexed(
            &fs,
            &fs,
            src.to_str().unwrap(),
            dst.to_str().unwrap(),
            SyncDirection::LocalToRemote,
            SyncStrategy::Additive,
            Some(index),
            ChangeSignal::MtimeSize,
        )
        .await
        .unwrap()
    }

    // The payoff, exercised end-to-end against a real SQLite Db and real files:
    // a same-size in-place edit that the stateless size+mtime diff misses (because
    // the destination's mtime is newer than the source's — the object-store
    // upload-time quirk), that the sync_state index catches, and that a seeded
    // index then declines to re-upload on the next pass (resume).
    #[test]
    fn index_catches_same_size_edit_and_resume_is_a_noop() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let src = scratch("src");
            let dst = scratch("dst");
            let base = 1_000_000u64;

            // Both sides hold the same 5-byte file; the destination's mtime is
            // *newer* than the source's, so "src newer than dst" never fires.
            std::fs::write(src.join("a.txt"), "hello").unwrap();
            std::fs::write(dst.join("a.txt"), "hello").unwrap();
            set_mtime(&dst.join("a.txt"), base + 100);
            set_mtime(&src.join("a.txt"), base); // original source state

            let db = Db::open_in_memory().unwrap();
            db.upsert_sync_state("pair1", "a.txt", 5, base as i64, None, 0)
                .unwrap();

            // Edit in place: same byte count, mtime bumped but still < dest's.
            std::fs::write(src.join("a.txt"), "world").unwrap();
            set_mtime(&src.join("a.txt"), base + 1);

            // 1) Stateless diff misses it — proves the gap the index closes.
            let stateless = plan_stateless(&src, &dst).await;
            assert!(
                stateless.copies.is_empty(),
                "stateless size+mtime diff should miss a same-size edit under a newer dest mtime"
            );

            // 2) Index-aware diff catches it as an Edited copy.
            let index = db.load_sync_state("pair1").unwrap();
            let (indexed, source_tree) = plan_with(&src, &dst, &index).await;
            assert_eq!(indexed.copies.len(), 1, "index should flag the edit");
            assert_eq!(indexed.copies[0].relative, "a.txt");
            assert!(matches!(indexed.copies[0].reason, SyncReason::Edited));

            // 3) Snapshot the source back into the DB (what a real reconcile does)
            //    and re-plan: the index now matches reality → no re-upload (resume).
            for (rel, e) in &source_tree.files {
                db.upsert_sync_state("pair1", rel, e.size, e.modified, e.etag.as_deref(), 1)
                    .unwrap();
            }
            let index2 = db.load_sync_state("pair1").unwrap();
            let (resumed, _) = plan_with(&src, &dst, &index2).await;
            assert!(
                resumed.copies.is_empty(),
                "a seeded, up-to-date index must not re-upload unchanged files"
            );

            let _ = std::fs::remove_dir_all(&src);
            let _ = std::fs::remove_dir_all(&dst);
        });
    }

    #[tokio::test]
    async fn repeated_sync_plans_only_missing_and_changed_files() {
        let src = scratch("incremental-src");
        let dst = scratch("incremental-dst");
        let db = Db::open_in_memory().unwrap();
        let base = 1_000_000u64;
        for (name, data) in [
            ("unchanged.txt", "same"),
            ("changed.txt", "old"),
            ("missing.txt", "new"),
        ] {
            std::fs::write(src.join(name), data).unwrap();
            set_mtime(&src.join(name), base);
            db.upsert_sync_state("pair1", name, data.len() as u64, base as i64, None, 0)
                .unwrap();
        }
        for (name, data) in [("unchanged.txt", "same"), ("changed.txt", "old")] {
            std::fs::write(dst.join(name), data).unwrap();
            set_mtime(&dst.join(name), base + 100);
        }
        std::fs::write(src.join("changed.txt"), "new").unwrap();
        set_mtime(&src.join("changed.txt"), base + 1);
        let index = db.load_sync_state("pair1").unwrap();
        let (plan, _) = plan_with(&src, &dst, &index).await;
        assert_eq!(plan.copies.len(), 2);
        assert_eq!(plan.total_bytes, 6);
        assert!(plan.deletes.is_empty());
        assert!(plan.copies.iter().any(|file| {
            file.relative == "missing.txt" && matches!(file.reason, SyncReason::Missing)
        }));
        assert!(plan.copies.iter().any(|file| {
            file.relative == "changed.txt" && matches!(file.reason, SyncReason::Edited)
        }));
        std::fs::remove_dir_all(&src).unwrap();
        std::fs::remove_dir_all(&dst).unwrap();
    }

    #[tokio::test]
    async fn manual_preview_rejects_changed_inventory_and_modified_operations() {
        let src = scratch("preview-src");
        let dst = scratch("preview-dst");
        let fs = LocalFs;
        std::fs::write(src.join("source.txt"), "hello").unwrap();
        std::fs::write(dst.join("old.txt"), "old").unwrap();
        let mut reviewed = plan(
            &fs,
            &fs,
            src.to_str().unwrap(),
            dst.to_str().unwrap(),
            SyncDirection::LocalToRemote,
            SyncStrategy::Mirror,
        )
        .await
        .unwrap();
        reviewed.preview_session_id = Some("session-a".into());
        assert!(validate_manual_preview(&fs, &fs, "session-a", &reviewed)
            .await
            .is_ok());
        assert!(validate_manual_preview(&fs, &fs, "session-b", &reviewed)
            .await
            .is_err());

        let mut modified = reviewed.clone();
        modified.deletes[0].path = dst.join("unreviewed.txt").to_string_lossy().into_owned();
        assert!(validate_manual_preview(&fs, &fs, "session-a", &modified)
            .await
            .is_err());

        // The operation list still has the same path and size, but the
        // destination's observed modification time is different.
        let prior = std::fs::metadata(dst.join("old.txt")).unwrap();
        let seconds = prior
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        set_mtime(&dst.join("old.txt"), seconds.saturating_sub(10));
        assert!(validate_manual_preview(&fs, &fs, "session-a", &reviewed)
            .await
            .is_err());
        assert!(validate_pending_deletes(
            &fs,
            &fs,
            &reviewed.local_root,
            &reviewed.remote_root,
            reviewed.direction,
            &reviewed.deletes,
        )
        .await
        .is_err());
        assert_eq!(std::fs::read(dst.join("old.txt")).unwrap(), b"old");
        std::fs::remove_dir_all(&src).unwrap();
        std::fs::remove_dir_all(&dst).unwrap();
    }

    #[tokio::test]
    async fn sync_refuses_file_directory_collisions_in_both_directions() {
        let local = scratch("type-local");
        let remote = scratch("type-remote");
        let fs = LocalFs;
        std::fs::create_dir(local.join("collision")).unwrap();
        std::fs::write(remote.join("collision"), b"preserve me").unwrap();
        for direction in [SyncDirection::LocalToRemote, SyncDirection::RemoteToLocal] {
            for strategy in [SyncStrategy::Additive, SyncStrategy::Mirror] {
                let error = plan(
                    &fs,
                    &fs,
                    local.to_str().unwrap(),
                    remote.to_str().unwrap(),
                    direction,
                    strategy,
                )
                .await
                .unwrap_err();
                assert!(error.to_string().contains("file/directory conflict"));
                assert_eq!(
                    std::fs::read(remote.join("collision")).unwrap(),
                    b"preserve me"
                );
                assert!(local.join("collision").is_dir());
            }
        }
        std::fs::remove_dir_all(local).unwrap();
        std::fs::remove_dir_all(remote).unwrap();
    }

    #[tokio::test]
    async fn manual_preview_rejects_empty_directory_inventory_changes() {
        let local = scratch("empty-dir-local");
        let remote = scratch("empty-dir-remote");
        let fs = LocalFs;
        let mut reviewed = plan_stateless(&local, &remote).await;
        reviewed.preview_session_id = Some("session-a".into());
        std::fs::create_dir(remote.join("new-empty-dir")).unwrap();
        assert!(validate_manual_preview(&fs, &fs, "session-a", &reviewed)
            .await
            .is_err());
        std::fs::remove_dir_all(local).unwrap();
        std::fs::remove_dir_all(remote).unwrap();
    }

    // ETag backends compare the opaque token, not mtime: same size, same mtime,
    // different ETag ⇒ changed.
    #[test]
    fn etag_signal_detects_token_change() {
        let cur = crate::scan::ScanEntry {
            absolute: "/x".into(),
            size: 10,
            modified: 42,
            etag: Some("etag-B".into()),
        };
        let row = crate::db::SyncStateRow {
            size: 10,
            mtime: 42,
            remote_signal: Some("etag-A".into()),
            last_synced_ms: 0,
        };
        assert!(source_changed(ChangeSignal::Etag, &cur, &row));

        // Same token ⇒ unchanged, even if mtime drifted.
        let row_same = crate::db::SyncStateRow {
            remote_signal: Some("etag-B".into()),
            mtime: 999,
            ..row
        };
        assert!(!source_changed(ChangeSignal::Etag, &cur, &row_same));
        let row_wrong_size = crate::db::SyncStateRow {
            size: 11,
            ..row_same
        };
        assert!(source_changed(ChangeSignal::Etag, &cur, &row_wrong_size));
    }
}
