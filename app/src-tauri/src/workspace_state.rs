//! Device-local workspace preferences stored beside the per-vault app data.

use notes_core::layouts::LayoutKeep;
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Deserializer, Serialize};
use ts_rs::TS;

use crate::{HostError, HostResult};

const FORMAT_VERSION: u32 = 4;
const MAX_BYTES: u64 = 64 * 1024;
/// Generated panel and split IDs carry the layout ID and a tree path up to 32 levels deep.
const MAX_ID_BYTES: usize = 1024;
const FILE_NAME: &str = "workspace-state.json";
const MIN_SIDEBAR_WIDTH: u16 = 180;
const MAX_SIDEBAR_WIDTH: u16 = 640;
/// Page zoom steps, in percent. The host moves between neighbours; 100 is the default.
pub const ZOOM_STEPS: [u16; 13] = [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300];
const DEFAULT_ZOOM: u16 = 100;
const MIN_WINDOW_SIDE: u32 = 200;
const MAX_WINDOW_SIDE: u32 = 32_768;
const MAX_WINDOW_COORDINATE: i32 = 65_536;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

pub type DockSizesByLayout = BTreeMap<String, BTreeMap<String, f64>>;
/// The sizes in pixels that spaces were dragged to, by layout ID and space or dock ID.
pub type KeptSizesByLayout = BTreeMap<String, BTreeMap<String, LayoutKeep>>;
pub type SplitWeightsByLayout = BTreeMap<String, BTreeMap<String, BTreeMap<String, f64>>>;

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct WorkspaceState {
    pub format_version: u32,
    pub sidebar_width: u16,
    pub sidebar_hidden: bool,
    pub active_layout_id: Option<String>,
    /// Device-local theme ID override (D113).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub active_theme: Option<String>,
    pub active_tabs: BTreeMap<String, BTreeMap<String, String>>,
    pub panel_views: BTreeMap<String, BTreeMap<String, PanelViewState>>,
    /// Device-local collapsed dock state, keyed by layout ID then dock side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub folded_docks: Option<BTreeMap<String, BTreeMap<String, bool>>>,
    /// Device-local folded spaces inside the workbench, keyed by layout ID then space ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub folded_spaces: Option<BTreeMap<String, BTreeMap<String, bool>>>,
    /// Device-local sizes of the spaces that keep theirs, in pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub kept_sizes: Option<KeptSizesByLayout>,
    /// Device-local dock sizes, keyed by layout ID then dock side, as a workspace fraction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub dock_sizes: Option<DockSizesByLayout>,
    /// Device-local split ratios, keyed by layout ID, split path, and child path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub split_weights: Option<SplitWeightsByLayout>,
    /// Host-owned (D31): the window's last normal frame on this device. The renderer
    /// cannot set it; a renderer write keeps the stored value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub window: Option<WindowGeometry>,
    /// Host-owned (D31): page zoom in percent, one of `ZOOM_STEPS`. Absent means 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub zoom_percent: Option<u16>,
}

/// A window frame in physical pixels: the outer position and the inner size, which is
/// what the window manager reports and accepts back. `maximized` keeps the frame to
/// restore to when the window is unmaximized.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

