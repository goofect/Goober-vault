//! Durable, append-only vault events and block identity.
//!
//! The catalog is synced with a vault. Device sequence/counter state lives beside the
//! rebuildable local index, so an index rebuild cannot mint different block identities.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
use unicode_normalization::UnicodeNormalization;

use crate::{Error, Result};

const FORMAT_VERSION: u32 = 1;
/// A device checkpoints after this many events or bytes of its own since the last one.
const CHECKPOINT_EVENTS: u64 = 1_000;
const CHECKPOINT_BYTES: u64 = 16 * 1024 * 1024;
/// Prefix of IDs that were derived from a fingerprint and not yet minted.
pub const PROVISIONAL_PREFIX: &str = "provisional:";
const PROVISIONAL_PATH_PREFIX: &str = "provisional:v2:";
const CATALOG_DIR: &str = ".notes-app/catalog";
static CATALOG_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<CatalogLocalLock>>>> = OnceLock::new();

struct CatalogLocalLock {
    gate: Mutex<()>,
    file: Mutex<Option<crate::lock::LockedFile>>,
}

#[derive(Clone)]
struct CatalogOperationLock {
    state_path: Option<PathBuf>,
    local: Arc<CatalogLocalLock>,
    #[cfg(test)]
    blocked_test_event: Arc<Mutex<Option<std::sync::mpsc::Sender<CatalogOperationTestEvent>>>>,
}

#[cfg(test)]
enum CatalogOperationTestEvent {
    LockBlocked,
    Finished(std::result::Result<(), String>),
}

struct CatalogOperationGuard<'a> {
    local: &'a CatalogLocalLock,
    _local: MutexGuard<'a, ()>,
}

impl Drop for CatalogOperationGuard<'_> {
    fn drop(&mut self) {
        drop(self.local.file.lock().unwrap().take());
    }
}

impl CatalogOperationLock {
    fn lock(&self) -> Result<CatalogOperationGuard<'_>> {
        let local = self.local.gate.lock().unwrap();
        if let Some(state_path) = &self.state_path {
            let parent = state_path.parent().unwrap_or_else(|| Path::new("."));
            fs::create_dir_all(parent).map_err(|error| io_error(parent, error))?;
            let file = loop {
                ensure_device_state(state_path).map_err(|error| io_error(state_path, error))?;
                let file = match OpenOptions::new().read(true).write(true).open(state_path) {
                    Ok(file) => file,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(io_error(state_path, error)),
                };
                let file = match crate::lock::try_lock(file) {
                    Ok(file) => file,
                    Err(std::fs::TryLockError::WouldBlock) => {
                        #[cfg(test)]
                        if let Some(event) = self.blocked_test_event.lock().unwrap().as_ref() {
                            let _ = event.send(CatalogOperationTestEvent::LockBlocked);
                        }
                        let file = OpenOptions::new()
                            .read(true)
                            .write(true)
                            .open(state_path)
                            .map_err(|error| io_error(state_path, error))?;
                        crate::lock::lock(file).map_err(|error| io_error(state_path, error))?
                    }
                    Err(std::fs::TryLockError::Error(error)) => {
                        return Err(io_error(state_path, error));
                    }
                };
                if counter_path_matches(state_path, file.file())
                    .map_err(|error| io_error(state_path, error))?
                {
                    break file;
                }
            };
            *self.local.file.lock().unwrap() = Some(file);
        }
        Ok(CatalogOperationGuard {
            local: &self.local,
            _local: local,
        })
    }
}

