//! Native streaming SHA-256 for directory comparison and checkpoint evidence.
use std::io::Write;
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};

use crate::session::{FtpSession, ObjectSession, Session, SshSession};

/// Best-effort content comparison; SSH may use the server's SHA-256 tool.
pub(crate) async fn hash_path(session: Option<&Session>, path: &str) -> Result<String> {
    hash_path_inner(session, path, None).await
}

/// Checkpoint evidence must hash the actual byte stream and its exact length.
/// Never substitute a server-reported digest or metadata for streamed bytes.
pub(crate) async fn hash_path_verified(
    session: Option<&Session>,
    path: &str,
    expected_size: u64,
) -> Result<String> {
    hash_path_inner(session, path, Some(expected_size)).await
}

async fn hash_path_inner(
    session: Option<&Session>,
    path: &str,
    expected: Option<u64>,
) -> Result<String> {
    match session {
        None => hash_local(path, expected).await,
        Some(Session::Ssh(ssh)) => hash_ssh(ssh, path, expected).await,
        Some(Session::Object(obj)) => hash_object(obj, path, expected).await,
        Some(Session::Ftp(ftp)) => hash_ftp(ftp, path, expected).await,
        Some(other) => bail!(
            "--hash is not supported for {} connections yet",
            other.protocol()
        ),
    }
}

/// POSIX single-quote a path so shell metacharacters cannot alter the command.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Shared SHA-256 sink used by the existing journal witness digest.
pub(crate) struct HashSink(pub(crate) Sha256);

impl Write for HashSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Bounded-memory hash with exact byte-count validation when requested.
struct ContentHash {
    sink: HashSink,
    expected: Option<u64>,
    bytes: u64,
}

impl ContentHash {
    fn new(expected: Option<u64>) -> Self {
        Self {
            sink: HashSink(Sha256::new()),
            expected,
            bytes: 0,
        }
    }

    fn finish(self) -> Result<String> {
        anyhow::ensure!(
            self.expected.is_none_or(|expected| self.bytes == expected),
            "Content verification byte count mismatch"
        );
        Ok(hex_encode(&self.sink.0.finalize()))
    }
}

impl Write for ContentHash {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let count = u64::try_from(buf.len())
            .ok()
            .and_then(|len| self.bytes.checked_add(len))
            .filter(|count| self.expected.is_none_or(|expected| *count <= expected))
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Content verification exceeded expected byte count",
                )
            })?;
        let written = self.sink.write(buf)?;
        self.bytes = count;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.sink.flush()
    }
}

async fn hash_reader<R: tokio::io::AsyncRead + Unpin>(
    mut reader: R,
    expected: Option<u64>,
) -> Result<String> {
    use tokio::io::AsyncReadExt;
    let mut hash = ContentHash::new(expected);
    let mut buf = vec![0u8; 128 * 1024];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hash.write_all(&buf[..n])?;
    }
    hash.finish()
}

async fn hash_local(path: &str, expected: Option<u64>) -> Result<String> {
    let file = tokio::fs::File::open(path)
        .await
        .with_context(|| format!("open {path}"))?;
    hash_reader(file, expected).await
}

async fn hash_ssh(ssh: &Arc<SshSession>, path: &str, expected: Option<u64>) -> Result<String> {
    // A server-side digest is acceptable only for the ordinary diff view.
    // Avoid option injection and the special stdin operand "-".
    if expected.is_none() && path != "-" {
        let cmd = format!("sha256sum -b -- {}", sh_quote(path));
        if let Ok(out) = ssh.exec(&cmd).await {
            if out.exit_code == Some(0) {
                if let Some(tok) = out.stdout.split_whitespace().next() {
                    if tok.len() == 64 && tok.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Ok(tok.to_ascii_lowercase());
                    }
                }
            }
        }
    }
    let cell = ssh.ensure_sftp().await?;
    let sftp = cell.lock().await;
    let remote = sftp
        .open(path)
        .await
        .with_context(|| format!("open {path} over SFTP"))?;
    hash_reader(remote, expected).await
}

async fn hash_object(
    obj: &Arc<ObjectSession>,
    path: &str,
    expected: Option<u64>,
) -> Result<String> {
    use futures::StreamExt;
    let key = path.trim_start_matches('/');
    let p = object_store::path::Path::from(key);
    let get = obj
        .store
        .get(&p)
        .await
        .with_context(|| format!("get {key}"))?;
    let mut stream = get.into_stream();
    let mut hash = ContentHash::new(expected);
    while let Some(chunk) = stream.next().await {
        hash.write_all(&chunk?)?;
    }
    hash.finish()
}

async fn hash_ftp(ftp: &Arc<FtpSession>, path: &str, expected: Option<u64>) -> Result<String> {
    let path = path.to_string();
    ftp.with_stream(move |stream| {
        let mut hash = ContentHash::new(expected);
        stream.retr_to_writer(&path, &mut hash)?;
        hash.finish()
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_encode_is_lowercase_padded() {
        assert_eq!(hex_encode(&[0x00, 0x0f, 0xff, 0xa0]), "000fffa0");
    }

    #[test]
    fn exact_hash_rejects_short_and_oversized_streams() {
        let mut short = ContentHash::new(Some(4));
        short.write_all(b"abc").unwrap();
        assert!(short.finish().is_err());

        let mut long = ContentHash::new(Some(2));
        assert!(long.write_all(b"abc").is_err());

        let mut exact = ContentHash::new(Some(3));
        exact.write_all(b"a").unwrap();
        exact.write_all(b"bc").unwrap();
        assert_eq!(
            exact.finish().unwrap(),
            format!("{:x}", Sha256::digest(b"abc"))
        );

        let empty = ContentHash::new(Some(0));
        assert_eq!(
            empty.finish().unwrap(),
            format!("{:x}", Sha256::digest(b""))
        );
    }

    #[tokio::test]
    async fn verified_local_hash_requires_exact_inventory_size() {
        let root = std::env::temp_dir().join(format!("ghostftp-hash-{}", uuid::Uuid::new_v4()));
        std::fs::write(&root, b"abc").unwrap();
        let path = root.to_str().unwrap();
        assert_eq!(
            hash_path_verified(None, path, 3).await.unwrap(),
            format!("{:x}", Sha256::digest(b"abc"))
        );
        assert!(hash_path_verified(None, path, 2).await.is_err());
        assert!(hash_path_verified(None, path, 4).await.is_err());
        std::fs::remove_file(root).unwrap();
    }
}
