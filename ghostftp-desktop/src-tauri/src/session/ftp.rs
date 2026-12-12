use crate::profiles::{AuthMethod, ConnectionProfile};
use anyhow::{anyhow, Context, Result};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use suppaftp::native_tls::TlsConnector;
use suppaftp::types::{FileType, Mode};
use suppaftp::{FtpError, FtpStream, NativeTlsConnector, NativeTlsFtpStream, Status};

/// One shared fail-closed path guard for every FTP/FTPS control-channel
/// pathname operand, including transfers and resumed streams. Unsafe control
/// bytes must never reach a SuppaFTP request builder.
/// Paths with Unicode characters and ordinary spaces remain supported.
pub(crate) fn validate_ftp_command_path(path: &str) -> Result<()> {
    anyhow::ensure!(
        !path.trim().is_empty(),
        "FTP command path must not be empty"
    );
    anyhow::ensure!(
        !path.chars().any(|ch| ch.is_ascii_control()),
        "FTP command path contains a forbidden control character"
    );
    Ok(())
}

/// One FTP control connection. suppaftp is synchronous; we wrap it in a
/// `std::sync::Mutex` and route every operation through `spawn_blocking` so
/// it cannot block tokio's runtime threads. Data transfers go through the
/// same stream (FTP has no native multiplexing — operations serialise on the
/// control connection by design).
pub struct FtpSession {
    pub id: String,
    pub profile: ConnectionProfile,
    inner: Arc<StdMutex<Option<FtpStreamKind>>>,
    /// Set before QUIT so an overlapping liveness probe cannot resurrect an
    /// explicitly disconnected transport.
    closed: Arc<AtomicBool>,
}

/// suppaftp ships two separate stream types depending on whether TLS is
/// involved. We keep them in an enum so all callsites can speak to either.
pub enum FtpStreamKind {
    Plain(FtpStream),
    Tls(NativeTlsFtpStream),
}

/// Cooperative decision returned by Ghost FTP after each committed FTP chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FtpTransferControl {
    Continue,
    Pause,
    Cancel,
}

/// Result of one FTP/FTPS stream attempt. transferred is the absolute
/// committed byte offset, including any prefix established via REST.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FtpTransferOutcome {
    pub transferred: u64,
    pub control: FtpTransferControl,
}

const FTP_TRANSFER_CHUNK: usize = 64 * 1024;

/// SuppaFTP 12.x still treats FTP 225 as an unexpected ABOR reply even though
/// RFC 959 defines it as "data connection open; no transfer in progress".
/// Some servers (including pyftpdlib) return 225 after the data socket is
/// closed as part of ABOR. When SuppaFTP surfaces that exact response here,
/// the reply itself has been consumed and the abort can be treated as complete.
///
/// A separate race exists when the server queues the transfer's 226 immediately
/// before the ABOR 225: SuppaFTP can accept the 226 as the abort completion and
/// leave 225 pending. Production therefore retires/reconnects the FTP session
/// after every interrupted transfer instead of assuming same-control reuse.
///
/// Keep every other SuppaFTP error fatal: only the exact 225 status is
/// normalized to success.
fn normalize_abort_result(result: std::result::Result<(), FtpError>) -> Result<()> {
    match result {
        Ok(()) => Ok(()),
        // RFC 959 code 225 means the data connection is already idle / there is
        // no transfer left to abort. Some servers (including pyftpdlib) return
        // this when the final data bytes raced with Ghost FTP's cooperative
        // pause/cancel checkpoint. Treat only this exact ABOR response as a
        // successful cleanup; every other unexpected status remains fatal.
        Err(FtpError::UnexpectedResponse(response))
            if response.status == Status::DataConnectionOpen || response.status.code() == 225 =>
        {
            Ok(())
        }
        Err(error) => Err(into_anyhow(error)),
    }
}

/// Finalizing a raw RETR/STOR stream can observe the same already-idle 225
/// response after the server has closed the transfer. Treat only that exact
/// idle reply as successful finalization; every other response remains fatal.
fn normalize_data_finish_result(result: std::result::Result<(), FtpError>) -> Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(FtpError::UnexpectedResponse(response))
            if response.status == Status::DataConnectionOpen || response.status.code() == 225 =>
        {
            Ok(())
        }
        Err(error) => Err(into_anyhow(error)),
    }
}

/// Resolve the only upload offset that is safe to resume from after ABOR:
/// the size the server reports after the data channel has been closed.
///
/// A server that does not support SIZE cannot prove the committed prefix, so
/// Ghost FTP deliberately falls back to offset 0. Likewise, an impossible
/// remote size (before the requested REST floor or beyond bytes written) is
/// treated as unverified and forces a safe restart instead of risking
/// corruption.
fn verified_upload_prefix_after_abort(
    size_result: std::result::Result<usize, FtpError>,
    restart_floor: u64,
    attempted: u64,
) -> Result<u64> {
    match size_result {
        Ok(size) => {
            let size = size as u64;
            if size >= restart_floor && size <= attempted {
                Ok(size)
            } else {
                Ok(0)
            }
        }
        // A server may queue the ABOR "225 No transfer to abort" reply
        // after SuppaFTP already consumed the transfer's 226. In that race,
        // SIZE receives the stale 225, not a verified byte count. Retire the
        // control connection and force a restart from byte zero: resuming
        // from the locally attempted offset could silently corrupt data.
        Err(FtpError::UnexpectedResponse(response))
            if response.status.code() == 225
                || matches!(
                    response.status,
                    Status::BadCommand
                        | Status::BadArguments
                        | Status::NotImplemented
                        | Status::NotImplementedParameter
                        | Status::FileUnavailable
                ) =>
        {
            Ok(0)
        }
        Err(error) => Err(into_anyhow(error).context("verify FTP upload prefix after ABOR")),
    }
}

