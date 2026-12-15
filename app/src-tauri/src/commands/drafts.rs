//! Unsaved drafts and the close handshake.

use crate::*;

/// Stores conflict text in app data, outside the vault. Reading it does not remove it;
/// the UI deletes it only after restoring, discarding, or saving the text.
#[tauri::command]
pub(crate) async fn draft_put(
    path: String,
    text: String,
    state: State<'_, AppState>,
) -> HostResult<()> {
    let drafts = state.drafts()?;
    spawn_blocking(move || drafts.put(&path, &text)).await??;
    Ok(())
}

#[tauri::command]
pub(crate) async fn draft_list(state: State<'_, AppState>) -> HostResult<Vec<String>> {
    // A read-only vault has no draft store, so it has no drafts to list.
    let Some(drafts) = state.active_vault()?.drafts else {
        return Ok(Vec::new());
    };
    spawn_blocking(move || drafts.list()).await?
}

#[tauri::command]
pub(crate) async fn draft_read(
    path: String,
    state: State<'_, AppState>,
) -> HostResult<Option<String>> {
    let drafts = state.drafts()?;
    spawn_blocking(move || drafts.read(&path)).await?
}

#[tauri::command]
pub(crate) async fn draft_delete(path: String, state: State<'_, AppState>) -> HostResult<()> {
    let drafts = state.drafts()?;
    spawn_blocking(move || drafts.delete(&path)).await??;
    Ok(())
}

/// The frontend reports whether its bounded flush completed. A rejected or timed out
/// flush cancels the close request and leaves the app open.
#[tauri::command]
pub(crate) fn close_request_complete(
    request_id: u64,
    allow: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<()> {
    let target = {
        let mut close = state.close.lock().unwrap();
        if close.pending.as_ref().map(|pending| pending.request_id) != Some(request_id) {
            return Ok(());
        }
        close.pending.take().map(|pending| pending.target)
    };
    let Some(target) = target else {
        return Ok(());
    };
    if !allow {
        return Ok(());
    }

    match target {
        CloseTarget::Window(label) => {
            {
                let mut close = state.close.lock().unwrap();
                close.approved_window_close = Some(label.clone());
                close.approved_exit = true;
            }
            let Some(window) = app.get_webview_window(&label) else {
                let mut close = state.close.lock().unwrap();
                close.approved_window_close = None;
                close.approved_exit = false;
                return Ok(());
            };
            if let Err(error) = window.close() {
                let mut close = state.close.lock().unwrap();
                close.approved_window_close = None;
                close.approved_exit = false;
                return Err(error.into());
            }
        }
        CloseTarget::App => {
            state.close.lock().unwrap().approved_exit = true;
            app.exit(0);
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn close_handler_ready(ready: bool, state: State<'_, AppState>) {
    let mut close = state.close.lock().unwrap();
    close.guard_enabled = ready;
    if !ready {
        close.pending = None;
    }
}
