//! Thin Tauri Host API over the window-independent notes-core.

pub mod bindings;
mod constructor_create {
    use tauri::State;
    use tauri::async_runtime::spawn_blocking;

    use crate::{AppState, HostResult};

    #[tauri::command]
    pub(super) async fn constructor_schema_hints(
        source_path: String,
        editor_position: u32,
        state: State<'_, AppState>,
    ) -> HostResult<Vec<String>> {
        let session = state.session()?;
        Ok(
            spawn_blocking(move || session.constructor_schema_hints(&source_path, editor_position))
                .await??,
        )
    }

    #[tauri::command]
    pub(super) async fn constructor_create(
        schema_id: String,
        title: String,
        state: State<'_, AppState>,
    ) -> HostResult<String> {
        let session = state.session()?;
        Ok(spawn_blocking(move || session.create_constructor_note(&schema_id, &title)).await??)
    }
}
mod constructors;
mod drafts;
mod extensions;
mod free_form_css;
mod property_links {
    use tauri::State;
    use tauri::async_runtime::spawn_blocking;

    use crate::{AppState, HostResult, LinkSuggestion};

    #[tauri::command]
    pub async fn link_suggest_for_property(
        current_note: String,
        field: String,
        query: String,
        limit: usize,
        state: State<'_, AppState>,
    ) -> HostResult<Vec<LinkSuggestion>> {
        let session = state.session()?;
        Ok(spawn_blocking(move || {
            session.suggest_links_for_property(&current_note, &field, &query, limit.min(200))
        })
        .await??)
    }
}
mod view_commands {
    use tauri::State;
    use tauri::async_runtime::spawn_blocking;

    use crate::{AppState, HostResult};

    #[tauri::command]
    pub async fn layout_panel_view_save(
        request: notes_core::views::LayoutPanelViewSaveRequest,
        state: State<'_, AppState>,
    ) -> HostResult<notes_core::views::SavedViewDocument> {
        let session = state.session()?;
        Ok(spawn_blocking(move || session.save_layout_panel_view(request)).await??)
    }
}
mod identity_review_commands {
    use tauri::State;
    use tauri::async_runtime::spawn_blocking;

    use crate::{AppState, HostResult};

    #[tauri::command]
    pub async fn note_identity_dismiss(
        note_id: String,
        candidate_paths: Vec<String>,
        state: State<'_, AppState>,
    ) -> HostResult<()> {
        let session = state.session()?;
        Ok(
            spawn_blocking(move || {
                session.dismiss_note_identity_review(&note_id, &candidate_paths)
            })
            .await??,
        )
    }

    #[tauri::command]
    pub async fn block_identity_dismiss_review(
        block_id: String,
        candidate_ids: Vec<String>,
        state: State<'_, AppState>,
    ) -> HostResult<()> {
        let session = state.session()?;
        Ok(spawn_blocking(move || {
            session.dismiss_identity_review_for_candidates(&block_id, &candidate_ids)
        })
        .await??)
    }
}
mod shell_theme;
mod workspace_state;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use notes_core::catalog::{
    AppPropertyRestore, AppPropertyState, AppPropertyWrite, CatalogDeviceState, CatalogSyncState,
};
use notes_core::identity::DuplicateChoice;
use notes_core::metadata::{
    EffectiveProperty, PortableEdit, PropertyInspector, PropertyMoveOutcome, PropertyMoveRequest,
    PropertyPatch, PropertyTarget, SchemaOutcome, SchemaStatus,
};
use notes_core::source_offset::{SourceEdit, apply_editor_batches};
use notes_core::storage::SyncSettings;
use notes_core::transfer::{BackupOptions, BackupReport, ImportReport};
use notes_core::{
    Backlink, BlockMoveDestination, BlockMoveFinish, BlockMovePlan, BlockMovePlanSummary,
    BlockMoveReport, BlockRef, Diagnostic, EmbedSlice, EntryKind, IncompleteBlockMove,
    LinkSuggestion, LinkTarget, NoteAnchors, NoteBlocks, NoteIdentityReview, NoteSource, NoteState,
    PropertyKey, QueryPage, QueryRequest, QuerySubscription, RenameReport, RenderedNote, Revision,
    SaveOutcome, SessionStorage, TagCount, TreeEntry, VaultEvent, VaultInfo, VaultSession,
};
use serde::Serialize;
use serde_json::Value;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
use tauri::async_runtime::spawn_blocking;
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use ts_rs::TS;

use crate::drafts::{DraftRestoreOutcome, DraftStore};

const CLOSE_REQUESTED_EVENT: &str = "host://close-requested";
/// The window whose frame and zoom are kept in workspace state (D31).
const MAIN_WINDOW: &str = "main";
/// How long the window must stay still before its frame is saved.
const WINDOW_FRAME_QUIET: std::time::Duration = std::time::Duration::from_millis(400);

#[derive(Clone, Debug, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CloseRequestKind {
    Window,
    App,
}

#[derive(Clone, Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename = "CloseRequest")]
pub struct CloseRequest {
    /// Monotonic ID used to complete or cancel this request.
    #[ts(type = "number")]
    pub request_id: u64,
    pub kind: CloseRequestKind,
}

/// The error shape every command returns: a stable code plus words a person can read.
#[derive(Debug, Serialize, TS)]
pub struct HostError {
    code: &'static str,
    message: String,
}

impl From<notes_core::Error> for HostError {
    fn from(e: notes_core::Error) -> Self {
        HostError {
            code: e.code(),
            message: e.to_string(),
        }
    }
}

impl From<notes_core::view_block::ViewBlockError> for HostError {
    fn from(e: notes_core::view_block::ViewBlockError) -> Self {
        HostError {
            code: e.code(),
            message: e.to_string(),
        }
    }
}

impl From<tauri::Error> for HostError {
    fn from(e: tauri::Error) -> Self {
        HostError {
            code: "internal",
            message: e.to_string(),
        }
    }
}

fn no_vault() -> HostError {
    HostError {
        code: "no_vault",
        message: "No folder is open.".into(),
    }
}

type HostResult<T> = Result<T, HostError>;
type Subscribers = Arc<Mutex<Vec<Channel<VaultEnvelope>>>>;

/// A vault event with the generation of the vault session that produced it. Every
/// `vault_open` starts a new, higher generation; the client drops events from older ones,
/// so a session still finishing work after a folder switch cannot reach the new vault's
/// screens.
#[derive(Clone, Debug, Serialize, TS)]
pub struct VaultEnvelope {
    #[ts(type = "number")]
    pub generation: u64,
    pub event: VaultEvent,
}

/// What `vault_open` returns: the vault and the generation its events and results carry.
#[derive(Debug, Serialize, TS)]
pub struct OpenedVault {
    pub info: VaultInfo,
    /// The core's stable key for this vault's device-local stores.
    pub vault_key: String,
    #[ts(type = "number")]
    pub generation: u64,
    /// No local folder could hold the index and drafts: the vault is open read-only with
    /// an in-memory index, and nothing is saved (D66).
    pub read_only: bool,
}

/// The tree, totals and diagnostics of one vault session, read together.
#[derive(Debug, Serialize, TS)]
pub struct VaultSnapshot {
    #[ts(type = "number")]
    pub generation: u64,
    pub info: VaultInfo,
    pub entries: Vec<TreeEntry>,
    pub diagnostics: Vec<Diagnostic>,
}

/// An embed's target and, for a note, its rendered content, from one vault session.
#[derive(Debug, Serialize, TS)]
pub struct EmbedLoad {
    pub target: LinkTarget,
    pub note: Option<RenderedNote>,
    pub slice: Option<EmbedSlice>,
}

#[derive(Clone)]
struct ActiveVault {
    session: Arc<VaultSession>,
    /// None when the vault is open read-only (D66).
    drafts: Option<Arc<DraftStore>>,
    /// The draft store's file, for the optional drafts item in a workspace backup.
    draft_path: Option<PathBuf>,
    /// The vault ID (D67), recorded with a draft snapshot so it is restored only into a
    /// vault with that ID (D61).
    vault_identity: String,
    /// Window preferences under this vault's device-local store. No disk path in D66.
    workspace_state: Arc<workspace_state::WorkspaceStateStore>,
    generation: u64,
    /// What the last invocation of each extension reported.
    extension_log: Arc<extensions::Log>,
}

#[derive(Clone)]
struct VaultImage {
    path: PathBuf,
    root: PathBuf,
    content_type: &'static str,
}

#[derive(Default)]
struct ImageRegistry {
    generation: u64,
    next_id: u64,
    by_id: HashMap<u64, VaultImage>,
    by_path: HashMap<PathBuf, u64>,
}

