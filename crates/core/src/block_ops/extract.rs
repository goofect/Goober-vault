//! Planning and committing the extraction of a block or section into a new note.

use std::ops::Range;
use std::path::Path;

use uuid::Uuid;

use crate::catalog::Catalog;
use crate::index::{ExtractScopePreview, IndexReader};
use crate::markdown::{Analysis, Block, analyze};
use crate::metadata::line_table;
use crate::source_offset::SourceOffsetMap;
use crate::vault::Vault;
use crate::{Error, Result};

use super::drive::{drive_journal, refuse_read_only, renumbered_twins};
use super::journal::{save_journal, validate_journal_dir, validate_journal_paths};
use super::links::{
    apply_patches, indexed_note_referrer_set, matching_extracted_link_patches, primary_anchor,
    qualify_extracted_self_links, shift_before,
};
use super::note_fs::validate_new_note_path;
use super::recovery::unique_move_anchor;
use super::spans::{
    block_fragment, block_span, descendants, hash, line_break_count_at_end, line_ending_text,
    require_arrival, require_kept_blocks, require_own_line, select_block,
};
use super::{
    BlockExtractPlan, BlockExtractPlanSummary, BlockExtractRequest, BlockMoveReferrer,
    BlockMoveReport, ExtractedHeading, ExtractedLinkContext, JOURNAL_VERSION, LinkPatch,
    MoveJournal, MovedChild, NoteRewrite,
};

pub(super) fn heading_level(source: &str, block: &Block) -> Result<usize> {
    let lines = line_table(source);
    let line = lines
        .get(block.line_start.saturating_sub(1) as usize)
        .ok_or_else(|| Error::UnsafePatch("heading start is outside the source".into()))?;
    let text = source
        .get(line.0..line.1)
        .ok_or_else(|| Error::UnsafePatch("heading line is outside the source".into()))?;
    let trimmed = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .trim_start_matches(' ');
    let atx = trimmed.bytes().take_while(|byte| *byte == b'#').count();
    if (1..=6).contains(&atx)
        && trimmed
            .as_bytes()
            .get(atx)
            .is_none_or(|byte| byte.is_ascii_whitespace())
    {
        return Ok(atx);
    }
    let underline = lines
        .get(block.line_end.saturating_sub(1) as usize)
        .and_then(|line| source.get(line.0..line.1))
        .unwrap_or("")
        .trim();
    if !underline.is_empty() && underline.bytes().all(|byte| byte == b'=') {
        Ok(1)
    } else if !underline.is_empty() && underline.bytes().all(|byte| byte == b'-') {
        Ok(2)
    } else {
        Err(Error::UnsafePatch(
            "could not determine the selected heading level".into(),
        ))
    }
}

pub(super) fn extracted_subtree_span(
    source: &str,
    analysis: &Analysis,
    root: usize,
) -> Result<Range<usize>> {
    let block = analysis
        .blocks
        .get(root)
        .ok_or_else(|| Error::BlockGone("source block is missing".into()))?;
    let root_span = block_span(source, block, true)?;
    let mut end = root_span.end;
    for ordinal in descendants(analysis, root) {
        let nested = analysis
            .blocks
            .get(ordinal)
            .ok_or_else(|| Error::UnsafePatch("nested block is missing".into()))?;
        end = end.max(block_span(source, nested, true)?.end);
    }
    Ok(root_span.start..end)
}

