//! Thin Tauri Host API over the window-independent notes-core.

pub mod bindings;
#[cfg(target_os = "macos")]
mod mac_text;
mod picked;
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
mod commands;
mod free_form_css;
mod navigation;
mod shell_theme;
mod workspace_state;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use notes_core::PageOp;
use notes_core::catalog::{
    AppPropertyRestore, AppPropertyState, AppPropertyWrite, CatalogDeviceState, CatalogSyncState,
};
use notes_core::identity::DuplicateChoice;
use notes_core::mapping::NoteName;
use notes_core::metadata::{
    EffectiveProperty, PortableEdit, PropertyInspector, PropertyMoveOutcome, PropertyMoveRequest,
    PropertyPatch, PropertyTarget, SchemaOutcome, SchemaStatus,
};
use notes_core::source_offset::{SourceEdit, apply_editor_batches};
use notes_core::storage::SyncSettings;
use notes_core::transfer::{BackupOptions, BackupReport, ImportReport};
use notes_core::{
    Backlink, BlockExtractPlan, BlockExtractPlanSummary, BlockMoveDestination, BlockMoveFinish,
    BlockMovePlan, BlockMovePlanSummary, BlockMoveReport, BlockRef, Diagnostic, EmbedSlice,
    EntryKind, IncompleteBlockMove, LinkSuggestion, LinkTarget, NoteAnchors, NoteBlocks,
    NoteIdentityReview, NoteSource, NoteState, OutgoingLink, PropertyKey, QueryPage, QueryRequest,
    QuerySubscription, RenameReport, RenderedNote, Revision, SaveOutcome, SessionStorage, TagCount,
    TrashEntry, TreeEntry, VaultEvent, VaultInfo, VaultSession,
};
use serde::Serialize;
use serde_json::Value;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
use tauri::async_runtime::spawn_blocking;
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use ts_rs::TS;

use crate::commands::shell::{
    publish_close_request, restore_window, run_window_frame_saver, vault_image_response,
};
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
    /// The theme the layout in use names, as the renderer last said. It stands before the
    /// device's choice, for the theme's values and its stylesheet alike (REQ-WRK-46).
    layout_theme: Arc<Mutex<Option<String>>>,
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
    /// The consumer holds one reviewed block extraction plan until commit or replacement.
    extract_plan: Mutex<Option<(u64, BlockExtractPlan)>>,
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
    /// The Encyclopedia Library, opened on first use (W8). One per app, not per vault.
    library: Mutex<Option<Arc<notes_library::Library>>>,
    /// This start of the app, as the vault's own CSS sees it (REQ-WRK-21).
    free_form: free_form_css::Start,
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

