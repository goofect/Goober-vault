//! Catalog: app-only property values.

use super::*;

impl Catalog {
    pub(super) fn property_heads(&self, entity: &str, key: &str) -> Vec<CatalogEvent> {
        let events = self.events.lock().unwrap();
        let aliases = alias_map_from_events(&events);
        let wanted = canonical_alias(&aliases, entity);
        property_heads_among(
            &events,
            |written| canonical_alias(&aliases, written) == wanted,
            key,
        )
    }

    pub(super) fn resolve_app_property_entity_locked(
        &self,
        entity: &str,
    ) -> Result<(String, Option<BlockFingerprint>)> {
        if !entity.starts_with(PROVISIONAL_PREFIX) {
            let aliases = alias_map_from_events(&self.events.lock().unwrap());
            return Ok((canonical_alias(&aliases, entity), None));
        }
        let fingerprint = self.current_provisional_fingerprint(entity)?;
        let Some(fingerprint) = fingerprint else {
            return Ok((entity.to_string(), None));
        };
        let key = fingerprint.key()?;
        if self.ambiguous_identities.lock().unwrap().contains(&key) {
            return Ok((entity.to_string(), Some(fingerprint)));
        }
        let id = { self.identities.lock().unwrap().get(&key).cloned() };
        if let Some(id) = id {
            return Ok((id, None));
        }
        Ok((entity.to_string(), Some(fingerprint)))
    }

    pub(super) fn finish_app_property_entity_locked(
        &self,
        entity: String,
        fingerprint: Option<&BlockFingerprint>,
    ) -> Result<String> {
        if !entity.starts_with(PROVISIONAL_PREFIX) {
            return Ok(entity);
        }
        let Some(fingerprint) = fingerprint else {
            return Err(Error::Catalog(
                "block app-property write requires a current block identity".into(),
            ));
        };
        let key = fingerprint.key()?;
        if self.ambiguous_identities.lock().unwrap().contains(&key) {
            return Err(Error::Catalog(format!(
                "block fingerprint has conflicting identities: {key}"
            )));
        }
        let ids = self.reserve_identities(std::slice::from_ref(fingerprint))?;
        self.flush_identity_mints_locked()?;
        Ok(ids[0].clone())
    }

    pub(super) fn app_property_entity_locked(
        &self,
        entity: &str,
        mint_missing: bool,
    ) -> Result<String> {
        let (entity, fingerprint) = self.resolve_app_property_entity_locked(entity)?;
        if mint_missing {
            self.finish_app_property_entity_locked(entity, fingerprint.as_ref())
        } else {
            Ok(entity)
        }
    }

    pub fn app_property(&self, entity: &str, key: &str) -> AppPropertyState {
        let entity = self
            .app_property_entity_locked(entity, false)
            .unwrap_or_else(|_| entity.to_string());
        let mut heads = self.property_heads(&entity, key);
        heads.sort_by(|a, b| {
            a.lamport
                .cmp(&b.lamport)
                .then_with(|| a.device_id.cmp(&b.device_id))
        });
        let value = heads
            .last()
            .and_then(|event| property_payload_for(event, key))
            .and_then(property_value);
        let ids = heads
            .iter()
            .map(|e| format!("{}:{}", e.device_id, e.sequence))
            .collect::<Vec<_>>();
        // Joined IDs that say the same thing do not disagree.
        let agreeing = heads.windows(2).all(|pair| {
            property_payload_for(&pair[0], key).and_then(property_value)
                == property_payload_for(&pair[1], key).and_then(property_value)
        }) && heads
            .iter()
            .map(|head| &head.entity)
            .collect::<BTreeSet<_>>()
            .len()
            == heads.len();
        AppPropertyState {
            present: value.is_some(),
            value,
            conflicted: ids.len() > 1 && !agreeing,
            heads: ids,
        }
    }

    /// Current app-only values in deterministic entity/key order, including unresolved
    /// concurrent heads so the derived index can expose conflicts.
    pub fn all_app_properties(&self) -> Vec<AppPropertyEntry> {
        let events = self.events.lock().unwrap().clone();
        let aliases = alias_map_from_events(&events);
        let keys: BTreeSet<(String, String)> = events
            .iter()
            .filter(|event| {
                matches!(
                    event.kind.as_str(),
                    "property.set" | "property.resolve" | "property.retire"
                )
            })
            .flat_map(|event| {
                property_keys_in_event(event)
                    .into_iter()
                    .map(|key| (canonical_alias(&aliases, &event.entity), key.to_string()))
            })
            .collect();
        keys.into_iter()
            .map(|(entity, key)| AppPropertyEntry {
                state: self.app_property(&entity, &key),
                entity,
                key,
            })
            .collect()
    }

