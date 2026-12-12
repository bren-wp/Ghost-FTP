use super::{Capabilities, ChangeSignal, DirEntry, FileKind, RemoteFs};
use crate::session::ftp::{ftp_reply_code, validate_ftp_command_path};
use crate::session::FtpSession;
use anyhow::{Context, Result};
use async_trait::async_trait;
use std::sync::Arc;

mod listing;
use listing::parse_directory_listing;

pub struct FtpFs {
    session: Arc<FtpSession>,
}

impl FtpFs {
    pub fn new(session: Arc<FtpSession>) -> Self {
        Self { session }
    }

    /// A single read-only listing, with no automatic reconnect in the
    /// underlying blocking FTP stream. The outer list_dir decides whether
    /// an FTPS data-TLS failure permits one new authenticated session.
    async fn list_dir_once(&self, path: &str) -> Result<Vec<DirEntry>> {
        validate_ftp_command_path(if path.is_empty() { "." } else { path })?;
        let target = if path.is_empty() { "." } else { path }.to_string();
        let parent = path.to_string();
        self.session
            .with_stream(move |stream| {
                let listing = list_lines(stream, &target)?;
                // Never silently omit unknown server entries: a partial listing
                // could hide existing targets from sync and conflict checks.
                parse_directory_listing(&parent, listing)
            })
            .await
    }
}

/// A 522 from a protected FTPS data channel is a *TLS handshake failure*,
/// not an unsupported LIST option. A new authenticated control connection
/// may recover from a transient server-side data-socket race; no TLS
/// verification or PROT P requirement is bypassed, and the retry is bounded.
fn is_ftps_data_tls_failure(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        let message = cause.to_string();
        message.contains("522 SSL handshake failed") || message.contains("522 TLS handshake failed")
    })
}

/// Issue a directory listing that includes dotfiles.
///
/// Plain `LIST` runs the server's `ls` without `-a`, so `.htaccess`, `.env` and
/// every other dotfile are simply absent from the listing — the file is there
/// and downloadable by name, but nothing that walks a directory can see it. That
/// silence is worse than an error: a tree walk (recursive delete, sync, search)
/// quietly skips them.
///
/// So ask for `LIST -a` and fall back to a bare `LIST` when the server rejects
/// the flag (IIS and a few others take the argument as a literal path). Servers
/// that already include dotfiles are unaffected — `-a` is a no-op there.
fn list_option_rejected(code: Option<u32>) -> bool {
    matches!(code, Some(500 | 501 | 502 | 504 | 550))
}

fn file_delete_rejected(code: Option<u32>) -> bool {
    // Only an explicit file-unavailable response permits the directory
    // fallback. In particular 421/425/426 and I/O errors are ambiguous.
    code == Some(550)
}

fn list_lines_with_dot_visibility(
    stream: &mut crate::session::ftp::FtpStreamKind,
    target: &str,
) -> Result<(Vec<String>, bool)> {
    validate_ftp_command_path(target)?;
    match stream.list(Some(&format!("-a {target}"))) {
        Ok(lines) => Ok((lines, true)),
        // A failed TLS data handshake invalidates the control/data state.
        // Issuing another LIST on it loses the original error and cannot
        // safely recover. Only the async caller can replace that session.
        Err(error) if is_ftps_data_tls_failure(&error) => {
            Err(error).with_context(|| format!("FTPS LIST -a {target} data TLS handshake"))
        }
        // Retain compatibility with FTP servers that interpret -a as a
        // literal path or reject that non-standard listing option.
        Err(error) if list_option_rejected(ftp_reply_code(&error)) => stream
            .list(Some(target))
            .with_context(|| format!("FTP LIST {target}"))
            .map(|lines| (lines, false)),
        Err(error) => Err(error).with_context(|| format!("FTP LIST -a {target}")),
    }
}

fn list_lines(
    stream: &mut crate::session::ftp::FtpStreamKind,
    target: &str,
) -> Result<Vec<String>> {
    list_lines_with_dot_visibility(stream, target).map(|(lines, _)| lines)
}

