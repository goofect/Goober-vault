//! The whole lines a block occupies, and the checks that a planned edit leaves every
//! block's kind and nesting as it was.

use std::ops::Range;

use crate::markdown::{Analysis, AnchorStatus, Block, analyze, render_markdown};

/// Where the block's first line starts, when only indentation and quote markers precede the
/// block on it. `None` when the block shares that line with the block around it.
pub(super) fn line_start(source: &str, block: &Block) -> Option<usize> {
    let at = block.byte_start as usize;
    let before = source.get(..at)?;
    let mut start = before.rfind(['\n', '\r']).map_or(0, |found| found + 1);
    if start == 0 && before.starts_with('\u{feff}') {
        start = '\u{feff}'.len_utf8();
    }
    source
        .get(start..at)?
        .chars()
        .all(|ch| matches!(ch, ' ' | '\t' | '>'))
        .then_some(start)
}

/// The part of a block's first line that belongs to the lists and quotes around it, not to
/// the block: its indentation and quote markers, less the four columns of indented code.
pub(super) fn container_prefix<'a>(source: &'a str, block: &Block) -> &'a str {
    let Some(start) = line_start(source, block) else {
        return "";
    };
    let at = block.byte_start as usize;
    let mut prefix = &source[start..at];
    let fenced = source[at..].starts_with("```") || source[at..].starts_with("~~~");
    if block.kind == "code" && !fenced {
        prefix = match prefix.strip_suffix('\t') {
            Some(rest) => rest,
            None => {
                let spaces = prefix.len() - prefix.trim_end_matches(' ').len();
                &prefix[..prefix.len() - spaces.min(4)]
            }
        };
    }
    prefix
}

/// Removes `prefix` from every line of `fragment`, keeping each line's terminator. A line
/// that spells its indentation differently loses the same number of columns.
pub(super) fn dedent(fragment: &str, prefix: &str) -> String {
    if prefix.is_empty() {
        return fragment.to_string();
    }
    let quotes = prefix.matches('>').count();
    let indent = match prefix.rfind('>') {
        Some(marker) => {
            let after = &prefix[marker + 1..];
            after.strip_prefix(' ').unwrap_or(after)
        }
        None => prefix,
    };
    let width = indent
        .chars()
        .fold(0, |column, ch| next_column(column, ch).unwrap_or(column));
    let mut out = String::with_capacity(fragment.len());
    for line in fragment.split_inclusive(['\n', '\r']) {
        if let Some(rest) = line.strip_prefix(prefix) {
            out.push_str(rest);
            continue;
        }
        let mut rest = line;
        for _ in 0..quotes {
            let marker = rest.trim_start_matches(' ');
            let Some(after) = marker.strip_prefix('>') else {
                break;
            };
            rest = after.strip_prefix(' ').unwrap_or(after);
        }
        strip_columns(&mut out, rest, width);
    }
    out
}

fn next_column(column: usize, ch: char) -> Option<usize> {
    match ch {
        ' ' => Some(column + 1),
        '\t' => Some(column + 4 - column % 4),
        _ => None,
    }
}

fn strip_columns(out: &mut String, line: &str, width: usize) {
    let mut column = 0;
    for (at, ch) in line.char_indices() {
        let next = next_column(column, ch);
        match next {
            Some(next) if column < width => column = next,
            _ => {
                out.push_str(&" ".repeat(column.saturating_sub(width)));
                out.push_str(&line[at..]);
                return;
            }
        }
    }
}

/// An unanchored list is only the wrapper around its items: removing the text between two
/// lists joins them, which changes neither the kind nor the nesting of anything in them.
fn is_wrapper(block: &Block) -> bool {
    block.kind == "list" && block.anchor.is_none()
}

/// Footnote definitions, and what is in them, are not compared: the parser drops one that
/// nothing refers to, so moving its last reference would read as losing a block.
fn in_footnote(analysis: &Analysis, block: &Block) -> bool {
    std::iter::successors(Some(block), |block| {
        analysis.blocks.get(block.parent_ordinal? as usize)
    })
    .any(|block| block.kind == "footnote")
}

/// `at`, moved past blank space and quote markers.
fn content_start(source: &str, at: u32) -> usize {
    let rest = &source[at as usize..];
    source.len()
        - rest
            .trim_start_matches(|ch: char| ch.is_whitespace() || ch == '>')
            .len()
}

/// `at`, moved back over blank space and quote markers.
fn content_end(source: &str, at: usize) -> usize {
    source[..at]
        .trim_end_matches(|ch: char| ch.is_whitespace() || ch == '>')
        .len()
}

