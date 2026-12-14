//! Content-based three-way comparison and durable checkpoints.
//! The initial execution subset permits only new remote files to be copied
//! into the selected local root. Replacement, deletion and remote mutation
//! require independent conditional-write and recovery support.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::remotefs::RemoteFs;
use crate::session::Session;

pub const MAX_BASELINE_BYTES: usize = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 200_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Node {
    Directory,
    File { size: u64, sha256: String },
}

pub type Snapshot = BTreeMap<String, Node>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checkpoint {
    pub revision: String,
    pub local: Snapshot,
    pub remote: Snapshot,
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn validate_scope(scope: &str) -> Result<()> {
    anyhow::ensure!(valid_digest(scope), "invalid three-way baseline scope");
    Ok(())
}

pub fn validate_snapshot(snapshot: &Snapshot) -> Result<()> {
    anyhow::ensure!(
        snapshot.len() <= MAX_ENTRIES,
        "three-way inventory too large"
    );
    let mut path_bytes = 0usize;
    for (path, node) in snapshot {
        path_bytes = path_bytes.saturating_add(path.len());
        anyhow::ensure!(
            path_bytes <= MAX_BASELINE_BYTES
                && !path.contains('\\')
                && !path.chars().any(char::is_control)
                && path
                    .split('/')
                    .all(|part| !part.is_empty() && !matches!(part, "." | "..")),
            "invalid three-way inventory path"
        );
        if let Some((parent, _)) = path.rsplit_once('/') {
            anyhow::ensure!(
                snapshot.get(parent) == Some(&Node::Directory),
                "three-way inventory lacks a parent directory"
            );
        }
        if let Node::File { sha256, .. } = node {
            anyhow::ensure!(valid_digest(sha256), "invalid SHA-256 evidence");
        }
    }
    Ok(())
}

impl Checkpoint {
    pub fn new(revision: String, local: Snapshot, remote: Snapshot) -> Result<Self> {
        anyhow::ensure!(
            uuid::Uuid::parse_str(&revision).is_ok(),
            "invalid three-way checkpoint revision"
        );
        validate_snapshot(&local)?;
        validate_snapshot(&remote)?;
        anyhow::ensure!(
            local == remote,
            "divergent inventories cannot become a common checkpoint"
        );
        Ok(Self {
            revision,
            local,
            remote,
        })
    }
}

/// A candidate copy is not an executable authorization. Deletions and
/// incompatible path types always require explicit review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    CopyLocalToRemote,
    CopyRemoteToLocal,
    ReviewDeletion,
    Conflict,
}

pub fn compare(
    baseline: Option<&Checkpoint>,
    local: &Snapshot,
    remote: &Snapshot,
) -> Result<BTreeMap<String, Decision>> {
    validate_snapshot(local)?;
    validate_snapshot(remote)?;
    if let Some(base) = baseline {
        anyhow::ensure!(
            uuid::Uuid::parse_str(&base.revision).is_ok(),
            "invalid three-way checkpoint revision"
        );
        validate_snapshot(&base.local)?;
        validate_snapshot(&base.remote)?;
        anyhow::ensure!(base.local == base.remote, "invalid common checkpoint");
    }
    let mut paths: BTreeSet<&String> = local.keys().chain(remote.keys()).collect();
    if let Some(base) = baseline {
        paths.extend(base.local.keys());
    }
    let mut decisions = BTreeMap::new();
    for path in paths {
        let l = local.get(path);
        let r = remote.get(path);
        if l == r {
            continue;
        }
        let prior = baseline.and_then(|base| base.local.get(path));
        let decision = match (prior, l, r) {
            (_, Some(Node::Directory), Some(Node::File { .. }))
            | (_, Some(Node::File { .. }), Some(Node::Directory)) => Decision::Conflict,
            (None, Some(_), None) => Decision::CopyLocalToRemote,
            (None, None, Some(_)) => Decision::CopyRemoteToLocal,
            (Some(old), None, Some(current)) | (Some(old), Some(current), None) => {
                if old == current {
                    Decision::ReviewDeletion
                } else {
                    Decision::Conflict
                }
            }
            (Some(old), Some(left), Some(right)) if old == right => {
                if std::mem::discriminant(old) == std::mem::discriminant(left) {
                    Decision::CopyLocalToRemote
                } else {
                    Decision::Conflict
                }
            }
            (Some(old), Some(left), Some(right)) if old == left => {
                if std::mem::discriminant(old) == std::mem::discriminant(right) {
                    Decision::CopyRemoteToLocal
                } else {
                    Decision::Conflict
                }
            }
            _ => Decision::Conflict,
        };
        decisions.insert(path.clone(), decision);
    }
    // A conflicting directory or a proposed directory removal must block
    // descendant operations, even when those individual paths look copyable.
    let blocked: BTreeSet<String> = decisions
        .iter()
        .filter(|(_, decision)| matches!(decision, Decision::Conflict | Decision::ReviewDeletion))
        .map(|(path, _)| path.clone())
        .collect();
    for (path, decision) in &mut decisions {
        let mut ancestor = path.as_str();
        while let Some((parent, _)) = ancestor.rsplit_once('/') {
            if blocked.contains(parent) {
                *decision = Decision::Conflict;
                break;
            }
            ancestor = parent;
        }
    }
    Ok(decisions)
}

