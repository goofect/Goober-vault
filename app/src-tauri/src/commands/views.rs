//! Typed queries, workspace state, saved views, layouts and the keymap.

use crate::picked::Picked;
use crate::*;

#[tauri::command]
pub(crate) async fn typed_query(
    request: QueryRequest,
    state: State<'_, AppState>,
) -> HostResult<QueryPage> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.query(&request)).await??)
}

#[tauri::command]
pub(crate) async fn query_subscribe(
    request: QueryRequest,
    state: State<'_, AppState>,
) -> HostResult<QuerySubscription> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.query_subscribe(request)).await??)
}

#[tauri::command]
pub(crate) async fn query_unsubscribe(
    subscription_id: String,
    state: State<'_, AppState>,
) -> HostResult<bool> {
    Ok(state.session()?.query_unsubscribe(&subscription_id))
}

#[tauri::command]
pub(crate) async fn workspace_state_read(
    state: State<'_, AppState>,
) -> HostResult<workspace_state::WorkspaceState> {
    let store = state.active_vault()?.workspace_state;
    spawn_blocking(move || store.read()).await?
}

#[tauri::command]
pub(crate) async fn workspace_state_write(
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

/// Moves canvas cards (W6). The renderer sends card IDs and coordinates only, never a view
/// spec, and a view changed on disk since it was read conflicts.
#[tauri::command]
pub(crate) async fn canvas_cards_move(
    request: notes_core::views::CanvasMoveRequest,
    state: State<'_, AppState>,
) -> HostResult<notes_core::views::SavedViewDocument> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.save_canvas_moves(request)).await??)
}

/// Adds and removes canvas cards (W6). Removing a card never touches its note.
#[tauri::command]
pub(crate) async fn canvas_cards_edit(
    request: notes_core::views::CanvasEditRequest,
    state: State<'_, AppState>,
) -> HostResult<notes_core::views::SavedViewDocument> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.save_canvas_edits(request)).await??)
}

/// The largest `.canvas` file `canvas_import` reads.
const CANVAS_IMPORT_LIMIT: u64 = 16 * 1024 * 1024;

/// Imports an Obsidian `.canvas` file the person picked as a new canvas view (REQ-COL-04).
/// The file is read only, never changed; its content is untrusted and is parsed by the core.
#[tauri::command]
pub(crate) async fn canvas_import(
    path: String,
    state: State<'_, AppState>,
    picked: State<'_, Picked>,
) -> HostResult<notes_core::views::SavedViewDocument> {
    picked.require(&path)?;
    let session = state.session()?;
    spawn_blocking(move || {
        let source = std::path::PathBuf::from(&path);
        let io = |error: std::io::Error| HostError {
            code: "io",
            message: format!("{path}: {error}"),
        };
        let metadata = std::fs::metadata(&source).map_err(io)?;
        if !metadata.is_file() || metadata.len() > CANVAS_IMPORT_LIMIT {
            return Err(HostError {
                code: "invalid_input",
                message: format!("{path} is not a canvas file of at most 16 MiB"),
            });
        }
        let text = std::fs::read_to_string(&source).map_err(io)?;
        let name = source
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(session.import_canvas(&name, &text)?)
    })
    .await?
}

/// Exports a canvas view to a new `.canvas` file at the vault root and returns its path.
#[tauri::command]
pub(crate) async fn canvas_export(
    view_id: String,
    state: State<'_, AppState>,
) -> HostResult<String> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.export_canvas(&view_id)).await??)
}

#[tauri::command]
pub(crate) async fn saved_views_list(
    state: State<'_, AppState>,
) -> HostResult<notes_core::views::SavedViewRegistry> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.saved_views()).await??)
}

#[tauri::command]
pub(crate) async fn layouts_list(
    state: State<'_, AppState>,
) -> HostResult<notes_core::layouts::LayoutRegistry> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.layouts()).await?)
}

#[tauri::command]
pub(crate) async fn keymap_read(
    state: State<'_, AppState>,
) -> HostResult<notes_core::keymap::KeymapFile> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.keymap()).await?)
}

