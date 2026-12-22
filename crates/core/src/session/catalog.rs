//! App property values, catalog devices and block identity reviews.

use super::*;

impl VaultSession {
    pub(super) fn app_property_entity(
        &self,
        entity: &str,
        create_identity: bool,
    ) -> Result<Option<String>> {
        self.shared.catalog.refresh()?;
        if let Some(identity) = self.shared.catalog.note_identity_for_path(entity) {
            return Ok(Some(identity.id));
        }
        if is_markdown_path(entity) {
            if create_identity
                && self
                    .vault()
                    .lookup(entity)
                    .is_ok_and(|entry| entry.kind == EntryKind::Note)
            {
                return self.shared.catalog.ensure_note_identity(entity).map(Some);
            }
            return Ok(None);
        }
        Ok(Some(self.shared.catalog.resolve_note_entity(entity)))
    }

    pub fn app_property(
        &self,
        entity: &str,
        key: &str,
    ) -> Result<crate::catalog::AppPropertyState> {
        let Some(resolved) = self.app_property_entity(entity, false)? else {
            return Ok(crate::catalog::AppPropertyState {
                value: None,
                heads: Vec::new(),
                conflicted: false,
                present: false,
            });
        };
        Ok(self.shared.catalog.app_property(&resolved, key))
    }

    pub fn catalog_sync_state(&self) -> CatalogSyncState {
        self.shared.catalog_sync_state.lock().unwrap().clone()
    }

    pub fn catalog_devices(&self) -> Result<Vec<CatalogDeviceState>> {
        self.shared.catalog.refresh()?;
        Ok(self.shared.catalog.devices())
    }

    pub fn retire_catalog_device(
        &self,
        device_id: &str,
        confirmed: bool,
    ) -> Result<Vec<CatalogDeviceState>> {
        self.writable()?;
        self.shared.catalog.retire_device(device_id, confirmed)?;
        self.enqueue(Job::Reconcile);
        Ok(self.shared.catalog.devices())
    }

    /// Orphaned durable identities and their exact current candidates.
    pub fn identity_reviews(&self) -> Vec<IdentityReview> {
        self.shared.identity_reviews()
    }

    /// Drops a review the person decided not to act on. The block's ID stays in the
    /// catalog; dismissal is scoped to this review's candidate set.
    pub fn dismiss_identity_review(&self, block_id: &str) -> Result<()> {
        let candidates = self
            .shared
            .identity_reviews
            .lock()
            .unwrap()
            .get(block_id)
            .map(|review| {
                review
                    .candidates
                    .iter()
                    .map(|candidate| candidate.block_id.clone())
                    .collect::<Vec<_>>()
            })
            .ok_or_else(|| Error::Catalog("identity review is no longer available".into()))?;
        self.dismiss_identity_review_for_candidates(block_id, &candidates)
    }

    /// Dismisses a block review only while the displayed candidate IDs are current.
    /// The block IDs that were joined, and whether they still are (REQ-IDN-17).
    pub fn identity_links(&self) -> Vec<crate::catalog::IdentityLink> {
        self.shared.catalog.identity_links()
    }

