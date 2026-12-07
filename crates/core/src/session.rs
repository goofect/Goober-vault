//! A vault opened for use: the current tree snapshot, the one index writer, readers for
//! queries, app saves, and the watcher. The contract it implements is written down in
//! docs/architecture.md and docs/save-contract.md.
//!
//! Runtime index writes go through ONE worker thread fed by a bounded queue. Startup uses
//! the same writer connection for its initial sync before handing it to that worker. The
//! worker drains and coalesces queued changes, re-walks the folder, and syncs by content
//! hash. If the queue is full or the watcher reports missed events, a flag makes the next
//! pass a full reconciliation. Nothing here changes a vault file except `save_note`, which
//! only the editor will call.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::{EventKind, RecursiveMode, Watcher};
use serde::Serialize;
use ts_rs::TS;

use crate::catalog::{Catalog, CatalogDeviceState, CatalogSyncState};
use crate::index::{
    Backlink, IdentityReview, Index, IndexReader, LinkSuggestion, NoteAnchors, PropertyKey,
    SyncReport, SyncScope, TagCount,
};
use crate::markdown::analyze;
use crate::metadata::{PropertyPatch, PropertyTarget, block_fingerprints};
use crate::note::{NoteSource, RenderedNote, Revision, SaveOutcome};
use crate::ops::{self, RenameReport};
use crate::search::{Hit, search};
use crate::vault::{Diagnostic, EntryKind, TreeEntry, Vault, VaultInfo};
use crate::{Error, Result};

/// Jobs waiting for the writer. Small on purpose: overflow is cheap to recover from.
const QUEUE: usize = 64;
/// After a job arrives, wait this long for more so a burst becomes one pass.
const COALESCE: Duration = Duration::from_millis(120);
/// A burst never delays a pass longer than this.
const MAX_DELAY: Duration = Duration::from_millis(1000);
const WRITE_RETRIES: u32 = 3;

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
    },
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
    Stop,
}

type Sink = Arc<dyn Fn(Vec<VaultEvent>) + Send + Sync>;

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
    /// Saves this app made that the index has not reported yet: path -> hash written.
    pending_saves: Mutex<HashMap<String, String>>,
    /// Orphaned durable block IDs awaiting an explicit relink or dismissal.
    identity_reviews: Mutex<HashMap<String, IdentityReview>>,
    catalog_sync_state: Mutex<CatalogSyncState>,
    /// Serializes app-originated file writes before they are sent to the index queue.
    save_lock: Mutex<()>,
    /// Set when events may have been missed; the next pass reconciles everything.
    needs_reconcile: AtomicBool,
    diagnostic_count: Mutex<usize>,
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
    /// Held for reading by queries that combine the index with the vault snapshot, and
    /// for writing while a pass publishes a new index with its snapshot.
    published: RwLock<()>,
    /// What the last pass did, for measurement.
    last_report: Mutex<Option<SyncReport>>,
}

pub struct VaultSession {
    shared: Arc<Shared>,
    jobs: SyncSender<Job>,
    worker: Option<JoinHandle<()>>,
    watcher: Mutex<Option<SessionWatcher>>,
    pub opened: SyncReport,
    /// A rename that was interrupted last time and finished while opening.
    pub recovered: Option<RenameReport>,
}

/// The index file for a vault: in `index_dir`, never inside the vault, named by a hash of
/// the vault's path so each vault has its own.
pub fn index_path(index_dir: &Path, vault_root: &Path) -> Result<PathBuf> {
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
    let key = blake3::hash(vault_root.to_string_lossy().as_bytes()).to_hex();
    Ok(dir.join(format!("{}.sqlite", &key[..16])))
}

/// A watched path as a vault-relative path with `/` separators.
fn relative(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
    Some(parts?.join("/"))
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
) -> Result<()> {
    catalog.refresh()?;
    let vault = Vault::open(root)?;
    for (from, to) in moved {
        let Some(snapshot) = snapshots.get(from) else {
            continue;
        };
        let Ok(file) = vault.read_note(to) else {
            continue;
        };
        let Some(source) = file.text() else {
            continue;
        };
        crate::metadata::preserve_moved_note_identities(catalog, snapshot, to, source)?;
    }
    Ok(())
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
                "schemas" | "catalog" | "rules" | "themes" | "modes" | "materializations" | "yrs"
            )
        })
    {
        return false;
    }
    parts.iter().any(|part| part.starts_with('.'))
}