fn operation_lock(state_path: &Path) -> CatalogOperationLock {
    let filename = state_path.file_name().unwrap_or_default();
    let parent = state_path.parent().unwrap_or_else(|| Path::new("."));
    let parent = parent
        .canonicalize()
        .unwrap_or_else(|_| parent.to_path_buf());
    let key = parent.join(filename);
    let local = CATALOG_LOCKS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .entry(key)
        .or_insert_with(|| {
            Arc::new(CatalogLocalLock {
                gate: Mutex::new(()),
                file: Mutex::new(None),
            })
        })
        .clone();
    CatalogOperationLock {
        state_path: Some(state_path.to_path_buf()),
        local,
        #[cfg(test)]
        blocked_test_event: Arc::new(Mutex::new(None)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEvent {
    pub format_version: u32,
    pub device_id: String,
    pub sequence: u64,
    pub lamport: u64,
    pub kind: String,
    pub entity: String,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DeviceState {
    device_id: String,
    last_sequence: u64,
    local_counter: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
pub struct BlockFingerprint {
    pub path: String,
    pub heading_path: Vec<String>,
    pub kind: String,
    pub content_hash: String,
    pub occurrence_rank: u32,
}

impl BlockFingerprint {
    pub fn new(
        path: &str,
        heading_path: &[String],
        kind: &str,
        source: &str,
        occurrence_rank: u32,
    ) -> Self {
        let normalized: Cow<'_, str> = if source.is_ascii() && !source.as_bytes().contains(&b'\r') {
            Cow::Borrowed(source)
        } else {
            Cow::Owned(
                source
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .nfc()
                    .collect(),
            )
        };
        Self {
            path: normalize_fingerprint_text(path),
            heading_path: heading_path
                .iter()
                .map(|part| normalize_fingerprint_text(part))
                .collect(),
            kind: kind.to_string(),
            content_hash: blake3::hash(normalized.as_bytes()).to_hex().to_string(),
            occurrence_rank,
        }
    }

    pub(crate) fn key(&self) -> Result<String> {
        // Keep the sorted key order used by the prior Value-based encoding. These strings
        // are catalog map keys, so changing their byte representation would break lookup.
        serde_json::to_string(&self.key_view()).map_err(|e| Error::Catalog(e.to_string()))
    }
}

#[derive(Serialize)]
struct FingerprintKey<'a> {
    content_hash: &'a str,
    heading_path: &'a [String],
    kind: &'a str,
    occurrence_rank: u32,
    path: &'a str,
}

impl BlockFingerprint {
    fn key_view(&self) -> FingerprintKey<'_> {
        FingerprintKey {
            content_hash: &self.content_hash,
            heading_path: &self.heading_path,
            kind: &self.kind,
            occurrence_rank: self.occurrence_rank,
            path: &self.path,
        }
    }
}

fn normalize_fingerprint_text(text: &str) -> String {
    if text.is_ascii() {
        text.to_string()
    } else {
        text.nfc().collect()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct AppPropertyState {
    #[ts(type = "unknown | null")]
    pub value: Option<Value>,
    pub heads: Vec<String>,
    pub conflicted: bool,
    /// Whether the key has a value, which may be an explicit `null`. `value` alone cannot
    /// tell an empty value from none once it crosses into the renderer; undo needs to (D98).
    pub present: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct AppPropertyWrite {
    pub key: String,
    #[ts(type = "unknown")]
    pub value: Value,
    pub expected_heads: Vec<String>,
}

/// One key of an undo or redo of app-only values (D22): a value to set again or, with
/// `retire`, the absence the key had before, restored by retiring it (§5.1).
/// D147 records that absence as a revision-checked remove so inheritance resumes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct AppPropertyRestore {
    pub key: String,
    #[ts(type = "unknown")]
    pub value: Value,
    pub retire: bool,
    pub expected_heads: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppPropertyEntry {
    pub entity: String,
    pub key: String,
    pub state: AppPropertyState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteIdentity {
    pub id: String,
    pub path: String,
    pub content_hash: Option<String>,
    #[serde(default)]
    pub orphaned: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
pub struct CatalogSyncState {
    pub incomplete_devices: Vec<String>,
    pub ambiguous_fingerprints: Vec<String>,
    #[ts(optional)]
    pub diagnostics: Option<Vec<String>>,
}

/// Outcome of choosing one schema version as the resolution of all current heads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SchemaResolution {
    /// The chosen content is now the only head.
    Resolved { hash: String },
    /// The cited heads were not the complete current set; nothing was written.
    StaleHeads { heads: Vec<String> },
}

#[derive(Debug, Clone)]
pub(crate) struct WorkingSchemaFile {
    pub schema_id: String,
    pub path: String,
    pub hash: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CatalogDeviceState {
    pub device_id: String,
    pub retired: bool,
    /// The device this app is running on; it cannot be retired from itself.
    pub is_local: bool,
    #[ts(type = "number")]
    pub last_sequence: u64,
    pub acknowledged_checkpoints: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CatalogCheckpoint {
    format_version: u32,
    vector_clock: BTreeMap<String, u64>,
    lamport: u64,
    #[serde(default)]
    retirements: BTreeMap<String, u64>,
    state: Vec<CatalogEvent>,
}

struct CatalogRead {
    events: Vec<CatalogEvent>,
    tail_events: Vec<CatalogEvent>,
    /// Events a retired device wrote after the point where it was retired. They are never
    /// applied; the device reports them in a conflict file when it returns.
    ignored_events: Vec<CatalogEvent>,
    sync_state: CatalogSyncState,
    retirements: BTreeMap<String, u64>,
    rejected_checkpoint_coverage: BTreeMap<String, u64>,
    vector_clock: BTreeMap<String, u64>,
    lamport: u64,
    checkpoints: BTreeMap<String, CatalogCheckpoint>,
    checkpoint_clocks: BTreeSet<BTreeMap<String, u64>>,
    tail_stats: HashMap<String, (u64, u64)>,
}

/// The local device's serialized event writer. Keep one instance per open vault session.
pub struct Catalog {
    vault_root: PathBuf,
    state_path: PathBuf,
    state: Mutex<DeviceState>,
    events: Mutex<Vec<CatalogEvent>>,
    identities: Mutex<HashMap<String, String>>,
    ambiguous_identities: Mutex<BTreeSet<String>>,
    pending_identities: Mutex<Vec<Value>>,
    sync_state: Mutex<CatalogSyncState>,
    retirements: Mutex<BTreeMap<String, u64>>,
    vector_clock: Mutex<BTreeMap<String, u64>>,
    lamport: Mutex<u64>,
    checkpoints: Mutex<BTreeMap<String, CatalogCheckpoint>>,
    checkpoint_clocks: Mutex<BTreeSet<BTreeMap<String, u64>>>,
    tail_stats: Mutex<HashMap<String, (u64, u64)>>,
    operation: CatalogOperationLock,
    /// (events, bytes) since the last checkpoint that trigger the next one.
    checkpoint_limits: (u64, u64),
    /// Opened for a read-only vault (D66): events are kept in memory and nothing is
    /// written, neither into the vault nor to a device state file.
    read_only: bool,
    #[cfg(test)]
    fail_next_append: std::sync::atomic::AtomicBool,
}

fn checkpoint_due(stats: (u64, u64), limits: (u64, u64)) -> bool {
    stats.0 >= limits.0 || stats.1 >= limits.1
}

fn identity_candidates_from_events(events: &[CatalogEvent]) -> HashMap<String, BTreeSet<String>> {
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
    let (transitions, _) = identity_transitions_in_causal_order(events);
    for event in transitions {
        if let Some(items) = event.payload.get("transitions").and_then(Value::as_array) {
            for transition in items {
                if let (Some(_from), Some(to), Some(id)) = (
                    transition.get("from"),
                    transition.get("to"),
                    transition.get("block_id").and_then(Value::as_str),
                ) {
                    remove_identity_id(&mut identities, id);
                    identities
                        .entry(to.to_string())
                        .or_default()
                        .insert(id.to_string());
                }
            }
        } else if let Some(to) = event.payload.get("to") {
            remove_identity_id(&mut identities, &event.entity);
            identities
                .entry(to.to_string())
                .or_default()
                .insert(event.entity.clone());
        }
    }
    let aliases = alias_map_from_events(events);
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

fn identity_transition_clock(event: &CatalogEvent) -> Option<BTreeMap<String, u64>> {
    let values = event.payload.get("vector_clock")?.as_object()?;
    values
        .iter()
        .map(|(device, sequence)| Some((device.clone(), sequence.as_u64()?)))
        .collect()
}

fn cyclic_transition_indices(outgoing: &[BTreeSet<usize>]) -> BTreeSet<usize> {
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
fn identity_transitions_in_causal_order(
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
fn merge_identity_transitions(transitions: &[&CatalogEvent]) -> Option<Vec<CatalogEvent>> {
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
fn identity_transitions_by_graph(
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
    drop(add_edge);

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

fn remove_identity_id(identities: &mut HashMap<String, BTreeSet<String>>, block_id: &str) {
    identities.retain(|_, candidates| {
        candidates.remove(block_id);
        !candidates.is_empty()
    });
}

fn alias_map_from_events(events: &[CatalogEvent]) -> HashMap<String, String> {
    let mut aliases = HashMap::new();
    for event in events {
        if event.kind == "alias.add" {
            if let Some(canonical) = event.payload.get("canonical_id").and_then(Value::as_str) {
                aliases.insert(event.entity.clone(), canonical.to_string());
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
    aliases
}

fn note_identity_records_from_events(events: &[CatalogEvent]) -> BTreeMap<String, NoteIdentity> {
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

fn confirmed_note_identity_path_gone(vault_root: &Path, path: &str) -> bool {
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

fn canonical_alias(aliases: &HashMap<String, String>, id: &str) -> String {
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

fn identity_map_from_events(events: &[CatalogEvent]) -> HashMap<String, String> {
    active_identity_candidates_from_events(events)
        .into_iter()
        .filter_map(|(fingerprint, ids)| {
            (ids.len() == 1).then(|| (fingerprint, ids.into_iter().next().unwrap()))
        })
        .collect()
}

fn ambiguous_identity_keys(events: &[CatalogEvent]) -> BTreeSet<String> {
    active_identity_candidates_from_events(events)
        .into_iter()
        .filter_map(|(fingerprint, ids)| (ids.len() > 1).then_some(fingerprint))
        .collect()
}

fn active_identity_candidates_from_events(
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
        if !identity_orphan_reactivated(orphan, &transitions, &aliases)
            && let Some(candidates) = identities.get_mut(&fingerprint)
        {
            candidates.remove(&id);
            if candidates.is_empty() {
                identities.remove(&fingerprint);
            }
        }
    }
    identities
}

fn identity_orphan_reactivated(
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

fn identity_event_happens_after(after: &CatalogEvent, before: &CatalogEvent) -> bool {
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

fn io_error(path: &Path, source: io::Error) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn checked_vault_dir(root: &Path, relative: &Path) -> Result<Option<PathBuf>> {
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(Error::Catalog(
                "catalog path must stay inside the vault".into(),
            ));
        };
        current.push(name);
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(io_error(&current, error)),
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(Error::Catalog(format!(
                "{} must be a real folder",
                current.display()
            )));
        }
    }
    Ok(Some(current))
}

fn ensure_vault_dir(root: &Path, relative: &Path) -> Result<PathBuf> {
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(Error::Catalog(
                "catalog path must stay inside the vault".into(),
            ));
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(Error::Catalog(format!(
                    "{} must be a real folder",
                    current.display()
                )));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&current).map_err(|e| io_error(&current, e))?;
            }
            Err(error) => return Err(io_error(&current, error)),
        }
    }
    Ok(current)
}

#[cfg(test)]
thread_local! {
    /// Stops the next catalog write halfway, as a crash or a full disk would.
    static TRUNCATE_NEXT_WRITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn write_synced(file: &mut fs::File, bytes: &[u8]) -> io::Result<()> {
    #[cfg(test)]
    if TRUNCATE_NEXT_WRITE.replace(false) {
        file.write_all(&bytes[..bytes.len() / 2])?;
        return Err(io::Error::other("injected partial write"));
    }
    file.write_all(bytes)?;
    file.sync_all()
}

/// Creates `path` complete or not at all, and never replaces an existing file.
fn write_new_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    crate::write_token::issue_bytes(path, bytes);
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("path has no parent directory"))?;
    let tmp = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        uuid::Uuid::new_v4()
    ));
    let result = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        write_synced(&mut file, bytes)?;
        // A hard link publishes the complete file atomically and refuses to replace a
        // simultaneous creator.
        match fs::hard_link(&tmp, path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Err(error),
            // A filesystem without hard links: check, then rename.
            Err(_) if path.exists() => return Err(io::ErrorKind::AlreadyExists.into()),
            Err(_) => fs::rename(&tmp, path)?,
        }
        #[cfg(unix)]
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    // Already gone if it was renamed into place.
    let _ = fs::remove_file(&tmp);
    result
}

fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    crate::write_token::issue_bytes(path, bytes);
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("path has no parent directory"))?;
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        uuid::Uuid::new_v4()
    ));
    let result = (|| {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        #[cfg(unix)]
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

/// Creates a complete initial device state without exposing a partial file.
fn ensure_device_state(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("device state path has no parent directory"))?;
    fs::create_dir_all(parent)?;
    match fs::metadata(path) {
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }

    let state = DeviceState {
        device_id: uuid::Uuid::new_v4().to_string(),
        last_sequence: 0,
        local_counter: 0,
    };
    let bytes = serde_json::to_vec(&state).map_err(io::Error::other)?;
    let tmp = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        uuid::Uuid::new_v4()
    ));
    let result = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        match fs::hard_link(&tmp, path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(()),
            Err(error) => return Err(error),
        }
        #[cfg(unix)]
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    let _ = fs::remove_file(&tmp);
    result
}

fn counter_path_matches(path: &Path, locked: &fs::File) -> io::Result<bool> {
    let path_file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    crate::lock::same_file(&path_file, locked)
}

fn acquire_counter_lock(path: &Path) -> io::Result<crate::lock::LockedFile> {
    loop {
        ensure_device_state(path)?;
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        let locked = crate::lock::lock(file)?;
        if counter_path_matches(path, locked.file())? {
            return Ok(locked);
        }
    }
}

/// Replaces device state atomically and keeps the replacement counter lock through the
/// rest of the catalog operation.
fn write_device_state(
    path: &Path,
    bytes: &[u8],
    operation: &CatalogOperationLock,
) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("device state path has no parent directory"))?;
    let mut current_lock = operation.local.file.lock().unwrap();
    let Some(locked_file) = current_lock.as_ref() else {
        return Err(io::Error::other(
            "device state writes require the counter lock",
        ));
    };
    if !counter_path_matches(path, locked_file.file())? {
        *current_lock = Some(acquire_counter_lock(path)?);
    }

    loop {
        let tmp = parent.join(format!(
            ".{}.{}.tmp",
            path.file_name().unwrap_or_default().to_string_lossy(),
            uuid::Uuid::new_v4()
        ));
        let result = (|| {
            let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            match fs::metadata(path) {
                Ok(old) => fs::set_permissions(&tmp, old.permissions())?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            file.write_all(bytes)?;
            file.sync_all()?;
            let replacement_lock = crate::lock::lock(file)?;
            let locked_file = current_lock
                .as_ref()
                .ok_or_else(|| io::Error::other("device state counter lock was lost"))?;
            if !counter_path_matches(path, locked_file.file())? {
                return Ok(Some(replacement_lock));
            }
            fs::rename(&tmp, path)?;
            *current_lock = Some(replacement_lock);
            #[cfg(unix)]
            fs::File::open(parent)?.sync_all()?;
            Ok(None)
        })();
        match result {
            Ok(None) => return Ok(()),
            Ok(Some(replacement_lock)) => {
                drop(replacement_lock);
                let _ = fs::remove_file(&tmp);
                *current_lock = Some(acquire_counter_lock(path)?);
            }
            Err(error) => {
                let _ = fs::remove_file(&tmp);
                return Err(error);
            }
        }
    }
}

fn checkpoint_hash(vector_clock: &BTreeMap<String, u64>) -> Result<String> {
    let bytes = serde_json::to_vec(vector_clock).map_err(|e| Error::Catalog(e.to_string()))?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

fn clock_dominates(a: &BTreeMap<String, u64>, b: &BTreeMap<String, u64>) -> bool {
    b.iter()
        .all(|(device, sequence)| a.get(device).copied().unwrap_or_default() >= *sequence)
}

fn maximal_checkpoint_hashes(checkpoints: &BTreeMap<String, CatalogCheckpoint>) -> Vec<String> {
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

fn compact_checkpoint_state(events: &[CatalogEvent]) -> Result<Vec<CatalogEvent>> {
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

/// Checkpoints that miss a retirement are left out (D138), unless that hides what a clean
/// one of them holds and the event files cannot give back (D152).
fn read_catalog(root: &Path) -> Result<CatalogRead> {
    let (read, hidden) = read_catalog_from(root, false)?;
    if hidden {
        return Ok(read_catalog_from(root, true)?.0);
    }
    Ok(read)
}

fn read_catalog_from(root: &Path, use_fallbacks: bool) -> Result<(CatalogRead, bool)> {
    let Some(dir) = checked_vault_dir(root, Path::new(CATALOG_DIR))? else {
        let read = CatalogRead {
            events: Vec::new(),
            tail_events: Vec::new(),
            ignored_events: Vec::new(),
            sync_state: CatalogSyncState {
                incomplete_devices: Vec::new(),
                ambiguous_fingerprints: Vec::new(),
                diagnostics: Some(Vec::new()),
            },
            retirements: BTreeMap::new(),
            rejected_checkpoint_coverage: BTreeMap::new(),
            vector_clock: BTreeMap::new(),
            lamport: 0,
            checkpoints: BTreeMap::new(),
            checkpoint_clocks: BTreeSet::new(),
            tail_stats: HashMap::new(),
        };
        return Ok((read, false));
    };
    let mut sequence_files_by_device = BTreeMap::<String, BTreeMap<u64, Vec<PathBuf>>>::new();
    let mut candidates = BTreeMap::<String, Vec<(String, CatalogCheckpoint)>>::new();
    let mut checkpoint_clocks = BTreeSet::new();
    let mut incomplete = BTreeSet::new();
    let mut diagnostics = Vec::new();
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) => return Err(io_error(&dir, e)),
    };
    for device_entry in entries {
        let device_entry = device_entry.map_err(|e| io_error(&dir, e))?;
        let device_path = device_entry.path();
        if !device_entry
            .file_type()
            .map_err(|e| io_error(&device_path, e))?
            .is_dir()
        {
            continue;
        }
        let device_id = device_entry.file_name().to_string_lossy().into_owned();
        for file in fs::read_dir(&device_path).map_err(|e| io_error(&device_path, e))? {
            let file = file.map_err(|e| io_error(&device_path, e))?;
            let path = file.path();
            if !file.file_type().map_err(|e| io_error(&path, e))?.is_file() {
                continue;
            }
            let name = file.file_name().to_string_lossy().into_owned();
            if let Some(hash) = name
                .strip_prefix("checkpoint-")
                .and_then(|name| name.strip_suffix(".json"))
            {
                let bytes = fs::read(&path).map_err(|e| io_error(&path, e))?;
                let checkpoint: CatalogCheckpoint = match serde_json::from_slice(&bytes) {
                    Ok(checkpoint) => checkpoint,
                    Err(_) => {
                        incomplete.insert(device_id.clone());
                        continue;
                    }
                };
                if checkpoint.format_version != FORMAT_VERSION
                    || checkpoint_hash(&checkpoint.vector_clock)? != hash
                {
                    incomplete.insert(device_id.clone());
                    continue;
                }
                checkpoint_clocks.insert(checkpoint.vector_clock.clone());
                candidates
                    .entry(hash.to_string())
                    .or_default()
                    .push((device_id.clone(), checkpoint));
            } else if let Some(n) = name
                .strip_suffix(".json")
                .or_else(|| name.strip_suffix(".ndjson"))
                && let Ok(sequence) = n.parse::<u64>()
                && sequence > 0
            {
                sequence_files_by_device
                    .entry(device_id.clone())
                    .or_default()
                    .entry(sequence)
                    .or_default()
                    .push(path);
            }
        }
    }

    // D138: every retirement record in the vault counts before any checkpoint is used.
    let file_records = retirement_events_from_files(&sequence_files_by_device);
    let mut records = file_records.clone();
    records.extend(
        candidates
            .values()
            .flatten()
            .flat_map(|(_, checkpoint)| &checkpoint.state)
            .filter(|event| event.kind == "device.retire")
            .cloned(),
    );
    let retirements = applied_retirements(&records);
    let mut checkpoints = BTreeMap::<String, CatalogCheckpoint>::new();
    // How far rejected checkpoints reach. Their state is never loaded.
    let mut rejected_checkpoint_coverage = BTreeMap::<String, u64>::new();
    let mut fallbacks = Vec::new();
    for (hash, variants) in candidates {
        for (owner, checkpoint) in variants {
            let unlisted = |(device, cutoff): &(&String, &u64)| {
                checkpoint.retirements.get(*device) != Some(*cutoff)
            };
            if let Some((device, cutoff)) = retirements.iter().find(unlisted) {
                // D152: one that covers no such device beyond its cutoff holds nothing
                // the retirement excludes.
                let clean = retirements.iter().filter(unlisted).all(|(device, cutoff)| {
                    checkpoint
                        .vector_clock
                        .get(device)
                        .is_none_or(|seen| seen <= cutoff)
                });
                if clean {
                    fallbacks.push((hash.clone(), checkpoint.clone()));
                    if use_fallbacks {
                        continue;
                    }
                }
                diagnostics.push(format!(
                    "Rejected checkpoint {hash} from {owner}: does not list retirement of {device} through sequence {cutoff}."
                ));
                for (device, sequence) in checkpoint.vector_clock {
                    let covered = rejected_checkpoint_coverage.entry(device).or_default();
                    *covered = (*covered).max(sequence);
                }
            } else if let Some(existing) = checkpoints.get(&hash) {
                let old = serde_json::to_vec(existing)
                    .map_err(|error| Error::Catalog(error.to_string()))?;
                let new = serde_json::to_vec(&checkpoint)
                    .map_err(|error| Error::Catalog(error.to_string()))?;
                if old != new {
                    return Err(Error::Catalog(format!(
                        "conflicting catalog checkpoints for clock {hash}"
                    )));
                }
            } else {
                checkpoints.insert(hash.clone(), checkpoint);
            }
        }
    }

    if use_fallbacks {
        // A variant that lists every retirement wins over one with the same clock that does not.
        for (hash, checkpoint) in &fallbacks {
            checkpoints
                .entry(hash.clone())
                .or_insert_with(|| checkpoint.clone());
        }
    }

    let maximal = maximal_checkpoint_hashes(&checkpoints)
        .iter()
        .filter_map(|hash| checkpoints.get(hash))
        .collect::<Vec<_>>();
    // Incomparable snapshots can disagree about a block's location. D139 keeps their
    // covered event files until a dominating checkpoint exists, so replay from their latest
    // shared checkpoint, or from the event log when the branches have no shared checkpoint.
    let checkpoint_merge = maximal.len() > 1;
    let replay_base = if checkpoint_merge {
        let common = checkpoints
            .values()
            .filter(|candidate| {
                maximal
                    .iter()
                    .all(|latest| clock_dominates(&latest.vector_clock, &candidate.vector_clock))
            })
            .collect::<Vec<_>>();
        common
            .iter()
            .find(|candidate| {
                !common.iter().any(|other| {
                    candidate.vector_clock != other.vector_clock
                        && clock_dominates(&other.vector_clock, &candidate.vector_clock)
                })
            })
            .copied()
    } else {
        None
    };
    let mut checkpoint_vector_clock = BTreeMap::<String, u64>::new();
    let mut base_state = Vec::new();
    let mut checkpoint_lamport = 0u64;
    for checkpoint in &maximal {
        checkpoint_lamport = checkpoint_lamport.max(checkpoint.lamport);
        for (device, sequence) in &checkpoint.vector_clock {
            checkpoint_vector_clock
                .entry(device.clone())
                .and_modify(|current| *current = (*current).max(*sequence))
                .or_insert(*sequence);
        }
        base_state.extend(checkpoint.state.iter().cloned());
    }
    let lamport = checkpoint_lamport;
    let mut vector_clock = checkpoint_vector_clock.clone();
    let mut events = compact_checkpoint_state(&base_state)?;
    let mut tail_events = Vec::new();
    let mut tail_stats = HashMap::<String, (u64, u64)>::new();
    let identity_history_files = checkpoint_merge.then(|| sequence_files_by_device.clone());
    for (device_id, sequence_files) in sequence_files_by_device {
        let base = vector_clock.get(&device_id).copied().unwrap_or_default();
        let mut expected = base.saturating_add(1);
        let mut stopped = false;
        // A gap that a rejected checkpoint accounts for is not an unfinished sync.
        let rejected = rejected_checkpoint_coverage.get(&device_id);
        let explained = |first: u64| rejected.is_some_and(|covered| first - 1 <= *covered);
        for (first_sequence, paths) in sequence_files {
            if stopped {
                break;
            }
            let mut paths = paths;
            paths.sort();
            for path in paths {
                if stopped {
                    break;
                }
                let is_segment = path.extension().is_some_and(|ext| ext == "ndjson");
                if !is_segment {
                    if first_sequence <= base {
                        continue;
                    }
                    if first_sequence != expected {
                        if first_sequence < expected || !explained(first_sequence) {
                            incomplete.insert(device_id.clone());
                        }
                        stopped = true;
                        break;
                    }
                    let bytes = fs::read(&path).map_err(|e| io_error(&path, e))?;
                    let event: CatalogEvent = match serde_json::from_slice(&bytes) {
                        Ok(event) => event,
                        Err(_) => {
                            incomplete.insert(device_id.clone());
                            stopped = true;
                            break;
                        }
                    };
                    if event.format_version != FORMAT_VERSION
                        || event.device_id != device_id
                        || event.sequence != first_sequence
                    {
                        incomplete.insert(device_id.clone());
                        stopped = true;
                        break;
                    }
                    record_catalog_tail_event(
                        event,
                        bytes.len() as u64,
                        &device_id,
                        &mut expected,
                        &mut vector_clock,
                        &mut events,
                        &mut tail_events,
                        &mut tail_stats,
                    );
                    continue;
                }

                if first_sequence > expected {
                    if !explained(first_sequence) {
                        incomplete.insert(device_id.clone());
                    }
                    stopped = true;
                    break;
                }
                let bytes = fs::read(&path).map_err(|e| io_error(&path, e))?;
                let mut line_sequence = first_sequence;
                let mut saw_line = false;
                for raw_line in bytes.split_inclusive(|byte| *byte == b'\n') {
                    saw_line = true;
                    if !raw_line.ends_with(b"\n") {
                        // A sync client may have copied only part of the active segment.
                        incomplete.insert(device_id.clone());
                        stopped = true;
                        break;
                    }
                    let line = raw_line[..raw_line.len() - 1]
                        .strip_suffix(b"\r")
                        .unwrap_or(&raw_line[..raw_line.len() - 1]);
                    if line_sequence > base {
                        if line_sequence != expected {
                            incomplete.insert(device_id.clone());
                            stopped = true;
                            break;
                        }
                        let Some(event) = parse_hashed_catalog_event(line) else {
                            incomplete.insert(device_id.clone());
                            stopped = true;
                            break;
                        };
                        if event.format_version != FORMAT_VERSION
                            || event.device_id != device_id
                            || event.sequence != line_sequence
                        {
                            incomplete.insert(device_id.clone());
                            stopped = true;
                            break;
                        }
                        record_catalog_tail_event(
                            event,
                            raw_line.len() as u64,
                            &device_id,
                            &mut expected,
                            &mut vector_clock,
                            &mut events,
                            &mut tail_events,
                            &mut tail_stats,
                        );
                    }
                    line_sequence = line_sequence.saturating_add(1);
                }
                if !saw_line && first_sequence > base {
                    incomplete.insert(device_id.clone());
                    stopped = true;
                }
            }
        }
    }
    if checkpoint_merge {
        let mut identity_history = Vec::new();
        if let Some(base) = replay_base {
            identity_history.extend(
                base.state
                    .iter()
                    .filter(|event| is_identity_replay_event(event))
                    .cloned(),
            );
        }
        for checkpoint in &maximal {
            identity_history.extend(
                checkpoint
                    .state
                    .iter()
                    .filter(|event| {
                        event.kind != "checkpoint.identities" && is_identity_replay_event(event)
                    })
                    .cloned(),
            );
        }
        let replay_base_clock = replay_base
            .map(|checkpoint| checkpoint.vector_clock.clone())
            .unwrap_or_default();
        let mut replay_through_clock = checkpoint_vector_clock.clone();
        for (device, cutoff) in &retirements {
            if let Some(covered) = replay_through_clock.get_mut(device) {
                *covered = (*covered).min(*cutoff);
            }
        }
        let (replayed, replay_incomplete, replay_diagnostics) = replay_identity_events_from_files(
            identity_history_files
                .as_ref()
                .expect("merge history files"),
            &replay_base_clock,
            &replay_through_clock,
        )?;
        identity_history.extend(replayed);
        identity_history.extend(
            tail_events
                .iter()
                .filter(|event| is_identity_replay_event(event))
                .cloned(),
        );
        incomplete.extend(replay_incomplete);
        diagnostics.extend(replay_diagnostics);
        let mut seen = BTreeSet::new();
        identity_history.retain(|event| {
            let id = if event.sequence == 0 {
                format!("{}:{}:{}", event.device_id, event.kind, event.entity)
            } else {
                format!("{}:{}", event.device_id, event.sequence)
            };
            seen.insert(id)
        });
        events.retain(|event| {
            !matches!(
                event.kind.as_str(),
                "checkpoint.identities"
                    | "identity.mint"
                    | "identity.transition"
                    | "identity.orphan"
            )
        });
        events.extend(identity_history);
    }
    for (device, covered) in &rejected_checkpoint_coverage {
        let loaded = vector_clock.get(device).copied().unwrap_or_default();
        if loaded < *covered && !incomplete.contains(device) {
            diagnostics.push(format!(
                "Catalog has missing event files for {device} from sequence {} through {covered}: only a rejected checkpoint holds them, so that state was not loaded.",
                loaded + 1
            ));
        }
    }
    // A record beyond a sequence gap still retires its device.
    for record in file_records {
        if !events
            .iter()
            .any(|event| event.device_id == record.device_id && event.sequence == record.sequence)
        {
            events.push(record);
        }
    }
    events.sort_by(|a, b| {
        a.lamport
            .cmp(&b.lamport)
            .then_with(|| a.device_id.cmp(&b.device_id))
            .then_with(|| a.sequence.cmp(&b.sequence))
    });
    let mut ignored_events = Vec::new();
    if !retirements.is_empty() {
        let after_retirement = |event: &CatalogEvent| {
            retirements
                .get(&event.device_id)
                .is_some_and(|cutoff| event.sequence > *cutoff)
        };
        ignored_events = events
            .iter()
            .filter(|event| after_retirement(event))
            .cloned()
            .collect();
        events.retain(|event| !after_retirement(event));
        tail_events.retain(|event| !after_retirement(event));
    }
    let (_, identity_diagnostics) = identity_transitions_in_causal_order(&events);
    diagnostics.extend(identity_diagnostics);
    // The clock and Lamport time count only applied events, so that no checkpoint made
    // here covers, and lets pruning delete, what a retired device never published.
    for (device, cutoff) in &retirements {
        if let Some(sequence) = vector_clock.get_mut(device) {
            *sequence = (*sequence).min(*cutoff);
        }
    }
    let lamport = events
        .iter()
        .map(|event| event.lamport)
        .fold(lamport, u64::max);
    let ambiguous_fingerprints = ambiguous_identity_keys(&events).into_iter().collect();
    let hidden = fallbacks.iter().any(|(_, checkpoint)| {
        checkpoint
            .vector_clock
            .iter()
            .any(|(device, seen)| vector_clock.get(device).is_none_or(|loaded| loaded < seen))
    });
    let read = CatalogRead {
        events,
        tail_events,
        ignored_events,
        sync_state: CatalogSyncState {
            incomplete_devices: incomplete.into_iter().collect(),
            ambiguous_fingerprints,
            diagnostics: Some(diagnostics),
        },
        retirements,
        rejected_checkpoint_coverage,
        vector_clock,
        lamport,
        checkpoints,
        checkpoint_clocks,
        tail_stats,
    };
    Ok((read, hidden))
}

fn parse_hashed_catalog_event(line: &[u8]) -> Option<CatalogEvent> {
    let mut value: Value = serde_json::from_slice(line).ok()?;
    let object = value.as_object_mut()?;
    let expected_hash = object.remove("line_hash")?.as_str()?.to_string();
    let canonical = serde_json::to_vec(&value).ok()?;
    if blake3::hash(&canonical).to_hex().as_str() != expected_hash {
        return None;
    }
    serde_json::from_value(value).ok()
}

fn is_identity_replay_event(event: &CatalogEvent) -> bool {
    matches!(
        event.kind.as_str(),
        "identity.mint"
            | "identity.transition"
            | "identity.orphan"
            | "checkpoint.identities"
            | "alias.add"
    ) || (event.kind == "device.register" && event.payload.get("identity_reconciliation").is_some())
}

fn replay_identity_events_from_files(
    files: &BTreeMap<String, BTreeMap<u64, Vec<PathBuf>>>,
    after: &BTreeMap<String, u64>,
    through: &BTreeMap<String, u64>,
) -> Result<(Vec<CatalogEvent>, BTreeSet<String>, Vec<String>)> {
    let mut events = Vec::new();
    let mut incomplete = BTreeSet::new();
    let mut diagnostics = Vec::new();
    for (device, covered) in through {
        let after = after.get(device).copied().unwrap_or_default();
        if *covered <= after {
            continue;
        }
        let Some(sequence_files) = files.get(device) else {
            incomplete.insert(device.clone());
            diagnostics.push(format!(
                "Cannot replay incomparable checkpoint history for {device} through sequence {covered}: loaded only through {after}."
            ));
            continue;
        };
        let mut expected = after.saturating_add(1);
        let mut stopped = false;
        for (first_sequence, paths) in sequence_files {
            if stopped || first_sequence > covered {
                break;
            }
            let mut paths = paths.clone();
            paths.sort();
            for path in paths {
                if stopped {
                    break;
                }
                let is_segment = path
                    .extension()
                    .is_some_and(|extension| extension == "ndjson");
                if !is_segment {
                    if first_sequence <= &after {
                        continue;
                    }
                    if first_sequence != &expected {
                        stopped = true;
                        break;
                    }
                    let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
                    let event: CatalogEvent = match serde_json::from_slice(&bytes) {
                        Ok(event) => event,
                        Err(_) => {
                            stopped = true;
                            break;
                        }
                    };
                    if event.format_version != FORMAT_VERSION
                        || event.device_id != *device
                        || event.sequence != *first_sequence
                    {
                        stopped = true;
                        break;
                    }
                    if is_identity_replay_event(&event) {
                        events.push(event);
                    }
                    expected = expected.saturating_add(1);
                    continue;
                }

                let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
                let mut line_sequence = *first_sequence;
                for raw_line in bytes.split_inclusive(|byte| *byte == b'\n') {
                    if line_sequence <= after {
                        line_sequence = line_sequence.saturating_add(1);
                        continue;
                    }
                    if line_sequence > *covered {
                        break;
                    }
                    if !raw_line.ends_with(b"\n") || line_sequence != expected {
                        stopped = true;
                        break;
                    }
                    let line = raw_line[..raw_line.len() - 1]
                        .strip_suffix(b"\r")
                        .unwrap_or(&raw_line[..raw_line.len() - 1]);
                    let Some(event) = parse_hashed_catalog_event(line) else {
                        stopped = true;
                        break;
                    };
                    if event.format_version != FORMAT_VERSION
                        || event.device_id != *device
                        || event.sequence != line_sequence
                    {
                        stopped = true;
                        break;
                    }
                    if is_identity_replay_event(&event) {
                        events.push(event);
                    }
                    expected = expected.saturating_add(1);
                    line_sequence = line_sequence.saturating_add(1);
                }
            }
        }
        if stopped || expected <= *covered {
            incomplete.insert(device.clone());
            diagnostics.push(format!(
                "Cannot replay incomparable checkpoint history for {device} through sequence {covered}: loaded only through {}.",
                expected.saturating_sub(1)
            ));
        }
    }
    Ok((events, incomplete, diagnostics))
}

#[allow(clippy::too_many_arguments)]
fn record_catalog_tail_event(
    event: CatalogEvent,
    encoded_size: u64,
    device_id: &str,
    expected: &mut u64,
    vector_clock: &mut BTreeMap<String, u64>,
    events: &mut Vec<CatalogEvent>,
    tail_events: &mut Vec<CatalogEvent>,
    tail_stats: &mut HashMap<String, (u64, u64)>,
) {
    let stats = tail_stats.entry(device_id.to_string()).or_default();
    stats.0 += 1;
    stats.1 += encoded_size;
    tail_events.push(event.clone());
    events.push(event.clone());
    vector_clock.insert(device_id.to_string(), event.sequence);
    *expected = expected.saturating_add(1);
}

/// The last sequence of a retired device that the retiring device had seen. Anything the
/// retired device wrote beyond it was never published to the others.
fn retirement_cutoffs(events: &[CatalogEvent]) -> BTreeMap<String, u64> {
    let mut cutoffs = BTreeMap::<String, u64>::new();
    for event in events.iter().filter(|event| event.kind == "device.retire") {
        if let Some(last) = event.payload.get("last_sequence").and_then(Value::as_u64) {
            cutoffs
                .entry(event.entity.clone())
                .and_modify(|cutoff| *cutoff = (*cutoff).min(last))
                .or_insert(last);
        }
    }
    cutoffs
}

/// The cutoffs that hold. A record written by a device after it was retired was never
/// published and does not count, unless the two devices retired each other: D119 does not
/// order those, so both keep counting.
fn applied_retirements(records: &[CatalogEvent]) -> BTreeMap<String, u64> {
    let all = retirement_cutoffs(records);
    let counted = records
        .iter()
        .filter(|record| {
            all.get(&record.device_id)
                .is_none_or(|cutoff| record.sequence <= *cutoff)
                || records.iter().any(|other| {
                    other.device_id == record.entity && other.entity == record.device_id
                })
        })
        .cloned()
        .collect::<Vec<_>>();
    retirement_cutoffs(&counted)
}

fn retirement_events_from_files(
    files: &BTreeMap<String, BTreeMap<u64, Vec<PathBuf>>>,
) -> Vec<CatalogEvent> {
    let mut retirements = Vec::new();
    // A gap stops causal replay, but it must not hide a later retirement record.
    for (device_id, sequence_files) in files {
        for (&first_sequence, paths) in sequence_files {
            let mut paths = paths.clone();
            paths.sort();
            for path in paths {
                let is_segment = path.extension().is_some_and(|ext| ext == "ndjson");
                if !is_segment {
                    let Ok(bytes) = fs::read(&path) else {
                        continue;
                    };
                    let Ok(event) = serde_json::from_slice::<CatalogEvent>(&bytes) else {
                        continue;
                    };
                    if event.format_version != FORMAT_VERSION
                        || event.device_id != *device_id
                        || event.sequence != first_sequence
                    {
                        continue;
                    }
                    if event.kind == "device.retire" {
                        retirements.push(event);
                    }
                    continue;
                }

                let Ok(bytes) = fs::read(&path) else {
                    continue;
                };
                let mut sequence = first_sequence;
                for raw_line in bytes.split_inclusive(|byte| *byte == b'\n') {
                    if !raw_line.ends_with(b"\n") {
                        break;
                    }
                    let line_sequence = sequence;
                    sequence = sequence.saturating_add(1);
                    let line = raw_line[..raw_line.len() - 1]
                        .strip_suffix(b"\r")
                        .unwrap_or(&raw_line[..raw_line.len() - 1]);
                    let Some(event) = parse_hashed_catalog_event(line) else {
                        continue;
                    };
                    if event.format_version != FORMAT_VERSION
                        || event.device_id != *device_id
                        || event.sequence != line_sequence
                    {
                        continue;
                    }
                    if event.kind == "device.retire" {
                        retirements.push(event);
                    }
                }
            }
        }
    }
    retirements
}

fn property_payload_for<'a>(event: &'a CatalogEvent, key: &str) -> Option<&'a Value> {
    if event.kind == "property.set" {
        event
            .payload
            .get("properties")?
            .as_array()?
            .iter()
            .find(|property| property.get("key").and_then(Value::as_str) == Some(key))
    } else if event.payload.get("key").and_then(Value::as_str) == Some(key) {
        Some(&event.payload)
    } else {
        None
    }
}

fn property_value(property: &Value) -> Option<Value> {
    if property.get("remove") == Some(&Value::Bool(true)) {
        None
    } else if property.get("unset") == Some(&Value::Bool(true)) {
        Some(serde_json::json!({"unset":true}))
    } else {
        property.get("value").cloned()
    }
}

fn property_set_entry(key: &str, value: &Value, heads: &[String]) -> Value {
    let mut property = serde_json::json!({"key":key,"heads":heads});
    if value
        .as_object()
        .is_some_and(|object| object.len() == 1 && object.get("unset") == Some(&Value::Bool(true)))
    {
        property["unset"] = Value::Bool(true);
    } else if value
        .as_object()
        .is_some_and(|object| object.len() == 1 && object.get("remove") == Some(&Value::Bool(true)))
    {
        property["remove"] = Value::Bool(true);
    } else {
        property["value"] = value.clone();
        property["value_type"] =
            serde_json::to_value(crate::metadata::property_type(value)).unwrap();
    }
    property
}

fn property_payload_for_mut<'a>(event: &'a mut CatalogEvent, key: &str) -> Option<&'a mut Value> {
    if event.kind == "property.set" {
        event
            .payload
            .get_mut("properties")?
            .as_array_mut()?
            .iter_mut()
            .find(|property| property.get("key").and_then(Value::as_str) == Some(key))
    } else if event.payload.get("key").and_then(Value::as_str) == Some(key) {
        Some(&mut event.payload)
    } else {
        None
    }
}

/// The event IDs one property write superseded, including legacy and compacted ancestry.
fn property_parents(property: &Value) -> impl Iterator<Item = &str> {
    property
        .get("heads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .chain(
            property
                .get("parents")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        )
        .chain(
            property
                .get("resolves")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        )
}

fn property_keys_in_event(event: &CatalogEvent) -> Vec<&str> {
    if event.kind == "property.set" {
        event
            .payload
            .get("properties")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|property| property.get("key").and_then(Value::as_str))
            .collect()
    } else {
        event
            .payload
            .get("key")
            .and_then(Value::as_str)
            .into_iter()
            .collect()
    }
}

fn property_heads_from_events(
    events: &[CatalogEvent],
    entity: &str,
    key: &str,
) -> Vec<CatalogEvent> {
    let mut by_id = BTreeMap::<String, CatalogEvent>::new();
    let mut superseded = BTreeSet::<String>::new();
    for event in events {
        if event.entity != entity
            || !matches!(
                event.kind.as_str(),
                "property.set" | "property.resolve" | "property.retire"
            )
        {
            continue;
        }
        let Some(property) = property_payload_for(event, key) else {
            continue;
        };
        let id = format!("{}:{}", event.device_id, event.sequence);
        superseded.extend(property_parents(property).map(str::to_string));
        by_id.insert(id, event.clone());
    }
    by_id
        .into_iter()
        .filter_map(|(id, event)| (!superseded.contains(&id)).then_some(event))
        .collect()
}

fn has_checkpoint_ack(events: &[CatalogEvent], device_id: &str, checkpoint_hash: &str) -> bool {
    events.iter().any(|event| {
        event.kind == "device.ack"
            && event.device_id == device_id
            && event.entity == checkpoint_hash
    })
}

fn last_local_counter(events: &[CatalogEvent], device_id: &str) -> u64 {
    events
        .iter()
        .filter(|e| {
            (e.device_id == device_id
                && matches!(
                    e.kind.as_str(),
                    "identity.mint" | "note.identity.mint" | "note.identity.mint_batch"
                ))
                || e.kind == "checkpoint.identities"
        })
        .flat_map(|e| {
            let mut counters = Vec::new();
            if let Some(counter) = e.payload.get("counter").and_then(Value::as_u64) {
                counters.push(counter);
            }
            if let Some(counter_end) = e.payload.get("counter_end").and_then(Value::as_u64) {
                counters.push(counter_end);
            }
            if let Some(items) = e.payload.get("identities").and_then(Value::as_array) {
                counters.extend(items.iter().filter_map(|v| {
                    let block_id = v.get("block_id").and_then(Value::as_str)?;
                    let prefix = format!("{device_id}:");
                    block_id.strip_prefix(&prefix)?.parse::<u64>().ok()
                }));
            }
            counters
        })
        .max()
        .unwrap_or(0)
}

fn write_restore_report(state_path: &Path, events: &[CatalogEvent]) -> Result<()> {
    if events.is_empty() {
        return Ok(());
    }
    let parent = state_path
        .parent()
        .ok_or_else(|| Error::Catalog("local device state path has no parent directory".into()))?;
    let bytes =
        serde_json::to_vec_pretty(events).map_err(|error| Error::Catalog(error.to_string()))?;
    let digest = blake3::hash(&bytes).to_hex();
    let path = parent.join(format!("restore-{digest}.json"));
    match write_new_atomic(&path, &bytes) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(&path).map_err(|e| io_error(&path, e))?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(Error::Catalog(format!(
                    "local conflict report {} is not a regular file",
                    path.display()
                )));
            }
            let existing = fs::read(&path).map_err(|e| io_error(&path, e))?;
            if existing == bytes {
                Ok(())
            } else {
                Err(Error::Catalog(format!(
                    "local conflict report {} has different contents",
                    path.display()
                )))
            }
        }
        Err(error) => Err(io_error(&path, error)),
    }
}

