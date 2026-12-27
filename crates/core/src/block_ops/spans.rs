//! Finding the block a move names and the bytes it occupies, and putting it elsewhere.

use std::ops::Range;

use crate::catalog::Catalog;
use crate::markdown::{Analysis, Block, analyze};
use crate::source_offset::{LineTerminator, SourceOffsetMap};
use crate::{Error, Result};

use super::{BlockMoveDestination, BlockMovePosition, SelectedBlock, structure};

pub(super) fn hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

pub(super) fn line_table(source: &str) -> Vec<(usize, usize, usize)> {
    let bytes = source.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at < bytes.len() {
        let ending = match bytes[at] {
            b'\n' => 1,
            b'\r' if bytes.get(at + 1) == Some(&b'\n') => 2,
            b'\r' => 1,
            _ => 0,
        };
        if ending == 0 {
            at += 1;
            continue;
        }
        lines.push((start, at, at + ending));
        at += ending;
        start = at;
    }
    lines.push((start, source.len(), source.len()));
    lines
}

pub(super) fn select_block(
    path: &str,
    source: &str,
    catalog: &Catalog,
    block_id: &str,
) -> Result<SelectedBlock> {
    let analysis = analyze(source);
    let fingerprints = catalog.fingerprints(path, source, &analysis);
    let ids = catalog.identities_or_provisional(&fingerprints, source)?;
    let wanted = catalog.resolve_handle(block_id)?;
    let mut found = None;
    for (ordinal, id) in ids.iter().enumerate() {
        if catalog.resolve_identity(id)? == wanted {
            if found.is_some() {
                return Err(Error::BlockAmbiguous(
                    "the selected block identity is ambiguous in this note".into(),
                ));
            }
            found = Some(ordinal);
        }
    }
    let ordinal = found.ok_or_else(|| {
        Error::BlockGone("the selected block is no longer present in this revision".into())
    })?;
    Ok(SelectedBlock {
        analysis,
        fingerprints,
        ids,
        ordinal,
    })
}

/// Ordinals of the blocks nested inside `root`, in document order.
pub(super) fn descendants(analysis: &Analysis, root: usize) -> Vec<usize> {
    let mut inside = vec![false; analysis.blocks.len()];
    let mut found = Vec::new();
    for (ordinal, block) in analysis.blocks.iter().enumerate() {
        if let Some(parent) = block.parent_ordinal
            && (parent as usize == root || inside.get(parent as usize) == Some(&true))
        {
            inside[ordinal] = true;
            found.push(ordinal);
        }
    }
    found
}

pub(super) fn block_span(
    source: &str,
    block: &Block,
    include_standalone_anchor: bool,
) -> Result<Range<usize>> {
    let lines = line_table(source);
    let last_index = (block.line_end as usize)
        .checked_sub(1)
        .ok_or_else(|| Error::UnsafePatch("block end line is outside the source".into()))?;
    let last = lines
        .get(last_index)
        .ok_or_else(|| Error::UnsafePatch("block end line is outside the source".into()))?;
    let mut end = last.2;
    if include_standalone_anchor && let Some(anchor) = block.anchor.as_deref() {
        let mut index = last_index + 1;
        while let Some((start, line_end, after)) = lines.get(index).copied() {
            let text = source.get(start..line_end).unwrap_or("").trim();
            if text.is_empty() {
                index += 1;
                continue;
            }
            if text.eq_ignore_ascii_case(&format!("^{anchor}")) {
                end = after;
            }
            break;
        }
    }
    let start = structure::line_start(source, block).unwrap_or(block.byte_start as usize);
    Ok(start..end)
}

/// Refuses a block that cannot be cut out as whole lines.
pub(super) fn require_own_line(source: &str, block: &Block) -> Result<()> {
    structure::line_start(source, block)
        .map(|_| ())
        .ok_or_else(|| {
            Error::UnsafePatch(
                "the block starts on the same line as the block around it; give it its own line"
                    .into(),
            )
        })
}

