//! Strict, bounded parsing of Unix and IIS/MS-DOS FTP LIST responses.

use super::super::{DirEntry, FileKind};
use anyhow::{Context, Result};
use suppaftp::list::File as FtpFile;

fn join(base: &str, name: &str) -> String {
    if base.is_empty() || base == "/" {
        format!("/{}", name.trim_start_matches('/'))
    } else {
        format!(
            "{}/{}",
            base.trim_end_matches('/'),
            name.trim_start_matches('/')
        )
    }
}

/// IIS and Windows FTP servers also return MS-DOS-style LIST records.
/// Keep this parser strict: an ambiguous line is *not* proof that a target
/// is absent, and its size must never silently overflow.
fn dos_listing_entry(line: &str) -> Option<(String, FileKind, u64)> {
    fn token(input: &str) -> Option<(&str, &str)> {
        let input = input.trim_start_matches(char::is_whitespace);
        let end = input.find(char::is_whitespace)?;
        Some((&input[..end], &input[end..]))
    }
    let (date, rest) = token(line)?;
    let (time, rest) = token(rest)?;
    let (kind_or_size, rest) = token(rest)?;
    let name = rest
        .trim_start_matches(char::is_whitespace)
        .trim_end_matches('\r');
    if name.is_empty()
        || name
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '/' | '\\'))
    {
        return None;
    }

    let mut date_parts = date.split(['-', '/']);
    let month = date_parts.next()?.parse::<u8>().ok()?;
    let day = date_parts.next()?.parse::<u8>().ok()?;
    let year_text = date_parts.next()?;
    if date_parts.next().is_some()
        || !matches!(year_text.len(), 2 | 4)
        || !year_text.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let year = year_text.parse::<u16>().ok()?;
    let full_year = if year_text.len() == 2 {
        if year < 70 {
            year + 2000
        } else {
            year + 1900
        }
    } else {
        year
    };
    let leap = full_year % 4 == 0 && (full_year % 100 != 0 || full_year % 400 == 0);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if day == 0 || day > max_day {
        return None;
    }

    let upper_time = time.to_ascii_uppercase();
    let clock = upper_time
        .strip_suffix("AM")
        .or_else(|| upper_time.strip_suffix("PM"))?;
    let (hour, minute) = clock.split_once(':')?;
    if !(1..=2).contains(&hour.len())
        || minute.len() != 2
        || !hour.bytes().all(|b| b.is_ascii_digit())
        || !minute.bytes().all(|b| b.is_ascii_digit())
        || !(1..=12).contains(&hour.parse::<u8>().ok()?)
        || minute.parse::<u8>().ok()? > 59
    {
        return None;
    }

    let (kind, size) = if kind_or_size.eq_ignore_ascii_case("<DIR>") {
        (FileKind::Directory, 0)
    } else {
        let size = kind_or_size.parse::<u64>().ok()?;
        (FileKind::File, size)
    };
    Some((name.to_string(), kind, size))
}

// The FTP library has already materialized the LIST response at this point.
// Bound the published inventory and parse work even when a server sends a
// pathological response; the transport-level allocation is a separate limit.
const MAX_FTP_LIST_ENTRIES: usize = 100_000;
const MAX_FTP_LIST_RAW_BYTES: usize = 32 * 1024 * 1024;
const MAX_FTP_LIST_NAME_BYTES: usize = 16 * 1024 * 1024;

fn validate_ftp_listing_budget(listing: &[String]) -> Result<()> {
    anyhow::ensure!(
        listing.len() <= MAX_FTP_LIST_ENTRIES,
        "FTP LIST refused: maximum entry count exceeded"
    );
    let mut bytes = 0usize;
    for line in listing {
        bytes = bytes
            .checked_add(line.len())
            .context("FTP LIST raw byte count overflow")?;
        anyhow::ensure!(
            bytes <= MAX_FTP_LIST_RAW_BYTES,
            "FTP LIST refused: maximum response byte count exceeded"
        );
    }
    Ok(())
}

pub(super) fn parse_directory_listing(parent: &str, listing: Vec<String>) -> Result<Vec<DirEntry>> {
    validate_ftp_listing_budget(&listing)?;
    let mut entries = Vec::with_capacity(listing.len());
    let mut seen_names = std::collections::HashSet::new();
    let mut name_bytes = 0usize;
    for line in listing {
        if is_ignorable_listing_line(&line) {
            continue;
        }
        let entry = entry_from_listing(parent, &line).ok_or_else(|| {
            anyhow::anyhow!("FTP LIST includes an unsupported or ambiguous directory entry")
        })?;
        name_bytes = name_bytes
            .checked_add(entry.name.len())
            .context("FTP LIST filename byte count overflow")?;
        anyhow::ensure!(
            name_bytes <= MAX_FTP_LIST_NAME_BYTES,
            "FTP LIST refused: maximum filename byte count exceeded"
        );
        anyhow::ensure!(
            seen_names.insert(entry.name.clone()),
            "FTP LIST contains duplicate directory entry names"
        );
        entries.push(entry);
    }
    Ok(entries)
}

