use notes_core::constructors::ConstructorSelection;
use tauri::State;
use tauri::async_runtime::spawn_blocking;

use crate::{AppState, HostResult};

#[tauri::command]
pub(super) async fn constructor_selection(
    schema_hints: Vec<String>,
    state: State<'_, AppState>,
) -> HostResult<ConstructorSelection> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.constructor_selection(&schema_hints)).await??)
}
