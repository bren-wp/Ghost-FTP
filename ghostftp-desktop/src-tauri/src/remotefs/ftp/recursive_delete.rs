//! Bounded, fail-closed FTP recursive deletion planning and execution.

use super::{ftp_reply_code, list_lines_with_dot_visibility, parse_directory_listing};
use crate::remotefs::FileKind;
use crate::session::FtpSession;
use anyhow::{Context, Result};
use std::sync::Arc;

/// A completed bare LIST is a local policy refusal, not an ambiguous
/// control-channel failure. Keep this marker distinct from server errors.
#[derive(Debug)]
struct IncompleteRecursiveListing;

impl std::fmt::Display for IncompleteRecursiveListing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "FTP recursive delete refused: LIST -a and MLSD unsupported; hidden entries may be omitted",
        )
    }
}

impl std::error::Error for IncompleteRecursiveListing {}

/// Never start deleting a tree when a server refused the LIST -a
/// inventory request. A bare LIST can look successful while hiding dotfiles.
fn require_complete_listing_for_recursive_delete(includes_dotfiles: bool) -> Result<()> {
    if !includes_dotfiles {
        return Err(IncompleteRecursiveListing.into());
    }
    Ok(())
}

// Defensive inventory limits apply before the first DELE/RMD. A buggy or
// adversarial server can return an unbounded directory chain or duplicate
// entries; neither condition must make the desktop hang or exhaust memory.
const FTP_RECURSIVE_DELETE_MAX_ENTRIES: usize = 25_000;
const FTP_RECURSIVE_DELETE_MAX_DEPTH: usize = 64;
const FTP_RECURSIVE_DELETE_MAX_PATH_BYTES: usize = 8 * 1024 * 1024;

/// Decode only unambiguous RFC 3659 directory entries. An unknown type,
/// malformed fact or unsafe basename must abort the complete inventory.
fn parse_recursive_mlsd(parent: &str, lines: Vec<String>) -> Result<Vec<(String, bool)>> {
    anyhow::ensure!(
        lines.len() <= FTP_RECURSIVE_DELETE_MAX_ENTRIES,
        "FTP MLSD refused: maximum entry count exceeded"
    );
    let mut bytes = 0usize;
    let mut entries = Vec::new();
    for line in lines {
        bytes = bytes
            .checked_add(line.len())
            .context("FTP MLSD byte count overflow")?;
        anyhow::ensure!(
            bytes <= FTP_RECURSIVE_DELETE_MAX_PATH_BYTES,
            "FTP MLSD refused: response byte limit exceeded"
        );
        let (facts, name) = line
            .split_once(' ')
            .context("FTP MLSD missing fact separator")?;
        anyhow::ensure!(
            !name.is_empty()
                && !name
                    .chars()
                    .any(|ch| ch.is_control() || matches!(ch, '/' | '\\')),
            "FTP MLSD refused: unsafe entry name"
        );
        let facts = facts
            .strip_suffix(';')
            .context("FTP MLSD missing fact terminator")?;
        let mut seen = std::collections::HashSet::new();
        let mut kind = None;
        for fact in facts.split(';') {
            let (key, value) = fact.split_once('=').context("FTP MLSD malformed fact")?;
            anyhow::ensure!(
                !key.is_empty()
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
                    && !value.is_empty()
                    && !value.chars().any(|ch| ch.is_control())
                    && seen.insert(key.to_ascii_lowercase()),
                "FTP MLSD refused: invalid or duplicate fact"
            );
            if key.eq_ignore_ascii_case("type") {
                kind = Some(value.to_ascii_lowercase());
            }
        }
        let is_directory = match kind.as_deref() {
            Some("cdir") if name == "." => continue,
            Some("pdir") if name == ".." => continue,
            Some("dir") => true,
            Some("file") => false,
            _ => anyhow::bail!("FTP MLSD refused: unsupported entry type"),
        };
        anyhow::ensure!(
            !matches!(name, "." | ".."),
            "FTP MLSD refused: ambiguous dot entry"
        );
        entries.push((
            format!("{}/{name}", parent.trim_end_matches('/')),
            is_directory,
        ));
    }
    Ok(entries)
}