/// A bare exact-string existence check would miss case-insensitive aliases
/// on IIS and other FTP servers (for example, REPORT.txt vs report.TXT).
/// Such a miss can overwrite an existing remote file during a transfer.
/// This comparison is deliberately conservative and does not claim that
/// Unicode canonical-equivalent names are detected on every server.
fn ftp_names_may_alias(existing: &str, requested: &str) -> bool {
    existing == requested || existing.to_lowercase() == requested.to_lowercase()
}

/// Prove whether an FTP path exists without turning protocol/listing failures
/// into absence. A successful parent LIST is the proof source. When a server
/// rejects `LIST -a`, absence of a dotfile cannot be proven and therefore
/// fails closed instead of risking overwrite of a hidden target.
pub async fn path_exists_fail_closed(session: &Arc<FtpSession>, path: &str) -> Result<bool> {
    validate_ftp_command_path(path)?;
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "/" {
        return Ok(true);
    }
    let (parent, name) = match trimmed.rsplit_once('/') {
        Some(("", name)) => ("/".to_string(), name.to_string()),
        Some((parent, name)) => (parent.to_string(), name.to_string()),
        None => (".".to_string(), trimmed.to_string()),
    };
    if name.is_empty() || matches!(name.as_str(), "." | "..") {
        anyhow::bail!("FTP existence check requires a concrete target path: {path}");
    }

    session
        .with_stream(move |stream| {
            let (listing, includes_dotfiles) =
                list_lines_with_dot_visibility(stream, &parent)
                    .with_context(|| format!("FTP existence LIST {parent}"))?;
            // Never short-circuit on the first matching name: later malformed
            // or duplicate entries make an overwrite/conflict decision unsafe.
            let entries = parse_directory_listing(&parent, listing)
                .with_context(|| format!("FTP existence inventory {parent}"))?;
            if entries.iter().any(|entry| ftp_names_may_alias(&entry.name, &name)) {
                return Ok(true);
            }
            if name.starts_with('.') && !includes_dotfiles {
                anyhow::bail!(
                    "FTP existence check for hidden target {name} is ambiguous because the server rejected LIST -a"
                );
            }
            Ok(false)
        })
        .await
}

#[async_trait]
impl RemoteFs for FtpFs {
    async fn list_dir(&self, path: &str) -> Result<Vec<DirEntry>> {
        match self.list_dir_once(path).await {
            Ok(entries) => Ok(entries),
            Err(first_error)
                if self.session.profile.protocol.eq_ignore_ascii_case("ftps")
                    && is_ftps_data_tls_failure(&first_error) =>
            {
                // Listing is idempotent. Retire the failed TLS control
                // session and allow exactly ONE retry with a fresh TLS
                // handshake, unchanged certificate validation and PROT P.
                self.session
                    .reconnect()
                    .await
                    .context("re-authenticate FTPS after data-channel TLS 522")?;
                self.list_dir_once(path)
                    .await
                    .context("FTPS LIST failed after one fresh TLS session retry")
            }
            Err(error) => Err(error),
        }
    }

