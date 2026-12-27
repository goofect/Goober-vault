//! Committing a reviewed move, and finishing, resuming or dismissing one that stopped.

use std::fs;
use std::io;
use std::ops::Range;
use std::path::Path;
use std::sync::Mutex;

use uuid::Uuid;

use crate::catalog::{BlockFingerprint, Catalog};
use crate::index::IndexReader;
use crate::markdown::{Analysis, analyze};
use crate::source_offset::SourceOffsetMap;
use crate::vault::Vault;
use crate::{Error, Result};

use super::drive::{
    destination_has_anchor, drive_journal, record_identity_transition, refuse_read_only,
    renumbered_twins, report_for,
};
use super::journal::{
    disk_hash, journal_path, read_journals, save_journal, validate_journal_dir,
    validate_journal_paths, write_revision_with_lock,
};
use super::links::{
    apply_patches, indexed_referrers, matching_extracted_link_patches, matching_link_patches,
    shift_before,
};
use super::spans::{block_span, descendants, hash, removal_range, require_own_line};
use super::{
    BlockMoveChangedNote, BlockMoveFinish, BlockMovePlan, BlockMoveReport, BlockMoveState,
    ExtractedLinkContext, IncompleteBlockMove, JOURNAL_VERSION, LinkPatch, MoveJournal,
    NoteRewrite, SOURCE_KEPT, io_error, structure,
};

/// Commits a previously reviewed plan. All named revisions are checked before the
/// destination write; races after that commit point are skipped and reported.
pub fn commit_block_move(
    vault: &Vault,
    catalog: &Catalog,
    journal_dir: &Path,
    plan: BlockMovePlan,
) -> Result<BlockMoveReport> {
    validate_journal_dir(vault.root(), journal_dir)?;
    for (path, expected) in std::iter::once((
        plan.summary.source.note.as_str(),
        &plan.summary.source_revision,
    ))
    .chain(std::iter::once((
        plan.summary.destination.note.as_str(),
        &plan.summary.destination_revision,
    )))
    .chain(
        plan.summary
            .referrers
            .iter()
            .filter(|referrer| {
                referrer.note != plan.summary.source.note
                    && referrer.note != plan.summary.destination.note
            })
            .map(|referrer| (referrer.note.as_str(), &referrer.revision)),
    ) {
        let current = vault.read_note(path)?;
        if current.revision.hash != expected.hash {
            return Err(Error::StalePlan(format!(
                "'{path}' changed after the move was planned; review a new plan"
            )));
        }
    }
    refuse_read_only(
        vault.root(),
        &[&plan.summary.source.note, &plan.summary.destination.note],
    )?;
    let mut journal = plan.journal;
    validate_journal_paths(vault.root(), &journal)?;
    catalog.refresh()?;
    journal.twins = renumbered_twins(vault, catalog, &journal)?;
    save_journal(journal_dir, &journal)?;
    drive_journal(vault, journal_dir, catalog, &mut journal, None)
}

/// Lists moves left in the local journal after a crash or a stale referrer.
pub fn incomplete_block_moves(journal_dir: &Path) -> Result<Vec<IncompleteBlockMove>> {
    read_journals(journal_dir)?
        .into_iter()
        .map(|(_, journal)| {
            let mut pending_notes = journal
                .referrers
                .iter()
                .filter(|edit| !edit.done)
                .map(|edit| edit.note.clone())
                .collect::<Vec<_>>();
            if !journal.source_removed {
                pending_notes.push(journal.source.clone());
            }
            if !journal.identity_transitioned {
                pending_notes.push(journal.destination.clone());
            }
            pending_notes.sort();
            pending_notes.dedup();
            let reason = journal
                .source_refs_skipped
                .clone()
                .or_else(|| {
                    journal
                        .referrers
                        .iter()
                        .find_map(|edit| edit.skipped.clone())
                })
                .or_else(|| {
                    journal
                        .sweep_referrers
                        .iter()
                        .find_map(|edit| edit.skipped.clone())
                })
                .or_else(|| journal.identity_error.clone())
                .or_else(|| journal.sweep_error.clone())
                .or_else(|| {
                    (!journal.identity_transitioned)
                        .then(|| "catalog identity transition is pending".into())
                })
                .or_else(|| {
                    journal
                        .sweep_pending
                        .then(|| "background referrer sweep is pending".into())
                })
                .unwrap_or_else(|| "move needs recovery".into());
            Ok(IncompleteBlockMove {
                move_id: journal.move_id,
                source: journal.source,
                destination: journal.destination,
                anchor: journal.anchor,
                reason,
                pending_notes,
            })
        })
        .collect()
}

