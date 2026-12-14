//! The free-form stylesheet in the desktop app (roadmap W2, D156). The core reads and
//! checks the file; the renderer only receives serialized text and diagnostics.

use notes_core::VaultSession;
use notes_core::css::{FreeFormCssLoad, load_free_form_css, write_free_form_switch};
use notes_core::metadata::WorkspaceProblem;
use std::sync::Arc;
use tauri::State;
use tauri::async_runtime::spawn_blocking;

use crate::{AppState, HostResult, require_current_generation};

fn load(session: &VaultSession) -> notes_core::Result<FreeFormCssLoad> {
    load_free_form_css(session.vault().root(), session.store_dir())
}

/// The stylesheet for the open vault. A file that cannot be read is an error, so the
/// renderer keeps what it applied before.
#[tauri::command]
pub(crate) async fn free_form_css_load(state: State<'_, AppState>) -> HostResult<FreeFormCssLoad> {
    let session = state.session()?;
    Ok(spawn_blocking(move || load(&session)).await??)
}

/// Turns the stylesheet on or off for this device and returns the result.
#[tauri::command]
pub(crate) async fn free_form_css_set_enabled(
    enabled: bool,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<FreeFormCssLoad> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    spawn_blocking(move || {
        let store = session.store_dir().ok_or_else(crate::read_only)?;
        write_free_form_switch(store, enabled)?;
        Ok(load(&session)?)
    })
    .await?
}

/// What the free-form CSS reports, for the diagnostics panel.
pub(crate) fn problems(session: &Arc<VaultSession>) -> Vec<WorkspaceProblem> {
    let Ok(loaded) = load(session) else {
        return Vec::new();
    };
    loaded
        .diagnostics
        .into_iter()
        .map(|diagnostic| WorkspaceProblem {
            path: notes_core::css::FREE_FORM_STYLESHEET_PATH.to_owned(),
            message: match diagnostic.line {
                Some(line) => format!("Line {line}: {}", diagnostic.message),
                None => diagnostic.message,
            },
            code: diagnostic.code,
            severity: Some(diagnostic.severity),
            key: None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_reach_the_panel_only_when_the_switch_is_on() {
        let vault = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let style = vault
            .path()
            .join(notes_core::css::FREE_FORM_STYLESHEET_PATH);
        std::fs::create_dir_all(style.parent().unwrap()).unwrap();
        std::fs::write(
            &style,
            "@import url(\"https://example.test/a.css\");\n.item { color: red; }",
        )
        .unwrap();
        let session = Arc::new(VaultSession::open(vault.path(), data.path(), |_| {}).unwrap());

        assert!(problems(&session).is_empty());
        write_free_form_switch(session.store_dir().unwrap(), true).unwrap();
        let found = problems(&session);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].code, "css.blocked_at_rule");
        assert!(found[0].message.starts_with("Line 1:"));
    }

    #[test]
    fn the_page_policy_limits_fonts_but_keeps_remote_images() {
        let config = include_str!("../tauri.conf.json");
        assert!(config.contains("font-src 'self' data:;"));
        assert!(config.contains("img-src 'self' data: blob: https: http:"));
    }
}
