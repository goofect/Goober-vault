//! Domain layer: text folding for matching, and slugs for IDs.
//!
//! Matching compares folded text: Unicode NFC, case folding, and diacritic folding.
//! Originals are kept for display; only the folded form is compared.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Folds text for matching: decompose, drop combining marks, case-fold, recompose, and
/// collapse whitespace and underscores to single spaces.
pub fn fold(text: &str) -> String {
    let stripped: String = text.nfd().filter(|c| !is_combining_mark(*c)).collect();
    let folded = caseless::default_case_fold_str(&stripped);
    let mut out = String::with_capacity(folded.len());
    let mut space = false;
    for c in folded.nfc() {
        if c.is_whitespace() || c == '_' {
            space = !out.is_empty();
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    out
}

/// Folded words of at least two characters, in order, repeats kept.
pub fn terms(text: &str) -> Vec<String> {
    fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 2)
        .map(str::to_string)
        .collect()
}

/// A readable ID: folded letters and digits, other runs as one `-`, at most 64 characters.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in fold(text).chars() {
        if c.is_alphanumeric() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else {
            dash = true;
        }
        if out.chars().count() >= 64 {
            break;
        }
    }
    if out.is_empty() { "work".into() } else { out }
}

/// Cuts text to at most `max` characters at a word boundary, adding `…` when it cut.
pub fn truncate_words(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    let cut = match cut.rfind(char::is_whitespace) {
        Some(end) if end > max / 2 => &cut[..end],
        _ => cut.as_str(),
    };
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_ignores_case_accents_and_spacing() {
        assert_eq!(fold("  Élan   Vital "), "elan vital");
        assert_eq!(fold("ALPHA_beta"), "alpha beta");
        assert_eq!(fold("Straße"), "strasse");
        // Composed and decomposed forms fold alike.
        assert_eq!(fold("Ange\u{301}lique"), fold("Angélique"));
        // Non-Latin scripts are kept, only folded.
        assert_eq!(fold("Ἄλφα"), "αλφα");
        assert_eq!(fold("東京"), "東京");
    }

    #[test]
    fn terms_split_on_punctuation() {
        assert_eq!(terms("Alpha-beta, (gamma) a"), ["alpha", "beta", "gamma"]);
    }

    #[test]
    fn slugs_are_readable() {
        assert_eq!(slug("Reference One (2nd ed.)"), "reference-one-2nd-ed");
        assert_eq!(slug("..."), "work");
        assert_eq!(slug("Ἄλφα Βήτα"), "αλφα-βητα");
    }

    #[test]
    fn truncation_cuts_at_words() {
        assert_eq!(truncate_words("alpha beta gamma", 12), "alpha beta…");
        assert_eq!(truncate_words("alpha", 12), "alpha");
    }
}