pub(super) fn refresh_referrers(
    vault: &Vault,
    reader: &IndexReader,
    journal: &mut MoveJournal,
) -> Result<()> {
    let anchors = journal.moved_anchors();
    let mut paths = indexed_journal_referrers(reader, vault, journal, &anchors)?;
    paths.extend(
        journal
            .referrers
            .iter()
            .filter(|edit| !edit.done)
            .map(|edit| edit.note.clone()),
    );

    let old = std::mem::take(&mut journal.referrers);
    let mut refreshed = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for note in paths {
        if note == journal.source {
            continue;
        }
        let prior = old.iter().find(|edit| edit.note == note);
        let read = match vault.read_note(&note) {
            Ok(file) => match file.text() {
                Some(_) => Ok(file),
                None => Err(Error::InvalidEncoding(note.clone())),
            },
            Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => continue,
            Err(Error::NotInVault(_)) => continue,
            Err(error) => Err(error),
        };
        let file = match read {
            Ok(file) => file,
            Err(error) => {
                // Evicted or not UTF-8: list it as pending and carry on with the others.
                seen.insert(note.clone());
                refreshed.push(NoteRewrite {
                    note,
                    before_hash: String::new(),
                    after_hash: String::new(),
                    after: String::new(),
                    done: false,
                    skipped: Some(error.to_string()),
                });
                continue;
            }
        };
        let text = file.text().unwrap_or_default();
        let patches = matching_journal_link_patches(vault, &note, text, journal, None);
        seen.insert(note.clone());
        if patches.is_empty() {
            if let Some(prior) = prior.filter(|edit| edit.done) {
                refreshed.push(prior.clone());
            }
            continue;
        }
        let after = apply_patches(text, &patches)?;
        refreshed.push(NoteRewrite {
            note,
            before_hash: file.revision.hash,
            after_hash: hash(&after),
            after,
            done: false,
            skipped: None,
        });
    }
    refreshed.extend(
        old.into_iter()
            .filter(|edit| edit.done && !seen.contains(&edit.note)),
    );
    refreshed.sort_by(|left, right| left.note.cmp(&right.note));
    journal.referrers = refreshed;
    Ok(())
}

pub(super) fn indexed_journal_referrers(
    reader: &IndexReader,
    vault: &Vault,
    journal: &MoveJournal,
    anchors: &[String],
) -> Result<std::collections::BTreeSet<String>> {
    let mut paths = indexed_referrers(reader, vault, &journal.source, anchors)?
        .into_keys()
        .collect::<std::collections::BTreeSet<_>>();
    if journal.destination_create_only && !journal.extracted_headings.is_empty() {
        paths.extend(
            reader
                .backlinks(vault, &journal.source)?
                .into_iter()
                .map(|backlink| backlink.source_path),
        );
    }
    Ok(paths)
}

pub(super) fn matching_journal_link_patches(
    vault: &Vault,
    note: &str,
    text: &str,
    journal: &MoveJournal,
    excluded: Option<&Range<usize>>,
) -> Vec<LinkPatch> {
    if journal.destination_create_only {
        let context = ExtractedLinkContext {
            source_note: journal.source.clone(),
            destination: journal.destination.clone(),
            anchors: journal
                .source_anchor
                .iter()
                .chain(
                    journal
                        .children
                        .iter()
                        .filter_map(|child| child.anchor.as_ref()),
                )
                .cloned()
                .collect::<Vec<_>>(),
            headings: journal.extracted_headings.clone(),
            earlier_headings: journal.earlier_headings.clone(),
        };
        matching_extracted_link_patches(vault, note, text, &context, excluded)
    } else {
        matching_link_patches(
            vault,
            note,
            text,
            &journal.source,
            &journal.destination,
            &journal.moved_anchors(),
            excluded,
        )
    }
}

