//! The one Markdown path. Rendering and indexing both parse with `parse()` below (comrak,
//! one set of options), so the reading view and the index can never disagree about what a
//! note contains.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use comrak::nodes::NodeValue;
use std::borrow::Cow;

use comrak::{Arena, Node, Options, format_html, parse_document};
use serde::Serialize;
use serde_json::Value;
use yaml_rust2::{Yaml, YamlLoader};

use crate::vault::DiagnosticKind;

fn options() -> Options<'static> {
    let mut o = Options::default();
    let e = &mut o.extension;
    e.strikethrough = true;
    e.table = true;
    e.autolink = true;
    e.tasklist = true;
    // Task status characters are declared in `.notes-app/tasks.json`; the indexer uses
    // those declarations to classify each parsed task.
    o.parse.relaxed_tasklist_matching = true;
    e.footnotes = true;
    e.front_matter_delimiter = Some("---".to_string());
    e.ofm_callouts = true;
    e.ofm_comments = true;
    e.ofm_block_ids = true;
    e.math_dollars = true;
    e.highlight = true;
    e.wikilinks_title_after_pipe = true;
    // Raw HTML in notes is passed to the sanitiser rather than escaped, as Obsidian shows
    // it. Sanitising in `render_markdown` is what makes this safe.
    o.render.r#unsafe = true;
    // Source line numbers on block elements, so the view can jump to a line.
    o.render.sourcepos = true;
    o
}

/// A lone CR ends a line (D137), but comrak does not see frontmatter or our line starts
/// across one, so it parses a copy with LF there. Same length, so byte offsets hold.
fn lone_cr_as_lf(source: &str) -> Cow<'_, str> {
    if !source.contains('\r') {
        return Cow::Borrowed(source);
    }
    let mut parts = source.split('\r').peekable();
    let mut out = String::with_capacity(source.len());
    while let Some(part) = parts.next() {
        out.push_str(part);
        if let Some(next) = parts.peek() {
            out.push(if next.starts_with('\n') { '\r' } else { '\n' });
        }
    }
    Cow::Owned(out)
}

fn parse<'a>(arena: &'a Arena<'a>, source: &str) -> Node<'a> {
    parse_document(arena, &lone_cr_as_lf(source), &options())
}

// ---------------------------------------------------------------- rendering

#[derive(Debug, Clone, Serialize)]
pub struct Rendered {
    pub html: String,
    pub bytes: usize,
    pub render_ms: f64,
}

/// Tags kept beyond ammonia's defaults: formatting and layout people write in notes.
const EXTRA_TAGS: &[&str] = &[
    "section",
    "input",
    "span",
    "font",
    "kbd",
    "mark",
    "u",
    "ins",
    "s",
    "small",
    "big",
    "center",
    "details",
    "summary",
    "figure",
    "figcaption",
    "label",
    "meter",
    "progress",
    "wbr",
    "picture",
    "source",
    "video",
    "audio",
    "track",
];

/// CSS properties a `style` attribute may set: colour, type, spacing, borders, size,
/// alignment and simple layout. Left out: `position`, `inset`/`top`/`left`…, `z-index`,
/// `content`, `behavior` and the like, so a note can style itself but cannot cover or
/// imitate the app around it.
const STYLE_PROPERTIES: &[&str] = &[
    "color",
    "background",
    "background-color",
    "background-image",
    "background-size",
    "background-position",
    "background-repeat",
    "opacity",
    "font",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "font-variant",
    "line-height",
    "letter-spacing",
    "word-spacing",
    "text-align",
    "text-decoration",
    "text-decoration-color",
    "text-decoration-line",
    "text-decoration-style",
    "text-transform",
    "text-indent",
    "text-shadow",
    "white-space",
    "word-break",
    "overflow-wrap",
    "vertical-align",
    "direction",
    "writing-mode",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "padding",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "border",
    "border-top",
    "border-right",
    "border-bottom",
    "border-left",
    "border-color",
    "border-style",
    "border-width",
    "border-radius",
    "border-collapse",
    "border-spacing",
    "outline",
    "box-shadow",
    "width",
    "height",
    "min-width",
    "min-height",
    "max-width",
    "max-height",
    "box-sizing",
    "display",
    "float",
    "clear",
    "overflow",
    "overflow-x",
    "overflow-y",
    "flex",
    "flex-direction",
    "flex-wrap",
    "flex-grow",
    "flex-shrink",
    "flex-basis",
    "justify-content",
    "align-items",
    "align-self",
    "align-content",
    "gap",
    "row-gap",
    "column-gap",
    "order",
    "grid-template-columns",
    "grid-template-rows",
    "grid-column",
    "grid-row",
    "columns",
    "column-count",
    "column-width",
    "list-style",
    "list-style-type",
    "table-layout",
    "caption-side",
    "object-fit",
    "aspect-ratio",
    "filter",
    "transform",
    "cursor",
];