impl FtpStreamKind {
    pub fn list(&mut self, path: Option<&str>) -> Result<Vec<String>> {
        if let Some(path) = path {
            validate_ftp_command_path(path)?;
        }
        match self {
            Self::Plain(s) => s.list(path).map_err(into_anyhow),
            Self::Tls(s) => s.list(path).map_err(into_anyhow),
        }
    }
    pub fn mlsd(&mut self, path: &str) -> Result<Vec<String>> {
        validate_ftp_command_path(path)?;
        match self {
            Self::Plain(s) => s.mlsd(Some(path)).map_err(into_anyhow),
            Self::Tls(s) => s.mlsd(Some(path)).map_err(into_anyhow),
        }
    }
    pub fn noop(&mut self) -> Result<()> {
        match self {
            Self::Plain(s) => s.noop().map_err(into_anyhow),
            Self::Tls(s) => s.noop().map_err(into_anyhow),
        }
    }
    pub fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        validate_ftp_command_path(from)?;
        validate_ftp_command_path(to)?;
        match self {
            Self::Plain(s) => s.rename(from, to).map_err(into_anyhow),
            Self::Tls(s) => s.rename(from, to).map_err(into_anyhow),
        }
    }
    pub fn rm(&mut self, path: &str) -> Result<()> {
        validate_ftp_command_path(path)?;
        match self {
            Self::Plain(s) => s.rm(path).map_err(into_anyhow),
            Self::Tls(s) => s.rm(path).map_err(into_anyhow),
        }
    }
    pub fn rmdir(&mut self, path: &str) -> Result<()> {
        validate_ftp_command_path(path)?;
        match self {
            Self::Plain(s) => s.rmdir(path).map_err(into_anyhow),
            Self::Tls(s) => s.rmdir(path).map_err(into_anyhow),
        }
    }
    pub fn mkdir(&mut self, path: &str) -> Result<()> {
        validate_ftp_command_path(path)?;
        match self {
            Self::Plain(s) => s.mkdir(path).map_err(into_anyhow),
            Self::Tls(s) => s.mkdir(path).map_err(into_anyhow),
        }
    }
    pub fn site(&mut self, cmd: &str) -> Result<()> {
        validate_ftp_command_path(cmd)?;
        match self {
            Self::Plain(s) => s.site(cmd).map(|_| ()).map_err(into_anyhow),
            Self::Tls(s) => s.site(cmd).map(|_| ()).map_err(into_anyhow),
        }
    }
    pub fn size(&mut self, path: &str) -> Result<usize> {
        validate_ftp_command_path(path)?;
        match self {
            Self::Plain(s) => s.size(path).map_err(into_anyhow),
            Self::Tls(s) => s.size(path).map_err(into_anyhow),
        }
    }
    pub fn retr_to_writer<W: std::io::Write>(&mut self, path: &str, mut sink: W) -> Result<u64> {
        validate_ftp_command_path(path)?;
        match self {
            Self::Plain(s) => s
                .retr(path, |r| {
                    std::io::copy(r, &mut sink).map_err(suppaftp::FtpError::ConnectionError)
                })
                .map_err(into_anyhow),
            Self::Tls(s) => s
                .retr(path, |r| {
                    std::io::copy(r, &mut sink).map_err(suppaftp::FtpError::ConnectionError)
                })
                .map_err(into_anyhow),
        }
    }
    /// Declare the exact number of bytes before a protected STOR when the
    /// caller knows the size. The Ghost FTP Server uses ALLO as a single-use,
    /// authenticated length assertion for native-TLS peers that do not emit
    /// close_notify on their FTP data socket. Do not ignore an ALLO failure:
    /// no protected upload has started and retry must remain explicit.
    pub fn declare_upload_size(&mut self, bytes: u64) -> Result<()> {
        let command = format!("ALLO {bytes}");
        match self {
            Self::Plain(s) => s
                .custom_command(&command, &[Status::CommandOk])
                .map(|_| ())
                .map_err(into_anyhow),
            Self::Tls(s) => s
                .custom_command(&command, &[Status::CommandOk])
                .map(|_| ())
                .map_err(into_anyhow),
        }
    }

    pub fn put_from_reader<R: std::io::Read>(&mut self, path: &str, reader: &mut R) -> Result<u64> {
        validate_ftp_command_path(path)?;
        // Explicitly flush each TLS data stream before finish() closes it.
        // With short FTPS uploads, allowing the transfer wrapper to drop an
        // unflushed native-TLS stream can reset the TCP data connection
        // before the peer receives any authenticated application bytes.
        // finish() still verifies the server's final 226 response.
        match self {
            Self::Plain(s) => {
                let mut data = s.put_with_stream(path).map_err(into_anyhow)?;
                let count = std::io::copy(reader, &mut data).context("FTP upload data stream")?;
                data.flush().context("flush FTP upload data stream")?;
                data.finish().map_err(into_anyhow)?;
                Ok(count)
            }
            Self::Tls(s) => {
                let mut data = s.put_with_stream(path).map_err(into_anyhow)?;
                let count = std::io::copy(reader, &mut data).context("FTPS upload data stream")?;
                data.flush().context("flush FTPS upload data stream")?;
                // OpenSSL/native-tls peers can abort a tiny data connection
                // during immediate close, before the receiver consumes its
                // authenticated TLS records. Allow the remote server to read
                // the flushed payload before finalizing this data stream.
                // The final 226 and the server's declared-byte verification
                // remain mandatory: this is NOT a success-on-timeout bypass.
                std::thread::sleep(Duration::from_millis(150));
                data.finish().map_err(into_anyhow)?;
                Ok(count)
            }
        }
    }

    /// Download with explicit STREAM restart semantics. SuppaFTP 12 exposes
    /// REST plus a raw RETR data stream; Ghost FTP reads bounded chunks so
    /// Pause/Cancel can cooperatively ABOR instead of leaving RETR running.
    /// A Pause/Cancel outcome intentionally requires the owning FtpSession to
    /// reconnect before issuing another command, avoiding ABOR/completion races.
    pub fn retr_resumable<W, C>(
        &mut self,
        path: &str,
        offset: u64,
        sink: &mut W,
        mut control: C,
    ) -> Result<FtpTransferOutcome>
    where
        W: Write,
        C: FnMut(u64) -> FtpTransferControl,
    {
        validate_ftp_command_path(path)?;
        match self {
            Self::Plain(stream) => {
                if offset > 0 {
                    stream
                        .resume_transfer(
                            usize::try_from(offset).context("FTP resume offset too large")?,
                        )
                        .map_err(into_anyhow)?;
                }
                let mut data = stream.retr_as_stream(path).map_err(into_anyhow)?;
                let mut transferred = offset;
                let mut buf = vec![0u8; FTP_TRANSFER_CHUNK];
                loop {
                    match control(transferred) {
                        FtpTransferControl::Continue => {}
                        stop => {
                            normalize_abort_result(stream.abort(data))?;
                            return Ok(FtpTransferOutcome {
                                transferred,
                                control: stop,
                            });
                        }
                    }
                    let read = match data.read(&mut buf) {
                        Ok(read) => read,
                        Err(error) => {
                            let abort_error = normalize_abort_result(stream.abort(data)).err();
                            return Err(match abort_error {
                                Some(abort_error) => anyhow!(
                                    "read FTP data stream: {error}; FTP ABOR after read failure also failed: {abort_error}"
                                ),
                                None => anyhow!(error).context("read FTP data stream"),
                            });
                        }
                    };
                    if read == 0 {
                        normalize_data_finish_result(data.finish())?;
                        return Ok(FtpTransferOutcome {
                            transferred,
                            control: FtpTransferControl::Continue,
                        });
                    }
                    if let Err(error) = sink.write_all(&buf[..read]) {
                        let abort_error = normalize_abort_result(stream.abort(data)).err();
                        return Err(match abort_error {
                            Some(abort_error) => anyhow!(
                                "write FTP download destination: {error}; FTP ABOR after destination failure also failed: {abort_error}"
                            ),
                            None => anyhow!(error).context("write FTP download destination"),
                        });
                    }
                    transferred += read as u64;
                }
            }
            Self::Tls(stream) => {
                if offset > 0 {
                    stream
                        .resume_transfer(
                            usize::try_from(offset).context("FTPS resume offset too large")?,
                        )
                        .map_err(into_anyhow)?;
                }
                let mut data = stream.retr_as_stream(path).map_err(into_anyhow)?;
                let mut transferred = offset;
                let mut buf = vec![0u8; FTP_TRANSFER_CHUNK];
                loop {
                    match control(transferred) {
                        FtpTransferControl::Continue => {}
                        stop => {
                            normalize_abort_result(stream.abort(data))?;
                            return Ok(FtpTransferOutcome {
                                transferred,
                                control: stop,
                            });
                        }
                    }
                    let read = match data.read(&mut buf) {
                        Ok(read) => read,
                        Err(error) => {
                            let abort_error = normalize_abort_result(stream.abort(data)).err();
                            return Err(match abort_error {
                                Some(abort_error) => anyhow!(
                                    "read FTPS data stream: {error}; FTPS ABOR after read failure also failed: {abort_error}"
                                ),
                                None => anyhow!(error).context("read FTPS data stream"),
                            });
                        }
                    };
                    if read == 0 {
                        normalize_data_finish_result(data.finish())?;
                        return Ok(FtpTransferOutcome {
                            transferred,
                            control: FtpTransferControl::Continue,
                        });
                    }
                    if let Err(error) = sink.write_all(&buf[..read]) {
                        let abort_error = normalize_abort_result(stream.abort(data)).err();
                        return Err(match abort_error {
                            Some(abort_error) => anyhow!(
                                "write FTPS download destination: {error}; FTPS ABOR after destination failure also failed: {abort_error}"
                            ),
                            None => anyhow!(error).context("write FTPS download destination"),
                        });
                    }
                    transferred += read as u64;
                }
            }
        }
    }

    /// Upload continuation with an exact-prefix append. The caller validates
    /// that the remote file is exactly offset bytes before a non-zero resume.
    ///
    /// APPE is used for resumed uploads instead of REST + STOR. In practice this
    /// avoids server-specific REST/STOR truncation behavior (especially over
    /// explicit TLS) while remaining byte-accurate because Ghost FTP resumes
    /// only after the remote SIZE exactly matches the committed local offset.
    /// A Pause/Cancel outcome requires the owning FtpSession to reconnect before
    /// subsequent commands for the same ABOR/completion-race reason as RETR.
    pub fn stor_resumable<R, C>(
        &mut self,
        path: &str,
        offset: u64,
        source: &mut R,
        mut control: C,
    ) -> Result<FtpTransferOutcome>
    where
        R: Read,
        C: FnMut(u64) -> FtpTransferControl,
    {
        validate_ftp_command_path(path)?;
        match self {
            Self::Plain(stream) => {
                let mut data = if offset > 0 {
                    stream.append_with_stream(path).map_err(into_anyhow)?
                } else {
                    stream.put_with_stream(path).map_err(into_anyhow)?
                };
                let mut transferred = offset;
                let mut buf = vec![0u8; FTP_TRANSFER_CHUNK];
                loop {
                    match control(transferred) {
                        FtpTransferControl::Continue => {}
                        stop => {
                            normalize_abort_result(stream.abort(data))?;
                            let committed = verified_upload_prefix_after_abort(
                                stream.size(path),
                                offset,
                                transferred,
                            )?;
                            return Ok(FtpTransferOutcome {
                                transferred: committed,
                                control: stop,
                            });
                        }
                    }
                    let read = match source.read(&mut buf) {
                        Ok(read) => read,
                        Err(error) => {
                            let abort_error = normalize_abort_result(stream.abort(data)).err();
                            return Err(match abort_error {
                                Some(abort_error) => anyhow!(
                                    "read FTP upload source: {error}; FTP ABOR after source failure also failed: {abort_error}"
                                ),
                                None => anyhow!(error).context("read FTP upload source"),
                            });
                        }
                    };
                    if read == 0 {
                        if let Err(error) = data.flush() {
                            let abort_error = normalize_abort_result(stream.abort(data)).err();
                            return Err(match abort_error {
                                Some(abort_error) => anyhow!(
                                    "flush FTP data stream: {error}; FTP ABOR after flush failure also failed: {abort_error}"
                                ),
                                None => anyhow!(error).context("flush FTP data stream"),
                            });
                        }
                        normalize_data_finish_result(data.finish())?;
                        return Ok(FtpTransferOutcome {
                            transferred,
                            control: FtpTransferControl::Continue,
                        });
                    }
                    if let Err(error) = data.write_all(&buf[..read]) {
                        let abort_error = normalize_abort_result(stream.abort(data)).err();
                        return Err(match abort_error {
                            Some(abort_error) => anyhow!(
                                "write FTP data stream: {error}; FTP ABOR after data-write failure also failed: {abort_error}"
                            ),
                            None => anyhow!(error).context("write FTP data stream"),
                        });
                    }
                    transferred += read as u64;
                }
            }
            Self::Tls(stream) => {
                let mut data = if offset > 0 {
                    stream.append_with_stream(path).map_err(into_anyhow)?
                } else {
                    stream.put_with_stream(path).map_err(into_anyhow)?
                };
                let mut transferred = offset;
                let mut buf = vec![0u8; FTP_TRANSFER_CHUNK];
                loop {
                    match control(transferred) {
                        FtpTransferControl::Continue => {}
                        stop => {
                            normalize_abort_result(stream.abort(data))?;
                            let committed = verified_upload_prefix_after_abort(
                                stream.size(path),
                                offset,
                                transferred,
                            )?;
                            return Ok(FtpTransferOutcome {
                                transferred: committed,
                                control: stop,
                            });
                        }
                    }
                    let read = match source.read(&mut buf) {
                        Ok(read) => read,
                        Err(error) => {
                            let abort_error = normalize_abort_result(stream.abort(data)).err();
                            return Err(match abort_error {
                                Some(abort_error) => anyhow!(
                                    "read FTPS upload source: {error}; FTPS ABOR after source failure also failed: {abort_error}"
                                ),
                                None => anyhow!(error).context("read FTPS upload source"),
                            });
                        }
                    };
                    if read == 0 {
                        if let Err(error) = data.flush() {
                            let abort_error = normalize_abort_result(stream.abort(data)).err();
                            return Err(match abort_error {
                                Some(abort_error) => anyhow!(
                                    "flush FTPS data stream: {error}; FTPS ABOR after flush failure also failed: {abort_error}"
                                ),
                                None => anyhow!(error).context("flush FTPS data stream"),
                            });
                        }
                        normalize_data_finish_result(data.finish())?;
                        return Ok(FtpTransferOutcome {
                            transferred,
                            control: FtpTransferControl::Continue,
                        });
                    }
                    if let Err(error) = data.write_all(&buf[..read]) {
                        let abort_error = normalize_abort_result(stream.abort(data)).err();
                        return Err(match abort_error {
                            Some(abort_error) => anyhow!(
                                "write FTPS data stream: {error}; FTPS ABOR after data-write failure also failed: {abort_error}"
                            ),
                            None => anyhow!(error).context("write FTPS data stream"),
                        });
                    }
                    transferred += read as u64;
                }
            }
        }
    }

    pub fn quit(&mut self) {
        match self {
            Self::Plain(s) => {
                let _ = s.quit();
            }
            Self::Tls(s) => {
                let _ = s.quit();
            }
        }
    }
}