/// Hash every file using the existing streaming native backend. A failed
/// read, unsupported backend, or metadata change invalidates the entire
/// snapshot; never substitute size/mtime for missing content evidence.
pub async fn capture(fs: &dyn RemoteFs, root: &str, session: Option<&Session>) -> Result<Snapshot> {
    let before = crate::scan::walk_tree_strict(fs, root).await?;
    let mut snapshot = Snapshot::new();
    for path in &before.directories {
        snapshot.insert(path.clone(), Node::Directory);
    }
    for (path, entry) in &before.files {
        let sha256 = crate::diff::hash_path_verified(session, &entry.absolute, entry.size)
            .await
            .with_context(|| format!("three-way content verification failed for {path}"))?;
        snapshot.insert(
            path.clone(),
            Node::File {
                size: entry.size,
                sha256,
            },
        );
    }
    let after = crate::scan::walk_tree_strict(fs, root).await?;
    anyhow::ensure!(
        before == after,
        "three-way inventory changed during content verification"
    );
    validate_snapshot(&snapshot)?;
    Ok(snapshot)
}

/// Read a reviewed direct child without trusting an arbitrary adapter path.
async fn reviewed_file_entry(
    fs: &dyn RemoteFs,
    root: &str,
    leaf: &str,
    size: u64,
) -> Result<crate::scan::ScanEntry> {
    let mut matched = None;
    for entry in fs.list_dir(root).await? {
        if entry.name != leaf {
            continue;
        }
        anyhow::ensure!(
            matched.is_none()
                && crate::scan::strict_relative_child(root, root, &entry)? == leaf
                && entry.kind == crate::remotefs::FileKind::File
                && entry.size == size,
            "Reviewed file identity or size changed"
        );
        matched = Some(crate::scan::ScanEntry {
            absolute: entry.path,
            size: entry.size,
            modified: entry.modified.unwrap_or(0),
            etag: entry.etag,
        });
    }
    matched.context("Reviewed file is missing")
}

/// Independent readback of a single reviewed operation, with metadata guards
/// around the streamed content. The final full-tree capture remains mandatory.
pub(crate) async fn capture_reviewed_file(
    fs: &dyn RemoteFs,
    root: &str,
    leaf: &str,
    session: Option<&Session>,
    size: u64,
) -> Result<Node> {
    anyhow::ensure!(
        crate::transfer::safe_local_download_leaf(leaf),
        "Invalid reviewed file name"
    );
    let before = reviewed_file_entry(fs, root, leaf, size).await?;
    let sha256 = crate::diff::hash_path_verified(session, &before.absolute, size).await?;
    let after = reviewed_file_entry(fs, root, leaf, size).await?;
    anyhow::ensure!(before == after, "Reviewed file changed during verification");
    Ok(Node::File { size, sha256 })
}

