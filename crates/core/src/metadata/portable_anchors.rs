//! Portable ^anchors: choosing, recognizing and recovering them.

use super::*;

pub(crate) fn unique_portable_anchor(
    fingerprint: &BlockFingerprint,
    analysis: &Analysis,
    target_ordinal: usize,
) -> Result<String> {
    let last_collision = analysis.blocks.len().min(u32::MAX as usize) as u32;
    for collision in 0..=last_collision {
        let candidate = portable_anchor(fingerprint, collision)?;
        if analysis.blocks.iter().enumerate().all(|(ordinal, block)| {
            ordinal == target_ordinal
                || block
                    .anchor
                    .as_deref()
                    .is_none_or(|anchor| !anchor.eq_ignore_ascii_case(&candidate))
        }) {
            return Ok(candidate);
        }
    }
    Err(Error::UnsafePatch(
        "could not find a unique portable block anchor".into(),
    ))
}

pub(super) fn is_derived_portable_anchor(
    fingerprint: &BlockFingerprint,
    anchor: &str,
    last_collision: u32,
) -> Result<bool> {
    if anchor.len() != 8
        || !anchor
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || (b'2'..=b'7').contains(&byte))
    {
        return Ok(false);
    }
    for collision in 0..=last_collision {
        if portable_anchor(fingerprint, collision)?.eq_ignore_ascii_case(anchor) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Repairs the catalog step if the process stopped after the authored-anchor save. Only
/// an exact match to a deterministic anchor on a unique authored block is evidence.
pub(crate) fn recover_portable_identities(
    catalog: &Catalog,
    analysis: &Analysis,
    fingerprints: &[BlockFingerprint],
    block_ids: &mut [String],
) -> Result<()> {
    let last_collision = analysis.blocks.len().min(u32::MAX as usize) as u32;
    for (ordinal, block) in analysis.blocks.iter().enumerate() {
        let (Some(anchor), Some(fingerprint), Some(block_id)) = (
            block.anchor.as_deref(),
            fingerprints.get(ordinal),
            block_ids.get_mut(ordinal),
        ) else {
            continue;
        };
        if block.anchor_status != Some(AnchorStatus::Primary)
            || !is_derived_portable_anchor(fingerprint, anchor, last_collision)?
        {
            continue;
        }
        // Competing IDs are reported, never chosen between here (REQ-IDN-22).
        if catalog.is_ambiguous(fingerprint)? {
            continue;
        }
        *block_id = catalog.mint_identity(fingerprint)?;
    }
    Ok(())
}

/// The 1-based line an authored anchor goes on. For a list item it is the last line of the
/// item's own text, before its first nested item: a nested item is a block of its own, and
/// an anchor on its line would identify the child, not the parent. Every other block uses
/// its last line.
pub(crate) fn anchor_line(source: &str, analysis: &Analysis, block: &Block) -> u32 {
    if block.kind != "list_item" {
        return block.line_end;
    }
    let Some(child_start) = analysis
        .blocks
        .iter()
        .filter(|other| {
            other.ordinal != block.ordinal
                && other.line_start > block.line_start
                && other.line_end <= block.line_end
        })
        .map(|other| other.line_start)
        .min()
    else {
        return block.line_end;
    };
    let lines = line_table(source);
    let mut line = child_start - 1;
    while line > block.line_start
        && lines
            .get(line as usize - 1)
            .is_some_and(|(start, end, _)| source[*start..*end].trim().is_empty())
    {
        line -= 1;
    }
    line
}

pub(super) fn portable_anchor_edit(
    source: &str,
    offsets: &SourceOffsetMap,
    analysis: &Analysis,
    block: &Block,
    anchor: &str,
) -> Result<String> {
    let lines = line_table(source);
    let line_index = (anchor_line(source, analysis, block) as usize)
        .checked_sub(1)
        .ok_or_else(|| Error::UnsafePatch("target block has no source line".into()))?;
    let (_, line_end, _) = lines
        .get(line_index)
        .copied()
        .ok_or_else(|| Error::UnsafePatch("target block line is outside the source".into()))?;
    let marker = format!("^{anchor}");
    let edited = match block.kind {
        "paragraph" | "list_item" => {
            replace_source_span(offsets, line_end..line_end, &format!(" {marker}"))
        }
        "quote" | "callout" | "table" | "code" => {
            let newline = newline_for(offsets);
            let mut addition = format!("{newline}{newline}{marker}");
            // Text directly below would join the marker's paragraph, so keep them apart.
            if lines
                .get(line_index + 1)
                .is_some_and(|&(start, end, _)| !source[start..end].trim().is_empty())
            {
                addition.push_str(newline);
            }
            replace_source_span(offsets, line_end..line_end, &addition)
        }
        "heading" => Err(Error::BlockNotPortable(
            "headings cannot carry authored block anchors".into(),
        )),
        other => Err(Error::BlockNotPortable(format!(
            "blocks of kind '{other}' cannot be made portable"
        ))),
    };
    let edited = edited?;
    // On a closing code fence, for one, the marker is not an anchor and leaves the fence open.
    let took = analyze(&edited).blocks.iter().any(|found| {
        found.kind == block.kind
            && found.line_start == block.line_start
            && found.anchor.as_deref() == Some(anchor)
    });
    if !took {
        return Err(Error::BlockNotPortable(
            "an anchor written here would not be read as this block's; edit the note's source"
                .into(),
        ));
    }
    Ok(edited)
}