impl ImageRegistry {
    fn begin_vault(&mut self, generation: u64) {
        self.generation = generation;
        self.by_id.clear();
        self.by_path.clear();
    }

    fn register(&mut self, generation: u64, image: VaultImage) -> HostResult<u64> {
        if generation != self.generation {
            return Err(HostError {
                code: "vault_changed",
                message: "The open folder changed while the image was loading.".into(),
            });
        }
        if let Some(id) = self.by_path.get(&image.path) {
            return Ok(*id);
        }
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let id = self.next_id;
        self.by_path.insert(image.path.clone(), id);
        self.by_id.insert(id, image);
        Ok(id)
    }

    fn get(&self, generation: u64, id: u64) -> Option<VaultImage> {
        (generation == self.generation)
            .then(|| self.by_id.get(&id).cloned())
            .flatten()
    }
}

enum CloseTarget {
    Window(String),
    App,
}

struct PendingClose {
    request_id: u64,
    target: CloseTarget,
}

#[derive(Default)]
struct CloseCoordinator {
    next_request_id: u64,
    pending: Option<PendingClose>,
    approved_window_close: Option<String>,
    approved_exit: bool,
    guard_enabled: bool,
}

#[derive(Debug, Serialize, TS)]
pub struct Metrics {
    /// From process start to the UI's first paint, once the UI has reported it.
    startup_ms: Option<f64>,
    /// Resident memory of the core process only. On macOS the web view's own processes
    /// are separate; scripts/measure-macos.sh adds them up.
    #[ts(type = "number")]
    core_rss_bytes: u64,
}

pub struct AppState {
    started: Instant,
    ready_ms: Mutex<Option<f64>>,
    active_vault: RwLock<Option<ActiveVault>>,
    subscribers: Subscribers,
    /// The last generation handed out by `vault_open`.
    generations: AtomicU64,
    close: Mutex<CloseCoordinator>,
    images: Mutex<ImageRegistry>,
    /// The consumer holds one dry-run block move plan until commit or replacement.
    move_plan: Mutex<Option<(u64, BlockMovePlan)>>,
    /// A folder chosen for the stores this session that could not be remembered in
    /// `sync.json`, because the app-data folder holding it is unwritable (D66).
    chosen_data_dir: Mutex<Option<PathBuf>>,
    /// The page zoom now applied to the main window, in percent.
    applied_zoom: Mutex<u16>,
    /// The vault generation whose stored window frame has been applied. Frames are
    /// saved only for that generation, so a move made before a vault's own frame is
    /// restored is never written into it.
    frame_restored_for: AtomicU64,
    /// Wakes the window-frame saver after a move or resize.
    frame_changed: std::sync::mpsc::Sender<()>,
}

impl AppState {
    fn active_vault(&self) -> HostResult<ActiveVault> {
        self.active_vault
            .read()
            .unwrap()
            .clone()
            .ok_or_else(no_vault)
    }

    fn session(&self) -> HostResult<Arc<VaultSession>> {
        Ok(self.active_vault()?.session)
    }

    fn drafts(&self) -> HostResult<Arc<DraftStore>> {
        self.active_vault()?.drafts.ok_or_else(read_only)
    }

    fn emit(&self, generation: u64, event: VaultEvent) {
        send(&self.subscribers, generation, vec![event]);
    }
}

fn send(subscribers: &Subscribers, generation: u64, events: Vec<VaultEvent>) {
    if let Ok(mut channels) = subscribers.lock() {
        for event in events {
            let envelope = VaultEnvelope { generation, event };
            channels.retain(|channel| channel.send(envelope.clone()).is_ok());
        }
    }
}

fn read_only() -> HostError {
    HostError {
        code: "read_only",
        message: "This vault is open read-only: no local folder can hold its index and drafts."
            .into(),
    }
}

fn vault_changed() -> HostError {
    HostError {
        code: "vault_changed",
        message: "Another folder was opened meanwhile.".into(),
    }
}

fn require_current_generation(active_generation: u64, requested_generation: u64) -> HostResult<()> {
    if active_generation == requested_generation {
        Ok(())
    } else {
        Err(vault_changed())
    }
}

/// The draft store's file in a vault's store folder.
const DRAFTS_FILE: &str = "drafts.sqlite";

/// The folder for this device's per-vault stores (D66, D67): the one chosen in
/// `sync.json`, or the local, non-roaming app-data folder. Each vault gets
/// `vaults/<vault_id>/` inside it. An unusable folder asks the person for a local one
/// (`index_location_needed`).
fn data_dir(app_data: &Path, chosen_this_session: Option<PathBuf>) -> HostResult<PathBuf> {
    let chosen = chosen_this_session
        .or_else(|| SyncSettings::load(app_data).index_location)
        .unwrap_or_else(|| app_data.to_path_buf());
    notes_core::storage::usable_index_dir(&chosen).map_err(|error| index_location_needed(&error))
}

fn index_location_needed(error: &dyn std::fmt::Display) -> HostError {
    HostError {
        code: "index_location_needed",
        message: format!(
            "The folder for this device's index and drafts cannot be used ({error}). Choose a local folder."
        ),
    }
}

