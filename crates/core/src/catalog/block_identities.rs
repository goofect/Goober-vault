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

    /// What tells one text of a note from another, for temporary handles.
    fn text_revision(source: &str) -> blake3::Hash {
        blake3::hash(source.as_bytes())
    }

    /// The handle of a block with no stored ID. It names one block of one text of one
    /// note: once the text changes, nothing matches it (REQ-IDN-24).
    pub fn provisional_id(fingerprint: &BlockFingerprint, source: &str) -> Result<String> {
        Self::handle(fingerprint, &Self::text_revision(source))
    }

    fn handle(fingerprint: &BlockFingerprint, revision: &blake3::Hash) -> Result<String> {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut path = String::with_capacity(fingerprint.path.len().saturating_mul(2));
        for &byte in fingerprint.path.as_bytes() {
            path.push(HEX[(byte >> 4) as usize] as char);
            path.push(HEX[(byte & 0x0f) as usize] as char);
        }
        let mut digest = blake3::Hasher::new();
        digest.update(revision.as_bytes());
        digest.update(Self::provisional_digest(fingerprint).as_bytes());
        Ok(format!(
            "{PROVISIONAL_PATH_PREFIX}{path}:{}",
            digest.finalize().to_hex()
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

    pub(super) fn current_provisional_fingerprint(
        &self,
        entity: &str,
    ) -> Result<Option<BlockFingerprint>> {
        // Older handles named a block by its text alone; they have expired.
        let Some(path) = Self::provisional_path(entity) else {
            return Ok(None);
        };

        let vault = crate::vault::Vault::open(&self.vault_root)?;
        // The path in an ID is composed; the file may spell it decomposed.
        let entry = vault
            .lookup(&path)
            .ok()
            .or_else(|| vault.notes().find(|note| note.path.nfc().eq(path.chars())));
        let Some(entry) = entry.filter(|entry| entry.kind == crate::vault::EntryKind::Note) else {
            return Ok(None);
        };
        let Some(meta) = vault.meta(entry.id) else {
            return Ok(None);
        };
        let file = vault.read_note_with_max_size(&entry.path, Some(meta.size))?;
        let source = file.text_lossy();
        let analysis = crate::markdown::analyze(&source);
        let revision = Self::text_revision(&source);
        let mut found = None;
        for fingerprint in self.fingerprints(&entry.path, &source, &analysis) {
            if Self::handle(&fingerprint, &revision)? == entity {
                if found.is_some() {
                    return Err(Error::Catalog(
                        "provisional block identity matched more than one current block".into(),
                    ));
                }
                found = Some(fingerprint);
            }
        }
        Ok(found)
    }

    fn provisional_or_catalog_ids(
        fingerprints: &[BlockFingerprint],
        source: &str,
        identities: &HashMap<String, String>,
    ) -> Result<Vec<String>> {
        let revision = Self::text_revision(source);
        fingerprints
            .iter()
            .map(|fingerprint| {
                if !identities.is_empty()
                    && let Some(id) = identities.get(&fingerprint.key()?)
                {
                    return Ok(id.clone());
                }
                Self::handle(fingerprint, &revision)
            })
            .collect()
    }

    /// Minted IDs where they exist, handles for this text elsewhere. Writes nothing.
    pub fn identities_or_provisional(
        &self,
        fingerprints: &[BlockFingerprint],
        source: &str,
    ) -> Result<Vec<String>> {
        Self::provisional_or_catalog_ids(fingerprints, source, &self.identities.lock().unwrap())
    }

    /// The chunked index form avoids cloning every fingerprint into a second flat vector.
    /// Each group comes with the text it was read from.
    pub fn identities_or_provisional_groups(
        &self,
        groups: &[Option<Vec<BlockFingerprint>>],
        sources: &[Option<std::borrow::Cow<'_, str>>],
    ) -> Result<Vec<Option<Vec<String>>>> {
        let identities = self.identities.lock().unwrap();
        groups
            .iter()
            .zip(sources)
            .map(|(group, source)| {
                group
                    .as_ref()
                    .zip(source.as_ref())
                    .map(|(fingerprints, source)| {
                        Self::provisional_or_catalog_ids(fingerprints, source, &identities)
                    })
                    .transpose()
            })
            .collect()
    }

    /// The block ID a caller means. A temporary handle is looked up in its note as the
    /// note is now, so it stops meaning anything once the note changes (REQ-IDN-24).
    pub fn resolve_handle(&self, block_id: &str) -> Result<String> {
        if block_id.starts_with(PROVISIONAL_PREFIX)
            && let Some(fingerprint) = self.current_provisional_fingerprint(block_id)?
            && let Some(id) = self.identity_for(&fingerprint)?
        {
            return self.resolve_identity(&id);
        }
        self.resolve_identity(block_id)
    }

    /// As `resolve_handle`, minting the ID if the block has none: for work that has to
    /// outlast this text of the note. A handle that is no longer current stays as it is.
    pub fn pin_handle(&self, block_id: &str) -> Result<String> {
        if block_id.starts_with(PROVISIONAL_PREFIX)
            && let Some(fingerprint) = self.current_provisional_fingerprint(block_id)?
        {
            return self.mint_identity(&fingerprint);
        }
        self.resolve_identity(block_id)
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
            let id = uuid::Uuid::new_v4().to_string();
            let value: Value =
                serde_json::from_str(&key).map_err(|e| Error::Catalog(e.to_string()))?;
            identities.insert(value.to_string(), id.clone());
            let mut item = serde_json::json!({"block_id":id,"fingerprint":value});
            let superseded = self.superseded_by_mint(&key);
            if !superseded.is_empty() {
                item["supersedes"] = Value::Array(superseded);
            }
            new.push(item);
            ids.push(id);
        }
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
        let device = self.device_id();
        if let Err(error) = self.append(
            "identity.mint",
            "blocks",
            serde_json::json!({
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
        self.publish_identities(&events);
        Ok(())
    }

    /// Adds an immutable alias after the caller has established the relationship.
    pub fn add_alias(&self, alias_id: &str, canonical_id: &str) -> Result<()> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        self.append_alias_locked(alias_id, canonical_id)?;
        let events = self.events.lock().unwrap().clone();
        self.publish_identities(&events);
        Ok(())
    }

    pub(super) fn append_alias_locked(&self, alias_id: &str, canonical_id: &str) -> Result<()> {
        if [alias_id, canonical_id]
            .iter()
            .any(|id| id.starts_with(PROVISIONAL_PREFIX))
        {
            return Err(Error::Catalog(
                "a temporary handle cannot be an alias (REQ-IDN-07)".into(),
            ));
        }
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
        let active = bound_identity_candidates(&events, &self.unbound.lock().unwrap());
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
        self.publish_identities(&events);
        Ok(identity)
    }
}