/// Refuses an edit that would change a block outside the replaced bytes.
pub(super) fn require_kept_blocks(
    note: &str,
    before: &str,
    after: &str,
    cut: &Range<usize>,
    inserted: usize,
) -> Result<()> {
    if structure::keeps_blocks(before, after, cut, inserted) {
        return Ok(());
    }
    Err(Error::UnsafePatch(format!(
        "this would change the kind or nesting of another block in '{note}'; nothing was written"
    )))
}

/// Refuses a plan whose moved blocks would not arrive as they were, for instance inside a
/// code block or comment the destination leaves open.
pub(super) fn require_arrival(
    note: &str,
    source: &str,
    from: &Range<usize>,
    destination: &str,
    to: &Range<usize>,
    anchor: Option<&str>,
) -> Result<()> {
    if structure::keeps_moved(source, from, destination, to, anchor) {
        return Ok(());
    }
    Err(Error::UnsafePatch(format!(
        "the block would not arrive in '{note}' as it is, so nothing was written; a code block \
         or comment left open there, or a block that cannot take an anchor, causes this"
    )))
}

/// The bytes to delete when a block leaves a note: its span, plus the blank lines that
/// followed it when it was set off by a blank line (or began the note), so a move leaves
/// one blank line between its neighbours and not two.
pub(super) fn removal_range(source: &str, span: &Range<usize>) -> Range<usize> {
    let lines = line_table(source);
    let Some(index) = lines.iter().position(|(start, _, _)| *start == span.start) else {
        return span.clone();
    };
    let blank = |(start, end, _): &(usize, usize, usize)| source[*start..*end].trim().is_empty();
    if index != 0 && !blank(&lines[index - 1]) {
        return span.clone();
    }
    let mut end = span.end;
    for line in lines.iter().filter(|(start, _, _)| *start >= span.end) {
        if !blank(line) || line.2 == line.0 {
            break;
        }
        end = line.2;
    }
    let mut start = span.start;
    if end >= source.len() {
        // The last block of the note: take the blank lines that set it off as well, so the
        // note does not end in a stray blank line.
        for line in lines[..index].iter().rev() {
            if !blank(line) {
                break;
            }
            start = line.0;
        }
    }
    start..end
}

pub(super) fn line_ending_text(map: &SourceOffsetMap) -> &'static str {
    match map.dominant_terminator() {
        LineTerminator::Lf => "\n",
        LineTerminator::CrLf => "\r\n",
        LineTerminator::Cr => "\r",
    }
}

pub(super) fn block_fragment(
    source: &str,
    span: Range<usize>,
    analysis: &Analysis,
    block: &Block,
    anchor: &str,
    newline: &str,
) -> Result<String> {
    let span_start = span.start;
    let mut fragment = source
        .get(span)
        .ok_or_else(|| Error::UnsafePatch("block source range is invalid".into()))?
        .trim_end_matches(['\r', '\n'])
        .to_string();
    let prefix = structure::container_prefix(source, block);
    if block.anchor.is_some() {
        return Ok(structure::dedent(&fragment, prefix));
    }
    match block.kind {
        "paragraph" | "list_item" => {
            // On the item's own last line, not on a nested item's line inside the fragment.
            let line = crate::metadata::anchor_line(source, analysis, block) as usize;
            let at = line_table(source)
                .get(line.saturating_sub(1))
                .map(|(_, end, _)| end.saturating_sub(span_start))
                .filter(|at| *at <= fragment.len() && fragment.is_char_boundary(*at))
                .unwrap_or(fragment.len());
            fragment.insert_str(at, &format!(" ^{anchor}"));
        }
        "quote" | "callout" | "table" | "code" => {
            fragment.push_str(&format!("{newline}{newline}^{anchor}"));
        }
        "heading" => {
            return Err(Error::BlockNotPortable(
                "headings cannot be moved as portable blocks".into(),
            ));
        }
        kind => {
            return Err(Error::BlockNotPortable(format!(
                "blocks of kind '{kind}' cannot be moved"
            )));
        }
    }
    Ok(structure::dedent(&fragment, prefix))
}

