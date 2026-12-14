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
