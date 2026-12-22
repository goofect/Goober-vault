//! Two IDs for one block: joined by a record that a person can undo (REQ-IDN-17).

use super::*;

pub(super) const LINK_EVENT: &str = "identity.link";
pub(super) const UNLINK_EVENT: &str = "identity.unlink";

/// Two block IDs, the smaller first.
type Pair = (String, String);

/// Two IDs that were joined, and whether they still are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct IdentityLink {
    /// The smaller ID, which a joined block shows, then the other.
    pub ids: [String; 2],
    pub linked: bool,
    /// Where the block was last recorded, and how it read there.
    pub path: Option<String>,
    pub excerpt: Option<String>,
}

fn pair(a: &str, b: &str) -> Pair {
    if a < b {
        (a.into(), b.into())
    } else {
        (b.into(), a.into())
    }
}

/// The latest record about each pair of IDs: joined or not.
pub(super) fn link_states(events: &[CatalogEvent]) -> BTreeMap<Pair, bool> {
    let mut latest = BTreeMap::<Pair, ((u64, String), bool)>::new();
    for event in events {
        if !matches!(event.kind.as_str(), LINK_EVENT | UNLINK_EVENT) {
            continue;
        }
        let Some([a, b]) = event
            .payload
            .get("ids")
            .and_then(Value::as_array)
            .and_then(|ids| <&[Value; 2]>::try_from(ids.as_slice()).ok())
        else {
            continue;
        };
        let (Some(a), Some(b)) = (a.as_str(), b.as_str()) else {
            continue;
        };
        let order = (event.lamport, event.key());
        let state = (order, event.kind == LINK_EVENT);
        let held = latest.entry(pair(a, b)).or_insert_with(|| state.clone());
        if state.0 > held.0 {
            *held = state;
        }
    }
    latest
        .into_iter()
        .map(|(pair, (_, linked))| (pair, linked))
        .collect()
}

/// Every joined ID but the smallest of its set, with that smallest one.
pub(super) fn joined_ids(events: &[CatalogEvent]) -> Vec<(String, String)> {
    fn root(parents: &BTreeMap<String, String>, id: &str) -> String {
        let mut current = id;
        while let Some(parent) = parents.get(current) {
            current = parent;
        }
        current.into()
    }
    // A parent is always smaller than its child, so no chain can loop.
    let mut parents = BTreeMap::<String, String>::new();
    for ((a, b), linked) in link_states(events) {
        if !linked {
            continue;
        }
        let (a, b) = (root(&parents, &a), root(&parents, &b));
        if a != b {
            let (smaller, larger) = pair(&a, &b);
            parents.insert(larger, smaller);
        }
    }
    parents
        .keys()
        .map(|id| (id.clone(), root(&parents, id)))
        .collect()
}

/// Which source claimed each ID for one block: a device that minted it, or a checkpoint.
fn claims(events: &[CatalogEvent]) -> HashMap<(String, String), BTreeSet<String>> {
    let aliases = alias_map_from_events(events);
    let mut claims = HashMap::<(String, String), BTreeSet<String>>::new();
    for (position, event) in events.iter().enumerate() {
        let source = match event.kind.as_str() {
            "identity.mint" => event.device_id.clone(),
            "checkpoint.identities" => format!("checkpoint {position}"),
            _ => continue,
        };
        let items = event.payload.get("identities").and_then(Value::as_array);
        for item in items.into_iter().flatten() {
            if let (Some(fingerprint), Some(id)) = (
                item.get("fingerprint"),
                item.get("block_id").and_then(Value::as_str),
            ) {
                claims
                    .entry((fingerprint.to_string(), canonical_alias(&aliases, id)))
                    .or_default()
                    .insert(source.clone());
            }
        }
    }
    claims
}

/// The pairs that two sources claim for one block and that no record has spoken about. A
/// moved block is no claim: its mover minted nothing where it arrived.
fn competing_pairs(events: &[CatalogEvent]) -> BTreeSet<Pair> {
    let states = link_states(events);
    let claims = claims(events);
    let mut found = BTreeSet::new();
    for (fingerprint, ids) in active_identity_candidates_from_events(events) {
        let mut ids = ids.into_iter();
        let Some(smallest) = ids.next() else {
            continue;
        };
        for other in ids {
            let by = |id: &String| claims.get(&(fingerprint.clone(), id.clone()));
            let apart = match (by(&smallest), by(&other)) {
                (Some(a), Some(b)) => !a.is_subset(b) && !b.is_subset(a),
                _ => false,
            };
            let pair = pair(&smallest, &other);
            if apart && !states.contains_key(&pair) {
                found.insert(pair);
            }
        }
    }
    found
}

impl Catalog {
    /// Joins the IDs that two devices each gave one block (REQ-IDN-17).
    pub fn link_competing(&self) -> Result<()> {
        if self.read_only {
            return Ok(());
        }
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let pairs = competing_pairs(&self.events.lock().unwrap());
        for (smaller, larger) in &pairs {
            self.append(
                LINK_EVENT,
                smaller,
                serde_json::json!({"ids": [smaller, larger]}),
            )?;
        }
        if !pairs.is_empty() {
            let events = self.events.lock().unwrap().clone();
            self.publish_identities(&events);
        }
        Ok(())
    }

    /// Joins two IDs or parts them again, as a person asked.
    pub fn set_identity_link(&self, a: &str, b: &str, linked: bool) -> Result<()> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let (smaller, larger) = pair(a, b);
        if !link_states(&self.events.lock().unwrap())
            .contains_key(&(smaller.clone(), larger.clone()))
        {
            return Err(Error::Catalog("these two IDs were never joined".into()));
        }
        let kind = if linked { LINK_EVENT } else { UNLINK_EVENT };
        self.append(
            kind,
            &smaller,
            serde_json::json!({"ids": [smaller, larger]}),
        )?;
        let events = self.events.lock().unwrap().clone();
        self.publish_identities(&events);
        Ok(())
    }

    /// Every pair that was ever joined, with where its block last was.
    pub fn identity_links(&self) -> Vec<IdentityLink> {
        let states = link_states(&self.events.lock().unwrap());
        states
            .into_iter()
            .map(|((smaller, larger), linked)| {
                let recorded = self
                    .recorded_place(&smaller)
                    .or_else(|| self.recorded_place(&larger));
                let (path, excerpt) = recorded.unzip();
                IdentityLink {
                    ids: [smaller, larger],
                    linked,
                    path,
                    excerpt,
                }
            })
            .collect()
    }
}