    /// Undoes a join of two block IDs, or makes it again.
    pub fn set_identity_link(&self, a: &str, b: &str, linked: bool) -> Result<()> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        self.shared.catalog.set_identity_link(a, b, linked)?;
        self.reconcile();
        Ok(())
    }

    pub fn dismiss_identity_review_for_candidates(
        &self,
        block_id: &str,
        candidate_ids: &[String],
    ) -> Result<()> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        let review = self
            .shared
            .identity_reviews
            .lock()
            .unwrap()
            .get(block_id)
            .cloned()
            .ok_or_else(|| Error::Catalog("identity review is no longer available".into()))?;
        // Compared by what the caller was shown, stored by what outlasts the next edit.
        let shown = |ids: Vec<String>| {
            DismissedReview::new(DismissedReviewKind::BlockOrphan, block_id.to_string(), ids)
        };
        let dismissal = block_review_dismissal(&review);
        let current = shown(
            review
                .candidates
                .iter()
                .map(|candidate| candidate.block_id.clone())
                .collect(),
        );
        let expected = shown(candidate_ids.to_vec());
        if current != expected {
            return Err(Error::StalePlan(
                "block identity review candidates changed; refresh the review".into(),
            ));
        }
        self.persist_review_dismissal(dismissal)?;
        self.shared
            .sink
            .publish(vec![VaultEvent::IdentityReviewUpdated {
                reviews: self.identity_reviews(),
            }]);
        Ok(())
    }

    pub(super) fn persist_review_dismissal(&self, review: DismissedReview) -> Result<()> {
        let store_dir = self
            .shared
            .storage
            .store_dir
            .as_deref()
            .ok_or(Error::ReadOnly)?;
        let reviews = persist_dismissed_review(store_dir, review)?;
        *self.shared.dismissed_reviews.lock().unwrap() = reviews;
        Ok(())
    }

    /// Confirms one candidate for an orphaned block, preserving the old ID in the catalog.
    /// The target must still match the published index revision when confirmation arrives.
    pub fn confirm_identity_relink(&self, block_id: &str, candidate_id: &str) -> Result<String> {
        self.writable()?;
        let review = self
            .shared
            .identity_reviews
            .lock()
            .unwrap()
            .get(block_id)
            .cloned()
            .ok_or_else(|| Error::Catalog("identity review is no longer available".into()))?;
        if self
            .shared
            .dismissed_reviews
            .lock()
            .unwrap()
            .contains(&block_review_dismissal(&review))
        {
            return Err(Error::Catalog(
                "identity review is no longer available".into(),
            ));
        }
        let candidate = review
            .candidates
            .iter()
            .find(|candidate| candidate.block_id == candidate_id)
            .cloned()
            .ok_or_else(|| {
                Error::Catalog("the selected identity candidate is not listed".into())
            })?;
        let _published = self.shared.published.read().unwrap();
        let reader = self.shared.reader.lock().unwrap();
        if reader.contains_block_id(block_id)? {
            return Err(Error::Catalog(
                "the source block is present again; refresh identity review".into(),
            ));
        }
        let location = reader
            .block_location(candidate_id)?
            .filter(|location| location.path == candidate.path)
            .ok_or_else(|| {
                Error::Catalog("the selected block changed; refresh identity review".into())
            })?;
        drop(reader);

        let vault = self.shared.vault.read().unwrap();
        let (file, lossy) = vault.read_note_lossy(&candidate.path)?;
        if lossy || file.revision.hash != location.revision_hash {
            return Err(Error::Catalog(
                "the selected block changed; refresh identity review".into(),
            ));
        }
        let text = file.text_lossy();
        let analysis = analyze(&text);
        let fingerprint = self
            .shared
            .catalog
            .fingerprints(&candidate.path, &text, &analysis)
            .get(location.ordinal as usize)
            .cloned()
            .ok_or_else(|| {
                Error::Catalog("the selected block changed; refresh identity review".into())
            })?;
        match candidate.matched_by {
            crate::index::IdentityMatch::AuthoredAnchor
                if location.anchor.as_deref() != review.anchor.as_deref() =>
            {
                return Err(Error::Catalog(
                    "the selected block no longer has the reviewed anchor".into(),
                ));
            }
            crate::index::IdentityMatch::ContentHash
                if fingerprint.content_hash != review.fingerprint.content_hash =>
            {
                return Err(Error::Catalog(
                    "the selected block no longer matches the reviewed content".into(),
                ));
            }
            _ => {}
        }
        drop(vault);
        let identity = self
            .shared
            .catalog
            .confirm_identity_relink(&review.fingerprint, &fingerprint)?;
        // The person's pick outranks what was only seen of this text (REQ-IDN-19).
        if let Some(note) = self.shared.catalog.note_identity_for_path(&candidate.path) {
            let fingerprints = self
                .shared
                .catalog
                .fingerprints(&candidate.path, &text, &analysis);
            let ids = self
                .shared
                .catalog
                .identities_or_provisional(&fingerprints, &text)?;
            self.shared.catalog.record_revisions(
                &[crate::catalog::SeenNote {
                    note_id: note.id,
                    path: candidate.path.clone(),
                    text: file.revision.hash.clone(),
                    blocks: crate::catalog::recorded_blocks(&analysis, &fingerprints, &ids, &text),
                }],
                crate::catalog::Made::Confirmed,
            )?;
        }
        self.shared
            .identity_reviews
            .lock()
            .unwrap()
            .remove(block_id);
        self.shared
            .sink
            .publish(vec![VaultEvent::IdentityReviewUpdated {
                reviews: self.identity_reviews(),
            }]);
        self.enqueue(Job::Reconcile);
        Ok(identity)
    }

    pub fn set_app_property(
        &self,
        entity: &str,
        key: &str,
        value: serde_json::Value,
        expected_heads: &[String],
    ) -> Result<crate::catalog::AppPropertyState> {
        self.set_app_properties(
            entity,
            &[AppPropertyWrite {
                key: key.to_string(),
                value,
                expected_heads: expected_heads.to_vec(),
            }],
        )?
        .into_iter()
        .next()
        .ok_or_else(|| Error::Catalog("app-property write produced no state".into()))
    }

    pub fn set_app_properties(
        &self,
        entity: &str,
        writes: &[AppPropertyWrite],
    ) -> Result<Vec<crate::catalog::AppPropertyState>> {
        self.writable()?;
        let _move = self.shared.move_gate.lock().unwrap();
        let resolved = self.app_property_entity(entity, true)?.ok_or_else(|| {
            Error::Catalog("note identity is missing for app-property write".into())
        })?;
        let states = self.shared.catalog.set_app_properties(&resolved, writes)?;
        self.enqueue(Job::Reconcile);
        Ok(states)
    }

    /// Undo or redo of app-only values on an open note (D22): all keys are head-checked
    /// before anything is written; keys that had no value are retired.
    /// D147 records that absence with `remove`, so inherited values resume.
    pub fn restore_app_properties(
        &self,
        entity: &str,
        restores: &[crate::catalog::AppPropertyRestore],
    ) -> Result<Vec<crate::catalog::AppPropertyState>> {
        self.writable()?;
        let _move = self.shared.move_gate.lock().unwrap();
        let resolved = self.app_property_entity(entity, true)?.ok_or_else(|| {
            Error::Catalog("note identity is missing for app-property restore".into())
        })?;
        let states = self
            .shared
            .catalog
            .restore_app_properties(&resolved, restores)?;
        self.enqueue(Job::Reconcile);
        Ok(states)
    }

    pub fn resolve_app_property(
        &self,
        entity: &str,
        key: &str,
        present: bool,
        value: serde_json::Value,
        competing_heads: &[String],
    ) -> Result<crate::catalog::AppPropertyState> {
        self.writable()?;
        let _move = self.shared.move_gate.lock().unwrap();
        let resolved = self.app_property_entity(entity, true)?.ok_or_else(|| {
            Error::Catalog("note identity is missing for app-property resolution".into())
        })?;
        let expected = competing_heads.to_vec();
        let state = self.shared.catalog.resolve_app_property(
            &resolved,
            key,
            present.then_some(value),
            &expected,
        )?;
        self.enqueue(Job::Reconcile);
        Ok(state)
    }
}
