//! A vault opened for use: the current tree snapshot, the one index writer, readers for
//! queries, app saves, and the watcher. The contract it implements is written down in
//! docs/architecture.md and docs/save-contract.md.
//!
//! Runtime index writes go through ONE worker thread fed by a bounded queue. Startup uses
//! the same writer connection for its initial sync before handing it to that worker. The
//! worker drains and coalesces queued changes, re-walks the folder, and syncs by content
//! hash. If the queue is full or the watcher reports missed events, a flag makes the next
//! pass a full reconciliation. Vault writes are revision-checked explicit operations and
//! are never an incidental side effect of indexing.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::{EventKind, RecursiveMode, Watcher};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::block_ops::{
    BlockExtractPlan, BlockMoveDestination, BlockMovePlan, BlockMoveReport, IncompleteBlockMove,
};
use crate::catalog::{AppPropertyWrite, Catalog, CatalogDeviceState, CatalogSyncState};
use crate::index::{
    Backlink, IdentityReview, Index, IndexReader, LinkSuggestion, NoteAnchors, OutgoingLink,
    PropertyKey, SyncReport, SyncScope, TagCount,
};
use crate::markdown::analyze;
use crate::metadata::{PropertyPatch, PropertyTarget};
use crate::note::{NoteSource, RenderedNote, Revision, SaveOutcome};
use crate::ops::{self, RenameReport};
use crate::query::{QueryDelta, QueryRequest, QueryRow, QuerySubscription};
use crate::search::{Hit, search};
use crate::vault::{Diagnostic, EntryKind, TreeEntry, Vault, VaultInfo};
use crate::{Error, Result};

/// Jobs waiting for the writer. Small on purpose: overflow is cheap to recover from.
const QUEUE: usize = 64;
/// After a job arrives, wait this long for more so a burst becomes one pass.
const COALESCE: Duration = Duration::from_millis(120);
/// A burst never delays a pass longer than this.
const MAX_DELAY: Duration = Duration::from_millis(1000);
/// Retry a WAL truncate periodically while the writer has no work queued.
const IDLE_CHECKPOINT_INTERVAL: Duration = Duration::from_secs(30);
const WRITE_RETRIES: u32 = 3;
const DISMISSED_REVIEWS_FILE: &str = "dismissed-reviews.json";
/// Notes flagged as emptied, so the flag is still there after a restart.
const EMPTIED_NOTES_FILE: &str = "emptied-notes.json";

/// Losing this file only loses a warning, so an unreadable one reads as empty.
fn load_emptied(store_dir: &Path) -> BTreeSet<String> {
    fs::read(store_dir.join(EMPTIED_NOTES_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn constructor_path_with_suffix(path: &str, suffix: u32) -> String {
    let (parent, name) = path
        .rsplit_once('/')
        .map_or(("", path), |(parent, name)| (parent, name));
    let (stem, extension) = name
        .rsplit_once('.')
        .map_or((name, ""), |(stem, extension)| (stem, extension));
    let name = if extension.is_empty() {
        format!("{stem} {suffix}")
    } else {
        format!("{stem} {suffix}.{extension}")
    };
    if parent.is_empty() {
        name
    } else {
        format!("{parent}/{name}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum DismissedReviewKind {
    BlockOrphan,
    NoteRelink,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct DismissedReview {
    kind: DismissedReviewKind,
    identity: String,
    candidates: Vec<String>,
}

impl DismissedReview {
    fn new(kind: DismissedReviewKind, identity: String, mut candidates: Vec<String>) -> Self {
        candidates.sort();
        candidates.dedup();
        Self {
            kind,
            identity,
            candidates,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct DismissedReviewsFile {
    #[serde(default)]
    reviews: Vec<DismissedReview>,
}

fn load_dismissed_reviews(path: &Path) -> Result<BTreeSet<DismissedReview>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(source) => {
            return Err(Error::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(Error::UnsafePatch(format!(
            "{} must be a regular file",
            path.display()
        )));
    }
    let bytes = fs::read(path).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let stored: DismissedReviewsFile = serde_json::from_slice(&bytes)
        .map_err(|error| Error::Catalog(format!("invalid {}: {error}", path.display())))?;
    Ok(stored
        .reviews
        .into_iter()
        .map(|review| DismissedReview::new(review.kind, review.identity, review.candidates))
        .collect())
}

#[cfg(windows)]
fn replace_file(source: &Path, destination: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    const MOVEFILE_REPLACE_EXISTING: u32 = 1;
    const MOVEFILE_WRITE_THROUGH: u32 = 8;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(source: *const u16, destination: *const u16, flags: u32) -> i32;
    }

    let source = source
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let destination = destination
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    // Windows rename does not replace an existing destination.
    if unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace_file(source: &Path, destination: &Path) -> std::io::Result<()> {
    fs::rename(source, destination)
}

fn write_dismissed_reviews(path: &Path, reviews: &BTreeSet<DismissedReview>) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| Error::Catalog("dismissal file has no parent directory".into()))?;
    let bytes = serde_json::to_vec_pretty(&DismissedReviewsFile {
        reviews: reviews.iter().cloned().collect(),
    })
    .map_err(|error| Error::Catalog(error.to_string()))?;
    let temporary = parent.join(format!(".dismissed-reviews-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        replace_file(&temporary, path)?;
        #[cfg(unix)]
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if let Err(source) = result {
        let _ = fs::remove_file(&temporary);
        return Err(Error::Io {
            path: path.to_path_buf(),
            source,
        });
    }
    Ok(())
}

fn persist_dismissed_review(
    store_dir: &Path,
    review: DismissedReview,
) -> Result<BTreeSet<DismissedReview>> {
    let path = store_dir.join(DISMISSED_REVIEWS_FILE);
    let lock_path = store_dir.join("dismissed-reviews.lock");
    let metadata = match fs::symlink_metadata(&lock_path) {
        Ok(metadata) => Some(metadata),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(source) => {
            return Err(Error::Io {
                path: lock_path.clone(),
                source,
            });
        }
    };
    if metadata.is_some_and(|metadata| metadata.file_type().is_symlink() || !metadata.is_file()) {
        return Err(Error::UnsafePatch(format!(
            "{} must be a regular file",
            lock_path.display()
        )));
    }
    let lock_file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|source| Error::Io {
            path: lock_path,
            source,
        })?;
    let _lock = crate::lock::lock(lock_file).map_err(|source| Error::Io {
        path: store_dir.join("dismissed-reviews.lock"),
        source,
    })?;
    let mut reviews = load_dismissed_reviews(&path)?;
    reviews.insert(review);
    write_dismissed_reviews(&path, &reviews)?;
    Ok(reviews)
}

fn block_review_dismissal(review: &IdentityReview) -> DismissedReview {
    DismissedReview::new(
        DismissedReviewKind::BlockOrphan,
        review.block_id.clone(),
        review
            .candidates
            .iter()
            .map(|candidate| {
                if candidate
                    .block_id
                    .starts_with(crate::catalog::PROVISIONAL_PREFIX)
                {
                    format!("{}#{}", candidate.path, candidate.content)
                } else {
                    candidate.block_id.clone()
                }
            })
            .collect(),
    )
}

fn note_review_dismissal(review: &NoteIdentityReview) -> DismissedReview {
    DismissedReview::new(
        DismissedReviewKind::NoteRelink,
        review.note_id.clone(),
        review.candidate_paths.clone(),
    )
}

fn property_entity(catalog: &Catalog, path: &str, target: &PropertyTarget) -> Result<String> {
    match target {
        PropertyTarget::File => catalog.ensure_note_identity(path),
        PropertyTarget::Block(id) => Ok(id.clone()),
    }
}

fn is_markdown_path(entity: &str) -> bool {
    Path::new(entity)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PropertyMoveJournal {
    request: crate::metadata::PropertyMoveRequest,
    value: Value,
    destination_hash: Option<String>,
}

fn same_property_move_route(
    left: &crate::metadata::PropertyMoveRequest,
    right: &crate::metadata::PropertyMoveRequest,
) -> bool {
    left.source_path == right.source_path
        && left.source_target == right.source_target
        && left.source_storage == right.source_storage
        && left.destination_path == right.destination_path
        && left.destination_target == right.destination_target
        && left.destination_storage == right.destination_storage
        && left.key.eq_ignore_ascii_case(&right.key)
}

fn property_move_journals(dir: &Path) -> Result<Vec<(PathBuf, PropertyMoveJournal)>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(Error::Io {
                path: dir.to_path_buf(),
                source,
            });
        }
    };
    let mut journals = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| Error::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("property-move-") || !name.ends_with(".json") {
            continue;
        }
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path).map_err(|source| Error::Io {
            path: path.clone(),
            source,
        })?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(Error::UnsafePatch(format!(
                "property move journal {} must be a regular file",
                path.display()
            )));
        }
        let bytes = fs::read(&path).map_err(|source| Error::Io {
            path: path.clone(),
            source,
        })?;
        let journal = serde_json::from_slice(&bytes)
            .map_err(|error| Error::Catalog(format!("invalid property move journal: {error}")))?;
        journals.push((path, journal));
    }
    journals.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(journals)
}

fn write_property_move_journal(dir: &Path, journal: &PropertyMoveJournal) -> Result<PathBuf> {
    match fs::symlink_metadata(dir) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err(Error::UnsafePatch(format!(
                "property move journal folder {} must be a real directory",
                dir.display()
            )));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(dir).map_err(|source| Error::Io {
                path: dir.to_path_buf(),
                source,
            })?;
        }
        Err(source) => {
            return Err(Error::Io {
                path: dir.to_path_buf(),
                source,
            });
        }
    }
    let path = dir.join(format!(
        "property-move-{}.json",
        uuid::Uuid::new_v4().simple()
    ));
    let bytes = serde_json::to_vec(journal).map_err(|error| Error::Catalog(error.to_string()))?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|source| Error::Io {
            path: path.clone(),
            source,
        })?;
    file.write_all(&bytes).map_err(|source| Error::Io {
        path: path.clone(),
        source,
    })?;
    file.sync_all().map_err(|source| Error::Io {
        path: path.clone(),
        source,
    })?;
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        fs::File::open(parent)
            .and_then(|file| file.sync_all())
            .map_err(|source| Error::Io {
                path: parent.to_path_buf(),
                source,
            })?;
    }
    Ok(path)
}

fn remove_property_move_journal(path: &Path) -> Result<()> {
    fs::remove_file(path).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })?;
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        fs::File::open(parent)
            .and_then(|file| file.sync_all())
            .map_err(|source| Error::Io {
                path: parent.to_path_buf(),
                source,
            })?;
    }
    Ok(())
}

fn sorted_heads(heads: &[String]) -> Vec<String> {
    let mut sorted = heads.to_vec();
    sorted.sort();
    sorted
}

fn indexed_property_value(
    shared: &Shared,
    path: &str,
    target: &PropertyTarget,
    key: &str,
    storage: crate::metadata::PropertyStorage,
) -> Result<Option<Value>> {
    let _published = shared.published.read().unwrap();
    let resolved = match target {
        PropertyTarget::File => PropertyTarget::File,
        PropertyTarget::Block(id) => PropertyTarget::Block(shared.catalog.resolve_handle(id)?),
    };
    let reader = shared.reader.lock().unwrap();
    let value = reader.direct_property_value_with_storage(path, &resolved, key, Some(storage))?;
    // The index may still list the handle that has just been minted.
    if value.is_none() && resolved != *target {
        return reader.direct_property_value_with_storage(path, target, key, Some(storage));
    }
    Ok(value)
}

fn property_move_save_outcome(outcome: crate::metadata::PropertyMoveOutcome) -> SaveOutcome {
    match outcome {
        crate::metadata::PropertyMoveOutcome::Saved {
            destination_revision,
            ..
        } => SaveOutcome::Saved {
            revision: destination_revision,
        },
        crate::metadata::PropertyMoveOutcome::Conflict { disk, .. } => {
            SaveOutcome::Conflict { disk }
        }
    }
}

fn saved_view_directory(root: &Path, create: bool) -> Result<PathBuf> {
    for path in [root.join(".notes-app"), root.join(".notes-app/views")] {
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(Error::UnsafePatch(format!(
                    "saved view directory {} must be a real directory",
                    path.display()
                )));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && create => {
                fs::create_dir(&path).map_err(|source| Error::Io {
                    path: path.clone(),
                    source,
                })?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(root.join(".notes-app/views"));
            }
            Err(source) => return Err(Error::Io { path, source }),
        }
    }
    let directory = root.join(".notes-app/views");
    let canonical = directory.canonicalize().map_err(|source| Error::Io {
        path: directory.clone(),
        source,
    })?;
    if !canonical.starts_with(root) {
        return Err(Error::UnsafePatch(
            "saved view directory must stay inside the vault".into(),
        ));
    }
    Ok(canonical)
}