fn into_anyhow(e: suppaftp::FtpError) -> anyhow::Error {
    anyhow::Error::new(e)
}

/// Preserve the actual server response through contextual errors. A network,
/// parser or TLS failure is not an explicit rejection of an FTP command.
pub(crate) fn ftp_reply_code(error: &anyhow::Error) -> Option<u32> {
    match error.downcast_ref::<FtpError>() {
        Some(FtpError::UnexpectedResponse(response)) => Some(response.status.code()),
        _ => None,
    }
}

const FTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const FTP_IO_TIMEOUT: Duration = Duration::from_secs(60);

/// Resolve the host ourselves so every FTP/FTPS control connection gets a
/// bounded TCP connect plus read/write deadlines. Platform-default socket
/// waits can otherwise make an unreachable site look like a frozen app.
fn connect_control_socket(host: &str, port: u16) -> Result<TcpStream> {
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .with_context(|| format!("resolve FTP host {host}"))?
        .collect();
    let stream = connect_control_addresses(&addrs, FTP_CONNECT_TIMEOUT)
        .with_context(|| format!("FTP connect {host}:{port}"))?;
    stream
        .set_read_timeout(Some(FTP_IO_TIMEOUT))
        .context("set FTP control read timeout")?;
    stream
        .set_write_timeout(Some(FTP_IO_TIMEOUT))
        .context("set FTP control write timeout")?;
    stream
        .set_nodelay(true)
        .context("set FTP control TCP_NODELAY")?;
    Ok(stream)
}