/// Remembers a local folder for the index and drafts in `sync.json` (D66), after
/// checking it can be used, and is not inside `vault`, the folder being opened. When
/// `sync.json` cannot be written (the app-data folder is the one that failed), the folder
/// is still used for the rest of this session.
#[tauri::command]
async fn index_location_set(
    path: String,
    vault: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<()> {
    let app_data = app.path().app_local_data_dir()?;
    let usable = spawn_blocking(move || {
        // Checked before anything is created or probed there: nothing is written into
        // the vault. The picker returns an existing folder; a missing one is checked by
        // its nearest existing ancestor.
        let chosen = Path::new(&path);
        let vault_root = vault.and_then(|vault| Path::new(&vault).canonicalize().ok());
        let existing = chosen.ancestors().find_map(|dir| dir.canonicalize().ok());
        if let (Some(root), Some(existing)) = (vault_root, existing)
            && existing.starts_with(&root)
        {
            return Err(index_location_needed(&notes_core::Error::IndexInsideVault(
                chosen.to_path_buf(),
            )));
        }
        let usable = notes_core::storage::usable_index_dir(chosen)
            .map_err(|error| index_location_needed(&error))?;
        let remembered = notes_core::storage::remember_index_location(&app_data, &usable);
        Ok::<_, HostError>((usable, remembered.is_ok()))
    })
    .await??;
    let (usable, remembered) = usable;
    *state.chosen_data_dir.lock().unwrap() = (!remembered).then_some(usable);
    Ok(())
}

/// Rescans the open vault's files. In a read-only vault this is the Refresh action, a
/// full in-memory rescan (D69).
#[tauri::command]
fn vault_refresh(state: State<'_, AppState>) -> HostResult<()> {
    state.session()?.reconcile();
    Ok(())
}

/// Explicitly backs up and recreates an unusable synced vault identity (D77).
#[tauri::command]
fn vault_identity_recreate(
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<Option<String>> {
    let active = state.active_vault()?;
    if active.generation != generation {
        return Err(vault_changed());
    }
    active
        .session
        .backup_and_recreate_vault_identity()
        .map_err(HostError::from)
}

#[tauri::command]
async fn vault_open(
    path: String,
    duplicate: Option<String>,
    read_only: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<OpenedVault> {
    let app_data = app.path().app_local_data_dir()?;
    let duplicate = match duplicate.as_deref() {
        None => None,
        Some("copy") => Some(DuplicateChoice::Copy),
        Some("move") => Some(DuplicateChoice::Move),
        Some(_) => {
            return Err(HostError {
                code: "invalid_argument",
                message: "duplicate must be \"copy\" or \"move\".".into(),
            });
        }
    };
    let read_only = read_only.unwrap_or(false);
    let chosen_data_dir = state.chosen_data_dir.lock().unwrap().clone();
    let subscribers = state.subscribers.clone();
    let generation = state.generations.fetch_add(1, Ordering::SeqCst) + 1;
    let mut active = spawn_blocking(move || {
        let storage = if read_only {
            // The person declined to choose a folder: open with nothing written (D66).
            SessionStorage {
                data_dir: app_data.clone(),
                settings_dir: Some(app_data.clone()),
                read_only: true,
                ..SessionStorage::default()
            }
        } else {
            SessionStorage {
                data_dir: data_dir(&app_data, chosen_data_dir)?,
                settings_dir: Some(app_data.clone()),
                duplicate,
                read_only: false,
            }
        };
        let session = VaultSession::open_with(path, &storage, move |events| {
            send(&subscribers, generation, events)
        })
        .map_err(|error| match error {
            // The chosen folder cannot hold this vault's stores: ask for another (D66).
            notes_core::Error::IndexInsideVault(_) | notes_core::Error::IndexOnNetworkDrive(_) => {
                index_location_needed(&error)
            }
            error => HostError::from(error),
        })?;
        session.watch()?;
        let vault_identity = session.vault_key().to_string();
        let draft_path = session.store_dir().map(|dir| dir.join(DRAFTS_FILE));
        let drafts = match &draft_path {
            Some(path) => Some(Arc::new(DraftStore::open(path)?)),
            None => None,
        };
        let workspace_state = Arc::new(workspace_state::WorkspaceStateStore::for_store_dir(
            session.store_dir(),
        ));
        Ok::<_, HostError>(ActiveVault {
            session: Arc::new(session),
            drafts,
            draft_path,
            vault_identity,
            workspace_state,
            extension_log: Default::default(),
            generation: 0,
        })
    })
    .await??;

    active.generation = generation;
    let session = active.session.clone();
    let info = session.info();
    let vault_key = session.vault_key().to_string();
    let index_rebuilt = session.opened.rebuilt.clone();
    {
        let mut current = state.active_vault.write().unwrap();
        // Two opens raced and a later one already won: this one is dropped.
        if current.as_ref().is_some_and(|a| a.generation > generation) {
            return Err(vault_changed());
        }
        state.images.lock().unwrap().begin_vault(generation);
        *state.move_plan.lock().unwrap() = None;
        *current = Some(active);
    }
    restore_window(&app, generation).await;
    state.emit(
        generation,
        VaultEvent::Opened {
            info: info.clone(),
            index_rebuilt,
        },
    );
    state.emit(
        generation,
        VaultEvent::CatalogSyncUpdated {
            state: session.catalog_sync_state(),
        },
    );
    // A rename finished while opening is reported like one finished in the session (D141).
    for (from, to) in session.recovered.iter().flat_map(|report| &report.moved) {
        state.emit(
            generation,
            VaultEvent::FileRenamed {
                from: from.clone(),
                to: to.clone(),
                in_app: true,
            },
        );
    }
    let recovered_moves = session
        .recovered_block_moves
        .iter()
        .filter_map(|report| session.block_move_report(&report.move_id))
        .collect::<Vec<_>>();
    for report in recovered_moves {
        state.emit(
            generation,
            VaultEvent::BlockMoveUpdated {
                report: Box::new(report),
            },
        );
    }
    let schema_session = session.clone();
    let schema_status = spawn_blocking(move || schema_session.schema_status()).await??;
    state.emit(
        generation,
        VaultEvent::SchemaStatusUpdated {
            statuses: schema_status,
        },
    );
    Ok(OpenedVault {
        info,
        vault_key,
        generation,
        read_only,
    })
}

/// The tree, totals and diagnostics, all from the same vault session.
#[tauri::command]
async fn vault_snapshot(state: State<'_, AppState>) -> HostResult<VaultSnapshot> {
    let active = state.active_vault()?;
    let session = active.session;
    Ok(spawn_blocking(move || VaultSnapshot {
        generation: active.generation,
        info: session.info(),
        entries: session.entries(),
        diagnostics: session.diagnostics(),
    })
    .await?)
}

/// Resolves an embed and renders it if it is a note, in one vault session, so a folder
/// switch between the two steps cannot mix vaults.
#[tauri::command]
async fn embed_load(
    target: String,
    current_path: String,
    state: State<'_, AppState>,
) -> HostResult<Option<EmbedLoad>> {
    let session = state.session()?;
    Ok(
        spawn_blocking(move || -> notes_core::Result<Option<EmbedLoad>> {
            let target = if target.starts_with('#') {
                format!("{current_path}{target}")
            } else {
                target
            };
            let fragment = target
                .split('|')
                .next()
                .and_then(|target| target.split_once('#').map(|(_, fragment)| fragment));
            let Some(mut target) = session.resolve_link(&target)? else {
                return Ok(None);
            };
            let slice = if session.note_kind(&target.path) == Some(EntryKind::Note) {
                fragment
                    .map(|fragment| session.embed_slice(&target.path, fragment))
                    .transpose()?
                    .flatten()
            } else {
                None
            };
            if let Some(line) = slice.as_ref().and_then(|slice| slice.line) {
                target.line = Some(line);
                target.fragment_missing = false;
            }
            let note = if session.note_kind(&target.path) == Some(EntryKind::Note) {
                Some(session.render_note(&target.path)?)
            } else {
                None
            };
            Ok(Some(EmbedLoad {
                target,
                note,
                slice,
            }))
        })
        .await??,
    )
}

#[tauri::command]
async fn tree_list(state: State<'_, AppState>) -> HostResult<Vec<TreeEntry>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.entries()).await?)
}

#[tauri::command]
async fn vault_info(state: State<'_, AppState>) -> HostResult<VaultInfo> {
    Ok(state.session()?.info())
}

#[tauri::command]
async fn vault_diagnostics(state: State<'_, AppState>) -> HostResult<Vec<Diagnostic>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.diagnostics()).await?)
}

#[tauri::command]
async fn workspace_problems(
    today: String,
    state: State<'_, AppState>,
) -> HostResult<Vec<notes_core::metadata::WorkspaceProblem>> {
    let active = state.active_vault()?;
    let session = active.session.clone();
    let extensions = extensions::Extensions::new(active.session, active.extension_log);
    Ok(spawn_blocking(move || {
        let mut problems = session.workspace_problems(&today)?;
        problems.extend(extensions.problems());
        problems.extend(free_form_css::problems(&session));
        Ok::<_, notes_core::Error>(problems)
    })
    .await??)
}

#[tauri::command]
async fn workspace_conflicts(
    state: State<'_, AppState>,
) -> HostResult<Vec<notes_core::metadata::WorkspaceConflict>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.workspace_conflicts()).await??)
}

#[tauri::command]
async fn note_identity_reviews(state: State<'_, AppState>) -> HostResult<Vec<NoteIdentityReview>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.note_identity_reviews()).await??)
}

#[tauri::command]
async fn note_identity_id(path: String, state: State<'_, AppState>) -> HostResult<Option<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.note_identity_id(&path)).await??)
}

#[tauri::command]
async fn note_schema_ids(path: String, state: State<'_, AppState>) -> HostResult<Vec<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.note_schema_ids(&path)).await??)
}

#[tauri::command]
async fn note_identity_path(
    note_id: String,
    state: State<'_, AppState>,
) -> HostResult<Option<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.note_identity_path(&note_id)).await??)
}

#[tauri::command]
async fn note_identity_relink(
    from_path: String,
    to_path: String,
    state: State<'_, AppState>,
) -> HostResult<String> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.relink_note_identity(&from_path, &to_path)).await??)
}

#[tauri::command]
async fn note_render(path: String, state: State<'_, AppState>) -> HostResult<RenderedNote> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.render_note(&path)).await??)
}

/// Opens or restarts the live parse for an editor session (7.2, D44). `source` is the
/// session's exact text when it is not the file on disk.
#[tauri::command]
async fn live_open(
    key: String,
    path: String,
    source: Option<String>,
    revision: u32,
    state: State<'_, AppState>,
) -> HostResult<notes_core::live::LiveParse> {
    let session = state.session()?;
    Ok(
        spawn_blocking(move || session.live_open(&key, &path, source.as_deref(), revision))
            .await??,
    )
}

/// Feeds an editor session's coalesced edit batches and returns the reparsed blocks,
/// tagged with `revision` (D44).
#[tauri::command]
async fn live_edit(
    key: String,
    revision: u32,
    batches: Vec<Vec<SourceEdit>>,
    state: State<'_, AppState>,
) -> HostResult<notes_core::live::LiveParse> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.live_edit(&key, revision, &batches)).await??)
}

#[tauri::command]
async fn block_identity_path(
    block_id: String,
    state: State<'_, AppState>,
) -> HostResult<Option<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.block_identity_path(&block_id)).await??)
}

/// Resolves an unanchored block mirror against the source held by its live session.
#[tauri::command]
async fn live_block_ordinal(
    key: String,
    path: String,
    block_id: String,
    state: State<'_, AppState>,
) -> HostResult<(u32, Option<u32>)> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.live_block_ordinal(&key, &path, &block_id)).await??)
}

#[tauri::command]
fn live_close(key: String, state: State<'_, AppState>) -> HostResult<()> {
    state.session()?.live_close(&key);
    Ok(())
}

/// Runs a fenced `view` block from the open session's live document (6.3).
#[tauri::command]
async fn view_block_run(
    request: notes_core::view_block::ViewBlockRequest,
    state: State<'_, AppState>,
) -> HostResult<notes_core::view_block::ViewBlockResult> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.run_view_block(&request)).await??)
}