fn write_new_layout(path: &Path, directory: &Path, id: &str, bytes: &[u8]) -> Result<()> {
    write_new_file(path, directory, &format!("layout '{id}'"), bytes)
}

/// Creates a settings file that must not exist yet: written beside its place, then linked
/// into it, so another writer's file is never replaced. `what` names it in errors.
fn write_new_file(path: &Path, directory: &Path, what: &str, bytes: &[u8]) -> Result<()> {
    let temporary = directory.join(format!(
        ".new.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let result = (|| -> Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|source| Error::Io {
                path: temporary.clone(),
                source,
            })?;
        file.write_all(bytes).map_err(|source| Error::Io {
            path: temporary.clone(),
            source,
        })?;
        file.sync_all().map_err(|source| Error::Io {
            path: temporary.clone(),
            source,
        })?;
        fs::hard_link(&temporary, path).map_err(|source| {
            if source.kind() == std::io::ErrorKind::AlreadyExists {
                Error::StalePlan(format!("{what} was created by another writer"))
            } else {
                Error::Io {
                    path: path.to_path_buf(),
                    source,
                }
            }
        })?;
        #[cfg(unix)]
        fs::File::open(directory)
            .and_then(|directory| directory.sync_all())
            .map_err(|source| Error::Io {
                path: directory.to_path_buf(),
                source,
            })?;
        Ok(())
    })();
    let _ = fs::remove_file(&temporary);
    result
}

fn saved_view_hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn saved_view_file(path: &Path) -> Result<Vec<u8>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            Err(Error::UnsafePatch(format!(
                "saved view {} must be a regular file",
                path.display()
            )))
        }
        Ok(_) => fs::read(path).map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        }),
        Err(source) => Err(Error::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Everything the UI is told about the vault. Typed domain events only: no SQL, no
/// query subscriptions.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VaultEvent {
    Opened {
        info: VaultInfo,
        index_rebuilt: Option<String>,
    },
    FileCreated {
        path: String,
    },
    /// Changed on disk by something other than this app.
    FileChanged {
        path: String,
        revision: Revision,
    },
    FileRemoved {
        path: String,
    },
    /// A note that disappeared and reappeared with the same bytes in one pass.
    FileRenamed {
        from: String,
        to: String,
        /// True when the rename was requested through this app. External moves detach
        /// editor sessions and keep their drafts at the old path.
        in_app: bool,
    },
    /// A declared workspace layout changed outside this session and should be re-read.
    LayoutsChanged,
    /// The declared keymap changed outside this session and should be re-read.
    KeymapChanged,
    /// Theme tokens or bindings changed outside this session and should be re-read.
    ThemesChanged,
    /// This app's own save, now indexed.
    NoteSaved {
        path: String,
        revision: Revision,
    },
    /// Exact candidates for block identities lost during external edits or moves.
    IdentityReviewUpdated {
        reviews: Vec<IdentityReview>,
    },
    /// Reports catalog gaps and competing identities discovered while syncing.
    CatalogSyncUpdated {
        state: CatalogSyncState,
    },
    SchemaStatusUpdated {
        statuses: Vec<crate::metadata::SchemaStatus>,
    },
    /// Rows changed for a typed query subscription after a published index pass.
    QueryUpdated {
        delta: Box<QueryDelta>,
    },
    BlockMoveUpdated {
        report: Box<BlockMoveReport>,
    },
    IndexUpdated {
        added: u32,
        changed: u32,
        removed: u32,
        renamed: u32,
        full: bool,
        ms: f64,
    },
    DiagnosticsChanged {
        count: u32,
    },
    IndexFailed {
        message: String,
    },
    /// Another device added to a shared note's update log or changed its materialization
    /// lease, or `collab.json` changed (`config`). Open shared sessions sync (W7).
    CollabChanged {
        entities: Vec<String>,
        config: bool,
    },
}

/// A missing note identity with content-matched relink candidates. No candidate is
/// accepted until the person confirms it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct NoteIdentityReview {
    pub note_id: String,
    pub from_path: String,
    pub candidate_paths: Vec<String>,
}

/// What the file on disk is, compared with the revision a view or editor holds.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum NoteState {
    Unchanged,
    Changed { disk: Revision },
    Missing,
}

/// Where a link goes: a note, and a line if its `#heading` or `#^block` was found.
#[derive(Debug, Clone, Serialize, TS)]
pub struct LinkTarget {
    pub path: String,
    pub line: Option<u32>,
    /// The link named a heading or block that the note does not have.
    pub fragment_missing: bool,
}

enum Job {
    /// The watcher saw something under the root.
    Changed,
    /// This app saved a note; index that version.
    Saved,
    Reconcile,
    Rebuild,
    /// A caller waits for all touched paths observed before this queue position to publish.
    Barrier(mpsc::Sender<std::result::Result<(), String>>),
    /// Hold the index connection's SQLite writer lock while a note write runs.
    WriterLock(WriterLockRequest),
    /// Recover a journaled move, then sweep indexed leftovers when ready.
    BlockMoveSweep(String),
    Stop,
}

struct WriterLockRequest {
    acquired: mpsc::Sender<std::result::Result<(), String>>,
    release: mpsc::Receiver<()>,
}

struct WriterLockGuard(mpsc::Sender<()>);

impl Drop for WriterLockGuard {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

/// Where a session publishes its events: the abstraction the session depends on instead
/// of any one receiver. The Tauri host's channel, the CLI and tests are implementations;
/// any `Fn(Vec<VaultEvent>)` closure is one already, so callers can pass a closure.
pub trait EventSink: Send + Sync {
    fn publish(&self, events: Vec<VaultEvent>);
}

impl<F> EventSink for F
where
    F: Fn(Vec<VaultEvent>) + Send + Sync,
{
    fn publish(&self, events: Vec<VaultEvent>) {
        self(events)
    }
}

type Sink = Arc<dyn EventSink>;

fn attach_hydration_notifier(
    vault: &Vault,
    sink: &Sink,
    active_downloads: &Arc<Mutex<HashSet<String>>>,
) {
    let sink = sink.clone();
    let active_downloads = active_downloads.clone();
    vault.set_diagnostic_notifier(Arc::new(move |path, active| {
        let mut paths = active_downloads.lock().unwrap();
        if active {
            paths.insert(path);
        } else {
            paths.remove(&path);
        }
        let count = paths.len() as u32;
        drop(paths);
        sink.publish(vec![VaultEvent::DiagnosticsChanged { count }]);
    }));
}

enum SessionWatcher {
    Recommended(notify::RecommendedWatcher),
    Poll(notify::PollWatcher),
}

impl SessionWatcher {
    fn watch(&mut self, path: &Path, mode: RecursiveMode) -> notify::Result<()> {
        match self {
            Self::Recommended(watcher) => watcher.watch(path, mode),
            Self::Poll(watcher) => watcher.watch(path, mode),
        }
    }
}

struct Shared {
    root: PathBuf,
    catalog: Arc<Catalog>,
    vault: RwLock<Arc<Vault>>,
    active_downloads: Arc<Mutex<HashSet<String>>>,
    /// Saves this app made that the index has not reported yet: path -> hash written.
    pending_saves: Mutex<HashMap<String, String>>,
    /// Orphaned durable block IDs awaiting an explicit relink or dismissal.
    identity_reviews: Mutex<HashMap<String, IdentityReview>>,
    /// Candidate sets the person dismissed, kept outside the synced vault.
    dismissed_reviews: Mutex<BTreeSet<DismissedReview>>,
    emptied: Mutex<BTreeSet<String>>,
    catalog_sync_state: Mutex<CatalogSyncState>,
    schema_status: Mutex<Vec<crate::metadata::SchemaStatus>>,
    /// Serializes app-originated file writes before they are sent to the index queue.
    save_lock: Mutex<()>,
    /// Set when events may have been missed; the next pass reconciles everything.
    needs_reconcile: AtomicBool,
    /// Queries stay responsive during a write pass and temporarily mark cached values
    /// unavailable until the new index revision is published.
    index_building: AtomicBool,
    #[cfg(test)]
    index_pass_gate: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
    #[cfg(test)]
    writer_lock_requests: AtomicUsize,
    #[cfg(test)]
    index_barrier_requests: AtomicUsize,
    diagnostic_count: Mutex<usize>,
    hydration_diagnostics: Mutex<Vec<Diagnostic>>,
    reader: Mutex<IndexReader>,
    sink: Sink,
    /// Where rename journals live: beside the index, outside the vault.
    journal_dir: PathBuf,
    /// Moves this app made that the next pass reports as renames, whatever the index's
    /// content-hash matching makes of them (a moved note whose links were rewritten has
    /// a new hash).
    pending_renames: Mutex<Vec<(String, String)>>,
    /// New paths of renamed notes whose own links the app rewrote as it moved them. The
    /// index pass sees only a rename there, so these are reported as changed as well.
    moved_rewrites: Mutex<HashSet<String>>,
    /// Vault-relative paths the watcher or the app reported since the last pass. A pass
    /// that is not a full reconciliation hashes only these and notes whose size or
    /// modification time changed.
    touched: Mutex<HashSet<String>>,
    /// Serializes watcher-observed events with an index barrier's queue position.
    watcher_gate: Mutex<()>,
    /// Held for reading by queries that combine the index with the vault snapshot, and
    /// for writing while a pass publishes a new index with its snapshot.
    published: RwLock<()>,
    /// What the last pass did, for measurement.
    last_report: Mutex<Option<SyncReport>>,
    /// Most recent reports, including the later result of each background referrer sweep.
    block_move_reports: MoveReports,
    /// Query subscriptions are evaluated against each newly published index revision.
    query_subscriptions: QuerySubscriptions,
    /// Warnings about where the index lives and about `sync.json`, recomputed when
    /// `sync.json` changes (D68).
    storage_diagnostics: RwLock<Vec<Diagnostic>>,
    /// Conflict-copy patterns: the shipped defaults as adjusted by `sync.json` (D61).
    conflict_patterns: RwLock<Vec<crate::vault::ConflictPattern>>,
    /// Where this session's stores live, and what names them (D67).
    storage: StoragePaths,
    /// A problem with `.notes-app/vault.json`, reported for the whole session.
    identity_diagnostic: Option<Diagnostic>,
    /// Opened read-only (D66): no persistent writer thread, and every change is refused.
    /// An in-process updater keeps the in-memory index current (D69).
    read_only: bool,
    /// Held for a whole resume or sweep of a move journal. The journal is read, changed and
    /// rewritten across several steps, so the background retry and a `blockMoveResume`
    /// must not interleave. Taken before `save_lock`, never while holding it.
    move_gate: Mutex<()>,
}

#[derive(Clone)]

struct IndexBuildGuard<'a>(&'a AtomicBool);

impl<'a> IndexBuildGuard<'a> {
    fn begin(state: &'a AtomicBool) -> Self {
        state.store(true, Ordering::SeqCst);
        Self(state)
    }
}

impl Drop for IndexBuildGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub struct VaultSession {
    shared: Arc<Shared>,
    jobs: SyncSender<Job>,
    worker: Option<JoinHandle<()>>,
    watcher: Mutex<Option<SessionWatcher>>,
    pub opened: SyncReport,
    /// A rename that was interrupted last time and finished while opening.
    pub recovered: Option<RenameReport>,
    /// Block moves replayed during open, including moves that still need a retry.
    pub recovered_block_moves: Vec<BlockMoveReport>,
    /// One live parse per open editor session, by the session's key (REQ-EDT-10). Memory only.
    live: Mutex<HashMap<String, LiveSession>>,
}

