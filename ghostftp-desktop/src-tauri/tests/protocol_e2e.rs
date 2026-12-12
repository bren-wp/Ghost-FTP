// Ghost FTP by Brendigo
#[path = "protocol_e2e/ftp_mutations.rs"]
mod ftp_mutations;
#[path = "protocol_e2e/lifecycle.rs"]
mod lifecycle;

use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use ghostftp_lib::profiles::{AuthMethod, ConnectionProfile};
use ghostftp_lib::remotefs::{ftp::FtpFs, sftp::SftpFs, FileKind, RemoteFs};
use ghostftp_lib::session::ftp::FtpTransferControl;
use ghostftp_lib::session::{open_session, HostDecision, HostKeyVerifier, HostPromptKind, Session};
use sha2::Digest;
use std::io::{Cursor, Read, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use uuid::Uuid;

#[derive(Clone, Copy)]
struct FixedVerifier(HostDecision);

#[async_trait]
impl HostKeyVerifier for FixedVerifier {
    async fn decide(
        &self,
        _host: &str,
        _port: u16,
        _key_type: &str,
        _fingerprint: &str,
        _stored_fingerprint: Option<&str>,
        _kind: HostPromptKind,
    ) -> Result<HostDecision, russh::Error> {
        Ok(self.0)
    }
}

#[derive(Clone)]
struct MismatchTrackingVerifier {
    decision: HostDecision,
    saw_mismatch: Arc<AtomicBool>,
    saw_stored_fingerprint: Arc<AtomicBool>,
}

impl MismatchTrackingVerifier {
    fn new(decision: HostDecision) -> (Self, Arc<AtomicBool>, Arc<AtomicBool>) {
        let saw_mismatch = Arc::new(AtomicBool::new(false));
        let saw_stored_fingerprint = Arc::new(AtomicBool::new(false));
        (
            Self {
                decision,
                saw_mismatch: Arc::clone(&saw_mismatch),
                saw_stored_fingerprint: Arc::clone(&saw_stored_fingerprint),
            },
            saw_mismatch,
            saw_stored_fingerprint,
        )
    }
}

#[async_trait]
impl HostKeyVerifier for MismatchTrackingVerifier {
    async fn decide(
        &self,
        _host: &str,
        _port: u16,
        _key_type: &str,
        _fingerprint: &str,
        stored_fingerprint: Option<&str>,
        kind: HostPromptKind,
    ) -> Result<HostDecision, russh::Error> {
        self.saw_mismatch
            .store(matches!(kind, HostPromptKind::Mismatch), Ordering::SeqCst);
        self.saw_stored_fingerprint
            .store(stored_fingerprint.is_some(), Ordering::SeqCst);
        Ok(self.decision)
    }
}

const MULTI_CHUNK_E2E_BYTES: usize = 2 * 1024 * 1024 + 257;

// Simulated data (not fake UI progress): deterministic, binary-safe transfer
// payloads spanning the 64 KiB boundary used by native buffered streams.
// Every payload is uploaded and downloaded from real localhost servers.
const CLICK_TRANSFER_SIZES: [usize; 5] = [1, 65535, 65536, 65537, 262147];

fn simulated_transfer_data(size: usize) -> Vec<u8> {
    let mut state = 0xa52b_97d1u32;
    (0..size)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state & 0xff) as u8
        })
        .collect()
}

fn enabled() -> bool {
    std::env::var("GHOSTFTP_PROTOCOL_E2E").as_deref() == Ok("1")
}

fn required(name: &str) -> Result<String> {
    std::env::var(name).with_context(|| format!("missing required E2E variable {name}"))
}

fn port(name: &str) -> Result<u16> {
    required(name)?
        .parse()
        .with_context(|| format!("invalid port in {name}"))
}

fn byte_mismatch(actual: &[u8], expected: &[u8]) -> String {
    let first = actual
        .iter()
        .zip(expected.iter())
        .position(|(actual, expected)| actual != expected)
        .or_else(|| (actual.len() != expected.len()).then_some(actual.len().min(expected.len())));
    format!(
        "actual_len={}, expected_len={}, first_mismatch={first:?}",
        actual.len(),
        expected.len()
    )
}

struct FailAfterWriter {
    limit: usize,
    written: usize,
}

impl Write for FailAfterWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.written >= self.limit {
            return Err(std::io::Error::other(
                "intentional Ghost FTP E2E destination failure",
            ));
        }
        let allowed = (self.limit - self.written).min(buf.len());
        self.written += allowed;
        Ok(allowed)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct FailAfterReader {
    inner: Cursor<Vec<u8>>,
    limit: u64,
}

impl Read for FailAfterReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.inner.position() >= self.limit {
            return Err(std::io::Error::other(
                "intentional Ghost FTP E2E source failure",
            ));
        }
        let remaining = (self.limit - self.inner.position()) as usize;
        let allowed = buf.len().min(remaining);
        std::io::Read::read(&mut self.inner, &mut buf[..allowed])
    }
}

fn profile(
    protocol: &str,
    host: &str,
    port: u16,
    username: &str,
    auth: AuthMethod,
) -> ConnectionProfile {
    ConnectionProfile {
        id: format!("e2e-{}", Uuid::new_v4()),
        name: format!("Ghost FTP {protocol} E2E"),
        protocol: protocol.to_string(),
        host: host.to_string(),
        port,
        username: username.to_string(),
        auth,
        default_remote_path: Some(".".to_string()),
        description: None,
        color: None,
        auto_connect: Some(false),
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
    }
}

