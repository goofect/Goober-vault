//! Property reads, patches, promotion, demotion and moves.

use super::*;

impl VaultSession {
    pub fn notes_with_property(&self, key: &str, value: Option<&str>) -> Result<Vec<String>> {
        self.shared
            .reader
            .lock()
            .unwrap()
            .notes_with_property(key, value)
    }

    pub fn property_keys(&self) -> Result<Vec<PropertyKey>> {
        self.shared.reader.lock().unwrap().property_keys()
    }

    pub fn property_values(&self, key: &str, limit: usize) -> Result<Vec<String>> {
        self.shared
            .reader
            .lock()
            .unwrap()
            .property_values(key, limit)
    }

    pub fn effective_properties(
        &self,
        block_id: &str,
        today: &str,
    ) -> Result<Vec<crate::metadata::EffectiveProperty>> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        self.shared
            .reader
            .lock()
            .unwrap()
            .effective_properties_with_context(&vault, block_id, today)
    }

    pub fn property_inspector(
        &self,
        path: &str,
        line: Option<u32>,
        target: Option<crate::metadata::PropertyTarget>,
        today: &str,
    ) -> Result<crate::metadata::PropertyInspector> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        self.shared
            .reader
            .lock()
            .unwrap()
            .property_inspector_with_context(&vault, path, line, target, today)
    }

    pub fn rule_failure_summaries(
        &self,
        today: &str,
    ) -> Result<Vec<crate::derivations::RuleFailureSummary>> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        self.shared
            .reader
            .lock()
            .unwrap()
            .rule_failure_summaries(&vault, today)
    }

    /// Revision checked property editing through the same save queue as editor writes.
    pub fn patch_property(
        &self,
        path: &str,
        base: &Revision,
        target: PropertyTarget,
        key: &str,
        patch: PropertyPatch,
    ) -> Result<SaveOutcome> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        self.shared.touched.lock().unwrap().insert(path.to_string());
        let edit = crate::metadata::patch_property(
            &self.vault(),
            &self.shared.catalog,
            path,
            base,
            target,
            key,
            patch,
        )?;
        self.finish_edit(path, base, edit)
    }

    /// Applies a revision-checked CLI property patch. Cardinality-one replacements require
    /// a second call with the prior value, which is rechecked before the write (D63).
    pub fn patch_property_confirmed(
        &self,
        path: &str,
        expected_revision: &str,
        target: PropertyTarget,
        key: &str,
        value: Value,
        replace_of: Option<&Value>,
    ) -> Result<PropertyPatchOutcome> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let (disk, existing, storage) = self.direct_property_value(path, &target, key)?;
        if disk.hash != expected_revision {
            return Ok(PropertyPatchOutcome::Conflict { disk });
        }
        if storage.as_deref() == Some("app") {
            return Err(Error::UnsafePatch(format!(
                "property '{key}' uses app storage and cannot be patched in Markdown"
            )));
        }
        let property_exists = existing.is_some();
        let existing = existing.filter(|value| !value.is_null());
        let predicates = crate::predicates::PredicateRegistry::load(&self.shared.root)
            .map_err(|error| Error::Catalog(error.to_string()))?;
        let is_cardinality_one = predicates
            .definitions
            .iter()
            .find(|(predicate, _)| predicate.eq_ignore_ascii_case(key))
            .is_some_and(|(_, definition)| {
                definition.cardinality == Some(crate::predicates::PredicateCardinality::One)
            });
        if replace_of.is_some() && !is_cardinality_one {
            return Err(Error::UnsafePatch(
                "replace_of is only valid for a cardinality-one relation".into(),
            ));
        }
        if let Some(replace_of) = replace_of {
            if existing.as_ref() != Some(replace_of) {
                return Ok(PropertyPatchOutcome::Conflict { disk });
            }
        } else if is_cardinality_one && existing.as_ref().is_some_and(|existing| existing != &value)
        {
            return Ok(PropertyPatchOutcome::ConfirmationRequired {
                existing: existing.expect("checked above"),
            });
        }
        self.shared.touched.lock().unwrap().insert(path.to_string());
        let edit = crate::metadata::patch_property(
            &self.vault(),
            &self.shared.catalog,
            path,
            &disk,
            target,
            key,
            if property_exists {
                PropertyPatch::Set(value)
            } else {
                PropertyPatch::Add(value)
            },
        )?;
        match self.finish_edit(path, &disk, edit)? {
            SaveOutcome::Saved { revision } => Ok(PropertyPatchOutcome::Saved { revision }),
            SaveOutcome::Conflict { disk } => Ok(PropertyPatchOutcome::Conflict { disk }),
        }
    }

    /// Prepares a schema-backed property edit for an open editor draft. Structure and
    /// formatting are resolved here; the returned editor ranges still save through the
    /// ordinary revision-checked session path.
    pub fn preview_property_patch(
        &self,
        path: &str,
        base: &Revision,
        source: &str,
        target: crate::metadata::PropertyTarget,
        key: &str,
        patch: crate::metadata::PropertyPatch,
    ) -> Result<Option<Vec<crate::source_offset::SourceEdit>>> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        // The text being patched may be ahead of the file, which is what a handle names.
        let target = match target {
            crate::metadata::PropertyTarget::Block(id) => {
                crate::metadata::PropertyTarget::Block(self.shared.catalog.pin_handle(&id)?)
            }
            file => file,
        };
        crate::metadata::preview_property_patch(
            &self.vault(),
            &self.shared.catalog,
            path,
            base,
            source,
            target,
            key,
            patch,
        )
    }

    pub fn promote_property(
        &self,
        path: &str,
        base: &Revision,
        target: crate::metadata::PropertyTarget,
        key: &str,
        expected_heads: &[String],
    ) -> Result<SaveOutcome> {
        let outcome = self.move_property_value(crate::metadata::PropertyMoveRequest {
            source_path: path.to_string(),
            source_revision: base.clone(),
            source_target: target.clone(),
            source_storage: crate::metadata::PropertyStorage::App,
            source_app_revision: Some(expected_heads.to_vec()),
            destination_path: path.to_string(),
            destination_revision: base.clone(),
            destination_target: target,
            destination_storage: crate::metadata::PropertyStorage::Markdown,
            destination_app_revision: None,
            key: key.to_string(),
        })?;
        Ok(property_move_save_outcome(outcome))
    }

    pub fn demote_property(
        &self,
        path: &str,
        base: &Revision,
        target: crate::metadata::PropertyTarget,
        key: &str,
        expected_heads: &[String],
    ) -> Result<SaveOutcome> {
        let outcome = self.move_property_value(crate::metadata::PropertyMoveRequest {
            source_path: path.to_string(),
            source_revision: base.clone(),
            source_target: target.clone(),
            source_storage: crate::metadata::PropertyStorage::Markdown,
            source_app_revision: None,
            destination_path: path.to_string(),
            destination_revision: base.clone(),
            destination_target: target,
            destination_storage: crate::metadata::PropertyStorage::App,
            destination_app_revision: Some(expected_heads.to_vec()),
            key: key.to_string(),
        })?;
        Ok(property_move_save_outcome(outcome))
    }

    /// Moves one direct value between scopes, stores, or both. The durable journal is
    /// written before the destination; the source is retired only after the index
    /// confirms the destination value. A retry resumes the same route and value.
    pub fn move_property_value(
        &self,
        request: crate::metadata::PropertyMoveRequest,
    ) -> Result<crate::metadata::PropertyMoveOutcome> {
        use crate::metadata::{PropertyMoveOutcome, PropertyStorage};

        self.writable()?;
        if request.key.trim().is_empty() {
            return Err(Error::UnsafePatch("property key cannot be empty".into()));
        }
        if request.source_path != request.destination_path {
            return Err(Error::CrossNoteMove);
        }
        if request.source_target == request.destination_target
            && request.source_storage == request.destination_storage
        {
            return Err(Error::UnsafePatch(
                "source and destination identify the same property location".into(),
            ));
        }

        let _move = self.shared.move_gate.lock().unwrap();
        self.wait_for_index_barrier()?;

        {
            let reader = self.shared.reader.lock().unwrap();
            // Without a declared app store the removed note text would leave no value (D32).
            if request.source_storage == PropertyStorage::Markdown
                && request.destination_storage == PropertyStorage::App
                && reader
                    .field_storage(&request.destination_path, &request.key)?
                    .as_deref()
                    != Some("app")
            {
                return Err(Error::UnsafePatch(format!(
                    "'{}' is not declared as an app-stored field",
                    request.key
                )));
            }
            if request.source_storage == PropertyStorage::Markdown
                && let Some(placement) =
                    reader.field_placement(&request.source_path, &request.key)?
            {
                crate::metadata::validate_property_placement(
                    "markdown",
                    Some(&placement),
                    &request.source_target,
                )?;
            }
            if request.destination_storage == PropertyStorage::Markdown
                && let Some(placement) =
                    reader.field_placement(&request.destination_path, &request.key)?
            {
                crate::metadata::validate_property_placement(
                    "markdown",
                    Some(&placement),
                    &request.destination_target,
                )?;
            }
        }

        self.shared.catalog.refresh()?;

        let existing = property_move_journals(&self.shared.journal_dir)?
            .into_iter()
            .filter(|(_, journal)| same_property_move_route(&journal.request, &request))
            .collect::<Vec<_>>();
        if existing.len() > 1 {
            return Err(Error::Catalog(
                "multiple journals exist for the same property move route".into(),
            ));
        }

        let (journal_path, journal, resuming) = if let Some((path, journal)) =
            existing.into_iter().next()
        {
            (path, journal, true)
        } else {
            {
                // A block ID that lives in another note is a cross-note move too.
                let reader = self.shared.reader.lock().unwrap();
                for target in [&request.source_target, &request.destination_target] {
                    let PropertyTarget::Block(id) = target else {
                        continue;
                    };
                    let id = self.shared.catalog.resolve_handle(id)?;
                    if reader.contains_block_id(&id)?
                        && !reader
                            .blocks(&request.source_path)?
                            .blocks
                            .iter()
                            .any(|indexed| indexed.block.block_id == id)
                    {
                        return Err(Error::CrossNoteMove);
                    }
                }
            }
            let vault = self.vault();
            let source_file = vault.read_note(&request.source_path)?;
            if source_file.revision.hash != request.source_revision.hash {
                return Ok(PropertyMoveOutcome::Conflict {
                    path: request.source_path,
                    disk: source_file.revision,
                });
            }
            let destination_file = if request.source_path == request.destination_path {
                if source_file.revision.hash != request.destination_revision.hash {
                    return Ok(PropertyMoveOutcome::Conflict {
                        path: request.destination_path,
                        disk: source_file.revision,
                    });
                }
                source_file
            } else {
                let file = vault.read_note(&request.destination_path)?;
                if file.revision.hash != request.destination_revision.hash {
                    return Ok(PropertyMoveOutcome::Conflict {
                        path: request.destination_path,
                        disk: file.revision,
                    });
                }
                file
            };

            self.shared.catalog.refresh()?;
            let source_entity = property_entity(
                &self.shared.catalog,
                &request.source_path,
                &request.source_target,
            )?;
            let source_value = match request.source_storage {
                PropertyStorage::Markdown => indexed_property_value(
                    &self.shared,
                    &request.source_path,
                    &request.source_target,
                    &request.key,
                    PropertyStorage::Markdown,
                )?,
                PropertyStorage::App => {
                    let state = self
                        .shared
                        .catalog
                        .app_property(&source_entity, &request.key);
                    let Some(expected) = request.source_app_revision.as_ref() else {
                        return Err(Error::Catalog(
                            "app-backed source requires its catalog revision".into(),
                        ));
                    };
                    if state.conflicted || sorted_heads(&state.heads) != sorted_heads(expected) {
                        return Err(Error::Catalog("app-property revision conflict".into()));
                    }
                    state.value
                }
            }
            .ok_or_else(|| {
                Error::UnsafePatch(format!(
                    "property '{}' has no direct source value to move",
                    request.key
                ))
            })?;

            let destination_value = indexed_property_value(
                &self.shared,
                &request.destination_path,
                &request.destination_target,
                &request.key,
                request.destination_storage,
            )?;
            if destination_value.is_some() {
                return Err(Error::UnsafePatch(format!(
                    "destination already has a value for '{}'",
                    request.key
                )));
            }
            if request.source_target != request.destination_target
                || request.source_path != request.destination_path
            {
                let other_storage = match request.destination_storage {
                    PropertyStorage::Markdown => PropertyStorage::App,
                    PropertyStorage::App => PropertyStorage::Markdown,
                };
                if indexed_property_value(
                    &self.shared,
                    &request.destination_path,
                    &request.destination_target,
                    &request.key,
                    other_storage,
                )?
                .is_some()
                {
                    return Err(Error::UnsafePatch(format!(
                        "destination scope already has a value for '{}'",
                        request.key
                    )));
                }
            }

            if request.destination_storage == PropertyStorage::App
                && request.destination_app_revision.is_none()
            {
                return Err(Error::Catalog(
                    "app-backed destination requires its catalog revision".into(),
                ));
            }
            let destination_hash = if request.destination_storage == PropertyStorage::Markdown {
                let Some(text) = crate::metadata::preview_property_patch_text(
                    &vault,
                    &self.shared.catalog,
                    &request.destination_path,
                    &destination_file.revision,
                    request.destination_target.clone(),
                    &request.key,
                    crate::metadata::PropertyPatch::Add(source_value.clone()),
                )?
                else {
                    let disk = vault.read_note(&request.destination_path)?.revision;
                    return Ok(PropertyMoveOutcome::Conflict {
                        path: request.destination_path.clone(),
                        disk,
                    });
                };
                Some(blake3::hash(text.as_bytes()).to_hex().to_string())
            } else {
                None
            };
            // A handle dies with the text it was read from, and this move rewrites it.
            let mut request = request;
            for target in [&mut request.source_target, &mut request.destination_target] {
                if let PropertyTarget::Block(id) = target {
                    *id = self.shared.catalog.pin_handle(id)?;
                }
            }
            let journal = PropertyMoveJournal {
                request,
                value: source_value,
                destination_hash,
            };
            let path = write_property_move_journal(&self.shared.journal_dir, &journal)?;
            (path, journal, false)
        };

        let request = &journal.request;
        let vault = self.vault();
        let source_already_retired = if resuming {
            match request.source_storage {
                PropertyStorage::Markdown => indexed_property_value(
                    &self.shared,
                    &request.source_path,
                    &request.source_target,
                    &request.key,
                    PropertyStorage::Markdown,
                )?
                .is_none(),
                PropertyStorage::App => {
                    self.shared.catalog.refresh()?;
                    let entity = property_entity(
                        &self.shared.catalog,
                        &request.source_path,
                        &request.source_target,
                    )?;
                    self.shared
                        .catalog
                        .app_property(&entity, &request.key)
                        .value
                        .is_none()
                }
            }
        } else {
            false
        };
        let destination_value = indexed_property_value(
            &self.shared,
            &request.destination_path,
            &request.destination_target,
            &request.key,
            request.destination_storage,
        )?;
        let destination_is_written = match request.destination_storage {
            PropertyStorage::Markdown => {
                if destination_value.as_ref() == Some(&journal.value) {
                    let current = vault.read_note(&request.destination_path)?;
                    let source_retired_same_note = source_already_retired
                        && request.source_path == request.destination_path
                        && request.source_storage == PropertyStorage::Markdown;
                    if source_retired_same_note
                        || journal.destination_hash.as_deref()
                            == Some(current.revision.hash.as_str())
                    {
                        true
                    } else {
                        return Ok(PropertyMoveOutcome::Conflict {
                            path: request.destination_path.clone(),
                            disk: current.revision,
                        });
                    }
                } else {
                    if destination_value.is_some() {
                        return Err(Error::UnsafePatch(format!(
                            "destination already has a different value for '{}'",
                            request.key
                        )));
                    }
                    let current = vault.read_note(&request.destination_path)?;
                    let expected_hash = request.destination_revision.hash.as_str();
                    if current.revision.hash != expected_hash {
                        return Ok(PropertyMoveOutcome::Conflict {
                            path: request.destination_path.clone(),
                            disk: current.revision,
                        });
                    }
                    let outcome = self.patch_property(
                        &request.destination_path,
                        &request.destination_revision,
                        request.destination_target.clone(),
                        &request.key,
                        crate::metadata::PropertyPatch::Add(journal.value.clone()),
                    )?;
                    match outcome {
                        SaveOutcome::Saved { revision } => {
                            if journal.destination_hash.as_deref() != Some(revision.hash.as_str()) {
                                return Ok(PropertyMoveOutcome::Conflict {
                                    path: request.destination_path.clone(),
                                    disk: revision,
                                });
                            }
                            true
                        }
                        SaveOutcome::Conflict { disk } => {
                            return Ok(PropertyMoveOutcome::Conflict {
                                path: request.destination_path.clone(),
                                disk,
                            });
                        }
                    }
                }
            }
            PropertyStorage::App => {
                if destination_value.as_ref() == Some(&journal.value) {
                    true
                } else if destination_value.is_some() {
                    return Err(Error::UnsafePatch(format!(
                        "destination already has a different value for '{}'",
                        request.key
                    )));
                } else {
                    self.shared.catalog.refresh()?;
                    let entity = property_entity(
                        &self.shared.catalog,
                        &request.destination_path,
                        &request.destination_target,
                    )?;
                    let state = self.shared.catalog.app_property(&entity, &request.key);
                    let expected = request.destination_app_revision.as_ref().ok_or_else(|| {
                        Error::Catalog(
                            "app-backed destination requires its catalog revision".into(),
                        )
                    })?;
                    if state.conflicted || sorted_heads(&state.heads) != sorted_heads(expected) {
                        return Err(Error::Catalog("app-property revision conflict".into()));
                    }
                    self.shared.catalog.set_app_property(
                        &entity,
                        &request.key,
                        journal.value.clone(),
                        expected,
                    )?;
                    self.enqueue(Job::Reconcile);
                    true
                }
            }
        };
        if !destination_is_written {
            return Err(Error::Catalog(
                "property destination was not written".into(),
            ));
        }

        self.wait_for_index_barrier()?;
        let indexed_destination = indexed_property_value(
            &self.shared,
            &request.destination_path,
            &request.destination_target,
            &request.key,
            request.destination_storage,
        )?;
        if indexed_destination.as_ref() != Some(&journal.value) {
            return Err(Error::Catalog(format!(
                "the index did not confirm the destination value for '{}'",
                request.key
            )));
        }
        if request.destination_storage == PropertyStorage::Markdown {
            let current = vault.read_note(&request.destination_path)?;
            if journal.destination_hash.as_deref() != Some(current.revision.hash.as_str()) {
                return Ok(PropertyMoveOutcome::Conflict {
                    path: request.destination_path.clone(),
                    disk: current.revision,
                });
            }
        }

        self.shared.catalog.refresh()?;
        let source_entity = property_entity(
            &self.shared.catalog,
            &request.source_path,
            &request.source_target,
        )?;
        let source_still_present = match request.source_storage {
            PropertyStorage::Markdown => indexed_property_value(
                &self.shared,
                &request.source_path,
                &request.source_target,
                &request.key,
                PropertyStorage::Markdown,
            )?,
            PropertyStorage::App => {
                self.shared
                    .catalog
                    .app_property(&source_entity, &request.key)
                    .value
            }
        };
        if let Some(value) = source_still_present {
            if value != journal.value {
                return Err(Error::Catalog(format!(
                    "source value for '{}' changed during the move",
                    request.key
                )));
            }
            if request.destination_storage == PropertyStorage::App {
                let destination = vault.read_note(&request.destination_path)?;
                if destination.revision.hash != request.destination_revision.hash {
                    return Ok(PropertyMoveOutcome::Conflict {
                        path: request.destination_path.clone(),
                        disk: destination.revision,
                    });
                }
            }
            match request.source_storage {
                PropertyStorage::App => {
                    let source = vault.read_note(&request.source_path)?;
                    let expected_hash = if request.source_path == request.destination_path
                        && request.destination_storage == PropertyStorage::Markdown
                    {
                        journal.destination_hash.as_deref().unwrap_or("")
                    } else {
                        request.source_revision.hash.as_str()
                    };
                    if source.revision.hash != expected_hash {
                        return Ok(PropertyMoveOutcome::Conflict {
                            path: request.source_path.clone(),
                            disk: source.revision,
                        });
                    }
                    let state = self
                        .shared
                        .catalog
                        .app_property(&source_entity, &request.key);
                    let expected = request.source_app_revision.as_ref().ok_or_else(|| {
                        Error::Catalog("app-backed source requires its catalog revision".into())
                    })?;
                    if state.conflicted || sorted_heads(&state.heads) != sorted_heads(expected) {
                        return Err(Error::Catalog("app-property revision conflict".into()));
                    }
                    self.shared.catalog.retire_app_property(
                        &source_entity,
                        &request.key,
                        expected,
                    )?;
                    self.enqueue(Job::Reconcile);
                }
                PropertyStorage::Markdown => {
                    let current = vault.read_note(&request.source_path)?;
                    let expected_hash = if request.source_path == request.destination_path
                        && request.destination_storage == PropertyStorage::Markdown
                    {
                        journal.destination_hash.as_deref().unwrap_or("")
                    } else {
                        request.source_revision.hash.as_str()
                    };
                    if current.revision.hash != expected_hash {
                        return Ok(PropertyMoveOutcome::Conflict {
                            path: request.source_path.clone(),
                            disk: current.revision,
                        });
                    }
                    let outcome = self.patch_property(
                        &request.source_path,
                        &current.revision,
                        request.source_target.clone(),
                        &request.key,
                        crate::metadata::PropertyPatch::Remove,
                    )?;
                    match outcome {
                        SaveOutcome::Saved { .. } => {}
                        SaveOutcome::Conflict { disk } => {
                            return Ok(PropertyMoveOutcome::Conflict {
                                path: request.source_path.clone(),
                                disk,
                            });
                        }
                    }
                }
            }
        } else if !resuming {
            return Err(Error::Catalog(format!(
                "source value for '{}' disappeared before the move started",
                request.key
            )));
        }

        self.wait_for_index_barrier()?;
        let remaining_source = indexed_property_value(
            &self.shared,
            &request.source_path,
            &request.source_target,
            &request.key,
            request.source_storage,
        )?;
        if remaining_source.is_some() {
            return Err(Error::Catalog(format!(
                "the index still shows the source value for '{}'",
                request.key
            )));
        }
        remove_property_move_journal(&journal_path)?;
        let source_revision = vault.read_note(&request.source_path)?.revision;
        let destination_revision = vault.read_note(&request.destination_path)?.revision;
        Ok(PropertyMoveOutcome::Saved {
            source_revision,
            destination_revision,
        })
    }
}
