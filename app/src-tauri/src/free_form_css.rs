//! The vault's own stylesheet in the desktop app (REQ-WRK-19 to REQ-WRK-21). The core
//! reads and filters it; the renderer receives serialized text and says when it is up.

use std::ffi::OsString;
use std::sync::Mutex;

use notes_core::VaultSession;
use notes_core::free_form::{self, FreeFormCssLoad, Loaded};
use notes_core::looks::{LookChange, LookTarget, NoteLooks};
use notes_core::metadata::WorkspaceProblem;
use tauri::State;
use tauri::async_runtime::spawn_blocking;

use crate::{ActiveVault, AppState, HostResult, require_current_generation};

/// One start of the app: `--safe` applies no CSS file and writes nothing.
pub(crate) struct Start {
    id: String,
    safe: bool,
    /// The version whose line heights moved with the cursor, so it was not kept.
    refused: Mutex<String>,
}

impl Start {
    pub(crate) fn new(mut arguments: impl Iterator<Item = OsString>) -> Self {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        Self {
            id: format!("{}-{}", std::process::id(), now.as_nanos()),
            safe: arguments.any(|argument| argument == "--safe"),
            refused: Mutex::default(),
        }
    }

    pub(crate) fn refused(&self) -> String {
        self.refused.lock().unwrap().clone()
    }
}

/// The theme whose own stylesheet applies on this device. A state file that cannot be
/// read is reported by the theme's own load, and here brings no theme file.
pub(crate) fn chosen_theme(active: &ActiveVault) -> Option<String> {
    let named = active.layout_theme.lock().unwrap().clone();
    let choice = match named {
        Some(theme) => Some(theme),
        None => active.workspace_state.read().ok()?.active_theme,
    };
    free_form::chosen_theme(active.session.vault().root(), choice.as_deref())
}

fn read(session: &VaultSession, theme: Option<&str>) -> notes_core::Result<Loaded> {
    free_form::load(session.vault().root(), session.store_dir(), theme)
}

fn load(
    session: &VaultSession,
    theme: Option<&str>,
    run: &str,
    safe: bool,
) -> notes_core::Result<FreeFormCssLoad> {
    let loaded = read(session, theme)?.load;
    if safe {
        return Ok(FreeFormCssLoad {
            safe_start: loaded.enabled,
            ..FreeFormCssLoad::default()
        });
    }
    if let Some(store) = session.store_dir()
        && !(loaded.css.is_empty() && loaded.theme_css.is_empty())
        && !free_form::begin(store, run, &loaded.hash)?
    {
        return Ok(read(session, theme)?.load);
    }
    Ok(loaded)
}

async fn load_for(active: ActiveVault, state: &AppState) -> HostResult<FreeFormCssLoad> {
    let (run, safe) = (state.free_form.id.clone(), state.free_form.safe);
    Ok(spawn_blocking(move || {
        let theme = chosen_theme(&active);
        load(&active.session, theme.as_deref(), &run, safe)
    })
    .await??)
}

/// The stylesheet for the open vault. A file that cannot be read is an error, so the
/// renderer keeps what it applied before.
#[tauri::command]
pub(crate) async fn free_form_css_load(state: State<'_, AppState>) -> HostResult<FreeFormCssLoad> {
    load_for(state.active_vault()?, &state).await
}

/// Turns the stylesheet on or off for this device, and returns what applies now.
#[tauri::command]
pub(crate) async fn free_form_css_set_enabled(
    enabled: bool,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<FreeFormCssLoad> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let store = active
        .session
        .store_dir()
        .ok_or_else(crate::read_only)?
        .to_owned();
    spawn_blocking(move || free_form::write_switch(&store, enabled)).await??;
    load_for(active, &state).await
}

/// The workbench is up with this version, or refused it because line heights moved.
#[tauri::command]
pub(crate) async fn free_form_css_ready(
    hash: String,
    applied: bool,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<()> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    *state.free_form.refused.lock().unwrap() = if applied { String::new() } else { hash.clone() };
    let Some(store) = active.session.store_dir().map(ToOwned::to_owned) else {
        return Ok(());
    };
    Ok(spawn_blocking(move || free_form::ready(&store, &hash, applied)).await??)
}

/// Every look, and which notes have one (REQ-WRK-30).
#[tauri::command]
pub(crate) async fn note_looks(state: State<'_, AppState>) -> HostResult<NoteLooks> {
    let session = state.active_vault()?.session;
    Ok(spawn_blocking(move || session.note_looks()).await??)
}

/// Gives notes a look, or takes theirs away. No note's file is touched.
#[tauri::command]
pub(crate) async fn note_look_set(
    paths: Vec<String>,
    look: Option<String>,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<NoteLooks> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    Ok(spawn_blocking(move || active.session.set_note_look(&paths, look.as_deref())).await??)
}

