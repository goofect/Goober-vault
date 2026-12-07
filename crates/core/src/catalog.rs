//! Durable, append-only vault events and block identity.
//!
//! The catalog is synced with a vault. Device sequence/counter state lives beside the
//! rebuildable local index, so an index rebuild cannot mint different block identities.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
use unicode_normalization::UnicodeNormalization;

use crate::{Error, Result};

const FORMAT_VERSION: u32 = 1;
/// Prefix of IDs that were derived from a fingerprint and not yet minted.
pub const PROVISIONAL_PREFIX: &str = "provisional:";
const CATALOG_DIR: &str = ".notes-app/catalog";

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

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
        let normalized: String = source
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .nfc()
            .collect();
        Self {
            path: path.nfc().collect(),
            heading_path: heading_path.iter().map(|s| s.nfc().collect()).collect(),
            kind: kind.to_string(),
            content_hash: blake3::hash(normalized.as_bytes()).to_hex().to_string(),
            occurrence_rank,
        }
    }

    pub(crate) fn key(&self) -> Result<String> {
        serde_json::to_value(self)
            .and_then(|value| serde_json::to_string(&value))
            .map_err(|e| Error::Catalog(e.to_string()))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct AppPropertyState {
    #[ts(type = "unknown | null")]
    pub value: Option<Value>,
    pub heads: Vec<String>,
    pub conflicted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppPropertyEntry {
    pub entity: String,
    pub key: String,
    pub state: AppPropertyState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogSyncState {
    pub incomplete_devices: Vec<String>,
}

/// The local device's serialized event writer. Keep one instance per open vault session.
pub struct Catalog {
    vault_root: PathBuf,
    state_path: PathBuf,
    state: Mutex<DeviceState>,
    events: Mutex<Vec<CatalogEvent>>,
    identities: Mutex<HashMap<String, String>>,
    pending_identities: Mutex<Vec<Value>>,
    sync_state: Mutex<CatalogSyncState>,
    operation: Mutex<()>,
}

fn identity_map_from_events(events: &[CatalogEvent]) -> HashMap<String, String> {
    let mut identities = HashMap::new();
    for event in events {
        match event.kind.as_str() {
            "identity.mint" => {
                if let Some(items) = event.payload.get("identities").and_then(Value::as_array) {
                    for item in items {
                        if let (Some(fingerprint), Some(id)) = (
                            item.get("fingerprint"),
                            item.get("block_id").and_then(Value::as_str),
                        ) {
                            identities.insert(fingerprint.to_string(), id.to_string());
                        }
                    }
                }
                if let Some(fingerprint) = event.payload.get("fingerprint") {
                    identities.insert(fingerprint.to_string(), event.entity.clone());
                }
            }
            "identity.transition" => apply_identity_transition(&mut identities, event),
            _ => {}
        }
    }
    identities
}

fn apply_identity_transition(current: &mut HashMap<String, String>, event: &CatalogEvent) {
    if let Some(transitions) = event.payload.get("transitions").and_then(Value::as_array) {
        for transition in transitions {
            if let (Some(from), Some(to), Some(id)) = (
                transition.get("from"),
                transition.get("to"),
                transition.get("block_id").and_then(Value::as_str),
            ) {
                current.remove(&from.to_string());
                current.insert(to.to_string(), id.to_string());
            }
        }
    } else {
        if let Some(from) = event.payload.get("from") {
            current.remove(&from.to_string());
        }
        if let Some(to) = event.payload.get("to") {
            current.insert(to.to_string(), event.entity.clone());
        }
    }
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

fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        File::open(parent)?.sync_all()?;
    }
    Ok(())
}

fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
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
        File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn read_events(root: &Path) -> Result<(Vec<CatalogEvent>, CatalogSyncState)> {
    let Some(dir) = checked_vault_dir(root, Path::new(CATALOG_DIR))? else {
        return Ok((
            Vec::new(),
            CatalogSyncState {
                incomplete_devices: Vec::new(),
            },
        ));
    };
    let mut events = Vec::new();
    let mut incomplete = BTreeSet::new();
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
        let mut sequence_files = BTreeMap::<u64, PathBuf>::new();
        for file in fs::read_dir(&device_path).map_err(|e| io_error(&device_path, e))? {
            let file = file.map_err(|e| io_error(&device_path, e))?;
            let path = file.path();
            if !file.file_type().map_err(|e| io_error(&path, e))?.is_file() {
                continue;
            }
            let name = file.file_name().to_string_lossy().into_owned();
            if let Some(n) = name.strip_suffix(".json")
                && let Ok(sequence) = n.parse::<u64>()
                && sequence > 0
            {
                sequence_files.insert(sequence, path);
            }
        }
        for (expected, (sequence, path)) in (1u64..).zip(sequence_files) {
            if sequence != expected {
                incomplete.insert(device_id.clone());
                break;
            }
            let bytes = fs::read(&path).map_err(|e| io_error(&path, e))?;
            let event: CatalogEvent = match serde_json::from_slice(&bytes) {
                Ok(event) => event,
                Err(_) => {
                    incomplete.insert(device_id.clone());
                    break;
                }
            };
            if event.format_version != FORMAT_VERSION
                || event.device_id != device_id
                || event.sequence != sequence
            {
                return Err(Error::Catalog(format!(
                    "invalid event identity in {}",
                    path.display()
                )));
            }
            events.push(event);
        }
    }
    events.sort_by(|a, b| {
        a.lamport
            .cmp(&b.lamport)
            .then_with(|| a.device_id.cmp(&b.device_id))
            .then_with(|| a.sequence.cmp(&b.sequence))
    });
    Ok((
        events,
        CatalogSyncState {
            incomplete_devices: incomplete.into_iter().collect(),
        },
    ))
}

fn last_local_counter(events: &[CatalogEvent], device_id: &str) -> u64 {
    events
        .iter()
        .filter(|e| e.device_id == device_id && e.kind == "identity.mint")
        .flat_map(|e| {
            let mut counters = Vec::new();
            if let Some(counter) = e.payload.get("counter").and_then(Value::as_u64) {
                counters.push(counter);
            }
            if let Some(items) = e.payload.get("identities").and_then(Value::as_array) {
                counters.extend(
                    items
                        .iter()
                        .filter_map(|v| v.get("counter").and_then(Value::as_u64)),
                );
            }
            counters
        })
        .max()
        .unwrap_or(0)
}

impl Catalog {
    /// Opens the synced catalog and local device state. `state_path` belongs beside the
    /// per-user index, outside the vault.
    pub fn open(vault_root: &Path, state_path: &Path) -> Result<Self> {
        let (all_events, sync_state) = read_events(vault_root)?;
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
        let local: Vec<_> = all_events
            .iter()
            .filter(|e| e.device_id == state.device_id)
            .collect();
        let max_sequence = local.iter().map(|e| e.sequence).max().unwrap_or(0);
        if max_sequence > state.last_sequence {
            // A single event can be ahead when a process stopped after the immutable event
            // reached disk but before its local counter file was replaced. Repair that
            // narrow crash window; multiple unpublished events indicate a restored backup.
            if max_sequence == state.last_sequence + 1
                && local
                    .iter()
                    .filter(|e| e.sequence > state.last_sequence)
                    .count()
                    == 1
            {
                state.last_sequence = max_sequence;
                state.local_counter = state
                    .local_counter
                    .max(last_local_counter(&all_events, &state.device_id));
                let bytes =
                    serde_json::to_vec(&state).map_err(|e| Error::Catalog(e.to_string()))?;
                replace_file(state_path, &bytes).map_err(|e| io_error(state_path, e))?;
            } else {
                let old_device = state.device_id.clone();
                let unpublished: Vec<_> = local
                    .iter()
                    .filter(|e| e.sequence > state.last_sequence)
                    .map(|e| (*e).clone())
                    .collect();
                if !unpublished.is_empty() {
                    let report_dir =
                        ensure_vault_dir(vault_root, &Path::new(CATALOG_DIR).join("conflicts"))?;
                    let report_path =
                        report_dir.join(format!("restore-{}.json", uuid::Uuid::new_v4()));
                    let bytes = serde_json::to_vec_pretty(&unpublished)
                        .map_err(|e| Error::Catalog(e.to_string()))?;
                    write_new(&report_path, &bytes).map_err(|e| io_error(&report_path, e))?;
                }
                state = DeviceState {
                    device_id: uuid::Uuid::new_v4().to_string(),
                    last_sequence: 0,
                    local_counter: 0,
                };
                let catalog = Self {
                    vault_root: vault_root.to_path_buf(),
                    state_path: state_path.to_path_buf(),
                    state: Mutex::new(state),
                    identities: Mutex::new(identity_map_from_events(&all_events)),
                    events: Mutex::new(all_events),
                    pending_identities: Mutex::new(Vec::new()),
                    sync_state: Mutex::new(sync_state),
                    operation: Mutex::new(()),
                };
                catalog.persist_state()?;
                catalog.append(
                    "device.register",
                    &catalog.device_id(),
                    serde_json::json!({"restored_from": old_device}),
                )?;
                catalog.append(
                    "device.retire",
                    &old_device,
                    serde_json::json!({"reason":"device state restored from backup"}),
                )?;
                return Ok(catalog);
            }
        }
        let catalog = Self {
            vault_root: vault_root.to_path_buf(),
            state_path: state_path.to_path_buf(),
            state: Mutex::new(state),
            identities: Mutex::new(identity_map_from_events(&all_events)),
            events: Mutex::new(all_events),
            pending_identities: Mutex::new(Vec::new()),
            sync_state: Mutex::new(sync_state),
            operation: Mutex::new(()),
        };
        catalog.persist_state()?;
        Ok(catalog)
    }

    fn persist_state(&self) -> Result<()> {
        let state = self.state.lock().unwrap().clone();
        let bytes = serde_json::to_vec(&state).map_err(|e| Error::Catalog(e.to_string()))?;
        replace_file(&self.state_path, &bytes).map_err(|e| io_error(&self.state_path, e))
    }

    pub fn device_id(&self) -> String {
        self.state.lock().unwrap().device_id.clone()
    }

    pub fn sync_state(&self) -> CatalogSyncState {
        self.sync_state.lock().unwrap().clone()
    }

    pub fn events(&self) -> Vec<CatalogEvent> {
        self.events.lock().unwrap().clone()
    }

    /// Reloads synced event files. Each device contributes only its contiguous prefix.
    pub fn refresh(&self) -> Result<CatalogSyncState> {
        let _operation = self.operation.lock().unwrap();
        self.flush_identity_mints_locked()?;
        let (events, state) = read_events(&self.vault_root)?;
        *self.identities.lock().unwrap() = identity_map_from_events(&events);
        *self.events.lock().unwrap() = events;
        *self.sync_state.lock().unwrap() = state.clone();
        Ok(state)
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
                self.append("device.register", &device_id, serde_json::json!({}))?;
            }
        }
        let local_counter = payload
            .get("counter_end")
            .and_then(Value::as_u64)
            .or_else(|| payload.get("counter").and_then(Value::as_u64))
            .unwrap_or(0);
        let mut state = self.state.lock().unwrap();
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
        let sequence = state.last_sequence + 1;
        let lamport = self
            .events
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.lamport)
            .max()
            .unwrap_or(0)
            + 1;
        let event = CatalogEvent {
            format_version: FORMAT_VERSION,
            device_id: state.device_id.clone(),
            sequence,
            lamport,
            kind: kind.to_string(),
            entity: entity.to_string(),
            payload,
        };
        let dir = ensure_vault_dir(
            &self.vault_root,
            &Path::new(CATALOG_DIR).join(&state.device_id),
        )?;
        let path = dir.join(format!("{sequence:020}.json"));
        let bytes = serde_json::to_vec(&event).map_err(|e| Error::Catalog(e.to_string()))?;
        write_new(&path, &bytes).map_err(|e| io_error(&path, e))?;
        state.last_sequence = sequence;
        if kind == "identity.mint" {
            state.local_counter = state.local_counter.max(local_counter);
        }
        let state_bytes = serde_json::to_vec(&*state).map_err(|e| Error::Catalog(e.to_string()))?;
        replace_file(&self.state_path, &state_bytes).map_err(|e| io_error(&self.state_path, e))?;
        drop(state);
        self.events.lock().unwrap().push(event.clone());
        Ok(event)
    }

    pub fn identity_for(&self, fingerprint: &BlockFingerprint) -> Result<Option<String>> {
        let key = fingerprint.key()?;
        Ok(self.identities.lock().unwrap().get(&key).cloned())
    }

    /// The ID a block has before it is minted: derived from its fingerprint, never written.
    /// Reading a vault must not write to it, so the index uses these until an explicit
    /// action (a property edit, a task toggle) needs a durable identity.
    pub fn provisional_id(fingerprint: &BlockFingerprint) -> Result<String> {
        Ok(format!(
            "{PROVISIONAL_PREFIX}{}",
            blake3::hash(fingerprint.key()?.as_bytes()).to_hex()
        ))
    }

    /// Minted IDs where they exist, provisional ones elsewhere. Writes nothing.
    pub fn identities_or_provisional(
        &self,
        fingerprints: &[BlockFingerprint],
    ) -> Result<Vec<String>> {
        let identities = self.identities.lock().unwrap();
        fingerprints
            .iter()
            .map(|fingerprint| match identities.get(&fingerprint.key()?) {
                Some(id) => Ok(id.clone()),
                None => Self::provisional_id(fingerprint),
            })
            .collect()
    }

    pub fn mint_identity(&self, fingerprint: &BlockFingerprint) -> Result<String> {
        self.mint_identities(std::slice::from_ref(fingerprint))
            .map(|ids| ids[0].clone())
    }

    /// Mints all missing IDs and persists them in one immutable event.
    pub fn mint_identities(&self, fingerprints: &[BlockFingerprint]) -> Result<Vec<String>> {
        let _operation = self.operation.lock().unwrap();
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
        let _operation = self.operation.lock().unwrap();
        self.reserve_identities(fingerprints)
    }

    pub fn flush_identity_mints(&self) -> Result<()> {
        let _operation = self.operation.lock().unwrap();
        self.flush_identity_mints_locked()
    }

    fn reserve_identities(&self, fingerprints: &[BlockFingerprint]) -> Result<Vec<String>> {
        let mut identities = self.identities.lock().unwrap();
        let mut state = self.state.lock().unwrap();
        let mut ids = Vec::with_capacity(fingerprints.len());
        let mut new = Vec::new();
        for fingerprint in fingerprints {
            let key = fingerprint.key()?;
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
        let _operation = self.operation.lock().unwrap();
        let transitions = transitions
            .iter()
            .map(|(id, from, to)| {
                let from: Value = serde_json::from_str(&from.key()?)
                    .map_err(|e| Error::Catalog(e.to_string()))?;
                let to: Value =
                    serde_json::from_str(&to.key()?).map_err(|e| Error::Catalog(e.to_string()))?;
                Ok(serde_json::json!({"block_id":id,"from":from,"to":to}))
            })
            .collect::<Result<Vec<_>>>()?;
        let event = self.append(
            "identity.transition",
            "blocks",
            serde_json::json!({"transitions":transitions}),
        )?;
        apply_identity_transition(&mut self.identities.lock().unwrap(), &event);
        Ok(())
    }

    /// Adds an immutable alias after the caller has established the relationship.
    pub fn add_alias(&self, alias_id: &str, canonical_id: &str) -> Result<()> {
        let _operation = self.operation.lock().unwrap();
        if alias_id == canonical_id {
            return Ok(());
        }
        self.append(
            "alias.add",
            alias_id,
            serde_json::json!({"canonical_id":canonical_id}),
        )?;
        Ok(())
    }

    pub fn resolve_identity(&self, id: &str) -> Result<String> {
        let mut aliases = HashMap::<String, String>::new();
        for event in self
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.kind == "alias.add")
        {
            if let Some(canonical) = event.payload.get("canonical_id").and_then(Value::as_str) {
                aliases.insert(event.entity.clone(), canonical.to_string());
            }
        }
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

    fn property_heads(&self, entity: &str, key: &str) -> Vec<CatalogEvent> {
        let mut events = BTreeMap::<String, CatalogEvent>::new();
        let mut superseded = BTreeSet::<String>::new();
        for event in self.events.lock().unwrap().iter() {
            if event.entity != entity
                || event.payload.get("key").and_then(Value::as_str) != Some(key)
            {
                continue;
            }
            if !matches!(event.kind.as_str(), "property.set" | "property.resolve") {
                continue;
            }
            let id = format!("{}:{}", event.device_id, event.sequence);
            let parents = event
                .payload
                .get("parents")
                .or_else(|| event.payload.get("resolves"))
                .and_then(Value::as_array);
            if let Some(parents) = parents {
                superseded.extend(parents.iter().filter_map(Value::as_str).map(str::to_string));
            }
            events.insert(id, event.clone());
        }
        events
            .into_iter()
            .filter_map(|(id, event)| (!superseded.contains(&id)).then_some(event))
            .collect()
    }

    pub fn app_property(&self, entity: &str, key: &str) -> AppPropertyState {
        let mut heads = self.property_heads(entity, key);
        heads.sort_by(|a, b| {
            a.lamport
                .cmp(&b.lamport)
                .then_with(|| a.device_id.cmp(&b.device_id))
        });
        let value = heads.last().and_then(|e| e.payload.get("value")).cloned();
        let ids = heads
            .iter()
            .map(|e| format!("{}:{}", e.device_id, e.sequence))
            .collect::<Vec<_>>();
        AppPropertyState {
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
            .filter(|event| matches!(event.kind.as_str(), "property.set" | "property.resolve"))
            .filter_map(|event| {
                event
                    .payload
                    .get("key")
                    .and_then(Value::as_str)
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
        let _operation = self.operation.lock().unwrap();
        let current = self.app_property(entity, key);
        let mut expected = expected_heads.to_vec();
        let mut actual = current.heads.clone();
        expected.sort();
        actual.sort();
        if expected != actual {
            return Err(Error::Catalog("app-property revision conflict".into()));
        }
        self.append(
            "property.set",
            entity,
            serde_json::json!({"key":key,"value":value,"parents":expected}),
        )?;
        Ok(self.app_property(entity, key))
    }

    pub fn resolve_app_property(
        &self,
        entity: &str,
        key: &str,
        value: Value,
        competing_heads: &[String],
    ) -> Result<AppPropertyState> {
        let _operation = self.operation.lock().unwrap();
        let current = self.app_property(entity, key);
        let mut expected = competing_heads.to_vec();
        let mut actual = current.heads.clone();
        expected.sort();
        actual.sort();
        if expected != actual || expected.is_empty() {
            return Err(Error::Catalog(
                "app-property conflict changed before resolution".into(),
            ));
        }
        self.append(
            "property.resolve",
            entity,
            serde_json::json!({"key":key,"value":value,"parents":expected,"resolves":expected}),
        )?;
        Ok(self.app_property(entity, key))
    }

    pub fn store_schema_version(
        &self,
        schema_id: &str,
        bytes: &[u8],
        parents: &[String],
    ) -> Result<String> {
        let _operation = self.operation.lock().unwrap();
        let hash = blake3::hash(bytes).to_hex().to_string();
        let known = self.events.lock().unwrap().iter().any(|event| {
            event.kind == "schema.version"
                && event.entity == schema_id
                && event.payload.get("hash").and_then(Value::as_str) == Some(hash.as_str())
        });
        let dir = ensure_vault_dir(&self.vault_root, Path::new(".notes-app/schemas/.versions"))?;
        let path = dir.join(format!("{hash}.json"));
        if !path.exists() {
            write_new(&path, bytes).map_err(|e| io_error(&path, e))?;
        } else {
            let existing = fs::read(&path).map_err(|e| io_error(&path, e))?;
            if blake3::hash(&existing).to_hex().as_str() != hash {
                return Err(Error::Catalog("schema version hash mismatch".into()));
            }
        }
        if !known {
            let inferred = if parents.is_empty() {
                self.events
                    .lock()
                    .unwrap()
                    .iter()
                    .rfind(|event| {
                        event.device_id == self.device_id()
                            && event.kind == "schema.version"
                            && event.entity == schema_id
                    })
                    .and_then(|event| event.payload.get("hash").and_then(Value::as_str))
                    .map(|parent| vec![parent.to_string()])
                    .unwrap_or_default()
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

    pub fn observe_schema_versions(&self) -> Result<()> {
        let Some(dir) = checked_vault_dir(&self.vault_root, Path::new(".notes-app/schemas"))?
        else {
            return Ok(());
        };
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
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
            self.store_schema_version(&id, &bytes, &[])?;
        }
        Ok(())
    }

    pub fn active_schema_hash(&self, schema_id: &str) -> Option<String> {
        let events = self.events.lock().unwrap();
        let mut versions = HashMap::<String, Vec<String>>::new();
        let mut parents = BTreeSet::<String>::new();
        for event in events
            .iter()
            .filter(|event| event.entity == schema_id && event.kind == "schema.version")
        {
            if let Some(hash) = event.payload.get("hash").and_then(Value::as_str) {
                versions.entry(hash.to_string()).or_default();
                if let Some(items) = event.payload.get("parents").and_then(Value::as_array) {
                    for parent in items.iter().filter_map(Value::as_str) {
                        parents.insert(parent.to_string());
                    }
                }
            }
        }
        versions
            .keys()
            .filter(|hash| !parents.contains(*hash))
            .min()
            .cloned()
    }

    pub fn device_state_path_for(index_path: &Path) -> PathBuf {
        index_path.with_extension("device.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(dir: &tempfile::TempDir) -> Catalog {
        Catalog::open(dir.path(), &dir.path().join("local/device.json")).unwrap()
    }

    fn fingerprint(body: &str) -> BlockFingerprint {
        BlockFingerprint::new("A.md", &["Heading".into()], "paragraph", body, 0)
    }

    #[test]
    fn block_ids_survive_reopen_and_aliases_resolve_transitively() {
        let dir = tempfile::tempdir().unwrap();
        let id = open(&dir).mint_identity(&fingerprint("hello")).unwrap();
        drop(open(&dir));
        let catalog = open(&dir);
        assert_eq!(catalog.mint_identity(&fingerprint("hello")).unwrap(), id);
        catalog.add_alias("old", "middle").unwrap();
        catalog.add_alias("middle", &id).unwrap();
        assert_eq!(catalog.resolve_identity("old").unwrap(), id);
    }

    #[test]
    fn buffered_identity_chunks_are_persisted_in_one_event() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = open(&dir);
        let first = fingerprint("first");
        let second = fingerprint("second");
        let first_id = catalog
            .mint_identities_buffered(std::slice::from_ref(&first))
            .unwrap()[0]
            .clone();
        let second_id = catalog
            .mint_identities_buffered(std::slice::from_ref(&second))
            .unwrap()[0]
            .clone();
        assert_eq!(
            catalog
                .events()
                .iter()
                .filter(|event| event.kind == "identity.mint")
                .count(),
            0
        );
        catalog.flush_identity_mints().unwrap();
        let mint_events = catalog
            .events()
            .into_iter()
            .filter(|event| event.kind == "identity.mint")
            .collect::<Vec<_>>();
        assert_eq!(mint_events.len(), 1);
        assert_eq!(
            mint_events[0].payload["identities"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        drop(catalog);
        let reopened = open(&dir);
        assert_eq!(reopened.identity_for(&first).unwrap(), Some(first_id));
        assert_eq!(reopened.identity_for(&second).unwrap(), Some(second_id));
    }

    #[test]
    fn app_property_revision_is_scoped_and_conflicts_are_retained() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = open(&dir);
        let first = catalog
            .set_app_property("note-a", "rating", Value::from(3), &[])
            .unwrap();
        assert!(!first.conflicted);
        assert!(
            catalog
                .set_app_property("note-a", "rating", Value::from(4), &[])
                .is_err()
        );
        catalog
            .set_app_property("note-b", "rating", Value::from(4), &[])
            .unwrap();
        assert_eq!(catalog.app_property("note-a", "rating").heads.len(), 1);
    }

    #[test]
    fn fingerprint_normalizes_line_endings_and_unicode() {
        assert_eq!(
            fingerprint("cafe\u{301}\r\nline"),
            fingerprint("café\nline")
        );
    }

    #[cfg(unix)]
    #[test]
    fn catalog_refuses_symlinked_app_data_directories() {
        use std::os::unix::fs::symlink;

        let vault = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), vault.path().join(".notes-app")).unwrap();
        assert!(Catalog::open(vault.path(), &outside.path().join("device.json")).is_err());
        assert!(fs::read_dir(outside.path()).unwrap().next().is_none());
    }
}
