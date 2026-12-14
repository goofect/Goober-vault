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
    /// Created only after an explicit W7 bind; ordinary editor sessions stay local.
    collab: Option<crate::collab::YrsSessionBinding>,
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
                collab: None,
            },
        );
        Ok(parse)
    }

    /// Attaches a Yrs text document to an open Stage 4 session. With no snapshot, this
    /// peer seeds the shared document from the current session; with a snapshot, it joins
    /// that shared document and returns any remote edit needed to catch up its editor.
    pub fn collab_bind(
        &self,
        key: &str,
        initial_update: Option<&[u8]>,
        revision: u32,
    ) -> std::result::Result<crate::collab::CollabBindResult, crate::collab::CollabError> {
        let _save = self.shared.save_lock.lock().unwrap();
        let mut sessions = self.live.lock().unwrap();
        let session = sessions
            .get_mut(key)
            .ok_or_else(|| crate::collab::CollabError::LiveSessionMissing(key.to_string()))?;
        if session.collab.is_some() {
            return Err(crate::collab::CollabError::AlreadyBound(key.to_string()));
        }

        let before = crate::source_offset::SourceOffsetMap::new(session.doc.source().as_bytes())?
            .editor_text()
            .to_owned();
        if initial_update.is_some() && session.doc.source() != session.base_source {
            return Err(crate::collab::CollabError::LocalSessionDirty(
                key.to_string(),
            ));
        }
        let binding = match initial_update {
            Some(update) => crate::collab::YrsSessionBinding::from_update(update)?,
            None => crate::collab::YrsSessionBinding::from_source(session.doc.source())?,
        };
        if initial_update.is_some()
            && !before.is_empty()
            && binding.text().is_empty()
            && !binding.has_shared_state()
        {
            return Err(crate::collab::CollabError::InvalidUpdate);
        }
        let edits = crate::collab::diff_editor_text(&before, &binding.text())?;
        let mut next_doc = session.doc.clone();
        if !edits.is_empty() {
            if revision <= next_doc.revision() {
                return Err(crate::collab::CollabError::StaleRevision {
                    current: next_doc.revision(),
                    got: revision,
                });
            }
            next_doc
                .apply(std::slice::from_ref(&edits), revision)
                .map_err(|_| crate::collab::CollabError::TextMismatch)?;
        }
        let initial_update = initial_update.is_none().then(|| binding.state_update());
        session.doc = next_doc;
        let parse = session.doc.parse();
        session.collab = Some(binding);
        Ok(crate::collab::CollabBindResult {
            initial_update,
            edits,
            parse,
        })
    }

    /// Drains local Yrs updates produced by live session ChangeSets. The W7 log writer
    /// persists these in a later slice; remote updates are never placed in this queue.
    pub fn collab_take_local_updates(
        &self,
        key: &str,
    ) -> std::result::Result<Vec<Vec<u8>>, crate::collab::CollabError> {
        let _save = self.shared.save_lock.lock().unwrap();
        let mut sessions = self.live.lock().unwrap();
        let session = sessions
            .get_mut(key)
            .ok_or_else(|| crate::collab::CollabError::LiveSessionMissing(key.to_string()))?;
        session
            .collab
            .as_mut()
            .map(crate::collab::YrsSessionBinding::take_local_updates)
            .ok_or_else(|| crate::collab::CollabError::NotBound(key.to_string()))
    }

    /// Applies one remote Yrs update to the bound LiveDoc and returns the CodeMirror
    /// edit. The caller applies it with history disabled; this path does not enqueue it
    /// as a local update, so it cannot echo to peers.
    pub fn collab_apply_remote_update(
        &self,
        key: &str,
        update: &[u8],
        revision: u32,
    ) -> std::result::Result<crate::collab::CollabRemoteUpdate, crate::collab::CollabError> {
        let _save = self.shared.save_lock.lock().unwrap();
        let mut sessions = self.live.lock().unwrap();
        let session = sessions
            .get_mut(key)
            .ok_or_else(|| crate::collab::CollabError::LiveSessionMissing(key.to_string()))?;
        let binding = session
            .collab
            .as_mut()
            .ok_or_else(|| crate::collab::CollabError::NotBound(key.to_string()))?;
        if revision <= session.doc.revision() {
            return Err(crate::collab::CollabError::StaleRevision {
                current: session.doc.revision(),
                got: revision,
            });
        }
        let edits = binding.apply_remote_update(update)?;
        let mut next_doc = session.doc.clone();
        next_doc
            .apply(std::slice::from_ref(&edits), revision)
            .map_err(|_| crate::collab::CollabError::TextMismatch)?;
        session.doc = next_doc;
        Ok(crate::collab::CollabRemoteUpdate {
            edits,
            parse: session.doc.parse(),
        })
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
        if let Some(binding) = session.collab.as_mut() {
            let mut next_doc = session.doc.clone();
            next_doc.apply(batches, revision)?;
            binding
                .apply_local_batches(batches)
                .map_err(|error| Error::Live(error.to_string()))?;
            session.doc = next_doc;
        } else {
            session.doc.apply(batches, revision)?;
        }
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
mod tests {
    use super::*;
    use crate::vault::tests::sample;
    use std::fs;
    use std::sync::mpsc::Receiver;

    fn open(
        dir: &tempfile::TempDir,
    ) -> (tempfile::TempDir, VaultSession, Receiver<Vec<VaultEvent>>) {
        let idx = tempfile::tempdir().unwrap();
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let s = VaultSession::open(dir.path(), idx.path(), move |e| {
            let _ = tx.lock().unwrap().send(e);
        })
        .unwrap();
        (idx, s, rx)
    }

    #[test]
    fn constructor_creation_expands_the_declared_recipe_and_uses_free_paths() {
        let dir = tempfile::tempdir().unwrap();
        let schemas = dir.path().join(".notes-app/schemas");
        fs::create_dir_all(&schemas).unwrap();
        fs::write(
            schemas.join("Alpha.json"),
            r##"{
              "$id":"Alpha",
              "properties":{"status":{"type":"string","default":"draft"}},
              "x-notes":{"constructor":{
                "path":"Entries/{{slug}}.md",
                "properties":{"label":"{{title}}"},
                "body":"# {{title}}\n\n{{status}} / {{label}}\n"
              }}
            }"##,
        )
        .unwrap();
        let (_idx, session, _events) = open(&dir);

        let created = session
            .create_constructor_note("Alpha", "Alpha item")
            .unwrap();
        let second = session
            .create_constructor_note("Alpha", "Alpha item")
            .unwrap();

        assert_eq!(created, "Entries/alpha-item.md");
        assert_eq!(second, "Entries/alpha-item 2.md");
        let text = fs::read_to_string(dir.path().join(&created)).unwrap();
        assert!(text.starts_with("---\n\"label\": \"Alpha item\"\n\"status\": \"draft\"\n---\n"));
        assert!(text.ends_with("# Alpha item\n\ndraft / Alpha item\n"));
    }

    #[test]
    fn constructor_creation_preserves_bom_schema_crlf_template_and_unicode_output() {
        let dir = tempfile::tempdir().unwrap();
        let schemas = dir.path().join(".notes-app/schemas");
        fs::create_dir_all(&schemas).unwrap();
        let schema = serde_json::json!({
            "$id": "Alpha",
            "x-notes": {"constructor": {
                "path": "Entries/{{slug}}.md",
                "body": "# {{title}}\r\nText 😀\r\n"
            }}
        });
        let json = serde_json::to_string_pretty(&schema)
            .unwrap()
            .replace('\n', "\r\n");
        let mut bytes = b"\xEF\xBB\xBF".to_vec();
        bytes.extend_from_slice(json.as_bytes());
        fs::write(schemas.join("Alpha.schema.json"), bytes).unwrap();
        let (_idx, session, _events) = open(&dir);

        let created = session
            .create_constructor_note("Alpha", "Élève 東京")
            .unwrap();
        assert_eq!(created, "Entries/élève-東京.md");
        assert_eq!(
            fs::read(dir.path().join(&created)).unwrap(),
            "# Élève 東京\r\nText 😀\r\n".as_bytes()
        );

        assert!(session.create_constructor_note("Alpha", "  ").is_err());
        assert_eq!(fs::read_dir(dir.path().join("Entries")).unwrap().count(), 1);
    }

    #[test]
    fn constructor_creation_keeps_two_racing_actions_from_overwriting_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let schemas = dir.path().join(".notes-app/schemas");
        fs::create_dir_all(&schemas).unwrap();
        fs::write(
            schemas.join("Alpha.json"),
            r##"{"$id":"Alpha","x-notes":{"constructor":{"path":"Entries/{{slug}}.md","body":"# {{title}}\n"}}}"##,
        )
        .unwrap();
        let (_idx, session, _events) = open(&dir);
        let start = std::sync::Barrier::new(3);

        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                start.wait();
                session.create_constructor_note("Alpha", "Alpha item")
            });
            let second = scope.spawn(|| {
                start.wait();
                session.create_constructor_note("Alpha", "Alpha item")
            });
            start.wait();
            (
                first.join().unwrap().unwrap(),
                second.join().unwrap().unwrap(),
            )
        });

        let mut paths = [first, second];
        paths.sort();
        assert_eq!(paths, ["Entries/alpha-item 2.md", "Entries/alpha-item.md"]);
        assert_eq!(
            fs::read_to_string(dir.path().join("Entries/alpha-item.md")).unwrap(),
            "# Alpha item\n"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("Entries/alpha-item 2.md")).unwrap(),
            "# Alpha item\n"
        );
    }

    #[test]
    fn constructor_hints_return_empty_for_empty_source_and_error_for_missing_source() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
        fs::write(
            dir.path().join(".notes-app/predicates.json"),
            r#"{"related":{"range":["Alpha"]}}"#,
        )
        .unwrap();
        fs::write(dir.path().join("Alpha.md"), "").unwrap();
        let (_idx, session, _events) = open(&dir);
        session.wait_for_index_barrier().unwrap();

        assert!(
            session
                .constructor_schema_hints("Alpha.md", 0)
                .unwrap()
                .is_empty()
        );
        assert!(
            session
                .constructor_schema_hints("Alpha.md", u32::MAX)
                .is_err()
        );
        assert!(session.constructor_schema_hints("Missing.md", 0).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn constructor_hints_reject_symlinked_source_notes() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
        fs::write(
            dir.path().join(".notes-app/predicates.json"),
            r#"{"related":{"range":["Alpha"]}}"#,
        )
        .unwrap();
        fs::write(dir.path().join("Alpha.md"), "[[Missing]]\n").unwrap();
        symlink(dir.path().join("Alpha.md"), dir.path().join("Linked.md")).unwrap();
        let (_idx, session, _events) = open(&dir);

        assert!(session.constructor_schema_hints("Linked.md", 0).is_err());
    }

    #[test]
    fn constructor_creation_refuses_an_invalid_declared_recipe() {
        let dir = tempfile::tempdir().unwrap();
        let schemas = dir.path().join(".notes-app/schemas");
        fs::create_dir_all(&schemas).unwrap();
        fs::write(
            schemas.join("Alpha.json"),
            r#"{"$id":"Alpha","x-notes":{"constructor":{"path":""}}}"#,
        )
        .unwrap();
        let (_idx, session, _events) = open(&dir);

        assert!(
            session
                .create_constructor_note("Alpha", "Alpha item")
                .is_err()
        );
        assert!(!dir.path().join("Alpha/alpha-item.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn constructor_creation_refuses_symlinked_parent_directories() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let schemas = dir.path().join(".notes-app/schemas");
        fs::create_dir_all(&schemas).unwrap();
        fs::write(
            schemas.join("Alpha.json"),
            r#"{"$id":"Alpha","x-notes":{"constructor":{"path":"Entries/{{slug}}.md"}}}"#,
        )
        .unwrap();
        symlink(outside.path(), dir.path().join("Entries")).unwrap();
        let (_idx, session, _events) = open(&dir);

        assert!(
            session
                .create_constructor_note("Alpha", "Alpha item")
                .is_err()
        );
        assert!(!outside.path().join("alpha-item.md").exists());
    }

    #[test]
    fn constructor_hints_use_unresolved_edge_spans_and_join_ranges_in_registry_order() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
        fs::write(
            dir.path().join(".notes-app/predicates.json"),
            r#"{
              "zeta":{"range":["Shared","Zulu"],"promote":[{"heading":"Scope"}]},
              "alpha":{"range":["Alpha","Shared"],"promote":[{"heading":"Scope"}]},
              "related":{"range":["Related"]}
            }"#,
        )
        .unwrap();
        let source = "\u{feff}😀\r\n## Scope\r\nA [[Missing]]\r\n## Other\r\nB [[Missing]]\r\nrelated:: [[Missing]]\r\n";
        fs::write(dir.path().join("Alpha.md"), source).unwrap();
        let (_idx, session, _events) = open(&dir);
        session.wait_for_index_barrier().unwrap();

        let editor = crate::source_offset::SourceOffsetMap::new(source.as_bytes()).unwrap();
        let text = editor.editor_text();
        let positions = text
            .match_indices("[[Missing]]")
            .map(|(byte, _)| text[..byte + 2].encode_utf16().count() as u32)
            .collect::<Vec<_>>();

        assert_eq!(
            session
                .constructor_schema_hints("Alpha.md", positions[0])
                .unwrap(),
            ["Alpha", "Shared", "Zulu"]
        );
        assert!(
            session
                .constructor_schema_hints("Alpha.md", positions[1])
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            session
                .constructor_schema_hints("Alpha.md", positions[2])
                .unwrap(),
            ["Related"]
        );

        let changed_source = "😀\r\n## Scope\r\n[[Missing]]\r\n";
        fs::write(dir.path().join("Alpha.md"), changed_source).unwrap();
        let changed_editor =
            crate::source_offset::SourceOffsetMap::new(changed_source.as_bytes()).unwrap();
        let changed_text = changed_editor.editor_text();
        let target_start = changed_text.find("[[Missing]]").unwrap();
        let position = changed_text[..target_start + 2].encode_utf16().count() as u32;
        assert!(
            session
                .constructor_schema_hints("Alpha.md", position)
                .unwrap()
                .is_empty()
        );
    }

    fn write_connect_fixture(dir: &tempfile::TempDir, source: &[u8], target: &str) {
        fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
        fs::write(
            dir.path().join(".notes-app/views/graph.json"),
            r#"{
              "id":"graph","name":"Graph","kind":"graph","source":"notes",
              "on_connect":{"predicate":"related"}
            }"#,
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/predicates.json"),
            r#"{"related":{"cardinality":"many"}}"#,
        )
        .unwrap();
        fs::write(dir.path().join("Alpha.md"), source).unwrap();
        let target_path = dir.path().join(target);
        fs::create_dir_all(target_path.parent().unwrap()).unwrap();
        fs::write(target_path, "Target.\n").unwrap();
    }

    fn connect_request(
        source_path: &str,
        target_path: &str,
        base: Revision,
    ) -> crate::views::SavedViewWriteBack {
        crate::views::SavedViewWriteBack::Connect {
            view_id: "graph".into(),
            source_path: source_path.into(),
            target_path: target_path.into(),
            base,
            target: PropertyTarget::File,
            predicate: "related".into(),
            replace_of: None,
            replace_app_revision: None,
            confirmed_domain_range: None,
        }
    }

    fn write_schema_connect_fixture(
        dir: &tempfile::TempDir,
        source_schema: &str,
        target_schema: &str,
        predicate_declaration: &str,
    ) {
        fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            dir.path().join(".notes-app/views/graph.json"),
            r#"{
              "id":"graph","name":"Graph","kind":"graph","source":"notes",
              "on_connect":{"predicate":"related"}
            }"#,
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/predicates.json"),
            predicate_declaration,
        )
        .unwrap();
        for (folder, file, schema_id) in [
            ("source", "source.schema.json", source_schema),
            ("target", "target.schema.json", target_schema),
        ] {
            let schema = serde_json::json!({
                "$id": schema_id,
                "x-notes": { "match": [{ "folder": format!("{folder}/**") }] },
                "properties": {
                    "related": {
                        "type": "array",
                        "items": { "type": "string", "x-notes": { "kind": "link" } }
                    }
                }
            });
            fs::write(
                dir.path().join(".notes-app/schemas").join(file),
                serde_json::to_vec(&schema).unwrap(),
            )
            .unwrap();
        }
        fs::create_dir_all(dir.path().join("source")).unwrap();
        fs::create_dir_all(dir.path().join("target")).unwrap();
        fs::write(dir.path().join("source/Alpha.md"), "Alpha.\n").unwrap();
        fs::write(dir.path().join("target/Bravo.md"), "Bravo.\n").unwrap();
    }

    fn schema_connect_request(
        base: Revision,
        confirmed_domain_range: Vec<crate::views::SavedViewConnectFailureSide>,
    ) -> crate::views::SavedViewWriteBack {
        crate::views::SavedViewWriteBack::Connect {
            view_id: "graph".into(),
            source_path: "source/Alpha.md".into(),
            target_path: "target/Bravo.md".into(),
            base,
            target: PropertyTarget::File,
            predicate: "related".into(),
            replace_of: None,
            replace_app_revision: None,
            confirmed_domain_range: Some(confirmed_domain_range),
        }
    }

    #[test]
    fn saved_view_connect_requires_confirmation_when_source_is_outside_domain() {
        let dir = tempfile::tempdir().unwrap();
        write_schema_connect_fixture(
            &dir,
            "actual_source_schema",
            "target_schema",
            r#"{"related":{"cardinality":"many","domain":["required_source_schema"],"range":["target_schema"]}}"#,
        );
        let (_index_dir, session, _events) = open(&dir);
        let base = session
            .read_note_source("source/Alpha.md")
            .unwrap()
            .revision;

        let outcome = session
            .saved_view_write_back(schema_connect_request(base, Vec::new()))
            .unwrap();

        assert_eq!(
            outcome,
            crate::views::SavedViewWriteBackOutcome::DomainRangeConfirmationRequired {
                failed_sides: vec![crate::views::SavedViewConnectFailureSide::Domain],
            }
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("source/Alpha.md")).unwrap(),
            "Alpha.\n"
        );
    }

    #[test]
    fn saved_view_connect_requires_confirmation_when_target_is_outside_range() {
        let dir = tempfile::tempdir().unwrap();
        write_schema_connect_fixture(
            &dir,
            "source_schema",
            "actual_target_schema",
            r#"{"related":{"cardinality":"many","domain":["source_schema"],"range":["required_target_schema"]}}"#,
        );
        let (_index_dir, session, _events) = open(&dir);
        let base = session
            .read_note_source("source/Alpha.md")
            .unwrap()
            .revision;

        let outcome = session
            .saved_view_write_back(schema_connect_request(base, Vec::new()))
            .unwrap();

        assert_eq!(
            outcome,
            crate::views::SavedViewWriteBackOutcome::DomainRangeConfirmationRequired {
                failed_sides: vec![crate::views::SavedViewConnectFailureSide::Range],
            }
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("source/Alpha.md")).unwrap(),
            "Alpha.\n"
        );
    }

    #[test]
    fn saved_view_connect_writes_only_after_confirming_failed_domain_and_range() {
        let dir = tempfile::tempdir().unwrap();
        write_schema_connect_fixture(
            &dir,
            "actual_source_schema",
            "actual_target_schema",
            r#"{"related":{"cardinality":"many","domain":["required_source_schema"],"range":["required_target_schema"]}}"#,
        );
        let (_index_dir, session, _events) = open(&dir);
        let base = session
            .read_note_source("source/Alpha.md")
            .unwrap()
            .revision;

        let prompt = session
            .saved_view_write_back(schema_connect_request(base.clone(), Vec::new()))
            .unwrap();
        assert_eq!(
            prompt,
            crate::views::SavedViewWriteBackOutcome::DomainRangeConfirmationRequired {
                failed_sides: vec![
                    crate::views::SavedViewConnectFailureSide::Domain,
                    crate::views::SavedViewConnectFailureSide::Range,
                ],
            }
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("source/Alpha.md")).unwrap(),
            "Alpha.\n"
        );

        let confirmed = session
            .saved_view_write_back(schema_connect_request(
                base,
                vec![
                    crate::views::SavedViewConnectFailureSide::Domain,
                    crate::views::SavedViewConnectFailureSide::Range,
                ],
            ))
            .unwrap();
        assert!(matches!(
            confirmed,
            crate::views::SavedViewWriteBackOutcome::Saved { .. }
        ));
        assert!(
            fs::read_to_string(dir.path().join("source/Alpha.md"))
                .unwrap()
                .contains("[[target/Bravo]]")
        );
        session.wait_for_index_barrier().unwrap();
        let inspector = session
            .property_inspector("source/Alpha.md", None, None, "2026-12-14")
            .unwrap();
        let relation = inspector
            .properties
            .iter()
            .find(|property| property.key == "related")
            .expect("the written relation remains visible in the inspector");
        assert!(
            relation
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "relation_domain")
        );
        assert!(
            relation
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "relation_range")
        );
    }

    #[test]
    fn saved_view_connect_does_not_write_after_the_source_changes_during_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        write_schema_connect_fixture(
            &dir,
            "actual_source_schema",
            "target_schema",
            r#"{"related":{"cardinality":"many","domain":["required_source_schema"]}}"#,
        );
        let (_index_dir, session, _events) = open(&dir);
        let base = session
            .read_note_source("source/Alpha.md")
            .unwrap()
            .revision;

        let prompt = session
            .saved_view_write_back(schema_connect_request(base.clone(), Vec::new()))
            .unwrap();
        assert_eq!(
            prompt,
            crate::views::SavedViewWriteBackOutcome::DomainRangeConfirmationRequired {
                failed_sides: vec![crate::views::SavedViewConnectFailureSide::Domain],
            }
        );
        fs::write(dir.path().join("source/Alpha.md"), "External edit.\n").unwrap();

        let confirmed = session
            .saved_view_write_back(schema_connect_request(
                base,
                vec![crate::views::SavedViewConnectFailureSide::Domain],
            ))
            .unwrap();

        assert!(matches!(
            confirmed,
            crate::views::SavedViewWriteBackOutcome::Conflict { .. }
        ));
        assert_eq!(
            fs::read_to_string(dir.path().join("source/Alpha.md")).unwrap(),
            "External edit.\n"
        );
    }

    #[test]
    fn saved_view_connect_refuses_invalid_domain_or_range_declarations() {
        for (predicate_declaration, side) in [
            (
                r#"{"related":{"cardinality":"many","domain":[7]}}"#,
                "domain",
            ),
            (
                r#"{"related":{"cardinality":"many","range":[false]}}"#,
                "range",
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            write_connect_fixture(&dir, b"Alpha.\n", "Bravo.md");
            fs::write(
                dir.path().join(".notes-app/predicates.json"),
                predicate_declaration,
            )
            .unwrap();
            let (_index_dir, session, _events) = open(&dir);
            let base = session.read_note_source("Alpha.md").unwrap().revision;

            let error = session
                .saved_view_write_back(connect_request("Alpha.md", "Bravo.md", base))
                .unwrap_err();

            assert!(matches!(error, Error::InvalidQuery(message) if message.contains(side)));
            assert_eq!(fs::read(dir.path().join("Alpha.md")).unwrap(), b"Alpha.\n");
        }
    }

    #[test]
    fn saved_view_connect_does_not_check_undeclared_domain_or_range() {
        let dir = tempfile::tempdir().unwrap();
        write_schema_connect_fixture(
            &dir,
            "actual_source_schema",
            "actual_target_schema",
            r#"{"related":{"cardinality":"many"}}"#,
        );
        let (_index_dir, session, _events) = open(&dir);
        let base = session
            .read_note_source("source/Alpha.md")
            .unwrap()
            .revision;

        let outcome = session
            .saved_view_write_back(schema_connect_request(base, Vec::new()))
            .unwrap();

        assert!(matches!(
            outcome,
            crate::views::SavedViewWriteBackOutcome::Saved { .. }
        ));
    }

    #[test]
    fn property_link_suggestions_use_the_range_and_field_ranking() {
        let dir = tempfile::tempdir().unwrap();
        let schemas = dir.path().join(".notes-app/schemas");
        fs::create_dir_all(&schemas).unwrap();
        fs::write(
            dir.path().join(".notes-app/predicates.json"),
            r#"{"link_field":{"range":["fixture_target"]}}"#,
        )
        .unwrap();
        fs::write(
            schemas.join("current.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"property":"fixture_class","equals":"current"}]},
              "properties":{
                "fixture_class":{"type":"string"},
                "attribute_a":{"type":"string"},
                "non_link_field":{"type":"string","x-notes":{"disambiguate_by":["attribute_a"]}},
                "link_field":{"type":"string","x-notes":{"kind":"link","disambiguate_by":["attribute_a"]}}
              }
            }"#,
        )
        .unwrap();
        fs::write(
            schemas.join("target.schema.json"),
            r#"{
              "$id":"fixture_target",
              "x-notes":{"match":[{"property":"fixture_class","equals":"target"}]},
              "properties":{"fixture_class":{"type":"string"}}
            }"#,
        )
        .unwrap();
        fs::write(schemas.join("broken.schema.json"), "{").unwrap();
        fs::write(
            dir.path().join("Current.md"),
            "---\nfixture_class: current\nattribute_a: local\n---\n",
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("0")).unwrap();
        fs::create_dir_all(dir.path().join("A")).unwrap();
        fs::create_dir_all(dir.path().join("M")).unwrap();
        fs::write(
            dir.path().join("0/Alpha.md"),
            "---\nfixture_class: other\nattribute_a: local\n---\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("A/Alpha.md"),
            "---\nfixture_class: target\nATTRIBUTE_A: different\n---\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("M/Alpha.md"),
            "---\nfixture_class: target\nATTRIBUTE_A: local\n---\n",
        )
        .unwrap();
        let (_index, session, _events) = open(&dir);

        assert!(matches!(
            session.suggest_links_for_note("Missing.md", "link_field", "alpha", 10),
            Err(crate::Error::NotANote(_))
        ));

        let completion_order = session
            .suggest_links("alpha", 10)
            .unwrap()
            .into_iter()
            .map(|suggestion| suggestion.path)
            .collect::<Vec<_>>();
        assert_eq!(completion_order, ["0/Alpha.md", "A/Alpha.md", "M/Alpha.md"]);

        let suggestions = session
            .suggest_links_for_property("Current.md", "link_field", "alpha", 2)
            .unwrap();
        assert_eq!(
            suggestions
                .iter()
                .map(|suggestion| suggestion.path.as_str())
                .collect::<Vec<_>>(),
            ["M/Alpha.md", "A/Alpha.md"]
        );
        assert_eq!(
            session
                .suggest_links_for_property("Current.md", "link_field", "alpha", 1)
                .unwrap()[0]
                .path,
            "M/Alpha.md"
        );
        assert_eq!(
            session
                .suggest_links_for_property("Current.md", "link_field", "", 1)
                .unwrap()[0]
                .path,
            "M/Alpha.md"
        );

        let case_variant_field_order = session
            .suggest_links_for_note("Current.md", "LINK_FIELD", "alpha", 10)
            .unwrap()
            .into_iter()
            .map(|suggestion| suggestion.path)
            .collect::<Vec<_>>();
        assert_eq!(
            case_variant_field_order,
            ["0/Alpha.md", "M/Alpha.md", "A/Alpha.md"]
        );

        let non_link_field_order = session
            .suggest_links_for_note("Current.md", "non_link_field", "alpha", 10)
            .unwrap()
            .into_iter()
            .map(|suggestion| suggestion.path)
            .collect::<Vec<_>>();
        assert_eq!(non_link_field_order, completion_order);
    }

    #[test]
    fn property_link_suggestions_apply_the_range_before_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let schemas = dir.path().join(".notes-app/schemas");
        fs::create_dir_all(&schemas).unwrap();
        fs::write(
            dir.path().join(".notes-app/predicates.json"),
            r#"{"link_field":{"range":["fixture_target"]}}"#,
        )
        .unwrap();
        fs::write(
            schemas.join("current.schema.json"),
            r#"{
              "$id":"fixture_current",
              "x-notes":{"match":[{"property":"fixture_class","equals":"current"}]},
              "properties":{"link_field":{"type":"string","x-notes":{"kind":"link"}}}
            }"#,
        )
        .unwrap();
        fs::write(
            schemas.join("target.schema.json"),
            r#"{
              "$id":"fixture_target",
              "x-notes":{"match":[{"property":"fixture_class","equals":"target"}]},
              "properties":{"fixture_class":{"type":"string"}}
            }"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("Current.md"),
            "---\nfixture_class: current\n---\n",
        )
        .unwrap();
        for index in 0..13 {
            let path = dir.path().join(format!("other/Alpha{index:02}.md"));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "---\nfixture_class: other\n---\n").unwrap();
        }
        let target = dir.path().join("target/ZZZZZZZZ.md");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(target, "---\nfixture_class: target\n---\n").unwrap();
        let (_index, session, _events) = open(&dir);

        let suggestions = session
            .suggest_links_for_property("Current.md", "link_field", "", 1)
            .unwrap();
        assert_eq!(suggestions.len(), 1);
        assert_eq!(suggestions[0].path, "target/ZZZZZZZZ.md");
    }

    #[test]
    fn property_link_suggestions_do_not_include_notes_when_the_range_schema_is_invalid() {
        let dir = tempfile::tempdir().unwrap();
        let schemas = dir.path().join(".notes-app/schemas");
        fs::create_dir_all(&schemas).unwrap();
        fs::write(
            dir.path().join(".notes-app/predicates.json"),
            r#"{"link_field":{"range":["fixture_target"]}}"#,
        )
        .unwrap();
        fs::write(
            schemas.join("current.schema.json"),
            r#"{
              "$id":"fixture_current",
              "x-notes":{"match":[{"property":"fixture_class","equals":"current"}]},
              "properties":{"link_field":{"type":"string","x-notes":{"kind":"link"}}}
            }"#,
        )
        .unwrap();
        fs::write(schemas.join("target.schema.json"), "not JSON").unwrap();
        fs::write(
            dir.path().join("Current.md"),
            "---\nfixture_class: current\n---\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("Alpha.md"),
            "---\nfixture_class: target\n---\n",
        )
        .unwrap();
        let (_index, session, _events) = open(&dir);

        assert_eq!(
            session
                .suggest_links_for_note("Current.md", "link_field", "alpha", 12)
                .unwrap()
                .len(),
            1,
            "the note remains available to unfiltered completion"
        );
        assert!(
            session
                .suggest_links_for_property("Current.md", "link_field", "alpha", 12)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn revision_checked_link_slot_patch_preserves_bom_and_crlf() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("item.md"),
            b"\xef\xbb\xbf---\r\nfixture_class: item\r\n---\r\nEntry.\r\n",
        )
        .unwrap();
        let (_index, session, _events) = open(&dir);
        let base = session.vault().read_note("item.md").unwrap().revision;

        let saved = session
            .patch_property(
                "item.md",
                &base,
                PropertyTarget::File,
                "owner",
                PropertyPatch::Add(Value::String("[[Alpha]]".into())),
            )
            .unwrap();
        assert!(matches!(saved, SaveOutcome::Saved { .. }));
        let after = fs::read(dir.path().join("item.md")).unwrap();
        assert!(after.starts_with(b"\xef\xbb\xbf"));
        assert!(after.windows(2).any(|pair| pair == b"\r\n"));
        assert!(
            after
                .iter()
                .enumerate()
                .all(|(index, byte)| *byte != b'\n' || index > 0 && after[index - 1] == b'\r')
        );
        assert!(
            String::from_utf8(after.clone())
                .unwrap()
                .contains("[[Alpha]]")
        );

        let stale = session
            .patch_property(
                "item.md",
                &base,
                PropertyTarget::File,
                "owner",
                PropertyPatch::Set(Value::String("[[Bravo]]".into())),
            )
            .unwrap();
        assert!(matches!(stale, SaveOutcome::Conflict { .. }));
        assert_eq!(fs::read(dir.path().join("item.md")).unwrap(), after);
    }

    #[test]
    fn link_slot_patch_does_not_recreate_a_note_that_disappeared() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
        let (_index, session, _events) = open(&dir);
        let base = session.vault().read_note("item.md").unwrap().revision;
        fs::remove_file(dir.path().join("item.md")).unwrap();

        assert!(
            session
                .patch_property(
                    "item.md",
                    &base,
                    PropertyTarget::File,
                    "owner",
                    PropertyPatch::Add(Value::String("[[Alpha]]".into())),
                )
                .is_err()
        );
        assert!(!dir.path().join("item.md").exists());
    }

    #[test]
    fn link_slot_patch_does_not_overwrite_an_unreadable_path() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
        let (_index, session, _events) = open(&dir);
        let base = session.vault().read_note("item.md").unwrap().revision;
        fs::remove_file(dir.path().join("item.md")).unwrap();
        fs::create_dir(dir.path().join("item.md")).unwrap();

        assert!(
            session
                .patch_property(
                    "item.md",
                    &base,
                    PropertyTarget::File,
                    "owner",
                    PropertyPatch::Add(Value::String("[[Alpha]]".into())),
                )
                .is_err()
        );
        assert!(dir.path().join("item.md").is_dir());
    }

    #[test]
    fn link_slot_patch_does_not_treat_an_evicted_note_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
        let (_index, session, _events) = open(&dir);
        let mut vault = crate::vault::Vault::open(dir.path()).unwrap();
        let base = vault.read_note("item.md").unwrap().revision;
        vault.mark_unavailable_for_test("item.md");
        *session.shared.vault.write().unwrap() = std::sync::Arc::new(vault);
        fs::remove_file(dir.path().join("item.md")).unwrap();

        let result = session.patch_property(
            "item.md",
            &base,
            PropertyTarget::File,
            "owner",
            PropertyPatch::Add(Value::String("[[Alpha]]".into())),
        );
        assert!(matches!(result, Err(crate::Error::FileUnavailable(_))));
        assert!(!dir.path().join("item.md").exists());
    }

    #[test]
    fn link_slot_patch_refuses_a_non_utf8_note_without_changing_its_bytes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("item.md"), b"Entry.\n\xff\n").unwrap();
        let (_index, session, _events) = open(&dir);
        let base = session.vault().read_note("item.md").unwrap().revision;
        let before = fs::read(dir.path().join("item.md")).unwrap();

        assert!(
            session
                .patch_property(
                    "item.md",
                    &base,
                    PropertyTarget::File,
                    "owner",
                    PropertyPatch::Add(Value::String("[[Alpha]]".into())),
                )
                .is_err()
        );
        assert_eq!(fs::read(dir.path().join("item.md")).unwrap(), before);
    }

    #[test]
    #[ignore = "D143 does not decide whether an invalid range suppresses suggestions or falls back to unfiltered completion."]
    fn invalid_predicate_range_does_not_offer_unfiltered_link_suggestions() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
        fs::write(
            dir.path().join(".notes-app/predicates.json"),
            r#"{"link_field":{"range":"fixture_target"}}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("Current.md"),
            "---\nfixture_class: current\n---\n",
        )
        .unwrap();
        fs::write(dir.path().join("Alpha.md"), "Alpha.\n").unwrap();
        let (_index, session, _events) = open(&dir);

        let suggestions = session
            .suggest_links_for_property("Current.md", "link_field", "alpha", 12)
            .unwrap();
        assert!(suggestions.is_empty());
    }

    fn next(rx: &Receiver<Vec<VaultEvent>>) -> Vec<VaultEvent> {
        rx.recv_timeout(Duration::from_secs(5))
            .expect("an event batch")
    }

    #[test]
    fn save_completes_while_a_large_vault_index_pass_is_active() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let data_dir = temp.path().join("app-data");
        fs::create_dir_all(&vault).unwrap();
        let source = "entry\n";
        fs::write(vault.join("target.md"), source).unwrap();
        let session = Arc::new(VaultSession::open(&vault, &data_dir, |_| {}).unwrap());
        let base = Revision::of(source.as_bytes(), None);
        for note in 0..10_000 {
            fs::write(vault.join(format!("item-{note:05}.md")), "entry\n").unwrap();
        }

        let (indexing_tx, indexing_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        *session.shared.index_pass_gate.lock().unwrap() = Some((indexing_tx, resume_rx));
        session.enqueue(Job::Rebuild);
        indexing_rx.recv().unwrap();
        assert!(session.shared.index_building.load(Ordering::SeqCst));

        let (saved_tx, saved_rx) = mpsc::channel();
        let saving_session = Arc::clone(&session);
        let barrier_requests = session.shared.index_barrier_requests.load(Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(10);
        let saving = std::thread::spawn(move || {
            let result = saving_session.save_note("target.md", "saved\n", &base);
            let _ = saved_tx.send(result);
        });
        let progress = loop {
            if session.shared.writer_lock_requests.load(Ordering::SeqCst) != 0
                || session.shared.index_barrier_requests.load(Ordering::SeqCst) != barrier_requests
            {
                break None;
            }
            if let Ok(result) = saved_rx.try_recv() {
                break Some(result);
            }
            if Instant::now() >= deadline {
                break None;
            }
            std::thread::yield_now();
        };
        let completed_during_index = progress.is_some();
        let _ = resume_tx.send(());
        let result = progress.unwrap_or_else(|| saved_rx.recv().unwrap());
        saving.join().unwrap();
        session.wait_for_index_barrier().unwrap();

        assert!(
            completed_during_index,
            "a note save must not queue behind the index writer"
        );
        assert!(matches!(result.unwrap(), SaveOutcome::Saved { .. }));
        assert_eq!(session.vault().notes().count(), 10_001);
    }

    #[test]
    fn revision_checked_patch_does_not_create_an_evicted_note_as_empty() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let data_dir = temp.path().join("app-data");
        fs::create_dir_all(&vault).unwrap();
        let source = "---\nstatus: before\n---\nEntry.\n";
        let note_path = vault.join("Alpha.md");
        fs::write(&note_path, source).unwrap();
        let session = VaultSession::open(&vault, &data_dir, |_| {}).unwrap();
        let base = Revision::of(source.as_bytes(), None);
        let mut unavailable = crate::vault::Vault::open(&vault).unwrap();
        unavailable.mark_unavailable_for_test("Alpha.md");
        fs::remove_file(&note_path).unwrap();
        *session.shared.vault.write().unwrap() = Arc::new(unavailable);

        let result = session.patch_property(
            "Alpha.md",
            &base,
            PropertyTarget::File,
            "status",
            PropertyPatch::Set(Value::String("after".into())),
        );

        assert!(
            matches!(result, Err(crate::Error::FileUnavailable(_))),
            "an evicted note must stay unavailable, got {result:?}"
        );
        assert!(!note_path.exists());
        assert_eq!(session.note_kind("Alpha.md"), Some(EntryKind::Note));
    }

    #[test]
    fn dirty_live_edits_do_not_create_note_lock_files() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let data_dir = temp.path().join("app-data");
        fs::create_dir_all(&vault).unwrap();
        let source = "---\nstatus: old\n---\nEntry.\n";
        fs::write(vault.join("Alpha.md"), source).unwrap();
        let base = Revision::of(source.as_bytes(), None);
        let session = VaultSession::open(&vault, &data_dir, |_| {}).unwrap();
        session.live_open("editor", "Alpha.md", None, 1).unwrap();
        let append = |text: &str, insert: &str| {
            let end = text.encode_utf16().count() as u32;
            vec![vec![crate::source_offset::SourceEdit {
                from: end,
                to: end,
                insert: insert.into(),
            }]]
        };
        let discarded_text = format!("{source}discarded\n");
        session
            .live_edit("editor", 2, &append(source, "discarded\n"))
            .unwrap();
        let note_locks = session.store_dir().unwrap().join("note-locks");
        assert!(!note_locks.exists());
        session
            .live_edit(
                "editor",
                3,
                &[vec![crate::source_offset::SourceEdit {
                    from: 0,
                    to: discarded_text.encode_utf16().count() as u32,
                    insert: source.into(),
                }]],
            )
            .unwrap();
        assert_eq!(
            session
                .live
                .lock()
                .unwrap()
                .get("editor")
                .unwrap()
                .doc
                .source(),
            source
        );
        assert!(!note_locks.exists());

        let saved_text = format!("{source}saved\n");
        session
            .live_edit("editor", 4, &append(source, "saved\n"))
            .unwrap();
        assert!(matches!(
            session.save_note("Alpha.md", &saved_text, &base).unwrap(),
            SaveOutcome::Saved { .. }
        ));
        assert!(!note_locks.exists());

        session
            .live_edit("editor", 5, &append(&saved_text, "after save\n"))
            .unwrap();
        drop(session);
        let reopened = VaultSession::open(&vault, &data_dir, |_| {}).unwrap();
        assert!(!reopened.store_dir().unwrap().join("note-locks").exists());
    }

    #[test]
    fn cross_store_property_conflict_waits_for_an_explicit_choice() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            dir.path().join(".notes-app/schemas/item.schema.json"),
            r#"{"$id":"item_schema","x-notes":{"match":[{"folder":"**"}]},
              "properties":{"status":{"type":"string","x-notes":{"storage":"app"}}}}"#,
        )
        .unwrap();
        let original = "\u{feff}---\r\nstatus: \"markdown_é\"\r\n---\r\nEntry.\r\n";
        fs::write(dir.path().join("item.md"), original).unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let initial_revision = session.vault().read_note("item.md").unwrap().revision;
        session
            .set_app_property("item.md", "status", Value::String(String::new()), &[])
            .unwrap();
        session.wait_for_index_barrier().unwrap();

        let inspector = session
            .property_inspector("item.md", None, None, "2026-12-13")
            .unwrap();
        let status = inspector
            .properties
            .iter()
            .find(|property| property.key == "status")
            .unwrap();
        assert_eq!(status.value, None);
        assert!(status.conflicted);
        assert!(
            status
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "storage_conflict")
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("item.md")).unwrap(),
            original
        );
        assert_eq!(
            session.app_property("item.md", "status").unwrap().value,
            Some(Value::String(String::new()))
        );

        let unrelated_edit = format!("{original}Unrelated edit café.\r\n");
        assert!(matches!(
            session
                .save_note("item.md", &unrelated_edit, &initial_revision)
                .unwrap(),
            SaveOutcome::Saved { .. }
        ));
        session.wait_for_index_barrier().unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("item.md")).unwrap(),
            unrelated_edit
        );

        let inspector = session
            .property_inspector("item.md", None, None, "2026-12-13")
            .unwrap();
        let status = inspector
            .properties
            .iter()
            .find(|property| property.key == "status")
            .unwrap();
        assert_eq!(status.value, None);
        assert!(status.conflicted);
        assert!(
            status
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "storage_conflict")
        );

        assert!(matches!(
            session
                .patch_property(
                    "item.md",
                    &initial_revision,
                    PropertyTarget::File,
                    "status",
                    crate::metadata::PropertyPatch::Remove,
                )
                .unwrap(),
            SaveOutcome::Conflict { .. }
        ));
        assert_eq!(
            fs::read_to_string(dir.path().join("item.md")).unwrap(),
            unrelated_edit
        );
        let inspector = session
            .property_inspector("item.md", None, None, "2026-12-13")
            .unwrap();
        let status = inspector
            .properties
            .iter()
            .find(|property| property.key == "status")
            .unwrap();
        assert!(status.conflicted);
        assert!(
            status
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "storage_conflict")
        );

        let current_revision = session.vault().read_note("item.md").unwrap().revision;
        assert!(matches!(
            session
                .patch_property(
                    "item.md",
                    &current_revision,
                    PropertyTarget::File,
                    "status",
                    crate::metadata::PropertyPatch::Remove,
                )
                .unwrap(),
            SaveOutcome::Saved { .. }
        ));
        session.wait_for_index_barrier().unwrap();

        let inspector = session
            .property_inspector("item.md", None, None, "2026-12-13")
            .unwrap();
        let status = inspector
            .properties
            .iter()
            .find(|property| property.key == "status")
            .unwrap();
        assert_eq!(status.value, Some(Value::String(String::new())));
        assert!(!status.conflicted);
        assert!(
            !status
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "storage_conflict")
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("item.md")).unwrap(),
            "\u{feff}---\r\n---\r\nEntry.\r\nUnrelated edit café.\r\n"
        );
    }

    #[test]
    fn racing_markdown_and_app_writes_report_the_cross_store_conflict() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            dir.path().join(".notes-app/schemas/item.schema.json"),
            r#"{"$id":"item_schema","x-notes":{"match":[{"folder":"**"}]},
              "properties":{"status":{"type":"string","x-notes":{"storage":"app"}}}}"#,
        )
        .unwrap();
        fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        session.wait_for_index_barrier().unwrap();
        let base = session.vault().read_note("item.md").unwrap().revision;
        let barrier = std::sync::Barrier::new(3);

        std::thread::scope(|scope| {
            let markdown_barrier = &barrier;
            let markdown_session = &session;
            let markdown_base = &base;
            let markdown = scope.spawn(move || {
                markdown_barrier.wait();
                markdown_session.patch_property(
                    "item.md",
                    markdown_base,
                    PropertyTarget::File,
                    "status",
                    crate::metadata::PropertyPatch::Add(Value::String("markdown_é".into())),
                )
            });
            let app_barrier = &barrier;
            let app_session = &session;
            let app = scope.spawn(move || {
                app_barrier.wait();
                app_session.set_app_property(
                    "item.md",
                    "status",
                    Value::String("app_選択".into()),
                    &[],
                )
            });

            barrier.wait();
            assert!(matches!(
                markdown.join().unwrap().unwrap(),
                SaveOutcome::Saved { .. }
            ));
            assert_eq!(
                app.join().unwrap().unwrap().value,
                Some(Value::String("app_選択".into()))
            );
        });

        session.wait_for_index_barrier().unwrap();
        let inspector = session
            .property_inspector("item.md", None, None, "2026-12-13")
            .unwrap();
        let status = inspector
            .properties
            .iter()
            .find(|property| property.key == "status")
            .unwrap();
        assert_eq!(status.value, None);
        assert!(status.conflicted);
        assert!(
            status
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "storage_conflict")
        );
        assert!(
            fs::read_to_string(dir.path().join("item.md"))
                .unwrap()
                .contains("markdown_é")
        );
        assert_eq!(
            session.app_property("item.md", "status").unwrap().value,
            Some(Value::String("app_選択".into()))
        );
    }

    #[test]
    fn rule_compile_errors_are_reported_once_on_the_rule_file_with_a_line() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
        fs::write(
            dir.path().join(".notes-app/rules/derive.toml"),
            "[[derive]]\nid = 'missing_relation'\nwhen = 'incoming_count(\"absent\") > 0'\nset = { field = 'value' }\n",
        )
        .unwrap();
        fs::write(dir.path().join("Alpha.md"), "Alpha.\n").unwrap();
        fs::write(dir.path().join("Bravo.md"), "Bravo.\n").unwrap();

        let (_index_dir, session, _events) = open(&dir);
        let rule_errors = session
            .diagnostics()
            .into_iter()
            .filter(|diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::RuleCompileError)
            .collect::<Vec<_>>();
        assert_eq!(rule_errors.len(), 1);
        assert_eq!(rule_errors[0].path, ".notes-app/rules/derive.toml");
        assert!(rule_errors[0].message.contains("Line 1"));
        assert!(rule_errors[0].message.contains("absent"));
    }

    #[test]
    fn visual_rule_errors_join_the_rule_file_diagnostic_and_parse_errors_list_once() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
        fs::write(
            dir.path().join(".notes-app/rules/10-visual.toml"),
            "[[derive]]\nid = 'missing_relation'\nwhen = 'incoming_count(\"absent\") > 0'\nset = { field = 'value' }\n\n[[style]]\nid = 'unsafe'\nwhen = 'in_degree > 1'\ntarget = 'block'\nset = { accent = 'red; color: blue' }\n",
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/rules/20-broken.toml"),
            "[[style]\n",
        )
        .unwrap();
        fs::write(dir.path().join("Alpha.md"), "Alpha.\n").unwrap();

        let (_index_dir, session, _events) = open(&dir);
        let rule_errors = session
            .diagnostics()
            .into_iter()
            .filter(|diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::RuleCompileError)
            .collect::<Vec<_>>();
        assert_eq!(rule_errors.len(), 2);
        let visual = rule_errors
            .iter()
            .find(|d| d.path == ".notes-app/rules/10-visual.toml")
            .unwrap();
        assert!(visual.message.contains("absent"));
        assert!(visual.message.contains("Line 6"));
        assert!(visual.message.contains("'accent'"));
        let broken = rule_errors
            .iter()
            .find(|d| d.path == ".notes-app/rules/20-broken.toml")
            .unwrap();
        assert_eq!(
            broken.message.matches("Could not parse").count(),
            1,
            "{}",
            broken.message
        );
    }

    #[test]
    fn undoing_an_app_value_appends_a_restore_and_a_later_write_makes_it_stale() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let before = session.app_property("Alpha.md", "status").unwrap();
        assert!(!before.present);
        let step = session
            .set_app_property("Alpha.md", "status", Value::Null, &before.heads)
            .unwrap();
        assert!(step.present, "an explicit empty value is a value");

        let undo = |heads: &[String]| {
            [crate::catalog::AppPropertyRestore {
                key: "status".into(),
                value: Value::Null,
                retire: true,
                expected_heads: heads.to_vec(),
            }]
        };
        let undone = session
            .restore_app_properties("Alpha.md", &undo(&step.heads))
            .unwrap();
        assert!(!undone[0].present);
        assert_ne!(undone[0].heads, step.heads, "undo appends, never removes");

        // Another writer lands after the step: its undo is refused with the catalog code.
        let redone = session
            .restore_app_properties(
                "Alpha.md",
                &[crate::catalog::AppPropertyRestore {
                    key: "status".into(),
                    value: Value::String("ready".into()),
                    retire: false,
                    expected_heads: undone[0].heads.clone(),
                }],
            )
            .unwrap();
        session
            .set_app_property(
                "Alpha.md",
                "status",
                Value::String("other".into()),
                &redone[0].heads,
            )
            .unwrap();
        let stale = session
            .restore_app_properties("Alpha.md", &undo(&redone[0].heads))
            .unwrap_err();
        assert_eq!(stale.code(), "catalog");
        assert_eq!(
            session.app_property("Alpha.md", "status").unwrap().value,
            Some(Value::String("other".into()))
        );
    }

    #[test]
    fn promote_and_demote_use_the_shared_journaled_move_path() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            dir.path().join(".notes-app/schemas/entry.schema.json"),
            r#"{"$id":"entry_schema","x-notes":{"match":[{"folder":"**"}]},
              "properties":{"status":{"type":"string","x-notes":{"storage":"app"}}}}"#,
        )
        .unwrap();
        fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let base = session.vault().read_note("Alpha.md").unwrap().revision;
        let app = session
            .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
            .unwrap();

        assert!(matches!(
            session
                .promote_property(
                    "Alpha.md",
                    &base,
                    PropertyTarget::File,
                    "status",
                    &app.heads
                )
                .unwrap(),
            SaveOutcome::Saved { .. }
        ));
        session.wait_for_index_barrier().unwrap();
        assert_eq!(
            indexed_property_value(
                &session.shared,
                "Alpha.md",
                &PropertyTarget::File,
                "status",
                crate::metadata::PropertyStorage::Markdown,
            )
            .unwrap(),
            Some(Value::String("ready".into()))
        );
        let app = session.app_property("Alpha.md", "status").unwrap();
        assert_eq!(app.value, None);

        let base = session.vault().read_note("Alpha.md").unwrap().revision;
        assert!(matches!(
            session
                .demote_property(
                    "Alpha.md",
                    &base,
                    PropertyTarget::File,
                    "status",
                    &app.heads
                )
                .unwrap(),
            SaveOutcome::Saved { .. }
        ));
        session.wait_for_index_barrier().unwrap();
        assert_eq!(
            session.app_property("Alpha.md", "status").unwrap().value,
            Some(Value::String("ready".into()))
        );
        assert_eq!(
            indexed_property_value(
                &session.shared,
                "Alpha.md",
                &PropertyTarget::File,
                "status",
                crate::metadata::PropertyStorage::Markdown,
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn demote_is_refused_unless_the_field_declares_app_storage() {
        let dir = tempfile::tempdir().unwrap();
        let original = "---\nstatus: ready\n---\nEntry.\n";
        fs::write(dir.path().join("Alpha.md"), original).unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let base = session.vault().read_note("Alpha.md").unwrap().revision;

        assert!(
            session
                .demote_property("Alpha.md", &base, PropertyTarget::File, "status", &[])
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("Alpha.md")).unwrap(),
            original
        );
        assert_eq!(
            session.app_property("Alpha.md", "status").unwrap().value,
            None
        );
    }

    #[test]
    fn property_move_to_another_note_is_rejected_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let alpha = "---\nstatus: ready\n---\nEntry.\n";
        fs::write(dir.path().join("Alpha.md"), alpha).unwrap();
        fs::write(dir.path().join("Bravo.md"), "Other.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let other_block = session
            .shared
            .reader
            .lock()
            .unwrap()
            .blocks("Bravo.md")
            .unwrap()
            .blocks[0]
            .block
            .block_id
            .clone();
        let base = session.vault().read_note("Alpha.md").unwrap().revision;
        let request = crate::metadata::PropertyMoveRequest {
            source_path: "Alpha.md".into(),
            source_revision: base.clone(),
            source_target: PropertyTarget::File,
            source_storage: crate::metadata::PropertyStorage::Markdown,
            source_app_revision: None,
            destination_path: "Bravo.md".into(),
            destination_revision: session.vault().read_note("Bravo.md").unwrap().revision,
            destination_target: PropertyTarget::File,
            destination_storage: crate::metadata::PropertyStorage::Markdown,
            destination_app_revision: None,
            key: "status".into(),
        };
        // The same move, naming the other note's block while claiming to stay in Alpha.
        let smuggled = crate::metadata::PropertyMoveRequest {
            destination_path: "Alpha.md".into(),
            destination_revision: base,
            destination_target: PropertyTarget::Block(other_block.clone()),
            ..request.clone()
        };
        for request in [request, smuggled] {
            assert_eq!(
                session.move_property_value(request).unwrap_err().code(),
                "cross_note_move"
            );
        }
        assert_eq!(
            fs::read_to_string(dir.path().join("Alpha.md")).unwrap(),
            alpha
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("Bravo.md")).unwrap(),
            "Other.\n"
        );
        assert_eq!(
            session.app_property(&other_block, "status").unwrap().value,
            None
        );
        assert!(
            property_move_journals(&session.shared.journal_dir)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn general_property_move_changes_note_scope_and_storage_safely() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("Alpha.md"),
            "---\nstatus: ready\n---\nEntry.\n",
        )
        .unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let destination_block = session
            .shared
            .reader
            .lock()
            .unwrap()
            .blocks("Alpha.md")
            .unwrap()
            .blocks[0]
            .block
            .block_id
            .clone();
        let destination_text = session
            .vault()
            .read_note("Alpha.md")
            .unwrap()
            .text()
            .unwrap()
            .to_string();
        let destination_analysis = crate::markdown::analyze(&destination_text);
        let destination_fingerprints = crate::metadata::block_fingerprints(
            "Alpha.md",
            &destination_text,
            &destination_analysis,
        );
        assert_eq!(
            session
                .shared
                .catalog
                .identities_or_provisional(&destination_fingerprints)
                .unwrap()[0],
            destination_block
        );
        let request = crate::metadata::PropertyMoveRequest {
            source_path: "Alpha.md".into(),
            source_revision: session.vault().read_note("Alpha.md").unwrap().revision,
            source_target: PropertyTarget::File,
            source_storage: crate::metadata::PropertyStorage::Markdown,
            source_app_revision: None,
            destination_path: "Alpha.md".into(),
            destination_revision: session.vault().read_note("Alpha.md").unwrap().revision,
            destination_target: PropertyTarget::Block(destination_block.clone()),
            destination_storage: crate::metadata::PropertyStorage::Markdown,
            destination_app_revision: None,
            key: "status".into(),
        };
        assert!(
            crate::metadata::preview_property_patch_text(
                &session.vault(),
                &session.shared.catalog,
                "Alpha.md",
                &request.destination_revision,
                request.destination_target.clone(),
                "status",
                crate::metadata::PropertyPatch::Add(Value::String("ready".into())),
            )
            .unwrap()
            .is_some()
        );
        assert_ne!(
            session
                .shared
                .catalog
                .resolve_identity(&destination_block)
                .unwrap(),
            destination_block
        );

        assert!(matches!(
            session.move_property_value(request).unwrap(),
            crate::metadata::PropertyMoveOutcome::Saved { .. }
        ));
        session.wait_for_index_barrier().unwrap();
        assert_eq!(
            indexed_property_value(
                &session.shared,
                "Alpha.md",
                &PropertyTarget::File,
                "status",
                crate::metadata::PropertyStorage::Markdown,
            )
            .unwrap(),
            None
        );
        assert_eq!(
            indexed_property_value(
                &session.shared,
                "Alpha.md",
                &PropertyTarget::Block(destination_block),
                "status",
                crate::metadata::PropertyStorage::Markdown,
            )
            .unwrap(),
            Some(Value::String("ready".into()))
        );
    }

    #[test]
    fn app_property_move_changes_scope_without_touching_markdown() {
        let dir = tempfile::tempdir().unwrap();
        let original = "Entry.\n";
        fs::write(dir.path().join("Alpha.md"), original).unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let block_id = session
            .shared
            .reader
            .lock()
            .unwrap()
            .blocks("Alpha.md")
            .unwrap()
            .blocks[0]
            .block
            .block_id
            .clone();
        let source = session
            .set_app_property(&block_id, "status", Value::String("ready".into()), &[])
            .unwrap();
        session.wait_for_index_barrier().unwrap();

        let base = session.vault().read_note("Alpha.md").unwrap().revision;
        let destination = session.app_property("Alpha.md", "status").unwrap();
        assert!(destination.value.is_none());
        assert!(destination.heads.is_empty());
        let request = crate::metadata::PropertyMoveRequest {
            source_path: "Alpha.md".into(),
            source_revision: base.clone(),
            source_target: PropertyTarget::Block(block_id.clone()),
            source_storage: crate::metadata::PropertyStorage::App,
            source_app_revision: Some(source.heads),
            destination_path: "Alpha.md".into(),
            destination_revision: base,
            destination_target: PropertyTarget::File,
            destination_storage: crate::metadata::PropertyStorage::App,
            destination_app_revision: Some(destination.heads),
            key: "status".into(),
        };

        assert!(matches!(
            session.move_property_value(request).unwrap(),
            crate::metadata::PropertyMoveOutcome::Saved { .. }
        ));
        session.wait_for_index_barrier().unwrap();

        assert_eq!(
            session.app_property(&block_id, "status").unwrap().value,
            None
        );
        assert_eq!(
            session.app_property("Alpha.md", "status").unwrap().value,
            Some(Value::String("ready".into()))
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("Alpha.md")).unwrap(),
            original
        );
    }

    #[test]
    fn property_move_rejects_an_occupied_destination_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let original = "---\nstatus: ready\n---\nEntry.\nstatus:: waiting\n";
        fs::write(dir.path().join("Alpha.md"), original).unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let block_id = session
            .shared
            .reader
            .lock()
            .unwrap()
            .blocks("Alpha.md")
            .unwrap()
            .blocks[0]
            .block
            .block_id
            .clone();
        let base = session.vault().read_note("Alpha.md").unwrap().revision;
        let request = crate::metadata::PropertyMoveRequest {
            source_path: "Alpha.md".into(),
            source_revision: base.clone(),
            source_target: PropertyTarget::File,
            source_storage: crate::metadata::PropertyStorage::Markdown,
            source_app_revision: None,
            destination_path: "Alpha.md".into(),
            destination_revision: base,
            destination_target: PropertyTarget::Block(block_id),
            destination_storage: crate::metadata::PropertyStorage::Markdown,
            destination_app_revision: None,
            key: "status".into(),
        };

        let error = session.move_property_value(request).unwrap_err();
        assert!(error.to_string().contains("already has a value"), "{error}");
        assert_eq!(
            fs::read_to_string(dir.path().join("Alpha.md")).unwrap(),
            original
        );
        assert!(
            property_move_journals(&session.shared.journal_dir)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn interrupted_property_move_is_reported_and_retry_retires_source() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let base = session.vault().read_note("Alpha.md").unwrap().revision;
        let app = session
            .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
            .unwrap();
        session.wait_for_index_barrier().unwrap();
        let request = crate::metadata::PropertyMoveRequest {
            source_path: "Alpha.md".into(),
            source_revision: base.clone(),
            source_target: PropertyTarget::File,
            source_storage: crate::metadata::PropertyStorage::App,
            source_app_revision: Some(app.heads),
            destination_path: "Alpha.md".into(),
            destination_revision: base.clone(),
            destination_target: PropertyTarget::File,
            destination_storage: crate::metadata::PropertyStorage::Markdown,
            destination_app_revision: None,
            key: "status".into(),
        };
        let text = crate::metadata::preview_property_patch_text(
            &session.vault(),
            &session.shared.catalog,
            "Alpha.md",
            &base,
            PropertyTarget::File,
            "status",
            crate::metadata::PropertyPatch::Add(Value::String("ready".into())),
        )
        .unwrap()
        .unwrap();
        let destination_hash = blake3::hash(text.as_bytes()).to_hex().to_string();
        let journal = PropertyMoveJournal {
            request: request.clone(),
            value: Value::String("ready".into()),
            destination_hash: Some(destination_hash),
        };
        write_property_move_journal(&session.shared.journal_dir, &journal).unwrap();
        session
            .patch_property(
                "Alpha.md",
                &base,
                PropertyTarget::File,
                "status",
                crate::metadata::PropertyPatch::Add(Value::String("ready".into())),
            )
            .unwrap();
        session.wait_for_index_barrier().unwrap();
        assert!(session.diagnostics().iter().any(|diagnostic| {
            diagnostic.kind == crate::vault::DiagnosticKind::PropertyMoveInterrupted
                && diagnostic.path == "Alpha.md"
        }));

        assert!(matches!(
            session.move_property_value(request).unwrap(),
            crate::metadata::PropertyMoveOutcome::Saved { .. }
        ));
        assert!(
            property_move_journals(&session.shared.journal_dir)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            session.app_property("Alpha.md", "status").unwrap().value,
            None
        );
        assert_eq!(
            indexed_property_value(
                &session.shared,
                "Alpha.md",
                &PropertyTarget::File,
                "status",
                crate::metadata::PropertyStorage::Markdown,
            )
            .unwrap(),
            Some(Value::String("ready".into()))
        );
    }

    #[test]
    fn app_property_write_refuses_an_unindexed_note_path() {
        let dir = tempfile::tempdir().unwrap();
        let (_index_dir, session, _events) = open(&dir);

        assert!(
            session
                .set_app_property("item.md", "status", Value::String("ready".into()), &[])
                .is_err()
        );
        assert!(
            session
                .resolve_app_property(
                    "item.md",
                    "status",
                    true,
                    Value::String("ready".into()),
                    &["old-head".into()],
                )
                .is_err()
        );
        assert_eq!(
            session
                .shared
                .catalog
                .app_property("item.md", "status")
                .value,
            None
        );
        assert_eq!(
            session.app_property("item.md", "status").unwrap().value,
            None
        );
    }

    #[test]
    fn note_app_properties_follow_in_app_renames_by_catalog_entity_id() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let identity = session
            .shared
            .catalog
            .note_identity_for_path("Alpha.md")
            .unwrap()
            .id;
        session
            .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
            .unwrap();
        assert_eq!(
            session
                .shared
                .catalog
                .app_property("Alpha.md", "status")
                .value,
            None
        );

        session.wait_for_index_barrier().unwrap();
        session.rename("Alpha.md", "Bravo.md").unwrap();
        session.wait_for_index_barrier().unwrap();

        assert_eq!(
            session
                .shared
                .catalog
                .note_identity_for_path("Bravo.md")
                .unwrap()
                .id,
            identity
        );
        assert_eq!(
            session.app_property("Bravo.md", "status").unwrap().value,
            Some(Value::String("ready".into()))
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("Bravo.md")).unwrap(),
            "Entry.\n"
        );
    }

    #[test]
    fn a_rename_finished_at_open_moves_identities_like_one_finished_in_session() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
        fs::write(dir.path().join("Uses.md"), "Refers to [[Alpha]].\n").unwrap();
        let (index_dir, session, _events) = open(&dir);
        let block = |session: &VaultSession| {
            let reader = session.shared.reader.lock().unwrap();
            reader.blocks("Uses.md").unwrap().blocks[0]
                .block
                .block_id
                .clone()
        };
        // Minted directly: whether writing a value mints an ID is D130's concern.
        let text = "Refers to [[Alpha]].\n";
        let fingerprints =
            crate::metadata::block_fingerprints("Uses.md", text, &crate::markdown::analyze(text));
        let referrer = session
            .shared
            .catalog
            .mint_identity(&fingerprints[0])
            .unwrap();
        for entity in ["Alpha.md", referrer.as_str()] {
            session
                .set_app_property(entity, "status", Value::String("ready".into()), &[])
                .unwrap();
        }
        session.wait_for_index_barrier().unwrap();
        let journal_dir = session.shared.journal_dir.clone();
        drop(session);

        // The app stopped after moving the file and rewriting links, before identities followed.
        let vault = Vault::open(dir.path()).unwrap();
        let other = tempfile::tempdir().unwrap();
        let (mut index, _) = Index::open(&other.path().join("index.sqlite")).unwrap();
        index.sync(&vault).unwrap();
        ops::rename(
            &vault,
            &index.reader().unwrap(),
            &journal_dir,
            "Alpha.md",
            "Bravo.md",
        )
        .unwrap();

        let session = VaultSession::open(dir.path(), index_dir.path(), |_| {}).unwrap();
        assert_eq!(
            session.recovered.as_ref().unwrap().moved,
            [("Alpha.md".to_string(), "Bravo.md".to_string())]
        );
        let ready = Some(Value::String("ready".into()));
        assert_eq!(
            session.app_property("Bravo.md", "status").unwrap().value,
            ready
        );
        // The rewritten block's text changed, and its ID and value still follow it.
        assert_eq!(block(&session), referrer);
        assert_eq!(
            session.app_property(&referrer, "status").unwrap().value,
            ready
        );
        drop(session);
        let again = VaultSession::open(dir.path(), index_dir.path(), |_| {}).unwrap();
        assert!(again.recovered.is_none(), "the journal is finished");
    }

    #[test]
    fn trashing_releases_the_path_so_a_new_note_inherits_nothing() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("group")).unwrap();
        fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
        fs::write(dir.path().join("group/item.md"), "Item.\n").unwrap();
        fs::write(dir.path().join("Bravo.md"), "Other.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let block = |session: &VaultSession, path: &str| {
            let reader = session.shared.reader.lock().unwrap();
            reader.blocks(path).unwrap().blocks[0]
                .block
                .block_id
                .clone()
        };
        let value = |session: &VaultSession, entity: &str| {
            session.app_property(entity, "status").unwrap().value
        };
        let ready = Value::String("ready".into());
        for path in ["Alpha.md", "group/item.md"] {
            session
                .set_app_property(path, "status", ready.clone(), &[])
                .unwrap();
        }
        let analysis = crate::markdown::analyze("Entry.\n");
        let fingerprints = crate::metadata::block_fingerprints("Alpha.md", "Entry.\n", &analysis);
        let old_block = session
            .shared
            .catalog
            .mint_identity(&fingerprints[0])
            .unwrap();
        session
            .set_app_property(&old_block, "status", ready.clone(), &[])
            .unwrap();
        session.wait_for_index_barrier().unwrap();

        assert_eq!(session.trash("Alpha.md").unwrap(), ".trash/Alpha.md");
        assert_eq!(value(&session, ".trash/Alpha.md"), Some(ready.clone()));
        session.create_note("Alpha.md", "Entry.\n").unwrap();
        session.wait_for_index_barrier().unwrap();
        assert_eq!(value(&session, "Alpha.md"), None);
        assert_eq!(value(&session, &block(&session, "Alpha.md")), None);

        assert_eq!(session.trash("group").unwrap(), ".trash/group");
        session.wait_for_index_barrier().unwrap();
        assert_eq!(value(&session, ".trash/group/item.md"), Some(ready.clone()));
        session.rename("Bravo.md", "group/item.md").unwrap();
        session.wait_for_index_barrier().unwrap();
        assert_eq!(value(&session, "group/item.md"), None);

        // The trash was emptied outside the app: its names stay claimed by their values.
        fs::remove_file(dir.path().join(".trash/Alpha.md")).unwrap();
        assert_eq!(session.trash("Alpha.md").unwrap(), ".trash/Alpha 2.md");
        assert_eq!(value(&session, ".trash/Alpha.md"), Some(ready));
    }

    #[test]
    fn link_rewrites_from_rename_and_undo_keep_referrer_block_identities() {
        let dir = tempfile::tempdir().unwrap();
        let text = "About [[Alpha]].\n";
        fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
        fs::write(dir.path().join("Referrer.md"), text).unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let analysis = crate::markdown::analyze(text);
        let fingerprints = crate::metadata::block_fingerprints("Referrer.md", text, &analysis);
        let id = session
            .shared
            .catalog
            .mint_identity(&fingerprints[0])
            .unwrap();
        let block = || {
            session.wait_for_index_barrier().unwrap();
            let reader = session.shared.reader.lock().unwrap();
            reader.blocks("Referrer.md").unwrap().blocks[0]
                .block
                .block_id
                .clone()
        };

        session.rename("Alpha.md", "Bravo.md").unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("Referrer.md")).unwrap(),
            "About [[Bravo]].\n"
        );
        assert_eq!(block(), id);

        session.undo_rename().unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("Referrer.md")).unwrap(),
            text
        );
        assert_eq!(block(), id);
    }

    #[test]
    fn pinned_note_identity_follows_in_app_rename_and_does_not_guess_external_moves() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let identity = session.note_identity_id("item.md").unwrap().unwrap();

        assert_eq!(
            session.note_identity_path(&identity).unwrap().as_deref(),
            Some("item.md")
        );

        session.rename("item.md", "group/entry.md").unwrap();
        session.wait_for_index_barrier().unwrap();
        assert_eq!(
            session.note_identity_path(&identity).unwrap().as_deref(),
            Some("group/entry.md")
        );

        fs::create_dir_all(dir.path().join("moved")).unwrap();
        fs::rename(
            dir.path().join("group/entry.md"),
            dir.path().join("moved/entry.md"),
        )
        .unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();
        assert_eq!(session.note_identity_path(&identity).unwrap(), None);
    }

    #[test]
    fn external_note_move_keeps_values_orphaned_until_unique_relink_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let identity = session
            .shared
            .catalog
            .note_identity_for_path("Alpha.md")
            .unwrap()
            .id;
        session
            .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
            .unwrap();
        fs::rename(dir.path().join("Alpha.md"), dir.path().join("Bravo.md")).unwrap();
        session.enqueue(Job::Reconcile);
        session.wait_for_index_barrier().unwrap();

        let reviews = session.note_identity_reviews().unwrap();
        assert_eq!(reviews.len(), 1);
        assert_eq!(reviews[0].note_id, identity);
        assert_eq!(reviews[0].from_path, "Alpha.md");
        assert_eq!(reviews[0].candidate_paths, ["Bravo.md"]);
        assert!(session.diagnostics().iter().any(|diagnostic| {
            diagnostic.kind == crate::vault::DiagnosticKind::OrphanedNoteProperties
                && diagnostic.path == "Alpha.md"
        }));

        assert_eq!(
            session
                .relink_note_identity("Alpha.md", "Bravo.md")
                .unwrap(),
            identity
        );
        session.wait_for_index_barrier().unwrap();
        assert_eq!(
            session
                .shared
                .catalog
                .note_identity_for_path("Bravo.md")
                .unwrap()
                .id,
            identity
        );
        assert_eq!(
            session.app_property("Bravo.md", "status").unwrap().value,
            Some(Value::String("ready".into()))
        );
        assert!(session.note_identity_reviews().unwrap().is_empty());
    }

    #[test]
    fn block_identity_reviews_survive_restart_and_dismissal_tracks_candidates() {
        let dir = tempfile::tempdir().unwrap();
        let source = "old wording ^move-me\n";
        fs::write(dir.path().join("Alpha.md"), source).unwrap();
        let (index_dir, session, _events) = open(&dir);
        let old_fingerprint = block_fingerprints("Alpha.md", source, &analyze(source))[0].clone();
        let old_id = session
            .shared
            .catalog
            .mint_identity(&old_fingerprint)
            .unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();

        fs::write(dir.path().join("Alpha.md"), "").unwrap();
        fs::write(dir.path().join("Bravo.md"), source).unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();
        let original_candidates = session.identity_reviews()[0]
            .candidates
            .iter()
            .map(|candidate| candidate.block_id.clone())
            .collect::<Vec<_>>();
        let dismissal_file = session.store_dir().unwrap().join("dismissed-reviews.json");
        drop(session);

        let reopened = VaultSession::open(dir.path(), index_dir.path(), |_| {}).unwrap();
        assert_eq!(
            reopened.identity_reviews().len(),
            1,
            "open recomputes the orphan review"
        );
        reopened.dismiss_identity_review(&old_id).unwrap();
        assert!(reopened.identity_reviews().is_empty());
        assert!(
            dismissal_file.exists(),
            "dismissal is stored in per-vault app data"
        );
        drop(reopened);

        let read_only = VaultSession::open_with(
            dir.path(),
            &SessionStorage {
                data_dir: index_dir.path().to_path_buf(),
                read_only: true,
                ..SessionStorage::default()
            },
            |_| {},
        )
        .unwrap();
        assert!(read_only.identity_reviews().is_empty());
        drop(read_only);

        let reopened = VaultSession::open(dir.path(), index_dir.path(), |_| {}).unwrap();
        assert!(
            reopened.identity_reviews().is_empty(),
            "dismissal survives restart"
        );
        fs::write(dir.path().join("Charlie.md"), source).unwrap();
        reopened.reconcile();
        reopened.wait_for_index_barrier().unwrap();
        let reviews = reopened.identity_reviews();
        assert_eq!(
            reviews.len(),
            1,
            "a changed candidate set brings the review back"
        );
        assert_eq!(reviews[0].block_id, old_id);
        assert_eq!(reviews[0].candidates.len(), 2);
        assert!(matches!(
            reopened.dismiss_identity_review_for_candidates(&old_id, &original_candidates),
            Err(Error::StalePlan(_))
        ));
        assert_eq!(reopened.identity_reviews().len(), 1);

        fs::remove_file(dir.path().join("Bravo.md")).unwrap();
        fs::remove_file(dir.path().join("Charlie.md")).unwrap();
        reopened.reconcile();
        reopened.wait_for_index_barrier().unwrap();
        let reviews = reopened.identity_reviews();
        assert_eq!(reviews.len(), 1);
        assert!(reviews[0].candidates.is_empty());
    }

    #[test]
    fn block_review_dismissal_rechecks_candidates_after_pending_reconciliation() {
        let dir = tempfile::tempdir().unwrap();
        let source = "old wording ^move-me\n";
        fs::write(dir.path().join("Alpha.md"), source).unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let fingerprint = block_fingerprints("Alpha.md", source, &analyze(source))[0].clone();
        let old_id = session.shared.catalog.mint_identity(&fingerprint).unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();

        fs::write(dir.path().join("Alpha.md"), "").unwrap();
        fs::write(dir.path().join("Bravo.md"), source).unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();
        let original_candidates = session.identity_reviews()[0]
            .candidates
            .iter()
            .map(|candidate| candidate.block_id.clone())
            .collect::<Vec<_>>();

        fs::write(dir.path().join("Charlie.md"), source).unwrap();
        session.reconcile();
        let barriers_before_dismissal =
            session.shared.index_barrier_requests.load(Ordering::SeqCst);
        assert!(matches!(
            session.dismiss_identity_review_for_candidates(&old_id, &original_candidates),
            Err(Error::StalePlan(_))
        ));
        assert!(
            session.shared.index_barrier_requests.load(Ordering::SeqCst)
                > barriers_before_dismissal,
            "dismissal waits for queued reconciliation before checking candidates"
        );
        assert_eq!(session.identity_reviews()[0].candidates.len(), 2);
        assert!(
            load_dismissed_reviews(&session.store_dir().unwrap().join(DISMISSED_REVIEWS_FILE))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn note_identity_reviews_survive_restart_and_match_dismissed_candidate_sets() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
        let (index_dir, session, _events) = open(&dir);
        let note_id = session.note_identity_id("Alpha.md").unwrap().unwrap();
        session
            .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
            .unwrap();
        fs::rename(dir.path().join("Alpha.md"), dir.path().join("Bravo.md")).unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();
        let reviews = session.note_identity_reviews().unwrap();
        assert_eq!(reviews.len(), 1);
        assert_eq!(reviews[0].note_id, note_id);
        let dismissal_file = session.store_dir().unwrap().join("dismissed-reviews.json");
        drop(session);

        let reopened = VaultSession::open(dir.path(), index_dir.path(), |_| {}).unwrap();
        let review = reopened.note_identity_reviews().unwrap().remove(0);
        assert_eq!(review.note_id, note_id, "open recomputes the relink review");
        reopened
            .dismiss_note_identity_review(&note_id, &review.candidate_paths)
            .unwrap();
        assert!(reopened.note_identity_reviews().unwrap().is_empty());
        assert!(
            dismissal_file.exists(),
            "dismissal is stored in per-vault app data"
        );
        drop(reopened);

        let reopened = VaultSession::open(dir.path(), index_dir.path(), |_| {}).unwrap();
        assert!(reopened.note_identity_reviews().unwrap().is_empty());

        fs::write(dir.path().join("Charlie.md"), "Entry.\n").unwrap();
        reopened.reconcile();
        reopened.wait_for_index_barrier().unwrap();
        let reviews = reopened.note_identity_reviews().unwrap();
        assert_eq!(
            reviews.len(),
            1,
            "a changed candidate set brings the review back"
        );
        assert_eq!(reviews[0].note_id, note_id);
        assert_eq!(reviews[0].candidate_paths, ["Bravo.md", "Charlie.md"]);
        assert!(matches!(
            reopened.dismiss_note_identity_review(&note_id, &["Bravo.md".to_string()]),
            Err(Error::StalePlan(_))
        ));
        assert_eq!(reopened.note_identity_reviews().unwrap().len(), 1);
    }

    #[test]
    fn note_identity_review_returns_when_an_empty_candidate_set_changes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), b"").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let note_id = session.note_identity_id("Alpha.md").unwrap().unwrap();
        session
            .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
            .unwrap();

        fs::remove_file(dir.path().join("Alpha.md")).unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();
        let review = session.note_identity_reviews().unwrap().remove(0);
        assert!(review.candidate_paths.is_empty());
        session
            .dismiss_note_identity_review(&note_id, &review.candidate_paths)
            .unwrap();
        assert!(session.note_identity_reviews().unwrap().is_empty());

        fs::write(dir.path().join("Bravo.md"), b"").unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();
        let reviews = session.note_identity_reviews().unwrap();
        assert_eq!(reviews.len(), 1);
        assert_eq!(reviews[0].candidate_paths, ["Bravo.md"]);
    }

    #[test]
    fn unavailable_source_note_does_not_become_a_relink_review() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        session
            .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
            .unwrap();
        fs::write(dir.path().join("Bravo.md"), "Entry.\n").unwrap();

        let mut unavailable = Vault::open(dir.path()).unwrap();
        unavailable.mark_unavailable_for_test("Alpha.md");
        fs::remove_file(dir.path().join("Alpha.md")).unwrap();
        *session.shared.vault.write().unwrap() = std::sync::Arc::new(unavailable);

        assert!(session.current_note_identity_reviews().unwrap().is_empty());
    }

    #[test]
    fn note_identity_review_matches_bom_crlf_content_at_a_unicode_path() {
        let dir = tempfile::tempdir().unwrap();
        let source = b"\xEF\xBB\xBF# Alpha\r\n\r\nUnicode \xE2\x9C\xA8.\r\n";
        fs::write(dir.path().join("Alpha.md"), source).unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let note_id = session.note_identity_id("Alpha.md").unwrap().unwrap();
        session
            .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
            .unwrap();

        fs::create_dir_all(dir.path().join("Group")).unwrap();
        fs::rename(
            dir.path().join("Alpha.md"),
            dir.path().join("Group/Éntry.md"),
        )
        .unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();

        let reviews = session.note_identity_reviews().unwrap();
        assert_eq!(reviews.len(), 1);
        assert_eq!(reviews[0].note_id, note_id);
        assert_eq!(reviews[0].candidate_paths, ["Group/Éntry.md"]);
        assert_eq!(fs::read(dir.path().join("Group/Éntry.md")).unwrap(), source);
    }

    #[test]
    fn dismissed_review_loading_handles_missing_and_unusable_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISMISSED_REVIEWS_FILE);
        assert!(load_dismissed_reviews(&path).unwrap().is_empty());

        fs::create_dir(&path).unwrap();
        assert!(matches!(
            load_dismissed_reviews(&path),
            Err(Error::UnsafePatch(_))
        ));
        fs::remove_dir(&path).unwrap();

        fs::write(&path, b"not json").unwrap();
        assert!(matches!(
            load_dismissed_reviews(&path),
            Err(Error::Catalog(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), b"not json");
    }

    #[test]
    fn concurrent_review_dismissals_keep_both_persisted_records() {
        let dir = tempfile::tempdir().unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        let mut workers = Vec::new();
        for identity in ["block:alpha", "block:bravo"] {
            let store_dir = dir.path().to_path_buf();
            let barrier = barrier.clone();
            let identity = identity.to_string();
            workers.push(std::thread::spawn(move || {
                barrier.wait();
                persist_dismissed_review(
                    &store_dir,
                    DismissedReview::new(
                        DismissedReviewKind::BlockOrphan,
                        identity,
                        vec!["block:candidate".into()],
                    ),
                )
                .unwrap()
            }));
        }
        barrier.wait();
        for worker in workers {
            worker.join().unwrap();
        }

        let reviews = load_dismissed_reviews(&dir.path().join(DISMISSED_REVIEWS_FILE)).unwrap();
        assert_eq!(reviews.len(), 2);
        assert!(
            reviews
                .iter()
                .any(|review| review.identity == "block:alpha")
        );
        assert!(
            reviews
                .iter()
                .any(|review| review.identity == "block:bravo")
        );
    }

    #[test]
    fn sequential_review_dismissals_keep_existing_records() {
        let dir = tempfile::tempdir().unwrap();
        for identity in ["block:alpha", "block:bravo"] {
            persist_dismissed_review(
                dir.path(),
                DismissedReview::new(
                    DismissedReviewKind::BlockOrphan,
                    identity.into(),
                    vec!["block:candidate".into()],
                ),
            )
            .unwrap();
        }

        let reviews = load_dismissed_reviews(&dir.path().join(DISMISSED_REVIEWS_FILE)).unwrap();
        assert_eq!(reviews.len(), 2);
        assert!(
            reviews
                .iter()
                .any(|review| review.identity == "block:alpha")
        );
        assert!(
            reviews
                .iter()
                .any(|review| review.identity == "block:bravo")
        );
    }

    #[test]
    fn recreated_note_at_same_path_gets_new_identity_and_keeps_old_values_for_review() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        session.wait_for_index_barrier().unwrap();
        let old_id = session
            .shared
            .catalog
            .note_identity_for_path("item.md")
            .unwrap()
            .id;
        session
            .set_app_property("item.md", "status", Value::String("ready".into()), &[])
            .unwrap();

        fs::remove_file(dir.path().join("item.md")).unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();
        assert_eq!(session.note_identity_reviews().unwrap()[0].note_id, old_id);

        fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();

        let new_id = session
            .shared
            .catalog
            .note_identity_for_path("item.md")
            .unwrap()
            .id;
        assert_ne!(new_id, old_id);
        let reviews = session.note_identity_reviews().unwrap();
        assert_eq!(reviews.len(), 1);
        assert_eq!(reviews[0].note_id, old_id);
        assert_eq!(reviews[0].from_path, "item.md");
        assert_eq!(reviews[0].candidate_paths, ["item.md"]);
        assert_eq!(
            session.shared.catalog.app_property(&old_id, "status").value,
            Some(Value::String("ready".into()))
        );
        assert_eq!(
            session.app_property("item.md", "status").unwrap().value,
            None
        );
        assert_eq!(session.note_identity_path(&old_id).unwrap(), None);

        assert_eq!(
            session.relink_note_identity("item.md", "item.md").unwrap(),
            old_id
        );
        session.wait_for_index_barrier().unwrap();
        assert_eq!(
            session
                .shared
                .catalog
                .note_identity_for_path("item.md")
                .unwrap()
                .id,
            old_id
        );
        assert_eq!(
            session.app_property("item.md", "status").unwrap().value,
            Some(Value::String("ready".into()))
        );
        assert!(session.note_identity_reviews().unwrap().is_empty());
    }

    #[test]
    fn recreated_note_is_a_review_candidate_even_when_its_content_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = "entrée🙂.md";
        fs::write(dir.path().join(path), "Original entry.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        session.wait_for_index_barrier().unwrap();
        let old_id = session
            .shared
            .catalog
            .note_identity_for_path(path)
            .unwrap()
            .id;
        session
            .set_app_property(path, "status", Value::String("ready".into()), &[])
            .unwrap();

        fs::remove_file(dir.path().join(path)).unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();
        fs::write(dir.path().join(path), "Recreated entry.\n").unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();

        let new_id = session
            .shared
            .catalog
            .note_identity_for_path(path)
            .unwrap()
            .id;
        assert_ne!(new_id, old_id);
        let reviews = session.note_identity_reviews().unwrap();
        assert_eq!(reviews.len(), 1);
        assert_eq!(reviews[0].note_id, old_id);
        assert_eq!(reviews[0].candidate_paths, [path]);
        assert_eq!(
            session.shared.catalog.app_property(&old_id, "status").value,
            Some(Value::String("ready".into()))
        );
        assert_eq!(session.app_property(path, "status").unwrap().value, None);
    }

    #[test]
    fn an_orphaned_identity_does_not_block_a_move_to_its_former_path() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("source.md"), "Source.\n").unwrap();
        fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        session.wait_for_index_barrier().unwrap();
        let old_id = session
            .shared
            .catalog
            .note_identity_for_path("item.md")
            .unwrap()
            .id;
        let source_id = session
            .shared
            .catalog
            .note_identity_for_path("source.md")
            .unwrap()
            .id;
        session
            .set_app_property("item.md", "status", Value::String("ready".into()), &[])
            .unwrap();

        fs::remove_file(dir.path().join("item.md")).unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();

        session.rename("source.md", "item.md").unwrap();
        session.wait_for_index_barrier().unwrap();
        assert_eq!(
            session
                .shared
                .catalog
                .note_identity_for_path("item.md")
                .unwrap()
                .id,
            source_id
        );
        assert_eq!(
            session.shared.catalog.app_property(&old_id, "status").value,
            Some(Value::String("ready".into()))
        );
        assert_eq!(
            session.app_property("item.md", "status").unwrap().value,
            None
        );
    }

    #[test]
    fn embed_resolution_follows_the_block_identity_alias_to_its_portable_anchor() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("A.md"), "# Alpha\n\nPortable block.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let before = session.blocks("A.md").unwrap();
        let block = before
            .blocks
            .iter()
            .find(|block| block.kind == "paragraph")
            .unwrap();
        let old_id = block.block.block_id.clone();
        let portable = session
            .make_block_portable("A.md", &before.revision, &old_id)
            .unwrap();
        let anchor = match portable {
            crate::metadata::PortableEdit::Saved { anchor, .. } => anchor,
            other => panic!("expected portable anchor, got {other:?}"),
        };
        session.wait_for_index_barrier().unwrap();

        let by_id = session
            .embed_slice("A.md", &format!("^{old_id}"))
            .unwrap()
            .unwrap();
        assert_eq!(by_id.anchor.as_deref(), Some(anchor.as_str()));
        assert_eq!(by_id.line, Some(3));
        let by_anchor = session
            .embed_slice("A.md", &format!("^{anchor}"))
            .unwrap()
            .unwrap();
        assert_eq!(by_anchor.block_id, by_id.block_id);
    }

    #[test]
    fn embed_resolution_returns_an_unanchored_canonical_blocks_ordinal() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("A.md"), "# Alpha\n\nEntry text.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let blocks = session.blocks("A.md").unwrap();
        let block = blocks
            .blocks
            .iter()
            .find(|block| block.kind == "paragraph")
            .unwrap();
        assert!(block.authored_anchor.is_none());

        let slice = session
            .embed_slice("A.md", &format!("^{}", block.block.block_id))
            .unwrap()
            .unwrap();

        assert_eq!(
            slice.block_id.as_deref(),
            Some(block.block.block_id.as_str())
        );
        assert_eq!(slice.ordinal, Some(1));
        assert!(slice.anchor.is_none());
        assert!(slice.heading_path.is_none());
    }

    #[test]
    fn saved_view_specs_round_trip_and_conflicting_updates_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("A.md"), "Note body.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let view = crate::views::SavedViewSpec {
            id: "example".into(),
            name: "Example".into(),
            kind: crate::views::SavedViewKind::List,
            source: crate::views::SavedViewSource::Name("notes".into()),
            fields: Vec::new(),
            sort: Vec::new(),
            group_by: None,
            column_field: None,
            tree: None,
            edge_predicates: Vec::new(),
            rules: Vec::new(),
            on_drop: None,
            on_connect: None,
            canvas: crate::graph::GraphCanvas::default(),
        };
        assert!(session.validate_saved_view(&view).valid);
        let created = session
            .save_saved_view(crate::views::SavedViewSaveRequest {
                view: view.clone(),
                expected_hash: None,
            })
            .unwrap();
        assert_eq!(session.read_saved_view("example").unwrap(), created);
        assert!(
            fs::read_to_string(dir.path().join("A.md"))
                .unwrap()
                .contains("Note body.")
        );

        let mut changed = view.clone();
        changed.name = "Renamed".into();
        let updated = session
            .save_saved_view(crate::views::SavedViewSaveRequest {
                view: changed,
                expected_hash: Some(created.hash.clone()),
            })
            .unwrap();
        assert_eq!(updated.view.name, "Renamed");
        assert!(matches!(
            session.save_saved_view(crate::views::SavedViewSaveRequest {
                view,
                expected_hash: Some(created.hash),
            }),
            Err(Error::StalePlan(_))
        ));
    }

    #[test]
    fn graph_view_positions_persist_through_saved_view_writes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "A generic note.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let view: crate::views::SavedViewSpec = serde_json::from_value(serde_json::json!({
            "id": "spatial",
            "name": "Spatial",
            "kind": "graph",
            "source": "notes",
            "positions": {
                "note-canonical": {"x": 12, "y": 24, "width": 320, "height": 180}
            },
            "nodes": [{
                "id": "note-card",
                "type": "file",
                "x": 12,
                "y": 24,
                "width": 320,
                "height": 180,
                "file": "Alpha.md",
                "canonical_id": "note-canonical"
            }],
            "edges": []
        }))
        .unwrap();
        assert!(session.validate_saved_view(&view).valid);

        let saved = session
            .save_saved_view(crate::views::SavedViewSaveRequest {
                view,
                expected_hash: None,
            })
            .unwrap();
        let bytes = fs::read(dir.path().join(".notes-app/views/spatial.json")).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["positions"]["note-canonical"]["x"], 12);
        assert_eq!(value["nodes"][0]["canonical_id"], "note-canonical");
        assert_eq!(session.read_saved_view("spatial").unwrap(), saved);
    }

    #[test]
    fn racing_graph_view_updates_reject_the_stale_revision() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "A generic note.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let view: crate::views::SavedViewSpec = serde_json::from_value(serde_json::json!({
            "id": "spatial",
            "name": "Spatial",
            "kind": "graph",
            "source": "notes",
            "positions": {
                "note-canonical": {"x": 12, "y": 24, "width": 320, "height": 180}
            },
            "nodes": [{
                "id": "note-card",
                "type": "file",
                "x": 12,
                "y": 24,
                "width": 320,
                "height": 180,
                "file": "Alpha.md",
                "canonical_id": "note-canonical"
            }],
            "edges": []
        }))
        .unwrap();
        let created = session
            .save_saved_view(crate::views::SavedViewSaveRequest {
                view,
                expected_hash: None,
            })
            .unwrap();
        let mut left_view = created.view.clone();
        left_view
            .canvas
            .positions
            .get_mut("note-canonical")
            .unwrap()
            .x = 40;
        let mut right_view = created.view.clone();
        right_view
            .canvas
            .positions
            .get_mut("note-canonical")
            .unwrap()
            .x = 80;
        let left_request = crate::views::SavedViewSaveRequest {
            view: left_view,
            expected_hash: Some(created.hash.clone()),
        };
        let right_request = crate::views::SavedViewSaveRequest {
            view: right_view,
            expected_hash: Some(created.hash),
        };
        let barrier = std::sync::Barrier::new(2);
        let (left_result, right_result) = std::thread::scope(|scope| {
            let left_barrier = &barrier;
            let left_session = &session;
            let left = scope.spawn(move || {
                left_barrier.wait();
                left_session.save_saved_view(left_request)
            });
            let right_barrier = &barrier;
            let right_session = &session;
            let right = scope.spawn(move || {
                right_barrier.wait();
                right_session.save_saved_view(right_request)
            });
            (left.join().unwrap(), right.join().unwrap())
        });

        assert_ne!(left_result.is_ok(), right_result.is_ok());
        assert!(
            matches!(left_result, Err(Error::StalePlan(_)))
                || matches!(right_result, Err(Error::StalePlan(_)))
        );
        let saved = session.read_saved_view("spatial").unwrap();
        assert!([40, 80].contains(&saved.view.canvas.positions["note-canonical"].x));
    }

    #[test]
    fn app_property_write_emits_index_update_for_saved_view_refresh() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            dir.path()
                .join(".notes-app/schemas/fixture_schema.schema.json"),
            r#"{
              "$id": "fixture_schema",
              "x-notes": {"match": [{"property":"fixture_state","equals":"value_ready"}]},
              "properties": {
                "fixture_state": {"type":"string","x-notes":{"storage":"app"}}
              }
            }"#,
        )
        .unwrap();
        fs::write(dir.path().join("Entry.md"), "A generic note.\n").unwrap();

        let (_index_dir, session, events) = open(&dir);
        session.wait_for_index_barrier().unwrap();
        while events.try_recv().is_ok() {}

        let view = crate::views::SavedViewSpec {
            id: "fixture_view".into(),
            name: "Fixture view".into(),
            kind: crate::views::SavedViewKind::Table,
            source: crate::views::SavedViewSource::Selector(crate::views::SavedViewSelector {
                scope: Some(crate::query::QueryScope::Notes),
                schema: Some("fixture_schema".into()),
                folder: None,
                tag: None,
                links_to: None,
                links_from: None,
                expression: None,
            }),
            fields: vec![crate::views::SavedViewField::Property(
                "fixture_state".into(),
            )],
            sort: Vec::new(),
            group_by: None,
            column_field: None,
            tree: None,
            edge_predicates: Vec::new(),
            rules: Vec::new(),
            on_drop: None,
            on_connect: None,
            canvas: crate::graph::GraphCanvas::default(),
        };
        session
            .save_saved_view(crate::views::SavedViewSaveRequest {
                view,
                expected_hash: None,
            })
            .unwrap();
        let request = crate::views::SavedViewRequest {
            id: "fixture_view".into(),
            focused_note: None,
            cursor: None,
            page_size: 20,
            today: "2026-12-13".into(),
            view: None,
            overrides: None,
        };
        assert!(
            session
                .run_saved_view(&request)
                .unwrap()
                .page
                .rows
                .is_empty()
        );

        let subscription = session
            .query_subscribe(QueryRequest {
                scope: crate::query::QueryScope::Notes,
                filters: vec![crate::query::QueryFilter {
                    property: "fixture_state".into(),
                    operator: crate::query::QueryOperator::Equal,
                    value: Some(Value::String("value_ready".into())),
                }],
                formula_ids: Vec::new(),
                cursor: None,
                page_size: 20,
                today: "2026-12-13".into(),
                note: None,
            })
            .unwrap();
        assert!(subscription.initial.rows.is_empty());

        session
            .set_app_property(
                "Entry.md",
                "fixture_state",
                Value::String("value_ready".into()),
                &[],
            )
            .unwrap();
        session.wait_for_index_barrier().unwrap();

        let batches = events.try_iter().collect::<Vec<_>>();
        assert!(
            batches
                .iter()
                .flatten()
                .any(|event| matches!(event, VaultEvent::IndexUpdated { .. })),
            "app-only property writes must publish an index update for saved views: {batches:?}"
        );
        let rows = session.run_saved_view(&request).unwrap().page.rows;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].entity_id, "Entry.md");
        assert_eq!(
            rows[0].properties[0].value,
            Some(Value::String("value_ready".into()))
        );
        // D133: the live query sees the write too, without any file change. The delta follows
        // the barrier reply, so wait for it.
        let mut later = batches.into_iter();
        loop {
            let batch = later
                .next()
                .unwrap_or_else(|| events.recv_timeout(Duration::from_secs(5)).unwrap());
            if batch.iter().any(|event| {
                matches!(
                    event,
                    VaultEvent::QueryUpdated { delta }
                        if delta.subscription_id == subscription.subscription_id
                            && delta.added.iter().any(|row| row.note == "Entry.md")
                )
            }) {
                break;
            }
        }
    }

    #[test]
    fn cancelled_saved_view_stops_waiting_for_the_shared_reader() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "Alpha.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let session = Arc::new(session);
        let reader = session.shared.reader.lock().unwrap();
        let cancelled = Arc::new(AtomicBool::new(false));
        let checks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let request = crate::views::SavedViewRequest {
            id: "missing".into(),
            focused_note: None,
            cursor: None,
            page_size: 1,
            today: "2026-12-13".into(),
            view: None,
            overrides: None,
        };
        let (done_tx, done_rx) = mpsc::channel();
        let worker = {
            let session = Arc::clone(&session);
            let cancelled = Arc::clone(&cancelled);
            let checks = Arc::clone(&checks);
            std::thread::spawn(move || {
                let result = session.run_saved_view_cancellable(&request, move || {
                    checks.fetch_add(1, Ordering::SeqCst);
                    cancelled.load(Ordering::SeqCst)
                });
                let _ = done_tx.send(result);
            })
        };

        let deadline = Instant::now() + Duration::from_secs(1);
        while checks.load(Ordering::SeqCst) < 4 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        cancelled.store(true, Ordering::SeqCst);
        let before_unlock = done_rx.recv_timeout(Duration::from_millis(100));
        let stopped_before_unlock = before_unlock.is_ok();
        drop(reader);
        let result = match before_unlock {
            Ok(result) => result,
            Err(_) => done_rx
                .recv_timeout(Duration::from_secs(1))
                .expect("query exits after the reader lock is released"),
        };
        worker.join().unwrap();

        assert!(
            checks.load(Ordering::SeqCst) >= 4,
            "query waited on the reader"
        );
        assert!(
            stopped_before_unlock,
            "query stopped before the reader unlocked"
        );
        assert!(matches!(
            result,
            Err(Error::InvalidQuery(message)) if message.contains("cancelled")
        ));
    }

    #[test]
    fn query_cancellation_interrupts_sql_running_on_reader() {
        let index_dir = tempfile::tempdir().unwrap();
        let (index, _) = crate::index::Index::open(&index_dir.path().join("index.sqlite"))
            .expect("open temporary index");
        let reader = index.reader().expect("open index reader");
        drop(index);

        let (sql_started_tx, sql_started_rx) = mpsc::sync_channel(1);
        let progress_handler = reader.install_test_progress_handler(sql_started_tx);
        let interrupt = reader.interrupt_handle();
        let cancelled = Arc::new(AtomicBool::new(false));
        let query_finished = Arc::new(AtomicBool::new(false));
        let (cancel_result_tx, cancel_result_rx) = mpsc::channel();
        let canceller = {
            let cancelled = Arc::clone(&cancelled);
            let query_finished = Arc::clone(&query_finished);
            std::thread::spawn(move || {
                let sql_started = sql_started_rx.recv_timeout(Duration::from_secs(2)).is_ok();
                if sql_started {
                    cancelled.store(true, Ordering::SeqCst);
                }
                let deadline = Instant::now() + Duration::from_secs(1);
                while !query_finished.load(Ordering::SeqCst) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(1));
                }
                let stopped_before_fallback = query_finished.load(Ordering::SeqCst);
                if !stopped_before_fallback {
                    interrupt.interrupt();
                }
                let _ = cancel_result_tx.send((sql_started, stopped_before_fallback));
            })
        };
        let result = run_query_with_cancellation(
            &reader,
            Arc::new({
                let cancelled = Arc::clone(&cancelled);
                move || cancelled.load(Ordering::SeqCst)
            }),
            || reader.run_long_recursive_query_for_test(),
        );
        query_finished.store(true, Ordering::SeqCst);
        let (sql_started, stopped_before_fallback) = cancel_result_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("canceller completed");
        canceller.join().unwrap();
        drop(progress_handler);

        assert!(sql_started, "the recursive query reached SQLite execution");
        assert!(
            stopped_before_fallback,
            "cancellation did not interrupt the active SQLite query"
        );
        assert!(matches!(
            result,
            Err(Error::InvalidQuery(message)) if message.contains("cancelled")
        ));
    }

    #[test]
    fn reading_an_unavailable_note_keeps_its_indexed_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Alpha.md");
        fs::write(&path, "Alpha.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let blocks = session.blocks("Alpha.md").unwrap();

        session.watcher.lock().unwrap().take();
        let mut vault = session.shared.vault.write().unwrap();
        Arc::get_mut(&mut *vault)
            .unwrap()
            .mark_unavailable_for_test("Alpha.md");
        drop(vault);
        fs::remove_file(path).unwrap();

        assert!(matches!(
            session.vault().read_note("Alpha.md"),
            Err(Error::FileUnavailable(_))
        ));
        assert_eq!(session.blocks("Alpha.md").unwrap(), blocks);
    }

    #[test]
    fn declared_layouts_are_readable_in_writable_and_read_only_sessions() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
        fs::write(
            dir.path().join(".notes-app/layouts/Alpha.json"),
            r#"{"format":2,"id":"Alpha","root":{"tabs":[{"id":"item","name":"item","kind":"list","source":{"focus":true},"follow_focus":true}]}}"#,
        )
        .unwrap();

        let (_index_dir, writable, _events) = open(&dir);
        assert!(writable.layouts().get("Alpha").is_some());
        drop(writable);

        let data = tempfile::tempdir().unwrap();
        let storage = SessionStorage {
            data_dir: data.path().to_path_buf(),
            read_only: true,
            ..SessionStorage::default()
        };
        let before = tree_snapshot(dir.path());
        let read_only = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
        assert!(read_only.read_only());
        assert!(read_only.layouts().get("Alpha").is_some());
        drop(read_only);
        assert_eq!(tree_snapshot(dir.path()), before);
        assert!(tree_snapshot(data.path()).is_empty());
    }

    #[test]
    fn layout_panel_view_reads_expression_from_layout_file_and_rejects_unknown_ids() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
        fs::write(
            dir.path().join(".notes-app/layouts/main.json"),
            r#"{"format":2,"id":"main","root":{"tabs":[{"id":"item-panel","name":"item","kind":"table","source":{"expression":"property(\"status\") == \"ready\""},"follow_focus":false}]}}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("Alpha.md"),
            "---\nstatus: ready\n---\nEntry.\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("Beta.md"),
            "---\nstatus: waiting\n---\nEntry.\n",
        )
        .unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let request = crate::views::LayoutPanelViewRequest {
            layout_id: "main".into(),
            panel_id: "item-panel".into(),
            focused_note: None,
            cursor: None,
            page_size: 10,
            today: "2026-12-13".into(),
            overrides: Some(crate::views::SavedViewOverrides {
                fields: vec![crate::views::SavedViewField::Property("status".into())],
                sort: Vec::new(),
            }),
        };

        let result = session.run_layout_panel_view(&request).unwrap();
        assert_eq!(
            result
                .page
                .rows
                .iter()
                .map(|row| row.note.as_str())
                .collect::<Vec<_>>(),
            ["Alpha.md"]
        );
        assert_eq!(result.fields, request.overrides.as_ref().unwrap().fields);
        let request_json = serde_json::to_value(&request).unwrap();
        assert!(request_json.get("view").is_none());
        assert!(request_json.get("where").is_none());

        let unknown_layout = crate::views::LayoutPanelViewRequest {
            layout_id: "missing".into(),
            ..request.clone()
        };
        assert!(matches!(
            session.run_layout_panel_view(&unknown_layout),
            Err(Error::InvalidQuery(message)) if message.contains("missing")
        ));
        let unknown_panel = crate::views::LayoutPanelViewRequest {
            panel_id: "missing".into(),
            ..request
        };
        assert!(matches!(
            session.run_layout_panel_view(&unknown_panel),
            Err(Error::InvalidQuery(message)) if message.contains("missing")
        ));
    }

    #[test]
    fn layout_board_panel_reads_saved_view_and_returns_page_local_groups() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
        fs::write(
            dir.path().join(".notes-app/layouts/main.json"),
            r#"{"format":2,"id":"main","root":{"tabs":[{"id":"board-panel","name":"Board","kind":"board","source":{"view":"board-view"}}]}}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/views/board-view.json"),
            r#"{"id":"board-view","name":"Board","kind":"board","source":"notes","fields":["status"],"group_by":"status","sort":[{"field":{"file":"name"},"dir":"asc"}]}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("Alpha.md"),
            "---\nstatus: open\n---\nEntry.\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("Bravo.md"),
            "---\nstatus: open\n---\nEntry.\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("Charlie.md"),
            "---\nstatus: closed\n---\nEntry.\n",
        )
        .unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let request = crate::views::LayoutPanelViewRequest {
            layout_id: "main".into(),
            panel_id: "board-panel".into(),
            focused_note: None,
            cursor: None,
            page_size: 1,
            today: "2026-12-13".into(),
            overrides: None,
        };

        let first = session.run_layout_panel_view(&request).unwrap();
        assert_eq!(first.view_id, "board-view");
        assert_eq!(first.total, Some(3));
        assert_eq!(first.page.rows[0].note, "Alpha.md");
        assert_eq!(first.groups.len(), 1);
        assert_eq!(first.groups[0].value, Some(Value::String("open".into())));
        assert_eq!(
            first.groups[0].entity_ids,
            [first.page.rows[0].entity_id.clone()]
        );

        let second = session
            .run_layout_panel_view(&crate::views::LayoutPanelViewRequest {
                cursor: first.page.next_cursor,
                ..request
            })
            .unwrap();
        assert_eq!(second.page.rows[0].note, "Bravo.md");
        assert_eq!(second.groups.len(), 1);
        assert_eq!(second.groups[0].value, Some(Value::String("open".into())));
        assert_eq!(
            second.groups[0].entity_ids,
            [second.page.rows[0].entity_id.clone()]
        );
    }

    #[test]
    fn saving_an_expression_panel_resolves_its_source_from_the_layout() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
        let expression = r#"property("status") == "ready""#;
        fs::write(
            dir.path().join(".notes-app/layouts/main.json"),
            format!(
                r#"{{"format":2,"id":"main","root":{{"tabs":[{{"id":"item-panel","name":"Entries","kind":"table","source":{{"expression":{}}},"follow_focus":false}}]}}}}"#,
                serde_json::to_string(expression).unwrap()
            ),
        )
        .unwrap();
        let data = tempfile::tempdir().unwrap();
        let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
        let request = crate::views::LayoutPanelViewSaveRequest {
            layout_id: "main".into(),
            panel_id: "item-panel".into(),
            id: "item-copy".into(),
            name: "Item copy".into(),
            fields: Vec::new(),
            sort: Vec::new(),
        };
        let request_json = serde_json::to_value(&request).unwrap();
        assert!(!request_json.to_string().contains(expression));
        let mut request_with_expression = request_json;
        request_with_expression
            .as_object_mut()
            .unwrap()
            .insert("expression".into(), Value::String(expression.into()));
        assert!(
            serde_json::from_value::<crate::views::LayoutPanelViewSaveRequest>(
                request_with_expression
            )
            .is_err()
        );

        let saved = session.save_layout_panel_view(request).unwrap();
        assert!(matches!(
            saved.view.source,
            crate::views::SavedViewSource::Selector(selector)
                if selector.expression.as_deref() == Some(expression)
        ));
        assert_eq!(saved.view.id, "item-copy");
    }

    #[test]
    fn layout_saves_preserve_unknown_members_and_reject_stale_revisions() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let raw = serde_json::json!({
            "format": 2,
            "id": "Alpha",
            "root": { "tabs": [
                { "id": "item", "name": "item", "kind": "list", "source": { "focus": true }, "follow_focus": true }
            ] },
            "future_member": { "keep": true }
        });
        let created = session
            .save_layout(crate::layouts::LayoutSaveRequest {
                id: "Alpha".into(),
                raw: raw.clone(),
                expected_hash: None,
            })
            .unwrap();
        assert_eq!(created.raw["future_member"]["keep"], true);

        let mut changed = raw;
        changed["name"] = serde_json::json!("Bravo");
        let updated = session
            .save_layout(crate::layouts::LayoutSaveRequest {
                id: "Alpha".into(),
                raw: changed,
                expected_hash: Some(created.hash.clone()),
            })
            .unwrap();
        assert_eq!(updated.raw["name"], "Bravo");
        assert_eq!(updated.raw["future_member"]["keep"], true);

        let path = dir.path().join(".notes-app/layouts/Alpha.json");
        let bytes_before_stale_write = fs::read(&path).unwrap();
        let stale = session.save_layout(crate::layouts::LayoutSaveRequest {
            id: "Alpha".into(),
            raw: created.raw,
            expected_hash: Some(created.hash),
        });
        assert!(matches!(stale, Err(Error::StalePlan(_))));
        assert_eq!(fs::read(path).unwrap(), bytes_before_stale_write);
    }

    #[test]
    fn concurrent_layout_updates_from_one_revision_have_one_winner() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let created = session
            .save_layout(crate::layouts::LayoutSaveRequest {
                id: "Alpha".into(),
                raw: serde_json::json!({
                    "format": 2,
                    "id": "Alpha",
                    "root": { "tabs": [] }
                }),
                expected_hash: None,
            })
            .unwrap();
        let session = Arc::new(session);
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let launch = |name: &'static str| {
            let session = Arc::clone(&session);
            let barrier = Arc::clone(&barrier);
            let expected_hash = created.hash.clone();
            std::thread::spawn(move || {
                barrier.wait();
                session.save_layout(crate::layouts::LayoutSaveRequest {
                    id: "Alpha".into(),
                    raw: serde_json::json!({
                        "format": 2,
                        "id": "Alpha",
                        "name": name,
                        "root": { "tabs": [] }
                    }),
                    expected_hash: Some(expected_hash),
                })
            })
        };
        let first = launch("Bravo");
        let second = launch("Charlie");
        barrier.wait();

        let outcomes = [first.join().unwrap(), second.join().unwrap()];
        assert_eq!(outcomes.iter().filter(|outcome| outcome.is_ok()).count(), 1);
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| matches!(outcome, Err(Error::StalePlan(_))))
                .count(),
            1
        );
        let saved = session.layouts();
        assert!(matches!(
            saved
                .get("Alpha")
                .and_then(|layout| layout.raw["name"].as_str()),
            Some("Bravo" | "Charlie")
        ));
    }

    #[test]
    fn layout_save_refuses_removed_or_replaced_files_without_recreating_them() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let raw = serde_json::json!({
            "format": 2,
            "id": "Alpha",
            "root": { "tabs": [] }
        });
        let created = session
            .save_layout(crate::layouts::LayoutSaveRequest {
                id: "Alpha".into(),
                raw: raw.clone(),
                expected_hash: None,
            })
            .unwrap();
        let path = dir.path().join(".notes-app/layouts/Alpha.json");
        fs::remove_file(&path).unwrap();

        let removed = session.save_layout(crate::layouts::LayoutSaveRequest {
            id: "Alpha".into(),
            raw: raw.clone(),
            expected_hash: Some(created.hash.clone()),
        });
        assert!(matches!(removed, Err(Error::StalePlan(_))));
        assert!(!path.exists());

        fs::create_dir(&path).unwrap();
        let replaced = session.save_layout(crate::layouts::LayoutSaveRequest {
            id: "Alpha".into(),
            raw,
            expected_hash: Some(created.hash),
        });
        assert!(matches!(replaced, Err(Error::UnsafePatch(_))));
        assert!(path.is_dir());
        assert_eq!(fs::read_dir(path).unwrap().count(), 0);
    }

    #[test]
    fn stale_layout_update_does_not_recreate_a_removed_layout_directory() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let created = session
            .save_layout(crate::layouts::LayoutSaveRequest {
                id: "Alpha".into(),
                raw: serde_json::json!({
                    "format": 2,
                    "id": "Alpha",
                    "root": { "tabs": [] }
                }),
                expected_hash: None,
            })
            .unwrap();
        let layout_directory = dir.path().join(".notes-app/layouts");
        fs::remove_dir_all(&layout_directory).unwrap();

        let result = session.save_layout(crate::layouts::LayoutSaveRequest {
            id: "Alpha".into(),
            raw: created.raw.clone(),
            expected_hash: Some(created.hash),
        });

        assert!(matches!(result, Err(Error::StalePlan(_))));
        assert!(!layout_directory.exists());
    }

    #[test]
    fn oversized_layout_text_update_leaves_the_existing_file_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let created = session
            .save_layout_text(crate::layouts::LayoutSaveTextRequest {
                id: "Alpha".into(),
                raw_json: r#"{"format":2,"id":"Alpha","root":{"tabs":[]}}"#.into(),
                expected_hash: None,
            })
            .unwrap();
        let path = dir.path().join(".notes-app/layouts/Alpha.json");
        let before = fs::read(&path).unwrap();
        let oversized = format!(
            r#"{{"format":2,"id":"Alpha","root":{{"tabs":[]}},"future_member":"{}"}}"#,
            "x".repeat(crate::layouts::MAX_LAYOUT_BYTES as usize),
        );

        let result = session.save_layout_text(crate::layouts::LayoutSaveTextRequest {
            id: "Alpha".into(),
            raw_json: oversized,
            expected_hash: Some(created.hash),
        });

        assert!(matches!(result, Err(Error::InvalidQuery(_))));
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn empty_layout_text_update_leaves_the_existing_file_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let created = session
            .save_layout_text(crate::layouts::LayoutSaveTextRequest {
                id: "Alpha".into(),
                raw_json: r#"{"format":2,"id":"Alpha","root":{"tabs":[]}}"#.into(),
                expected_hash: None,
            })
            .unwrap();
        let path = dir.path().join(".notes-app/layouts/Alpha.json");
        let before = fs::read(&path).unwrap();

        let result = session.save_layout_text(crate::layouts::LayoutSaveTextRequest {
            id: "Alpha".into(),
            raw_json: String::new(),
            expected_hash: Some(created.hash),
        });

        assert!(matches!(result, Err(Error::InvalidQuery(_))));
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn layout_text_save_round_trips_unicode_panel_names_from_crlf_json() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let name = "Māori café — 東京 🧑🏽‍💻";
        let raw_json = format!(
            "{{\r\n  \"format\": 2,\r\n  \"id\": \"Alpha\",\r\n  \"root\": {{ \"tabs\": [{{ \"kind\": \"list\", \"name\": {}, \"source\": {{ \"focus\": true }} }}] }}\r\n}}",
            serde_json::to_string(name).unwrap(),
        );

        let saved = session
            .save_layout_text(crate::layouts::LayoutSaveTextRequest {
                id: "Alpha".into(),
                raw_json,
                expected_hash: None,
            })
            .unwrap();

        assert_eq!(saved.raw["root"]["tabs"][0]["name"], name);
        let bytes = fs::read(dir.path().join(".notes-app/layouts/Alpha.json")).unwrap();
        assert!(std::str::from_utf8(&bytes).unwrap().contains(name));
    }

    #[test]
    fn layout_text_save_rejects_duplicate_keys_and_preserves_unknown_members() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let raw_json = r#"{
          "format": 2,
          "id": "Alpha",
          "root": { "tabs": [] },
          "future_member": { "keep": true }
        }"#;
        let saved = session
            .save_layout_text(crate::layouts::LayoutSaveTextRequest {
                id: "Alpha".into(),
                raw_json: raw_json.into(),
                expected_hash: None,
            })
            .unwrap();
        assert_eq!(saved.raw["future_member"]["keep"], true);

        let path = dir.path().join(".notes-app/layouts/Alpha.json");
        let before_duplicate = fs::read(&path).unwrap();
        let duplicate = r#"{"format":2,"id":"Alpha","root":{"tabs":[]},"root":{"tabs":[]}}"#;
        let error = session.save_layout_text(crate::layouts::LayoutSaveTextRequest {
            id: "Alpha".into(),
            raw_json: duplicate.into(),
            expected_hash: Some(saved.hash),
        });
        assert!(matches!(error, Err(Error::InvalidQuery(_))));
        assert_eq!(fs::read(path).unwrap(), before_duplicate);
    }

    #[test]
    fn layout_save_is_refused_in_read_only_sessions_and_for_newer_formats() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
        let raw = serde_json::json!({
            "format": 2,
            "id": "Alpha",
            "root": { "tabs": [
                { "id": "item", "name": "item", "kind": "list", "source": { "focus": true }, "follow_focus": true }
            ] }
        });
        let path = dir.path().join(".notes-app/layouts/Alpha.json");
        fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({
                "format": 3,
                "id": "Alpha",
                "root": raw["root"].clone()
            }))
            .unwrap(),
        )
        .unwrap();
        let original = fs::read(&path).unwrap();
        let data = tempfile::tempdir().unwrap();
        let storage = SessionStorage {
            data_dir: data.path().to_path_buf(),
            read_only: true,
            ..SessionStorage::default()
        };
        let session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
        let current = session.layouts().get("Alpha").unwrap().clone();
        assert!(matches!(
            session.save_layout(crate::layouts::LayoutSaveRequest {
                id: "Alpha".into(),
                raw,
                expected_hash: Some(current.hash),
            }),
            Err(Error::ReadOnly)
        ));
        assert_eq!(fs::read(&path).unwrap(), original);
        drop(session);

        let (_index_dir, writable, _events) = open(&dir);
        let current = writable.layouts().get("Alpha").unwrap().clone();
        assert!(matches!(
            writable.save_layout(crate::layouts::LayoutSaveRequest {
                id: "Alpha".into(),
                raw: current.raw.clone(),
                expected_hash: Some(current.hash),
            }),
            Err(Error::InvalidQuery(_)) | Err(Error::UnsafePatch(_))
        ));
        assert_eq!(fs::read(path).unwrap(), original);
    }

    #[test]
    fn saved_view_drop_and_connect_use_revision_checked_property_patches() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
        fs::write(
            dir.path().join(".notes-app/views/board.json"),
            r#"{
              "id":"board","name":"Board","kind":"board","source":"notes",
              "group_by":"field_state","on_drop":{"set":"field_state"},
              "on_connect":{"prompt_predicates":["related"]}
            }"#,
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/predicates.json"),
            r#"{"related":{"cardinality":"many"}}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("A.md"),
            "---\nfield_state: todo\n---\nA note.\n",
        )
        .unwrap();
        fs::write(dir.path().join("B.md"), "B note.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let initial = session.read_note_source("A.md").unwrap();
        let dropped = session
            .saved_view_write_back(crate::views::SavedViewWriteBack::Drop {
                view_id: "board".into(),
                note_path: "A.md".into(),
                base: initial.revision.clone(),
                target: PropertyTarget::File,
                value: Value::String("done".into()),
            })
            .unwrap();
        let revision = match dropped {
            crate::views::SavedViewWriteBackOutcome::Saved { revision } => revision,
            crate::views::SavedViewWriteBackOutcome::Conflict { .. }
            | crate::views::SavedViewWriteBackOutcome::ConfirmationRequired { .. }
            | crate::views::SavedViewWriteBackOutcome::DomainRangeConfirmationRequired { .. } => {
                panic!("the initial drop should save")
            }
        };
        let connected = session
            .saved_view_write_back(crate::views::SavedViewWriteBack::Connect {
                view_id: "board".into(),
                source_path: "A.md".into(),
                target_path: "B.md".into(),
                base: revision,
                target: PropertyTarget::File,
                predicate: "related".into(),
                replace_of: None,
                replace_app_revision: None,
                confirmed_domain_range: None,
            })
            .unwrap();
        assert!(matches!(
            connected,
            crate::views::SavedViewWriteBackOutcome::Saved { .. }
        ));
        let current = fs::read_to_string(dir.path().join("A.md")).unwrap();
        assert!(current.contains("field_state: done"));
        assert!(current.contains("related:"));
        assert!(current.contains("[[B]]"));

        assert!(matches!(
            session.saved_view_write_back(crate::views::SavedViewWriteBack::Drop {
                view_id: "board".into(),
                note_path: "A.md".into(),
                base: initial.revision,
                target: PropertyTarget::File,
                value: Value::String("stale".into()),
            }),
            Ok(crate::views::SavedViewWriteBackOutcome::Conflict { .. })
        ));
        assert!(matches!(
            session.saved_view_write_back(crate::views::SavedViewWriteBack::Connect {
                view_id: "board".into(),
                source_path: "A.md".into(),
                target_path: "B.md".into(),
                base: session.read_note_source("A.md").unwrap().revision,
                target: PropertyTarget::File,
                predicate: "unlisted".into(),
                replace_of: None,
                replace_app_revision: None,
                confirmed_domain_range: None,
            }),
            Err(Error::InvalidQuery(_))
        ));
    }

    #[test]
    fn saved_view_connect_preserves_bom_crlf_and_unicode_target_paths() {
        let dir = tempfile::tempdir().unwrap();
        let source = "\u{feff}---\r\nfield_state: 'before' # keep\r\n---\r\nAlpha.\r\n";
        write_connect_fixture(&dir, source.as_bytes(), "Grøup/東京.md");
        let (_index, session, _events) = open(&dir);
        let base = session.read_note_source("Alpha.md").unwrap().revision;

        let result = session
            .saved_view_write_back(connect_request("Alpha.md", "Grøup/東京.md", base))
            .unwrap();

        assert!(matches!(
            result,
            crate::views::SavedViewWriteBackOutcome::Saved { .. }
        ));
        let bytes = fs::read(dir.path().join("Alpha.md")).unwrap();
        assert!(bytes.starts_with(&[0xef, 0xbb, 0xbf]));
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("field_state: 'before' # keep"));
        assert!(text.contains("[[Grøup/東京]]"));
        assert!(!text.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn saved_view_connect_adds_a_relation_to_an_empty_note() {
        let dir = tempfile::tempdir().unwrap();
        write_connect_fixture(&dir, b"", "Bravo.md");
        let (_index, session, _events) = open(&dir);
        let base = session.read_note_source("Alpha.md").unwrap().revision;

        let result = session
            .saved_view_write_back(connect_request("Alpha.md", "Bravo.md", base))
            .unwrap();

        assert!(matches!(
            result,
            crate::views::SavedViewWriteBackOutcome::Saved { .. }
        ));
        assert!(
            fs::read_to_string(dir.path().join("Alpha.md"))
                .unwrap()
                .contains("[[Bravo]]")
        );
    }

    #[test]
    fn saved_view_connect_rejects_stale_missing_unreadable_and_evicted_sources() {
        let stale_dir = tempfile::tempdir().unwrap();
        write_connect_fixture(&stale_dir, b"Alpha.\n", "Bravo.md");
        let (_index, session, _events) = open(&stale_dir);
        let base = session.read_note_source("Alpha.md").unwrap().revision;
        session
            .save_note("Alpha.md", "External edit.\n", &base)
            .unwrap();

        let stale = session
            .saved_view_write_back(connect_request("Alpha.md", "Bravo.md", base))
            .unwrap();
        assert!(matches!(
            stale,
            crate::views::SavedViewWriteBackOutcome::Conflict { .. }
        ));
        assert_eq!(
            fs::read_to_string(stale_dir.path().join("Alpha.md")).unwrap(),
            "External edit.\n"
        );

        let missing_dir = tempfile::tempdir().unwrap();
        write_connect_fixture(&missing_dir, b"Alpha.\n", "Bravo.md");
        let (_index, missing_session, _events) = open(&missing_dir);
        let missing_base = missing_session
            .read_note_source("Alpha.md")
            .unwrap()
            .revision;
        fs::remove_file(missing_dir.path().join("Alpha.md")).unwrap();
        assert!(matches!(
            missing_session.saved_view_write_back(connect_request(
                "Alpha.md",
                "Bravo.md",
                missing_base,
            )),
            Err(Error::NotANote(_))
        ));
        assert!(!missing_dir.path().join("Alpha.md").exists());

        let unreadable_dir = tempfile::tempdir().unwrap();
        write_connect_fixture(&unreadable_dir, b"Alpha.\n\xff\n", "Bravo.md");
        let (_index, unreadable_session, _events) = open(&unreadable_dir);
        let unreadable_base = unreadable_session
            .read_note_source("Alpha.md")
            .unwrap()
            .revision;
        let unreadable_before = fs::read(unreadable_dir.path().join("Alpha.md")).unwrap();
        assert!(
            unreadable_session
                .saved_view_write_back(connect_request("Alpha.md", "Bravo.md", unreadable_base,))
                .is_err()
        );
        assert_eq!(
            fs::read(unreadable_dir.path().join("Alpha.md")).unwrap(),
            unreadable_before
        );

        let evicted_dir = tempfile::tempdir().unwrap();
        write_connect_fixture(&evicted_dir, b"Alpha.\n", "Bravo.md");
        let (_index, evicted_session, _events) = open(&evicted_dir);
        let evicted_base = evicted_session
            .read_note_source("Alpha.md")
            .unwrap()
            .revision;
        let mut unavailable = crate::vault::Vault::open(evicted_dir.path()).unwrap();
        unavailable.mark_unavailable_for_test("Alpha.md");
        *evicted_session.shared.vault.write().unwrap() = Arc::new(unavailable);
        fs::remove_file(evicted_dir.path().join("Alpha.md")).unwrap();

        assert!(matches!(
            evicted_session.saved_view_write_back(connect_request(
                "Alpha.md",
                "Bravo.md",
                evicted_base,
            )),
            Err(Error::FileUnavailable(_))
        ));
        assert!(!evicted_dir.path().join("Alpha.md").exists());
    }

    #[test]
    fn racing_saved_view_connections_do_not_overwrite_each_other() {
        let dir = tempfile::tempdir().unwrap();
        write_connect_fixture(&dir, b"Alpha.\n", "Bravo.md");
        fs::write(dir.path().join("Charlie.md"), "Other target.\n").unwrap();
        let (_index, session, _events) = open(&dir);
        let base = session.read_note_source("Alpha.md").unwrap().revision;
        let barrier = std::sync::Barrier::new(3);

        let (left, right) = std::thread::scope(|scope| {
            let left_barrier = &barrier;
            let left_session = &session;
            let left_base = base.clone();
            let left = scope.spawn(move || {
                left_barrier.wait();
                left_session
                    .saved_view_write_back(connect_request("Alpha.md", "Bravo.md", left_base))
                    .unwrap()
            });
            let right_barrier = &barrier;
            let right_session = &session;
            let right = scope.spawn(move || {
                right_barrier.wait();
                right_session
                    .saved_view_write_back(connect_request("Alpha.md", "Charlie.md", base))
                    .unwrap()
            });
            barrier.wait();
            (left.join().unwrap(), right.join().unwrap())
        });

        let outcomes = [left, right];
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| matches!(
                    outcome,
                    crate::views::SavedViewWriteBackOutcome::Saved { .. }
                ))
                .count(),
            1
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| matches!(
                    outcome,
                    crate::views::SavedViewWriteBackOutcome::Conflict { .. }
                ))
                .count(),
            1
        );
        let written = fs::read_to_string(dir.path().join("Alpha.md")).unwrap();
        assert_ne!(
            written.contains("[[Bravo]]"),
            written.contains("[[Charlie]]")
        );
    }

    #[test]
    fn cardinality_one_connect_requires_confirmation_and_rechecks_the_seen_value() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
        fs::write(
            dir.path().join(".notes-app/views/entry.json"),
            r#"{
              "id":"entry","name":"Entry","kind":"board","source":"notes",
              "group_by":"related",
              "on_connect":{"predicate":"related"}
            }"#,
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/predicates.json"),
            r#"{"related":{"cardinality":"one"}}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("Alpha.md"),
            "---\nrelated: '[[Bravo]]'\n---\nEntry.\n",
        )
        .unwrap();
        fs::write(dir.path().join("Bravo.md"), "Bravo.\n").unwrap();
        fs::write(dir.path().join("item.md"), "Item.\n").unwrap();

        let (_index_dir, session, _events) = open(&dir);
        let source = session.read_note_source("Alpha.md").unwrap();
        let request = |base, replace_of| crate::views::SavedViewWriteBack::Connect {
            view_id: "entry".into(),
            source_path: "Alpha.md".into(),
            target_path: "item.md".into(),
            base,
            target: PropertyTarget::File,
            predicate: "related".into(),
            replace_of,
            replace_app_revision: None,
            confirmed_domain_range: None,
        };
        let first = session
            .saved_view_write_back(request(source.revision.clone(), None))
            .unwrap();
        assert!(matches!(
            first,
            crate::views::SavedViewWriteBackOutcome::ConfirmationRequired {
                existing: Value::String(ref value),
                app_revision: None,
            } if value == "[[Bravo]]"
        ));
        assert_eq!(
            fs::read_to_string(dir.path().join("Alpha.md")).unwrap(),
            "---\nrelated: '[[Bravo]]'\n---\nEntry.\n"
        );

        let confirmed = session
            .saved_view_write_back(request(
                source.revision.clone(),
                Some(Value::String("[[Bravo]]".into())),
            ))
            .unwrap();
        assert!(matches!(
            confirmed,
            crate::views::SavedViewWriteBackOutcome::Saved { .. }
        ));
        assert!(
            fs::read_to_string(dir.path().join("Alpha.md"))
                .unwrap()
                .contains("[[item]]")
        );

        fs::write(
            dir.path().join("Alpha.md"),
            "---\nrelated: '[[Bravo]]'\n---\nEntry.\n",
        )
        .unwrap();
        session.enqueue(Job::Reconcile);
        session.wait_for_index_barrier().unwrap();
        let changed = session.read_note_source("Alpha.md").unwrap();
        let stale = session
            .saved_view_write_back(request(
                changed.revision,
                Some(Value::String("[[item]]".into())),
            ))
            .unwrap();
        assert!(matches!(
            stale,
            crate::views::SavedViewWriteBackOutcome::Conflict {
                disk: None,
                reason: Some(_),
            }
        ));
        assert!(
            fs::read_to_string(dir.path().join("Alpha.md"))
                .unwrap()
                .contains("[[Bravo]]")
        );
    }

    #[test]
    fn tree_connect_defaults_to_its_predicate_and_app_storage_stays_out_of_markdown() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            dir.path().join(".notes-app/views/tree.json"),
            r#"{
              "id":"tree","name":"Tree","kind":"tree","source":"notes",
              "tree":{"predicate":"relation_a","dir":"outgoing","depth":4}
            }"#,
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/predicates.json"),
            r#"{"relation_a":{"cardinality":"many"}}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/schemas/fixture.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{"relation_a":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}},"x-notes":{"storage":"app"}}}
            }"#,
        )
        .unwrap();
        fs::write(dir.path().join("A.md"), "A note.\n").unwrap();
        fs::write(dir.path().join("B.md"), "B note.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let source = session.read_note_source("A.md").unwrap();
        let outcome = session
            .saved_view_write_back(crate::views::SavedViewWriteBack::Connect {
                view_id: "tree".into(),
                source_path: "A.md".into(),
                target_path: "B.md".into(),
                base: source.revision.clone(),
                target: PropertyTarget::File,
                predicate: "relation_a".into(),
                replace_of: None,
                replace_app_revision: None,
                confirmed_domain_range: None,
            })
            .unwrap();
        assert!(matches!(
            outcome,
            crate::views::SavedViewWriteBackOutcome::Saved { .. }
        ));
        assert_eq!(
            fs::read_to_string(dir.path().join("A.md")).unwrap(),
            "A note.\n"
        );
        assert_eq!(
            session.app_property("A.md", "relation_a").unwrap().value,
            Some(Value::Array(vec![Value::String("[[B]]".into())]))
        );
    }

    #[test]
    fn cardinality_one_app_connect_rechecks_value_and_catalog_heads_after_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            dir.path().join(".notes-app/views/tree.json"),
            r#"{
              "id":"tree","name":"Tree","kind":"tree","source":"notes",
              "tree":{"predicate":"related","dir":"outgoing","depth":4}
            }"#,
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/predicates.json"),
            r#"{"related":{"cardinality":"one"}}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/schemas/entry.schema.json"),
            r#"{
              "$id":"entry_schema",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{"related":{"type":"string","x-notes":{"kind":"link","storage":"app"}}}
            }"#,
        )
        .unwrap();
        fs::write(dir.path().join("Alpha.md"), "Alpha.\n").unwrap();
        fs::write(dir.path().join("Bravo.md"), "Bravo.\n").unwrap();
        fs::write(dir.path().join("item.md"), "Item.\n").unwrap();

        let (_index_dir, session, _events) = open(&dir);
        let source = session.read_note_source("Alpha.md").unwrap();
        let app_state = session
            .set_app_property(
                "Alpha.md",
                "related",
                Value::String("[[Bravo]]".into()),
                &[],
            )
            .unwrap();
        let request = |target_path: &str,
                       replace_of: Option<Value>,
                       replace_app_revision: Option<Vec<String>>| {
            crate::views::SavedViewWriteBack::Connect {
                view_id: "tree".into(),
                source_path: "Alpha.md".into(),
                target_path: target_path.into(),
                base: source.revision.clone(),
                target: PropertyTarget::File,
                predicate: "related".into(),
                replace_of,
                replace_app_revision,
                confirmed_domain_range: None,
            }
        };
        let confirmation = session
            .saved_view_write_back(request("item.md", None, None))
            .unwrap();
        assert!(matches!(
            confirmation,
            crate::views::SavedViewWriteBackOutcome::ConfirmationRequired {
                existing: Value::String(ref value),
                app_revision: Some(ref heads),
            } if value == "[[Bravo]]" && heads == &app_state.heads
        ));

        let saved = session
            .saved_view_write_back(request(
                "item.md",
                Some(Value::String("[[Bravo]]".into())),
                Some(app_state.heads.clone()),
            ))
            .unwrap();
        assert!(matches!(
            saved,
            crate::views::SavedViewWriteBackOutcome::Saved { .. }
        ));
        let replaced = session.app_property("Alpha.md", "related").unwrap();
        assert_eq!(replaced.value, Some(Value::String("[[item]]".into())));

        let second_confirmation = session
            .saved_view_write_back(request("Bravo.md", None, None))
            .unwrap();
        let heads_seen = match second_confirmation {
            crate::views::SavedViewWriteBackOutcome::ConfirmationRequired {
                existing: Value::String(value),
                app_revision: Some(heads),
            } => {
                assert_eq!(value, "[[item]]");
                heads
            }
            other => panic!("expected replacement confirmation, got {other:?}"),
        };
        let changed = session
            .set_app_property(
                "Alpha.md",
                "related",
                Value::String("[[Bravo]]".into()),
                &heads_seen,
            )
            .unwrap();
        let stale = session
            .saved_view_write_back(request(
                "Bravo.md",
                Some(Value::String("[[item]]".into())),
                Some(heads_seen),
            ))
            .unwrap();
        assert!(matches!(
            stale,
            crate::views::SavedViewWriteBackOutcome::Conflict {
                disk: None,
                reason: Some(_),
            }
        ));
        assert_eq!(
            session.app_property("Alpha.md", "related").unwrap().heads,
            changed.heads
        );
    }

    #[test]
    fn declared_sync_root_is_reported_by_session_startup() {
        let temporary = tempfile::tempdir().unwrap();
        let vault = temporary.path().join("vault");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("entry.md"), "# Entry\n").unwrap();

        let declared_root = temporary.path().join("group");
        let index_dir = declared_root.join("app-data");
        let settings_dir = temporary.path().join("settings");
        fs::create_dir_all(&index_dir).unwrap();
        fs::create_dir_all(&settings_dir).unwrap();
        let declared_root = declared_root.canonicalize().unwrap();
        let index_dir = index_dir.canonicalize().unwrap();
        let declared_root_text = declared_root.display().to_string();
        fs::write(
            settings_dir.join(crate::storage::SYNC_SETTINGS_FILE),
            serde_json::to_vec(&serde_json::json!({
                "sync_roots": [declared_root_text],
            }))
            .unwrap(),
        )
        .unwrap();

        let storage = SessionStorage {
            data_dir: index_dir.clone(),
            settings_dir: Some(settings_dir),
            ..SessionStorage::default()
        };
        let session = VaultSession::open_with(&vault, &storage, |_| {}).unwrap();
        let warning = session
            .diagnostics()
            .into_iter()
            .find(|diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::IndexInSyncRoot)
            .expect("a declared sync root produces a startup warning");

        assert_eq!(warning.path, index_dir.display().to_string());
        assert!(
            warning
                .message
                .contains(&declared_root.display().to_string())
        );
        assert!(warning.message.contains("declared in sync.json"));
    }

    #[test]
    fn schema_validation_diagnostics_do_not_block_revision_checked_saves() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            dir.path().join("A.md"),
            "---\nfixture_class: fixture_value\nfixture_field: 1\nfixture_state: value_active\n---\nBody.\n",
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/schemas/fixture.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{
                "match":[{"property":"fixture_class","equals":"fixture_value"}],
                "shapes":[{
                  "requires_if":{
                    "when":"property(\"fixture_state\") == \"value_active\"",
                    "require":["fixture_owner"]
                  }
                }]
              },
              "type":"object",
              "required":["fixture_field"],
              "properties":{"fixture_field":{"type":"number","minimum":10}}
            }"#,
        )
        .unwrap();
        let (_index, session, events) = open(&dir);
        let file = session.vault().read_note("A.md").unwrap();
        assert!(matches!(
            session
                .save_note(
                    "A.md",
                    "---\nfixture_class: fixture_value\nfixture_field: 2\nfixture_state: value_active\n---\nBody.\n",
                    &file.revision
                )
                .unwrap(),
            SaveOutcome::Saved { .. }
        ));

        loop {
            let batch = events
                .recv_timeout(Duration::from_secs(5))
                .expect("saved revision is indexed");
            if batch
                .iter()
                .any(|event| matches!(event, VaultEvent::NoteSaved { path, .. } if path == "A.md"))
            {
                break;
            }
        }
        assert_eq!(session.note_schema_ids("A.md").unwrap(), ["fixture_schema"]);
        let inspector = session
            .property_inspector("A.md", None, None, "2026-12-07")
            .unwrap();
        assert!(
            inspector
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.key.as_deref() == Some("fixture_field"))
        );
        assert!(inspector.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "shape_requires_if"
                && diagnostic.key.as_deref() == Some("fixture_owner")
        }));
    }

    #[test]
    fn workspace_problems_aggregate_active_vault_schema_shape_and_rule_issues() {
        let dir = tempfile::tempdir().unwrap();
        let schemas = dir.path().join(".notes-app/schemas");
        let rules = dir.path().join(".notes-app/rules");
        fs::create_dir_all(&schemas).unwrap();
        fs::create_dir_all(&rules).unwrap();
        fs::write(
            dir.path().join("A.md"),
            "---\nfixture_class: fixture_value\nfixture_field: 1\nfixture_state: value_active\nfield_measure: text\n---\nEntry.\n",
        )
        .unwrap();
        fs::write(dir.path().join("broken.md"), "---\nfield: [\n---\n").unwrap();
        fs::write(
            schemas.join("fixture.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "$defs":{"note":{"type":"object"}},
              "x-notes":{
                "match":[{"property":"fixture_class","equals":"fixture_value"}],
                "shapes":[{
                  "requires_if":{
                    "when":"property(\"fixture_state\") == \"value_active\"",
                    "require":["fixture_owner"]
                  }
                }]
              },
              "type":"object",
              "required":["fixture_field"],
              "properties":{"fixture_field":{"type":"number","minimum":10}}
            }"#,
        )
        .unwrap();
        fs::write(
            rules.join("broken.toml"),
            "[[derive]]\nid = 'broken_rule'\nwhen = 'incoming_count(\"absent\") > 0'\nset = { field_bad = 'ready' }\n",
        )
        .unwrap();
        fs::write(
            rules.join("runtime.toml"),
            "[[derive]]\nid = 'measure_rule'\nwhen = 'property(\"field_measure\") + 1 > 2'\nset = { field_computed = 'ready' }\n",
        )
        .unwrap();

        let layouts = dir.path().join(".notes-app/layouts");
        fs::create_dir_all(&layouts).unwrap();
        fs::write(layouts.join("broken.json"), "{").unwrap();
        fs::write(
            layouts.join("main.json"),
            r#"{"format":2,"id":"main","root":{"tabs":[{"kind":"editor","name":""}]}}"#,
        )
        .unwrap();

        let (_index_dir, session, _events) = open(&dir);
        let problems = session.workspace_problems("2026-12-12").unwrap();
        let has = |code: &str, path: &str| {
            problems
                .iter()
                .any(|problem| problem.code == code && problem.path == path)
        };

        assert!(has("invalid_frontmatter", "broken.md"), "{problems:?}");
        assert!(
            has("layout_file_invalid", ".notes-app/layouts/broken.json"),
            "{problems:?}"
        );
        assert!(
            has("layout_panel_name_invalid", ".notes-app/layouts/main.json"),
            "{problems:?}"
        );
        assert!(has("shape_requires_if", "A.md"), "{problems:?}");
        assert!(
            has(
                "unsupported_schema_keyword_info",
                ".notes-app/schemas/fixture.schema.json"
            ),
            "{problems:?}"
        );
        assert!(
            has("rule_compile_error", ".notes-app/rules/broken.toml"),
            "{problems:?}"
        );
        assert!(
            problems.iter().any(|problem| {
                problem.code == "rule_runtime_failure"
                    && problem.path == ".notes-app/rules/runtime.toml"
                    && problem.severity == Some(crate::metadata::DiagnosticSeverity::Warning)
            }),
            "{problems:?}"
        );
    }

    #[test]
    fn structured_property_writes_refuse_unrepresentable_placements_without_touching_text() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        let source = "---\nfield_inline: value_a\n---\n# Alpha\nfield_frontmatter:: value_b\n";
        fs::write(dir.path().join("item.md"), source).unwrap();
        fs::write(
            dir.path().join(".notes-app/schemas/fixture.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{
                "field_inline":{"type":"string","x-notes":{"placement":"inline"}},
                "field_frontmatter":{"type":"string","x-notes":{"placement":"frontmatter"}}
              }
            }"#,
        )
        .unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let file = session.vault().read_note("item.md").unwrap();
        assert!(
            session
                .patch_property(
                    "item.md",
                    &file.revision,
                    PropertyTarget::File,
                    "field_inline",
                    PropertyPatch::Set(Value::String("value_c".into())),
                )
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("item.md")).unwrap(),
            source
        );

        let block = session.blocks("item.md").unwrap().blocks[0]
            .block
            .block_id
            .clone();
        assert!(
            session
                .patch_property(
                    "item.md",
                    &file.revision,
                    PropertyTarget::Block(block),
                    "field_frontmatter",
                    PropertyPatch::Set(Value::String("value_c".into())),
                )
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("item.md")).unwrap(),
            source
        );
    }

    #[test]
    fn layered_cloud_and_syncthing_roots_produce_a_vault_warning() {
        let cloud = tempfile::tempdir().unwrap();
        let vault = cloud.path().join("Vault");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(cloud.path().join(".stfolder")).unwrap();
        let warning = layered_sync_diagnostic(&vault, &[cloud.path().to_path_buf()])
            .expect("a layered sync root warning");
        assert_eq!(warning.kind, crate::vault::DiagnosticKind::LayeredSync);
        assert!(warning.message.contains("Eviction can be propagated"));
    }

    #[test]
    fn same_size_conflict_copies_are_reported_only_when_indexed_content_differs() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Note.md"), "abc").unwrap();
        fs::write(dir.path().join("Note-PC.md"), "xyz").unwrap();
        fs::write(dir.path().join("Same.md"), "abc").unwrap();
        fs::write(dir.path().join("Same-PC.md"), "abc").unwrap();
        let (_index, session, _events) = open(&dir);
        let flagged = session
            .diagnostics()
            .into_iter()
            .filter(|diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::ConflictCopy)
            .map(|diagnostic| diagnostic.path)
            .collect::<Vec<_>>();
        assert_eq!(flagged, ["Note-PC.md"]);
        let conflicts = session.workspace_conflicts().unwrap();
        let sync_copies = conflicts
            .into_iter()
            .filter_map(|conflict| match conflict {
                crate::metadata::WorkspaceConflict::SyncCopy { copy, .. } => Some(copy),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(sync_copies, ["Note-PC.md"]);
    }

    #[test]
    fn explicit_app_watch_paths_are_visible_but_other_hidden_paths_stay_ignored() {
        let root = tempfile::tempdir().unwrap();
        let allowed = [
            ".notes-app/schemas/a.json",
            ".notes-app/predicates.json",
            ".notes-app/tasks.json",
            ".notes-app/catalog/device/1.ndjson",
            ".notes-app/rules/a.toml",
            ".notes-app/views/a.json",
            ".notes-app/layouts/a.json",
            ".notes-app/keymap.json",
            ".notes-app/migrations/a.json",
            ".notes-app/contexts/a.json",
            ".notes-app/themes/a.json",
            ".notes-app/materializations/a.json",
            ".notes-app/yrs/a.log",
        ];
        for path in allowed {
            assert!(
                !is_hidden_below(root.path(), &root.path().join(path)),
                "{path} should be watched"
            );
        }
        for path in [
            ".notes-app/schemas/item.schema.json",
            ".notes-app/schemas",
            ".notes-app/rules/10-status.toml",
            ".notes-app/rules",
            ".notes-app/predicates.json",
        ] {
            assert!(
                is_rule_vocabulary_path(path),
                "{path} must refresh W3 rules"
            );
        }
        assert!(!is_rule_vocabulary_path(".notes-app/rules/.10-status.tmp"));
        assert!(!is_rule_vocabulary_path(".notes-app/schemas/item.json"));
        assert!(is_hidden_below(
            root.path(),
            &root.path().join(".notes-app/other/settings.json")
        ));
        assert!(is_hidden_below(
            root.path(),
            &root.path().join(".obsidian/app.json")
        ));
        assert!(is_hidden_below(
            root.path(),
            &root.path().join(".notes-app/views/.a.123.tmp")
        ));
    }

    #[test]
    fn an_external_layout_edit_notifies_the_open_session_for_reload() {
        let dir = tempfile::tempdir().unwrap();
        let layouts = dir.path().join(".notes-app/layouts");
        fs::create_dir_all(&layouts).unwrap();
        let path = layouts.join("Alpha.json");
        let write = |name: &str| {
            fs::write(
                &path,
                format!(
                    r#"{{"format":2,"id":"Alpha","name":"{name}","root":{{"tabs":[{{"id":"item","name":"item","kind":"list","source":{{"focus":true}},"follow_focus":true}}]}}}}"#
                ),
            )
            .unwrap();
        };
        write("Alpha");
        let (_index_dir, session, events) = open(&dir);
        session.watch().unwrap();
        write("Bravo");

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut notified = false;
        while Instant::now() < deadline {
            if let Ok(batch) = events.recv_timeout(Duration::from_millis(100))
                && batch
                    .iter()
                    .any(|event| matches!(event, VaultEvent::LayoutsChanged))
            {
                notified = true;
                break;
            }
        }
        assert!(
            notified,
            "the changed layout should request a registry reload"
        );
        assert_eq!(
            session.layouts().get("Alpha").unwrap().spec.name.as_deref(),
            Some("Bravo")
        );
    }

    #[test]
    fn an_external_keymap_edit_notifies_the_open_session_for_reload() {
        let dir = tempfile::tempdir().unwrap();
        let app_data = dir.path().join(".notes-app");
        fs::create_dir_all(&app_data).unwrap();
        let path = app_data.join("keymap.json");
        let write = |command: &str| {
            fs::write(
                &path,
                format!(r#"[{{"key":"Mod-p","command":"{command}"}}]"#),
            )
            .unwrap();
        };
        write("command-a");
        let (_index_dir, session, events) = open(&dir);
        assert_eq!(
            session.keymap().bindings[0].command.as_deref(),
            Some("command-a")
        );
        session.watch().unwrap();
        write("command-b");

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut notified = false;
        while Instant::now() < deadline {
            if let Ok(batch) = events.recv_timeout(Duration::from_millis(100))
                && batch
                    .iter()
                    .any(|event| matches!(event, VaultEvent::KeymapChanged))
            {
                notified = true;
                break;
            }
        }
        assert!(notified, "the changed keymap should request a reload");
        assert_eq!(
            session.keymap().bindings[0].command.as_deref(),
            Some("command-b")
        );
    }

    #[test]
    fn an_external_theme_binding_edit_notifies_the_open_session_for_reload() {
        let dir = tempfile::tempdir().unwrap();
        let themes = dir.path().join(".notes-app/themes");
        fs::create_dir_all(&themes).unwrap();
        let path = themes.join("bindings.json");
        let write = |theme: &str| {
            fs::write(&path, format!(r#"{{"default":"{theme}"}}"#)).unwrap();
        };
        write("Alpha");
        let (_index_dir, session, events) = open(&dir);
        session.watch().unwrap();
        write("Bravo");

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut notified = false;
        while Instant::now() < deadline {
            if let Ok(batch) = events.recv_timeout(Duration::from_millis(100))
                && batch
                    .iter()
                    .any(|event| matches!(event, VaultEvent::ThemesChanged))
            {
                notified = true;
                break;
            }
        }
        assert!(
            notified,
            "the changed theme binding should request a reload"
        );
    }

    #[test]
    fn an_external_theme_token_edit_notifies_the_open_session_for_reload() {
        let dir = tempfile::tempdir().unwrap();
        let themes = dir.path().join(".notes-app/themes");
        fs::create_dir_all(&themes).unwrap();
        let path = themes.join("Alpha.tokens.json");
        let write = |name: &str| {
            fs::write(
                &path,
                format!(r#"{{"id":"Alpha","name":"{name}","tokens":{{}}}}"#),
            )
            .unwrap();
        };
        write("Alpha");
        let (_index_dir, session, events) = open(&dir);
        session.watch().unwrap();
        write("Bravo");

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut notified = false;
        while Instant::now() < deadline {
            if let Ok(batch) = events.recv_timeout(Duration::from_millis(100))
                && batch
                    .iter()
                    .any(|event| matches!(event, VaultEvent::ThemesChanged))
            {
                notified = true;
                break;
            }
        }
        assert!(notified, "the changed theme tokens should request a reload");
    }

    #[test]
    fn writer_truncates_wal_after_an_idle_index_batch() {
        let dir = sample();
        let (index_dir, session, _rx) = open(&dir);
        let source = session.read_note_source("A note.md").unwrap();
        session
            .save_note("A note.md", "# A\nupdated", &source.revision)
            .unwrap();
        session.wait_for_index_barrier().unwrap();

        let _ = &index_dir;
        let database = session.store_dir().unwrap().join(INDEX_FILE);
        let wal = database.with_extension("sqlite-wal");
        assert_eq!(fs::metadata(wal).unwrap().len(), 0);
    }

    fn move_session(
        dir: &tempfile::TempDir,
    ) -> (
        tempfile::TempDir,
        VaultSession,
        crate::index::BlockRef,
        Revision,
        Revision,
    ) {
        fs::write(
            dir.path().join("Source.md"),
            "Before.\n\nMoved paragraph ^block-a\n",
        )
        .unwrap();
        fs::write(dir.path().join("Destination.md"), "Destination.\n").unwrap();
        let (index_dir, session, _rx) = open(dir);
        let vault = session.vault();
        let source_file = vault.read_note("Source.md").unwrap();
        let source_text = source_file.text().unwrap();
        let analysis = analyze(source_text);
        let fingerprints = block_fingerprints("Source.md", source_text, &analysis);
        let ordinal = analysis
            .blocks
            .iter()
            .position(|block| block.anchor.as_deref() == Some("block-a"))
            .unwrap();
        let block_id = session
            .shared
            .catalog
            .mint_identity(&fingerprints[ordinal])
            .unwrap();
        let destination_revision = vault.read_note("Destination.md").unwrap().revision;
        (
            index_dir,
            session,
            crate::index::BlockRef {
                note: "Source.md".into(),
                block_id,
            },
            source_file.revision,
            destination_revision,
        )
    }

    fn schema_file(root: &Path) -> PathBuf {
        let dir = root.join(".notes-app/schemas");
        fs::create_dir_all(&dir).unwrap();
        dir.join("fixture_schema.schema.json")
    }

    #[test]
    fn the_index_must_not_live_inside_the_vault() {
        let dir = sample();
        let inside = dir.path().join("cache").join("index");
        assert!(matches!(
            VaultSession::open(dir.path(), &inside, |_| {}),
            Err(Error::IndexInsideVault(_))
        ));
        // Refused before anything is created in the vault.
        assert!(!dir.path().join("cache").exists());
        assert!(!dir.path().join(".notes-app/vault.json").exists());
    }

    #[test]
    fn writable_index_and_draft_paths_are_derived_outside_the_vault() {
        let dir = sample();
        let (_index_dir, session, _events) = open(&dir);
        let store_dir = session.store_dir().expect("writable vault has a store");

        assert!(!store_dir.starts_with(dir.path()));
        assert!(!store_dir.join(INDEX_FILE).starts_with(dir.path()));
        assert!(!store_dir.join("drafts.sqlite").starts_with(dir.path()));
    }

    #[test]
    fn schema_adoption_checks_both_hashes_and_replaces_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = schema_file(dir.path());
        let active = br#"{"$id":"fixture_schema","title":"one"}"#;
        fs::write(&path, active).unwrap();
        let (index_dir, session, events) = open(&dir);
        let initial = session.schema_status().unwrap();
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].schema_id, "fixture_schema");
        assert_eq!(initial[0].state, crate::metadata::SchemaState::InSync);

        let changed = br#"{"$id":"fixture_schema","title":"two"}"#;
        fs::write(&path, changed).unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();
        assert!(events.try_iter().flatten().any(|event| {
            matches!(event, VaultEvent::SchemaStatusUpdated { statuses }
                if statuses.iter().any(|status| status.schema_id == "fixture_schema"))
        }));
        let indexed = session.schema_status().unwrap();
        let active_hash = indexed[0].active_hash.clone().unwrap();
        let working_hash = indexed[0].working_hash.clone().unwrap();
        assert_eq!(indexed[0].state, crate::metadata::SchemaState::InSync);

        let divergent = br#"{"$id":"fixture_schema","title":"local edit"}"#;
        fs::write(&path, divergent).unwrap();
        let status = session.schema_status().unwrap().remove(0);
        let divergent_hash = blake3::hash(divergent).to_hex().to_string();
        assert_eq!(status.state, crate::metadata::SchemaState::WorkingDiffers);
        assert_eq!(
            status.working_hash.as_deref(),
            Some(divergent_hash.as_str())
        );

        let outcome = session
            .schema_adopt_active("fixture_schema", Some(&active_hash), Some(&divergent_hash))
            .unwrap();
        assert!(matches!(
            outcome,
            crate::metadata::SchemaOutcome::Done { status }
                if status.state == crate::metadata::SchemaState::InSync
                    && status.working_hash.as_deref() == Some(working_hash.as_str())
        ));
        assert_eq!(fs::read(path).unwrap(), changed);

        let stale = session
            .schema_adopt_active("fixture_schema", Some(&active_hash), Some(&divergent_hash))
            .unwrap();
        assert!(matches!(
            stale,
            crate::metadata::SchemaOutcome::Stale { .. }
        ));
        assert_eq!(fs::read(schema_file(dir.path())).unwrap(), changed);
        drop(session);
        drop(index_dir);
    }

    #[test]
    fn unsupported_schema_keywords_are_reported_once_as_info_on_the_schema_file() {
        let dir = tempfile::tempdir().unwrap();
        let schema_dir = dir.path().join(".notes-app/schemas");
        fs::create_dir_all(&schema_dir).unwrap();
        let path = schema_dir.join("Alpha.schema.json");
        fs::write(
            &path,
            r##"{
              "$schema":"https://json-schema.org/draft/2020-12/schema",
              "$id":"Alpha",
              "$ref":"#/$defs/status",
              "$defs":{"status":{"type":"boolean"}},
              "allOf":[{"type":"number"}],
              "anyOf":[{"type":"string"}],
              "oneOf":[{"type":"boolean"}],
              "not":{"type":"number"},
              "additionalProperties":false,
              "patternProperties":{"^x":{"type":"number"}},
              "dependentRequired":{"status":["owner"]},
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{
                "status":{
                  "type":"string",
                  "$ref":"#/$defs/status",
                  "allOf":[{"type":"boolean"}],
                  "not":{"type":"number"},
                  "additionalProperties":false
                }
              }
            }"##,
        )
        .unwrap();
        fs::write(dir.path().join("Alpha.md"), "status:: Alpha\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);

        let status = session
            .schema_status()
            .unwrap()
            .into_iter()
            .find(|status| status.schema_id == "Alpha")
            .unwrap();
        assert_eq!(status.path, ".notes-app/schemas/Alpha.schema.json");
        assert_eq!(status.diagnostics.len(), 1, "{status:?}");
        assert_eq!(
            status.diagnostics[0].code,
            "unsupported_schema_keyword_info"
        );
        assert_eq!(
            status.diagnostics[0].message,
            "Unsupported JSON Schema keywords are ignored: $defs, $ref, additionalProperties, allOf, anyOf, dependentRequired, not, oneOf, patternProperties."
        );
        assert_eq!(
            status.diagnostics[0].severity,
            crate::metadata::SchemaSeverity::Info
        );

        let inspector = session
            .property_inspector("Alpha.md", None, None, "2026-12-07")
            .unwrap();
        assert_eq!(
            inspector
                .fields
                .iter()
                .find(|field| field.key == "status")
                .unwrap()
                .value_type,
            crate::metadata::PropertyType::Text
        );
        assert!(inspector.diagnostics.is_empty());
    }

    #[test]
    fn schema_const_limits_the_control_and_reports_without_blocking_save() {
        let dir = tempfile::tempdir().unwrap();
        let schema_dir = dir.path().join(".notes-app/schemas");
        fs::create_dir_all(&schema_dir).unwrap();
        fs::write(
            schema_dir.join("Alpha.schema.json"),
            r#"{
              "$id":"Alpha",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{"status":{"type":"string","const":"Alpha"}}
            }"#,
        )
        .unwrap();
        fs::write(dir.path().join("Alpha.md"), "status:: Alpha\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);

        let initial = session
            .property_inspector("Alpha.md", None, None, "2026-12-07")
            .unwrap();
        let field = initial
            .fields
            .iter()
            .find(|field| field.key == "status")
            .unwrap();
        assert_eq!(field.enum_values, [serde_json::json!("Alpha")]);

        let file = session.vault().read_note("Alpha.md").unwrap();
        assert!(matches!(
            session
                .save_note("Alpha.md", "status:: Bravo\n", &file.revision)
                .unwrap(),
            crate::note::SaveOutcome::Saved { .. }
        ));
        session.wait_for_index_barrier().unwrap();
        let updated = session
            .property_inspector("Alpha.md", None, None, "2026-12-07")
            .unwrap();
        assert!(updated.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "property_const" && diagnostic.key.as_deref() == Some("status")
        }));
    }

    #[test]
    fn keeping_working_schema_resolves_all_current_heads_and_rejects_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let path = schema_file(dir.path());
        let base = br#"{"$id":"fixture_schema","title":"base"}"#;
        fs::write(&path, base).unwrap();
        let (index_dir, session, _events) = open(&dir);
        let base_hash = blake3::hash(base).to_hex().to_string();
        let left = br#"{"$id":"fixture_schema","title":"left"}"#;
        let right = br#"{"$id":"fixture_schema","title":"right"}"#;
        session
            .shared
            .catalog
            .store_schema_version("fixture_schema", left, std::slice::from_ref(&base_hash))
            .unwrap();
        let other_local = tempfile::tempdir().unwrap();
        let other =
            Catalog::open(dir.path(), &other_local.path().join("catalog-device.json")).unwrap();
        other
            .store_schema_version("fixture_schema", right, std::slice::from_ref(&base_hash))
            .unwrap();
        let status = session.schema_status().unwrap().remove(0);
        assert_eq!(status.state, crate::metadata::SchemaState::Conflict);
        assert_eq!(status.heads.len(), 2);

        let resolution = session
            .schema_keep_working("fixture_schema", Some(&base_hash), &status.heads)
            .unwrap();
        assert!(matches!(
            resolution,
            crate::metadata::SchemaOutcome::Done { status }
                if status.state == crate::metadata::SchemaState::InSync
                    && status.working_hash.as_deref() == Some(base_hash.as_str())
        ));

        fs::write(dir.path().join(".notes-app/schemas/duplicate.json"), base).unwrap();
        let duplicate = session.schema_status().unwrap();
        assert!(duplicate.iter().any(|status| {
            status.schema_id == "fixture_schema"
                && status
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "duplicate_schema_id")
        }));
        let error = session
            .schema_keep_working("fixture_schema", Some(&base_hash), &status.heads)
            .unwrap_err();
        assert_eq!(error.code(), "duplicate_schema_id");
        drop(session);
        drop(index_dir);
    }

    #[test]
    fn app_saves_are_reported_as_saves_not_external_changes() {
        let dir = sample();
        let (_i, s, rx) = open(&dir);
        let base = s.vault().read_note("A note.md").unwrap().revision;
        assert!(matches!(
            s.save_note("A note.md", "# A\nsaved", &base).unwrap(),
            SaveOutcome::Saved { .. }
        ));
        let events = next(&rx);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, VaultEvent::NoteSaved { path, .. } if path == "A note.md")),
            "{events:?}"
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, VaultEvent::FileChanged { .. })),
            "{events:?}"
        );
        assert_eq!(s.search("saved", 10).unwrap()[0].path, "A note.md");
    }

    #[test]
    fn finished_move_reports_are_pruned_but_unfinished_ones_stay() {
        fn report(id: usize, finished: bool) -> BlockMoveReport {
            BlockMoveReport {
                move_id: format!("move-{id}"),
                state: crate::block_ops::BlockMoveState::Completed,
                source: "A.md".into(),
                destination: "B.md".into(),
                anchor: "x".into(),
                source_revision: None,
                destination_revision: None,
                rewritten_notes: Vec::new(),
                skipped_referrers: Vec::new(),
                pending_notes: Vec::new(),
                sweep_pending: !finished,
                sweep_error: None,
                catalog_pending: false,
                identity_error: None,
                written_hashes: Default::default(),
                sweep_written_hashes: Default::default(),
            }
        }
        let mut reports = HashMap::new();
        remember_move_report(&mut reports, report(0, false));
        for id in 1..=(FINISHED_REPORTS_KEPT * 2) {
            remember_move_report(&mut reports, report(id, true));
        }
        assert!(reports.contains_key("move-0"), "an unfinished move is kept");
        assert!(reports.contains_key(&format!("move-{}", FINISHED_REPORTS_KEPT * 2)));
        assert_eq!(reports.len(), FINISHED_REPORTS_KEPT + 1);
    }

    #[test]
    fn index_barrier_includes_referrers_the_watcher_has_reported() {
        let dir = sample();
        let (_i, session, source, source_revision, destination_revision) = move_session(&dir);
        fs::write(dir.path().join("Referrer.md"), "[[Source#^block-a]]\n").unwrap();
        session
            .shared
            .touched
            .lock()
            .unwrap()
            .insert("Referrer.md".into());
        session.enqueue(Job::Changed);

        let plan = session
            .plan_block_move(
                &source,
                BlockMoveDestination {
                    note: "Destination.md".into(),
                    position: crate::block_ops::BlockMovePosition::EndOfNote,
                },
                &source_revision,
                &destination_revision,
            )
            .unwrap();
        assert!(
            plan.summary
                .referrers
                .iter()
                .any(|referrer| referrer.note == "Referrer.md")
        );
    }

    #[test]
    fn commit_rejects_an_indexed_referrer_added_after_planning() {
        let dir = sample();
        let (_i, session, source, source_revision, destination_revision) = move_session(&dir);
        let plan = session
            .plan_block_move(
                &source,
                BlockMoveDestination {
                    note: "Destination.md".into(),
                    position: crate::block_ops::BlockMovePosition::EndOfNote,
                },
                &source_revision,
                &destination_revision,
            )
            .unwrap();
        fs::write(dir.path().join("Referrer.md"), "[[Source#^block-a]]\n").unwrap();
        session
            .shared
            .touched
            .lock()
            .unwrap()
            .insert("Referrer.md".into());
        session.enqueue(Job::Changed);
        session.wait_for_index_barrier().unwrap();

        let error = session.commit_block_move(plan).unwrap_err();
        assert_eq!(error.code(), "stale_plan");
        assert!(
            fs::read_to_string(dir.path().join("Source.md"))
                .unwrap()
                .contains("Moved paragraph")
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("Destination.md")).unwrap(),
            "Destination.\n"
        );
    }

    #[test]
    fn background_move_sweep_rewrites_a_referrer_racing_the_commit_barrier() {
        let dir = sample();
        let (_i, session, source, source_revision, destination_revision) = move_session(&dir);
        let plan = session
            .plan_block_move(
                &source,
                BlockMoveDestination {
                    note: "Destination.md".into(),
                    position: crate::block_ops::BlockMovePosition::EndOfNote,
                },
                &source_revision,
                &destination_revision,
            )
            .unwrap();
        let move_id = plan.summary.move_id.clone();
        fs::write(
            dir.path().join("LateReferrer.md"),
            "See [[Source#^block-a]].\n",
        )
        .unwrap();
        // Model a writer landing just after commit's index-set recheck. The commit's
        // per-note checks still protect every note named in the reviewed plan.
        let vault = session.vault();
        let report = crate::block_ops::commit_block_move(
            &vault,
            &session.shared.catalog,
            &session.shared.journal_dir,
            plan,
        )
        .unwrap();
        session.after_block_move(&report);
        assert_eq!(report.state, crate::block_ops::BlockMoveState::Completed);
        assert!(report.sweep_pending);

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if session
                .block_move_report(&move_id)
                .is_some_and(|report| !report.sweep_pending)
            {
                break;
            }
            assert!(Instant::now() < deadline, "background sweep did not finish");
            std::thread::sleep(Duration::from_millis(20));
        }
        let referrer = fs::read_to_string(dir.path().join("LateReferrer.md")).unwrap();
        assert!(referrer.contains("[[Destination#^block-a]]"));
    }

    #[test]
    fn catalog_failure_keeps_move_journal_until_startup_retry_and_sweep() {
        let dir = sample();
        let (index_dir, session, source, source_revision, destination_revision) =
            move_session(&dir);
        let plan = session
            .plan_block_move(
                &source,
                BlockMoveDestination {
                    note: "Destination.md".into(),
                    position: crate::block_ops::BlockMovePosition::EndOfNote,
                },
                &source_revision,
                &destination_revision,
            )
            .unwrap();
        let move_id = plan.summary.move_id.clone();
        session.shared.catalog.fail_next_append_for_test();
        let vault = session.vault();
        let first = crate::block_ops::commit_block_move(
            &vault,
            &session.shared.catalog,
            &session.shared.journal_dir,
            plan,
        )
        .unwrap();
        assert_eq!(first.state, crate::block_ops::BlockMoveState::Completed);
        assert!(first.catalog_pending);
        assert!(first.identity_error.is_none());
        assert!(first.sweep_pending);
        assert_eq!(
            session
                .incomplete_block_moves()
                .unwrap()
                .iter()
                .map(|move_| move_.move_id.as_str())
                .collect::<Vec<_>>(),
            [move_id.as_str()]
        );

        // A later failed retry is the first point where identity_error is reported.
        session.shared.catalog.fail_next_append_for_test();
        let reader = session.shared.reader.lock().unwrap();
        let retry = crate::block_ops::resume_block_move(
            &vault,
            &reader,
            &session.shared.catalog,
            &session.shared.journal_dir,
            &move_id,
        )
        .unwrap();
        assert_eq!(retry.state, crate::block_ops::BlockMoveState::Completed);
        assert!(retry.catalog_pending);
        assert!(retry.identity_error.is_some());
        drop(reader);
        drop(session);

        let (tx, _rx) = mpsc::channel();
        let reopened = VaultSession::open(dir.path(), index_dir.path(), move |events| {
            let _ = tx.send(events);
        })
        .unwrap();
        assert_eq!(reopened.recovered_block_moves.len(), 1);
        let startup_retry = &reopened.recovered_block_moves[0];
        assert_eq!(startup_retry.move_id, move_id);
        assert_eq!(
            startup_retry.state,
            crate::block_ops::BlockMoveState::Completed
        );
        assert!(!startup_retry.catalog_pending);
        assert!(startup_retry.identity_error.is_none());
        assert!(startup_retry.sweep_pending);

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let Some(report) = reopened.block_move_report(&move_id) else {
                panic!("startup recovery report disappeared");
            };
            if !report.catalog_pending && !report.sweep_pending {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "startup move sweep did not finish"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(reopened.incomplete_block_moves().unwrap().is_empty());
    }

    #[test]
    fn app_edits_keep_generated_ids_for_the_changed_block() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("A.md"), "# Heading\n\nbefore\n").unwrap();
        let (_index, session, _events) = open(&dir);
        let old_file = session.vault().read_note("A.md").unwrap();
        let old_source = old_file.text().unwrap();
        let old_analysis = crate::markdown::analyze(old_source);
        let old_fingerprints =
            crate::metadata::block_fingerprints("A.md", old_source, &old_analysis);
        let paragraph_ordinal = old_analysis
            .blocks
            .iter()
            .position(|block| block.kind == "paragraph")
            .unwrap();
        // Opening mints nothing; an edit aimed at the block (here: minting it) does.
        assert_eq!(
            session
                .shared
                .catalog
                .identity_for(&old_fingerprints[paragraph_ordinal])
                .unwrap(),
            None
        );
        let identity = session
            .shared
            .catalog
            .mint_identity(&old_fingerprints[paragraph_ordinal])
            .unwrap();

        let changed = "# Heading\n\nafter\n";
        assert!(matches!(
            session
                .save_note("A.md", changed, &old_file.revision)
                .unwrap(),
            SaveOutcome::Saved { .. }
        ));
        let new_analysis = crate::markdown::analyze(changed);
        let new_fingerprints = crate::metadata::block_fingerprints("A.md", changed, &new_analysis);
        assert_eq!(
            session
                .shared
                .catalog
                .identity_for(&new_fingerprints[paragraph_ordinal])
                .unwrap(),
            Some(identity)
        );
    }

    #[test]
    fn a_catalog_failure_after_a_save_is_reported_and_does_not_hide_the_save() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("A.md"), "# Heading\n\nbefore\n").unwrap();
        let (_index, session, events) = open(&dir);
        let old_file = session.vault().read_note("A.md").unwrap();
        let old_source = old_file.text().unwrap();
        let fingerprints = crate::metadata::block_fingerprints(
            "A.md",
            old_source,
            &crate::markdown::analyze(old_source),
        );
        let paragraph = fingerprints
            .iter()
            .position(|fingerprint| fingerprint.kind == "paragraph")
            .unwrap();
        session
            .shared
            .catalog
            .mint_identity(&fingerprints[paragraph])
            .unwrap();

        // A later event file goes missing (a sync gap): the minted ID is still known, but
        // local event creation pauses until the gap is repaired.
        for key in ["first", "second"] {
            session
                .shared
                .catalog
                .set_app_property("note", key, 1.into(), &[])
                .unwrap();
        }
        let device = session.shared.catalog.device_id();
        let last_sequence = session
            .shared
            .catalog
            .devices()
            .into_iter()
            .find(|device_state| device_state.device_id == device)
            .unwrap()
            .last_sequence;
        let gap = dir
            .path()
            .join(".notes-app/catalog")
            .join(&device)
            .join(format!("{:020}.json", last_sequence.saturating_sub(1)));
        assert!(gap.is_file());
        fs::remove_file(gap).unwrap();
        session.shared.catalog.refresh().unwrap();
        assert!(
            !session
                .shared
                .catalog
                .sync_state()
                .incomplete_devices
                .is_empty()
        );

        let outcome = session
            .save_note("A.md", "# Heading\n\nafter\n", &old_file.revision)
            .expect("the file was written, so the save must not fail");
        assert!(matches!(outcome, SaveOutcome::Saved { .. }));
        assert_eq!(
            fs::read_to_string(dir.path().join("A.md")).unwrap(),
            "# Heading\n\nafter\n"
        );
        let mut reported = false;
        while let Ok(batch) = events.recv_timeout(Duration::from_secs(2)) {
            reported |= batch.iter().any(|event| {
                matches!(event, VaultEvent::IndexFailed { message }
                    if message.contains("A.md was saved"))
            });
            if reported {
                break;
            }
        }
        assert!(reported, "the identity problem is reported as an event");
    }

    #[test]
    fn an_in_app_rename_the_walk_has_not_seen_yet_stays_in_app() {
        let dir = sample();
        fs::write(dir.path().join("Alpha.md"), "# Alpha\n").unwrap();
        let (_i, s, rx) = open(&dir);
        // The rename is recorded before a pass whose walk cannot see it yet.
        s.shared
            .pending_renames
            .lock()
            .unwrap()
            .push(("Alpha.md".into(), "Group/Alpha.md".into()));
        s.wait_for_index_barrier().unwrap();
        while rx.try_recv().is_ok() {}
        assert_eq!(
            s.shared.pending_renames.lock().unwrap().len(),
            1,
            "kept for the next pass"
        );
        // The file moves; the next pass reports the rename as the app's own.
        fs::create_dir_all(dir.path().join("Group")).unwrap();
        fs::rename(
            dir.path().join("Alpha.md"),
            dir.path().join("Group/Alpha.md"),
        )
        .unwrap();
        s.reconcile();
        let events = next(&rx);
        assert!(
            events.iter().any(
                |e| matches!(e, VaultEvent::FileRenamed { from, to, in_app: true }
                if from == "Alpha.md" && to == "Group/Alpha.md")
            ),
            "{events:?}"
        );
        assert!(s.shared.pending_renames.lock().unwrap().is_empty());
    }

    #[test]
    fn a_rename_is_reported_as_a_rename_even_when_its_links_were_rewritten() {
        let dir = sample();
        let source = "# A\nsee [[A note]]";
        fs::write(dir.path().join("A note.md"), source).unwrap();
        let (_i, s, rx) = open(&dir);
        let old_snapshot = crate::metadata::snapshot_block_identities("A note.md", source);
        let paragraph_ordinal = old_snapshot
            .fingerprints
            .iter()
            .position(|fingerprint| fingerprint.kind == "paragraph")
            .unwrap();
        let identity = s
            .shared
            .catalog
            .mint_identity(&old_snapshot.fingerprints[paragraph_ordinal])
            .unwrap();
        let r = s.rename("A note.md", "Moved/B note.md").unwrap();
        assert_eq!(r.rewritten, ["Moved/B note.md"]);
        let events = next(&rx);
        assert!(
            events.iter().any(
                |e| matches!(e, VaultEvent::FileRenamed { from, to, in_app: true }
                if from == "A note.md" && to == "Moved/B note.md")
            ),
            "{events:?}"
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, VaultEvent::FileRemoved { path } if path == "A note.md")),
            "{events:?}"
        );
        assert_eq!(s.search("note", 10).unwrap()[0].path, "Moved/B note.md");
        let moved = s.vault().read_note("Moved/B note.md").unwrap();
        let moved_source = moved.text().unwrap();
        let moved_snapshot =
            crate::metadata::snapshot_block_identities("Moved/B note.md", moved_source);
        assert_eq!(
            s.shared
                .catalog
                .identity_for(&moved_snapshot.fingerprints[paragraph_ordinal])
                .unwrap(),
            Some(identity)
        );
        s.undo_rename().unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("A note.md")).unwrap(),
            "# A\nsee [[A note]]"
        );
    }

    #[test]
    fn a_pass_after_an_edit_hashes_only_what_changed() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..200 {
            fs::write(dir.path().join(format!("n{i}.md")), format!("note {i}")).unwrap();
        }
        let (_i, s, rx) = open(&dir);
        assert_eq!(s.opened.hashed, 200, "opening checks everything");
        let base = s.vault().read_note("n7.md").unwrap().revision;
        s.save_note("n7.md", "note seven, edited", &base).unwrap();
        next(&rx);
        let r = s.shared.last_report.lock().unwrap().clone().unwrap();
        assert_eq!((r.hashed, r.changed.len()), (1, 1), "{r:?}");
        assert_eq!(r.unchanged, 199);
        // A full reconciliation still reads everything.
        s.reconcile();
        s.save_note(
            "n8.md",
            "x",
            &s.vault().read_note("n8.md").unwrap().revision,
        )
        .unwrap();
        next(&rx);
        assert_eq!(
            s.shared
                .last_report
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .hashed,
            200
        );
    }

    #[test]
    fn external_changes_are_detected_without_the_watcher() {
        let dir = sample();
        let (_i, s, rx) = open(&dir);
        let base = s.vault().read_note("A note.md").unwrap().revision;
        fs::write(dir.path().join("A note.md"), "edited elsewhere").unwrap();
        assert!(matches!(
            s.check_note("A note.md", &base).unwrap(),
            NoteState::Changed { .. }
        ));
        // A stale save is a conflict and writes nothing.
        assert!(matches!(
            s.save_note("A note.md", "mine", &base).unwrap(),
            SaveOutcome::Conflict { .. }
        ));
        assert_eq!(
            fs::read_to_string(dir.path().join("A note.md")).unwrap(),
            "edited elsewhere"
        );

        s.reconcile();
        let events = next(&rx);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, VaultEvent::FileChanged { path, .. } if path == "A note.md")),
            "{events:?}"
        );
        fs::remove_file(dir.path().join("A note.md")).unwrap();
        assert!(matches!(
            s.check_note("A note.md", &base).unwrap(),
            NoteState::Missing
        ));
    }

    #[test]
    fn queue_overflow_forces_full_reconciliation() {
        let dir = sample();
        let (_i, s, rx) = open(&dir);
        fs::write(dir.path().join("New.md"), "fresh").unwrap();
        let (full_jobs, _full_rx) = mpsc::sync_channel(1);
        enqueue(&full_jobs, &s.shared, Job::Changed);
        enqueue(&full_jobs, &s.shared, Job::Changed); // deterministic queue overflow
        s.reconcile();
        s.wait_for_index_barrier().unwrap();
        let mut saw_created = false;
        let mut saw_full = false;
        while let Ok(events) = rx.recv_timeout(Duration::from_millis(100)) {
            saw_created |= events
                .iter()
                .any(|e| matches!(e, VaultEvent::FileCreated { path } if path == "New.md"));
            saw_full |= events
                .iter()
                .any(|e| matches!(e, VaultEvent::IndexUpdated { full: true, .. }));
            if saw_created && saw_full {
                break;
            }
        }
        assert!(saw_created, "new path must be found after overflow");
        assert!(saw_full);
    }

    #[test]
    fn renames_and_fragments() {
        let dir = sample();
        fs::write(dir.path().join("Doc.md"), "# Top\n\nx ^blk\n").unwrap();
        let (_i, s, rx) = open(&dir);
        let t = s.resolve_link("Doc#^blk").unwrap().unwrap();
        assert_eq!(
            (t.path.as_str(), t.line, t.fragment_missing),
            ("Doc.md", Some(3), false)
        );
        assert!(
            s.resolve_link("Doc#^nope")
                .unwrap()
                .unwrap()
                .fragment_missing
        );

        fs::rename(dir.path().join("Doc.md"), dir.path().join("Group/Doc.md")).unwrap();
        s.reconcile();
        let events = next(&rx);
        assert!(events.iter().any(|e| matches!(e, VaultEvent::FileRenamed { from, to, in_app: false } if from == "Doc.md" && to == "Group/Doc.md")), "{events:?}");
        assert_eq!(
            s.resolve_link("Doc#^blk").unwrap().unwrap().path,
            "Group/Doc.md"
        );
    }

    #[test]
    fn block_identity_path_tracks_an_in_app_note_rename() {
        let dir = tempfile::tempdir().unwrap();
        let source = "# Alpha\n\nBlock content.\n";
        fs::write(dir.path().join("A.md"), source).unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let analysis = crate::markdown::analyze(source);
        let fingerprints = crate::metadata::block_fingerprints("A.md", source, &analysis);
        let paragraph_ordinal = fingerprints
            .iter()
            .position(|fingerprint| fingerprint.kind == "paragraph")
            .unwrap();
        let block_id = session
            .shared
            .catalog
            .mint_identity(&fingerprints[paragraph_ordinal])
            .unwrap();
        session.wait_for_index_barrier().unwrap();

        assert_eq!(
            session.block_identity_path(&block_id).unwrap().as_deref(),
            Some("A.md")
        );
        session.rename("A.md", "Moved/B.md").unwrap();
        session.wait_for_index_barrier().unwrap();
        assert_eq!(
            session.block_identity_path(&block_id).unwrap().as_deref(),
            Some("Moved/B.md")
        );
        fs::remove_file(dir.path().join("Moved/B.md")).unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();
        assert_eq!(session.block_identity_path(&block_id).unwrap(), None);
    }

    #[test]
    fn live_query_emits_row_removal_after_index_publication_and_unsubscribes() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            dir.path()
                .join(".notes-app/schemas/fixture_schema.schema.json"),
            r#"{
              "$id": "fixture_schema",
              "x-notes": {"match": [{"property":"fixture_class","equals":"fixture_value"}]},
              "properties": {
                "fixture_state": {"type": "string"},
                "fixture_computed": {"type": "number", "x-notes": {"formula": "1 + 1"}}
              }
            }"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("Record.md"),
            "---\nfixture_class: fixture_value\nfixture_state: value_a\n---\nA generic note.\n",
        )
        .unwrap();
        let (_index_dir, session, events) = open(&dir);
        let subscription = session
            .query_subscribe(QueryRequest {
                scope: crate::query::QueryScope::Notes,
                filters: vec![crate::query::QueryFilter {
                    property: "fixture_state".into(),
                    operator: crate::query::QueryOperator::Equal,
                    value: Some(serde_json::Value::String("value_a".into())),
                }],
                formula_ids: vec!["fixture_computed".into()],
                cursor: None,
                page_size: 20,
                today: "2026-12-07".into(),
                note: None,
            })
            .unwrap();
        assert_eq!(subscription.initial.rows.len(), 1);
        assert_eq!(subscription.initial.rows[0].entity_id, "Record.md");
        assert!(subscription.initial.rows[0].rules.is_none());
        assert_eq!(
            subscription.initial.rows[0].formulas["fixture_computed"].value,
            crate::formula::FormulaValue::Number(2.0)
        );

        let base = session.vault().read_note("Record.md").unwrap().revision;
        assert!(matches!(
            session
                .save_note(
                    "Record.md",
                    "---\nfixture_class: fixture_value\nfixture_state: value_b\n---\nA generic note.\n",
                    &base
                )
                .unwrap(),
            SaveOutcome::Saved { .. }
        ));
        session.wait_for_index_barrier().unwrap();

        let mut refreshing_row = None;
        let delta = loop {
            let batch = events
                .recv_timeout(Duration::from_secs(5))
                .expect("query delta after publication");
            if let Some(delta) = batch.into_iter().find_map(|event| match event {
                VaultEvent::QueryUpdated { delta }
                    if delta.subscription_id == subscription.subscription_id =>
                {
                    Some(delta)
                }
                _ => None,
            }) {
                if let Some(row) = delta.refreshing.first() {
                    refreshing_row = Some(row.clone());
                }
                if !delta.removed.is_empty() {
                    break delta;
                }
            }
        };
        let refreshing_row = refreshing_row.expect("refreshing query row before final delta");
        assert_eq!(refreshing_row.entity_id, "Record.md");
        assert_eq!(
            refreshing_row.formulas["fixture_computed"].value,
            crate::formula::FormulaValue::Null
        );
        assert!(
            refreshing_row.formulas["fixture_computed"]
                .diagnostics
                .iter()
                .any(|diagnostic| {
                    diagnostic.code == "index_building"
                        && diagnostic.severity == crate::formula::FormulaSeverity::Info
                })
        );
        assert_eq!(delta.removed, ["Record.md"]);
        assert!(delta.added.is_empty());
        assert!(delta.changed.is_empty());
        assert_eq!(delta.refreshed, ["Record.md"]);
        assert!(session.query_unsubscribe(&subscription.subscription_id));
        assert!(!session.query_unsubscribe(&subscription.subscription_id));
    }

    #[test]
    fn live_query_rows_carry_typed_rule_styles_and_turn_over_at_local_midnight() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
        fs::write(
            dir.path().join(".notes-app/rules/10-due.toml"),
            "[[style]]\nid = \"overdue\"\nwhen = 'property(\"fixture_due\") < today()'\ntarget = \"card\"\nset = { badge_text = \"overdue\" }\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("Record.md"),
            "---\nfixture_due: 2026-12-11\n---\nA generic note.\n",
        )
        .unwrap();
        let (_index_dir, session, events) = open(&dir);
        let request = |today: &str| QueryRequest {
            scope: crate::query::QueryScope::Notes,
            filters: Vec::new(),
            formula_ids: Vec::new(),
            cursor: None,
            page_size: 20,
            today: today.into(),
            note: None,
        };
        let following = session.query_subscribe(request("2026-12-11")).unwrap();
        let pinned = session.query_subscribe(request("2026-12-01")).unwrap();
        let row = &following.initial.rows[0];
        assert_eq!(row.entity_id, "Record.md");
        let rules = row
            .rules
            .as_ref()
            .expect("rules evaluated when the vault declares them");
        assert!(rules.styles.is_empty(), "{rules:?}");
        assert!(rules.diagnostics.is_empty(), "{rules:?}");

        refresh_query_day(&session.shared, "2026-12-11", "2026-12-12");
        let delta = loop {
            let batch = events
                .recv_timeout(Duration::from_secs(5))
                .expect("query delta after the date turned over");
            if let Some(delta) = batch.into_iter().find_map(|event| match event {
                VaultEvent::QueryUpdated { delta } => Some(delta),
                _ => None,
            }) {
                break delta;
            }
        };
        assert_eq!(delta.subscription_id, following.subscription_id);
        assert_eq!(delta.changed.len(), 1);
        let style = delta.changed[0]
            .rules
            .as_ref()
            .unwrap()
            .for_target(crate::rules::RuleTarget::Card)
            .unwrap();
        assert_eq!(style.badge_text.as_deref(), Some("overdue"));
        {
            let subscriptions = session.shared.query_subscriptions.lock().unwrap();
            assert_eq!(
                subscriptions[&following.subscription_id].request.today,
                "2026-12-12"
            );
            assert_eq!(
                subscriptions[&pinned.subscription_id].request.today,
                "2026-12-01"
            );
        }

        // Editing the rules file reaches live rows on the next pass, with no note change.
        fs::write(
            dir.path().join(".notes-app/rules/10-due.toml"),
            "[[style]]\nid = \"overdue\"\nwhen = 'property(\"fixture_due\") < today()'\ntarget = \"card\"\nset = { badge_text = \"late\" }\n",
        )
        .unwrap();
        session.reconcile();
        let delta = loop {
            let batch = events
                .recv_timeout(Duration::from_secs(5))
                .expect("query delta after the rules file changed");
            if let Some(delta) = batch.into_iter().find_map(|event| match event {
                VaultEvent::QueryUpdated { delta }
                    if delta.subscription_id == following.subscription_id
                        && !delta.changed.is_empty() =>
                {
                    Some(delta)
                }
                _ => None,
            }) {
                break delta;
            }
        };
        assert_eq!(
            delta.changed[0]
                .rules
                .as_ref()
                .unwrap()
                .for_target(crate::rules::RuleTarget::Card)
                .unwrap()
                .badge_text
                .as_deref(),
            Some("late")
        );
    }

    #[test]
    fn live_style_rows_report_unknown_properties_instead_of_treating_them_as_null() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            dir.path().join(".notes-app/schemas/item.schema.json"),
            r#"{
              "$id": "item",
              "x-notes": {"match": [{"property":"group","equals":"Alpha"}]},
              "properties": {"optional": {"type":"string"}}
            }"#,
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/rules/10-status.toml"),
            concat!(
                "[[style]]\nid = \"unknown\"\nwhen = 'property(\"statuz\") == \"Alpha\"'\ntarget = \"note\"\nset = { accent = \"red\" }\n\n",
                "[[style]]\nid = \"optional\"\nwhen = 'property(\"optional\") == \"Alpha\"'\ntarget = \"note\"\nset = { accent = \"blue\" }\n",
            ),
        )
        .unwrap();
        fs::write(
            dir.path().join("item.md"),
            "---\ngroup: Alpha\nstatus: Alpha\n---\nentry\n",
        )
        .unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let row = session
            .query_subscribe(QueryRequest {
                scope: crate::query::QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: Vec::new(),
                cursor: None,
                page_size: 10,
                today: "2026-12-11".into(),
                note: Some("item.md".into()),
            })
            .unwrap()
            .initial
            .rows
            .remove(0);
        let evaluation = row.rules.unwrap();
        assert!(evaluation.styles.is_empty());
        assert_eq!(evaluation.diagnostics.len(), 1);
        assert_eq!(evaluation.diagnostics[0].code, "rule_evaluation_failed");
        assert!(evaluation.diagnostics[0].message.contains("statuz"));
        let file_diagnostics = session
            .diagnostics()
            .into_iter()
            .filter(|diagnostic| {
                diagnostic.kind == crate::vault::DiagnosticKind::RuleCompileError
                    && diagnostic.path == ".notes-app/rules/10-status.toml"
            })
            .collect::<Vec<_>>();
        assert_eq!(file_diagnostics.len(), 1);
        assert!(file_diagnostics[0].message.contains("statuz"));
    }

    #[test]
    fn visual_styles_revalidate_when_another_note_adds_a_known_property_key() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            dir.path().join(".notes-app/schemas/item.schema.json"),
            r#"{
              "$id":"item",
              "x-notes":{"match":[{"folder":"**"}]},
              "type":"object",
              "properties":{"status":{"type":"string"}}
            }"#,
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/rules/10-status.toml"),
            "[[style]]\nid = 'optional-owner'\nwhen = 'property(\"owner\") == \"Alpha\"'\ntarget = \"note\"\nset = { accent = \"blue\" }\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("item.md"),
            "---\nstatus: Alpha\n---\nitem\n",
        )
        .unwrap();

        let (_index_dir, session, events) = open(&dir);
        let request = QueryRequest {
            scope: crate::query::QueryScope::Notes,
            filters: Vec::new(),
            formula_ids: Vec::new(),
            cursor: None,
            page_size: 10,
            today: "2026-12-11".into(),
            note: Some("item.md".into()),
        };
        let subscription = session.query_subscribe(request).unwrap();
        let initial = &subscription.initial.rows[0];
        assert_eq!(initial.rules.as_ref().unwrap().diagnostics.len(), 1);
        assert!(
            initial.rules.as_ref().unwrap().diagnostics[0]
                .message
                .contains("owner")
        );
        assert!(session.diagnostics().iter().any(|diagnostic| {
            diagnostic.path == ".notes-app/rules/10-status.toml"
                && diagnostic.message.contains("owner")
        }));

        fs::write(
            dir.path().join("entry.md"),
            "---\nowner: Alpha\n---\nentry\n",
        )
        .unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();

        let changed = loop {
            let batch = events
                .recv_timeout(Duration::from_secs(5))
                .expect("query delta after indexing the newly known key");
            if let Some(row) = batch.into_iter().find_map(|event| match event {
                VaultEvent::QueryUpdated { delta }
                    if delta.subscription_id == subscription.subscription_id =>
                {
                    delta.changed.into_iter().find(|row| row.note == "item.md")
                }
                _ => None,
            }) {
                break row;
            }
        };
        assert!(changed.rules.as_ref().unwrap().diagnostics.is_empty());
        assert!(changed.rules.as_ref().unwrap().styles.is_empty());
        assert!(!session.diagnostics().iter().any(|diagnostic| {
            diagnostic.path == ".notes-app/rules/10-status.toml"
                && diagnostic
                    .message
                    .contains("unknown property key(s): owner")
        }));
        assert!(session.query_unsubscribe(&subscription.subscription_id));
    }

    #[test]
    fn visual_styles_revalidate_when_a_schema_declares_a_known_property_key() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        let schema_path = dir.path().join(".notes-app/schemas/item.schema.json");
        fs::write(
            &schema_path,
            r#"{
              "$id":"item",
              "x-notes":{"match":[{"folder":"**"}]},
              "type":"object",
              "properties":{"status":{"type":"string"}}
            }"#,
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/rules/10-status.toml"),
            "[[style]]\nid = 'optional-owner'\nwhen = 'property(\"owner\") == \"Alpha\"'\ntarget = \"note\"\nset = { accent = \"blue\" }\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("item.md"),
            "---\nstatus: Alpha\n---\nitem\n",
        )
        .unwrap();

        let (_index_dir, session, events) = open(&dir);
        let subscription = session
            .query_subscribe(QueryRequest {
                scope: crate::query::QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: Vec::new(),
                cursor: None,
                page_size: 10,
                today: "2026-12-11".into(),
                note: Some("item.md".into()),
            })
            .unwrap();
        assert_eq!(
            subscription.initial.rows[0]
                .rules
                .as_ref()
                .unwrap()
                .diagnostics
                .len(),
            1
        );

        fs::write(
            &schema_path,
            r#"{
              "$id":"item",
              "x-notes":{"match":[{"folder":"**"}]},
              "type":"object",
              "properties":{"status":{"type":"string"},"owner":{"type":"string"}}
            }"#,
        )
        .unwrap();
        session.reconcile();
        session.wait_for_index_barrier().unwrap();

        let changed = loop {
            let batch = events
                .recv_timeout(Duration::from_secs(5))
                .expect("query delta after the schema declared the key");
            if let Some(row) = batch.into_iter().find_map(|event| match event {
                VaultEvent::QueryUpdated { delta }
                    if delta.subscription_id == subscription.subscription_id =>
                {
                    delta.changed.into_iter().find(|row| row.note == "item.md")
                }
                _ => None,
            }) {
                break row;
            }
        };
        assert!(changed.rules.as_ref().unwrap().diagnostics.is_empty());
        assert!(changed.rules.as_ref().unwrap().styles.is_empty());
        assert!(session.query_unsubscribe(&subscription.subscription_id));
    }

    #[test]
    fn derivation_unknown_properties_are_reported_on_the_rule_and_affected_note() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
        fs::write(
            dir.path().join(".notes-app/rules/10-status.toml"),
            "[[derive]]\nid = 'owner-rule'\nwhen = 'property(\"missing\") == \"Alpha\"'\nset = { owner = \"Bravo\" }\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("item.md"),
            "---\nstatus: Alpha\n---\nitem\n",
        )
        .unwrap();

        let (_index_dir, session, _events) = open(&dir);
        let row = session
            .query_subscribe(QueryRequest {
                scope: crate::query::QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: Vec::new(),
                cursor: None,
                page_size: 10,
                today: "2026-12-11".into(),
                note: Some("item.md".into()),
            })
            .unwrap()
            .initial
            .rows
            .remove(0);
        let owner = row
            .properties
            .iter()
            .find(|property| property.key == "owner")
            .unwrap();
        assert!(owner.value.is_none());
        assert_eq!(owner.diagnostics.len(), 1);
        assert_eq!(
            owner.diagnostics[0].severity,
            Some(crate::metadata::DiagnosticSeverity::Warning)
        );
        assert!(owner.diagnostics[0].message.contains("missing"));

        let file_diagnostics = session
            .diagnostics()
            .into_iter()
            .filter(|diagnostic| {
                diagnostic.path == ".notes-app/rules/10-status.toml"
                    && diagnostic.kind == crate::vault::DiagnosticKind::RuleCompileError
            })
            .collect::<Vec<_>>();
        assert_eq!(file_diagnostics.len(), 1);
        assert!(
            file_diagnostics[0]
                .message
                .contains("unknown property key(s): missing")
        );
    }

    #[test]
    fn a_note_limited_block_query_returns_only_that_notes_blocks_with_rule_styles() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
        fs::write(
            dir.path().join(".notes-app/rules/10-all.toml"),
            "[[style]]\nid = \"every\"\nwhen = '1 == 1'\ntarget = \"block\"\nset = { badge_text = \"seen\" }\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("Alpha.md"),
            "First block.\n\nSecond block.\n",
        )
        .unwrap();
        fs::write(dir.path().join("Bravo.md"), "Other block.\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let request = |scope, note: Option<&str>| QueryRequest {
            scope,
            filters: Vec::new(),
            formula_ids: Vec::new(),
            cursor: None,
            page_size: 100,
            today: "2026-12-11".into(),
            note: note.map(str::to_string),
        };
        let blocks = session
            .query_subscribe(request(crate::query::QueryScope::Blocks, Some("Alpha.md")))
            .unwrap()
            .initial
            .rows;
        assert!(!blocks.is_empty());
        assert!(
            blocks.iter().all(|row| row.note == "Alpha.md"),
            "{blocks:?}"
        );
        assert!(blocks.iter().all(|row| {
            row.rules.as_ref().is_some_and(|rules| {
                rules
                    .for_target(crate::rules::RuleTarget::Block)
                    .and_then(|style| style.badge_text.as_deref())
                    == Some("seen")
            })
        }));
        let notes = session
            .query(&request(crate::query::QueryScope::Notes, Some("Bravo.md")))
            .unwrap()
            .rows;
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].note, "Bravo.md");
        let all = session
            .query(&request(crate::query::QueryScope::Notes, None))
            .unwrap()
            .rows;
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn note_block_subscriptions_cover_every_page_and_keep_the_last_page_live() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
        fs::write(
            dir.path().join(".notes-app/rules/10-all.toml"),
            "[[style]]\nid = \"every\"\nwhen = '1 == 1'\ntarget = \"block\"\nset = { badge_text = \"yes\" }\n",
        )
        .unwrap();
        let body = "entry\n\n".repeat(1001);
        fs::write(dir.path().join("item.md"), &body).unwrap();
        let (_index_dir, session, events) = open(&dir);
        let request = QueryRequest {
            scope: crate::query::QueryScope::Blocks,
            filters: Vec::new(),
            formula_ids: Vec::new(),
            cursor: None,
            page_size: 1000,
            today: "2026-12-11".into(),
            note: Some("item.md".into()),
        };
        let subscription = session.query_subscribe(request).unwrap();
        assert_eq!(subscription.initial.rows.len(), 1001);
        assert_eq!(subscription.initial.next_cursor, None);
        assert!(subscription.initial.rows.iter().all(|row| {
            row.rules.as_ref().is_some_and(|rules| {
                rules
                    .for_target(crate::rules::RuleTarget::Block)
                    .and_then(|style| style.badge_text.as_deref())
                    == Some("yes")
            })
        }));

        let revision = session.vault().read_note("item.md").unwrap().revision;
        session
            .save_note("item.md", &format!("{body}entry\n\n"), &revision)
            .unwrap();
        session.wait_for_index_barrier().unwrap();
        let delta = loop {
            let batch = events
                .recv_timeout(Duration::from_secs(60))
                .expect("query delta for the appended block");
            if let Some(delta) = batch.into_iter().find_map(|event| match event {
                VaultEvent::QueryUpdated { delta }
                    if delta.subscription_id == subscription.subscription_id
                        && !delta.added.is_empty() =>
                {
                    Some(delta)
                }
                _ => None,
            }) {
                break delta;
            }
        };
        assert_eq!(delta.added.len(), 1);
        assert_eq!(delta.added[0].note, "item.md");
        assert_eq!(
            delta.added[0]
                .rules
                .as_ref()
                .unwrap()
                .for_target(crate::rules::RuleTarget::Block)
                .and_then(|style| style.badge_text.as_deref()),
            Some("yes")
        );
        assert!(session.query_unsubscribe(&subscription.subscription_id));
    }

    #[test]
    fn a_moved_vault_reuses_its_index_and_stores() {
        let parent = tempfile::tempdir().unwrap();
        let before = parent.path().join("Alpha");
        fs::create_dir(&before).unwrap();
        fs::write(before.join("entry.md"), "# Entry\n").unwrap();
        let index = tempfile::tempdir().unwrap();
        let first = VaultSession::open(&before, index.path(), |_| {}).unwrap();
        let key = first.vault_key().to_string();
        let file = first.store_dir().unwrap().to_path_buf();
        assert!(before.join(".notes-app/vault.json").is_file());
        drop(first);

        let after = parent.path().join("Beta");
        fs::rename(&before, &after).unwrap();
        let moved = VaultSession::open(&after, index.path(), |_| {}).unwrap();
        assert_eq!(moved.vault_key(), key);
        assert_eq!(moved.store_dir().unwrap(), file);
        assert!(moved.opened.rebuilt.is_none());
        assert!(moved.opened.added.is_empty(), "{:?}", moved.opened.added);
    }

    #[test]
    fn a_copied_vault_is_refused_until_the_person_answers() {
        let parent = tempfile::tempdir().unwrap();
        let first = parent.path().join("Alpha");
        fs::create_dir(&first).unwrap();
        let index = tempfile::tempdir().unwrap();
        let original = VaultSession::open(&first, index.path(), |_| {}).unwrap();
        let key = original.vault_key().to_string();
        drop(original);
        let second = parent.path().join("Alpha copy");
        fs::create_dir_all(second.join(".notes-app")).unwrap();
        fs::copy(
            first.join(".notes-app/vault.json"),
            second.join(".notes-app/vault.json"),
        )
        .unwrap();

        let asked = VaultSession::open(&second, index.path(), |_| {})
            .err()
            .unwrap();
        assert_eq!(asked.code(), "duplicate_vault_id");
        let storage = SessionStorage {
            data_dir: index.path().to_path_buf(),
            duplicate: Some(crate::identity::DuplicateChoice::Copy),
            ..SessionStorage::default()
        };
        let copy = VaultSession::open_with(&second, &storage, |_| {}).unwrap();
        assert_ne!(copy.vault_key(), key);
    }

    #[test]
    fn sync_settings_reload_when_the_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("A.md"), "a\n").unwrap();
        let (index_dir, session, _events) = open(&dir);
        session.watch().unwrap();
        let invalid = |session: &VaultSession| {
            session
                .diagnostics()
                .iter()
                .any(|d| d.kind == crate::vault::DiagnosticKind::InvalidSyncSettings)
        };
        assert!(!invalid(&session));
        fs::write(index_dir.path().join("sync.json"), "{ not json").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !invalid(&session) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(invalid(&session), "a malformed sync.json is reported");
        fs::write(index_dir.path().join("sync.json"), "{}").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while invalid(&session) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!invalid(&session), "a fixed sync.json clears the warning");
    }

    fn tree_snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    out.insert(path.clone(), Vec::new());
                    stack.push(path);
                } else {
                    out.insert(path.clone(), fs::read(&path).unwrap());
                }
            }
        }
        out
    }

    #[test]
    fn live_documents_follow_editor_batches_and_refuse_stale_feeds() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "# Alpha\r\n\r\n- item ^a1\r\n").unwrap();
        let data = tempfile::tempdir().unwrap();
        let before = tree_snapshot(dir.path());
        let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
        let parse = session
            .live_open("vault:Alpha.md", "Alpha.md", None, 1)
            .unwrap();
        assert_eq!(parse.revision, 1);
        let anchored = |parse: &crate::live::LiveParse| {
            parse
                .blocks
                .iter()
                .find(|b| b.anchor.as_deref() == Some("a1"))
                .map(|b| (b.from, b.to))
        };
        assert_eq!(anchored(&parse), Some((9, 19)));
        let edit = crate::source_offset::SourceEdit {
            from: 8,
            to: 8,
            insert: "Intro\n\n".into(),
        };
        let parse = session
            .live_edit("vault:Alpha.md", 2, &[vec![edit.clone()]])
            .unwrap();
        assert_eq!((parse.revision, anchored(&parse)), (2, Some((16, 26))));
        assert_eq!(
            session
                .live_edit("vault:Alpha.md", 2, &[vec![edit]])
                .unwrap_err()
                .code(),
            "live_stale"
        );
        // A restored draft starts from its own text.
        let parse = session
            .live_open("vault:Alpha.md", "Alpha.md", Some("Draft ^d1\n"), 3)
            .unwrap();
        assert_eq!(parse.blocks[0].anchor.as_deref(), Some("d1"));
        session.live_close("vault:Alpha.md");
        assert_eq!(
            session.live_parse("vault:Alpha.md").unwrap_err().code(),
            "live"
        );
        drop(session);
        // The live parse never writes to the note.
        let after = tree_snapshot(dir.path());
        assert_eq!(
            after.get(&dir.path().join("Alpha.md")),
            before.get(&dir.path().join("Alpha.md"))
        );
    }

    #[test]
    fn live_block_identity_ordinal_tracks_crlf_bom_and_unicode_edits() {
        let dir = tempfile::tempdir().unwrap();
        let source = "\u{feff}# topic\r\n\r\nFirst entry.\r\n\r\nTarget é😀.\r\n";
        fs::write(dir.path().join("entry.md"), source).unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let analysis = crate::markdown::analyze(source);
        let fingerprints = crate::metadata::block_fingerprints("entry.md", source, &analysis);
        let target_ordinal = analysis
            .blocks
            .iter()
            .position(|block| {
                let start = block.byte_start as usize;
                let end = block.byte_end as usize;
                source
                    .get(start..end)
                    .is_some_and(|text| text.contains("Target"))
            })
            .unwrap();
        let block_id = session
            .shared
            .catalog
            .mint_identity(&fingerprints[target_ordinal])
            .unwrap();
        session.wait_for_index_barrier().unwrap();

        let key = "vault:entry.md";
        session.live_open(key, "entry.md", None, 1).unwrap();
        assert_eq!(
            session
                .live_block_ordinal(key, "entry.md", &block_id)
                .unwrap(),
            (1, Some(target_ordinal as u32))
        );

        session
            .live_edit(
                key,
                2,
                &[vec![crate::source_offset::SourceEdit {
                    from: 0,
                    to: 0,
                    insert: "Added.\n\n".into(),
                }]],
            )
            .unwrap();
        assert_eq!(
            session
                .live_block_ordinal(key, "entry.md", &block_id)
                .unwrap(),
            (2, Some(target_ordinal as u32 + 1))
        );

        let current_text = format!(
            "Added.\n\n{}",
            source
                .trim_start_matches('\u{feff}')
                .replace("\r\n", "\n")
                .replace('\r', "\n")
        );
        let without_target = "Added.\n\n# topic\n\nFirst entry.\n";
        let editor_len = current_text.encode_utf16().count() as u32;
        session
            .live_edit(
                key,
                3,
                &[vec![crate::source_offset::SourceEdit {
                    from: 0,
                    to: editor_len,
                    insert: without_target.into(),
                }]],
            )
            .unwrap();
        assert_eq!(
            session
                .live_block_ordinal(key, "entry.md", &block_id)
                .unwrap(),
            (3, None)
        );
        assert_eq!(
            session.live_edit(key, 3, &[]).unwrap_err().code(),
            "live_stale"
        );
    }

    #[test]
    fn live_block_identity_ordinal_survives_an_edit_to_the_unanchored_block() {
        let dir = tempfile::tempdir().unwrap();
        let source = "# topic\n\nTarget entry.\n";
        fs::write(dir.path().join("entry.md"), source).unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let analysis = crate::markdown::analyze(source);
        let fingerprints = crate::metadata::block_fingerprints("entry.md", source, &analysis);
        let target_ordinal = analysis
            .blocks
            .iter()
            .position(|block| {
                let start = block.byte_start as usize;
                let end = block.byte_end as usize;
                source
                    .get(start..end)
                    .is_some_and(|text| text.contains("Target entry"))
            })
            .unwrap();
        let block_id = session
            .shared
            .catalog
            .mint_identity(&fingerprints[target_ordinal])
            .unwrap();
        session.wait_for_index_barrier().unwrap();

        let key = "vault:entry.md";
        session.live_open(key, "entry.md", None, 1).unwrap();
        assert_eq!(
            session
                .live_block_ordinal(key, "entry.md", &block_id)
                .unwrap(),
            (1, Some(target_ordinal as u32))
        );

        let from = source.find("Target entry.").unwrap() as u32;
        let to = from + "Target entry.".encode_utf16().count() as u32;
        session
            .live_edit(
                key,
                2,
                &[vec![crate::source_offset::SourceEdit {
                    from,
                    to,
                    insert: "Updated entry.".into(),
                }]],
            )
            .unwrap();

        assert_eq!(
            session
                .live_block_ordinal(key, "entry.md", &block_id)
                .unwrap(),
            (2, Some(target_ordinal as u32))
        );
    }

    #[test]
    fn live_block_identity_ordinal_survives_a_new_block_inserted_at_its_start() {
        let dir = tempfile::tempdir().unwrap();
        let source = "# topic\n\nTarget entry.\n";
        fs::write(dir.path().join("entry.md"), source).unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let analysis = crate::markdown::analyze(source);
        let fingerprints = crate::metadata::block_fingerprints("entry.md", source, &analysis);
        let target_ordinal = analysis
            .blocks
            .iter()
            .position(|block| {
                let start = block.byte_start as usize;
                let end = block.byte_end as usize;
                source
                    .get(start..end)
                    .is_some_and(|text| text.contains("Target entry"))
            })
            .unwrap();
        let block_id = session
            .shared
            .catalog
            .mint_identity(&fingerprints[target_ordinal])
            .unwrap();
        session.wait_for_index_barrier().unwrap();

        let key = "vault:entry.md";
        session.live_open(key, "entry.md", None, 1).unwrap();
        assert_eq!(
            session
                .live_block_ordinal(key, "entry.md", &block_id)
                .unwrap(),
            (1, Some(target_ordinal as u32))
        );

        let from = source.find("Target entry.").unwrap() as u32;
        session
            .live_edit(
                key,
                2,
                &[vec![crate::source_offset::SourceEdit {
                    from,
                    to: from,
                    insert: "New entry.\n\n".into(),
                }]],
            )
            .unwrap();

        assert_eq!(
            session
                .live_block_ordinal(key, "entry.md", &block_id)
                .unwrap(),
            (2, Some(target_ordinal as u32 + 1))
        );
    }

    #[test]
    fn fenced_view_blocks_run_from_live_and_static_editor_sessions() {
        use crate::view_block::{ViewBlockRequest, ViewBlockResult, ViewBlockTarget};
        use crate::views::{IntrinsicFileField as File, SavedViewField as Field};

        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
        fs::create_dir_all(dir.path().join("Alpha")).unwrap();
        fs::write(
            dir.path().join(".notes-app/views/entries.json"),
            r#"{"id":"entries","name":"Entries","kind":"list","source":{"folder":"Alpha"}}"#,
        )
        .unwrap();
        fs::write(dir.path().join("Alpha/One.md"), "Links to [[Host]].\n").unwrap();
        fs::write(dir.path().join("Alpha/Two.md"), "No links.\n").unwrap();
        let host = [
            "# Host",
            "",
            "```view",
            "entries",
            "```",
            "",
            "~~~view",
            r#"{"id":"ignored","name":"Linked","kind":"list","source":{"links_to":"focus"}}"#,
            "~~~",
            "",
            "```view",
            r#"{"kind":"table","source":{"folder":"Alpha"}}"#,
            "```",
            "",
            "```view",
            "missing-view",
            "```",
            "",
            "```view",
            r#"{"kind":"board","source":"notes"}"#,
            "```",
            "",
        ]
        .join("\r\n");
        fs::write(dir.path().join("Host.md"), &host).unwrap();
        let data = tempfile::tempdir().unwrap();
        let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
        session
            .live_open("vault:Host.md", "Host.md", None, 1)
            .unwrap();
        let request = |target, sort| ViewBlockRequest {
            path: "Host.md".into(),
            target,
            sort,
            cursor: None,
            page_size: 10,
            today: "2026-12-09".into(),
        };
        let live = |block_ordinal| ViewBlockTarget::Live {
            note_id: "vault:Host.md".into(),
            rev: session.live_parse("vault:Host.md").unwrap().revision,
            block_ordinal,
        };
        let run = |target| session.run_view_block(&request(target, None)).unwrap();
        assert_eq!(
            session
                .run_view_block(&request(
                    ViewBlockTarget::Live {
                        note_id: "vault:Host.md".into(),
                        rev: 0,
                        block_ordinal: 0,
                    },
                    None,
                ))
                .unwrap_err()
                .code(),
            "revision_conflict"
        );
        assert_eq!(
            session
                .save_view_block(&crate::view_block::ViewBlockSaveRequest {
                    path: "Host.md".into(),
                    target: ViewBlockTarget::Live {
                        note_id: "vault:Host.md".into(),
                        rev: 0,
                        block_ordinal: 1,
                    },
                    sort: None,
                    today: "2026-12-09".into(),
                })
                .unwrap_err()
                .code(),
            "revision_conflict"
        );
        let ready = |result: ViewBlockResult| match result {
            ViewBlockResult::Ready {
                body,
                caption,
                inline,
                result,
                diagnostics,
                ..
            } => (body, caption, inline, *result, diagnostics),
            ViewBlockResult::Problem { diagnostic, .. } => panic!("{}", diagnostic.message),
        };
        let notes = |result: &crate::views::SavedViewResult| {
            result
                .page
                .rows
                .iter()
                .map(|row| row.note.clone())
                .collect::<Vec<_>>()
        };

        let (body, caption, inline, result, _) = ready(run(live(0)));
        assert_eq!(
            (body.as_str(), caption.as_deref(), inline),
            ("entries\n", Some("Entries"), false)
        );
        assert_eq!(notes(&result), ["Alpha/One.md", "Alpha/Two.md"]);

        // An inline spec: its name is the caption, its id is ignored with an info note,
        // and "focus" is the note that holds the block.
        let (_, caption, inline, result, diagnostics) = ready(run(live(1)));
        assert_eq!((caption.as_deref(), inline), (Some("Linked"), true));
        assert_eq!(notes(&result), ["Alpha/One.md"]);
        assert_eq!(diagnostics[0].code, "view_block_inline_id_ignored");

        // Only kind and source: the D96 table defaults and the name-then-path sort.
        let (_, caption, _, result, _) = ready(run(live(2)));
        assert_eq!(caption, None);
        assert_eq!(
            result.fields[..3],
            [
                Field::File { file: File::Name },
                Field::File { file: File::Path },
                Field::File {
                    file: File::Modified
                },
            ]
        );
        assert_eq!(result.total, Some(2));

        for (ordinal, code) in [
            (3, "view_block_unknown_view"),
            (4, "view_block_member_missing"),
        ] {
            let ViewBlockResult::Problem { body, diagnostic } = run(live(ordinal)) else {
                panic!("block {ordinal} should draw a placeholder");
            };
            assert!(body.is_some());
            assert_eq!(diagnostic.code, code);
        }
        assert!(diagnostic_message(run(live(4))).contains("`column_field`"));
        assert!(matches!(
            run(live(5)),
            ViewBlockResult::Problem { body: None, .. }
        ));

        // The mirrored fence is the third view block in the core parse of the whole note.
        let (body, ..) = ready(run(live(2)));
        assert!(body.contains("\"table\""), "{body}");

        // A session sort applies to this run only.
        let sorted = session
            .run_view_block(&request(
                live(0),
                Some(vec![crate::views::SavedViewSort {
                    field: crate::views::SavedViewField::File { file: File::Name },
                    dir: crate::views::SavedViewSortDirection::Desc,
                }]),
            ))
            .unwrap();
        assert_eq!(notes(&ready(sorted).3), ["Alpha/Two.md", "Alpha/One.md"]);

        // Unsaved editor text is what a live block runs; a separate static editor session
        // keeps the parse of the saved file.
        session
            .live_edit(
                "vault:Host.md",
                2,
                &[vec![crate::source_offset::SourceEdit {
                    from: 16,
                    to: 23,
                    insert: "missing-view".into(),
                }]],
            )
            .unwrap();
        assert!(matches!(run(live(0)), ViewBlockResult::Problem { .. }));
        let static_parse = session
            .live_open("vault:StaticHost.md", "Host.md", None, 1)
            .unwrap();
        let static_target = |block_ordinal| ViewBlockTarget::Live {
            note_id: "vault:StaticHost.md".into(),
            rev: static_parse.revision,
            block_ordinal,
        };
        let (body, ..) = ready(run(static_target(0)));
        assert_eq!(body, "entries\n");
        assert!(matches!(
            run(static_target(99)),
            ViewBlockResult::Problem { body: None, .. }
        ));
        assert_eq!(
            session
                .run_view_block(&request(
                    ViewBlockTarget::Live {
                        note_id: "vault:Other.md".into(),
                        rev: 1,
                        block_ordinal: 0,
                    },
                    None,
                ))
                .unwrap_err()
                .code(),
            "live"
        );

        // Save as view writes a new file with a generated ID and explicit fields, and
        // leaves the block and the note as they are.
        let save = |ordinal| {
            session.save_view_block(&crate::view_block::ViewBlockSaveRequest {
                path: "Host.md".into(),
                target: live(ordinal),
                sort: None,
                today: "2026-12-09".into(),
            })
        };
        let first = save(1).unwrap();
        assert_eq!(
            (first.view.id.as_str(), first.view.name.as_str()),
            ("linked", "Linked")
        );
        assert!(!first.view.fields.is_empty());
        assert_eq!(first.view.sort, crate::view_block::default_view_sort());
        assert_eq!(save(1).unwrap().view.id, "linked-2");
        let unnamed = save(2).unwrap();
        assert_eq!(unnamed.view.id, "view");
        assert_eq!(unnamed.view.fields.len(), 3);
        assert!(
            save(0).is_err(),
            "a block naming a saved view is already saved"
        );
        let rerun = session
            .run_saved_view(&crate::views::SavedViewRequest {
                id: "linked".into(),
                focused_note: Some("Host.md".into()),
                cursor: None,
                page_size: 10,
                today: "2026-12-09".into(),
                view: None,
                overrides: None,
            })
            .unwrap();
        assert_eq!(notes(&rerun), ["Alpha/One.md"]);
        drop(session);
        assert_eq!(
            fs::read_to_string(dir.path().join("Host.md")).unwrap(),
            host
        );
    }

    fn diagnostic_message(result: crate::view_block::ViewBlockResult) -> String {
        match result {
            crate::view_block::ViewBlockResult::Problem { diagnostic, .. } => diagnostic.message,
            crate::view_block::ViewBlockResult::Ready { .. } => String::new(),
        }
    }

    #[test]
    fn a_stale_view_block_save_conflicts_in_a_read_only_vault() {
        use crate::view_block::{ViewBlockSaveRequest, ViewBlockTarget};

        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("item.md"), "```view\nitem-view\n```\n").unwrap();
        let data = tempfile::tempdir().unwrap();
        let storage = SessionStorage {
            data_dir: data.path().to_path_buf(),
            read_only: true,
            ..SessionStorage::default()
        };
        let session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
        let parse = session
            .live_open("item-session", "item.md", None, 1)
            .unwrap();

        let error = session
            .save_view_block(&ViewBlockSaveRequest {
                path: "item.md".into(),
                target: ViewBlockTarget::Live {
                    note_id: "item-session".into(),
                    rev: parse.revision + 1,
                    block_ordinal: 0,
                },
                sort: None,
                today: "2026-12-13".into(),
            })
            .unwrap_err();
        assert_eq!(error.code(), "revision_conflict");
    }

    #[test]
    fn a_fence_inside_a_multiline_comment_does_not_shift_the_live_view_ordinal() {
        use crate::view_block::{ViewBlockRequest, ViewBlockResult, ViewBlockTarget};

        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
        fs::create_dir_all(dir.path().join("group")).unwrap();
        fs::write(
            dir.path().join(".notes-app/views/item-view.json"),
            r#"{"id":"item-view","name":"Item","kind":"list","source":{"folder":"group"}}"#,
        )
        .unwrap();
        fs::write(dir.path().join("group/entry.md"), "Entry.\n").unwrap();
        let source = [
            "%%",
            "```view",
            "missing-view",
            "```",
            "%%",
            "",
            "```view",
            "item-view",
            "```",
            "",
        ]
        .join("\n");
        fs::write(dir.path().join("item.md"), &source).unwrap();
        let data = tempfile::tempdir().unwrap();
        let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
        let parse = session
            .live_open("item-session", "item.md", None, 1)
            .unwrap();

        let result = session
            .run_view_block(&ViewBlockRequest {
                path: "item.md".into(),
                target: ViewBlockTarget::Live {
                    note_id: "item-session".into(),
                    rev: parse.revision,
                    block_ordinal: 0,
                },
                sort: None,
                cursor: None,
                page_size: 10,
                today: "2026-12-13".into(),
            })
            .unwrap();
        let ViewBlockResult::Ready { body, .. } = result else {
            panic!("the comment fence must not run as a view block: {result:?}");
        };
        assert_eq!(body, "item-view\n");
    }

    #[test]
    fn live_view_blocks_follow_comrak_comment_boundaries() {
        use crate::view_block::{ViewBlockRequest, ViewBlockResult, ViewBlockTarget};

        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
        fs::create_dir_all(dir.path().join("group")).unwrap();
        fs::write(
            dir.path().join(".notes-app/views/item-view.json"),
            r#"{"id":"item-view","name":"Item","kind":"list","source":{"folder":"group"}}"#,
        )
        .unwrap();
        fs::write(dir.path().join("group/entry.md"), "Entry.\n").unwrap();
        let source = [
            "> %%",
            "> item comment",
            "> ```view",
            "> hidden-view",
            "> ```",
            "> %%",
            "",
            "```view",
            "item-view",
            "```",
            "",
            "%%",
            "item comment",
            "text %% text",
            "```view",
            "hidden-view",
            "```",
            "%%",
            "",
            "```view",
            "item-view",
            "```",
            "",
        ]
        .join("\n");
        fs::write(dir.path().join("item.md"), &source).unwrap();
        let data = tempfile::tempdir().unwrap();
        let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
        let parse = session
            .live_open("item-session", "item.md", None, 1)
            .unwrap();
        let expected_positions = [source.find("```view\nitem-view").unwrap() as u32, {
            let after_inline = source.find("text %% text").unwrap();
            (after_inline + source[after_inline..].find("```view\nhidden-view").unwrap()) as u32
        }];
        assert_eq!(parse.view_blocks, expected_positions);

        for (block_ordinal, expected_position) in expected_positions.into_iter().enumerate() {
            let result = session
                .run_view_block(&ViewBlockRequest {
                    path: "item.md".into(),
                    target: ViewBlockTarget::Live {
                        note_id: "item-session".into(),
                        rev: parse.revision,
                        block_ordinal: block_ordinal as u32,
                    },
                    sort: None,
                    cursor: None,
                    page_size: 10,
                    today: "2026-12-13".into(),
                })
                .unwrap();
            match (block_ordinal, result) {
                (0, ViewBlockResult::Ready { body, .. }) => assert_eq!(body, "item-view\n"),
                (
                    1,
                    ViewBlockResult::Problem {
                        body: Some(body), ..
                    },
                ) => {
                    assert_eq!(body, "hidden-view\n")
                }
                (_, result) => {
                    panic!("core-reported block at {expected_position} had no body: {result:?}")
                }
            }
        }
    }

    #[test]
    fn a_live_view_block_uses_its_core_ordinal_after_bom_crlf_and_unicode_text() {
        use crate::view_block::{ViewBlockRequest, ViewBlockResult, ViewBlockTarget};

        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
        fs::create_dir_all(dir.path().join("group")).unwrap();
        fs::write(
            dir.path().join(".notes-app/views/item-view.json"),
            r#"{"id":"item-view","name":"Item","kind":"list","source":{"folder":"group"}}"#,
        )
        .unwrap();
        fs::write(dir.path().join("group/entry.md"), "Entry.\n").unwrap();
        let source = "\u{feff}🧭 café\r\n\r\n```view\r\nmissing-view\r\n```\r\n\r\n```view\r\nitem-view\r\n```\r\n";
        fs::write(dir.path().join("item.md"), source).unwrap();
        let data = tempfile::tempdir().unwrap();
        let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
        let parse = session
            .live_open("item-session", "item.md", None, 1)
            .unwrap();
        assert_eq!(parse.view_blocks.len(), 2);

        let result = session
            .run_view_block(&ViewBlockRequest {
                path: "item.md".into(),
                target: ViewBlockTarget::Live {
                    note_id: "item-session".into(),
                    rev: parse.revision,
                    block_ordinal: 1,
                },
                sort: None,
                cursor: None,
                page_size: 10,
                today: "2026-12-13".into(),
            })
            .unwrap();
        let ViewBlockResult::Ready { body, .. } = result else {
            panic!("the second core-parsed view block should run: {result:?}");
        };
        assert_eq!(body, "item-view\n");
    }

    #[test]
    fn live_view_block_run_and_save_reject_a_revision_that_became_stale() {
        use crate::source_offset::SourceEdit;
        use crate::view_block::{ViewBlockRequest, ViewBlockSaveRequest, ViewBlockTarget};

        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
        fs::create_dir_all(dir.path().join("group")).unwrap();
        fs::write(dir.path().join("group/entry.md"), "Entry.\n").unwrap();
        let source = "```view\n{\"name\":\"Item view\",\"kind\":\"list\",\"source\":{\"folder\":\"group\"}}\n```\n";
        fs::write(dir.path().join("item.md"), source).unwrap();
        let data = tempfile::tempdir().unwrap();
        let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
        let parsed = session
            .live_open("item-session", "item.md", None, 1)
            .unwrap();
        let target = ViewBlockTarget::Live {
            note_id: "item-session".into(),
            rev: parsed.revision,
            block_ordinal: 0,
        };
        session
            .live_edit(
                "item-session",
                parsed.revision + 1,
                &[vec![SourceEdit {
                    from: source.len() as u32,
                    to: source.len() as u32,
                    insert: "\n".into(),
                }]],
            )
            .unwrap();

        assert_eq!(
            session
                .run_view_block(&ViewBlockRequest {
                    path: "item.md".into(),
                    target: target.clone(),
                    sort: None,
                    cursor: None,
                    page_size: 10,
                    today: "2026-12-13".into(),
                })
                .unwrap_err()
                .code(),
            "revision_conflict"
        );
        assert_eq!(
            session
                .save_view_block(&ViewBlockSaveRequest {
                    path: "item.md".into(),
                    target,
                    sort: None,
                    today: "2026-12-13".into(),
                })
                .unwrap_err()
                .code(),
            "revision_conflict"
        );
    }

    #[test]
    fn stale_view_block_save_is_a_revision_conflict_in_a_read_only_session() {
        use crate::source_offset::SourceEdit;
        use crate::view_block::{ViewBlockSaveRequest, ViewBlockTarget};

        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("group")).unwrap();
        fs::write(dir.path().join("group/entry.md"), "Entry.\n").unwrap();
        let source = "```view\n{\"kind\":\"list\",\"source\":{\"folder\":\"group\"}}\n```\n";
        fs::write(dir.path().join("item.md"), source).unwrap();
        let data = tempfile::tempdir().unwrap();
        let storage = SessionStorage {
            data_dir: data.path().to_path_buf(),
            read_only: true,
            ..SessionStorage::default()
        };
        let session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
        let parsed = session
            .live_open("item-session", "item.md", None, 1)
            .unwrap();
        session
            .live_edit(
                "item-session",
                parsed.revision + 1,
                &[vec![SourceEdit {
                    from: source.len() as u32,
                    to: source.len() as u32,
                    insert: "\n".into(),
                }]],
            )
            .unwrap();

        let error = session
            .save_view_block(&ViewBlockSaveRequest {
                path: "item.md".into(),
                target: ViewBlockTarget::Live {
                    note_id: "item-session".into(),
                    rev: parsed.revision,
                    block_ordinal: 0,
                },
                sort: None,
                today: "2026-12-13".into(),
            })
            .unwrap_err();
        assert_eq!(error.code(), "revision_conflict");
    }

    #[test]
    fn static_view_block_session_does_not_parse_lossy_note_text() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("item.md"), b"```view\nitem-view\n```\n\xff").unwrap();
        let data = tempfile::tempdir().unwrap();
        let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();

        let result = session
            .live_open("item-session", "item.md", None, 1)
            .unwrap_err();
        assert_eq!(result.code(), "invalid_encoding");
    }

    #[test]
    fn view_block_reports_an_invalid_declared_view_file() {
        use crate::view_block::{ViewBlockRequest, ViewBlockResult, ViewBlockTarget};

        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
        fs::write(
            dir.path().join(".notes-app/views/item-view.json"),
            "{invalid",
        )
        .unwrap();
        fs::write(dir.path().join("item.md"), "```view\nitem-view\n```\n").unwrap();
        let data = tempfile::tempdir().unwrap();
        let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
        let parse = session
            .live_open("item-session", "item.md", None, 1)
            .unwrap();

        let result = session
            .run_view_block(&ViewBlockRequest {
                path: "item.md".into(),
                target: ViewBlockTarget::Live {
                    note_id: "item-session".into(),
                    rev: parse.revision,
                    block_ordinal: 0,
                },
                sort: None,
                cursor: None,
                page_size: 10,
                today: "2026-12-13".into(),
            })
            .unwrap();
        let ViewBlockResult::Problem { body, diagnostic } = result else {
            panic!("an invalid declared view should produce a diagnostic: {result:?}");
        };
        assert_eq!(body.as_deref(), Some("item-view\n"));
        assert_eq!(diagnostic.code, "view_block_unknown_view");
        assert!(diagnostic.message.contains("invalid"));
    }

    #[test]
    fn a_read_only_vault_stays_current_and_refresh_rescans() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "# Alpha\n").unwrap();
        let data = tempfile::tempdir().unwrap();
        let storage = SessionStorage {
            data_dir: data.path().to_path_buf(),
            read_only: true,
            ..SessionStorage::default()
        };
        let session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
        session.watch().unwrap();
        let eventually = |found: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !found() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
            found()
        };
        let hits = |word: &str| session.search(word, 10).unwrap().len();

        // An edit made outside the app reaches the in-memory index through the watcher.
        fs::write(dir.path().join("entry.md"), "Watched word.\n").unwrap();
        assert!(eventually(&|| hits("Watched") > 0), "watched edit indexed");

        // Refresh forces a full in-memory rescan.
        fs::write(dir.path().join("Alpha.md"), "# Alpha\n\nRefreshed word.\n").unwrap();
        session.reconcile();
        assert!(eventually(&|| hits("Refreshed") > 0), "refresh rescanned");

        drop(session);
        assert!(
            !dir.path().join(".notes-app").exists(),
            "nothing written into the vault"
        );
        assert!(
            tree_snapshot(data.path()).is_empty(),
            "nothing written to app data"
        );
    }

    #[test]
    fn a_read_only_vault_has_an_in_memory_index_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
        fs::write(
            dir.path().join(".notes-app/vault.json"),
            r#"{ "vault_id": "../escape" }"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("Alpha.md"),
            "# Alpha\n\n- item ^first\n\nSee [[entry]].\n",
        )
        .unwrap();
        fs::write(dir.path().join("entry.md"), "Entry body.\n").unwrap();
        let data = tempfile::tempdir().unwrap();
        let before = tree_snapshot(dir.path());
        let storage = SessionStorage {
            data_dir: data.path().to_path_buf(),
            read_only: true,
            ..SessionStorage::default()
        };
        {
            let session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
            session.watch().unwrap();
            assert!(session.read_only());
            assert!(session.store_dir().is_none());
            assert!(!session.search("Alpha", 10).unwrap().is_empty());
            assert_eq!(session.backlinks("entry.md").unwrap().len(), 1);
            let source = session.read_note_source("Alpha.md").unwrap();
            assert!(source.vault_read_only);
            assert!(
                session
                    .diagnostics()
                    .iter()
                    .any(|d| d.kind == crate::vault::DiagnosticKind::ReadOnlyVault)
            );
            assert!(
                session
                    .diagnostics()
                    .iter()
                    .any(|d| d.kind == crate::vault::DiagnosticKind::InvalidVaultIdentity)
            );
            let refused = [
                session
                    .save_note("Alpha.md", "changed", &source.revision)
                    .err(),
                session.create_note("New.md", "").err(),
                session.create_folder("Folder").err(),
                session.rename("entry.md", "renamed.md").err(),
                session.trash("entry.md").err(),
            ];
            for error in refused {
                assert_eq!(error.expect("refused").code(), "read_only");
            }
            session.reconcile();
            session.rebuild_index();
        }
        assert_eq!(
            tree_snapshot(dir.path()),
            before,
            "nothing written into the vault"
        );
        assert!(
            tree_snapshot(data.path()).is_empty(),
            "no device ID, index or drafts written"
        );
    }

    #[test]
    fn a_writable_open_with_an_invalid_identity_falls_back_to_read_only_and_offers_recovery() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
        let identity = dir.path().join(".notes-app/vault.json");
        let contents = r#"{ "vault_id": "../escape" }"#;
        fs::write(&identity, contents).unwrap();
        fs::write(dir.path().join("item.md"), "item\n").unwrap();
        let data = tempfile::tempdir().unwrap();
        let storage = SessionStorage {
            data_dir: data.path().to_path_buf(),
            ..SessionStorage::default()
        };
        let before = tree_snapshot(dir.path());
        let session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
        assert!(session.read_only());
        assert!(session.store_dir().is_none());
        assert_eq!(fs::read_to_string(&identity).unwrap(), contents);
        assert_eq!(
            tree_snapshot(dir.path()),
            before,
            "open never changes the bad ID"
        );
        assert!(
            tree_snapshot(data.path()).is_empty(),
            "no local store is created"
        );
        assert!(session.diagnostics().iter().any(
            |diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::InvalidVaultIdentity
        ));
        let banner = session
            .diagnostics()
            .into_iter()
            .find(|diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::ReadOnlyVault)
            .unwrap();
        assert!(banner.message.contains("invalid vault identity"));

        let session_id = session.vault_key().to_string();
        drop(session);

        let recovery_session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
        assert_ne!(recovery_session.vault_key(), session_id);
        let backup = recovery_session
            .backup_and_recreate_vault_identity()
            .unwrap()
            .unwrap();
        assert_eq!(fs::read(backup).unwrap(), contents.as_bytes());
        let new_id = crate::identity::read_vault_id(dir.path()).unwrap().unwrap();
        assert_ne!(new_id, session_id);
        assert!(
            recovery_session.read_only(),
            "recovery requires an explicit reopen"
        );
        assert!(
            tree_snapshot(data.path()).is_empty(),
            "recovery creates no local store"
        );
    }

    #[test]
    fn an_unreadable_vault_identity_falls_back_to_read_only_without_path_keying() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/vault.json")).unwrap();
        fs::write(dir.path().join("item.md"), "item\n").unwrap();
        let data = tempfile::tempdir().unwrap();
        let storage = SessionStorage {
            data_dir: data.path().to_path_buf(),
            ..SessionStorage::default()
        };

        let first = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
        assert!(first.read_only());
        assert!(first.vault_key().len() >= 32);
        assert!(first.diagnostics().iter().any(
            |diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::InvalidVaultIdentity
        ));
        let first_key = first.vault_key().to_string();
        drop(first);

        let second = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
        assert_ne!(second.vault_key(), first_key);
        assert!(tree_snapshot(data.path()).is_empty());
        assert!(dir.path().join(".notes-app/vault.json").is_dir());
    }

    /// D50/D65 detection against real mounts and provider folders, run by hand and
    /// recorded in `docs/spikes/catalog-sync.md`. Each check runs only when its variable
    /// is set: `NOTES_STORAGE_PROBE_NETWORK_DIR` is a disposable folder on a network
    /// mount (written to); `NOTES_STORAGE_PROBE_SYNC_PATH` is an existing path inside a
    /// provider folder and `NOTES_STORAGE_PROBE_PLACEHOLDER_FILE` an evicted file, both
    /// only inspected through metadata.
    #[test]
    fn storage_detection_platform_probe() {
        use crate::storage::{FilesystemKind, filesystem_kind, has_cloud_attributes_above};
        let mut ran = false;
        if let Some(dir) = std::env::var_os("NOTES_STORAGE_PROBE_NETWORK_DIR") {
            ran = true;
            let dir = PathBuf::from(dir).canonicalize().unwrap();
            assert_eq!(filesystem_kind(&dir), FilesystemKind::Network, "{dir:?}");
            let hit = crate::storage::sync_root_for(&dir, &[]).expect("a network mount warns");
            eprintln!("network: {dir:?} -> {}", hit.reason);

            let run = format!("storage-probe-{}", uuid::Uuid::new_v4());
            let refused = crate::storage::usable_index_dir(&dir.join(&run).join("chosen"));
            assert!(
                matches!(refused, Err(Error::IndexOnNetworkDrive(_))),
                "{refused:?}"
            );

            let local = tempfile::tempdir().unwrap();
            let vault = local.path().join("vault");
            fs::create_dir_all(&vault).unwrap();
            fs::write(vault.join("entry.md"), "# Entry\n").unwrap();
            let storage = SessionStorage {
                data_dir: dir.join(&run).join("data"),
                settings_dir: Some(local.path().join("settings")),
                ..SessionStorage::default()
            };
            let refused = VaultSession::open_with(&vault, &storage, |_| {});
            assert!(
                matches!(refused, Err(Error::IndexOnNetworkDrive(_))),
                "index and drafts on a network mount: {:?}",
                refused.err()
            );
            assert!(
                !dir.join(&run).exists(),
                "refused before anything is created"
            );
            eprintln!("network: chosen folder and session store refused, nothing created");

            let remote_vault = dir.join(&run).join("vault");
            fs::create_dir_all(&remote_vault).unwrap();
            fs::write(remote_vault.join("entry.md"), "# Entry\n").unwrap();
            let storage = SessionStorage {
                data_dir: local.path().join("data"),
                settings_dir: Some(local.path().join("settings")),
                ..SessionStorage::default()
            };
            let session = VaultSession::open_with(&remote_vault, &storage, |_| {}).unwrap();
            assert!(
                session
                    .diagnostics()
                    .iter()
                    .any(|diagnostic| diagnostic.kind
                        == crate::vault::DiagnosticKind::PossiblyRemote),
                "a vault on a network mount opens with a warning"
            );
            eprintln!("network: index refused, vault opened with a possibly-remote warning");
        }
        if let Some(path) = std::env::var_os("NOTES_STORAGE_PROBE_SYNC_PATH") {
            ran = true;
            let path = PathBuf::from(path);
            let hit = crate::storage::sync_root_for(&path, &[]).expect("a provider folder warns");
            eprintln!("sync: {path:?} -> {:?} ({})", hit.root, hit.reason);
        }
        if let Some(file) = std::env::var_os("NOTES_STORAGE_PROBE_PLACEHOLDER_FILE") {
            ran = true;
            let file = PathBuf::from(file);
            assert!(has_cloud_attributes_above(&file), "{file:?}");
            eprintln!("placeholder: {file:?} carries cloud attributes");
        }
        if !ran {
            eprintln!("storage probe skipped: no NOTES_STORAGE_PROBE_* variable is set");
        }
    }
}
