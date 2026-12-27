//! Pages of a note (REQ-WRK-60). A page starts at a line `<!-- page: Name -->` at the top
//! level of the note, which other Markdown readers hide. Text above the first such line
//! belongs to every page.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::analyze;
use crate::error::{Error, Result};
use crate::source_offset::{SourceEdit, SourceOffsetMap};

/// The most characters a page's name may have.
pub const PAGE_NAME_MAX_CHARS: usize = 100;

/// One page line of a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PageBreak {
    pub name: String,
    /// The start of its line, and the start of the line after it.
    pub byte_start: u32,
    pub byte_end: u32,
}

/// The name on a page line, given the first line of a top-level HTML block.
pub(super) fn page_break_name(line: &str) -> Option<&str> {
    let line = line.trim_start_matches('\u{feff}').trim_end();
    let name = line
        .trim_start_matches(' ')
        .strip_prefix("<!-- page: ")?
        .strip_suffix(" -->")?
        .trim();
    valid_page_name(name).then_some(name)
}

/// A name that fits on its line and cannot end the comment that holds it.
pub fn valid_page_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && name.chars().count() <= PAGE_NAME_MAX_CHARS
        && !name.chars().any(char::is_control)
        && !name.contains("-->")
        && !name.contains("--!>")
}

/// Two spellings of one page name.
pub fn same_page_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// One change to the pages of a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PageOp {
    /// A new page before the line at editor position `at`, taking the text from there to
    /// the next page. Without a position, an empty page at the end.
    Add {
        name: String,
        at: Option<u32>,
    },
    Rename {
        index: u32,
        name: String,
    },
    /// Puts page `index` where page `to` is.
    Move {
        index: u32,
        to: u32,
    },
    /// Removes a page line and keeps its text, which joins what is above.
    Join {
        index: u32,
    },
    /// Removes a page and its text.
    Delete {
        index: u32,
    },
}

struct Page {
    name: String,
    /// Byte offsets of its line, the text after it, and where the next page starts.
    start: usize,
    body: usize,
    end: usize,
}

fn pages_of(text: &str) -> Vec<Page> {
    let breaks = analyze(text).page_breaks;
    let ends = breaks
        .iter()
        .skip(1)
        .map(|next| next.byte_start as usize)
        .chain([text.len()])
        .collect::<Vec<_>>();
    breaks
        .into_iter()
        .zip(ends)
        .map(|(page, end)| Page {
            name: page.name,
            start: page.byte_start as usize,
            body: page.byte_end as usize,
            end,
        })
        .collect()
}

fn refused(message: &str) -> Error {
    Error::InvalidQuery(message.into())
}

/// The end of the front matter, or 0: no page starts above it.
fn front_matter_end(text: &str) -> usize {
    let mut lines = text.split_inclusive('\n');
    if lines.next().map(str::trim_end) != Some("---") {
        return 0;
    }
    let mut at = text.find('\n').map_or(text.len(), |newline| newline + 1);
    for line in lines {
        at += line.len();
        if line.trim_end() == "---" {
            return at;
        }
    }
    0
}

/// A page line to put at `at`, with a blank line on each side of it.
fn page_line(text: &str, at: usize, name: &str) -> String {
    let (above, below) = text.split_at(at);
    let lead = if above.is_empty() || above.ends_with("\n\n") {
        ""
    } else if above.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    let trail = if below.starts_with('\n') { "" } else { "\n" };
    format!("{lead}<!-- page: {name} -->\n{trail}")
}

/// The edits for one change to a note's pages, on the editor's text (LF line breaks), in
/// editor coordinates. A change the text would not take as meant is refused.
pub fn edit_pages(text: &str, op: &PageOp) -> Result<Vec<SourceEdit>> {
    let pages = pages_of(text);
    let mut names = pages
        .iter()
        .map(|page| page.name.clone())
        .collect::<Vec<_>>();
    let page = |index: u32| {
        pages
            .get(index as usize)
            .ok_or_else(|| Error::StalePlan("the note's pages changed; try again".into()))
    };
    let new_name = |name: &str, except: Option<usize>| {
        if !valid_page_name(name) {
            return Err(refused(
                "A page name is one line of up to 100 characters, without \"-->\".",
            ));
        }
        let taken = pages
            .iter()
            .enumerate()
            .any(|(i, page)| Some(i) != except && same_page_name(&page.name, name));
        if taken {
            return Err(refused("This note already has a page with that name."));
        }
        Ok(())
    };

    // The byte range to replace, and what to put there.
    let (from, to, insert) = match op {
        PageOp::Add { name, at } => {
            new_name(name, None)?;
            let at = match at {
                Some(position) => {
                    let map = SourceOffsetMap::new(text.as_bytes())
                        .map_err(|error| Error::InvalidQuery(error.to_string()))?;
                    let byte = map
                        .source_byte_from_editor_utf16(*position as usize)
                        .map_err(|error| Error::InvalidQuery(error.to_string()))?;
                    let line = text[..byte].rfind('\n').map_or(0, |newline| newline + 1);
                    line.max(front_matter_end(text))
                }
                None => text.len(),
            };
            let index = pages.iter().filter(|page| page.start < at).count();
            names.insert(index, name.clone());
            (at, at, page_line(text, at, name))
        }
        PageOp::Rename { index, name } => {
            let renamed = page(*index)?;
            new_name(name, Some(*index as usize))?;
            names[*index as usize] = name.clone();
            let line_end = text[renamed.start..renamed.body]
                .trim_end_matches('\n')
                .len();
            (
                renamed.start,
                renamed.start + line_end,
                format!("<!-- page: {name} -->"),
            )
        }
        PageOp::Move { index, to } => {
            page(*index)?;
            page(*to)?;
            let (index, to) = (*index as usize, *to as usize);
            let (first, last) = (index.min(to), index.max(to));
            let mut order = (first..=last).collect::<Vec<_>>();
            if index < to {
                order.rotate_left(1);
            } else {
                order.rotate_right(1);
            }
            let moved = names.remove(index);
            names.insert(to, moved);
            let at_end = pages[last].end == text.len();
            let mut insert = order
                .iter()
                .map(|&i| text[pages[i].start..pages[i].end].trim_end_matches('\n'))
                .collect::<Vec<_>>()
                .join("\n\n");
            insert.push_str(if at_end { "\n" } else { "\n\n" });
            (pages[first].start, pages[last].end, insert)
        }
        PageOp::Join { index } => {
            let joined = page(*index)?;
            names.remove(*index as usize);
            let blank = usize::from(text[joined.body..].starts_with('\n'));
            (joined.start, joined.body + blank, String::new())
        }
        PageOp::Delete { index } => {
            let deleted = page(*index)?;
            names.remove(*index as usize);
            (deleted.start, deleted.end, String::new())
        }
    };

    // A page line inside a code block, a list or a quote would not be read as one.
    let result = [&text[..from], &insert, &text[to..]].concat();
    if pages_of(&result)
        .into_iter()
        .map(|page| page.name)
        .ne(names.iter().cloned())
    {
        return Err(refused(
            "A page cannot start inside a code block, a list, a quote or a comment.",
        ));
    }
    let map = SourceOffsetMap::new(text.as_bytes())
        .map_err(|error| Error::InvalidQuery(error.to_string()))?;
    let position = |byte: usize| {
        map.editor_utf16_from_source_byte(byte)
            .map(|position| position as u32)
            .map_err(|error| Error::InvalidQuery(error.to_string()))
    };
    Ok(vec![SourceEdit {
        from: position(from)?,
        to: position(to)?,
        insert,
    }])
}

#[cfg(test)]
mod tests;