/// The first and one-past-last bytes of a block's text. A block with none, such as an empty
/// quote, keeps one byte so it is never taken to lie inside an edit beside it.
fn extent(source: &str, block: &Block) -> Range<usize> {
    let at = block.byte_start as usize;
    let end = content_end(source, block.byte_end as usize).max(at + 1);
    content_start(source, block.byte_start).min(end - 1)..end
}

/// The blocks to compare: not wrappers or footnotes, and not wholly inside `edited`.
fn outside<'a>(source: &str, analysis: &'a Analysis, edited: &Range<usize>) -> Vec<&'a Block> {
    analysis
        .blocks
        .iter()
        .filter(|block| {
            !is_wrapper(block)
                && !in_footnote(analysis, block)
                && (edited.is_empty()
                    || (block.byte_start as usize) < edited.start
                    || extent(source, block).end > edited.end)
        })
        .collect()
}

/// A block's parent as a position in `blocks`; `Err` when the parent is not among them.
fn parent_among(blocks: &[&Block], block: &Block) -> Result<Option<usize>, ()> {
    match block.parent_ordinal {
        None => Ok(None),
        Some(parent) => blocks
            .binary_search_by_key(&parent, |other| other.ordinal)
            .map(Some)
            .map_err(|_| ()),
    }
}

/// A block element of the reading view: its tag, how many counted elements are around it,
/// and, for a code block, its text.
type Element = (String, usize, String);

fn blank_line(line: &str) -> bool {
    line.chars().all(|ch| ch.is_whitespace() || ch == '>')
}

fn lines(source: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut rest = source;
    while let Some(at) = rest.find(['\n', '\r']) {
        lines.push(&rest[..at]);
        let ending = if rest[at..].starts_with("\r\n") { 2 } else { 1 };
        rest = &rest[at + ending..];
    }
    lines.push(rest);
    lines
}

/// The 1-based numbers of the first and last lines of `range` that hold text.
fn line_span(source: &str, range: &Range<usize>) -> Option<(usize, usize)> {
    let text = &source[range.clone()];
    let from = range.start + text.find(|ch: char| !ch.is_whitespace())?;
    let to = range.start + text.trim_end().len();
    let number = |at: usize| lines(&source[..at]).len();
    Some((number(from), number(to)))
}

/// Where the tag that opens `html` ends, past quoted attribute values.
fn tag_end(html: &str) -> usize {
    let mut quoted = false;
    for (at, ch) in html.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            '>' if !quoted => return at + 1,
            _ => {}
        }
    }
    html.len()
}

/// The block elements drawn from lines that `keep` accepts. Blocks cannot see what is inside
/// them, such as code in a list item, so this compares that too. Inline elements are left
/// out; so are paragraphs and list wrappers, which change as lists join or split, and
/// footnotes.
fn outline(source: &str, keep: impl Fn(usize, usize) -> bool) -> Vec<Element> {
    let html = render_markdown(source).html;
    let lines = lines(source);
    let mut found: Vec<Element> = Vec::new();
    // Each open element's name, with its position in `found` when it is counted.
    let mut open: Vec<(&str, Option<usize>, bool)> = Vec::new();
    let mut rest = html.as_str();
    while !rest.is_empty() {
        let text_end = rest.find('<').unwrap_or(rest.len());
        if let Some((_, Some(pre), _)) = open.iter().rev().find(|(name, _, _)| *name == "pre") {
            found[*pre].2.push_str(&rest[..text_end]);
        }
        rest = &rest[text_end..];
        if rest.is_empty() {
            break;
        }
        let (tag, after) = rest.split_at(tag_end(rest));
        rest = after;
        if let Some(name) = tag.strip_prefix("</") {
            let name = name.trim_end_matches('>');
            if let Some(at) = open.iter().rposition(|(other, _, _)| *other == name) {
                open.truncate(at);
            }
            continue;
        }
        let name = tag[1..]
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .next()
            .unwrap_or("");
        let footnotes = open.last().is_some_and(|(_, _, footnotes)| *footnotes)
            || (name == "section" && tag.contains("footnotes"));
        let position = tag
            .split_once("data-sourcepos=\"")
            .and_then(|(_, value)| value.split('"').next())
            .and_then(|value| {
                let (start, end) = value.split_once('-')?;
                let line = |at: &str| at.split(':').next()?.parse::<usize>().ok();
                Some((line(start)?, line(end)?))
            });
        // A heading's level shifts when it is extracted under a new title.
        let kind = match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "h",
            name => name,
        };
        let block = matches!(
            kind,
            "h" | "li" | "pre" | "blockquote" | "div" | "table" | "tr" | "th" | "td" | "hr"
        );
        let counted = position.filter(|_| block && !footnotes);
        let index = counted.and_then(|(start, mut end)| {
            while end > start && lines.get(end - 1).is_none_or(|line| blank_line(line)) {
                end -= 1;
            }
            keep(start, end).then(|| {
                let depth = open.iter().filter(|(_, index, _)| index.is_some()).count();
                found.push((kind.to_string(), depth, String::new()));
                found.len() - 1
            })
        });
        let void = matches!(
            name,
            "br" | "hr" | "img" | "input" | "wbr" | "source" | "track"
        );
        if !void && !tag.ends_with("/>") {
            open.push((name, index, footnotes));
        }
    }
    found
}