/// Classes that put an element against the whole window (`position: fixed`), which
/// `STYLE_PROPERTIES` exists to prevent, so a note may not use them. Every other class is
/// kept. `app/src/styles/reservedClasses.test.mjs` checks the app's CSS against this list;
/// `cm-announced` is CodeMirror's own, set from JavaScript.
const RESERVED_CLASSES: &[&str] = &[
    "cm-announced",
    "cm-completion-anchor",
    "cm-link-preview-anchor",
    "cm-link-preview-rect-fallback",
    "context-menu",
    "editor-block-drag-ghost",
    "query-table-active-proxy",
    "theme-status-diagnostics",
    "workspace-drag-ghost",
];

/// The one HTML sanitiser, for note HTML the editor draws and for rendered embeds. It
/// keeps formatting, classes, `data-`/`aria-` attributes and inline `style` (filtered to
/// `STYLE_PROPERTIES`; classes in `RESERVED_CLASSES` are dropped), and removes scripts, event handlers, `javascript:` URLs, frames,
/// objects, forms and `<style>` elements (which would restyle the whole app).
fn sanitizer() -> ammonia::Builder<'static> {
    let mut b = ammonia::Builder::default();
    b.add_tags(EXTRA_TAGS)
        .add_generic_attributes([
            "class", "id", "style", "title", "lang", "dir", "align", "role",
        ])
        .add_generic_attribute_prefixes(["data-", "aria-"])
        .add_tag_attributes("input", ["type", "checked", "disabled"])
        .add_tag_attributes("font", ["color", "face", "size"])
        .add_tag_attributes("details", ["open"])
        .add_tag_attributes("img", ["loading", "style"])
        .add_tag_attributes(
            "video",
            [
                "src", "controls", "width", "height", "poster", "loop", "muted",
            ],
        )
        .add_tag_attributes("audio", ["src", "controls", "loop"])
        .add_tag_attributes("source", ["src", "type", "srcset", "media"])
        .add_tag_attributes("meter", ["value", "min", "max", "low", "high", "optimum"])
        .add_tag_attributes("progress", ["value", "max"])
        .add_tag_attributes("td", ["style", "bgcolor", "width"])
        .add_tag_attributes("th", ["style", "bgcolor", "width"])
        .filter_style_properties(STYLE_PROPERTIES.iter().copied().collect())
        .attribute_filter(|_, attribute, value| {
            if attribute != "class" {
                return Some(value.into());
            }
            let kept: Vec<&str> = value
                .split_ascii_whitespace()
                .filter(|class| !RESERVED_CLASSES.contains(class))
                .collect();
            Some(kept.join(" ").into())
        })
        // Inputs are shown, never used: a checkbox in a task list, not a form.
        .set_tag_attribute_value("input", "disabled", "");
    b
}

/// Sanitises note HTML (see `sanitizer`). Safe to set as `innerHTML`.
pub fn sanitize_html(html: &str) -> String {
    sanitizer().clean(html).to_string()
}

fn sanitize(html: &str) -> String {
    sanitize_html(html)
}

/// Markdown to sanitised HTML.
pub fn render_markdown(source: &str) -> Rendered {
    let started = Instant::now();
    let arena = Arena::new();
    let root = parse(&arena, source);
    let mut html = String::new();
    // Writing into a String cannot fail.
    let _ = format_html(root, &options(), &mut html);
    Rendered {
        html: sanitize(&html),
        bytes: source.len(),
        render_ms: started.elapsed().as_secs_f64() * 1000.0,
    }
}

// ---------------------------------------------------------------- indexing

/// The YAML front matter, kept twice: `raw` is the exact text and stays the authority;
/// `value` is the same data as a JSON tree (lists and nested maps intact), or `None` with
/// an error when the YAML does not parse. Nothing is flattened into scalar columns.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Frontmatter {
    pub raw: String,
    pub value: Option<Value>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorStatus {
    /// The first block in the note with this authored ID: links to it land here.
    Primary,
    /// A later block reusing an ID already used above it in the same note.
    Duplicate,
}

/// An addressable block: a top-level block or a list item.
///
/// Identity and location are separate. `anchor` is identity: an authored `^id`, stable for
/// as long as the text keeps it. Everything else (`ordinal`, lines, byte range,
/// `heading_path`) is location only: it changes when the note is edited and must not be
/// stored as a reference. The byte range lets a later edit target the exact source text,
/// checked against the revision it was read from.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Block {
    pub ordinal: u32,
    pub kind: &'static str,
    /// Structural parent by ordinal in this analysis; the index replaces it with the
    /// catalog-minted parent ID.
    pub parent_ordinal: Option<u32>,
    /// Status character from a task marker such as `[x]`.
    pub task_status: Option<char>,
    /// 1-based, inclusive.
    pub line_start: u32,
    pub line_end: u32,
    /// Byte offsets into the file's text, end exclusive.
    pub byte_start: u32,
    pub byte_end: u32,
    pub anchor: Option<String>,
    pub anchor_status: Option<AnchorStatus>,
    /// For headings: the generated location Obsidian links use, e.g. "Intro#Details".
    pub heading_path: Option<String>,
    /// The headings this block sits under, outermost first (a heading includes itself).
    /// Kept as separate texts because a heading may itself contain a `#`.
    #[serde(skip)]
    pub enclosing_headings: Arc<[String]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    Wikilink,
    Embed,
    Markdown,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Link {
    pub target: String,
    pub kind: LinkKind,
    pub line: u32,
    /// True for `[[wikilinks]]` and `![[embeds]]`.
    pub wiki: bool,
    /// UTF-8 byte range of the whole link in the parsed source revision.
    pub start: u32,
    pub end: u32,
}