/// Scope checkpoints to an exact caller-verified connection identity and
/// roots. The caller must invalidate identity on account or endpoint changes.
pub fn scope(identity: &str, local_root: &str, remote_root: &str) -> Result<String> {
    anyhow::ensure!(
        !identity.is_empty() && !local_root.is_empty() && !remote_root.is_empty(),
        "three-way baseline requires identity and both roots"
    );
    let encoded = serde_json::to_vec(&(identity, local_root, remote_root))?;
    Ok(format!("{:x}", Sha256::digest(encoded)))
}

/// A read-only preview. The fingerprint binds the actual content, both
/// roots (via scope), the connection session and the loaded checkpoint.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub baseline_revision: Option<String>,
    pub fingerprint: String,
    pub decisions: BTreeMap<String, Decision>,
    pub can_download_missing: bool,
    pub can_sync_missing_both: bool,
    pub restore_choices: BTreeMap<String, RestoreChoice>,
    pub can_restore_reviewed: bool,
    pub pending_journal_count: usize,
}

pub fn preview(
    scope: &str,
    session_id: &str,
    baseline: Option<&Checkpoint>,
    local: &Snapshot,
    remote: &Snapshot,
) -> Result<Preview> {
    validate_scope(scope)?;
    anyhow::ensure!(!session_id.is_empty(), "missing comparison session");
    let decisions = compare(baseline, local, remote)?;
    let baseline_revision = baseline.map(|base| base.revision.clone());
    let mut digest = Sha256::new();
    // Stream JSON into the digest rather than building another full inventory
    // buffer. Both maps have deterministic key order.
    struct DigestWriter<'a>(&'a mut Sha256);
    impl std::io::Write for DigestWriter<'_> {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0.update(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    serde_json::to_writer(
        DigestWriter(&mut digest),
        &(scope, session_id, &baseline_revision, local, remote),
    )?;
    let can_download_missing = missing_download_paths(&decisions, local, remote).is_ok();
    Ok(Preview {
        baseline_revision,
        fingerprint: format!("{:x}", digest.finalize()),
        decisions,
        can_download_missing,
        can_sync_missing_both: false,
        restore_choices: BTreeMap::new(),
        can_restore_reviewed: false,
        pending_journal_count: 0,
    })
}

/// Only the surviving regular file can be restored. Skip never authorizes
/// a mutation or a checkpoint over divergent inventories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RestoreChoice {
    KeepLocal,
    KeepRemote,
    Skip,
}

pub(crate) fn restore_choices(
    decisions: &BTreeMap<String, Decision>,
    local: &Snapshot,
    remote: &Snapshot,
    object: bool,
) -> BTreeMap<String, RestoreChoice> {
    decisions
        .iter()
        .filter_map(|(path, decision)| {
            if !matches!(decision, Decision::Conflict | Decision::ReviewDeletion)
                || !crate::transfer::safe_local_download_leaf(path)
                || (object && !safe_reviewed_object_leaf(path))
            {
                return None;
            }
            match (local.get(path), remote.get(path)) {
                (None, Some(Node::File { .. })) => Some((path.clone(), RestoreChoice::KeepRemote)),
                (Some(Node::File { size, .. }), None)
                    if object && *size <= MAX_REVIEWED_OBJECT_UPLOAD =>
                {
                    Some((path.clone(), RestoreChoice::KeepLocal))
                }
                _ => None,
            }
        })
        .collect()
}

/// Apply explicit choices to a fresh server-derived decision map. Require
/// exactly the eligible choices; never reinterpret an edit or a deletion as
/// permission to replace a surviving file. The ordinary missing-file planner
/// still validates aliases, root paths, capacity and the exact final union.
pub(crate) fn resolve_restorations(
    decisions: &BTreeMap<String, Decision>,
    allowed: &BTreeMap<String, RestoreChoice>,
    selected: &BTreeMap<String, RestoreChoice>,
) -> Result<BTreeMap<String, Decision>> {
    anyhow::ensure!(
        !allowed.is_empty() && selected.len() == allowed.len(),
        "Choose a resolution for every restorable conflict"
    );
    let mut resolved = decisions.clone();
    for (path, choice) in selected {
        anyhow::ensure!(
            allowed.get(path) == Some(choice),
            "Skipped, stale or unsupported conflict resolution"
        );
        let direction = match choice {
            RestoreChoice::KeepLocal => Decision::CopyLocalToRemote,
            RestoreChoice::KeepRemote => Decision::CopyRemoteToLocal,
            RestoreChoice::Skip => anyhow::bail!("Skipped conflicts remain unresolved"),
        };
        resolved.insert(path.clone(), direction);
    }
    Ok(resolved)
}

