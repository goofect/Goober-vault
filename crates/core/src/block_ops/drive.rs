//! Carrying a journalled move out, and moving stored block IDs along with it.

use std::fs;
use std::path::Path;
use std::sync::Mutex;

use crate::catalog::{BlockFingerprint, Catalog};
use crate::markdown::analyze;
use crate::vault::Vault;
use crate::{Error, Result};

use super::journal::{
    create_only_hash, disk_hash, journal_path, save_journal, validate_journal_paths,
    write_revision_with_lock,
};
use super::links::primary_anchor;
use super::spans::descendants;
use super::{
    BlockMoveReport, BlockMoveState, MoveJournal, Renumbered, SOURCE_KEPT, SkippedBlockReferrer,
    create_note_if_absent, io_error,
};

pub(super) fn report_for(vault: &Vault, journal: &MoveJournal) -> BlockMoveReport {
    let mut rewritten_notes = journal
        .referrers
        .iter()
        .filter(|edit| edit.done)
        .map(|edit| edit.note.clone())
        .collect::<Vec<_>>();
    rewritten_notes.extend(
        journal
            .sweep_referrers
            .iter()
            .filter(|edit| edit.done)
            .map(|edit| edit.note.clone()),
    );
    if journal.destination_written
        && journal.destination_after_hash != journal.destination_before_hash
    {
        rewritten_notes.push(journal.destination.clone());
    }
    if journal.source_removed || journal.source_refs_written {
        rewritten_notes.push(journal.source.clone());
    }
    rewritten_notes.sort();
    rewritten_notes.dedup();
    let mut skipped_referrers = journal
        .referrers
        .iter()
        .filter_map(|edit| {
            edit.skipped.as_ref().map(|reason| SkippedBlockReferrer {
                note: edit.note.clone(),
                reason: reason.clone(),
            })
        })
        .collect::<Vec<_>>();
    skipped_referrers.extend(journal.sweep_referrers.iter().filter_map(|edit| {
        edit.skipped.as_ref().map(|reason| SkippedBlockReferrer {
            note: edit.note.clone(),
            reason: reason.clone(),
        })
    }));
    if !journal.source_removed {
        skipped_referrers.push(SkippedBlockReferrer {
            note: journal.source.clone(),
            reason: journal
                .source_refs_skipped
                .clone()
                .unwrap_or_else(|| "source changed after the destination commit".into()),
        });
    }
    let mut pending_notes = journal
        .referrers
        .iter()
        .filter(|edit| !edit.done)
        .map(|edit| edit.note.clone())
        .collect::<Vec<_>>();
    pending_notes.extend(
        journal
            .sweep_referrers
            .iter()
            .filter(|edit| !edit.done)
            .map(|edit| edit.note.clone()),
    );
    if !journal.source_removed {
        pending_notes.push(journal.source.clone());
    }
    pending_notes.sort();
    pending_notes.dedup();
    BlockMoveReport {
        move_id: journal.move_id.clone(),
        state: if journal.destination_written
            && journal.source_removed
            && journal.referrers.iter().all(|edit| edit.done)
        {
            BlockMoveState::Completed
        } else {
            BlockMoveState::Incomplete
        },
        source: journal.source.clone(),
        destination: journal.destination.clone(),
        anchor: journal.anchor.clone(),
        source_revision: vault
            .read_note(&journal.source)
            .ok()
            .map(|file| file.revision),
        destination_revision: vault
            .read_note(&journal.destination)
            .ok()
            .map(|file| file.revision),
        rewritten_notes,
        skipped_referrers,
        pending_notes,
        sweep_pending: journal.sweep_pending,
        sweep_error: journal.sweep_error.clone(),
        catalog_pending: !journal.identity_transitioned,
        identity_error: journal.identity_error.clone(),
        written_hashes: std::collections::BTreeMap::new(),
        sweep_written_hashes: std::collections::BTreeMap::new(),
    }
}

