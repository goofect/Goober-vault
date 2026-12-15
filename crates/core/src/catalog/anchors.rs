//! Authored portable anchors and anchored identity reconciliation; reads and new device state.

use super::*;

pub(super) fn portable_anchor_is_authored(
    vault: &crate::vault::Vault,
    fingerprint: &BlockFingerprint,
) -> Result<bool> {
    let mut paths = Vec::<(String, bool)>::new();
    let source_note_exists = if let Ok(entry) = vault.lookup(&fingerprint.path)
        && entry.kind == crate::vault::EntryKind::Note
    {
        paths.push((entry.path.clone(), true));
        true
    } else {
        false
    };
    if !source_note_exists {
        paths.extend(vault.notes().map(|entry| (entry.path.clone(), false)));
    }
    if paths.is_empty() {
        return Ok(false);
    }

    for (path, source_path) in paths {
        let (file, lossy) = match vault.read_note_lossy(&path) {
            Ok(read) => read,
            Err(error) if source_path => return Err(error),
            Err(_) => continue,
        };
        if lossy {
            if source_path {
                return Err(Error::Catalog(format!(
                    "cannot reconcile an authored anchor in invalid UTF-8 note {path}"
                )));
            }
            continue;
        }
        let Some(source) = file.text() else {
            continue;
        };
        let analysis = crate::markdown::analyze(source);
        let collision_limit = analysis.blocks.len().min(u32::MAX as usize) as u32;
        let anchors = analysis
            .blocks
            .iter()
            .filter(|block| block.anchor_status == Some(crate::markdown::AnchorStatus::Primary))
            .filter_map(|block| block.anchor.as_deref())
            .collect::<HashSet<_>>();
        for collision in 0..=collision_limit {
            if anchors
                .contains(crate::fingerprint::portable_anchor(fingerprint, collision)?.as_str())
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(super) fn anchored_identity_reconciliation(
    vault_root: &Path,
    unpublished: &[CatalogEvent],
    published_events: &[CatalogEvent],
) -> Result<Option<Value>> {
    if !unpublished.iter().any(|event| {
        matches!(
            event.kind.as_str(),
            "identity.mint" | "checkpoint.identities"
        )
    }) {
        return Ok(None);
    }
    let vault = crate::vault::Vault::open(vault_root)?;
    let mut checked_fingerprints = HashMap::<String, bool>::new();
    let mut identities = BTreeMap::<(String, String), Value>::new();
    let mut identity_ids = BTreeSet::<String>::new();
    let mut source_events = BTreeSet::<(String, u64)>::new();

    for event in unpublished.iter().filter(|event| {
        matches!(
            event.kind.as_str(),
            "identity.mint" | "checkpoint.identities"
        )
    }) {
        let Some(items) = event.payload.get("identities").and_then(Value::as_array) else {
            continue;
        };
        let mut found = false;
        for item in items {
            let (Some(id), Some(fingerprint_value)) = (
                item.get("block_id").and_then(Value::as_str),
                item.get("fingerprint"),
            ) else {
                continue;
            };
            let fingerprint: BlockFingerprint =
                serde_json::from_value(fingerprint_value.clone())
                    .map_err(|error| Error::Catalog(error.to_string()))?;
            let key = fingerprint.key()?;
            let anchored = if let Some(anchored) = checked_fingerprints.get(&key) {
                *anchored
            } else {
                let anchored = portable_anchor_is_authored(&vault, &fingerprint)?;
                checked_fingerprints.insert(key.clone(), anchored);
                anchored
            };
            if !anchored {
                continue;
            }
            identities.insert((key, id.to_string()), item.clone());
            identity_ids.insert(id.to_string());
            identity_ids.insert(Catalog::provisional_id(&fingerprint)?);
            found = true;
        }
        if found {
            source_events.insert((event.device_id.clone(), event.sequence));
        }
    }

    if identities.is_empty() {
        return Ok(None);
    }

    let mut aliases = BTreeMap::<String, String>::new();
    loop {
        let mut added_id = false;
        for event in unpublished.iter().filter(|event| event.kind == "alias.add") {
            let Some(canonical) = event.payload.get("canonical_id").and_then(Value::as_str) else {
                continue;
            };
            if identity_ids.contains(&event.entity) || identity_ids.contains(canonical) {
                if aliases
                    .insert(event.entity.clone(), canonical.to_string())
                    .is_none()
                {
                    source_events.insert((event.device_id.clone(), event.sequence));
                }
                added_id |= identity_ids.insert(event.entity.clone());
                added_id |= identity_ids.insert(canonical.to_string());
            }
        }
        if !added_id {
            break;
        }
    }

    let existing_identities = identity_candidates_from_events(published_events);
    let selected_fingerprints = identities
        .keys()
        .map(|(fingerprint, _)| fingerprint.clone())
        .collect::<BTreeSet<_>>();
    for fingerprint in selected_fingerprints {
        let Some(candidates) = existing_identities.get(&fingerprint) else {
            continue;
        };
        if candidates.len() != 1 {
            continue;
        }
        let canonical = candidates.first().unwrap();
        for (key, id) in identities.keys().filter(|(key, _)| key == &fingerprint) {
            let _ = key;
            if id != canonical {
                aliases.insert(id.clone(), canonical.clone());
            }
        }
    }

    Ok(Some(serde_json::json!({
        "source_events": source_events
            .into_iter()
            .map(|(device_id, sequence)| serde_json::json!({"device_id":device_id,"sequence":sequence}))
            .collect::<Vec<_>>(),
        "identities": identities.into_values().collect::<Vec<_>>(),
        "aliases": aliases
            .into_iter()
            .map(|(alias_id, canonical_id)| serde_json::json!({"alias_id":alias_id,"canonical_id":canonical_id}))
            .collect::<Vec<_>>()
    })))
}

impl CatalogRead {
    /// Events this device appends after a gap that only a rejected checkpoint fills would
    /// never be applied.
    pub(super) fn has_rejected_gap(&self, device_id: &str) -> bool {
        self.rejected_checkpoint_coverage.get(device_id) > self.vector_clock.get(device_id)
    }
}

/// Stores and returns a new local identity, with its own sequence and counter.
pub(super) fn new_device_state(
    state_path: &Path,
    operation: &CatalogOperationLock,
) -> Result<DeviceState> {
    let state = DeviceState {
        device_id: uuid::Uuid::new_v4().to_string(),
        last_sequence: 0,
        local_counter: 0,
    };
    let bytes = serde_json::to_vec(&state).map_err(|error| Error::Catalog(error.to_string()))?;
    write_device_state(state_path, &bytes, operation)
        .map_err(|error| io_error(state_path, error))?;
    Ok(state)
}