async fn ftp_roundtrip(
    protocol: &str,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
) -> Result<()> {
    let p = profile(
        protocol,
        host,
        port,
        username,
        AuthMethod::Password {
            password: password.to_string(),
        },
    );
    let session = open_session(&p, Arc::new(FixedVerifier(HostDecision::Accept))).await?;
    let Session::Ftp(ftp) = session else {
        return Err(anyhow!("{protocol} did not open an FTP session"));
    };
    let fs = FtpFs::new(ftp.clone());

    let base = format!("ghostftp-e2e-{}", Uuid::new_v4().simple());
    let upload = format!("{base}/upload.txt");
    let renamed = format!("{base}/renamed.txt");
    let payload = format!("Ghost FTP {protocol} E2E payload\n").into_bytes();

    fs.create_dir(&base).await.context("FTP mkdir")?;

    let denied_child = format!(
        "ghostftp-e2e-readonly/should-fail-{}",
        Uuid::new_v4().simple()
    );
    let denied = fs
        .create_dir(&denied_child)
        .await
        .expect_err("read-only FTP fixture must reject MKD");
    if !matches!(
        denied.downcast_ref::<suppaftp::FtpError>(),
        Some(suppaftp::FtpError::UnexpectedResponse(response)) if response.status.code() == 550
    ) {
        return Err(denied).context("read-only FTP fixture must return a typed 550 reply");
    }

    // Do not reconnect here: an explicit MKD rejection must leave the
    // authenticated control session available for the next legitimate upload.
    let upload_path = upload.clone();
    let upload_payload = payload.clone();
    ftp.with_stream(move |stream| {
        let mut reader = Cursor::new(upload_payload);
        stream.put_from_reader(&upload_path, &mut reader)?;
        Ok(())
    })
    .await
    .context("FTP upload")?;

    let listing = fs.list_dir(&base).await.context("FTP list")?;
    if !listing.iter().any(|entry| entry.name == "upload.txt") {
        return Err(anyhow!("{protocol} LIST did not return upload.txt"));
    }

    // On real FTP/FTPS servers, RNTO can silently overwrite an existing
    // destination. Prove the production RemoteFs rejects that command, and
    // that both original byte streams survive unchanged.
    let sentinel = b"existing remote rename destination".to_vec();
    let occupied = renamed.clone();
    let sentinel_to_write = sentinel.clone();
    ftp.with_stream(move |stream| {
        let mut reader = Cursor::new(sentinel_to_write);
        stream.put_from_reader(&occupied, &mut reader)?;
        Ok(())
    })
    .await
    .context("FTP seed existing rename destination")?;

    if fs.rename(&upload, &renamed).await.is_ok() {
        return Err(anyhow!("{protocol} rename overwrote existing destination"));
    }
    for (target, expected) in [(&upload, &payload), (&renamed, &sentinel)] {
        let target = target.to_string();
        let bytes = ftp
            .with_stream(move |stream| {
                let mut data = Vec::new();
                stream.retr_to_writer(&target, &mut data)?;
                Ok(data)
            })
            .await
            .context("FTP verify no-overwrite contents")?;
        if bytes.as_slice() != expected.as_slice() {
            return Err(anyhow!(
                "{protocol} failed rename changed existing contents"
            ));
        }
    }
    fs.delete(&renamed, false)
        .await
        .context("FTP remove collision fixture")?;
    fs.rename(&upload, &renamed).await.context("FTP rename")?;

    let download_path = renamed.clone();
    let downloaded = ftp
        .with_stream(move |stream| {
            let mut bytes = Vec::new();
            stream.retr_to_writer(&download_path, &mut bytes)?;
            Ok(bytes)
        })
        .await
        .context("FTP download")?;
    if downloaded != payload {
        return Err(anyhow!("{protocol} download content mismatch"));
    }

    // Edge-case coverage: zero-byte objects and UTF-8 names with spaces must
    // survive create/list/download/delete through the real FTP/FTPS server.
    let zero_path = format!("{base}/zero-byte.bin");
    let zero_upload_path = zero_path.clone();
    ftp.with_stream(move |stream| {
        let mut reader = Cursor::new(Vec::<u8>::new());
        let written = stream.put_from_reader(&zero_upload_path, &mut reader)?;
        if written != 0 {
            return Err(anyhow!("zero-byte FTP upload reported {written} bytes"));
        }
        Ok(())
    })
    .await
    .with_context(|| format!("{protocol} zero-byte upload"))?;

    let zero_size_path = zero_path.clone();
    let zero_size = ftp
        .with_stream(move |stream| Ok(stream.size(&zero_size_path)? as u64))
        .await
        .with_context(|| format!("{protocol} zero-byte stat"))?;
    if zero_size != 0 {
        return Err(anyhow!("{protocol} zero-byte upload has size {zero_size}"));
    }

    let unicode_name = "čćžšđ 文件 name.txt";
    let unicode_path = format!("{base}/{unicode_name}");
    let unicode_payload = "Ghost FTP UTF-8 remote name payload\n".as_bytes().to_vec();
    let unicode_upload_path = unicode_path.clone();
    let unicode_upload_payload = unicode_payload.clone();
    ftp.with_stream(move |stream| {
        let mut reader = Cursor::new(unicode_upload_payload);
        stream.put_from_reader(&unicode_upload_path, &mut reader)?;
        Ok(())
    })
    .await
    .with_context(|| format!("{protocol} Unicode-name upload"))?;

    let edge_listing = fs
        .list_dir(&base)
        .await
        .with_context(|| format!("{protocol} Unicode-name list"))?;
    if !edge_listing.iter().any(|entry| entry.name == unicode_name) {
        return Err(anyhow!(
            "{protocol} LIST did not preserve Unicode remote name"
        ));
    }

    let unicode_download_path = unicode_path.clone();
    let unicode_downloaded = ftp
        .with_stream(move |stream| {
            let mut bytes = Vec::new();
            stream.retr_to_writer(&unicode_download_path, &mut bytes)?;
            Ok(bytes)
        })
        .await
        .with_context(|| format!("{protocol} Unicode-name download"))?;
    if unicode_downloaded != unicode_payload {
        return Err(anyhow!("{protocol} Unicode-name download content mismatch"));
    }

    // Real FTP/FTPS click-path matrix: upload, list, rename, download,
    // verify EVERY byte and delete for nonaligned/boundary binary sizes.
    for size in CLICK_TRANSFER_SIZES {
        let raw = simulated_transfer_data(size);
        let initial = format!("{base}/matrix-{size}.bin");
        let moved = format!("{base}/matrix-{size}-renamed.bin");
        let up_path = initial.clone();
        let up_bytes = raw.clone();
        ftp.with_stream(move |stream| {
            let mut reader = Cursor::new(up_bytes);
            let written = stream.put_from_reader(&up_path, &mut reader)?;
            if written as usize != size {
                return Err(anyhow!(
                    "binary upload count mismatch at size {size}: {written}"
                ));
            }
            Ok(())
        })
        .await
        .with_context(|| format!("{protocol} binary upload {size}"))?;
        let listing = fs.list_dir(&base).await.context("binary upload listing")?;
        if !listing
            .iter()
            .any(|entry| entry.name == format!("matrix-{size}.bin"))
        {
            return Err(anyhow!(
                "{protocol} binary upload missing from listing ({size})"
            ));
        }
        fs.rename(&initial, &moved)
            .await
            .with_context(|| format!("{protocol} binary rename {size}"))?;
        let down_path = moved.clone();
        let downloaded = ftp
            .with_stream(move |stream| {
                let mut bytes = Vec::new();
                stream.retr_to_writer(&down_path, &mut bytes)?;
                Ok(bytes)
            })
            .await
            .with_context(|| format!("{protocol} binary download {size}"))?;
        if downloaded != raw {
            return Err(anyhow!(
                "{protocol} binary mismatch at {size}: {}",
                byte_mismatch(&downloaded, &raw)
            ));
        }
        fs.delete(&moved, false)
            .await
            .context("binary transfer cleanup")?;
    }

    // Exercise the same SuppaFTP 12 restart + transfer-stream primitives production
    // pause/resume uses. The non-aligned multi-MiB payload crosses many 64/256 KiB
    // boundaries and leaves a final tail instead of ending exactly on a chunk edge. An interrupted transfer deliberately reconnects before
    // the next command: if the server completed the data socket just before ABOR,
    // SuppaFTP can consume the queued 226 as the ABOR reply and leave the ABOR
    // 225 queued. A fresh authenticated control connection removes that race
    // while preserving the server-confirmed byte offset.
    let resume_path = format!("{base}/resume.bin");
    let resume_payload: Vec<u8> = (0..MULTI_CHUNK_E2E_BYTES)
        .map(|index| ((index * 19 + 23) % 251) as u8)
        .collect();
    let pause_after = 128 * 1024u64;

    let upload_path = resume_path.clone();
    let upload_payload = resume_payload.clone();
    let upload_pause = ftp
        .with_stream(move |stream| {
            let mut reader = Cursor::new(upload_payload);
            stream.stor_resumable(&upload_path, 0, &mut reader, |transferred| {
                if transferred >= pause_after {
                    FtpTransferControl::Pause
                } else {
                    FtpTransferControl::Continue
                }
            })
        })
        .await
        .with_context(|| format!("{protocol} ABOR partial upload"))?;
    // Bytes accepted by the local data socket can be ahead of bytes the FTP
    // server has durably committed when ABOR closes the transfer. The
    // production resumable path therefore reports the server-confirmed SIZE,
    // which may legitimately be below the local pause threshold. Some servers
    // discard the interrupted STOR entirely, in which case zero is the only
    // safe restart offset and Ghost FTP deliberately restarts from the start.
    if upload_pause.control != FtpTransferControl::Pause || upload_pause.transferred > pause_after {
        return Err(anyhow!(
            "{protocol} upload did not report a valid server-committed pause offset"
        ));
    }
    ftp.reconnect()
        .await
        .with_context(|| format!("{protocol} reconnect after paused upload"))?;

    let upload_path = resume_path.clone();
    let upload_payload = resume_payload.clone();
    let upload_offset = upload_pause.transferred;
    let (mut upload_done, needs_fresh_restart) = ftp
        .with_stream(move |stream| {
            if upload_offset > 0 {
                let remote_size = stream.size(&upload_path)? as u64;
                if remote_size != upload_offset {
                    return Err(anyhow!(
                        "remote prefix mismatch before FTP resume: {remote_size} != {upload_offset}"
                    ));
                }
            }

            let expected_len = upload_payload.len() as u64;
            let mut reader = Cursor::new(upload_payload);
            std::io::Seek::seek(&mut reader, SeekFrom::Start(upload_offset))?;
            let outcome =
                stream.stor_resumable(&upload_path, upload_offset, &mut reader, |_| {
                    FtpTransferControl::Continue
                })?;

            let needs_fresh_restart = if outcome.control == FtpTransferControl::Continue {
                match stream.size(&upload_path).ok().map(|size| size as u64) {
                    Some(size) => size != expected_len,
                    None => upload_offset > 0,
                }
            } else {
                false
            };

            Ok((outcome, needs_fresh_restart))
        })
        .await
        .with_context(|| format!("{protocol} verify resumed upload result"))?;

    if needs_fresh_restart {
        ftp.reconnect()
            .await
            .with_context(|| format!("{protocol} reconnect before full upload retry"))?;

        let restart_path = resume_path.clone();
        let restart_payload = resume_payload.clone();
        upload_done = ftp
            .with_stream(move |stream| {
                let expected_len = restart_payload.len() as u64;
                let mut reader = Cursor::new(restart_payload);
                let written = stream.put_from_reader(&restart_path, &mut reader)?;
                if written != expected_len {
                    return Err(anyhow!(
                        "fresh-session FTP recovery wrote {written} bytes, expected {expected_len}"
                    ));
                }
                let verified = stream.size(&restart_path)? as u64;
                if verified != expected_len {
                    return Err(anyhow!(
                        "fresh-session FTP restart verification mismatch: {verified} != {expected_len}"
                    ));
                }
                Ok(ghostftp_lib::session::ftp::FtpTransferOutcome {
                    transferred: expected_len,
                    control: FtpTransferControl::Continue,
                })
            })
            .await
            .with_context(|| format!("{protocol} trusted full upload retry on fresh session"))?;
    }
    if upload_done.control != FtpTransferControl::Continue
        || upload_done.transferred != resume_payload.len() as u64
    {
        return Err(anyhow!("{protocol} resumed upload length mismatch"));
    }

    // Verify upload resume independently before using the same file to test
    // download resume. This keeps a corrupt resumed upload result from being
    // misdiagnosed later as a REST+RETR failure.
    let verify_upload_path = resume_path.clone();
    let uploaded_bytes = ftp
        .with_stream(move |stream| {
            let mut bytes = Vec::new();
            stream.retr_to_writer(&verify_upload_path, &mut bytes)?;
            Ok(bytes)
        })
        .await
        .with_context(|| format!("{protocol} verify resumed upload content"))?;
    if uploaded_bytes != resume_payload {
        return Err(anyhow!(
            "{protocol} resumed upload content mismatch ({})",
            byte_mismatch(&uploaded_bytes, &resume_payload)
        ));
    }

    let download_path = resume_path.clone();
    let download_pause = ftp
        .with_stream(move |stream| {
            let mut bytes = Vec::new();
            let outcome = stream.retr_resumable(&download_path, 0, &mut bytes, |transferred| {
                if transferred >= pause_after {
                    FtpTransferControl::Pause
                } else {
                    FtpTransferControl::Continue
                }
            })?;
            Ok((outcome, bytes))
        })
        .await
        .with_context(|| format!("{protocol} ABOR partial download"))?;
    if download_pause.0.control != FtpTransferControl::Pause
        || download_pause.0.transferred != download_pause.1.len() as u64
    {
        return Err(anyhow!(
            "{protocol} download did not stop at its committed local prefix"
        ));
    }
    ftp.reconnect()
        .await
        .with_context(|| format!("{protocol} reconnect after paused download"))?;

    let download_path = resume_path.clone();
    let download_offset = download_pause.0.transferred;
    let mut rebuilt = download_pause.1;
    let download_done = ftp
        .with_stream(move |stream| {
            stream
                .retr_resumable(&download_path, download_offset, &mut rebuilt, |_| {
                    FtpTransferControl::Continue
                })
                .map(|outcome| (outcome, rebuilt))
        })
        .await
        .with_context(|| format!("{protocol} REST + RETR download resume"))?;
    if download_done.0.control != FtpTransferControl::Continue || download_done.1 != resume_payload
    {
        return Err(anyhow!(
            "{protocol} resumed download content mismatch ({})",
            byte_mismatch(&download_done.1, &resume_payload)
        ));
    }

    // Cancel uses the same cooperative ABOR path as Pause but intentionally
    // keeps a distinct control result. Production retires the interrupted
    // control connection before any subsequent command, so verify the fresh
    // authenticated session can immediately inspect the canceled target.
    let cancel_path = format!("{base}/cancel.bin");
    let cancel_payload = resume_payload.clone();
    let cancel_path_for_transfer = cancel_path.clone();
    let cancel_outcome = ftp
        .with_stream(move |stream| {
            let mut reader = Cursor::new(cancel_payload);
            stream.stor_resumable(&cancel_path_for_transfer, 0, &mut reader, |transferred| {
                if transferred >= 64 * 1024 {
                    FtpTransferControl::Cancel
                } else {
                    FtpTransferControl::Continue
                }
            })
        })
        .await
        .with_context(|| format!("{protocol} cooperative upload cancel"))?;
    if cancel_outcome.control != FtpTransferControl::Cancel {
        return Err(anyhow!("{protocol} cancel did not return Cancel control"));
    }
    ftp.reconnect()
        .await
        .with_context(|| format!("{protocol} reconnect after canceled upload"))?;
    let cancel_path_for_size = cancel_path.clone();
    ftp.with_stream(move |stream| {
        let _ = stream.size(&cancel_path_for_size)?;
        Ok(())
    })
    .await
    .with_context(|| format!("{protocol} fresh control channel after ABOR"))?;

    // I/O failures must retire the raw data stream and the control connection
    // before the next command. This avoids carrying an ABOR/completion reply
    // race into unrelated work on the session.
    let download_failure_path = resume_path.clone();
    let download_failure = ftp
        .with_stream(move |stream| {
            let mut writer = FailAfterWriter {
                limit: 96 * 1024,
                written: 0,
            };
            stream.retr_resumable(&download_failure_path, 0, &mut writer, |_| {
                FtpTransferControl::Continue
            })
        })
        .await;
    if download_failure.is_ok() {
        return Err(anyhow!(
            "{protocol} download destination failure unexpectedly succeeded"
        ));
    }
    ftp.reconnect()
        .await
        .with_context(|| format!("{protocol} reconnect after download I/O failure"))?;
    let resume_path_after_download_error = resume_path.clone();
    ftp.with_stream(move |stream| {
        let _ = stream.size(&resume_path_after_download_error)?;
        Ok(())
    })
    .await
    .with_context(|| format!("{protocol} fresh control channel after download I/O failure"))?;

    let io_failure_path = format!("{base}/io-failure.bin");
    let io_failure_target = io_failure_path.clone();
    let io_failure_payload = resume_payload.clone();
    let upload_failure = ftp
        .with_stream(move |stream| {
            let mut reader = FailAfterReader {
                inner: Cursor::new(io_failure_payload),
                limit: 96 * 1024,
            };
            stream.stor_resumable(&io_failure_target, 0, &mut reader, |_| {
                FtpTransferControl::Continue
            })
        })
        .await;
    if upload_failure.is_ok() {
        return Err(anyhow!(
            "{protocol} upload source failure unexpectedly succeeded"
        ));
    }
    ftp.reconnect()
        .await
        .with_context(|| format!("{protocol} reconnect after upload I/O failure"))?;
    let io_failure_path_for_size = io_failure_path.clone();
    ftp.with_stream(move |stream| {
        let _ = stream.size(&io_failure_path_for_size)?;
        Ok(())
    })
    .await
    .with_context(|| format!("{protocol} fresh control channel after upload I/O failure"))?;

    fs.delete(&renamed, false)
        .await
        .context("FTP delete file")?;
    fs.delete(&zero_path, false)
        .await
        .context("FTP delete zero-byte file")?;
    fs.delete(&unicode_path, false)
        .await
        .context("FTP delete Unicode-name file")?;
    fs.delete(&resume_path, false)
        .await
        .context("FTP delete resume file")?;
    fs.delete(&cancel_path, false)
        .await
        .context("FTP delete canceled file")?;
    fs.delete(&io_failure_path, false)
        .await
        .context("FTP delete I/O failure file")?;
    ftp_mutations::verify_same_session_mutations(&ftp, &fs, &base).await?;
    fs.delete(&base, false)
        .await
        .context("FTP delete directory")?;

    ftp.with_stream(|stream| {
        stream.quit();
        Ok(())
    })
    .await?;

    Ok(())
}

