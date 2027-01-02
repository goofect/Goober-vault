//! Durable, append-only vault events and block identity.
//!
//! The catalog is synced with a vault. Device sequence/counter state lives beside the
//! rebuildable local index, so an index rebuild cannot mint different block identities.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::{Error, Result};

const FORMAT_VERSION: u32 = 1;
/// A device checkpoints after this many events or bytes of its own since the last one.
const CHECKPOINT_EVENTS: u64 = 1_000;
const CHECKPOINT_BYTES: u64 = 16 * 1024 * 1024;
/// Prefix of IDs that were derived from a fingerprint and not yet minted.
pub const PROVISIONAL_PREFIX: &str = "provisional:";
const PROVISIONAL_PATH_PREFIX: &str = "provisional:v3:";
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
    /// Random, so two writers can never name one event alike. Older events have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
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
}

pub use crate::fingerprint::BlockFingerprint;

mod anchors;
mod app_properties;
mod block_identities;
mod carry;
mod catalog_files;
mod catalog_open;
mod catalog_read;
mod checkpoints;
mod device_lifecycle;
mod event_log;
mod identity_graph;
mod links;
mod note_folders;
mod note_identities;
mod note_looks;
mod property_events;
mod replayed;
mod revisions;
mod schema_versions;
mod segments;
mod unbound;
#[cfg(test)]
use crate::write_token::TRUNCATE_NEXT_WRITE;
use crate::write_token::write_synced;
/// Atomic writers the collaboration logs and markers share with the catalog (W7).
pub(crate) use crate::write_token::{replace_file, write_new_atomic};
#[allow(unused_imports)]
use anchors::*;
#[allow(unused_imports)]
use app_properties::*;
#[allow(unused_imports)]
use block_identities::*;
#[allow(unused_imports)]
use catalog_files::*;
pub(crate) use catalog_files::{checked_vault_dir, ensure_vault_dir};
#[allow(unused_imports)]
use catalog_open::*;
#[allow(unused_imports)]
use catalog_read::*;
#[allow(unused_imports)]
use checkpoints::*;
#[allow(unused_imports)]
use device_lifecycle::*;
#[allow(unused_imports)]
use event_log::*;
#[allow(unused_imports)]
use identity_graph::*;
pub use links::IdentityLink;
use links::*;
pub(crate) use note_folders::FolderPages;
use note_folders::*;
#[allow(unused_imports)]
use note_identities::*;
use note_looks::*;
#[allow(unused_imports)]
use property_events::*;
use replayed::*;

pub(crate) use carry::Before;
pub(crate) use revisions::EXCERPT_CHARS;
#[cfg(test)]
pub(crate) use revisions::RECORDS_PER_NOTE;
use revisions::*;
pub(crate) use revisions::{Made, SeenNote, recorded_blocks};
#[allow(unused_imports)]
use schema_versions::*;
pub use segments::EventLayout;
#[allow(unused_imports)]
use segments::*;
use unbound::*;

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
/// `retire`, the absence the key had before, restored by retiring it (REQ-IDN-16).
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

impl CatalogEvent {
    /// What tells a second record of one event from a second event.
    pub(crate) fn key(&self) -> String {
        match &self.event_id {
            Some(id) => id.clone(),
            None if self.sequence == 0 => {
                format!("{}:{}:{}", self.device_id, self.kind, self.entity)
            }
            None => format!("{}:{}", self.device_id, self.sequence),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CatalogCheckpoint {
    format_version: u32,
    vector_clock: BTreeMap<String, u64>,
    lamport: u64,
    #[serde(default)]
    retirements: BTreeMap<String, u64>,
    /// The IDs of the events this checkpoint holds the result of. A second event at a
    /// covered sequence is told apart by not being listed.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    covered: BTreeSet<String>,
    state: Vec<CatalogEvent>,
}

struct CatalogRead {
    /// Devices with two different events at one sequence.
    forked: BTreeSet<String>,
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
    /// Bindings this device saw vanish (REQ-IDN-18). Never synced.
    unbound: Mutex<Vec<Unbound>>,
    /// What opening had to do to this device's own state, for diagnostics.
    state_notice: Option<String>,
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
    /// How this device writes its own events (D40). Per-event until a caller chooses.
    event_layout: Mutex<EventLayout>,
    active_segment: Mutex<Option<ActiveSegment>>,
    /// The files the events in memory were read from, while they are still as they were.
    listed: Mutex<Option<Listing>>,
    replayed: Mutex<Replayed>,
    /// This device wrote records that bind IDs since bindings were last computed.
    rebind: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    reads: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    fail_next_append: std::sync::atomic::AtomicBool,
}

impl Catalog {}

#[cfg(test)]
mod tests;
