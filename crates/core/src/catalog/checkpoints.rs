//! Checkpoint hashes, vector clocks and compacted checkpoint state.

use super::*;

pub(super) fn checkpoint_hash(vector_clock: &BTreeMap<String, u64>) -> Result<String> {
    let bytes = serde_json::to_vec(vector_clock).map_err(|e| Error::Catalog(e.to_string()))?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

pub(super) fn clock_dominates(a: &BTreeMap<String, u64>, b: &BTreeMap<String, u64>) -> bool {
    b.iter()
        .all(|(device, sequence)| a.get(device).copied().unwrap_or_default() >= *sequence)
}

pub(super) fn maximal_checkpoint_hashes(
    checkpoints: &BTreeMap<String, CatalogCheckpoint>,
) -> Vec<String> {
    checkpoints
        .iter()
        .filter(|(hash, checkpoint)| {
            !checkpoints.iter().any(|(other_hash, other)| {
                other_hash != *hash
                    && clock_dominates(&other.vector_clock, &checkpoint.vector_clock)
                    && other.vector_clock != checkpoint.vector_clock
            })
        })
        .map(|(hash, _)| hash.clone())
        .collect()
}

pub(super) fn compact_checkpoint_state(events: &[CatalogEvent]) -> Result<Vec<CatalogEvent>> {
    let identities = identity_candidates_from_events(events)
        .into_iter()
        .collect::<BTreeMap<_, _>>();
    let entries = identities
        .into_iter()
        .flat_map(|(fingerprint, block_ids)| {
            let fingerprint = serde_json::from_str::<Value>(&fingerprint);
            block_ids.into_iter().map(move |block_id| {
                fingerprint.as_ref().map(|fingerprint| {
                    serde_json::json!({"fingerprint":fingerprint,"block_id":block_id})
                }).map_err(|error| Error::Catalog(error.to_string()))
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut state = Vec::new();
    if !entries.is_empty() {
        state.push(CatalogEvent {
            format_version: FORMAT_VERSION,
            device_id: "checkpoint".into(),
            sequence: 0,
            lamport: 0,
            kind: "checkpoint.identities".into(),
            entity: "blocks".into(),
            payload: serde_json::json!({"identities":entries}),
        });
    }

    let mut property_keys = BTreeSet::new();
    for event in events.iter().filter(|event| {
        matches!(
            event.kind.as_str(),
            "property.set" | "property.resolve" | "property.retire"
        )
    }) {
        for key in property_keys_in_event(event) {
            property_keys.insert((event.entity.clone(), key.to_string()));
        }
    }
    // A head must keep citing what it superseded, directly or not: the events in between
    // are dropped here, and an older one may be retained for another of its keys or by an
    // incomparable checkpoint.
    // shortcut: parents grow by one ID per edit of a key; use per-key clocks if that bloats.
    let mut heads = BTreeMap::<String, CatalogEvent>::new();
    for (entity, key) in property_keys {
        let mut parents = HashMap::<String, Vec<&str>>::new();
        for event in events.iter().filter(|event| event.entity == entity) {
            if let Some(property) = property_payload_for(event, &key) {
                parents
                    .entry(format!("{}:{}", event.device_id, event.sequence))
                    .or_default()
                    .extend(property_parents(property));
            }
        }
        for head in property_heads_from_events(events, &entity, &key) {
            let id = format!("{}:{}", head.device_id, head.sequence);
            let mut ancestors = BTreeSet::<&str>::new();
            let mut pending = vec![id.as_str()];
            while let Some(next) = pending.pop() {
                for &parent in parents.get(next).into_iter().flatten() {
                    if ancestors.insert(parent) {
                        pending.push(parent);
                    }
                }
            }
            let cited = serde_json::json!(ancestors);
            let head = heads.entry(id).or_insert(head);
            if let Some(property) = property_payload_for_mut(head, &key) {
                property["parents"] = cited;
            }
        }
    }
    state.extend(heads.into_values());

    let (ordered_transitions, _) = identity_transitions_in_causal_order(events);
    let applied_transitions = ordered_transitions
        .iter()
        .map(|event| (event.device_id.as_str(), event.sequence))
        .collect::<BTreeSet<_>>();
    // Keep clock cycles so later opens can report them instead of losing the diagnostic.
    state.extend(
        events
            .iter()
            .filter(|event| {
                if event.kind == "identity.transition" {
                    return !applied_transitions
                        .contains(&(event.device_id.as_str(), event.sequence));
                }
                !matches!(
                    event.kind.as_str(),
                    "identity.mint"
                        | "checkpoint.identities"
                        | "property.set"
                        | "property.resolve"
                        | "property.retire"
                )
            })
            .cloned(),
    );

    let mut seen = BTreeSet::new();
    state.retain(|event| {
        let id = if event.sequence == 0 {
            format!("{}:{}:{}", event.device_id, event.kind, event.entity)
        } else {
            format!("{}:{}", event.device_id, event.sequence)
        };
        seen.insert(id)
    });
    state.sort_by(|a, b| {
        a.lamport
            .cmp(&b.lamport)
            .then_with(|| a.device_id.cmp(&b.device_id))
            .then_with(|| a.sequence.cmp(&b.sequence))
    });
    Ok(state)
}
