use super::{Capabilities, ChangeSignal, DirEntry, RemoteFs};
use crate::session::ftp::{ftp_reply_code, validate_ftp_command_path};
use crate::session::FtpSession;
use anyhow::{Context, Result};
use async_trait::async_trait;
use std::sync::Arc;

mod listing;
mod mlsd;
mod recursive_delete;
use listing::parse_directory_listing;
use mlsd::parse_mlsd;
use recursive_delete::delete_recursive;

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
/// into absence. A successful parent inventory is the proof source. When a
/// server rejects `LIST -a`, a hidden target needs a complete MLSD inventory
/// before absence can be established.
pub async fn path_exists_fail_closed(session: &Arc<FtpSession>, path: &str) -> Result<bool> {
    if existence_target(path)?.is_none() {
        return Ok(true);
    }
    let path = path.to_string();
    session
        .with_stream(move |stream| path_exists_on_stream(stream, &path))
        .await
}

fn path_exists_on_stream(
    stream: &mut crate::session::ftp::FtpStreamKind,
    path: &str,
) -> Result<bool> {
    let Some((parent, name)) = existence_target(path)? else {
        return Ok(true);
    };
    let (listing, includes_dotfiles) = list_lines_with_dot_visibility(stream, parent)
        .with_context(|| format!("FTP existence LIST {parent}"))?;
    // Never short-circuit on the first matching name: later malformed
    // or duplicate entries make an overwrite/conflict decision unsafe.
    let entries = parse_directory_listing(parent, listing)
        .with_context(|| format!("FTP existence inventory {parent}"))?;
    if entries
        .iter()
        .any(|entry| ftp_names_may_alias(&entry.name, name))
    {
        return Ok(true);
    }
    if name.starts_with('.') && !includes_dotfiles {
        let lines = stream
            .mlsd(parent)
            .with_context(|| format!("FTP existence MLSD {parent}"))?;
        return mlsd_target_exists(parent, name, lines);
    }
    Ok(false)
}

fn mlsd_target_exists(parent: &str, name: &str, lines: Vec<String>) -> Result<bool> {
    let entries = parse_mlsd(parent, lines)?;
    Ok(entries.iter().any(|(path, _)| {
        path.rsplit_once('/')
            .is_some_and(|(_, basename)| ftp_names_may_alias(basename, name))
    }))
}

/// Root always exists for a concrete FTP session. Other operands must name
/// a child; keep relative paths relative to the current working directory.
fn existence_target(path: &str) -> Result<Option<(&str, &str)>> {
    validate_ftp_command_path(path)?;
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok(None);
    }
    let (parent, name) = match trimmed.rsplit_once('/') {
        Some(("", name)) => ("/", name),
        Some((parent, name)) => (parent, name),
        None => (".", trimmed),
    };
    anyhow::ensure!(
        !name.is_empty() && !matches!(name, "." | ".."),
        "FTP existence check requires a concrete target path: {path}"
    );
    Ok(Some((parent, name)))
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
        let from = from.to_string();
        let to = to.to_string();
        self.session
            .with_stream(move |stream| {
                // Keep the destination preflight and rename under one control
                // lock. Other operations on this session cannot interleave.
                if path_exists_on_stream(stream, &to)? {
                    // A completed inventory and local refusal do not poison
                    // the FTP control stream.
                    return Ok(Err(anyhow::anyhow!(
                        "FTP rename refused: destination already exists"
                    )));
                }
                stream
                    .rename(&from, &to)
                    .with_context(|| format!("FTP RNFR/RNTO {from} -> {to}"))?;
                Ok(Ok(()))
            })
            .await?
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
mod ftp_existence_collision_tests {
    use super::{existence_target, ftp_names_may_alias, mlsd_target_exists};

    #[test]
    fn existence_targets_preserve_root_relative_and_unicode_paths() {
        assert_eq!(existence_target("/").unwrap(), None);
        assert_eq!(existence_target("///").unwrap(), None);
        assert_eq!(
            existence_target("report č.txt").unwrap(),
            Some((".", "report č.txt"))
        );
        assert_eq!(
            existence_target("/folder/file.txt/").unwrap(),
            Some(("/folder", "file.txt"))
        );
        assert_eq!(
            existence_target("/file.txt").unwrap(),
            Some(("/", "file.txt"))
        );
        for path in ["", ".", "..", "/folder/..", "/folder/."] {
            assert!(existence_target(path).is_err());
        }
    }

    #[test]
    fn mlsd_hidden_target_requires_a_valid_complete_inventory() {
        let lines = vec![
            "type=file; .ENV".to_string(),
            "type=dir; folder".to_string(),
        ];
        assert!(mlsd_target_exists("/root", ".env", lines.clone()).unwrap());
        assert!(!mlsd_target_exists("/root", ".other", lines).unwrap());
        for rows in [
            vec!["type=file; .ENV", "type=file; .ENV"],
            vec!["type=file; .ENV", "size=1; invalid"],
        ] {
            assert!(mlsd_target_exists(
                "/root",
                ".env",
                rows.into_iter().map(str::to_string).collect()
            )
            .is_err());
        }
    }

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