struct LiveSession {
    path: String,
    note_key: String,
    doc: crate::live::LiveDoc,
    base_source: String,
    /// Created only after an explicit W7 bind; ordinary editor sessions stay local.
    collab: Option<crate::collab::YrsSessionBinding>,
    /// The note's logs and lease, once `collab_open` shared it.
    collab_link: Option<crate::collab::CollabLink>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PropertyPatchOutcome {
    Saved { revision: Revision },
    Conflict { disk: Revision },
    ConfirmationRequired { existing: Value },
}

struct QueryCancellationWatchdog {
    finished: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for QueryCancellationWatchdog {
    fn drop(&mut self) {
        self.finished.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn run_query_with_cancellation<T, F>(
    reader: &crate::index::IndexReader,
    cancelled: Arc<F>,
    query: impl FnOnce() -> Result<T>,
) -> Result<T>
where
    F: Fn() -> bool + Send + Sync + 'static,
{
    let interrupt = reader.interrupt_handle();
    let finished = Arc::new(AtomicBool::new(false));
    let watcher_finished = Arc::clone(&finished);
    let watcher_cancelled = Arc::clone(&cancelled);
    let worker = std::thread::Builder::new()
        .name("extension-query-cancellation".into())
        .spawn(move || {
            while !watcher_finished.load(Ordering::SeqCst) {
                if watcher_cancelled() {
                    interrupt.interrupt();
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        })
        .map_err(|error| {
            Error::InvalidQuery(format!(
                "could not start query cancellation watcher: {error}"
            ))
        })?;
    let watcher = QueryCancellationWatchdog {
        finished,
        worker: Some(worker),
    };
    let result = query();
    drop(watcher);
    if cancelled() {
        Err(Error::InvalidQuery("saved view query was cancelled".into()))
    } else {
        result
    }
}

/// Where a session keeps its device-local state, outside the vault.
#[derive(Debug, Clone, Default)]
pub struct SessionStorage {
    /// The device-local data folder. Each vault's stores (index, drafts, device ID and
    /// counters, rewrite journal) live in `vaults/<vault_id>/` inside it (D67).
    pub data_dir: PathBuf,
    /// The folder holding `sync.json`; the data folder when not set.
    pub settings_dir: Option<PathBuf>,
    /// The person's answer when this folder carries a vault ID seen at another path.
    pub duplicate: Option<crate::identity::DuplicateChoice>,
    /// Open read-only, with an in-memory index and no writes at all (D66).
    pub read_only: bool,
}

pub use crate::drafts::note_has_unsaved_draft;
pub use concepts::{ConceptCheck, ConceptQuery, ExistingConcept, NewConcept, SchemeOption};
pub use definitions::*;

/// In a vault's store folder.
const INDEX_FILE: &str = "index.sqlite";
const JOURNAL_DIR: &str = "journal";

#[derive(Debug, Clone)]
struct StoragePaths {
    data_dir: PathBuf,
    settings_dir: PathBuf,
    /// The vault's store folder; none when read-only.
    store_dir: Option<PathBuf>,
    key: String,
}

/// The index folder for a vault: created, never inside the vault, and never on a network
/// drive, because SQLite WAL needs shared memory on one host (D65).
fn checked_index_dir(index_dir: &Path, vault_root: &Path) -> Result<PathBuf> {
    // Refused before anything is created: no folder appears inside the vault.
    if index_dir
        .ancestors()
        .find_map(|dir| dir.canonicalize().ok())
        .is_some_and(|existing| existing.starts_with(vault_root))
    {
        return Err(Error::IndexInsideVault(index_dir.to_path_buf()));
    }
    crate::storage::refuse_network_before_creating(index_dir)?;
    std::fs::create_dir_all(index_dir).map_err(|source| Error::Io {
        path: index_dir.to_path_buf(),
        source,
    })?;
    let dir = index_dir.canonicalize().map_err(|source| Error::Io {
        path: index_dir.to_path_buf(),
        source,
    })?;
    if dir.starts_with(vault_root) {
        return Err(Error::IndexInsideVault(dir));
    }
    if crate::storage::filesystem_kind(&dir) == crate::storage::FilesystemKind::Network {
        return Err(Error::IndexOnNetworkDrive(dir));
    }
    Ok(dir)
}

/// Warnings about the index folder and `sync.json`, from the settings as loaded.
fn settings_diagnostics(
    index_dir: &Path,
    settings_dir: &Path,
    settings: &crate::storage::SyncSettings,
) -> Vec<Diagnostic> {
    let mut out = index_sync_root_diagnostic(
        index_dir,
        crate::storage::sync_root_for(index_dir, &settings.sync_roots),
    )
    .into_iter()
    .collect::<Vec<_>>();
    if !settings.problems.is_empty() {
        out.push(Diagnostic {
            path: settings_dir
                .join(crate::storage::SYNC_SETTINGS_FILE)
                .display()
                .to_string(),
            kind: crate::vault::DiagnosticKind::InvalidSyncSettings,
            message: format!(
                "sync.json is ignored and the defaults apply until it is fixed: {}",
                settings.problems.join(" ")
            ),
        });
    }
    out
}

/// Cloud roots that hold the vault, for the layered-sync check.
fn detected_cloud_sync_roots(vault_root: &Path) -> Vec<PathBuf> {
    crate::storage::cloud_root_for(vault_root)
        .into_iter()
        .collect()
}

fn layered_sync_diagnostic(vault_root: &Path, cloud_roots: &[PathBuf]) -> Option<Diagnostic> {
    let root = vault_root.canonicalize().ok()?;
    let cloud_root = cloud_roots
        .iter()
        .filter_map(|cloud| cloud.canonicalize().ok())
        .find(|cloud| root.starts_with(cloud))?;
    let marker = root
        .ancestors()
        .take_while(|ancestor| ancestor.starts_with(&cloud_root))
        .find(|ancestor| ancestor.join(".stfolder").is_dir())?;
    Some(Diagnostic {
        path: marker
            .strip_prefix(&root)
            .ok()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| marker.display().to_string()),
        kind: crate::vault::DiagnosticKind::LayeredSync,
        message: format!(
            "This vault is under cloud sync root {} and also under Syncthing marker {}. Eviction can be propagated as a deletion by the other sync engine.",
            cloud_root.display(),
            marker.display()
        ),
    })
}

fn index_sync_root_diagnostic(
    index_dir: &Path,
    hit: Option<crate::storage::SyncRootHit>,
) -> Option<Diagnostic> {
    let hit = hit?;
    Some(Diagnostic {
        path: index_dir.display().to_string(),
        kind: crate::vault::DiagnosticKind::IndexInSyncRoot,
        message: format!(
            "The SQLite index and draft store are inside {}, detected as sync-managed ({}). Move them outside synced folders to avoid database and WAL sync conflicts.",
            hit.root.display(),
            hit.reason
        ),
    })
}

/// A watched path as a vault-relative path with `/` separators.
fn relative(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
    Some(parts?.join("/"))
}

fn is_layout_path(path: &str) -> bool {
    path == ".notes-app/layouts" || path.starts_with(".notes-app/layouts/")
}

fn is_keymap_path(path: &str) -> bool {
    path == ".notes-app/keymap.json"
}

fn is_theme_path(path: &str) -> bool {
    path == ".notes-app/themes"
        || path.starts_with(".notes-app/themes/")
        || path == crate::looks::LOOKS_PATH
}

fn note_identity_snapshots(
    catalog: &Catalog,
    vault: &Vault,
    moved_prefix: Option<&str>,
) -> HashMap<String, crate::metadata::BlockIdentitySnapshot> {
    let prefix = moved_prefix.map(|path| format!("{path}/"));
    let mut snapshots = HashMap::new();
    for entry in vault.notes() {
        if moved_prefix.is_some_and(|path| {
            entry.path != path
                && !prefix
                    .as_ref()
                    .is_some_and(|prefix| entry.path.starts_with(prefix))
        }) {
            continue;
        }
        let Ok(file) = vault.read_note(&entry.path) else {
            continue;
        };
        let Some(source) = file.text() else {
            continue;
        };
        snapshots.insert(
            entry.path.clone(),
            crate::metadata::snapshot_block_identities(catalog, &entry.path, source),
        );
    }
    snapshots
}

fn preserve_moved_note_ids(
    root: &Path,
    catalog: &Catalog,
    snapshots: HashMap<String, crate::metadata::BlockIdentitySnapshot>,
    moved: &[(String, String)],
    rewritten: &[String],
) -> Result<()> {
    catalog.refresh()?;
    let vault = Vault::open(root)?;
    for (from, to) in moved {
        // A pair that is a folder carries the notes listed in it (REQ-WRK-60).
        if root.join(to).is_dir() {
            catalog.move_note_folder(from, to)?;
        }
        if catalog.note_identity_for_path(from).is_some() {
            catalog.transition_note_identity(from, to)?;
            if let Ok(file) = vault.read_note(to) {
                catalog.update_note_identity_hash(to, &file.revision.hash)?;
            }
        }
    }
    // Block identities follow both the moved notes and the notes whose links were rewritten.
    let in_place = rewritten
        .iter()
        .filter(|path| !moved.iter().any(|(_, to)| to == *path))
        .map(|path| (path, path));
    for (from, to) in moved.iter().map(|(a, b)| (a, b)).chain(in_place) {
        let Some(snapshot) = snapshots.get(from) else {
            continue;
        };
        // Read from disk: `to` may be in `.trash`, which the vault does not list. A snapshot
        // exists only if the file was readable just before the move.
        let Ok(source) = fs::read_to_string(root.join(to)) else {
            continue;
        };
        crate::metadata::preserve_moved_note_identities(catalog, snapshot, to, &source)?;
    }
    Ok(())
}

/// The identity half of a rename the app stopped before finishing. A note's text before
/// the move is in the journal if the rename rewrote it, and unchanged at its new path if not.
fn complete_recovered_rename(
    root: &Path,
    journal_dir: &Path,
    catalog: &Catalog,
    report: &RenameReport,
) -> Result<()> {
    let mut snapshots = report
        .moved
        .iter()
        .filter_map(|(from, to)| {
            let source = fs::read_to_string(root.join(to)).ok()?;
            let snapshot = crate::metadata::snapshot_block_identities(catalog, from, &source);
            Some((from.clone(), snapshot))
        })
        .collect::<HashMap<_, _>>();
    for (path, before) in ops::pending_rewrites(journal_dir) {
        let snapshot = crate::metadata::snapshot_block_identities(catalog, &path, &before);
        snapshots.insert(path, snapshot);
    }
    preserve_moved_note_ids(root, catalog, snapshots, &report.moved, &report.rewritten)
}

fn is_hidden_below(root: &Path, path: &Path) -> bool {
    let Some(rel) = path.strip_prefix(root).ok() else {
        return false;
    };
    let parts = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    if parts.first().is_some_and(|part| part == ".notes-app")
        && parts.get(1).is_some_and(|part| {
            matches!(
                part.as_str(),
                "schemas"
                    | "catalog"
                    | "rules"
                    | "themes"
                    | "views"
                    | "layouts"
                    | "migrations"
                    | "contexts"
                    | "materializations"
                    | "yrs"
            )
        })
        || (parts.first().is_some_and(|part| part == ".notes-app")
            && parts.get(1).is_some_and(|part| {
                matches!(
                    part.as_str(),
                    "predicates.json" | "tasks.json" | "vault.json" | "keymap.json" | "collab.json"
                )
            }))
    {
        // Watched app data, but a hidden name below it (a temporary save file) is not.
        return parts[2..].iter().any(|part| part.starts_with('.'));
    }
    parts.iter().any(|part| part.starts_with('.'))
}

/// The shared notes whose logs or markers these paths touch, and whether `collab.json`
/// is among them (W7). `None` when no path is collaboration data.
fn collab_paths(paths: &[String]) -> Option<(Vec<String>, bool)> {
    let mut entities = BTreeSet::new();
    let mut config = false;
    for path in paths {
        if path == crate::collab::COLLAB_CONFIG_PATH {
            config = true;
            continue;
        }
        let name = path
            .strip_prefix(".notes-app/yrs/")
            .and_then(|rest| rest.split('/').next())
            .or_else(|| {
                path.strip_prefix(".notes-app/materializations/")
                    .and_then(|rest| rest.strip_suffix(".json"))
                    .filter(|rest| !rest.contains('/'))
            });
        if let Some(entity) = name.and_then(crate::collab::decode_component) {
            entities.insert(entity);
        }
    }
    (config || !entities.is_empty()).then(|| (entities.into_iter().collect(), config))
}

fn is_rule_vocabulary_path(path: &str) -> bool {
    matches!(
        path,
        ".notes-app/predicates.json" | ".notes-app/rules" | ".notes-app/schemas"
    ) || path
        .strip_prefix(".notes-app/rules/")
        .is_some_and(|path| path.ends_with(".toml"))
        || path
            .strip_prefix(".notes-app/schemas/")
            .is_some_and(|path| path.ends_with(".schema.json"))
}

impl Shared {
    fn refresh_dismissed_reviews(&self) -> Result<bool> {
        let Some(store_dir) = self.storage.store_dir.as_deref() else {
            return Ok(false);
        };
        let mut current = self.dismissed_reviews.lock().unwrap();
        let loaded = load_dismissed_reviews(&store_dir.join(DISMISSED_REVIEWS_FILE))?;
        if *current == loaded {
            Ok(false)
        } else {
            *current = loaded;
            Ok(true)
        }
    }

    /// The IDs that carry something a person would miss: an app value or a canvas card
    /// (REQ-IDN-14).
    fn carrying_ids(&self) -> HashSet<String> {
        let values = self
            .catalog
            .all_app_properties()
            .into_iter()
            .filter(|entry| entry.state.present || entry.state.conflicted)
            .map(|entry| entry.entity);
        let cards = crate::views::SavedViewRegistry::load(&self.root)
            .views
            .into_iter()
            .flat_map(|view| view.canvas.nodes)
            .filter_map(|node| node.canonical_id);
        values
            .chain(cards)
            .filter_map(|id| self.catalog.resolve_identity(&id).ok())
            .collect()
    }

    fn identity_reviews(&self) -> Vec<IdentityReview> {
        let dismissed = self.dismissed_reviews.lock().unwrap().clone();
        let mut reviews = self
            .identity_reviews
            .lock()
            .unwrap()
            .values()
            .filter(|review| !dismissed.contains(&block_review_dismissal(review)))
            .cloned()
            .collect::<Vec<_>>();
        if !reviews.is_empty() {
            let carrying = self.carrying_ids();
            reviews.retain(|review| {
                self.catalog
                    .resolve_identity(&review.block_id)
                    .is_ok_and(|id| carrying.contains(&id))
            });
        }
        reviews.sort_by(|a, b| {
            a.from_path
                .cmp(&b.from_path)
                .then_with(|| a.block_id.cmp(&b.block_id))
        });
        reviews
    }

    fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut out = self.vault.read().unwrap().diagnostics();
        out.extend(
            self.active_downloads
                .lock()
                .unwrap()
                .iter()
                .map(|path| Diagnostic {
                    path: path.clone(),
                    kind: crate::vault::DiagnosticKind::Downloading,
                    message: "Downloading this note from its sync provider.".into(),
                }),
        );
        out.extend(self.hydration_diagnostics.lock().unwrap().iter().cloned());
        out.extend(self.storage_diagnostics.read().unwrap().iter().cloned());
        out.extend(self.identity_diagnostic.iter().cloned());
        match property_move_journals(&self.journal_dir) {
            Ok(journals) => {
                for (_, journal) in journals {
                    out.push(Diagnostic {
                        path: journal.request.destination_path.clone(),
                        kind: crate::vault::DiagnosticKind::PropertyMoveInterrupted,
                        message: format!(
                            "The move of '{}' is unfinished. Any saved destination and the source are preserved; retry the move to finish it.",
                            journal.request.key
                        ),
                    });
                }
            }
            Err(error) => out.push(Diagnostic {
                path: ".notes-app/property-moves".into(),
                kind: crate::vault::DiagnosticKind::UnreadableFile,
                message: format!("Could not read a property move journal: {error}"),
            }),
        }
        let vault_snapshot = self.vault.read().unwrap().clone();
        let candidates = vault_snapshot.conflict_candidates().to_vec();
        let reader = self.reader.lock().unwrap();
        match reader.diagnostics() {
            Ok(more) => out.extend(more),
            Err(e) => out.push(Diagnostic {
                path: String::new(),
                kind: crate::vault::DiagnosticKind::UnreadableFile,
                message: format!("Could not read diagnostics from the index: {e}"),
            }),
        }
        // A same-size conflict-copy name is reported only when the indexed contents differ.
        for candidate in &candidates {
            let copy = reader.indexed_hash(&candidate.copy).ok().flatten();
            let original = reader.indexed_hash(&candidate.original).ok().flatten();
            if let (Some(copy), Some(original)) = (copy, original)
                && copy != original
            {
                out.push(Vault::conflict_copy_diagnostic(candidate));
            }
        }
        drop(reader);
        let derivation_registry = crate::derivations::DerivationRegistry::load(&self.root);
        let visual_registry = crate::rules::RuleRegistry::load(&self.root);
        let known_rule_properties = self
            .reader
            .lock()
            .unwrap()
            .known_rule_properties(&vault_snapshot, &derivation_registry)
            .ok()
            .flatten();
        let mut rule_issues = BTreeMap::<String, Vec<String>>::new();
        for issue in derivation_registry.diagnostics.iter().cloned().chain(
            known_rule_properties
                .as_ref()
                .into_iter()
                .flat_map(|known| derivation_registry.unknown_property_diagnostics(known)),
        ) {
            let path = issue.path.unwrap_or_else(|| ".notes-app/rules".to_string());
            let message = match issue.line {
                Some(line) => format!("Line {line}: {}", issue.message),
                None => issue.message,
            };
            rule_issues.entry(path).or_default().push(message);
        }
        // Styles, derivations, and morphs share files; duplicate file-level diagnostics are listed once.
        for issue in visual_registry
            .diagnostics
            .iter()
            .cloned()
            .chain(
                known_rule_properties
                    .as_ref()
                    .into_iter()
                    .flat_map(|known| visual_registry.unknown_property_diagnostics(known)),
            )
            .chain(
                known_rule_properties
                    .as_ref()
                    .into_iter()
                    .flat_map(|known| {
                        crate::rules::unknown_morph_property_diagnostics(&self.root, known)
                    }),
            )
        {
            let path = issue
                .path
                .unwrap_or_else(|| crate::rules::RULES_DIR.to_string());
            let message = match issue.line {
                Some(line) => format!("Line {line}: {}", issue.message),
                None => issue.message,
            };
            let messages = rule_issues.entry(path).or_default();
            if !messages.contains(&message) {
                messages.push(message);
            }
        }
        for (path, messages) in rule_issues {
            out.push(Diagnostic {
                path,
                kind: crate::vault::DiagnosticKind::RuleCompileError,
                message: messages.join("\n"),
            });
        }
        for path in self.emptied.lock().unwrap().iter() {
            out.push(Diagnostic {
                path: path.clone(),
                kind: crate::vault::DiagnosticKind::NoteEmptied,
                message: "This note had text and was emptied outside the app. If that was not intended, restore it from your sync service or a backup.".into(),
            });
        }
        let vault = self.vault.read().unwrap();
        let app_properties = self.catalog.all_app_properties();
        for identity in self.catalog.note_identity_records() {
            if (identity.orphaned || vault.confirms_note_gone(&identity.path))
                && app_properties.iter().any(|entry| {
                    entry.entity == identity.id
                        && (entry.state.value.is_some() || entry.state.conflicted)
                })
            {
                out.push(Diagnostic {
                    path: identity.path,
                    kind: crate::vault::DiagnosticKind::OrphanedNoteProperties,
                    message: "This note moved or was removed outside the app. Its app properties are preserved; review and confirm a matching note to relink them.".into(),
                });
            }
        }
        let mut seen = HashSet::new();
        out.retain(|d| seen.insert((d.path.clone(), d.kind)));
        out
    }

    /// Flags notes a pass found emptied by someone else, and drops the flag once a note
    /// has text again or is gone (REQ-STO-15).
    fn flag_emptied(&self, report: &SyncReport, vault: &Vault) {
        let mut emptied = self.emptied.lock().unwrap();
        let before = emptied.clone();
        emptied.retain(|path| vault.read_note(path).is_ok_and(|file| file.revision.size == 0));
        let pending = self.pending_saves.lock().unwrap();
        for path in &report.emptied {
            let own_save = report
                .changed
                .iter()
                .any(|(changed, revision)| changed == path && pending.get(path) == Some(&revision.hash));
            if !own_save {
                emptied.insert(path.clone());
            }
        }
        if *emptied != before
            && let Some(store_dir) = &self.storage.store_dir
            && let Ok(bytes) = serde_json::to_vec(&*emptied)
        {
            let _ = fs::write(store_dir.join(EMPTIED_NOTES_FILE), bytes);
        }
    }

    /// Reads `sync.json` again after it changed (D68). The next pass rescans with the new
    /// patterns and reports the new warnings; the index folder takes effect on next open.
    fn reload_settings(&self) {
        let settings = crate::storage::SyncSettings::load(&self.storage.settings_dir);
        *self.storage_diagnostics.write().unwrap() = settings_diagnostics(
            &self.storage.data_dir,
            &self.storage.settings_dir,
            &settings,
        );
        *self.conflict_patterns.write().unwrap() = settings.conflict_patterns;
    }

    /// One writer pass: re-walk, sync (or rebuild), swap the snapshot, emit events.
    fn pass(&self, index: &mut Index, rebuild: bool) -> Result<()> {
        let full = self.needs_reconcile.swap(false, Ordering::SeqCst) || rebuild;
        let started = Instant::now();
        let patterns = self.conflict_patterns.read().unwrap().clone();
        let new = match Vault::open_with_conflict_patterns(&self.root, &patterns) {
            Ok(vault) => {
                attach_hydration_notifier(&vault, &self.sink, &self.active_downloads);
                if let Some(warning) =
                    layered_sync_diagnostic(&self.root, &detected_cloud_sync_roots(&self.root))
                {
                    vault.record_diagnostic(&warning.path, warning.kind, warning.message);
                }
                Arc::new(vault)
            }
            Err(e) => {
                self.sink.publish(vec![VaultEvent::IndexFailed {
                    message: e.to_string(),
                }]);
                return Err(e);
            }
        };
        let touched = std::mem::take(&mut *self.touched.lock().unwrap());
        let scope = if full {
            SyncScope::Full
        } else {
            SyncScope::Changed(&touched)
        };
        let mut attempt = 0;
        let mut old = None;
        // D69: the in-memory index uses SQLite's shared cache, where a read that meets the
        // updater's write fails at once with SQLITE_LOCKED (a busy timeout does not
        // apply). So readers wait instead: the updater holds the publish lock and the
        // reader for the whole write, taken in the order readers take them.
        let mut memory_gate = self
            .read_only
            .then(|| (self.published.write().unwrap(), self.reader.lock().unwrap()));
        let report = loop {
            // The index commit and the vault snapshot swap happen together, under the
            // write side of `published`: a reader holding the read side sees both before
            // or both after, never the new index with the old file list.
            let r = if rebuild {
                index.prepare_rebuild_with_catalog(&new, &self.catalog)
            } else {
                index.prepare_sync_with_catalog(&new, scope, &self.catalog)
            }
            .and_then(|pending| {
                let _publish = memory_gate
                    .is_none()
                    .then(|| self.published.write().unwrap());
                let report = pending.commit()?;
                old = Some(std::mem::replace(
                    &mut *self.vault.write().unwrap(),
                    new.clone(),
                ));
                Ok(report)
            });
            match r {
                Err(Error::Index(e)) if Error::is_busy(&e) && attempt < WRITE_RETRIES => {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(100 * attempt as u64));
                }
                Err(e) => {
                    drop(memory_gate.take());
                    // Try again from scratch on the next pass.
                    self.needs_reconcile.store(true, Ordering::SeqCst);
                    *self.hydration_diagnostics.lock().unwrap() = new
                        .diagnostics()
                        .into_iter()
                        .filter(|diagnostic| {
                            matches!(
                                diagnostic.kind,
                                crate::vault::DiagnosticKind::FileUnavailable
                                    | crate::vault::DiagnosticKind::HydrationTimeout
                            )
                        })
                        .collect();
                    let count = self.diagnostics().len();
                    *self.diagnostic_count.lock().unwrap() = count;
                    self.sink.publish(vec![
                        VaultEvent::IndexFailed {
                            message: e.to_string(),
                        },
                        VaultEvent::DiagnosticsChanged {
                            count: count as u32,
                        },
                    ]);
                    return Err(e);
                }
                Ok(r) => break r,
            }
        };
        drop(memory_gate);
        self.hydration_diagnostics.lock().unwrap().clear();
        *self.last_report.lock().unwrap() = Some(report.clone());
        self.flag_emptied(&report, &new);
        let mut identity_reviews_changed = self.refresh_dismissed_reviews()?;
        if !report.identity_reviews.is_empty() {
            let mut reviews = self.identity_reviews.lock().unwrap();
            for review in &report.identity_reviews {
                if reviews
                    .insert(review.block_id.clone(), review.clone())
                    .as_ref()
                    != Some(review)
                {
                    identity_reviews_changed = true;
                }
            }
        }
        {
            let reader = self.reader.lock().unwrap();
            let mut reviews = self.identity_reviews.lock().unwrap();
            let resolved = reviews
                .keys()
                .filter(|block_id| reader.contains_block_id(block_id).unwrap_or(false))
                .cloned()
                .collect::<Vec<_>>();
            for block_id in resolved {
                reviews.remove(&block_id);
                identity_reviews_changed = true;
            }
        }
        let catalog_sync_state = self.catalog.sync_state();
        let catalog_state_changed = {
            let mut current = self.catalog_sync_state.lock().unwrap();
            if *current == catalog_sync_state {
                false
            } else {
                *current = catalog_sync_state.clone();
                true
            }
        };
        let Some(old) = old else {
            return Ok(());
        };

        let mut events = Vec::new();
        let old_paths: HashSet<&str> = old.entries().iter().map(|e| e.path.as_str()).collect();
        let new_paths: HashSet<&str> = new.entries().iter().map(|e| e.path.as_str()).collect();
        // An in-app rename this pass's walk has not seen yet (it started before the rename)
        // stays pending for the next pass, so it is still reported as in-app there and the
        // open note follows it instead of showing it as moved outside the app.
        let (pending_renames, unseen): (Vec<_>, Vec<_>) =
            std::mem::take(&mut *self.pending_renames.lock().unwrap())
                .into_iter()
                .partition(|(_, to)| new_paths.contains(to.as_str()));
        self.pending_renames.lock().unwrap().extend(unseen);
        let in_app_renames = pending_renames.iter().cloned().collect::<HashSet<_>>();
        let mut renamed = report.renamed.clone();
        for (from, to) in pending_renames {
            let done = old_paths.contains(from.as_str())
                && !new_paths.contains(from.as_str())
                && new_paths.contains(to.as_str());
            if done && !renamed.iter().any(|(f, t)| *f == from && *t == to) {
                renamed.push((from, to));
            }
        }
        let rename_from: HashSet<&str> = renamed.iter().map(|(f, _)| f.as_str()).collect();
        let rename_to: HashSet<&str> = renamed.iter().map(|(_, t)| t.as_str()).collect();
        for p in new.entries().iter().map(|e| e.path.as_str()) {
            if !old_paths.contains(p) && !rename_to.contains(p) {
                events.push(VaultEvent::FileCreated {
                    path: p.to_string(),
                });
            }
        }
        for p in old.entries().iter().map(|e| e.path.as_str()) {
            if !new_paths.contains(p) && !rename_from.contains(p) {
                events.push(VaultEvent::FileRemoved {
                    path: p.to_string(),
                });
            }
        }
        for (from, to) in &renamed {
            events.push(VaultEvent::FileRenamed {
                from: from.clone(),
                to: to.clone(),
                in_app: in_app_renames.contains(&(from.clone(), to.clone())),
            });
        }
        // After the renames, so an open note has followed to its new path by then.
        for (from, to) in &renamed {
            if in_app_renames.contains(&(from.clone(), to.clone()))
                && self.moved_rewrites.lock().unwrap().remove(to)
                && !report.changed.iter().any(|(path, _)| path == to)
                && let Ok(file) = new.read_note(to)
            {
                events.push(VaultEvent::FileChanged {
                    path: to.clone(),
                    revision: file.revision,
                });
            }
        }
        {
            let mut pending = self.pending_saves.lock().unwrap();
            for (path, revision) in &report.changed {
                if pending.get(path) == Some(&revision.hash) {
                    pending.remove(path);
                    events.push(VaultEvent::NoteSaved {
                        path: path.clone(),
                        revision: revision.clone(),
                    });
                } else {
                    events.push(VaultEvent::FileChanged {
                        path: path.clone(),
                        revision: revision.clone(),
                    });
                }
            }
        }
        if identity_reviews_changed {
            events.push(VaultEvent::IdentityReviewUpdated {
                reviews: self.identity_reviews(),
            });
        }
        if catalog_state_changed {
            events.push(VaultEvent::CatalogSyncUpdated {
                state: catalog_sync_state,
            });
        }
        let schema_status = crate::metadata::schema_statuses(new.root(), &self.catalog)?;
        let schema_status_changed = {
            let mut previous = self.schema_status.lock().unwrap();
            if *previous == schema_status {
                false
            } else {
                *previous = schema_status.clone();
                true
            }
        };
        if schema_status_changed {
            events.push(VaultEvent::SchemaStatusUpdated {
                statuses: schema_status,
            });
        }
        if !report.is_empty() || full {
            events.push(VaultEvent::IndexUpdated {
                added: report.added.len() as u32,
                changed: report.changed.len() as u32,
                removed: report.removed.len() as u32,
                renamed: report.renamed.len() as u32,
                full,
                ms: started.elapsed().as_secs_f64() * 1000.0,
            });
        }
        let count = self.diagnostics().len();
        let mut last = self.diagnostic_count.lock().unwrap();
        if *last != count {
            *last = count;
            events.push(VaultEvent::DiagnosticsChanged {
                count: count as u32,
            });
        }
        drop(last);
        if !events.is_empty() {
            self.sink.publish(events);
        }
        Ok(())
    }
}

fn take_job(
    job: Job,
    shared: &Shared,
    rebuild: &mut bool,
    stop: &mut bool,
    barriers: &mut Vec<mpsc::Sender<std::result::Result<(), String>>>,
    writer_locks: &mut Vec<WriterLockRequest>,
    move_sweeps: &mut BTreeSet<String>,
) {
    match job {
        Job::Stop => *stop = true,
        Job::Rebuild => *rebuild = true,
        Job::Reconcile => shared.needs_reconcile.store(true, Ordering::SeqCst),
        Job::Barrier(reply) => barriers.push(reply),
        Job::WriterLock(request) => writer_locks.push(request),
        Job::BlockMoveSweep(move_id) => {
            move_sweeps.insert(move_id);
        }
        Job::Changed | Job::Saved => {}
    }
}

#[derive(Clone, Copy)]
struct ScheduledMove {
    attempts: u32,
    due: Instant,
}

fn retry_delay(attempts: u32) -> Duration {
    let exponent = attempts.saturating_sub(1).min(7);
    Duration::from_millis(250_u64.saturating_mul(1_u64 << exponent)).min(Duration::from_secs(30))
}

fn schedule_move(
    moves: &mut HashMap<String, ScheduledMove>,
    move_id: String,
    catalog_pending: bool,
) {
    let now = Instant::now();
    let attempts = if catalog_pending { 1 } else { 0 };
    let due = now
        + if catalog_pending {
            retry_delay(attempts)
        } else {
            Duration::ZERO
        };
    moves
        .entry(move_id)
        .and_modify(|scheduled| scheduled.due = scheduled.due.min(due))
        .or_insert(ScheduledMove { attempts, due });
}

fn defer_move(moves: &mut HashMap<String, ScheduledMove>, move_id: &str) {
    let scheduled = moves.entry(move_id.to_string()).or_insert(ScheduledMove {
        attempts: 0,
        due: Instant::now(),
    });
    scheduled.attempts = scheduled.attempts.saturating_add(1);
    scheduled.due = Instant::now() + retry_delay(scheduled.attempts);
}

fn register_move_writes(shared: &Shared, hashes: &std::collections::BTreeMap<String, String>) {
    if hashes.is_empty() {
        return;
    }
    // Serialize only the notes the move wrote. If another app save won the lock first,
    // do not label its newer contents with this move's older write token.
    let _save = shared.save_lock.lock().unwrap();
    let vault = shared.vault.read().unwrap().clone();
    let mut pending = shared.pending_saves.lock().unwrap();
    let mut touched = shared.touched.lock().unwrap();
    for (path, hash) in hashes {
        touched.insert(path.clone());
        if vault
            .read_note(path)
            .is_ok_and(|file| file.revision.hash == *hash)
        {
            pending.insert(path.clone(), hash.clone());
        }
    }
}

/// The read-only updater (D69): applies watcher changes and Refresh to the in-memory
/// index through the same incremental pass as the writer. It is not the persistent
/// writer: nothing it does reaches the disk, so there is no WAL to checkpoint, and with
/// editing off there are no saves or moves to finish. An overflowed queue or a dropped
/// watcher event marks a full rescan, as for a normal vault.
fn run_updater(shared: Arc<Shared>, mut index: Index, jobs: mpsc::Receiver<Job>) {
    while let Ok(first) = jobs.recv() {
        let mut rebuild = false;
        let mut stop = false;
        let mut barriers = Vec::new();
        let mut writer_locks = Vec::new();
        let mut move_sweeps = BTreeSet::new();
        take_job(
            first,
            &shared,
            &mut rebuild,
            &mut stop,
            &mut barriers,
            &mut writer_locks,
            &mut move_sweeps,
        );
        let deadline = Instant::now() + MAX_DELAY;
        while !stop {
            let wait = COALESCE.min(deadline.saturating_duration_since(Instant::now()));
            match jobs.recv_timeout(wait) {
                Ok(job) => take_job(
                    job,
                    &shared,
                    &mut rebuild,
                    &mut stop,
                    &mut barriers,
                    &mut writer_locks,
                    &mut move_sweeps,
                ),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => stop = true,
            }
        }
        if stop {
            for barrier in barriers {
                let _ = barrier.send(Err("indexer stopped before the barrier".into()));
            }
            for request in writer_locks {
                let _ = request
                    .acquired
                    .send(Err("indexer stopped before the writer lock".into()));
            }
            return;
        }
        for request in writer_locks {
            let _ = request.acquired.send(Err(
                "read-only updater cannot hold a persistent writer lock".into(),
            ));
        }
        let _building = IndexBuildGuard::begin(&shared.index_building);
        let refreshing = publish_query_refreshing(&shared);
        let pass = shared
            .pass(&mut index, rebuild)
            .map_err(|error| error.to_string());
        drop(_building);
        for barrier in barriers {
            let _ = barrier.send(pass.clone());
        }
        publish_query_deltas(&shared, &refreshing);
    }
}

fn hold_writer_lock(index: &mut Index, request: WriterLockRequest) {
    match index.begin_writer_lock() {
        Ok(transaction) => {
            if request.acquired.send(Ok(())).is_ok() {
                let _ = request.release.recv();
            }
            drop(transaction);
        }
        Err(error) => {
            let _ = request.acquired.send(Err(error.to_string()));
        }
    }
}

fn run_worker(shared: Arc<Shared>, mut index: Index, jobs: mpsc::Receiver<Job>) {
    let mut retry_catalog_gap = false;
    let mut pending_moves = HashMap::<String, ScheduledMove>::new();
    loop {
        let next_due = pending_moves.values().map(|scheduled| scheduled.due).min();
        let first = match next_due {
            Some(due) if due <= Instant::now() => Job::Saved,
            Some(due) => {
                let wait = due.saturating_duration_since(Instant::now());
                if retry_catalog_gap {
                    match jobs.recv_timeout(wait.min(Duration::from_secs(2))) {
                        Ok(job) => job,
                        Err(RecvTimeoutError::Timeout) if wait <= Duration::from_secs(2) => {
                            Job::Saved
                        }
                        Err(RecvTimeoutError::Timeout) => Job::Reconcile,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                } else {
                    match jobs.recv_timeout(wait) {
                        Ok(job) => job,
                        Err(RecvTimeoutError::Timeout) => Job::Saved,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            }
            None if retry_catalog_gap => match jobs.recv_timeout(Duration::from_secs(2)) {
                Ok(job) => job,
                Err(RecvTimeoutError::Timeout) => Job::Reconcile,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match jobs.recv_timeout(IDLE_CHECKPOINT_INTERVAL) {
                Ok(job) => job,
                Err(RecvTimeoutError::Timeout) => {
                    let _ = index.checkpoint_wal_if_idle();
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            },
        };
        let mut rebuild = false;
        let mut stop = false;
        let mut barriers = Vec::new();
        let mut writer_locks = Vec::new();
        let mut move_sweeps = BTreeSet::new();
        take_job(
            first,
            &shared,
            &mut rebuild,
            &mut stop,
            &mut barriers,
            &mut writer_locks,
            &mut move_sweeps,
        );
        // Coalesce: keep taking jobs until the queue is quiet, within MAX_DELAY.
        let deadline = Instant::now() + MAX_DELAY;
        while !stop {
            let wait = COALESCE.min(deadline.saturating_duration_since(Instant::now()));
            match jobs.recv_timeout(wait) {
                Ok(job) => take_job(
                    job,
                    &shared,
                    &mut rebuild,
                    &mut stop,
                    &mut barriers,
                    &mut writer_locks,
                    &mut move_sweeps,
                ),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    stop = true;
                }
            }
        }
        if stop {
            for barrier in barriers {
                let _ = barrier.send(Err("indexer stopped before the barrier".into()));
            }
            for request in writer_locks {
                let _ = request
                    .acquired
                    .send(Err("indexer stopped before the writer lock".into()));
            }
            return;
        }
        for request in writer_locks {
            hold_writer_lock(&mut index, request);
        }
        for move_id in move_sweeps {
            let catalog_pending = shared.block_move_reports.catalog_pending(&move_id);
            schedule_move(&mut pending_moves, move_id, catalog_pending);
        }
        let due_moves = pending_moves
            .iter()
            .filter(|(_, scheduled)| scheduled.due <= Instant::now())
            .map(|(move_id, _)| move_id.clone())
            .collect::<Vec<_>>();
        let _building = IndexBuildGuard::begin(&shared.index_building);
        #[cfg(test)]
        if let Some((entered, release)) = shared.index_pass_gate.lock().unwrap().take() {
            let _ = entered.send(());
            let _ = release.recv();
        }
        let refreshing = publish_query_refreshing(&shared);
        let pass = shared
            .pass(&mut index, rebuild)
            .map_err(|error| error.to_string());
        drop(_building);
        if pass.is_ok() {
            // The worker drained the queue before this pass, so no index writes are active.
            // A live reader may defer TRUNCATE; the next idle interval retries it.
            let _ = index.checkpoint_wal_if_idle();
        }
        for barrier in barriers {
            let _ = barrier.send(pass.clone());
        }
        publish_query_deltas(&shared, &refreshing);
        if pass.is_ok() {
            let reader = index.reader();
            for move_id in &due_moves {
                let outcome = (|| {
                    let _move = shared.move_gate.lock().unwrap();
                    let reader = reader
                        .as_ref()
                        .map_err(|error| Error::Catalog(error.to_string()))?;
                    let vault = shared.vault.read().unwrap().clone();
                    let mut report = crate::block_ops::resume_block_move_with_save_lock(
                        &vault,
                        reader,
                        &shared.catalog,
                        &shared.journal_dir,
                        move_id,
                        &shared.save_lock,
                    )?;
                    let mut wrote_notes = !report.written_hashes.is_empty();
                    register_move_writes(&shared, &report.written_hashes);
                    if !wrote_notes && report.sweep_pending {
                        match crate::block_ops::sweep_block_move_with_save_lock(
                            &vault,
                            reader,
                            &shared.journal_dir,
                            move_id,
                            &shared.save_lock,
                        ) {
                            Ok(swept) => {
                                if !swept.sweep_written_hashes.is_empty() {
                                    register_move_writes(&shared, &swept.sweep_written_hashes);
                                    wrote_notes = true;
                                }
                                report = swept;
                            }
                            Err(error) => {
                                report.sweep_pending = true;
                                report.sweep_error = Some(error.to_string());
                            }
                        }
                    }
                    Ok::<_, Error>((report, wrote_notes))
                })();
                match outcome {
                    Ok((report, wrote_notes)) => {
                        let retry = report.catalog_pending
                            || report.state == crate::block_ops::BlockMoveState::Incomplete
                            || report.sweep_pending
                            || !report.skipped_referrers.is_empty();
                        publish_move_report(&shared, report);
                        if wrote_notes {
                            // Publish these revisions before the next journal retry or sweep.
                            if let Some(scheduled) = pending_moves.get_mut(move_id) {
                                scheduled.due = Instant::now();
                            }
                        } else if retry {
                            defer_move(&mut pending_moves, move_id);
                        } else {
                            pending_moves.remove(move_id);
                        }
                    }
                    Err(Error::Io { source, .. })
                        if source.kind() == std::io::ErrorKind::NotFound =>
                    {
                        pending_moves.remove(move_id);
                    }
                    Err(_error) => {
                        if pending_moves.contains_key(move_id) {
                            defer_move(&mut pending_moves, move_id);
                        }
                    }
                }
            }
        } else {
            for move_id in &due_moves {
                if pending_moves.contains_key(move_id) {
                    defer_move(&mut pending_moves, move_id);
                }
            }
        }
        retry_catalog_gap = !shared.catalog.sync_state().incomplete_devices.is_empty();
    }
}

fn query_rows(rows: Vec<QueryRow>) -> BTreeMap<String, QueryRow> {
    rows.into_iter()
        .map(|row| (row.entity_id.clone(), row))
        .collect()
}

fn mark_query_row_refreshing(row: &QueryRow) -> QueryRow {
    let mut row = row.clone();
    for property in &mut row.properties {
        if property.origin == crate::metadata::PropertyOrigin::Virtual {
            property.value = None;
            if !property
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "index_building")
            {
                property
                    .diagnostics
                    .push(crate::metadata::MetadataDiagnostic {
                        code: "index_building".into(),
                        message: "This value is refreshing while the index updates.".into(),
                        block_id: property.source_block_id.clone(),
                        span: None,
                        source: property.source.clone(),
                        severity: Some(crate::metadata::DiagnosticSeverity::Info),
                    });
            }
        }
    }
    for formula in row.formulas.values_mut() {
        formula.value = crate::formula::FormulaValue::Null;
        if !formula
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "index_building")
        {
            formula.diagnostics.push(crate::formula::FormulaDiagnostic {
                code: "index_building".into(),
                message: "This value is refreshing while the index updates.".into(),
                severity: crate::formula::FormulaSeverity::Info,
            });
        }
    }
    row
}

fn mark_query_page_refreshing(mut page: crate::query::QueryPage) -> crate::query::QueryPage {
    for row in &mut page.rows {
        *row = mark_query_row_refreshing(row);
    }
    page
}

/// Let subscribers show formulas as unavailable without waiting for the writer. The
/// completed pass publishes ordinary row deltas and clears these temporary values.
fn publish_query_refreshing(shared: &Shared) -> BTreeMap<String, Vec<String>> {
    let subscriptions = shared.query_subscriptions.rows();
    let mut events = Vec::new();
    let mut refreshing = BTreeMap::new();
    for (subscription_id, rows) in subscriptions {
        if rows.is_empty() {
            continue;
        }
        refreshing.insert(
            subscription_id.clone(),
            rows.iter().map(|row| row.entity_id.clone()).collect(),
        );
        events.push(VaultEvent::QueryUpdated {
            delta: Box::new(QueryDelta {
                subscription_id,
                added: Vec::new(),
                changed: Vec::new(),
                removed: Vec::new(),
                refreshing: rows.iter().map(mark_query_row_refreshing).collect(),
                refreshed: Vec::new(),
            }),
        });
    }
    if !events.is_empty() {
        shared.sink.publish(events);
    }
    refreshing
}

/// Moves live queries that were following the local date from `previous` to `today` and
/// publishes what changed, so `today()` in formulas and visual rules turns over at local
/// midnight without an edit (W3). A query that asked for another date keeps it.
fn refresh_query_day(shared: &Shared, previous: &str, today: &str) {
    if shared.query_subscriptions.move_day(previous, today) {
        publish_query_deltas(shared, &BTreeMap::new());
    }
}

/// Watches the local date for one session. The thread holds no strong reference, so it
/// ends at its next look after the session closes.
fn start_day_clock(shared: &Arc<Shared>) {
    let weak = Arc::downgrade(shared);
    let _ = std::thread::Builder::new()
        .name("query-day-clock".into())
        .spawn(move || {
            let mut previous = crate::index::local_today();
            loop {
                std::thread::sleep(std::time::Duration::from_secs(30));
                let Some(shared) = weak.upgrade() else {
                    return;
                };
                let today = crate::index::local_today();
                if today != previous {
                    refresh_query_day(&shared, &previous, &today);
                    previous = today;
                }
            }
        });
}

/// Re-evaluate active subscriptions after a complete index publication. The subscription
/// mutex is never held while reading SQLite or computing formulas.
fn publish_query_deltas(shared: &Shared, refreshing: &BTreeMap<String, Vec<String>>) {
    let subscriptions = shared.query_subscriptions.requests();
    if subscriptions.is_empty() {
        return;
    }

    let mut events = Vec::new();
    for (subscription_id, request) in subscriptions {
        let updated = {
            let _published = shared.published.read().unwrap();
            let vault = shared.vault.read().unwrap().clone();
            let reader = shared.reader.lock().unwrap();
            let result =
                if request.scope == crate::query::QueryScope::Blocks && request.note.is_some() {
                    reader.query_all_pages(&vault, &request)
                } else {
                    reader.query(&vault, &request)
                };
            result.map(|page| query_rows(page.rows))
        };
        let Ok(updated) = updated else {
            continue;
        };
        let Some(RowChanges {
            added,
            changed,
            removed,
        }) = shared
            .query_subscriptions
            .replace_rows(&subscription_id, updated)
        else {
            continue;
        };
        let refreshed = refreshing
            .get(&subscription_id)
            .cloned()
            .unwrap_or_default();
        if !added.is_empty() || !changed.is_empty() || !removed.is_empty() || !refreshed.is_empty()
        {
            events.push(VaultEvent::QueryUpdated {
                delta: Box::new(QueryDelta {
                    subscription_id,
                    added,
                    changed,
                    removed,
                    refreshing: Vec::new(),
                    refreshed,
                }),
            });
        }
    }
    if !events.is_empty() {
        shared.sink.publish(events);
    }
}

fn schema_status_for_id(
    statuses: &[crate::metadata::SchemaStatus],
    schema_id: &str,
) -> Result<crate::metadata::SchemaStatus> {
    statuses
        .iter()
        .find(|status| status.schema_id == schema_id)
        .cloned()
        .ok_or_else(|| Error::SchemaNotFound(schema_id.to_string()))
}

fn refuse_duplicate_schema(status: &crate::metadata::SchemaStatus) -> Result<()> {
    if status
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "duplicate_schema_id")
    {
        return Err(Error::DuplicateSchemaId(format!(
            "schema '{}' is declared by multiple files",
            status.schema_id
        )));
    }
    Ok(())
}

fn publish_move_report(shared: &Shared, report: BlockMoveReport) {
    if shared.block_move_reports.publish(report.clone()) {
        shared.sink.publish(vec![VaultEvent::BlockMoveUpdated {
            report: Box::new(report),
        }]);
    }
}

mod canvas;
mod catalog;
mod collab;
mod concepts;
mod definitions;
mod edits;
mod files;
mod folder_defaults;
mod live;
mod looks;
mod lookup;
mod migrations;
mod move_reports;
mod note_folders;
mod properties;
mod query_subscriptions;
mod reading;
mod schemas;
mod themes;
mod views;
mod workspace;

use move_reports::MoveReports;
#[cfg(test)]
use move_reports::{FINISHED_REPORTS_KEPT, remember_move_report};
pub use note_folders::NoteFolders;
use query_subscriptions::{QuerySubscriptions, RowChanges};

impl VaultSession {
    /// Walks the folder, opens (or rebuilds) its index outside the vault, syncs it, and
    /// starts the one writer. `on_events` is called from the writer thread.
    pub fn open(
        root: impl AsRef<Path>,
        index_dir: &Path,
        on_events: impl Fn(Vec<VaultEvent>) + Send + Sync + 'static,
    ) -> Result<VaultSession> {
        let storage = SessionStorage {
            data_dir: index_dir.to_path_buf(),
            ..SessionStorage::default()
        };
        Self::open_with(root, &storage, on_events)
    }

    /// Like `open`, with the settings folder and the answer to a duplicate vault ID
    /// given (D66, D67).
    pub fn open_with(
        root: impl AsRef<Path>,
        storage: &SessionStorage,
        on_events: impl Fn(Vec<VaultEvent>) + Send + Sync + 'static,
    ) -> Result<VaultSession> {
        let root = root.as_ref().canonicalize().map_err(|source| Error::Io {
            path: root.as_ref().to_path_buf(),
            source,
        })?;
        crate::index::ensure_supported_sqlite_version()?;
        if storage.read_only {
            return Self::open_read_only(root, storage, on_events, None);
        }
        let known_vault_id = match crate::identity::read_vault_id(&root) {
            Ok(id) => id,
            Err(error) => return Self::open_read_only(root, storage, on_events, Some(error)),
        };
        let data_dir = checked_index_dir(&storage.data_dir, &root)?;
        let settings_dir = storage
            .settings_dir
            .as_ref()
            .map(|dir| dir.canonicalize().unwrap_or_else(|_| dir.clone()))
            .unwrap_or_else(|| data_dir.clone());
        let sync_settings = crate::storage::SyncSettings::load(&settings_dir);
        // SQLite's journal must not be copied by a sync engine (REQ-STO-02).
        if let Some(hit) = crate::storage::sync_root_for(&data_dir, &sync_settings.sync_roots) {
            return Err(Error::IndexInSyncRoot(data_dir, hit.root));
        }
        let identity = match known_vault_id {
            Some(key) => crate::identity::Identity { key },
            None => match crate::identity::read_or_mint(&root) {
                Ok(identity) => identity,
                Err(error) if crate::identity::should_open_read_only(&error, &root) => {
                    return Self::open_read_only(root, storage, on_events, Some(error));
                }
                Err(error) => return Err(error),
            },
        };
        let identity = crate::identity::resolve(&data_dir, &root, identity, storage.duplicate)?;
        let store_dir = crate::identity::store_dir(&data_dir, &identity.key);
        std::fs::create_dir_all(&store_dir).map_err(|source| Error::Io {
            path: store_dir.clone(),
            source,
        })?;
        let dismissed_reviews = load_dismissed_reviews(&store_dir.join(DISMISSED_REVIEWS_FILE))?;
        let emptied = load_emptied(&store_dir);
        let path = store_dir.join(INDEX_FILE);
        let storage_paths = StoragePaths {
            data_dir: data_dir.clone(),
            settings_dir: settings_dir.clone(),
            store_dir: Some(store_dir.clone()),
            key: identity.key.clone(),
        };
        let storage_diagnostics = settings_diagnostics(&data_dir, &settings_dir, &sync_settings);
        let conflict_patterns = sync_settings.conflict_patterns;
        let journal_dir = store_dir.join(JOURNAL_DIR);
        // A rename the app did not finish is finished (or dropped) before anything else.
        let recovered = ops::recover(&root, &journal_dir);
        let cloud_roots = detected_cloud_sync_roots(&root);
        let sink: Sink = Arc::new(on_events);
        let active_downloads = Arc::new(Mutex::new(HashSet::new()));
        let mut vault = Vault::open_with_conflict_patterns(&root, &conflict_patterns)?;
        attach_hydration_notifier(&vault, &sink, &active_downloads);
        if let Some(warning) = layered_sync_diagnostic(&root, &cloud_roots) {
            vault.record_diagnostic(&warning.path, warning.kind, warning.message);
        }
        let (mut index, rebuilt) = Index::open(&path)?;
        index.set_vocab_dir(Some(data_dir.join("vocab")));
        let catalog = Arc::new(Catalog::open(
            &root,
            &Catalog::device_state_path_for(&path),
        )?);
        catalog.set_event_layout(crate::catalog::EventLayout::for_vault(
            &root,
            &sync_settings.sync_roots,
        ));
        // A rename finished just now completes like one finished in a session (D141), before
        // the index could read the move as someone else's.
        if let Some(report) = &recovered {
            match complete_recovered_rename(&root, &journal_dir, &catalog, report) {
                Ok(()) => ops::finish(&journal_dir),
                // The journal stays, so the next open tries again.
                Err(error) => vault.record_diagnostic(
                    report.moved.first().map_or("", |(_, to)| to),
                    crate::vault::DiagnosticKind::OrphanedNoteProperties,
                    format!("A finished rename could not move app values yet: {error}"),
                ),
            }
        }
        // Before the index reads bindings. It never blocks opening (REQ-IDN-22): a catalog
        // that cannot be written says so just below, and the next open tries again.
        let _ = catalog.link_competing();
        let mut opened = match index.sync_with_catalog(&vault, &catalog) {
            Ok(opened) => opened,
            // A truncated or evicted segment of this device's own history pauses event creation
            // (REQ-IDN-10, release gate 3). Opening must not abort and history must not change,
            // so the vault opens read-only until the segment is whole again.
            Err(error @ Error::Catalog(_))
                if !catalog.sync_state().incomplete_devices.is_empty() =>
            {
                drop(index);
                let sink = sink.clone();
                return Self::open_read_only(
                    root,
                    storage,
                    move |events| sink.publish(events),
                    Some(error),
                );
            }
            Err(error) => return Err(error),
        };
        opened.rebuilt = rebuilt.clone();
        let mut opened_report = SyncReport {
            emptied: opened.emptied.clone(),
            ..SyncReport::default()
        };
        let reader = index.reader()?;
        let recovered_block_moves =
            crate::block_ops::recover_block_moves(&vault, &catalog, &reader, &journal_dir)?;
        if !recovered_block_moves.is_empty() {
            // Recovery may have rewritten notes after the first index publication.
            vault = Vault::open_with_conflict_patterns(&root, &conflict_patterns)?;
            attach_hydration_notifier(&vault, &sink, &active_downloads);
            if let Some(warning) = layered_sync_diagnostic(&root, &cloud_roots) {
                vault.record_diagnostic(&warning.path, warning.kind, warning.message);
            }
            opened = index.sync_with_catalog(&vault, &catalog)?;
            opened.rebuilt = rebuilt;
            opened_report.emptied.extend(opened.emptied.clone());
        }
        let initial_identity_reviews = opened.identity_reviews.clone();
        let initial_catalog_sync_state = catalog.sync_state();
        let initial_schema_status = crate::metadata::schema_statuses(vault.root(), &catalog)?;
        let reader = index.reader()?;
        let (jobs, rx) = mpsc::sync_channel(QUEUE);
        let shared = Arc::new(Shared {
            root: vault.root().to_path_buf(),
            catalog,
            vault: RwLock::new(Arc::new(vault)),
            active_downloads,
            pending_saves: Mutex::new(HashMap::new()),
            identity_reviews: Mutex::new(
                initial_identity_reviews
                    .into_iter()
                    .map(|review| (review.block_id.clone(), review))
                    .collect(),
            ),
            dismissed_reviews: Mutex::new(dismissed_reviews),
            emptied: Mutex::new(emptied),
            catalog_sync_state: Mutex::new(initial_catalog_sync_state),
            schema_status: Mutex::new(initial_schema_status),
            save_lock: Mutex::new(()),
            move_gate: Mutex::new(()),
            needs_reconcile: AtomicBool::new(false),
            index_building: AtomicBool::new(false),
            #[cfg(test)]
            index_pass_gate: Mutex::new(None),
            #[cfg(test)]
            writer_lock_requests: AtomicUsize::new(0),
            #[cfg(test)]
            index_barrier_requests: AtomicUsize::new(0),
            diagnostic_count: Mutex::new(0),
            hydration_diagnostics: Mutex::new(Vec::new()),
            reader: Mutex::new(reader),
            sink,
            journal_dir,
            pending_renames: Mutex::new(Vec::new()),
            moved_rewrites: Mutex::new(HashSet::new()),
            touched: Mutex::new(HashSet::new()),
            watcher_gate: Mutex::new(()),
            last_report: Mutex::new(None),
            block_move_reports: MoveReports::new(&recovered_block_moves),
            query_subscriptions: QuerySubscriptions::new(),
            storage_diagnostics: RwLock::new(storage_diagnostics),
            conflict_patterns: RwLock::new(conflict_patterns),
            storage: storage_paths,
            identity_diagnostic: None,
            read_only: false,
            published: RwLock::new(()),
        });
        // Also what was emptied while the app was closed.
        shared.flag_emptied(&opened_report, &shared.vault.read().unwrap().clone());
        *shared.diagnostic_count.lock().unwrap() = shared.diagnostics().len();
        start_day_clock(&shared);
        let worker_shared = shared.clone();
        let worker = std::thread::Builder::new()
            .name("index-writer".into())
            .spawn(move || run_worker(worker_shared, index, rx))
            .map_err(|source| Error::Io {
                path: path.clone(),
                source,
            })?;
        for report in &recovered_block_moves {
            jobs.send(Job::BlockMoveSweep(report.move_id.clone()))
                .map_err(|_| Error::Catalog("the index worker has stopped".into()))?;
        }
        Ok(VaultSession {
            shared,
            jobs,
            worker: Some(worker),
            watcher: Mutex::new(None),
            opened,
            recovered,
            recovered_block_moves,
            live: Mutex::new(HashMap::new()),
        })
    }

    /// Opens a vault read-only because no local folder can hold its index and drafts
    /// (D66), or because the synced vault identity cannot be read or created (D77). The
    /// index is built in memory, there is no writer thread, the catalog keeps events in
    /// memory only, and a random session-only vault ID is never persisted. Every changing
    /// call returns `Error::ReadOnly`.
    fn open_read_only(
        root: PathBuf,
        storage: &SessionStorage,
        on_events: impl Fn(Vec<VaultEvent>) + Send + Sync + 'static,
        identity_failure: Option<Error>,
    ) -> Result<VaultSession> {
        let settings_dir = storage
            .settings_dir
            .clone()
            .unwrap_or_else(|| storage.data_dir.clone());
        let identity_error = match crate::identity::read_vault_id(&root) {
            Ok(_) => identity_failure,
            Err(error) => Some(error),
        };
        let dismissed_reviews = if storage.data_dir.as_os_str().is_empty() {
            BTreeSet::new()
        } else {
            match (
                storage.data_dir.canonicalize().ok(),
                crate::identity::read_vault_id(&root),
            ) {
                (Some(data_dir), Ok(Some(vault_id))) if !data_dir.starts_with(&root) => {
                    let store_dir = crate::identity::store_dir(&data_dir, &vault_id);
                    match store_dir.canonicalize() {
                        Ok(store_dir) if !store_dir.starts_with(&root) => {
                            load_dismissed_reviews(&store_dir.join(DISMISSED_REVIEWS_FILE))?
                        }
                        _ => BTreeSet::new(),
                    }
                }
                _ => BTreeSet::new(),
            }
        };
        let key = crate::identity::in_memory_vault_id();
        let identity_diagnostic = identity_error.map(|error| Diagnostic {
            path: format!(".notes-app/{}", crate::identity::VAULT_FILE),
            kind: crate::vault::DiagnosticKind::InvalidVaultIdentity,
            message: format!("Vault identity is unavailable for a writable session: {error}"),
        });
        let sync_settings = crate::storage::SyncSettings::load(&settings_dir);
        let mut storage_diagnostics =
            settings_diagnostics(&storage.data_dir, &settings_dir, &sync_settings);
        storage_diagnostics.retain(|d| d.kind != crate::vault::DiagnosticKind::IndexInSyncRoot);
        storage_diagnostics.push(Diagnostic {
            path: String::new(),
            kind: crate::vault::DiagnosticKind::ReadOnlyVault,
            message: match identity_diagnostic.as_ref() {
                Some(issue) => format!(
                    "Opened read-only because {}. Nothing is written unless you explicitly back up and recreate the vault identity.",
                    issue.message
                ),
                None => "Opened read-only: no local folder can hold this vault's index and drafts, so nothing is saved and nothing is written.".into(),
            },
        });
        let conflict_patterns = sync_settings.conflict_patterns;
        let sink: Sink = Arc::new(on_events);
        let active_downloads = Arc::new(Mutex::new(HashSet::new()));
        let vault = Vault::open_with_conflict_patterns(&root, &conflict_patterns)?;
        attach_hydration_notifier(&vault, &sink, &active_downloads);
        if let Some(warning) = layered_sync_diagnostic(&root, &detected_cloud_sync_roots(&root)) {
            vault.record_diagnostic(&warning.path, warning.kind, warning.message);
        }
        let mut index = Index::open_in_memory()?;
        index.set_vocab_dir(Some(storage.data_dir.join("vocab")));
        let catalog = Arc::new(Catalog::open_read_only(&root)?);
        let opened = index.sync_with_catalog(&vault, &catalog)?;
        let reader = index.reader()?;
        let schema_status = crate::metadata::schema_statuses(vault.root(), &catalog)?;
        // The watcher feeds the in-process updater, not the persistent writer (D69).
        let (jobs, rx) = mpsc::sync_channel(QUEUE);
        let shared = Arc::new(Shared {
            root: vault.root().to_path_buf(),
            catalog_sync_state: Mutex::new(catalog.sync_state()),
            catalog,
            vault: RwLock::new(Arc::new(vault)),
            active_downloads,
            pending_saves: Mutex::new(HashMap::new()),
            identity_reviews: Mutex::new(
                opened
                    .identity_reviews
                    .iter()
                    .map(|review| (review.block_id.clone(), review.clone()))
                    .collect(),
            ),
            dismissed_reviews: Mutex::new(dismissed_reviews),
            emptied: Mutex::new(BTreeSet::new()),
            schema_status: Mutex::new(schema_status),
            save_lock: Mutex::new(()),
            move_gate: Mutex::new(()),
            needs_reconcile: AtomicBool::new(false),
            index_building: AtomicBool::new(false),
            #[cfg(test)]
            index_pass_gate: Mutex::new(None),
            #[cfg(test)]
            writer_lock_requests: AtomicUsize::new(0),
            #[cfg(test)]
            index_barrier_requests: AtomicUsize::new(0),
            diagnostic_count: Mutex::new(0),
            hydration_diagnostics: Mutex::new(Vec::new()),
            reader: Mutex::new(reader),
            sink,
            journal_dir: PathBuf::new(),
            pending_renames: Mutex::new(Vec::new()),
            moved_rewrites: Mutex::new(HashSet::new()),
            touched: Mutex::new(HashSet::new()),
            watcher_gate: Mutex::new(()),
            last_report: Mutex::new(None),
            block_move_reports: MoveReports::new(&[]),
            query_subscriptions: QuerySubscriptions::new(),
            storage_diagnostics: RwLock::new(storage_diagnostics),
            conflict_patterns: RwLock::new(conflict_patterns),
            storage: StoragePaths {
                data_dir: storage.data_dir.clone(),
                settings_dir,
                store_dir: None,
                key,
            },
            identity_diagnostic,
            read_only: true,
            published: RwLock::new(()),
        });
        *shared.diagnostic_count.lock().unwrap() = shared.diagnostics().len();
        start_day_clock(&shared);
        // The updater owns the in-memory index; the database lives as long as it does.
        let updater_shared = shared.clone();
        let updater = std::thread::Builder::new()
            .name("read-only-updater".into())
            .spawn(move || run_updater(updater_shared, index, rx))
            .map_err(|source| Error::Io {
                path: root.clone(),
                source,
            })?;
        Ok(VaultSession {
            shared,
            jobs,
            worker: Some(updater),
            watcher: Mutex::new(None),
            opened,
            recovered: None,
            recovered_block_moves: Vec::new(),
            live: Mutex::new(HashMap::new()),
        })
    }

    /// Refuses a change when the vault is open read-only (D66).
    fn writable(&self) -> Result<()> {
        if self.shared.read_only {
            Err(Error::ReadOnly)
        } else {
            Ok(())
        }
    }

    #[allow(dead_code)]
    fn writer_lock(&self) -> Result<WriterLockGuard> {
        #[cfg(test)]
        self.shared
            .writer_lock_requests
            .fetch_add(1, Ordering::SeqCst);
        self.writable()?;
        let (acquired, result) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        self.jobs
            .send(Job::WriterLock(WriterLockRequest {
                acquired,
                release: wait,
            }))
            .map_err(|_| Error::Catalog("the index writer has stopped".into()))?;
        result
            .recv()
            .map_err(|_| Error::Catalog("the index writer stopped before locking".into()))?
            .map_err(|message| {
                Error::Catalog(format!("could not lock the index writer: {message}"))
            })?;
        Ok(WriterLockGuard(release))
    }

    /// True when the vault is open read-only because no local folder can hold its stores.
    pub fn read_only(&self) -> bool {
        self.shared.read_only
    }

    /// Queues a job without ever blocking. A full queue means a pass is already due; it
    /// is marked as a full reconciliation so nothing the dropped job stood for is lost.
    fn enqueue(&self, job: Job) {
        enqueue(&self.jobs, &self.shared, job);
    }

    /// Waits until the index writer publishes all paths the watcher had put in `touched`
    /// before this barrier was queued.
    fn wait_for_index_barrier(&self) -> Result<()> {
        #[cfg(test)]
        self.shared
            .index_barrier_requests
            .fetch_add(1, Ordering::SeqCst);
        let (reply, result) = mpsc::channel();
        {
            // Prior app writes enqueue their Saved job before releasing `save_lock`; prior
            // watcher events enqueue under `watcher_gate`. Queue behind both, then release
            // these short locks before waiting or reading any referrers.
            let _save = self.shared.save_lock.lock().unwrap();
            let _watcher_gate = self.shared.watcher_gate.lock().unwrap();
            self.jobs
                .send(Job::Barrier(reply))
                .map_err(|_| Error::Catalog("the index worker has stopped".into()))?;
        }
        result
            .recv()
            .map_err(|_| Error::Catalog("the index worker stopped before the barrier".into()))?
            .map_err(|message| Error::Catalog(format!("index barrier failed: {message}")))
    }

    /// Starts watching the folder for external changes. Events from hidden paths (which
    /// include this app's temporary save files) and plain reads are ignored.
    pub fn watch(&self) -> Result<()> {
        let jobs = self.jobs.clone();
        let shared = self.shared.clone();
        let root = self.shared.root.clone();
        let handler_root = root.clone();
        let settings_file = self
            .shared
            .storage
            .settings_dir
            .join(crate::storage::SYNC_SETTINGS_FILE);
        let handler: Arc<dyn Fn(notify::Result<notify::Event>) + Send + Sync> =
            Arc::new(move |res| {
                let _seen = shared.watcher_gate.lock().unwrap();
                if let Ok(ev) = &res
                    && !matches!(ev.kind, EventKind::Access(_))
                    && ev.paths.contains(&settings_file)
                {
                    // `sync.json` changed: reload it without a restart (D68).
                    shared.reload_settings();
                    enqueue(&jobs, &shared, Job::Reconcile);
                    return;
                }
                match res {
                    Ok(ev) if ev.need_rescan() => {
                        enqueue(&jobs, &shared, Job::Reconcile);
                    }
                    Ok(ev) => {
                        if matches!(ev.kind, EventKind::Access(_)) {
                            return;
                        }
                        if ev.paths.is_empty() {
                            enqueue(&jobs, &shared, Job::Reconcile);
                            return;
                        }
                        if ev.paths.iter().any(|path| {
                            !crate::write_token::is_own_write(path)
                                && relative(&handler_root, path)
                                    .is_some_and(|path| is_rule_vocabulary_path(&path))
                        }) {
                            // These declarations are excluded from note indexing, but they
                            // change visual-rule validation and query results (W3).
                            enqueue(&jobs, &shared, Job::Reconcile);
                        }
                        let visible: Vec<String> = ev
                            .paths
                            .iter()
                            .filter(|p| !crate::write_token::is_own_write(p))
                            .filter(|p| !is_hidden_below(&handler_root, p))
                            .filter_map(|p| relative(&handler_root, p))
                            .collect();
                        let mut settings_events = Vec::new();
                        if visible.iter().any(|path| is_layout_path(path)) {
                            settings_events.push(VaultEvent::LayoutsChanged);
                        }
                        if visible.iter().any(|path| is_keymap_path(path)) {
                            settings_events.push(VaultEvent::KeymapChanged);
                        }
                        if visible.iter().any(|path| is_theme_path(path)) {
                            settings_events.push(VaultEvent::ThemesChanged);
                        }
                        let collab = collab_paths(&visible);
                        if let Some((entities, config)) = collab {
                            settings_events.push(VaultEvent::CollabChanged { entities, config });
                        }
                        if !settings_events.is_empty() {
                            shared.sink.publish(settings_events);
                        }
                        if !visible.is_empty() {
                            shared.touched.lock().unwrap().extend(visible);
                            enqueue(&jobs, &shared, Job::Changed);
                        }
                    }
                    // The watcher itself failed: some events may be lost.
                    Err(_) => {
                        enqueue(&jobs, &shared, Job::Reconcile);
                    }
                }
            });
        let mut watcher = match notify::recommended_watcher({
            let handler = handler.clone();
            move |event| handler(event)
        }) {
            Ok(mut watcher) => match watcher.watch(&root, RecursiveMode::Recursive) {
                Ok(()) => SessionWatcher::Recommended(watcher),
                Err(_) => {
                    let mut watcher = notify::PollWatcher::new(
                        {
                            let handler = handler.clone();
                            move |event| handler(event)
                        },
                        notify::Config::default().with_poll_interval(Duration::from_secs(2)),
                    )?;
                    watcher.watch(&root, RecursiveMode::Recursive)?;
                    SessionWatcher::Poll(watcher)
                }
            },
            Err(_) => {
                let mut watcher = notify::PollWatcher::new(
                    {
                        let handler = handler.clone();
                        move |event| handler(event)
                    },
                    notify::Config::default().with_poll_interval(Duration::from_secs(2)),
                )?;
                watcher.watch(&root, RecursiveMode::Recursive)?;
                SessionWatcher::Poll(watcher)
            }
        };
        for name in [
            "schemas",
            "predicates.json",
            "tasks.json",
            "vault.json",
            "catalog",
            "rules",
            "views",
            "layouts",
            "keymap.json",
            "migrations",
            "contexts",
            "themes",
            "materializations",
            "yrs",
            "collab.json",
        ] {
            let path = self.shared.root.join(".notes-app").join(name);
            match std::fs::symlink_metadata(&path) {
                Ok(metadata)
                    if (metadata.is_dir() || metadata.is_file())
                        && !metadata.file_type().is_symlink() =>
                {
                    // The root recursive watch is the fallback on platforms that refuse
                    // an overlapping child watch; supported backends receive an explicit
                    // watch for each app-owned data directory.
                    let mode = if metadata.is_dir() {
                        RecursiveMode::Recursive
                    } else {
                        RecursiveMode::NonRecursive
                    };
                    let _ = watcher.watch(&path, mode);
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(Error::Io {
                        path,
                        source: error,
                    });
                }
            }
        }
        // The settings folder is outside the vault; a missing one just means no reload.
        let _ = watcher.watch(
            &self.shared.storage.settings_dir,
            RecursiveMode::NonRecursive,
        );
        *self.watcher.lock().unwrap() = Some(watcher);
        Ok(())
    }

    /// The vault ID (D67), or a fresh in-memory session ID for read-only opens (D77).
    /// The latter is never persisted or used to name device-local stores.
    pub fn vault_key(&self) -> &str {
        &self.shared.storage.key
    }

    /// Backs up a bad synced identity and writes a new ID after explicit user approval.
    /// The open session remains read-only; the caller must reopen it to use the new ID.
    pub fn backup_and_recreate_vault_identity(&self) -> Result<Option<String>> {
        if !self.shared.read_only || self.shared.identity_diagnostic.is_none() {
            return Err(Error::InvalidVaultIdentity(
                "identity recovery is only available for a read-only session with an identity error".into(),
            ));
        }
        let (_, backup) = crate::identity::backup_and_recreate(&self.shared.root)?;
        Ok(backup.map(|path| path.to_string_lossy().into_owned()))
    }

    /// This vault's device-local store folder, `<data>/vaults/<vault_id>/` (D67). The
    /// index, the draft store, the device state and the rewrite journal live in it. None
    /// when the vault is open read-only.
    pub fn store_dir(&self) -> Option<&Path> {
        self.shared.storage.store_dir.as_deref()
    }

    pub fn vault(&self) -> Arc<Vault> {
        self.shared.vault.read().unwrap().clone()
    }

    pub fn info(&self) -> VaultInfo {
        let mut info = self.vault().info().clone();
        info.diagnostic_count = self.shared.diagnostics().len() as u32;
        info
    }

    pub fn entries(&self) -> Vec<TreeEntry> {
        self.vault().entries().to_vec()
    }

    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        self.shared.diagnostics()
    }
}

fn enqueue(jobs: &SyncSender<Job>, shared: &Shared, job: Job) {
    match jobs.try_send(job) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => shared.needs_reconcile.store(true, Ordering::SeqCst),
        Err(TrySendError::Disconnected(_)) => {}
    }
}

impl Drop for VaultSession {
    fn drop(&mut self) {
        self.watcher.lock().unwrap().take();
        // Stop must get through even if the queue is full, so this one send may wait.
        let _ = self.jobs.send(Job::Stop);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod merge_tests;
#[cfg(test)]
mod tests;
