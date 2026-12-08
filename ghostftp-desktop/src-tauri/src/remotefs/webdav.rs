use super::{Capabilities, ChangeSignal, DirEntry, FileKind, RemoteFs};
use crate::session::webdav::PROPFIND_BODY;
use crate::session::WebdavSession;
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use percent_encoding::percent_decode_str;
use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::Method;
use std::sync::Arc;

// A malicious DAV endpoint must not allocate unbounded XML or yield an
// incomplete inventory that Mirror later treats as authoritative.
const MAX_WEBDAV_LISTING_BYTES: usize = 16 * 1024 * 1024;
const MAX_WEBDAV_RESPONSES: usize = 100_000;
const MAX_WEBDAV_XML_DEPTH: usize = 128;
const MAX_WEBDAV_FIELD_BYTES: usize = 64 * 1024;

fn append_bounded_xml(bytes: &mut Vec<u8>, chunk: &[u8]) -> Result<()> {
    anyhow::ensure!(
        chunk.len() <= MAX_WEBDAV_LISTING_BYTES.saturating_sub(bytes.len()),
        "WebDAV PROPFIND listing exceeds the permitted response size"
    );
    bytes.extend_from_slice(chunk);
    Ok(())
}

async fn read_bounded_multistatus(mut response: reqwest::Response) -> Result<String> {
    anyhow::ensure!(
        response
            .content_length()
            .is_none_or(|len| len <= MAX_WEBDAV_LISTING_BYTES as u64),
        "WebDAV PROPFIND declared response size exceeds the limit"
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .context("stream WebDAV PROPFIND response")?
    {
        append_bounded_xml(&mut bytes, &chunk)?;
    }
    String::from_utf8(bytes).context("WebDAV PROPFIND response is not valid UTF-8")
}

/// RemoteFs over WebDAV (Nextcloud, ownCloud, Hetzner Storage Box, and the
/// generic long tail). Real directories, rename via `MOVE`, no chmod. Change
/// detection leans on the per-resource ETag (`getetag`); servers that omit it
/// degrade to the mtime+size the entries still carry.
pub struct WebdavFs {
    session: Arc<WebdavSession>,
}

impl WebdavFs {
    pub fn new(session: Arc<WebdavSession>) -> Self {
        Self { session }
    }

    fn propfind_method() -> Method {
        Method::from_bytes(b"PROPFIND").expect("PROPFIND is a valid method token")
    }
}

#[async_trait]
impl RemoteFs for WebdavFs {
    async fn list_dir(&self, path: &str) -> Result<Vec<DirEntry>> {
        let url = self.session.url_for(path, true);
        let resp = self
            .session
            .request(Self::propfind_method(), url)
            .header("Depth", "1")
            .header("Content-Type", "application/xml")
            .body(PROPFIND_BODY)
            .send()
            .await
            .with_context(|| format!("PROPFIND {path}"))?;

        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(anyhow!("{path}: not found"));
        }
        if status.as_u16() != 207 {
            return Err(anyhow!("PROPFIND {path} failed: HTTP {}", status.as_u16()));
        }

        let body = read_bounded_multistatus(resp)
            .await
            .context("read bounded PROPFIND body")?;
        parse_multistatus(&body, &self.session.base_path(), path)
            .with_context(|| format!("invalid or incomplete PROPFIND listing for {path}"))
    }

    async fn rename(&self, from: &str, to: &str) -> Result<()> {
        let src = self.session.url_for(from, false);
        let dst = self.session.url_for(to, false);
        let resp = self
            .session
            .request(Method::from_bytes(b"MOVE").unwrap(), src)
            .header("Destination", dst.as_str())
            // Don't silently clobber an existing target — mirrors SFTP/local rename.
            .header("Overwrite", "F")
            .send()
            .await
            .with_context(|| format!("MOVE {from} -> {to}"))?;
        if !resp.status().is_success() {
            return Err(anyhow!(
                "rename {from} -> {to} failed: HTTP {}",
                resp.status().as_u16()
            ));
        }
        Ok(())
    }

    async fn delete(&self, path: &str, recursive: bool) -> Result<()> {
        super::validate_remote_delete_path(path)?;
        let url = self.session.url_for(path, false);
        let collection = self.session.url_for(path, true);
        let resp = self
            .session
            .request(Method::DELETE, url.clone())
            .send()
            .await
            .with_context(|| format!("DELETE {path}"))?;

        // Apache may canonicalize a collection with a trailing slash. Keep
        // the HTTP client's redirect policy disabled and retry only the exact
        // locally constructed collection URL after explicit recursive intent.
        let resp = if recursive
            && is_collection_redirect(
                resp.status(),
                resp.headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|value| value.to_str().ok()),
                &url,
                &collection,
            ) {
            self.session
                .request(Method::DELETE, collection)
                .send()
                .await
                .with_context(|| format!("DELETE collection {path}"))?
        } else {
            resp
        };
        let status = resp.status();
        if status == reqwest::StatusCode::MULTI_STATUS
            || !(status.is_success() || status == reqwest::StatusCode::NOT_FOUND)
        {
            return Err(anyhow!("delete {path} failed: HTTP {}", status.as_u16()));
        }
        Ok(())
    }

    async fn create_dir(&self, path: &str) -> Result<()> {
        let url = self.session.url_for(path, true);
        let resp = self
            .session
            .request(Method::from_bytes(b"MKCOL").unwrap(), url)
            .send()
            .await
            .with_context(|| format!("MKCOL {path}"))?;
        if !resp.status().is_success() {
            return Err(anyhow!(
                "create dir {path} failed: HTTP {}",
                resp.status().as_u16()
            ));
        }
        Ok(())
    }

    async fn chmod(&self, _path: &str, _mode: u32) -> Result<()> {
        Err(anyhow!("WebDAV has no POSIX permissions"))
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            can_chmod: false,
            can_symlink: false,
            can_rename: true,
            has_directories: true,
            has_shell: false,
            // ETag is the reliable change token; entries also carry mtime+size
            // for servers that omit getetag.
            change_signal: ChangeSignal::Etag,
        }
    }
}