/// A `#tag` in the body (front matter `tags:` are properties and are read from there).
/// `name` is as written, without the `#`; tags compare case-insensitively.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tag {
    pub name: String,
    pub line: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Analysis {
    /// Plain text for full-text search: no markup and no front matter.
    pub text: String,
    pub frontmatter: Option<Frontmatter>,
    pub blocks: Vec<Block>,
    pub links: Vec<Link>,
    pub tags: Vec<Tag>,
    pub diagnostics: Vec<(DiagnosticKind, String)>,
    /// Byte ranges of code blocks and inline code at any depth.
    pub code_spans: Vec<std::ops::Range<usize>>,
}

impl Analysis {
    pub fn in_code(&self, offset: usize) -> bool {
        self.code_spans.iter().any(|span| span.contains(&offset))
    }
}

fn block_kind(v: &NodeValue) -> Option<&'static str> {
    Some(match v {
        NodeValue::Paragraph => "paragraph",
        NodeValue::Heading(_) => "heading",
        NodeValue::Item(_) | NodeValue::TaskItem(_) => "list_item",
        NodeValue::List(_) => "list",
        NodeValue::CodeBlock(_) => "code",
        NodeValue::BlockQuote | NodeValue::MultilineBlockQuote(_) => "quote",
        NodeValue::Callout(_) => "callout",
        NodeValue::Table(_) => "table",
        NodeValue::HtmlBlock(_) => "html",
        NodeValue::ThematicBreak(_) => "rule",
        NodeValue::MathBlock(_) => "math",
        NodeValue::FootnoteDefinition(_) => "footnote",
        _ => return None,
    })
}

/// A block is addressable when it sits directly in the document, or is a list item.
fn addressable(node: Node<'_>) -> bool {
    let data = node.data.borrow();
    match block_kind(&data.value) {
        Some("list_item") => true,
        Some(_) => node
            .parent()
            .is_some_and(|p| matches!(p.data.borrow().value, NodeValue::Document)),
        None => false,
    }
}

fn inline_text(node: Node<'_>, out: &mut String) {
    for d in node.descendants() {
        match &d.data.borrow().value {
            NodeValue::Text(t) => out.push_str(t),
            NodeValue::Code(c) => out.push_str(&c.literal),
            NodeValue::Math(m) => out.push_str(&m.literal),
            NodeValue::SoftBreak | NodeValue::LineBreak => out.push(' '),
            _ => {}
        }
    }
}

fn yaml_to_json(y: &Yaml) -> Value {
    match y {
        Yaml::Integer(i) => Value::from(*i),
        Yaml::Real(s) => s
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(s.clone())),
        Yaml::String(s) => Value::String(s.clone()),
        Yaml::Boolean(b) => Value::Bool(*b),
        Yaml::Array(items) => Value::Array(items.iter().map(yaml_to_json).collect()),
        Yaml::Hash(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    let key = match k {
                        Yaml::String(s) | Yaml::Real(s) => s.clone(),
                        other => yaml_to_json(other).to_string(),
                    };
                    (key, yaml_to_json(v))
                })
                .collect(),
        ),
        Yaml::Alias(_) | Yaml::Null | Yaml::BadValue => Value::Null,
    }
}

fn parse_frontmatter(block: &str) -> Frontmatter {
    // comrak gives the block with its `---` lines; keep only what is between them.
    let mut lines: Vec<&str> = block.lines().collect();
    if lines.first().is_some_and(|l| l.trim_end() == "---") {
        lines.remove(0);
    }
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    if lines.last().is_some_and(|l| l.trim_end() == "---") {
        lines.pop();
    }
    let raw = lines.join("\n");
    match YamlLoader::load_from_str(&raw) {
        Ok(docs) => Frontmatter {
            value: Some(docs.first().map(yaml_to_json).unwrap_or(Value::Null)),
            raw,
            error: None,
        },
        Err(e) => Frontmatter {
            raw,
            value: None,
            error: Some(e.to_string()),
        },
    }
}

fn is_external(url: &str) -> bool {
    let scheme_end = url.find(':');
    let slash = url.find('/');
    matches!((scheme_end, slash), (Some(c), Some(s)) if c < s)
        || (scheme_end.is_some() && slash.is_none())
}

