//! Real-time collaboration on shared notes (W7). Each command names an open live
//! session; the editor applies returned batches without history, so they never echo.

use crate::*;
use notes_core::collab::CollabSync;

/// Shares the session's note when `.notes-app/collab.json` covers it; `Off` otherwise.
#[tauri::command]
pub(crate) async fn collab_open(
    key: String,
    revision: u32,
    state: State<'_, AppState>,
) -> HostResult<CollabSync> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.collab_open(&key, revision)).await??)
}

/// One sync pass: writes queued local updates and applies other devices' new ones.
#[tauri::command]
pub(crate) async fn collab_pull(
    key: String,
    revision: u32,
    state: State<'_, AppState>,
) -> HostResult<CollabSync> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.collab_pull(&key, revision)).await??)
}

/// Writes the converged text to the `.md` file if this device holds the lease.
#[tauri::command]
pub(crate) async fn collab_materialize(
    key: String,
    state: State<'_, AppState>,
) -> HostResult<CollabSync> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.collab_materialize(&key)).await??)
}

/// Finishes a three-way compare on a paused shared note (REQ-EDT-16).
#[tauri::command]
pub(crate) async fn collab_resolve(
    key: String,
    revision: u32,
    text: String,
    disk_hash: String,
    state: State<'_, AppState>,
) -> HostResult<CollabSync> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.collab_resolve(&key, revision, &text, &disk_hash)).await??)
}

/// Undoes or redoes this device's last text step on a shared note (D108).
#[tauri::command]
pub(crate) async fn collab_undo(
    key: String,
    revision: u32,
    redo: bool,
    state: State<'_, AppState>,
) -> HostResult<CollabSync> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.collab_undo(&key, revision, redo)).await??)
}

/// Ends the current undo step, so the next edit is undone on its own.
#[tauri::command]
pub(crate) fn collab_split_undo(key: String, state: State<'_, AppState>) -> HostResult<()> {
    Ok(state.session()?.collab_split_undo(&key)?)
}