pub(super) fn line_break_count_at_end(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut index = bytes.len();
    let mut count = 0;
    while index > 0 {
        if bytes[index - 1] == b'\n' {
            count += 1;
            index -= 1;
            if index > 0 && bytes[index - 1] == b'\r' {
                index -= 1;
            }
        } else if bytes[index - 1] == b'\r' {
            count += 1;
            index -= 1;
        } else {
            break;
        }
    }
    count
}

pub(super) fn line_break_count_at_start(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut count = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                count += 1;
                index += 1;
            }
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => {
                count += 1;
                index += 2;
            }
            b'\r' => {
                count += 1;
                index += 1;
            }
            _ => break,
        }
    }
    count
}

pub(super) fn insert_block_text(
    source: &str,
    at: usize,
    fragment: &str,
    newline: &str,
) -> Result<String> {
    let before = source
        .get(..at)
        .ok_or_else(|| Error::UnsafePatch("destination insertion point is invalid".into()))?;
    let after = source
        .get(at..)
        .ok_or_else(|| Error::UnsafePatch("destination insertion point is invalid".into()))?;
    let body = before.trim_matches('\u{feff}');
    let prefix = if body.is_empty() {
        "".to_string()
    } else {
        match line_break_count_at_end(before) {
            0 => format!("{newline}{newline}"),
            1 => newline.to_string(),
            _ => String::new(),
        }
    };
    let suffix = if after.is_empty() {
        // A note that ended with a line break keeps ending with one; an empty note gets one.
        if body.is_empty() || line_break_count_at_end(before) > 0 {
            newline.to_string()
        } else {
            String::new()
        }
    } else {
        match line_break_count_at_start(after) {
            0 => format!("{newline}{newline}"),
            1 => newline.to_string(),
            _ => String::new(),
        }
    };
    let inserted = format!("{prefix}{fragment}{suffix}");
    let offsets = SourceOffsetMap::new(source.as_bytes())
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    offsets
        .apply_source_edit(at..at, &inserted)
        .map_err(|error| Error::UnsafePatch(error.to_string()))
}

pub(super) fn note_block_insertion(
    source: &str,
    analysis: &Analysis,
    catalog: &Catalog,
    destination: &BlockMoveDestination,
) -> Result<usize> {
    match &destination.position {
        BlockMovePosition::EndOfNote => Ok(source.len()),
        BlockMovePosition::After(reference) => {
            if reference.note != destination.note {
                return Err(Error::UnsafePatch(
                    "the after-block target must be in the destination note".into(),
                ));
            }
            let selected = select_block(&destination.note, source, catalog, &reference.block_id)?;
            let block = &selected.analysis.blocks[selected.ordinal];
            Ok(block_span(source, block, true)?.end)
        }
        BlockMovePosition::UnderHeading(path) => {
            let matches = analysis
                .blocks
                .iter()
                .enumerate()
                .filter(|(_, block)| {
                    block.kind == "heading" && block.heading_path.as_deref() == Some(path)
                })
                .collect::<Vec<_>>();
            let [(ordinal, heading)] = matches.as_slice() else {
                return Err(Error::UnsafePatch(if matches.is_empty() {
                    "destination heading was not found".into()
                } else {
                    "destination heading path is ambiguous".into()
                }));
            };
            let lines = line_table(source);
            let level = source
                .get(
                    lines[heading.line_start as usize - 1].0
                        ..lines[heading.line_start as usize - 1].1,
                )
                .unwrap_or("")
                .trim_start()
                .chars()
                .take_while(|ch| *ch == '#')
                .count();
            // The section ends at the next page line, if that comes first (REQ-WRK-60).
            let page = analysis
                .page_breaks
                .iter()
                .map(|page| page.byte_start as usize)
                .find(|&start| start > heading.byte_start as usize)
                .unwrap_or(source.len());
            for block in analysis.blocks.iter().skip(ordinal + 1) {
                if block.kind == "heading" {
                    let line = &lines[block.line_start as usize - 1];
                    let other_level = source
                        .get(line.0..line.1)
                        .unwrap_or("")
                        .trim_start()
                        .chars()
                        .take_while(|ch| *ch == '#')
                        .count();
                    if other_level <= level {
                        return Ok(line.0.min(page));
                    }
                }
            }
            Ok(page)
        }
    }
}