    pub fn set_app_property(
        &self,
        entity: &str,
        key: &str,
        value: Value,
        expected_heads: &[String],
    ) -> Result<AppPropertyState> {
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

    /// Writes several app properties for one note in one event, after checking each
    /// property's observed heads while holding the catalog writer lock.
    pub fn set_app_properties(
        &self,
        entity: &str,
        writes: &[AppPropertyWrite],
    ) -> Result<Vec<AppPropertyState>> {
        if writes.is_empty() {
            return Err(Error::Catalog("app-property batch is empty".into()));
        }
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let (entity, fingerprint) = self.resolve_app_property_entity_locked(entity)?;
        let mut seen = BTreeSet::new();
        let mut properties = Vec::with_capacity(writes.len());
        for write in writes {
            if !seen.insert(write.key.as_str()) {
                return Err(Error::Catalog(format!(
                    "app-property batch repeats key {}",
                    write.key
                )));
            }
            let mut current_heads = self.property_heads(&entity, &write.key);
            current_heads.sort_by(|a, b| {
                a.lamport
                    .cmp(&b.lamport)
                    .then_with(|| a.device_id.cmp(&b.device_id))
            });
            let mut actual = current_heads
                .iter()
                .map(|event| format!("{}:{}", event.device_id, event.sequence))
                .collect::<Vec<_>>();
            let mut expected = write.expected_heads.clone();
            expected.sort();
            actual.sort();
            if expected != actual {
                return Err(Error::Catalog(format!(
                    "app-property revision conflict for {}",
                    write.key
                )));
            }
            properties.push(property_set_entry(&write.key, &write.value, &expected));
        }
        let entity = self.finish_app_property_entity_locked(entity, fingerprint.as_ref())?;
        self.append(
            "property.set",
            &entity,
            serde_json::json!({"properties":properties}),
        )?;
        Ok(writes
            .iter()
            .map(|write| self.app_property(&entity, &write.key))
            .collect())
    }

    pub fn resolve_app_property(
        &self,
        entity: &str,
        key: &str,
        value: Option<Value>,
        competing_heads: &[String],
    ) -> Result<AppPropertyState> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let entity = self.app_property_entity_locked(entity, false)?;
        let current = self.app_property(&entity, key);
        let mut expected = competing_heads.to_vec();
        let mut actual = current.heads.clone();
        expected.sort();
        actual.sort();
        if expected != actual || expected.is_empty() {
            return Err(Error::Catalog(
                "app-property conflict changed before resolution".into(),
            ));
        }
        let entity = self.app_property_entity_locked(&entity, true)?;
        let mut payload = serde_json::json!({
            "key": key,
            "heads": expected,
            "resolves": expected,
        });
        if let Some(value) = value {
            payload["value"] = value;
        }
        self.append("property.resolve", &entity, payload)?;
        Ok(self.app_property(&entity, key))
    }

    pub fn retire_app_property(
        &self,
        entity: &str,
        key: &str,
        expected_heads: &[String],
    ) -> Result<AppPropertyState> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let entity = self.app_property_entity_locked(entity, false)?;
        let current = self.app_property(&entity, key);
        let mut expected = expected_heads.to_vec();
        let mut actual = current.heads.clone();
        expected.sort();
        actual.sort();
        if expected != actual || expected.is_empty() || current.conflicted {
            return Err(Error::Catalog("app-property revision conflict".into()));
        }
        let entity = self.app_property_entity_locked(&entity, true)?;
        self.append(
            "property.set",
            &entity,
            serde_json::json!({
                "properties":[property_set_entry(
                    key,
                    &serde_json::json!({"remove":true}),
                    &expected
                )]
            }),
        )?;
        Ok(self.app_property(&entity, key))
    }

    /// Undo or redo of app-only values (D22). Every key's heads are checked before
    /// anything is written, so a stale key rejects the whole restore. Keys with a value
    /// go in one `property.set` event; keys that had no value are removed. A key that
    /// should be absent and already is needs no event.
    pub fn restore_app_properties(
        &self,
        entity: &str,
        restores: &[AppPropertyRestore],
    ) -> Result<Vec<AppPropertyState>> {
        if restores.is_empty() {
            return Err(Error::Catalog("app-property restore is empty".into()));
        }
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let entity = self.app_property_entity_locked(entity, false)?;
        let mut seen = BTreeSet::new();
        let mut properties = Vec::new();
        let mut removals = Vec::new();
        for restore in restores {
            if !seen.insert(restore.key.as_str()) {
                return Err(Error::Catalog(format!(
                    "app-property restore repeats key {}",
                    restore.key
                )));
            }
            let current = self.app_property(&entity, &restore.key);
            let mut expected = restore.expected_heads.clone();
            let mut actual = current.heads.clone();
            expected.sort();
            actual.sort();
            if expected != actual || current.conflicted {
                return Err(Error::Catalog(format!(
                    "app-property revision conflict for {}",
                    restore.key
                )));
            }
            if !restore.retire {
                properties.push(property_set_entry(&restore.key, &restore.value, &expected));
            } else if current.present {
                removals.push(property_set_entry(
                    &restore.key,
                    &serde_json::json!({"remove":true}),
                    &expected,
                ));
            }
        }
        properties.extend(removals);
        if !properties.is_empty() {
            let entity = self.app_property_entity_locked(&entity, true)?;
            self.append(
                "property.set",
                &entity,
                serde_json::json!({"properties":properties}),
            )?;
        }
        Ok(restores
            .iter()
            .map(|restore| self.app_property(&entity, &restore.key))
            .collect())
    }
}
