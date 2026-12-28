//! Note saves, task toggles, line endings, portable blocks and block moves.

use super::*;

impl VaultSession {
    /// Has the note changed on disk since `base` was read? Reads and hashes the file now;
    /// does not depend on the watcher.
    pub fn check_note(&self, path: &str, base: &Revision) -> Result<NoteState> {
        match self.vault().read_note(path) {
            Ok(f) if f.revision.hash == base.hash => Ok(NoteState::Unchanged),
            Ok(f) => Ok(NoteState::Changed { disk: f.revision }),
            Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
                Ok(NoteState::Missing)
            }
            Err(Error::NotInVault(_)) => Ok(NoteState::Missing),
            Err(e) => Err(e),
        }
    }

    /// The app's save path. Checks `base` against the file on disk, writes atomically,
    /// then queues that version for indexing directly: the watcher is not relied on to
    /// notice the app's own writes.
    pub fn save_note(&self, path: &str, text: &str, base: &Revision) -> Result<SaveOutcome> {
        self.save_note_keeping(path, text, base, None)
    }

    fn save_note_keeping(
        &self,
        path: &str,
        text: &str,
        base: &Revision,
        kept: Option<&[crate::source_offset::Kept]>,
    ) -> Result<SaveOutcome> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let vault = self.vault();
        // Asked for, as the save is: an evicted note must not lose its block identities.
        let old_source = vault
            .open_note(path)
            .ok()
            .and_then(|file| file.text().map(str::to_string));
        let hash = blake3::hash(text.as_bytes()).to_hex().to_string();
        if hash != base.hash {
            self.shared
                .pending_saves
                .lock()
                .unwrap()
                .insert(path.to_string(), hash.clone());
        }
        self.shared.touched.lock().unwrap().insert(path.to_string());
        let outcome = vault.save_note(path, text, base);
        match &outcome {
            Ok(SaveOutcome::Saved { revision }) if revision.hash != base.hash => {
                self.mark_live_saved(path, text);
                let identity_result = if let Some(old_source) = old_source {
                    self.shared.catalog.refresh().and_then(|_| {
                        let before = crate::metadata::snapshot_block_identities(
                            &self.shared.catalog,
                            path,
                            &old_source,
                        );
                        let edit = crate::metadata::AppEdit { kept, target: None };
                        crate::metadata::carry_app_edit(
                            &self.shared.catalog,
                            &before,
                            path,
                            text,
                            edit,
                        )
                    })
                } else {
                    Ok(())
                };
                self.enqueue(Job::Saved);
                // The write is committed and the file is the source of truth: a catalog
                // problem is reported, never turned into a failed save.
                if let Err(error) = identity_result {
                    self.report_identity_failure(path, &error);
                }
            }
            Ok(SaveOutcome::Saved { .. }) => self.mark_live_saved(path, text),
            _ => {
                let mut pending = self.shared.pending_saves.lock().unwrap();
                if pending.get(path) == Some(&hash) {
                    pending.remove(path);
                }
            }
        }
        outcome
    }

    pub fn toggle_task(&self, path: &str, base: &Revision, block_id: &str) -> Result<SaveOutcome> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        self.shared.touched.lock().unwrap().insert(path.to_string());
        let task_statuses = crate::metadata::TaskStatusMap::load(&self.shared.root);
        let edit = crate::metadata::toggle_task(
            &self.vault(),
            &self.shared.catalog,
            path,
            base,
            block_id,
            &task_statuses,
        )?;
        self.finish_edit(path, base, edit)
    }

    pub fn normalize_line_endings(&self, path: &str, base: &Revision) -> Result<SaveOutcome> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        self.shared.touched.lock().unwrap().insert(path.to_string());
        let edit = crate::metadata::normalize_line_endings(&self.vault(), path, base)?;
        self.finish_edit(path, base, edit)
    }

    /// Adds or reuses an authored block anchor through the serialized, revision-checked
    /// core write path. The Host can expose this after the consumer contract is accepted.
    pub fn make_block_portable(
        &self,
        path: &str,
        base: &Revision,
        block_id: &str,
    ) -> Result<crate::metadata::PortableEdit> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        self.shared.touched.lock().unwrap().insert(path.to_string());
        let edit = crate::metadata::make_block_portable(
            &self.vault(),
            &self.shared.catalog,
            path,
            base,
            block_id,
        )?;
        if let crate::metadata::PortableEdit::Saved { revision, .. } = &edit {
            if revision.hash != base.hash {
                self.shared
                    .pending_saves
                    .lock()
                    .unwrap()
                    .insert(path.to_string(), revision.hash.clone());
            }
            self.enqueue(Job::Saved);
        }
        if let crate::metadata::PortableEdit::Saved {
            identity_warning: Some(warning),
            ..
        } = &edit
        {
            self.report_identity_failure(path, warning);
        }
        Ok(edit)
    }

    /// Creates a read-only move plan bound to the current source, destination, and
    /// referrer revisions. The caller keeps this opaque plan until commit or discard.
    pub fn plan_block_move(
        &self,
        source: &crate::index::BlockRef,
        destination: BlockMoveDestination,
        expected_source: &Revision,
        expected_destination: &Revision,
    ) -> Result<BlockMovePlan> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        let reader = self.shared.reader.lock().unwrap();
        crate::block_ops::plan_block_move(
            &vault,
            &self.shared.catalog,
            &reader,
            source,
            destination,
            expected_source,
            expected_destination,
        )
    }

    /// Commits a reviewed cross-note block move and queues all changed notes for indexing.
    pub fn commit_block_move(&self, plan: BlockMovePlan) -> Result<BlockMoveReport> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        {
            let _published = self.shared.published.read().unwrap();
            let vault = self.vault();
            let reader = self.shared.reader.lock().unwrap();
            let actual = crate::block_ops::indexed_referrers(
                &reader,
                &vault,
                &plan.summary.source.note,
                &plan.moved_anchors(),
            )?
            .into_iter()
            .filter(|(note, _)| {
                *note != plan.summary.source.note && *note != plan.summary.destination.note
            })
            .map(|(note, revision)| (note, revision.hash))
            .collect::<std::collections::BTreeMap<_, _>>();
            let expected = plan
                .summary
                .referrers
                .iter()
                .filter(|referrer| {
                    referrer.note != plan.summary.source.note
                        && referrer.note != plan.summary.destination.note
                })
                .map(|referrer| (referrer.note.clone(), referrer.revision.hash.clone()))
                .collect::<std::collections::BTreeMap<_, _>>();
            if actual != expected {
                return Err(Error::StalePlan(
                    "the indexed referrer set changed after planning; review a new plan".into(),
                ));
            }
        }
        let _save = self.shared.save_lock.lock().unwrap();
        let report = crate::block_ops::commit_block_move(
            &self.vault(),
            &self.shared.catalog,
            &self.shared.journal_dir,
            plan,
        )?;
        drop(_save);
        self.after_block_move(&report);
        Ok(report)
    }

    /// Plans extracting a block, with its descendants, into a new note and leaving an embed
    /// behind (D80). `schema_id` picks a declared constructor for the destination path and
    /// skeleton; `None` makes a plain note named `title` in the source note's folder. A
    /// destination that already exists is refused with `already_exists`, so the caller asks
    /// for another title; nothing is renamed with a suffix because the embed names the title.
    pub fn plan_block_extract(
        &self,
        source: &crate::index::BlockRef,
        schema_id: Option<&str>,
        title: &str,
        expected_source: &Revision,
        carry_over: &[String],
    ) -> Result<BlockExtractPlan> {
        self.writable()?;
        let title = title.trim();
        if title.is_empty() || title.contains(['\r', '\n', '/', '\\']) {
            return Err(Error::InvalidPath(title.to_string()));
        }
        let (destination, skeleton) = match schema_id {
            Some(schema_id) => {
                let registry = crate::metadata::SchemaRegistry::load(&self.shared.root)?;
                let definition = registry
                    .constructor_definition(schema_id)
                    .ok_or_else(|| Error::SchemaNotFound(schema_id.to_string()))?;
                definition.render_note(title)?
            }
            None => {
                let folder = source.note.rsplit_once('/').map(|(folder, _)| folder);
                let name = format!("{title}.md");
                (
                    folder.map_or(name.clone(), |folder| format!("{folder}/{name}")),
                    String::new(),
                )
            }
        };
        if std::fs::symlink_metadata(self.shared.root.join(&destination)).is_ok() {
            return Err(Error::AlreadyExists(destination));
        }
        self.wait_for_index_barrier()?;
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        let reader = self.shared.reader.lock().unwrap();
        crate::block_ops::plan_block_extract(
            &vault,
            &self.shared.catalog,
            &reader,
            crate::block_ops::BlockExtractRequest {
                source: source.clone(),
                destination,
                title: title.to_string(),
                skeleton,
                expected_source: expected_source.clone(),
                carry_over: carry_over.to_vec(),
            },
        )
    }

    /// Commits a reviewed extraction through the block-move journal and queues the changed
    /// notes for indexing. The commit refuses the plan when the source or any listed referrer
    /// changed, or when the indexed set of notes linking to the source differs from the one
    /// the plan saw (as a move does), so a stale preview is never silently committed.
    pub fn commit_block_extract(&self, plan: BlockExtractPlan) -> Result<BlockMoveReport> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        {
            let _published = self.shared.published.read().unwrap();
            let vault = self.vault();
            let reader = self.shared.reader.lock().unwrap();
            let actual = crate::block_ops::indexed_note_referrer_set(
                &reader,
                &vault,
                &plan.summary.source.note,
            )?;
            if actual != plan.indexed_referrers {
                return Err(Error::StalePlan(
                    "the indexed referrer set changed after planning; review a new plan".into(),
                ));
            }
        }
        let _save = self.shared.save_lock.lock().unwrap();
        let report = crate::block_ops::commit_block_extract(
            &self.vault(),
            &self.shared.catalog,
            &self.shared.journal_dir,
            plan,
        )?;
        drop(_save);
        self.after_block_move(&report);
        // The embed left behind names the new note, so answer once it is indexed. The move
        // is made either way.
        let _ = self.wait_for_index_barrier();
        Ok(report)
    }

    pub fn incomplete_block_moves(&self) -> Result<Vec<IncompleteBlockMove>> {
        crate::block_ops::incomplete_block_moves(&self.shared.journal_dir)
    }

    /// Returns the latest in-process report, including any completed background sweep.
    pub fn block_move_report(&self, move_id: &str) -> Option<BlockMoveReport> {
        self.shared.block_move_reports.get(move_id)
    }

    /// Retries an incomplete move after an index barrier, discovering indexed referrers
    /// added since the original plan while leaving changed notes untouched.
    pub fn resume_block_move(&self, move_id: &str) -> Result<BlockMoveReport> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        let _move = self.shared.move_gate.lock().unwrap();
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        let reader = self.shared.reader.lock().unwrap();
        let report = crate::block_ops::resume_block_move_with_save_lock(
            &vault,
            &reader,
            &self.shared.catalog,
            &self.shared.journal_dir,
            move_id,
            &self.shared.save_lock,
        )?;
        drop(reader);
        self.after_block_move(&report);
        Ok(report)
    }

    /// Finishes an incomplete move (D131); `confirmed` names the changed revisions the
    /// person accepted.
    pub fn finish_block_move(
        &self,
        move_id: &str,
        confirmed: &std::collections::BTreeMap<String, String>,
    ) -> Result<crate::block_ops::BlockMoveFinish> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        let _move = self.shared.move_gate.lock().unwrap();
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        let reader = self.shared.reader.lock().unwrap();
        let outcome = crate::block_ops::finish_block_move_with_save_lock(
            &vault,
            &reader,
            &self.shared.catalog,
            &self.shared.journal_dir,
            move_id,
            confirmed,
            Some(&self.shared.save_lock),
        )?;
        drop(reader);
        if let crate::block_ops::BlockMoveFinish::Finished { report } = &outcome {
            self.after_block_move(report);
        }
        Ok(outcome)
    }

    /// Drops an incomplete move (D131) without writing any note.
    pub fn dismiss_block_move(&self, move_id: &str) -> Result<()> {
        self.writable()?;
        let _move = self.shared.move_gate.lock().unwrap();
        let vault = self.vault();
        crate::block_ops::dismiss_block_move(
            &vault,
            &self.shared.catalog,
            &self.shared.journal_dir,
            move_id,
        )?;
        self.shared.block_move_reports.forget(move_id);
        // The catalog changed and no note did, so the watcher will not say so.
        self.enqueue(Job::Saved);
        Ok(())
    }

    pub(super) fn after_block_move(&self, report: &BlockMoveReport) {
        self.shared.block_move_reports.remember(report.clone());
        register_move_writes(&self.shared, &report.written_hashes);
        if !report.written_hashes.is_empty() {
            self.enqueue(Job::Saved);
        }
        // Recovery, catalog retry, and the background sweep all use the journal, so enqueue
        // the move regardless of the current report state or which pending flag is set.
        let _ = self.jobs.send(Job::BlockMoveSweep(report.move_id.clone()));
    }

    /// Queues a committed property or task edit for indexing and reports any trouble
    /// recording identities without hiding the save.
    pub(super) fn finish_edit(
        &self,
        path: &str,
        base: &Revision,
        edit: crate::metadata::Edit,
    ) -> Result<SaveOutcome> {
        if let SaveOutcome::Saved { revision } = &edit.outcome {
            if revision.hash != base.hash {
                self.shared
                    .pending_saves
                    .lock()
                    .unwrap()
                    .insert(path.to_string(), revision.hash.clone());
            }
            // Even an edit that left the bytes alone may have minted a block's identity.
            // Catalog writes are the app's own, so the watcher will not report them.
            self.enqueue(Job::Saved);
        }
        if let Some(error) = &edit.identity_error {
            self.report_identity_failure(path, error);
        }
        Ok(edit.outcome)
    }

    pub(super) fn mark_live_saved(&self, path: &str, text: &str) {
        let note_key = self
            .note_identity_id(path)
            .ok()
            .flatten()
            .unwrap_or_else(|| path.to_string());
        for session in self.live.lock().unwrap().values_mut() {
            if session.path == path || session.note_key == note_key {
                session.path = path.to_string();
                session.note_key = note_key.clone();
                session.base_source = text.to_string();
            }
        }
    }

    /// Applies editor changes through a map built from the exact current source revision.
    /// Each batch is one CodeMirror transaction; its ranges refer to the document produced
    /// by the preceding batch. The offset map is rebuilt between batches and never mutated.
    pub fn save_note_edits(
        &self,
        path: &str,
        batches: &[Vec<crate::source_offset::SourceEdit>],
        base: &Revision,
    ) -> Result<SaveOutcome> {
        self.writable()?;
        let file = self.vault().open_note(path)?;
        if file.revision.hash != base.hash {
            return Ok(SaveOutcome::Conflict {
                disk: file.revision,
            });
        }
        let source = file
            .text()
            .ok_or_else(|| Error::InvalidEncoding(path.to_string()))?
            .to_string();
        let unmapped =
            |error| Error::UnsafePatch(format!("editor changes cannot be mapped safely: {error}"));
        let edited =
            crate::source_offset::apply_editor_batches(&source, batches).map_err(unmapped)?;
        let kept =
            crate::source_offset::kept_by_editor_batches(&source, batches).map_err(unmapped)?;
        self.save_note_keeping(path, &edited, base, Some(&kept))
    }

    pub(super) fn report_identity_failure(&self, path: &str, error: impl std::fmt::Display) {
        self.shared.sink.publish(vec![VaultEvent::IndexFailed {
            message: format!(
                "{path} was saved, but its block identities could not be recorded: {error}"
            ),
        }]);
    }
}