async fn sftp_password_roundtrip(
    host: &str,
    port: u16,
    username: &str,
    password: &str,
) -> Result<()> {
    let p = profile(
        "sftp",
        host,
        port,
        username,
        AuthMethod::Password {
            password: password.to_string(),
        },
    );

    // The CI fixture pre-seeds known_hosts with a different key for this
    // exact host:port. Prove a changed key is surfaced as Mismatch with the
    // previous fingerprint and is rejected when the user chooses Reject.
    let (reject_verifier, saw_mismatch, saw_stored_fingerprint) =
        MismatchTrackingVerifier::new(HostDecision::Reject);
    let rejected = open_session(&p, Arc::new(reject_verifier)).await;
    if rejected.is_ok()
        || !saw_mismatch.load(Ordering::SeqCst)
        || !saw_stored_fingerprint.load(Ordering::SeqCst)
    {
        return Err(anyhow!(
            "SFTP changed host key did not fail closed as a fingerprint mismatch"
        ));
    }

    // An explicit Trust decision for a mismatch must replace the stale
    // known_hosts entry. A subsequent connection uses a rejecting verifier:
    // it can succeed only if the new server key now short-circuits as Match.
    let (trust_verifier, saw_trust_mismatch, saw_trust_stored_fingerprint) =
        MismatchTrackingVerifier::new(HostDecision::Trust);
    open_session(&p, Arc::new(trust_verifier))
        .await
        .context("SFTP trust changed host key")?;
    if !saw_trust_mismatch.load(Ordering::SeqCst)
        || !saw_trust_stored_fingerprint.load(Ordering::SeqCst)
    {
        return Err(anyhow!(
            "SFTP Trust did not observe the changed stored host fingerprint"
        ));
    }

    let session = open_session(&p, Arc::new(FixedVerifier(HostDecision::Reject)))
        .await
        .context("SFTP password connect after trusted key replacement")?;
    let Session::Ssh(ssh) = session else {
        return Err(anyhow!("SFTP did not open an SSH session"));
    };
    let fs = SftpFs::new(ssh.clone());

    let base = format!("ghostftp-e2e-{}", Uuid::new_v4().simple());
    let upload = format!("{base}/upload.txt");
    let renamed = format!("{base}/renamed.txt");
    let payload = b"Ghost FTP SFTP E2E payload\n".to_vec();

    fs.create_dir(&base).await.context("SFTP mkdir")?;

    let denied_child = format!(
        "ghostftp-e2e-readonly/should-fail-{}",
        Uuid::new_v4().simple()
    );
    if fs.create_dir(&denied_child).await.is_ok() {
        return Err(anyhow!(
            "SFTP unexpectedly created a directory inside the read-only fixture"
        ));
    }

    let cell = ssh.ensure_sftp().await?;
    let mut remote = {
        let sftp = cell.lock().await;
        sftp.create(&upload).await.context("SFTP create upload")?
    };
    remote.write_all(&payload).await.context("SFTP upload")?;
    remote.flush().await?;

    let listing = fs.list_dir(&base).await.context("SFTP list")?;
    if !listing.iter().any(|entry| entry.name == "upload.txt") {
        return Err(anyhow!("SFTP list did not return upload.txt"));
    }

    fs.chmod(&upload, 0o640).await.context("SFTP chmod")?;
    // A real OpenSSH SFTP server may replace existing files during rename.
    // Seed a destination, assert the API refuses it, then verify neither file
    // was changed before a normal non-colliding rename.
    let sentinel = b"preserve existing SFTP destination".to_vec();
    let cell = ssh.ensure_sftp().await?;
    let mut conflict_file = {
        let sftp = cell.lock().await;
        sftp.create(&renamed)
            .await
            .context("SFTP seed rename conflict")?
    };
    conflict_file.write_all(&sentinel).await?;
    conflict_file.flush().await?;
    drop(conflict_file);
    if fs.rename(&upload, &renamed).await.is_ok() {
        return Err(anyhow!("SFTP rename overwrote an existing remote file"));
    }
    for (target, expected) in [(&upload, &payload), (&renamed, &sentinel)] {
        let cell = ssh.ensure_sftp().await?;
        let mut handle = {
            let sftp = cell.lock().await;
            sftp.open(target)
                .await
                .context("SFTP open protected rename file")?
        };
        let mut bytes = Vec::new();
        handle.read_to_end(&mut bytes).await?;
        if bytes.as_slice() != expected.as_slice() {
            return Err(anyhow!("SFTP collision mutated the original file bytes"));
        }
    }
    fs.delete(&renamed, false)
        .await
        .context("SFTP cleanup collision fixture")?;
    fs.rename(&upload, &renamed).await.context("SFTP rename")?;

    let cell = ssh.ensure_sftp().await?;
    let (mut remote, mode) = {
        let sftp = cell.lock().await;
        let mode = sftp
            .metadata(&renamed)
            .await
            .context("SFTP stat after chmod")?
            .permissions
            .unwrap_or(0)
            & 0o777;
        let file = sftp.open(&renamed).await.context("SFTP open download")?;
        (file, mode)
    };
    if mode != 0o640 {
        return Err(anyhow!(
            "SFTP chmod mismatch: expected 0640, got {mode:04o}"
        ));
    }

    let mut downloaded = Vec::new();
    remote
        .read_to_end(&mut downloaded)
        .await
        .context("SFTP download")?;
    if downloaded != payload {
        return Err(anyhow!("SFTP download content mismatch"));
    }

    // Edge-case coverage mirrors FTP/FTPS: zero-byte objects and UTF-8 names
    // with spaces must survive real OpenSSH internal-sftp operations.
    let zero_path = format!("{base}/zero-byte.bin");
    let cell = ssh.ensure_sftp().await?;
    let mut zero_remote = {
        let sftp = cell.lock().await;
        sftp.create(&zero_path)
            .await
            .context("SFTP create zero-byte file")?
    };
    zero_remote
        .flush()
        .await
        .context("SFTP flush zero-byte file")?;
    drop(zero_remote);

    let cell = ssh.ensure_sftp().await?;
    let zero_size = {
        let sftp = cell.lock().await;
        sftp.metadata(&zero_path)
            .await
            .context("SFTP stat zero-byte file")?
            .size
            .unwrap_or(0)
    };
    if zero_size != 0 {
        return Err(anyhow!("SFTP zero-byte upload has size {zero_size}"));
    }

    let unicode_name = "čćžšđ 文件 name.txt";
    let unicode_path = format!("{base}/{unicode_name}");
    let unicode_payload = "Ghost FTP UTF-8 remote name payload\n".as_bytes().to_vec();
    let cell = ssh.ensure_sftp().await?;
    let mut unicode_remote = {
        let sftp = cell.lock().await;
        sftp.create(&unicode_path)
            .await
            .context("SFTP create Unicode-name file")?
    };
    unicode_remote
        .write_all(&unicode_payload)
        .await
        .context("SFTP upload Unicode-name file")?;
    unicode_remote.flush().await?;
    drop(unicode_remote);

    let edge_listing = fs.list_dir(&base).await.context("SFTP Unicode-name list")?;
    if !edge_listing.iter().any(|entry| entry.name == unicode_name) {
        return Err(anyhow!("SFTP list did not preserve Unicode remote name"));
    }

    let cell = ssh.ensure_sftp().await?;
    let mut unicode_remote = {
        let sftp = cell.lock().await;
        sftp.open(&unicode_path)
            .await
            .context("SFTP open Unicode-name file")?
    };
    let mut unicode_downloaded = Vec::new();
    unicode_remote
        .read_to_end(&mut unicode_downloaded)
        .await
        .context("SFTP download Unicode-name file")?;
    if unicode_downloaded != unicode_payload {
        return Err(anyhow!("SFTP Unicode-name download content mismatch"));
    }

    // Real SFTP click-path matrix: create/upload, list, rename, download,
    // verify binary data and remove via the same production RemoteFs actions.
    for size in CLICK_TRANSFER_SIZES {
        let original = format!("{base}/matrix-{size}.bin");
        let renamed = format!("{base}/matrix-{size}-renamed.bin");
        let raw = simulated_transfer_data(size);
        let cell = ssh.ensure_sftp().await?;
        let mut out = {
            let sftp = cell.lock().await;
            sftp.create(&original).await.context("SFTP binary create")?
        };
        out.write_all(&raw).await.context("SFTP binary upload")?;
        out.flush().await.context("SFTP binary flush")?;
        drop(out);
        let listing = fs.list_dir(&base).await.context("SFTP binary listing")?;
        if !listing
            .iter()
            .any(|entry| entry.name == format!("matrix-{size}.bin"))
        {
            return Err(anyhow!("SFTP binary upload missing from listing ({size})"));
        }
        fs.rename(&original, &renamed)
            .await
            .context("SFTP binary rename")?;
        let cell = ssh.ensure_sftp().await?;
        let mut incoming = {
            let sftp = cell.lock().await;
            sftp.open(&renamed).await.context("SFTP binary open")?
        };
        let mut bytes = Vec::new();
        incoming
            .read_to_end(&mut bytes)
            .await
            .context("SFTP binary download")?;
        if bytes != raw {
            return Err(anyhow!(
                "SFTP binary mismatch at {size}: {}",
                byte_mismatch(&bytes, &raw)
            ));
        }
        drop(incoming);
        fs.delete(&renamed, false)
            .await
            .context("SFTP binary cleanup")?;
    }

    // Prove the exact SFTP primitives used by production pause/resume against
    // a real OpenSSH internal-sftp server. The non-aligned multi-MiB payload
    // crosses repeated transfer-chunk boundaries: reopen a partial remote file without
    // truncating it, seek both sides to the committed byte and append the rest.
    let resume_path = format!("{base}/resume.bin");
    let resume_payload: Vec<u8> = (0..MULTI_CHUNK_E2E_BYTES)
        .map(|index| ((index * 31 + 17) % 251) as u8)
        .collect();
    let resume_offset = 128 * 1024;

    let cell = ssh.ensure_sftp().await?;
    let mut partial = {
        let sftp = cell.lock().await;
        sftp.create(&resume_path)
            .await
            .context("SFTP create resume target")?
    };
    partial
        .write_all(&resume_payload[..resume_offset])
        .await
        .context("SFTP seed partial upload")?;
    partial.flush().await?;
    drop(partial);

    let cell = ssh.ensure_sftp().await?;
    let mut resumed_remote = {
        let sftp = cell.lock().await;
        let metadata = sftp
            .metadata(&resume_path)
            .await
            .context("SFTP stat partial upload")?;
        if metadata.size.unwrap_or(0) != resume_offset as u64 {
            return Err(anyhow!("SFTP partial upload size mismatch before resume"));
        }
        sftp.open_with_flags(&resume_path, russh_sftp::protocol::OpenFlags::WRITE)
            .await
            .context("SFTP reopen partial upload for resume")?
    };
    resumed_remote
        .seek(SeekFrom::Start(resume_offset as u64))
        .await
        .context("SFTP seek remote upload to committed offset")?;
    resumed_remote
        .write_all(&resume_payload[resume_offset..])
        .await
        .context("SFTP append resumed upload")?;
    resumed_remote.flush().await?;
    drop(resumed_remote);

    // Download from a non-zero remote offset too. This is the inverse primitive
    // used when a local partial download already contains the committed prefix.
    let cell = ssh.ensure_sftp().await?;
    let mut resumed_download = {
        let sftp = cell.lock().await;
        sftp.open(&resume_path)
            .await
            .context("SFTP reopen completed upload for ranged download")?
    };
    resumed_download
        .seek(SeekFrom::Start(resume_offset as u64))
        .await
        .context("SFTP seek remote download to committed offset")?;
    let mut rebuilt = resume_payload[..resume_offset].to_vec();
    resumed_download
        .read_to_end(&mut rebuilt)
        .await
        .context("SFTP ranged download remainder")?;
    if rebuilt != resume_payload {
        return Err(anyhow!("SFTP byte-range resume content mismatch"));
    }

    // Regression: recursively removing a directory containing a symlink
    // must unlink the symlink, never walk into the target directory.
    let preserved = format!("{base}/preserved");
    let sentinel = format!("{preserved}/sentinel.txt");
    let trash = format!("{base}/trash");
    let nested_link = format!("{trash}/outside-link");
    let root_link = format!("{base}/root-link");
    fs.create_dir(&preserved)
        .await
        .context("SFTP mkdir preserved")?;
    fs.create_dir(&trash).await.context("SFTP mkdir trash")?;
    // OpenSSH requires CREATE before WRITE; keep the regression fixture
    // independent of assumptions about SFTP server-specific write modes.
    let cell = ssh.ensure_sftp().await?;
    let mut sentinel_remote = {
        let sftp = cell.lock().await;
        sftp.create(&sentinel)
            .await
            .context("SFTP create preserved sentinel")?
    };
    sentinel_remote
        .write_all(b"must stay intact")
        .await
        .context("SFTP write preserved sentinel")?;
    sentinel_remote
        .flush()
        .await
        .context("SFTP flush preserved sentinel")?;
    drop(sentinel_remote);
    {
        let sftp = cell.lock().await;
        sftp.symlink("../preserved", &nested_link)
            .await
            .context("SFTP create nested directory symlink")?;
        sftp.symlink("preserved", &root_link)
            .await
            .context("SFTP create root directory symlink")?;
    }
    fs.delete(&trash, true)
        .await
        .context("SFTP recursive delete must not follow nested symlink")?;
    fs.delete(&root_link, true)
        .await
        .context("SFTP recursive delete must unlink selected root symlink")?;
    {
        let cell = ssh.ensure_sftp().await?;
        let sftp = cell.lock().await;
        let bytes = sftp
            .read(&sentinel)
            .await
            .context("SFTP sentinel disappeared after symlink delete")?;
        if bytes != b"must stay intact" {
            return Err(anyhow!("SFTP recursive symlink delete changed sentinel"));
        }
    }
    fs.delete(&sentinel, false)
        .await
        .context("SFTP cleanup sentinel")?;
    fs.delete(&preserved, false)
        .await
        .context("SFTP cleanup preserved directory")?;

    fs.delete(&renamed, false)
        .await
        .context("SFTP delete file")?;
    fs.delete(&zero_path, false)
        .await
        .context("SFTP delete zero-byte file")?;
    fs.delete(&unicode_path, false)
        .await
        .context("SFTP delete Unicode-name file")?;
    fs.delete(&resume_path, false)
        .await
        .context("SFTP delete resume file")?;
    fs.delete(&base, false)
        .await
        .context("SFTP delete directory")?;

    Ok(())
}