/// Reject an incomplete decision map before any transfer can be admitted.
/// Individual direction checks below still reject invalid or stale entries.
fn validate_decision_coverage(
    decisions: &BTreeMap<String, Decision>,
    local: &Snapshot,
    remote: &Snapshot,
) -> Result<()> {
    for (path, node) in local {
        anyhow::ensure!(
            remote.get(path) == Some(node) || decisions.contains_key(path),
            "Incomplete synchronization decision map"
        );
    }
    for path in remote.keys() {
        anyhow::ensure!(
            local.contains_key(path) || decisions.contains_key(path),
            "Incomplete synchronization decision map"
        );
    }
    Ok(())
}

/// Reject case-folded root aliases without building an intermediate union.
/// An identical path shared by both inventories is not an alias.
fn validate_root_aliases(local: &Snapshot, remote: &Snapshot) -> Result<()> {
    let mut names = BTreeMap::new();
    for path in local.keys().chain(remote.keys()) {
        if !path.contains('/') {
            if let Some(previous) = names.insert(path.to_lowercase(), path.as_str()) {
                anyhow::ensure!(previous == path.as_str(), "Ambiguous filename alias");
            }
        }
    }
    Ok(())
}

/// Only a bounded, flat batch of genuinely absent local regular files is
/// executable. A modification, deletion, directory, alias or conflict must
/// not be silently treated as an addition.
pub fn missing_download_paths(
    decisions: &BTreeMap<String, Decision>,
    local: &Snapshot,
    remote: &Snapshot,
) -> Result<Vec<String>> {
    anyhow::ensure!(
        !decisions.is_empty() && decisions.len() <= 32,
        "Select a comparison with one to 32 missing local files"
    );
    validate_decision_coverage(decisions, local, remote)?;
    validate_root_aliases(local, remote)?;
    let mut paths = Vec::with_capacity(decisions.len());
    for (path, decision) in decisions {
        anyhow::ensure!(
            *decision == Decision::CopyRemoteToLocal
                && !local.contains_key(path)
                && matches!(remote.get(path), Some(Node::File { .. }))
                && crate::transfer::safe_local_download_leaf(path),
            "Only missing regular files in the local root can be downloaded"
        );
        paths.push(path.clone());
    }
    Ok(paths)
}

pub(crate) const MAX_REVIEWED_OBJECT_UPLOAD: u64 = 16 * 1024 * 1024;