/// Permit only the canonical slash variant of the same authenticated resource.
/// Never use an arbitrary server-provided URL as a destructive request target.
fn is_collection_redirect(
    status: reqwest::StatusCode,
    location: Option<&str>,
    original: &url::Url,
    collection: &url::Url,
) -> bool {
    original != collection
        && matches!(
            status,
            reqwest::StatusCode::MOVED_PERMANENTLY | reqwest::StatusCode::PERMANENT_REDIRECT
        )
        && location
            .and_then(|value| original.join(value).ok())
            .as_ref()
            == Some(collection)
}

/// Which prop's text we're currently accumulating inside a `<response>`.
#[derive(PartialEq)]
enum Field {
    Href,
    ContentLength,
    LastModified,
    Etag,
    Status,
}

/// Parse a WebDAV `multistatus` (207) body into directory entries, resolving each
/// `href` against the DAV root `base_path` and dropping the self-entry for
/// `request_path`. Namespace-prefix agnostic (matches on local element names) so
/// it handles Nextcloud (`d:`), Apache mod_dav (`D:`/`lp1:`), and bare servers.
fn parse_multistatus(xml: &str, base_path: &str, request_path: &str) -> Result<Vec<DirEntry>> {
    anyhow::ensure!(
        xml.len() <= MAX_WEBDAV_LISTING_BYTES,
        "WebDAV XML listing exceeds the permitted size"
    );
    let request_norm = format!("/{}", request_path.trim_matches('/'));
    let request_norm = if request_norm == "/" {
        "/".to_string()
    } else {
        request_norm
    };

    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut open_elements = 0usize;
    let mut saw_root = false;
    let mut response_count = 0usize;

    // Per-response accumulators.
    let mut href: Option<String> = None;
    let mut is_collection = false;
    let mut size: Option<u64> = None;
    let mut etag: Option<String> = None;
    let mut modified: Option<i64> = None;
    let mut successful_propstat = false;
    let mut propstat_status: Option<u16> = None;
    let mut previous_props = None;

    let mut in_resourcetype = false;
    let mut capture: Option<Field> = None;
    let mut buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if open_elements == 0 {
                    if saw_root || e.local_name().as_ref() != b"multistatus" {
                        return Err(anyhow!("invalid WebDAV XML: expected one multistatus root"));
                    }
                    saw_root = true;
                }
                open_elements += 1;
                anyhow::ensure!(
                    open_elements <= MAX_WEBDAV_XML_DEPTH,
                    "WebDAV XML exceeds the maximum nesting depth"
                );
                let local = e.local_name();
                match local.as_ref() {
                    b"response" => {
                        href = None;
                        is_collection = false;
                        size = None;
                        etag = None;
                        modified = None;
                        successful_propstat = false;
                        propstat_status = None;
                        previous_props = None;
                    }
                    b"propstat" => {
                        anyhow::ensure!(previous_props.is_none(), "nested WebDAV propstat");
                        previous_props = Some((is_collection, size, etag.take(), modified.take()));
                        is_collection = false;
                        size = None;
                        propstat_status = None;
                    }
                    b"status" => {
                        capture = Some(Field::Status);
                        buf.clear();
                    }
                    b"href" => {
                        capture = Some(Field::Href);
                        buf.clear();
                    }
                    b"resourcetype" => in_resourcetype = true,
                    b"collection" if in_resourcetype => is_collection = true,
                    b"getcontentlength" => {
                        capture = Some(Field::ContentLength);
                        buf.clear();
                    }
                    b"getlastmodified" => {
                        capture = Some(Field::LastModified);
                        buf.clear();
                    }
                    b"getetag" => {
                        capture = Some(Field::Etag);
                        buf.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if open_elements == 0 {
                    return Err(anyhow!(
                        "invalid WebDAV XML: no complete multistatus listing"
                    ));
                }
                let local = e.local_name();
                if local.as_ref() == b"collection" && in_resourcetype {
                    is_collection = true;
                }
            }
            Ok(Event::Text(e)) => {
                if capture.is_some() {
                    let t = e
                        .unescape()
                        .context("invalid escaped text in WebDAV listing")?;
                    anyhow::ensure!(
                        t.len() <= MAX_WEBDAV_FIELD_BYTES.saturating_sub(buf.len()),
                        "WebDAV XML field exceeds the maximum length"
                    );
                    buf.push_str(&t);
                }
            }
            Ok(Event::CData(e)) => {
                if capture.is_some() {
                    anyhow::ensure!(
                        e.len() <= MAX_WEBDAV_FIELD_BYTES.saturating_sub(buf.len()),
                        "WebDAV XML CDATA field exceeds the maximum length"
                    );
                    buf.push_str(&String::from_utf8_lossy(&e));
                }
            }
            Ok(Event::End(e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    b"href" => {
                        href = Some(buf.trim().to_string());
                        capture = None;
                    }
                    b"getcontentlength" => {
                        // Only overwrite on a real value: a 404 propstat block
                        // re-declares the prop empty and must not clobber the 200.
                        if let Ok(n) = buf.trim().parse::<u64>() {
                            size = Some(n);
                        }
                        capture = None;
                    }
                    b"getlastmodified" => {
                        if let Some(ts) = parse_http_date(buf.trim()) {
                            modified = Some(ts);
                        }
                        capture = None;
                    }
                    b"getetag" => {
                        let clean = clean_etag(buf.trim());
                        if !clean.is_empty() {
                            etag = Some(clean);
                        }
                        capture = None;
                    }
                    b"status" => {
                        let code = buf
                            .split_whitespace()
                            .nth(1)
                            .and_then(|code| code.parse::<u16>().ok())
                            .context("invalid WebDAV status")?;
                        if previous_props.is_some() {
                            anyhow::ensure!(
                                propstat_status.replace(code).is_none(),
                                "duplicate WebDAV propstat status"
                            );
                        } else {
                            anyhow::ensure!(
                                (200..300).contains(&code),
                                "WebDAV resource status {code} prevents a complete listing"
                            );
                        }
                        capture = None;
                    }
                    b"propstat" => {
                        let (old_collection, old_size, old_etag, old_modified) = previous_props
                            .take()
                            .context("WebDAV propstat ended without a start")?;
                        let code = propstat_status
                            .take()
                            .context("missing WebDAV propstat status")?;
                        if (200..300).contains(&code) {
                            successful_propstat = true;
                            is_collection |= old_collection;
                            size = size.or(old_size);
                            etag = etag.take().or(old_etag);
                            modified = modified.or(old_modified);
                        } else {
                            // Failed properties must never replace successful metadata.
                            is_collection = old_collection;
                            size = old_size;
                            etag = old_etag;
                            modified = old_modified;
                        }
                    }
                    b"resourcetype" => in_resourcetype = false,
                    b"response" => {
                        anyhow::ensure!(
                            successful_propstat && previous_props.is_none(),
                            "WebDAV response lacks successful property metadata"
                        );
                        response_count += 1;
                        anyhow::ensure!(
                            response_count <= MAX_WEBDAV_RESPONSES,
                            "WebDAV response count limit exceeded"
                        );
                        if let Some(h) = href.take() {
                            let (entry_path, name) = href_to_path(&h, base_path).context(
                                "WebDAV listing contains an invalid or out-of-root href",
                            )?;
                            if entry_path != request_norm {
                                out.push(DirEntry {
                                    name,
                                    path: entry_path,
                                    kind: if is_collection {
                                        FileKind::Directory
                                    } else {
                                        FileKind::File
                                    },
                                    size: size.unwrap_or(0),
                                    modified,
                                    mode: None,
                                    etag: etag.take(),
                                });
                            }
                        } else {
                            return Err(anyhow!("invalid WebDAV response: missing href"));
                        }
                    }
                    _ => {}
                }
                open_elements = open_elements
                    .checked_sub(1)
                    .ok_or_else(|| anyhow!("invalid WebDAV XML: unexpected closing tag"))?;
            }
            Ok(Event::Eof) => {
                if !saw_root || open_elements != 0 || response_count == 0 {
                    return Err(anyhow!("invalid or incomplete WebDAV multistatus listing"));
                }
                break;
            }
            Err(e) => return Err(anyhow!("invalid WebDAV XML: {e}")),
            _ => {}
        }
    }

    Ok(out)
}

