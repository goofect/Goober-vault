//! Catalog: note identities, their hashes, transitions and relinks.

use super::*;

impl Catalog {
    /// Stable catalog identity for a note's current vault-relative path.
    pub fn note_identity_for_path(&self, path: &str) -> Option<NoteIdentity> {
        self.note_identity_records()
            .into_iter()
            .find(|identity| !identity.orphaned && identity.path == path)
    }

    pub fn note_identity_records(&self) -> Vec<NoteIdentity> {
        let events = self.events.lock().unwrap().clone();
        note_identity_records_from_events(&events)
            .into_values()
            .collect()
    }

    /// Returns an existing identity or mints one for this vault-relative path.
    pub fn ensure_note_identity(&self, path: &str) -> Result<String> {
        let id = {
            let _operation = self.operation.lock()?;
            self.refresh_locked()?;
            let events = self.events.lock().unwrap().clone();
            if let Some(identity) = note_identity_records_from_events(&events)
                .into_values()
                .find(|identity| !identity.orphaned && identity.path == path)
            {
                identity.id
            } else {
                let (device_id, counter) = {
                    let state = self.state.lock().unwrap();
                    let counter = state
                        .local_counter
                        .checked_add(1)
                        .ok_or_else(|| Error::Catalog("identity counter exhausted".into()))?;
                    (state.device_id.clone(), counter)
                };
                let id = format!("{device_id}:{counter}");
                self.append(
                    "note.identity.mint",
                    path,
                    serde_json::json!({"note_id":id,"counter":counter}),
                )?;
                id
            }
        };
        Ok(id)
    }

    /// Ensures stable IDs for a group of note paths with one catalog refresh and at most
    /// one mint event. Indexing commonly visits many paths at once; recording an event per
    /// note would repeatedly rescan the complete synced catalog.
    pub fn ensure_note_identities(&self, paths: &[String]) -> Result<HashMap<String, String>> {
        let identities_by_path = {
            let _operation = self.operation.lock()?;
            self.refresh_locked()?;
            let requested_paths = paths.iter().cloned().collect::<HashSet<_>>();
            let events = self.events.lock().unwrap().clone();
            let mut identities_by_path = BTreeMap::<String, String>::new();
            for identity in note_identity_records_from_events(&events)
                .into_values()
                .filter(|identity| !identity.orphaned)
            {
                identities_by_path
                    .entry(identity.path)
                    .or_insert(identity.id);
            }

            let mut missing = BTreeSet::new();
            for path in paths {
                if !identities_by_path.contains_key(path) {
                    missing.insert(path.clone());
                }
            }
            if !missing.is_empty() {
                let (device_id, first_counter, counter_end) = {
                    let mut state = self.state.lock().unwrap();
                    let count = u64::try_from(missing.len())
                        .map_err(|_| Error::Catalog("note identity counter exhausted".into()))?;
                    let first_counter = state
                        .local_counter
                        .checked_add(1)
                        .ok_or_else(|| Error::Catalog("note identity counter exhausted".into()))?;
                    let counter_end = state
                        .local_counter
                        .checked_add(count)
                        .ok_or_else(|| Error::Catalog("note identity counter exhausted".into()))?;
                    state.local_counter = counter_end;
                    (state.device_id.clone(), first_counter, counter_end)
                };
                let notes = missing
                    .into_iter()
                    .enumerate()
                    .map(|(offset, path)| {
                        let counter = first_counter + offset as u64;
                        let id = format!("{device_id}:{counter}");
                        identities_by_path.insert(path.clone(), id.clone());
                        serde_json::json!({"path":path,"note_id":id})
                    })
                    .collect::<Vec<_>>();
                self.append(
                    "note.identity.mint_batch",
                    &device_id,
                    serde_json::json!({
                        "notes":notes,
                        "counter_start":first_counter,
                        "counter_end":counter_end
                    }),
                )?;
            }

            identities_by_path
                .into_iter()
                .filter(|(path, _)| requested_paths.contains(path))
                .collect::<HashMap<_, _>>()
        };

        Ok(identities_by_path)
    }

