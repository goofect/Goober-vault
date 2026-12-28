//! Search over the rebuildable FTS index. The index stores search terms, not note bodies;
//! a note is read only when it is needed to create a result snippet.

use serde::Serialize;
use ts_rs::TS;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::Result;
use crate::index::IndexReader;
use crate::vault::{EntryKind, Vault};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum HitKind {
    Name,
    Text,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct Hit {
    pub path: String,
    pub kind: HitKind,
    /// 1-based line number for text hits.
    pub line: Option<u32>,
    pub snippet: String,
}

const MAX_HITS_PER_NOTE: usize = 3;
const SNIPPET_CHARS: usize = 120;

pub fn search(vault: &Vault, index: &IndexReader, query: &str, limit: usize) -> Result<Vec<Hit>> {
    let query = query.trim();
    if query.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let needle = fold(query);
    let mut hits = Vec::new();

    // Name results come first, as in the initial search prototype.
    for entry in vault.entries() {
        if entry.kind != EntryKind::Folder && fold(&entry.name).contains(&needle) {
            hits.push(Hit {
                path: entry.path.clone(),
                kind: HitKind::Name,
                line: None,
                snippet: entry.path.clone(),
            });
            if hits.len() >= limit {
                return Ok(hits);
            }
        }
    }

    for path in index.search(query, limit.saturating_sub(hits.len()))? {
        let Ok((file, _lossy)) = vault.read_note_lossy(&path) else {
            continue;
        };
        let text = file.text_lossy();
        let mut in_note = 0;
        for (line_number, line) in text.lines().enumerate() {
            if let Some(char_pos) = line_match(line, query) {
                hits.push(Hit {
                    path: path.clone(),
                    kind: HitKind::Text,
                    line: Some(line_number as u32 + 1),
                    snippet: snippet(line, char_pos),
                });
                in_note += 1;
                if hits.len() >= limit {
                    return Ok(hits);
                }
                if in_note >= MAX_HITS_PER_NOTE {
                    break;
                }
            }
        }
    }
    Ok(hits)
}

/// Lower case without accents, as the index's `remove_diacritics` compares them.
fn fold(text: &str) -> String {
    text.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Finds a line containing every query token. FTS5 handles matching; this mirrors its
/// prefix behavior closely enough to choose a useful line and character offset.
fn line_match(line: &str, query: &str) -> Option<usize> {
    let query = fold(query);
    let terms: Vec<&str> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    // Each token with the character of `line` it starts at: folding changes lengths.
    let mut tokens: Vec<(usize, String)> = Vec::new();
    let mut in_token = false;
    for (at, ch) in line.chars().enumerate() {
        if ch.is_alphanumeric() {
            if !in_token {
                tokens.push((at, String::new()));
                in_token = true;
            }
            if let Some((_, token)) = tokens.last_mut() {
                token.extend(
                    std::iter::once(ch)
                        .nfd()
                        .filter(|c| !is_combining_mark(*c))
                        .flat_map(char::to_lowercase),
                );
            }
        } else if !is_combining_mark(ch) {
            in_token = false;
        }
    }
    terms
        .iter()
        .filter_map(|term| {
            tokens
                .iter()
                .find(|(_, token)| token.starts_with(term))
                .map(|(at, _)| *at)
        })
        .min()
}

/// A window of the line around the match, cut on character boundaries.
fn snippet(line: &str, match_char: usize) -> String {
    let chars: Vec<char> = line.trim_end().chars().collect();
    if chars.len() <= SNIPPET_CHARS {
        return chars
            .into_iter()
            .collect::<String>()
            .trim_start()
            .to_string();
    }
    let start = match_char
        .saturating_sub(SNIPPET_CHARS / 3)
        .min(chars.len() - SNIPPET_CHARS);
    let end = start + SNIPPET_CHARS;
    let mut s = String::new();
    if start > 0 {
        s.push('…');
    }
    s.extend(&chars[start..end]);
    if end < chars.len() {
        s.push('…');
    }
    s
}

#[cfg(test)]
mod fold_tests {
    use super::line_match;

    #[test]
    fn a_line_matches_without_its_accents() {
        assert_eq!(line_match("The café", "cafe"), Some(4));
        assert_eq!(line_match("The cafe\u{301} x", "café"), Some(4));
        assert_eq!(line_match("İstanbul item", "item"), Some(9));
    }
}