/// Each moved block's ID with its fingerprint in the source and in the destination.
pub(super) fn moved_fingerprints(
    catalog: &Catalog,
    journal: &MoveJournal,
    text: &str,
) -> Result<Vec<(String, BlockFingerprint, BlockFingerprint)>> {
    let analysis = analyze(text);
    let anchored = |anchor: &str| {
        let matches = analysis
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| {
                primary_anchor(block).is_some_and(|found| found.eq_ignore_ascii_case(anchor))
            })
            .map(|(ordinal, _)| ordinal)
            .collect::<Vec<_>>();
        match matches.as_slice() {
            [ordinal] => Ok(*ordinal),
            _ => Err(Error::UnsafePatch(
                "the destination does not contain exactly one primary moved-block anchor".into(),
            )),
        }
    };
    let top = anchored(&journal.anchor)?;
    let nested = descendants(&analysis, top)
        .into_iter()
        .filter(|ordinal| {
            journal
                .extracted_content_start
                .is_none_or(|start| analysis.blocks[*ordinal].byte_start as usize >= start)
        })
        .collect::<Vec<_>>();
    let fingerprints = catalog.fingerprints(&journal.destination, text, &analysis);
    let fingerprint = |ordinal: usize| {
        fingerprints
            .get(ordinal)
            .cloned()
            .ok_or_else(|| Error::UnsafePatch("moved block fingerprint is missing".into()))
    };
    let mut moved = vec![(
        journal.source_block_id.clone(),
        journal.source_fingerprint.clone(),
        fingerprint(top)?,
    )];
    for (position, child) in journal.children.iter().enumerate() {
        let ordinal = match child.anchor.as_deref() {
            Some(anchor) => anchored(anchor)?,
            None => *nested.get(position).ok_or_else(|| {
                Error::UnsafePatch("a nested block is missing from the destination".into())
            })?,
        };
        moved.push((
            child.block_id.clone(),
            child.fingerprint.clone(),
            fingerprint(ordinal)?,
        ));
    }
    Ok(moved)
}

/// Stored IDs of the blocks reading the same as a moved one, wherever the move renumbers
/// them: those left in the source close the gap, and those in the destination make room.
/// Reads both notes as they are before the move.
pub(super) fn renumbered_twins(
    vault: &Vault,
    catalog: &Catalog,
    journal: &MoveJournal,
) -> Result<Vec<Renumbered>> {
    let moved = moved_fingerprints(catalog, journal, &journal.destination_after)?;
    let same_text = |a: &BlockFingerprint, b: &BlockFingerprint| {
        *a == BlockFingerprint {
            occurrence_rank: a.occurrence_rank,
            ..b.clone()
        }
    };
    let mut twins = Vec::new();
    for (path, leaving) in [(&journal.source, true), (&journal.destination, false)] {
        // A note the move creates has no blocks yet.
        if !leaving && journal.destination_create_only {
            continue;
        }
        let file = vault.read_note(path)?;
        let text = file.text_lossy();
        let mut before = catalog.fingerprints(path, &text, &analyze(&text));
        before.sort_by_key(|fingerprint| fingerprint.occurrence_rank);
        // The places the moved blocks vacate here, or take up.
        let places = moved
            .iter()
            .map(|(_, from, to)| if leaving { from } else { to })
            .collect::<Vec<_>>();
        for (index, place) in places.iter().enumerate() {
            if places[..index].iter().any(|seen| same_text(seen, place)) {
                continue;
            }
            let ranks = places
                .iter()
                .filter(|other| same_text(other, place))
                .map(|other| other.occurrence_rank)
                .collect::<std::collections::BTreeSet<_>>();
            let staying = before.iter().filter(|block| {
                same_text(block, place) && !(leaving && ranks.contains(&block.occurrence_rank))
            });
            let free = (0..).filter(|rank| leaving || !ranks.contains(rank));
            for (block, rank) in staying.zip(free) {
                if block.occurrence_rank == rank {
                    continue;
                }
                if let Some(id) = catalog.identity_for(block)? {
                    let after = BlockFingerprint {
                        occurrence_rank: rank,
                        ..block.clone()
                    };
                    twins.push((id, block.clone(), after));
                }
            }
        }
    }
    Ok(twins)
}

