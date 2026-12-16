//! Features layer: searching every enabled work at once (spec section 4, "Search
//! encyclopedias…"). Title and alias matches work as soon as pass 1 has run; keyword
//! matches as soon as pass 2 has.

use std::collections::HashMap;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::Result;
use crate::normalize::{fold, terms, truncate_words};
use crate::rank::{MatchReason, RankingWeights, Score};
use crate::registry::WorkInfo;
use crate::store::{ArticleRow, WorkIndex};

pub const DEFAULT_LIMIT: usize = 20;
pub const MAX_LIMIT: usize = 200;
const SNIPPET_CHARS: usize = 220;

#[derive(Debug, Clone, Default, PartialEq, Deserialize, TS)]
pub struct SearchRequest {
    pub query: String,
    /// The vault whose enabled works are searched; none searches every work.
    #[serde(default)]
    #[ts(optional)]
    pub vault_key: Option<String>,
    /// Only these works; empty means every enabled work.
    #[serde(default)]
    pub works: Vec<String>,
    /// Only articles in this category.
    #[serde(default)]
    #[ts(optional)]
    pub category: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub limit: Option<u32>,
}

/// A piece of a snippet; `hit` marks the words that matched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct SnippetPart {
    pub text: String,
    pub hit: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LibraryHit {
    pub work_id: String,
    pub work_name: String,
    pub article_id: String,
    pub title: String,
    pub snippet: Vec<SnippetPart>,
    pub score: f64,
    pub reasons: Vec<MatchReason>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct SearchResult {
    pub hits: Vec<LibraryHit>,
    /// Works that are still being indexed, so results may grow.
    pub indexing: Vec<String>,
}

/// An enabled work with a read connection to its index.
pub(crate) struct WorkReader {
    pub info: WorkInfo,
    pub index: WorkIndex,
}

/// A candidate article inside one work.
pub(crate) struct Candidate {
    pub work: usize,
    pub row: ArticleRow,
    pub score: Score,
    pub snippet: Option<String>,
}

/// Candidates keyed by (work position, article row).
pub(crate) type Candidates = HashMap<(usize, i64), Candidate>;

pub(crate) fn candidate(
    candidates: &mut Candidates,
    work: usize,
    row: ArticleRow,
) -> &mut Candidate {
    candidates
        .entry((work, row.rowid))
        .or_insert_with(|| Candidate {
            work,
            row,
            score: Score::default(),
            snippet: None,
        })
}

const HIT_START: char = '\u{2}';
const HIT_END: char = '\u{3}';

/// Full-text matches: `(rowid, relevance in 0..=1, snippet with hit markers)`, best
/// first. `any` joins the terms with OR, otherwise all must match.
pub(crate) fn keyword_matches(
    index: &WorkIndex,
    words: &[String],
    any: bool,
    prefix_last: bool,
    limit: usize,
) -> Result<Vec<(i64, f64, String)>> {
    if words.is_empty() {
        return Ok(Vec::new());
    }
    // Words are folded letters and digits only, so quoting them is safe.
    let last = words.len() - 1;
    let expression = words
        .iter()
        .enumerate()
        .map(|(i, word)| {
            if prefix_last && i == last {
                format!("\"{word}\"*")
            } else {
                format!("\"{word}\"")
            }
        })
        .collect::<Vec<_>>()
        .join(if any { " OR " } else { " " });
    let mut statement = index.connection().prepare_cached(
        "SELECT rowid, bm25(article_fts, 10.0, 8.0, 3.0, 1.0),
                snippet(article_fts, -1, char(2), char(3), '…', 24)
         FROM article_fts WHERE article_fts MATCH ?1 ORDER BY 2 LIMIT ?2",
    )?;
    let rows: Vec<(i64, f64, String)> = statement
        .query_map(params![expression, limit as i64], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    // bm25 is negative; the most negative is the best match.
    let best = rows.first().map(|row| row.1).unwrap_or(-1.0).min(-1e-9);
    Ok(rows
        .into_iter()
        .map(|(rowid, rank, snippet)| (rowid, (rank / best).clamp(0.0, 1.0), snippet))
        .collect())
}

/// Splits a marked snippet into parts.
pub(crate) fn snippet_parts(marked: &str) -> Vec<SnippetPart> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut hit = false;
    for c in marked.chars() {
        if c == HIT_START || c == HIT_END {
            if !text.is_empty() {
                parts.push(SnippetPart {
                    text: std::mem::take(&mut text),
                    hit,
                });
            }
            hit = c == HIT_START;
        } else {
            text.push(if c.is_whitespace() { ' ' } else { c });
        }
    }
    if !text.is_empty() {
        parts.push(SnippetPart { text, hit });
    }
    parts
}

pub(crate) fn hit(readers: &[WorkReader], candidate: Candidate) -> LibraryHit {
    let work = &readers[candidate.work].info;
    let snippet = match &candidate.snippet {
        Some(marked) if !marked.trim().is_empty() => snippet_parts(marked),
        _ if candidate.row.lead.is_empty() => Vec::new(),
        _ => vec![SnippetPart {
            text: truncate_words(&candidate.row.lead, SNIPPET_CHARS),
            hit: false,
        }],
    };
    LibraryHit {
        work_id: work.id.clone(),
        work_name: work.name.clone(),
        article_id: candidate.row.article_id.clone(),
        title: candidate.row.title.clone(),
        snippet,
        score: (candidate.score.total() * 1000.0).round() / 1000.0,
        reasons: candidate.score.reasons(),
    }
}

/// Orders by score, then title, then work, so equal scores come out the same way.
pub(crate) fn ranked(readers: &[WorkReader], candidates: Candidates) -> Vec<Candidate> {
    let mut list: Vec<Candidate> = candidates.into_values().collect();
    list.sort_by(|a, b| {
        b.score
            .total()
            .total_cmp(&a.score.total())
            .then_with(|| a.row.title.cmp(&b.row.title))
            .then_with(|| readers[a.work].info.id.cmp(&readers[b.work].info.id))
            .then_with(|| a.row.rowid.cmp(&b.row.rowid))
    });
    list
}

pub(crate) fn search(
    readers: &[WorkReader],
    request: &SearchRequest,
    weights: &RankingWeights,
) -> Result<Vec<LibraryHit>> {
    let query = fold(&request.query);
    let limit = request
        .limit
        .map(|limit| limit as usize)
        .unwrap_or(DEFAULT_LIMIT)
        .clamp(1, MAX_LIMIT);
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let words = terms(&request.query);
    let category = request.category.as_deref().map(fold);
    let mut candidates = Candidates::new();
    for (work, reader) in readers.iter().enumerate() {
        let index = &reader.index;
        let mut exact = index
            .connection()
            .prepare_cached("SELECT id FROM articles WHERE norm_title = ?1 ORDER BY id LIMIT 50")?;
        let rowids: Vec<i64> = exact
            .query_map([&query], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for rowid in rowids {
            if let Some(row) = index.article_by_rowid(rowid)? {
                candidate(&mut candidates, work, row)
                    .score
                    .add(MatchReason::TitleMatch, weights.title);
            }
        }
        for row in index.aliased(&query, 50)? {
            candidate(&mut candidates, work, row)
                .score
                .add(MatchReason::AliasMatch, weights.alias);
        }
        let mut prefix = index.connection().prepare_cached(
            "SELECT id FROM articles WHERE norm_title > ?1 AND norm_title < ?1 || char(1114111)
             ORDER BY length(norm_title), id LIMIT ?2",
        )?;
        let rowids: Vec<i64> = prefix
            .query_map(params![query, limit as i64], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for rowid in rowids {
            if let Some(row) = index.article_by_rowid(rowid)? {
                candidate(&mut candidates, work, row)
                    .score
                    .add(MatchReason::TitleMatch, weights.title_prefix);
            }
        }
        for (rowid, relevance, snippet) in keyword_matches(index, &words, false, true, limit * 2)? {
            if let Some(row) = index.article_by_rowid(rowid)? {
                let entry = candidate(&mut candidates, work, row);
                entry
                    .score
                    .add(MatchReason::KeywordMatch, weights.keyword * relevance);
                entry.snippet = Some(snippet);
            }
        }
    }
    if let Some(category) = &category {
        let mut kept = Candidates::new();
        for (key, entry) in candidates {
            if readers[entry.work]
                .index
                .in_category(entry.row.rowid, category)?
            {
                kept.insert(key, entry);
            }
        }
        candidates = kept;
    }
    for entry in candidates.values_mut() {
        entry
            .score
            .add_bonus(readers[entry.work].info.priority as f64 * weights.priority);
    }
    Ok(ranked(readers, candidates)
        .into_iter()
        .take(limit)
        .map(|entry| hit(readers, entry))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets_split_into_hit_parts() {
        assert_eq!(
            snippet_parts("an \u{2}alpha\u{3} entry"),
            [
                SnippetPart {
                    text: "an ".into(),
                    hit: false
                },
                SnippetPart {
                    text: "alpha".into(),
                    hit: true
                },
                SnippetPart {
                    text: " entry".into(),
                    hit: false
                },
            ]
        );
    }
}