/// Leaves the source block where it is: no planned write can match this hash.
pub(super) fn keep_source_block(journal: &mut MoveJournal, reason: &str) {
    journal.source_after_refs_hash = SOURCE_KEPT.into();
    journal.source_refs_written = false;
    journal.source_refs_skipped = Some(reason.into());
}

/// Whether every non-blank line of `current` is also a line of `kept`, so `current` holds
/// nothing the planned removal would not have left.
pub(super) fn only_removals(kept: &str, current: &str) -> bool {
    let mut unused = std::collections::HashMap::<&str, usize>::new();
    for line in kept.split(['\r', '\n']) {
        *unused.entry(line).or_default() += 1;
    }
    current
        .split(['\r', '\n'])
        .filter(|line| !line.trim().is_empty())
        .all(|line| match unused.get_mut(line) {
            Some(count) if *count > 0 => {
                *count -= 1;
                true
            }
            _ => false,
        })
}

pub(super) fn refresh_source_steps(vault: &Vault, journal: &mut MoveJournal) -> Result<()> {
    let file = match vault.read_note(&journal.source) {
        Ok(file) => file,
        Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            journal.source_removed = true;
            return Ok(());
        }
        Err(Error::NotInVault(_)) => {
            journal.source_removed = true;
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    let source = file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(journal.source.clone()))?;
    if journal.destination_create_only {
        if file.revision.hash == journal.source_after_remove_hash {
            journal.source_refs_written = true;
            journal.source_refs_skipped = None;
            journal.source_removed = true;
        } else if file.revision.hash != journal.source_before_hash
            && file.revision.hash != journal.source_after_refs_hash
        {
            keep_source_block(
                journal,
                "the source note changed after the extraction commit",
            );
        } else if !journal.structure_checked {
            keep_source_block(
                journal,
                "an earlier version planned this extraction; the source was left as it is",
            );
        }
        return Ok(());
    }
    let analysis = analyze(source);
    let fingerprints =
        crate::fingerprint::block_fingerprints_in(vault.root(), &journal.source, source, &analysis);
    let candidates = analysis
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(ordinal, block)| {
            let is_same = if let Some(anchor) = journal.source_anchor.as_deref() {
                block.anchor_status == Some(crate::markdown::AnchorStatus::Primary)
                    && block
                        .anchor
                        .as_deref()
                        .is_some_and(|found| found.eq_ignore_ascii_case(anchor))
            } else {
                fingerprints.get(ordinal) == Some(&journal.source_fingerprint)
            };
            is_same.then_some(ordinal)
        })
        .collect::<Vec<_>>();
    match candidates.as_slice() {
        [] => {
            // Gone only if nothing here is new: an edited block that no longer matches
            // must not pass for a removed one.
            let patches = matching_link_patches(
                vault,
                &journal.source,
                source,
                &journal.source,
                &journal.destination,
                &journal.moved_anchors(),
                None,
            );
            if only_removals(
                &journal.source_after_remove,
                &apply_patches(source, &patches)?,
            ) {
                journal.source_removed = true;
            } else {
                keep_source_block(journal, "the source block changed after the move commit");
            }
            return Ok(());
        }
        [ordinal] => {
            let block = &analysis.blocks[*ordinal];
            let span = block_span(source, block, true)?;
            // Hashed from the block itself, as journals planned before whole lines were cut.
            let text = block.byte_start as usize..span.end;
            let unchanged = if journal.source_block_hash.is_empty() {
                fingerprints[*ordinal].content_hash == journal.source_fingerprint.content_hash
            } else {
                hash(source[text].trim_end()) == journal.source_block_hash
            };
            if !unchanged {
                // Removing it now would delete the edit: the destination has the old text.
                keep_source_block(journal, "the source block changed after the move commit");
                return Ok(());
            }
            let patches = matching_link_patches(
                vault,
                &journal.source,
                source,
                &journal.source,
                &journal.destination,
                &journal.moved_anchors(),
                Some(&span),
            );
            let after_refs = apply_patches(source, &patches)?;
            let removal = removal_range(source, &span);
            let start = shift_before(removal.start, &patches);
            let end = shift_before(removal.end, &patches);
            let offsets = SourceOffsetMap::new(after_refs.as_bytes())
                .map_err(|error| Error::UnsafePatch(error.to_string()))?;
            let after_remove = offsets
                .apply_source_edit(start..end, "")
                .map_err(|error| Error::UnsafePatch(error.to_string()))?;
            if require_own_line(source, block).is_err()
                || !structure::keeps_blocks(&after_refs, &after_remove, &(start..end), 0)
            {
                keep_source_block(
                    journal,
                    "removing the block would now change other blocks; it was left in place",
                );
                return Ok(());
            }
            journal.source_fingerprint = fingerprints[*ordinal].clone();
            // The block's text is unchanged, so its nested blocks are in the same order.
            for (child, nested) in journal
                .children
                .iter_mut()
                .zip(descendants(&analysis, *ordinal))
            {
                child.fingerprint = fingerprints[nested].clone();
            }
            journal.source_before_hash = file.revision.hash;
            journal.source_after_refs_hash = hash(&after_refs);
            journal.source_after_refs = after_refs;
            journal.source_after_remove_hash = hash(&after_remove);
            journal.source_after_remove = after_remove;
            journal.source_refs_written = false;
            journal.source_refs_skipped = None;
            journal.source_removed = false;
        }
        _ => {
            keep_source_block(
                journal,
                "the source block is ambiguous after the move commit; it was left in place",
            );
        }
    }
    Ok(())
}

