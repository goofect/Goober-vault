//! The Encyclopedia Library (W8): works, search, suggestions, the reader, citations.
//!
//! The library is one per app (E1), opened on first use in this device's store folder,
//! outside every vault. Requests are typed; the renderer never sends SQL. Library events
//! reach the renderer as the `library://event` Tauri event.

use notes_library::{
    AddWorkRequest, ArticlePreview, ArticleView, ContextMode, Library, LibraryEvent, Mark,
    SearchRequest, SearchResult, SourceEstimate, SuggestRequest, Suggestions, WorkInfo,
};
use serde::Deserialize;

use crate::*;

/// The Tauri event that carries [`LibraryEvent`]s.
pub(crate) const LIBRARY_EVENT: &str = "library://event";

impl From<notes_library::Error> for HostError {
    fn from(error: notes_library::Error) -> Self {
        HostError {
            code: error.code(),
            message: error.to_string(),
        }
    }
}

/// The library, opened the first time any command needs it.
pub(crate) fn library(app: &AppHandle, state: &AppState) -> HostResult<Arc<Library>> {
    let mut slot = state.library.lock().unwrap();
    if let Some(library) = slot.as_ref() {
        return Ok(library.clone());
    }
    let app_data = app.path().app_local_data_dir()?;
    let chosen = state.chosen_data_dir.lock().unwrap().clone();
    let folder = data_dir(&app_data, chosen)?;
    let events = app.clone();
    let library = Arc::new(Library::open(&folder, move |event: LibraryEvent| {
        let _ = events.emit(LIBRARY_EVENT, event);
    })?);
    *slot = Some(library.clone());
    Ok(library)
}

/// The open vault's key, which per-vault enables and marks are stored under.
fn vault_key(state: &AppState) -> Option<String> {
    state
        .active_vault()
        .ok()
        .map(|active| active.vault_identity)
}

fn required_vault_key(state: &AppState) -> HostResult<String> {
    vault_key(state).ok_or_else(no_vault)
}

async fn run<T: Send + 'static>(
    app: &AppHandle,
    state: &AppState,
    job: impl FnOnce(Arc<Library>) -> notes_library::Result<T> + Send + 'static,
) -> HostResult<T> {
    let library = library(app, state)?;
    Ok(spawn_blocking(move || job(library)).await??)
}