pub(super) fn record_identity_transition(
    root: &Path,
    catalog: &Catalog,
    journal: &MoveJournal,
) -> Result<()> {
    catalog.refresh()?;
    let path = root.join(&journal.destination);
    let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| Error::InvalidEncoding(journal.destination.clone()))?;
    // An ID found at a moved block's old or new place may belong to an identical block
    // that stays behind or was already there. Those are never merged with it.
    let is_twin = |id: &String| journal.twins.iter().any(|(twin, ..)| twin == id);
    let mut transitions = journal.twins.clone();
    for (block_id, from, to) in moved_fingerprints(catalog, journal, text)? {
        // A finished move must not fail on competing IDs: that would stop the vault opening.
        if catalog.is_ambiguous(&from)? || catalog.is_ambiguous(&to)? {
            continue;
        }
        let source = catalog.identity_for(&from)?.filter(|id| !is_twin(id));
        let source = source.map(|id| catalog.resolve_identity(&id)).transpose()?;
        let destination = catalog.identity_for(&to)?.filter(|id| !is_twin(id));
        let destination = destination
            .map(|id| catalog.resolve_identity(&id))
            .transpose()?;
        let canonical_block_id = catalog.resolve_identity(&block_id)?;
        if journal.keep_source_heading
            && block_id == journal.source_block_id
            && source.as_ref().is_some_and(|id| id != &canonical_block_id)
            && destination.as_ref() == Some(&canonical_block_id)
        {
            continue;
        }
        let identity = match (source, destination) {
            // Already recorded, by an earlier attempt or by the destination itself.
            (None, Some(destination)) => destination,
            (source, destination) => {
                let source = match source {
                    Some(id) => id,
                    None => catalog.mint_identity(&from)?,
                };
                if let Some(destination) = destination.filter(|found| *found != source) {
                    catalog.add_alias(&destination, &source)?;
                }
                // Always, so a source copy left behind (D131) no longer holds the identity.
                transitions.push((source.clone(), from, to));
                source
            }
        };
        // A temporary handle is never aliased (REQ-IDN-07).
        if !block_id.starts_with(crate::catalog::PROVISIONAL_PREFIX)
            && catalog.resolve_identity(&block_id)? != identity
        {
            catalog.add_alias(&block_id, &identity)?;
        }
    }
    // One event, so a failure records either the whole move or none of it.
    catalog.transition_identities(&transitions)?;
    if journal.keep_source_heading && !catalog.is_ambiguous(&journal.source_fingerprint)? {
        catalog.mint_identity(&journal.source_fingerprint)?;
    }
    Ok(())
}

pub(super) fn destination_has_anchor(root: &Path, journal: &MoveJournal) -> bool {
    fs::read_to_string(root.join(&journal.destination))
        .ok()
        .is_some_and(|text| {
            analyze(&text).blocks.iter().any(|block| {
                block.anchor_status == Some(crate::markdown::AnchorStatus::Primary)
                    && block
                        .anchor
                        .as_deref()
                        .is_some_and(|anchor| anchor.eq_ignore_ascii_case(&journal.anchor))
            })
        })
}