/// Save as view on an inline view block (D99): a new file with a generated ID.
#[tauri::command]
async fn view_block_save(
    request: notes_core::view_block::ViewBlockSaveRequest,
    state: State<'_, AppState>,
) -> HostResult<notes_core::views::SavedViewDocument> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.save_view_block(&request)).await??)
}

#[tauri::command]
async fn note_read(path: String, state: State<'_, AppState>) -> HostResult<NoteSource> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.read_note_source(&path)).await??)
}

#[tauri::command]
async fn note_check(
    path: String,
    base: Revision,
    state: State<'_, AppState>,
) -> HostResult<NoteState> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.check_note(&path, &base)).await??)
}

#[tauri::command]
async fn note_save(
    path: String,
    text: String,
    base: Revision,
    state: State<'_, AppState>,
) -> HostResult<SaveOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.save_note(&path, &text, &base)).await??)
}

#[tauri::command]
async fn note_save_edits(
    path: String,
    batches: Vec<Vec<SourceEdit>>,
    base: Revision,
    state: State<'_, AppState>,
) -> HostResult<SaveOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.save_note_edits(&path, &batches, &base)).await??)
}

#[tauri::command]
async fn note_apply_edits(source: String, batches: Vec<Vec<SourceEdit>>) -> HostResult<String> {
    Ok(spawn_blocking(move || {
        apply_editor_batches(&source, &batches)
            .map_err(|error| notes_core::Error::UnsafePatch(error.to_string()))
    })
    .await??)
}

#[tauri::command]
async fn property_effective(
    block_id: String,
    today: String,
    state: State<'_, AppState>,
) -> HostResult<Vec<EffectiveProperty>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.effective_properties(&block_id, &today)).await??)
}

#[tauri::command]
async fn property_inspector(
    path: String,
    line: Option<u32>,
    target: Option<PropertyTarget>,
    today: String,
    state: State<'_, AppState>,
) -> HostResult<PropertyInspector> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.property_inspector(&path, line, target, &today)).await??)
}

#[tauri::command]
async fn rule_failure_summaries(
    today: String,
    state: State<'_, AppState>,
) -> HostResult<Vec<notes_core::derivations::RuleFailureSummary>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.rule_failure_summaries(&today)).await??)
}

#[tauri::command]
async fn typed_query(request: QueryRequest, state: State<'_, AppState>) -> HostResult<QueryPage> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.query(&request)).await??)
}

#[tauri::command]
async fn query_subscribe(
    request: QueryRequest,
    state: State<'_, AppState>,
) -> HostResult<QuerySubscription> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.query_subscribe(request)).await??)
}

#[tauri::command]
async fn query_unsubscribe(
    subscription_id: String,
    state: State<'_, AppState>,
) -> HostResult<bool> {
    Ok(state.session()?.query_unsubscribe(&subscription_id))
}

#[tauri::command]
async fn workspace_state_read(
    state: State<'_, AppState>,
) -> HostResult<workspace_state::WorkspaceState> {
    let store = state.active_vault()?.workspace_state;
    spawn_blocking(move || store.read()).await?
}

#[tauri::command]
async fn workspace_state_write(
    vault_key: String,
    generation: u64,
    value: workspace_state::WorkspaceState,
    state: State<'_, AppState>,
) -> HostResult<workspace_state::WorkspaceState> {
    let active = state.active_vault()?;
    if active.generation != generation || active.vault_identity != vault_key {
        return Err(vault_changed());
    }
    let store = active.workspace_state;
    spawn_blocking(move || store.write(value)).await?
}

#[tauri::command]
async fn saved_views_list(
    state: State<'_, AppState>,
) -> HostResult<notes_core::views::SavedViewRegistry> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.saved_views()).await??)
}

#[tauri::command]
async fn layouts_list(
    state: State<'_, AppState>,
) -> HostResult<notes_core::layouts::LayoutRegistry> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.layouts()).await?)
}

#[tauri::command]
async fn keymap_read(state: State<'_, AppState>) -> HostResult<notes_core::keymap::KeymapFile> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.keymap()).await?)
}

#[tauri::command]
async fn layout_save(
    request: notes_core::layouts::LayoutSaveRequest,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<notes_core::layouts::LayoutDocument> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || session.save_layout(request)).await??)
}

#[tauri::command]
async fn layout_save_text(
    request: notes_core::layouts::LayoutSaveTextRequest,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<notes_core::layouts::LayoutDocument> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || session.save_layout_text(request)).await??)
}

#[tauri::command]
async fn saved_view_read(
    id: String,
    state: State<'_, AppState>,
) -> HostResult<notes_core::views::SavedViewDocument> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.read_saved_view(&id)).await??)
}

#[tauri::command]
async fn saved_view_run(
    request: notes_core::views::SavedViewRequest,
    state: State<'_, AppState>,
) -> HostResult<notes_core::views::SavedViewResult> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.run_saved_view(&request)).await??)
}

#[tauri::command]
async fn layout_panel_view_run(
    request: notes_core::views::LayoutPanelViewRequest,
    state: State<'_, AppState>,
) -> HostResult<notes_core::views::SavedViewResult> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.run_layout_panel_view(&request)).await??)
}

#[tauri::command]
async fn saved_view_write_back(
    request: notes_core::views::SavedViewWriteBack,
    state: State<'_, AppState>,
) -> HostResult<notes_core::views::SavedViewWriteBackOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.saved_view_write_back(request)).await??)
}

#[tauri::command]
async fn property_app(
    entity: String,
    key: String,
    state: State<'_, AppState>,
) -> HostResult<AppPropertyState> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.app_property(&entity, &key)).await??)
}

#[tauri::command]
async fn property_app_set(
    entity: String,
    key: String,
    value: Value,
    expected_heads: Vec<String>,
    state: State<'_, AppState>,
) -> HostResult<AppPropertyState> {
    let session = state.session()?;
    Ok(
        spawn_blocking(move || session.set_app_property(&entity, &key, value, &expected_heads))
            .await??,
    )
}

#[tauri::command]
async fn property_app_set_batch(
    entity: String,
    writes: Vec<AppPropertyWrite>,
    state: State<'_, AppState>,
) -> HostResult<Vec<AppPropertyState>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.set_app_properties(&entity, &writes)).await??)
}

/// Undo or redo of app-only values on an open note (D22).
#[tauri::command]
async fn property_app_restore(
    entity: String,
    restores: Vec<AppPropertyRestore>,
    state: State<'_, AppState>,
) -> HostResult<Vec<AppPropertyState>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.restore_app_properties(&entity, &restores)).await??)
}

#[tauri::command]
async fn property_app_resolve(
    entity: String,
    key: String,
    present: bool,
    value: Value,
    competing_heads: Vec<String>,
    state: State<'_, AppState>,
) -> HostResult<AppPropertyState> {
    let session = state.session()?;
    Ok(spawn_blocking(move || {
        session.resolve_app_property(&entity, &key, present, value, &competing_heads)
    })
    .await??)
}

#[tauri::command]
async fn property_patch(
    path: String,
    base: Revision,
    target: PropertyTarget,
    key: String,
    patch: PropertyPatch,
    state: State<'_, AppState>,
) -> HostResult<SaveOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.patch_property(&path, &base, target, &key, patch)).await??)
}

#[tauri::command]
async fn property_patch_preview(
    path: String,
    base: Revision,
    source: String,
    target: PropertyTarget,
    key: String,
    patch: PropertyPatch,
    state: State<'_, AppState>,
) -> HostResult<Option<Vec<SourceEdit>>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || {
        session.preview_property_patch(&path, &base, &source, target, &key, patch)
    })
    .await??)
}

#[tauri::command]
async fn property_promote(
    path: String,
    base: Revision,
    target: PropertyTarget,
    key: String,
    expected_heads: Vec<String>,
    state: State<'_, AppState>,
) -> HostResult<SaveOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || {
        session.promote_property(&path, &base, target, &key, &expected_heads)
    })
    .await??)
}

#[tauri::command]
async fn property_demote(
    path: String,
    base: Revision,
    target: PropertyTarget,
    key: String,
    expected_heads: Vec<String>,
    state: State<'_, AppState>,
) -> HostResult<SaveOutcome> {
    let session = state.session()?;
    Ok(
        spawn_blocking(move || {
            session.demote_property(&path, &base, target, &key, &expected_heads)
        })
        .await??,
    )
}

#[tauri::command]
async fn property_move(
    request: PropertyMoveRequest,
    state: State<'_, AppState>,
) -> HostResult<PropertyMoveOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.move_property_value(request)).await??)
}

