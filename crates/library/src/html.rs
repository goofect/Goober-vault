//! Domain layer: facts read from one HTML document with the html5ever tokenizer.
//!
//! The text is untrusted. Nothing here builds a DOM, follows a URL, or runs anything:
//! the tokenizer reports tags and text, and script and style bodies are skipped as raw
//! text.

use std::cell::RefCell;

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{
    BufferQueue, CharacterTokens, EndTag, StartTag, Tag, TagToken, Token, TokenSink,
    TokenSinkResult, Tokenizer, TokenizerOpts,
};

/// The most body text kept for one article, in characters.
pub const MAX_TEXT_CHARS: usize = 1_000_000;
/// The longest lead kept, in characters.
pub const MAX_LEAD_CHARS: usize = 600;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct HtmlFacts {
    /// The `<title>` text.
    pub title: Option<String>,
    /// The first `<h1>`, or failing that the first `<h2>`.
    pub heading: Option<String>,
    /// The first paragraph with text, as plain text.
    pub lead: String,
    /// The visible text, one line per block.
    pub text: String,
    /// `href` values of `<a>` elements, in order.
    pub links: Vec<String>,
    /// Each `<a href>` with its text, in order.
    pub anchors: Vec<(String, String)>,
    /// `src` values of `<img>` elements, in order.
    pub images: Vec<String>,
    /// The target of a `<meta http-equiv="refresh">`, when the page is a redirect.
    pub refresh: Option<String>,
    /// `<meta name="keywords">` entries.
    pub keywords: Vec<String>,
    /// `<meta name="license">`, `<meta name="dc.rights">` or `<link rel="license">`.
    pub license: Option<String>,
}

pub fn extract(html: &str) -> HtmlFacts {
    let sink = Sink::default();
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    let tokenizer = Tokenizer::new(sink, TokenizerOpts::default());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    tokenizer.sink.finish()
}

#[derive(Default)]
struct Sink {
    state: RefCell<State>,
}

#[derive(Default)]
struct State {
    facts: HtmlFacts,
    skip: u32,
    in_title: bool,
    title: String,
    heading_level: Option<u8>,
    heading: String,
    best_heading: Option<(u8, String)>,
    paragraph: Option<String>,
    anchor: Option<(String, String)>,
    text: String,
    text_chars: usize,
}

const BLOCKS: &[&str] = &[
    "p",
    "div",
    "li",
    "ul",
    "ol",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "br",
    "tr",
    "td",
    "th",
    "section",
    "article",
    "blockquote",
    "dd",
    "dt",
    "dl",
    "pre",
    "table",
    "figcaption",
    "hr",
    "header",
    "footer",
    "aside",
    "nav",
    "main",
];
const SKIPPED: &[&str] = &["svg", "math"];

