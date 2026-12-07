//! Thin Tauri Host API over the window-independent notes-core.

pub mod bindings;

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
use tauri::{AppHandle, Manager, State};
use ts_rs::TS;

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
    session: RwLock<Option<Arc<VaultSession>>>,
    subscribers: Subscribers,
}

impl AppState {
    fn session(&self) -> HostResult<Arc<VaultSession>> {
        self.session.read().unwrap().clone().ok_or_else(no_vault)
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
    let session = spawn_blocking(move || {
        let session = VaultSession::open(path, &index_dir, move |events| {
            if let Ok(mut channels) = subscribers.lock() {
                for event in events {
                    channels.retain(|channel| channel.send(event.clone()).is_ok());
                }
            }
        })?;
        session.watch()?;
        Ok::<_, notes_core::Error>(Arc::new(session))
    })
    .await??;

    let info = session.info();
    let index_rebuilt = session.opened.rebuilt.clone();
    *state.session.write().unwrap() = Some(session);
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

pub fn run(started: Instant) {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            started,
            ready_ms: Mutex::new(None),
            session: RwLock::new(None),
            subscribers: Arc::new(Mutex::new(Vec::new())),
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
            search,
            link_resolve,
            link_backlinks,
            vault_subscribe,
            ui_ready,
            metrics
        ])
        .run(tauri::generate_context!())
        .expect("the app failed to start");
}