fn parse_complete_list(
    parent: &str,
    lines: Vec<String>,
    includes_dotfiles: bool,
) -> Result<Vec<(String, bool)>> {
    require_complete_listing_for_recursive_delete(includes_dotfiles)?;
    anyhow::ensure!(
        lines.len() <= FTP_RECURSIVE_DELETE_MAX_ENTRIES,
        "FTP recursive delete refused: maximum entry count exceeded"
    );
    Ok(parse_directory_listing(parent, lines)?
        .into_iter()
        .map(|entry| (entry.path, entry.kind == FileKind::Directory))
        .collect())
}

/// Inventory every child before issuing a destructive command. Reuse the
/// strict LIST parser, reject duplicate paths, and bound traversal resources.
/// The callback makes the safety gate independently testable without an FTP
/// daemon; the live adapter supplies protected FTP/FTPS LIST responses.
fn collect_recursive_delete_entries(
    root: &str,
    mut list_directory: impl FnMut(&str) -> Result<Vec<(String, bool)>>,
) -> Result<Vec<(String, bool)>> {
    let mut stack = vec![(root.to_string(), 0usize)];
    let mut visited = std::collections::HashSet::new();
    visited.insert(root.to_string());
    let mut out = Vec::new();
    let mut total_path_bytes = root.len();

    while let Some((directory, depth)) = stack.pop() {
        let listing = list_directory(&directory)?;
        anyhow::ensure!(
            listing.len() <= FTP_RECURSIVE_DELETE_MAX_ENTRIES - out.len(),
            "FTP recursive delete refused: maximum entry count exceeded"
        );
        for (path, is_directory) in listing {
            anyhow::ensure!(
                out.len() < FTP_RECURSIVE_DELETE_MAX_ENTRIES,
                "FTP recursive delete refused: maximum entry count exceeded"
            );
            anyhow::ensure!(
                visited.insert(path.clone()),
                "FTP recursive delete refused: duplicate directory entry path"
            );
            total_path_bytes = total_path_bytes
                .checked_add(path.len())
                .context("FTP recursive delete path size overflow")?;
            anyhow::ensure!(
                total_path_bytes <= FTP_RECURSIVE_DELETE_MAX_PATH_BYTES,
                "FTP recursive delete refused: path inventory byte limit exceeded"
            );
            if is_directory {
                anyhow::ensure!(
                    depth < FTP_RECURSIVE_DELETE_MAX_DEPTH,
                    "FTP recursive delete refused: maximum directory depth exceeded"
                );
                stack.push((path.clone(), depth + 1));
            }
            out.push((path, is_directory));
        }
    }
    Ok(out)
}

#[cfg(test)]
fn collect_recursive_delete_targets(
    root: &str,
    mut list_directory: impl FnMut(&str) -> Result<(Vec<String>, bool)>,
) -> Result<Vec<(String, bool)>> {
    collect_recursive_delete_entries(root, |directory| {
        let (lines, includes_dotfiles) =
            list_directory(directory).with_context(|| format!("FTP recursive LIST {directory}"))?;
        parse_complete_list(directory, lines, includes_dotfiles)
    })
}

/// Execute only a completed inventory, stopping on the first failure.
fn execute_recursive_delete_targets(
    root: &str,
    targets: &[(String, bool)],
    mut delete: impl FnMut(&str, bool) -> Result<()>,
) -> Result<()> {
    for (path, is_dir) in targets.iter().rev() {
        delete(path, *is_dir).with_context(|| format!("FTP delete {path}"))?;
    }
    delete(root, true).with_context(|| format!("FTP RMD {root}"))
}

