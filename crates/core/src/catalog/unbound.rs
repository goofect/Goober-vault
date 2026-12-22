//! The bindings this device saw vanish (REQ-IDN-18). The list is device-local: nothing
//! here syncs, and no synced record is removed.

use super::*;

const UNBOUND_FILE: &str = "unbound-identities.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Unbound {
    pub(super) block_id: String,
    /// The fingerprint key the block had when it vanished.
    pub(super) fingerprint: String,
    /// What this device had seen then. A later move back onto the text ends the mark.
    pub(super) seen: BTreeMap<String, u64>,
}

fn unbound_path(state_path: &Path) -> Option<PathBuf> {
    // A read-only catalog has no device state, so it keeps no list.
    (!state_path.as_os_str().is_empty()).then(|| state_path.with_file_name(UNBOUND_FILE))
}

/// A missing or damaged list is an empty one: identity data never blocks opening.
pub(super) fn read_unbound(state_path: &Path) -> Vec<Unbound> {
    unbound_path(state_path)
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(super) fn write_unbound(state_path: &Path, unbound: &[Unbound]) -> Result<()> {
    let Some(path) = unbound_path(state_path) else {
        return Ok(());
    };
    let bytes = serde_json::to_vec(unbound).map_err(|e| Error::Catalog(e.to_string()))?;
    replace_file(&path, &bytes).map_err(|error| io_error(&path, error))
}

/// The active bindings of the synced records, without those this device saw vanish.
pub(super) fn bound_identity_candidates(
    events: &[CatalogEvent],
    unbound: &[Unbound],
) -> HashMap<String, BTreeSet<String>> {
    let mut identities = active_identity_candidates_from_events(events);
    if unbound.is_empty() {
        return identities;
    }
    let aliases = alias_map_from_events(events);
    let transitions = identity_transitions_in_causal_order(events).0;
    for mark in unbound {
        let Ok(fingerprint) = serde_json::from_str::<Value>(&mark.fingerprint) else {
            continue;
        };
        let id = canonical_alias(&aliases, &mark.block_id);
        if moved_back_since(&transitions, &aliases, &id, &fingerprint, &mark.seen) {
            continue;
        }
        if let Some(candidates) = identities.get_mut(&mark.fingerprint) {
            candidates.remove(&id);
            if candidates.is_empty() {
                identities.remove(&mark.fingerprint);
            }
        }
    }
    identities
}

impl Catalog {
    /// Recomputes what each fingerprint resolves to on this device.
    pub(super) fn publish_identities(&self, events: &[CatalogEvent]) {
        let candidates = bound_identity_candidates(events, &self.unbound.lock().unwrap());
        *self.identities.lock().unwrap() = single_bindings(&candidates);
        *self.ambiguous_identities.lock().unwrap() = contested_keys(&candidates);
    }

    /// Stops a block this device saw vanish from being picked up by its old fingerprint
    /// here. The synced binding stays, so another device can still find the block.
    pub fn unbind_identity(&self, id: &str, fingerprint: &BlockFingerprint) -> Result<()> {
        self.unbind_identities(&[(id.to_string(), fingerprint.clone())])
    }

    /// The same for many blocks, reading and writing once.
    pub(crate) fn unbind_identities(&self, gone: &[(String, BlockFingerprint)]) -> Result<()> {
        if gone.is_empty() {
            return Ok(());
        }
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let aliases = self.aliases_now();
        let events = self.events.lock().unwrap().clone();
        let mut unbound = self.unbound.lock().unwrap().clone();
        let mut bound = bound_identity_candidates(&events, &unbound);
        let seen = self.vector_clock.lock().unwrap().clone();
        let mut marks = Vec::new();
        for (id, fingerprint) in gone {
            let key = fingerprint.key()?;
            let id = canonical_alias(&aliases, id);
            if bound
                .get_mut(&key)
                .is_some_and(|candidates| candidates.remove(&id))
            {
                marks.push(Unbound {
                    block_id: id,
                    fingerprint: key,
                    seen: seen.clone(),
                });
            }
        }
        if marks.is_empty() {
            return Ok(());
        }
        let replaced = marks
            .iter()
            .map(|mark| (mark.block_id.clone(), mark.fingerprint.clone()))
            .collect::<HashSet<_>>();
        unbound
            .retain(|mark| !replaced.contains(&(mark.block_id.clone(), mark.fingerprint.clone())));
        unbound.extend(marks);
        if !self.read_only {
            write_unbound(&self.state_path, &unbound)?;
        }
        *self.unbound.lock().unwrap() = unbound;
        self.publish_identities(&events);
        Ok(())
    }

    /// What a new ID for this fingerprint replaces: the IDs this device saw vanish from
    /// it. Carried by the mint, so other devices do not see two names for one block.
    pub(super) fn superseded_by_mint(&self, fingerprint_key: &str) -> Vec<Value> {
        self.unbound
            .lock()
            .unwrap()
            .iter()
            .filter(|mark| mark.fingerprint == fingerprint_key)
            .map(|mark| serde_json::json!({"block_id":mark.block_id,"seen":mark.seen}))
            .collect()
    }
}