/// A monitor's area in the same physical coordinates as `WindowGeometry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorArea {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ZoomChange {
    In,
    Out,
    Reset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PanelViewState {
    pub panel_hash: String,
    pub fields: Vec<notes_core::views::SavedViewField>,
    pub sort: Vec<notes_core::views::SavedViewSort>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkspaceStateWire {
    format_version: u32,
    sidebar_width: u16,
    sidebar_hidden: bool,
    #[serde(deserialize_with = "deserialize_present_option")]
    active_layout_id: Option<String>,
    #[serde(default)]
    active_theme: Option<String>,
    active_tabs: BTreeMap<String, BTreeMap<String, String>>,
    panel_views: BTreeMap<String, BTreeMap<String, PanelViewState>>,
    #[serde(default)]
    folded_docks: Option<BTreeMap<String, BTreeMap<String, bool>>>,
    #[serde(default)]
    folded_spaces: Option<BTreeMap<String, BTreeMap<String, bool>>>,
    #[serde(default)]
    kept_sizes: Option<KeptSizesByLayout>,
    #[serde(default)]
    dock_sizes: Option<DockSizesByLayout>,
    #[serde(default)]
    split_weights: Option<SplitWeightsByLayout>,
    #[serde(default)]
    window: Option<WindowGeometry>,
    #[serde(default)]
    zoom_percent: Option<u16>,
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
            active_theme: value.active_theme,
            active_tabs: value.active_tabs,
            panel_views: value.panel_views,
            folded_docks: value.folded_docks,
            folded_spaces: value.folded_spaces,
            kept_sizes: value.kept_sizes,
            dock_sizes: value.dock_sizes,
            split_weights: value.split_weights,
            window: value.window,
            zoom_percent: value.zoom_percent,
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
            active_theme: None,
            active_tabs: BTreeMap::new(),
            panel_views: BTreeMap::new(),
            folded_docks: None,
            folded_spaces: None,
            kept_sizes: None,
            dock_sizes: None,
            split_weights: None,
            window: None,
            zoom_percent: None,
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
        if self
            .active_theme
            .as_deref()
            .is_some_and(|id| !valid_theme_id(id))
        {
            return Err(workspace_error(
                "invalid_workspace_state",
                "Workspace state has an invalid active theme ID.".into(),
            ));
        }
        if self.panel_views.len() > 256
            || self.panel_views.iter().any(|(layout_id, panels)| {
                layout_id.is_empty()
                    || layout_id.len() > MAX_ID_BYTES
                    || panels.len() > 256
                    || panels
                        .iter()
                        .any(|(panel_id, state)| !valid_panel_view_state(panel_id, state))
            })
            || self.folded_docks.as_ref().is_some_and(|folded| {
                folded.len() > 256
                    || folded.iter().any(|(layout_id, docks)| {
                        layout_id.is_empty()
                            || layout_id.len() > MAX_ID_BYTES
                            || docks.len() > 4
                            || docks
                                .keys()
                                .any(|dock_id| dock_id.is_empty() || dock_id.len() > MAX_ID_BYTES)
                    })
            })
            || self.folded_spaces.as_ref().is_some_and(|folded| {
                folded.len() > 256
                    || folded.iter().any(|(layout_id, spaces)| {
                        layout_id.is_empty()
                            || layout_id.len() > MAX_ID_BYTES
                            || spaces.len() > 256
                            || spaces
                                .keys()
                                .any(|id| id.is_empty() || id.len() > MAX_ID_BYTES)
                    })
            })
            || self.kept_sizes.as_ref().is_some_and(|kept| {
                kept.len() > 256
                    || kept.iter().any(|(layout_id, spaces)| {
                        layout_id.is_empty()
                            || layout_id.len() > MAX_ID_BYTES
                            || spaces.len() > 256
                            || spaces.iter().any(|(id, keep)| {
                                id.is_empty()
                                    || id.len() > MAX_ID_BYTES
                                    || [keep.width, keep.height]
                                        .into_iter()
                                        .flatten()
                                        .any(|size| !(20.0..=10_000.0).contains(&size))
                            })
                    })
            })
            || self.dock_sizes.as_ref().is_some_and(|sizes| {
                sizes.len() > 256
                    || sizes.iter().any(|(layout_id, docks)| {
                        layout_id.is_empty()
                            || layout_id.len() > MAX_ID_BYTES
                            || docks.len() > 3
                            || docks.iter().any(|(dock_id, size)| {
                                !["left", "right", "bottom"].contains(&dock_id.as_str())
                                    || !size.is_finite()
                                    || !(0.05..=0.5).contains(size)
                            })
                    })
            })
            || self.split_weights.as_ref().is_some_and(|layouts| {
                layouts.len() > 256
                    || layouts.iter().any(|(layout_id, splits)| {
                        layout_id.is_empty()
                            || layout_id.len() > MAX_ID_BYTES
                            || splits.len() > 1024
                            || splits.iter().any(|(split_id, children)| {
                                split_id.is_empty()
                                    || split_id.len() > MAX_ID_BYTES
                                    || children.is_empty()
                                    || children.len() > 128
                                    || children.iter().any(|(child_id, weight)| {
                                        child_id.is_empty()
                                            || child_id.len() > MAX_ID_BYTES
                                            || !weight.is_finite()
                                            || *weight <= 0.0
                                    })
                            })
                    })
            })
        {
            return Err(workspace_error(
                "invalid_workspace_state",
                "Workspace state has invalid per-panel or layout settings.".into(),
            ));
        }
        if self.window.is_some_and(|window| !valid_window(&window))
            || self
                .zoom_percent
                .is_some_and(|zoom| !ZOOM_STEPS.contains(&zoom))
        {
            return Err(workspace_error(
                "invalid_workspace_state",
                "Workspace state has an invalid window frame or zoom.".into(),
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

fn valid_window(window: &WindowGeometry) -> bool {
    (MIN_WINDOW_SIDE..=MAX_WINDOW_SIDE).contains(&window.width)
        && (MIN_WINDOW_SIDE..=MAX_WINDOW_SIDE).contains(&window.height)
        && (-MAX_WINDOW_COORDINATE..=MAX_WINDOW_COORDINATE).contains(&window.x)
        && (-MAX_WINDOW_COORDINATE..=MAX_WINDOW_COORDINATE).contains(&window.y)
}

fn valid_theme_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id != "."
        && id != ".."
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

/// The zoom one step from `current` in the direction asked. A value that is not a step
/// (a hand-edited file is refused before this) moves to the nearest step.
pub fn next_zoom(current: Option<u16>, change: ZoomChange) -> u16 {
    let current = current.unwrap_or(DEFAULT_ZOOM);
    match change {
        ZoomChange::Reset => DEFAULT_ZOOM,
        ZoomChange::In => ZOOM_STEPS
            .iter()
            .copied()
            .find(|step| *step > current)
            .unwrap_or(ZOOM_STEPS[ZOOM_STEPS.len() - 1]),
        ZoomChange::Out => ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|step| *step < current)
            .unwrap_or(ZOOM_STEPS[0]),
    }
}

/// Whether a stored frame can be restored on the current monitors: the strip where the
/// title bar sits must be on one of them, so the person can always grab the window.
/// A frame from a monitor that is gone is not restored, and the window stays where the
/// OS put it.
pub fn restorable(window: &WindowGeometry, monitors: &[MonitorArea]) -> bool {
    if !valid_window(window) {
        return false;
    }
    let grab_width = i64::from(window.width.min(240));
    let left = i64::from(window.x) + (i64::from(window.width) - grab_width) / 2;
    let right = left + grab_width;
    let top = i64::from(window.y);
    let bottom = top + 32;
    monitors.iter().any(|monitor| {
        let m_left = i64::from(monitor.x);
        let m_top = i64::from(monitor.y);
        let m_right = m_left + i64::from(monitor.width);
        let m_bottom = m_top + i64::from(monitor.height);
        left >= m_left && right <= m_right && top >= m_top && bottom <= m_bottom
    })
}

fn valid_panel_view_state(panel_id: &str, state: &PanelViewState) -> bool {
    !panel_id.is_empty()
        && panel_id.len() <= MAX_ID_BYTES
        && state.panel_hash.len() == 16
        && state
            .panel_hash
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        && state.fields.len() <= 64
        && state.sort.len() <= 16
        && !state.fields.iter().any(|field| {
            matches!(field, notes_core::views::SavedViewField::Property(key)
                if key.is_empty() || key.len() > 256)
        })
        && !state.sort.iter().any(|sort| {
            matches!(&sort.field, notes_core::views::SavedViewField::Property(field)
                if field.is_empty() || field.len() > 256)
        })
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

    /// A write from the renderer. The window frame and zoom are host-owned (D31), so
    /// the stored ones are kept whatever the value carries, as is an omitted theme.
    pub fn write(&self, mut value: WorkspaceState) -> HostResult<WorkspaceState> {
        let _disk = self.disk_lock.lock().unwrap();
        let existing = self.current_locked()?;
        value.window = existing.window;
        value.zoom_percent = existing.zoom_percent;
        // The renderer does not send the override (D113), so absent means unchanged.
        // Clearing it goes through `choose_theme`.
        value.active_theme = value.active_theme.or(existing.active_theme);
        self.store_locked(value)
    }

    /// Keeps or clears this device's theme choice and nothing else.
    pub fn choose_theme(&self, id: Option<String>) -> HostResult<()> {
        if id.as_deref().is_some_and(|id| !valid_theme_id(id)) {
            return Err(workspace_error(
                "invalid_workspace_state",
                "The theme ID is invalid.".into(),
            ));
        }
        let _disk = self.disk_lock.lock().unwrap();
        let mut value = self.current_locked()?;
        value.active_theme = id;
        self.store_locked(value)?;
        Ok(())
    }

    /// A host change to the host-owned fields. The renderer's fields are read from the
    /// store, so a renderer write in between is never undone. An unreadable file is
    /// refused and left untouched, as for a renderer write.
    pub fn update_window(
        &self,
        change: impl FnOnce(&mut Option<WindowGeometry>, &mut Option<u16>),
    ) -> HostResult<WorkspaceState> {
        let _disk = self.disk_lock.lock().unwrap();
        let mut value = self.current_locked()?;
        let before = (value.window, value.zoom_percent);
        change(&mut value.window, &mut value.zoom_percent);
        if (value.window, value.zoom_percent) == before {
            return Ok(value);
        }
        self.store_locked(value)
    }

    fn current_locked(&self) -> HostResult<WorkspaceState> {
        match &self.path {
            Some(path) => read_state(path),
            None => Ok(self.memory.lock().unwrap().clone()),
        }
    }

    fn store_locked(&self, value: WorkspaceState) -> HostResult<WorkspaceState> {
        value.validate()?;
        if let Some(path) = &self.path {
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
            panel_views: BTreeMap::from([(
                "Alpha".into(),
                BTreeMap::from([(
                    "panel-table".into(),
                    PanelViewState {
                        panel_hash: "0123456789abcdef".into(),
                        fields: vec![
                            notes_core::views::SavedViewField::File {
                                file: notes_core::views::IntrinsicFileField::Name,
                            },
                            notes_core::views::SavedViewField::Property("status".into()),
                        ],
                        sort: vec![notes_core::views::SavedViewSort {
                            field: notes_core::views::SavedViewField::Property("status".into()),
                            dir: notes_core::views::SavedViewSortDirection::Asc,
                        }],
                    },
                )]),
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
    fn folded_docks_are_device_local_and_old_state_defaults_them_empty() {
        let root = tempdir().unwrap();
        let path = root.path().join(FILE_NAME);
        let store = WorkspaceStateStore::new(Some(path.clone()));
        let value = WorkspaceState {
            folded_docks: Some(BTreeMap::from([(
                "layout-a".into(),
                BTreeMap::from([("left".into(), true), ("bottom".into(), false)]),
            )])),
            ..WorkspaceState::default()
        };
        assert_eq!(store.write(value.clone()).unwrap(), value);
        assert_eq!(
            WorkspaceStateStore::new(Some(path.clone())).read().unwrap(),
            value
        );

        let legacy = br#"{"format_version":4,"sidebar_width":280,"sidebar_hidden":false,"active_layout_id":null,"active_tabs":{},"panel_views":{}}"#;
        fs::write(&path, legacy).unwrap();
        let legacy_state = WorkspaceStateStore::new(Some(path)).read().unwrap();
        assert!(legacy_state.folded_docks.is_none());
        assert!(legacy_state.dock_sizes.is_none());
        assert!(legacy_state.split_weights.is_none());
    }

    #[test]
    fn folded_spaces_are_device_local_and_old_state_has_none() {
        let root = tempdir().unwrap();
        let path = root.path().join(FILE_NAME);
        let store = WorkspaceStateStore::new(Some(path.clone()));
        let value = WorkspaceState {
            folded_spaces: Some(BTreeMap::from([(
                "layout-a".into(),
                BTreeMap::from([("layout-a:/root/children/1".into(), true)]),
            )])),
            ..WorkspaceState::default()
        };
        assert_eq!(store.write(value.clone()).unwrap(), value);
        assert_eq!(WorkspaceStateStore::new(Some(path)).read().unwrap(), value);
        assert!(WorkspaceState::default().folded_spaces.is_none());
        let nameless = WorkspaceState {
            folded_spaces: Some(BTreeMap::from([(
                "layout-a".into(),
                BTreeMap::from([(String::new(), true)]),
            )])),
            ..WorkspaceState::default()
        };
        assert!(store.write(nameless).is_err());
    }

    #[test]
    fn kept_sizes_are_device_local_and_must_be_usable() {
        let root = tempdir().unwrap();
        let store = WorkspaceStateStore::new(Some(root.path().join(FILE_NAME)));
        let kept = |width| WorkspaceState {
            kept_sizes: Some(BTreeMap::from([(
                "layout-a".into(),
                BTreeMap::from([(
                    "left".into(),
                    LayoutKeep {
                        width: Some(width),
                        height: None,
                    },
                )]),
            )])),
            ..WorkspaceState::default()
        };
        assert_eq!(store.write(kept(264.0)).unwrap(), kept(264.0));
        assert_eq!(store.read().unwrap(), kept(264.0));
        assert!(store.write(kept(1.0)).is_err());
        assert!(WorkspaceState::default().kept_sizes.is_none());
    }

    #[test]
    fn choosing_a_theme_keeps_it_through_renderer_writes_until_cleared() {
        let root = tempdir().unwrap();
        let store = WorkspaceStateStore::new(Some(root.path().join(FILE_NAME)));
        store.choose_theme(Some("alpha".into())).unwrap();
        store.write(WorkspaceState::default()).unwrap();
        assert_eq!(store.read().unwrap().active_theme.as_deref(), Some("alpha"));
        store.choose_theme(None).unwrap();
        assert_eq!(store.read().unwrap().active_theme, None);
        assert!(store.choose_theme(Some("../outside".into())).is_err());
    }

    #[test]
    fn active_theme_is_device_local_and_older_state_defaults_it_to_none() {
        let root = tempdir().unwrap();
        let path = root.path().join(FILE_NAME);
        let store = WorkspaceStateStore::new(Some(path.clone()));
        let value = WorkspaceState {
            active_theme: Some("paper".into()),
            ..WorkspaceState::default()
        };
        assert_eq!(store.write(value.clone()).unwrap(), value);
        assert_eq!(store.read().unwrap().active_theme.as_deref(), Some("paper"));

        let legacy = br#"{"format_version":4,"sidebar_width":280,"sidebar_hidden":false,"active_layout_id":null,"active_tabs":{},"panel_views":{}}"#;
        fs::write(&path, legacy).unwrap();
        assert_eq!(
            WorkspaceStateStore::new(Some(path))
                .read()
                .unwrap()
                .active_theme,
            None
        );
    }

    #[test]
    fn a_renderer_write_without_a_theme_keeps_the_stored_override() {
        let root = tempdir().unwrap();
        let store = WorkspaceStateStore::new(Some(root.path().join(FILE_NAME)));
        store
            .write(WorkspaceState {
                active_theme: Some("paper".into()),
                ..WorkspaceState::default()
            })
            .unwrap();
        store.write(WorkspaceState::default()).unwrap();
        assert_eq!(store.read().unwrap().active_theme.as_deref(), Some("paper"));
    }

    #[test]
    fn accepts_the_long_ids_the_layout_loader_generates() {
        // `<layout-id>:<tree-path>:<kind>` for a panel nested near the depth limit.
        let id = format!(
            "{}:/root{}:diagnostics",
            "l".repeat(200),
            "/children/0".repeat(32)
        );
        let mut value = WorkspaceState::default();
        value.panel_views.insert(
            "l".repeat(200),
            BTreeMap::from([(
                id.clone(),
                PanelViewState {
                    panel_hash: "0123456789abcdef".into(),
                    fields: Vec::new(),
                    sort: Vec::new(),
                },
            )]),
        );
        value.split_weights = Some(BTreeMap::from([(
            "l".repeat(200),
            BTreeMap::from([(id.clone(), BTreeMap::from([(id, 1.0)]))]),
        )]));
        WorkspaceStateStore::new(None).write(value).unwrap();
    }

    #[test]
    fn a_leading_dot_theme_id_keeps_the_state_readable_for_the_loader_to_report() {
        let store = WorkspaceStateStore::new(None);
        store
            .write(WorkspaceState {
                active_theme: Some(".hidden".into()),
                ..WorkspaceState::default()
            })
            .unwrap();
        assert_eq!(
            store.read().unwrap().active_theme.as_deref(),
            Some(".hidden")
        );
    }

    #[test]
    fn rejects_an_invalid_device_local_theme_id() {
        let store = WorkspaceStateStore::new(None);
        let invalid = WorkspaceState {
            active_theme: Some("../outside".into()),
            ..WorkspaceState::default()
        };
        assert_eq!(
            store.write(invalid).unwrap_err().code,
            "invalid_workspace_state"
        );
    }

    #[test]
    fn local_dock_sizes_and_split_weights_round_trip_and_validate() {
        let root = tempdir().unwrap();
        let path = root.path().join(FILE_NAME);
        let store = WorkspaceStateStore::new(Some(path.clone()));
        let value = WorkspaceState {
            dock_sizes: Some(BTreeMap::from([(
                "layout-a".into(),
                BTreeMap::from([("left".into(), 0.24), ("bottom".into(), 0.3)]),
            )])),
            split_weights: Some(BTreeMap::from([(
                "layout-a".into(),
                BTreeMap::from([(
                    "/root".into(),
                    BTreeMap::from([("left-child".into(), 0.4), ("right-child".into(), 0.6)]),
                )]),
            )])),
            ..WorkspaceState::default()
        };
        assert_eq!(store.write(value.clone()).unwrap(), value);
        assert_eq!(store.read().unwrap(), value);

        let original = fs::read(&path).unwrap();
        let invalid = WorkspaceState {
            dock_sizes: Some(BTreeMap::from([(
                "layout-a".into(),
                BTreeMap::from([("top".into(), 0.24)]),
            )])),
            ..WorkspaceState::default()
        };
        assert_eq!(
            store.write(invalid).unwrap_err().code,
            "invalid_workspace_state"
        );
        assert_eq!(fs::read(path).unwrap(), original);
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
        let bytes = br#"{"format_version":5,"sidebar_width":360,"sidebar_hidden":false,"active_layout_id":null,"active_tabs":{},"panel_views":{}}"#;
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
        let bytes = br#"{"format_version":4,"sidebar_width":360,"sidebar_hidden":false,"active_layout_id":null,"panel_views":{}}"#;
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
        let bytes = br#"{"format_version":3,"sidebar_width":360,"sidebar_hidden":false,"active_layout_id":null,"active_tabs":{},"panel_views":{}}"#;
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

    #[test]
    fn refuses_invalid_panel_hash_without_rewriting_state() {
        let root = tempdir().unwrap();
        let path = root.path().join(FILE_NAME);
        let store = WorkspaceStateStore::new(Some(path.clone()));
        store.write(WorkspaceState::default()).unwrap();
        let original = fs::read(&path).unwrap();
        let mut value = WorkspaceState::default();
        value.panel_views.insert(
            "Alpha".into(),
            BTreeMap::from([(
                "panel-table".into(),
                PanelViewState {
                    panel_hash: "unsafe".into(),
                    fields: Vec::new(),
                    sort: Vec::new(),
                },
            )]),
        );

        assert_eq!(
            store.write(value).unwrap_err().code,
            "invalid_workspace_state"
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

    fn frame(x: i32, y: i32, width: u32, height: u32) -> WindowGeometry {
        WindowGeometry {
            x,
            y,
            width,
            height,
            maximized: false,
        }
    }

    #[test]
    fn the_window_frame_and_zoom_are_host_owned_and_survive_renderer_writes() {
        let root = tempdir().unwrap();
        let path = root.path().join("vaults/Alpha").join(FILE_NAME);
        let store = WorkspaceStateStore::new(Some(path.clone()));
        let saved = store
            .update_window(|window, zoom| {
                *window = Some(frame(40, 60, 1000, 700));
                *zoom = Some(125);
            })
            .unwrap();
        assert_eq!(saved.window, Some(frame(40, 60, 1000, 700)));

        // The renderer sends its own fields only, or stale host fields; both keep the
        // stored frame and zoom.
        let written = store
            .write(WorkspaceState {
                sidebar_width: 360,
                window: Some(frame(0, 0, 300, 300)),
                zoom_percent: Some(300),
                ..WorkspaceState::default()
            })
            .unwrap();
        assert_eq!(written.sidebar_width, 360);
        assert_eq!(written.window, Some(frame(40, 60, 1000, 700)));
        assert_eq!(written.zoom_percent, Some(125));

        // A host update keeps what the renderer wrote.
        store.update_window(|_, zoom| *zoom = Some(150)).unwrap();
        let reopened = WorkspaceStateStore::new(Some(path.clone())).read().unwrap();
        assert_eq!(reopened.sidebar_width, 360);
        assert_eq!(reopened.window, Some(frame(40, 60, 1000, 700)));
        assert_eq!(reopened.zoom_percent, Some(150));
        assert!(!root.path().join(".notes-app").exists());
    }

    #[test]
    fn a_state_file_without_a_window_frame_or_zoom_still_reads() {
        let root = tempdir().unwrap();
        let path = root.path().join(FILE_NAME);
        fs::write(
            &path,
            br#"{"format_version":4,"sidebar_width":300,"sidebar_hidden":false,"active_layout_id":null,"active_tabs":{},"panel_views":{}}"#,
        )
        .unwrap();
        let value = WorkspaceStateStore::new(Some(path)).read().unwrap();
        assert_eq!(value.window, None);
        assert_eq!(value.zoom_percent, None);
        let text = serde_json::to_string(&value).unwrap();
        assert!(!text.contains("window") && !text.contains("zoom"));
    }

    #[test]
    fn an_invalid_window_frame_or_zoom_is_refused_and_preserved() {
        let root = tempdir().unwrap();
        let path = root.path().join(FILE_NAME);
        for bytes in [
            br#"{"format_version":4,"sidebar_width":300,"sidebar_hidden":false,"active_layout_id":null,"active_tabs":{},"panel_views":{},"zoom_percent":133}"#.as_slice(),
            br#"{"format_version":4,"sidebar_width":300,"sidebar_hidden":false,"active_layout_id":null,"active_tabs":{},"panel_views":{},"window":{"x":0,"y":0,"width":20,"height":700,"maximized":false}}"#.as_slice(),
        ] {
            fs::write(&path, bytes).unwrap();
            let store = WorkspaceStateStore::new(Some(path.clone()));
            assert_eq!(store.read().unwrap_err().code, "invalid_workspace_state");
            assert_eq!(
                store
                    .update_window(|_, zoom| *zoom = Some(110))
                    .unwrap_err()
                    .code,
                "invalid_workspace_state"
            );
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn read_only_store_keeps_the_window_frame_in_memory() {
        let store = WorkspaceStateStore::new(None);
        store
            .update_window(|window, _| *window = Some(frame(10, 20, 900, 600)))
            .unwrap();
        assert_eq!(store.read().unwrap().window, Some(frame(10, 20, 900, 600)));
    }

    #[test]
    fn zoom_moves_one_step_and_stops_at_the_ends() {
        assert_eq!(next_zoom(None, ZoomChange::In), 110);
        assert_eq!(next_zoom(None, ZoomChange::Out), 90);
        assert_eq!(next_zoom(Some(67), ZoomChange::Out), 50);
        assert_eq!(next_zoom(Some(50), ZoomChange::Out), 50);
        assert_eq!(next_zoom(Some(300), ZoomChange::In), 300);
        assert_eq!(next_zoom(Some(250), ZoomChange::Reset), 100);
        assert_eq!(next_zoom(Some(105), ZoomChange::In), 110);
        assert_eq!(next_zoom(Some(105), ZoomChange::Out), 100);
    }

    #[test]
    fn a_frame_is_restored_only_where_its_title_strip_is_on_a_monitor() {
        let main = MonitorArea {
            x: 0,
            y: 0,
            width: 2560,
            height: 1440,
        };
        let left = MonitorArea {
            x: -1920,
            y: 200,
            width: 1920,
            height: 1080,
        };
        assert!(restorable(&frame(100, 80, 1200, 800), &[main]));
        assert!(restorable(&frame(-1500, 400, 1200, 800), &[main, left]));
        // The monitor the frame was on is gone.
        assert!(!restorable(&frame(-1500, 400, 1200, 800), &[main]));
        // Hanging off the bottom is fine while the title strip is visible.
        assert!(restorable(&frame(100, 1300, 1200, 800), &[main]));
        // Above the top edge, or with no monitors, it is not.
        assert!(!restorable(&frame(100, -10, 1200, 800), &[main]));
        assert!(!restorable(&frame(100, 80, 1200, 800), &[]));
        assert!(!restorable(&frame(100, 80, 50, 800), &[main]));
    }
}