/// Byte offset of a comrak (line, column) position; both are 1-based and columns count
/// bytes. `inclusive_end` moves past the character at that position.
fn byte_offset(
    source: &str,
    line_starts: &[usize],
    line: usize,
    column: usize,
    inclusive_end: bool,
) -> u32 {
    let Some(start) = line.checked_sub(1).and_then(|l| line_starts.get(l)) else {
        return source.len() as u32;
    };
    let mut at = (start + column.saturating_sub(1)).min(source.len());
    if inclusive_end && column > 0 {
        at = (at + 1).min(source.len());
    }
    while !source.is_char_boundary(at) {
        at += 1;
    }
    at as u32
}

fn is_tag_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '/' | '-')
}

/// Characters a `#tag` may directly follow, besides whitespace: brackets, separators,
/// formatting delimiters and the end of an HTML tag. Not letters, digits, `/`, `&` or `#`,
/// so `C#`, `issue#4`, `a/#anchor` and `&#35;` are not tags.
const TAG_AFTER: &str = "([{,;*_=~>\"'!";

/// `#tags` in a run of source text: after the start, a space or one of `TAG_AFTER`; made of
/// letters, digits, `_`, `/` and `-`; and not only digits. `before` is the character just
/// before the run. The rule is shared with the editor (spec/obsidian-syntax.json).
fn scan_tags(raw: &str, before: Option<char>, line: u32, out: &mut Vec<Tag>) {
    let mut prev = before;
    for (i, c) in raw.char_indices() {
        if c == '#' && prev.is_none_or(|p| p.is_whitespace() || TAG_AFTER.contains(p)) {
            let name: String = raw[i + 1..]
                .chars()
                .take_while(|&c| is_tag_char(c))
                .collect();
            if !name.is_empty() && !name.chars().all(|c| c.is_ascii_digit()) {
                out.push(Tag { name, line });
            }
        }
        prev = Some(c);
    }
}

/// The source text a node was parsed from, by its (1-based, byte-column) source position.
fn source_span<'s>(
    source: &'s str,
    line_starts: &[usize],
    pos: &comrak::nodes::Sourcepos,
) -> Option<(usize, &'s str)> {
    let start =
        line_starts.get(pos.start.line.checked_sub(1)?)? + pos.start.column.checked_sub(1)?;
    let end = line_starts.get(pos.end.line.checked_sub(1)?)? + pos.end.column;
    source.get(start..end.min(source.len())).map(|s| (start, s))
}