/// Reject object-key aliases and encoding ambiguities before any mutation.
pub(crate) fn safe_reviewed_object_leaf(path: &str) -> bool {
    crate::transfer::safe_local_download_leaf(path)
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// Only missing regular files, never edits, deletes, directories or
/// ambiguous names. The expected final inventory is the exact reviewed union.
pub(crate) fn missing_bidirectional_plan(
    decisions: &BTreeMap<String, Decision>,
    local: &Snapshot,
    remote: &Snapshot,
) -> Result<(Vec<String>, Snapshot)> {
    anyhow::ensure!(
        !decisions.is_empty() && decisions.len() <= 32,
        "Select a comparison with one to 32 missing files"
    );
    validate_decision_coverage(decisions, local, remote)?;
    validate_root_aliases(local, remote)?;
    let mut expected = local.clone();
    for (path, node) in remote {
        if let Some(existing) = expected.insert(path.clone(), node.clone()) {
            anyhow::ensure!(existing == *node, "Existing files differ");
        }
    }
    for (path, decision) in decisions {
        anyhow::ensure!(safe_reviewed_object_leaf(path), "Unsafe object filename");
        let allowed = match decision {
            Decision::CopyLocalToRemote => {
                !remote.contains_key(path)
                    && matches!(local.get(path), Some(Node::File { size, .. }) if *size <= MAX_REVIEWED_OBJECT_UPLOAD)
            }
            Decision::CopyRemoteToLocal => {
                !local.contains_key(path) && matches!(remote.get(path), Some(Node::File { .. }))
            }
            _ => false,
        };
        anyhow::ensure!(
            allowed,
            "Only missing regular root files can be synchronized"
        );
    }
    validate_snapshot(&expected)?;
    Ok((decisions.keys().cloned().collect(), expected))
}

/// Never bless an unrelated concurrent edit, even if both trees happen to
/// match after the operation.
pub fn verify_download_result(
    expected: &Snapshot,
    local: &Snapshot,
    remote: &Snapshot,
) -> Result<()> {
    anyhow::ensure!(
        local == expected && remote == expected,
        "Folder contents changed or transfer verification failed; compare again"
    );
    Ok(())
}

pub fn verify_checkpoint_preview(current: &Preview, reviewed: &str) -> Result<()> {
    anyhow::ensure!(
        current.fingerprint == reviewed,
        "Folder contents or baseline changed; compare again"
    );
    anyhow::ensure!(
        current.decisions.is_empty(),
        "Folders differ; resolve differences before saving a baseline"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::remotefs::local::LocalFs;

    fn file(bytes: &[u8]) -> Node {
        Node::File {
            size: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(bytes)),
        }
    }

    fn single(bytes: &[u8]) -> Snapshot {
        BTreeMap::from([("data.txt".into(), file(bytes))])
    }

    #[test]
    fn three_way_refuses_ambiguous_changes_and_deletes() {
        let old = single(b"old");
        let base =
            Checkpoint::new(uuid::Uuid::new_v4().to_string(), old.clone(), old.clone()).unwrap();
        let left = single(b"new");
        let right = single(b"abc");
        let empty = Snapshot::new();
        for (local, remote, expected) in [
            (&left, &old, Decision::CopyLocalToRemote),
            (&old, &right, Decision::CopyRemoteToLocal),
            (&left, &right, Decision::Conflict),
            (&empty, &old, Decision::ReviewDeletion),
            (&empty, &right, Decision::Conflict),
            (&left, &empty, Decision::Conflict),
        ] {
            assert_eq!(
                compare(Some(&base), local, remote).unwrap()["data.txt"],
                expected
            );
        }
        assert!(compare(Some(&base), &left, &left).unwrap().is_empty());
        assert_eq!(
            compare(None, &left, &right).unwrap()["data.txt"],
            Decision::Conflict
        );
    }

    #[test]
    fn reviewed_checkpoint_is_bound_to_content_session_and_revision() {
        let scope = scope("identity", "/local", "/remote").unwrap();
        let same = single(b"old");
        let edited = single(b"new");
        let reviewed = preview(&scope, "session", None, &same, &same).unwrap();
        assert!(verify_checkpoint_preview(&reviewed, &reviewed.fingerprint).is_ok());
        let changed = preview(&scope, "session", None, &edited, &edited).unwrap();
        assert!(verify_checkpoint_preview(&changed, &reviewed.fingerprint).is_err());
        let different = preview(&scope, "session", None, &same, &edited).unwrap();
        assert!(verify_checkpoint_preview(&different, &different.fingerprint).is_err());
        let reconnected = preview(&scope, "other", None, &same, &same).unwrap();
        assert!(verify_checkpoint_preview(&reconnected, &reviewed.fingerprint).is_err());
        let base =
            Checkpoint::new(uuid::Uuid::new_v4().to_string(), same.clone(), same.clone()).unwrap();
        let advanced = preview(&scope, "session", Some(&base), &same, &same).unwrap();
        assert!(verify_checkpoint_preview(&advanced, &reviewed.fingerprint).is_err());
    }

    #[test]
    fn missing_downloads_reject_edits_deletes_aliases_and_nested_paths() {
        let empty = Snapshot::new();
        let remote = single(b"new");
        let plan = compare(None, &empty, &remote).unwrap();
        assert_eq!(
            missing_download_paths(&plan, &empty, &remote).unwrap(),
            vec!["data.txt".to_string()]
        );
        let old = single(b"old");
        let base =
            Checkpoint::new(uuid::Uuid::new_v4().to_string(), old.clone(), old.clone()).unwrap();
        let edit = compare(Some(&base), &old, &remote).unwrap();
        assert!(missing_download_paths(&edit, &old, &remote).is_err());
        let deletion = compare(Some(&base), &empty, &old).unwrap();
        assert!(missing_download_paths(&deletion, &empty, &old).is_err());
        let alias = BTreeMap::from([("DATA.txt".into(), file(b"local"))]);
        let alias_plan = compare(None, &alias, &remote).unwrap();
        assert!(missing_download_paths(&alias_plan, &alias, &remote).is_err());
        let nested = BTreeMap::from([
            ("dir".into(), Node::Directory),
            ("dir/data.txt".into(), file(b"new")),
        ]);
        let nested_plan = compare(None, &empty, &nested).unwrap();
        assert!(missing_download_paths(&nested_plan, &empty, &nested).is_err());
    }

    #[tokio::test]
    async fn verified_download_result_refuses_same_size_concurrent_changes() {
        let root =
            std::env::temp_dir().join(format!("ghostftp-sync-result-{}", uuid::Uuid::new_v4()));
        let local = root.join("local");
        let remote = root.join("remote");
        std::fs::create_dir_all(&local).unwrap();
        std::fs::create_dir_all(&remote).unwrap();
        std::fs::write(remote.join("data.txt"), b"new").unwrap();
        let expected = capture(&LocalFs, remote.to_str().unwrap(), None)
            .await
            .unwrap();
        std::fs::copy(remote.join("data.txt"), local.join("data.txt")).unwrap();
        let observed = capture(&LocalFs, local.to_str().unwrap(), None)
            .await
            .unwrap();
        assert!(verify_download_result(&expected, &observed, &expected).is_ok());
        std::fs::write(local.join("data.txt"), b"bad").unwrap();
        let changed = capture(&LocalFs, local.to_str().unwrap(), None)
            .await
            .unwrap();
        assert!(verify_download_result(&expected, &changed, &expected).is_err());
        assert!(verify_download_result(&expected, &changed, &changed).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explicit_restore_preserves_surviving_version_and_rejects_skip_or_wrong_side() {
        let local = Snapshot::from([("data.txt".into(), file(b"old"))]);
        let remote = Snapshot::from([("data.txt".into(), file(b"new"))]);
        let baseline = Checkpoint::new(
            uuid::Uuid::new_v4().to_string(),
            local.clone(),
            local.clone(),
        )
        .unwrap();
        let empty = Snapshot::new();
        let decisions = compare(Some(&baseline), &empty, &remote).unwrap();
        let allowed = restore_choices(&decisions, &empty, &remote, false);
        assert_eq!(allowed.get("data.txt"), Some(&RestoreChoice::KeepRemote));
        let resolved = resolve_restorations(&decisions, &allowed, &allowed).unwrap();
        assert_eq!(
            missing_download_paths(&resolved, &empty, &remote).unwrap(),
            vec!["data.txt"]
        );
        for choice in [RestoreChoice::KeepLocal, RestoreChoice::Skip] {
            let selected = BTreeMap::from([("data.txt".into(), choice)]);
            assert!(resolve_restorations(&decisions, &allowed, &selected).is_err());
        }
        let decisions = compare(Some(&baseline), &local, &empty).unwrap();
        assert!(restore_choices(&decisions, &local, &empty, false).is_empty());
        let allowed = restore_choices(&decisions, &local, &empty, true);
        let resolved = resolve_restorations(&decisions, &allowed, &allowed).unwrap();
        let (_, expected) = missing_bidirectional_plan(&resolved, &local, &empty).unwrap();
        assert_eq!(expected, local);
        let decisions = compare(None, &local, &remote).unwrap();
        assert!(restore_choices(&decisions, &local, &remote, true).is_empty());
    }

    #[test]
    fn mixed_missing_plan_never_authorizes_replacement_or_aliases() {
        let local = Snapshot::from([("local.txt".into(), file(b"local"))]);
        let remote = Snapshot::from([("remote.txt".into(), file(b"remote"))]);
        let decisions = compare(None, &local, &remote).unwrap();
        let (paths, expected) = missing_bidirectional_plan(&decisions, &local, &remote).unwrap();
        assert_eq!(paths, vec!["local.txt", "remote.txt"]);
        assert_eq!(expected.len(), 2);
        assert!(verify_download_result(&expected, &expected, &expected).is_ok());
        let conflict = Snapshot::from([("local.txt".into(), file(b"other"))]);
        let decisions = compare(None, &local, &conflict).unwrap();
        assert!(missing_bidirectional_plan(&decisions, &local, &conflict).is_err());
        let alias = Snapshot::from([("LOCAL.txt".into(), file(b"other"))]);
        let decisions = compare(None, &local, &alias).unwrap();
        assert!(missing_bidirectional_plan(&decisions, &local, &alias).is_err());
        assert!(!safe_reviewed_object_leaf("unsafe%2Fname"));
        let baseline = Checkpoint::new(
            uuid::Uuid::new_v4().to_string(),
            local.clone(),
            local.clone(),
        )
        .unwrap();
        let deleted = Snapshot::new();
        let decisions = compare(Some(&baseline), &local, &deleted).unwrap();
        assert!(missing_bidirectional_plan(&decisions, &local, &deleted).is_err());
        let oversized = Snapshot::from([(
            "large.txt".into(),
            Node::File {
                size: MAX_REVIEWED_OBJECT_UPLOAD + 1,
                sha256: "a".repeat(64),
            },
        )]);
        let decisions = compare(None, &oversized, &deleted).unwrap();
        assert!(missing_bidirectional_plan(&decisions, &oversized, &deleted).is_err());
    }

    #[test]
    fn incomplete_decision_maps_cannot_admit_partial_batches() {
        let local = Snapshot::new();
        let remote = Snapshot::from([
            ("first.txt".into(), file(b"first")),
            ("second.txt".into(), file(b"second")),
        ]);
        let mut decisions = compare(None, &local, &remote).unwrap();
        assert!(missing_download_paths(&decisions, &local, &remote).is_ok());
        assert!(missing_bidirectional_plan(&decisions, &local, &remote).is_ok());
        decisions.remove("second.txt");
        assert!(missing_download_paths(&decisions, &local, &remote).is_err());
        assert!(missing_bidirectional_plan(&decisions, &local, &remote).is_err());

        let local = Snapshot::from([("local.txt".into(), file(b"local"))]);
        let remote = Snapshot::from([("remote.txt".into(), file(b"remote"))]);
        let mut decisions = compare(None, &local, &remote).unwrap();
        assert!(missing_bidirectional_plan(&decisions, &local, &remote).is_ok());
        decisions.remove("local.txt");
        assert!(missing_download_paths(&decisions, &local, &remote).is_err());
        assert!(missing_bidirectional_plan(&decisions, &local, &remote).is_err());
    }

    #[test]
    fn invalid_checkpoint_revision_is_rejected_by_comparison() {
        let same = single(b"old");
        let checkpoint = Checkpoint {
            revision: "invalid".into(),
            local: same.clone(),
            remote: same.clone(),
        };
        assert!(compare(Some(&checkpoint), &same, &same).is_err());
    }

    #[test]
    fn root_alias_validation_accepts_shared_names_but_rejects_case_collisions() {
        let local = single(b"shared");
        let mut remote = local.clone();
        remote.insert("new.txt".into(), file(b"new"));
        let decisions = compare(None, &local, &remote).unwrap();
        assert!(missing_download_paths(&decisions, &local, &remote).is_ok());
        assert!(missing_bidirectional_plan(&decisions, &local, &remote).is_ok());

        remote.insert("NEW.txt".into(), file(b"alias"));
        let decisions = compare(None, &local, &remote).unwrap();
        assert!(missing_download_paths(&decisions, &local, &remote).is_err());
        assert!(missing_bidirectional_plan(&decisions, &local, &remote).is_err());
    }

    #[test]
    fn parent_conflict_blocks_descendants() {
        let local = BTreeMap::from([("dir".into(), file(b"user"))]);
        let remote = BTreeMap::from([
            ("dir".into(), Node::Directory),
            ("dir/child".into(), file(b"remote")),
        ]);
        let plan = compare(None, &local, &remote).unwrap();
        assert_eq!(plan["dir"], Decision::Conflict);
        assert_eq!(plan["dir/child"], Decision::Conflict);
    }

    #[tokio::test]
    async fn reviewed_file_readback_requires_exact_child_and_size() {
        let root = std::env::temp_dir().join(format!("ghostftp-readback-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("data.txt"), b"new").unwrap();
        let path = root.to_str().unwrap();
        assert_eq!(
            capture_reviewed_file(&LocalFs, path, "data.txt", None, 3)
                .await
                .unwrap(),
            file(b"new")
        );
        for leaf in ["missing.txt", "../data.txt", "."] {
            assert!(capture_reviewed_file(&LocalFs, path, leaf, None, 3)
                .await
                .is_err());
        }
        assert!(capture_reviewed_file(&LocalFs, path, "data.txt", None, 4)
            .await
            .is_err());
        std::fs::write(root.join("data.txt"), b"old").unwrap();
        assert_ne!(
            capture_reviewed_file(&LocalFs, path, "data.txt", None, 3)
                .await
                .unwrap(),
            file(b"new")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn native_capture_and_sqlite_checkpoint_survive_reopen() {
        let root =
            std::env::temp_dir().join(format!("ghostftp-three-way-{}", uuid::Uuid::new_v4()));
        let local = root.join("local");
        let remote = root.join("remote");
        std::fs::create_dir_all(&local).unwrap();
        std::fs::create_dir_all(&remote).unwrap();
        std::fs::write(local.join("data.txt"), b"old").unwrap();
        std::fs::write(remote.join("data.txt"), b"old").unwrap();
        let local_root = local.to_str().unwrap();
        let remote_root = remote.to_str().unwrap();
        let scope = scope("test-identity", local_root, remote_root).unwrap();
        let first = capture(&LocalFs, local_root, None).await.unwrap();
        let second = capture(&LocalFs, remote_root, None).await.unwrap();
        let database = root.join("ghostftp.db");
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let revision = {
            let db = Db::open(&database).unwrap();
            db.upsert_sync_state("old-pair", "existing.txt", 3, 1, None, 1)
                .unwrap();
            db.commit_three_way_baseline(&scope, None, first.clone(), second.clone())
                .unwrap()
                .revision
        };
        {
            let db = Db::open(&database).unwrap();
            let base = db.load_three_way_baseline(&scope).unwrap().unwrap();
            assert_eq!(base.revision, revision);
            assert!(db
                .commit_three_way_baseline(&scope, None, first.clone(), second.clone())
                .is_err());
            assert!(db
                .commit_three_way_baseline(&scope, Some(&revision), first.clone(), single(b"new"),)
                .is_err());
            std::fs::write(local.join("data.txt"), b"new").unwrap();
            std::fs::write(remote.join("data.txt"), b"abc").unwrap();
            let l = capture(&LocalFs, local_root, None).await.unwrap();
            let r = capture(&LocalFs, remote_root, None).await.unwrap();
            assert_eq!(
                compare(Some(&base), &l, &r).unwrap()["data.txt"],
                Decision::Conflict
            );
            assert_eq!(db.load_three_way_baseline(&scope).unwrap().unwrap(), base);
            assert_eq!(db.load_sync_state("old-pair").unwrap().len(), 1);
            std::fs::write(remote.join("data.txt"), b"new").unwrap();
            let verified_remote = capture(&LocalFs, remote_root, None).await.unwrap();
            let fresh = db
                .commit_three_way_baseline(&scope, Some(&revision), l, verified_remote)
                .unwrap();
            assert_ne!(fresh.revision, revision);
            assert!(db
                .commit_three_way_baseline(&scope, Some(&revision), first, second)
                .is_err());
        }
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }
}