/// DOS LIST records have a numeric date token. Dispatch them to the strict
/// DOS parser *before* using the more tolerant Unix LIST implementation:
/// otherwise a malformed DOS time can be interpreted as a valid Unix row.
fn looks_like_dos_listing(line: &str) -> bool {
    line.split_whitespace().next().is_some_and(|date| {
        (date.contains('-') || date.contains('/'))
            && date
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'/'))
    })
}

/// Reject non-Unix server prose before entering SuppaFTP's permissive
/// Unix LIST parser. These are the standard 10 permission/type positions,
/// optionally followed by an ACL/xattr marker.
fn looks_like_unix_listing(line: &str) -> bool {
    let Some(mode) = line.split_whitespace().next() else {
        return false;
    };
    let bytes = mode.as_bytes();
    if !matches!(bytes.len(), 10 | 11)
        || !matches!(bytes[0], b'-' | b'd' | b'l' | b'c' | b'b' | b'p' | b's')
        || !bytes[1..10]
            .iter()
            .all(|ch| matches!(*ch, b'r' | b'w' | b'x' | b'-' | b's' | b'S' | b't' | b'T'))
    {
        return false;
    }
    bytes.len() == 10 || matches!(bytes[10], b'+' | b'@' | b'.')
}

fn is_dot_listing(line: &str) -> bool {
    if looks_like_dos_listing(line) {
        return dos_listing_entry(line).is_some_and(|(name, kind, _)| {
            kind == FileKind::Directory && matches!(name.as_str(), "." | "..")
        });
    }
    looks_like_unix_listing(line)
        && FtpFile::try_from(line.to_string())
            .map(|file| file.is_directory() && matches!(file.name(), "." | ".."))
            .unwrap_or(false)
}

fn is_ignorable_listing_line(line: &str) -> bool {
    let line = line.trim();
    is_dot_listing(line)
        || line.is_empty()
        || line
            .strip_prefix("total ")
            .is_some_and(|count| !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()))
}

fn entry_from_listing(parent: &str, line: &str) -> Option<DirEntry> {
    // FTP LIST is not standardized. Parse Unix and IIS/MS-DOS records, but
    // never invent missing metadata: DOS listings do not prove an mtime.
    if looks_like_dos_listing(line) {
        let (name, kind, size) = dos_listing_entry(line)?;
        if matches!(name.as_str(), "." | "..") {
            return None;
        }
        return Some(DirEntry {
            path: join(parent, &name),
            name,
            kind,
            size,
            modified: None,
            mode: None,
            etag: None,
        });
    }
    if !looks_like_unix_listing(line) {
        return None;
    }
    let f = FtpFile::try_from(line.to_string()).ok()?;
    let name = f.name().to_string();
    if name.is_empty()
        || matches!(name.as_str(), "." | "..")
        || name
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '/' | '\\'))
    {
        return None;
    }
    let kind = if f.is_directory() {
        FileKind::Directory
    } else if f.is_symlink() {
        FileKind::Symlink
    } else if f.is_file() {
        FileKind::File
    } else {
        FileKind::Other
    };
    let path = join(parent, &name);
    let modified = f
        .modified()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .ok();
    Some(DirEntry {
        name,
        path,
        kind,
        size: f.size() as u64,
        modified,
        mode: None,
        etag: None,
    })
}

#[cfg(test)]
mod ftp_list_compatibility_tests {
    use super::FileKind;
    use super::{
        dos_listing_entry, entry_from_listing, is_dot_listing, is_ignorable_listing_line,
        parse_directory_listing, MAX_FTP_LIST_ENTRIES, MAX_FTP_LIST_NAME_BYTES,
        MAX_FTP_LIST_RAW_BYTES,
    };

    #[test]
    fn iis_dos_files_and_directories_preserve_long_unicode_names() {
        let file = entry_from_listing(
            "/incoming",
            "05-13-25  04:17PM                427 report čćž 文件 with spaces.txt",
        )
        .expect("IIS file");
        assert_eq!(file.name, "report čćž 文件 with spaces.txt");
        assert_eq!(file.path, "/incoming/report čćž 文件 with spaces.txt");
        assert!(matches!(file.kind, FileKind::File));
        assert_eq!(file.size, 427);
        assert_eq!(file.modified, None, "DOS timestamps must not be guessed");
        let directory = entry_from_listing(
            "/incoming",
            "04-27-00  09:09PM       <DIR>          Folder Name",
        )
        .expect("IIS directory");
        assert!(matches!(directory.kind, FileKind::Directory));
        assert_eq!(directory.path, "/incoming/Folder Name");
        assert_eq!(directory.size, 0);
    }

    #[test]
    fn iis_dos_dot_and_total_rows_are_not_files() {
        assert!(is_dot_listing("04-27-00  09:09PM       <DIR>          ."));
        assert!(is_dot_listing("04-27-00  09:09PM       <DIR>          .."));
        assert!(is_ignorable_listing_line("total 15"));
        assert!(is_ignorable_listing_line(""));
        assert!(!is_ignorable_listing_line("total private notes"));
        assert!(entry_from_listing("/", "04-27-00  09:09PM       <DIR>          ..").is_none());
    }