fn attr(tag: &Tag, name: &str) -> Option<String> {
    tag.attrs
        .iter()
        .find(|attribute| &*attribute.name.local == name)
        .map(|attribute| attribute.value.to_string())
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl State {
    fn push_text(&mut self, chunk: &str) {
        if self.text_chars >= MAX_TEXT_CHARS {
            return;
        }
        for c in chunk.chars() {
            if self.text_chars >= MAX_TEXT_CHARS {
                break;
            }
            let c = if c.is_whitespace() { ' ' } else { c };
            if c == ' ' && (self.text.ends_with(' ') || self.text.ends_with('\n')) {
                continue;
            }
            self.text.push(c);
            self.text_chars += 1;
        }
    }

    fn break_line(&mut self) {
        while self.text.ends_with(' ') {
            self.text.pop();
        }
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push('\n');
        }
    }

    fn start(&mut self, tag: &Tag) -> TokenSinkResult<()> {
        let name = &*tag.name;
        match name {
            "script" => {
                if !tag.self_closing {
                    self.skip += 1;
                }
                return TokenSinkResult::RawData(RawKind::ScriptData);
            }
            "style" | "noscript" | "template" | "xmp" | "iframe" | "noembed" | "noframes" => {
                if !tag.self_closing {
                    self.skip += 1;
                }
                return TokenSinkResult::RawData(RawKind::Rawtext);
            }
            "title" => {
                self.in_title = true;
                return TokenSinkResult::RawData(RawKind::Rcdata);
            }
            "textarea" => return TokenSinkResult::RawData(RawKind::Rcdata),
            _ => {}
        }
        if SKIPPED.contains(&name) && !tag.self_closing {
            self.skip += 1;
        }
        match name {
            // A head left open, or an unclosed `svg`, must not hide the body text.
            "body" => self.skip = 0,
            "meta" => self.meta(tag),
            "link" => {
                if attr(tag, "rel").is_some_and(|rel| {
                    rel.split_whitespace()
                        .any(|part| part.eq_ignore_ascii_case("license"))
                }) && self.facts.license.is_none()
                {
                    self.facts.license = attr(tag, "href").map(|href| collapse(&href));
                }
            }
            "a" => {
                if let Some(href) = attr(tag, "href") {
                    let href = href.trim().to_string();
                    self.facts.links.push(href.clone());
                    self.anchor = Some((href, String::new()));
                }
            }
            "img" => {
                if let Some(src) = attr(tag, "src") {
                    self.facts.images.push(src.trim().to_string());
                }
            }
            "h1" | "h2" if self.heading_level.is_none() => {
                self.heading_level = Some(if name == "h1" { 1 } else { 2 });
                self.heading.clear();
            }
            "p" if self.paragraph.is_none() && self.facts.lead.is_empty() => {
                self.paragraph = Some(String::new());
            }
            _ => {}
        }
        if BLOCKS.contains(&name) {
            self.break_line();
        }
        TokenSinkResult::Continue
    }

    fn end(&mut self, tag: &Tag) {
        let name = &*tag.name;
        if matches!(
            name,
            "script"
                | "style"
                | "noscript"
                | "template"
                | "xmp"
                | "iframe"
                | "noembed"
                | "noframes"
        ) || SKIPPED.contains(&name)
        {
            self.skip = self.skip.saturating_sub(1);
        }
        match name {
            "title" => self.in_title = false,
            "a" => {
                if let Some((href, text)) = self.anchor.take() {
                    self.facts.anchors.push((href, collapse(&text)));
                }
            }
            "h1" | "h2" => {
                if let Some(level) = self.heading_level.take() {
                    let text = collapse(&self.heading);
                    let better = match &self.best_heading {
                        None => true,
                        Some((best, _)) => level < *best,
                    };
                    if !text.is_empty() && better {
                        self.best_heading = Some((level, text));
                    }
                }
            }
            "p" => {
                if let Some(paragraph) = self.paragraph.take() {
                    let lead = collapse(&paragraph);
                    if !lead.is_empty() {
                        self.facts.lead = crate::normalize::truncate_words(&lead, MAX_LEAD_CHARS);
                    }
                }
            }
            _ => {}
        }
        if BLOCKS.contains(&name) {
            self.break_line();
        }
    }

    fn meta(&mut self, tag: &Tag) {
        let content = attr(tag, "content").unwrap_or_default();
        if attr(tag, "http-equiv").is_some_and(|value| value.eq_ignore_ascii_case("refresh")) {
            // `0; url=target` or `0;URL='target'`.
            if let Some(index) = content.to_ascii_lowercase().find("url=") {
                let target = content[index + 4..]
                    .trim()
                    .trim_matches(|c| c == '\'' || c == '"');
                if !target.is_empty() {
                    self.facts.refresh = Some(target.to_string());
                }
            }
            return;
        }
        let name = attr(tag, "name").unwrap_or_default().to_ascii_lowercase();
        match name.as_str() {
            "keywords" => self.facts.keywords.extend(
                content
                    .split([',', ';'])
                    .map(collapse)
                    .filter(|keyword| !keyword.is_empty()),
            ),
            "license" | "dc.rights" | "dcterms.rights" if self.facts.license.is_none() => {
                let value = collapse(&content);
                if !value.is_empty() {
                    self.facts.license = Some(value);
                }
            }
            _ => {}
        }
    }

    fn characters(&mut self, chunk: &str) {
        if self.in_title {
            self.title.push_str(chunk);
            return;
        }
        if self.skip > 0 {
            return;
        }
        if self.heading_level.is_some() {
            self.heading.push_str(chunk);
        }
        if let Some((_, text)) = &mut self.anchor
            && text.len() < 1024
        {
            text.push_str(chunk);
        }
        if let Some(paragraph) = &mut self.paragraph
            && paragraph.len() < MAX_LEAD_CHARS * 8
        {
            paragraph.push_str(chunk);
        }
        self.push_text(chunk);
    }
}

