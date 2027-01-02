//! Links to library articles (REQ-LIB-09).

use super::percent_decode;

/// A `ref:<work-id>/<article-id>` link to a library article (REQ-LIB-09). It is not a note
/// link, so it never counts toward backlinks or the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Citation {
    pub work_id: String,
    pub article_id: String,
    pub line: u32,
}

/// The work and article a `ref:` link points at. `None` for any other link.
pub fn parse_ref_link(href: &str) -> Option<(String, String)> {
    let (scheme, rest) = href.trim().split_once(':')?;
    if !scheme.eq_ignore_ascii_case("ref") {
        return None;
    }
    let rest = rest.trim_start_matches('/').split('#').next()?;
    let (work, article) = rest.split_once('/')?;
    // Editors may hand over a link that was already decoded, so a stray `%` is kept.
    let (work, article) = (percent_decode(work), percent_decode(article));
    (!work.is_empty() && !article.is_empty()).then_some((work, article))
}

pub(super) fn citation(href: &str, line: u32) -> Option<Citation> {
    let (work_id, article_id) = parse_ref_link(href)?;
    Some(Citation {
        work_id,
        article_id,
        line,
    })
}
