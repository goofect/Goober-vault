//! Catalog: block identities, provisional IDs, minting, transitions, aliases and relinks.

use super::*;
use unicode_normalization::UnicodeNormalization;

impl Catalog {
    pub fn identity_for(&self, fingerprint: &BlockFingerprint) -> Result<Option<String>> {
        let key = fingerprint.key()?;
        if self.ambiguous_identities.lock().unwrap().contains(&key) {
            return Ok(None);
        }
        Ok(self.identities.lock().unwrap().get(&key).cloned())
    }

    /// The fingerprints of a note of this vault, keyed as this catalog keys them.
    pub(crate) fn fingerprints(
        &self,
        path: &str,
        source: &str,
        analysis: &crate::markdown::Analysis,
    ) -> Vec<BlockFingerprint> {
        crate::fingerprint::block_fingerprints_in(&self.vault_root, path, source, analysis)
    }

    /// Whether two devices named this block differently and neither name has won.
    pub(crate) fn is_ambiguous(&self, fingerprint: &BlockFingerprint) -> Result<bool> {
        let key = fingerprint.key()?;
        Ok(self.ambiguous_identities.lock().unwrap().contains(&key))
    }

    pub(super) fn provisional_digest(fingerprint: &BlockFingerprint) -> String {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"notes-app:provisional-block:v1\0");
        hash_fingerprint_part(&mut hasher, &fingerprint.path);
        hasher.update(&(fingerprint.heading_path.len() as u64).to_le_bytes());
        for heading in &fingerprint.heading_path {
            hash_fingerprint_part(&mut hasher, heading);
        }
        hash_fingerprint_part(&mut hasher, &fingerprint.kind);
        hash_fingerprint_part(&mut hasher, &fingerprint.content_hash);
        hasher.update(&fingerprint.occurrence_rank.to_le_bytes());
        hasher.finalize().to_hex().to_string()
    }

    pub(super) fn legacy_provisional_id(fingerprint: &BlockFingerprint) -> String {
        format!(
            "{PROVISIONAL_PREFIX}{}",
            Self::provisional_digest(fingerprint)
        )
    }

    /// The ID a block has before it is minted. The path lets a later writer resolve the
    /// current block without retaining every fingerprint in process memory. Values are
    /// still written only under a minted catalog ID.
    pub fn provisional_id(fingerprint: &BlockFingerprint) -> Result<String> {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut path = String::with_capacity(fingerprint.path.len().saturating_mul(2));
        for &byte in fingerprint.path.as_bytes() {
            path.push(HEX[(byte >> 4) as usize] as char);
            path.push(HEX[(byte & 0x0f) as usize] as char);
        }
        Ok(format!(
            "{PROVISIONAL_PATH_PREFIX}{path}:{}",
            Self::provisional_digest(fingerprint)
        ))
    }

    pub(super) fn provisional_path(entity: &str) -> Option<String> {
        let (path_hex, digest) = entity
            .strip_prefix(PROVISIONAL_PATH_PREFIX)?
            .split_once(':')?;
        if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        if path_hex.is_empty() || path_hex.len() % 2 != 0 {
            return None;
        }
        let mut path_bytes = Vec::with_capacity(path_hex.len() / 2);
        for pair in path_hex.as_bytes().chunks(2) {
            let hex = std::str::from_utf8(pair).ok()?;
            path_bytes.push(u8::from_str_radix(hex, 16).ok()?);
        }
        let path = String::from_utf8(path_bytes).ok()?;
        Some(path)
    }

    pub(super) fn is_legacy_provisional_id(entity: &str) -> bool {
        let Some(digest) = entity.strip_prefix(PROVISIONAL_PREFIX) else {
            return false;
        };
        digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    }

    pub(super) fn matches_provisional_id(entity: &str, fingerprint: &BlockFingerprint) -> bool {
        if entity.starts_with(PROVISIONAL_PATH_PREFIX) {
            Self::provisional_id(fingerprint).is_ok_and(|id| id == entity)
        } else {
            Self::legacy_provisional_id(fingerprint) == entity
        }
    }

    pub(super) fn current_provisional_fingerprint(
        &self,
        entity: &str,
    ) -> Result<Option<BlockFingerprint>> {
        let (only_path, legacy) = if let Some(path) = Self::provisional_path(entity) {
            (Some(path), false)
        } else if Self::is_legacy_provisional_id(entity) {
            (None, true)
        } else {
            return Ok(None);
        };

        let vault = crate::vault::Vault::open(&self.vault_root)?;
        let mut found = None;
        let inspect = |entry: &crate::vault::TreeEntry| -> Result<Option<BlockFingerprint>> {
            let Some(meta) = vault.meta(entry.id) else {
                return Ok(None);
            };
            let file = vault.read_note_with_max_size(&entry.path, Some(meta.size))?;
            let source = file.text_lossy();
            let analysis = crate::markdown::analyze(&source);
            let mut matched = None;
            for fingerprint in self.fingerprints(&entry.path, &source, &analysis) {
                if Self::matches_provisional_id(entity, &fingerprint) {
                    if matched.is_some() {
                        return Err(Error::Catalog(
                            "provisional block identity matched more than one current block".into(),
                        ));
                    }
                    matched = Some(fingerprint);
                }
            }
            Ok(matched)
        };

        if let Some(path) = only_path {
            // The path in an ID is composed; the file may spell it decomposed.
            let entry = vault
                .lookup(&path)
                .ok()
                .or_else(|| vault.notes().find(|note| note.path.nfc().eq(path.chars())));
            if let Some(entry) = entry
                && entry.kind == crate::vault::EntryKind::Note
            {
                found = inspect(entry)?;
            }
        } else if legacy {
            // Older indexes persist hash-only provisional IDs. Their path cannot be
            // recovered, so look up the fingerprint one note at a time.
            for entry in vault.notes() {
                match inspect(entry) {
                    Ok(Some(fingerprint)) => {
                        found = Some(fingerprint);
                        break;
                    }
                    Ok(None) | Err(Error::FileUnavailable(_)) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(found)
    }

    pub(super) fn provisional_or_catalog_id(
        fingerprint: &BlockFingerprint,
        identities: &HashMap<String, String>,
    ) -> Result<String> {
        if identities.is_empty() {
            return Self::provisional_id(fingerprint);
        }
        let key = fingerprint.key()?;
        match identities.get(&key) {
            Some(id) => Ok(id.clone()),
            None => Self::provisional_id(fingerprint),
        }
    }

    /// Minted IDs where they exist, provisional ones elsewhere. Writes nothing.
    pub fn identities_or_provisional(
        &self,
        fingerprints: &[BlockFingerprint],
    ) -> Result<Vec<String>> {
        let identities = self.identities.lock().unwrap();
        let ids = fingerprints
            .iter()
            .map(|fingerprint| Self::provisional_or_catalog_id(fingerprint, &identities))
            .collect::<Result<Vec<_>>>()?;
        Ok(ids)
    }

    /// The chunked index form avoids cloning every fingerprint into a second flat vector.
    pub fn identities_or_provisional_groups(
        &self,
        groups: &[Option<Vec<BlockFingerprint>>],
    ) -> Result<Vec<Option<Vec<String>>>> {
        let identities = self.identities.lock().unwrap();
        let ids = groups
            .iter()
            .map(|group| {
                group
                    .as_ref()
                    .map(|fingerprints| {
                        fingerprints
                            .iter()
                            .map(|fingerprint| {
                                Self::provisional_or_catalog_id(fingerprint, &identities)
                            })
                            .collect::<Result<Vec<_>>>()
                    })
                    .transpose()
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(ids)
    }

    pub fn mint_identity(&self, fingerprint: &BlockFingerprint) -> Result<String> {
        self.mint_identities(std::slice::from_ref(fingerprint))
            .map(|ids| ids[0].clone())
    }

    /// Mints all missing IDs and persists them in one immutable event.
    pub fn mint_identities(&self, fingerprints: &[BlockFingerprint]) -> Result<Vec<String>> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let ids = self.reserve_identities(fingerprints)?;
        self.flush_identity_mints_locked()?;
        Ok(ids)
    }

    /// Stops an externally disappeared block from being rediscovered by its old fingerprint.
    pub fn orphan_identity(&self, id: &str, fingerprint: &BlockFingerprint) -> Result<()> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let key = fingerprint.key()?;
        let events = self.events.lock().unwrap().clone();
        let aliases = alias_map_from_events(&events);
        let id = canonical_alias(&aliases, id);
        let active = active_identity_candidates_from_events(&events);
        if !active
            .get(&key)
            .is_some_and(|candidates| candidates.contains(&id))
        {
            return Ok(());
        }
        let fingerprint_value: Value =
            serde_json::from_str(&key).map_err(|error| Error::Catalog(error.to_string()))?;
        self.append(
            "identity.orphan",
            &id,
            serde_json::json!({"fingerprint":fingerprint_value}),
        )?;
        let events = self.events.lock().unwrap().clone();
        *self.identities.lock().unwrap() = identity_map_from_events(&events);
        *self.ambiguous_identities.lock().unwrap() = ambiguous_identity_keys(&events);
        Ok(())
    }

    /// Reserves IDs during an index pass; `flush_identity_mints` persists all chunks in one
    /// immutable event once the pass has completed. The SQLite transaction remains open
    /// until that event is durable.
    pub fn mint_identities_buffered(
        &self,
        fingerprints: &[BlockFingerprint],
    ) -> Result<Vec<String>> {
        let _operation = self.operation.lock()?;
        self.reserve_identities(fingerprints)
    }

    pub fn flush_identity_mints(&self) -> Result<()> {
        let _operation = self.operation.lock()?;
        self.flush_identity_mints_locked()
    }

    pub(super) fn reserve_identities(
        &self,
        fingerprints: &[BlockFingerprint],
    ) -> Result<Vec<String>> {
        let mut identities = self.identities.lock().unwrap();
        let mut state = self.state.lock().unwrap();
        let mut ids = Vec::with_capacity(fingerprints.len());
        let mut new = Vec::new();
        for fingerprint in fingerprints {
            let key = fingerprint.key()?;
            if self.ambiguous_identities.lock().unwrap().contains(&key) {
                return Err(Error::Catalog(format!(
                    "block fingerprint has conflicting identities: {key}"
                )));
            }
            if let Some(id) = identities.get(&key) {
                ids.push(id.clone());
                continue;
            }
            state.local_counter = state
                .local_counter
                .checked_add(1)
                .ok_or_else(|| Error::Catalog("block identity counter exhausted".into()))?;
            let counter = state.local_counter;
            let id = format!("{}:{counter}", state.device_id);
            let value: Value =
                serde_json::from_str(&key).map_err(|e| Error::Catalog(e.to_string()))?;
            identities.insert(value.to_string(), id.clone());
            new.push(serde_json::json!({"counter":counter,"block_id":id,"fingerprint":value}));
            ids.push(id);
        }
        drop(state);
        if !new.is_empty() {
            self.pending_identities.lock().unwrap().extend(new);
        }
        Ok(ids)
    }

    pub(super) fn flush_identity_mints_locked(&self) -> Result<()> {
        let mut pending = self.pending_identities.lock().unwrap();
        if pending.is_empty() {
            return Ok(());
        }
        let identities = std::mem::take(&mut *pending);
        drop(pending);
        let counter_end = self.state.lock().unwrap().local_counter;
        let device = self.device_id();
        if let Err(error) = self.append(
            "identity.mint",
            "blocks",
            serde_json::json!({
                "counter_end": counter_end,
                "identities": identities,
                "device_id": device
            }),
        ) {
            self.pending_identities.lock().unwrap().extend(identities);
            return Err(error);
        }
        Ok(())
    }

    /// Records a Rust-authorized edit or move that keeps the same logical block.
    pub fn transition_identity(
        &self,
        id: &str,
        from: &BlockFingerprint,
        to: &BlockFingerprint,
    ) -> Result<()> {
        self.transition_identities(&[(id.to_string(), from.clone(), to.clone())])
    }

    /// Records a group of identities changed by one app save in a single immutable event.
    pub fn transition_identities(
        &self,
        transitions: &[(String, BlockFingerprint, BlockFingerprint)],
    ) -> Result<()> {
        if transitions.is_empty() {
            return Ok(());
        }
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let transition_values = transitions
            .iter()
            .map(|(id, from, to)| {
                let from: Value = serde_json::from_str(&from.key()?)
                    .map_err(|e| Error::Catalog(e.to_string()))?;
                let to: Value =
                    serde_json::from_str(&to.key()?).map_err(|e| Error::Catalog(e.to_string()))?;
                Ok(serde_json::json!({"block_id":id,"from":from,"to":to}))
            })
            .collect::<Result<Vec<_>>>()?;
        self.append(
            "identity.transition",
            "blocks",
            serde_json::json!({"transitions":transition_values}),
        )?;
        let events = self.events.lock().unwrap().clone();
        *self.identities.lock().unwrap() = identity_map_from_events(&events);
        *self.ambiguous_identities.lock().unwrap() = ambiguous_identity_keys(&events);
        Ok(())
    }

    /// Adds an immutable alias after the caller has established the relationship.
    pub fn add_alias(&self, alias_id: &str, canonical_id: &str) -> Result<()> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        self.append_alias_locked(alias_id, canonical_id)?;
        let events = self.events.lock().unwrap().clone();
        *self.identities.lock().unwrap() = identity_map_from_events(&events);
        *self.ambiguous_identities.lock().unwrap() = ambiguous_identity_keys(&events);
        Ok(())
    }

    pub(super) fn append_alias_locked(&self, alias_id: &str, canonical_id: &str) -> Result<()> {
        if alias_id == canonical_id {
            return Ok(());
        }
        let events = self.events.lock().unwrap().clone();
        let aliases = alias_map_from_events(&events);
        if let Some(existing) = aliases.get(alias_id) {
            if canonical_alias(&aliases, existing) == canonical_alias(&aliases, canonical_id) {
                return Ok(());
            }
            return Err(Error::Catalog(format!(
                "identity alias already exists for {alias_id}"
            )));
        }
        let mut cursor = canonical_id.to_string();
        let mut seen = BTreeSet::new();
        while seen.insert(cursor.clone()) {
            if cursor == alias_id {
                return Err(Error::Catalog("alias cycle detected".into()));
            }
            let Some(next) = aliases.get(&cursor) else {
                break;
            };
            cursor = next.clone();
        }
        self.append(
            "alias.add",
            alias_id,
            serde_json::json!({"canonical_id":canonical_id}),
        )?;
        Ok(())
    }

    pub fn resolve_identity(&self, id: &str) -> Result<String> {
        let events = self.events.lock().unwrap();
        let aliases = alias_map_from_events(&events);
        let mut current = id.to_string();
        let mut seen = BTreeSet::new();
        while let Some(next) = aliases.get(&current) {
            if !seen.insert(current.clone()) {
                return Err(Error::Catalog("alias cycle detected".into()));
            }
            current = next.clone();
        }
        Ok(current)
    }

    /// Every alias with the ID it resolves to, once each.
    pub fn aliases(&self) -> Result<Vec<(String, String)>> {
        let aliases = alias_map_from_events(&self.events.lock().unwrap());
        let added: BTreeSet<String> = self
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.kind == "alias.add")
            .map(|e| e.entity.clone())
            .collect();
        added
            .into_iter()
            .filter(|from| aliases.contains_key(from))
            .map(|from| {
                let canonical = self.resolve_identity(&from)?;
                Ok((from, canonical))
            })
            .collect()
    }

    /// Relinks an orphaned identity after an explicit user confirmation. If the target
    /// fingerprint already has another identity, that ID is aliased to the orphan first.
    pub fn confirm_identity_relink(
        &self,
        from: &BlockFingerprint,
        to: &BlockFingerprint,
    ) -> Result<String> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let from_key = from.key()?;
        let to_key = to.key()?;
        if self
            .ambiguous_identities
            .lock()
            .unwrap()
            .contains(&from_key)
        {
            return Err(Error::Catalog(
                "the source fingerprint has more than one identity".into(),
            ));
        }
        if self.ambiguous_identities.lock().unwrap().contains(&to_key) {
            return Err(Error::Catalog(
                "the target fingerprint has more than one identity".into(),
            ));
        }
        let events = self.events.lock().unwrap().clone();
        let historical = identity_candidates_from_events(&events);
        let active = active_identity_candidates_from_events(&events);
        let active_source_ids = active.get(&from_key).cloned().unwrap_or_default();
        let orphaned_source_ids = historical
            .get(&from_key)
            .into_iter()
            .flatten()
            .filter(|id| !active_source_ids.contains(*id))
            .cloned()
            .collect::<BTreeSet<_>>();
        if orphaned_source_ids.len() > 1 {
            return Err(Error::Catalog(
                "the source fingerprint has more than one orphaned identity".into(),
            ));
        }
        let mut identity = orphaned_source_ids
            .into_iter()
            .next()
            .or_else(|| active_source_ids.iter().next().cloned());
        let target_identity = active
            .get(&to_key)
            .and_then(|ids| (ids.len() == 1).then(|| ids.iter().next().unwrap().clone()));
        if identity.is_none() {
            identity = Some(self.reserve_identities(std::slice::from_ref(from))?[0].clone());
            self.flush_identity_mints_locked()?;
        }
        let identity = identity.expect("identity was reserved above");
        if let Some(target_identity) = target_identity
            && self.resolve_identity(&target_identity)? != self.resolve_identity(&identity)?
        {
            let target_root = self.resolve_identity(&target_identity)?;
            self.append_alias_locked(&target_root, &identity)?;
        }
        let from_value: Value =
            serde_json::from_str(&from_key).map_err(|error| Error::Catalog(error.to_string()))?;
        let to_value: Value =
            serde_json::from_str(&to_key).map_err(|error| Error::Catalog(error.to_string()))?;
        self.append(
            "identity.transition",
            "blocks",
            serde_json::json!({
                "transitions":[{"block_id":identity,"from":from_value,"to":to_value}]
            }),
        )?;
        let events = self.events.lock().unwrap().clone();
        *self.identities.lock().unwrap() = identity_map_from_events(&events);
        *self.ambiguous_identities.lock().unwrap() = ambiguous_identity_keys(&events);
        Ok(identity)
    }
}
