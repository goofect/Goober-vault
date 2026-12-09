//! Device-local workspace preferences stored beside the per-vault app data.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Deserializer, Serialize};
use ts_rs::TS;

use crate::{HostError, HostResult};

const FORMAT_VERSION: u32 = 3;
const MAX_BYTES: u64 = 64 * 1024;
const FILE_NAME: &str = "workspace-state.json";
const MIN_SIDEBAR_WIDTH: u16 = 180;
const MAX_SIDEBAR_WIDTH: u16 = 640;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct WorkspaceState {
    pub format_version: u32,
    pub sidebar_width: u16,
    pub sidebar_hidden: bool,
    pub active_layout_id: Option<String>,
    pub active_tabs: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkspaceStateWire {
    format_version: u32,
    sidebar_width: u16,
    sidebar_hidden: bool,
    #[serde(deserialize_with = "deserialize_present_option")]
    active_layout_id: Option<String>,
    active_tabs: BTreeMap<String, BTreeMap<String, String>>,
}

fn deserialize_present_option<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer)
}

impl<'de> Deserialize<'de> for WorkspaceState {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = WorkspaceStateWire::deserialize(deserializer)?;
        Ok(Self {
            format_version: value.format_version,
            sidebar_width: value.sidebar_width,
            sidebar_hidden: value.sidebar_hidden,
            active_layout_id: value.active_layout_id,
            active_tabs: value.active_tabs,
        })
    }
}

impl Default for WorkspaceState {
    fn default() -> Self {
        Self {
            format_version: FORMAT_VERSION,
            sidebar_width: 280,
            sidebar_hidden: false,
            active_layout_id: None,
            active_tabs: BTreeMap::new(),
        }
    }
}

impl WorkspaceState {
    fn validate(&self) -> HostResult<()> {
        if self.format_version > FORMAT_VERSION {
            return Err(workspace_error(
                "unsupported_workspace_state_version",
                format!(
                    "Workspace state format {} is newer than this app supports.",
                    self.format_version
                ),
            ));
        }
        if self.format_version != FORMAT_VERSION {
            return Err(workspace_error(
                "invalid_workspace_state",
                "Workspace state has an unsupported format version.".into(),
            ));
        }
        if !(MIN_SIDEBAR_WIDTH..=MAX_SIDEBAR_WIDTH).contains(&self.sidebar_width) {
            return Err(workspace_error(
                "invalid_workspace_state",
                "Workspace state has an invalid sidebar width.".into(),
            ));
        }
        let size = serde_json::to_vec(self)
            .map_err(|error| workspace_error("invalid_workspace_state", error.to_string()))?
            .len() as u64;
        if size > MAX_BYTES {
            return Err(workspace_error(
                "workspace_state_too_large",
                "Workspace state exceeds the supported size; the existing file was left untouched."
                    .into(),
            ));
        }
        Ok(())
    }
}

/// `path` is `None` for D66 read-only sessions. Those sessions can update only this
/// in-memory value and never create or modify a file.
pub struct WorkspaceStateStore {
    path: Option<PathBuf>,
    disk_lock: Mutex<()>,
    memory: Mutex<WorkspaceState>,
}

impl WorkspaceStateStore {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            disk_lock: Mutex::new(()),
            memory: Mutex::new(WorkspaceState::default()),
        }
    }

    pub fn for_store_dir(store_dir: Option<&Path>) -> Self {
        Self::new(store_dir.map(|directory| directory.join(FILE_NAME)))
    }

    pub fn read(&self) -> HostResult<WorkspaceState> {
        let _disk = self.disk_lock.lock().unwrap();
        let Some(path) = &self.path else {
            return Ok(self.memory.lock().unwrap().clone());
        };
        let value = read_state(path)?;
        *self.memory.lock().unwrap() = value.clone();
        Ok(value)
    }

    pub fn write(&self, value: WorkspaceState) -> HostResult<WorkspaceState> {
        let _disk = self.disk_lock.lock().unwrap();
        value.validate()?;
        if let Some(path) = &self.path {
            let _existing = read_state(path)?;
            write_state(path, &value)?;
        }
        *self.memory.lock().unwrap() = value.clone();
        Ok(value)
    }
}