pub(super) fn resume_journal(
    vault: &Vault,
    journal_dir: &Path,
    catalog: &Catalog,
    reader: &IndexReader,
    journal: &mut MoveJournal,
    save_lock: Option<&Mutex<()>>,
) -> Result<BlockMoveReport> {
    validate_journal_paths(vault.root(), journal)?;
    // The destination may have been written without the journal saying so.
    let written = journal.destination_written
        || disk_hash(vault.root(), &journal.destination).as_deref()
            == Some(journal.destination_after_hash.as_str())
        || (!journal.destination_create_only && destination_has_anchor(vault.root(), journal));
    if !written && !journal.structure_checked {
        // An older plan that never reached the commit point. Writing it now could damage
        // either note, so it is dropped with both as they are.
        let path = journal_path(journal_dir, &journal.move_id);
        fs::remove_file(&path).map_err(|error| io_error(&path, error))?;
        return Err(Error::StalePlan(
            "this move was planned by an earlier version; plan it again".into(),
        ));
    }
    if written {
        journal.destination_written = true;
    }
    if journal.destination_written {
        refresh_referrers(vault, reader, journal)?;
        if !journal.source_removed {
            refresh_source_steps(vault, journal)?;
        }
        if journal.source_removed
            && journal.referrers.iter().all(|edit| edit.done)
            && !journal.moved_anchors().is_empty()
        {
            journal.sweep_pending = true;
        }
        save_journal(journal_dir, journal)?;
    }
    drive_journal(vault, journal_dir, catalog, journal, save_lock)
}

/// Rewrites indexed leftovers after the main move has committed. It never takes the
/// session save lock during the index lookup or scan; each note is written only if the
/// revision just read still matches.
pub fn sweep_block_move(
    vault: &Vault,
    reader: &IndexReader,
    journal_dir: &Path,
    move_id: &str,
) -> Result<BlockMoveReport> {
    sweep_block_move_inner(vault, reader, journal_dir, move_id, None)
}

pub(crate) fn sweep_block_move_with_save_lock(
    vault: &Vault,
    reader: &IndexReader,
    journal_dir: &Path,
    move_id: &str,
    save_lock: &Mutex<()>,
) -> Result<BlockMoveReport> {
    sweep_block_move_inner(vault, reader, journal_dir, move_id, Some(save_lock))
}