fn is_block_id(s: &str) -> bool {
    s.strip_prefix('^').is_some_and(|id| {
        !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

/// A paragraph that is only `^id`, on a line of its own after a block it names (a table, a
/// list, a quote), as Obsidian writes IDs for blocks that cannot end in one.
fn lone_block_id<'a>(node: Node<'a>) -> Option<String> {
    if !matches!(node.data.borrow().value, NodeValue::Paragraph) {
        return None;
    }
    let mut children = node.children();
    let only = children.next()?;
    if children.next().is_some() {
        return None;
    }
    match &only.data.borrow().value {
        NodeValue::Text(t) if is_block_id(t.trim()) => Some(t.trim()[1..].to_string()),
        _ => None,
    }
}

fn in_link(node: Node<'_>) -> bool {
    node.ancestors().skip(1).any(|n| {
        matches!(
            n.data.borrow().value,
            NodeValue::Link(_) | NodeValue::Image(_) | NodeValue::WikiLink(_)
        )
    })
}

/// Facts for the index, from the same parse the renderer uses.
pub fn analyze(source: &str) -> Analysis {
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(
            lone_cr_as_lf(source)
                .match_indices('\n')
                .map(|(i, _)| i + 1),
        )
        .collect();
    let arena = Arena::new();
    let root = parse(&arena, source);
    let mut a = Analysis::default();
    let mut block_index: HashMap<*const comrak::nodes::AstNode<'_>, usize> = HashMap::new();
    let mut headings: Vec<(u8, String, usize)> = Vec::new();
    let mut enclosing: Arc<[String]> = Arc::from(Vec::new());
    let mut seen_anchor: HashMap<String, ()> = HashMap::new();
    let mut set_anchor = |a: &mut Analysis, i: usize, name: &str| {
        let key = name.to_lowercase();
        let status = if seen_anchor.insert(key, ()).is_none() {
            AnchorStatus::Primary
        } else {
            a.diagnostics.push((
                DiagnosticKind::DuplicateBlockId,
                format!("Block ID ^{name} is used more than once; links go to the first."),
            ));
            AnchorStatus::Duplicate
        };
        let b = &mut a.blocks[i];
        if b.anchor.is_none() {
            b.anchor = Some(name.to_string());
            b.anchor_status = Some(status);
        }
    };

    for node in root.descendants() {
        // `^id` alone in a top-level paragraph names the block before it; the paragraph
        // itself is not a block of the note.
        if node.parent().is_some_and(|p| lone_block_id(p).is_some()) {
            continue;
        }
        if node
            .parent()
            .is_some_and(|p| matches!(p.data.borrow().value, NodeValue::Document))
            && let Some(id) = lone_block_id(node)
        {
            let owner = node
                .previous_sibling()
                .and_then(|s| block_index.get(&(s as *const _)).copied());
            if let Some(i) = owner {
                set_anchor(&mut a, i, &id);
            }
            continue;
        }
        let data = node.data.borrow();
        let line = data.sourcepos.start.line as u32;
        if matches!(data.value, NodeValue::Code(_) | NodeValue::CodeBlock(_)) {
            let pos = &data.sourcepos;
            let at = |line, column, inclusive| {
                byte_offset(source, &line_starts, line, column, inclusive) as usize
            };
            a.code_spans.push(
                at(pos.start.line, pos.start.column, false)..at(pos.end.line, pos.end.column, true),
            );
        }
        match &data.value {
            NodeValue::FrontMatter(fm) => {
                let parsed = parse_frontmatter(fm);
                if let Some(err) = &parsed.error {
                    a.diagnostics.push((
                        DiagnosticKind::InvalidFrontmatter,
                        format!("Front matter is not valid YAML: {err}"),
                    ));
                }
                a.frontmatter = Some(parsed);
                continue;
            }
            NodeValue::Text(t) => {
                a.text.push_str(t);
                if !in_link(node) {
                    // Scan the source, not the text: an escaped `\#` is not a tag.
                    match source_span(source, &line_starts, &data.sourcepos) {
                        Some((at, raw)) => {
                            let before = source[..at].chars().next_back();
                            scan_tags(raw, before, line, &mut a.tags)
                        }
                        None => scan_tags(t, None, line, &mut a.tags),
                    }
                }
            }
            NodeValue::Code(c) => a.text.push_str(&c.literal),
            NodeValue::CodeBlock(c) => a.text.push_str(&c.literal),
            NodeValue::Math(m) => a.text.push_str(&m.literal),
            NodeValue::MathBlock(m) => a.text.push_str(&m.literal),
            NodeValue::SoftBreak | NodeValue::LineBreak => a.text.push(' '),
            NodeValue::WikiLink(w) => a.links.push(Link {
                target: w.url.clone(),
                kind: if w.embed {
                    LinkKind::Embed
                } else {
                    LinkKind::Wikilink
                },
                line,
                wiki: true,
                start: byte_offset(
                    source,
                    &line_starts,
                    data.sourcepos.start.line,
                    data.sourcepos.start.column,
                    false,
                ),
                end: byte_offset(
                    source,
                    &line_starts,
                    data.sourcepos.end.line,
                    data.sourcepos.end.column,
                    true,
                ),
            }),
            NodeValue::Link(l) if !l.url.starts_with('#') && !is_external(&l.url) => {
                a.links.push(Link {
                    target: l.url.clone(),
                    kind: LinkKind::Markdown,
                    line,
                    wiki: false,
                    start: byte_offset(
                        source,
                        &line_starts,
                        data.sourcepos.start.line,
                        data.sourcepos.start.column,
                        false,
                    ),
                    end: byte_offset(
                        source,
                        &line_starts,
                        data.sourcepos.end.line,
                        data.sourcepos.end.column,
                        true,
                    ),
                })
            }
            NodeValue::Image(l) if !is_external(&l.url) => a.links.push(Link {
                target: l.url.clone(),
                kind: LinkKind::Embed,
                line,
                wiki: false,
                start: byte_offset(
                    source,
                    &line_starts,
                    data.sourcepos.start.line,
                    data.sourcepos.start.column,
                    false,
                ),
                end: byte_offset(
                    source,
                    &line_starts,
                    data.sourcepos.end.line,
                    data.sourcepos.end.column,
                    true,
                ),
            }),
            NodeValue::BlockId(id) => {
                // The ID belongs to the nearest addressable block around it; a marker on a
                // line of its own labels the block just before it.
                let owner = node
                    .ancestors()
                    .skip(1)
                    .find(|n| block_index.contains_key(&(*n as *const _)))
                    .or_else(|| node.previous_sibling().filter(|s| addressable(s)));
                if let Some(&i) = owner.and_then(|n| block_index.get(&(n as *const _))) {
                    set_anchor(&mut a, i, &id.name);
                }
            }
            _ => {}
        }
        if addressable(node) {
            // A list only wraps its items; they hang off the heading or item around it.
            let nearest_parent = node
                .ancestors()
                .skip(1)
                .filter_map(|ancestor| block_index.get(&(ancestor as *const _)).copied())
                .find(|&i| a.blocks[i].kind != "list");
            let mut parent =
                nearest_parent.or_else(|| headings.last().map(|(_, _, ordinal)| *ordinal));
            let heading_path = if let NodeValue::Heading(h) = &data.value {
                let mut text = String::new();
                inline_text(node, &mut text);
                headings.retain(|(level, _, _)| *level < h.level);
                parent = nearest_parent.or_else(|| headings.last().map(|(_, _, ordinal)| *ordinal));
                let text = text.trim().to_string();
                let path = headings
                    .iter()
                    .map(|(_, t, _)| t.as_str())
                    .chain(std::iter::once(text.as_str()))
                    .collect::<Vec<_>>()
                    .join("#");
                headings.push((h.level, text, a.blocks.len()));
                enclosing = headings.iter().map(|(_, t, _)| t.clone()).collect();
                Some(path)
            } else {
                None
            };
            let ordinal = a.blocks.len();
            block_index.insert(node as *const _, ordinal);
            a.blocks.push(Block {
                ordinal: ordinal as u32,
                kind: block_kind(&data.value).unwrap_or("block"),
                parent_ordinal: parent.map(|i| i as u32),
                task_status: if let NodeValue::TaskItem(task) = &data.value {
                    Some(task.symbol.unwrap_or(' '))
                } else {
                    None
                },
                line_start: line,
                line_end: data.sourcepos.end.line as u32,
                byte_start: byte_offset(
                    source,
                    &line_starts,
                    data.sourcepos.start.line,
                    data.sourcepos.start.column,
                    false,
                ),
                byte_end: byte_offset(
                    source,
                    &line_starts,
                    data.sourcepos.end.line,
                    data.sourcepos.end.column,
                    true,
                ),
                anchor: None,
                anchor_status: None,
                heading_path,
                enclosing_headings: enclosing.clone(),
            });
            a.text.push('\n');
        }
    }
    a
}

/// Decodes `%XX` escapes in a Markdown link URL, so `My%20note.md` names `My note.md`.
/// Invalid escapes and non-UTF-8 results are left as written.
pub fn percent_decode(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                bytes.get(i + 2).and_then(|b| (*b as char).to_digit(16)),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// The name a link target resolves by: Markdown URLs are percent-decoded.
pub fn link_name(target: &str, kind: LinkKind) -> String {
    match kind {
        LinkKind::Markdown => percent_decode(target),
        // A local image is stored as an embed with its URL; decoding a wikilink name with
        // no `%` escapes changes nothing.
        _ if target.contains('%') && !target.contains(' ') => percent_decode(target),
        _ => target.to_string(),
    }
}

/// Where a link is in the source: the whole link, `[[…]]` or `[…](…)`, as a byte range.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkSpan {
    pub kind: LinkKind,
    /// True for `[[wikilinks]]` and `![[embeds]]`, false for `[](…)` and `![](…)`.
    pub wiki: bool,
    pub target: String,
    pub start: usize,
    pub end: usize,
}

/// The links of a note with their source ranges: the same links `analyze` indexes.
pub fn link_spans(source: &str) -> Vec<LinkSpan> {
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(
            lone_cr_as_lf(source)
                .match_indices('\n')
                .map(|(i, _)| i + 1),
        )
        .collect();
    let arena = Arena::new();
    let root = parse(&arena, source);
    let mut out = Vec::new();
    for node in root.descendants() {
        let data = node.data.borrow();
        let (kind, wiki, target) = match &data.value {
            NodeValue::WikiLink(w) => (
                if w.embed {
                    LinkKind::Embed
                } else {
                    LinkKind::Wikilink
                },
                true,
                w.url.clone(),
            ),
            NodeValue::Link(l) if !l.url.starts_with('#') && !is_external(&l.url) => {
                (LinkKind::Markdown, false, l.url.clone())
            }
            NodeValue::Image(l) if !is_external(&l.url) => (LinkKind::Embed, false, l.url.clone()),
            _ => continue,
        };
        let p = &data.sourcepos;
        let start = byte_offset(source, &line_starts, p.start.line, p.start.column, false) as usize;
        let end = byte_offset(source, &line_starts, p.end.line, p.end.column, true) as usize;
        out.push(LinkSpan {
            kind,
            wiki,
            target,
            start,
            end,
        });
    }
    out
}

/// The syntax facts both parsers must agree on (spec/obsidian-syntax.json): the editor's
/// Lezer grammar finds the same ones in `app/src/features/editor/syntaxFacts.ts`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SyntaxFacts {
    pub links: Vec<(LinkKind, String)>,
    pub tags: Vec<String>,
    /// The ID and the kind of block it names.
    pub block_ids: Vec<(String, String)>,
    pub headings: Vec<(u8, String)>,
    pub callouts: Vec<String>,
}

pub fn syntax_facts(source: &str) -> SyntaxFacts {
    let a = analyze(source);
    let mut f = SyntaxFacts {
        links: a.links.into_iter().map(|l| (l.kind, l.target)).collect(),
        tags: a.tags.into_iter().map(|t| t.name).collect(),
        block_ids: a
            .blocks
            .iter()
            .filter_map(|b| Some((b.anchor.clone()?, b.kind.to_string())))
            .collect(),
        ..SyntaxFacts::default()
    };
    let arena = Arena::new();
    for node in parse(&arena, source).descendants() {
        match &node.data.borrow().value {
            NodeValue::Heading(h) => {
                let mut text = String::new();
                inline_text(node, &mut text);
                f.headings.push((h.level, text.trim().to_string()));
            }
            NodeValue::Callout(c) => f.callouts.push(c.callout_type.to_lowercase()),
            _ => {}
        }
    }
    f
}

/// A fenced code block found by `fenced_code_blocks`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FencedCode {
    /// 1-based source line of the opening fence, as in the rendered `data-sourcepos`.
    pub line: u32,
    /// Byte offset of the opening fence in the source.
    pub byte_start: u32,
    /// The body with line breaks as LF.
    pub body: String,
}