/// Turn a PROPFIND `href` into a Ghost FTP path (`/dir/file`) + display name relative
/// to the DAV root. Returns `None` for hrefs that aren't under the base (skipped
/// rather than mis-rendered).
fn href_to_path(href: &str, base_path: &str) -> Option<(String, String)> {
    // href may be a full URL or a server-absolute path.
    let path_part = if let Some(idx) = href.find("://") {
        let rest = &href[idx + 3..];
        match rest.find('/') {
            Some(slash) => &rest[slash..],
            None => "/",
        }
    } else {
        href
    };

    // Validate raw percent-encoded segments *before* concatenating them.
    // Encoded path separators, traversal, NUL and non-UTF8 names must not
    // become ambiguous remote filesystem paths.
    for segment in path_part.split('/') {
        let decoded = percent_decode_str(segment).decode_utf8().ok()?;
        if matches!(decoded.as_ref(), "." | "..")
            || decoded
                .chars()
                .any(|ch| ch.is_control() || ch == '/' || ch == '\\')
        {
            return None;
        }
    }
    let decoded_href = percent_decode_str(path_part)
        .decode_utf8()
        .ok()?
        .into_owned();
    let decoded_base = percent_decode_str(base_path)
        .decode_utf8_lossy()
        .into_owned();

    let hp = decoded_href.trim_end_matches('/');
    let bp = decoded_base.trim_end_matches('/');

    let rel = if hp == bp {
        "" // the collection itself
    } else {
        hp.strip_prefix(bp)?.strip_prefix('/')?
    };

    let entry_path = if rel.is_empty() {
        "/".to_string()
    } else {
        format!("/{rel}")
    };
    let name = rel.rsplit('/').next().unwrap_or(rel).to_string();
    Some((entry_path, name))
}