#[tauri::command]
async fn task_toggle(
    path: String,
    base: Revision,
    block_id: String,
    state: State<'_, AppState>,
) -> HostResult<SaveOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.toggle_task(&path, &base, &block_id)).await??)
}

#[tauri::command]
async fn block_identity_reviews(
    state: State<'_, AppState>,
) -> HostResult<Vec<notes_core::index::IdentityReview>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.identity_reviews()).await?)
}

#[tauri::command]
async fn block_identity_relink(
    block_id: String,
    candidate_id: String,
    state: State<'_, AppState>,
) -> HostResult<String> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.confirm_identity_relink(&block_id, &candidate_id)).await??)
}

#[tauri::command]
async fn block_identity_dismiss(block_id: String, state: State<'_, AppState>) -> HostResult<()> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.dismiss_identity_review(&block_id)).await??)
}

#[tauri::command]
async fn catalog_sync_status(state: State<'_, AppState>) -> HostResult<CatalogSyncState> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.catalog_sync_state()).await?)
}

#[tauri::command]
async fn catalog_devices(state: State<'_, AppState>) -> HostResult<Vec<CatalogDeviceState>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.catalog_devices()).await??)
}

#[tauri::command]
async fn catalog_device_retire(
    device_id: String,
    confirmed: bool,
    state: State<'_, AppState>,
) -> HostResult<Vec<CatalogDeviceState>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.retire_catalog_device(&device_id, confirmed)).await??)
}

/// Stores conflict text in app data, outside the vault. Reading it does not remove it;
/// the UI deletes it only after restoring, discarding, or saving the text.
#[tauri::command]
async fn draft_put(path: String, text: String, state: State<'_, AppState>) -> HostResult<()> {
    let drafts = state.drafts()?;
    spawn_blocking(move || drafts.put(&path, &text)).await??;
    Ok(())
}

#[tauri::command]
async fn draft_list(state: State<'_, AppState>) -> HostResult<Vec<String>> {
    // A read-only vault has no draft store, so it has no drafts to list.
    let Some(drafts) = state.active_vault()?.drafts else {
        return Ok(Vec::new());
    };
    spawn_blocking(move || drafts.list()).await?
}

#[tauri::command]
async fn draft_read(path: String, state: State<'_, AppState>) -> HostResult<Option<String>> {
    let drafts = state.drafts()?;
    spawn_blocking(move || drafts.read(&path)).await?
}

#[tauri::command]
async fn draft_delete(path: String, state: State<'_, AppState>) -> HostResult<()> {
    let drafts = state.drafts()?;
    spawn_blocking(move || drafts.delete(&path)).await??;
    Ok(())
}

/// The frontend reports whether its bounded flush completed. A rejected or timed out
/// flush cancels the close request and leaves the app open.
#[tauri::command]
fn close_request_complete(
    request_id: u64,
    allow: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<()> {
    let target = {
        let mut close = state.close.lock().unwrap();
        if close.pending.as_ref().map(|pending| pending.request_id) != Some(request_id) {
            return Ok(());
        }
        close.pending.take().map(|pending| pending.target)
    };
    let Some(target) = target else {
        return Ok(());
    };
    if !allow {
        return Ok(());
    }

    match target {
        CloseTarget::Window(label) => {
            {
                let mut close = state.close.lock().unwrap();
                close.approved_window_close = Some(label.clone());
                close.approved_exit = true;
            }
            let Some(window) = app.get_webview_window(&label) else {
                let mut close = state.close.lock().unwrap();
                close.approved_window_close = None;
                close.approved_exit = false;
                return Ok(());
            };
            if let Err(error) = window.close() {
                let mut close = state.close.lock().unwrap();
                close.approved_window_close = None;
                close.approved_exit = false;
                return Err(error.into());
            }
        }
        CloseTarget::App => {
            state.close.lock().unwrap().approved_exit = true;
            app.exit(0);
        }
    }
    Ok(())
}

#[tauri::command]
fn close_handler_ready(ready: bool, state: State<'_, AppState>) {
    let mut close = state.close.lock().unwrap();
    close.guard_enabled = ready;
    if !ready {
        close.pending = None;
    }
}

#[tauri::command]
async fn search(
    query: String,
    limit: usize,
    state: State<'_, AppState>,
) -> HostResult<Vec<notes_core::Hit>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.search(&query, limit.min(1000))).await??)
}

#[tauri::command]
async fn link_resolve(
    target: String,
    state: State<'_, AppState>,
) -> HostResult<Option<LinkTarget>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.resolve_link(&target)).await??)
}

#[tauri::command]
async fn link_backlinks(path: String, state: State<'_, AppState>) -> HostResult<Vec<Backlink>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.backlinks(&path)).await??)
}

#[tauri::command]
async fn note_create(path: String, text: String, state: State<'_, AppState>) -> HostResult<String> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.create_note(&path, &text)).await??)
}

/// Copies a source vault without modifying it. The destination may already exist; name
/// collisions are suffixed and every copied file is checked against BLAKE3.
#[tauri::command]
async fn vault_import(source: String, destination: String) -> HostResult<ImportReport> {
    Ok(spawn_blocking(move || {
        notes_core::transfer::import_vault(Path::new(&source), Path::new(&destination))
    })
    .await??)
}

#[tauri::command]
async fn vault_export_obsidian(
    destination: String,
    state: State<'_, AppState>,
) -> HostResult<ImportReport> {
    let session = state.session()?;
    // A read-only vault writes nothing of any kind, exports included (D66).
    if session.read_only() {
        return Err(read_only());
    }
    let root = session.vault().root().to_path_buf();
    Ok(spawn_blocking(move || {
        notes_core::transfer::export_obsidian(&root, Path::new(&destination))
    })
    .await??)
}

#[tauri::command]
async fn vault_backup_workspace(
    destination: String,
    options: BackupOptions,
    state: State<'_, AppState>,
) -> HostResult<BackupReport> {
    let active = state.active_vault()?;
    // A read-only vault writes nothing of any kind, backups included (D66).
    if active.session.read_only() {
        return Err(read_only());
    }
    let root = active.session.vault().root().to_path_buf();
    Ok(spawn_blocking(move || {
        notes_core::transfer::backup_workspace_with_drafts(
            &root,
            Path::new(&destination),
            options,
            active
                .draft_path
                .as_deref()
                .map(|path| notes_core::transfer::DraftSource {
                    path,
                    vault_identity: &active.vault_identity,
                }),
        )
    })
    .await??)
}

/// Restores unsaved drafts from a workspace backup into the open vault, only when the
/// snapshot names this vault and only after the person confirms (D61). Drafts already here
/// are kept; the snapshot only fills in missing ones.
#[tauri::command]
async fn vault_restore_drafts(
    backup: String,
    confirmed: bool,
    state: State<'_, AppState>,
) -> HostResult<DraftRestoreOutcome> {
    let active = state.active_vault()?;
    if active.drafts.is_none() {
        return Err(read_only());
    }
    spawn_blocking(move || {
        let found = notes_core::transfer::find_draft_backup(Path::new(&backup))?;
        if found.vault_identity != active.vault_identity {
            return Err(HostError {
                code: "draft_backup_other_vault",
                message: "These unsaved drafts were backed up from a different vault and are not restored here.".into(),
            });
        }
        let drafts = drafts::read_snapshot(&found.path)?;
        if !confirmed {
            return Ok(DraftRestoreOutcome::ConfirmationRequired {
                drafts: u32::try_from(drafts.len()).unwrap_or(u32::MAX),
            });
        }
        let store = active.drafts.as_ref().ok_or_else(read_only)?;
        let (restored, kept) = store.merge(&drafts)?;
        Ok(DraftRestoreOutcome::Restored { restored, kept })
    })
    .await?
}

#[tauri::command]
async fn folder_create(path: String, state: State<'_, AppState>) -> HostResult<()> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.create_folder(&path)).await??)
}

#[tauri::command]
async fn path_rename(
    from: String,
    to: String,
    state: State<'_, AppState>,
) -> HostResult<RenameReport> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.rename(&from, &to)).await??)
}

#[tauri::command]
async fn rename_undo(state: State<'_, AppState>) -> HostResult<RenameReport> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.undo_rename()).await??)
}

#[tauri::command]
async fn path_trash(path: String, state: State<'_, AppState>) -> HostResult<String> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.trash(&path)).await??)
}

/// Sanitises HTML fragments from a note (see `notes_core::sanitize_html`) for the editor
/// to set as `innerHTML`. Needs no vault; one answer per fragment, in order.
#[tauri::command]
async fn html_sanitize(fragments: Vec<String>) -> HostResult<Vec<String>> {
    Ok(spawn_blocking(move || {
        fragments
            .iter()
            .map(|f| notes_core::sanitize_html(f))
            .collect::<Vec<_>>()
    })
    .await?)
}

