//! Domain layer: article HTML made safe for the reader (E7).
//!
//! Scripts, event handlers, styles, forms, frames, and every remote address are removed.
//! Links inside the work become `ref:` links; images inside the work become
//! `library-asset:` URLs that the host serves from the work, so the reader never loads
//! anything from the network.

use std::borrow::Cow;
use std::collections::HashSet;

use crate::normalize::encode_component;
use crate::paths;

/// The scheme of in-library article links, as written into notes (E3).
pub const REF_SCHEME: &str = "ref";
/// The custom protocol the host registers for images inside a work.
pub const ASSET_SCHEME: &str = "library-asset";

/// Where a document sits inside its work, so relative references can be resolved.
#[derive(Debug, Clone)]
pub struct DocumentPlace {
    pub work_id: String,
    /// The document's folder inside the work's source (zip path or folder path).
    pub dir: String,
    /// The folder article IDs are relative to (an EPUB's package folder; empty for a
    /// folder of files).
    pub id_root: String,
    /// See `RawDocument::exact_names`.
    pub exact_names: bool,
}

/// The `ref:` link for an article.
pub fn ref_href(work_id: &str, article_id: &str) -> String {
    format!(
        "{REF_SCHEME}:{}/{}",
        encode_component(work_id),
        encode_component(article_id)
    )
}

/// The URL the reader loads an image from.
pub fn asset_url(work_id: &str, path: &str) -> String {
    format!(
        "{ASSET_SCHEME}://localhost/{}/{}",
        encode_component(work_id),
        encode_component(path)
    )
}

const EXTRA_TAGS: &[&str] = &[
    "figure",
    "figcaption",
    "section",
    "article",
    "aside",
    "details",
    "summary",
    "mark",
    "small",
    "abbr",
    "dfn",
    "time",
];
const REMOVED_TAGS: &[&str] = &["area", "map"];

/// Sanitizes one article's HTML for the reader.
pub fn reader_html(html: &str, place: &DocumentPlace) -> String {
    let place = place.clone();
    let mut builder = ammonia::Builder::default();
    builder
        .add_tags(EXTRA_TAGS)
        .rm_tags(REMOVED_TAGS)
        .add_generic_attributes(["id"])
        .url_schemes(HashSet::from([REF_SCHEME]))
        .url_relative(ammonia::UrlRelative::PassThrough)
        .link_rel(Some("noopener noreferrer"))
        .strip_comments(true)
        .attribute_filter(move |element, attribute, value| {
            rewrite_attribute(&place, element, attribute, value)
        });
    builder.clean(html).to_string()
}

fn rewrite_attribute<'u>(
    place: &DocumentPlace,
    element: &str,
    attribute: &str,
    value: &'u str,
) -> Option<Cow<'u, str>> {
    match (element, attribute) {
        ("a", "href") => {
            let value = value.trim();
            if value.starts_with('#') {
                return Some(Cow::Owned(value.to_string()));
            }
            if value.starts_with(&format!("{REF_SCHEME}:")) {
                return Some(Cow::Owned(value.to_string()));
            }
            let (_, id) = paths::link_target(&place.dir, &place.id_root, value, place.exact_names)?;
            Some(Cow::Owned(ref_href(&place.work_id, &id)))
        }
        ("img", "src") => {
            let (path, _) =
                paths::link_target(&place.dir, &place.id_root, value, place.exact_names)?;
            paths::image_type(&path)?;
            Some(Cow::Owned(asset_url(&place.work_id, &path)))
        }
        ("img", "srcset") => None,
        _ => Some(Cow::Borrowed(value)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place() -> DocumentPlace {
        DocumentPlace {
            work_id: "reference-one".into(),
            dir: "OEBPS/Text".into(),
            id_root: "OEBPS".into(),
            exact_names: false,
        }
    }

    #[test]
    fn hostile_markup_is_neutralized() {
        let html = reader_html(
            r#"<script>alert(1)</script><p onclick="steal()" style="x">Alpha</p>
            <img src="https://example.org/track.png"><img src="data:image/png;base64,AA">
            <a href="javascript:alert(1)">j</a><a href="https://example.org/">far</a>
            <iframe src="x.html"></iframe><form><input></form><link rel=stylesheet href=x.css>
            <svg><script>alert(2)</script></svg><object data="x"></object>"#,
            &place(),
        );
        for forbidden in [
            "script",
            "onclick",
            "style=",
            "example.org",
            "data:",
            "javascript",
            "iframe",
            "form",
            "input",
            "stylesheet",
            "object",
            "svg",
        ] {
            assert!(!html.contains(forbidden), "{forbidden} survived in {html}");
        }
        assert!(html.contains("<p>Alpha</p>"));
    }

    #[test]
    fn links_and_images_inside_the_work_are_rewritten() {
        let html = reader_html(
            "<a href=\"two.xhtml#part\">two</a><a href=\"#top\">top</a>\
             <a href=\"ref:other/alpha\">cited</a><img src=\"../Images/a%20b.png\">\
             <img src=\"../../../escape.png\"><img src=\"notes.txt\">",
            &place(),
        );
        assert!(
            html.contains(r#"href="ref:reference-one/Text/two""#),
            "{html}"
        );
        assert!(html.contains(r##"href="#top""##));
        assert!(html.contains(r#"href="ref:other/alpha""#));
        assert!(
            html.contains(
                r#"src="library-asset://localhost/reference-one/OEBPS/Images/a%20b.png""#
            )
        );
        assert!(!html.contains("escape.png"));
        assert!(!html.contains("notes.txt"));
    }

    #[test]
    fn a_markdown_article_keeps_its_footnote_links() {
        let note = notes_core::render_markdown("Alpha[^1].\n\n[^1]: one\n").html;
        let html = reader_html(&note, &place());
        for id in ["user-content-fnref-1", "user-content-fn-1"] {
            assert!(html.contains(&format!(r#"id="{id}""#)), "{html}");
            assert!(html.contains(&format!("href=\"#{id}\"")), "{html}");
        }
    }
}