async fn sftp_key_auth(
    host: &str,
    port: u16,
    username: &str,
    key_path: &str,
    passphrase: &str,
) -> Result<()> {
    let p = profile(
        "sftp",
        host,
        port,
        username,
        AuthMethod::Key {
            path: key_path.to_string(),
            passphrase: Some(passphrase.to_string()),
        },
    );
    let session = open_session(&p, Arc::new(FixedVerifier(HostDecision::Accept)))
        .await
        .context("SFTP encrypted private-key connect")?;
    let Session::Ssh(ssh) = session else {
        return Err(anyhow!("SFTP key auth did not open an SSH session"));
    };
    let fs = SftpFs::new(ssh);
    fs.list_dir(".")
        .await
        .context("SFTP key-auth directory listing")?;
    Ok(())
}

/// Verifies the production FTP LIST parser over a real authenticated FTP
/// control connection and socket-backed passive data channel. The fixture
/// emits IIS-style bytes but does NOT claim real Microsoft IIS compatibility.
async fn ftp_dos_listing_roundtrip(
    port_number: u16,
    user: &str,
    password: &str,
    malformed: bool,
) -> Result<()> {
    let p = profile(
        "ftp",
        "127.0.0.1",
        port_number,
        user,
        AuthMethod::Password {
            password: password.to_string(),
        },
    );
    let session = open_session(&p, Arc::new(FixedVerifier(HostDecision::Accept))).await?;
    let Session::Ftp(ftp) = session else {
        return Err(anyhow!("DOS fixture did not open an FTP session"));
    };
    if malformed {
        // Prove the bad row really arrived across the FTP data channel
        // before asserting that the production listing rejects it.
        let raw = ftp
            .with_stream(|stream| stream.list(Some(".")))
            .await
            .context("read raw malformed MS-DOS LIST through FTP")?;
        if !raw.iter().any(|row| row.contains("09:99AM")) {
            return Err(anyhow!(
                "malformed DOS fixture did not send its invalid row"
            ));
        }
    }
    let fs = FtpFs::new(ftp);
    let result = fs.list_dir(".").await;
    if malformed {
        let error = result
            .err()
            .ok_or_else(|| anyhow!("malformed MS-DOS LIST was silently accepted as complete"))?;
        if !format!("{error:#}").contains("unsupported or ambiguous") {
            return Err(anyhow!(
                "unexpected MS-DOS LIST rejection category: {error:#}"
            ));
        }
        return Ok(());
    }
    let entries = result.context("real socket-backed DOS LIST")?;
    if entries.len() != 3 {
        return Err(anyhow!(
            "expected 3 real DOS LIST entries, got {}",
            entries.len()
        ));
    }
    let unicode = entries
        .iter()
        .find(|entry| entry.name == "report čćž 文件 with spaces.txt")
        .ok_or_else(|| anyhow!("Unicode IIS-style file was not returned"))?;
    if unicode.size != 427 || !matches!(unicode.kind, FileKind::File) {
        return Err(anyhow!(
            "DOS file metadata/kind did not survive real data channel"
        ));
    }
    let folder = entries
        .iter()
        .find(|entry| entry.name == "Folder Name")
        .ok_or_else(|| anyhow!("IIS-style directory was not returned"))?;
    if !matches!(folder.kind, FileKind::Directory) {
        return Err(anyhow!("DOS directory was misclassified"));
    }
    if !entries.iter().any(|entry| entry.name == ".htaccess") {
        return Err(anyhow!("hidden IIS-style entry was lost in data channel"));
    }
    Ok(())
}

