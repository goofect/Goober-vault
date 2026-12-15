//! Typed queries, workspace state, saved views, layouts and the keymap.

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