pub(super) fn sweep_block_move_inner(
    vault: &Vault,
    reader: &IndexReader,
    journal_dir: &Path,
    move_id: &str,
    save_lock: Option<&Mutex<()>>,
) -> Result<BlockMoveReport> {
    validate_journal_dir(vault.root(), journal_dir)?;
    if Uuid::parse_str(move_id).is_err() {
        return Err(Error::Catalog("block move ID is invalid".into()));
    }
    let path = journal_path(journal_dir, move_id);
    let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
    let mut journal: MoveJournal = serde_json::from_slice(&bytes).map_err(|error| Error::Io {
        path: path.clone(),
        source: io::Error::other(error),
    })?;
    if journal.version != JOURNAL_VERSION || journal.move_id != move_id {
        return Err(Error::Catalog(
            "block move journal version or ID is invalid".into(),
        ));
    }
    if !journal.sweep_pending
        || !journal.source_removed
        || journal.referrers.iter().any(|edit| !edit.done)
    {
        return Ok(report_for(vault, &journal));
    }
    let anchors = journal.moved_anchors();
    if anchors.is_empty()
        && (!journal.destination_create_only || journal.extracted_headings.is_empty())
    {
        journal.sweep_pending = false;
        save_journal(journal_dir, &journal)?;
        return Ok(report_for(vault, &journal));
    }

    let mut notes = match indexed_journal_referrers(reader, vault, &journal, &anchors) {
        Ok(referrers) => {
            journal.sweep_error = None;
            referrers
        }
        Err(error) => {
            journal.sweep_error = Some(error.to_string());
            journal.sweep_pending = true;
            save_journal(journal_dir, &journal)?;
            return Ok(report_for(vault, &journal));
        }
    };
    notes.extend(
        journal
            .sweep_referrers
            .iter()
            .filter(|edit| !edit.done)
            .map(|edit| edit.note.clone()),
    );

    let old = std::mem::take(&mut journal.sweep_referrers);
    let mut updated = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut wrote_any = false;
    let mut sweep_written_hashes = std::collections::BTreeMap::new();
    for note in notes {
        let prior = old.iter().find(|edit| edit.note == note);
        let file = match vault.read_note(&note) {
            Ok(file) => file,
            Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                seen.insert(note.clone());
                continue;
            }
            Err(Error::NotInVault(_)) => {
                seen.insert(note.clone());
                continue;
            }
            Err(error) => {
                seen.insert(note.clone());
                updated.push(NoteRewrite {
                    note,
                    before_hash: String::new(),
                    after_hash: String::new(),
                    after: String::new(),
                    done: false,
                    skipped: Some(format!("could not read referrer during sweep: {error}")),
                });
                continue;
            }
        };
        let Some(text) = file.text() else {
            seen.insert(note.clone());
            updated.push(NoteRewrite {
                note,
                before_hash: file.revision.hash.clone(),
                after_hash: file.revision.hash,
                after: String::new(),
                done: false,
                skipped: Some("referrer is not valid UTF-8".into()),
            });
            continue;
        };
        let patches = matching_journal_link_patches(vault, &note, text, &journal, None);
        seen.insert(note.clone());
        if patches.is_empty() {
            if let Some(prior) = prior.filter(|edit| edit.done) {
                updated.push(prior.clone());
            }
            continue;
        }
        let after = match apply_patches(text, &patches) {
            Ok(after) => after,
            Err(error) => {
                updated.push(NoteRewrite {
                    note,
                    before_hash: file.revision.hash.clone(),
                    after_hash: file.revision.hash.clone(),
                    after: text.to_string(),
                    done: false,
                    skipped: Some(error.to_string()),
                });
                continue;
            }
        };
        let after_hash = hash(&after);
        match write_revision_with_lock(vault.root(), &note, &after, &file.revision.hash, save_lock)
        {
            Ok(true) => {
                wrote_any = true;
                sweep_written_hashes.insert(note.clone(), after_hash.clone());
                updated.push(NoteRewrite {
                    note,
                    before_hash: file.revision.hash,
                    after_hash,
                    after,
                    done: true,
                    skipped: None,
                });
            }
            Ok(false) => updated.push(NoteRewrite {
                note,
                before_hash: file.revision.hash.clone(),
                after_hash,
                after,
                done: false,
                skipped: Some("referrer changed during the background sweep".into()),
            }),
            Err(error) => updated.push(NoteRewrite {
                note,
                before_hash: file.revision.hash.clone(),
                after_hash,
                after,
                done: false,
                skipped: Some(error.to_string()),
            }),
        }
    }
    updated.extend(
        old.into_iter()
            .filter(|edit| edit.done && !seen.contains(&edit.note)),
    );
    updated.sort_by(|left, right| left.note.cmp(&right.note));
    journal.sweep_referrers = updated;
    // A successful write must be indexed before the next pass decides the sweep is clear.
    journal.sweep_pending = wrote_any;
    save_journal(journal_dir, &journal)?;
    let mut report = report_for(vault, &journal);
    report.sweep_written_hashes = sweep_written_hashes;
    if report.state == BlockMoveState::Completed
        && !report.catalog_pending
        && !report.sweep_pending
        && report.skipped_referrers.is_empty()
    {
        let _ = fs::remove_file(journal_path(journal_dir, &journal.move_id));
    }
    Ok(report)
}

