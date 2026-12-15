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
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::block_ops::{BlockMoveDestination, BlockMovePlan, BlockMoveReport, IncompleteBlockMove};
use crate::catalog::{AppPropertyWrite, Catalog, CatalogDeviceState, CatalogSyncState};
use crate::index::{
    Backlink, IdentityReview, Index, IndexReader, LinkSuggestion, NoteAnchors, PropertyKey,
    SyncReport, SyncScope, TagCount,
};
use crate::markdown::analyze;
use crate::metadata::{PropertyPatch, PropertyTarget, block_fingerprints};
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
            .map(|candidate| candidate.block_id.clone())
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
    let target = match target {
        PropertyTarget::File => PropertyTarget::File,
        PropertyTarget::Block(id) => PropertyTarget::Block(shared.catalog.resolve_identity(id)?),
    };
    shared
        .reader
        .lock()
        .unwrap()
        .direct_property_value_with_storage(path, &target, key, Some(storage))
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
    let temporary = directory.join(format!(
        ".{id}.{}.{}.tmp",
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
                Error::StalePlan(format!("layout '{id}' was created by another writer"))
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

type Sink = Arc<dyn Fn(Vec<VaultEvent>) + Send + Sync>;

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
        sink(vec![VaultEvent::DiagnosticsChanged { count }]);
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
    block_move_reports: Mutex<HashMap<String, BlockMoveReport>>,
    /// Query subscriptions are evaluated against each newly published index revision.
    query_subscriptions: Mutex<HashMap<String, QuerySubscriptionState>>,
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
struct QuerySubscriptionState {
    request: QueryRequest,
    rows: BTreeMap<String, QueryRow>,
}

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
    /// One live parse per open editor session, by the session's key (7.2). Memory only.
    live: Mutex<HashMap<String, LiveSession>>,
}

struct LiveSession {
    path: String,
    note_key: String,
    doc: crate::live::LiveDoc,
    base_source: String,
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

/// Checks this device's saved draft for one vault-relative note path without creating or
/// changing the draft database. A vault with no identity cannot have a persisted draft.
pub fn note_has_unsaved_draft(
    root: impl AsRef<Path>,
    data_dir: impl AsRef<Path>,
    note_path: &str,
) -> Result<bool> {
    let root_path = root.as_ref();
    let root = root_path.canonicalize().map_err(|source| Error::Io {
        path: root_path.to_path_buf(),
        source,
    })?;
    let Some(vault_id) = crate::identity::read_vault_id(&root)? else {
        return Ok(false);
    };
    let drafts_path =
        crate::identity::store_dir(data_dir.as_ref(), &vault_id).join("drafts.sqlite");
    if !drafts_path.try_exists().map_err(|source| Error::Io {
        path: drafts_path.clone(),
        source,
    })? {
        return Ok(false);
    }
    let canonical_drafts_path = drafts_path.canonicalize().map_err(|source| Error::Io {
        path: drafts_path.clone(),
        source,
    })?;
    if canonical_drafts_path.starts_with(&root) {
        return Err(Error::IndexInsideVault(canonical_drafts_path));
    }
    crate::index::ensure_supported_sqlite_version()?;
    let connection =
        Connection::open_with_flags(canonical_drafts_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|error| Error::Catalog(format!("could not read draft store: {error}")))?;
    connection
        .busy_timeout(Duration::from_secs(2))
        .map_err(|error| Error::Catalog(format!("could not read draft store: {error}")))?;
    connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM drafts WHERE path = ?1)",
            [note_path],
            |row| row.get(0),
        )
        .map_err(|error| Error::Catalog(format!("could not read draft store: {error}")))
}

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
    path == ".notes-app/themes" || path.starts_with(".notes-app/themes/")
}