    #[test]
    fn invalid_dos_records_fail_closed_instead_of_hiding_files() {
        for line in [
            "13-13-25  04:17PM                427 file.txt",
            "02-29-25  04:17PM                427 file.txt",
            "04-27-25  13:17PM                427 file.txt",
            "04-27-25  09:99AM                427 file.txt",
            "04-27-25  09:09AM                -1 file.txt",
            "04-27-25  09:09AM                18446744073709551616 huge",
            "04-27-25  09:09AM                42 ../escape.txt",
            "04-27-25  09:09AM                42 folder\\escape.txt",
            "04-27-25  09:09AM                42",
            "04-27-25  09:09AM                42 bad\nname",
        ] {
            assert!(
                dos_listing_entry(line).is_none(),
                "accepted malformed IIS record: {line:?}"
            );
            assert!(
                entry_from_listing("/root", line).is_none(),
                "malformed IIS row was accepted by the permissive Unix parser: {line:?}"
            );
        }
        assert!(dos_listing_entry("02-29-24  12:01AM       0 leap-day").is_some());
        assert!(dos_listing_entry("01/31/2025  12:01PM       1 slash-date").is_some());
    }

    #[test]
    fn control_characters_and_non_directory_dot_rows_fail_closed() {
        for name in ["bad\tname", "bad\u{7f}name", "bad\u{85}name", ".", ".."] {
            let row = format!("04-27-25  09:09AM       42 {name}");
            assert!(parse_directory_listing("/root", vec![row]).is_err());
        }
    }

    #[test]
    fn unknown_list_format_refuses_partial_directory_results() {
        let valid = "04-27-25  09:09AM       42 good.txt".to_string();
        let unknown = "LIST malformed entry".to_string();
        let rows = vec![valid.clone(), unknown];
        assert!(parse_directory_listing("/root", rows).is_err());
        let rows = vec!["total 1".to_string(), valid];
        let entries = parse_directory_listing("/root", rows).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "/root/good.txt");
    }

    #[test]
    fn duplicate_names_fail_closed_before_any_partial_inventory_is_returned() {
        let rows = vec![
            "04-27-25  09:09AM       42 collision.txt".to_string(),
            "04-27-25  09:10AM       <DIR> collision.txt".to_string(),
        ];
        let error = parse_directory_listing("/root", rows).unwrap_err();
        assert!(error
            .to_string()
            .contains("duplicate directory entry names"));
    }

    #[test]
    fn oversized_ftp_listing_entry_count_fails_before_parsing() {
        let rows = vec!["04-27-25  09:09AM       42 item".to_string(); MAX_FTP_LIST_ENTRIES + 1];
        let error = parse_directory_listing("/root", rows).unwrap_err();
        assert!(error.to_string().contains("maximum entry count"));
    }

    #[test]
    fn oversized_ftp_listing_byte_budget_fails_closed() {
        let rows = vec!["x".repeat(MAX_FTP_LIST_RAW_BYTES + 1)];
        let error = parse_directory_listing("/root", rows).unwrap_err();
        assert!(error.to_string().contains("maximum response byte count"));
    }

    #[test]
    fn oversized_ftp_filename_budget_fails_closed() {
        let huge_name = "n".repeat(MAX_FTP_LIST_NAME_BYTES + 1);
        let rows = vec![format!("04-27-25  09:09AM       42 {huge_name}")];
        let error = parse_directory_listing("/root", rows).unwrap_err();
        assert!(error.to_string().contains("maximum filename byte count"));
    }

    #[test]
    fn repeated_names_are_detected_across_unix_and_dos_listing_formats() {
        let rows = vec![
            "-rw-r--r-- 1 ftp ftp 1 Apr 12 12:00 same.txt".to_string(),
            "04-27-25  09:09AM       1 same.txt".to_string(),
        ];
        assert!(parse_directory_listing("/root", rows).is_err());
    }

    #[test]
    fn unix_listing_still_parses_and_dos_listing_stays_non_destructive() {
        let unix = "-rw-r--r-- 1 ftp ftp 5 Apr 12 12:00 ordinary.txt";
        let parsed = entry_from_listing("/root", unix).expect("Unix LIST still supported");
        assert_eq!(parsed.name, "ordinary.txt");
        assert_eq!(parsed.size, 5);
        assert!(matches!(parsed.kind, FileKind::File));
        assert!(entry_from_listing("/root", "LIST server returned malformed data").is_none());
        assert!(
            entry_from_listing("/root", "drwxr-xr-x 1 ftp ftp 0 Apr 12 12:00 Folder").is_some()
        );
        assert!(
            entry_from_listing("/root", "-rw-r--r-- 1 ftp ftp 5 Apr 12 12:00 ../escape").is_none()
        );
        assert!(
            entry_from_listing("/root", "-rw-r--r-- 1 ftp ftp 5 Apr 12 12:00 bad\\name").is_none()
        );
    }
}