/// Walk the tree without deleting any part of it until the complete bounded
/// inventory succeeds. Hold the same control lock during removal so another
/// operation on this session cannot invalidate the inventory before deletion.
/// Independent connections can still change server state; FTP has no
/// transactional recursive delete operation.
pub(super) async fn delete_recursive(session: Arc<FtpSession>, root: String) -> Result<()> {
    session
        .with_stream(move |stream| {
            let inventory = collect_recursive_delete_entries(&root, |directory| {
                let (lines, includes_dotfiles) = list_lines_with_dot_visibility(stream, directory)
                    .with_context(|| format!("FTP recursive LIST {directory}"))?;
                if includes_dotfiles {
                    return parse_complete_list(directory, lines, true);
                }
                // Bare LIST is never sufficient. MLSD provides a structured
                // directory inventory on servers that reject LIST -a.
                match stream.mlsd(directory) {
                    Ok(lines) => parse_recursive_mlsd(directory, lines),
                    Err(error) if matches!(ftp_reply_code(&error), Some(500 | 501 | 502 | 504)) => {
                        Err(IncompleteRecursiveListing.into())
                    }
                    Err(error) => {
                        Err(error).with_context(|| format!("FTP recursive MLSD {directory}"))
                    }
                }
            });
            let targets = match inventory {
                // A completed LIST with insufficient visibility is a local
                // refusal, not an ambiguous control-channel failure.
                Err(error) if error.is::<IncompleteRecursiveListing>() => return Ok(Err(error)),
                other => other?,
            };
            execute_recursive_delete_targets(&root, &targets, |path, is_dir| {
                if is_dir {
                    stream.rmdir(path)
                } else {
                    stream.rm(path)
                }
            })?;
            Ok(Ok(()))
        })
        .await?
}

#[cfg(test)]
mod ftp_recursive_delete_safety_tests {
    use super::{
        collect_recursive_delete_entries, collect_recursive_delete_targets,
        execute_recursive_delete_targets, parse_recursive_mlsd,
        require_complete_listing_for_recursive_delete, IncompleteRecursiveListing,
        FTP_RECURSIVE_DELETE_MAX_ENTRIES,
    };

    fn file(name: &str) -> String {
        format!("04-27-25  09:09AM       42 {name}")
    }

    fn directory(name: &str) -> String {
        format!("04-27-25  09:09AM       <DIR> {name}")
    }

    #[test]
    fn mlsd_plans_nested_hidden_files_without_bare_list() {
        let planned = collect_recursive_delete_entries("/root", |path| {
            let lines = match path {
                "/root" => vec!["type=dir; nested", "type=file;size=1; visible"],
                "/root/nested" => {
                    vec!["type=cdir; .", "type=pdir; ..", "type=file;size=2; .hidden"]
                }
                _ => panic!("unexpected traversal: {path}"),
            };
            parse_recursive_mlsd(path, lines.into_iter().map(str::to_string).collect())
        })
        .unwrap();
        assert_eq!(
            planned,
            vec![
                ("/root/nested".to_string(), true),
                ("/root/visible".to_string(), false),
                ("/root/nested/.hidden".to_string(), false),
            ]
        );
    }

    #[test]
    fn mlsd_rejects_ambiguous_types_names_and_duplicate_facts() {
        for line in [
            "type=file; ../escape",
            "type=dir; ..",
            "type=file;type=dir; collision",
            "size=1; missing-type",
            "type=OS.unix=slink; link",
            "type=file missing-terminator",
        ] {
            assert!(parse_recursive_mlsd("/root", vec![line.to_string()]).is_err());
        }
        assert!(collect_recursive_delete_entries("/root", |path| {
            parse_recursive_mlsd(path, vec!["type=file; duplicate".into(); 2])
        })
        .is_err());
    }

    #[test]
    fn nested_files_and_hidden_entries_are_planned_bottom_up() {
        let planned = collect_recursive_delete_targets("/root", |path| {
            Ok((
                match path {
                    "/root" => vec![directory("sub"), file(".env")],
                    "/root/sub" => vec![file("inside.txt")],
                    _ => panic!("unexpected FTP traversal: {path}"),
                },
                true,
            ))
        })
        .unwrap();
        assert_eq!(
            planned,
            vec![
                ("/root/sub".to_string(), true),
                ("/root/.env".to_string(), false),
                ("/root/sub/inside.txt".to_string(), false),
            ]
        );
        let deletion_order: Vec<&str> = planned
            .iter()
            .rev()
            .map(|(path, _)| path.as_str())
            .collect();
        assert_eq!(
            deletion_order,
            vec!["/root/sub/inside.txt", "/root/.env", "/root/sub"]
        );
    }

