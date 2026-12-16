//! Features layer: articles that match what the person is writing (spec section 7).
//!
//! Candidates come from title and alias matches, full-text matches on the context's key
//! terms, and link-graph neighbors of the strongest candidates. A transparent weighted
//! sum ranks them; pins and dismissals for the note and each work's priority adjust it.
//! Articles on the same topic in several works group under one entry.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::context::SuggestContext;
use crate::error::Result;
use crate::normalize::{fold, terms};
use crate::rank::{MatchReason, RankingWeights, is_stopword};
use crate::registry::Mark;
use crate::search::{Candidates, LibraryHit, WorkReader, candidate, hit, keyword_matches, ranked};

pub const DEFAULT_GROUPS: usize = 8;
pub const MAX_GROUPS: usize = 50;
const KEY_TERMS: usize = 16;
const MAX_MENTION_PHRASES: usize = 800;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SuggestRequest {
    /// Increases with each context the renderer sends; an answer for an older revision
    /// is discarded by the renderer.
    #[ts(type = "number")]
    pub revision: u64,
    #[serde(default)]
    #[ts(optional)]
    pub vault_key: Option<String>,
    /// The note the pins and dismissals belong to.
    #[serde(default)]
    #[ts(optional)]
    pub note_key: Option<String>,
    pub context: SuggestContext,
    #[serde(default)]
    #[ts(optional)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct SuggestionGroup {
    /// The best variant's title.
    pub title: String,
    pub score: f64,
    pub reasons: Vec<MatchReason>,
    pub pinned: bool,
    /// The same topic in each work that has it, best first.
    pub variants: Vec<LibraryHit>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct Suggestions {
    #[ts(type = "number")]
    pub revision: u64,
    pub groups: Vec<SuggestionGroup>,
}

/// Phrases from the context with the weight a title match on them earns.
fn phrases(context: &SuggestContext, weights: &RankingWeights) -> Vec<(String, f64, bool)> {
    let mut out: Vec<(String, f64, bool)> = Vec::new();
    let mut push = |text: &str, weight: f64, note_name: bool| {
        let folded = fold(text);
        if !folded.is_empty() {
            out.push((folded, weight, note_name));
        }
    };
    push(&context.title, weights.title, true);
    for alias in &context.aliases {
        push(alias, weights.title, true);
    }
    let depth = context.heading_path.len();
    for (i, heading) in context.heading_path.iter().enumerate() {
        let weight = if i + 1 == depth {
            weights.heading
        } else {
            weights.heading * weights.context_falloff
        };
        push(heading, weight, false);
    }
    for linked in &context.linked {
        push(linked, weights.heading * weights.context_falloff, false);
    }
    for tag in &context.tags {
        push(
            &tag.replace(['/', '-', '_'], " "),
            weights.heading * weights.context_falloff * 0.8,
            false,
        );
    }
    out
}

/// Word sequences of one to three words in the focused text that could be titles.
fn mention_phrases(text: &str) -> Vec<(String, usize)> {
    let words = terms(text);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for size in [3, 2, 1] {
        for window in words.windows(size) {
            if is_stopword(&window[0]) || is_stopword(&window[size - 1]) {
                continue;
            }
            if size == 1 && window[0].chars().count() < 5 {
                continue;
            }
            if window
                .iter()
                .all(|word| word.chars().all(|c| c.is_ascii_digit()))
            {
                continue;
            }
            let phrase = window.join(" ");
            if seen.insert(phrase.clone()) {
                out.push((phrase, size));
            }
            if out.len() >= MAX_MENTION_PHRASES {
                return out;
            }
        }
    }
    out
}

/// The context's most frequent meaningful words, for the full-text query.
fn key_terms(context: &SuggestContext) -> Vec<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut order = Vec::new();
    let mut add = |text: &str, times: usize| {
        for word in terms(text) {
            if is_stopword(&word)
                || word.chars().count() < 3
                || word.chars().all(|c| c.is_ascii_digit())
            {
                continue;
            }
            let count = counts.entry(word.clone()).or_insert(0);
            if *count == 0 {
                order.push(word);
            }
            *count += times;
        }
    };
    add(&context.title, 3);
    for heading in &context.heading_path {
        add(heading, 2);
    }
    add(&context.focus_text, 1);
    let mut ranked: Vec<(usize, String)> = order.into_iter().enumerate().collect();
    ranked.sort_by(|a, b| {
        counts[&b.1]
            .cmp(&counts[&a.1])
            .then(b.1.chars().count().cmp(&a.1.chars().count()))
            .then(a.0.cmp(&b.0))
    });
    ranked
        .into_iter()
        .take(KEY_TERMS)
        .map(|(_, word)| word)
        .collect()
}

