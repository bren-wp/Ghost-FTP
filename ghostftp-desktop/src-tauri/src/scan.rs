//! Shared scan engine — the one place that walks a [`RemoteFs`] tree
//! (see `docs/plans/3_scan-index-foundation.md`).
//!
//! Extracted from `sync.rs::walk`. Folder-sync's reconciler, disk usage
//! (Plan 4), diff (Plan 6), and search (Plan 7) all call **this** instead of
//! rolling their own recursion. Latency — not CPU — dominates on SFTP/FTP, so
//! the generic walk lists many directories concurrently (bounded) rather than
//! one round-trip at a time.
//!
//! Two protocol fast paths named in the plan (an exec `du`/`find` for
//! SSH/agent, and an object-store flat listing for S3/Azure) will land with
//! their first consumer (Plan 4). The generic walk here always works and is the
//! fallback for all of them; the strategy hook is the [`ScanOptions`] the caller
//! passes.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::Result;
use futures::stream::{FuturesUnordered, StreamExt};

use crate::remotefs::{DirEntry, FileKind, RemoteFs};

/// Default in-flight `list_dir` fan-out. High enough to hide per-request latency
/// on SFTP/FTP, low enough not to swamp a server with parallel connections.
pub const DEFAULT_CONCURRENCY: usize = 16;
const MAX_STRICT_ENTRIES: usize = 200_000;
const MAX_STRICT_PATH_BYTES: usize = 64 * 1024 * 1024;

/// A cheap, cloneable cooperative-cancel flag. Mirrors the abort handles the
/// `TransferManager` / `agent_host` use, without pulling in a runtime dep.
#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Progress emitted after each directory listing completes. Consumers (Plan 4's
/// disk-usage tab) turn this into `scan://…` events; the sync poller ignores it.
#[derive(Debug, Clone, Copy)]
pub struct ScanProgress {
    pub dirs_scanned: usize,
    pub files_found: usize,
    /// Running total of every file byte seen so far. Disk usage (Plan 4) shows
    /// this live ("1.2 GB found"); the sync poller ignores it.
    pub bytes_found: u64,
}

/// One file discovered by the walk. `modified` is normalised to `0` when the
/// backend didn't report an mtime (matching the old `sync.rs` walk). `etag` is
/// the backend's opaque change token when it has one (object stores).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanEntry {
    pub absolute: String,
    pub size: u64,
    pub modified: i64,
    pub etag: Option<String>,
}

/// A flattened file tree keyed by relative path (POSIX `/`) from the scan root.
/// Strict synchronization scans also retain directory identities, including
/// empty directories, to detect incompatible path types before any writes.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScanTree {
    pub files: BTreeMap<String, ScanEntry>,
    pub directories: BTreeSet<String>,
}

/// Knobs for a walk. `Default` is what the sync poller wants: full concurrency,
/// never cancelled.
#[derive(Clone)]
pub struct ScanOptions {
    pub concurrency: usize,
    pub cancel: CancelToken,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            concurrency: DEFAULT_CONCURRENCY,
            cancel: CancelToken::new(),
        }
    }
}

/// Convenience wrapper for the common case (default options, no progress).
pub async fn walk_tree(fs: &dyn RemoteFs, root: &str) -> Result<ScanTree> {
    walk(fs, root, &ScanOptions::default(), |_| {}).await
}

/// Strict scan for synchronization. Never treat an unreadable source or
/// destination subfolder as an empty folder — Mirror could interpret missing
/// entries as deletion instructions and remove unrelated files.
pub async fn walk_tree_strict(fs: &dyn RemoteFs, root: &str) -> Result<ScanTree> {
    walk_impl(fs, root, &ScanOptions::default(), |_| {}, true).await
}

/// Bounded-concurrency scan for search/size display. This legacy mode skips
/// unreadable directories; it must not be used for destructive synchronization.
pub async fn walk<F: FnMut(ScanProgress)>(
    fs: &dyn RemoteFs,
    root: &str,
    opts: &ScanOptions,
    on_progress: F,
) -> Result<ScanTree> {
    walk_impl(fs, root, opts, on_progress, false).await
}

