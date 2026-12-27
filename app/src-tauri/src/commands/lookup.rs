//! Search, links, tags, anchors, blocks and HTML sanitizing.

use crate::*;

#[tauri::command]
pub(crate) async fn search(
    query: String,
    limit: usize,
    state: State<'_, AppState>,
) -> HostResult<Vec<notes_core::Hit>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.search(&query, limit.min(1000))).await??)
}

#[tauri::command]
pub(crate) async fn link_resolve(
    target: String,
    state: State<'_, AppState>,
) -> HostResult<Option<LinkTarget>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.resolve_link(&target)).await??)
}

#[tauri::command]
pub(crate) async fn link_backlinks(
    path: String,
    state: State<'_, AppState>,
) -> HostResult<Vec<Backlink>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.backlinks(&path)).await??)
}

#[tauri::command]
pub(crate) async fn link_citing_notes(
    work_id: String,
    state: State<'_, AppState>,
) -> HostResult<Vec<notes_core::CitingNote>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.citing_notes(&work_id)).await??)
}

#[tauri::command]
pub(crate) async fn link_outgoing(
    path: String,
    state: State<'_, AppState>,
) -> HostResult<Vec<OutgoingLink>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.outgoing_links(&path)).await??)
}

/// Sanitises HTML fragments from a note (see `notes_core::sanitize_html`) for the editor
/// to set as `innerHTML`. Needs no vault; one answer per fragment, in order.
#[tauri::command]
pub(crate) async fn html_sanitize(fragments: Vec<String>) -> HostResult<Vec<String>> {
    Ok(spawn_blocking(move || {
        fragments
            .iter()
            .map(|f| notes_core::sanitize_html(f))
            .collect::<Vec<_>>()
    })
    .await?)
}

#[tauri::command]
pub(crate) async fn tag_list(state: State<'_, AppState>) -> HostResult<Vec<TagCount>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.tags()).await??)
}

#[tauri::command]
pub(crate) async fn tag_notes(tag: String, state: State<'_, AppState>) -> HostResult<Vec<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.notes_with_tag(&tag)).await??)
}

#[tauri::command]
pub(crate) async fn link_suggest(
    query: String,
    limit: usize,
    state: State<'_, AppState>,
) -> HostResult<Vec<LinkSuggestion>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.suggest_links(&query, limit.min(200))).await??)
}

#[tauri::command]
pub(crate) async fn link_suggest_for_note(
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
pub(crate) async fn note_anchors(
    path: String,
    state: State<'_, AppState>,
) -> HostResult<NoteAnchors> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.anchors(&path)).await??)
}

#[tauri::command]
pub(crate) async fn note_blocks(
    path: String,
    state: State<'_, AppState>,
) -> HostResult<NoteBlocks> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.blocks(&path)).await??)
}
