//! Planning a move between notes without writing anything.

use std::path::Path;

use uuid::Uuid;

use crate::catalog::Catalog;
use crate::index::{BlockRef, IndexReader};
use crate::markdown::analyze;
use crate::note::Revision;
use crate::source_offset::SourceOffsetMap;
use crate::vault::{Vault, is_note};
use crate::{Error, Result};

use super::links::{
    apply_patches, indexed_referrers, matching_link_patches, primary_anchor, shift_before,
};
use super::recovery::unique_move_anchor;
use super::spans::{
    block_fragment, block_span, descendants, hash, insert_block_text, line_ending_text,
    note_block_insertion, removal_range, require_arrival, require_kept_blocks, require_own_line,
    select_block,
};
use super::{
    BlockMoveDestination, BlockMovePlan, BlockMovePlanSummary, BlockMoveReferrer, JOURNAL_VERSION,
    MoveJournal, MovedChild, NoteRewrite,
};

/// Plans a cross-note block move without writing files. The caller has crossed an index
/// barrier; this plan captures its indexed referrer set and each candidate's disk revision.
pub fn plan_block_move(
    vault: &Vault,
    catalog: &Catalog,
    reader: &IndexReader,
    source: &BlockRef,
    destination: BlockMoveDestination,
    expected_source: &Revision,
    expected_destination: &Revision,
) -> Result<BlockMovePlan> {
    if !is_note(Path::new(&destination.note)) {
        return Err(Error::NotANote(destination.note.clone()));
    }
    let source_file = vault.read_note(&source.note)?;
    let destination_file = vault.read_note(&destination.note)?;
    let source_note_path = vault.root().join(&source.note);
    let source_path = source_note_path
        .canonicalize()
        .map_err(|source| Error::Io {
            path: source_note_path,
            source,
        })?;
    let destination_note_path = vault.root().join(&destination.note);
    let destination_path = destination_note_path
        .canonicalize()
        .map_err(|source| Error::Io {
            path: destination_note_path,
            source,
        })?;
    if source_path == destination_path {
        return Err(Error::UnsafePatch(
            "moves within one note must use an editor transaction".into(),
        ));
    }
    if source_file.revision.hash != expected_source.hash {
        return Err(Error::StalePlan("source revision is stale".into()));
    }
    if destination_file.revision.hash != expected_destination.hash {
        return Err(Error::StalePlan("destination revision is stale".into()));
    }
    let source_text = source_file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(source.note.clone()))?;
    let destination_text = destination_file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(destination.note.clone()))?;
    catalog.refresh()?;
    let selected = select_block(&source.note, source_text, catalog, &source.block_id)?;
    let block = selected
        .analysis
        .blocks
        .get(selected.ordinal)
        .ok_or_else(|| Error::BlockGone("source block is missing".into()))?;
    if block.kind == "heading" {
        return Err(Error::UnsafePatch(
            "headings cannot be moved as blocks".into(),
        ));
    }
    require_own_line(source_text, block)?;
    let destination_analysis = analyze(destination_text);
    let ids = &selected.ids;
    let children = descendants(&selected.analysis, selected.ordinal)
        .into_iter()
        .map(|ordinal| MovedChild {
            block_id: ids[ordinal].clone(),
            fingerprint: selected.fingerprints[ordinal].clone(),
            anchor: primary_anchor(&selected.analysis.blocks[ordinal]).map(str::to_string),
        })
        .collect::<Vec<_>>();
    for anchor in children.iter().filter_map(|child| child.anchor.as_deref()) {
        if destination_analysis.blocks.iter().any(|candidate| {
            candidate
                .anchor
                .as_deref()
                .is_some_and(|other| other.eq_ignore_ascii_case(anchor))
        }) {
            return Err(Error::DuplicateAnchor(
                "destination already contains an authored anchor from inside this block".into(),
            ));
        }
    }
    let source_span = block_span(source_text, block, true)?;
    let existing_anchor = match (block.anchor.as_deref(), block.anchor_status) {
        (Some(anchor), Some(crate::markdown::AnchorStatus::Primary)) => Some(anchor.to_string()),
        (Some(_), _) => {
            return Err(Error::DuplicateAnchor(
                "source block has a duplicate authored anchor".into(),
            ));
        }
        _ => None,
    };
    let fingerprint = selected
        .fingerprints
        .get(selected.ordinal)
        .ok_or_else(|| Error::UnsafePatch("source block fingerprint is missing".into()))?;
    let anchor = if let Some(anchor) = existing_anchor.as_ref() {
        if destination_analysis.blocks.iter().any(|candidate| {
            candidate
                .anchor
                .as_deref()
                .is_some_and(|other| other.eq_ignore_ascii_case(anchor))
        }) {
            return Err(Error::DuplicateAnchor(
                "destination already contains this authored anchor".into(),
            ));
        }
        anchor.clone()
    } else {
        unique_move_anchor(
            fingerprint,
            &selected.analysis,
            selected.ordinal,
            &destination_analysis,
        )?
    };
    let will_make_portable = existing_anchor.is_none();
    let source_offsets = SourceOffsetMap::new(source_text.as_bytes())
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    let mut fragment = block_fragment(
        source_text,
        source_span.clone(),
        &selected.analysis,
        block,
        &anchor,
        line_ending_text(&source_offsets),
    )?;
    // Links to a generated anchor do not exist yet: only authored ones are rewritten.
    let moved_anchors = existing_anchor
        .iter()
        .chain(children.iter().filter_map(|child| child.anchor.as_ref()))
        .cloned()
        .collect::<Vec<_>>();
    let patches = matching_link_patches(
        vault,
        &source.note,
        &fragment,
        &source.note,
        &destination.note,
        &moved_anchors,
        None,
    );
    let moved_block_rewrites = !patches.is_empty();
    fragment = apply_patches(&fragment, &patches)?;

    let source_patches = matching_link_patches(
        vault,
        &source.note,
        source_text,
        &source.note,
        &destination.note,
        &moved_anchors,
        Some(&source_span),
    );
    let destination_patches = matching_link_patches(
        vault,
        &destination.note,
        destination_text,
        &source.note,
        &destination.note,
        &moved_anchors,
        None,
    );
    let destination_at = note_block_insertion(
        destination_text,
        &destination_analysis,
        catalog,
        &destination,
    )?;
    let source_after_refs = apply_patches(source_text, &source_patches)?;
    let destination_after_refs = apply_patches(destination_text, &destination_patches)?;
    let removal = removal_range(source_text, &source_span);
    let source_start = shift_before(removal.start, &source_patches);
    let source_end = shift_before(removal.end, &source_patches);
    let offsets = SourceOffsetMap::new(source_after_refs.as_bytes())
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    let source_after_remove = offsets
        .apply_source_edit(source_start..source_end, "")
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    require_kept_blocks(
        &source.note,
        &source_after_refs,
        &source_after_remove,
        &(source_start..source_end),
        0,
    )?;
    let destination_at = shift_before(destination_at, &destination_patches);
    let destination_offsets = SourceOffsetMap::new(destination_after_refs.as_bytes())
        .map_err(|error| Error::UnsafePatch(error.to_string()))?;
    let destination_after = insert_block_text(
        &destination_after_refs,
        destination_at,
        &fragment,
        line_ending_text(&destination_offsets),
    )?;
    let inserted = destination_after.len() - destination_after_refs.len();
    require_kept_blocks(
        &destination.note,
        &destination_after_refs,
        &destination_after,
        &(destination_at..destination_at),
        inserted,
    )?;
    require_arrival(
        &destination.note,
        source_text,
        &source_span,
        &destination_after,
        &(destination_at..destination_at + inserted),
        Some(&anchor),
    )?;

    let mut referrers = Vec::new();
    let mut referrer_summaries = Vec::new();
    if !destination_patches.is_empty() || moved_block_rewrites {
        referrer_summaries.push(BlockMoveReferrer {
            note: destination.note.clone(),
            revision: destination_file.revision.clone(),
        });
    }
    if !source_patches.is_empty() {
        referrer_summaries.push(BlockMoveReferrer {
            note: source.note.clone(),
            revision: source_file.revision.clone(),
        });
    }
    for (note, revision) in indexed_referrers(reader, vault, &source.note, &moved_anchors)? {
        if note == source.note || note == destination.note {
            continue;
        }
        let file = vault.read_note(&note)?;
        if file.revision.hash != revision.hash {
            return Err(Error::StalePlan(format!(
                "the index is behind '{note}'; retry after indexing catches up"
            )));
        }
        let Some(text) = file.text() else {
            return Err(Error::InvalidEncoding(note));
        };
        let patches = matching_link_patches(
            vault,
            &note,
            text,
            &source.note,
            &destination.note,
            &moved_anchors,
            None,
        );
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
    }
    referrer_summaries.sort_by(|a, b| a.note.cmp(&b.note));
    let move_id = Uuid::new_v4().to_string();
    let journal = MoveJournal {
        version: JOURNAL_VERSION,
        move_id: move_id.clone(),
        source: source.note.clone(),
        source_block_id: source.block_id.clone(),
        destination: destination.note.clone(),
        anchor: anchor.clone(),
        source_anchor: existing_anchor.clone(),
        will_make_portable,
        source_fingerprint: fingerprint.clone(),
        source_block_hash: hash(source_text[block.byte_start as usize..source_span.end].trim_end()),
        children,
        destination_before_hash: destination_file.revision.hash.clone(),
        destination_after_hash: hash(&destination_after),
        destination_after,
        destination_written: false,
        destination_create_only: false,
        extracted_headings: Vec::new(),
        earlier_headings: Vec::new(),
        extracted_content_start: None,
        keep_source_heading: false,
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
        sweep_pending: !moved_anchors.is_empty(),
        sweep_error: None,
        sweep_referrers: Vec::new(),
        structure_checked: true,
    };
    Ok(BlockMovePlan {
        summary: BlockMovePlanSummary {
            move_id,
            source: source.clone(),
            destination,
            source_revision: source_file.revision,
            destination_revision: destination_file.revision,
            anchor,
            will_make_portable,
            referrers: referrer_summaries,
        },
        journal,
    })
}