/// Real FTP data/control socket case: the server rejects the initial
/// LIST -a but returns a believable bare LIST omitting a hidden file.
/// Recursive deletion must refuse before removing the visible file.
async fn ftp_rejects_incomplete_recursive_delete(
    port_number: u16,
    user: &str,
    password: &str,
) -> Result<()> {
    let p = profile(
        "ftp",
        "127.0.0.1",
        port_number,
        user,
        AuthMethod::Password {
            password: password.to_string(),
        },
    );
    let session = open_session(&p, Arc::new(FixedVerifier(HostDecision::Accept))).await?;
    let Session::Ftp(ftp) = session else {
        return Err(anyhow!("incomplete LIST fixture did not open FTP"));
    };
    let preserved = Arc::clone(&ftp);
    let path = "ghostftp-e2e-safety/visible.txt";
    let before = preserved
        .with_stream(move |stream| stream.size(path))
        .await
        .context("stat real visible file before guarded recursive delete")?;
    if before != 8 {
        return Err(anyhow!("unexpected guarded fixture file size: {before}"));
    }
    let fs = FtpFs::new(ftp);
    let error = fs
        .delete("ghostftp-e2e-safety", true)
        .await
        .expect_err("recursive FTP delete must reject a bare LIST inventory");
    if !format!("{error:#}").contains("hidden entries may be omitted") {
        return Err(anyhow!(
            "recursive delete failed for wrong reason: {error:#}"
        ));
    }
    let after = preserved
        .with_stream(move |stream| stream.size(path))
        .await
        .context("stat real visible file after rejected recursive delete")?;
    if after != before {
        return Err(anyhow!("guarded recursive deletion damaged a visible file"));
    }
    // Read both original files through the same authenticated session,
    // without reconnecting or retrying the destructive operation.
    for (target, expected) in [
        (path, b"survivor".as_slice()),
        ("ghostftp-e2e-safety/.htaccess", b"private".as_slice()),
    ] {
        let bytes = preserved
            .with_stream(move |stream| {
                let mut bytes = Vec::new();
                stream.retr_to_writer(target, &mut bytes)?;
                Ok(bytes)
            })
            .await
            .with_context(|| format!("verify preserved recursive-delete fixture {target}"))?;
        anyhow::ensure!(
            bytes.as_slice() == expected,
            "guarded recursive deletion damaged {target}"
        );
    }
    Ok(())
}