#[tauri::command]
async fn tag_list(state: State<'_, AppState>) -> HostResult<Vec<TagCount>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.tags()).await??)
}

#[tauri::command]
async fn tag_notes(tag: String, state: State<'_, AppState>) -> HostResult<Vec<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.notes_with_tag(&tag)).await??)
}

#[tauri::command]
async fn link_suggest(
    query: String,
    limit: usize,
    state: State<'_, AppState>,
) -> HostResult<Vec<LinkSuggestion>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.suggest_links(&query, limit.min(200))).await??)
}

#[tauri::command]
async fn link_suggest_for_note(
    current_note: String,
    field: String,
    query: String,
    limit: usize,
    state: State<'_, AppState>,
) -> HostResult<Vec<LinkSuggestion>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || {
        session.suggest_links_for_note(&current_note, &field, &query, limit.min(200))
    })
    .await??)
}

#[tauri::command]
async fn note_anchors(path: String, state: State<'_, AppState>) -> HostResult<NoteAnchors> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.anchors(&path)).await??)
}

#[tauri::command]
async fn note_blocks(path: String, state: State<'_, AppState>) -> HostResult<NoteBlocks> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.blocks(&path)).await??)
}

#[tauri::command]
async fn note_normalize_line_endings(
    path: String,
    base: Revision,
    state: State<'_, AppState>,
) -> HostResult<SaveOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.normalize_line_endings(&path, &base)).await??)
}

#[tauri::command]
async fn block_make_portable(
    path: String,
    base: Revision,
    block_id: String,
    state: State<'_, AppState>,
) -> HostResult<PortableEdit> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.make_block_portable(&path, &base, &block_id)).await??)
}

#[tauri::command]
async fn block_move_plan(
    source: BlockRef,
    destination: BlockMoveDestination,
    expected_source: Revision,
    expected_destination: Revision,
    state: State<'_, AppState>,
) -> HostResult<BlockMovePlanSummary> {
    let active = state.active_vault()?;
    let generation = active.generation;
    let session = active.session;
    let (plan, summary) = spawn_blocking(move || {
        let plan = session.plan_block_move(
            &source,
            destination,
            &expected_source,
            &expected_destination,
        )?;
        let summary = plan.summary.clone();
        Ok::<_, notes_core::Error>((plan, summary))
    })
    .await??;
    let current = state.active_vault.read().unwrap();
    if !current
        .as_ref()
        .is_some_and(|active| active.generation == generation)
    {
        return Err(vault_changed());
    }
    *state.move_plan.lock().unwrap() = Some((generation, plan));
    Ok(summary)
}

#[tauri::command]
async fn block_move_commit(
    move_id: String,
    state: State<'_, AppState>,
) -> HostResult<BlockMoveReport> {
    let active = state.active_vault()?;
    let generation = active.generation;
    let plan = {
        let mut stored = state.move_plan.lock().unwrap();
        match stored.as_ref() {
            Some((plan_generation, plan))
                if *plan_generation == generation && plan.summary.move_id == move_id =>
            {
                stored.take().map(|(_, plan)| plan).unwrap()
            }
            _ => {
                return Err(HostError {
                    code: "unknown_plan",
                    message: "No reviewed block move matches that plan ID.".into(),
                });
            }
        }
    };
    let session = active.session;
    Ok(spawn_blocking(move || session.commit_block_move(plan)).await??)
}

#[tauri::command]
async fn block_moves_incomplete(
    state: State<'_, AppState>,
) -> HostResult<Vec<IncompleteBlockMove>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.incomplete_block_moves()).await??)
}

#[tauri::command]
async fn block_move_resume(
    move_id: String,
    state: State<'_, AppState>,
) -> HostResult<BlockMoveReport> {
    on_unfinished_move(state.session()?, move_id, |session, id| {
        session.resume_block_move(id)
    })
    .await
}

/// Runs `act` on an unfinished block move; any other ID is `unknown_move`.
async fn on_unfinished_move<T: Send + 'static>(
    session: Arc<VaultSession>,
    move_id: String,
    act: impl FnOnce(&VaultSession, &str) -> notes_core::Result<T> + Send + 'static,
) -> HostResult<T> {
    let unknown = || HostError {
        code: "unknown_move",
        message: "No unfinished block move has that ID.".into(),
    };
    spawn_blocking(move || {
        if !session
            .incomplete_block_moves()?
            .iter()
            .any(|unfinished| unfinished.move_id == move_id)
        {
            return Err(unknown());
        }
        match act(&session, &move_id) {
            Err(error) if error.code() == "not_found" => Err(unknown()),
            result => result.map_err(HostError::from),
        }
    })
    .await?
}

#[tauri::command]
async fn block_move_finish(
    move_id: String,
    confirmed: std::collections::BTreeMap<String, String>,
    state: State<'_, AppState>,
) -> HostResult<BlockMoveFinish> {
    on_unfinished_move(state.session()?, move_id, move |session, id| {
        session.finish_block_move(id, &confirmed)
    })
    .await
}

#[tauri::command]
async fn block_move_dismiss(move_id: String, state: State<'_, AppState>) -> HostResult<()> {
    on_unfinished_move(state.session()?, move_id, |session, id| {
        session.dismiss_block_move(id)
    })
    .await
}

#[tauri::command]
async fn schema_status(state: State<'_, AppState>) -> HostResult<Vec<SchemaStatus>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.schema_status()).await??)
}

#[tauri::command]
async fn schema_adopt_active(
    schema_id: String,
    expected_active_hash: Option<String>,
    expected_working_hash: Option<String>,
    state: State<'_, AppState>,
) -> HostResult<SchemaOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || {
        session.schema_adopt_active(
            &schema_id,
            expected_active_hash.as_deref(),
            expected_working_hash.as_deref(),
        )
    })
    .await??)
}

#[tauri::command]
async fn schema_keep_working(
    schema_id: String,
    expected_working_hash: Option<String>,
    competing_heads: Vec<String>,
    state: State<'_, AppState>,
) -> HostResult<SchemaOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || {
        session.schema_keep_working(
            &schema_id,
            expected_working_hash.as_deref(),
            &competing_heads,
        )
    })
    .await??)
}

#[tauri::command]
async fn property_notes(
    key: String,
    value: Option<String>,
    state: State<'_, AppState>,
) -> HostResult<Vec<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.notes_with_property(&key, value.as_deref())).await??)
}

#[tauri::command]
async fn property_keys(state: State<'_, AppState>) -> HostResult<Vec<PropertyKey>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.property_keys()).await??)
}

#[tauri::command]
async fn property_values(
    key: String,
    limit: usize,
    state: State<'_, AppState>,
) -> HostResult<Vec<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.property_values(&key, limit.min(500))).await??)
}

/// Returns a URL for an image attachment resolved inside the currently open vault.
#[tauri::command]
async fn asset_url(path: String, state: State<'_, AppState>) -> HostResult<String> {
    let active = state.active_vault()?;
    let generation = active.generation;
    let (root, path, content_type) = spawn_blocking(move || {
        let vault = active.session.vault();
        let root = vault.root().to_path_buf();
        let entry = vault.lookup(&path)?;
        if entry.kind != EntryKind::Attachment {
            return Err(HostError {
                code: "not_an_image",
                message: "The linked item is not an image attachment.".into(),
            });
        }
        let Some(content_type) = image_content_type(&entry.path) else {
            return Err(HostError {
                code: "not_an_image",
                message: "This image format is not supported in the preview.".into(),
            });
        };
        let candidate = root.join(&entry.path);
        let path = fs::canonicalize(&candidate).map_err(asset_io_error)?;
        if !path.starts_with(&root) || !fs::metadata(&path).map_err(asset_io_error)?.is_file() {
            return Err(HostError {
                code: "not_in_vault",
                message: "The image is not a regular file inside the open folder.".into(),
            });
        }
        Ok::<_, HostError>((root, path, content_type))
    })
    .await??;

    let id = state.images.lock().unwrap().register(
        generation,
        VaultImage {
            path,
            root,
            content_type,
        },
    )?;
    Ok(format!("vault-image://localhost/{generation}/{id}"))
}

fn image_content_type(path: &str) -> Option<&'static str> {
    let extension = Path::new(path).extension()?.to_str()?;
    [
        ("png", "image/png"),
        ("jpg", "image/jpeg"),
        ("jpeg", "image/jpeg"),
        ("gif", "image/gif"),
        ("webp", "image/webp"),
        ("svg", "image/svg+xml"),
        ("bmp", "image/bmp"),
        ("avif", "image/avif"),
    ]
    .into_iter()
    .find_map(|(ext, mime)| extension.eq_ignore_ascii_case(ext).then_some(mime))
}