pub fn run(started: Instant) {
    #[cfg(target_os = "macos")]
    mac_text::keep_typed_text();
    let (frame_changed, frame_changes) = std::sync::mpsc::channel();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(picked::Picked::default())
        .plugin(navigation::plugin())
        // Without the plugin's own click script: `src/linkGuard.ts` decides what opens.
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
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
            // The runtime's blocking pool is bounded; a page of images queues on it.
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(vault_image_response(&app, &uri_path));
            });
        })
        .register_asynchronous_uri_scheme_protocol(
            "library-asset",
            |context, request, responder| {
                let app = context.app_handle().clone();
                let uri_path = request.uri().path().to_owned();
                tauri::async_runtime::spawn_blocking(move || {
                    responder.respond(commands::library::library_asset_response(&app, &uri_path));
                });
            },
        )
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
            extract_plan: Mutex::new(None),
            chosen_data_dir: Mutex::new(None),
            applied_zoom: Mutex::new(100),
            frame_restored_for: AtomicU64::new(0),
            frame_changed,
            library: Mutex::new(None),
            free_form: free_form_css::Start::new(std::env::args_os().skip(1)),
        })
        .invoke_handler(tauri::generate_handler![
            commands::vault::vault_open,
            commands::vault::vault_snapshot,
            commands::shell::window_zoom,
            commands::vault::embed_load,
            commands::vault::tree_list,
            commands::vault::vault_info,
            commands::vault::vault_diagnostics,
            commands::vault::workspace_problems,
            commands::vault::workspace_conflicts,
            commands::vault::note_identity_reviews,
            commands::vault::note_identity_id,
            commands::vault::note_schema_ids,
            commands::vault::note_name,
            commands::vault::note_identity_path,
            commands::editor::block_identity_path,
            commands::vault::note_identity_relink,
            identity_review_commands::note_identity_dismiss,
            commands::editor::note_render,
            commands::editor::note_read,
            commands::editor::live_open,
            commands::editor::live_edit,
            commands::editor::live_block_ordinal,
            commands::editor::live_close,
            commands::collab::collab_open,
            commands::collab::collab_pull,
            commands::collab::collab_materialize,
            commands::collab::collab_resolve,
            commands::collab::collab_undo,
            commands::collab::collab_split_undo,
            commands::editor::view_block_run,
            commands::editor::view_block_save,
            commands::editor::note_check,
            commands::editor::note_save,
            commands::editor::note_save_edits,
            commands::editor::note_apply_edits,
            commands::properties::property_effective,
            commands::properties::property_inspector,
            commands::properties::rule_failure_summaries,
            commands::views::typed_query,
            commands::views::query_subscribe,
            commands::views::query_unsubscribe,
            commands::views::workspace_state_read,
            commands::views::workspace_state_write,
            shell_theme::theme_active,
            shell_theme::theme_list,
            shell_theme::theme_choose,
            shell_theme::folder_layout_set,
            shell_theme::folder_theme_set,
            shell_theme::theme_read,
            shell_theme::theme_preview,
            shell_theme::theme_save,
            shell_theme::theme_create,
            shell_theme::backdrop_import,
            shell_theme::backdrop_read,
            free_form_css::free_form_css_load,
            free_form_css::free_form_css_set_enabled,
            free_form_css::free_form_css_ready,
            free_form_css::note_looks,
            free_form_css::note_look_set,
            free_form_css::note_look_change,
            free_form_css::device_fonts,
            shell_theme::window_material_refresh,
            commands::views::layouts_list,
            commands::views::keymap_read,
            commands::views::layout_save,
            commands::views::layout_save_text,
            commands::views::layout_edit_draft,
            commands::views::layout_read_text,
            commands::views::layout_maker_edit,
            commands::views::layout_restore_text,
            commands::views::layout_copy,
            commands::views::layout_delete,
            commands::views::layout_undelete,
            commands::views::saved_views_list,
            commands::views::saved_view_read,
            commands::views::canvas_cards_move,
            commands::views::canvas_cards_edit,
            commands::views::canvas_import,
            commands::views::canvas_export,
            commands::views::saved_view_run,
            commands::views::context_compile,
            commands::migrations::migrations_list,
            commands::migrations::migration_plan,
            commands::migrations::migration_apply,
            commands::views::layout_panel_view_run,
            view_commands::layout_panel_view_save,
            commands::views::saved_view_write_back,
            commands::properties::property_app,
            commands::properties::property_app_set,
            commands::properties::property_app_set_batch,
            commands::properties::property_app_restore,
            commands::properties::property_app_resolve,
            commands::properties::property_patch,
            commands::properties::property_patch_preview,
            commands::pages::page_edits,
            commands::pages::note_pages,
            commands::pages::note_folders,
            commands::pages::note_folder_set,
            commands::pages::note_page_rename,
            commands::properties::property_promote,
            commands::properties::property_demote,
            commands::properties::property_move,
            commands::properties::task_toggle,
            commands::catalog::block_identity_reviews,
            commands::catalog::block_identity_relink,
            commands::catalog::block_identity_dismiss,
            identity_review_commands::block_identity_dismiss_review,
            commands::catalog::identity_links,
            commands::catalog::identity_set_link,
            commands::catalog::catalog_sync_status,
            commands::catalog::catalog_devices,
            commands::catalog::catalog_device_retire,
            commands::drafts::draft_put,
            commands::drafts::draft_list,
            commands::drafts::draft_read,
            commands::drafts::draft_delete,
            commands::drafts::close_request_complete,
            commands::drafts::close_handler_ready,
            commands::shell::asset_url,
            commands::lookup::search,
            commands::lookup::link_resolve,
            commands::lookup::link_backlinks,
            commands::lookup::link_citing_notes,
            commands::lookup::link_outgoing,
            commands::lookup::link_suggest,
            commands::lookup::link_suggest_for_note,
            property_links::link_suggest_for_property,
            commands::files::note_create,
            commands::files::attachment_save,
            picked::pick_folder,
            picked::create_folder,
            picked::pick_file,
            commands::files::vault_import,
            commands::files::vault_export_obsidian,
            commands::files::vault_backup_workspace,
            commands::files::vault_restore_drafts,
            commands::vault::index_location_set,
            commands::vault::vault_refresh,
            commands::vault::vault_identity_recreate,
            commands::files::folder_create,
            commands::files::path_rename,
            commands::files::rename_undo,
            commands::files::path_trash,
            commands::files::trash_list,
            commands::files::trash_restore,
            commands::lookup::note_anchors,
            commands::lookup::note_blocks,
            commands::definitions::relation_definition,
            commands::definitions::relation_define,
            commands::definitions::relation_schemas,
            commands::definitions::relation_schema_save,
            commands::definitions::relation_schema_delete,
            commands::definitions::relation_rename_plan,
            commands::definitions::relation_rename,
            commands::definitions::type_define,
            commands::definitions::type_match_counts,
            commands::definitions::concept_field_takes,
            commands::definitions::concept_card,
            commands::definitions::mapping_coverage,
            commands::definitions::concept_check,
            commands::definitions::concept_add,
            commands::overlay::note_overlay,
            commands::overlay::concept_search,
            commands::overlay::inferred_edges,
            commands::overlay::note_badges,
            commands::blocks::note_normalize_line_endings,
            commands::blocks::block_make_portable,
            commands::blocks::block_extract_plan,
            commands::blocks::block_extract_commit,
            commands::blocks::block_move_plan,
            commands::blocks::block_move_commit,
            commands::blocks::block_moves_incomplete,
            commands::blocks::block_move_resume,
            commands::blocks::block_move_finish,
            commands::blocks::block_move_dismiss,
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
            commands::schemas::schema_status,
            commands::schemas::schema_adopt_active,
            commands::schemas::schema_keep_working,
            commands::lookup::tag_list,
            commands::lookup::tag_notes,
            commands::properties::property_notes,
            commands::properties::property_keys,
            commands::properties::property_values,
            commands::lookup::html_sanitize,
            commands::library::library_list,
            commands::library::library_inspect,
            commands::library::library_convert_pdf,
            commands::library::library_add_work,
            commands::library::library_set_enabled,
            commands::library::library_set_priority,
            commands::library::library_set_light,
            commands::library::library_set_disk_budget,
            commands::library::library_pause,
            commands::library::library_resume,
            commands::library::library_remove_work,
            commands::library::library_search,
            commands::library::library_suggest,
            commands::library::library_mark,
            commands::library::library_article,
            commands::library::library_preview,
            commands::library::library_citation,
            commands::library::library_excerpt,
            commands::shell::vault_subscribe,
            commands::shell::ui_ready,
            commands::shell::metrics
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
            "relation_definition",
            "relation_define",
            "relation_schemas",
            "relation_schema_save",
            "relation_schema_delete",
            "relation_rename_plan",
            "relation_rename",
            "type_define",
            "type_match_counts",
            "concept_field_takes",
            "concept_card",
            "mapping_coverage",
            "concept_check",
            "concept_add",
            "context_compile",
            "migrations_list",
            "migration_plan",
            "migration_apply",
            "canvas_cards_move",
            "canvas_cards_edit",
            "canvas_import",
            "canvas_export",
            "attachment_save",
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
