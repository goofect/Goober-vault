use notes_core::theme::{ThemeLoad, load_theme};
use tauri::State;

#[tauri::command]
pub(crate) async fn theme_active(
    state: State<'_, crate::AppState>,
) -> crate::HostResult<ThemeLoad> {
    let active = state.active_vault()?;
    let session = active.session;
    let workspace_state = active.workspace_state;
    tauri::async_runtime::spawn_blocking(move || {
        let workspace = workspace_state.read()?;
        let theme_directory = session.vault().root().join(".notes-app/themes");
        Ok(load_theme(
            &theme_directory,
            workspace.active_theme.as_deref(),
        ))
    })
    .await?
}