pub(super) fn extracted_fragment(
    source: &str,
    analysis: &Analysis,
    root_ordinal: usize,
    anchor: &str,
    newline: &str,
) -> Result<(String, usize)> {
    let root = analysis
        .blocks
        .get(root_ordinal)
        .ok_or_else(|| Error::BlockGone("source block is missing".into()))?;
    let nested = descendants(analysis, root_ordinal);
    if root.kind != "heading" {
        let span = extracted_subtree_span(source, analysis, root_ordinal)?;
        return Ok((
            block_fragment(source, span, analysis, root, anchor, newline)?,
            0,
        ));
    }
    let source_level = heading_level(source, root)?;
    let Some(first) = nested
        .first()
        .and_then(|ordinal| analysis.blocks.get(*ordinal))
    else {
        return Ok((String::new(), source.len()));
    };
    let start = block_span(source, first, true)?.start;
    // The same end as the removed range: the last nested block is not always the one that
    // reaches furthest.
    let end = extracted_subtree_span(source, analysis, root_ordinal)?.end;
    let mut fragment = source
        .get(start..end)
        .ok_or_else(|| Error::UnsafePatch("extracted block range is invalid".into()))?
        .to_string();
    let lines = line_table(source);
    let mut patches = Vec::new();
    for ordinal in nested.iter().copied() {
        let block = &analysis.blocks[ordinal];
        if block.kind != "heading" {
            continue;
        }
        let line = lines
            .get(block.line_start.saturating_sub(1) as usize)
            .ok_or_else(|| Error::UnsafePatch("nested heading is outside the source".into()))?;
        let text = source
            .get(line.0..line.1)
            .ok_or_else(|| Error::UnsafePatch("nested heading line is invalid".into()))?;
        let indent = text.len() - text.trim_start_matches(' ').len();
        let hashes = text[indent..]
            .bytes()
            .take_while(|byte| *byte == b'#')
            .count();
        if hashes == 0 {
            continue;
        }
        let level = hashes.saturating_sub(source_level).saturating_add(1);
        if !(1..=6).contains(&level) {
            return Err(Error::UnsafePatch(
                "nested heading levels cannot be shifted safely".into(),
            ));
        }
        if level != hashes {
            patches.push(LinkPatch {
                range: line.0 - start + indent..line.0 - start + indent + hashes,
                replacement: "#".repeat(level),
            });
        }
    }
    fragment = apply_patches(&fragment, &patches)?;
    Ok((fragment, start))
}

/// Byte offset just after a leading `---` front matter block, including its closing line.
pub(super) fn skeleton_front_matter_end(skeleton: &str) -> Option<usize> {
    let lines = line_table(skeleton);
    let first = lines.first()?;
    let first_text = skeleton.get(first.0..first.1)?;
    if first_text.trim_start_matches('\u{feff}').trim() != "---" {
        return None;
    }
    lines
        .iter()
        .skip(1)
        .find(|(start, end, _)| {
            skeleton
                .get(*start..*end)
                .is_some_and(|line| line.trim() == "---")
        })
        .map(|(_, _, after)| *after)
}

pub(super) fn title_skeleton_with_anchor(
    skeleton: &str,
    title: &str,
    anchor: &str,
    fallback_newline: &str,
) -> Result<String> {
    if title.trim().is_empty() || title.contains(['\r', '\n']) {
        return Err(Error::InvalidPath(title.to_string()));
    }
    let analysis = analyze(skeleton);
    let newline = if skeleton.contains(['\r', '\n']) {
        let offsets = SourceOffsetMap::new(skeleton.as_bytes())
            .map_err(|error| Error::UnsafePatch(error.to_string()))?;
        line_ending_text(&offsets)
    } else {
        fallback_newline
    };
    let headings = analysis
        .blocks
        .iter()
        .filter(|block| {
            block.kind == "heading"
                && block.enclosing_headings.len() == 1
                && block.heading_path.as_deref() == Some(title)
        })
        .collect::<Vec<_>>();
    let [heading] = headings.as_slice() else {
        if !headings.is_empty() {
            return Err(Error::BlockAmbiguous(
                "constructor skeleton has multiple title headings".into(),
            ));
        }
        // The title heading goes after any front matter the skeleton carries, so properties
        // from the constructor or a carry-over stay at the top of the note.
        let (head, body) = match skeleton_front_matter_end(skeleton) {
            Some(end) => skeleton.split_at(end),
            None => skeleton
                .strip_prefix('\u{feff}')
                .map_or(("", skeleton), |body| ("\u{feff}", body)),
        };
        let separator = if head.is_empty() || head.ends_with(['\r', '\n']) {
            ""
        } else {
            newline
        };
        return Ok(format!(
            "{head}{separator}# {title}{newline}^{anchor}{newline}{newline}{body}"
        ));
    };
    if heading.anchor.is_some() {
        return if primary_anchor(heading)
            .is_some_and(|existing| existing.eq_ignore_ascii_case(anchor))
        {
            Ok(skeleton.to_string())
        } else {
            Err(Error::DuplicateAnchor(
                "constructor title heading already has a different or duplicate anchor".into(),
            ))
        };
    }
    let lines = line_table(skeleton);
    let line = lines
        .get(heading.line_start.saturating_sub(1) as usize)
        .ok_or_else(|| Error::UnsafePatch("constructor title line is invalid".into()))?;
    let marker = if line.2 > line.1 {
        format!("^{anchor}{newline}")
    } else {
        format!("{newline}^{anchor}")
    };
    let offsets = SourceOffsetMap::new(skeleton.as_bytes())
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    offsets
        .apply_source_edit(line.2..line.2, &marker)
        .map_err(|error| Error::UnsafePatch(error.to_string()))
}