/// Bound the entire connect attempt across all DNS answers (IPv4 + IPv6),
/// not 15 seconds PER address. Keep a fair time slice for later reachable
/// answers if the first route is blackholed. The session still authenticates
/// only after a real successful socket connect.
fn connect_control_addresses(addrs: &[SocketAddr], budget: Duration) -> Result<TcpStream> {
    if addrs.is_empty() {
        return Err(anyhow!("FTP hostname resolved to no addresses"));
    }
    let deadline = Instant::now() + budget;
    let mut last_error = None;
    for (index, addr) in addrs.iter().enumerate() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let addresses_left = (addrs.len() - index) as u32;
        let attempt = remaining / addresses_left;
        if attempt.is_zero() {
            break;
        }
        match connect_control_with_refusal_retry(addr, attempt, TcpStream::connect_timeout) {
            Ok(stream) => return Ok(stream),
            Err(error) => last_error = Some(error),
        }
    }
    match last_error {
        Some(error) => Err(error).context("all FTP control endpoints failed"),
        None => Err(anyhow!("FTP control connect time budget exhausted")),
    }
}

/// A listening server can briefly refuse a new TCP connection under load.
/// Retry only that pre-authentication failure, within the original per-address
/// budget. Never retry FTP commands, credentials, TLS, or file operations.
fn connect_control_with_refusal_retry<T>(
    addr: &SocketAddr,
    budget: Duration,
    mut connect: impl FnMut(&SocketAddr, Duration) -> std::io::Result<T>,
) -> std::io::Result<T> {
    let deadline = Instant::now() + budget;
    let mut last_refusal = None;
    for retry in 0..=3 {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match connect(addr, remaining) {
            Ok(stream) => return Ok(stream),
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused && retry < 3 => {
                let delay = Duration::from_millis(100 * (1 << retry));
                last_refusal = Some(error);
                if deadline.saturating_duration_since(Instant::now()) <= delay {
                    break;
                }
                std::thread::sleep(delay);
            }
            Err(error) => return Err(error),
        }
    }
    Err(last_refusal.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::TimedOut, "FTP connect budget exhausted")
    }))
}

