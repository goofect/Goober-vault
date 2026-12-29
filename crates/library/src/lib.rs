//! The Encyclopedia Library (W8, D157; `docs/encyclopedia-library.md`).
//!
//! Reference works are read where they are and never written (E2). Their indexes are
//! derived, per user, under `<app data>/library/`, outside every vault (E1). Rust owns
//! parsing, search and ranking; callers send typed requests and never SQL. Nothing here
//! opens a network connection.
//!
//! Layers, bottom to top: domain (`normalize`, `paths`, `html`, `sanitize`, `rank`,
//! `citation`), store (`source`, `store`, `registry`, `indexer`), features (`search`,
//! `suggest`, `context`), and the [`Library`] facade.

pub mod citation;
pub mod context;
mod error;
pub mod html;
mod indexer;
pub mod normalize;
pub mod paths;
mod pdf;
mod pdf_brackets;
mod pdf_figures;
mod pdf_fonts;
mod pdf_glyphs;
mod pdf_paths;
mod pdf_table;
mod pdf_text;
pub mod rank;
pub mod registry;
pub mod sanitize;
pub mod search;
pub mod source;
pub mod store;
pub mod suggest;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub use citation::{RefTarget, parse_ref};
pub use context::{ContextMode, SuggestContext, note_context};
pub use error::{Error, Result};
pub use pdf::convert_pdf;
pub use rank::{MatchReason, RankingWeights};
pub use registry::{Mark, WorkInfo, WorkStatus};
pub use search::{LibraryHit, SearchRequest, SearchResult, SnippetPart};
pub use source::SourceFormat;
pub use suggest::{SuggestRequest, SuggestionGroup, Suggestions};

use indexer::Control;
use registry::Registry;
use search::WorkReader;

/// The library folder inside the app-data folder.
pub const LIBRARY_DIR: &str = "library";
const REGISTRY_FILE: &str = "library.sqlite";
const RANKING_FILE: &str = "ranking.json";
const DISK_BUDGET: &str = "disk_budget_bytes";

/// What the library reports while it works.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LibraryEvent {
    /// A work's status or counts changed; read the list again.
    WorkChanged {
        work_id: String,
        status: WorkStatus,
    },
    /// Indexing progress within one pass.
    Progress {
        work_id: String,
        pass: u8,
        #[ts(type = "number")]
        done: u64,
        #[ts(type = "number")]
        total: u64,
    },
    WorkRemoved {
        work_id: String,
    },
}

/// Receives library events. Any `Fn(LibraryEvent)` closure is one.
pub trait LibrarySink: Send + Sync + 'static {
    fn publish(&self, event: LibraryEvent);
}

impl<F: Fn(LibraryEvent) + Send + Sync + 'static> LibrarySink for F {
    fn publish(&self, event: LibraryEvent) {
        self(event)
    }
}

/// What adding a source would take, shown before indexing starts (spec section 4).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct SourceEstimate {
    pub name: String,
    pub format: SourceFormat,
    pub source_path: String,
    #[ts(type = "number")]
    pub entries: u64,
    #[ts(type = "number")]
    pub source_bytes: u64,
    /// A rough estimate until the L0 measurements replace it.
    #[ts(type = "number")]
    pub estimated_index_bytes: u64,
    #[ts(type = "number")]
    pub estimated_light_bytes: u64,
    #[ts(type = "number | null")]
    pub disk_budget_bytes: Option<u64>,
    pub over_budget: bool,
    pub license: Option<String>,
    pub attribution: Option<String>,
    /// The work this source is already in the library as.
    pub already_added: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, TS)]
pub struct AddWorkRequest {
    pub source_path: String,
    /// Index titles, aliases and leads only.
    #[serde(default)]
    pub light: bool,
    /// The vault the work is added from; it is enabled there.
    #[serde(default)]
    #[ts(optional)]
    pub vault_key: Option<String>,
}

/// An article for the reader. `html` is sanitized (E7).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct ArticleView {
    pub work_id: String,
    pub work_name: String,
    pub article_id: String,
    pub title: String,
    pub aliases: Vec<String>,
    pub lead: String,
    pub html: String,
    pub categories: Vec<String>,
    pub license: Option<String>,
    pub attribution: Option<String>,
    pub source_url: Option<String>,
    /// The `ref:` link that cites this article.
    pub href: String,
}

