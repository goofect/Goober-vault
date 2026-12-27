//! Live parse for open editor sessions (REQ-EDT-10). A `LiveDoc` holds the exact
//! source text of one open note as the editor changes it: editor batches arrive in
//! CodeMirror's LF-normalized UTF-16 coordinates and are applied to the exact bytes
//! through `SourceOffsetMap`, so line endings and a BOM are kept. Each parse runs Comrak
//! over the whole note (full reparse is the reference, D44) and returns block ranges in
//! editor coordinates, tagged with the session revision so the UI can drop stale ones.
//! The SQLite index is never touched: it stays derived from saved files.

use std::collections::HashMap;

use serde::Serialize;
use ts_rs::TS;

use crate::markdown::{Block, analyze};
use crate::source_offset::{OffsetMapError, SourceEdit, SourceOffsetMap};

/// One block of the live parse, in editor coordinates (UTF-16, LF line breaks).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LiveBlock {
    pub ordinal: u32,
    pub kind: String,
    /// The enclosing block's ordinal: a list item's list, a nested item's parent item, or
    /// for a top-level block the heading whose section holds it.
    pub parent: Option<u32>,
    pub from: u32,
    pub to: u32,
    /// The block's portable anchor (`^id`), as written.
    pub anchor: Option<String>,
    /// Generated heading path from the current parse, used only to re-resolve a heading
    /// slice after edits. It is a location hint, not a durable identity.
    pub heading_path: Option<String>,
    /// For headings: the level (1–6) and where its section ends (the next heading of the
    /// same or a higher level, or the end of the note). Headings embed as sections (REQ-EDT-12).
    pub heading_level: Option<u8>,
    pub section_to: Option<u32>,
    /// A task's status character.
    pub task_status: Option<String>,
}

/// One page of the note, in editor coordinates (REQ-WRK-60).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LivePage {
    pub name: String,
    /// The start of its page line, of the text after it, and of the next page or the end.
    pub from: u32,
    pub body: u32,
    pub to: u32,
}