    #[test]
    fn execution_stops_on_first_failed_delete_without_removing_root() {
        let targets = vec![
            ("/root/sub".to_string(), true),
            ("/root/other.txt".to_string(), false),
            ("/root/sub/first.txt".to_string(), false),
        ];
        let mut attempted = Vec::new();
        let error = execute_recursive_delete_targets("/root", &targets, |path, is_dir| {
            attempted.push((path.to_string(), is_dir));
            if path == "/root/other.txt" {
                anyhow::bail!("server denied deletion");
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(
            attempted,
            vec![
                ("/root/sub/first.txt".to_string(), false),
                ("/root/other.txt".to_string(), false),
            ]
        );
        assert!(error.to_string().contains("/root/other.txt"));
    }

    #[test]
    fn successful_execution_removes_root_last() {
        let targets = vec![
            ("/root/sub".to_string(), true),
            ("/root/sub/file.txt".to_string(), false),
        ];
        let mut attempted = Vec::new();
        execute_recursive_delete_targets("/root", &targets, |path, is_dir| {
            attempted.push((path.to_string(), is_dir));
            Ok(())
        })
        .unwrap();
        assert_eq!(
            attempted,
            vec![
                ("/root/sub/file.txt".to_string(), false),
                ("/root/sub".to_string(), true),
                ("/root".to_string(), true),
            ]
        );
    }

    #[test]
    fn malformed_or_duplicate_server_entries_abort_inventory() {
        for lines in [
            vec![file("good.txt"), "malformed server LIST reply".to_string()],
            vec![file("duplicate"), file("duplicate")],
        ] {
            assert!(
                collect_recursive_delete_targets("/root", |_| Ok((lines.clone(), true))).is_err()
            );
        }
    }

    #[test]
    fn unbounded_directory_chains_stop_before_any_delete() {
        let mut calls = 0usize;
        let error = collect_recursive_delete_targets("/root", |_| {
            calls += 1;
            Ok((vec![directory("child")], true))
        })
        .unwrap_err();
        assert!(error.to_string().contains("maximum directory depth"));
        assert!(calls <= 65, "directory traversal was not bounded");
    }

    #[test]
    fn oversized_server_inventories_are_rejected() {
        let lines: Vec<String> = (0..=FTP_RECURSIVE_DELETE_MAX_ENTRIES)
            .map(|i| file(&format!("entry-{i}")))
            .collect();
        let error =
            collect_recursive_delete_targets("/root", |_| Ok((lines.clone(), true))).unwrap_err();
        assert!(error.to_string().contains("maximum entry count"));
    }

    #[test]
    fn unsupported_dotfile_listing_aborts_before_inventory_publication() {
        let error =
            collect_recursive_delete_targets("/root", |_| Ok((vec![file("visible.txt")], false)))
                .unwrap_err();
        assert!(error.to_string().contains("hidden entries may be omitted"));
        assert!(error.is::<IncompleteRecursiveListing>());

        let transport = collect_recursive_delete_targets("/root", |_| {
            Err(anyhow::anyhow!("hidden entries may be omitted"))
        })
        .unwrap_err();
        assert!(!transport.is::<IncompleteRecursiveListing>());
    }

    #[test]
    fn recursive_delete_requires_hidden_entry_listing_before_deleting_anything() {
        assert!(require_complete_listing_for_recursive_delete(true).is_ok());
        let error = require_complete_listing_for_recursive_delete(false)
            .expect_err("bare LIST is not a complete destructive inventory");
        assert!(error.to_string().contains("hidden entries may be omitted"));
    }
}