/// Build passive FTP/FTPS data sockets with the same bounded network waits as
/// the control channel. SuppaFTP's default passive builder uses an unbounded
/// TcpStream::connect, which can otherwise leave LIST/RETR/STOR stuck long
/// after the control connection itself is healthy.
fn connect_data_socket(addr: SocketAddr) -> std::result::Result<TcpStream, suppaftp::FtpError> {
    let stream = TcpStream::connect_timeout(&addr, FTP_CONNECT_TIMEOUT)
        .map_err(suppaftp::FtpError::ConnectionError)?;
    stream
        .set_read_timeout(Some(FTP_IO_TIMEOUT))
        .map_err(suppaftp::FtpError::ConnectionError)?;
    stream
        .set_write_timeout(Some(FTP_IO_TIMEOUT))
        .map_err(suppaftp::FtpError::ConnectionError)?;
    Ok(stream)
}

/// Keep passive data connections on the authenticated control peer. For IPv4
/// PASV this avoids stale/private advertised addresses and prevents a server
/// response from redirecting the client to an unrelated host. IPv6 requires
/// EPSV, which already reuses the control peer and only supplies a port.
fn configure_plain_data_channel(mut stream: FtpStream, peer_is_ipv6: bool) -> FtpStream {
    stream = stream.passive_stream_builder(connect_data_socket);
    if peer_is_ipv6 {
        stream.set_mode(Mode::ExtendedPassive);
    } else {
        stream.set_passive_nat_workaround(true);
    }
    stream
}

