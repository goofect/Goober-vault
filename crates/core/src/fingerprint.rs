//! Block fingerprints: the content-derived key a block identity is minted from, and the
//! portable `^anchor` derived from it. Pure functions of a note's path and parsed source,
//! so both the catalog (store) and metadata (feature logic) can use them without
//! depending on each other.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use unicode_normalization::UnicodeNormalization;

use crate::markdown::Analysis;
use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
pub struct BlockFingerprint {
    pub path: String,
    pub heading_path: Vec<String>,
    pub kind: String,
    pub content_hash: String,
    pub occurrence_rank: u32,
}

impl BlockFingerprint {
    pub fn new(
        path: &str,
        heading_path: &[String],
        kind: &str,
        source: &str,
        occurrence_rank: u32,
    ) -> Self {
        let normalized: Cow<'_, str> = if source.is_ascii() && !source.as_bytes().contains(&b'\r') {
            Cow::Borrowed(source)
        } else {
            Cow::Owned(
                source
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .nfc()
                    .collect(),
            )
        };
        Self {
            path: normalize_fingerprint_text(path),
            heading_path: heading_path
                .iter()
                .map(|part| normalize_fingerprint_text(part))
                .collect(),
            kind: kind.to_string(),
            content_hash: blake3::hash(normalized.as_bytes()).to_hex().to_string(),
            occurrence_rank,
        }
    }

    pub(crate) fn key(&self) -> Result<String> {
        // Keep the sorted key order used by the prior Value-based encoding. These strings
        // are catalog map keys, so changing their byte representation would break lookup.
        serde_json::to_string(&self.key_view()).map_err(|e| Error::Catalog(e.to_string()))
    }
}

#[derive(Serialize)]
struct FingerprintKey<'a> {
    content_hash: &'a str,
    heading_path: &'a [String],
    kind: &'a str,
    occurrence_rank: u32,
    path: &'a str,
}

impl BlockFingerprint {
    fn key_view(&self) -> FingerprintKey<'_> {
        FingerprintKey {
            content_hash: &self.content_hash,
            heading_path: &self.heading_path,
            kind: &self.kind,
            occurrence_rank: self.occurrence_rank,
            path: &self.path,
        }
    }
}

fn normalize_fingerprint_text(text: &str) -> String {
    if text.is_ascii() {
        text.to_string()
    } else {
        text.nfc().collect()
    }
}

/// A block's text as identity sees it: without a trailing `^anchor`, and with the state
/// of a checkbox blanked.
pub(crate) fn identity_text(block: &crate::markdown::Block, raw: &str) -> String {
    let without_anchor = raw
        .rsplit_once('^')
        .filter(|(prefix, id)| {
            prefix.chars().last().is_some_and(char::is_whitespace)
                && !id.is_empty()
                && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
        .map(|(prefix, _)| prefix.trim_end())
        .unwrap_or(raw);
    let mut identity_text = without_anchor.to_string();
    if block.task_status.is_some()
        && let Some((start, _)) = identity_text.match_indices('[').next()
    {
        let status_start = start + 1;
        if let Some(status) = identity_text[status_start..].chars().next() {
            let status_end = status_start + status.len_utf8();
            if identity_text.as_bytes().get(status_end) == Some(&b']') {
                identity_text.replace_range(status_start..status_end, " ");
            }
        }
    }
    identity_text
}

pub(crate) fn block_fingerprints(
    path: &str,
    source: &str,
    analysis: &Analysis,
) -> Vec<BlockFingerprint> {
    let mut ranks = HashMap::<(String, String, String), u32>::new();
    analysis
        .blocks
        .iter()
        .map(|block| {
            let start = (block.byte_start as usize).min(source.len());
            let end = (block.byte_end as usize).min(source.len());
            let raw = source.get(start..end).unwrap_or("");
            let identity_text = identity_text(block, raw);
            let headings = block.enclosing_headings.to_vec();
            let base_fingerprint = BlockFingerprint::new(
                path,
                &headings,
                if block.task_status.is_some() {
                    "task"
                } else {
                    block.kind
                },
                &identity_text,
                0,
            );
            let base = (
                block.kind.to_string(),
                headings.join("\u{1f}"),
                base_fingerprint.content_hash.clone(),
            );
            let rank = ranks.entry(base).or_default();
            let current = *rank;
            *rank += 1;
            BlockFingerprint {
                occurrence_rank: current,
                ..base_fingerprint
            }
        })
        .collect()
}

/// The fingerprints of a note in the vault at `root`. A path is keyed in one Unicode form,
/// except where another file on disk already spells that form: the two stay two notes
/// (REQ-IDN-21). A file system that folds the forms has no such pair.
pub(crate) fn block_fingerprints_in(
    root: &Path,
    path: &str,
    source: &str,
    analysis: &Analysis,
) -> Vec<BlockFingerprint> {
    let mut fingerprints = block_fingerprints(path, source, analysis);
    if has_composed_twin(root, path) {
        for fingerprint in &mut fingerprints {
            fingerprint.path = path.to_string();
        }
    }
    fingerprints
}

fn has_composed_twin(root: &Path, path: &str) -> bool {
    if path.is_ascii() {
        return false;
    }
    let mut folder = root.to_path_buf();
    path.split('/').any(|name| {
        let composed = normalize_fingerprint_text(name);
        // Read the folder: asking the file system for the name would fold the forms.
        let twin = composed != name
            && std::fs::read_dir(&folder).is_ok_and(|entries| {
                entries
                    .flatten()
                    .any(|entry| entry.file_name().to_str() == Some(composed.as_str()))
            });
        folder.push(name);
        twin
    })
}

pub(crate) fn portable_anchor(fingerprint: &BlockFingerprint, collision: u32) -> Result<String> {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let key = fingerprint.key()?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"notes-app:portable-anchor:v1\0");
    hasher.update(key.as_bytes());
    hasher.update(&collision.to_le_bytes());
    let digest = hasher.finalize();
    let mut output = String::with_capacity(8);
    let mut accumulator = 0u32;
    let mut bits = 0u32;
    for byte in digest.as_bytes().iter().take(5) {
        accumulator = (accumulator << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            output.push(ALPHABET[((accumulator >> bits) & 0x1f) as usize] as char);
        }
    }
    Ok(output)
}
