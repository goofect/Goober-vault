//! Domain layer: citations and excerpts as portable Markdown (E3, E9), and reading
//! `ref:` links back.
//!
//! A citation is a standard Markdown link with a visible label, so it reads as a labeled
//! link in any editor. Nothing here writes a note; the renderer inserts the text through
//! the editor, on an explicit action.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::normalize::decode_component;
use crate::sanitize::{REF_SCHEME, ref_href};

/// Where a `ref:` link points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RefTarget {
    pub work_id: String,
    pub article_id: String,
}

/// Reads `ref:<work-id>/<article-id>`. Anything else gives `None`.
pub fn parse_ref(href: &str) -> Option<RefTarget> {
    let rest = href.trim().strip_prefix(REF_SCHEME)?.strip_prefix(':')?;
    let rest = rest.trim_start_matches('/');
    let rest = rest.split('#').next()?;
    let (work, article) = rest.split_once('/')?;
    // Editors may hand over a link that was already decoded, so a stray `%` is kept.
    let work_id = decode_component(work).unwrap_or_else(|| work.to_string());
    let article_id = decode_component(article).unwrap_or_else(|| article.to_string());
    (!work_id.is_empty() && !article_id.is_empty()).then_some(RefTarget {
        work_id,
        article_id,
    })
}

/// Escapes text for a link label: brackets and backslashes, and no line breaks.
fn escape_label(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' | '[' | ']' => {
                out.push('\\');
                out.push(c);
            }
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Escapes Markdown punctuation in plain text so it shows as written.
fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|' | '~' | '!' | '='
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `[Title, Work](ref:work-id/article-id)`.
pub fn citation(title: &str, work_name: &str, work_id: &str, article_id: &str) -> String {
    format!(
        "[{}, {}]({})",
        escape_label(title),
        escape_label(work_name),
        ref_href(work_id, article_id)
    )
}

/// What an excerpt quotes and credits.
pub struct Excerpt<'a> {
    pub title: &'a str,
    pub work_name: &'a str,
    pub work_id: &'a str,
    pub article_id: &'a str,
    pub text: &'a str,
    pub license: Option<&'a str>,
    pub attribution: Option<&'a str>,
}

/// A block quote of the text, then an attribution line with the citation and the work's
/// licence note (E9).
pub fn excerpt(excerpt: &Excerpt<'_>) -> String {
    let mut out = String::new();
    for paragraph in excerpt
        .text
        .split("\n\n")
        .map(|paragraph| paragraph.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|paragraph| !paragraph.is_empty())
    {
        if !out.is_empty() {
            out.push_str(">\n");
        }
        out.push_str("> ");
        out.push_str(&escape_text(&paragraph));
        out.push('\n');
    }
    if out.is_empty() {
        out.push_str(">\n");
    }
    out.push_str(">\n> — ");
    out.push_str(&citation(
        excerpt.title,
        excerpt.work_name,
        excerpt.work_id,
        excerpt.article_id,
    ));
    if let Some(attribution) = excerpt.attribution.filter(|text| !text.trim().is_empty()) {
        out.push_str(". ");
        out.push_str(&escape_text(attribution.trim()));
    }
    match excerpt.license.filter(|text| !text.trim().is_empty()) {
        Some(license) => {
            out.push_str(". License: ");
            out.push_str(&escape_text(license.trim()));
            out.push_str(".\n");
        }
        None => out.push_str(". License: not declared by the work.\n"),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn citations_round_trip_through_their_link() {
        let text = citation(
            "Alpha [one]",
            "Reference One",
            "reference-one",
            "topics/alpha one",
        );
        assert_eq!(
            text,
            r"[Alpha \[one\], Reference One](ref:reference-one/topics/alpha%20one)"
        );
        let href = text.rsplit_once('(').unwrap().1.trim_end_matches(')');
        assert_eq!(
            parse_ref(href),
            Some(RefTarget {
                work_id: "reference-one".into(),
                article_id: "topics/alpha one".into()
            })
        );
    }

    #[test]
    fn citations_are_ordinary_markdown_links() {
        // Another editor sees a labeled link: the core's own parser reads it as one.
        let text = citation("Alpha", "Reference One", "reference-one", "alpha");
        let html = notes_core::render_markdown(&format!("See {text}.")).html;
        assert!(html.contains(">Alpha, Reference One</a>"), "{html}");
    }

    #[test]
    fn other_links_are_not_references() {
        for href in [
            "https://example.org",
            "ref:",
            "ref:work",
            "ref:/x",
            "refx:a/b",
        ] {
            assert_eq!(parse_ref(href), None, "{href}");
        }
    }

    #[test]
    fn already_decoded_links_still_resolve() {
        assert_eq!(
            parse_ref("ref:a/100% of alpha"),
            Some(RefTarget {
                work_id: "a".into(),
                article_id: "100% of alpha".into()
            })
        );
    }

    #[test]
    fn excerpts_quote_and_credit() {
        let text = excerpt(&Excerpt {
            title: "Alpha",
            work_name: "Reference One",
            work_id: "reference-one",
            article_id: "alpha",
            text: "Alpha is *first*.\n\nSecond paragraph.",
            license: Some("CC BY-SA 4.0"),
            attribution: Some("Owner"),
        });
        assert_eq!(
            text,
            "> Alpha is \\*first\\*.\n>\n> Second paragraph.\n>\n> — [Alpha, Reference One](ref:reference-one/alpha). Owner. License: CC BY-SA 4.0.\n"
        );
        let unlicensed = excerpt(&Excerpt {
            title: "Alpha",
            work_name: "Reference One",
            work_id: "reference-one",
            article_id: "alpha",
            text: "Text.",
            license: None,
            attribution: None,
        });
        assert!(unlicensed.ends_with("License: not declared by the work.\n"));
    }
}