    async fn rename(&self, from: &str, to: &str) -> Result<()> {
        super::validate_protocol_mutation_path(from)?;
        super::validate_protocol_mutation_path(to)?;
        validate_ftp_command_path(from)?;
        validate_ftp_command_path(to)?;
        // RNTO can replace an existing file on several FTP servers without
        // explicit confirmation. A full parent inventory is mandatory before
        // the destructive command, including hidden names where supported.
        // FTP has no atomic rename-if-absent primitive; concurrency is still
        // a server-side limitation, not a promise that the preflight solves.
        anyhow::ensure!(
            !path_exists_fail_closed(&self.session, to).await?,
            "FTP rename refused: destination already exists"
        );
        let from = from.to_string();
        let to = to.to_string();
        self.session
            .with_stream(move |stream| {
                stream
                    .rename(&from, &to)
                    .with_context(|| format!("FTP RNFR/RNTO {from} -> {to}"))?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, path: &str, recursive: bool) -> Result<()> {
        validate_ftp_command_path(path)?;
        super::validate_protocol_mutation_path(path)?;
        // FTP distinguishes file deletion (DELE) from directory deletion
        // (RMD) and has no native recursive delete command. Recursive removal
        // therefore performs a guarded bottom-up traversal before removing root.
        let path = path.to_string();
        if recursive {
            // Recursive: walk children using a stack of (dir, listing-line)
            // pairs we collect by repeatedly issuing LIST.
            delete_recursive(self.session.clone(), path).await
        } else {
            self.session
                .with_stream(move |stream| {
                    // Try file delete first; if the server says it's a directory,
                    // fall back to RMD. Many servers return distinct codes.
                    match stream.rm(&path) {
                        Ok(()) => Ok(()),
                        Err(error) if file_delete_rejected(ftp_reply_code(&error)) => stream
                            .rmdir(&path)
                            .with_context(|| format!("FTP RMD/DELE {path}")),
                        Err(error) => Err(error).with_context(|| format!("FTP DELE {path}")),
                    }
                })
                .await
        }
    }

    async fn create_dir(&self, path: &str) -> Result<()> {
        super::validate_protocol_mutation_path(path)?;
        validate_ftp_command_path(path)?;
        let path = path.to_string();
        self.session
            .with_stream(move |stream| {
                let result = stream
                    .mkdir(&path)
                    .with_context(|| format!("FTP MKD {path}"));
                // MKD is a single control command. A consumed, explicit 550
                // rejection leaves no pending data-channel or REST state.
                // Return that rejection to the caller without retiring the
                // session. Other failures still retire under the control lock.
                match result {
                    Err(error) if ftp_reply_code(&error) == Some(550) => Ok(Err(error)),
                    other => other.map(Ok),
                }
            })
            .await?
    }

    async fn chmod(&self, path: &str, mode: u32) -> Result<()> {
        super::validate_protocol_mutation_path(path)?;
        validate_ftp_command_path(path)?;
        // Standard FTP has no permission command. Most Unix FTP servers
        // accept `SITE CHMOD <oct> <path>` as a server extension; we try it
        // and surface the server's error if it isn't supported.
        let path = path.to_string();
        self.session
            .with_stream(move |stream| {
                let cmd = format!("SITE CHMOD {:o} {}", mode, path);
                stream.site(&cmd).with_context(|| format!("FTP {cmd}"))?;
                Ok(())
            })
            .await
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            can_chmod: true, // best-effort via SITE CHMOD
            can_symlink: false,
            can_rename: true,
            has_directories: true,
            has_shell: false,
            change_signal: ChangeSignal::MtimeSize,
        }
    }
}

/// A completed bare LIST is a local policy refusal, not an ambiguous
/// control-channel failure. Keep this marker distinct from server errors.
#[derive(Debug)]
struct IncompleteRecursiveListing;

impl std::fmt::Display for IncompleteRecursiveListing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "FTP recursive delete refused: LIST -a unsupported; hidden entries may be omitted",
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

/// Inventory every child before issuing a destructive command. Reuse the
/// strict LIST parser, reject duplicate paths, and bound traversal resources.
/// The callback makes the safety gate independently testable without an FTP
/// daemon; the live adapter supplies protected FTP/FTPS LIST responses.
fn collect_recursive_delete_targets(
    root: &str,
    mut list_directory: impl FnMut(&str) -> Result<(Vec<String>, bool)>,
) -> Result<Vec<(String, bool)>> {
    let mut stack = vec![(root.to_string(), 0usize)];
    let mut visited = std::collections::HashSet::new();
    visited.insert(root.to_string());
    let mut out = Vec::new();
    let mut total_path_bytes = root.len();

    while let Some((directory, depth)) = stack.pop() {
        let (listing, includes_dotfiles) = list_directory(&directory)
            .with_context(|| format!("FTP recursive LIST {directory}"))?;
        require_complete_listing_for_recursive_delete(includes_dotfiles)?;
        anyhow::ensure!(
            listing.len() <= FTP_RECURSIVE_DELETE_MAX_ENTRIES - out.len(),
            "FTP recursive delete refused: maximum entry count exceeded"
        );
        for entry in parse_directory_listing(&directory, listing)? {
            anyhow::ensure!(
                out.len() < FTP_RECURSIVE_DELETE_MAX_ENTRIES,
                "FTP recursive delete refused: maximum entry count exceeded"
            );
            anyhow::ensure!(
                visited.insert(entry.path.clone()),
                "FTP recursive delete refused: duplicate directory entry path"
            );
            total_path_bytes = total_path_bytes
                .checked_add(entry.path.len())
                .context("FTP recursive delete path size overflow")?;
            anyhow::ensure!(
                total_path_bytes <= FTP_RECURSIVE_DELETE_MAX_PATH_BYTES,
                "FTP recursive delete refused: path inventory byte limit exceeded"
            );
            let is_directory = entry.kind == FileKind::Directory;
            if is_directory {
                anyhow::ensure!(
                    depth < FTP_RECURSIVE_DELETE_MAX_DEPTH,
                    "FTP recursive delete refused: maximum directory depth exceeded"
                );
                stack.push((entry.path.clone(), depth + 1));
            }
            out.push((entry.path, is_directory));
        }
    }
    Ok(out)
}

/// Walk the tree without deleting any part of it until the complete bounded
/// inventory succeeds. Existing reverse-order removal is preserved.
async fn delete_recursive(session: Arc<FtpSession>, root: String) -> Result<()> {
    let to_delete = session
        .with_stream({
            let root = root.clone();
            move |stream| {
                let inventory = collect_recursive_delete_targets(&root, |directory| {
                    list_lines_with_dot_visibility(stream, directory)
                });
                // Only a completed LIST with insufficient visibility is
                // known to be synchronized. No mutation has been issued.
                // Keep all transport/parser failures on the retirement path.
                match inventory {
                    Err(error) if error.is::<IncompleteRecursiveListing>() => Ok(Err(error)),
                    other => other.map(Ok),
                }
            }
        })
        .await??;

    session
        .with_stream(move |stream| {
            for (p, is_dir) in to_delete.iter().rev() {
                let res = if *is_dir {
                    stream.rmdir(p)
                } else {
                    stream.rm(p)
                };
                res.with_context(|| format!("FTP delete {p}"))?;
            }
            stream
                .rmdir(&root)
                .with_context(|| format!("FTP RMD {root}"))?;
            Ok(())
        })
        .await
}

#[cfg(test)]
mod ftp_command_fallback_tests {
    use super::{file_delete_rejected, ftp_reply_code, list_option_rejected};