/// Resumes one journal by rechecking current source and referrer contents. This may add
/// indexed referrers and never overwrites a note without its latest revision hash.
pub fn resume_block_move(
    vault: &Vault,
    reader: &IndexReader,
    catalog: &Catalog,
    journal_dir: &Path,
    move_id: &str,
) -> Result<BlockMoveReport> {
    resume_block_move_inner(vault, reader, catalog, journal_dir, move_id, None)
}

pub(crate) fn resume_block_move_with_save_lock(
    vault: &Vault,
    reader: &IndexReader,
    catalog: &Catalog,
    journal_dir: &Path,
    move_id: &str,
    save_lock: &Mutex<()>,
) -> Result<BlockMoveReport> {
    resume_block_move_inner(
        vault,
        reader,
        catalog,
        journal_dir,
        move_id,
        Some(save_lock),
    )
}

pub(super) fn resume_block_move_inner(
    vault: &Vault,
    reader: &IndexReader,
    catalog: &Catalog,
    journal_dir: &Path,
    move_id: &str,
    save_lock: Option<&Mutex<()>>,
) -> Result<BlockMoveReport> {
    let mut journal = load_journal(vault.root(), journal_dir, move_id)?;
    resume_journal(vault, journal_dir, catalog, reader, &mut journal, save_lock)
}

pub(super) fn load_journal(root: &Path, journal_dir: &Path, move_id: &str) -> Result<MoveJournal> {
    validate_journal_dir(root, journal_dir)?;
    if Uuid::parse_str(move_id).is_err() {
        return Err(Error::Catalog("block move ID is invalid".into()));
    }
    let path = journal_path(journal_dir, move_id);
    let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
    let journal: MoveJournal = serde_json::from_slice(&bytes).map_err(|error| Error::Io {
        path: path.clone(),
        source: io::Error::other(error),
    })?;
    if journal.version != JOURNAL_VERSION || journal.move_id != move_id {
        return Err(Error::Catalog(
            "block move journal version or ID is invalid".into(),
        ));
    }
    Ok(journal)
}

/// The notes Finish would still write that are no longer at a revision the journal recorded.
pub(super) fn changed_since_journal(
    root: &Path,
    journal: &MoveJournal,
) -> Vec<BlockMoveChangedNote> {
    let mut steps: Vec<(&str, Vec<&str>)> = Vec::new();
    if !journal.destination_written {
        let hashes = [
            &journal.destination_before_hash,
            &journal.destination_after_hash,
        ];
        steps.push((&journal.destination, hashes.map(String::as_str).to_vec()));
    }
    if !journal.source_removed {
        let hashes = [
            &journal.source_before_hash,
            &journal.source_after_refs_hash,
            &journal.source_after_remove_hash,
        ];
        steps.push((&journal.source, hashes.map(String::as_str).to_vec()));
    }
    for edit in journal.referrers.iter().filter(|edit| !edit.done) {
        steps.push((&edit.note, vec![&edit.before_hash, &edit.after_hash]));
    }
    let mut changed = std::collections::BTreeMap::new();
    for (note, expected) in steps {
        // A note that cannot be read has no hash, so it always needs confirmation.
        let hash = disk_hash(root, note).unwrap_or_default();
        if hash.is_empty() || !expected.contains(&hash.as_str()) {
            changed.insert(note.to_string(), hash);
        }
    }
    changed
        .into_iter()
        .map(|(note, hash)| BlockMoveChangedNote { note, hash })
        .collect()
}

