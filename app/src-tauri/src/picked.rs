//! The folders and files the person picked in a dialog this process opened. A command that
//! reads or writes outside the vault takes only these, so a path from the page is not enough.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use tauri::{AppHandle, State};
use tauri_plugin_dialog::{DialogExt, FilePath};

use crate::{HostError, HostResult};

#[derive(Default)]
pub(crate) struct Picked(Mutex<HashSet<PathBuf>>);

impl Picked {
    fn keep(&self, picked: Option<FilePath>) -> Option<String> {
        let path = picked?.into_path().ok()?;
        let text = path.to_str()?.to_string();
        self.0.lock().unwrap().insert(path);
        Some(text)
    }

    /// Makes the folder named in a save dialog. A name that is taken is refused, not replaced.
    fn make(&self, picked: Option<FilePath>) -> HostResult<Option<String>> {
        let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
            return Ok(None);
        };
        std::fs::create_dir(&path).map_err(|e| HostError {
            code: "invalid_input",
            message: format!("{} was not created: {e}", path.display()),
        })?;
        Ok(self.keep(Some(path.into())))
    }

    /// Refuses a path the person did not pick.
    pub(crate) fn require(&self, path: &str) -> HostResult<()> {
        if self.0.lock().unwrap().contains(Path::new(path)) {
            return Ok(());
        }
        Err(refused(path))
    }

    /// Refuses a path that is not a new name directly inside a picked folder.
    pub(crate) fn require_inside(&self, path: &str) -> HostResult<()> {
        let path_ref = Path::new(path);
        let named = matches!(
            path_ref.components().next_back(),
            Some(Component::Normal(_))
        );
        match path_ref.parent() {
            Some(parent) if named && self.0.lock().unwrap().contains(parent) => Ok(()),
            _ => Err(refused(path)),
        }
    }
}

fn refused(path: &str) -> HostError {
    HostError {
        code: "invalid_input",
        message: format!("{path} was not chosen in a dialog"),
    }
}

#[tauri::command]
pub(crate) async fn pick_folder(
    title: String,
    app: AppHandle,
    picked: State<'_, Picked>,
) -> HostResult<Option<String>> {
    Ok(picked.keep(app.dialog().file().set_title(title).blocking_pick_folder()))
}

#[tauri::command]
pub(crate) async fn create_folder(
    app: AppHandle,
    picked: State<'_, Picked>,
) -> HostResult<Option<String>> {
    let dialog = app.dialog().file().set_title("Create folder");
    picked.make(dialog.blocking_save_file())
}

#[tauri::command]
pub(crate) async fn pick_file(
    title: String,
    extensions: Vec<String>,
    app: AppHandle,
    picked: State<'_, Picked>,
) -> HostResult<Option<String>> {
    let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
    let dialog = app.dialog().file().add_filter(&title, &extensions);
    Ok(picked.keep(dialog.set_title(&title).blocking_pick_file()))
}

#[cfg(test)]
mod tests {
    use super::Picked;

    #[test]
    fn makes_a_new_folder_and_refuses_a_taken_name() {
        let picked = Picked::default();
        let parent = tempfile::tempdir().unwrap();
        let path = parent.path().join("Alpha");
        assert!(picked.make(Some(path.clone().into())).unwrap().is_some());
        assert!(path.is_dir());
        assert!(picked.require(path.to_str().unwrap()).is_ok());
        assert!(picked.make(Some(path.into())).is_err());
        assert!(picked.make(None).unwrap().is_none());
    }

    #[test]
    fn only_a_picked_path_or_a_new_name_inside_it_is_taken() {
        let picked = Picked::default();
        let chosen = if cfg!(windows) {
            r"C:\chosen"
        } else {
            "/chosen"
        };
        picked.keep(Some(std::path::PathBuf::from(chosen).into()));
        let inside = std::path::Path::new(chosen).join("Backup");
        let inside = inside.to_str().unwrap();
        assert!(picked.require(chosen).is_ok());
        assert!(picked.require(inside).is_err());
        assert!(picked.require_inside(inside).is_ok());
        assert!(picked.require_inside(chosen).is_err());
        assert!(picked.require_inside(&format!("{inside}/deeper")).is_err());
        assert!(picked.require_inside(&format!("{chosen}/..")).is_err());
    }
}