pub(super) fn drive_journal(
    vault: &Vault,
    journal_dir: &Path,
    catalog: &Catalog,
    journal: &mut MoveJournal,
    save_lock: Option<&Mutex<()>>,
) -> Result<BlockMoveReport> {
    // Use the caller's snapshot for the two report revisions. Reopening Vault here would
    // walk every note while a commit caller holds the save lock.
    let root = vault.root();
    validate_journal_paths(root, journal)?;
    let mut written_hashes = std::collections::BTreeMap::new();
    let destination_hash = if journal.destination_create_only {
        match create_only_hash(root, &journal.destination, journal.destination_after.len()) {
            Ok(hash) => hash,
            Err(error) if journal.destination_written => {
                journal.source_refs_skipped = Some(format!(
                    "destination changed after extraction commit: {error}"
                ));
                save_journal(journal_dir, journal)?;
                return Err(error);
            }
            Err(error) => {
                let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
                return Err(error);
            }
        }
    } else {
        disk_hash(root, &journal.destination)
    };
    if journal.destination_create_only
        && journal.destination_written
        && destination_hash.as_deref() != Some(journal.destination_after_hash.as_str())
    {
        let error = Error::StalePlan(
            "destination changed after extraction commit; the external edit was preserved".into(),
        );
        journal.source_refs_skipped = Some(error.to_string());
        save_journal(journal_dir, journal)?;
        return Err(error);
    }
    if !journal.destination_written {
        if journal.destination_create_only {
            if destination_hash.as_deref() == Some(journal.destination_after_hash.as_str()) {
                journal.destination_written = true;
                save_journal(journal_dir, journal)?;
            } else if destination_hash.is_none() {
                match create_note_if_absent(root, &journal.destination, &journal.destination_after)
                {
                    Ok(true) => {
                        journal.destination_written = true;
                        written_hashes.insert(
                            journal.destination.clone(),
                            journal.destination_after_hash.clone(),
                        );
                        save_journal(journal_dir, journal)?;
                    }
                    Ok(false) | Err(Error::AlreadyExists(_)) => {
                        if create_only_hash(
                            root,
                            &journal.destination,
                            journal.destination_after.len(),
                        )?
                        .as_deref()
                            == Some(journal.destination_after_hash.as_str())
                        {
                            journal.destination_written = true;
                            save_journal(journal_dir, journal)?;
                        } else {
                            let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
                            return Err(Error::StalePlan(
                                "destination appeared after extraction was planned; no file was overwritten".into(),
                            ));
                        }
                    }
                    Err(error) => {
                        if create_only_hash(
                            root,
                            &journal.destination,
                            journal.destination_after.len(),
                        )
                        .ok()
                        .flatten()
                        .is_none()
                        {
                            let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
                        }
                        return Err(error);
                    }
                }
            } else {
                let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
                return Err(Error::StalePlan(
                    "destination appeared after extraction was planned; no file was overwritten"
                        .into(),
                ));
            }
        } else if destination_hash.as_deref() == Some(journal.destination_after_hash.as_str()) {
            journal.destination_written = true;
            save_journal(journal_dir, journal)?;
        } else if destination_hash.as_deref() == Some(journal.destination_before_hash.as_str()) {
            match write_revision_with_lock(
                root,
                &journal.destination,
                &journal.destination_after,
                &journal.destination_before_hash,
                save_lock,
            ) {
                Ok(true) => {
                    journal.destination_written = true;
                    written_hashes.insert(
                        journal.destination.clone(),
                        journal.destination_after_hash.clone(),
                    );
                    save_journal(journal_dir, journal)?;
                }
                Ok(false) => {
                    if destination_has_anchor(root, journal) {
                        journal.destination_written = true;
                        save_journal(journal_dir, journal)?;
                    } else {
                        let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
                        return Err(Error::StalePlan(
                            "destination revision changed before the commit point; plan again"
                                .into(),
                        ));
                    }
                }
                Err(error) => return Err(error),
            }
        } else if destination_hash.as_deref() != Some(journal.destination_before_hash.as_str())
            && destination_has_anchor(root, journal)
        {
            journal.destination_written = true;
            save_journal(journal_dir, journal)?;
        } else {
            let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
            return Err(Error::StalePlan(
                "destination revision changed before the commit point; plan again".into(),
            ));
        }
    }

    if !journal.source_refs_written && journal.source_after_refs_hash != SOURCE_KEPT {
        let current = disk_hash(root, &journal.source);
        if current.as_deref() == Some(journal.source_after_refs_hash.as_str()) {
            journal.source_refs_written = true;
            journal.source_refs_skipped = None;
            save_journal(journal_dir, journal)?;
        } else if current.as_deref() == Some(journal.source_before_hash.as_str()) {
            if journal.source_after_refs_hash == journal.source_before_hash {
                journal.source_refs_written = true;
                journal.source_refs_skipped = None;
            } else {
                match write_revision_with_lock(
                    root,
                    &journal.source,
                    &journal.source_after_refs,
                    &journal.source_before_hash,
                    save_lock,
                ) {
                    Ok(true) => {
                        journal.source_refs_written = true;
                        journal.source_refs_skipped = None;
                        written_hashes.insert(
                            journal.source.clone(),
                            journal.source_after_refs_hash.clone(),
                        );
                    }
                    Ok(false) => match disk_hash(root, &journal.source).as_deref() {
                        Some(hash) if hash == journal.source_after_refs_hash => {
                            journal.source_refs_written = true;
                            journal.source_refs_skipped = None;
                        }
                        Some(hash) if hash == journal.source_after_remove_hash => {
                            journal.source_refs_written = true;
                            journal.source_removed = true;
                            journal.source_refs_skipped = None;
                        }
                        _ => {
                            journal.source_refs_skipped =
                                Some("source changed after the destination commit".into());
                        }
                    },
                    Err(error) => journal.source_refs_skipped = Some(error.to_string()),
                }
            }
            save_journal(journal_dir, journal)?;
        } else {
            journal.source_refs_skipped =
                Some("source changed after the destination commit".into());
            save_journal(journal_dir, journal)?;
        }
    }

    for index in 0..journal.referrers.len() {
        // No planned hash means the referrer could not be read; leave it alone.
        if journal.referrers[index].done || journal.referrers[index].before_hash.is_empty() {
            continue;
        }
        let note = journal.referrers[index].note.clone();
        let before_hash = journal.referrers[index].before_hash.clone();
        let after_hash = journal.referrers[index].after_hash.clone();
        let current = disk_hash(root, &note);
        if current.as_deref() == Some(after_hash.as_str()) {
            journal.referrers[index].done = true;
            journal.referrers[index].skipped = None;
        } else if current.as_deref() == Some(before_hash.as_str()) {
            match write_revision_with_lock(
                root,
                &note,
                &journal.referrers[index].after,
                &before_hash,
                save_lock,
            ) {
                Ok(true) => {
                    journal.referrers[index].done = true;
                    journal.referrers[index].skipped = None;
                    written_hashes.insert(note.clone(), after_hash.clone());
                }
                Ok(false) => {
                    if disk_hash(root, &note).as_deref() == Some(after_hash.as_str()) {
                        journal.referrers[index].done = true;
                        journal.referrers[index].skipped = None;
                    } else {
                        journal.referrers[index].skipped =
                            Some("referrer changed during the move".into());
                    }
                }
                Err(error) => journal.referrers[index].skipped = Some(error.to_string()),
            }
        } else {
            journal.referrers[index].skipped =
                Some("referrer changed after the move was planned".into());
        }
        save_journal(journal_dir, journal)?;
    }

    if !journal.source_removed && journal.source_after_refs_hash != SOURCE_KEPT {
        let destination_contains_anchor = destination_has_anchor(root, journal);
        if !destination_contains_anchor {
            journal.source_refs_skipped =
                Some("destination no longer contains the moved block anchor".into());
            save_journal(journal_dir, journal)?;
        } else {
            let current = disk_hash(root, &journal.source);
            if current.as_deref() == Some(journal.source_after_remove_hash.as_str()) {
                journal.source_removed = true;
                journal.source_refs_skipped = None;
                save_journal(journal_dir, journal)?;
            } else if current.as_deref() == Some(journal.source_after_refs_hash.as_str()) {
                match write_revision_with_lock(
                    root,
                    &journal.source,
                    &journal.source_after_remove,
                    &journal.source_after_refs_hash,
                    save_lock,
                ) {
                    Ok(true) => {
                        journal.source_removed = true;
                        journal.source_refs_skipped = None;
                        written_hashes.insert(
                            journal.source.clone(),
                            journal.source_after_remove_hash.clone(),
                        );
                    }
                    Ok(false) => {
                        if disk_hash(root, &journal.source).as_deref()
                            == Some(journal.source_after_remove_hash.as_str())
                        {
                            journal.source_removed = true;
                            journal.source_refs_skipped = None;
                        } else {
                            journal.source_refs_skipped =
                                Some("source changed before block removal".into());
                        }
                    }
                    Err(error) => journal.source_refs_skipped = Some(error.to_string()),
                }
                save_journal(journal_dir, journal)?;
            } else {
                journal.source_refs_skipped = Some("source changed before block removal".into());
                save_journal(journal_dir, journal)?;
            }
        }
    }

    if journal.source_removed && !journal.identity_transitioned {
        match record_identity_transition(root, catalog, journal) {
            Ok(()) => {
                journal.identity_transitioned = true;
                journal.identity_error = None;
            }
            Err(error) => {
                if journal.identity_attempts > 0 {
                    journal.identity_error = Some(error.to_string());
                }
                journal.identity_attempts = journal.identity_attempts.saturating_add(1);
            }
        }
        save_journal(journal_dir, journal)?;
    }

    let mut report = report_for(vault, journal);
    report.written_hashes = written_hashes;
    if report.state == BlockMoveState::Completed
        && !report.catalog_pending
        && !report.sweep_pending
        && report.skipped_referrers.is_empty()
    {
        let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
    }
    Ok(report)
}

/// Refuses an operation that has to write a read-only note (REQ-STO-29).
pub(super) fn refuse_read_only(root: &Path, notes: &[&String]) -> Result<()> {
    match notes
        .iter()
        .find(|note| crate::note::is_read_only(&root.join(note)))
    {
        Some(note) => Err(Error::ReadOnlyFile(note.to_string())),
        None => Ok(()),
    }
}