fn note_identity_snapshots(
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
            crate::metadata::snapshot_block_identities(&entry.path, source),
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
            let snapshot = crate::metadata::snapshot_block_identities(from, &source);
            Some((from.clone(), snapshot))
        })
        .collect::<HashMap<_, _>>();
    for (path, before) in ops::pending_rewrites(journal_dir) {
        let snapshot = crate::metadata::snapshot_block_identities(&path, &before);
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
                    "predicates.json" | "tasks.json" | "vault.json" | "keymap.json"
                )
            }))
    {
        // Watched app data, but a hidden name below it (a temporary save file) is not.
        return parts[2..].iter().any(|part| part.starts_with('.'));
    }
    parts.iter().any(|part| part.starts_with('.'))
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
                (self.sink)(vec![VaultEvent::IndexFailed {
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
                    (self.sink)(vec![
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
            (self.sink)(events);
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
            let catalog_pending = shared
                .block_move_reports
                .lock()
                .unwrap()
                .get(&move_id)
                .is_some_and(|report| report.catalog_pending);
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
    let subscriptions = shared
        .query_subscriptions
        .lock()
        .unwrap()
        .iter()
        .map(|(id, subscription)| {
            (
                id.clone(),
                subscription.rows.values().cloned().collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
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
        (shared.sink)(events);
    }
    refreshing
}

/// Moves live queries that were following the local date from `previous` to `today` and
/// publishes what changed, so `today()` in formulas and visual rules turns over at local
/// midnight without an edit (W3). A query that asked for another date keeps it.
fn refresh_query_day(shared: &Shared, previous: &str, today: &str) {
    let moved = {
        let mut subscriptions = shared.query_subscriptions.lock().unwrap();
        let mut moved = false;
        for subscription in subscriptions.values_mut() {
            if subscription.request.today == previous {
                subscription.request.today = today.to_string();
                moved = true;
            }
        }
        moved
    };
    if moved {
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
    let subscriptions = shared
        .query_subscriptions
        .lock()
        .unwrap()
        .iter()
        .map(|(id, subscription)| (id.clone(), subscription.request.clone()))
        .collect::<Vec<_>>();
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
        let mut subscriptions = shared.query_subscriptions.lock().unwrap();
        let Some(subscription) = subscriptions.get_mut(&subscription_id) else {
            continue;
        };
        let added = updated
            .iter()
            .filter(|(id, _)| !subscription.rows.contains_key(*id))
            .map(|(_, row)| row.clone())
            .collect::<Vec<_>>();
        let changed = updated
            .iter()
            .filter(|(id, row)| subscription.rows.get(*id).is_some_and(|old| old != *row))
            .map(|(_, row)| row.clone())
            .collect::<Vec<_>>();
        let removed = subscription
            .rows
            .keys()
            .filter(|id| !updated.contains_key(*id))
            .cloned()
            .collect::<Vec<_>>();
        subscription.rows = updated;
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
        (shared.sink)(events);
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

fn same_visible_move_report(left: &BlockMoveReport, right: &BlockMoveReport) -> bool {
    let mut left = left.clone();
    let mut right = right.clone();
    left.written_hashes.clear();
    left.sweep_written_hashes.clear();
    right.written_hashes.clear();
    right.sweep_written_hashes.clear();
    left == right
}

/// Finished moves kept in memory for `block_move_report`; unfinished ones are never dropped.
const FINISHED_REPORTS_KEPT: usize = 32;

/// Stores the latest report for a move and drops the oldest-arbitrary finished ones beyond
/// `FINISHED_REPORTS_KEPT`, so a long session does not grow the map without bound.
fn remember_move_report(reports: &mut HashMap<String, BlockMoveReport>, report: BlockMoveReport) {
    fn finished(report: &BlockMoveReport) -> bool {
        report.state == crate::block_ops::BlockMoveState::Completed
            && !report.catalog_pending
            && !report.sweep_pending
            && report.skipped_referrers.is_empty()
    }
    let current = report.move_id.clone();
    reports.insert(current.clone(), report);
    let extra = reports
        .values()
        .filter(|report| finished(report))
        .count()
        .saturating_sub(FINISHED_REPORTS_KEPT);
    let drop = reports
        .iter()
        .filter(|(id, report)| **id != current && finished(report))
        .map(|(id, _)| id.clone())
        .take(extra)
        .collect::<Vec<_>>();
    for id in drop {
        reports.remove(&id);
    }
}

fn publish_move_report(shared: &Shared, report: BlockMoveReport) {
    let changed = {
        let mut reports = shared.block_move_reports.lock().unwrap();
        let changed = reports
            .get(&report.move_id)
            .is_none_or(|previous| !same_visible_move_report(previous, &report));
        remember_move_report(&mut reports, report.clone());
        changed
    };
    if changed {
        (shared.sink)(vec![VaultEvent::BlockMoveUpdated {
            report: Box::new(report),
        }]);
    }
}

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
        let path = store_dir.join(INDEX_FILE);
        let storage_paths = StoragePaths {
            data_dir: data_dir.clone(),
            settings_dir: settings_dir.clone(),
            store_dir: Some(store_dir.clone()),
            key: identity.key.clone(),
        };
        let sync_settings = crate::storage::SyncSettings::load(&settings_dir);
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
        let catalog = Arc::new(Catalog::open(
            &root,
            &Catalog::device_state_path_for(&path),
        )?);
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
        let mut opened = index.sync_with_catalog(&vault, &catalog)?;
        opened.rebuilt = rebuilt.clone();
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
            touched: Mutex::new(HashSet::new()),
            watcher_gate: Mutex::new(()),
            last_report: Mutex::new(None),
            block_move_reports: Mutex::new(
                recovered_block_moves
                    .iter()
                    .cloned()
                    .map(|report| (report.move_id.clone(), report))
                    .collect(),
            ),
            query_subscriptions: Mutex::new(HashMap::new()),
            storage_diagnostics: RwLock::new(storage_diagnostics),
            conflict_patterns: RwLock::new(conflict_patterns),
            storage: storage_paths,
            identity_diagnostic: None,
            read_only: false,
            published: RwLock::new(()),
        });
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
            touched: Mutex::new(HashSet::new()),
            watcher_gate: Mutex::new(()),
            last_report: Mutex::new(None),
            block_move_reports: Mutex::new(HashMap::new()),
            query_subscriptions: Mutex::new(HashMap::new()),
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
                        if !settings_events.is_empty() {
                            (shared.sink)(settings_events);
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

    /// Collects vault, indexed metadata, schema-file, layout, and rule-runtime problems for W1.
    pub fn workspace_problems(
        &self,
        today: &str,
    ) -> Result<Vec<crate::metadata::WorkspaceProblem>> {
        let _published = self.shared.published.read().unwrap();
        let mut problems = self
            .shared
            .diagnostics()
            .into_iter()
            .map(|diagnostic| {
                let code = serde_json::to_value(diagnostic.kind)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_string))
                    .unwrap_or_else(|| "workspace_diagnostic".into());
                crate::metadata::WorkspaceProblem {
                    path: diagnostic.path,
                    code,
                    message: diagnostic.message,
                    severity: None,
                    key: None,
                }
            })
            .collect::<Vec<_>>();

        for schema in crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)? {
            for diagnostic in schema.diagnostics {
                let severity = match diagnostic.severity {
                    crate::metadata::SchemaSeverity::Error => {
                        Some(crate::metadata::DiagnosticSeverity::Error)
                    }
                    crate::metadata::SchemaSeverity::Warning => {
                        Some(crate::metadata::DiagnosticSeverity::Warning)
                    }
                    crate::metadata::SchemaSeverity::Info => {
                        Some(crate::metadata::DiagnosticSeverity::Info)
                    }
                };
                problems.push(crate::metadata::WorkspaceProblem {
                    path: schema.path.clone(),
                    code: diagnostic.code,
                    message: diagnostic.message,
                    severity,
                    key: None,
                });
            }
        }

        let layouts = self.layouts();
        let documents = layouts.layouts.iter().flat_map(|layout| {
            let file = format!(".notes-app/layouts/{}.json", layout.spec.id);
            layout.diagnostics.iter().map(move |diagnostic| {
                let message = format!("{} ({})", diagnostic.message, diagnostic.path);
                (file.clone(), diagnostic.code.clone(), message)
            })
        });
        let files = layouts.diagnostics.iter().map(|diagnostic| {
            (
                diagnostic.path.clone(),
                diagnostic.code.clone(),
                diagnostic.message.clone(),
            )
        });
        problems.extend(files.chain(documents).map(|(path, code, message)| {
            crate::metadata::WorkspaceProblem {
                path,
                code,
                message,
                severity: Some(crate::metadata::DiagnosticSeverity::Warning),
                key: None,
            }
        }));

        let vault = self.vault();
        let reader = self.shared.reader.lock().unwrap();
        problems.extend(reader.workspace_metadata_problems()?);
        for failure in reader.rule_failure_summaries(&vault, today)? {
            problems.push(crate::metadata::WorkspaceProblem {
                path: failure.path,
                code: "rule_runtime_failure".into(),
                message: format!(
                    "Rule '{}' failed on {} notes (line {}).",
                    failure.rule_id, failure.failed_notes, failure.line
                ),
                severity: Some(crate::metadata::DiagnosticSeverity::Warning),
                key: None,
            });
        }
        problems.sort_by(|left, right| {
            left.path
                .cmp(&right.path)
                .then_with(|| left.code.cmp(&right.code))
                .then_with(|| left.key.cmp(&right.key))
                .then_with(|| left.message.cmp(&right.message))
        });
        Ok(problems)
    }

    /// Returns catalog, schema, and sync-copy conflicts for the W1 Conflicts panel.
    pub fn workspace_conflicts(&self) -> Result<Vec<crate::metadata::WorkspaceConflict>> {
        use crate::metadata::WorkspaceConflict;

        let _published = self.shared.published.read().unwrap();
        let mut conflicts = self
            .shared
            .catalog
            .all_app_properties()
            .into_iter()
            .filter(|entry| entry.state.conflicted)
            .map(|entry| WorkspaceConflict::AppProperty {
                entity: entry.entity,
                key: entry.key,
                value: entry.state.value,
                present: entry.state.present,
                heads: entry.state.heads,
            })
            .collect::<Vec<_>>();

        for schema in crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)? {
            if schema.state == crate::metadata::SchemaState::Conflict {
                conflicts.push(WorkspaceConflict::Schema {
                    schema_id: schema.schema_id,
                    path: schema.path,
                    working_hash: schema.working_hash,
                    heads: schema.heads,
                });
            }
        }

        let candidates = self.vault().conflict_candidates().to_vec();
        let reader = self.shared.reader.lock().unwrap();
        for candidate in candidates {
            let copy_hash = reader.indexed_hash(&candidate.copy).ok().flatten();
            let original_hash = reader.indexed_hash(&candidate.original).ok().flatten();
            if let (Some(copy_hash), Some(original_hash)) = (copy_hash, original_hash)
                && copy_hash != original_hash
            {
                conflicts.push(WorkspaceConflict::SyncCopy {
                    copy: candidate.copy,
                    original: candidate.original,
                    provider: candidate.provider,
                });
            }
        }
        conflicts.sort_by_key(|conflict| serde_json::to_string(conflict).unwrap_or_default());
        Ok(conflicts)
    }

    pub fn note_identity_reviews(&self) -> Result<Vec<NoteIdentityReview>> {
        let dismissed = self.shared.dismissed_reviews.lock().unwrap().clone();
        Ok(self
            .current_note_identity_reviews()?
            .into_iter()
            .filter(|review| !dismissed.contains(&note_review_dismissal(review)))
            .collect())
    }

    fn current_note_identity_reviews(&self) -> Result<Vec<NoteIdentityReview>> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        let current_paths = vault
            .notes()
            .map(|note| note.path.clone())
            .collect::<HashSet<_>>();
        let app_properties = self.shared.catalog.all_app_properties();
        let mut reviews = Vec::new();
        for identity in self.shared.catalog.note_identity_records() {
            if (!identity.orphaned && current_paths.contains(&identity.path))
                || !app_properties.iter().any(|entry| {
                    entry.entity == identity.id
                        && (entry.state.value.is_some() || entry.state.conflicted)
                })
            {
                continue;
            }
            let mut candidate_paths = Vec::new();
            if identity.orphaned && current_paths.contains(&identity.path) {
                candidate_paths.push(identity.path.clone());
            }
            if let Some(expected_hash) = identity.content_hash.as_deref() {
                for note in vault.notes() {
                    if !candidate_paths.contains(&note.path)
                        && vault
                            .note_revision(&note.path)
                            .is_ok_and(|revision| revision.hash == expected_hash)
                    {
                        candidate_paths.push(note.path.clone());
                    }
                }
            }
            candidate_paths.sort();
            reviews.push(NoteIdentityReview {
                note_id: identity.id,
                from_path: identity.path,
                candidate_paths,
            });
        }
        reviews.sort_by(|a, b| a.from_path.cmp(&b.from_path));
        Ok(reviews)
    }

    /// Dismisses one note relink review only while its displayed candidates are current.
    pub fn dismiss_note_identity_review(
        &self,
        note_id: &str,
        candidate_paths: &[String],
    ) -> Result<()> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        let review = self
            .current_note_identity_reviews()?
            .into_iter()
            .find(|review| review.note_id == note_id)
            .ok_or_else(|| Error::Catalog("note identity review is no longer available".into()))?;
        let dismissal = note_review_dismissal(&review);
        let expected = DismissedReview::new(
            DismissedReviewKind::NoteRelink,
            note_id.to_string(),
            candidate_paths.to_vec(),
        );
        if dismissal != expected {
            return Err(Error::StalePlan(
                "note identity review candidates changed; refresh the review".into(),
            ));
        }
        self.persist_review_dismissal(dismissal)?;
        Ok(())
    }

    /// Confirms an external note move only when the selected path is the sole current
    /// content match. Changed candidates or ambiguous matches leave the old identity intact.
    pub fn relink_note_identity(&self, from_path: &str, to_path: &str) -> Result<String> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        let review = self
            .note_identity_reviews()?
            .into_iter()
            .find(|review| review.from_path == from_path)
            .ok_or_else(|| {
                Error::Catalog("orphaned note identity is no longer available".into())
            })?;
        if review.candidate_paths.as_slice() != [to_path] {
            return Err(Error::StalePlan(
                "the selected note is no longer the unique content match".into(),
            ));
        }
        let _save = self.shared.save_lock.lock().unwrap();
        let id = self
            .shared
            .catalog
            .relink_note_identity(from_path, to_path)?;
        self.enqueue(Job::Reconcile);
        Ok(id)
    }

    pub fn render_note(&self, path: &str) -> Result<RenderedNote> {
        self.vault().render_note(path)
    }

    /// Loads one note's editable source on demand, with the revision it was read from.
    pub fn read_note_source(&self, path: &str) -> Result<NoteSource> {
        let mut source = self.vault().read_note_source(path)?;
        source.note_entity_id = self.note_identity_id(path)?;
        source.vault_read_only = self.shared.read_only;
        Ok(source)
    }

    /// Reads a direct Markdown property from the current note revision. The CLI uses the
    /// returned revision to bind a `--replace` confirmation to the bytes it inspected.
    fn direct_property_value(
        &self,
        path: &str,
        target: &crate::metadata::PropertyTarget,
        key: &str,
    ) -> Result<(Revision, Option<Value>, Option<String>)> {
        let file = self.vault().read_note(path)?;
        let revision = file.revision.clone();
        let source = file
            .text()
            .ok_or_else(|| Error::InvalidEncoding(path.to_string()))?;
        self.shared.catalog.refresh()?;
        let analysis = analyze(source);
        let fingerprints = block_fingerprints(path, source, &analysis);
        let block_ids = self
            .shared
            .catalog
            .identities_or_provisional(&fingerprints)?;
        let metadata = crate::metadata::extract_properties(source, &analysis, &block_ids);
        let body_tags = analysis
            .tags
            .iter()
            .map(|tag| tag.name.clone())
            .collect::<Vec<_>>();
        let schemas = crate::metadata::SchemaRegistry::load(&self.shared.root)?;
        let resolved = schemas.resolve_with_tags(path, &metadata.properties, &body_tags);
        let storage = resolved.fields.iter().find_map(|(field_key, field)| {
            field_key
                .eq_ignore_ascii_case(key)
                .then_some(field.storage.clone())
        });
        let target_block = match target {
            crate::metadata::PropertyTarget::File => None,
            crate::metadata::PropertyTarget::Block(block_id) => {
                Some(self.shared.catalog.resolve_identity(block_id)?)
            }
        };
        let mut matches = metadata.properties.into_iter().filter(|property| {
            property.key.eq_ignore_ascii_case(key)
                && match (&target_block, &property.block_id) {
                    (None, None) => true,
                    (Some(target), Some(block_id)) => self
                        .shared
                        .catalog
                        .resolve_identity(block_id)
                        .is_ok_and(|block_id| &block_id == target),
                    _ => false,
                }
        });
        let value = matches.next().map(|property| property.value);
        if matches.next().is_some() {
            return Err(Error::UnsafePatch(format!(
                "property '{key}' is duplicated in the requested scope"
            )));
        }
        Ok((revision, value, storage))
    }

    /// Returns the indexed catalog identity for a note without minting one. A note that
    /// has not reached the index yet uses its vault-relative path as a temporary session key.
    pub fn note_identity_id(&self, path: &str) -> Result<Option<String>> {
        let _published = self.shared.published.read().unwrap();
        self.shared.catalog.refresh()?;
        Ok(self
            .shared
            .catalog
            .note_identity_for_path(path)
            .map(|identity| identity.id))
    }

    /// The IDs of the schemas the indexed note matches, in matching order (D10).
    pub fn note_schema_ids(&self, path: &str) -> Result<Vec<String>> {
        let _published = self.shared.published.read().unwrap();
        self.shared.reader.lock().unwrap().note_schema_ids(path)
    }

    /// Resolves a pinned layout note ID to its current indexed path without minting or
    /// repairing an identity. Missing paths remain unavailable until the person relinks.
    pub fn note_identity_path(&self, note_id: &str) -> Result<Option<String>> {
        let _published = self.shared.published.read().unwrap();
        self.shared.catalog.refresh()?;
        let Some(identity) = self
            .shared
            .catalog
            .note_identity_records()
            .into_iter()
            .find(|identity| identity.id == note_id && !identity.orphaned)
        else {
            return Ok(None);
        };
        let vault = self.vault();
        Ok(vault
            .lookup(&identity.path)
            .is_ok_and(|entry| entry.kind == crate::vault::EntryKind::Note)
            .then_some(identity.path))
    }

    /// Resolves a pinned block ID to the current note path without minting or repairing an identity.
    pub fn block_identity_path(&self, block_id: &str) -> Result<Option<String>> {
        let _published = self.shared.published.read().unwrap();
        self.shared.catalog.refresh()?;
        let canonical_id = self.shared.catalog.resolve_identity(block_id)?;
        let location = self
            .shared
            .reader
            .lock()
            .unwrap()
            .block_location(&canonical_id)?;
        let Some(location) = location else {
            return Ok(None);
        };
        let vault = self.vault();
        Ok(vault
            .lookup(&location.path)
            .is_ok_and(|entry| entry.kind == crate::vault::EntryKind::Note)
            .then_some(location.path))
    }

    /// Opens (or restarts) the live parse for an editor session (7.2). `source` is the
    /// session's exact text when it is not the file on disk (a restored draft); otherwise
    /// the note is read.
    pub fn live_open(
        &self,
        key: &str,
        path: &str,
        source: Option<&str>,
        revision: u32,
    ) -> Result<crate::live::LiveParse> {
        let (base_source, source) = match source {
            Some(source) => {
                let base = self
                    .vault()
                    .read_note(path)
                    .ok()
                    .and_then(|file| file.text().map(str::to_string))
                    .unwrap_or_else(|| source.to_string());
                (base, source.to_string())
            }
            None => {
                let note = self.read_note_source(path)?;
                if note.lossy {
                    return Err(Error::InvalidEncoding(path.to_string()));
                }
                (note.text.clone(), note.text)
            }
        };
        let doc = crate::live::LiveDoc::new(&source, revision)?;
        let note_key = self
            .note_identity_id(path)?
            .unwrap_or_else(|| path.to_string());
        let _save = self.shared.save_lock.lock().unwrap();
        self.live.lock().unwrap().remove(key);
        let parse = doc.parse();
        self.live.lock().unwrap().insert(
            key.to_string(),
            LiveSession {
                path: path.to_string(),
                note_key,
                doc,
                base_source,
            },
        );
        Ok(parse)
    }

    /// Applies the session's coalesced edit batches and reparses (D44). The parse is
    /// tagged with `revision`; a feed that is not newer is refused as stale.
    pub fn live_edit(
        &self,
        key: &str,
        revision: u32,
        batches: &[Vec<crate::source_offset::SourceEdit>],
    ) -> Result<crate::live::LiveParse> {
        let _save = self.shared.save_lock.lock().unwrap();
        let mut docs = self.live.lock().unwrap();
        let session = docs
            .get_mut(key)
            .ok_or_else(|| Error::Live(format!("no live document is open for {key}")))?;
        session.doc.apply(batches, revision)?;
        Ok(session.doc.parse())
    }

    /// The live parse as it stands, without new edits.
    pub fn live_parse(&self, key: &str) -> Result<crate::live::LiveParse> {
        let docs = self.live.lock().unwrap();
        docs.get(key)
            .map(|session| session.doc.parse())
            .ok_or_else(|| Error::Live(format!("no live document is open for {key}")))
    }

    /// Resolves a canonical block ID against the exact text held by an open live session.
    /// Saved-index ordinals can be stale by the time a mirror opens or the note changes.
    pub fn live_block_ordinal(
        &self,
        key: &str,
        path: &str,
        block_id: &str,
    ) -> Result<(u32, Option<u32>)> {
        let (revision, source, parse) = self
            .live
            .lock()
            .unwrap()
            .get(key)
            .map(|session| {
                let doc = &session.doc;
                (doc.revision(), doc.source().to_string(), doc.parse())
            })
            .ok_or_else(|| Error::Live(format!("no live document is open for {key}")))?;
        let _published = self.shared.published.read().unwrap();
        self.shared.catalog.refresh()?;
        let canonical = self.shared.catalog.resolve_identity(block_id)?;
        let cached_range = {
            let docs = self.live.lock().unwrap();
            let Some(doc) = docs.get(key).map(|session| &session.doc) else {
                return Err(Error::Live(format!("no live document is open for {key}")));
            };
            if doc.revision() != revision {
                return Ok((revision, None));
            }
            doc.block_identity_range(&canonical)
        };
        if let Some((from, to)) = cached_range {
            let mut matches = parse
                .blocks
                .iter()
                .filter(|block| block.from == from && block.to == to)
                .map(|block| block.ordinal);
            if let Some(ordinal) = matches.next().filter(|_| matches.next().is_none()) {
                return Ok((revision, Some(ordinal)));
            }
        }
        let analysis = crate::markdown::analyze(&source);
        let fingerprints = crate::metadata::block_fingerprints(path, &source, &analysis);
        let identities = self
            .shared
            .catalog
            .identities_or_provisional(&fingerprints)?;
        let mut found = None;
        for (ordinal, identity) in identities.iter().enumerate() {
            let resolves = self.shared.catalog.resolve_identity(identity)? == canonical;
            match (resolves, found) {
                (true, Some(_)) => return Ok((revision, None)),
                (true, None) => found = Some(ordinal as u32),
                (false, _) => {}
            }
        }
        if let Some(ordinal) = found
            && let Some(block) = parse.blocks.iter().find(|block| block.ordinal == ordinal)
        {
            let mut docs = self.live.lock().unwrap();
            let Some(doc) = docs.get_mut(key).map(|session| &mut session.doc) else {
                return Err(Error::Live(format!("no live document is open for {key}")));
            };
            if doc.revision() == revision {
                doc.bind_block_identity(canonical, block.from, block.to);
            }
        }
        Ok((revision, found))
    }

    pub fn live_close(&self, key: &str) {
        let _save = self.shared.save_lock.lock().unwrap();
        self.live.lock().unwrap().remove(key);
    }

    /// The body of the fenced `view` block a request names in its core-parsed live
    /// revision (D132). `None` when no such block exists.
    fn view_block_body(
        &self,
        target: &crate::view_block::ViewBlockTarget,
    ) -> std::result::Result<Option<String>, crate::view_block::ViewBlockError> {
        use crate::view_block::{VIEW_FENCE_INFO, ViewBlockTarget};
        match target {
            ViewBlockTarget::Live {
                note_id,
                rev,
                block_ordinal,
            } => {
                let docs = self.live.lock().unwrap();
                let doc = docs.get(note_id).ok_or_else(|| {
                    Error::Live(format!("no live document is open for {note_id}"))
                })?;
                let current = doc.doc.revision();
                if current != *rev {
                    return Err(crate::view_block::ViewBlockError::RevisionConflict {
                        requested: *rev,
                        current,
                    });
                }
                Ok(
                    crate::markdown::fenced_code_blocks(doc.doc.source(), VIEW_FENCE_INFO)
                        .into_iter()
                        .nth(*block_ordinal as usize)
                        .map(|block| block.body),
                )
            }
        }
    }

    /// Resolves a block body to the spec it draws: an inline spec completed with the
    /// in-memory defaults, or a saved view by ID (D99).
    fn view_block_spec(
        &self,
        body: &str,
    ) -> Result<
        std::result::Result<
            crate::view_block::ResolvedViewBlock,
            crate::view_block::ViewBlockDiagnostic,
        >,
    > {
        use crate::view_block::{
            ResolvedViewBlock, ViewBlockBody, ViewBlockDiagnostic, ViewBlockSeverity,
        };
        Ok(match crate::view_block::parse_view_block(body) {
            Err(diagnostic) => Err(diagnostic),
            Ok(ViewBlockBody::Inline {
                spec,
                caption,
                diagnostics,
            }) => {
                let mut view = *spec;
                view.resolve_tree_defaults(
                    &crate::predicates::PredicateRegistry::load(&self.shared.root)
                        .unwrap_or_default(),
                );
                Ok(ResolvedViewBlock {
                    view,
                    inline: true,
                    caption,
                    diagnostics,
                })
            }
            Ok(ViewBlockBody::Saved(id)) => match self.saved_views()?.get(&id) {
                Some(view) => Ok(ResolvedViewBlock {
                    view: view.clone(),
                    inline: false,
                    caption: Some(view.name.clone()),
                    diagnostics: Vec::new(),
                }),
                None => Err(ViewBlockDiagnostic {
                    severity: ViewBlockSeverity::Warning,
                    code: "view_block_unknown_view".into(),
                    message: format!(
                        "No saved view called \u{201c}{id}\u{201d}, or its file is invalid."
                    ),
                }),
            },
        })
    }

    /// Runs a fenced `view` block (6.3, D99). The body comes from the session's live
    /// document or the saved file, so the renderer never supplies a spec or formula text.
    /// The note holding the block is the reference note. A session sort applies to this
    /// run only. Nothing is written.
    pub fn run_view_block(
        &self,
        request: &crate::view_block::ViewBlockRequest,
    ) -> crate::view_block::ViewBlockRunOutcome {
        use crate::view_block::{ViewBlockDiagnostic, ViewBlockResult, ViewBlockSeverity};

        let Some(body) = self.view_block_body(&request.target)? else {
            return Ok(ViewBlockResult::Problem {
                body: None,
                diagnostic: ViewBlockDiagnostic {
                    severity: ViewBlockSeverity::Warning,
                    code: "view_block_missing".into(),
                    message: "This view block is not in the note's current parse.".into(),
                },
            });
        };
        let crate::view_block::ResolvedViewBlock {
            mut view,
            inline,
            caption,
            diagnostics,
        } = match self.view_block_spec(&body)? {
            Ok(resolved) => resolved,
            Err(diagnostic) => {
                return Ok(ViewBlockResult::Problem {
                    body: Some(body),
                    diagnostic,
                });
            }
        };
        let mut overrides = None;
        if let Some(sort) = request.sort.clone().filter(|sort| !sort.is_empty()) {
            view.sort = sort;
            overrides = Some(crate::views::SavedViewOverrides {
                fields: view.fields.clone(),
                sort: view.sort.clone(),
            });
        }
        let run = crate::views::SavedViewRequest {
            id: view.id.clone(),
            focused_note: Some(request.path.clone()),
            cursor: request.cursor.clone(),
            page_size: request.page_size,
            today: request.today.clone(),
            view: inline.then(|| view.clone()),
            overrides,
        };
        match self.run_saved_view(&run) {
            Ok(result) => Ok(ViewBlockResult::Ready {
                body,
                caption,
                inline,
                view: Box::new(view),
                result: Box::new(result),
                diagnostics,
            }),
            Err(Error::InvalidQuery(message)) => Ok(ViewBlockResult::Problem {
                body: Some(body),
                diagnostic: ViewBlockDiagnostic {
                    severity: ViewBlockSeverity::Warning,
                    code: "view_block_query".into(),
                    message,
                },
            }),
            Err(error) => Err(error.into()),
        }
    }

    /// Save as view on an inline view block (D99): writes `.notes-app/views/<id>.json`
    /// with a generated ID, the columns as drawn now as an explicit `fields` list (D96),
    /// and the session sort when there is one. The block is left as it is, and no existing
    /// view file is replaced.
    pub fn save_view_block(
        &self,
        request: &crate::view_block::ViewBlockSaveRequest,
    ) -> crate::view_block::ViewBlockSaveOutcome {
        let body = self.view_block_body(&request.target)?.ok_or_else(|| {
            Error::InvalidQuery("this view block is not in the note's current parse".into())
        })?;
        self.writable()?;
        let crate::view_block::ResolvedViewBlock {
            mut view,
            inline,
            caption,
            ..
        } = self
            .view_block_spec(&body)?
            .map_err(|diagnostic| Error::InvalidQuery(diagnostic.message))?;
        if !inline {
            return Err(
                Error::InvalidQuery("this view block already draws a saved view".into()).into(),
            );
        }
        if let Some(sort) = request.sort.clone().filter(|sort| !sort.is_empty()) {
            view.sort = sort;
        }
        let drawn = self.run_saved_view(&crate::views::SavedViewRequest {
            id: view.id.clone(),
            focused_note: Some(request.path.clone()),
            cursor: None,
            page_size: 1,
            today: request.today.clone(),
            view: Some(view.clone()),
            overrides: None,
        })?;
        view.fields = drawn.fields;
        view.name = caption.clone().unwrap_or_else(|| "View".into());
        for id in crate::view_block::generated_view_ids(caption.as_deref()) {
            view.id = id;
            match self.save_saved_view(crate::views::SavedViewSaveRequest {
                view: view.clone(),
                expected_hash: None,
            }) {
                Err(Error::StalePlan(_)) => continue,
                result => return result.map_err(Into::into),
            }
        }
        Err(Error::StalePlan(
            "every generated ID for this view is taken; give the block a different name".into(),
        )
        .into())
    }

    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Hit>> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        let reader = self.shared.reader.lock().unwrap();
        search(&vault, &reader, query, limit)
    }

    /// Resolves a note or attachment target. Note fragments are looked up in the index;
    /// attachments resolve to their vault-relative path without a fragment line.
    pub fn resolve_link(&self, target: &str) -> Result<Option<LinkTarget>> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        let Some(entry) = vault.resolve_link(target) else {
            return Ok(None);
        };
        let (line, fragment_missing) = if entry.kind == EntryKind::Attachment {
            (None, false)
        } else {
            let fragment = target
                .split('|')
                .next()
                .unwrap_or("")
                .split_once('#')
                .map(|(_, f)| f.trim());
            match fragment.filter(|f| !f.is_empty()) {
                None => (None, false),
                Some(f) => {
                    let line = self
                        .shared
                        .reader
                        .lock()
                        .unwrap()
                        .fragment_line(&entry.path, f)?;
                    (line, line.is_none())
                }
            }
        };
        Ok(Some(LinkTarget {
            path: entry.path.clone(),
            line,
            fragment_missing,
        }))
    }

    /// Lists indexed links that currently resolve to the note at `path`.
    pub fn backlinks(&self, path: &str) -> Result<Vec<Backlink>> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        self.shared.reader.lock().unwrap().backlinks(&vault, path)
    }

    pub fn tags(&self) -> Result<Vec<TagCount>> {
        self.shared.reader.lock().unwrap().tags()
    }

    pub fn notes_with_tag(&self, tag: &str) -> Result<Vec<String>> {
        self.shared.reader.lock().unwrap().notes_with_tag(tag)
    }

    pub fn suggest_links(&self, query: &str, limit: usize) -> Result<Vec<LinkSuggestion>> {
        self.shared
            .reader
            .lock()
            .unwrap()
            .suggest_links(query, limit)
    }

    pub fn suggest_links_for_note(
        &self,
        current_note: &str,
        field: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<LinkSuggestion>> {
        self.shared
            .reader
            .lock()
            .unwrap()
            .suggest_links_for_note(current_note, field, query, limit)
    }

    pub fn suggest_links_for_property(
        &self,
        current_note: &str,
        field: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<LinkSuggestion>> {
        let _published = self.shared.published.read().unwrap();
        let predicates = crate::predicates::PredicateRegistry::load(&self.shared.root)
            .map_err(|error| crate::Error::Catalog(error.to_string()))?;
        let range = predicates
            .definitions
            .get(field)
            .map(|predicate| predicate.range.clone())
            .unwrap_or_default();
        let reader = self.shared.reader.lock().unwrap();
        reader.suggest_links_in_range(current_note, field, query, limit, &range)
    }

    pub fn anchors(&self, path: &str) -> Result<NoteAnchors> {
        self.shared.reader.lock().unwrap().anchors(path)
    }

    pub fn blocks(&self, path: &str) -> Result<crate::index::NoteBlocks> {
        self.shared.reader.lock().unwrap().blocks(path)
    }

    /// Resolve a fragment to the identity and portable location hint the editor needs
    /// to bind an embed to the current LiveDoc. Block identities follow catalog aliases;
    /// source offsets are deliberately not returned from the saved index.
    pub fn embed_slice(
        &self,
        path: &str,
        fragment: &str,
    ) -> Result<Option<crate::index::EmbedSlice>> {
        let _published = self.shared.published.read().unwrap();
        let blocks = self.shared.reader.lock().unwrap().blocks(path)?.blocks;
        if let Some(id) = fragment.strip_prefix('^') {
            let anchored = blocks
                .iter()
                .filter(|block| {
                    block
                        .authored_anchor
                        .as_deref()
                        .is_some_and(|a| a.eq_ignore_ascii_case(id))
                })
                .collect::<Vec<_>>();
            if let Some(block) = anchored.first() {
                return Ok(Some(crate::index::EmbedSlice {
                    block_id: Some(block.block.block_id.clone()),
                    ordinal: None,
                    anchor: block.authored_anchor.clone(),
                    heading_path: None,
                    line: Some(block.line),
                    ambiguous: false,
                }));
            }

            self.shared.catalog.refresh()?;
            let canonical = self.shared.catalog.resolve_identity(id)?;
            let matches = blocks
                .iter()
                .filter(|block| {
                    self.shared
                        .catalog
                        .resolve_identity(&block.block.block_id)
                        .ok()
                        .as_deref()
                        == Some(canonical.as_str())
                })
                .collect::<Vec<_>>();
            let [block] = matches.as_slice() else {
                return Ok((!matches.is_empty()).then_some(crate::index::EmbedSlice {
                    block_id: None,
                    ordinal: None,
                    anchor: None,
                    heading_path: None,
                    line: None,
                    ambiguous: true,
                }));
            };
            let ordinal = if block.authored_anchor.is_none() {
                self.shared
                    .reader
                    .lock()
                    .unwrap()
                    .block_location(&block.block.block_id)?
                    .map(|location| location.ordinal)
            } else {
                None
            };
            return Ok(Some(crate::index::EmbedSlice {
                block_id: Some(block.block.block_id.clone()),
                ordinal,
                anchor: block.authored_anchor.clone(),
                heading_path: None,
                line: Some(block.line),
                ambiguous: false,
            }));
        }

        let heading = fragment.trim();
        let matched = blocks.iter().find(|block| {
            block.kind == "heading"
                && block.heading_path.as_deref().is_some_and(|path| {
                    path.eq_ignore_ascii_case(heading)
                        || path
                            .rsplit('#')
                            .next()
                            .is_some_and(|last| last.eq_ignore_ascii_case(heading))
                })
        });
        let Some(block) = matched else {
            return Ok(None);
        };
        Ok(Some(crate::index::EmbedSlice {
            block_id: Some(block.block.block_id.clone()),
            ordinal: None,
            anchor: None,
            heading_path: block.heading_path.clone(),
            line: Some(block.line),
            ambiguous: false,
        }))
    }

    /// Runs a typed query against one published index and vault snapshot.
    pub fn query(&self, request: &QueryRequest) -> Result<crate::query::QueryPage> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.shared.vault.read().unwrap().clone();
        let page = self.shared.reader.lock().unwrap().query(&vault, request)?;
        Ok(if self.shared.index_building.load(Ordering::SeqCst) {
            mark_query_page_refreshing(page)
        } else {
            page
        })
    }

    /// Registers a live query and returns its first page. Holding the publication read
    /// lock through registration ensures the next index pass either precedes this result
    /// or publishes a delta after it; no update can be lost in between. A note-scoped
    /// block subscription reads every page so styling covers the whole note.
    pub fn query_subscribe(&self, request: QueryRequest) -> Result<QuerySubscription> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.shared.vault.read().unwrap().clone();
        let reader = self.shared.reader.lock().unwrap();
        let initial = if request.scope == crate::query::QueryScope::Blocks && request.note.is_some()
        {
            reader.query_all_pages(&vault, &request)?
        } else {
            reader.query(&vault, &request)?
        };
        drop(reader);
        let initial = if self.shared.index_building.load(Ordering::SeqCst) {
            mark_query_page_refreshing(initial)
        } else {
            initial
        };
        let subscription_id = uuid::Uuid::new_v4().to_string();
        self.shared.query_subscriptions.lock().unwrap().insert(
            subscription_id.clone(),
            QuerySubscriptionState {
                request,
                rows: query_rows(initial.rows.clone()),
            },
        );
        Ok(QuerySubscription {
            subscription_id,
            initial,
        })
    }

    pub fn query_unsubscribe(&self, subscription_id: &str) -> bool {
        self.shared
            .query_subscriptions
            .lock()
            .unwrap()
            .remove(subscription_id)
            .is_some()
    }

    pub fn saved_views(&self) -> Result<crate::views::SavedViewRegistry> {
        let _directory = saved_view_directory(&self.shared.root, false)?;
        Ok(crate::views::SavedViewRegistry::load(&self.shared.root))
    }

    /// Reads declared workspace layouts from the vault. This is also available in
    /// a read-only session; the registry reports invalid entries without writing.
    pub fn layouts(&self) -> crate::layouts::LayoutRegistry {
        crate::layouts::LayoutRegistry::load(&self.shared.root)
    }

    /// Reads the synced keymap overlay in writable and read-only sessions.
    pub fn keymap(&self) -> crate::keymap::KeymapFile {
        crate::keymap::KeymapFile::load(&self.shared.root)
    }

    /// Saves one declared layout without merging a concurrent or external edit.
    pub fn save_layout(
        &self,
        request: crate::layouts::LayoutSaveRequest,
    ) -> Result<crate::layouts::LayoutDocument> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let (document, bytes) = crate::layouts::encode_layout_for_save(&request.id, &request.raw)
            .map_err(Error::InvalidQuery)?;
        let directory = match request.expected_hash.as_deref() {
            None => crate::layouts::ensure_layout_directory(&self.shared.root)?,
            Some(_) => crate::layouts::layout_directory(&self.shared.root)
                .map_err(|diagnostic| Error::UnsafePatch(diagnostic.message))?
                .ok_or_else(|| {
                    Error::StalePlan(format!(
                        "layout '{}' was removed since it was read",
                        request.id
                    ))
                })?,
        };
        let path = directory.join(format!("{}.json", request.id));

        match request.expected_hash.as_deref() {
            None => {
                match fs::symlink_metadata(&path) {
                    Ok(_) => {
                        return Err(Error::StalePlan(format!(
                            "layout '{}' already exists",
                            request.id
                        )));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(source) => return Err(Error::Io { path, source }),
                }
                write_new_layout(&path, &directory, &request.id, &bytes)?;
            }
            Some(expected_hash) => {
                let current = match crate::layouts::read_layout(&self.shared.root, &request.id) {
                    Ok(current) => current,
                    Err(message) if message == "layout file is missing" => {
                        return Err(Error::StalePlan(format!(
                            "layout '{}' was removed since it was read",
                            request.id
                        )));
                    }
                    Err(message) => return Err(Error::UnsafePatch(message)),
                };
                if current.hash != expected_hash {
                    return Err(Error::StalePlan(format!(
                        "layout '{}' changed since it was read",
                        request.id
                    )));
                }
                if current.read_only {
                    return Err(Error::UnsafePatch(format!(
                        "layout '{}' has a newer format and cannot be rewritten",
                        request.id
                    )));
                }
                if crate::note::write_atomic(&path, &bytes, expected_hash)
                    .map_err(|source| Error::Io {
                        path: path.clone(),
                        source,
                    })?
                    .is_some()
                {
                    return Err(Error::StalePlan(format!(
                        "layout '{}' changed while it was being saved",
                        request.id
                    )));
                }
            }
        }

        let saved = crate::layouts::read_layout(&self.shared.root, &request.id)
            .map_err(Error::InvalidQuery)?;
        debug_assert_eq!(saved.hash, document.hash);
        Ok(saved)
    }

    /// Parses a layout editor's JSON text without losing duplicate-key errors, then saves
    /// through the same revision-checked writer as structured layout changes.
    pub fn save_layout_text(
        &self,
        request: crate::layouts::LayoutSaveTextRequest,
    ) -> Result<crate::layouts::LayoutDocument> {
        let parsed = crate::layouts::parse_layout(request.raw_json.as_bytes(), &request.id)
            .map_err(Error::InvalidQuery)?;
        self.save_layout(crate::layouts::LayoutSaveRequest {
            id: request.id,
            raw: parsed.raw,
            expected_hash: request.expected_hash,
        })
    }

    pub fn read_saved_view(&self, id: &str) -> Result<crate::views::SavedViewDocument> {
        let path = crate::views::SavedViewSpec::path_in(&self.shared.root, id)
            .map_err(Error::InvalidQuery)?;
        let registry = self.saved_views()?;
        let view = registry.get(id).cloned().ok_or_else(|| {
            Error::InvalidQuery(format!("saved view '{id}' is missing or invalid"))
        })?;
        let bytes = saved_view_file(&path)?;
        Ok(crate::views::SavedViewDocument {
            view,
            hash: saved_view_hash(&bytes),
        })
    }

    pub fn validate_saved_view(
        &self,
        view: &crate::views::SavedViewSpec,
    ) -> crate::views::SavedViewValidation {
        match view.validate() {
            Ok(()) => crate::views::SavedViewValidation {
                valid: true,
                errors: Vec::new(),
            },
            Err(message) => crate::views::SavedViewValidation {
                valid: false,
                errors: vec![message],
            },
        }
    }

    /// Saves a view only after validating the typed spec and checking the hash the caller
    /// read. Creation uses a no-replace hard link; updates use the same final hash check as
    /// note writes and atomically replace the old file.
    pub fn save_saved_view(
        &self,
        request: crate::views::SavedViewSaveRequest,
    ) -> Result<crate::views::SavedViewDocument> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let crate::views::SavedViewSaveRequest {
            mut view,
            expected_hash,
        } = request;
        view.resolve_tree_defaults(
            &crate::predicates::PredicateRegistry::load(&self.shared.root).unwrap_or_default(),
        );
        view.validate().map_err(Error::InvalidQuery)?;
        let directory = saved_view_directory(&self.shared.root, true)?;
        let path = crate::views::SavedViewSpec::path_in(&self.shared.root, &view.id)
            .map_err(Error::InvalidQuery)?;
        let bytes = serde_json::to_vec_pretty(&view)
            .map_err(|error| Error::InvalidQuery(error.to_string()))?;
        let mut bytes = bytes;
        bytes.push(b'\n');

        match expected_hash.as_deref() {
            None => {
                if fs::symlink_metadata(&path).is_ok() {
                    return Err(Error::StalePlan(format!(
                        "saved view '{}' already exists",
                        view.id
                    )));
                }
                let temporary = directory.join(format!(
                    ".{}.{}.{}.tmp",
                    view.id,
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
                    file.write_all(&bytes).map_err(|source| Error::Io {
                        path: temporary.clone(),
                        source,
                    })?;
                    file.sync_all().map_err(|source| Error::Io {
                        path: temporary.clone(),
                        source,
                    })?;
                    fs::hard_link(&temporary, &path).map_err(|source| {
                        if source.kind() == std::io::ErrorKind::AlreadyExists {
                            Error::StalePlan(format!(
                                "saved view '{}' was created by another writer",
                                view.id
                            ))
                        } else {
                            Error::Io {
                                path: path.clone(),
                                source,
                            }
                        }
                    })?;
                    #[cfg(unix)]
                    fs::File::open(&directory)
                        .and_then(|directory| directory.sync_all())
                        .map_err(|source| Error::Io {
                            path: directory.clone(),
                            source,
                        })?;
                    Ok(())
                })();
                let _ = fs::remove_file(&temporary);
                result?;
            }
            Some(expected_hash) => {
                let old_bytes = saved_view_file(&path)?;
                if saved_view_hash(&old_bytes) != expected_hash {
                    return Err(Error::StalePlan(format!(
                        "saved view '{}' changed since it was read",
                        view.id
                    )));
                }
                if crate::note::write_atomic(&path, &bytes, expected_hash)
                    .map_err(|source| Error::Io {
                        path: path.clone(),
                        source,
                    })?
                    .is_some()
                {
                    return Err(Error::StalePlan(format!(
                        "saved view '{}' changed while it was being saved",
                        view.id
                    )));
                }
            }
        }

        Ok(crate::views::SavedViewDocument {
            view,
            hash: saved_view_hash(&bytes),
        })
    }

    pub fn run_saved_view(
        &self,
        request: &crate::views::SavedViewRequest,
    ) -> Result<crate::views::SavedViewResult> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.shared.vault.read().unwrap().clone();
        self.shared
            .reader
            .lock()
            .unwrap()
            .run_saved_view(&vault, request)
    }

    pub fn run_saved_view_cancellable<F>(
        &self,
        request: &crate::views::SavedViewRequest,
        cancelled: F,
    ) -> Result<crate::views::SavedViewResult>
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        let cancelled = Arc::new(cancelled);
        let _published = loop {
            if cancelled() {
                return Err(Error::InvalidQuery("saved view query was cancelled".into()));
            }
            match self.shared.published.try_read() {
                Ok(guard) => break guard,
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(std::sync::TryLockError::Poisoned(error)) => break error.into_inner(),
            }
        };
        let vault = loop {
            if cancelled() {
                return Err(Error::InvalidQuery("saved view query was cancelled".into()));
            }
            match self.shared.vault.try_read() {
                Ok(guard) => break guard.clone(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(std::sync::TryLockError::Poisoned(error)) => break error.into_inner().clone(),
            }
        };
        let reader = loop {
            if cancelled() {
                return Err(Error::InvalidQuery("saved view query was cancelled".into()));
            }
            match self.shared.reader.try_lock() {
                Ok(guard) => break guard,
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(std::sync::TryLockError::Poisoned(error)) => break error.into_inner(),
            }
        };
        if cancelled() {
            return Err(Error::InvalidQuery("saved view query was cancelled".into()));
        }

        run_query_with_cancellation(&reader, Arc::clone(&cancelled), || {
            reader.run_saved_view_cancellable(&vault, request, &|| cancelled())
        })
    }

    fn layout_panel_view_spec(
        &self,
        layout_id: &str,
        panel_id: &str,
    ) -> Result<crate::views::SavedViewSpec> {
        fn find_panels<'a>(
            node: &'a crate::layouts::LayoutNode,
            panel_id: &str,
            found: &mut Vec<&'a crate::layouts::LayoutPanelEntry>,
        ) {
            match node {
                crate::layouts::LayoutNode::Split { children, .. } => {
                    for child in children {
                        find_panels(&child.node, panel_id, found);
                    }
                }
                crate::layouts::LayoutNode::Tabs { panels, .. } => {
                    found.extend(panels.iter().filter(|panel| {
                        !matches!(panel, crate::layouts::LayoutPanelEntry::Placeholder { .. })
                            && panel.id() == Some(panel_id)
                    }));
                }
                crate::layouts::LayoutNode::Placeholder { .. } => {}
            }
        }

        let layout =
            crate::layouts::read_layout(&self.shared.root, layout_id).map_err(|message| {
                Error::InvalidQuery(format!("layout '{layout_id}' could not be read: {message}"))
            })?;
        let mut found = Vec::new();
        find_panels(&layout.spec.root, panel_id, &mut found);
        for dock in &layout.spec.docks {
            find_panels(&dock.root, panel_id, &mut found);
        }
        let panel = match found.as_slice() {
            [panel] => *panel,
            [] => {
                return Err(Error::InvalidQuery(format!(
                    "panel '{panel_id}' is missing from layout '{layout_id}'"
                )));
            }
            _ => {
                return Err(Error::InvalidQuery(format!(
                    "panel '{panel_id}' appears more than once in layout '{layout_id}'"
                )));
            }
        };

        let kind = match panel.kind() {
            "list" => crate::views::SavedViewKind::List,
            "table" => crate::views::SavedViewKind::Table,
            "board" => crate::views::SavedViewKind::Board,
            "tree" => crate::views::SavedViewKind::Tree,
            "graph" => crate::views::SavedViewKind::Graph,
            _ => {
                return Err(Error::InvalidQuery(format!(
                    "panel '{panel_id}' in layout '{layout_id}' is not a view panel"
                )));
            }
        };
        let id = panel.id().ok_or_else(|| {
            Error::InvalidQuery(format!(
                "panel '{panel_id}' in layout '{layout_id}' has no ID"
            ))
        })?;
        let name = panel.name().ok_or_else(|| {
            Error::InvalidQuery(format!(
                "panel '{panel_id}' in layout '{layout_id}' has no name"
            ))
        })?;
        let source = panel.raw().get("source").ok_or_else(|| {
            Error::InvalidQuery(format!(
                "panel '{panel_id}' in layout '{layout_id}' has an invalid source"
            ))
        })?;
        let source_object = source.as_object().ok_or_else(|| {
            Error::InvalidQuery(format!(
                "panel '{panel_id}' in layout '{layout_id}' has an invalid source"
            ))
        })?;
        let mut source_entries = source_object.iter();
        let Some((source_kind, source_value)) = source_entries.next() else {
            return Err(Error::InvalidQuery(format!(
                "panel '{panel_id}' in layout '{layout_id}' has an invalid source"
            )));
        };
        if source_entries.next().is_some() {
            return Err(Error::InvalidQuery(format!(
                "panel '{panel_id}' in layout '{layout_id}' has an invalid source"
            )));
        }
        let view = if source_kind == "view" {
            let view_id = source_value.as_str().ok_or_else(|| {
                Error::InvalidQuery(format!(
                    "panel '{panel_id}' in layout '{layout_id}' has an invalid saved view ID"
                ))
            })?;
            crate::views::SavedViewRegistry::load(&self.shared.root)
                .get(view_id)
                .cloned()
                .ok_or_else(|| {
                    Error::InvalidQuery(format!(
                        "saved view '{view_id}' referenced by panel '{panel_id}' in layout '{layout_id}' is missing or invalid"
                    ))
                })?
        } else {
            let source = if source_kind == "focus" && source_value == &Value::Bool(true) {
                crate::views::SavedViewSource::Name("focus".into())
            } else {
                let source_value = source_value.as_str().ok_or_else(|| {
                    Error::InvalidQuery(format!(
                        "panel '{panel_id}' in layout '{layout_id}' has an invalid source"
                    ))
                })?;
                let mut selector = crate::views::SavedViewSelector {
                    scope: Some(crate::query::QueryScope::Notes),
                    schema: None,
                    folder: None,
                    tag: None,
                    links_to: None,
                    links_from: None,
                    expression: None,
                };
                match source_kind.as_str() {
                    "folder" => selector.folder = Some(source_value.into()),
                    "tag" => selector.tag = Some(source_value.into()),
                    "schema" => selector.schema = Some(source_value.into()),
                    "expression" => selector.expression = Some(source_value.into()),
                    _ => {
                        return Err(Error::InvalidQuery(format!(
                            "panel '{panel_id}' in layout '{layout_id}' has an unsupported source"
                        )));
                    }
                }
                crate::views::SavedViewSource::Selector(selector)
            };
            let tree = match panel {
                crate::layouts::LayoutPanelEntry::Tree { tree, .. } => tree.clone(),
                _ => None,
            };
            crate::views::SavedViewSpec {
                id: id.into(),
                name: name.into(),
                kind,
                source,
                fields: Vec::new(),
                sort: Vec::new(),
                group_by: None,
                column_field: None,
                tree,
                edge_predicates: Vec::new(),
                rules: Vec::new(),
                on_drop: None,
                on_connect: None,
                canvas: crate::graph::GraphCanvas::default(),
            }
        };
        Ok(view)
    }

    /// Resolves a declared layout panel from disk and runs it with only the device-local
    /// column and sort overrides supplied by the renderer.
    pub fn run_layout_panel_view(
        &self,
        request: &crate::views::LayoutPanelViewRequest,
    ) -> Result<crate::views::SavedViewResult> {
        let view = self.layout_panel_view_spec(&request.layout_id, &request.panel_id)?;
        self.run_saved_view(&crate::views::SavedViewRequest {
            id: view.id.clone(),
            focused_note: request.focused_note.clone(),
            cursor: request.cursor.clone(),
            page_size: request.page_size,
            today: request.today.clone(),
            view: Some(view),
            overrides: request.overrides.clone(),
        })
    }

    /// Saves a declared panel using its source from the layout file, without receiving its
    /// expression text from the renderer.
    pub fn save_layout_panel_view(
        &self,
        request: crate::views::LayoutPanelViewSaveRequest,
    ) -> Result<crate::views::SavedViewDocument> {
        let mut view = self.layout_panel_view_spec(&request.layout_id, &request.panel_id)?;
        view.id = request.id;
        view.name = request.name;
        view.fields = request.fields;
        view.sort = request.sort;
        self.save_saved_view(crate::views::SavedViewSaveRequest {
            view,
            expected_hash: None,
        })
    }

    pub fn saved_view_write_back(
        &self,
        request: crate::views::SavedViewWriteBack,
    ) -> Result<crate::views::SavedViewWriteBackOutcome> {
        self.writable()?;
        let registry = self.saved_views()?;
        match request {
            crate::views::SavedViewWriteBack::Drop {
                view_id,
                note_path,
                base,
                target,
                value,
            } => {
                let view = registry.get(&view_id).ok_or_else(|| {
                    Error::InvalidQuery(format!("saved view '{view_id}' is missing or invalid"))
                })?;
                let key = view
                    .on_drop
                    .as_ref()
                    .map(|action| action.set.as_str())
                    .ok_or_else(|| Error::InvalidQuery("view has no on_drop action".into()))?;
                let exists = self
                    .shared
                    .reader
                    .lock()
                    .unwrap()
                    .direct_property_value(&note_path, &target, key)?
                    .is_some();
                Ok(
                    match self.patch_property(
                        &note_path,
                        &base,
                        target,
                        key,
                        if exists {
                            PropertyPatch::Set(value)
                        } else {
                            PropertyPatch::Add(value)
                        },
                    )? {
                        SaveOutcome::Saved { revision } => {
                            crate::views::SavedViewWriteBackOutcome::Saved { revision }
                        }
                        SaveOutcome::Conflict { disk } => {
                            crate::views::SavedViewWriteBackOutcome::Conflict {
                                disk: Some(disk),
                                reason: None,
                            }
                        }
                    },
                )
            }
            crate::views::SavedViewWriteBack::Connect {
                view_id,
                source_path,
                target_path,
                base,
                target,
                predicate,
                replace_of,
                replace_app_revision,
                confirmed_domain_range,
            } => {
                let view = registry.get(&view_id).ok_or_else(|| {
                    Error::InvalidQuery(format!("saved view '{view_id}' is missing or invalid"))
                })?;
                if !view
                    .connect_predicates()
                    .iter()
                    .any(|item| item == &predicate)
                {
                    return Err(Error::InvalidQuery(
                        "predicate was not offered by this view's on_connect action".into(),
                    ));
                }
                let vault = self.vault();
                match self.check_note(&source_path, &base)? {
                    NoteState::Unchanged => {}
                    NoteState::Changed { disk } => {
                        return Ok(crate::views::SavedViewWriteBackOutcome::Conflict {
                            disk: Some(disk),
                            reason: None,
                        });
                    }
                    NoteState::Missing => return Err(Error::NotANote(source_path)),
                }
                let target_entry = vault.lookup(&target_path)?;
                if target_entry.kind != EntryKind::Note {
                    return Err(Error::NotANote(target_path));
                }
                let target_name = target_path
                    .strip_suffix(".md")
                    .or_else(|| target_path.strip_suffix(".MD"))
                    .unwrap_or(&target_path);
                let link = Value::String(format!("[[{target_name}]]"));
                let (storage, direct_existing) = {
                    let reader = self.shared.reader.lock().unwrap();
                    (
                        reader.field_storage(&source_path, &predicate)?,
                        reader.direct_property_value(&source_path, &target, &predicate)?,
                    )
                };
                let registry = crate::predicates::PredicateRegistry::load(&self.shared.root)
                    .map_err(|error| Error::Catalog(error.to_string()))?;
                let definition = registry.definitions.get(&predicate).ok_or_else(|| {
                    Error::InvalidQuery(format!(
                        "on_connect predicate '{predicate}' is not declared"
                    ))
                })?;
                if let Some(diagnostic) = registry.diagnostics.iter().find(|diagnostic| {
                    diagnostic.code == "predicate_invalid_list"
                        && diagnostic.predicate.as_deref() == Some(predicate.as_str())
                }) {
                    return Err(Error::InvalidQuery(diagnostic.message.clone()));
                }
                let mut failed_sides = Vec::new();
                if !definition.domain.is_empty() || !definition.range.is_empty() {
                    let _published = self.shared.published.read().unwrap();
                    let reader = self.shared.reader.lock().unwrap();
                    if !definition.domain.is_empty() {
                        let source_schemas = reader.note_schema_ids(&source_path)?;
                        if !definition
                            .domain
                            .iter()
                            .any(|schema| source_schemas.contains(schema))
                        {
                            failed_sides.push(crate::views::SavedViewConnectFailureSide::Domain);
                        }
                    }
                    if !definition.range.is_empty() {
                        let target_schemas = reader.note_schema_ids(&target_path)?;
                        if !definition
                            .range
                            .iter()
                            .any(|schema| target_schemas.contains(schema))
                        {
                            failed_sides.push(crate::views::SavedViewConnectFailureSide::Range);
                        }
                    }
                }
                if !failed_sides.is_empty()
                    && confirmed_domain_range.as_ref() != Some(&failed_sides)
                {
                    return Ok(
                        crate::views::SavedViewWriteBackOutcome::DomainRangeConfirmationRequired {
                            failed_sides,
                        },
                    );
                }
                let many =
                    definition.cardinality != Some(crate::predicates::PredicateCardinality::One);
                let app_state = if storage.as_deref() == Some("app") {
                    let entity = property_entity(&self.shared.catalog, &source_path, &target)?;
                    let state = self.app_property(&entity, &predicate)?;
                    if state.conflicted {
                        return Err(Error::Catalog(format!(
                            "app-stored relation '{predicate}' has competing values; resolve them before connecting"
                        )));
                    }
                    Some((entity, state))
                } else {
                    None
                };
                let existing = app_state
                    .as_ref()
                    .and_then(|(_, state)| state.value.clone())
                    .or(direct_existing);
                let existing = existing.filter(|value| !value.is_null());
                if many && (replace_of.is_some() || replace_app_revision.is_some()) {
                    return Err(Error::InvalidQuery(
                        "replace_of is only valid for a cardinality-one relation".into(),
                    ));
                }
                if let Some(replace_of) = replace_of.as_ref() {
                    if existing.as_ref() != Some(replace_of) {
                        return Ok(crate::views::SavedViewWriteBackOutcome::Conflict {
                            disk: None,
                            reason: Some(
                                "The relation changed after confirmation was requested.".into(),
                            ),
                        });
                    }
                    if let Some((_, state)) = app_state.as_ref() {
                        if replace_app_revision.as_ref() != Some(&state.heads) {
                            return Ok(crate::views::SavedViewWriteBackOutcome::Conflict {
                                disk: None,
                                reason: Some("The app-stored relation changed after confirmation was requested.".into()),
                            });
                        }
                    } else if replace_app_revision.is_some() {
                        return Err(Error::InvalidQuery(
                            "replace_app_revision is only valid for app-stored relations".into(),
                        ));
                    }
                } else if replace_app_revision.is_some() {
                    return Err(Error::InvalidQuery(
                        "replace_app_revision requires replace_of".into(),
                    ));
                }
                let value = if many {
                    let mut values = match existing.as_ref() {
                        None | Some(Value::Null) => Vec::new(),
                        Some(Value::Array(values)) => values.clone(),
                        Some(Value::String(value)) => vec![Value::String(value.clone())],
                        Some(_) => {
                            return Err(Error::UnsafePatch(format!(
                                "predicate '{predicate}' is not stored as a link list"
                            )));
                        }
                    };
                    if !values.contains(&link) {
                        values.push(link);
                    }
                    Value::Array(values)
                } else {
                    if existing.as_ref().is_some_and(|existing| existing != &link)
                        && replace_of.is_none()
                    {
                        let app_revision = app_state.as_ref().map(|(_, state)| state.heads.clone());
                        return Ok(
                            crate::views::SavedViewWriteBackOutcome::ConfirmationRequired {
                                existing: existing.clone().expect("checked above"),
                                app_revision,
                            },
                        );
                    }
                    link
                };
                if let Some((entity, state)) = app_state {
                    if state.value.as_ref() == Some(&value) {
                        return Ok(crate::views::SavedViewWriteBackOutcome::Saved {
                            revision: base,
                        });
                    }
                    let expected_heads = replace_app_revision
                        .as_deref()
                        .filter(|_| replace_of.is_some())
                        .unwrap_or(&state.heads);
                    match self.set_app_property(&entity, &predicate, value, expected_heads) {
                        Ok(_) => {}
                        Err(Error::Catalog(message))
                            if message == "app-property revision conflict" =>
                        {
                            return Ok(crate::views::SavedViewWriteBackOutcome::Conflict {
                                disk: None,
                                reason: Some(
                                    "The app-stored relation changed before it could be saved."
                                        .into(),
                                ),
                            });
                        }
                        Err(error) => return Err(error),
                    }
                    return Ok(crate::views::SavedViewWriteBackOutcome::Saved { revision: base });
                }
                Ok(
                    match self.patch_property(
                        &source_path,
                        &base,
                        target,
                        &predicate,
                        if existing.is_some() {
                            PropertyPatch::Set(value)
                        } else {
                            PropertyPatch::Add(value)
                        },
                    )? {
                        SaveOutcome::Saved { revision } => {
                            crate::views::SavedViewWriteBackOutcome::Saved { revision }
                        }
                        SaveOutcome::Conflict { disk } => {
                            crate::views::SavedViewWriteBackOutcome::Conflict {
                                disk: Some(disk),
                                reason: None,
                            }
                        }
                    },
                )
            }
        }
    }

    pub fn schema_status(&self) -> Result<Vec<crate::metadata::SchemaStatus>> {
        crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)
    }

    pub fn constructor_selection(
        &self,
        schema_hints: &[String],
    ) -> Result<crate::constructors::ConstructorSelection> {
        let registry = crate::metadata::SchemaRegistry::load(&self.shared.root)?;
        Ok(registry.constructor_selection(schema_hints))
    }

    pub fn constructor_schema_hints(
        &self,
        source_path: &str,
        editor_position: u32,
    ) -> Result<Vec<String>> {
        let source = self.vault().read_note_source(source_path)?;
        let offsets = crate::source_offset::SourceOffsetMap::new(source.text.as_bytes())
            .map_err(|error| Error::UnsafePatch(error.to_string()))?;
        let byte_offset = offsets
            .source_byte_from_editor_utf16(editor_position as usize)
            .map_err(|error| Error::UnsafePatch(error.to_string()))?;
        let byte_offset = u32::try_from(byte_offset)
            .map_err(|_| Error::UnsafePatch("link position is outside the indexed range".into()))?;
        let reader = self.shared.reader.lock().unwrap();
        if reader.indexed_hash(source_path)?.as_deref() != Some(source.revision.hash.as_str()) {
            return Ok(Vec::new());
        }
        let unresolved = reader
            .unresolved_relation_predicates_at(source_path, byte_offset)?
            .into_iter()
            .collect::<HashSet<_>>();
        drop(reader);
        let predicates = crate::predicates::PredicateRegistry::load(&self.shared.root)
            .map_err(|error| Error::Catalog(error.to_string()))?;
        let mut seen = HashSet::new();
        let mut hints = Vec::new();
        for (name, definition) in predicates.definitions {
            if unresolved.contains(&name) {
                for schema_id in definition.range {
                    if seen.insert(schema_id.clone()) {
                        hints.push(schema_id);
                    }
                }
            }
        }
        Ok(hints)
    }

    pub fn create_constructor_note(&self, schema_id: &str, title: &str) -> Result<String> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let registry = crate::metadata::SchemaRegistry::load(&self.shared.root)?;
        let definition = registry
            .constructor_definition(schema_id)
            .ok_or_else(|| Error::SchemaNotFound(schema_id.to_string()))?;
        let (path, text) = definition.render_note(title)?;
        let mut candidate = path.clone();
        let mut suffix = 2u32;
        loop {
            match crate::block_ops::create_note_if_absent(&self.shared.root, &candidate, &text) {
                Ok(true) => break,
                Ok(false) | Err(Error::AlreadyExists(_)) => {
                    candidate = constructor_path_with_suffix(&path, suffix);
                    suffix = suffix.checked_add(1).ok_or_else(|| {
                        Error::InvalidPath("too many notes use this constructor path".into())
                    })?;
                }
                Err(error) => return Err(error),
            }
        }
        crate::write_token::issue_bytes(&self.shared.root.join(&candidate), text.as_bytes());
        self.enqueue(Job::Saved);
        Ok(candidate)
    }

    pub fn schema_adopt_active(
        &self,
        schema_id: &str,
        expected_active_hash: Option<&str>,
        expected_working_hash: Option<&str>,
    ) -> Result<crate::metadata::SchemaOutcome> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let status = schema_status_for_id(
            &crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)?,
            schema_id,
        )?;
        refuse_duplicate_schema(&status)?;
        if status.active_hash.as_deref() != expected_active_hash
            || status.working_hash.as_deref() != expected_working_hash
        {
            return Ok(crate::metadata::SchemaOutcome::Stale { status });
        }
        let Some(active_hash) = status.active_hash.as_deref() else {
            return Ok(crate::metadata::SchemaOutcome::Stale { status });
        };
        if !self.shared.catalog.adopt_schema_active_file(
            schema_id,
            active_hash,
            &status.path,
            status.working_hash.as_deref(),
        )? {
            let current =
                crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)?;
            return Ok(crate::metadata::SchemaOutcome::Stale {
                status: schema_status_for_id(&current, schema_id)?,
            });
        }
        self.enqueue(Job::Reconcile);
        let current = crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)?;
        Ok(crate::metadata::SchemaOutcome::Done {
            status: schema_status_for_id(&current, schema_id)?,
        })
    }

    pub fn schema_keep_working(
        &self,
        schema_id: &str,
        expected_working_hash: Option<&str>,
        competing_heads: &[String],
    ) -> Result<crate::metadata::SchemaOutcome> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let status = schema_status_for_id(
            &crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)?,
            schema_id,
        )?;
        refuse_duplicate_schema(&status)?;
        let mut expected_heads = competing_heads.to_vec();
        expected_heads.sort();
        expected_heads.dedup();
        if status.working_hash.as_deref() != expected_working_hash || status.heads != expected_heads
        {
            return Ok(crate::metadata::SchemaOutcome::Stale { status });
        }
        let Some(working) = self
            .shared
            .catalog
            .working_schema_files()?
            .into_iter()
            .find(|file| file.schema_id == schema_id && file.path == status.path)
        else {
            return Ok(crate::metadata::SchemaOutcome::Stale { status });
        };
        if Some(working.hash.as_str()) != expected_working_hash {
            let current =
                crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)?;
            return Ok(crate::metadata::SchemaOutcome::Stale {
                status: schema_status_for_id(&current, schema_id)?,
            });
        }
        match self.shared.catalog.resolve_schema_version(
            schema_id,
            &working.bytes,
            competing_heads,
        )? {
            crate::catalog::SchemaResolution::Resolved { .. } => {
                self.enqueue(Job::Reconcile);
                let current =
                    crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)?;
                Ok(crate::metadata::SchemaOutcome::Done {
                    status: schema_status_for_id(&current, schema_id)?,
                })
            }
            crate::catalog::SchemaResolution::StaleHeads { .. } => {
                let current =
                    crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)?;
                Ok(crate::metadata::SchemaOutcome::Stale {
                    status: schema_status_for_id(&current, schema_id)?,
                })
            }
        }
    }

    pub fn notes_with_property(&self, key: &str, value: Option<&str>) -> Result<Vec<String>> {
        self.shared
            .reader
            .lock()
            .unwrap()
            .notes_with_property(key, value)
    }

    pub fn property_keys(&self) -> Result<Vec<PropertyKey>> {
        self.shared.reader.lock().unwrap().property_keys()
    }

    pub fn property_values(&self, key: &str, limit: usize) -> Result<Vec<String>> {
        self.shared
            .reader
            .lock()
            .unwrap()
            .property_values(key, limit)
    }

    pub fn effective_properties(
        &self,
        block_id: &str,
        today: &str,
    ) -> Result<Vec<crate::metadata::EffectiveProperty>> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        self.shared
            .reader
            .lock()
            .unwrap()
            .effective_properties_with_context(&vault, block_id, today)
    }

    pub fn property_inspector(
        &self,
        path: &str,
        line: Option<u32>,
        target: Option<crate::metadata::PropertyTarget>,
        today: &str,
    ) -> Result<crate::metadata::PropertyInspector> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        self.shared
            .reader
            .lock()
            .unwrap()
            .property_inspector_with_context(&vault, path, line, target, today)
    }

    pub fn rule_failure_summaries(
        &self,
        today: &str,
    ) -> Result<Vec<crate::derivations::RuleFailureSummary>> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        self.shared
            .reader
            .lock()
            .unwrap()
            .rule_failure_summaries(&vault, today)
    }

    /// Has the note changed on disk since `base` was read? Reads and hashes the file now;
    /// does not depend on the watcher.
    pub fn check_note(&self, path: &str, base: &Revision) -> Result<NoteState> {
        match self.vault().read_note(path) {
            Ok(f) if f.revision.hash == base.hash => Ok(NoteState::Unchanged),
            Ok(f) => Ok(NoteState::Changed { disk: f.revision }),
            Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
                Ok(NoteState::Missing)
            }
            Err(Error::NotInVault(_)) => Ok(NoteState::Missing),
            Err(e) => Err(e),
        }
    }

    /// The app's save path. Checks `base` against the file on disk, writes atomically,
    /// then queues that version for indexing directly: the watcher is not relied on to
    /// notice the app's own writes.
    pub fn save_note(&self, path: &str, text: &str, base: &Revision) -> Result<SaveOutcome> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let vault = self.vault();
        let old_source = vault
            .read_note(path)
            .ok()
            .and_then(|file| file.text().map(str::to_string));
        let hash = blake3::hash(text.as_bytes()).to_hex().to_string();
        if hash != base.hash {
            self.shared
                .pending_saves
                .lock()
                .unwrap()
                .insert(path.to_string(), hash.clone());
        }
        self.shared.touched.lock().unwrap().insert(path.to_string());
        let outcome = vault.save_note(path, text, base);
        match &outcome {
            Ok(SaveOutcome::Saved { revision }) if revision.hash != base.hash => {
                self.mark_live_saved(path, text);
                let identity_result = if let Some(old_source) = old_source {
                    self.shared.catalog.refresh().and_then(|_| {
                        crate::metadata::preserve_app_edit_identities(
                            &self.shared.catalog,
                            path,
                            &old_source,
                            text,
                        )
                    })
                } else {
                    Ok(())
                };
                self.enqueue(Job::Saved);
                // The write is committed and the file is the source of truth: a catalog
                // problem is reported, never turned into a failed save.
                if let Err(error) = identity_result {
                    self.report_identity_failure(path, &error);
                }
            }
            Ok(SaveOutcome::Saved { .. }) => self.mark_live_saved(path, text),
            _ => {
                let mut pending = self.shared.pending_saves.lock().unwrap();
                if pending.get(path) == Some(&hash) {
                    pending.remove(path);
                }
            }
        }
        outcome
    }

    /// Revision checked property editing through the same save queue as editor writes.
    pub fn patch_property(
        &self,
        path: &str,
        base: &Revision,
        target: PropertyTarget,
        key: &str,
        patch: PropertyPatch,
    ) -> Result<SaveOutcome> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        self.shared.touched.lock().unwrap().insert(path.to_string());
        let edit = crate::metadata::patch_property(
            &self.vault(),
            &self.shared.catalog,
            path,
            base,
            target,
            key,
            patch,
        )?;
        self.finish_edit(path, base, edit)
    }

    /// Applies a revision-checked CLI property patch. Cardinality-one replacements require
    /// a second call with the prior value, which is rechecked before the write (D63).
    pub fn patch_property_confirmed(
        &self,
        path: &str,
        expected_revision: &str,
        target: PropertyTarget,
        key: &str,
        value: Value,
        replace_of: Option<&Value>,
    ) -> Result<PropertyPatchOutcome> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let (disk, existing, storage) = self.direct_property_value(path, &target, key)?;
        if disk.hash != expected_revision {
            return Ok(PropertyPatchOutcome::Conflict { disk });
        }
        if storage.as_deref() == Some("app") {
            return Err(Error::UnsafePatch(format!(
                "property '{key}' uses app storage and cannot be patched in Markdown"
            )));
        }
        let property_exists = existing.is_some();
        let existing = existing.filter(|value| !value.is_null());
        let predicates = crate::predicates::PredicateRegistry::load(&self.shared.root)
            .map_err(|error| Error::Catalog(error.to_string()))?;
        let is_cardinality_one = predicates
            .definitions
            .iter()
            .find(|(predicate, _)| predicate.eq_ignore_ascii_case(key))
            .is_some_and(|(_, definition)| {
                definition.cardinality == Some(crate::predicates::PredicateCardinality::One)
            });
        if replace_of.is_some() && !is_cardinality_one {
            return Err(Error::UnsafePatch(
                "replace_of is only valid for a cardinality-one relation".into(),
            ));
        }
        if let Some(replace_of) = replace_of {
            if existing.as_ref() != Some(replace_of) {
                return Ok(PropertyPatchOutcome::Conflict { disk });
            }
        } else if is_cardinality_one && existing.as_ref().is_some_and(|existing| existing != &value)
        {
            return Ok(PropertyPatchOutcome::ConfirmationRequired {
                existing: existing.expect("checked above"),
            });
        }
        self.shared.touched.lock().unwrap().insert(path.to_string());
        let edit = crate::metadata::patch_property(
            &self.vault(),
            &self.shared.catalog,
            path,
            &disk,
            target,
            key,
            if property_exists {
                PropertyPatch::Set(value)
            } else {
                PropertyPatch::Add(value)
            },
        )?;
        match self.finish_edit(path, &disk, edit)? {
            SaveOutcome::Saved { revision } => Ok(PropertyPatchOutcome::Saved { revision }),
            SaveOutcome::Conflict { disk } => Ok(PropertyPatchOutcome::Conflict { disk }),
        }
    }

    /// Prepares a schema-backed property edit for an open editor draft. Structure and
    /// formatting are resolved here; the returned editor ranges still save through the
    /// ordinary revision-checked session path.
    pub fn preview_property_patch(
        &self,
        path: &str,
        base: &Revision,
        source: &str,
        target: crate::metadata::PropertyTarget,
        key: &str,
        patch: crate::metadata::PropertyPatch,
    ) -> Result<Option<Vec<crate::source_offset::SourceEdit>>> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        crate::metadata::preview_property_patch(
            &self.vault(),
            &self.shared.catalog,
            path,
            base,
            source,
            target,
            key,
            patch,
        )
    }

    pub fn promote_property(
        &self,
        path: &str,
        base: &Revision,
        target: crate::metadata::PropertyTarget,
        key: &str,
        expected_heads: &[String],
    ) -> Result<SaveOutcome> {
        let outcome = self.move_property_value(crate::metadata::PropertyMoveRequest {
            source_path: path.to_string(),
            source_revision: base.clone(),
            source_target: target.clone(),
            source_storage: crate::metadata::PropertyStorage::App,
            source_app_revision: Some(expected_heads.to_vec()),
            destination_path: path.to_string(),
            destination_revision: base.clone(),
            destination_target: target,
            destination_storage: crate::metadata::PropertyStorage::Markdown,
            destination_app_revision: None,
            key: key.to_string(),
        })?;
        Ok(property_move_save_outcome(outcome))
    }

    pub fn demote_property(
        &self,
        path: &str,
        base: &Revision,
        target: crate::metadata::PropertyTarget,
        key: &str,
        expected_heads: &[String],
    ) -> Result<SaveOutcome> {
        let outcome = self.move_property_value(crate::metadata::PropertyMoveRequest {
            source_path: path.to_string(),
            source_revision: base.clone(),
            source_target: target.clone(),
            source_storage: crate::metadata::PropertyStorage::Markdown,
            source_app_revision: None,
            destination_path: path.to_string(),
            destination_revision: base.clone(),
            destination_target: target,
            destination_storage: crate::metadata::PropertyStorage::App,
            destination_app_revision: Some(expected_heads.to_vec()),
            key: key.to_string(),
        })?;
        Ok(property_move_save_outcome(outcome))
    }

    /// Moves one direct value between scopes, stores, or both. The durable journal is
    /// written before the destination; the source is retired only after the index
    /// confirms the destination value. A retry resumes the same route and value.
    pub fn move_property_value(
        &self,
        request: crate::metadata::PropertyMoveRequest,
    ) -> Result<crate::metadata::PropertyMoveOutcome> {
        use crate::metadata::{PropertyMoveOutcome, PropertyStorage};

        self.writable()?;
        if request.key.trim().is_empty() {
            return Err(Error::UnsafePatch("property key cannot be empty".into()));
        }
        if request.source_path != request.destination_path {
            return Err(Error::CrossNoteMove);
        }
        if request.source_target == request.destination_target
            && request.source_storage == request.destination_storage
        {
            return Err(Error::UnsafePatch(
                "source and destination identify the same property location".into(),
            ));
        }

        let _move = self.shared.move_gate.lock().unwrap();
        self.wait_for_index_barrier()?;

        {
            let reader = self.shared.reader.lock().unwrap();
            // Without a declared app store the removed note text would leave no value (D32).
            if request.source_storage == PropertyStorage::Markdown
                && request.destination_storage == PropertyStorage::App
                && reader
                    .field_storage(&request.destination_path, &request.key)?
                    .as_deref()
                    != Some("app")
            {
                return Err(Error::UnsafePatch(format!(
                    "'{}' is not declared as an app-stored field",
                    request.key
                )));
            }
            if request.source_storage == PropertyStorage::Markdown
                && let Some(placement) =
                    reader.field_placement(&request.source_path, &request.key)?
            {
                crate::metadata::validate_property_placement(
                    "markdown",
                    Some(&placement),
                    &request.source_target,
                )?;
            }
            if request.destination_storage == PropertyStorage::Markdown
                && let Some(placement) =
                    reader.field_placement(&request.destination_path, &request.key)?
            {
                crate::metadata::validate_property_placement(
                    "markdown",
                    Some(&placement),
                    &request.destination_target,
                )?;
            }
        }

        self.shared.catalog.refresh()?;

        let existing = property_move_journals(&self.shared.journal_dir)?
            .into_iter()
            .filter(|(_, journal)| same_property_move_route(&journal.request, &request))
            .collect::<Vec<_>>();
        if existing.len() > 1 {
            return Err(Error::Catalog(
                "multiple journals exist for the same property move route".into(),
            ));
        }

        let (journal_path, journal, resuming) = if let Some((path, journal)) =
            existing.into_iter().next()
        {
            (path, journal, true)
        } else {
            {
                // A block ID that lives in another note is a cross-note move too.
                let reader = self.shared.reader.lock().unwrap();
                for target in [&request.source_target, &request.destination_target] {
                    let PropertyTarget::Block(id) = target else {
                        continue;
                    };
                    let id = self.shared.catalog.resolve_identity(id)?;
                    if reader.contains_block_id(&id)?
                        && !reader
                            .blocks(&request.source_path)?
                            .blocks
                            .iter()
                            .any(|indexed| indexed.block.block_id == id)
                    {
                        return Err(Error::CrossNoteMove);
                    }
                }
            }
            let vault = self.vault();
            let source_file = vault.read_note(&request.source_path)?;
            if source_file.revision.hash != request.source_revision.hash {
                return Ok(PropertyMoveOutcome::Conflict {
                    path: request.source_path,
                    disk: source_file.revision,
                });
            }
            let destination_file = if request.source_path == request.destination_path {
                if source_file.revision.hash != request.destination_revision.hash {
                    return Ok(PropertyMoveOutcome::Conflict {
                        path: request.destination_path,
                        disk: source_file.revision,
                    });
                }
                source_file
            } else {
                let file = vault.read_note(&request.destination_path)?;
                if file.revision.hash != request.destination_revision.hash {
                    return Ok(PropertyMoveOutcome::Conflict {
                        path: request.destination_path,
                        disk: file.revision,
                    });
                }
                file
            };

            self.shared.catalog.refresh()?;
            let source_entity = property_entity(
                &self.shared.catalog,
                &request.source_path,
                &request.source_target,
            )?;
            let source_value = match request.source_storage {
                PropertyStorage::Markdown => indexed_property_value(
                    &self.shared,
                    &request.source_path,
                    &request.source_target,
                    &request.key,
                    PropertyStorage::Markdown,
                )?,
                PropertyStorage::App => {
                    let state = self
                        .shared
                        .catalog
                        .app_property(&source_entity, &request.key);
                    let Some(expected) = request.source_app_revision.as_ref() else {
                        return Err(Error::Catalog(
                            "app-backed source requires its catalog revision".into(),
                        ));
                    };
                    if state.conflicted || sorted_heads(&state.heads) != sorted_heads(expected) {
                        return Err(Error::Catalog("app-property revision conflict".into()));
                    }
                    state.value
                }
            }
            .ok_or_else(|| {
                Error::UnsafePatch(format!(
                    "property '{}' has no direct source value to move",
                    request.key
                ))
            })?;

            let destination_value = indexed_property_value(
                &self.shared,
                &request.destination_path,
                &request.destination_target,
                &request.key,
                request.destination_storage,
            )?;
            if destination_value.is_some() {
                return Err(Error::UnsafePatch(format!(
                    "destination already has a value for '{}'",
                    request.key
                )));
            }
            if request.source_target != request.destination_target
                || request.source_path != request.destination_path
            {
                let other_storage = match request.destination_storage {
                    PropertyStorage::Markdown => PropertyStorage::App,
                    PropertyStorage::App => PropertyStorage::Markdown,
                };
                if indexed_property_value(
                    &self.shared,
                    &request.destination_path,
                    &request.destination_target,
                    &request.key,
                    other_storage,
                )?
                .is_some()
                {
                    return Err(Error::UnsafePatch(format!(
                        "destination scope already has a value for '{}'",
                        request.key
                    )));
                }
            }

            if request.destination_storage == PropertyStorage::App
                && request.destination_app_revision.is_none()
            {
                return Err(Error::Catalog(
                    "app-backed destination requires its catalog revision".into(),
                ));
            }
            let destination_hash = if request.destination_storage == PropertyStorage::Markdown {
                let Some(text) = crate::metadata::preview_property_patch_text(
                    &vault,
                    &self.shared.catalog,
                    &request.destination_path,
                    &destination_file.revision,
                    request.destination_target.clone(),
                    &request.key,
                    crate::metadata::PropertyPatch::Add(source_value.clone()),
                )?
                else {
                    let disk = vault.read_note(&request.destination_path)?.revision;
                    return Ok(PropertyMoveOutcome::Conflict {
                        path: request.destination_path.clone(),
                        disk,
                    });
                };
                Some(blake3::hash(text.as_bytes()).to_hex().to_string())
            } else {
                None
            };
            let journal = PropertyMoveJournal {
                request,
                value: source_value,
                destination_hash,
            };
            let path = write_property_move_journal(&self.shared.journal_dir, &journal)?;
            (path, journal, false)
        };

        let request = &journal.request;
        let vault = self.vault();
        let source_already_retired = if resuming {
            match request.source_storage {
                PropertyStorage::Markdown => indexed_property_value(
                    &self.shared,
                    &request.source_path,
                    &request.source_target,
                    &request.key,
                    PropertyStorage::Markdown,
                )?
                .is_none(),
                PropertyStorage::App => {
                    self.shared.catalog.refresh()?;
                    let entity = property_entity(
                        &self.shared.catalog,
                        &request.source_path,
                        &request.source_target,
                    )?;
                    self.shared
                        .catalog
                        .app_property(&entity, &request.key)
                        .value
                        .is_none()
                }
            }
        } else {
            false
        };
        let destination_value = indexed_property_value(
            &self.shared,
            &request.destination_path,
            &request.destination_target,
            &request.key,
            request.destination_storage,
        )?;
        let destination_is_written = match request.destination_storage {
            PropertyStorage::Markdown => {
                if destination_value.as_ref() == Some(&journal.value) {
                    let current = vault.read_note(&request.destination_path)?;
                    let source_retired_same_note = source_already_retired
                        && request.source_path == request.destination_path
                        && request.source_storage == PropertyStorage::Markdown;
                    if source_retired_same_note
                        || journal.destination_hash.as_deref()
                            == Some(current.revision.hash.as_str())
                    {
                        true
                    } else {
                        return Ok(PropertyMoveOutcome::Conflict {
                            path: request.destination_path.clone(),
                            disk: current.revision,
                        });
                    }
                } else {
                    if destination_value.is_some() {
                        return Err(Error::UnsafePatch(format!(
                            "destination already has a different value for '{}'",
                            request.key
                        )));
                    }
                    let current = vault.read_note(&request.destination_path)?;
                    let expected_hash = request.destination_revision.hash.as_str();
                    if current.revision.hash != expected_hash {
                        return Ok(PropertyMoveOutcome::Conflict {
                            path: request.destination_path.clone(),
                            disk: current.revision,
                        });
                    }
                    let outcome = self.patch_property(
                        &request.destination_path,
                        &request.destination_revision,
                        request.destination_target.clone(),
                        &request.key,
                        crate::metadata::PropertyPatch::Add(journal.value.clone()),
                    )?;
                    match outcome {
                        SaveOutcome::Saved { revision } => {
                            if journal.destination_hash.as_deref() != Some(revision.hash.as_str()) {
                                return Ok(PropertyMoveOutcome::Conflict {
                                    path: request.destination_path.clone(),
                                    disk: revision,
                                });
                            }
                            true
                        }
                        SaveOutcome::Conflict { disk } => {
                            return Ok(PropertyMoveOutcome::Conflict {
                                path: request.destination_path.clone(),
                                disk,
                            });
                        }
                    }
                }
            }
            PropertyStorage::App => {
                if destination_value.as_ref() == Some(&journal.value) {
                    true
                } else if destination_value.is_some() {
                    return Err(Error::UnsafePatch(format!(
                        "destination already has a different value for '{}'",
                        request.key
                    )));
                } else {
                    self.shared.catalog.refresh()?;
                    let entity = property_entity(
                        &self.shared.catalog,
                        &request.destination_path,
                        &request.destination_target,
                    )?;
                    let state = self.shared.catalog.app_property(&entity, &request.key);
                    let expected = request.destination_app_revision.as_ref().ok_or_else(|| {
                        Error::Catalog(
                            "app-backed destination requires its catalog revision".into(),
                        )
                    })?;
                    if state.conflicted || sorted_heads(&state.heads) != sorted_heads(expected) {
                        return Err(Error::Catalog("app-property revision conflict".into()));
                    }
                    self.shared.catalog.set_app_property(
                        &entity,
                        &request.key,
                        journal.value.clone(),
                        expected,
                    )?;
                    self.enqueue(Job::Reconcile);
                    true
                }
            }
        };
        if !destination_is_written {
            return Err(Error::Catalog(
                "property destination was not written".into(),
            ));
        }

        self.wait_for_index_barrier()?;
        let indexed_destination = indexed_property_value(
            &self.shared,
            &request.destination_path,
            &request.destination_target,
            &request.key,
            request.destination_storage,
        )?;
        if indexed_destination.as_ref() != Some(&journal.value) {
            return Err(Error::Catalog(format!(
                "the index did not confirm the destination value for '{}'",
                request.key
            )));
        }
        if request.destination_storage == PropertyStorage::Markdown {
            let current = vault.read_note(&request.destination_path)?;
            if journal.destination_hash.as_deref() != Some(current.revision.hash.as_str()) {
                return Ok(PropertyMoveOutcome::Conflict {
                    path: request.destination_path.clone(),
                    disk: current.revision,
                });
            }
        }

        self.shared.catalog.refresh()?;
        let source_entity = property_entity(
            &self.shared.catalog,
            &request.source_path,
            &request.source_target,
        )?;
        let source_still_present = match request.source_storage {
            PropertyStorage::Markdown => indexed_property_value(
                &self.shared,
                &request.source_path,
                &request.source_target,
                &request.key,
                PropertyStorage::Markdown,
            )?,
            PropertyStorage::App => {
                self.shared
                    .catalog
                    .app_property(&source_entity, &request.key)
                    .value
            }
        };
        if let Some(value) = source_still_present {
            if value != journal.value {
                return Err(Error::Catalog(format!(
                    "source value for '{}' changed during the move",
                    request.key
                )));
            }
            if request.destination_storage == PropertyStorage::App {
                let destination = vault.read_note(&request.destination_path)?;
                if destination.revision.hash != request.destination_revision.hash {
                    return Ok(PropertyMoveOutcome::Conflict {
                        path: request.destination_path.clone(),
                        disk: destination.revision,
                    });
                }
            }
            match request.source_storage {
                PropertyStorage::App => {
                    let source = vault.read_note(&request.source_path)?;
                    let expected_hash = if request.source_path == request.destination_path
                        && request.destination_storage == PropertyStorage::Markdown
                    {
                        journal.destination_hash.as_deref().unwrap_or("")
                    } else {
                        request.source_revision.hash.as_str()
                    };
                    if source.revision.hash != expected_hash {
                        return Ok(PropertyMoveOutcome::Conflict {
                            path: request.source_path.clone(),
                            disk: source.revision,
                        });
                    }
                    let state = self
                        .shared
                        .catalog
                        .app_property(&source_entity, &request.key);
                    let expected = request.source_app_revision.as_ref().ok_or_else(|| {
                        Error::Catalog("app-backed source requires its catalog revision".into())
                    })?;
                    if state.conflicted || sorted_heads(&state.heads) != sorted_heads(expected) {
                        return Err(Error::Catalog("app-property revision conflict".into()));
                    }
                    self.shared.catalog.retire_app_property(
                        &source_entity,
                        &request.key,
                        expected,
                    )?;
                    self.enqueue(Job::Reconcile);
                }
                PropertyStorage::Markdown => {
                    let current = vault.read_note(&request.source_path)?;
                    let expected_hash = if request.source_path == request.destination_path
                        && request.destination_storage == PropertyStorage::Markdown
                    {
                        journal.destination_hash.as_deref().unwrap_or("")
                    } else {
                        request.source_revision.hash.as_str()
                    };
                    if current.revision.hash != expected_hash {
                        return Ok(PropertyMoveOutcome::Conflict {
                            path: request.source_path.clone(),
                            disk: current.revision,
                        });
                    }
                    let outcome = self.patch_property(
                        &request.source_path,
                        &current.revision,
                        request.source_target.clone(),
                        &request.key,
                        crate::metadata::PropertyPatch::Remove,
                    )?;
                    match outcome {
                        SaveOutcome::Saved { .. } => {}
                        SaveOutcome::Conflict { disk } => {
                            return Ok(PropertyMoveOutcome::Conflict {
                                path: request.source_path.clone(),
                                disk,
                            });
                        }
                    }
                }
            }
        } else if !resuming {
            return Err(Error::Catalog(format!(
                "source value for '{}' disappeared before the move started",
                request.key
            )));
        }

        self.wait_for_index_barrier()?;
        let remaining_source = indexed_property_value(
            &self.shared,
            &request.source_path,
            &request.source_target,
            &request.key,
            request.source_storage,
        )?;
        if remaining_source.is_some() {
            return Err(Error::Catalog(format!(
                "the index still shows the source value for '{}'",
                request.key
            )));
        }
        remove_property_move_journal(&journal_path)?;
        let source_revision = vault.read_note(&request.source_path)?.revision;
        let destination_revision = vault.read_note(&request.destination_path)?.revision;
        Ok(PropertyMoveOutcome::Saved {
            source_revision,
            destination_revision,
        })
    }

    pub fn toggle_task(&self, path: &str, base: &Revision, block_id: &str) -> Result<SaveOutcome> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        self.shared.touched.lock().unwrap().insert(path.to_string());
        let task_statuses = crate::metadata::TaskStatusMap::load(&self.shared.root);
        let edit = crate::metadata::toggle_task(
            &self.vault(),
            &self.shared.catalog,
            path,
            base,
            block_id,
            &task_statuses,
        )?;
        self.finish_edit(path, base, edit)
    }

    pub fn normalize_line_endings(&self, path: &str, base: &Revision) -> Result<SaveOutcome> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        self.shared.touched.lock().unwrap().insert(path.to_string());
        let edit = crate::metadata::normalize_line_endings(&self.vault(), path, base)?;
        self.finish_edit(path, base, edit)
    }

    /// Adds or reuses an authored block anchor through the serialized, revision-checked
    /// core write path. The Host can expose this after the consumer contract is accepted.
    pub fn make_block_portable(
        &self,
        path: &str,
        base: &Revision,
        block_id: &str,
    ) -> Result<crate::metadata::PortableEdit> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        self.shared.touched.lock().unwrap().insert(path.to_string());
        let edit = crate::metadata::make_block_portable(
            &self.vault(),
            &self.shared.catalog,
            path,
            base,
            block_id,
        )?;
        if let crate::metadata::PortableEdit::Saved { revision, .. } = &edit {
            if revision.hash != base.hash {
                self.shared
                    .pending_saves
                    .lock()
                    .unwrap()
                    .insert(path.to_string(), revision.hash.clone());
            }
            self.enqueue(Job::Saved);
        }
        if let crate::metadata::PortableEdit::Saved {
            identity_warning: Some(warning),
            ..
        } = &edit
        {
            self.report_identity_failure(path, warning);
        }
        Ok(edit)
    }

    /// Creates a read-only move plan bound to the current source, destination, and
    /// referrer revisions. The caller keeps this opaque plan until commit or discard.
    pub fn plan_block_move(
        &self,
        source: &crate::index::BlockRef,
        destination: BlockMoveDestination,
        expected_source: &Revision,
        expected_destination: &Revision,
    ) -> Result<BlockMovePlan> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        let reader = self.shared.reader.lock().unwrap();
        crate::block_ops::plan_block_move(
            &vault,
            &self.shared.catalog,
            &reader,
            source,
            destination,
            expected_source,
            expected_destination,
        )
    }

    /// Commits a reviewed cross-note block move and queues all changed notes for indexing.
    pub fn commit_block_move(&self, plan: BlockMovePlan) -> Result<BlockMoveReport> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        {
            let _published = self.shared.published.read().unwrap();
            let vault = self.vault();
            let reader = self.shared.reader.lock().unwrap();
            let actual = crate::block_ops::indexed_referrers(
                &reader,
                &vault,
                &plan.summary.source.note,
                &plan.moved_anchors(),
            )?
            .into_iter()
            .filter(|(note, _)| {
                *note != plan.summary.source.note && *note != plan.summary.destination.note
            })
            .map(|(note, revision)| (note, revision.hash))
            .collect::<std::collections::BTreeMap<_, _>>();
            let expected = plan
                .summary
                .referrers
                .iter()
                .filter(|referrer| {
                    referrer.note != plan.summary.source.note
                        && referrer.note != plan.summary.destination.note
                })
                .map(|referrer| (referrer.note.clone(), referrer.revision.hash.clone()))
                .collect::<std::collections::BTreeMap<_, _>>();
            if actual != expected {
                return Err(Error::StalePlan(
                    "the indexed referrer set changed after planning; review a new plan".into(),
                ));
            }
        }
        let _save = self.shared.save_lock.lock().unwrap();
        let report = crate::block_ops::commit_block_move(
            &self.vault(),
            &self.shared.catalog,
            &self.shared.journal_dir,
            plan,
        )?;
        drop(_save);
        self.after_block_move(&report);
        Ok(report)
    }

    pub fn incomplete_block_moves(&self) -> Result<Vec<IncompleteBlockMove>> {
        crate::block_ops::incomplete_block_moves(&self.shared.journal_dir)
    }

    /// Returns the latest in-process report, including any completed background sweep.
    pub fn block_move_report(&self, move_id: &str) -> Option<BlockMoveReport> {
        self.shared
            .block_move_reports
            .lock()
            .unwrap()
            .get(move_id)
            .cloned()
    }

    /// Retries an incomplete move after an index barrier, discovering indexed referrers
    /// added since the original plan while leaving changed notes untouched.
    pub fn resume_block_move(&self, move_id: &str) -> Result<BlockMoveReport> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        let _move = self.shared.move_gate.lock().unwrap();
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        let reader = self.shared.reader.lock().unwrap();
        let report = crate::block_ops::resume_block_move_with_save_lock(
            &vault,
            &reader,
            &self.shared.catalog,
            &self.shared.journal_dir,
            move_id,
            &self.shared.save_lock,
        )?;
        drop(reader);
        self.after_block_move(&report);
        Ok(report)
    }

    /// Finishes an incomplete move (D131); `confirmed` names the changed revisions the
    /// person accepted.
    pub fn finish_block_move(
        &self,
        move_id: &str,
        confirmed: &std::collections::BTreeMap<String, String>,
    ) -> Result<crate::block_ops::BlockMoveFinish> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        let _move = self.shared.move_gate.lock().unwrap();
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        let reader = self.shared.reader.lock().unwrap();
        let outcome = crate::block_ops::finish_block_move_with_save_lock(
            &vault,
            &reader,
            &self.shared.catalog,
            &self.shared.journal_dir,
            move_id,
            confirmed,
            Some(&self.shared.save_lock),
        )?;
        drop(reader);
        if let crate::block_ops::BlockMoveFinish::Finished { report } = &outcome {
            self.after_block_move(report);
        }
        Ok(outcome)
    }

    /// Drops an incomplete move (D131) without writing any note.
    pub fn dismiss_block_move(&self, move_id: &str) -> Result<()> {
        self.writable()?;
        let _move = self.shared.move_gate.lock().unwrap();
        let vault = self.vault();
        crate::block_ops::dismiss_block_move(
            &vault,
            &self.shared.catalog,
            &self.shared.journal_dir,
            move_id,
        )?;
        self.shared
            .block_move_reports
            .lock()
            .unwrap()
            .remove(move_id);
        // The catalog changed and no note did, so the watcher will not say so.
        self.enqueue(Job::Saved);
        Ok(())
    }

    fn after_block_move(&self, report: &BlockMoveReport) {
        remember_move_report(
            &mut self.shared.block_move_reports.lock().unwrap(),
            report.clone(),
        );
        register_move_writes(&self.shared, &report.written_hashes);
        if !report.written_hashes.is_empty() {
            self.enqueue(Job::Saved);
        }
        // Recovery, catalog retry, and the background sweep all use the journal, so enqueue
        // the move regardless of the current report state or which pending flag is set.
        let _ = self.jobs.send(Job::BlockMoveSweep(report.move_id.clone()));
    }

    /// Queues a committed property or task edit for indexing and reports any trouble
    /// recording identities without hiding the save.
    fn finish_edit(
        &self,
        path: &str,
        base: &Revision,
        edit: crate::metadata::Edit,
    ) -> Result<SaveOutcome> {
        if let SaveOutcome::Saved { revision } = &edit.outcome {
            if revision.hash != base.hash {
                self.shared
                    .pending_saves
                    .lock()
                    .unwrap()
                    .insert(path.to_string(), revision.hash.clone());
            }
            // Even an edit that left the bytes alone may have minted a block's identity.
            // Catalog writes are the app's own, so the watcher will not report them.
            self.enqueue(Job::Saved);
        }
        if let Some(error) = &edit.identity_error {
            self.report_identity_failure(path, error);
        }
        Ok(edit.outcome)
    }

    fn mark_live_saved(&self, path: &str, text: &str) {
        let note_key = self
            .note_identity_id(path)
            .ok()
            .flatten()
            .unwrap_or_else(|| path.to_string());
        for session in self.live.lock().unwrap().values_mut() {
            if session.path == path || session.note_key == note_key {
                session.path = path.to_string();
                session.note_key = note_key.clone();
                session.base_source = text.to_string();
            }
        }
    }

    /// Applies editor changes through a map built from the exact current source revision.
    /// Each batch is one CodeMirror transaction; its ranges refer to the document produced
    /// by the preceding batch. The offset map is rebuilt between batches and never mutated.
    pub fn save_note_edits(
        &self,
        path: &str,
        batches: &[Vec<crate::source_offset::SourceEdit>],
        base: &Revision,
    ) -> Result<SaveOutcome> {
        self.writable()?;
        let file = self.vault().read_note(path)?;
        if file.revision.hash != base.hash {
            return Ok(SaveOutcome::Conflict {
                disk: file.revision,
            });
        }
        let source = file
            .text()
            .ok_or_else(|| Error::InvalidEncoding(path.to_string()))?
            .to_string();
        let source =
            crate::source_offset::apply_editor_batches(&source, batches).map_err(|error| {
                Error::UnsafePatch(format!("editor changes cannot be mapped safely: {error}"))
            })?;
        self.save_note(path, &source, base)
    }

    fn report_identity_failure(&self, path: &str, error: impl std::fmt::Display) {
        (self.shared.sink)(vec![VaultEvent::IndexFailed {
            message: format!(
                "{path} was saved, but its block identities could not be recorded: {error}"
            ),
        }]);
    }

    fn app_property_entity(&self, entity: &str, create_identity: bool) -> Result<Option<String>> {
        self.shared.catalog.refresh()?;
        if let Some(identity) = self.shared.catalog.note_identity_for_path(entity) {
            return Ok(Some(identity.id));
        }
        if is_markdown_path(entity) {
            if create_identity
                && self
                    .vault()
                    .lookup(entity)
                    .is_ok_and(|entry| entry.kind == EntryKind::Note)
            {
                return self.shared.catalog.ensure_note_identity(entity).map(Some);
            }
            return Ok(None);
        }
        Ok(Some(self.shared.catalog.resolve_note_entity(entity)))
    }

    pub fn app_property(
        &self,
        entity: &str,
        key: &str,
    ) -> Result<crate::catalog::AppPropertyState> {
        let Some(resolved) = self.app_property_entity(entity, false)? else {
            return Ok(crate::catalog::AppPropertyState {
                value: None,
                heads: Vec::new(),
                conflicted: false,
                present: false,
            });
        };
        Ok(self.shared.catalog.app_property(&resolved, key))
    }

    pub fn catalog_sync_state(&self) -> CatalogSyncState {
        self.shared.catalog_sync_state.lock().unwrap().clone()
    }

    pub fn catalog_devices(&self) -> Result<Vec<CatalogDeviceState>> {
        self.shared.catalog.refresh()?;
        Ok(self.shared.catalog.devices())
    }

    pub fn retire_catalog_device(
        &self,
        device_id: &str,
        confirmed: bool,
    ) -> Result<Vec<CatalogDeviceState>> {
        self.writable()?;
        self.shared.catalog.retire_device(device_id, confirmed)?;
        self.enqueue(Job::Reconcile);
        Ok(self.shared.catalog.devices())
    }

    /// Orphaned durable identities and their exact current candidates.
    pub fn identity_reviews(&self) -> Vec<IdentityReview> {
        self.shared.identity_reviews()
    }

    /// Drops a review the person decided not to act on. The block's ID stays in the
    /// catalog; dismissal is scoped to this review's candidate set.
    pub fn dismiss_identity_review(&self, block_id: &str) -> Result<()> {
        let candidates = self
            .shared
            .identity_reviews
            .lock()
            .unwrap()
            .get(block_id)
            .map(|review| {
                review
                    .candidates
                    .iter()
                    .map(|candidate| candidate.block_id.clone())
                    .collect::<Vec<_>>()
            })
            .ok_or_else(|| Error::Catalog("identity review is no longer available".into()))?;
        self.dismiss_identity_review_for_candidates(block_id, &candidates)
    }

    /// Dismisses a block review only while the displayed candidate IDs are current.
    pub fn dismiss_identity_review_for_candidates(
        &self,
        block_id: &str,
        candidate_ids: &[String],
    ) -> Result<()> {
        self.writable()?;
        self.wait_for_index_barrier()?;
        let review = self
            .shared
            .identity_reviews
            .lock()
            .unwrap()
            .get(block_id)
            .cloned()
            .ok_or_else(|| Error::Catalog("identity review is no longer available".into()))?;
        let dismissal = block_review_dismissal(&review);
        let expected = DismissedReview::new(
            DismissedReviewKind::BlockOrphan,
            block_id.to_string(),
            candidate_ids.to_vec(),
        );
        if dismissal != expected {
            return Err(Error::StalePlan(
                "block identity review candidates changed; refresh the review".into(),
            ));
        }
        self.persist_review_dismissal(dismissal)?;
        (self.shared.sink)(vec![VaultEvent::IdentityReviewUpdated {
            reviews: self.identity_reviews(),
        }]);
        Ok(())
    }

    fn persist_review_dismissal(&self, review: DismissedReview) -> Result<()> {
        let store_dir = self
            .shared
            .storage
            .store_dir
            .as_deref()
            .ok_or(Error::ReadOnly)?;
        let reviews = persist_dismissed_review(store_dir, review)?;
        *self.shared.dismissed_reviews.lock().unwrap() = reviews;
        Ok(())
    }

    /// Confirms one candidate for an orphaned block, preserving the old ID in the catalog.
    /// The target must still match the published index revision when confirmation arrives.
    pub fn confirm_identity_relink(&self, block_id: &str, candidate_id: &str) -> Result<String> {
        self.writable()?;
        let review = self
            .shared
            .identity_reviews
            .lock()
            .unwrap()
            .get(block_id)
            .cloned()
            .ok_or_else(|| Error::Catalog("identity review is no longer available".into()))?;
        if self
            .shared
            .dismissed_reviews
            .lock()
            .unwrap()
            .contains(&block_review_dismissal(&review))
        {
            return Err(Error::Catalog(
                "identity review is no longer available".into(),
            ));
        }
        let candidate = review
            .candidates
            .iter()
            .find(|candidate| candidate.block_id == candidate_id)
            .cloned()
            .ok_or_else(|| {
                Error::Catalog("the selected identity candidate is not listed".into())
            })?;
        let _published = self.shared.published.read().unwrap();
        let reader = self.shared.reader.lock().unwrap();
        if reader.contains_block_id(block_id)? {
            return Err(Error::Catalog(
                "the source block is present again; refresh identity review".into(),
            ));
        }
        let location = reader
            .block_location(candidate_id)?
            .filter(|location| location.path == candidate.path)
            .ok_or_else(|| {
                Error::Catalog("the selected block changed; refresh identity review".into())
            })?;
        drop(reader);

        let vault = self.shared.vault.read().unwrap();
        let (file, lossy) = vault.read_note_lossy(&candidate.path)?;
        if lossy || file.revision.hash != location.revision_hash {
            return Err(Error::Catalog(
                "the selected block changed; refresh identity review".into(),
            ));
        }
        let text = file.text_lossy();
        let analysis = analyze(&text);
        let fingerprint = block_fingerprints(&candidate.path, &text, &analysis)
            .get(location.ordinal as usize)
            .cloned()
            .ok_or_else(|| {
                Error::Catalog("the selected block changed; refresh identity review".into())
            })?;
        match candidate.matched_by {
            crate::index::IdentityMatch::AuthoredAnchor
                if location.anchor.as_deref() != review.anchor.as_deref() =>
            {
                return Err(Error::Catalog(
                    "the selected block no longer has the reviewed anchor".into(),
                ));
            }
            crate::index::IdentityMatch::ContentHash
                if fingerprint.content_hash != review.fingerprint.content_hash =>
            {
                return Err(Error::Catalog(
                    "the selected block no longer matches the reviewed content".into(),
                ));
            }
            _ => {}
        }
        drop(vault);
        let identity = self
            .shared
            .catalog
            .confirm_identity_relink(&review.fingerprint, &fingerprint)?;
        self.shared
            .identity_reviews
            .lock()
            .unwrap()
            .remove(block_id);
        (self.shared.sink)(vec![VaultEvent::IdentityReviewUpdated {
            reviews: self.identity_reviews(),
        }]);
        self.enqueue(Job::Reconcile);
        Ok(identity)
    }

    pub fn set_app_property(
        &self,
        entity: &str,
        key: &str,
        value: serde_json::Value,
        expected_heads: &[String],
    ) -> Result<crate::catalog::AppPropertyState> {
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

    pub fn set_app_properties(
        &self,
        entity: &str,
        writes: &[AppPropertyWrite],
    ) -> Result<Vec<crate::catalog::AppPropertyState>> {
        self.writable()?;
        let _move = self.shared.move_gate.lock().unwrap();
        let resolved = self.app_property_entity(entity, true)?.ok_or_else(|| {
            Error::Catalog("note identity is missing for app-property write".into())
        })?;
        let states = self.shared.catalog.set_app_properties(&resolved, writes)?;
        self.enqueue(Job::Reconcile);
        Ok(states)
    }

    /// Undo or redo of app-only values on an open note (D22): all keys are head-checked
    /// before anything is written; keys that had no value are retired.
    /// D147 records that absence with `remove`, so inherited values resume.
    pub fn restore_app_properties(
        &self,
        entity: &str,
        restores: &[crate::catalog::AppPropertyRestore],
    ) -> Result<Vec<crate::catalog::AppPropertyState>> {
        self.writable()?;
        let _move = self.shared.move_gate.lock().unwrap();
        let resolved = self.app_property_entity(entity, true)?.ok_or_else(|| {
            Error::Catalog("note identity is missing for app-property restore".into())
        })?;
        let states = self
            .shared
            .catalog
            .restore_app_properties(&resolved, restores)?;
        self.enqueue(Job::Reconcile);
        Ok(states)
    }

    pub fn resolve_app_property(
        &self,
        entity: &str,
        key: &str,
        present: bool,
        value: serde_json::Value,
        competing_heads: &[String],
    ) -> Result<crate::catalog::AppPropertyState> {
        self.writable()?;
        let _move = self.shared.move_gate.lock().unwrap();
        let resolved = self.app_property_entity(entity, true)?.ok_or_else(|| {
            Error::Catalog("note identity is missing for app-property resolution".into())
        })?;
        let expected = competing_heads.to_vec();
        let state = self.shared.catalog.resolve_app_property(
            &resolved,
            key,
            present.then_some(value),
            &expected,
        )?;
        self.enqueue(Job::Reconcile);
        Ok(state)
    }

    /// Creates a note (adding `.md` if the path has none). Never replaces a file.
    pub fn create_note(&self, path: &str, text: &str) -> Result<String> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let created = ops::create_note(&self.shared.root, path, text)?;
        crate::write_token::issue_bytes(&self.shared.root.join(&created), text.as_bytes());
        self.enqueue(Job::Saved);
        Ok(created)
    }

    pub fn create_folder(&self, path: &str) -> Result<()> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        ops::create_folder(&self.shared.root, path)?;
        self.enqueue(Job::Saved);
        Ok(())
    }

    /// Renames or moves a note, attachment or folder, rewriting links to it. Notes edited
    /// meanwhile are left alone and listed as skipped.
    pub fn rename(&self, from: &str, to: &str) -> Result<RenameReport> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let vault = self.vault();
        let mut snapshots = note_identity_snapshots(&vault, Some(from));
        let report = {
            let reader = self.shared.reader.lock().unwrap();
            ops::rename(&vault, &reader, &self.shared.journal_dir, from, to)?
        };
        for (path, before) in ops::pending_rewrites(&self.shared.journal_dir) {
            let snapshot = crate::metadata::snapshot_block_identities(&path, &before);
            snapshots.entry(path).or_insert(snapshot);
        }
        let identity_result = preserve_moved_note_ids(
            &self.shared.root,
            &self.shared.catalog,
            snapshots,
            &report.moved,
            &report.rewritten,
        );
        ops::finish(&self.shared.journal_dir);
        self.after_move(&report);
        identity_result?;
        Ok(report)
    }

    /// Undoes the last rename this vault had, if nothing has taken its old place.
    pub fn undo_rename(&self) -> Result<RenameReport> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let vault = self.vault();
        let snapshots = note_identity_snapshots(&vault, None);
        let report = ops::undo_last_rename(&self.shared.root, &self.shared.journal_dir)?;
        let identity_result = preserve_moved_note_ids(
            &self.shared.root,
            &self.shared.catalog,
            snapshots,
            &report.moved,
            &report.rewritten,
        );
        self.after_move(&report);
        identity_result?;
        Ok(report)
    }

    /// Moves a note, attachment or folder to the vault's `.trash` folder. Catalog
    /// identities move with it, so a new file at the old path starts without its values.
    pub fn trash(&self, path: &str) -> Result<String> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let vault = self.vault();
        let snapshots = note_identity_snapshots(&vault, Some(path));
        self.shared.catalog.refresh()?;
        let claimed = self
            .shared
            .catalog
            .note_identity_records()
            .into_iter()
            .filter(|identity| !identity.orphaned)
            .collect::<Vec<_>>();
        let to = ops::trash(&vault, path, |name| {
            let below = format!("{name}/");
            claimed
                .iter()
                .any(|identity| identity.path == name || identity.path.starts_with(&below))
        })?;
        let below = format!("{path}/");
        let moved = vault
            .notes()
            .filter_map(|note| {
                if note.path == path {
                    return Some((note.path.clone(), to.clone()));
                }
                let rest = note.path.strip_prefix(&below)?;
                Some((note.path.clone(), format!("{to}/{rest}")))
            })
            .collect::<Vec<_>>();
        let identity_result = preserve_moved_note_ids(
            &self.shared.root,
            &self.shared.catalog,
            snapshots,
            &moved,
            &[],
        );
        crate::write_token::issue_absent(&self.shared.root.join(path));
        if let Ok(bytes) = std::fs::read(self.shared.root.join(&to)) {
            crate::write_token::issue_bytes(&self.shared.root.join(&to), &bytes);
        }
        self.enqueue(Job::Saved);
        identity_result?;
        Ok(to)
    }

    fn after_move(&self, report: &RenameReport) {
        for (from, to) in &report.moved {
            crate::write_token::issue_absent(&self.shared.root.join(from));
            if let Ok(bytes) = std::fs::read(self.shared.root.join(to)) {
                crate::write_token::issue_bytes(&self.shared.root.join(to), &bytes);
            }
        }
        for path in &report.rewritten {
            if let Ok(bytes) = std::fs::read(self.shared.root.join(path)) {
                crate::write_token::issue_bytes(&self.shared.root.join(path), &bytes);
            }
        }
        self.shared
            .touched
            .lock()
            .unwrap()
            .extend(report.rewritten.iter().cloned());
        self.shared
            .pending_renames
            .lock()
            .unwrap()
            .extend(report.moved.iter().cloned());
        self.enqueue(Job::Saved);
    }

    /// Asks the writer for a full reconciliation pass. In a read-only vault this is the
    /// Refresh action: a full in-memory rescan (D69).
    pub fn reconcile(&self) {
        self.enqueue(Job::Reconcile);
    }

    /// Asks the writer to clear the index and build it again from the files.
    pub fn rebuild_index(&self) {
        self.enqueue(Job::Rebuild);
    }

    pub fn note_kind(&self, path: &str) -> Option<EntryKind> {
        self.vault().lookup(path).ok().map(|e| e.kind)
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
mod tests;