fn portable_anchor_is_authored(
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
            if anchors.contains(crate::metadata::portable_anchor(fingerprint, collision)?.as_str())
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn anchored_identity_reconciliation(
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
    fn has_rejected_gap(&self, device_id: &str) -> bool {
        self.rejected_checkpoint_coverage.get(device_id) > self.vector_clock.get(device_id)
    }
}

/// Stores and returns a new local identity, with its own sequence and counter.
fn new_device_state(state_path: &Path, operation: &CatalogOperationLock) -> Result<DeviceState> {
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

impl Catalog {
    fn from_read(
        vault_root: &Path,
        state_path: &Path,
        state: DeviceState,
        read: CatalogRead,
        operation: CatalogOperationLock,
    ) -> Self {
        let identities = identity_map_from_events(&read.events);
        let ambiguous_identities = ambiguous_identity_keys(&read.events);
        let lamport = read.lamport;
        Self {
            vault_root: vault_root.to_path_buf(),
            state_path: state_path.to_path_buf(),
            state: Mutex::new(state),
            events: Mutex::new(read.events),
            identities: Mutex::new(identities),
            ambiguous_identities: Mutex::new(ambiguous_identities),
            pending_identities: Mutex::new(Vec::new()),
            sync_state: Mutex::new(read.sync_state),
            retirements: Mutex::new(read.retirements),
            vector_clock: Mutex::new(read.vector_clock),
            lamport: Mutex::new(lamport),
            checkpoints: Mutex::new(read.checkpoints),
            checkpoint_clocks: Mutex::new(read.checkpoint_clocks),
            tail_stats: Mutex::new(read.tail_stats),
            operation,
            checkpoint_limits: (CHECKPOINT_EVENTS, CHECKPOINT_BYTES),
            read_only: false,
            #[cfg(test)]
            fail_next_append: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Reads the synced catalog for a vault opened read-only (D66). No device ID is
    /// minted or stored: events the index needs while reading (block IDs) live in memory
    /// under a placeholder that is never written, and every catalog write is off.
    pub fn open_read_only(vault_root: &Path) -> Result<Self> {
        let read = read_catalog(vault_root)?;
        let state = DeviceState {
            device_id: format!("read-only-{}", uuid::Uuid::new_v4().simple()),
            last_sequence: 0,
            local_counter: 0,
        };
        let mut catalog = Self::from_read(
            vault_root,
            Path::new(""),
            state,
            read,
            CatalogOperationLock {
                state_path: None,
                local: Arc::new(CatalogLocalLock {
                    gate: Mutex::new(()),
                    file: Mutex::new(None),
                }),
                #[cfg(test)]
                blocked_test_event: Arc::new(Mutex::new(None)),
            },
        );
        catalog.read_only = true;
        Ok(catalog)
    }

    /// True for a catalog opened for a read-only vault.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    #[cfg(test)]
    pub(crate) fn fail_next_append_for_test(&self) {
        self.fail_next_append
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Opens the synced catalog and local device state. `state_path` belongs beside the
    /// per-user index, outside the vault.
    pub fn open(vault_root: &Path, state_path: &Path) -> Result<Self> {
        checked_vault_dir(vault_root, Path::new(CATALOG_DIR))?;
        let operation = operation_lock(state_path);
        let _writer = operation.lock()?;
        let read = read_catalog(vault_root)?;
        let stored: Option<DeviceState> = match fs::read(state_path) {
            Ok(bytes) => Some(serde_json::from_slice(&bytes).map_err(|e| {
                Error::Catalog(format!(
                    "invalid local device state {}: {e}",
                    state_path.display()
                ))
            })?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(io_error(state_path, e)),
        };

        let mut state = stored.unwrap_or_else(|| DeviceState {
            device_id: uuid::Uuid::new_v4().to_string(),
            last_sequence: 0,
            local_counter: 0,
        });
        let local_sequence = read
            .vector_clock
            .get(&state.device_id)
            .copied()
            .unwrap_or_default();
        let local_unpublished: Vec<_> = read
            .tail_events
            .iter()
            .filter(|event| {
                event.device_id == state.device_id && event.sequence > state.last_sequence
            })
            .collect();
        let retired = read
            .events
            .iter()
            .any(|event| event.kind == "device.retire" && event.entity == state.device_id);
        let restored_registration = read.events.iter().find(|event| {
            event.kind == "device.register"
                && event.payload.get("restored_from").and_then(Value::as_str)
                    == Some(state.device_id.as_str())
        });
        if (retired || local_sequence > state.last_sequence)
            && let Some(registration) = restored_registration
        {
            let old_device = state.device_id.clone();
            let new_device = registration.device_id.clone();
            state = DeviceState {
                last_sequence: read
                    .vector_clock
                    .get(&new_device)
                    .copied()
                    .unwrap_or_default(),
                local_counter: last_local_counter(&read.events, &new_device),
                device_id: new_device,
            };
            write_device_state(
                state_path,
                &serde_json::to_vec(&state).map_err(|error| Error::Catalog(error.to_string()))?,
                &operation,
            )
            .map_err(|error| io_error(state_path, error))?;
            let catalog = Self::from_read(vault_root, state_path, state, read, operation.clone());
            if !retired {
                catalog.append_retirement_locked(
                    &old_device,
                    serde_json::json!({
                        "reason":"device state restored from backup",
                        "last_sequence": local_sequence
                    }),
                )?;
            }
            return Ok(catalog);
        }
        if read.has_rejected_gap(&state.device_id) && !retired && restored_registration.is_none() {
            state = new_device_state(state_path, &operation)?;
            return Ok(Self::from_read(
                vault_root,
                state_path,
                state,
                read,
                operation.clone(),
            ));
        }
        if retired || local_sequence > state.last_sequence {
            // A single event can be ahead when a process stopped after the immutable event
            // reached disk but before its local counter file was replaced. Repair that
            // narrow crash window; multiple unpublished events indicate a restored backup.
            if !retired
                && state.last_sequence.checked_add(1) == Some(local_sequence)
                && local_unpublished.len() == 1
            {
                state.last_sequence = local_sequence;
                state.local_counter = state
                    .local_counter
                    .max(last_local_counter(&read.events, &state.device_id));
                let bytes =
                    serde_json::to_vec(&state).map_err(|e| Error::Catalog(e.to_string()))?;
                write_device_state(state_path, &bytes, &operation)
                    .map_err(|e| io_error(state_path, e))?;
            } else {
                let old_device = state.device_id.clone();
                let mut unpublished: Vec<CatalogEvent> =
                    local_unpublished.into_iter().cloned().collect();
                // A retired device's later events were never accepted: keep them for the
                // person to look at instead of publishing them under a new identity.
                unpublished.extend(
                    read.ignored_events
                        .iter()
                        .filter(|event| event.device_id == old_device)
                        .cloned(),
                );
                write_restore_report(state_path, &unpublished)?;
                let identity_reconciliation =
                    anchored_identity_reconciliation(vault_root, &unpublished, &read.events)?;
                state = DeviceState {
                    device_id: uuid::Uuid::new_v4().to_string(),
                    last_sequence: 0,
                    local_counter: 0,
                };
                let bytes = serde_json::to_vec(&state)
                    .map_err(|error| Error::Catalog(error.to_string()))?;
                write_device_state(state_path, &bytes, &operation)
                    .map_err(|error| io_error(state_path, error))?;
                let catalog =
                    Self::from_read(vault_root, state_path, state, read, operation.clone());
                let mut registration = serde_json::json!({"restored_from": old_device});
                if let Some(reconciliation) = identity_reconciliation {
                    registration["identity_reconciliation"] = reconciliation;
                }
                catalog.append("device.register", &catalog.device_id(), registration)?;
                catalog.append_retirement_locked(
                    &old_device,
                    serde_json::json!({
                        "reason":"device state restored from backup",
                        "last_sequence": local_sequence
                    }),
                )?;
                let events = catalog.events.lock().unwrap().clone();
                *catalog.identities.lock().unwrap() = identity_map_from_events(&events);
                *catalog.ambiguous_identities.lock().unwrap() = ambiguous_identity_keys(&events);
                return Ok(catalog);
            }
        }
        let catalog = Self::from_read(vault_root, state_path, state, read, operation.clone());
        catalog.persist_state(&operation)?;
        Ok(catalog)
    }

    fn persist_state(&self, operation: &CatalogOperationLock) -> Result<()> {
        if self.read_only {
            return Ok(());
        }
        let state = self.state.lock().unwrap().clone();
        let bytes = serde_json::to_vec(&state).map_err(|e| Error::Catalog(e.to_string()))?;
        write_device_state(&self.state_path, &bytes, operation)
            .map_err(|e| io_error(&self.state_path, e))
    }

    pub fn device_id(&self) -> String {
        self.state.lock().unwrap().device_id.clone()
    }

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
            let events = self.events.lock().unwrap().clone();
            let records = note_identity_records_from_events(&events);
            let requested_paths = paths.iter().cloned().collect::<HashSet<_>>();
            for identity in records.values().filter(|identity| {
                !identity.orphaned
                    && !requested_paths.contains(&identity.path)
                    && confirmed_note_identity_path_gone(&self.vault_root, &identity.path)
            }) {
                self.append(
                    "note.identity.orphan",
                    &identity.id,
                    serde_json::json!({"note_id":identity.id,"path":identity.path}),
                )?;
            }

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
        let identities = active_identity_candidates_from_events(&events)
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

    pub fn devices(&self) -> Vec<CatalogDeviceState> {
        let events = self.events.lock().unwrap().clone();
        let vector_clock = self.vector_clock.lock().unwrap().clone();
        let mut registered = BTreeSet::new();
        let mut retired = BTreeSet::new();
        let mut acknowledgements = BTreeMap::<String, BTreeSet<String>>::new();
        for event in &events {
            match event.kind.as_str() {
                "device.register" => {
                    registered.insert(event.entity.clone());
                }
                "device.retire" => {
                    retired.insert(event.entity.clone());
                }
                "device.ack" => {
                    acknowledgements
                        .entry(event.device_id.clone())
                        .or_default()
                        .insert(event.entity.clone());
                }
                _ => {}
            }
        }
        let local = self.device_id();
        registered
            .into_iter()
            .map(|device_id| CatalogDeviceState {
                last_sequence: vector_clock.get(&device_id).copied().unwrap_or_default(),
                retired: retired.contains(&device_id),
                is_local: device_id == local,
                acknowledged_checkpoints: acknowledgements
                    .remove(&device_id)
                    .unwrap_or_default()
                    .into_iter()
                    .collect(),
                device_id,
            })
            .collect()
    }

    /// The cutoffs from the last read, and from retirements appended since.
    fn retirements(&self) -> BTreeMap<String, u64> {
        let mut cutoffs = self.retirements.lock().unwrap().clone();
        for (device, last) in retirement_cutoffs(&self.events.lock().unwrap()) {
            let cutoff = cutoffs.entry(device).or_insert(last);
            *cutoff = (*cutoff).min(last);
        }
        cutoffs
    }

    /// Appends a retirement and checkpoints at once, so that pruning can continue: it needs a
    /// checkpoint that lists every retirement (D138). The checkpoint is made from the state
    /// loaded before the retirement, which a checkpoint covering too much would not survive.
    fn append_retirement_locked(&self, device_id: &str, payload: Value) -> Result<()> {
        self.append("device.retire", device_id, payload)?;
        if !self.read_only {
            self.checkpoint_loaded_locked()?;
        }
        Ok(())
    }

    /// A device retirement is an explicit action; callers should invoke it only after
    /// showing the confirmation step to the user.
    pub fn retire_device(&self, device_id: &str, confirmed: bool) -> Result<()> {
        if !confirmed {
            return Err(Error::Catalog("device retirement was not confirmed".into()));
        }
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let local = self.device_id();
        if local == device_id {
            return Err(Error::Catalog("a device cannot retire itself".into()));
        }
        let active = self
            .devices()
            .into_iter()
            .any(|device| device.device_id == device_id && !device.retired);
        if !active {
            return Err(Error::Catalog(format!("device {device_id} is not active")));
        }
        let last_sequence = self
            .vector_clock
            .lock()
            .unwrap()
            .get(device_id)
            .copied()
            .unwrap_or_default();
        self.append_retirement_locked(
            device_id,
            serde_json::json!({"reason":"retired by user","last_sequence":last_sequence}),
        )?;
        self.refresh_locked()?;
        self.prune_acked_events()
    }

    /// Creates a checkpoint immediately. Normal writes checkpoint after 1,000 local
    /// events or 16 MiB since the last checkpoint, whichever comes first.
    pub fn checkpoint_now(&self) -> Result<String> {
        let _operation = self.operation.lock()?;
        self.create_checkpoint_locked()
    }

    pub fn acknowledge_checkpoint(&self, checkpoint_hash: &str) -> Result<()> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        if !self
            .checkpoints
            .lock()
            .unwrap()
            .contains_key(checkpoint_hash)
        {
            return Err(Error::Catalog(format!(
                "unknown catalog checkpoint {checkpoint_hash}"
            )));
        }
        let device_id = self.device_id();
        if !has_checkpoint_ack(&self.events.lock().unwrap(), &device_id, checkpoint_hash) {
            self.append(
                "device.ack",
                checkpoint_hash,
                serde_json::json!({"checkpoint":checkpoint_hash}),
            )?;
        }
        self.prune_acked_events()
    }

    fn maybe_checkpoint_locked(&self) -> Result<()> {
        if self.read_only {
            return Ok(());
        }
        let device_id = self.device_id();
        let stats = self
            .tail_stats
            .lock()
            .unwrap()
            .get(&device_id)
            .copied()
            .unwrap_or_default();
        if checkpoint_due(stats, self.checkpoint_limits) {
            self.create_checkpoint_locked()?;
        }
        Ok(())
    }

    fn create_checkpoint_locked(&self) -> Result<String> {
        self.refresh_locked()?;
        self.checkpoint_loaded_locked()
    }

    /// Checkpoints what is in memory, without reading the vault again.
    fn checkpoint_loaded_locked(&self) -> Result<String> {
        let device_id = self.device_id();
        let registered = self
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|event| event.kind == "device.register" && event.entity == device_id);
        if !registered {
            self.append_raw("device.register", &device_id, serde_json::json!({}))?;
        }
        let vector_clock = self.vector_clock.lock().unwrap().clone();
        let hash = checkpoint_hash(&vector_clock)?;
        let events = self.events.lock().unwrap().clone();
        let retirements = self.retirements();
        let applied_events = events
            .into_iter()
            .filter(|event| {
                !retirements
                    .get(&event.device_id)
                    .is_some_and(|cutoff| event.sequence > *cutoff)
            })
            .collect::<Vec<_>>();
        let state = compact_checkpoint_state(&applied_events)?;
        let checkpoint = CatalogCheckpoint {
            format_version: FORMAT_VERSION,
            vector_clock: vector_clock.clone(),
            lamport: *self.lamport.lock().unwrap(),
            retirements,
            state,
        };
        let directory =
            ensure_vault_dir(&self.vault_root, &Path::new(CATALOG_DIR).join(&device_id))?;
        let path = directory.join(format!("checkpoint-{hash}.json"));
        let bytes = serde_json::to_vec(&checkpoint).map_err(|e| Error::Catalog(e.to_string()))?;
        match write_new_atomic(&path, &bytes) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let existing = fs::read(&path).map_err(|e| io_error(&path, e))?;
                if existing != bytes {
                    return Err(Error::Catalog(format!(
                        "checkpoint hash collision at {}",
                        path.display()
                    )));
                }
            }
            Err(error) => return Err(io_error(&path, error)),
        }
        self.checkpoints
            .lock()
            .unwrap()
            .insert(hash.clone(), checkpoint);
        self.checkpoint_clocks
            .lock()
            .unwrap()
            .insert(vector_clock.clone());
        {
            let mut stats = self.tail_stats.lock().unwrap();
            for device in vector_clock.keys() {
                stats.insert(device.clone(), (0, 0));
            }
        }
        if !has_checkpoint_ack(&self.events.lock().unwrap(), &device_id, &hash) {
            self.append_raw("device.ack", &hash, serde_json::json!({"checkpoint":hash}))?;
        }
        self.prune_acked_events()?;
        Ok(hash)
    }

    fn prune_acked_events(&self) -> Result<()> {
        let events = self.events.lock().unwrap().clone();
        let mut registered = BTreeSet::new();
        let mut retired = BTreeSet::new();
        for event in &events {
            match event.kind.as_str() {
                "device.register" => {
                    registered.insert(event.entity.clone());
                }
                "device.retire" => {
                    retired.insert(event.entity.clone());
                }
                _ => {}
            }
        }
        registered.retain(|device| !retired.contains(device));
        if registered.is_empty() {
            return Ok(());
        }
        // Another device may have checkpointed before it saw a retirement.
        let cutoffs = self.retirements();
        let checkpoints = self.checkpoints.lock().unwrap().clone();
        let checkpoint_clocks = self.checkpoint_clocks.lock().unwrap().clone();
        for (hash, checkpoint) in &checkpoints {
            if checkpoint_clocks
                .iter()
                .any(|clock| !clock_dominates(&checkpoint.vector_clock, clock))
            {
                continue;
            }
            if checkpoint.retirements != cutoffs {
                continue;
            }
            let acknowledged_by_all = registered
                .iter()
                .all(|device| has_checkpoint_ack(&events, device, hash));
            if !acknowledged_by_all {
                continue;
            }
            for (device_id, covered) in &checkpoint.vector_clock {
                let Some(device_dir) =
                    checked_vault_dir(&self.vault_root, &Path::new(CATALOG_DIR).join(device_id))?
                else {
                    continue;
                };
                let entries = fs::read_dir(&device_dir).map_err(|e| io_error(&device_dir, e))?;
                let mut removed = false;
                for entry in entries {
                    let entry = entry.map_err(|e| io_error(&device_dir, e))?;
                    if !entry
                        .file_type()
                        .map_err(|e| io_error(&entry.path(), e))?
                        .is_file()
                    {
                        continue;
                    }
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let Some(sequence) = name
                        .strip_suffix(".json")
                        .and_then(|name| name.parse::<u64>().ok())
                    else {
                        continue;
                    };
                    if sequence <= (*covered).min(*cutoffs.get(device_id).unwrap_or(&u64::MAX)) {
                        crate::write_token::issue_absent(&entry.path());
                        fs::remove_file(entry.path()).map_err(|e| io_error(&entry.path(), e))?;
                        removed = true;
                    }
                }
                #[cfg(unix)]
                if removed {
                    fs::File::open(&device_dir)
                        .and_then(|dir| dir.sync_all())
                        .map_err(|e| io_error(&device_dir, e))?;
                }
                #[cfg(not(unix))]
                let _ = removed;
            }
        }
        Ok(())
    }

    pub fn events(&self) -> Vec<CatalogEvent> {
        self.events.lock().unwrap().clone()
    }

    /// Returns the durable result recorded for a migration ID, if one has run.
    pub fn migration_application(&self, migration_id: &str) -> Option<(String, Value)> {
        self.events()
            .into_iter()
            .find(|event| event.kind == "migration.apply" && event.entity == migration_id)
            .map(|event| {
                (
                    event
                        .payload
                        .get("spec_hash")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    event.payload.get("outcome").cloned().unwrap_or(Value::Null),
                )
            })
    }

    /// Records a migration result once. The spec hash check and append share the device
    /// counter lock, so two CLI processes cannot publish different results for one ID.
    pub fn record_migration_application(
        &self,
        migration_id: &str,
        spec_hash: &str,
        outcome: Value,
    ) -> Result<bool> {
        if self.read_only {
            return Err(Error::ReadOnly);
        }
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        if let Some(event) = self
            .events
            .lock()
            .unwrap()
            .iter()
            .find(|event| event.kind == "migration.apply" && event.entity == migration_id)
        {
            if event.payload.get("spec_hash").and_then(Value::as_str) == Some(spec_hash) {
                return Ok(false);
            }
            return Err(Error::Catalog(format!(
                "migration '{migration_id}' was already recorded with a different spec"
            )));
        }
        self.append(
            "migration.apply",
            migration_id,
            serde_json::json!({
                "migration_id": migration_id,
                "spec_hash": spec_hash,
                "outcome": outcome,
            }),
        )?;
        Ok(true)
    }

    /// Reloads synced event files. Each device contributes only its contiguous prefix.
    pub fn refresh(&self) -> Result<CatalogSyncState> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()
    }

    fn refresh_locked(&self) -> Result<CatalogSyncState> {
        self.flush_identity_mints_locked()?;
        if self.read_only {
            // Re-reading would drop this session's in-memory events.
            return Ok(self.sync_state.lock().unwrap().clone());
        }
        match fs::read(&self.state_path) {
            Ok(bytes) => {
                let state: DeviceState = serde_json::from_slice(&bytes).map_err(|e| {
                    Error::Catalog(format!(
                        "invalid local device state {}: {e}",
                        self.state_path.display()
                    ))
                })?;
                *self.state.lock().unwrap() = state;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error(&self.state_path, error)),
        }
        let read = read_catalog(&self.vault_root)?;
        let local = self.device_id();
        if !read.retirements.contains_key(&local) && read.has_rejected_gap(&local) {
            *self.state.lock().unwrap() = new_device_state(&self.state_path, &self.operation)?;
        }
        let maximal = maximal_checkpoint_hashes(&read.checkpoints);
        let sync_complete = read.sync_state.incomplete_devices.is_empty();
        let sync_state = read.sync_state.clone();
        *self.lamport.lock().unwrap() = read.lamport;
        *self.identities.lock().unwrap() = identity_map_from_events(&read.events);
        *self.ambiguous_identities.lock().unwrap() = ambiguous_identity_keys(&read.events);
        *self.events.lock().unwrap() = read.events;
        *self.sync_state.lock().unwrap() = read.sync_state;
        *self.vector_clock.lock().unwrap() = read.vector_clock;
        *self.checkpoints.lock().unwrap() = read.checkpoints;
        *self.retirements.lock().unwrap() = read.retirements;
        *self.checkpoint_clocks.lock().unwrap() = read.checkpoint_clocks;
        *self.tail_stats.lock().unwrap() = read.tail_stats;

        let device_id = self.device_id();
        // A retired device's acknowledgement would be one more event it never publishes.
        let retired = self.retirements().contains_key(&device_id);
        for hash in maximal.into_iter().filter(|_| !retired && sync_complete) {
            let acked = has_checkpoint_ack(&self.events.lock().unwrap(), &device_id, &hash);
            if !acked {
                self.append("device.ack", &hash, serde_json::json!({"checkpoint":hash}))?;
            }
        }
        self.prune_acked_events()?;
        Ok(sync_state)
    }

    fn append(&self, kind: &str, entity: &str, payload: Value) -> Result<CatalogEvent> {
        if kind != "device.register" {
            let device_id = self.device_id();
            let registered = self
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|event| event.device_id == device_id && event.kind == "device.register");
            if !registered {
                self.append_raw("device.register", &device_id, serde_json::json!({}))?;
            }
        }
        let event = self.append_raw(kind, entity, payload)?;
        // A retirement gets its own checkpoint, which must not reload the vault first.
        if !matches!(kind, "device.register" | "device.ack" | "device.retire") {
            self.maybe_checkpoint_locked()?;
        }
        Ok(event)
    }

    fn append_raw(&self, kind: &str, entity: &str, payload: Value) -> Result<CatalogEvent> {
        let mut payload = payload;
        #[cfg(test)]
        if self
            .fail_next_append
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(Error::Catalog("injected catalog append failure".into()));
        }
        let local_counter = payload
            .get("counter_end")
            .and_then(Value::as_u64)
            .or_else(|| payload.get("counter").and_then(Value::as_u64))
            .unwrap_or(0);
        let mut state = self.state.lock().unwrap();
        let previous_sequence = state.last_sequence;
        if !self.read_only {
            match fs::read(&self.state_path) {
                Ok(bytes) => {
                    let persisted: DeviceState =
                        serde_json::from_slice(&bytes).map_err(|error| {
                            Error::Catalog(format!(
                                "invalid local device state {}: {error}",
                                self.state_path.display()
                            ))
                        })?;
                    if persisted.device_id == state.device_id {
                        state.last_sequence = state.last_sequence.max(persisted.last_sequence);
                        state.local_counter = state.local_counter.max(persisted.local_counter);
                    } else {
                        // Another process moved this install to a new device ID.
                        *state = persisted;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(io_error(&self.state_path, error)),
            }
        }
        if state.last_sequence > previous_sequence {
            let latest = read_catalog(&self.vault_root)?;
            let mut lamport = self.lamport.lock().unwrap();
            *lamport = (*lamport).max(latest.lamport);
        }
        if self
            .sync_state
            .lock()
            .unwrap()
            .incomplete_devices
            .contains(&state.device_id)
        {
            return Err(Error::Catalog(
                "local device catalog has a sequence gap; event creation is paused".into(),
            ));
        }
        let sequence = state
            .last_sequence
            .checked_add(1)
            .ok_or_else(|| Error::Catalog("device sequence exhausted".into()))?;
        let lamport = self
            .lamport
            .lock()
            .unwrap()
            .checked_add(1)
            .ok_or_else(|| Error::Catalog("catalog Lamport clock exhausted".into()))?;
        if matches!(kind, "identity.transition" | "identity.orphan") {
            let mut vector_clock = self.vector_clock.lock().unwrap().clone();
            vector_clock.insert(state.device_id.clone(), sequence);
            payload["vector_clock"] =
                serde_json::to_value(vector_clock).map_err(|e| Error::Catalog(e.to_string()))?;
        }
        let event = CatalogEvent {
            format_version: FORMAT_VERSION,
            device_id: state.device_id.clone(),
            sequence,
            lamport,
            kind: kind.to_string(),
            entity: entity.to_string(),
            payload,
        };
        let bytes = serde_json::to_vec(&event).map_err(|e| Error::Catalog(e.to_string()))?;
        let event_size = bytes.len() as u64;
        if !self.read_only {
            let dir = ensure_vault_dir(
                &self.vault_root,
                &Path::new(CATALOG_DIR).join(&state.device_id),
            )?;
            let path = dir.join(format!("{sequence:020}.json"));
            write_new_atomic(&path, &bytes).map_err(|e| io_error(&path, e))?;
        }
        state.last_sequence = sequence;
        if matches!(
            kind,
            "identity.mint" | "note.identity.mint" | "note.identity.mint_batch"
        ) {
            state.local_counter = state.local_counter.max(local_counter);
        }
        if !self.read_only {
            let state_bytes =
                serde_json::to_vec(&*state).map_err(|e| Error::Catalog(e.to_string()))?;
            write_device_state(&self.state_path, &state_bytes, &self.operation)
                .map_err(|e| io_error(&self.state_path, e))?;
        }
        drop(state);
        self.events.lock().unwrap().push(event.clone());
        *self.lamport.lock().unwrap() = event.lamport;
        self.vector_clock
            .lock()
            .unwrap()
            .insert(event.device_id.clone(), event.sequence);
        let mut tail_stats = self.tail_stats.lock().unwrap();
        let stats = tail_stats.entry(event.device_id.clone()).or_default();
        stats.0 += 1;
        stats.1 += event_size;
        Ok(event)
    }

    pub fn identity_for(&self, fingerprint: &BlockFingerprint) -> Result<Option<String>> {
        let key = fingerprint.key()?;
        if self.ambiguous_identities.lock().unwrap().contains(&key) {
            return Ok(None);
        }
        Ok(self.identities.lock().unwrap().get(&key).cloned())
    }

    fn provisional_digest(fingerprint: &BlockFingerprint) -> String {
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

    fn legacy_provisional_id(fingerprint: &BlockFingerprint) -> String {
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

    fn provisional_path(entity: &str) -> Option<String> {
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

    fn is_legacy_provisional_id(entity: &str) -> bool {
        let Some(digest) = entity.strip_prefix(PROVISIONAL_PREFIX) else {
            return false;
        };
        digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    }

    fn matches_provisional_id(entity: &str, fingerprint: &BlockFingerprint) -> bool {
        if entity.starts_with(PROVISIONAL_PATH_PREFIX) {
            Self::provisional_id(fingerprint).is_ok_and(|id| id == entity)
        } else {
            Self::legacy_provisional_id(fingerprint) == entity
        }
    }

    fn current_provisional_fingerprint(&self, entity: &str) -> Result<Option<BlockFingerprint>> {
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
            for fingerprint in crate::metadata::block_fingerprints(&entry.path, &source, &analysis)
            {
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
            if let Ok(entry) = vault.lookup(&path)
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

    fn provisional_or_catalog_id(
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

    fn reserve_identities(&self, fingerprints: &[BlockFingerprint]) -> Result<Vec<String>> {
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

    fn flush_identity_mints_locked(&self) -> Result<()> {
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

    fn append_alias_locked(&self, alias_id: &str, canonical_id: &str) -> Result<()> {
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

    pub fn aliases(&self) -> Result<Vec<(String, String)>> {
        let raw: Vec<(String, String)> = self
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.kind == "alias.add")
            .filter_map(|e| {
                e.payload
                    .get("canonical_id")
                    .and_then(Value::as_str)
                    .map(|to| (e.entity.clone(), to.to_string()))
            })
            .collect();
        raw.into_iter()
            .map(|(from, to)| Ok((from, self.resolve_identity(&to)?)))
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

    fn property_heads(&self, entity: &str, key: &str) -> Vec<CatalogEvent> {
        let events = self.events.lock().unwrap();
        property_heads_from_events(&events, entity, key)
    }

    fn resolve_app_property_entity_locked(
        &self,
        entity: &str,
    ) -> Result<(String, Option<BlockFingerprint>)> {
        if !entity.starts_with(PROVISIONAL_PREFIX) {
            return Ok((entity.to_string(), None));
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

    fn finish_app_property_entity_locked(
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

    fn app_property_entity_locked(&self, entity: &str, mint_missing: bool) -> Result<String> {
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
        AppPropertyState {
            present: value.is_some(),
            value,
            conflicted: ids.len() > 1,
            heads: ids,
        }
    }

    /// Current app-only values in deterministic entity/key order, including unresolved
    /// concurrent heads so the derived index can expose conflicts.
    pub fn all_app_properties(&self) -> Vec<AppPropertyEntry> {
        let keys: BTreeSet<(String, String)> = self
            .events
            .lock()
            .unwrap()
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
                    .map(|key| (event.entity.clone(), key.to_string()))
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

    /// Stores the immutable blob for these bytes and returns its hash.
    fn store_schema_blob(&self, bytes: &[u8]) -> Result<String> {
        if self.read_only {
            return Err(Error::ReadOnly);
        }
        let hash = blake3::hash(bytes).to_hex().to_string();
        let dir = ensure_vault_dir(&self.vault_root, Path::new(".notes-app/schemas/.versions"))?;
        let path = dir.join(format!("{hash}.json"));
        if !path.exists() {
            write_new_atomic(&path, bytes).map_err(|e| io_error(&path, e))?;
        } else {
            let existing = fs::read(&path).map_err(|e| io_error(&path, e))?;
            if blake3::hash(&existing).to_hex().as_str() != hash {
                return Err(Error::Catalog("schema version hash mismatch".into()));
            }
        }
        Ok(hash)
    }

    pub(crate) fn schema_ids(&self) -> Vec<String> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.kind == "schema.version")
            .map(|event| event.entity.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub(crate) fn schema_version_bytes(&self, hash: &str) -> Result<Vec<u8>> {
        if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(Error::Catalog("schema version hash is invalid".into()));
        }
        let dir = checked_vault_dir(&self.vault_root, Path::new(".notes-app/schemas/.versions"))?
            .ok_or_else(|| Error::Catalog("schema version is missing".into()))?;
        let path = dir.join(format!("{hash}.json"));
        let metadata = fs::symlink_metadata(&path).map_err(|error| io_error(&path, error))?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(Error::Catalog(
                "schema version is not a regular file".into(),
            ));
        }
        let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
        if blake3::hash(&bytes).to_hex().as_str() != hash {
            return Err(Error::Catalog("schema version hash mismatch".into()));
        }
        Ok(bytes)
    }

    pub(crate) fn working_schema_files(&self) -> Result<Vec<WorkingSchemaFile>> {
        let Some(dir) = checked_vault_dir(&self.vault_root, Path::new(".notes-app/schemas"))?
        else {
            return Ok(Vec::new());
        };
        let entries = fs::read_dir(&dir).map_err(|error| io_error(&dir, error))?;
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| io_error(&dir, error))?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|error| io_error(&path, error))?;
            if kind.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("json") {
                paths.push(path);
            }
        }
        paths.sort();
        paths
            .into_iter()
            .map(|path| {
                let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
                let schema_id = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|value| value.get("$id").and_then(Value::as_str).map(str::to_owned))
                    .or_else(|| {
                        path.file_stem()
                            .and_then(|stem| stem.to_str())
                            .map(|stem| stem.strip_suffix(".schema").unwrap_or(stem).to_owned())
                    })
                    .unwrap_or_else(|| "schema".into());
                let relative = path
                    .strip_prefix(&self.vault_root)
                    .map_err(|_| Error::Catalog("schema working file escaped the vault".into()))?;
                Ok(WorkingSchemaFile {
                    schema_id,
                    path: relative.to_string_lossy().replace('\\', "/"),
                    hash: blake3::hash(&bytes).to_hex().to_string(),
                    bytes,
                })
            })
            .collect()
    }

    pub(crate) fn adopt_schema_active_file(
        &self,
        schema_id: &str,
        expected_active_hash: &str,
        relative_path: &str,
        expected_working_hash: Option<&str>,
    ) -> Result<bool> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        if active_schema_hash_from(&self.events.lock().unwrap(), schema_id).as_deref()
            != Some(expected_active_hash)
        {
            return Ok(false);
        }
        let bytes = self.schema_version_bytes(expected_active_hash)?;
        self.replace_working_schema_file_locked(relative_path, expected_working_hash, &bytes)
    }

    fn replace_working_schema_file_locked(
        &self,
        relative_path: &str,
        expected_hash: Option<&str>,
        bytes: &[u8],
    ) -> Result<bool> {
        use std::path::Component;
        if self.read_only {
            return Err(Error::ReadOnly);
        }

        let path = Path::new(relative_path);
        let components = path.components().collect::<Vec<_>>();
        let [
            Component::Normal(app_dir),
            Component::Normal(schemas_dir),
            Component::Normal(file),
        ] = components.as_slice()
        else {
            return Err(Error::Catalog("schema path is invalid".into()));
        };
        if *app_dir != std::ffi::OsStr::new(".notes-app")
            || *schemas_dir != std::ffi::OsStr::new("schemas")
            || Path::new(file).extension().and_then(|ext| ext.to_str()) != Some("json")
        {
            return Err(Error::Catalog("schema path is invalid".into()));
        }
        let dir = ensure_vault_dir(&self.vault_root, Path::new(".notes-app/schemas"))?;
        let path = dir.join(file);
        let current = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
                return Err(Error::Catalog(
                    "schema working file must be a regular file".into(),
                ));
            }
            Ok(_) => Some(fs::read(&path).map_err(|error| io_error(&path, error))?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(io_error(&path, error)),
        };
        let current_hash = current
            .as_deref()
            .map(|contents| blake3::hash(contents).to_hex().to_string());
        if current_hash.as_deref() != expected_hash {
            return Ok(false);
        }
        match current {
            Some(_) => replace_file(&path, bytes).map_err(|error| io_error(&path, error))?,
            None => match write_new_atomic(&path, bytes) {
                Ok(()) => return Ok(true),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
                Err(error) => return Err(io_error(&path, error)),
            },
        }
        Ok(true)
    }

    pub fn store_schema_version(
        &self,
        schema_id: &str,
        bytes: &[u8],
        parents: &[String],
    ) -> Result<String> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let hash = self.store_schema_blob(bytes)?;
        let known = self.events.lock().unwrap().iter().any(|event| {
            event.kind == "schema.version"
                && event.entity == schema_id
                && event.payload.get("hash").and_then(Value::as_str) == Some(hash.as_str())
        });
        if !known {
            // A hand edit descends from the head this device knows (the active one), not
            // only from versions this device wrote itself, so an edit made after syncing
            // someone else's version is a child of it and not a competing branch.
            let inferred = if parents.is_empty() {
                active_schema_hash_from(&self.events.lock().unwrap(), schema_id)
                    .into_iter()
                    .collect()
            } else {
                parents.to_vec()
            };
            self.append(
                "schema.version",
                schema_id,
                serde_json::json!({"hash":hash,"parents":inferred}),
            )?;
        }
        Ok(hash)
    }

    /// Records the person's choice of one version as the resolution of every current head.
    /// Unlike an observed edit this works when the chosen content is already known (one of
    /// the branches, or an older version restored by hand): the event repeats its hash with
    /// every head as a parent. The cited heads must be the complete current set, otherwise
    /// nothing is written and the current heads come back.
    pub fn resolve_schema_version(
        &self,
        schema_id: &str,
        bytes: &[u8],
        cited_heads: &[String],
    ) -> Result<SchemaResolution> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let current = schema_heads_from(&self.events.lock().unwrap(), schema_id);
        let mut cited = cited_heads.to_vec();
        cited.sort();
        cited.dedup();
        if current != cited {
            return Ok(SchemaResolution::StaleHeads { heads: current });
        }
        let hash = self.store_schema_blob(bytes)?;
        if current != [hash.clone()] {
            self.append(
                "schema.version",
                schema_id,
                serde_json::json!({"hash":hash,"parents":current}),
            )?;
        }
        Ok(SchemaResolution::Resolved { hash })
    }

    /// Records each working schema file as a version. Returns the IDs that more than one
    /// file declares: their files are skipped, because one lineage cannot follow two files.
    pub fn observe_schema_versions(&self) -> Result<Vec<String>> {
        let Some(dir) = checked_vault_dir(&self.vault_root, Path::new(".notes-app/schemas"))?
        else {
            return Ok(Vec::new());
        };
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io_error(&dir, e)),
        };
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| io_error(&dir, e))?;
            let path = entry.path();
            if entry.file_type().map_err(|e| io_error(&path, e))?.is_file()
                && path.extension().and_then(|s| s.to_str()) == Some("json")
            {
                files.push(path);
            }
        }
        files.sort();
        let mut versions = Vec::new();
        for path in files {
            let bytes = fs::read(&path).map_err(|e| io_error(&path, e))?;
            let id = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| v.get("$id").and_then(Value::as_str).map(str::to_string))
                .or_else(|| {
                    path.file_stem()
                        .and_then(|s| s.to_str())
                        .map(|s| s.strip_suffix(".schema").unwrap_or(s).to_string())
                })
                .unwrap_or_else(|| "schema".into());
            versions.push((id, bytes));
        }
        let mut counts = BTreeMap::<&str, usize>::new();
        for (id, _) in &versions {
            *counts.entry(id).or_default() += 1;
        }
        let duplicated = counts
            .iter()
            .filter(|(_, count)| **count > 1)
            .map(|(id, _)| id.to_string())
            .collect::<Vec<_>>();
        if self.read_only {
            return Ok(duplicated);
        }
        for (id, bytes) in &versions {
            if !duplicated.contains(id) {
                self.store_schema_version(id, bytes, &[])?;
            }
        }
        Ok(duplicated)
    }

    /// The lexicographically smallest content hash among the known leaf versions.
    pub fn active_schema_hash(&self, schema_id: &str) -> Option<String> {
        active_schema_hash_from(&self.events.lock().unwrap(), schema_id)
    }

    /// Every known leaf version of a schema. More than one means concurrent branches that
    /// no version has resolved yet.
    pub fn schema_heads(&self, schema_id: &str) -> Vec<String> {
        schema_heads_from(&self.events.lock().unwrap(), schema_id)
    }

    /// The device state in the store folder that holds the index. The app and the CLI
    /// must agree on it, or one machine appears in the catalog as two devices.
    pub fn device_state_path_for(index_path: &Path) -> PathBuf {
        index_path.with_file_name("device.json")
    }
}

