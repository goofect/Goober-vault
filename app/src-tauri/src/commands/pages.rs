//! A note's pages and the other folders a note is listed in.

use crate::*;
use notes_core::NoteFolders;

/// The edits for one change to a note's pages, on the editor's text.
#[tauri::command]
pub(crate) async fn page_edits(text: String, change: PageOp) -> HostResult<Vec<SourceEdit>> {
    Ok(spawn_blocking(move || notes_core::edit_pages(&text, &change)).await??)
}

#[tauri::command]
pub(crate) async fn note_pages(
    path: String,
    state: State<'_, AppState>,
) -> HostResult<Vec<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.note_pages(&path)).await??)
}

#[tauri::command]
pub(crate) async fn note_folders(state: State<'_, AppState>) -> HostResult<NoteFolders> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.note_folders()).await??)
}

#[tauri::command]
pub(crate) async fn note_folder_set(
    path: String,
    folder: String,
    pages: Option<Vec<String>>,
    state: State<'_, AppState>,
) -> HostResult<NoteFolders> {
    let session = state.session()?;
    Ok(
        spawn_blocking(move || session.set_note_folder(&path, &folder, pages.as_deref()))
            .await??,
    )
}

#[tauri::command]
pub(crate) async fn note_page_rename(
    path: String,
    from: String,
    to: String,
    state: State<'_, AppState>,
) -> HostResult<NoteFolders> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.rename_note_page(&path, &from, &to)).await??)
}
