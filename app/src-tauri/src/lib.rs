//! Thin Tauri Host API over the window-independent notes-core.

pub mod bindings;
mod drafts;

use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use notes_core::{
    Backlink, Diagnostic, LinkTarget, NoteSource, NoteState, RenderedNote, Revision, SaveOutcome,
    TreeEntry, VaultEvent, VaultInfo, VaultSession,
};
use serde::Serialize;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
use tauri::async_runtime::spawn_blocking;
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use ts_rs::TS;

use crate::drafts::DraftStore;

const CLOSE_REQUESTED_EVENT: &str = "host://close-requested";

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
type Subscribers = Arc<Mutex<Vec<Channel<VaultEvent>>>>;

#[derive(Clone)]
struct ActiveVault {
    session: Arc<VaultSession>,
    drafts: Arc<DraftStore>,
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
    close: Mutex<CloseCoordinator>,
}

impl AppState {
    fn session(&self) -> HostResult<Arc<VaultSession>> {
        self.active_vault
            .read()
            .unwrap()
            .as_ref()
            .map(|active| active.session.clone())
            .ok_or_else(no_vault)
    }

    fn drafts(&self) -> HostResult<Arc<DraftStore>> {
        self.active_vault
            .read()
            .unwrap()
            .as_ref()
            .map(|active| active.drafts.clone())
            .ok_or_else(no_vault)
    }

    fn emit(&self, event: VaultEvent) {
        if let Ok(mut subscribers) = self.subscribers.lock() {
            subscribers.retain(|channel| channel.send(event.clone()).is_ok());
        }
    }
}

#[tauri::command]
async fn vault_open(
    path: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<VaultInfo> {
    let index_dir = app.path().app_local_data_dir()?.join("vault-index");
    let subscribers = state.subscribers.clone();
    let active = spawn_blocking(move || {
        let session = VaultSession::open(path, &index_dir, move |events| {
            if let Ok(mut channels) = subscribers.lock() {
                for event in events {
                    channels.retain(|channel| channel.send(event.clone()).is_ok());
                }
            }
        })?;
        session.watch()?;
        let draft_path = notes_core::index_path(&index_dir, session.vault().root())?
            .with_extension("drafts.sqlite");
        let drafts = DraftStore::open(&draft_path)?;
        Ok::<_, HostError>(ActiveVault {
            session: Arc::new(session),
            drafts: Arc::new(drafts),
        })
    })
    .await??;

    let session = active.session.clone();
    let info = session.info();
    let index_rebuilt = session.opened.rebuilt.clone();
    *state.active_vault.write().unwrap() = Some(active);
    state.emit(VaultEvent::Opened {
        info: info.clone(),
        index_rebuilt,
    });
    Ok(info)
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
async fn note_render(path: String, state: State<'_, AppState>) -> HostResult<RenderedNote> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.render_note(&path)).await??)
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
    let drafts = state.drafts()?;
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
async fn vault_subscribe(
    on_event: Channel<VaultEvent>,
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

pub fn run(started: Instant) {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .on_window_event(|window, event| {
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
            close: Mutex::new(CloseCoordinator::default()),
        })
        .invoke_handler(tauri::generate_handler![
            vault_open,
            tree_list,
            vault_info,
            vault_diagnostics,
            note_render,
            note_read,
            note_check,
            note_save,
            draft_put,
            draft_list,
            draft_read,
            draft_delete,
            close_request_complete,
            close_handler_ready,
            search,
            link_resolve,
            link_backlinks,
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