/// Strip the surrounding quotes and any weak-validator `W/` prefix off an ETag.
fn clean_etag(raw: &str) -> String {
    raw.trim()
        .trim_start_matches("W/")
        .trim_matches('"')
        .to_string()
}

/// Parse an RFC 1123 HTTP-date (always GMT for `getlastmodified`) into a Unix
/// timestamp. Deliberately dependency-free — the format is fixed. Shared with the
/// HTTP autoindex backend (`Last-Modified` headers, nginx-JSON `mtime`).
pub(crate) fn parse_http_date(s: &str) -> Option<i64> {
    // "Mon, 15 Jul 2024 12:34:56 GMT"
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }
    let day: i64 = parts[1].parse().ok()?;
    let month = month_num(parts[2])?;
    let year: i64 = parts[3].parse().ok()?;
    let time: Vec<&str> = parts[4].split(':').collect();
    if time.len() != 3 {
        return None;
    }
    let hh: i64 = time[0].parse().ok()?;
    let mm: i64 = time[1].parse().ok()?;
    let ss: i64 = time[2].parse().ok()?;
    Some(days_from_civil(year, month, day) * 86400 + hh * 3600 + mm * 60 + ss)
}

fn month_num(m: &str) -> Option<i64> {
    Some(match m {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    })
}