pub(crate) fn suggest(
    readers: &[WorkReader],
    request: &SuggestRequest,
    marks: &[(String, String, Mark)],
    weights: &RankingWeights,
) -> Result<Suggestions> {
    let limit = request
        .limit
        .map(|limit| limit as usize)
        .unwrap_or(DEFAULT_GROUPS)
        .clamp(1, MAX_GROUPS);
    let context = &request.context;
    let phrases = phrases(context, weights);
    let mentions = mention_phrases(&context.focus_text);
    let words = key_terms(context);
    let dismissed: HashSet<(&str, &str)> = marks
        .iter()
        .filter(|(_, _, mark)| *mark == Mark::Dismiss)
        .map(|(work, article, _)| (work.as_str(), article.as_str()))
        .collect();

    let mut candidates = Candidates::new();
    for (work, reader) in readers.iter().enumerate() {
        let index = &reader.index;
        for (phrase, weight, note_name) in &phrases {
            let mut exact = index.connection().prepare_cached(
                "SELECT id FROM articles WHERE norm_title = ?1 ORDER BY id LIMIT 5",
            )?;
            let rowids: Vec<i64> = exact
                .query_map([phrase], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for rowid in rowids {
                if let Some(row) = index.article_by_rowid(rowid)? {
                    candidate(&mut candidates, work, row)
                        .score
                        .add(MatchReason::TitleMatch, *weight);
                }
            }
            let alias_weight = if *note_name {
                weights.alias
            } else {
                weight * weights.alias / weights.title.max(f64::EPSILON)
            };
            for row in index.aliased(phrase, 5)? {
                candidate(&mut candidates, work, row)
                    .score
                    .add(MatchReason::AliasMatch, alias_weight);
            }
        }
        for (phrase, size) in &mentions {
            let weight = if *size > 1 {
                weights.mention
            } else {
                weights.word_mention
            };
            let mut exact = index.connection().prepare_cached(
                "SELECT id FROM articles WHERE norm_title = ?1 ORDER BY id LIMIT 3",
            )?;
            let rowids: Vec<i64> = exact
                .query_map([phrase], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for rowid in rowids {
                if let Some(row) = index.article_by_rowid(rowid)? {
                    candidate(&mut candidates, work, row)
                        .score
                        .add(MatchReason::TitleMatch, weight);
                }
            }
            // A mention of an alias (or a redirect) counts like a mention of the title,
            // scaled the way alias matches are.
            for row in index.aliased(phrase, 3)? {
                candidate(&mut candidates, work, row).score.add(
                    MatchReason::AliasMatch,
                    weight * weights.alias / weights.title.max(f64::EPSILON),
                );
            }
        }
        for (rowid, relevance, snippet) in keyword_matches(index, &words, true, false, 40)? {
            if let Some(row) = index.article_by_rowid(rowid)? {
                let entry = candidate(&mut candidates, work, row);
                entry
                    .score
                    .add(MatchReason::KeywordMatch, weights.keyword * relevance);
                entry.snippet = Some(snippet);
            }
        }
        // Pinned articles always show for their note.
        for (work_id, article_id, mark) in marks {
            if *mark == Mark::Pin
                && work_id == &reader.info.id
                && let Some(row) = index.find_article(article_id)?
            {
                candidate(&mut candidates, work, row)
                    .score
                    .add(MatchReason::Pinned, weights.pin);
            }
        }
    }

    // Graph proximity: neighbors of the three strongest candidates so far.
    let top: Vec<(usize, i64)> = ranked(readers, std::mem::take(&mut candidates))
        .into_iter()
        .map(|entry| {
            let key = (entry.work, entry.row.rowid);
            candidates.insert(key, entry);
            key
        })
        .take(3)
        .collect();
    for (work, rowid) in top {
        let index = &readers[work].index;
        for neighbor in index.neighbors(rowid, 25)? {
            if let Some(row) = index.article_by_rowid(neighbor)? {
                candidate(&mut candidates, work, row)
                    .score
                    .add(MatchReason::LinkedFromTopResult, weights.graph);
            }
        }
    }

    candidates.retain(|_, entry| {
        !dismissed.contains(&(
            readers[entry.work].info.id.as_str(),
            entry.row.article_id.as_str(),
        ))
    });
    for entry in candidates.values_mut() {
        entry
            .score
            .add_bonus(readers[entry.work].info.priority as f64 * weights.priority);
    }

    let mut groups: Vec<SuggestionGroup> = Vec::new();
    let mut by_topic: HashMap<String, usize> = HashMap::new();
    for entry in ranked(readers, candidates) {
        let topic = fold(&entry.row.title);
        let pinned = entry.score.has(MatchReason::Pinned);
        let reasons = entry.score.reasons();
        let variant = hit(readers, entry);
        match by_topic.get(&topic) {
            Some(&position) => {
                let group = &mut groups[position];
                if group
                    .variants
                    .iter()
                    .all(|existing| existing.work_id != variant.work_id)
                {
                    group.pinned |= pinned;
                    for reason in reasons {
                        if !group.reasons.contains(&reason) {
                            group.reasons.push(reason);
                        }
                    }
                    group.variants.push(variant);
                }
            }
            None => {
                if groups.len() >= limit {
                    continue;
                }
                by_topic.insert(topic, groups.len());
                groups.push(SuggestionGroup {
                    title: variant.title.clone(),
                    score: variant.score,
                    reasons,
                    pinned,
                    variants: vec![variant],
                });
            }
        }
    }
    // Within a topic, the work ranked higher by its priority comes first.
    let priority: HashMap<&str, i32> = readers
        .iter()
        .map(|reader| (reader.info.id.as_str(), reader.info.priority))
        .collect();
    for group in &mut groups {
        group.variants.sort_by(|a, b| {
            priority[b.work_id.as_str()]
                .cmp(&priority[a.work_id.as_str()])
                .then(b.score.total_cmp(&a.score))
        });
    }
    Ok(Suggestions {
        revision: request.revision,
        groups,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_terms_prefer_repeated_meaningful_words() {
        let context = SuggestContext {
            title: "Alpha".into(),
            focus_text: "The gamma ray and the gamma field. A delta.".into(),
            ..SuggestContext::default()
        };
        let words = key_terms(&context);
        assert_eq!(&words[..2], ["alpha", "gamma"]);
        assert!(!words.contains(&"the".to_string()));
    }

    #[test]
    fn mentions_skip_filler_and_short_words() {
        let phrases: Vec<String> = mention_phrases("the alpha beta of gamma")
            .into_iter()
            .map(|(phrase, _)| phrase)
            .collect();
        assert!(phrases.contains(&"alpha beta".to_string()));
        assert!(phrases.contains(&"gamma".to_string()));
        assert!(!phrases.iter().any(|phrase| phrase.starts_with("the ")));
        assert!(!phrases.contains(&"beta".to_string()));
    }
}