    #[test]
    fn only_explicit_negative_replies_allow_compatibility_fallbacks() {
        for code in [500, 501, 502, 504, 550] {
            assert!(list_option_rejected(Some(code)));
            assert_eq!(file_delete_rejected(Some(code)), code == 550);
        }
        for code in [200, 225, 226, 421, 425, 426, 450, 451, 452, 522, 530, 553] {
            assert!(!list_option_rejected(Some(code)));
            assert!(!file_delete_rejected(Some(code)));
        }
        for kind in [
            std::io::ErrorKind::TimedOut,
            std::io::ErrorKind::ConnectionReset,
            std::io::ErrorKind::UnexpectedEof,
        ] {
            let error = anyhow::Error::new(suppaftp::FtpError::ConnectionError(kind.into()))
                .context("FTP command outcome unavailable");
            assert_eq!(ftp_reply_code(&error), None);
            assert!(!list_option_rejected(ftp_reply_code(&error)));
            assert!(!file_delete_rejected(ftp_reply_code(&error)));
        }
        // Real typed protocol replies survive context and remain distinct
        // from arbitrary error strings which happen to contain a status.
        for code in [500, 550, 421, 426, 530] {
            let response = suppaftp::types::Response::new(
                suppaftp::Status::from(code),
                format!("{code} test reply").into_bytes(),
            );
            let error = anyhow::Error::new(suppaftp::FtpError::UnexpectedResponse(response))
                .context("FTP command rejected");
            assert_eq!(ftp_reply_code(&error), Some(code));
            assert_eq!(
                list_option_rejected(ftp_reply_code(&error)),
                matches!(code, 500 | 550)
            );
            assert_eq!(file_delete_rejected(ftp_reply_code(&error)), code == 550);
        }
        let forged_text = anyhow::anyhow!("550 File unavailable");
        assert_eq!(ftp_reply_code(&forged_text), None);
        assert!(!file_delete_rejected(ftp_reply_code(&forged_text)));
    }
}

#[cfg(test)]
mod ftp_command_path_regressions {
    use super::validate_ftp_command_path;