/// Days since the Unix epoch for a civil (proleptic Gregorian) date. Howard
/// Hinnant's `days_from_civil` algorithm. Shared with the Dropbox backend's
/// ISO-8601 timestamp parser.
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400; // [0, 399]
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146097 + doe - 719468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_redirect_requires_exact_same_resource() {
        let original = url::Url::parse("https://dav.example.org/share/dir").unwrap();
        let collection = url::Url::parse("https://dav.example.org/share/dir/").unwrap();
        for status in [
            reqwest::StatusCode::MOVED_PERMANENTLY,
            reqwest::StatusCode::PERMANENT_REDIRECT,
        ] {
            for location in ["/share/dir/", "https://dav.example.org/share/dir/"] {
                assert!(is_collection_redirect(
                    status,
                    Some(location),
                    &original,
                    &collection,
                ));
            }
            for location in [
                "/share/",
                "/share/other/",
                "https://other.example.org/share/dir/",
                "http://dav.example.org/share/dir/",
                "https://dav.example.org:8443/share/dir/",
                "/share/dir/?token=unexpected",
                "/share/dir/#fragment",
                "https://user@dav.example.org/share/dir/",
            ] {
                assert!(!is_collection_redirect(
                    status,
                    Some(location),
                    &original,
                    &collection,
                ));
            }
            assert!(!is_collection_redirect(
                status,
                None,
                &original,
                &collection,
            ));
        }
        assert!(!is_collection_redirect(
            reqwest::StatusCode::FOUND,
            Some("/share/dir/"),
            &original,
            &collection,
        ));
    }

    // A Nextcloud-style multistatus: `d:` prefix, full-path hrefs, quoted etags,
    // one collection (the requested dir, dropped as self) + a subdir + a file.
    const NEXTCLOUD: &str = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:">
  <d:response>
    <d:href>/remote.php/dav/files/alice/docs/</d:href>
    <d:propstat>
      <d:prop>
        <d:resourcetype><d:collection/></d:resourcetype>
        <d:getlastmodified>Mon, 15 Jul 2024 12:34:56 GMT</d:getlastmodified>
        <d:getetag>"abc123"</d:getetag>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:response>
    <d:href>/remote.php/dav/files/alice/docs/sub/</d:href>
    <d:propstat>
      <d:prop>
        <d:resourcetype><d:collection/></d:resourcetype>
        <d:getetag>"dir-etag"</d:getetag>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:response>
    <d:href>/remote.php/dav/files/alice/docs/report%20final.pdf</d:href>
    <d:propstat>
      <d:prop>
        <d:resourcetype/>
        <d:getcontentlength>2048</d:getcontentlength>
        <d:getlastmodified>Tue, 16 Jul 2024 09:00:00 GMT</d:getlastmodified>
        <d:getetag>W/"weak-etag"</d:getetag>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
    <d:propstat>
      <d:prop><d:getcontentlength/></d:prop>
      <d:status>HTTP/1.1 404 Not Found</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;

    #[test]
    fn parses_nextcloud_listing() {
        let entries =
            parse_multistatus(NEXTCLOUD, "/remote.php/dav/files/alice/", "/docs").unwrap();
        // Self-entry (docs/) dropped; a subdir + a file remain.
        assert_eq!(entries.len(), 2);

        let sub = entries.iter().find(|e| e.name == "sub").expect("sub dir");
        assert_eq!(sub.kind, FileKind::Directory);
        assert_eq!(sub.path, "/docs/sub");
        assert_eq!(sub.etag.as_deref(), Some("dir-etag"));

        // Percent-encoded name is decoded; 404-block empty length doesn't clobber.
        let file = entries
            .iter()
            .find(|e| e.name == "report final.pdf")
            .expect("pdf file");
        assert_eq!(file.kind, FileKind::File);
        assert_eq!(file.path, "/docs/report final.pdf");
        assert_eq!(file.size, 2048);
        assert_eq!(file.etag.as_deref(), Some("weak-etag"));
        assert!(file.modified.is_some());
    }

    // Apache mod_dav style: `D:` prefix, path hrefs, no etags, sizes present.
    const APACHE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<D:multistatus xmlns:D="DAV:">
