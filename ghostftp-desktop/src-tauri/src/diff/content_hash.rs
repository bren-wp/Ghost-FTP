//! Native streaming SHA-256 for directory comparison and checkpoint evidence.
use std::io::Write;
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};

use crate::session::{AgentSession, FtpSession, ObjectSession, Session, SshSession};

/// Best-effort content comparison; SSH may use the server's SHA-256 tool.
pub(crate) async fn hash_path(session: Option<&Session>, path: &str) -> Result<String> {
    hash_path_inner(session, path, None, false).await
}

/// Checkpoint evidence must hash the actual byte stream and its exact length.
/// Never substitute a server-reported digest or metadata for streamed bytes.
pub(crate) async fn hash_path_verified(
    session: Option<&Session>,
    path: &str,
    expected_size: u64,
) -> Result<String> {
    hash_path_inner(session, path, Some(expected_size), true).await
}

/// Independent read for inventories where the provider does not know size.
pub(crate) async fn hash_path_independent(
    session: Option<&Session>,
    path: &str,
    expected: Option<u64>,
) -> Result<String> {
    hash_path_inner(session, path, expected, true).await
}

async fn hash_path_inner(
    session: Option<&Session>,
    path: &str,
    expected: Option<u64>,
    independent: bool,
) -> Result<String> {
    match session {
        None => hash_local(path, expected).await,
        Some(Session::Ssh(ssh)) => hash_ssh(ssh, path, expected, independent).await,
        Some(Session::Object(obj)) => hash_object(obj, path, expected).await,
        Some(Session::Ftp(ftp)) => hash_ftp(ftp, path, expected).await,
        Some(Session::Agent(agent)) => hash_agent(agent, path, expected).await,
        Some(Session::Http(http)) => {
            hash_http_request(
                http.request(reqwest::Method::GET, http.url_for(path, false)),
                expected,
            )
            .await
        }
        Some(Session::Webdav(dav)) => {
            hash_http_request(
                dav.request(reqwest::Method::GET, dav.url_for(path, false)),
                expected,
            )
            .await
        }
        Some(Session::Dropbox(dbx)) => {
            let path = crate::remotefs::dropbox::dropbox_api_path(path);
            let arg = serde_json::json!({ "path": path }).to_string();
            let response = dbx.content_get("/2/files/download", &arg).await?;
            hash_http_response(response, expected).await
        }
        Some(Session::OneDrive(od)) => {
            let content = crate::remotefs::onedrive::content_ref(path);
            let response = od.get_stream(&content).await?;
            hash_http_response(response, expected).await
        }
        Some(Session::GDrive(gd)) => {
            let (id, _) = gd.resolve_item(path).await?.context("File not found")?;
            let response = gd.get_stream(&format!("/files/{id}?alt=media")).await?;
            hash_http_response(response, expected).await
        }
        Some(Session::Box(bx)) => {
            let (id, _) = bx.resolve_item(path).await?.context("File not found")?;
            let response = bx.get_stream(&format!("/files/{id}/content")).await?;
            hash_http_response(response, expected).await
        }
        Some(Session::Shopify(shop)) => {
            let (theme, key) = crate::remotefs::shopify::resolve(shop, path)?;
            anyhow::ensure!(!key.is_empty(), "Expected a Shopify asset");
            let bytes = shop.asset_get_verified(theme.id, &key).await?;
            hash_decoded_content(&bytes, expected)
        }
        Some(Session::Dynamics(dynamics)) => {
            let name = crate::remotefs::dynamics::name_of(path);
            anyhow::ensure!(!name.is_empty(), "Expected a Dynamics web resource");
            let resource = dynamics.resource_lookup_verified(&name).await?;
            let bytes = dynamics
                .content_get_verified(&resource.id, &resource.name)
                .await?;
            hash_decoded_content(&bytes, expected)
        }
        Some(Session::HubSpot(hub)) => {
            let normalized = crate::session::gdrive::normalize(path);
            if let Some(inner) = crate::remotefs::hubspot::hubdb_inner(&normalized) {
                let mut hash = ContentHash::new(expected);
                hub.hubdb_write_csv(&inner, &mut hash).await?;
                return hash.finish();
            }
            let response = crate::remotefs::hubspot::content_response_for_hash(hub, path).await?;
            hash_http_response(response, expected).await
        }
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

/// Hash decoded provider file bytes, not the JSON envelope or base64 text.
fn hash_decoded_content(bytes: &[u8], expected: Option<u64>) -> Result<String> {
    let mut hash = ContentHash::new(expected);
    hash.write_all(bytes)?;
    hash.finish()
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

async fn hash_ssh(
    ssh: &Arc<SshSession>,
    path: &str,
    expected: Option<u64>,
    independent: bool,
) -> Result<String> {
    // A server-side digest is acceptable only for the ordinary diff view.
    // Avoid option injection and the special stdin operand "-".
    if !independent && expected.is_none() && path != "-" {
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
    let key = path.trim_start_matches('/');
    let p = object_store::path::Path::from(key);
    let get = obj
        .store
        .get(&p)
        .await
        .with_context(|| format!("get {key}"))?;
    hash_object_response(get, expected).await
}

/// A full GET must describe the entire object, even when the inventory
/// did not provide a size. Reject partial ranges and conflicting metadata
/// before accepting any bytes as independent content evidence.
async fn hash_object_response(
    get: object_store::GetResult,
    expected: Option<u64>,
) -> Result<String> {
    use futures::StreamExt;

    let declared = u64::try_from(get.meta.size).context("Invalid object content length")?;
    anyhow::ensure!(
        get.range.start == 0 && get.range.end == get.meta.size,
        "Content verification requires a complete object range"
    );
    anyhow::ensure!(
        expected.is_none_or(|size| size == declared),
        "Content verification object length differs from inventory"
    );
    let mut stream = get.into_stream();
    let mut hash = ContentHash::new(Some(declared));
    while let Some(chunk) = stream.next().await {
        hash.write_all(&chunk?)?;
    }
    hash.finish()
}

async fn hash_http_request(
    request: reqwest::RequestBuilder,
    expected: Option<u64>,
) -> Result<String> {
    let response = request
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send()
        .await?;
    hash_http_response(response, expected).await
}

/// Independently read a complete identity-encoded HTTP representation.
/// The reviewed inventory size and declared wire length must agree whenever
/// both exist. The stream is still counted and hashed through EOF.
async fn hash_http_response(response: reqwest::Response, expected: Option<u64>) -> Result<String> {
    use futures::StreamExt;

    let declared =
        crate::transfer::declared_full_http_download_length(response.status(), response.headers())?;
    if let (Some(expected), Some(declared)) = (expected, declared) {
        anyhow::ensure!(
            expected == declared,
            "Content verification HTTP length differs from inventory"
        );
    }
    let mut hash = ContentHash::new(expected.or(declared));
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        hash.write_all(&chunk?)?;
    }
    hash.finish()
}

const AGENT_HASH_CHUNK: usize = 128 * 1024;

/// Decode only the requested range. Never accept an empty non-final chunk,
/// an oversized response or a reported digest in place of actual bytes.
fn hash_agent_chunk(hash: &mut ContentHash, data: &str, eof: bool) -> Result<()> {
    use base64::Engine as _;

    anyhow::ensure!(
        data.len() <= AGENT_HASH_CHUNK.div_ceil(3) * 4,
        "Agent hash response exceeds requested range"
    );
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .context("Invalid Agent hash chunk encoding")?;
    anyhow::ensure!(
        bytes.len() <= AGENT_HASH_CHUNK && (!bytes.is_empty() || eof),
        "Invalid Agent hash chunk length"
    );
    hash.write_all(&bytes)?;
    Ok(())
}

async fn hash_agent(
    agent: &Arc<AgentSession>,
    path: &str,
    expected: Option<u64>,
) -> Result<String> {
    use ghostftp_agent_proto::msg::{Request, Response};

    let mut hash = ContentHash::new(expected);
    loop {
        let response = agent
            .request(Request::ReadChunk {
                path: path.to_owned(),
                offset: hash.bytes,
                len: AGENT_HASH_CHUNK as u64,
            })
            .await?;
        let Response::Chunk { data, eof } = response else {
            bail!("Agent did not return a content chunk");
        };
        hash_agent_chunk(&mut hash, &data, eof)?;
        // Reaching the inventory size is not EOF. A final request must still
        // detect appended bytes (including an unexpectedly nonempty file).
        if eof {
            return hash.finish();
        }
    }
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

    #[test]
    fn decoded_provider_bytes_require_exact_length() {
        let bytes = b"\0\xffabc";
        assert_eq!(
            hash_decoded_content(bytes, Some(5)).unwrap(),
            format!("{:x}", Sha256::digest(bytes))
        );
        assert!(hash_decoded_content(bytes, Some(4)).is_err());
        assert!(hash_decoded_content(bytes, Some(6)).is_err());
        assert_eq!(
            hash_decoded_content(b"", Some(0)).unwrap(),
            format!("{:x}", Sha256::digest(b""))
        );
    }

    #[test]
    fn agent_hash_validates_chunk_bounds_and_exact_content() {
        use base64::Engine as _;
        let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);

        let mut hash = ContentHash::new(Some(6));
        hash_agent_chunk(&mut hash, "YWJj", false).unwrap();
        hash_agent_chunk(&mut hash, "ZGVm", false).unwrap();
        assert_eq!(hash.bytes, 6);
        hash_agent_chunk(&mut hash, "", true).unwrap();
        assert_eq!(
            hash.finish().unwrap(),
            format!("{:x}", Sha256::digest(b"abcdef"))
        );

        let mut short = ContentHash::new(Some(4));
        hash_agent_chunk(&mut short, "YWJj", true).unwrap();
        assert!(short.finish().is_err());

        let mut exact = ContentHash::new(Some(3));
        hash_agent_chunk(&mut exact, "YWJj", false).unwrap();
        assert!(hash_agent_chunk(&mut exact, "ZA==", true).is_err());
        assert_eq!(exact.bytes, 3);

        let mut empty = ContentHash::new(Some(0));
        assert!(hash_agent_chunk(&mut empty, "", false).is_err());
        assert!(hash_agent_chunk(&mut empty, "!", true).is_err());
        assert!(hash_agent_chunk(&mut empty, "YQ==", true).is_err());

        let mut bounded = ContentHash::new(None);
        assert!(
            hash_agent_chunk(&mut bounded, &encode(&vec![0; AGENT_HASH_CHUNK + 1]), false).is_err()
        );
        assert_eq!(bounded.bytes, 0);
        hash_agent_chunk(&mut bounded, &encode(&vec![0; AGENT_HASH_CHUNK]), false).unwrap();
        assert_eq!(bounded.bytes, AGENT_HASH_CHUNK as u64);
    }

    #[tokio::test]
    async fn verified_object_hash_checks_full_range_and_declared_length() {
        use object_store::{memory::InMemory, path::Path, ObjectStore};

        let store = InMemory::new();
        let path = Path::from("hash-test");
        store
            .put(&path, bytes::Bytes::from_static(b"abc").into())
            .await
            .unwrap();

        let digest = format!("{:x}", Sha256::digest(b"abc"));
        assert_eq!(
            hash_object_response(store.get(&path).await.unwrap(), None)
                .await
                .unwrap(),
            digest
        );
        assert_eq!(
            hash_object_response(store.get(&path).await.unwrap(), Some(3))
                .await
                .unwrap(),
            digest
        );
        assert!(
            hash_object_response(store.get(&path).await.unwrap(), Some(4))
                .await
                .is_err()
        );

        let mut partial = store.get(&path).await.unwrap();
        partial.range.start = 1;
        assert!(hash_object_response(partial, None).await.is_err());

        let mut short = store.get(&path).await.unwrap();
        short.meta.size = 4;
        short.range.end = 4;
        assert!(hash_object_response(short, None).await.is_err());

        let mut oversized = store.get(&path).await.unwrap();
        oversized.meta.size = 2;
        oversized.range.end = 2;
        assert!(hash_object_response(oversized, None).await.is_err());

        let empty = Path::from("empty");
        store.put(&empty, bytes::Bytes::new().into()).await.unwrap();
        assert_eq!(
            hash_object_response(store.get(&empty).await.unwrap(), None)
                .await
                .unwrap(),
            format!("{:x}", Sha256::digest(b""))
        );
    }

    async fn loopback_response(bytes: &'static [u8]) -> reqwest::Response {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/content", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut peer, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 2048];
            let _ = peer.read(&mut request).await.unwrap();
            peer.write_all(bytes).await.unwrap();
        });
        reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(url)
            .send()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn verified_http_hash_counts_actual_bytes_and_rejects_partial_content() {
        let response = loopback_response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc",
        )
        .await;
        assert_eq!(
            hash_http_response(response, Some(3)).await.unwrap(),
            format!("{:x}", Sha256::digest(b"abc"))
        );

        let response = loopback_response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc",
        )
        .await;
        assert!(hash_http_response(response, Some(4)).await.is_err());

        let response = loopback_response(
            b"HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 0-2/9\r\nConnection: close\r\n\r\nabc",
        )
        .await;
        assert!(hash_http_response(response, Some(3)).await.is_err());
    }

    #[tokio::test]
    async fn verified_http_hash_accepts_chunked_exact_bytes_and_rejects_wrong_size() {
        const RESPONSE: &[u8] = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n3\r\nabc\r\n0\r\n\r\n";
        let response = loopback_response(RESPONSE).await;
        assert_eq!(
            hash_http_response(response, Some(3)).await.unwrap(),
            format!("{:x}", Sha256::digest(b"abc"))
        );
        let response = loopback_response(RESPONSE).await;
        assert!(hash_http_response(response, Some(2)).await.is_err());
        let response = loopback_response(RESPONSE).await;
        assert!(hash_http_response(response, Some(4)).await.is_err());
    }

    #[tokio::test]
    async fn verified_http_hash_distinguishes_same_size_and_checks_empty_objects() {
        let response = loopback_response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nxyz",
        )
        .await;
        assert_ne!(
            hash_http_response(response, Some(3)).await.unwrap(),
            format!("{:x}", Sha256::digest(b"abc"))
        );
        let response =
            loopback_response(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
        assert_eq!(
            hash_http_response(response, Some(0)).await.unwrap(),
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