fn asset_io_error(error: std::io::Error) -> HostError {
    HostError {
        code: if error.kind() == std::io::ErrorKind::NotFound {
            "not_found"
        } else {
            "asset_unreadable"
        },
        message: error.to_string(),
    }
}

#[tauri::command]
async fn vault_subscribe(
    on_event: Channel<VaultEnvelope>,
    state: State<'_, AppState>,
) -> HostResult<()> {
    state.subscribers.lock().unwrap().push(on_event);
    Ok(())
}

/// Called once by the UI after its first paint; closes the startup timer.
#[tauri::command]
fn ui_ready(state: State<'_, AppState>) -> f64 {
    *state
        .ready_ms
        .lock()
        .unwrap()
        .get_or_insert_with(|| state.started.elapsed().as_secs_f64() * 1000.0)
}

#[tauri::command]
async fn metrics(state: State<'_, AppState>) -> HostResult<Metrics> {
    let startup_ms = *state.ready_ms.lock().unwrap();
    let core_rss_bytes = spawn_blocking(core_rss).await?;
    Ok(Metrics {
        startup_ms,
        core_rss_bytes,
    })
}

fn core_rss() -> u64 {
    let Ok(pid) = sysinfo::get_current_pid() else {
        return 0;
    };
    let Ok(mut sys) = sysinfo::System::new() else {
        return 0;
    };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        false,
        ProcessRefreshKind::nothing().with_memory(),
    );
    sys.process(pid).map(|p| p.memory()).unwrap_or(0)
}

/// Applies the opened vault's stored zoom and window frame (D31). A frame whose title
/// strip is on no current monitor is skipped and the window stays where it is. A state
/// file that cannot be read is reported by the renderer's own read; here it only means
/// nothing is restored.
async fn restore_window(app: &AppHandle, generation: u64) {
    let state = app.state::<AppState>();
    let Ok(active) = state.active_vault() else {
        return;
    };
    if active.generation != generation {
        return;
    }
    let store = active.workspace_state;
    let stored = spawn_blocking(move || store.read())
        .await
        .ok()
        .and_then(Result::ok);
    let (frame, zoom) = stored
        .map(|value| (value.window, value.zoom_percent))
        .unwrap_or((None, None));
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let zoom = zoom.unwrap_or(100);
        if window.set_zoom(f64::from(zoom) / 100.0).is_ok() {
            *state.applied_zoom.lock().unwrap() = zoom;
        }
        if let Some(frame) = frame {
            let monitors = window
                .available_monitors()
                .unwrap_or_default()
                .iter()
                .map(|monitor| workspace_state::MonitorArea {
                    x: monitor.position().x,
                    y: monitor.position().y,
                    width: monitor.size().width,
                    height: monitor.size().height,
                })
                .collect::<Vec<_>>();
            if workspace_state::restorable(&frame, &monitors) {
                if window.is_maximized().unwrap_or(false) {
                    let _ = window.unmaximize();
                }
                let _ = window.set_size(tauri::PhysicalSize::new(frame.width, frame.height));
                let _ = window.set_position(tauri::PhysicalPosition::new(frame.x, frame.y));
                if frame.maximized {
                    let _ = window.maximize();
                }
            }
        }
    }
    state
        .frame_restored_for
        .fetch_max(generation, Ordering::SeqCst);
}

