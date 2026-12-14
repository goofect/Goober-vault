//! Live parse for open editor sessions (roadmap 7.2, D44). A `LiveDoc` holds the exact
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
    /// same or a higher level, or the end of the note). Headings embed as sections (7.3).
    pub heading_level: Option<u8>,
    pub section_to: Option<u32>,
    /// A task's status character.
    pub task_status: Option<String>,
}

/// The blocks of one live revision.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LiveParse {
    /// The session revision these ranges belong to. Older answers are stale.
    pub revision: u32,
    pub blocks: Vec<LiveBlock>,
    /// Editor offsets of fenced `view` block lines, in the core's ordinal order.
    pub view_blocks: Vec<u32>,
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
        // A section runs to the next top-level heading of the same or a higher level.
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
            blocks[index].section_to = Some(section_to);
        }
        LiveParse {
            revision: self.revision,
            blocks,
            view_blocks,
        }
    }

    /// The editor position of a source byte. Comrak's ranges can end inside a CRLF pair
    /// or (with a BOM) before the text starts; those snap to the nearest editor position.
    /// The editor position (UTF-16, LF line breaks) of a source byte offset.
    pub fn editor_offset(&self, byte: usize) -> u32 {
        self.editor_position(byte)
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(from: u32, to: u32, insert: &str) -> SourceEdit {
        SourceEdit {
            from,
            to,
            insert: insert.into(),
        }
    }

    fn block<'a>(parse: &'a LiveParse, kind: &str, n: usize) -> &'a LiveBlock {
        parse
            .blocks
            .iter()
            .filter(|b| b.kind == kind)
            .nth(n)
            .unwrap()
    }

    #[test]
    fn blocks_are_in_editor_coordinates_with_anchors_and_sections() {
        let text =
            "# Alpha\n\nIntro text.\n\n## Entry\n\n- [ ] item ^b1\n- [x] done\n\n# Topic\n\nEnd.\n";
        let doc = LiveDoc::new(text, 1).unwrap();
        let parse = doc.parse();
        assert_eq!(parse.revision, 1);
        let alpha = block(&parse, "heading", 0);
        assert_eq!((alpha.from, alpha.heading_level), (0, Some(1)));
        let topic = block(&parse, "heading", 2);
        assert_eq!(alpha.section_to, Some(topic.from));
        let entry = block(&parse, "heading", 1);
        assert_eq!(entry.heading_level, Some(2));
        assert_eq!(entry.heading_path.as_deref(), Some("Alpha#Entry"));
        assert_eq!(entry.section_to, Some(topic.from));
        assert_eq!(topic.section_to, Some(text.len() as u32));
        let task = parse
            .blocks
            .iter()
            .find(|b| b.anchor.as_deref() == Some("b1"))
            .unwrap();
        assert_eq!(
            &text[task.from as usize..task.to as usize],
            "- [ ] item ^b1"
        );
        assert_eq!(task.task_status.as_deref(), Some(" "));
        assert!(task.parent.is_some());
    }

    #[test]
    fn live_parse_exposes_core_view_ordinals_when_front_matter_terminators_differ() {
        let source = "---\nitem: value\n\n  ```view\nignored\n  ```\n...\n```view\nitem\n```\n";
        let parse = LiveDoc::new(source, 1).unwrap().parse();
        assert_eq!(
            parse.view_blocks,
            [
                source.find("  ```view").unwrap() as u32,
                source.rfind("```view").unwrap() as u32
            ]
        );
    }

    #[test]
    fn crlf_bom_and_wide_characters_map_to_editor_positions() {
        // Editor text: "é 😀\n\nItem ^a1\n" (no BOM, LF); the file has a BOM and CRLF.
        let text = "\u{feff}é 😀\r\n\r\nItem ^a1\r\n";
        let doc = LiveDoc::new(text, 1).unwrap();
        let parse = doc.parse();
        let item = parse
            .blocks
            .iter()
            .find(|b| b.anchor.as_deref() == Some("a1"))
            .unwrap();
        let editor: Vec<u16> = "é 😀\n\nItem ^a1\n".encode_utf16().collect();
        assert_eq!(
            String::from_utf16(&editor[item.from as usize..item.to as usize]).unwrap(),
            "Item ^a1"
        );
    }

    #[test]
    fn large_note_edits_reparse_with_current_revision_and_anchor_ranges() {
        let body = std::iter::repeat_n("item", 10_000)
            .collect::<Vec<_>>()
            .join(" ");
        let source = format!("# Topic\n\n{body}\n\nEntry ^entry\n");
        let mut doc = LiveDoc::new(&source, 1).unwrap();
        let entry = source.find("Entry").unwrap() as u32;

        doc.apply(&[vec![edit(entry, entry, "updated ")]], 2)
            .unwrap();

        assert_eq!(doc.revision(), 2);
        assert!(doc.source().ends_with("updated Entry ^entry\n"));
        let parse = doc.parse();
        assert_eq!(parse.revision, 2);
        let block = parse
            .blocks
            .iter()
            .find(|block| block.anchor.as_deref() == Some("entry"))
            .unwrap();
        assert!(block.to as usize <= doc.map.editor_utf16_len());
        let editor_text = doc.map.editor_text();
        assert_eq!(
            &editor_text[block.from as usize..block.to as usize],
            "updated Entry ^entry"
        );
    }

    #[test]
    fn batches_apply_to_exact_bytes_and_stale_revisions_are_refused() {
        let mut doc = LiveDoc::new("Alpha\r\n\r\nEntry ^e1\r\n", 1).unwrap();
        // Two transactions: insert a paragraph, then edit inside the anchored block.
        doc.apply(
            &[vec![edit(6, 6, "\nNew\n")], vec![edit(12, 17, "Item")]],
            2,
        )
        .unwrap();
        assert_eq!(doc.source(), "Alpha\r\n\r\nNew\r\n\r\nItem ^e1\r\n");
        assert_eq!(doc.parse().revision, 2);
        assert_eq!(
            doc.apply(&[vec![edit(0, 0, "x")]], 2),
            Err(LiveError::StaleRevision { current: 2, got: 2 })
        );
        // A failing batch leaves the document as it was.
        assert!(doc.apply(&[vec![edit(0, 999, "")]], 3).is_err());
        assert_eq!(doc.source(), "Alpha\r\n\r\nNew\r\n\r\nItem ^e1\r\n");
        assert_eq!(doc.revision(), 2);
    }

    #[test]
    fn random_edits_keep_the_live_text_equal_to_the_editor_text() {
        // A CRLF file: the editor model is LF; the live source must stay CRLF throughout.
        let mut doc = LiveDoc::new("# Alpha\r\n\r\n- item ^a\r\n\r\nText é😀\r\n", 1).unwrap();
        let mut model: Vec<u16> = "# Alpha\n\n- item ^a\n\nText é😀\n"
            .encode_utf16()
            .collect();
        let mut seed = 17u64;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n.max(1)
        };
        let inserts = ["x", "\n", "- ", "# ", "^b ", "\n\n", "", "ü"];
        let mut revision = 1;
        while revision < 300 {
            let len = model.len() as u64;
            let from = next(len + 1) as usize;
            let to = (from + next(3) as usize).min(model.len());
            let text = String::from_utf16_lossy(&model);
            // Skip edits that would cut a surrogate pair; the editor never makes them.
            if String::from_utf16(&model[..from]).is_err()
                || String::from_utf16(&model[to..]).is_err()
            {
                continue;
            }
            let insert = inserts[next(inserts.len() as u64) as usize];
            revision += 1;
            doc.apply(&[vec![edit(from as u32, to as u32, insert)]], revision)
                .unwrap();
            model.splice(from..to, insert.encode_utf16());
            assert_eq!(
                doc.map.editor_text(),
                String::from_utf16(&model).unwrap(),
                "after {text:?}"
            );
            assert!(
                !doc.source().replace("\r\n", "").contains('\n'),
                "line endings stay CRLF"
            );
            let parse = doc.parse();
            assert!(
                parse
                    .blocks
                    .iter()
                    .all(|b| b.from <= b.to && b.to as usize <= model.len())
            );
        }
    }
}