/// The lead of an article, for hover previews.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct ArticlePreview {
    pub work_id: String,
    pub work_name: String,
    pub article_id: String,
    pub title: String,
    pub lead: String,
}

pub(crate) struct Shared {
    pub(crate) root: PathBuf,
    pub(crate) registry: Mutex<Registry>,
    pub(crate) control: Mutex<Control>,
    pub(crate) changed: Condvar,
    pub(crate) sink: Box<dyn LibrarySink>,
}

/// The library: one per app, shared by every vault (E1).
pub struct Library {
    shared: Arc<Shared>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Library {
    /// Opens the library in `<app_data>/library`, starts the indexer, and resumes every
    /// work whose indexing did not finish.
    pub fn open(app_data: &Path, sink: impl LibrarySink) -> Result<Self> {
        Self::open_with(app_data, sink, true)
    }

    /// Opens the library; without `index`, works are searched but never indexed (the CLI).
    pub fn open_with(app_data: &Path, sink: impl LibrarySink, index: bool) -> Result<Self> {
        let root = notes_core::storage::usable_index_dir(&app_data.join(LIBRARY_DIR))?;
        let registry = Registry::open(&root.join(REGISTRY_FILE))?;
        let resume: Vec<String> = registry
            .works(None)?
            .into_iter()
            .filter(|work| {
                matches!(
                    work.status,
                    WorkStatus::Queued | WorkStatus::Indexing | WorkStatus::Unavailable
                )
            })
            .map(|work| work.id)
            .collect();
        let shared = Arc::new(Shared {
            root,
            registry: Mutex::new(registry),
            control: Mutex::new(Control::default()),
            changed: Condvar::new(),
            sink: Box::new(sink),
        });
        let worker = if index {
            shared.control.lock().unwrap().queue.extend(resume);
            let thread_shared = shared.clone();
            Some(
                std::thread::Builder::new()
                    .name("library-indexer".into())
                    .spawn(move || indexer::run(thread_shared))
                    .map_err(Error::io(&shared.root))?,
            )
        } else {
            None
        };
        Ok(Self {
            shared,
            worker: Mutex::new(worker),
        })
    }

    /// The library folder.
    pub fn root(&self) -> &Path {
        &self.shared.root
    }

    /// Refuses a vault that would hold the library (D50): the library never lives in a
    /// vault.
    pub fn check_outside(&self, vault_root: &Path) -> Result<()> {
        let vault = vault_root
            .canonicalize()
            .unwrap_or_else(|_| vault_root.to_path_buf());
        if self.shared.root.starts_with(&vault) {
            return Err(Error::InsideVault(self.shared.root.clone()));
        }
        Ok(())
    }

    fn registry(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.shared.registry.lock().unwrap()
    }

    fn work(&self, id: &str) -> Result<WorkInfo> {
        self.registry()
            .work(id, None)?
            .ok_or_else(|| Error::UnknownWork(id.to_string()))
    }

    fn enqueue(&self, id: &str) {
        let mut control = self.shared.control.lock().unwrap();
        control.paused.remove(id);
        if control.running.as_deref() == Some(id) {
            control.rerun.insert(id.to_string());
        } else if !control.queue.iter().any(|queued| queued == id) {
            control.queue.push_back(id.to_string());
        }
        drop(control);
        self.shared.changed.notify_all();
    }

    pub fn disk_budget(&self) -> Result<Option<u64>> {
        Ok(self
            .registry()
            .setting(DISK_BUDGET)?
            .and_then(|value| value.parse().ok()))
    }

    pub fn set_disk_budget(&self, bytes: Option<u64>) -> Result<()> {
        self.registry()
            .set_setting(DISK_BUDGET, bytes.map(|bytes| bytes.to_string()).as_deref())
    }

    /// Reads a source enough to show what adding it would take. Nothing is written.
    pub fn inspect(&self, source_path: &Path) -> Result<SourceEstimate> {
        let canonical = source_path.canonicalize().map_err(Error::io(source_path))?;
        let mut source = source::open(&canonical)?;
        let entries = source.entries(false)?;
        let mut source_bytes: u64 = entries.iter().map(|entry| entry.size).sum();
        // Rough until L0 measures it: the full-text index keeps a copy of the text, about
        // half of the source bytes for HTML; the lighter mode keeps titles and leads.
        let mut estimated_index_bytes = source_bytes / 2 + entries.len() as u64 * 1024;
        if source.format() == SourceFormat::Zim {
            // Compressed, and images are in it: the file size says little about the text.
            source_bytes = std::fs::metadata(&canonical)
                .map_err(Error::io(&canonical))?
                .len();
            estimated_index_bytes = entries.len() as u64 * 8 * 1024;
        }
        let estimated_light_bytes = entries.len() as u64 * 900;
        let disk_budget_bytes = self.disk_budget()?;
        let path = canonical.display().to_string();
        let meta = source.meta().clone();
        Ok(SourceEstimate {
            name: meta.name,
            format: source.format(),
            already_added: self.registry().by_source(&path)?,
            source_path: path,
            entries: entries.len() as u64,
            source_bytes,
            estimated_index_bytes,
            estimated_light_bytes,
            over_budget: disk_budget_bytes.is_some_and(|budget| estimated_index_bytes > budget),
            disk_budget_bytes,
            license: meta.license,
            attribution: meta.attribution,
        })
    }

    /// Adds a work and queues it for indexing. The source is only read.
    pub fn add_work(&self, request: &AddWorkRequest) -> Result<WorkInfo> {
        let estimate = self.inspect(Path::new(&request.source_path))?;
        if let Some(existing) = estimate.already_added {
            return Err(Error::AlreadyAdded(existing));
        }
        let source = source::open(Path::new(&estimate.source_path))?;
        let meta = source.meta().clone();
        let id = {
            let registry = self.registry();
            let id = registry.unique_id(&meta.name)?;
            registry.insert(&registry::NewWork {
                id: &id,
                name: &meta.name,
                format: source.format(),
                source_path: &estimate.source_path,
                source_bytes: estimate.source_bytes,
                light: request.light,
                license: meta.license.as_deref(),
                attribution: meta.attribution.as_deref(),
                source_url: meta.source_url.as_deref(),
                language: meta.language.as_deref(),
            })?;
            if let Some(vault_key) = &request.vault_key {
                registry.set_enabled(vault_key, &id, true)?;
            }
            id
        };
        self.enqueue(&id);
        self.shared.sink.publish(LibraryEvent::WorkChanged {
            work_id: id.clone(),
            status: WorkStatus::Queued,
        });
        self.registry()
            .work(&id, request.vault_key.as_deref())?
            .ok_or(Error::UnknownWork(id))
    }

    pub fn list(&self, vault_key: Option<&str>) -> Result<Vec<WorkInfo>> {
        self.registry().works(vault_key)
    }

    pub fn set_enabled(&self, vault_key: &str, work_id: &str, enabled: bool) -> Result<()> {
        self.work(work_id)?;
        self.registry().set_enabled(vault_key, work_id, enabled)
    }

    pub fn set_priority(&self, work_id: &str, priority: i32) -> Result<()> {
        self.work(work_id)?;
        self.registry()
            .set_priority(work_id, priority.clamp(-10, 10))
    }

    /// Switches a work between the full and the lighter mode, and indexes it again.
    pub fn set_light(&self, work_id: &str, light: bool) -> Result<()> {
        self.work(work_id)?;
        self.registry().set_light(work_id, light)?;
        self.enqueue(work_id);
        Ok(())
    }

    /// Pauses a work's indexing after the batch in progress.
    pub fn pause(&self, work_id: &str) -> Result<()> {
        let work = self.work(work_id)?;
        let mut control = self.shared.control.lock().unwrap();
        control.paused.insert(work_id.to_string());
        control.rerun.remove(work_id);
        let running = control.running.as_deref() == Some(work_id);
        drop(control);
        if !running && work.status != WorkStatus::Ready {
            self.registry()
                .set_status(work_id, WorkStatus::Paused, None)?;
            self.shared.sink.publish(LibraryEvent::WorkChanged {
                work_id: work_id.to_string(),
                status: WorkStatus::Paused,
            });
        }
        Ok(())
    }

    /// Resumes a paused work, or checks a work's source for changes and indexes what
    /// changed.
    pub fn resume(&self, work_id: &str) -> Result<()> {
        self.work(work_id)?;
        self.registry()
            .set_status(work_id, WorkStatus::Queued, None)?;
        self.enqueue(work_id);
        self.shared.sink.publish(LibraryEvent::WorkChanged {
            work_id: work_id.to_string(),
            status: WorkStatus::Queued,
        });
        Ok(())
    }

    /// Removes a work and deletes its index folder. The source is never touched.
    pub fn remove_work(&self, work_id: &str) -> Result<()> {
        self.work(work_id)?;
        let mut control = self.shared.control.lock().unwrap();
        control.cancelled.insert(work_id.to_string());
        control.queue.retain(|queued| queued != work_id);
        let deadline = Instant::now() + Duration::from_secs(30);
        while control.running.as_deref() == Some(work_id) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                control.cancelled.remove(work_id);
                return Err(Error::InvalidRequest(
                    "the work is still being indexed; try again".into(),
                ));
            }
            control = self.shared.changed.wait_timeout(control, left).unwrap().0;
        }
        drop(control);
        self.registry().remove(work_id)?;
        let folder = self.shared.root.join(work_id);
        if folder.starts_with(&self.shared.root) && folder != self.shared.root {
            match std::fs::remove_dir_all(&folder) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(Error::Io {
                        path: folder,
                        source: error,
                    });
                }
            }
        }
        let mut control = self.shared.control.lock().unwrap();
        control.cancelled.remove(work_id);
        control.paused.remove(work_id);
        drop(control);
        self.shared.sink.publish(LibraryEvent::WorkRemoved {
            work_id: work_id.to_string(),
        });
        Ok(())
    }

    /// Waits until nothing is queued or indexing. For tests and the CLI.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut control = self.shared.control.lock().unwrap();
        loop {
            if control.queue.is_empty() && control.running.is_none() {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            control = self.shared.changed.wait_timeout(control, left).unwrap().0;
        }
    }

    fn weights(&self) -> RankingWeights {
        RankingWeights::load(&self.shared.root.join(RANKING_FILE))
    }

    /// Read connections for the enabled works with an index, filtered by `only`.
    fn readers(&self, vault_key: Option<&str>, only: &[String]) -> Result<Vec<WorkReader>> {
        let works = self.list(vault_key)?;
        let mut readers = Vec::new();
        for info in works {
            if !info.enabled || (!only.is_empty() && !only.contains(&info.id)) {
                continue;
            }
            let path = self.shared.root.join(&info.id).join("index.sqlite");
            if let Ok(Some(index)) = store::WorkIndex::open_reader(&path) {
                readers.push(WorkReader { info, index });
            }
        }
        Ok(readers)
    }

    /// Searches every enabled work, including works still being indexed.
    pub fn search(&self, request: &SearchRequest) -> Result<SearchResult> {
        let readers = self.readers(request.vault_key.as_deref(), &request.works)?;
        let hits = search::search(&readers, request, &self.weights())?;
        let indexing = self
            .list(request.vault_key.as_deref())?
            .into_iter()
            .filter(|work| {
                work.enabled && matches!(work.status, WorkStatus::Queued | WorkStatus::Indexing)
            })
            .map(|work| work.id)
            .collect();
        Ok(SearchResult { hits, indexing })
    }

    /// Articles that match a note's context, grouped by topic.
    pub fn suggest(&self, request: &SuggestRequest) -> Result<Suggestions> {
        let readers = self.readers(request.vault_key.as_deref(), &[])?;
        let marks = match (&request.vault_key, &request.note_key) {
            (Some(vault), Some(note)) => self.registry().marks(vault, note)?,
            _ => Vec::new(),
        };
        suggest::suggest(&readers, request, &marks, &self.weights())
    }

    /// Pins, dismisses, or clears a mark on an article for one note (E4).
    pub fn mark(
        &self,
        vault_key: &str,
        note_key: &str,
        work_id: &str,
        article_id: &str,
        mark: Option<Mark>,
    ) -> Result<()> {
        self.work(work_id)?;
        self.registry()
            .set_mark(vault_key, note_key, work_id, article_id, mark)
    }

    fn reader(&self, work_id: &str) -> Result<(WorkInfo, store::WorkIndex)> {
        let info = self.work(work_id)?;
        let path = self.shared.root.join(work_id).join("index.sqlite");
        let index = store::WorkIndex::open_reader(&path)?
            .ok_or_else(|| Error::WorkUnavailable(info.name.clone()))?;
        Ok((info, index))
    }

    fn article_row(
        &self,
        work_id: &str,
        article_id: &str,
    ) -> Result<(WorkInfo, store::WorkIndex, store::ArticleRow)> {
        let (info, index) = self.reader(work_id)?;
        let row = index
            .find_article(article_id)?
            .ok_or_else(|| Error::UnknownArticle {
                work: work_id.to_string(),
                article: article_id.to_string(),
            })?;
        Ok((info, index, row))
    }

    /// An article for the reader: sanitized HTML read from the source on demand.
    pub fn article(&self, work_id: &str, article_id: &str) -> Result<ArticleView> {
        let (info, index, row) = self.article_row(work_id, article_id)?;
        let mut source = source::open(Path::new(&info.source_path))?;
        let document = source.read_document(&row.entry_key)?;
        let html = sanitize::reader_html(
            &document.html,
            &sanitize::DocumentPlace {
                work_id: info.id.clone(),
                dir: document.dir,
                id_root: document.id_root,
                exact_names: document.exact_names,
            },
        );
        Ok(ArticleView {
            href: sanitize::ref_href(&info.id, &row.article_id),
            aliases: index.aliases_of(row.rowid)?,
            work_id: info.id,
            work_name: info.name,
            article_id: row.article_id,
            title: row.title,
            lead: row.lead,
            html,
            categories: row.categories,
            license: row.license.or(info.license),
            attribution: info.attribution,
            source_url: row.source_url.or(info.source_url),
        })
    }

    /// The lead of the article a `ref:` link points to, or `None` when it does not
    /// resolve (unknown link, removed work, missing article).
    pub fn preview(&self, href: &str) -> Result<Option<ArticlePreview>> {
        let Some(target) = parse_ref(href) else {
            return Ok(None);
        };
        match self.article_row(&target.work_id, &target.article_id) {
            Ok((info, _, row)) => Ok(Some(ArticlePreview {
                work_id: info.id,
                work_name: info.name,
                article_id: row.article_id,
                title: row.title,
                lead: row.lead,
            })),
            Err(
                Error::UnknownWork(_) | Error::UnknownArticle { .. } | Error::WorkUnavailable(_),
            ) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The Markdown citation for an article (E3).
    pub fn citation(&self, work_id: &str, article_id: &str) -> Result<String> {
        let (info, _, row) = self.article_row(work_id, article_id)?;
        Ok(citation::citation(
            &row.title,
            &info.name,
            &info.id,
            &row.article_id,
        ))
    }

    /// The Markdown excerpt of an article's lead, with attribution and licence (E9).
    pub fn excerpt(&self, work_id: &str, article_id: &str) -> Result<String> {
        let (info, _, row) = self.article_row(work_id, article_id)?;
        let license = row.license.clone().or(info.license.clone());
        Ok(citation::excerpt(&citation::Excerpt {
            title: &row.title,
            work_name: &info.name,
            work_id: &info.id,
            article_id: &row.article_id,
            text: &row.lead,
            license: license.as_deref(),
            attribution: info.attribution.as_deref(),
        }))
    }

    /// An image inside a work, for the reader: `(bytes, content type)`.
    pub fn asset(&self, work_id: &str, path: &str) -> Result<(Vec<u8>, &'static str)> {
        let info = self.work(work_id)?;
        let normalize = if info.format == SourceFormat::Zim {
            paths::normalize_name
        } else {
            paths::normalize
        };
        let path = normalize(path)
            .ok_or_else(|| Error::InvalidRequest(format!("{path} is not a path in the work")))?;
        let content_type = paths::image_type(&path)
            .ok_or_else(|| Error::InvalidRequest(format!("{path} is not an image")))?;
        let mut source = source::open(Path::new(&info.source_path))?;
        Ok((source.read_asset(&path)?, content_type))
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        self.shared.control.lock().unwrap().shutdown = true;
        self.shared.changed.notify_all();
        if let Some(worker) = self.worker.lock().unwrap().take() {
            let _ = worker.join();
        }
    }
}