impl TokenSink for Sink {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        let mut state = self.state.borrow_mut();
        match token {
            TagToken(tag) => match tag.kind {
                StartTag => return state.start(&tag),
                EndTag => state.end(&tag),
            },
            CharacterTokens(chunk) => state.characters(&chunk),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

impl Sink {
    fn finish(self) -> HtmlFacts {
        let mut state = self.state.into_inner();
        state.break_line();
        let title = collapse(&state.title);
        state.facts.title = (!title.is_empty()).then_some(title);
        state.facts.heading = state.best_heading.map(|(_, text)| text);
        state.facts.text = state.text.trim().to_string();
        if state.facts.lead.is_empty() {
            let first = state.facts.text.lines().find(|line| {
                let line = line.trim();
                !line.is_empty() && Some(line) != state.facts.heading.as_deref()
            });
            if let Some(line) = first {
                state.facts.lead = crate::normalize::truncate_words(line.trim(), MAX_LEAD_CHARS);
            }
        }
        state.facts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_title_heading_lead_links_and_text() {
        let facts = extract(
            r#"<html><head><title>Alpha | Reference</title>
            <meta name="keywords" content="group one, group two">
            <meta name="license" content="Public domain">
            <style>p { color: red }</style><script>var hidden = "<p>no</p>";</script></head>
            <body><h1>Alpha</h1><p>  Alpha is the  <b>first</b> entry. </p>
            <p>Second <a href="beta.html#x">beta</a>.</p><img src="img/one.png">
            <script>document.write("skip")</script></body></html>"#,
        );
        assert_eq!(facts.title.as_deref(), Some("Alpha | Reference"));
        assert_eq!(facts.heading.as_deref(), Some("Alpha"));
        assert_eq!(facts.lead, "Alpha is the first entry.");
        assert_eq!(facts.links, ["beta.html#x"]);
        assert_eq!(
            facts.anchors,
            [("beta.html#x".to_string(), "beta".to_string())]
        );
        assert_eq!(facts.images, ["img/one.png"]);
        assert_eq!(facts.keywords, ["group one", "group two"]);
        assert_eq!(facts.license.as_deref(), Some("Public domain"));
        assert!(facts.text.contains("Second beta."));
        assert!(!facts.text.contains("hidden"));
        assert!(!facts.text.contains("skip"));
        assert!(!facts.text.contains("color"));
    }

    #[test]
    fn reads_meta_refresh_as_redirect() {
        let facts = extract(r#"<meta http-equiv="Refresh" content="0; URL='alpha.html'">"#);
        assert_eq!(facts.refresh.as_deref(), Some("alpha.html"));
    }

    #[test]
    fn lead_falls_back_to_first_text_line() {
        let facts = extract("<h2>Beta</h2><div>Beta is an entry.</div>");
        assert_eq!(facts.heading.as_deref(), Some("Beta"));
        assert_eq!(facts.lead, "Beta is an entry.");
    }

    #[test]
    fn malformed_markup_does_not_panic() {
        for input in [
            "<p",
            "<<<>>>",
            "<a href=",
            "</p></p></div>",
            "<script>",
            "\u{0}",
        ] {
            let _ = extract(input);
        }
    }
}