#[tauri::command]
pub(crate) async fn library_list(
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<Vec<WorkInfo>> {
    let vault = vault_key(&state);
    run(&app, &state, move |library| library.list(vault.as_deref())).await
}

#[tauri::command]
pub(crate) async fn library_inspect(
    path: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<SourceEstimate> {
    run(&app, &state, move |library| {
        library.inspect(std::path::Path::new(&path))
    })
    .await
}

/// Writes a ZIM file beside a PDF the person picked, and returns its path.
#[tauri::command]
pub(crate) async fn library_convert_pdf(
    path: String,
    picked: State<'_, crate::picked::Picked>,
) -> HostResult<String> {
    picked.require(&path)?;
    let zim =
        spawn_blocking(move || notes_library::convert_pdf(std::path::Path::new(&path))).await??;
    Ok(zim.display().to_string())
}

#[tauri::command]
pub(crate) async fn library_add_work(
    path: String,
    light: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<WorkInfo> {
    let vault_key = vault_key(&state);
    run(&app, &state, move |library| {
        library.add_work(&AddWorkRequest {
            source_path: path,
            light,
            vault_key,
        })
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_set_enabled(
    work_id: String,
    enabled: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<()> {
    let vault = required_vault_key(&state)?;
    run(&app, &state, move |library| {
        library.set_enabled(&vault, &work_id, enabled)
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_set_priority(
    work_id: String,
    priority: i32,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<()> {
    run(&app, &state, move |library| {
        library.set_priority(&work_id, priority)
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_set_light(
    work_id: String,
    light: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<()> {
    run(&app, &state, move |library| {
        library.set_light(&work_id, light)
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_set_disk_budget(
    bytes: Option<f64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<()> {
    let bytes = bytes
        .filter(|bytes| *bytes >= 0.0)
        .map(|bytes| bytes as u64);
    run(&app, &state, move |library| library.set_disk_budget(bytes)).await
}

#[tauri::command]
pub(crate) async fn library_pause(
    work_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<()> {
    run(&app, &state, move |library| library.pause(&work_id)).await
}

/// Resumes a paused work, or checks a work's source for changes.
#[tauri::command]
pub(crate) async fn library_resume(
    work_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<()> {
    run(&app, &state, move |library| library.resume(&work_id)).await
}

/// Removes a work and its index. The source file or folder is never touched.
#[tauri::command]
pub(crate) async fn library_remove_work(
    work_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<()> {
    run(&app, &state, move |library| library.remove_work(&work_id)).await
}

#[tauri::command]
pub(crate) async fn library_search(
    mut request: SearchRequest,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<SearchResult> {
    request.vault_key = vault_key(&state);
    run(&app, &state, move |library| library.search(&request)).await
}

/// What the Reference panel asks for: the note, where the cursor is, and the editor's
/// text when the note is open (the saved file is read otherwise).
#[derive(Debug, Deserialize, TS)]
pub struct ReferenceSuggestRequest {
    #[ts(type = "number")]
    pub revision: u64,
    pub path: String,
    #[serde(default)]
    #[ts(optional)]
    pub text: Option<String>,
    #[serde(default)]
    pub mode: ContextMode,
    /// 1-based line of the cursor.
    #[serde(default)]
    #[ts(optional)]
    pub cursor_line: Option<u32>,
    #[serde(default)]
    #[ts(optional)]
    pub selection: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub limit: Option<u32>,
}

#[tauri::command]
pub(crate) async fn library_suggest(
    request: ReferenceSuggestRequest,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<Suggestions> {
    let session = state.session()?;
    let vault_key = vault_key(&state);
    let library = library(&app, &state)?;
    spawn_blocking(move || {
        let text = match request.text {
            Some(text) => text,
            None => session.read_note_source(&request.path)?.text,
        };
        let note_key = session
            .note_identity_id(&request.path)?
            .unwrap_or_else(|| request.path.clone());
        let context = notes_library::note_context(
            &request.path,
            &text,
            request.mode,
            request.cursor_line,
            request.selection.as_deref(),
        );
        library
            .suggest(&SuggestRequest {
                revision: request.revision,
                vault_key,
                note_key: Some(note_key),
                context,
                limit: request.limit,
            })
            .map_err(HostError::from)
    })
    .await?
}

/// Pins, dismisses, or clears a mark on an article for one note (E4).
#[tauri::command]
pub(crate) async fn library_mark(
    path: String,
    work_id: String,
    article_id: String,
    mark: Option<Mark>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<()> {
    let session = state.session()?;
    let vault = required_vault_key(&state)?;
    let library = library(&app, &state)?;
    spawn_blocking(move || {
        let note_key = session
            .note_identity_id(&path)?
            .unwrap_or_else(|| path.clone());
        library
            .mark(&vault, &note_key, &work_id, &article_id, mark)
            .map_err(HostError::from)
    })
    .await?
}

#[tauri::command]
pub(crate) async fn library_article(
    work_id: String,
    article_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<ArticleView> {
    run(&app, &state, move |library| {
        library.article(&work_id, &article_id)
    })
    .await
}

/// The lead of a `ref:` link's article, or nothing when the link does not resolve.
#[tauri::command]
pub(crate) async fn library_preview(
    href: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<Option<ArticlePreview>> {
    run(&app, &state, move |library| library.preview(&href)).await
}

#[tauri::command]
pub(crate) async fn library_citation(
    work_id: String,
    article_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<String> {
    run(&app, &state, move |library| {
        library.citation(&work_id, &article_id)
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_excerpt(
    work_id: String,
    article_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<String> {
    run(&app, &state, move |library| {
        library.excerpt(&work_id, &article_id)
    })
    .await
}

/// Serves `library-asset://localhost/<work-id>/<path>`: images inside a work, for the
/// reader. Anything else is not found.
pub(crate) fn library_asset_response(
    app: &AppHandle,
    uri_path: &str,
) -> tauri::http::Response<Vec<u8>> {
    let Some((work, path)) = uri_path.trim_start_matches('/').split_once('/') else {
        return crate::commands::shell::image_not_found();
    };
    let (Some(work), Some(path)) = (
        notes_core::markdown::percent_decode_strict(work),
        notes_core::markdown::percent_decode_strict(path),
    ) else {
        return crate::commands::shell::image_not_found();
    };
    let state = app.state::<AppState>();
    let Ok(library) = library(app, &state) else {
        return crate::commands::shell::image_not_found();
    };
    match library.asset(&work, &path) {
        Ok((bytes, content_type)) => tauri::http::Response::builder()
            .status(tauri::http::StatusCode::OK)
            .header(tauri::http::header::CONTENT_TYPE, content_type)
            .header(tauri::http::header::CACHE_CONTROL, "no-store")
            .header(tauri::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff")
            .header(
                "Content-Security-Policy",
                "default-src 'none'; style-src 'unsafe-inline'",
            )
            .body(bytes)
            .unwrap_or_else(|_| tauri::http::Response::new(Vec::new())),
        Err(_) => crate::commands::shell::image_not_found(),
    }
}