// Concurrency verification uses independent real FTP/FTPS/SFTP sessions and
// bounded 64-KiB buffers. This cannot be replaced by parallel in-memory tasks
// or an upload-only test: every worker verifies downloaded SHA-256 and length.
struct PatternReader {
    position: u64,
    remaining: u64,
    salt: u8,
    hash: sha2::Sha256,
}

impl PatternReader {
    fn new(length: u64, salt: u8) -> Self {
        Self {
            position: 0,
            remaining: length,
            salt,
            hash: sha2::Sha256::new(),
        }
    }
}

impl Read for PatternReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        use sha2::Digest;
        let len = self.remaining.min(out.len() as u64) as usize;
        for (index, byte) in out[..len].iter_mut().enumerate() {
            *byte = (self.position + index as u64) as u8 ^ self.salt;
        }
        self.hash.update(&out[..len]);
        self.position += len as u64;
        self.remaining -= len as u64;
        Ok(len)
    }
}

#[derive(Default)]
struct DigestSink {
    bytes: u64,
    hash: sha2::Sha256,
}

impl Write for DigestSink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        use sha2::Digest;
        self.hash.update(bytes);
        self.bytes += bytes.len() as u64;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

async fn concurrent_protocol_worker(
    protocol: &str,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
    length: u64,
    salt: u8,
) -> Result<()> {
    use sha2::Digest;

    let credentials = AuthMethod::Password {
        password: password.to_owned(),
    };
    let p = profile(protocol, host, port, username, credentials);
    let session = open_session(&p, Arc::new(FixedVerifier(HostDecision::Accept)))
        .await
        .with_context(|| format!("{protocol} parallel worker connect"))?;
    let base = format!("ghostftp-concurrent-{}", Uuid::new_v4().simple());
    let remote = format!("{base}/payload.bin");

    match session {
        Session::Ftp(ftp) => {
            let fs = FtpFs::new(ftp.clone());
            fs.create_dir(&base)
                .await
                .context("FTP concurrent worker mkdir")?;

            let upload_path = remote.clone();
            let (written, source_hash) = ftp
                .with_stream(move |stream| {
                    let mut reader = PatternReader::new(length, salt);
                    let written = stream.put_from_reader(&upload_path, &mut reader)?;
                    anyhow::ensure!(reader.remaining == 0, "FTP source not completely consumed");
                    let digest: [u8; 32] = reader.hash.finalize().into();
                    Ok((written as u64, digest))
                })
                .await
                .context("FTP parallel upload")?;
            anyhow::ensure!(
                written == length,
                "{protocol} parallel upload length mismatch"
            );

            let download_path = remote.clone();
            let (read, destination_hash) = ftp
                .with_stream(move |stream| {
                    let mut sink = DigestSink::default();
                    stream.retr_to_writer(&download_path, &mut sink)?;
                    let digest: [u8; 32] = sink.hash.finalize().into();
                    Ok((sink.bytes, digest))
                })
                .await
                .context("FTP parallel download")?;
            anyhow::ensure!(
                read == length && source_hash == destination_hash,
                "{protocol} parallel download hash or length mismatch"
            );
            fs.delete(&remote, false)
                .await
                .context("FTP parallel delete")?;
            fs.delete(&base, false)
                .await
                .context("FTP parallel rmdir")?;
        }
        Session::Ssh(ssh) => {
            let fs = SftpFs::new(ssh.clone());
            fs.create_dir(&base)
                .await
                .context("SFTP concurrent worker mkdir")?;
            let cell = ssh.ensure_sftp().await?;
            let mut writer = {
                let sftp = cell.lock().await;
                sftp.create(&remote).await.context("SFTP parallel create")?
            };
            let mut source = PatternReader::new(length, salt);
            let mut buffer = [0u8; 64 * 1024];
            loop {
                let count = std::io::Read::read(&mut source, &mut buffer)?;
                if count == 0 {
                    break;
                }
                writer
                    .write_all(&buffer[..count])
                    .await
                    .context("SFTP parallel upload")?;
            }
            writer.flush().await.context("SFTP parallel upload flush")?;
            drop(writer);
            let source_hash: [u8; 32] = source.hash.finalize().into();
            let mut reader = {
                let sftp = cell.lock().await;
                sftp.open(&remote)
                    .await
                    .context("SFTP parallel download open")?
            };
            let mut downloaded = 0u64;
            let mut destination_hash = sha2::Sha256::new();
            loop {
                let count = reader
                    .read(&mut buffer)
                    .await
                    .context("SFTP parallel download")?;
                if count == 0 {
                    break;
                }
                destination_hash.update(&buffer[..count]);
                downloaded += count as u64;
            }
            drop(reader);
            let destination_hash: [u8; 32] = destination_hash.finalize().into();
            anyhow::ensure!(
                downloaded == length && source_hash == destination_hash,
                "SFTP parallel download hash or length mismatch"
            );
            fs.delete(&remote, false)
                .await
                .context("SFTP parallel delete")?;
            fs.delete(&base, false)
                .await
                .context("SFTP parallel rmdir")?;
        }
        _ => anyhow::bail!("unsupported parallel test protocol {protocol}"),
    }

    Ok(())
}