/// Finishes an incomplete move (D131). Nothing is written while a note it would change is at
/// a revision neither the journal nor `confirmed` (note to hash) names.
pub(crate) fn finish_block_move_with_save_lock(
    vault: &Vault,
    reader: &IndexReader,
    catalog: &Catalog,
    journal_dir: &Path,
    move_id: &str,
    confirmed: &std::collections::BTreeMap<String, String>,
    save_lock: Option<&Mutex<()>>,
) -> Result<BlockMoveFinish> {
    let mut journal = load_journal(vault.root(), journal_dir, move_id)?;
    validate_journal_paths(vault.root(), &journal)?;
    let changed = changed_since_journal(vault.root(), &journal);
    if changed
        .iter()
        .any(|note| confirmed.get(&note.note) != Some(&note.hash))
    {
        return Ok(BlockMoveFinish::Changed { notes: changed });
    }
    let report = resume_journal(vault, journal_dir, catalog, reader, &mut journal, save_lock)?;
    Ok(BlockMoveFinish::Finished { report })
}

/// Drops an incomplete move (D131) without writing any note. Past the commit point both
/// copies stay, and the destination keeps the block's catalog ID.
pub fn dismiss_block_move(
    vault: &Vault,
    catalog: &Catalog,
    journal_dir: &Path,
    move_id: &str,
) -> Result<()> {
    let journal = load_journal(vault.root(), journal_dir, move_id)?;
    validate_journal_paths(vault.root(), &journal)?;
    // The anchor is new to both notes, so finding it there means the destination was written.
    if !journal.identity_transitioned && destination_has_anchor(vault.root(), &journal) {
        record_identity_transition(vault.root(), catalog, &journal)?;
    }
    let path = journal_path(journal_dir, move_id);
    fs::remove_file(&path).map_err(|error| io_error(&path, error))
}

/// Replays every known block-move journal during session startup. Incomplete moves remain
/// durable and visible to `incomplete_block_moves` for a later retry.
pub fn recover_block_moves(
    vault: &Vault,
    catalog: &Catalog,
    reader: &IndexReader,
    journal_dir: &Path,
) -> Result<Vec<BlockMoveReport>> {
    validate_journal_dir(vault.root(), journal_dir)?;
    let mut reports = Vec::new();
    for (_, mut journal) in read_journals(journal_dir)? {
        match resume_journal(vault, journal_dir, catalog, reader, &mut journal, None) {
            Ok(report) => reports.push(report),
            Err(Error::StalePlan(_)) if !journal.destination_written => {
                // The journal was written, but the commit point was never reached. Drop
                // the stale plan and let the UI create a fresh one.
            }
            Err(error) => {
                // One unreadable note must not stop the vault from opening. The journal
                // on disk stays for a later retry.
                journal.source_refs_skipped = Some(error.to_string());
                let mut report = report_for(vault, &journal);
                report.state = BlockMoveState::Incomplete;
                reports.push(report);
            }
        }
    }
    Ok(reports)
}

pub(super) fn unique_move_anchor(
    fingerprint: &BlockFingerprint,
    source: &Analysis,
    source_ordinal: usize,
    destination: &Analysis,
) -> Result<String> {
    let limit = source
        .blocks
        .len()
        .saturating_add(destination.blocks.len())
        .min(u32::MAX as usize) as u32;
    for collision in 0..=limit {
        let candidate = crate::metadata::portable_anchor(fingerprint, collision)?;
        let source_used = source.blocks.iter().enumerate().any(|(ordinal, block)| {
            ordinal != source_ordinal
                && block
                    .anchor
                    .as_deref()
                    .is_some_and(|anchor| anchor.eq_ignore_ascii_case(&candidate))
        });
        let destination_used = destination.blocks.iter().any(|block| {
            block
                .anchor
                .as_deref()
                .is_some_and(|anchor| anchor.eq_ignore_ascii_case(&candidate))
        });
        if !source_used && !destination_used {
            return Ok(candidate);
        }
    }
    Err(Error::UnsafePatch(
        "could not find a unique portable anchor for the move".into(),
    ))
}