async fn walk_impl<F: FnMut(ScanProgress)>(
    fs: &dyn RemoteFs,
    root: &str,
    opts: &ScanOptions,
    mut on_progress: F,
    strict: bool,
) -> Result<ScanTree> {
    let normalized_root = root.trim_end_matches('/').to_string();
    let mut strict_entries = HashSet::new();
    let mut strict_path_bytes = 0usize;
    let limit = opts.concurrency.max(1);

    let mut tree = ScanTree::default();
    let mut queue: VecDeque<String> = VecDeque::new();
    queue.push_back(root.to_string());
    let mut inflight = FuturesUnordered::new();
    let mut dirs_scanned = 0usize;
    let mut bytes_found = 0u64;

    loop {
        if opts.cancel.is_cancelled() {
            anyhow::ensure!(!strict, "sync scan was canceled before completion");
            break;
        }
        // Keep the pipeline full: top up in-flight listings from the queue.
        while inflight.len() < limit {
            match queue.pop_front() {
                Some(dir) => inflight.push(async move {
                    let res = fs.list_dir(&dir).await;
                    (dir, res)
                }),
                None => break,
            }
        }
        // Empty queue *and* nothing in flight ⇒ the tree is fully walked.
        let Some((dir, res)) = inflight.next().await else {
            break;
        };
        dirs_scanned += 1;
        match res {
            Ok(entries) => {
                for entry in entries {
                    let strict_relative = if strict {
                        let relative = strict_relative_child(root, &dir, &entry)?;
                        anyhow::ensure!(
                            strict_entries.len() < MAX_STRICT_ENTRIES,
                            "sync inventory exceeds the entry limit"
                        );
                        strict_path_bytes = strict_path_bytes
                            .checked_add(relative.len() + entry.path.len())
                            .ok_or_else(|| {
                                anyhow::anyhow!("sync inventory path budget overflow")
                            })?;
                        anyhow::ensure!(
                            strict_path_bytes <= MAX_STRICT_PATH_BYTES,
                            "sync inventory exceeds the path budget"
                        );
                        anyhow::ensure!(
                            strict_entries.insert(relative.clone()),
                            "sync scan refused duplicate directory entry"
                        );
                        anyhow::ensure!(
                            matches!(entry.kind, FileKind::File | FileKind::Directory),
                            "sync scan refused an unsupported link or special file"
                        );
                        Some(relative)
                    } else {
                        None
                    };
                    match entry.kind {
                        FileKind::Directory => {
                            if let Some(relative) = strict_relative {
                                tree.directories.insert(relative);
                            }
                            queue.push_back(entry.path.clone());
                        }
                        FileKind::File => {
                            bytes_found = bytes_found.saturating_add(entry.size);
                            let rel = strict_relative
                                .unwrap_or_else(|| relative_of(&normalized_root, &entry.path));
                            tree.files.insert(
                                rel,
                                ScanEntry {
                                    absolute: entry.path.clone(),
                                    size: entry.size,
                                    modified: entry.modified.unwrap_or(0),
                                    etag: entry.etag.clone(),
                                },
                            );
                        }
                        _ => {} // skip symlinks/other — don't chase cycles
                    }
                }
            }
            Err(error) if strict => {
                anyhow::bail!("sync scan refused unreadable directory {dir}: {error:#}");
            }
            Err(_) => {} // legacy display scan tolerates unreadable folders
        }
        on_progress(ScanProgress {
            dirs_scanned,
            files_found: tree.files.len(),
            bytes_found,
        });
    }

    Ok(tree)
}

// A destructive sync must not accept an adapter entry outside its requested
// directory, a traversing name, or two names collapsing into the same path.
// Backslashes in entry names are ambiguous across Windows and POSIX, so fail
// closed rather than converting them into directory separators.
pub(crate) fn strict_relative_child(root: &str, parent: &str, entry: &DirEntry) -> Result<String> {
    anyhow::ensure!(
        !entry.name.is_empty()
            && !matches!(entry.name.as_str(), "." | "..")
            && !entry.name.contains(['/', '\\', '\0', '\r', '\n']),
        "sync scan refused an ambiguous entry name"
    );
    let parent = parent.replace('\\', "/");
    let path = entry.path.replace('\\', "/");
    let expected = format!("{}/{}", parent.trim_end_matches('/'), entry.name);
    anyhow::ensure!(
        path == expected,
        "sync scan refused an entry outside its requested directory"
    );
    let root = root.replace('\\', "/");
    let prefix = format!("{}/", root.trim_end_matches('/'));
    let relative = path
        .strip_prefix(&prefix)
        .ok_or_else(|| anyhow::anyhow!("sync scan refused an entry outside its root"))?;
    anyhow::ensure!(
        !relative.is_empty()
            && relative
                .split('/')
                .all(|part| !part.is_empty() && !matches!(part, "." | "..")),
        "sync scan refused an invalid relative path"
    );
    Ok(relative.to_string())
}

/// The path of `full` relative to `root`, POSIX-normalised. Shared with `sync.rs`.
pub fn relative_of(root: &str, full: &str) -> String {
    let stripped = full.strip_prefix(root).unwrap_or(full);
    stripped.trim_start_matches(['/', '\\']).replace('\\', "/")
}

#[cfg(test)]
mod strict_sync_scan_tests {
    use super::*;
    use crate::remotefs::local::LocalFs;

