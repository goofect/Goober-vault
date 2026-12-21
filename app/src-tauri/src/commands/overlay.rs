//! Ontology overlay reads: labels, redirects, inferred edges and qualifiers of a note, and
//! declared concepts. Read-only; the declarations stay in files under `.notes-app/`.

use notes_core::{NoteOverlay, OverlayConcept};

use crate::*;

#[tauri::command]
pub(crate) async fn note_overlay(
    path: String,
    state: State<'_, AppState>,
) -> HostResult<Option<NoteOverlay>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.note_overlay(&path)).await??)
}

#[tauri::command]
pub(crate) async fn concept_search(
    query: String,
    limit: usize,
    state: State<'_, AppState>,
) -> HostResult<Vec<OverlayConcept>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.concept_search(&query, limit.min(200))).await??)
}