fn read_state(path: &Path) -> HostResult<WorkspaceState> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(WorkspaceState::default());
        }
        Err(error) => {
            return Err(workspace_error(
                "workspace_state_io",
                format!("Could not read workspace state: {error}"),
            ));
        }
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(workspace_error(
            "workspace_state_unsafe",
            "Workspace state must be a regular file; the existing entry was left untouched.".into(),
        ));
    }
    if metadata.len() > MAX_BYTES {
        return Err(workspace_error(
            "workspace_state_too_large",
            "Workspace state exceeds the supported size; the existing file was left untouched."
                .into(),
        ));
    }

    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| {
            workspace_error(
                "workspace_state_io",
                format!("Could not read workspace state: {error}"),
            )
        })?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(workspace_error(
            "workspace_state_too_large",
            "Workspace state exceeds the supported size; the existing file was left untouched."
                .into(),
        ));
    }
    let value: WorkspaceState = serde_json::from_slice(&bytes).map_err(|error| {
        workspace_error(
            "workspace_state_invalid",
            format!("Workspace state is invalid; the existing file was left untouched: {error}"),
        )
    })?;
    value.validate()?;
    Ok(value)
}

fn write_state(path: &Path, value: &WorkspaceState) -> HostResult<()> {
    let parent = path.parent().ok_or_else(|| {
        workspace_error(
            "workspace_state_io",
            "Workspace state has no app-data parent folder.".into(),
        )
    })?;
    fs::create_dir_all(parent).map_err(|error| {
        workspace_error(
            "workspace_state_io",
            format!("Could not create the workspace state folder: {error}"),
        )
    })?;
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            return Err(workspace_error(
                "workspace_state_unsafe",
                "Workspace state must be a regular file; the existing entry was left untouched."
                    .into(),
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(workspace_error(
                "workspace_state_io",
                format!("Could not inspect workspace state: {error}"),
            ));
        }
        Ok(_) => {}
    }

    let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(
        ".{FILE_NAME}.{}.{}.tmp",
        std::process::id(),
        serial
    ));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| {
                workspace_error(
                    "workspace_state_io",
                    format!("Could not create a workspace state update: {error}"),
                )
            })?;
        let mut bytes = serde_json::to_vec_pretty(value)
            .map_err(|error| workspace_error("workspace_state_invalid", error.to_string()))?;
        bytes.push(b'\n');
        file.write_all(&bytes)
            .and_then(|()| file.sync_all())
            .map_err(|error| {
                workspace_error(
                    "workspace_state_io",
                    format!("Could not write workspace state: {error}"),
                )
            })?;
        fs::rename(&temporary, path).map_err(|error| {
            workspace_error(
                "workspace_state_io",
                format!("Could not replace workspace state: {error}"),
            )
        })?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn workspace_error(code: &'static str, message: String) -> HostError {
    HostError { code, message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn persists_state_inside_the_per_vault_app_data_folder() {
        let root = tempdir().unwrap();
        let store_dir = root.path().join("vaults/Alpha");
        let path = store_dir.join(FILE_NAME);
        let store = WorkspaceStateStore::new(Some(path.clone()));
        let value = WorkspaceState {
            sidebar_width: 360,
            sidebar_hidden: true,
            active_layout_id: Some("Alpha".into()),
            active_tabs: BTreeMap::from([(
                "Alpha".into(),
                BTreeMap::from([("root".into(), "panel-record".into())]),
            )]),
            ..WorkspaceState::default()
        };

        assert_eq!(store.write(value.clone()).unwrap(), value);
        assert_eq!(
            WorkspaceStateStore::new(Some(path.clone())).read().unwrap(),
            value
        );
        assert!(path.is_file());
        assert!(!root.path().join(".notes-app").exists());
    }

    #[test]
    fn read_only_store_keeps_changes_in_memory() {
        let store = WorkspaceStateStore::new(None);
        let value = WorkspaceState {
            sidebar_width: 420,
            sidebar_hidden: true,
            active_layout_id: Some("Alpha".into()),
            active_tabs: BTreeMap::from([(
                "Alpha".into(),
                BTreeMap::from([("root".into(), "panel-record".into())]),
            )]),
            ..WorkspaceState::default()
        };

        store.write(value.clone()).unwrap();
        assert_eq!(store.read().unwrap(), value);
    }

    #[test]
    fn newer_or_invalid_state_is_preserved() {
        let root = tempdir().unwrap();
        let path = root.path().join(FILE_NAME);
        let bytes = br#"{"format_version":4,"sidebar_width":360,"sidebar_hidden":false,"active_layout_id":null,"active_tabs":{}}"#;
        fs::write(&path, bytes).unwrap();

        let error = WorkspaceStateStore::new(Some(path.clone()))
            .read()
            .unwrap_err();
        assert_eq!(error.code, "unsupported_workspace_state_version");
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn malformed_state_is_preserved_when_a_write_is_attempted() {
        let root = tempdir().unwrap();
        let path = root.path().join(FILE_NAME);
        let bytes = b"not json";
        fs::write(&path, bytes).unwrap();
        let store = WorkspaceStateStore::new(Some(path.clone()));

        assert_eq!(store.read().unwrap_err().code, "workspace_state_invalid");
        assert_eq!(
            store.write(WorkspaceState::default()).unwrap_err().code,
            "workspace_state_invalid"
        );
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn refuses_workspace_state_without_the_active_tabs_field_without_rewriting_it() {
        let root = tempdir().unwrap();
        let path = root.path().join(FILE_NAME);
        let bytes = br#"{"format_version":3,"sidebar_width":360,"sidebar_hidden":false,"active_layout_id":null}"#;
        fs::write(&path, bytes).unwrap();

        let error = WorkspaceStateStore::new(Some(path.clone()))
            .read()
            .unwrap_err();
        assert_eq!(error.code, "workspace_state_invalid");
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn refuses_an_older_workspace_state_version_without_rewriting_it() {
        let root = tempdir().unwrap();
        let path = root.path().join(FILE_NAME);
        let bytes = br#"{"format_version":2,"sidebar_width":360,"sidebar_hidden":false,"active_layout_id":null,"active_tabs":{}}"#;
        fs::write(&path, bytes).unwrap();

        let error = WorkspaceStateStore::new(Some(path.clone()))
            .read()
            .unwrap_err();
        assert_eq!(error.code, "invalid_workspace_state");
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn refuses_oversized_active_tab_state_without_rewriting_it() {
        let root = tempdir().unwrap();
        let path = root.path().join(FILE_NAME);
        let store = WorkspaceStateStore::new(Some(path.clone()));
        store.write(WorkspaceState::default()).unwrap();
        let original = fs::read(&path).unwrap();
        let mut value = WorkspaceState::default();
        value.active_tabs.insert(
            "Alpha".into(),
            BTreeMap::from([("root".into(), "panel-".repeat(12_000))]),
        );

        assert_eq!(
            store.write(value).unwrap_err().code,
            "workspace_state_too_large"
        );
        assert_eq!(fs::read(path).unwrap(), original);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_to_follow_a_workspace_state_symlink() {
        let root = tempdir().unwrap();
        let target = root.path().join("entry.json");
        let path = root.path().join(FILE_NAME);
        fs::write(&target, b"{}").unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();

        let error = WorkspaceStateStore::new(Some(path)).read().unwrap_err();
        assert_eq!(error.code, "workspace_state_unsafe");
        assert_eq!(fs::read(target).unwrap(), b"{}");
    }
}