fn configure_tls_data_channel(
    mut stream: NativeTlsFtpStream,
    peer_is_ipv6: bool,
) -> NativeTlsFtpStream {
    stream = stream.passive_stream_builder(connect_data_socket);
    if peer_is_ipv6 {
        stream.set_mode(Mode::ExtendedPassive);
    } else {
        stream.set_passive_nat_workaround(true);
    }
    stream
}

/// USER and PASS are line-oriented FTP commands. Preserve ordinary spaces
/// and Unicode credentials, but reject control bytes before opening a socket.
/// An empty password remains legal; no secret is included in validation errors.
fn validate_ftp_auth(user: &str, password: &str) -> Result<()> {
    anyhow::ensure!(
        !user.trim().is_empty() && !user.chars().any(|ch| ch.is_ascii_control()),
        "FTP username is empty or contains a forbidden control character"
    );
    anyhow::ensure!(
        !password.chars().any(|ch| ch.is_ascii_control()),
        "FTP password contains a forbidden control character"
    );
    Ok(())
}

fn connect_profile_stream(profile: &ConnectionProfile) -> Result<FtpStreamKind> {
    let host = profile.host.clone();
    let port = profile.port;
    let username = profile.username.as_str();
    let password = match &profile.auth {
        AuthMethod::Password { password } => password.as_str(),
        AuthMethod::Key { .. } => {
            return Err(anyhow!(
                "FTP does not support private-key auth; switch to password"
            ))
        }
        AuthMethod::Agent => {
            return Err(anyhow!(
                "FTP does not support ssh-agent auth; switch to password"
            ))
        }
        AuthMethod::KeyRef { .. } => {
            return Err(anyhow!(
                "FTP does not support keychain key auth; switch to password"
            ))
        }
    };
    validate_ftp_auth(username, password)?;
    let want_tls = profile.protocol.eq_ignore_ascii_case("ftps");
    let addr = format!("{host}:{port}");
    let tcp = connect_control_socket(&host, port)?;
    let peer_is_ipv6 = tcp
        .peer_addr()
        .with_context(|| format!("FTP peer address {addr}"))?
        .is_ipv6();

    if want_tls {
        // Explicit FTPS: connect as a NativeTlsFtpStream-typed stream
        // (still plain TCP at this point), then issue AUTH TLS via
        // into_secure. NativeTlsFtpStream and FtpStream are different
        // generic instantiations, so the type has to be picked up front.
        let s = NativeTlsFtpStream::connect_with_stream(tcp)
            .with_context(|| format!("FTP connect {addr}"))?;
        let s = configure_tls_data_channel(s, peer_is_ipv6);
        let tls_connector = TlsConnector::new().map_err(|e| anyhow!("TLS init: {e}"))?;
        let secured = s
            .into_secure(NativeTlsConnector::from(tls_connector), &host)
            .map_err(|e| anyhow!("FTPS AUTH TLS: {e}"))?;
        let mut tls = FtpStreamKind::Tls(secured);
        login(&mut tls, username, password)?;
        Ok(tls)
    } else {
        let s =
            FtpStream::connect_with_stream(tcp).with_context(|| format!("FTP connect {addr}"))?;
        let s = configure_plain_data_channel(s, peer_is_ipv6);
        let mut plain = FtpStreamKind::Plain(s);
        login(&mut plain, username, password)?;
        Ok(plain)
    }
}

/// Dropping an IPC future must not admit a queued blocking operation later.
/// An operation already admitted under the control lock still owns that lock
/// until its actual result is known; cancellation does not undo a mutation.
struct PendingControlOperation(Arc<AtomicBool>);