#[tauri::command]
pub(crate) async fn layout_save(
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
pub(crate) async fn layout_save_text(
    request: notes_core::layouts::LayoutSaveTextRequest,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<notes_core::layouts::LayoutDocument> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || session.save_layout_text(request)).await??)
}

/// The exact text and revision of a layout file, for the layout maker's base text.
#[tauri::command]
pub(crate) async fn layout_read_text(
    id: String,
    state: State<'_, AppState>,
) -> HostResult<notes_core::layouts::LayoutTextRead> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.read_layout_text(&id)).await??)
}

/// The layout maker's write (`docs/free-form-css.md` section 8): one core edit applied to the
/// file as it is now, revision-checked, validated by the layout reader.
#[tauri::command]
pub(crate) async fn layout_maker_edit(
    request: notes_core::layouts::LayoutMakerEditRequest,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<notes_core::layouts::LayoutMakerEditResult> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || session.apply_layout_maker_edit(request)).await??)
}

/// Undo and redo for the layout maker: exact text back, only while the file is at the revision
/// the maker last wrote.
#[tauri::command]
pub(crate) async fn layout_restore_text(
    request: notes_core::layouts::LayoutRestoreTextRequest,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<notes_core::layouts::LayoutDocument> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || session.restore_layout_text(request)).await??)
}

#[tauri::command]
pub(crate) async fn layout_copy(
    request: notes_core::layouts::LayoutCopyRequest,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<notes_core::layouts::LayoutDocument> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || session.copy_layout_file(request)).await??)
}

/// Moves a layout file to `.notes-app/layouts/.deleted/`. Nothing is removed.
#[tauri::command]
pub(crate) async fn layout_delete(
    request: notes_core::layouts::LayoutDeleteRequest,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<notes_core::layouts::LayoutDeleteResult> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || session.delete_layout_file(request)).await??)
}

#[tauri::command]
pub(crate) async fn layout_undelete(
    request: notes_core::layouts::LayoutUndeleteRequest,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<notes_core::layouts::LayoutDocument> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || session.undelete_layout_file(request)).await??)
}

/// Applies one layout-tree edit to unsaved draft text. This reads and writes no file; the
/// editor still saves through the revision-checked `layout_save_text`.
#[tauri::command]
pub(crate) async fn layout_edit_draft(
    request: notes_core::layouts::LayoutDraftEditRequest,
) -> HostResult<notes_core::layouts::LayoutDraftEditResult> {
    Ok(
        spawn_blocking(move || notes_core::layouts::apply_layout_draft_edit(request))
            .await?
            .map_err(notes_core::Error::InvalidQuery)?,
    )
}

#[tauri::command]
pub(crate) async fn saved_view_read(
    id: String,
    state: State<'_, AppState>,
) -> HostResult<notes_core::views::SavedViewDocument> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.read_saved_view(&id)).await??)
}

#[tauri::command]
pub(crate) async fn saved_view_run(
    request: notes_core::views::SavedViewRequest,
    state: State<'_, AppState>,
) -> HostResult<notes_core::views::SavedViewResult> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.run_saved_view(&request)).await??)
}

/// `context.compile` (W5, D127): the same read-only packet `notes context` prints.
#[tauri::command]
pub(crate) async fn context_compile(
    request: notes_core::context::ContextRequest,
    state: State<'_, AppState>,
) -> HostResult<notes_core::context::ContextPacket> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.compile_context(&request)).await??)
}

#[tauri::command]
pub(crate) async fn layout_panel_view_run(
    request: notes_core::views::LayoutPanelViewRequest,
    state: State<'_, AppState>,
) -> HostResult<notes_core::views::SavedViewResult> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.run_layout_panel_view(&request)).await??)
}

#[tauri::command]
pub(crate) async fn saved_view_write_back(
    request: notes_core::views::SavedViewWriteBack,
    state: State<'_, AppState>,
) -> HostResult<notes_core::views::SavedViewWriteBackOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.saved_view_write_back(request)).await??)
}
