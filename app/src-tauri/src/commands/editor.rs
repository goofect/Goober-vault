//! Rendering, live editor sessions, view blocks, reading and saving notes.

use crate::*;

#[tauri::command]
pub(crate) async fn note_render(
    path: String,
    state: State<'_, AppState>,
) -> HostResult<RenderedNote> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.render_note(&path)).await??)
}

/// Opens or restarts the live parse for an editor session (REQ-EDT-10). `source` is the
/// session's exact text when it is not the file on disk.
#[tauri::command]
pub(crate) async fn live_open(
    key: String,
    path: String,
    source: Option<String>,
    revision: u32,
    state: State<'_, AppState>,
) -> HostResult<notes_core::live::LiveParse> {
    let session = state.session()?;
    Ok(
        spawn_blocking(move || session.live_open(&key, &path, source.as_deref(), revision))
            .await??,
    )
}

/// Feeds an editor session's coalesced edit batches and returns the reparsed blocks,
/// tagged with `revision` (D44).
#[tauri::command]
pub(crate) async fn live_edit(
    key: String,
    revision: u32,
    batches: Vec<Vec<SourceEdit>>,
    state: State<'_, AppState>,
) -> HostResult<notes_core::live::LiveParse> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.live_edit(&key, revision, &batches)).await??)
}

#[tauri::command]
pub(crate) async fn block_identity_path(
    block_id: String,
    state: State<'_, AppState>,
) -> HostResult<Option<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.block_identity_path(&block_id)).await??)
}

/// Resolves an unanchored block mirror against the source held by its live session.
#[tauri::command]
pub(crate) async fn live_block_ordinal(
    key: String,
    path: String,
    block_id: String,
    state: State<'_, AppState>,
) -> HostResult<(u32, Option<u32>)> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.live_block_ordinal(&key, &path, &block_id)).await??)
}

#[tauri::command]
pub(crate) fn live_close(key: String, state: State<'_, AppState>) -> HostResult<()> {
    state.session()?.live_close(&key);
    Ok(())
}

/// Runs a fenced `view` block from the open session's live document (REQ-VUE-11).
#[tauri::command]
pub(crate) async fn view_block_run(
    request: notes_core::view_block::ViewBlockRequest,
    state: State<'_, AppState>,
) -> HostResult<notes_core::view_block::ViewBlockResult> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.run_view_block(&request)).await??)
}

/// Save as view on an inline view block (D99): a new file with a generated ID.
#[tauri::command]
pub(crate) async fn view_block_save(
    request: notes_core::view_block::ViewBlockSaveRequest,
    state: State<'_, AppState>,
) -> HostResult<notes_core::views::SavedViewDocument> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.save_view_block(&request)).await??)
}

#[tauri::command]
pub(crate) async fn note_read(path: String, state: State<'_, AppState>) -> HostResult<NoteSource> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.read_note_source(&path)).await??)
}

#[tauri::command]
pub(crate) async fn note_check(
    path: String,
    base: Revision,
    state: State<'_, AppState>,
) -> HostResult<NoteState> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.check_note(&path, &base)).await??)
}

#[tauri::command]
pub(crate) async fn note_save(
    path: String,
    text: String,
    base: Revision,
    state: State<'_, AppState>,
) -> HostResult<SaveOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.save_note(&path, &text, &base)).await??)
}

#[tauri::command]
pub(crate) async fn note_save_edits(
    path: String,
    batches: Vec<Vec<SourceEdit>>,
    base: Revision,
    state: State<'_, AppState>,
) -> HostResult<SaveOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.save_note_edits(&path, &batches, &base)).await??)
}

#[tauri::command]
pub(crate) async fn note_apply_edits(
    source: String,
    batches: Vec<Vec<SourceEdit>>,
) -> HostResult<String> {
    Ok(spawn_blocking(move || {
        apply_editor_batches(&source, &batches)
            .map_err(|error| notes_core::Error::UnsafePatch(error.to_string()))
    })
    .await??)
}