/// Saves the main window's frame into the active vault's workspace state once moves
/// and resizes have stopped. A maximized, minimized, or full-screen window keeps the
/// last normal frame, so unmaximizing after a restart returns to it.
fn run_window_frame_saver(app: AppHandle, changes: std::sync::mpsc::Receiver<()>) {
    use std::sync::mpsc::RecvTimeoutError;
    while changes.recv().is_ok() {
        loop {
            match changes.recv_timeout(WINDOW_FRAME_QUIET) {
                Ok(()) => continue,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        save_window_frame(&app);
    }
}

fn save_window_frame(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Ok(active) = state.active_vault() else {
        return;
    };
    if state.frame_restored_for.load(Ordering::SeqCst) != active.generation {
        return;
    }
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    if window.is_minimized().unwrap_or(true) || window.is_fullscreen().unwrap_or(true) {
        return;
    }
    let (Ok(maximized), Ok(position), Ok(size)) = (
        window.is_maximized(),
        window.outer_position(),
        window.inner_size(),
    ) else {
        return;
    };
    let current = workspace_state::WindowGeometry {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
        maximized,
    };
    let _ = active.workspace_state.update_window(|frame, _| {
        *frame = match (*frame, maximized) {
            (Some(normal), true) => Some(workspace_state::WindowGeometry {
                maximized: true,
                ..normal
            }),
            _ => Some(current),
        };
    });
}

/// One page-zoom step for the main window, saved in the active vault's workspace
/// state (D31). With no vault open the zoom applies until a vault is opened.
#[tauri::command]
async fn window_zoom(
    change: workspace_state::ZoomChange,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<u16> {
    let next = workspace_state::next_zoom(Some(*state.applied_zoom.lock().unwrap()), change);
    let window = app
        .get_webview_window(MAIN_WINDOW)
        .ok_or_else(|| HostError {
            code: "no_window",
            message: "The main window is not open.".into(),
        })?;
    window.set_zoom(f64::from(next) / 100.0)?;
    *state.applied_zoom.lock().unwrap() = next;
    if let Ok(active) = state.active_vault() {
        let store = active.workspace_state;
        spawn_blocking(move || {
            store.update_window(|_, zoom| *zoom = (next != 100).then_some(next))
        })
        .await??;
    }
    Ok(next)
}

fn publish_close_request(app: &AppHandle, target: CloseTarget) {
    let (request, request_id) = {
        let state = app.state::<AppState>();
        let mut close = state.close.lock().unwrap();
        close.next_request_id = close.next_request_id.wrapping_add(1).max(1);
        let request_id = close.next_request_id;
        let kind = match target {
            CloseTarget::Window(_) => CloseRequestKind::Window,
            CloseTarget::App => CloseRequestKind::App,
        };
        close.pending = Some(PendingClose { request_id, target });
        (CloseRequest { request_id, kind }, request_id)
    };

    if app.emit(CLOSE_REQUESTED_EVENT, request).is_err() {
        let state = app.state::<AppState>();
        let mut close = state.close.lock().unwrap();
        if close.pending.as_ref().map(|pending| pending.request_id) == Some(request_id) {
            close.pending = None;
        }
    }
}

fn vault_image_response(app: &AppHandle, uri_path: &str) -> tauri::http::Response<Vec<u8>> {
    let mut parts = uri_path.trim_start_matches('/').split('/');
    let Some(generation) = parts.next().and_then(|part| part.parse::<u64>().ok()) else {
        return image_not_found();
    };
    let Some(id) = parts.next().and_then(|part| part.parse::<u64>().ok()) else {
        return image_not_found();
    };
    if parts.next().is_some() {
        return image_not_found();
    }

    let state = app.state::<AppState>();
    let Some(image) = state.images.lock().unwrap().get(generation, id) else {
        return image_not_found();
    };
    let Ok(path) = fs::canonicalize(&image.path) else {
        return image_not_found();
    };
    if !path.starts_with(&image.root)
        || !fs::metadata(&path).is_ok_and(|metadata| metadata.is_file())
    {
        return image_not_found();
    }
    let Ok(bytes) = fs::read(path) else {
        return image_not_found();
    };

    tauri::http::Response::builder()
        .status(tauri::http::StatusCode::OK)
        .header(tauri::http::header::CONTENT_TYPE, image.content_type)
        .header(tauri::http::header::CACHE_CONTROL, "no-store")
        .header(tauri::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(bytes)
        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}

fn image_not_found() -> tauri::http::Response<Vec<u8>> {
    tauri::http::Response::builder()
        .status(tauri::http::StatusCode::NOT_FOUND)
        .header(tauri::http::header::CACHE_CONTROL, "no-store")
        .body(Vec::new())
        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}

pub fn run(started: Instant) {
    let (frame_changed, frame_changes) = std::sync::mpsc::channel();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let handle = app.handle().clone();
            std::thread::Builder::new()
                .name("window-frame".into())
                .spawn(move || run_window_frame_saver(handle, frame_changes))?;
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol("vault-image", |context, request, responder| {
            let app = context.app_handle().clone();
            let uri_path = request.uri().path().to_owned();
            std::thread::spawn(move || {
                responder.respond(vault_image_response(&app, &uri_path));
            });
        })
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::Moved(_) | WindowEvent::Resized(_))
                && window.label() == MAIN_WINDOW
            {
                let _ = window.state::<AppState>().frame_changed.send(());
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle().clone();
                let state = app.state::<AppState>();
                let (already_approved, guard_enabled) = {
                    let mut close = state.close.lock().unwrap();
                    if close.approved_window_close.as_deref() == Some(window.label()) {
                        close.approved_window_close = None;
                        (true, close.guard_enabled)
                    } else {
                        (false, close.guard_enabled)
                    }
                };
                if !already_approved && guard_enabled {
                    api.prevent_close();
                    publish_close_request(&app, CloseTarget::Window(window.label().to_owned()));
                }
            }
        })
        .manage(AppState {
            started,
            ready_ms: Mutex::new(None),
            active_vault: RwLock::new(None),
            subscribers: Arc::new(Mutex::new(Vec::new())),
            generations: AtomicU64::new(0),
            close: Mutex::new(CloseCoordinator::default()),
            images: Mutex::new(ImageRegistry::default()),
            move_plan: Mutex::new(None),
            chosen_data_dir: Mutex::new(None),
            applied_zoom: Mutex::new(100),
            frame_restored_for: AtomicU64::new(0),
            frame_changed,
        })
        .invoke_handler(tauri::generate_handler![
            vault_open,
            vault_snapshot,
            window_zoom,
            embed_load,
            tree_list,
            vault_info,
            vault_diagnostics,
            workspace_problems,
            workspace_conflicts,
            note_identity_reviews,
            note_identity_id,
            note_schema_ids,
            note_identity_path,
            block_identity_path,
            note_identity_relink,
            identity_review_commands::note_identity_dismiss,
            note_render,
            note_read,
            live_open,
            live_edit,
            live_block_ordinal,
            live_close,
            view_block_run,
            view_block_save,
            note_check,
            note_save,
            note_save_edits,
            note_apply_edits,
            property_effective,
            property_inspector,
            rule_failure_summaries,
            typed_query,
            query_subscribe,
            query_unsubscribe,
            workspace_state_read,
            workspace_state_write,
            shell_theme::theme_active,
            free_form_css::free_form_css_load,
            free_form_css::free_form_css_set_enabled,
            layouts_list,
            keymap_read,
            layout_save,
            layout_save_text,
            saved_views_list,
            saved_view_read,
            saved_view_run,
            layout_panel_view_run,
            view_commands::layout_panel_view_save,
            saved_view_write_back,
            property_app,
            property_app_set,
            property_app_set_batch,
            property_app_restore,
            property_app_resolve,
            property_patch,
            property_patch_preview,
            property_promote,
            property_demote,
            property_move,
            task_toggle,
            block_identity_reviews,
            block_identity_relink,
            block_identity_dismiss,
            identity_review_commands::block_identity_dismiss_review,
            catalog_sync_status,
            catalog_devices,
            catalog_device_retire,
            draft_put,
            draft_list,
            draft_read,
            draft_delete,
            close_request_complete,
            close_handler_ready,
            asset_url,
            search,
            link_resolve,
            link_backlinks,
            link_suggest,
            link_suggest_for_note,
            property_links::link_suggest_for_property,
            note_create,
            vault_import,
            vault_export_obsidian,
            vault_backup_workspace,
            vault_restore_drafts,
            index_location_set,
            vault_refresh,
            vault_identity_recreate,
            folder_create,
            path_rename,
            rename_undo,
            path_trash,
            note_anchors,
            note_blocks,
            note_normalize_line_endings,
            block_make_portable,
            block_move_plan,
            block_move_commit,
            block_moves_incomplete,
            block_move_resume,
            block_move_finish,
            block_move_dismiss,
            constructors::constructor_selection,
            constructor_create::constructor_schema_hints,
            constructor_create::constructor_create,
            extensions::extensions_list,
            extensions::extension_set_enabled,
            extensions::extension_run_command,
            extensions::extension_apply_patches,
            extensions::extension_import_plan,
            extensions::extension_import_apply,
            extensions::extension_export,
            schema_status,
            schema_adopt_active,
            schema_keep_working,
            tag_list,
            tag_notes,
            property_notes,
            property_keys,
            property_values,
            html_sanitize,
            vault_subscribe,
            ui_ready,
            metrics
        ])
        .build(tauri::generate_context!())
        .expect("the app failed to start")
        .run(|app, event| {
            if let RunEvent::ExitRequested { code, api, .. } = event {
                if code == Some(tauri::RESTART_EXIT_CODE) {
                    return;
                }
                let state = app.state::<AppState>();
                let (already_approved, guard_enabled) = {
                    let mut close = state.close.lock().unwrap();
                    if close.approved_exit {
                        close.approved_exit = false;
                        (true, close.guard_enabled)
                    } else {
                        (false, close.guard_enabled)
                    }
                };
                if !already_approved && guard_enabled {
                    api.prevent_exit();
                    publish_close_request(app, CloseTarget::App);
                }
            }
        });
}

#[cfg(test)]
mod layout_generation_tests {
    use super::require_current_generation;

    #[test]
    fn layout_save_accepts_only_the_current_vault_generation() {
        assert!(require_current_generation(7, 7).is_ok());
        let error = require_current_generation(8, 7).unwrap_err();
        assert_eq!(error.code, "vault_changed");
    }
}

#[cfg(test)]
mod command_registry_tests {
    use super::HostError;
    use notes_core::VaultSession;
    use serde_json::json;

    /// Command names as Tauri exposes them: the last segment of each registered path.
    fn registered() -> Vec<&'static str> {
        include_str!("lib.rs")
            .split_once(".invoke_handler(tauri::generate_handler![")
            .and_then(|(_, rest)| rest.split_once("])"))
            .map(|(handlers, _)| handlers)
            .expect("the Tauri command registry is present")
            .split(',')
            .filter_map(|path| path.trim().rsplit("::").next())
            .collect()
    }

    #[test]
    fn saved_view_spec_write_commands_are_not_registered() {
        let names = registered();
        assert!(!names.contains(&"saved_view_validate"));
        assert!(!names.contains(&"saved_view_save"));
    }

    #[test]
    fn view_commands_the_renderer_calls_are_registered() {
        let names = registered();
        for name in [
            "view_block_run",
            "view_block_save",
            "layout_panel_view_save",
        ] {
            assert!(names.contains(&name), "{name} is not registered");
        }
    }

    #[test]
    fn a_stale_view_block_request_reaches_the_renderer_as_a_revision_conflict() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("item.md"), "```view\nitem-view\n```\n").unwrap();
        let data = tempfile::tempdir().unwrap();
        let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
        let parse = session
            .live_open("item-session", "item.md", None, 1)
            .unwrap();
        // The arguments as `host.viewBlockRun` and `host.viewBlockSave` send them.
        let target = json!({
            "kind": "live",
            "note_id": "item-session",
            "rev": parse.revision + 1,
            "block_ordinal": 0
        });
        let run = serde_json::from_value(json!({
            "path": "item.md", "target": target, "sort": null,
            "cursor": null, "page_size": 50, "today": "2026-12-13"
        }))
        .unwrap();
        let save = serde_json::from_value(json!({
            "path": "item.md", "target": target, "sort": null, "today": "2026-12-13"
        }))
        .unwrap();

        for error in [
            HostError::from(session.run_view_block(&run).unwrap_err()),
            HostError::from(session.save_view_block(&save).unwrap_err()),
        ] {
            assert_eq!(
                serde_json::to_value(error).unwrap()["code"],
                "revision_conflict"
            );
        }
    }
}

#[cfg(test)]
mod storage_location_tests {
    use super::data_dir;
    use notes_core::storage::{SyncSettings, remember_index_location};
    use std::fs;

    #[test]
    fn index_folder_fallback_order_is_session_choice_then_sync_json_then_app_data() {
        let root = tempfile::tempdir().unwrap();
        let app_data = root.path().join("local-app-data");
        fs::create_dir_all(&app_data).unwrap();

        // With no remembered or in-session selection, use the OS app-local folder.
        assert_eq!(
            data_dir(&app_data, None).unwrap(),
            app_data.canonicalize().unwrap()
        );

        // A previously chosen location is the next fallback.
        let saved = root.path().join("saved-location");
        remember_index_location(&app_data, &saved).unwrap();
        assert_eq!(
            data_dir(&app_data, None).unwrap(),
            saved.canonicalize().unwrap()
        );

        // A picker choice for this session takes precedence but is not silently saved
        // over the device-wide setting by path resolution alone.
        let picked = root.path().join("session-location");
        assert_eq!(
            data_dir(&app_data, Some(picked.clone())).unwrap(),
            picked.canonicalize().unwrap()
        );
        assert_eq!(SyncSettings::load(&app_data).index_location, Some(saved));
    }
}