    fn file(name: &str, path: &str) -> DirEntry {
        DirEntry {
            name: name.into(),
            path: path.into(),
            kind: FileKind::File,
            size: 1,
            modified: Some(1),
            mode: None,
            etag: None,
        }
    }

    #[test]
    fn inventory_equality_includes_path_size_time_revision_and_directories() {
        let mut baseline = ScanTree::default();
        baseline.files.insert(
            "file.txt".into(),
            ScanEntry {
                absolute: "/root/file.txt".into(),
                size: 12,
                modified: 100,
                etag: Some("revision-a".into()),
            },
        );
        assert_eq!(baseline, baseline.clone());

        let mut changed = baseline.clone();
        changed.files.get_mut("file.txt").unwrap().etag = Some("revision-b".into());
        assert_ne!(baseline, changed);
        let mut changed = baseline.clone();
        changed.files.get_mut("file.txt").unwrap().absolute = "/other/file.txt".into();
        assert_ne!(baseline, changed);
        let mut changed = baseline.clone();
        changed.files.get_mut("file.txt").unwrap().size = 13;
        assert_ne!(baseline, changed);
        let mut changed = baseline.clone();
        changed.files.get_mut("file.txt").unwrap().modified = 101;
        assert_ne!(baseline, changed);
        let mut changed = baseline.clone();
        changed.directories.insert("empty".into());
        assert_ne!(baseline, changed);
        let mut changed = baseline.clone();
        changed.files.clear();
        assert_ne!(baseline, changed);
    }

    #[test]
    fn strict_child_rejects_outside_paths_and_ambiguous_names() {
        for entry in [
            file("x", "/srv-other/x"),
            file("x", "/srv/sub/x"),
            file("x", "/srv/../x"),
            file("../x", "/srv/../x"),
            file("a\\b", "/srv/a\\b"),
            file("a/b", "/srv/a/b"),
            file("x", "/srv/different"),
        ] {
            assert!(strict_relative_child("/srv", "/srv", &entry).is_err());
        }
        assert_eq!(
            strict_relative_child("/srv", "/srv/sub", &file("x", "/srv/sub/x")).unwrap(),
            "sub/x"
        );
        assert_eq!(
            strict_relative_child("/", "/", &file("x", "/x")).unwrap(),
            "x"
        );
        assert_eq!(
            strict_relative_child("C:\\data", "C:\\data\\sub", &file("x", "C:\\data\\sub\\x"),)
                .unwrap(),
            "sub/x"
        );
    }

    struct DuplicateListing;

    #[async_trait::async_trait]
    impl RemoteFs for DuplicateListing {
        async fn list_dir(&self, _path: &str) -> Result<Vec<DirEntry>> {
            Ok(vec![file("x", "/srv/x"), file("x", "/srv/x")])
        }

        async fn rename(&self, _from: &str, _to: &str) -> Result<()> {
            anyhow::bail!("read-only test fixture")
        }

        async fn delete(&self, _path: &str, _recursive: bool) -> Result<()> {
            anyhow::bail!("read-only test fixture")
        }

        async fn create_dir(&self, _path: &str) -> Result<()> {
            anyhow::bail!("read-only test fixture")
        }

        async fn chmod(&self, _path: &str, _mode: u32) -> Result<()> {
            anyhow::bail!("read-only test fixture")
        }

        fn capabilities(&self) -> crate::remotefs::Capabilities {
            LocalFs.capabilities()
        }
    }

    #[tokio::test]
    async fn strict_scan_never_silently_overwrites_duplicate_inventory_entries() {
        let error = walk_tree_strict(&DuplicateListing, "/srv")
            .await
            .unwrap_err();
        assert!(error.to_string().contains("duplicate"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn strict_scan_refuses_links_instead_of_treating_them_as_missing_files() {
        let root =
            std::env::temp_dir().join(format!("ghostftp-link-scan-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("target"), b"keep").unwrap();
        std::os::unix::fs::symlink("target", root.join("link")).unwrap();
        let error = walk_tree_strict(&LocalFs, root.to_str().unwrap())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("unsupported link"));
        assert_eq!(std::fs::read(root.join("target")).unwrap(), b"keep");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn missing_source_folder_never_appears_empty_to_sync() {
        let path =
            std::env::temp_dir().join(format!("ghostftp-strict-scan-{}", uuid::Uuid::new_v4()));
        let path = path.to_str().unwrap();
        let fs = LocalFs;
        let err = walk_tree_strict(&fs, path).await.unwrap_err();
        assert!(err.to_string().contains("unreadable directory"));
        // Retain permissive behavior ONLY for non-destructive display scans.
        assert!(walk_tree(&fs, path).await.unwrap().files.is_empty());
    }
}