/// The elements wholly on the lines that hold `range`'s text.
fn drawn_inside(source: &str, range: &Range<usize>) -> Vec<Element> {
    let span = line_span(source, range);
    outline(source, |start, end| {
        span.is_some_and(|(first, last)| start >= first && end <= last)
    })
}

/// The elements not wholly on the lines that hold `range`'s text.
fn drawn_outside(source: &str, range: &Range<usize>) -> Vec<Element> {
    let span = line_span(source, range);
    outline(source, |start, end| {
        !span.is_some_and(|(first, last)| start >= first && end <= last)
    })
}

/// Whether `after`, which is `before` with the bytes `cut` replaced by `inserted` bytes,
/// keeps the front matter and every block outside the replaced bytes: the same kind, task
/// state, anchor, parent and extent.
pub(super) fn keeps_blocks(before: &str, after: &str, cut: &Range<usize>, inserted: usize) -> bool {
    let old = analyze(before);
    let new = analyze(after);
    if old.frontmatter != new.frontmatter
        || drawn_outside(before, cut) != drawn_outside(after, &(cut.start..cut.start + inserted))
    {
        return false;
    }
    let old_blocks = outside(before, &old, cut);
    let new_blocks = outside(after, &new, &(cut.start..cut.start + inserted));
    if old_blocks.len() != new_blocks.len() {
        return false;
    }
    let shifted = |at: usize| at - cut.len() + inserted;
    old_blocks.iter().zip(&new_blocks).all(|(old, new)| {
        let Range { start, end } = extent(before, old);
        let start = if cut.contains(&start) {
            content_start(after, cut.start as u32)
        } else if start < cut.start {
            start
        } else {
            shifted(start)
        };
        let end = if end <= cut.start {
            end
        } else if end > cut.end {
            shifted(end)
        } else {
            content_end(after, cut.start + inserted)
        };
        let kept = extent(after, new);
        old.kind == new.kind
            && old.task_status == new.task_status
            && old.anchor == new.anchor
            && start == kept.start
            && end == kept.end
            && parent_among(&old_blocks, old).is_ok_and(|parent| {
                parent_among(&new_blocks, new).is_ok_and(|other| other == parent)
            })
    })
}

/// The blocks that lie wholly inside `range`, wrappers and footnotes aside.
fn inside<'a>(source: &str, analysis: &'a Analysis, range: &Range<usize>) -> Vec<&'a Block> {
    analysis
        .blocks
        .iter()
        .filter(|block| {
            !is_wrapper(block)
                && !in_footnote(analysis, block)
                && block.byte_start as usize >= range.start
                && extent(source, block).end <= range.end
        })
        .collect()
}

/// Whether the blocks of `source` inside `from` arrive in `destination` inside `to` with the
/// same kinds, task states, anchors and nesting among themselves, and hang from nothing but a
/// heading there. `anchor` is what the first of them must carry on arrival, when it is the
/// moved block itself.
pub(super) fn keeps_moved(
    source: &str,
    from: &Range<usize>,
    destination: &str,
    to: &Range<usize>,
    anchor: Option<&str>,
) -> bool {
    let old = analyze(source);
    let new = analyze(destination);
    let old_blocks = inside(source, &old, from);
    let new_blocks = inside(destination, &new, to);
    if old_blocks.len() != new_blocks.len()
        || drawn_inside(source, from) != drawn_inside(destination, to)
    {
        return false;
    }
    old_blocks
        .iter()
        .zip(&new_blocks)
        .enumerate()
        .all(|(position, (old, moved))| {
            let anchored = match anchor.filter(|_| position == 0) {
                Some(anchor) => {
                    moved.anchor.as_deref() == Some(anchor)
                        && moved.anchor_status == Some(AnchorStatus::Primary)
                }
                None => moved.anchor == old.anchor,
            };
            let nested = match parent_among(&old_blocks, old) {
                Ok(Some(parent)) => parent_among(&new_blocks, moved) == Ok(Some(parent)),
                // A top block of the move: it must not end up inside a block already there.
                _ => moved.parent_ordinal.is_none_or(|parent| {
                    new.blocks.get(parent as usize).is_some_and(|parent| {
                        parent.kind == "heading"
                            && !new_blocks.iter().any(|b| b.ordinal == parent.ordinal)
                    })
                }),
            };
            anchored && old.kind == moved.kind && old.task_status == moved.task_status && nested
        })
}