/// The current leaf versions, replayed in causal (Lamport) order: each version replaces
/// the heads it cites as parents. Replay, not "versions nobody cites", because a version
/// may repeat a known hash: restoring older content, or keeping one branch, must make that
/// hash the head again even though earlier versions already cite it.
fn schema_heads_from(events: &[CatalogEvent], schema_id: &str) -> Vec<String> {
    let mut heads = BTreeSet::<String>::new();
    for event in events
        .iter()
        .filter(|event| event.entity == schema_id && event.kind == "schema.version")
    {
        let Some(hash) = event.payload.get("hash").and_then(Value::as_str) else {
            continue;
        };
        if let Some(items) = event.payload.get("parents").and_then(Value::as_array) {
            for parent in items.iter().filter_map(Value::as_str) {
                heads.remove(parent);
            }
        }
        heads.insert(hash.to_string());
    }
    heads.into_iter().collect()
}

fn active_schema_hash_from(events: &[CatalogEvent], schema_id: &str) -> Option<String> {
    schema_heads_from(events, schema_id).into_iter().min()
}

fn hash_fingerprint_part(hasher: &mut blake3::Hasher, value: &str) {
    hasher.update(&(value.len() as u64).to_le_bytes());
    hasher.update(value.as_bytes());
}

#[cfg(test)]
mod tests;