pub(super) fn append_extracted_fragment(
    skeleton: &str,
    fragment: &str,
    fallback_newline: &str,
) -> Result<(String, usize)> {
    if fragment.is_empty() {
        return Ok((skeleton.to_string(), skeleton.len()));
    }
    let newline = if skeleton.contains(['\r', '\n']) {
        let offsets = SourceOffsetMap::new(skeleton.as_bytes())
            .map_err(|error| Error::UnsafePatch(error.to_string()))?;
        line_ending_text(&offsets)
    } else {
        fallback_newline
    };
    let line_breaks = line_break_count_at_end(skeleton);
    let prefix_len = if skeleton.trim_matches('\u{feff}').is_empty() {
        0
    } else {
        match line_breaks {
            0 => newline.len() * 2,
            1 => newline.len(),
            _ => 0,
        }
    };
    let prefix = if prefix_len == 0 {
        String::new()
    } else {
        newline.repeat(prefix_len / newline.len())
    };
    let suffix =
        if skeleton.trim_matches('\u{feff}').is_empty() || line_break_count_at_end(skeleton) > 0 {
            newline
        } else {
            ""
        };
    let start = skeleton.len() + prefix.len();
    Ok((format!("{skeleton}{prefix}{fragment}{suffix}"), start))
}

pub(super) fn source_embed_replacement(
    source: &str,
    root: &Block,
    span: &Range<usize>,
    title: &str,
    newline: &str,
) -> Result<String> {
    let embed = format!("![[{title}]]");
    if root.kind != "heading" {
        let extracted = source
            .get(span.clone())
            .ok_or_else(|| Error::UnsafePatch("source block range is invalid".into()))?;
        let ending = if extracted.ends_with("\r\n") {
            "\r\n"
        } else if extracted.ends_with('\r') {
            "\r"
        } else if extracted.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        if root.kind != "list_item" {
            return Ok(format!("{embed}{ending}"));
        }
        // The embed stays a list item, so it does not join the item above.
        let indent = &source[span.start..root.byte_start as usize];
        let marker = source[root.byte_start as usize..]
            .split([' ', '\t', '\r', '\n'])
            .next()
            .unwrap_or("-");
        return Ok(format!("{indent}{marker} {embed}{ending}"));
    }
    let heading_span = block_span(source, root, true)?;
    let heading = source
        .get(heading_span)
        .ok_or_else(|| Error::UnsafePatch("source heading range is invalid".into()))?;
    let after_heading = if heading.ends_with(['\r', '\n']) {
        newline
    } else {
        // A heading with descendants necessarily has a following line terminator.
        return Err(Error::UnsafePatch(
            "source heading has no line ending".into(),
        ));
    };
    Ok(format!("{heading}{after_heading}{embed}{newline}"))
}