async fn run_concurrent_protocol_matrix(
    protocol: &'static str,
    host: &'static str,
    port: u16,
    username: &str,
    password: &str,
    counts: &[usize],
    size: u64,
) -> Result<()> {
    for &concurrency in counts {
        let mut tasks = tokio::task::JoinSet::new();
        eprintln!(
            "Ghost FTP real {protocol} SHA-256 roundtrip matrix: {concurrency} independent sessions"
        );
        for index in 0..concurrency {
            let user = username.to_owned();
            let pass = password.to_owned();
            tasks.spawn(async move {
                concurrent_protocol_worker(protocol, host, port, &user, &pass, size, index as u8)
                    .await
                    .with_context(|| {
                        format!(
                            "{protocol} parallel worker {index}/{concurrency} failed during upload/download/verification"
                        )
                    })
            });
        }
        // Do not drop the JoinSet on the first failed task. Doing so aborts
        // otherwise-active real transfers and can leave a partially uploaded
        // remote test fixture while also hiding other independent failures.
        // Drain every started worker before returning the first error.
        drain_parallel_worker_tasks(&mut tasks, protocol, concurrency).await?;
    }
    Ok(())
}

async fn drain_parallel_worker_tasks(
    tasks: &mut tokio::task::JoinSet<Result<()>>,
    protocol: &str,
    concurrency: usize,
) -> Result<()> {
    let mut first_failure = None;
    while let Some(task) = tasks.join_next().await {
        let result = task
            .with_context(|| format!("{protocol} {concurrency}-worker task panicked"))
            .and_then(|result| {
                result.with_context(|| format!("{protocol} {concurrency}-worker roundtrip failed"))
            });
        if let Err(error) = result {
            if first_failure.is_none() {
                first_failure = Some(error);
            }
        }
    }
    if let Some(error) = first_failure {
        return Err(error);
    }
    Ok(())
}

