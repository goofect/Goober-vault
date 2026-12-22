//! Identity events as a graph: candidates, causal order of transitions, aliases and note identity records.

use super::*;

pub(super) fn checkpoint_due(stats: (u64, u64), limits: (u64, u64)) -> bool {
    stats.0 >= limits.0 || stats.1 >= limits.1
}

pub(super) fn identity_candidates_from_events(
    events: &[CatalogEvent],
) -> HashMap<String, BTreeSet<String>> {
    let mut identities = HashMap::<String, BTreeSet<String>>::new();
    for event in events {
        match event.kind.as_str() {
            "identity.mint" | "checkpoint.identities" => {
                if let Some(items) = event.payload.get("identities").and_then(Value::as_array) {
                    for item in items {
                        if let (Some(fingerprint), Some(id)) = (
                            item.get("fingerprint"),
                            item.get("block_id").and_then(Value::as_str),
                        ) {
                            identities
                                .entry(fingerprint.to_string())
                                .or_default()
                                .insert(id.to_string());
                        }
                    }
                }
                if let Some(fingerprint) = event.payload.get("fingerprint") {
                    identities
                        .entry(fingerprint.to_string())
                        .or_default()
                        .insert(event.entity.clone());
                }
            }
            "device.register" => {
                if let Some(reconciliation) = event.payload.get("identity_reconciliation")
                    && let Some(items) = reconciliation.get("identities").and_then(Value::as_array)
                {
                    for item in items {
                        if let (Some(fingerprint), Some(id)) = (
                            item.get("fingerprint"),
                            item.get("block_id").and_then(Value::as_str),
                        ) {
                            identities
                                .entry(fingerprint.to_string())
                                .or_default()
                                .insert(id.to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let aliases = alias_map_from_events(events);
    let mut places = Places::new(&identities, &aliases);
    let (transitions, _) = identity_transitions_in_causal_order(events);
    for event in transitions {
        if let Some(items) = event.payload.get("transitions").and_then(Value::as_array) {
            for transition in items {
                if let (Some(_from), Some(to), Some(id)) = (
                    transition.get("from"),
                    transition.get("to"),
                    transition.get("block_id").and_then(Value::as_str),
                ) {
                    places.move_to(&mut identities, id, to.to_string());
                }
            }
        } else if let Some(to) = event.payload.get("to") {
            places.move_to(&mut identities, &event.entity, to.to_string());
        }
    }
    remove_superseded(&mut identities, events, &aliases);
    identities
        .into_iter()
        .map(|(fingerprint, candidates)| {
            let canonical = candidates
                .into_iter()
                .map(|id| canonical_alias(&aliases, &id))
                .collect();
            (fingerprint, canonical)
        })
        .collect()
}

pub(super) fn identity_transition_clock(event: &CatalogEvent) -> Option<BTreeMap<String, u64>> {
    let values = event.payload.get("vector_clock")?.as_object()?;
    values
        .iter()
        .map(|(device, sequence)| Some((device.clone(), sequence.as_u64()?)))
        .collect()
}

pub(super) fn cyclic_transition_indices(outgoing: &[BTreeSet<usize>]) -> BTreeSet<usize> {
    // Tarjan's strongly connected components with an explicit stack, so depth is not bounded by the call stack.
    let successors = outgoing
        .iter()
        .map(|set| set.iter().copied().collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let mut next_index = 0;
    let mut indices = vec![None; outgoing.len()];
    let mut lowlinks = vec![0; outgoing.len()];
    let mut stack = Vec::new();
    let mut on_stack = vec![false; outgoing.len()];
    let mut cyclic = BTreeSet::new();
    for root in 0..outgoing.len() {
        if indices[root].is_some() {
            continue;
        }
        let mut work = vec![(root, 0usize)];
        while let Some(&(node, cursor)) = work.last() {
            if indices[node].is_none() {
                indices[node] = Some(next_index);
                lowlinks[node] = next_index;
                next_index += 1;
                stack.push(node);
                on_stack[node] = true;
            }
            if let Some(&next) = successors[node].get(cursor) {
                work.last_mut().unwrap().1 += 1;
                if indices[next].is_none() {
                    work.push((next, 0));
                } else if on_stack[next] {
                    lowlinks[node] = lowlinks[node].min(indices[next].unwrap());
                }
                continue;
            }
            work.pop();
            if let Some(&(parent, _)) = work.last() {
                lowlinks[parent] = lowlinks[parent].min(lowlinks[node]);
            }
            if Some(lowlinks[node]) == indices[node] {
                let mut component = Vec::new();
                while let Some(member) = stack.pop() {
                    on_stack[member] = false;
                    component.push(member);
                    if member == node {
                        break;
                    }
                }
                if component.len() > 1 || outgoing[node].contains(&node) {
                    cyclic.extend(component);
                }
            }
        }
    }
    cyclic
}

/// Vector-clock order is a partial order; device and sequence make concurrent events stable.
///
/// Each device's transitions are already in order, so the common case is a merge of the
/// per-device sequences (D139). Input whose clocks disagree with the sequences (a clock cycle)
/// takes the exact graph path, which diagnoses the cycle and still orders the other events.
pub(super) fn identity_transitions_in_causal_order(
    events: &[CatalogEvent],
) -> (Vec<CatalogEvent>, Vec<String>) {
    let transitions = events
        .iter()
        .filter(|event| event.kind == "identity.transition")
        .collect::<Vec<_>>();
    match merge_identity_transitions(&transitions) {
        Some(ordered) => (ordered, Vec::new()),
        None => identity_transitions_by_graph(&transitions),
    }
}

/// Merges the per-device sequences. Returns `None` unless every event has a clock and each
/// device's clocks never go backwards; then no later event of a device can precede another
/// device's head without its own head preceding it too, so comparing heads is enough and the
/// merge never blocks.
pub(super) fn merge_identity_transitions(
    transitions: &[&CatalogEvent],
) -> Option<Vec<CatalogEvent>> {
    let mut streams = BTreeMap::<&str, Vec<usize>>::new();
    for (index, event) in transitions.iter().enumerate() {
        streams.entry(&event.device_id).or_default().push(index);
    }
    let clocks = transitions
        .iter()
        .map(|event| identity_transition_clock(event))
        .collect::<Option<Vec<_>>>()?;
    let mut streams = streams.into_values().collect::<Vec<_>>();
    for stream in &mut streams {
        stream.sort_by_key(|index| transitions[*index].sequence);
        if stream
            .windows(2)
            .any(|pair| !clock_dominates(&clocks[pair[1]], &clocks[pair[0]]))
        {
            return None;
        }
    }
    let mut positions = vec![0; streams.len()];
    let mut ordered = Vec::with_capacity(transitions.len());
    while ordered.len() < transitions.len() {
        let heads = streams
            .iter()
            .zip(&positions)
            .filter_map(|(stream, position)| stream.get(*position).copied())
            .collect::<Vec<_>>();
        let selected = streams.iter().enumerate().find_map(|(device, stream)| {
            let head = *stream.get(positions[device])?;
            let preceded = heads.iter().any(|other| {
                clock_dominates(&clocks[head], &clocks[*other])
                    && !clock_dominates(&clocks[*other], &clocks[head])
            });
            (!preceded).then_some(device)
        })?;
        ordered.push(transitions[streams[selected][positions[selected]]].clone());
        positions[selected] += 1;
    }
    Some(ordered)
}

/// Orders the transitions through their precedence graph. Events on a cycle are left out and
/// diagnosed; events after them are still ordered.
pub(super) fn identity_transitions_by_graph(
    transitions: &[&CatalogEvent],
) -> (Vec<CatalogEvent>, Vec<String>) {
    let mut outgoing = vec![BTreeSet::<usize>::new(); transitions.len()];
    let mut indegree = vec![0usize; transitions.len()];
    let mut add_edge = |from: usize, to: usize| {
        if outgoing[from].insert(to) {
            indegree[to] += 1;
        }
    };
    let clocks = transitions
        .iter()
        .map(|event| identity_transition_clock(event))
        .collect::<Vec<_>>();
    for left in 0..transitions.len() {
        for right in (left + 1)..transitions.len() {
            let a = &transitions[left];
            let b = &transitions[right];
            if a.device_id == b.device_id && a.sequence != b.sequence {
                if a.sequence < b.sequence {
                    add_edge(left, right);
                } else {
                    add_edge(right, left);
                }
            }
            if let (Some(a_clock), Some(b_clock)) = (&clocks[left], &clocks[right]) {
                let a_before_b =
                    clock_dominates(b_clock, a_clock) && !clock_dominates(a_clock, b_clock);
                let b_before_a =
                    clock_dominates(a_clock, b_clock) && !clock_dominates(b_clock, a_clock);
                if a_before_b {
                    add_edge(left, right);
                } else if b_before_a {
                    add_edge(right, left);
                }
            }
        }
    }
    let cyclic = cyclic_transition_indices(&outgoing);
    let mut remaining_indegree = vec![0usize; transitions.len()];
    for (from, destinations) in outgoing.iter().enumerate() {
        if cyclic.contains(&from) {
            continue;
        }
        for destination in destinations {
            if !cyclic.contains(destination) {
                remaining_indegree[*destination] += 1;
            }
        }
    }
    let mut ready = BTreeSet::new();
    for (index, event) in transitions.iter().enumerate() {
        if !cyclic.contains(&index) && remaining_indegree[index] == 0 {
            ready.insert((event.device_id.clone(), event.sequence, index));
        }
    }
    let mut ordered = Vec::with_capacity(transitions.len());
    while let Some((_, _, index)) = ready.pop_first() {
        ordered.push(transitions[index].clone());
        for next in &outgoing[index] {
            if cyclic.contains(next) {
                continue;
            }
            remaining_indegree[*next] -= 1;
            if remaining_indegree[*next] == 0 {
                let event = &transitions[*next];
                ready.insert((event.device_id.clone(), event.sequence, *next));
            }
        }
    }
    let mut diagnostics = Vec::new();
    if !cyclic.is_empty() {
        let devices = cyclic
            .iter()
            .map(|index| transitions[*index].device_id.clone())
            .collect::<BTreeSet<_>>();
        diagnostics.push(format!(
            "identity.transition causal clock cycle among devices {}; transitions in the cycle were ignored.",
            devices.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    (ordered, diagnostics)
}

/// Where each ID is bound, so a move does not search every text. Joined IDs move as one.
struct Places<'a> {
    aliases: &'a HashMap<String, String>,
    held: HashMap<String, BTreeSet<(String, String)>>,
}

impl<'a> Places<'a> {
    fn new(
        identities: &HashMap<String, BTreeSet<String>>,
        aliases: &'a HashMap<String, String>,
    ) -> Self {
        let mut held = HashMap::<String, BTreeSet<(String, String)>>::new();
        for (fingerprint, ids) in identities {
            for id in ids {
                held.entry(canonical_alias(aliases, id))
                    .or_default()
                    .insert((fingerprint.clone(), id.clone()));
            }
        }
        Self { aliases, held }
    }

    fn move_to(
        &mut self,
        identities: &mut HashMap<String, BTreeSet<String>>,
        id: &str,
        to: String,
    ) {
        let root = canonical_alias(self.aliases, id);
        for (fingerprint, bound) in self.held.remove(&root).unwrap_or_default() {
            if let Some(candidates) = identities.get_mut(&fingerprint) {
                candidates.remove(&bound);
                if candidates.is_empty() {
                    identities.remove(&fingerprint);
                }
            }
        }
        identities
            .entry(to.clone())
            .or_default()
            .insert(id.to_string());
        self.held
            .entry(root)
            .or_default()
            .insert((to, id.to_string()));
    }
}

pub(super) fn alias_map_from_events(events: &[CatalogEvent]) -> HashMap<String, String> {
    let mut aliases = HashMap::new();
    // Temporary handles that two devices aliased to different IDs: neither wins.
    let mut contested = BTreeSet::new();
    for event in events {
        if event.kind == "alias.add" {
            if let Some(canonical) = event.payload.get("canonical_id").and_then(Value::as_str)
                && let Some(previous) = aliases.insert(event.entity.clone(), canonical.to_string())
                && previous != canonical
                && event.entity.starts_with(PROVISIONAL_PREFIX)
            {
                contested.insert(event.entity.clone());
            }
        } else if event.kind == "device.register"
            && let Some(items) = event
                .payload
                .get("identity_reconciliation")
                .and_then(|batch| batch.get("aliases"))
                .and_then(Value::as_array)
        {
            for item in items {
                if let (Some(alias), Some(canonical)) = (
                    item.get("alias_id").and_then(Value::as_str),
                    item.get("canonical_id").and_then(Value::as_str),
                ) {
                    aliases.insert(alias.to_string(), canonical.to_string());
                }
            }
        }
    }
    aliases.retain(|alias, _| !contested.contains(alias));
    // Joined IDs read as the smallest of their set (REQ-IDN-17).
    aliases.extend(joined_ids(events));
    aliases
}

pub(super) fn note_identity_records_from_events(
    events: &[CatalogEvent],
) -> BTreeMap<String, NoteIdentity> {
    let mut records = BTreeMap::<String, NoteIdentity>::new();
    for event in events {
        match event.kind.as_str() {
            "note.identity.mint" => {
                if let Some(id) = event.payload.get("note_id").and_then(Value::as_str) {
                    records.insert(
                        id.to_string(),
                        NoteIdentity {
                            id: id.to_string(),
                            path: event.entity.clone(),
                            content_hash: event
                                .payload
                                .get("content_hash")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            orphaned: false,
                        },
                    );
                }
            }
            "note.identity.mint_batch" => {
                if let Some(notes) = event.payload.get("notes").and_then(Value::as_array) {
                    for note in notes {
                        if let (Some(id), Some(path)) = (
                            note.get("note_id").and_then(Value::as_str),
                            note.get("path").and_then(Value::as_str),
                        ) {
                            records.insert(
                                id.to_string(),
                                NoteIdentity {
                                    id: id.to_string(),
                                    path: path.to_string(),
                                    content_hash: note
                                        .get("content_hash")
                                        .and_then(Value::as_str)
                                        .map(str::to_string),
                                    orphaned: false,
                                },
                            );
                        }
                    }
                }
            }
            "note.identity.hash" => {
                if let (Some(id), Some(hash)) = (
                    event.payload.get("note_id").and_then(Value::as_str),
                    event.payload.get("content_hash").and_then(Value::as_str),
                ) && let Some(record) = records.get_mut(id)
                {
                    record.content_hash = Some(hash.to_string());
                }
            }
            "note.identity.hash_batch" => {
                if let Some(hashes) = event.payload.get("hashes").and_then(Value::as_array) {
                    for hash in hashes {
                        if let (Some(id), Some(content_hash)) = (
                            hash.get("note_id").and_then(Value::as_str),
                            hash.get("content_hash").and_then(Value::as_str),
                        ) && let Some(record) = records.get_mut(id)
                        {
                            record.content_hash = Some(content_hash.to_string());
                        }
                    }
                }
            }
            "note.identity.orphan" => {
                let Some(id) = event.payload.get("note_id").and_then(Value::as_str) else {
                    continue;
                };
                let Some(path) = event.payload.get("path").and_then(Value::as_str) else {
                    continue;
                };
                if event.entity == id
                    && let Some(record) = records.get_mut(id)
                    && record.path == path
                {
                    record.orphaned = true;
                }
            }
            "note.identity.transition" | "note.identity.relink" => {
                let Some(id) = event.payload.get("note_id").and_then(Value::as_str) else {
                    continue;
                };
                if let Some(displaced) = event
                    .payload
                    .get("displaced_note_id")
                    .and_then(Value::as_str)
                {
                    records.remove(displaced);
                }
                if let Some(record) = records.get_mut(id) {
                    if let Some(path) = event.payload.get("to").and_then(Value::as_str) {
                        record.path = path.to_string();
                    }
                    if let Some(hash) = event.payload.get("content_hash").and_then(Value::as_str) {
                        record.content_hash = Some(hash.to_string());
                    }
                    record.orphaned = false;
                }
            }
            _ => {}
        }
    }
    records
}

pub(super) fn confirmed_note_identity_path_gone(vault_root: &Path, path: &str) -> bool {
    let path = Path::new(path);
    let Some(components) = path
        .components()
        .map(|component| match component {
            Component::Normal(name) => Some(name.to_os_string()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    if components.is_empty() || !crate::vault::is_note(path) {
        return false;
    }

    let mut candidate = vault_root.to_path_buf();
    for (index, component) in components.iter().enumerate() {
        candidate.push(component);
        match fs::symlink_metadata(&candidate) {
            Ok(metadata) if index + 1 < components.len() => {
                if metadata.file_type().is_symlink() || !metadata.is_dir() {
                    return true;
                }
            }
            Ok(metadata) => return !metadata.is_file(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return true,
            Err(_) => return false,
        }
    }
    false
}

pub(super) fn canonical_alias(aliases: &HashMap<String, String>, id: &str) -> String {
    let mut current = id.to_string();
    let mut seen = BTreeSet::new();
    while let Some(next) = aliases.get(&current) {
        if !seen.insert(current.clone()) {
            break;
        }
        current = next.clone();
    }
    current
}

pub(super) fn identity_map_from_events(events: &[CatalogEvent]) -> HashMap<String, String> {
    single_bindings(&active_identity_candidates_from_events(events))
}

pub(super) fn single_bindings(
    candidates: &HashMap<String, BTreeSet<String>>,
) -> HashMap<String, String> {
    candidates
        .iter()
        .filter(|(_, ids)| ids.len() == 1)
        .map(|(key, ids)| (key.clone(), ids.iter().next().unwrap().clone()))
        .collect()
}

pub(super) fn contested_keys(candidates: &HashMap<String, BTreeSet<String>>) -> BTreeSet<String> {
    candidates
        .iter()
        .filter(|(_, ids)| ids.len() > 1)
        .map(|(key, _)| key.clone())
        .collect()
}

pub(super) fn ambiguous_identity_keys(events: &[CatalogEvent]) -> BTreeSet<String> {
    contested_keys(&active_identity_candidates_from_events(events))
}

pub(super) fn active_identity_candidates_from_events(
    events: &[CatalogEvent],
) -> HashMap<String, BTreeSet<String>> {
    let mut identities = identity_candidates_from_events(events);
    let aliases = alias_map_from_events(events);
    let transitions = identity_transitions_in_causal_order(events).0;
    for orphan in events
        .iter()
        .filter(|event| event.kind == "identity.orphan")
    {
        let Some(fingerprint_value) = orphan.payload.get("fingerprint") else {
            continue;
        };
        let fingerprint = fingerprint_value.to_string();
        let id = canonical_alias(&aliases, &orphan.entity);
        // Older versions recorded a block as gone when they only failed to find it, so
        // such a record no longer removes a binding. It still decides between two.
        if !identity_orphan_reactivated(orphan, &transitions, &aliases)
            && let Some(candidates) = identities.get_mut(&fingerprint)
            && candidates.len() > 1
        {
            candidates.remove(&id);
        }
    }
    // A block whose join was undone stays with the smaller ID.
    for ((smaller, larger), linked) in link_states(events) {
        if linked {
            continue;
        }
        let (smaller, larger) = (
            canonical_alias(&aliases, &smaller),
            canonical_alias(&aliases, &larger),
        );
        for candidates in identities.values_mut() {
            if smaller != larger && candidates.contains(&smaller) {
                candidates.remove(&larger);
            }
        }
    }
    identities
}

/// Drops the bindings a later mint replaced, unless the old ID has moved back since.
fn remove_superseded(
    identities: &mut HashMap<String, BTreeSet<String>>,
    events: &[CatalogEvent],
    aliases: &HashMap<String, String>,
) {
    let superseding = events
        .iter()
        .filter(|event| event.kind == "identity.mint")
        .filter_map(|event| event.payload.get("identities").and_then(Value::as_array))
        .flatten()
        .filter_map(|item| {
            Some((
                item.get("fingerprint")?,
                item.get("supersedes")?.as_array()?,
            ))
        })
        .collect::<Vec<_>>();
    if superseding.is_empty() {
        return;
    }
    let transitions = identity_transitions_in_causal_order(events).0;
    for (fingerprint, replaced) in superseding {
        let key = fingerprint.to_string();
        for old in replaced {
            let Some(id) = old.get("block_id").and_then(Value::as_str) else {
                continue;
            };
            let seen = old
                .get("seen")
                .and_then(|seen| serde_json::from_value(seen.clone()).ok())
                .unwrap_or_default();
            if !moved_back_since(&transitions, aliases, id, fingerprint, &seen)
                && let Some(candidates) = identities.get_mut(&key)
                && candidates.len() > 1
            {
                candidates.remove(id);
            }
        }
    }
}

/// Whether a move onto this text was recorded after the records `seen` names.
pub(super) fn moved_back_since(
    transitions: &[CatalogEvent],
    aliases: &HashMap<String, String>,
    id: &str,
    fingerprint: &Value,
    seen: &BTreeMap<String, u64>,
) -> bool {
    let id = canonical_alias(aliases, id);
    transitions.iter().any(|transition| {
        transition.sequence > seen.get(&transition.device_id).copied().unwrap_or_default()
            && transition
                .payload
                .get("transitions")
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    items.iter().any(|item| {
                        item.get("block_id")
                            .and_then(Value::as_str)
                            .is_some_and(|moved| canonical_alias(aliases, moved) == id)
                            && item.get("to") == Some(fingerprint)
                    })
                })
    })
}

pub(super) fn identity_orphan_reactivated(
    orphan: &CatalogEvent,
    transitions: &[CatalogEvent],
    aliases: &HashMap<String, String>,
) -> bool {
    let Some(fingerprint) = orphan.payload.get("fingerprint") else {
        return false;
    };
    let id = canonical_alias(aliases, &orphan.entity);
    transitions.iter().any(|transition| {
        if !identity_event_happens_after(transition, orphan) {
            return false;
        }
        let Some(items) = transition
            .payload
            .get("transitions")
            .and_then(Value::as_array)
        else {
            return false;
        };
        items.iter().any(|item| {
            item.get("block_id")
                .and_then(Value::as_str)
                .is_some_and(|transition_id| canonical_alias(aliases, transition_id) == id)
                && item.get("to").is_some_and(|to| to == fingerprint)
        })
    })
}

pub(super) fn identity_event_happens_after(after: &CatalogEvent, before: &CatalogEvent) -> bool {
    if after.device_id == before.device_id {
        return after.sequence > before.sequence;
    }
    let (Some(after_clock), Some(before_clock)) = (
        identity_transition_clock(after),
        identity_transition_clock(before),
    ) else {
        return false;
    };
    clock_dominates(&after_clock, &before_clock) && !clock_dominates(&before_clock, &after_clock)
}