impl Shared {
    fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut out = self.vault.read().unwrap().diagnostics();
        match self.reader.lock().unwrap().diagnostics() {
            Ok(more) => out.extend(more),
            Err(e) => out.push(Diagnostic {
                path: String::new(),
                kind: crate::vault::DiagnosticKind::UnreadableFile,
                message: format!("Could not read diagnostics from the index: {e}"),
            }),
        }
        let mut seen = HashSet::new();
        out.retain(|d| seen.insert((d.path.clone(), d.kind)));
        out
    }

    /// One writer pass: re-walk, sync (or rebuild), swap the snapshot, emit events.
    fn pass(&self, index: &mut Index, rebuild: bool) {
        let full = self.needs_reconcile.swap(false, Ordering::SeqCst) || rebuild;
        let started = Instant::now();
        let new = match Vault::open(&self.root) {
            Ok(v) => Arc::new(v),
            Err(e) => {
                (self.sink)(vec![VaultEvent::IndexFailed {
                    message: e.to_string(),
                }]);
                return;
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
                let _publish = self.published.write().unwrap();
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
                    // Try again from scratch on the next pass.
                    self.needs_reconcile.store(true, Ordering::SeqCst);
                    (self.sink)(vec![VaultEvent::IndexFailed {
                        message: e.to_string(),
                    }]);
                    return;
                }
                Ok(r) => break r,
            }
        };
        *self.last_report.lock().unwrap() = Some(report.clone());
        let mut identity_reviews_changed = false;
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
        let Some(old) = old else { return };

        let mut events = Vec::new();
        let old_paths: HashSet<&str> = old.entries().iter().map(|e| e.path.as_str()).collect();
        let new_paths: HashSet<&str> = new.entries().iter().map(|e| e.path.as_str()).collect();
        let mut renamed = report.renamed.clone();
        for (from, to) in std::mem::take(&mut *self.pending_renames.lock().unwrap()) {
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
            let mut reviews = self
                .identity_reviews
                .lock()
                .unwrap()
                .values()
                .cloned()
                .collect::<Vec<_>>();
            reviews.sort_by(|a, b| {
                a.from_path
                    .cmp(&b.from_path)
                    .then_with(|| a.block_id.cmp(&b.block_id))
            });
            events.push(VaultEvent::IdentityReviewUpdated { reviews });
        }
        if catalog_state_changed {
            events.push(VaultEvent::CatalogSyncUpdated {
                state: catalog_sync_state,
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
    }
}

fn take_job(job: Job, shared: &Shared, rebuild: &mut bool, stop: &mut bool) {
    match job {
        Job::Stop => *stop = true,
        Job::Rebuild => *rebuild = true,
        Job::Reconcile => shared.needs_reconcile.store(true, Ordering::SeqCst),
        Job::Changed | Job::Saved => {}
    }
}

fn run_worker(shared: Arc<Shared>, mut index: Index, jobs: mpsc::Receiver<Job>) {
    let mut retry_catalog_gap = false;
    loop {
        let first = if retry_catalog_gap {
            match jobs.recv_timeout(Duration::from_secs(2)) {
                Ok(job) => job,
                Err(RecvTimeoutError::Timeout) => Job::Reconcile,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match jobs.recv() {
                Ok(job) => job,
                Err(_) => return,
            }
        };
        let mut rebuild = false;
        let mut stop = false;
        take_job(first, &shared, &mut rebuild, &mut stop);
        // Coalesce: keep taking jobs until the queue is quiet, within MAX_DELAY.
        let deadline = Instant::now() + MAX_DELAY;
        while !stop {
            let wait = COALESCE.min(deadline.saturating_duration_since(Instant::now()));
            match jobs.recv_timeout(wait) {
                Ok(job) => take_job(job, &shared, &mut rebuild, &mut stop),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    stop = true;
                }
            }
        }
        if stop {
            return;
        }
        shared.pass(&mut index, rebuild);
        retry_catalog_gap = !shared.catalog.sync_state().incomplete_devices.is_empty();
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
        let root = root.as_ref().canonicalize().map_err(|source| Error::Io {
            path: root.as_ref().to_path_buf(),
            source,
        })?;
        let path = index_path(index_dir, &root)?;
        let journal_dir = path.with_extension("ops");
        // A rename the app did not finish is finished (or dropped) before anything else.
        let recovered = ops::recover(&root, &journal_dir);
        let vault = Vault::open(&root)?;
        let (mut index, rebuilt) = Index::open(&path)?;
        let catalog = Arc::new(Catalog::open(
            &root,
            &Catalog::device_state_path_for(&path),
        )?);
        let mut opened = index.sync_with_catalog(&vault, &catalog)?;
        opened.rebuilt = rebuilt;
        let initial_identity_reviews = opened.identity_reviews.clone();
        let initial_catalog_sync_state = catalog.sync_state();
        let reader = index.reader()?;
        let (jobs, rx) = mpsc::sync_channel(QUEUE);
        let shared = Arc::new(Shared {
            root: vault.root().to_path_buf(),
            catalog,
            vault: RwLock::new(Arc::new(vault)),
            pending_saves: Mutex::new(HashMap::new()),
            identity_reviews: Mutex::new(
                initial_identity_reviews
                    .into_iter()
                    .map(|review| (review.block_id.clone(), review))
                    .collect(),
            ),
            catalog_sync_state: Mutex::new(initial_catalog_sync_state),
            save_lock: Mutex::new(()),
            needs_reconcile: AtomicBool::new(false),
            diagnostic_count: Mutex::new(0),
            reader: Mutex::new(reader),
            sink: Arc::new(on_events),
            journal_dir,
            pending_renames: Mutex::new(Vec::new()),
            touched: Mutex::new(HashSet::new()),
            last_report: Mutex::new(None),
            published: RwLock::new(()),
        });
        *shared.diagnostic_count.lock().unwrap() = shared.diagnostics().len();
        let worker_shared = shared.clone();
        let worker = std::thread::Builder::new()
            .name("index-writer".into())
            .spawn(move || run_worker(worker_shared, index, rx))
            .map_err(|source| Error::Io {
                path: path.clone(),
                source,
            })?;
        Ok(VaultSession {
            shared,
            jobs,
            worker: Some(worker),
            watcher: Mutex::new(None),
            opened,
            recovered,
        })
    }

    /// Queues a job without ever blocking. A full queue means a pass is already due; it
    /// is marked as a full reconciliation so nothing the dropped job stood for is lost.
    fn enqueue(&self, job: Job) {
        enqueue(&self.jobs, &self.shared, job);
    }

    /// Starts watching the folder for external changes. Events from hidden paths (which
    /// include this app's temporary save files) and plain reads are ignored.
    pub fn watch(&self) -> Result<()> {
        let jobs = self.jobs.clone();
        let shared = self.shared.clone();
        let root = self.shared.root.clone();
        let handler_root = root.clone();
        let handler: Arc<dyn Fn(notify::Result<notify::Event>) + Send + Sync> =
            Arc::new(move |res| match res {
                Ok(ev) if ev.need_rescan() => enqueue(&jobs, &shared, Job::Reconcile),
                Ok(ev) => {
                    if matches!(ev.kind, EventKind::Access(_)) {
                        return;
                    }
                    if ev.paths.is_empty() {
                        enqueue(&jobs, &shared, Job::Reconcile);
                        return;
                    }
                    let visible: Vec<String> = ev
                        .paths
                        .iter()
                        .filter(|p| !crate::write_token::is_own_write(p))
                        .filter(|p| !is_hidden_below(&handler_root, p))
                        .filter_map(|p| relative(&handler_root, p))
                        .collect();
                    if !visible.is_empty() {
                        shared.touched.lock().unwrap().extend(visible);
                        enqueue(&jobs, &shared, Job::Changed);
                    }
                }
                // The watcher itself failed: some events may be lost.
                Err(_) => enqueue(&jobs, &shared, Job::Reconcile),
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
            "catalog",
            "rules",
            "themes",
            "modes",
            "materializations",
            "yrs",
        ] {
            let path = self.shared.root.join(".notes-app").join(name);
            match std::fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
                    // The root recursive watch is the fallback on platforms that refuse
                    // an overlapping child watch; supported backends receive an explicit
                    // watch for each app-owned data directory.
                    let _ = watcher.watch(&path, RecursiveMode::Recursive);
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
        *self.watcher.lock().unwrap() = Some(watcher);
        Ok(())
    }

    pub fn vault(&self) -> Arc<Vault> {
        self.shared.vault.read().unwrap().clone()
    }

    pub fn info(&self) -> VaultInfo {
        let mut info = self.vault().info().clone();
        info.diagnostic_count = *self.shared.diagnostic_count.lock().unwrap() as u32;
        info
    }

    pub fn entries(&self) -> Vec<TreeEntry> {
        self.vault().entries().to_vec()
    }

    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        self.shared.diagnostics()
    }

    pub fn render_note(&self, path: &str) -> Result<RenderedNote> {
        self.vault().render_note(path)
    }

    /// Loads one note's editable source on demand, with the revision it was read from.
    pub fn read_note_source(&self, path: &str) -> Result<NoteSource> {
        self.vault().read_note_source(path)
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

    pub fn anchors(&self, path: &str) -> Result<NoteAnchors> {
        self.shared.reader.lock().unwrap().anchors(path)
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
    ) -> Result<Vec<crate::metadata::EffectiveProperty>> {
        self.shared
            .reader
            .lock()
            .unwrap()
            .effective_properties(block_id)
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

    pub fn toggle_task(&self, path: &str, base: &Revision, block_id: &str) -> Result<SaveOutcome> {
        let _save = self.shared.save_lock.lock().unwrap();
        self.shared.touched.lock().unwrap().insert(path.to_string());
        let edit = crate::metadata::toggle_task(
            &self.vault(),
            &self.shared.catalog,
            path,
            base,
            block_id,
        )?;
        self.finish_edit(path, base, edit)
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

    fn report_identity_failure(&self, path: &str, error: &Error) {
        (self.shared.sink)(vec![VaultEvent::IndexFailed {
            message: format!(
                "{path} was saved, but its block identities could not be recorded: {error}"
            ),
        }]);
    }

    pub fn app_property(
        &self,
        entity: &str,
        key: &str,
    ) -> Result<crate::catalog::AppPropertyState> {
        self.shared.catalog.refresh()?;
        Ok(self.shared.catalog.app_property(entity, key))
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
        self.shared.catalog.retire_device(device_id, confirmed)?;
        self.enqueue(Job::Reconcile);
        Ok(self.shared.catalog.devices())
    }

    /// Orphaned durable identities and their exact current candidates.
    pub fn identity_reviews(&self) -> Vec<IdentityReview> {
        let mut reviews = self
            .shared
            .identity_reviews
            .lock()
            .unwrap()
            .values()
            .cloned()
            .collect::<Vec<_>>();
        reviews.sort_by(|a, b| {
            a.from_path
                .cmp(&b.from_path)
                .then_with(|| a.block_id.cmp(&b.block_id))
        });
        reviews
    }

    /// Drops a review the person decided not to act on. The block's ID stays in the
    /// catalog; the review returns only if that ID disappears again.
    pub fn dismiss_identity_review(&self, block_id: &str) -> Result<()> {
        let removed = self
            .shared
            .identity_reviews
            .lock()
            .unwrap()
            .remove(block_id)
            .is_some();
        if !removed {
            return Err(Error::Catalog(
                "identity review is no longer available".into(),
            ));
        }
        (self.shared.sink)(vec![VaultEvent::IdentityReviewUpdated {
            reviews: self.identity_reviews(),
        }]);
        Ok(())
    }

    /// Confirms one candidate for an orphaned block, preserving the old ID in the catalog.
    /// The target must still match the published index revision when confirmation arrives.
    pub fn confirm_identity_relink(&self, block_id: &str, candidate_id: &str) -> Result<String> {
        let review = self
            .shared
            .identity_reviews
            .lock()
            .unwrap()
            .get(block_id)
            .cloned()
            .ok_or_else(|| Error::Catalog("identity review is no longer available".into()))?;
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
        let state = self
            .shared
            .catalog
            .set_app_property(entity, key, value, expected_heads)?;
        self.enqueue(Job::Reconcile);
        Ok(state)
    }

    pub fn resolve_app_property(
        &self,
        entity: &str,
        key: &str,
        value: serde_json::Value,
        competing_heads: &[String],
    ) -> Result<crate::catalog::AppPropertyState> {
        let state =
            self.shared
                .catalog
                .resolve_app_property(entity, key, value, competing_heads)?;
        self.enqueue(Job::Reconcile);
        Ok(state)
    }

    /// Creates a note (adding `.md` if the path has none). Never replaces a file.
    pub fn create_note(&self, path: &str, text: &str) -> Result<String> {
        let _save = self.shared.save_lock.lock().unwrap();
        let created = ops::create_note(&self.shared.root, path, text)?;
        crate::write_token::issue_bytes(&self.shared.root.join(&created), text.as_bytes());
        self.enqueue(Job::Saved);
        Ok(created)
    }

    pub fn create_folder(&self, path: &str) -> Result<()> {
        let _save = self.shared.save_lock.lock().unwrap();
        ops::create_folder(&self.shared.root, path)?;
        self.enqueue(Job::Saved);
        Ok(())
    }

    /// Renames or moves a note, attachment or folder, rewriting links to it. Notes edited
    /// meanwhile are left alone and listed as skipped.
    pub fn rename(&self, from: &str, to: &str) -> Result<RenameReport> {
        let _save = self.shared.save_lock.lock().unwrap();
        let vault = self.vault();
        let snapshots = note_identity_snapshots(&vault, Some(from));
        let report = {
            let reader = self.shared.reader.lock().unwrap();
            ops::rename(&vault, &reader, &self.shared.journal_dir, from, to)?
        };
        let identity_result = preserve_moved_note_ids(
            &self.shared.root,
            &self.shared.catalog,
            snapshots,
            &report.moved,
        );
        self.after_move(&report);
        identity_result?;
        Ok(report)
    }

    /// Undoes the last rename this vault had, if nothing has taken its old place.
    pub fn undo_rename(&self) -> Result<RenameReport> {
        let _save = self.shared.save_lock.lock().unwrap();
        let vault = self.vault();
        let snapshots = note_identity_snapshots(&vault, None);
        let report = ops::undo_last_rename(&self.shared.root, &self.shared.journal_dir)?;
        let identity_result = preserve_moved_note_ids(
            &self.shared.root,
            &self.shared.catalog,
            snapshots,
            &report.moved,
        );
        self.after_move(&report);
        identity_result?;
        Ok(report)
    }

    /// Moves a note, attachment or folder to the vault's `.trash` folder.
    pub fn trash(&self, path: &str) -> Result<String> {
        let _save = self.shared.save_lock.lock().unwrap();
        let to = ops::trash(&self.vault(), path)?;
        crate::write_token::issue_absent(&self.shared.root.join(path));
        if let Ok(bytes) = std::fs::read(self.shared.root.join(&to)) {
            crate::write_token::issue_bytes(&self.shared.root.join(&to), &bytes);
        }
        self.enqueue(Job::Saved);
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

    /// Asks the writer for a full reconciliation pass.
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

    fn next(rx: &Receiver<Vec<VaultEvent>>) -> Vec<VaultEvent> {
        rx.recv_timeout(Duration::from_secs(5))
            .expect("an event batch")
    }

    #[test]
    fn the_index_must_not_live_inside_the_vault() {
        let dir = sample();
        let inside = dir.path().join("cache");
        assert!(matches!(
            VaultSession::open(dir.path(), &inside, |_| {}),
            Err(Error::IndexInsideVault(_))
        ));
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
        let gap = dir
            .path()
            .join(".notes-app/catalog")
            .join(&device)
            .join(format!("{:020}.json", 3));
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
            events
                .iter()
                .any(|e| matches!(e, VaultEvent::FileRenamed { from, to }
                if from == "A note.md" && to == "Moved/B note.md")),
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
    fn a_burst_of_jobs_becomes_one_pass() {
        let dir = sample();
        let (_i, s, rx) = open(&dir);
        fs::write(dir.path().join("New.md"), "fresh").unwrap();
        for _ in 0..(QUEUE * 3) {
            s.enqueue(Job::Changed); // overflows the queue on purpose
        }
        let events = next(&rx);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, VaultEvent::FileCreated { path } if path == "New.md")),
            "{events:?}"
        );
        // Whatever was dropped turned into a full reconciliation, not lost work.
        let mut saw_full = events
            .iter()
            .any(|e| matches!(e, VaultEvent::IndexUpdated { full: true, .. }));
        while let Ok(more) = rx.recv_timeout(Duration::from_millis(1500)) {
            saw_full |= more
                .iter()
                .any(|e| matches!(e, VaultEvent::IndexUpdated { full: true, .. }));
        }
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

        fs::rename(
            dir.path().join("Doc.md"),
            dir.path().join("Projects/Doc.md"),
        )
        .unwrap();
        s.reconcile();
        let events = next(&rx);
        assert!(events.iter().any(|e| matches!(e, VaultEvent::FileRenamed { from, to } if from == "Doc.md" && to == "Projects/Doc.md")), "{events:?}");
        assert_eq!(
            s.resolve_link("Doc#^blk").unwrap().unwrap().path,
            "Projects/Doc.md"
        );
    }
}