<D:response>
<D:href>/share/</D:href>
<D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop>
<D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
<D:response>
<D:href>/share/notes.txt</D:href>
<D:propstat><D:prop>
<D:resourcetype/>
<D:getcontentlength>17</D:getcontentlength>
<D:getlastmodified>Wed, 01 Jan 2020 00:00:00 GMT</D:getlastmodified>
</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
</D:multistatus>"#;

    #[test]
    fn parses_apache_listing_without_etags() {
        let entries = parse_multistatus(APACHE, "/share/", "/").unwrap();
        assert_eq!(entries.len(), 1);
        let f = &entries[0];
        assert_eq!(f.name, "notes.txt");
        assert_eq!(f.path, "/notes.txt");
        assert_eq!(f.size, 17);
        assert!(f.etag.is_none());
        assert_eq!(f.modified, Some(1_577_836_800)); // 2020-01-01T00:00:00Z
    }

    #[test]
    fn full_url_hrefs_resolve() {
        let xml = r#"<multistatus xmlns="DAV:">
<response><href>https://dav.example.invalid/dav/photo.jpg</href>
<propstat><prop><resourcetype/><getcontentlength>9</getcontentlength></prop>
<status>HTTP/1.1 200 OK</status></propstat></response></multistatus>"#;
        let entries = parse_multistatus(xml, "/dav/", "/").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "photo.jpg");
        assert_eq!(entries[0].path, "/photo.jpg");
    }

    #[test]
    fn rejects_partial_or_invalid_webdav_listing() {
        // An interrupted response must not become a successful partial inventory:
        // Mirror must never interpret the missing children as deletions.
        let truncated = NEXTCLOUD.split("</d:multistatus>").next().unwrap();
        assert!(parse_multistatus(truncated, "/remote.php/dav/files/alice/", "/docs").is_err());
        assert!(parse_multistatus("<html>login required</html>", "/dav/", "/").is_err());
        assert!(parse_multistatus("", "/dav/", "/").is_err());
        assert!(parse_multistatus("<multistatus xmlns='DAV:'/>", "/dav/", "/").is_err());
        assert!(parse_multistatus(
            "<multistatus xmlns='DAV:'><response><propstat/></response></multistatus>",
            "/dav/",
            "/"
        )
        .is_err());
        assert!(parse_multistatus(
            "<multistatus xmlns='DAV:'><response><href>/dav/x</href></response>",
            "/dav/",
            "/"
        )
        .is_err());
    }

    #[test]
    fn rejects_failed_resources_and_invalid_href_in_complete_xml() {
        let failed = APACHE.replace("HTTP/1.1 200 OK", "HTTP/1.1 403 Forbidden");
        assert!(parse_multistatus(&failed, "/share/", "/").is_err());
        let invalid = APACHE.replace("/share/notes.txt", "/share/%2e%2e/notes.txt");
        assert!(parse_multistatus(&invalid, "/share/", "/").is_err());
        let failed_prop = NEXTCLOUD.replace(
            "<d:getcontentlength/></d:prop>",
            "<d:getcontentlength>9999</d:getcontentlength></d:prop>",
        );
        let entries =
            parse_multistatus(&failed_prop, "/remote.php/dav/files/alice/", "/docs").unwrap();
        assert_eq!(
            entries
                .iter()
                .find(|e| e.name == "report final.pdf")
                .unwrap()
                .size,
            2048
        );
    }

    #[test]
    fn webdav_listing_rejects_unbounded_responses_and_nesting() {
        let mut body = vec![0u8; MAX_WEBDAV_LISTING_BYTES];
        assert!(append_bounded_xml(&mut body, b"x").is_err());
        assert_eq!(body.len(), MAX_WEBDAV_LISTING_BYTES);

        let deeply_nested = format!(
            "<multistatus>{}<response><href>/dav/x</href></response>{}</multistatus>",
            "<inner>".repeat(MAX_WEBDAV_XML_DEPTH),
            "</inner>".repeat(MAX_WEBDAV_XML_DEPTH)
        );
        assert!(parse_multistatus(&deeply_nested, "/dav/", "/").is_err());

        let huge_field = "a".repeat(MAX_WEBDAV_FIELD_BYTES + 1);
        let oversized = format!(
            "<multistatus><response><href>/dav/{huge_field}</href></response></multistatus>"
        );
        assert!(parse_multistatus(&oversized, "/dav/", "/").is_err());
    }

    #[test]
    fn webdav_href_rejects_encoded_traversal_and_ambiguous_prefixes() {
        for bad in [
            "/dav/%2e%2e/escape.txt",
            "/dav/../escape.txt",
            "/dav/%2fetc/passwd",
            "/dav/%5cserver",
            "/dav/%00zero",
            "/davextra/pretend.txt",
            "/dav/malformed%FF.txt",
        ] {
            assert!(href_to_path(bad, "/dav/").is_none(), "{bad}");
        }
        assert_eq!(
            href_to_path("/dav/report%20final.pdf", "/dav/"),
            Some(("/report final.pdf".into(), "report final.pdf".into()))
        );
    }

    #[test]
    fn http_date_epoch() {
        assert_eq!(parse_http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(
            parse_http_date("Mon, 15 Jul 2024 12:34:56 GMT"),
            Some(1_721_046_896)
        );
        assert_eq!(parse_http_date("garbage"), None);
    }

    #[test]
    fn etag_cleaning() {
        assert_eq!(clean_etag(r#""abc""#), "abc");
        assert_eq!(clean_etag(r#"W/"weak""#), "weak");
        assert_eq!(clean_etag(""), "");
    }

    /// End-to-end against a real HTTPS WebDAV server. Explicitly ignored by the
    /// default unit suite; requesting it without credentials is a failure.
    /// Run with `cargo test --lib live_webdav_roundtrip -- --ignored` after starting one
    /// (e.g. wsgidav). Exercises connect → mkcol → put → list → get → move →
    /// delete through Ghost FTP's own WebdavFs/WebdavSession, not just the parser.
    #[tokio::test]
    #[ignore = "requires a live WebDAV server (GHOSTFTP_WEBDAV_URL/USER/PASS)"]
    async fn live_webdav_roundtrip() {
        use crate::profiles::{AuthMethod, ConnectionProfile};
        use crate::session::webdav::webdav_connect;
        use reqwest::Method;

        let url = std::env::var("GHOSTFTP_WEBDAV_URL").expect("required live HTTPS endpoint");
        let user = std::env::var("GHOSTFTP_WEBDAV_USER").unwrap_or_default();
        let pass = std::env::var("GHOSTFTP_WEBDAV_PASS").expect("required live password/token");
        assert!(
            !pass.is_empty(),
            "live WebDAV requires authenticated access"
        );

        let profile = ConnectionProfile {
            icon: None,
            id: "test".into(),
            name: "webdav-test".into(),
            protocol: "webdav".into(),
            host: "127.0.0.1".into(),
            port: 443,
            username: user,
            auth: AuthMethod::Password { password: pass },
            default_remote_path: None,
            description: None,
            color: None,
            auto_connect: None,
            bucket: None,
            region: None,
            endpoint: Some(url),
            account: None,
            agent_key: None,
            group: None,
            favorite: None,
            bookmarked: None,
            tags: None,
            last_used: None,
            sort_order: None,
            jump_host: None,
            jump_port: None,
            jump_username: None,
            keep_alive_seconds: None,
            reconnect_attempts: None,
        };

        let sess = Arc::new(webdav_connect(&profile).await.expect("connect"));
        let fs = WebdavFs::new(sess.clone());

        // Never delete a predictable path or an existing user's collection.
        let name = format!("ghostftp-e2e-{}", uuid::Uuid::new_v4().simple());
        let root = format!("/{name}");
        let original = format!("{root}/hello.txt");
        let occupied = format!("{root}/occupied.txt");
        let renamed = format!("{root}/renamed.txt");

        let mut invalid = profile.clone();
        invalid.auth = AuthMethod::Password {
            password: uuid::Uuid::new_v4().to_string(),
        };
        assert!(
            webdav_connect(&invalid).await.is_err(),
            "server accepted deliberately invalid credentials"
        );

        fs.create_dir(&root).await.expect("mkcol unique fixture");
        let result: Result<()> = async {
            for (path, payload) in [
                (original.as_str(), "hi there"),
                (occupied.as_str(), "preserve existing file"),
            ] {
                let response = sess
                    .request(Method::PUT, sess.url_for(path, false))
                    .header("If-None-Match", "*")
                    .body(payload)
                    .send()
                    .await?;
                anyhow::ensure!(response.status().is_success(), "fixture PUT failed");
            }

            let entries = fs.list_dir(&root).await?;
            let hello = entries
                .iter()
                .find(|e| e.name == "hello.txt")
                .context("hello.txt missing from listing")?;
            anyhow::ensure!(
                hello.kind == FileKind::File && hello.size == 8 && hello.path == original,
                "unexpected WebDAV listing metadata"
            );

            anyhow::ensure!(
                fs.rename(&original, &occupied).await.is_err(),
                "MOVE replaced an occupied destination"
            );
            for (path, expected) in [
                (original.as_str(), "hi there"),
                (occupied.as_str(), "preserve existing file"),
            ] {
                let response = sess
                    .request(Method::GET, sess.url_for(path, false))
                    .send()
                    .await?
                    .error_for_status()?;
                anyhow::ensure!(response.text().await? == expected, "file contents changed");
            }

            fs.rename(&original, &renamed).await?;
            let fresh = Arc::new(webdav_connect(&profile).await?);
            let fresh_fs = WebdavFs::new(fresh.clone());
            let entries = fresh_fs.list_dir(&root).await?;
            anyhow::ensure!(
                entries.iter().any(|e| e.name == "renamed.txt")
                    && !entries.iter().any(|e| e.name == "hello.txt"),
                "rename not visible after reconnect"
            );
            let got = fresh
                .request(Method::GET, fresh.url_for(&renamed, false))
                .send()
                .await?
                .error_for_status()?
                .text()
                .await?;
            anyhow::ensure!(got == "hi there", "reconnected download differs");

            fresh_fs.delete(&renamed, false).await?;
            fresh_fs.delete(&occupied, false).await?;
            anyhow::ensure!(
                fresh_fs.list_dir(&root).await?.is_empty(),
                "deleted fixture files remain visible"
            );
            Ok(())
        }
        .await;

        // Always attempt cleanup, even when a test operation failed. The only
        // recursive delete targets the collection created successfully above.
        let cleanup = fs.delete(&root, true).await;
        result.expect("live WebDAV operations");
        cleanup.expect("delete unique fixture");
        let entries = fs.list_dir("/").await.expect("list root");
        assert!(!entries.iter().any(|e| e.name == name));

        eprintln!("live_webdav_roundtrip: OK");
    }
}