/// The style panel's write for a look: the named properties, in `looks.json`.
#[tauri::command]
pub(crate) async fn note_look_change(
    target: LookTarget,
    name: String,
    changes: Vec<LookChange>,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<NoteLooks> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    Ok(spawn_blocking(move || active.session.change_look(target, &name, &changes)).await??)
}

/// The names of the font families on this device, for choosing one.
#[tauri::command]
pub(crate) async fn device_fonts() -> HostResult<Vec<String>> {
    Ok(spawn_blocking(|| {
        let mut fonts = fontdb::Database::new();
        fonts.load_system_fonts();
        family_names(
            fonts
                .faces()
                .filter_map(|face| face.families.first().map(|(name, _)| name.clone())),
        )
    })
    .await?)
}

/// Each family once, in order, without the ones a system hides behind a mark.
fn family_names(found: impl Iterator<Item = String>) -> Vec<String> {
    let mut names = found
        .filter(|name| !name.trim().is_empty() && !name.starts_with(['.', '@']))
        .collect::<Vec<_>>();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

fn look_problems(session: &VaultSession) -> impl Iterator<Item = WorkspaceProblem> {
    notes_core::looks::problems(session.vault().root())
        .into_iter()
        .map(|message| WorkspaceProblem {
            path: notes_core::looks::LOOKS_PATH.to_owned(),
            code: "looks.invalid".to_owned(),
            message,
            severity: Some(notes_core::metadata::DiagnosticSeverity::Warning),
            key: None,
        })
}

/// What the stylesheet and the looks report, for the diagnostics panel.
pub(crate) fn problems(
    session: &VaultSession,
    theme: Option<&str>,
    refused: &str,
) -> Vec<WorkspaceProblem> {
    let loaded = match read(session, theme) {
        Ok(loaded) => loaded,
        Err(error) => {
            return vec![free_form::problem(
                "css.unreadable",
                format!("The file cannot be read now: {error}"),
            )];
        }
    };
    let mut problems = loaded.problems;
    problems.extend(look_problems(session));
    if !refused.is_empty() && loaded.load.hash == refused {
        problems.push(free_form::problem(
            "css.height_check",
            "This version was not applied, because lines of a note changed height when the cursor moved.".into(),
        ));
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn vault_with(sheet: &str, data: &Path) -> (tempfile::TempDir, VaultSession) {
        let vault = tempfile::tempdir().unwrap();
        let path = vault.path().join(free_form::STYLESHEET_PATH);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, sheet).unwrap();
        let session = VaultSession::open(vault.path(), data, |_| {}).unwrap();
        (vault, session)
    }

    #[test]
    fn a_font_family_is_listed_once_and_hidden_ones_are_left_out() {
        let found = ["Beta", "alpha", ".Hidden", "Beta", "@Beta", " "];
        assert_eq!(
            family_names(found.into_iter().map(str::to_owned)),
            ["alpha", "Beta"]
        );
    }

    #[test]
    fn a_safe_start_applies_nothing_and_writes_nothing() {
        let data = tempfile::tempdir().unwrap();
        let (_vault, session) = vault_with(".item { color: red; }", data.path());
        let store = session.store_dir().unwrap();
        free_form::write_switch(store, true).unwrap();

        let safe = load(&session, None, "one", true).unwrap();
        assert!(safe.safe_start && !safe.enabled && safe.css.is_empty());
        assert!(!store.join(free_form::BOOT_FILE).exists());
        assert_eq!(free_form::read_switch(store), free_form::Switch::On);

        assert!(
            load(&session, None, "one", false)
                .unwrap()
                .css
                .contains(".item")
        );
        // That start never said it was up, so the next one leaves the CSS off.
        assert!(!load(&session, None, "two", false).unwrap().enabled);
        assert_eq!(problems(&session, None, "")[0].code, "css.boot_disabled");
    }

    #[test]
    fn only_the_safe_argument_makes_a_safe_start() {
        let start = |list: &[&str]| Start::new(list.iter().map(OsString::from)).safe;
        assert!(start(&["--safe"]));
        assert!(!start(&[]) && !start(&["--safer", "safe"]));
    }

    #[test]
    fn a_refused_version_is_reported_until_the_file_changes() {
        let data = tempfile::tempdir().unwrap();
        let (vault, session) = vault_with(".item { color: red; }", data.path());
        free_form::write_switch(session.store_dir().unwrap(), true).unwrap();
        let hash = load(&session, None, "one", false).unwrap().hash;
        assert_eq!(problems(&session, None, &hash)[0].code, "css.height_check");
        std::fs::write(
            vault.path().join(free_form::STYLESHEET_PATH),
            ".item { color: blue; }",
        )
        .unwrap();
        assert!(problems(&session, None, &hash).is_empty());
    }

    #[test]
    fn the_page_policy_limits_fonts_but_keeps_remote_images() {
        let config = include_str!("../tauri.conf.json");
        assert!(config.contains("font-src 'self' data:;"));
        assert!(config.contains("img-src 'self' data: blob: https: http:"));
    }
}
