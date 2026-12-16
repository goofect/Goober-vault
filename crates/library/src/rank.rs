//! Domain layer: the transparent weighted sum that ranks articles, and the reasons it
//! shows (spec section 7, step 3). Weights are device-local config
//! (`library/ranking.json`); a missing or unreadable file gives the defaults.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Why an article matched, shown as a chip. Ordered by how strong a signal it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MatchReason {
    Pinned,
    TitleMatch,
    AliasMatch,
    KeywordMatch,
    LinkedFromTopResult,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct RankingWeights {
    /// The query, or the note's title, equals the article's title.
    pub title: f64,
    /// The query, or the note's title, equals one of the article's aliases.
    pub alias: f64,
    /// The article's title starts with the query (search only).
    pub title_prefix: f64,
    /// The innermost heading equals the article's title or an alias; outer headings,
    /// linked notes and tags count `context_falloff` times as much.
    pub heading: f64,
    pub context_falloff: f64,
    /// The article's title appears in the focused text as a phrase of two or more words.
    pub mention: f64,
    /// The same for a single word of five or more letters.
    pub word_mention: f64,
    /// Full-text relevance, scaled so the best keyword match in a work scores this.
    pub keyword: f64,
    /// Linked from one of the three strongest candidates.
    pub graph: f64,
    /// Pinned on this note.
    pub pin: f64,
    /// Per step of a work's priority.
    pub priority: f64,
}

impl Default for RankingWeights {
    fn default() -> Self {
        Self {
            title: 1.0,
            alias: 0.9,
            title_prefix: 0.5,
            heading: 0.8,
            context_falloff: 0.6,
            mention: 0.45,
            word_mention: 0.2,
            keyword: 0.6,
            graph: 0.25,
            pin: 2.0,
            priority: 0.05,
        }
    }
}

impl RankingWeights {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }
}

/// The score parts of one candidate, by reason. A reason keeps its strongest part.
#[derive(Debug, Clone, Default)]
pub struct Score {
    parts: HashMap<MatchReason, f64>,
    bonus: f64,
}

impl Score {
    pub fn add(&mut self, reason: MatchReason, value: f64) {
        if value <= 0.0 {
            return;
        }
        let part = self.parts.entry(reason).or_insert(0.0);
        if value > *part {
            *part = value;
        }
    }

    /// Adds to the total without a reason chip (work priority).
    pub fn add_bonus(&mut self, value: f64) {
        self.bonus += value;
    }

    pub fn total(&self) -> f64 {
        self.parts.values().sum::<f64>() + self.bonus
    }

    pub fn has(&self, reason: MatchReason) -> bool {
        self.parts.contains_key(&reason)
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// The reasons that contributed most, largest first, at most three.
    pub fn reasons(&self) -> Vec<MatchReason> {
        let mut parts: Vec<(&MatchReason, &f64)> = self.parts.iter().collect();
        parts.sort_by(|a, b| b.1.total_cmp(a.1).then(a.0.cmp(b.0)));
        parts
            .into_iter()
            .take(3)
            .map(|(reason, _)| *reason)
            .collect()
    }
}

/// Common English words left out of keyword queries. A ranking primitive, not a
/// declared vocabulary: it only stops filler words from dominating a query.
pub const STOPWORDS: &[&str] = &[
    "about", "above", "after", "again", "against", "all", "also", "am", "an", "and", "any", "are",
    "as", "at", "be", "because", "been", "before", "being", "below", "between", "both", "but",
    "by", "can", "could", "did", "do", "does", "doing", "down", "during", "each", "few", "for",
    "from", "further", "had", "has", "have", "having", "he", "her", "here", "hers", "him", "his",
    "how", "http", "https", "if", "in", "into", "is", "it", "its", "itself", "just", "may", "me",
    "might", "more", "most", "must", "my", "no", "nor", "not", "now", "of", "off", "on", "once",
    "one", "only", "or", "other", "our", "out", "over", "own", "same", "she", "should", "so",
    "some", "such", "than", "that", "the", "their", "them", "then", "there", "these", "they",
    "this", "those", "through", "to", "too", "under", "until", "up", "upon", "us", "very", "was",
    "we", "were", "what", "when", "where", "which", "while", "who", "whom", "why", "will", "with",
    "would", "www", "you", "your",
];

pub fn is_stopword(term: &str) -> bool {
    STOPWORDS.binary_search(&term).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopwords_are_sorted_for_binary_search() {
        let mut sorted = STOPWORDS.to_vec();
        sorted.sort();
        assert_eq!(sorted, STOPWORDS);
        assert!(is_stopword("the"));
        assert!(!is_stopword("alpha"));
    }

    #[test]
    fn a_reason_keeps_its_strongest_part() {
        let mut score = Score::default();
        score.add(MatchReason::KeywordMatch, 0.2);
        score.add(MatchReason::KeywordMatch, 0.5);
        score.add(MatchReason::TitleMatch, 1.0);
        score.add_bonus(0.1);
        assert!((score.total() - 1.6).abs() < 1e-9);
        assert_eq!(
            score.reasons(),
            [MatchReason::TitleMatch, MatchReason::KeywordMatch]
        );
    }

    #[test]
    fn weights_fall_back_to_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ranking.json");
        assert_eq!(RankingWeights::load(&path), RankingWeights::default());
        std::fs::write(&path, r#"{"keyword": 0.9}"#).unwrap();
        let weights = RankingWeights::load(&path);
        assert_eq!(weights.keyword, 0.9);
        assert_eq!(weights.title, 1.0);
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(RankingWeights::load(&path), RankingWeights::default());
    }
}