    /// Releases the path of each note the caller saw disappear: a file it had indexed or
    /// one it deleted. A path this device never held is left alone (REQ-IDN-18).
    pub(crate) fn release_note_paths(&self, paths: &[String]) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let records = note_identity_records_from_events(&self.events.lock().unwrap().clone());
        for identity in records.values().filter(|identity| {
            !identity.orphaned
                && paths.contains(&identity.path)
                && confirmed_note_identity_path_gone(&self.vault_root, &identity.path)
        }) {
            self.append(
                "note.identity.orphan",
                &identity.id,
                serde_json::json!({"note_id":identity.id,"path":identity.path}),
            )?;
        }
        Ok(())
    }

    /// Persists the latest content hash for external-move review. Repeated scans with the
    /// same hash add no catalog event.
    pub fn update_note_identity_hash(&self, path: &str, content_hash: &str) -> Result<()> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let identity = note_identity_records_from_events(&self.events.lock().unwrap().clone())
            .into_values()
            .find(|identity| !identity.orphaned && identity.path == path)
            .ok_or_else(|| Error::Catalog(format!("note identity is missing for {path}")))?;
        if identity.content_hash.as_deref() == Some(content_hash) {
            return Ok(());
        }
        self.append(
            "note.identity.hash",
            &identity.id,
            serde_json::json!({"note_id":identity.id,"content_hash":content_hash}),
        )?;
        Ok(())
    }

    /// Persists several scanned content hashes in one catalog event. Indexing every note
    /// separately would rewrite device state and rescan the growing catalog each time.
    pub fn update_note_identity_hashes(&self, hashes: &[(String, String)]) -> Result<()> {
        if hashes.is_empty() {
            return Ok(());
        }
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let records = note_identity_records_from_events(&self.events.lock().unwrap().clone());
        let identities_by_path = records
            .values()
            .filter(|identity| !identity.orphaned)
            .map(|identity| (identity.path.as_str(), identity))
            .collect::<HashMap<_, _>>();
        let mut changed = BTreeMap::<String, String>::new();
        for (path, content_hash) in hashes {
            let identity = identities_by_path
                .get(path.as_str())
                .ok_or_else(|| Error::Catalog(format!("note identity is missing for {path}")))?;
            if identity.content_hash.as_deref() != Some(content_hash.as_str()) {
                changed.insert(identity.id.clone(), content_hash.clone());
            }
        }
        if changed.is_empty() {
            return Ok(());
        }
        let values = changed
            .into_iter()
            .map(|(note_id, content_hash)| {
                serde_json::json!({"note_id":note_id,"content_hash":content_hash})
            })
            .collect::<Vec<_>>();
        self.append(
            "note.identity.hash_batch",
            "notes",
            serde_json::json!({"hashes":values}),
        )?;
        Ok(())
    }

    /// Moves a stable note ID to a path changed by an in-app rename.
    pub fn transition_note_identity(&self, from: &str, to: &str) -> Result<String> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let events = self.events.lock().unwrap().clone();
        let records = note_identity_records_from_events(&events);
        let identity = records
            .values()
            .find(|identity| !identity.orphaned && identity.path == from)
            .cloned()
            .ok_or_else(|| Error::Catalog(format!("note identity is missing for {from}")))?;
        if records
            .values()
            .any(|other| !other.orphaned && other.path == to && other.id != identity.id)
        {
            return Err(Error::Catalog(format!(
                "note identity already exists at {to}"
            )));
        }
        self.append(
            "note.identity.transition",
            &identity.id,
            serde_json::json!({
                "note_id":identity.id,
                "from":from,
                "to":to,
                "content_hash":identity.content_hash
            }),
        )?;
        Ok(identity.id)
    }

    /// Relinks an orphaned note identity after the caller confirms a unique content match.
    /// A candidate's newly minted ID must not already own app values.
    pub fn relink_note_identity(&self, from: &str, to: &str) -> Result<String> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let events = self.events.lock().unwrap().clone();
        let records = note_identity_records_from_events(&events);
        let source = records
            .values()
            .find(|identity| identity.orphaned && identity.path == from)
            .or_else(|| records.values().find(|identity| identity.path == from))
            .cloned()
            .ok_or_else(|| {
                Error::Catalog(format!("orphaned note identity is missing for {from}"))
            })?;
        let displaced = records
            .values()
            .find(|identity| !identity.orphaned && identity.path == to)
            .or_else(|| records.values().find(|identity| identity.path == to))
            .cloned()
            .ok_or_else(|| {
                Error::Catalog(format!("candidate note identity is missing for {to}"))
            })?;
        if source.id == displaced.id {
            return Ok(source.id);
        }
        if self.all_app_properties().iter().any(|entry| {
            entry.entity == displaced.id && (entry.state.conflicted || entry.state.value.is_some())
        }) {
            return Err(Error::Catalog(
                "the candidate note already has app properties".into(),
            ));
        }
        self.append(
            "note.identity.relink",
            &source.id,
            serde_json::json!({
                "note_id":source.id,
                "from":from,
                "to":to,
                "displaced_note_id":displaced.id,
                "content_hash":source.content_hash
            }),
        )?;
        Ok(source.id)
    }

    /// Resolves a note path to its catalog ID; blocks and other opaque entity IDs pass
    /// through unchanged.
    pub fn resolve_note_entity(&self, entity: &str) -> String {
        self.note_identity_for_path(entity)
            .map_or_else(|| entity.to_string(), |identity| identity.id)
    }

    pub fn sync_state(&self) -> CatalogSyncState {
        self.sync_state.lock().unwrap().clone()
    }

    /// Stable digest used by the rebuildable index to notice identity transitions and
    /// aliases even when note bytes did not change.
    pub fn identity_state_hash(&self) -> Result<String> {
        let events = self.events.lock().unwrap().clone();
        let identities = bound_identity_candidates(&events, &self.unbound.lock().unwrap())
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        let aliases = alias_map_from_events(&events)
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        let bytes = serde_json::to_vec(&(identities, aliases))
            .map_err(|error| Error::Catalog(error.to_string()))?;
        Ok(blake3::hash(&bytes).to_hex().to_string())
    }

    /// Durable block identities needed for full reconciliation, including unresolved orphans.
    pub fn identity_ids(&self) -> HashSet<String> {
        let events = self.events.lock().unwrap().clone();
        let aliases = alias_map_from_events(&events);
        let transitions = identity_transitions_in_causal_order(&events).0;
        let mut ids = identity_map_from_events(&events)
            .into_values()
            .collect::<HashSet<_>>();
        for orphan in events
            .iter()
            .filter(|event| event.kind == "identity.orphan")
        {
            if !identity_orphan_reactivated(orphan, &transitions, &aliases) {
                ids.insert(canonical_alias(&aliases, &orphan.entity));
            }
        }
        ids
    }

    /// Fingerprints associated with each durable ID, including IDs folded through aliases.
    /// The index uses this when it needs to review a block that disappeared externally.
    pub fn identity_fingerprints_by_id(
        &self,
        relevant_ids: &HashSet<String>,
    ) -> Result<HashMap<String, Vec<BlockFingerprint>>> {
        if relevant_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let events = self.events.lock().unwrap().clone();
        let aliases = alias_map_from_events(&events);
        let identities = identity_candidates_from_events(&events);
        let mut requested_by_root = HashMap::<String, Vec<String>>::new();
        for requested in relevant_ids {
            requested_by_root
                .entry(canonical_alias(&aliases, requested))
                .or_default()
                .push(requested.clone());
        }
        let mut by_id = HashMap::<String, Vec<BlockFingerprint>>::new();
        for (encoded, ids) in identities {
            let fingerprint: BlockFingerprint =
                serde_json::from_str(&encoded).map_err(|e| Error::Catalog(e.to_string()))?;
            for id in ids {
                let canonical = canonical_alias(&aliases, &id);
                let Some(requested) = requested_by_root.get(&canonical) else {
                    continue;
                };
                by_id
                    .entry(canonical.clone())
                    .or_default()
                    .push(fingerprint.clone());
                for raw_id in requested {
                    by_id
                        .entry(raw_id.clone())
                        .or_default()
                        .push(fingerprint.clone());
                }
            }
        }
        for fingerprints in by_id.values_mut() {
            fingerprints.sort_by(|a, b| {
                a.path
                    .cmp(&b.path)
                    .then_with(|| a.heading_path.cmp(&b.heading_path))
                    .then_with(|| a.kind.cmp(&b.kind))
                    .then_with(|| a.content_hash.cmp(&b.content_hash))
                    .then_with(|| a.occurrence_rank.cmp(&b.occurrence_rank))
            });
            fingerprints.dedup();
        }
        Ok(by_id)
    }
}