/// The blocks of one live revision.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LiveParse {
    /// The session revision these ranges belong to. Older answers are stale.
    pub revision: u32,
    pub blocks: Vec<LiveBlock>,
    /// Editor offsets of fenced `view` block lines, in the core's ordinal order.
    pub view_blocks: Vec<u32>,
    pub pages: Vec<LivePage>,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum LiveError {
    #[error("the live document cannot be read as UTF-8 text: {0}")]
    Offsets(#[from] OffsetMapError),
    #[error("live revision {got} is not newer than {current}")]
    StaleRevision { current: u32, got: u32 },
}

/// The live text of one open note session.
#[derive(Debug, Clone)]
pub struct LiveDoc {
    map: SourceOffsetMap,
    revision: u32,
    block_identity_ranges: HashMap<String, (u32, u32)>,
}

impl LiveDoc {
    /// Starts from the exact source of the note (as read from disk, or a restored draft).
    pub fn new(source: &str, revision: u32) -> Result<Self, LiveError> {
        Ok(Self {
            map: SourceOffsetMap::new(source.as_bytes())?,
            revision,
            block_identity_ranges: HashMap::new(),
        })
    }

    pub fn revision(&self) -> u32 {
        self.revision
    }

    /// The exact source, line endings and BOM as in the file.
    pub fn source(&self) -> &str {
        self.map.source_text()
    }

    pub(crate) fn block_identity_range(&self, identity: &str) -> Option<(u32, u32)> {
        self.block_identity_ranges.get(identity).copied()
    }

    pub(crate) fn bind_block_identity(&mut self, identity: String, from: u32, to: u32) {
        self.block_identity_ranges.insert(identity, (from, to));
    }

    /// Applies the editor's coalesced batches, in order, and moves to `revision`. Each
    /// batch is one transaction's changes, in the coordinates of the document before it.
    /// A revision that is not newer is refused, so a late or repeated feed cannot apply
    /// twice. Nothing changes when any batch fails.
    pub fn apply(&mut self, batches: &[Vec<SourceEdit>], revision: u32) -> Result<(), LiveError> {
        if revision <= self.revision {
            return Err(LiveError::StaleRevision {
                current: self.revision,
                got: revision,
            });
        }
        let mut map = self.map.clone();
        let mut block_identity_ranges = self.block_identity_ranges.clone();
        for batch in batches.iter().filter(|batch| !batch.is_empty()) {
            let next = map.apply_editor_edits(batch)?;
            for (from, to) in block_identity_ranges.values_mut() {
                *from = map_editor_position(*from, batch, false);
                *to = map_editor_position(*to, batch, true);
            }
            map = SourceOffsetMap::new(next.as_bytes())?;
        }
        self.map = map;
        self.block_identity_ranges = block_identity_ranges;
        self.revision = revision;
        Ok(())
    }

    /// Parses the whole note with Comrak and returns its blocks in editor coordinates.
    pub fn parse(&self) -> LiveParse {
        let source = self.map.source_text();
        let analysis = analyze(source);
        let view_blocks =
            crate::markdown::fenced_code_blocks(source, crate::view_block::VIEW_FENCE_INFO)
                .into_iter()
                .map(|block| {
                    let start = block.byte_start as usize;
                    let line_start = source[..start].rfind('\n').map_or(0, |newline| newline + 1);
                    self.editor_position(line_start)
                })
                .collect();
        let end = self.map.editor_utf16_len() as u32;
        let mut blocks = analysis
            .blocks
            .iter()
            .map(|block| LiveBlock {
                ordinal: block.ordinal,
                kind: block.kind.to_string(),
                parent: block.parent_ordinal,
                from: self.editor_position(block.byte_start as usize),
                to: self.editor_position(block.byte_end as usize),
                anchor: block.anchor.clone(),
                heading_path: block.heading_path.clone(),
                heading_level: (block.kind == "heading").then(|| heading_level(source, block)),
                section_to: None,
                task_status: block.task_status.map(String::from),
            })
            .collect::<Vec<_>>();
        let mut pages = analysis
            .page_breaks
            .iter()
            .map(|page| LivePage {
                name: page.name.clone(),
                from: self.editor_position(page.byte_start as usize),
                body: self.editor_position(page.byte_end as usize),
                to: end,
            })
            .collect::<Vec<_>>();
        for next in 1..pages.len() {
            pages[next - 1].to = pages[next].from;
        }
        // A section runs to the next top-level heading of the same or a higher level, and
        // never past a page line.
        // Headings inside a quote or list do not start sections: their parent is not a
        // heading (a heading's parent is the heading whose section holds it).
        let is_heading = |ordinal: Option<u32>| {
            ordinal.is_none_or(|ordinal| {
                blocks
                    .iter()
                    .any(|b| b.ordinal == ordinal && b.heading_level.is_some())
            })
        };
        let headings = blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| block.heading_level.is_some() && is_heading(block.parent))
            .map(|(index, block)| (index, block.from, block.heading_level.unwrap()))
            .collect::<Vec<_>>();
        for (position, &(index, _, level)) in headings.iter().enumerate() {
            let section_to = headings[position + 1..]
                .iter()
                .find(|(_, _, next)| *next <= level)
                .map(|&(_, from, _)| from)
                .unwrap_or(end);
            let start = blocks[index].from;
            let section_to = pages
                .iter()
                .map(|page| page.from)
                .find(|&from| from > start)
                .map_or(section_to, |from| from.min(section_to));
            blocks[index].section_to = Some(section_to);
        }
        LiveParse {
            revision: self.revision,
            blocks,
            view_blocks,
            pages,
        }
    }

    /// The editor position (UTF-16, LF line breaks) of a source byte. Comrak's ranges can end
    /// inside a CRLF pair or (with a BOM) before the text starts; those snap to the nearest
    /// editor position.
    fn editor_position(&self, byte: usize) -> u32 {
        let mut byte = byte.min(self.map.source_text().len());
        loop {
            match self.map.editor_utf16_from_source_byte(byte) {
                Ok(position) => return position as u32,
                Err(OffsetMapError::InsideBom) => return 0,
                Err(_) if byte > 0 => byte -= 1,
                Err(_) => return 0,
            }
        }
    }
}

fn map_editor_position(position: u32, edits: &[SourceEdit], associate_after: bool) -> u32 {
    let position = i64::from(position);
    let mut delta = 0i64;
    for edit in edits {
        let from = i64::from(edit.from);
        let to = i64::from(edit.to);
        if position < from {
            break;
        }
        let inserted = edit.insert.encode_utf16().count() as i64;
        if position > to {
            delta += inserted - (to - from);
            continue;
        }
        return (from + delta + if associate_after { inserted } else { 0 }) as u32;
    }
    (position + delta) as u32
}

/// An ATX heading's `#` count, or a setext heading's underline (`=` is 1, `-` is 2).
fn heading_level(source: &str, block: &Block) -> u8 {
    let text = &source[block.byte_start as usize..(block.byte_end as usize).min(source.len())];
    let hashes = text.trim_start().bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        return hashes as u8;
    }
    let underline = text.trim_end().lines().last().unwrap_or("").trim();
    if underline.starts_with('=') { 1 } else { 2 }
}

// Lives here rather than in `error.rs`, so the crate-wide error type does not depend on
// the live editor layer.
impl From<LiveError> for crate::Error {
    fn from(error: LiveError) -> Self {
        match error {
            LiveError::StaleRevision { .. } => crate::Error::LiveStale(error.to_string()),
            LiveError::Offsets(_) => crate::Error::Live(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests;