/// The fenced code blocks whose info string starts with the word `info`, in document
/// order. Indented code blocks and other info strings are skipped.
pub fn fenced_code_blocks(source: &str, info: &str) -> Vec<FencedCode> {
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(
            lone_cr_as_lf(source)
                .match_indices('\n')
                .map(|(i, _)| i + 1),
        )
        .collect();
    let arena = Arena::new();
    parse(&arena, source)
        .descendants()
        .filter_map(|node| {
            let data = node.data.borrow();
            match &data.value {
                NodeValue::CodeBlock(code)
                    if code.fenced && code.info.split_whitespace().next() == Some(info) =>
                {
                    Some(FencedCode {
                        line: data.sourcepos.start.line as u32,
                        byte_start: byte_offset(
                            source,
                            &line_starts,
                            data.sourcepos.start.line,
                            data.sourcepos.start.column,
                            false,
                        ),
                        body: code.literal.replace("\r\n", "\n").replace('\r', "\n"),
                    })
                }
                _ => None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fenced_code_blocks_match_only_the_first_info_word_of_fenced_blocks() {
        let source = "---\nkey: value\n---\n```view\nalpha\n```\r\n\r\n    ```view\n    indented\n    ```\n\n- item\n\n  ~~~view extra\r\n  {\"id\":\"beta\"}\r\n  ~~~\n\n```viewer\nno\n```\n\n```\nview\n```\n";
        let blocks = fenced_code_blocks(source, "view");
        assert_eq!(
            blocks.iter().map(|b| b.body.as_str()).collect::<Vec<_>>(),
            ["alpha\n", "{\"id\":\"beta\"}\n"]
        );
        assert_eq!((blocks[0].line, blocks[1].line), (4, 14));
        assert!(source[blocks[0].byte_start as usize..].starts_with("```view"));
        assert!(source[blocks[1].byte_start as usize..].starts_with("~~~view"));
        // The rendered HTML carries the same start line, which static views use.
        let html = render_markdown(source).html;
        assert!(html.contains("data-sourcepos=\"14:3-"), "{html}");
        assert!(html.contains("language-view"), "{html}");
    }

    #[test]
    fn sanitizer_keeps_styling() {
        let out = sanitize_html(
            r#"<span style="color: red; font-weight: bold" class="x" data-k="v">hi</span><font color="blue">b</font><details open><summary>s</summary><kbd>K</kbd></details><mark>m</mark><table><tr><td style="background-color: #eee">c</td></tr></table>"#,
        );
        assert!(
            out.contains("color:red") || out.contains("color: red"),
            "{out}"
        );
        assert!(out.contains("font-weight"), "{out}");
        assert!(
            out.contains(r#"class="x""#) && out.contains(r#"data-k="v""#),
            "{out}"
        );
        assert!(out.contains(r#"<font color="blue">"#), "{out}");
        assert!(
            out.contains("<details open") && out.contains("<summary>") && out.contains("<kbd>"),
            "{out}"
        );
        assert!(
            out.contains("<mark>") && out.contains("background-color"),
            "{out}"
        );
    }

    #[test]
    fn sanitizer_drops_only_the_classes_that_cover_the_window() {
        let out = sanitize_html(
            r#"<div class="cm-link-preview-rect-fallback&#32;mine&#9;workspace-drag-ghost cm-mine query-x">a</div><span class="context-menu">b</span>"#,
        );
        assert_eq!(
            out,
            r#"<div class="mine cm-mine query-x">a</div><span class="">b</span>"#
        );
    }

    #[test]
    fn sanitizer_removes_active_content() {
        let out = sanitize_html(
            r#"<img src="x.png" onerror="alert(1)"><a href="javascript:alert(1)">a</a><script>alert(1)</script><style>body{display:none}</style><iframe src="https://e.com"></iframe><form><button>b</button></form><span style="position: fixed; inset: 0; z-index: 9; color: red">o</span><input type="checkbox" checked>"#,
        );
        for bad in [
            "onerror",
            "javascript:",
            "<script",
            "alert(1)</",
            "<style",
            "display:none",
            "<iframe",
            "<form",
            "position",
            "inset",
            "z-index",
        ] {
            assert!(!out.contains(bad), "{bad} survived: {out}");
        }
        assert!(out.contains("color"), "{out}");
        assert!(out.contains("disabled"), "{out}");
    }

    #[test]
    fn renders_obsidian_syntax() {
        let r = render_markdown(
            "---\ntags: [a]\n---\n> [!note] Title\n> body\n\nSee [[Entry|the details]] and ==this==.\n",
        );
        assert!(
            !r.html.contains("tags:"),
            "front matter is not shown: {}",
            r.html
        );
        assert!(r.html.contains("data-callout=\"note\""), "{}", r.html);
        assert!(r.html.contains("data-wikilink=\"true\""), "{}", r.html);
        // Source positions are on, so tags carry attributes: `<mark data-sourcepos=…>`.
        assert!(r.html.contains("<mark"), "{}", r.html);
        assert!(r.html.contains("data-sourcepos"), "{}", r.html);
    }

    #[test]
    fn strips_scripts_and_handlers() {
        let r = render_markdown(
            "<script>alert(1)</script><img src=x onerror=alert(1)><a href=\"javascript:alert(1)\">x</a>",
        );
        assert!(!r.html.contains("<script"), "{}", r.html);
        assert!(!r.html.contains("onerror"), "{}", r.html);
        assert!(!r.html.contains("javascript:"), "{}", r.html);
    }

    #[test]
    fn frontmatter_keeps_lists_and_nesting() {
        let a = analyze(
            "---\nfield_text: sample\ntags: [a, b]\nobject_field:\n  nested_field: value\n  list_field: [x]\nnumber_field: 3\nratio_field: 0.5\nboolean_field: false\n---\nbody\n",
        );
        let fm = a.frontmatter.unwrap();
        assert_eq!(
            fm.raw,
            "field_text: sample\ntags: [a, b]\nobject_field:\n  nested_field: value\n  list_field: [x]\nnumber_field: 3\nratio_field: 0.5\nboolean_field: false"
        );
        assert_eq!(
            fm.value.unwrap(),
            json!({"field_text": "sample", "tags": ["a", "b"], "object_field": {"nested_field": "value", "list_field": ["x"]}, "number_field": 3, "ratio_field": 0.5, "boolean_field": false})
        );
        assert!(a.diagnostics.is_empty());
    }

    #[test]
    fn invalid_frontmatter_keeps_raw_and_reports() {
        let a = analyze("---\ntags: [a, b\n---\nbody\n");
        let fm = a.frontmatter.unwrap();
        assert_eq!(fm.raw, "tags: [a, b");
        assert!(fm.value.is_none() && fm.error.is_some());
        assert_eq!(a.diagnostics[0].0, DiagnosticKind::InvalidFrontmatter);
    }

    #[test]
    fn blocks_separate_identity_from_location() {
        let a = analyze(
            "# Intro\n\nFirst para ^keep\n\n## Details\n\n- item one ^li\n- item two\n\nAgain ^KEEP\n",
        );
        let kinds: Vec<_> = a.blocks.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            [
                "heading",
                "paragraph",
                "heading",
                "list",
                "list_item",
                "list_item",
                "paragraph"
            ]
        );
        assert_eq!(a.blocks[2].heading_path.as_deref(), Some("Intro#Details"));
        assert_eq!(a.blocks[1].anchor.as_deref(), Some("keep"));
        assert_eq!(a.blocks[1].anchor_status, Some(AnchorStatus::Primary));
        assert_eq!(a.blocks[4].anchor.as_deref(), Some("li"));
        assert_eq!(
            a.blocks[5].anchor, None,
            "a block without an authored ID has no identity"
        );
        assert_eq!(
            a.blocks[6].anchor_status,
            Some(AnchorStatus::Duplicate),
            "IDs compare case-insensitively"
        );
        assert_eq!(a.diagnostics[0].0, DiagnosticKind::DuplicateBlockId);
        assert_eq!(a.blocks[1].line_start, 3);
    }

    #[test]
    fn byte_ranges_cover_the_exact_source() {
        let src = "---\nk: v\n---\n# Café\n\nPara one\nstill one ^p1\n\n- a\n- b\n";
        let a = analyze(src);
        let text = |i: usize| &src[a.blocks[i].byte_start as usize..a.blocks[i].byte_end as usize];
        assert_eq!(text(0), "# Café");
        assert_eq!(text(1), "Para one\nstill one ^p1");
        assert_eq!(text(3), "- a");
    }

    #[test]
    fn links_and_text_come_from_the_same_parse() {
        let source = "Café 😀: [[Entry#Section|details]], ![[img.png]], [doc](Docs/Spec.md) and [web](https://x.y).\n";
        let a = analyze(source);
        let got: Vec<_> = a
            .links
            .iter()
            .map(|l| (l.target.as_str(), l.kind))
            .collect();
        assert_eq!(
            got,
            [
                ("Entry#Section", LinkKind::Wikilink),
                ("img.png", LinkKind::Embed),
                ("Docs/Spec.md", LinkKind::Markdown)
            ]
        );
        assert!(
            a.text.contains("Café") && !a.text.contains("[["),
            "{}",
            a.text
        );
        let spans = link_spans(source);
        assert_eq!(a.links.len(), spans.len());
        for (link, span) in a.links.iter().zip(spans) {
            assert_eq!(link.kind, span.kind);
            assert_eq!(link.target, span.target);
            assert_eq!(link.wiki, span.wiki);
            assert_eq!(link.start as usize, span.start);
            assert_eq!(link.end as usize, span.end);
            assert_eq!(
                &source[link.start as usize..link.end as usize],
                &source[span.start..span.end]
            );
        }
    }
}