    #[test]
    fn rejects_protocol_controls_and_empty_targets_before_ftp_commands() {
        for path in [
            "",
            " ",
            "\n",
            "/safe\r\nDELE /unrelated",
            "folder\rfile",
            "folder\nfile",
            "folder\0file",
            "folder\tfile",
            "folder\u{7f}file",
        ] {
            assert!(
                validate_ftp_command_path(path).is_err(),
                "unsafe FTP command path accepted: {path:?}"
            );
        }
    }

    #[test]
    fn preserves_ordinary_unicode_spaces_and_listing_root_aliases() {
        for path in [
            ".",
            "/",
            "/invoices/report čćž 文件 2026.pdf",
            "folder name/child",
        ] {
            assert!(
                validate_ftp_command_path(path).is_ok(),
                "safe FTP command path rejected: {path:?}"
            );
        }
    }
}

#[cfg(test)]
mod ftp_recursive_delete_safety_tests {
    use super::{
        collect_recursive_delete_targets, require_complete_listing_for_recursive_delete,
        IncompleteRecursiveListing, FTP_RECURSIVE_DELETE_MAX_ENTRIES,
    };

    fn file(name: &str) -> String {
        format!("04-27-25  09:09AM       42 {name}")
    }

    fn directory(name: &str) -> String {
        format!("04-27-25  09:09AM       <DIR> {name}")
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

#[cfg(test)]
mod ftp_existence_collision_tests {
    use super::ftp_names_may_alias;

    #[test]
    fn case_aliases_cannot_be_mistaken_for_remote_absence() {
        for (existing, requested) in [
            ("REPORT.txt", "report.txt"),
            (".ENV", ".env"),
            ("Photo.JPG", "PHOTO.jpg"),
            ("RÉSUMÉ.pdf", "résumé.pdf"),
        ] {
            assert!(ftp_names_may_alias(existing, requested));
        }
    }

    #[test]
    fn unrelated_names_are_not_reported_as_conflicts() {
        for (existing, requested) in [
            ("report.txt", "report.csv"),
            (".env.example", ".env"),
            ("notes-1", "notes-2"),
        ] {
            assert!(!ftp_names_may_alias(existing, requested));
        }
    }
}

#[cfg(test)]
mod ftps_handshake_regression {
    use super::is_ftps_data_tls_failure;
    use anyhow::anyhow;

    #[test]
    fn only_explicit_data_tls_522_is_reconnect_eligible() {
        assert!(is_ftps_data_tls_failure(&anyhow!(
            "Invalid response: [0] 522 SSL handshake failed."
        )));
        assert!(is_ftps_data_tls_failure(&anyhow!(
            "FTPS LIST: 522 TLS handshake failed."
        )));
        for error in [
            "530 Not logged in",
            "550 Permission denied",
            "522 Unknown data network protocol",
            "Certificate verify failed",
            "FTP connect timeout",
        ] {
            assert!(!is_ftps_data_tls_failure(&anyhow!("{error}")));
        }
    }
}