/// Writes the carried inherited values into the rendered skeleton as file-level properties
/// through the ordinary property patch, so placement and quoting follow the writer.
pub(super) fn carry_over_into_skeleton(
    catalog: &Catalog,
    destination: &str,
    skeleton: &str,
    scope: &ExtractScopePreview,
) -> Result<String> {
    use crate::metadata::{PropertyPatch, PropertyPatchEntry, PropertyPatchOperation};
    let mut text = skeleton.to_string();
    for key in &scope.carry_over {
        let Some(value) = scope
            .inherited
            .iter()
            .find(|value| value.key.eq_ignore_ascii_case(key))
            .and_then(|value| value.value.clone())
        else {
            continue;
        };
        // `Add` creates the property; a constructor that already sets the key is overridden
        // because the person chose to carry this value.
        for operation in [
            PropertyPatchOperation::Add(value.clone()),
            PropertyPatchOperation::Set(value.clone()),
        ] {
            let analysis = analyze(&text);
            let fingerprints = catalog.fingerprints(destination, &text, &analysis);
            let ids = catalog.identities_or_provisional(&fingerprints, &text)?;
            let patch = PropertyPatch::Batch(vec![PropertyPatchEntry {
                key: key.clone(),
                operation,
            }]);
            match crate::metadata::migration_property_patch_text(
                catalog,
                destination,
                &text,
                &ids,
                crate::metadata::PropertyTarget::File,
                "",
                patch,
            ) {
                Ok(patched) => {
                    text = patched;
                    break;
                }
                Err(Error::UnsafePatch(message)) if message.contains("already exists") => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(text)
}

/// Plans an extraction into a new note. `skeleton` is the already rendered constructor
/// body; this function owns the Markdown ranges, links, destination write and journal.
pub fn plan_block_extract(
    vault: &Vault,
    catalog: &Catalog,
    reader: &IndexReader,
    request: BlockExtractRequest,
) -> Result<BlockExtractPlan> {
    let BlockExtractRequest {
        source,
        destination,
        title,
        skeleton,
        expected_source,
        carry_over,
    } = request;
    validate_new_note_path(vault.root(), &destination)?;
    let source_file = vault.read_note(&source.note)?;
    if source_file.revision.hash != expected_source.hash {
        return Err(Error::StalePlan("source revision is stale".into()));
    }
    let indexed_source = reader
        .indexed_note_revision(&source.note)?
        .ok_or_else(|| Error::StalePlan("the index has no source revision".into()))?;
    if indexed_source.hash != source_file.revision.hash {
        return Err(Error::StalePlan(
            "the index is behind the source; retry after indexing catches up".into(),
        ));
    }
    let source_text = source_file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(source.note.clone()))?;
    let selected = select_block(&source.note, source_text, catalog, &source.block_id)?;
    let root = &selected.analysis.blocks[selected.ordinal];
    require_own_line(source_text, root)?;
    let span = extracted_subtree_span(source_text, &selected.analysis, selected.ordinal)?;
    let nested_ordinals = descendants(&selected.analysis, selected.ordinal);
    let subtree_ordinals = std::iter::once(selected.ordinal)
        .chain(nested_ordinals.iter().copied())
        .collect::<Vec<_>>();
    if subtree_ordinals.iter().any(|ordinal| {
        selected.analysis.blocks[*ordinal].anchor.is_some()
            && selected.analysis.blocks[*ordinal].anchor_status
                != Some(crate::markdown::AnchorStatus::Primary)
    }) {
        return Err(Error::DuplicateAnchor(
            "the extracted subtree contains a duplicate authored anchor".into(),
        ));
    }
    let source_anchor = match (root.anchor.as_deref(), root.anchor_status) {
        (Some(anchor), Some(crate::markdown::AnchorStatus::Primary)) => Some(anchor.to_string()),
        (Some(_), _) => {
            return Err(Error::DuplicateAnchor(
                "the selected block has a duplicate authored anchor".into(),
            ));
        }
        _ => None,
    };
    let fingerprint = selected
        .fingerprints
        .get(selected.ordinal)
        .ok_or_else(|| Error::UnsafePatch("source block fingerprint is missing".into()))?;
    let scope = reader.extract_scope_preview(vault, &source.block_id, &title, &carry_over)?;
    let skeleton = if scope.carry_over.is_empty() {
        skeleton
    } else {
        carry_over_into_skeleton(catalog, &destination, &skeleton, &scope)?
    };
    let destination_analysis = analyze(&skeleton);
    let anchor = source_anchor.clone().unwrap_or(unique_move_anchor(
        fingerprint,
        &selected.analysis,
        selected.ordinal,
        &destination_analysis,
    )?);
    let block_ids = &selected.ids;
    let children = nested_ordinals
        .iter()
        .map(|ordinal| MovedChild {
            block_id: block_ids[*ordinal].clone(),
            fingerprint: selected.fingerprints[*ordinal].clone(),
            anchor: primary_anchor(&selected.analysis.blocks[*ordinal]).map(str::to_string),
        })
        .collect::<Vec<_>>();
    for nested in children.iter().filter_map(|child| child.anchor.as_deref()) {
        if destination_analysis.blocks.iter().any(|block| {
            block
                .anchor
                .as_deref()
                .is_some_and(|existing| existing.eq_ignore_ascii_case(nested))
        }) {
            return Err(Error::DuplicateAnchor(
                "constructor skeleton already contains an extracted block anchor".into(),
            ));
        }
    }
    let source_headings = subtree_ordinals
        .iter()
        .filter_map(|ordinal| {
            let block = &selected.analysis.blocks[*ordinal];
            (block.kind == "heading")
                .then(|| block.heading_path.clone())
                .flatten()
        })
        .collect::<Vec<_>>();
    let root_heading_path = root.heading_path.clone().unwrap_or_else(|| title.clone());
    let extracted_headings = source_headings
        .into_iter()
        .map(|source_path| {
            let destination_path = source_path
                .strip_prefix(&root_heading_path)
                .and_then(|rest| rest.strip_prefix('#'))
                .map_or_else(|| title.clone(), |suffix| format!("{title}#{suffix}"));
            ExtractedHeading {
                source: source_path,
                destination: destination_path,
            }
        })
        .collect::<Vec<_>>();
    let earlier_headings = selected.analysis.blocks[..selected.ordinal]
        .iter()
        .filter_map(|block| block.heading_path.clone())
        .collect::<Vec<_>>();
    let link_context = ExtractedLinkContext {
        source_note: source.note.clone(),
        destination: destination.clone(),
        anchors: source_anchor
            .iter()
            .chain(children.iter().filter_map(|child| child.anchor.as_ref()))
            .cloned()
            .collect(),
        headings: extracted_headings.clone(),
        earlier_headings: earlier_headings.clone(),
    };
    let offsets = SourceOffsetMap::new(source_text.as_bytes())
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    let newline = line_ending_text(&offsets);
    let (mut fragment, _) = extracted_fragment(
        source_text,
        &selected.analysis,
        selected.ordinal,
        &anchor,
        newline,
    )?;
    if !fragment.is_empty() {
        fragment = qualify_extracted_self_links(vault, &fragment, &link_context)?;
    }
    let rendered_skeleton = if root.kind == "heading" {
        title_skeleton_with_anchor(&skeleton, &title, &anchor, newline)?
    } else {
        skeleton.to_string()
    };
    // The title heading carries the anchor of a heading. No other block may have it already.
    let same_anchor = analyze(&rendered_skeleton)
        .blocks
        .iter()
        .filter_map(|block| block.anchor.as_deref())
        .filter(|found| found.eq_ignore_ascii_case(&anchor))
        .count();
    if same_anchor > usize::from(root.kind == "heading") {
        return Err(Error::DuplicateAnchor(
            "constructor skeleton already contains this authored anchor".into(),
        ));
    }
    let (destination_after, content_start) =
        append_extracted_fragment(&rendered_skeleton, &fragment, newline)?;
    let skeleton_end = rendered_skeleton.len();
    require_kept_blocks(
        &destination,
        &rendered_skeleton,
        &destination_after,
        &(skeleton_end..skeleton_end),
        destination_after.len() - skeleton_end,
    )?;
    // A heading stays behind as the title, so only what is under it has to arrive.
    let (moved_from, moved_anchor) = if root.kind == "heading" {
        let title_end = block_span(source_text, root, true)?.end.min(span.end);
        (title_end..span.end, None)
    } else {
        (span.clone(), Some(anchor.as_str()))
    };
    require_arrival(
        &destination,
        source_text,
        &moved_from,
        &destination_after,
        &(content_start..destination_after.len()),
        moved_anchor,
    )?;
    if !analyze(&destination_after)
        .blocks
        .iter()
        .any(|block| primary_anchor(block).is_some_and(|found| found.eq_ignore_ascii_case(&anchor)))
    {
        return Err(Error::UnsafePatch(
            "the new note would not carry the extracted block's anchor; nothing was written".into(),
        ));
    }
    let destination_after_hash = hash(&destination_after);

    let source_patches = matching_extracted_link_patches(
        vault,
        &source.note,
        source_text,
        &link_context,
        Some(&span),
    );
    let source_after_refs = apply_patches(source_text, &source_patches)?;
    let source_after_analysis = analyze(&source_after_refs);
    // The rewritten links lie outside the extracted bytes, so the block is still the one at
    // the same place. It is not looked up by ID again: a provisional handle covers the text
    // of the whole note, which those rewrites changed.
    let same_place = || {
        let after_root = source_after_analysis.blocks.get(selected.ordinal)?;
        let after_span =
            extracted_subtree_span(&source_after_refs, &source_after_analysis, selected.ordinal)
                .ok()?;
        (after_span.start == shift_before(span.start, &source_patches)
            && source_after_refs.get(after_span.clone()) == source_text.get(span.clone()))
        .then_some((after_root, after_span))
    };
    let (after_root, replacement_range) = same_place().ok_or_else(|| {
        Error::UnsafePatch(
            "rewriting this note's links would change the block around them; nothing was written"
                .into(),
        )
    })?;
    // The embed names the destination file's stem, not the title, so it resolves even when a
    // schema path template yields a file name that differs from the title.
    let embed_name = Path::new(&destination)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map_or_else(|| title.clone(), str::to_string);
    let replacement = source_embed_replacement(
        &source_after_refs,
        after_root,
        &replacement_range,
        &embed_name,
        line_ending_text(
            &SourceOffsetMap::new(source_after_refs.as_bytes())
                .map_err(|error| Error::UnsafePatch(error.to_string()))?,
        ),
    )?;
    let source_after_remove = SourceOffsetMap::new(source_after_refs.as_bytes())
        .map_err(|error| Error::UnsafePatch(error.to_string()))?
        .apply_source_edit(replacement_range.clone(), &replacement)
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    require_kept_blocks(
        &source.note,
        &source_after_refs,
        &source_after_remove,
        &replacement_range,
        replacement.len(),
    )?;

    let mut referrer_paths = reader
        .backlinks(vault, &source.note)?
        .into_iter()
        .map(|backlink| backlink.source_path)
        .collect::<std::collections::BTreeSet<_>>();
    referrer_paths.insert(source.note.clone());
    let mut referrers = Vec::new();
    let mut referrer_summaries = Vec::new();
    for note in referrer_paths {
        let file = if note == source.note {
            &source_file
        } else {
            let indexed = reader
                .indexed_note_revision(&note)?
                .ok_or_else(|| Error::StalePlan(format!("the index no longer has '{note}'")))?;
            let file = vault.read_note(&note)?;
            if file.revision.hash != indexed.hash {
                return Err(Error::StalePlan(format!(
                    "the index is behind '{note}'; retry after indexing catches up"
                )));
            }
            let Some(text) = file.text() else {
                return Err(Error::InvalidEncoding(note));
            };
            let patches = matching_extracted_link_patches(vault, &note, text, &link_context, None);
            if patches.is_empty() {
                continue;
            }
            let after = apply_patches(text, &patches)?;
            referrer_summaries.push(BlockMoveReferrer {
                note: note.clone(),
                revision: file.revision.clone(),
            });
            referrers.push(NoteRewrite {
                note,
                before_hash: file.revision.hash,
                after_hash: hash(&after),
                after,
                done: false,
                skipped: None,
            });
            continue;
        };
        if !source_patches.is_empty() {
            referrer_summaries.push(BlockMoveReferrer {
                note: source.note.clone(),
                revision: file.revision.clone(),
            });
        }
    }
    referrer_summaries.sort_by(|left, right| left.note.cmp(&right.note));

    let move_id = Uuid::new_v4().to_string();
    let moved_anchors = source_anchor
        .iter()
        .chain(children.iter().filter_map(|child| child.anchor.as_ref()))
        .cloned()
        .collect::<Vec<_>>();
    let sweep_pending = !moved_anchors.is_empty() || !extracted_headings.is_empty();
    let journal = MoveJournal {
        version: JOURNAL_VERSION,
        move_id: move_id.clone(),
        source: source.note.clone(),
        source_block_id: source.block_id.clone(),
        destination: destination.clone(),
        anchor,
        source_anchor,
        will_make_portable: root.kind != "heading" && root.anchor.is_none(),
        source_fingerprint: fingerprint.clone(),
        source_block_hash: hash(source_text[root.byte_start as usize..span.end].trim_end()),
        children,
        destination_before_hash: String::new(),
        destination_after_hash,
        destination_after,
        destination_written: false,
        destination_create_only: true,
        extracted_headings,
        earlier_headings,
        extracted_content_start: Some(content_start),
        keep_source_heading: root.kind == "heading",
        source_before_hash: source_file.revision.hash.clone(),
        source_after_refs_hash: hash(&source_after_refs),
        source_after_refs,
        source_after_remove_hash: hash(&source_after_remove),
        source_after_remove,
        source_refs_written: false,
        source_refs_skipped: None,
        source_removed: false,
        identity_transitioned: false,
        identity_error: None,
        identity_attempts: 0,
        twins: Vec::new(),
        referrers,
        sweep_pending,
        sweep_error: None,
        sweep_referrers: Vec::new(),
        structure_checked: true,
    };
    Ok(BlockExtractPlan {
        summary: BlockExtractPlanSummary {
            move_id,
            source: source.clone(),
            destination: destination.clone(),
            embed_name,
            title: title.clone(),
            source_revision: source_file.revision,
            referrers: referrer_summaries,
            inherited: scope.inherited,
            carry_over: scope.carry_over,
            lost_promoted_edges: scope.lost_promoted_edges,
        },
        journal,
        indexed_referrers: indexed_note_referrer_set(reader, vault, &source.note)?,
    })
}

/// Commits an extraction plan through the same roll-forward block journal as a move.
pub fn commit_block_extract(
    vault: &Vault,
    catalog: &Catalog,
    journal_dir: &Path,
    plan: BlockExtractPlan,
) -> Result<BlockMoveReport> {
    validate_journal_dir(vault.root(), journal_dir)?;
    for (path, expected) in std::iter::once((
        plan.summary.source.note.as_str(),
        &plan.summary.source_revision,
    ))
    .chain(
        plan.summary
            .referrers
            .iter()
            .filter(|referrer| referrer.note != plan.summary.source.note)
            .map(|referrer| (referrer.note.as_str(), &referrer.revision)),
    ) {
        let current = vault.read_note(path)?;
        if current.revision.hash != expected.hash {
            return Err(Error::StalePlan(format!(
                "'{path}' changed after extraction was planned; review a new plan"
            )));
        }
    }
    validate_new_note_path(vault.root(), &plan.summary.destination)?;
    refuse_read_only(vault.root(), &[&plan.summary.source.note])?;
    let mut journal = plan.journal;
    validate_journal_paths(vault.root(), &journal)?;
    catalog.refresh()?;
    journal.twins = renumbered_twins(vault, catalog, &journal)?;
    save_journal(journal_dir, &journal)?;
    drive_journal(vault, journal_dir, catalog, &mut journal, None)
}