impl Drop for PendingControlOperation {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn run_control_operation<S, T>(
    current: &mut Option<S>,
    closed: &AtomicBool,
    abandoned: &AtomicBool,
    f: impl FnOnce(&mut S) -> Result<T>,
    retire_if: impl FnOnce(&T) -> bool,
) -> Result<T> {
    anyhow::ensure!(
        !closed.load(Ordering::Acquire),
        "FTP session was explicitly disconnected"
    );
    anyhow::ensure!(
        !abandoned.load(Ordering::Acquire),
        "FTP operation canceled before control admission"
    );
    let result = f(current
        .as_mut()
        .context("FTP control session requires reconnect")?);
    // A compound closure may have failed after a preliminary reply, REST,
    // a local I/O error or an ambiguous mutation. Do not send QUIT or another
    // command on that socket. Drop it before releasing the serialization lock.
    let retire = match &result {
        Ok(value) => retire_if(value),
        Err(_) => true,
    };
    if retire {
        drop(current.take());
    }
    result
}

impl FtpSession {
    /// Run a closure with mutable access to the underlying FTP stream on a
    /// blocking thread. Use this for any FTP operation — it ensures the
    /// blocking syscalls don't pin a tokio worker.
    pub async fn with_stream<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut FtpStreamKind) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        self.with_stream_retire_if(|_| false, f).await
    }

    /// Retire successful-but-interrupted transfers under the same lock as
    /// the FTP operation, before any competing worker can send a command.
    pub(crate) async fn with_stream_retire_if<F, T, P>(&self, retire_if: P, f: F) -> Result<T>
    where
        F: FnOnce(&mut FtpStreamKind) -> Result<T> + Send + 'static,
        T: Send + 'static,
        P: FnOnce(&T) -> bool + Send + 'static,
    {
        let inner = self.inner.clone();
        let closed = self.closed.clone();
        let abandoned = Arc::new(AtomicBool::new(false));
        let _pending = PendingControlOperation(abandoned.clone());
        tokio::task::spawn_blocking(move || {
            let mut g = inner
                .lock()
                .map_err(|_| anyhow!("FTP stream lock poisoned"))?;
            run_control_operation(&mut g, &closed, &abandoned, f, retire_if)
        })
        .await
        .map_err(|e| anyhow!("FTP task join failed: {e}"))?
    }

    /// Replace the control/data session with a freshly authenticated
    /// connection. This is used after a server acknowledges a resumed upload
    /// but the resulting remote SIZE proves that the session cannot be trusted
    /// for an in-place retry.
    pub async fn reconnect(&self) -> Result<()> {
        let inner = self.inner.clone();
        let profile = self.profile.clone();
        let closed = self.closed.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let mut current = inner
                .lock()
                .map_err(|_| anyhow!("FTP stream lock poisoned"))?;
            anyhow::ensure!(
                !closed.load(Ordering::Acquire),
                "FTP session was explicitly disconnected"
            );
            // Even a failed reconnect must not expose the old socket again.
            drop(current.take());
            let replacement = connect_profile_stream(&profile).context("reconnect FTP session")?;
            // A user may have clicked Disconnect while DNS/TLS/auth was in
            // progress. Do not install the newly authenticated socket then.
            anyhow::ensure!(
                !closed.load(Ordering::Acquire),
                "FTP session disconnected during reconnect"
            );
            *current = Some(replacement);
            Ok(())
        })
        .await
        .map_err(|e| anyhow!("FTP reconnect task join failed: {e}"))?
    }

    /// Explicit disconnect is terminal for this session id. Only a new user
    /// Connect action may establish a different live session.
    pub async fn shutdown(&self) -> Result<()> {
        self.closed.store(true, Ordering::Release);
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let mut current = inner
                .lock()
                .map_err(|_| anyhow!("FTP stream lock poisoned"))?;
            if let Some(mut stream) = current.take() {
                stream.quit();
            }
            Ok(())
        })
        .await
        .map_err(|e| anyhow!("FTP disconnect task join failed: {e}"))?
    }
}

pub async fn ftp_connect(profile: &ConnectionProfile) -> Result<FtpSession> {
    let profile_for_blocking = profile.clone();
    let stream = tokio::task::spawn_blocking(move || connect_profile_stream(&profile_for_blocking))
        .await
        .map_err(|e| anyhow!("FTP connect task: {e}"))??;

    Ok(FtpSession {
        id: uuid::Uuid::new_v4().to_string(),
        profile: profile.clone(),
        inner: Arc::new(StdMutex::new(Some(stream))),
        closed: Arc::new(AtomicBool::new(false)),
    })
}

