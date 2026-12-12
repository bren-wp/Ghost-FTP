//! Strict, bounded machine-readable FTP directory inventories.

use anyhow::{Context, Result};

const MAX_MLSD_ENTRIES: usize = 25_000;
const MAX_MLSD_BYTES: usize = 8 * 1024 * 1024;

/// Decode only unambiguous RFC 3659 directory entries. An unknown type,
/// malformed fact or unsafe basename must abort the complete inventory.
pub(super) fn parse_mlsd(parent: &str, lines: Vec<String>) -> Result<Vec<(String, bool)>> {
    anyhow::ensure!(
        lines.len() <= MAX_MLSD_ENTRIES,
        "FTP MLSD refused: maximum entry count exceeded"
    );
    let mut bytes = 0usize;
    let mut entries = Vec::new();
    let mut names = std::collections::HashSet::new();
    for line in lines {
        bytes = bytes
            .checked_add(line.len())
            .context("FTP MLSD byte count overflow")?;
        anyhow::ensure!(
            bytes <= MAX_MLSD_BYTES,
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
        anyhow::ensure!(
            names.insert(name.to_owned()),
            "FTP MLSD refused: duplicate directory entry name"
        );
        entries.push((
            format!("{}/{name}", parent.trim_end_matches('/')),
            is_directory,
        ));
    }
    Ok(entries)
}
