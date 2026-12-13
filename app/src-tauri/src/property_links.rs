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
