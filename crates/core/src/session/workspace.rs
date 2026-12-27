//! Workspace problems, conflicts and note identity reviews.

use super::*;

impl VaultSession {
    /// Collects vault, indexed metadata, schema-file, layout, and rule-runtime problems for W1.
    pub fn workspace_problems(
        &self,
        today: &str,
    ) -> Result<Vec<crate::metadata::WorkspaceProblem>> {
        let _published = self.shared.published.read().unwrap();
        let mut problems = self
            .shared
            .diagnostics()
            .into_iter()
            .map(|diagnostic| {
                let code = serde_json::to_value(diagnostic.kind)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_string))
                    .unwrap_or_else(|| "workspace_diagnostic".into());
                crate::metadata::WorkspaceProblem {
                    path: diagnostic.path,
                    code,
                    message: diagnostic.message,
                    severity: None,
                    key: None,
                }
            })
            .collect::<Vec<_>>();

        for schema in crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)? {
            for diagnostic in schema.diagnostics {
                let severity = match diagnostic.severity {
                    crate::metadata::SchemaSeverity::Error => {
                        Some(crate::metadata::DiagnosticSeverity::Error)
                    }
                    crate::metadata::SchemaSeverity::Warning => {
                        Some(crate::metadata::DiagnosticSeverity::Warning)
                    }
                    crate::metadata::SchemaSeverity::Info => {
                        Some(crate::metadata::DiagnosticSeverity::Info)
                    }
                };
                problems.push(crate::metadata::WorkspaceProblem {
                    path: schema.path.clone(),
                    code: diagnostic.code,
                    message: diagnostic.message,
                    severity,
                    key: None,
                });
            }
        }

        let layouts = self.layouts();
        let documents = layouts.layouts.iter().flat_map(|layout| {
            let file = format!(".notes-app/layouts/{}.json", layout.spec.id);
            layout.diagnostics.iter().map(move |diagnostic| {
                let message = format!("{} ({})", diagnostic.message, diagnostic.path);
                (file.clone(), diagnostic.code.clone(), message)
            })
        });
        let files = layouts.diagnostics.iter().map(|diagnostic| {
            (
                diagnostic.path.clone(),
                diagnostic.code.clone(),
                diagnostic.message.clone(),
            )
        });
        problems.extend(files.chain(documents).map(|(path, code, message)| {
            crate::metadata::WorkspaceProblem {
                path,
                code,
                message,
                severity: Some(crate::metadata::DiagnosticSeverity::Warning),
                key: None,
            }
        }));

        let mappings = crate::correspondences::Correspondences::load(&self.shared.root);
        if !mappings.rows.is_empty() || !mappings.problems.is_empty() {
            problems.extend(
                mappings
                    .problems_with(&self.concept_registry())
                    .into_iter()
                    .map(|problem| crate::metadata::WorkspaceProblem {
                        path: problem.path,
                        code: problem.code.into(),
                        message: problem.message,
                        severity: Some(crate::metadata::DiagnosticSeverity::Warning),
                        key: None,
                    }),
            );
        }

        let vault = self.vault();
        let reader = self.shared.reader.lock().unwrap();
        problems.extend(reader.workspace_metadata_problems()?);
        for failure in reader.rule_failure_summaries(&vault, today)? {
            problems.push(crate::metadata::WorkspaceProblem {
                path: failure.path,
                code: "rule_runtime_failure".into(),
                message: format!(
                    "Rule '{}' failed on {} notes (line {}).",
                    failure.rule_id, failure.failed_notes, failure.line
                ),
                severity: Some(crate::metadata::DiagnosticSeverity::Warning),
                key: None,
            });
        }
        problems.sort_by(|left, right| {
            left.path
                .cmp(&right.path)
                .then_with(|| left.code.cmp(&right.code))
                .then_with(|| left.key.cmp(&right.key))
                .then_with(|| left.message.cmp(&right.message))
        });
        Ok(problems)
    }

    /// Returns catalog, schema, and sync-copy conflicts for the W1 Conflicts panel.
    pub fn workspace_conflicts(&self) -> Result<Vec<crate::metadata::WorkspaceConflict>> {
        use crate::metadata::WorkspaceConflict;

        let _published = self.shared.published.read().unwrap();
        let mut conflicts = self
            .shared
            .catalog
            .all_app_properties()
            .into_iter()
            .filter(|entry| entry.state.conflicted)
            .map(|entry| WorkspaceConflict::AppProperty {
                entity: entry.entity,
                key: entry.key,
                value: entry.state.value,
                present: entry.state.present,
                heads: entry.state.heads,
            })
            .collect::<Vec<_>>();

        for schema in crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)? {
            if schema.state == crate::metadata::SchemaState::Conflict {
                conflicts.push(WorkspaceConflict::Schema {
                    schema_id: schema.schema_id,
                    path: schema.path,
                    working_hash: schema.working_hash,
                    heads: schema.heads,
                });
            }
        }

        let candidates = self.vault().conflict_candidates().to_vec();
        let reader = self.shared.reader.lock().unwrap();
        for candidate in candidates {
            let copy_hash = reader.indexed_hash(&candidate.copy).ok().flatten();
            let original_hash = reader.indexed_hash(&candidate.original).ok().flatten();
            if let (Some(copy_hash), Some(original_hash)) = (copy_hash, original_hash)
                && copy_hash != original_hash
            {
                conflicts.push(WorkspaceConflict::SyncCopy {
                    copy: candidate.copy,
                    original: candidate.original,
                    provider: candidate.provider,
                });
            }
        }
        conflicts.sort_by_key(|conflict| serde_json::to_string(conflict).unwrap_or_default());
        Ok(conflicts)
    }

    pub fn note_identity_reviews(&self) -> Result<Vec<NoteIdentityReview>> {
        let dismissed = self.shared.dismissed_reviews.lock().unwrap().clone();
        Ok(self
            .current_note_identity_reviews()?
            .into_iter()
            .filter(|review| !dismissed.contains(&note_review_dismissal(review)))
            .collect())
    }

    pub(super) fn current_note_identity_reviews(&self) -> Result<Vec<NoteIdentityReview>> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        let current_paths = vault
            .notes()
            .map(|note| note.path.clone())
            .collect::<HashSet<_>>();
        let mut carrying = self.shared.catalog.carrying_note_ids();
        // A card is as good a reason to ask where a note went as a value (REQ-IDN-14).
        carrying.extend(
            self.shared
                .canvas_card_ids()
                .filter_map(|id| self.shared.catalog.resolve_identity(&id).ok()),
        );
        let mut reviews = Vec::new();
        for identity in self.shared.catalog.note_identity_records() {
            if (!identity.orphaned && current_paths.contains(&identity.path))
                || !carrying.contains(&identity.id)
            {
                continue;
            }
            let mut candidate_paths = Vec::new();
            if let Some(expected_hash) = identity.content_hash.as_deref() {
                candidate_paths.extend(
                    vault
                        .notes()
                        .filter(|note| {
                            vault
                                .note_revision(&note.path)
                                .is_ok_and(|revision| revision.hash == expected_hash)
                        })
                        .map(|note| note.path.clone()),
                );
            }
            if candidate_paths.is_empty() {
                candidate_paths = self.notes_with_recorded_blocks(&identity.id)?;
            }
            if candidate_paths.is_empty()
                && identity.orphaned
                && current_paths.contains(&identity.path)
            {
                candidate_paths.push(identity.path.clone());
            }
            candidate_paths.sort();
            reviews.push(NoteIdentityReview {
                note_id: identity.id,
                from_path: identity.path,
                candidate_paths,
            });
        }
        reviews.sort_by(|a, b| a.from_path.cmp(&b.from_path));
        Ok(reviews)
    }

    /// The notes that hold at least half of the blocks a note was last recorded with.
    fn notes_with_recorded_blocks(&self, note_id: &str) -> Result<Vec<String>> {
        let recorded = self
            .shared
            .catalog
            .recorded_note_blocks(note_id)
            .into_iter()
            .map(|block| block.fingerprint.content_hash)
            .collect::<HashSet<_>>();
        if recorded.is_empty() {
            return Ok(Vec::new());
        }
        let mut held = BTreeMap::<String, HashSet<String>>::new();
        let reader = self.shared.reader.lock().unwrap();
        for (path, content) in reader.block_contents()? {
            if recorded.contains(&content) {
                held.entry(path).or_default().insert(content);
            }
        }
        Ok(held
            .into_iter()
            .filter(|(_, found)| found.len() * 2 >= recorded.len())
            .map(|(path, _)| path)
            .collect())
    }

    /// Dismisses one note relink review only while its displayed candidates are current.
    pub fn dismiss_note_identity_review(
        &self,
        note_id: &str,
        candidate_paths: &[String],
    ) -> Result<()> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        let review = self
            .current_note_identity_reviews()?
            .into_iter()
            .find(|review| review.note_id == note_id)
            .ok_or_else(|| Error::Catalog("note identity review is no longer available".into()))?;
        let dismissal = note_review_dismissal(&review);
        let expected = DismissedReview::new(
            DismissedReviewKind::NoteRelink,
            note_id.to_string(),
            candidate_paths.to_vec(),
        );
        if dismissal != expected {
            return Err(Error::StalePlan(
                "note identity review candidates changed; refresh the review".into(),
            ));
        }
        self.persist_review_dismissal(dismissal)?;
        Ok(())
    }

    /// Confirms an external note move only when the selected path is the sole current
    /// content match. Changed candidates or ambiguous matches leave the old identity intact.
    pub fn relink_note_identity(&self, from_path: &str, to_path: &str) -> Result<String> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        let review = self
            .note_identity_reviews()?
            .into_iter()
            .find(|review| review.from_path == from_path)
            .ok_or_else(|| {
                Error::Catalog("orphaned note identity is no longer available".into())
            })?;
        if review.candidate_paths.as_slice() != [to_path] {
            return Err(Error::StalePlan(
                "the selected note is no longer the unique content match".into(),
            ));
        }
        let _save = self.shared.save_lock.lock().unwrap();
        let id = self
            .shared
            .catalog
            .relink_note_identity(from_path, to_path)?;
        // Its blocks come with it (REQ-IDN-04).
        let file = self.vault().read_note(to_path)?;
        let text = file.text_lossy();
        let fingerprints =
            self.shared
                .catalog
                .fingerprints(to_path, &text, &crate::markdown::analyze(&text));
        let restored = self.shared.catalog.rebind_note_blocks(&id, &fingerprints)?;
        self.shared
            .identity_reviews
            .lock()
            .unwrap()
            .retain(|block_id, _| !restored.contains(block_id));
        self.shared
            .sink
            .publish(vec![VaultEvent::IdentityReviewUpdated {
                reviews: self.identity_reviews(),
            }]);
        self.enqueue(Job::Reconcile);
        Ok(id)
    }
}