fn login(stream: &mut FtpStreamKind, user: &str, password: &str) -> Result<()> {
    match stream {
        FtpStreamKind::Plain(s) => {
            s.login(user, password).map_err(into_anyhow)?;
            s.transfer_type(FileType::Binary)
                .map_err(into_anyhow)
                .context("FTP TYPE I")?;
        }
        FtpStreamKind::Tls(s) => {
            s.login(user, password).map_err(into_anyhow)?;
            s.transfer_type(FileType::Binary)
                .map_err(into_anyhow)
                .context("FTPS TYPE I")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod control_retirement_tests {
    use super::{run_control_operation, PendingControlOperation};
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    #[test]
    fn failed_operation_retires_control_before_next_admission() {
        let closed = AtomicBool::new(false);
        let abandoned = AtomicBool::new(false);
        let mut current = Some(0u32);
        let result = run_control_operation(
            &mut current,
            &closed,
            &abandoned,
            |stream| {
                *stream += 1;
                Err::<(), _>(anyhow::anyhow!("ambiguous mutation"))
            },
            |_| false,
        );
        assert!(result.is_err());
        assert!(current.is_none());
        assert!(run_control_operation(
            &mut current,
            &closed,
            &abandoned,
            |_| -> anyhow::Result<()> { panic!("retired connection reused") },
            |_| false,
        )
        .is_err());
    }

    #[test]
    fn interrupted_success_retires_but_clean_success_keeps_control() {
        let closed = AtomicBool::new(false);
        let abandoned = AtomicBool::new(false);
        let mut current = Some(0u32);
        assert_eq!(
            run_control_operation(
                &mut current,
                &closed,
                &abandoned,
                |stream| {
                    *stream += 1;
                    Ok(*stream)
                },
                |_| false,
            )
            .unwrap(),
            1
        );
        assert_eq!(current, Some(1));
        assert!(run_control_operation(
            &mut current,
            &closed,
            &abandoned,
            |_| Ok(true),
            |interrupted| *interrupted,
        )
        .unwrap());
        assert!(current.is_none());
    }

    #[test]
    fn dropped_waiter_and_explicit_disconnect_prevent_queued_mutation() {
        let abandoned = Arc::new(AtomicBool::new(false));
        drop(PendingControlOperation(abandoned.clone()));
        let mut current = Some(0u32);
        for (closed, canceled) in [
            (AtomicBool::new(false), abandoned.as_ref()),
            (AtomicBool::new(true), &AtomicBool::new(false)),
        ] {
            assert!(run_control_operation(
                &mut current,
                &closed,
                canceled,
                |_| -> anyhow::Result<()> { panic!("canceled operation admitted") },
                |_| false,
            )
            .is_err());
        }
        assert_eq!(current, Some(0));
    }
}

#[cfg(test)]
mod ftp_path_validation_regressions {
    use super::{validate_ftp_auth, validate_ftp_command_path};

    #[test]
    fn authentication_arguments_cannot_add_control_commands_or_leak_secrets() {
        for control in ['\r', '\n', '\0', '\t', '\u{7f}'] {
            let user = format!("user{control}NOOP");
            let password = format!("private-test-value{control}NOOP");
            assert!(validate_ftp_auth(&user, "valid").is_err());
            let error = validate_ftp_auth("valid", &password).unwrap_err();
            assert!(!error.to_string().contains("private-test-value"));
        }
        assert!(validate_ftp_auth("", "valid").is_err());
        assert!(validate_ftp_auth("   ", "valid").is_err());
        assert!(validate_ftp_auth("anonymous", "").is_ok());
        assert!(validate_ftp_auth("račun name", "čćž password with spaces").is_ok());
    }

    #[test]
    fn control_characters_cannot_be_file_operands() {
        for path in [
            "",
            " ",
            "/safe\r\nDELE /unrelated",
            "report\0data",
            "tab\tfilename",
            "line\nfilename",
            "del\u{7f}filename",
        ] {
            assert!(validate_ftp_command_path(path).is_err(), "{path:?}");
        }
    }

    #[test]
    fn valid_unicode_and_spaces_remain_legal() {
        for path in [
            ".",
            "/",
            "/računi/račun čćž 文件 2026.pdf",
            "folder name/file.txt",
        ] {
            assert!(validate_ftp_command_path(path).is_ok(), "{path:?}");
        }
    }
}

#[cfg(test)]
mod control_connect_budget_tests {
    use super::{connect_control_addresses, connect_control_with_refusal_retry};
    use std::net::{SocketAddr, TcpListener};
    use std::time::Duration;

    #[test]
    fn closed_first_address_cannot_hide_a_reachable_second_address() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback listener");
        let reachable = listener.local_addr().expect("reachable address");
        let unused = TcpListener::bind("127.0.0.1:0").expect("temporary listener");
        let refused = unused.local_addr().expect("refused address");
        drop(unused);

        let socket = connect_control_addresses(&[refused, reachable], Duration::from_secs(6))
            .expect("second address should be tried");
        assert_eq!(socket.peer_addr().expect("peer"), reachable);
    }

    #[test]
    fn transient_refusal_is_retried_before_authentication() {
        let addr = "127.0.0.1:2121".parse().unwrap();
        let mut calls = 0;
        let result = connect_control_with_refusal_retry(&addr, Duration::from_secs(2), |_, _| {
            calls += 1;
            if calls == 1 {
                Err(std::io::ErrorKind::ConnectionRefused.into())
            } else {
                Ok(())
            }
        });
        assert!(result.is_ok());
        assert_eq!(calls, 2);
    }

    #[test]
    fn persistent_refusal_is_bounded_and_other_errors_are_not_retried() {
        let addr = "127.0.0.1:2121".parse().unwrap();
        for (kind, expected_calls) in [
            (std::io::ErrorKind::ConnectionRefused, 4),
            (std::io::ErrorKind::PermissionDenied, 1),
        ] {
            let mut calls = 0;
            let result =
                connect_control_with_refusal_retry(&addr, Duration::from_secs(3), |_, _| {
                    calls += 1;
                    Err::<(), _>(kind.into())
                });
            assert_eq!(result.unwrap_err().kind(), kind);
            assert_eq!(calls, expected_calls);
        }
        let result = connect_control_with_refusal_retry(&addr, Duration::ZERO, |_, _| {
            panic!("zero budget must not connect");
            #[allow(unreachable_code)]
            Ok(())
        });
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
    }

    #[test]
    fn zero_budget_and_empty_dns_answers_must_never_report_connected() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback listener");
        let reachable = listener.local_addr().expect("reachable address");
        assert!(connect_control_addresses(&[reachable], Duration::ZERO).is_err());
        let empty: [SocketAddr; 0] = [];
        assert!(connect_control_addresses(&empty, Duration::from_secs(1)).is_err());
    }
}