#[tokio::test]
async fn failed_parallel_worker_does_not_abort_other_started_workers() -> Result<()> {
    use std::sync::atomic::AtomicUsize;

    let completed = Arc::new(AtomicUsize::new(0));
    let mut tasks = tokio::task::JoinSet::new();
    tasks.spawn(async { Err(anyhow!("deliberate worker fault")) });
    for _ in 0..2 {
        let completed = Arc::clone(&completed);
        tasks.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            completed.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
    }
    let error = drain_parallel_worker_tasks(&mut tasks, "ftp", 3)
        .await
        .expect_err("one failing parallel worker must fail the whole matrix");
    anyhow::ensure!(
        format!("{error:#}").contains("deliberate worker fault"),
        "parallel failure must retain the original error cause"
    );
    anyhow::ensure!(
        completed.load(Ordering::SeqCst) == 2 && tasks.is_empty(),
        "all other workers must finish before the matrix reports failure"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn real_concurrent_protocol_roundtrips() -> Result<()> {
    if !enabled() {
        eprintln!("Ghost FTP parallel E2E skipped (GHOSTFTP_PROTOCOL_E2E != 1)");
        return Ok(());
    }
    let username = required("GHOSTFTP_E2E_USERNAME")?;
    let password = required("GHOSTFTP_E2E_PASSWORD")?;
    // Real transfers on independent localhost connections; each payload is
    // longer than the 64-KiB chunk size and verified by a complete SHA-256.
    for (protocol, host, port) in [
        ("ftp", "127.0.0.1", port("GHOSTFTP_E2E_FTP_PORT")?),
        ("ftps", "localhost", port("GHOSTFTP_E2E_FTPS_PORT")?),
        ("sftp", "127.0.0.1", port("GHOSTFTP_E2E_SFTP_PORT")?),
    ] {
        run_concurrent_protocol_matrix(
            protocol,
            host,
            port,
            &username,
            &password,
            &[1, 4, 8, 16, 32],
            1024 * 1024 + 17,
        )
        .await?;
        // 16 MiB + tail, bounded-memory streaming through real data sockets.
        // Physical >4-GiB stress remains a separate dedicated-host opt-in.
        run_concurrent_protocol_matrix(
            protocol,
            host,
            port,
            &username,
            &password,
            &[1],
            16 * 1024 * 1024 + 17,
        )
        .await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn opt_in_real_over_four_gib_parallel_stress() -> Result<()> {
    if !enabled() || std::env::var("GHOSTFTP_STRESS_4GIB").as_deref() != Ok("1") {
        eprintln!("Ghost FTP >4-GiB real network stress skipped (opt-in only)");
        return Ok(());
    }
    let username = required("GHOSTFTP_E2E_USERNAME")?;
    let password = required("GHOSTFTP_E2E_PASSWORD")?;
    // Requires a dedicated host with > 16 GiB disposable storage. This is
    // actual network I/O, NOT the fast sparse-metadata regression. Never
    // enable on the default GitHub-hosted PR runner.
    for (protocol, host, port) in [
        ("ftp", "127.0.0.1", port("GHOSTFTP_E2E_FTP_PORT")?),
        ("ftps", "localhost", port("GHOSTFTP_E2E_FTPS_PORT")?),
        ("sftp", "127.0.0.1", port("GHOSTFTP_E2E_SFTP_PORT")?),
    ] {
        run_concurrent_protocol_matrix(
            protocol,
            host,
            port,
            &username,
            &password,
            &[2],
            u32::MAX as u64 + 17,
        )
        .await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_ftp_ftps_sftp_roundtrips() -> Result<()> {
    if !enabled() {
        eprintln!("Ghost FTP protocol E2E skipped (set GHOSTFTP_PROTOCOL_E2E=1 to enable)");
        return Ok(());
    }

    let username = required("GHOSTFTP_E2E_USERNAME")?;
    let password = required("GHOSTFTP_E2E_PASSWORD")?;

    ftp_roundtrip(
        "ftp",
        "127.0.0.1",
        port("GHOSTFTP_E2E_FTP_PORT")?,
        &username,
        &password,
    )
    .await?;

    lifecycle::verify_ftp_reconnect_and_disconnect(
        "ftp",
        "127.0.0.1",
        port("GHOSTFTP_E2E_FTP_PORT")?,
        &username,
        &password,
    )
    .await?;
    lifecycle::verify_staged_upload_source_fault(
        "ftp",
        "127.0.0.1",
        port("GHOSTFTP_E2E_FTP_PORT")?,
        &username,
        &password,
    )
    .await?;

    ftp_dos_listing_roundtrip(port("GHOSTFTP_E2E_DOS_PORT")?, &username, &password, false).await?;
    ftp_dos_listing_roundtrip(
        port("GHOSTFTP_E2E_DOS_INVALID_PORT")?,
        &username,
        &password,
        true,
    )
    .await?;
    ftp_rejects_incomplete_recursive_delete(
        port("GHOSTFTP_E2E_DOS_NO_A_PORT")?,
        &username,
        &password,
    )
    .await?;

    let ftps_port = port("GHOSTFTP_E2E_FTPS_PORT")?;
    ftp_roundtrip("ftps", "localhost", ftps_port, &username, &password).await?;
    lifecycle::verify_ftp_reconnect_and_disconnect(
        "ftps",
        "localhost",
        ftps_port,
        &username,
        &password,
    )
    .await?;
    lifecycle::verify_staged_upload_source_fault(
        "ftps",
        "localhost",
        ftps_port,
        &username,
        &password,
    )
    .await?;

    // The local FTPS certificate is trusted for DNS:localhost only. Connecting by
    // IP must fail, proving hostname/certificate verification is not bypassed.
    let bad_ftps = profile(
        "ftps",
        "127.0.0.1",
        ftps_port,
        &username,
        AuthMethod::Password {
            password: password.clone(),
        },
    );
    if open_session(&bad_ftps, Arc::new(FixedVerifier(HostDecision::Accept)))
        .await
        .is_ok()
    {
        return Err(anyhow!(
            "FTPS accepted a certificate whose identity does not match 127.0.0.1"
        ));
    }

    let sftp_port = port("GHOSTFTP_E2E_SFTP_PORT")?;
    sftp_password_roundtrip("127.0.0.1", sftp_port, &username, &password).await?;

    sftp_key_auth(
        "127.0.0.1",
        sftp_port,
        &username,
        &required("GHOSTFTP_E2E_KEY_PATH")?,
        &required("GHOSTFTP_E2E_KEY_PASSPHRASE")?,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_windows_ftp_roundtrip() -> Result<()> {
    if std::env::var("GHOSTFTP_WINDOWS_FTP_E2E").as_deref() != Ok("1") {
        eprintln!("Windows FTP transfer E2E skipped (explicit opt-in not set)");
        return Ok(());
    }
    if !cfg!(windows) {
        return Err(anyhow!("Windows FTP transfer E2E must run on Windows"));
    }
    let username = required("GHOSTFTP_E2E_USERNAME")?;
    let password = required("GHOSTFTP_E2E_PASSWORD")?;
    ftp_roundtrip(
        "ftp",
        "127.0.0.1",
        port("GHOSTFTP_E2E_FTP_PORT")?,
        &username,
        &password,
    )
    .await?;
    lifecycle::verify_ftp_reconnect_and_disconnect(
        "ftp",
        "127.0.0.1",
        port("GHOSTFTP_E2E_FTP_PORT")?,
        &username,
        &password,
    )
    .await?;
    lifecycle::verify_staged_upload_source_fault(
        "ftp",
        "127.0.0.1",
        port("GHOSTFTP_E2E_FTP_PORT")?,
        &username,
        &password,
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn real_windows_concurrent_ftp_roundtrips() -> Result<()> {
    if std::env::var("GHOSTFTP_WINDOWS_FTP_E2E").as_deref() != Ok("1") {
        eprintln!("Windows parallel FTP E2E skipped (explicit opt-in not set)");
        return Ok(());
    }
    if !cfg!(windows) {
        return Err(anyhow!("Windows parallel FTP E2E must run on Windows"));
    }

    let username = required("GHOSTFTP_E2E_USERNAME")?;
    let password = required("GHOSTFTP_E2E_PASSWORD")?;

    // Ghost FTP by Brendigo: prove 1/4/8/16/32 independent Windows data channels
    // preserve exact payload length and full SHA-256 after upload/download.
    // Each transfer spans multiple native 64-KiB chunks.
    run_concurrent_protocol_matrix(
        "ftp",
        "127.0.0.1",
        port("GHOSTFTP_E2E_FTP_PORT")?,
        &username,
        &password,
        &[1, 4, 8, 16, 32],
        1024 * 1024 + 17,
    )
    .await?;
    run_concurrent_protocol_matrix(
        "ftp",
        "127.0.0.1",
        port("GHOSTFTP_E2E_FTP_PORT")?,
        &username,
        &password,
        &[1],
        16 * 1024 * 1024 + 17,
    )
    .await
}
