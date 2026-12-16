//! Declared workspace layout files from `.notes-app/layouts/*.json`.

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Number, Value};
use ts_rs::TS;

pub const CURRENT_LAYOUT_FORMAT: u64 = 2;
pub const MAX_LAYOUT_BYTES: u64 = 1_048_576;
pub const MAX_LAYOUT_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LayoutDocument {
    pub spec: LayoutSpec,
    pub hash: String,
    pub read_only: bool,
    pub diagnostics: Vec<LayoutDiagnostic>,
    /// Retains every member, including ones this version does not understand.
    #[ts(type = "unknown")]
    pub raw: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LayoutSpec {
    #[ts(type = "number")]
    pub format: u64,
    pub id: String,
    pub name: Option<String>,
    pub root: LayoutNode,
    pub docks: Vec<LayoutDock>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LayoutDock {
    pub id: String,
    pub side: LayoutDockSide,
    pub size: f64,
    pub strip: LayoutDockStrip,
    pub root: LayoutNode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum LayoutDockSide {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum LayoutDockStrip {
    Folded,
    Always,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(tag = "node_type", rename_all = "snake_case")]
pub enum LayoutNode {
    Split {
        id: String,
        direction: LayoutDirection,
        children: Vec<LayoutChild>,
    },
    Tabs {
        id: String,
        panels: Vec<LayoutPanelEntry>,
    },
    Placeholder {
        id: Option<String>,
        type_name: Option<String>,
        message: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum LayoutDirection {
    Row,
    Column,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LayoutChild {
    /// The declared ratio when it is a positive finite number. Invalid or missing
    /// weights stay absent here; the workspace applies the sibling-mean or equal-share fallback.
    pub weight: Option<f64>,
    pub node: LayoutNode,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LayoutPanelEntry {
    FileTree {
        id: String,
        name: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Diagnostics {
        id: String,
        name: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Conflicts {
        id: String,
        name: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Editor {
        id: String,
        name: String,
        follow_focus: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        target: Option<LayoutPanelTarget>,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Record {
        id: String,
        name: String,
        follow_focus: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        target: Option<LayoutPanelTarget>,
        #[ts(type = "unknown")]
        raw: Value,
    },
    List {
        id: String,
        name: String,
        #[ts(type = "unknown")]
        source: Value,
        follow_focus: bool,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Table {
        id: String,
        name: String,
        #[ts(type = "unknown")]
        source: Value,
        follow_focus: bool,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Board {
        id: String,
        name: String,
        #[ts(type = "unknown")]
        source: Value,
        follow_focus: bool,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Tree {
        id: String,
        name: String,
        #[ts(type = "unknown")]
        source: Value,
        follow_focus: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        target: Option<LayoutPanelTarget>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        tree: Option<crate::views::SavedViewTree>,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Graph {
        id: String,
        name: String,
        #[ts(type = "unknown")]
        source: Value,
        follow_focus: bool,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Canvas {
        id: String,
        name: String,
        view: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Placeholder {
        id: Option<String>,
        name: Option<String>,
        message: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct LayoutPanelTarget {
    /// Catalog note entity ID, so the target follows an in-app rename (D52).
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scope: Option<String>,
}

impl LayoutPanelEntry {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Placeholder { .. } => "placeholder",
            Self::FileTree { .. } => "file_tree",
            Self::Diagnostics { .. } => "diagnostics",
            Self::Conflicts { .. } => "conflicts",
            Self::Editor { .. } => "editor",
            Self::Record { .. } => "record",
            Self::List { .. } => "list",
            Self::Table { .. } => "table",
            Self::Board { .. } => "board",
            Self::Tree { .. } => "tree",
            Self::Graph { .. } => "graph",
            Self::Canvas { .. } => "canvas",
        }
    }

    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Placeholder { id, .. } => id.as_deref(),
            Self::FileTree { id, .. }
            | Self::Diagnostics { id, .. }
            | Self::Conflicts { id, .. }
            | Self::Editor { id, .. }
            | Self::Record { id, .. }
            | Self::List { id, .. }
            | Self::Table { id, .. }
            | Self::Board { id, .. }
            | Self::Tree { id, .. }
            | Self::Graph { id, .. }
            | Self::Canvas { id, .. } => Some(id),
        }
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Placeholder { name, .. } => name.as_deref(),
            Self::FileTree { name, .. }
            | Self::Diagnostics { name, .. }
            | Self::Conflicts { name, .. }
            | Self::Editor { name, .. }
            | Self::Record { name, .. }
            | Self::List { name, .. }
            | Self::Table { name, .. }
            | Self::Board { name, .. }
            | Self::Tree { name, .. }
            | Self::Graph { name, .. }
            | Self::Canvas { name, .. } => Some(name),
        }
    }

    pub fn raw(&self) -> &Value {
        match self {
            Self::Placeholder { raw, .. }
            | Self::FileTree { raw, .. }
            | Self::Diagnostics { raw, .. }
            | Self::Conflicts { raw, .. }
            | Self::Editor { raw, .. }
            | Self::Record { raw, .. }
            | Self::List { raw, .. }
            | Self::Table { raw, .. }
            | Self::Board { raw, .. }
            | Self::Tree { raw, .. }
            | Self::Graph { raw, .. }
            | Self::Canvas { raw, .. } => raw,
        }
    }

    fn source(&self) -> Option<&Value> {
        match self {
            Self::List { source, .. }
            | Self::Table { source, .. }
            | Self::Board { source, .. }
            | Self::Tree { source, .. }
            | Self::Graph { source, .. } => Some(source),
            _ => None,
        }
    }

    fn referenced_view_id(&self) -> Option<&str> {
        match self {
            Self::Canvas { view, .. } => Some(view),
            _ => self
                .source()
                .and_then(Value::as_object)
                .and_then(|source| source.get("view"))
                .and_then(Value::as_str),
        }
    }

    fn set_name(&mut self, next: String) {
        match self {
            Self::Placeholder { name, .. } => *name = Some(next),
            Self::FileTree { name, .. }
            | Self::Diagnostics { name, .. }
            | Self::Conflicts { name, .. }
            | Self::Editor { name, .. }
            | Self::Record { name, .. }
            | Self::List { name, .. }
            | Self::Table { name, .. }
            | Self::Board { name, .. }
            | Self::Tree { name, .. }
            | Self::Graph { name, .. }
            | Self::Canvas { name, .. } => *name = next,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct LayoutDiagnostic {
    pub path: String,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, TS)]
pub struct LayoutRegistry {
    pub layouts: Vec<LayoutDocument>,
    pub diagnostics: Vec<LayoutDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutSaveRequest {
    pub id: String,
    /// The parsed document JSON. Keeping this tree intact preserves unknown members.
    #[ts(type = "unknown")]
    pub raw: Value,
    /// The hash from the last read. `None` means create only.
    pub expected_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutSaveTextRequest {
    pub id: String,
    pub raw_json: String,
    pub expected_hash: Option<String>,
}

impl LayoutRegistry {
    pub fn load(root: &Path) -> Self {
        let directory = match layout_directory(root) {
            Ok(Some(directory)) => directory,
            Ok(None) => return Self::default(),
            Err(diagnostic) => {
                return Self {
                    diagnostics: vec![diagnostic],
                    ..Self::default()
                };
            }
        };
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Self::default();
            }
            Err(error) => {
                return Self {
                    diagnostics: vec![LayoutDiagnostic {
                        path: ".notes-app/layouts".into(),
                        code: "layout_directory_unreadable".into(),
                        message: format!("Could not read layout directory: {error}"),
                    }],
                    ..Self::default()
                };
            }
        };

        let mut registry = Self::default();
        let mut paths = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    registry.diagnostics.push(LayoutDiagnostic {
                        path: ".notes-app/layouts".into(),
                        code: "layout_entry_unreadable".into(),
                        message: format!("Could not read a layout directory entry: {error}"),
                    });
                    continue;
                }
            };
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                continue;
            }
            match fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
                    registry.diagnostics.push(layout_path_diagnostic(
                        root,
                        &path,
                        "layout_file_unsafe",
                        "Layout entries must be regular files.",
                    ));
                }
                Ok(_) => paths.push(path),
                Err(error) => registry.diagnostics.push(layout_path_diagnostic(
                    root,
                    &path,
                    "layout_file_unreadable",
                    &format!("Could not inspect layout file: {error}"),
                )),
            }
        }
        paths.sort();

        for path in paths {
            let Some(id) = path.file_stem().and_then(|name| name.to_str()) else {
                registry.diagnostics.push(layout_path_diagnostic(
                    root,
                    &path,
                    "layout_file_name_invalid",
                    "Layout file name must be valid UTF-8.",
                ));
                continue;
            };
            match read_layout(root, id) {
                Ok(layout) => registry.layouts.push(layout),
                Err(message) => registry.diagnostics.push(layout_path_diagnostic(
                    root,
                    &path,
                    "layout_file_invalid",
                    &message,
                )),
            }
        }
        registry
            .layouts
            .sort_by(|left, right| left.spec.id.cmp(&right.spec.id));
        let view_names = crate::views::SavedViewRegistry::load(root)
            .views
            .into_iter()
            .map(|view| (view.id, view.name))
            .collect::<std::collections::HashMap<_, _>>();
        for layout in &mut registry.layouts {
            apply_saved_view_names(&mut layout.spec.root, &view_names);
            for dock in &mut layout.spec.docks {
                apply_saved_view_names(&mut dock.root, &view_names);
            }
        }
        registry
    }

    pub fn get(&self, id: &str) -> Option<&LayoutDocument> {
        self.layouts.iter().find(|layout| layout.spec.id == id)
    }
}

fn apply_saved_view_names(
    node: &mut LayoutNode,
    names: &std::collections::HashMap<String, String>,
) {
    match node {
        LayoutNode::Split { children, .. } => {
            for child in children {
                apply_saved_view_names(&mut child.node, names);
            }
        }
        LayoutNode::Tabs { panels, .. } => {
            for panel in panels {
                let has_name = panel
                    .raw()
                    .as_object()
                    .is_some_and(|raw| raw.contains_key("name"));
                if has_name {
                    continue;
                }
                let Some(view_id) = panel.referenced_view_id() else {
                    continue;
                };
                if let Some(name) = names.get(view_id) {
                    panel.set_name(name.clone());
                }
            }
        }
        LayoutNode::Placeholder { .. } => {}
    }
}

pub fn read_layout(root: &Path, id: &str) -> Result<LayoutDocument, String> {
    if !safe_layout_id(id) {
        return Err("layout ID must be a simple file name".into());
    }
    let directory = layout_directory(root)
        .map_err(|diagnostic| diagnostic.message)?
        .ok_or_else(|| "layout file is missing".to_string())?;
    let path = directory.join(format!("{id}.json"));
    let metadata = fs::symlink_metadata(&path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "layout file is missing".to_string()
        } else {
            format!("Could not inspect layout file: {error}")
        }
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err("layout entries must be regular files".into());
    }
    if metadata.len() > MAX_LAYOUT_BYTES {
        return Err(format!(
            "layout file exceeds the {MAX_LAYOUT_BYTES}-byte size limit"
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    fs::File::open(&path)
        .and_then(|file| file.take(MAX_LAYOUT_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("Could not read layout file: {error}"))?;
    if bytes.len() as u64 > MAX_LAYOUT_BYTES {
        return Err(format!(
            "layout file exceeds the {MAX_LAYOUT_BYTES}-byte size limit"
        ));
    }
    let predicates = crate::predicates::PredicateRegistry::load(root).unwrap_or_default();
    let mut layout = parse_layout_with_predicates(&bytes, id, &predicates)?;
    let view_names = crate::views::SavedViewRegistry::load(root)
        .views
        .into_iter()
        .map(|view| (view.id, view.name))
        .collect::<std::collections::HashMap<_, _>>();
    apply_saved_view_names(&mut layout.spec.root, &view_names);
    for dock in &mut layout.spec.docks {
        apply_saved_view_names(&mut dock.root, &view_names);
    }
    Ok(layout)
}

pub fn encode_layout_for_save(id: &str, raw: &Value) -> Result<(LayoutDocument, Vec<u8>), String> {
    if !safe_layout_id(id) {
        return Err("layout ID must be a simple file name".into());
    }
    let mut bytes = serde_json::to_vec_pretty(raw)
        .map_err(|error| format!("layout JSON could not be encoded: {error}"))?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_LAYOUT_BYTES {
        return Err(format!(
            "layout file exceeds the {MAX_LAYOUT_BYTES}-byte size limit"
        ));
    }
    let document = parse_layout(&bytes, id)?;
    if document.read_only {
        return Err("a layout with a newer format cannot be rewritten".into());
    }
    Ok((document, bytes))
}

pub(crate) fn layout_directory(root: &Path) -> Result<Option<PathBuf>, LayoutDiagnostic> {
    let app_data = root.join(".notes-app");
    let layouts = app_data.join("layouts");
    for (path, relative) in [(&app_data, ".notes-app"), (&layouts, ".notes-app/layouts")] {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(LayoutDiagnostic {
                    path: relative.into(),
                    code: "layout_directory_unsafe".into(),
                    message: "Layout folders must be real directories.".into(),
                });
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(LayoutDiagnostic {
                    path: relative.into(),
                    code: "layout_directory_unreadable".into(),
                    message: format!("Could not inspect layout folder: {error}"),
                });
            }
        }
    }
    Ok(Some(layouts))
}

pub(crate) fn ensure_layout_directory(root: &Path) -> crate::Result<PathBuf> {
    let app_data = root.join(".notes-app");
    let layouts = app_data.join("layouts");
    for path in [&app_data, &layouts] {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match fs::create_dir(path) {
                    Ok(()) => fs::symlink_metadata(path),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                        fs::symlink_metadata(path)
                    }
                    Err(source) => {
                        return Err(crate::Error::Io {
                            path: path.clone(),
                            source,
                        });
                    }
                }
                .map_err(|source| crate::Error::Io {
                    path: path.clone(),
                    source,
                })?
            }
            Err(source) => {
                return Err(crate::Error::Io {
                    path: path.clone(),
                    source,
                });
            }
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(crate::Error::UnsafePatch(format!(
                "layout directory {} must be a real directory",
                path.display()
            )));
        }
    }
    let canonical_root = root.canonicalize().map_err(|source| crate::Error::Io {
        path: root.to_path_buf(),
        source,
    })?;
    let canonical_layouts = layouts.canonicalize().map_err(|source| crate::Error::Io {
        path: layouts.clone(),
        source,
    })?;
    if !canonical_layouts.starts_with(canonical_root) {
        return Err(crate::Error::UnsafePatch(
            "layout directory must stay inside the vault".into(),
        ));
    }
    Ok(canonical_layouts)
}

fn layout_path_diagnostic(root: &Path, path: &Path, code: &str, message: &str) -> LayoutDiagnostic {
    LayoutDiagnostic {
        path: path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/"),
        code: code.into(),
        message: message.into(),
    }
}

/// Parses a layout while retaining its raw JSON for lossless unknown-member handling.
/// `expected_id` is the layout file name without its `.json` extension.
pub fn parse_layout(bytes: &[u8], expected_id: &str) -> Result<LayoutDocument, String> {
    parse_layout_with_predicates(
        bytes,
        expected_id,
        &crate::predicates::PredicateRegistry::default(),
    )
}

fn parse_layout_with_predicates(
    bytes: &[u8],
    expected_id: &str,
    predicates: &crate::predicates::PredicateRegistry,
) -> Result<LayoutDocument, String> {
    if bytes.len() as u64 > MAX_LAYOUT_BYTES {
        return Err(format!(
            "layout file exceeds the {MAX_LAYOUT_BYTES}-byte size limit"
        ));
    }
    if !safe_layout_id(expected_id) {
        return Err("layout ID must be a simple file name".into());
    }

    let raw = serde_json::from_slice::<UniqueJsonValue>(bytes)
        .map_err(|error| format!("layout JSON is invalid: {error}"))?
        .0;
    let object = raw
        .as_object()
        .ok_or_else(|| "layout must be a JSON object".to_string())?;

    let format = match object.get("format") {
        None => CURRENT_LAYOUT_FORMAT,
        Some(Value::Number(number)) => number
            .as_u64()
            .filter(|format| *format > 0)
            .ok_or_else(|| "layout format must be a positive integer".to_string())?,
        Some(_) => return Err("layout format must be a positive integer".into()),
    };
    if format < CURRENT_LAYOUT_FORMAT {
        return Err(format!(
            "layout format {format} is no longer supported; expected format {CURRENT_LAYOUT_FORMAT}"
        ));
    }
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "layout ID must be a string".to_string())?
        .to_string();
    if !safe_layout_id(&id) || id != expected_id {
        return Err("layout ID must match its file name".into());
    }
    let name = match object.get("name") {
        Some(Value::String(name)) => Some(name.clone()),
        None => None,
        Some(_) => return Err("layout name must be a string when present".into()),
    };
    let root_value = object
        .get("root")
        .ok_or_else(|| "layout root is missing".to_string())?;
    validate_layout_depth(root_value, object)?;

    let mut diagnostics = Vec::new();
    let read_only = format > CURRENT_LAYOUT_FORMAT;
    if read_only {
        diagnostics.push(LayoutDiagnostic {
            path: "/format".into(),
            code: "layout_newer_format".into(),
            message: format!(
                "Layout format {format} is newer than this app supports; it is read-only."
            ),
        });
    }

    let mut node_ids = HashSet::new();
    let root = parse_node(
        root_value,
        "/root",
        &id,
        predicates,
        &mut node_ids,
        &mut diagnostics,
    );
    let docks = parse_docks(
        object.get("docks"),
        &id,
        predicates,
        &mut node_ids,
        &mut diagnostics,
    );
    Ok(LayoutDocument {
        spec: LayoutSpec {
            format,
            id,
            name,
            root,
            docks,
        },
        hash: blake3::hash(bytes).to_hex().to_string(),
        read_only,
        diagnostics,
        raw,
    })
}

fn parse_docks(
    value: Option<&Value>,
    layout_id: &str,
    predicates: &crate::predicates::PredicateRegistry,
    node_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> Vec<LayoutDock> {
    let Some(value) = value else {
        return Vec::new();
    };
    let Some(docks) = value.as_object() else {
        diagnostics.push(LayoutDiagnostic {
            path: "/docks".into(),
            code: "layout_docks_invalid".into(),
            message: "Docks must be an object keyed by side.".into(),
        });
        return Vec::new();
    };
    let mut parsed = Vec::new();
    for (side_key, value) in docks {
        let path = format!("/docks/{side_key}");
        let side = match side_key.as_str() {
            "left" => LayoutDockSide::Left,
            "right" => LayoutDockSide::Right,
            "bottom" => LayoutDockSide::Bottom,
            _ => {
                diagnostics.push(LayoutDiagnostic {
                    path,
                    code: "layout_dock_side_invalid".into(),
                    message: "Dock keys must be left, right, or bottom.".into(),
                });
                continue;
            }
        };
        let Some(object) = value.as_object() else {
            diagnostics.push(LayoutDiagnostic {
                path,
                code: "layout_dock_invalid".into(),
                message: "This dock is not an object.".into(),
            });
            continue;
        };
        let Some(panels) = object.get("tabs").and_then(Value::as_array) else {
            diagnostics.push(LayoutDiagnostic {
                path: format!("{path}/tabs"),
                code: "layout_dock_tabs_invalid".into(),
                message: "A dock needs a tabs array.".into(),
            });
            continue;
        };
        let panels = panels
            .iter()
            .enumerate()
            .map(|(index, panel)| {
                parse_panel(
                    panel,
                    layout_id,
                    &format!("{path}/tabs/{index}"),
                    predicates,
                    node_ids,
                    diagnostics,
                )
            })
            .collect();
        let id = side_key.to_string();
        let root = LayoutNode::Tabs {
            id: format!("{layout_id}:{path}"),
            panels,
        };
        parsed.push(LayoutDock {
            id,
            side,
            size: 0.2,
            strip: LayoutDockStrip::Folded,
            root,
        });
    }
    parsed
}

pub fn safe_layout_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && !id.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*'
                )
        })
}

fn validate_layout_depth(root: &Value, layout: &Map<String, Value>) -> Result<(), String> {
    validate_node_depth(root, 1)?;
    if let Some(docks) = layout.get("docks").and_then(Value::as_object) {
        for dock in docks.values() {
            if let Some(tabs) = dock.as_object().and_then(|object| object.get("tabs")) {
                validate_node_depth(tabs, 1)?;
            }
        }
    }
    Ok(())
}

fn validate_node_depth(node: &Value, depth: usize) -> Result<(), String> {
    if depth > MAX_LAYOUT_DEPTH {
        return Err(format!(
            "layout nesting exceeds the {MAX_LAYOUT_DEPTH}-level limit"
        ));
    }
    let Some(object) = node.as_object() else {
        return Ok(());
    };
    let children = match object.get("type").and_then(Value::as_str) {
        Some("row" | "column") => object.get("children").and_then(Value::as_array),
        _ => None,
    };
    if let Some(children) = children {
        for child in children {
            validate_node_depth(child, depth + 1)?;
        }
    }
    Ok(())
}

fn parse_node(
    raw: &Value,
    path: &str,
    layout_id: &str,
    predicates: &crate::predicates::PredicateRegistry,
    node_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> LayoutNode {
    let Some(object) = raw.as_object() else {
        return node_placeholder(
            Some(format!("{layout_id}:{path}")),
            None,
            raw,
            path,
            "layout_node_invalid",
            diagnostics,
        );
    };
    let id = format!("{layout_id}:{path}");
    let type_name = object.get("type").and_then(Value::as_str);
    if type_name.is_none() && object.get("tabs").and_then(Value::as_array).is_some() {
        let panels = object["tabs"]
            .as_array()
            .expect("checked above")
            .iter()
            .enumerate()
            .map(|(index, panel)| {
                parse_panel(
                    panel,
                    layout_id,
                    &format!("{path}/tabs/{index}"),
                    predicates,
                    node_ids,
                    diagnostics,
                )
            })
            .collect();
        return LayoutNode::Tabs { id, panels };
    }
    let Some(type_name) = type_name else {
        return node_placeholder(
            Some(id),
            None,
            raw,
            path,
            "layout_node_type_missing",
            diagnostics,
        );
    };
    match type_name {
        "row" | "column" => {
            let direction = match type_name {
                "row" => LayoutDirection::Row,
                "column" => LayoutDirection::Column,
                _ => {
                    unreachable!();
                }
            };
            let Some(children) = object.get("children").and_then(Value::as_array) else {
                return node_placeholder(
                    Some(id.clone()),
                    Some(type_name),
                    raw,
                    path,
                    "layout_split_children_invalid",
                    diagnostics,
                );
            };
            if children.is_empty() {
                return node_placeholder(
                    Some(id.clone()),
                    Some(type_name),
                    raw,
                    path,
                    "layout_split_empty",
                    diagnostics,
                );
            }
            let weights = object.get("weights").and_then(Value::as_array);
            if weights.is_some_and(|weights| weights.len() != children.len()) {
                diagnostics.push(LayoutDiagnostic {
                    path: format!("{path}/weights"),
                    code: "layout_weights_length_invalid".into(),
                    message: "Split weights must have one entry per child; unmatched entries use equal shares.".into(),
                });
            }
            let children = children
                .iter()
                .enumerate()
                .map(|(index, child)| {
                    let child_path = format!("{path}/children/{index}");
                    let weight = parse_weight(
                        weights.and_then(|values| values.get(index)),
                        &child_path,
                        diagnostics,
                    );
                    let node = parse_node(
                        child,
                        &child_path,
                        layout_id,
                        predicates,
                        node_ids,
                        diagnostics,
                    );
                    LayoutChild { weight, node }
                })
                .collect();
            LayoutNode::Split {
                id,
                direction,
                children,
            }
        }
        _ => node_placeholder(
            Some(id),
            Some(type_name),
            raw,
            path,
            "layout_node_type_unknown",
            diagnostics,
        ),
    }
}

fn parse_weight(
    value: Option<&Value>,
    path: &str,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> Option<f64> {
    let weight = value
        .and_then(Value::as_f64)
        .filter(|weight| weight.is_finite() && *weight > 0.0);
    if value.is_some() && weight.is_none() {
        diagnostics.push(LayoutDiagnostic {
            path: format!("{path}/weights"),
            code: "layout_weight_invalid".into(),
            message: "An invalid child weight uses the split's fallback allocation.".into(),
        });
    }
    weight
}

fn parse_panel(
    raw: &Value,
    layout_id: &str,
    path: &str,
    predicates: &crate::predicates::PredicateRegistry,
    ids: &mut HashSet<String>,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> LayoutPanelEntry {
    let Some(object) = raw.as_object() else {
        return panel_placeholder(None, None, raw, path, "layout_panel_invalid", diagnostics);
    };
    let kind = match object.get("kind").and_then(Value::as_str) {
        Some(kind) => kind,
        None => {
            return panel_placeholder(
                object.get("id").and_then(Value::as_str).map(str::to_string),
                object
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                raw,
                path,
                "layout_panel_kind_missing",
                diagnostics,
            );
        }
    };
    if panel_label(kind).is_none() {
        return panel_placeholder(
            object.get("id").and_then(Value::as_str).map(str::to_string),
            object
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string),
            raw,
            path,
            "layout_panel_kind_unknown",
            diagnostics,
        );
    }
    let provided_id = match object.get("id") {
        None => None,
        Some(Value::String(id)) if !id.is_empty() => Some(id.clone()),
        Some(_) => {
            return panel_placeholder(
                None,
                object
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                raw,
                &format!("{path}/id"),
                "layout_panel_id_invalid",
                diagnostics,
            );
        }
    };
    let name = match object.get("name") {
        None => panel_label(kind).map(str::to_string),
        Some(Value::String(name)) if !name.trim().is_empty() => Some(name.clone()),
        Some(_) => {
            return panel_placeholder(
                provided_id,
                None,
                raw,
                &format!("{path}/name"),
                "layout_panel_name_invalid",
                diagnostics,
            );
        }
    };
    let id = provided_id.unwrap_or_else(|| format!("{layout_id}:{path}:{kind}"));
    if !ids.insert(id.clone()) {
        return panel_placeholder(
            Some(id),
            name,
            raw,
            path,
            "layout_panel_id_duplicate",
            diagnostics,
        );
    }
    let name = name.expect("known panel kind has a default label");
    let mut binding_invalid = || {
        panel_placeholder(
            Some(id.clone()),
            Some(name.clone()),
            raw,
            path,
            "layout_panel_binding_invalid",
            diagnostics,
        )
    };
    let boolean = |key: &str| -> Option<Option<bool>> {
        match object.get(key) {
            None => Some(None),
            Some(Value::Bool(value)) => Some(Some(*value)),
            Some(_) => None,
        }
    };
    let target = || -> Option<Option<LayoutPanelTarget>> {
        match object.get("target") {
            None => Some(None),
            Some(Value::Object(target)) => {
                let note = target
                    .get("note")
                    .and_then(Value::as_str)
                    .filter(|note| !note.trim().is_empty())?
                    .to_string();
                let scope = match target.get("scope") {
                    None => None,
                    Some(Value::String(scope)) if !scope.trim().is_empty() => Some(scope.clone()),
                    Some(_) => return None,
                };
                if target.keys().any(|key| key != "note" && key != "scope") {
                    return None;
                }
                Some(Some(LayoutPanelTarget { note, scope }))
            }
            Some(_) => None,
        }
    };
    let raw = raw.clone();

    match kind {
        "file_tree" | "diagnostics" | "conflicts" => {
            if ["source", "scope", "follow_focus", "target", "view"]
                .iter()
                .any(|field| object.contains_key(*field))
            {
                return binding_invalid();
            }
            match kind {
                "file_tree" => LayoutPanelEntry::FileTree { id, name, raw },
                "diagnostics" => LayoutPanelEntry::Diagnostics { id, name, raw },
                "conflicts" => LayoutPanelEntry::Conflicts { id, name, raw },
                _ => unreachable!(),
            }
        }
        "editor" | "record" => {
            if ["source", "scope", "view"]
                .iter()
                .any(|field| object.contains_key(*field))
            {
                return binding_invalid();
            }
            let Some(explicit_focus) = boolean("follow_focus") else {
                return binding_invalid();
            };
            let Some(target) = target() else {
                return binding_invalid();
            };
            if target.is_some() && explicit_focus == Some(true) {
                return binding_invalid();
            }
            let follow_focus = explicit_focus.unwrap_or(kind == "record" && target.is_none());
            match kind {
                "editor" => LayoutPanelEntry::Editor {
                    id,
                    name,
                    follow_focus,
                    target,
                    raw,
                },
                "record" => LayoutPanelEntry::Record {
                    id,
                    name,
                    follow_focus,
                    target,
                    raw,
                },
                _ => unreachable!(),
            }
        }
        "list" | "table" | "board" | "tree" | "graph" => {
            if ["scope", "view"]
                .iter()
                .any(|field| object.contains_key(*field))
            {
                return binding_invalid();
            }
            let target = if kind == "tree" {
                let Some(target) = target() else {
                    return binding_invalid();
                };
                if target.as_ref().is_some_and(|target| target.scope.is_some()) {
                    return binding_invalid();
                }
                target
            } else {
                if object.contains_key("target") {
                    return binding_invalid();
                }
                None
            };
            let Some(explicit_focus) = boolean("follow_focus") else {
                return binding_invalid();
            };
            let source = match object.get("source") {
                Some(source) => source.clone(),
                None if kind == "tree" && explicit_focus == Some(true) => {
                    serde_json::json!({ "focus": true })
                }
                None => return binding_invalid(),
            };
            if !valid_view_source(&source) {
                return binding_invalid();
            }
            if target.is_some() && explicit_focus == Some(true) {
                return binding_invalid();
            }
            let needs_focus = kind == "tree" || source_needs_focus(&source);
            let follow_focus = explicit_focus.unwrap_or(needs_focus && target.is_none());
            if needs_focus && target.is_none() && !follow_focus {
                return binding_invalid();
            }
            let tree = if kind == "tree" {
                let option_present = ["predicate", "dir", "depth"]
                    .iter()
                    .any(|field| object.contains_key(*field));
                if option_present {
                    if source
                        .as_object()
                        .is_some_and(|source| source.contains_key("view"))
                    {
                        return binding_invalid();
                    }
                    let Some(predicate) = object
                        .get("predicate")
                        .and_then(Value::as_str)
                        .filter(|predicate| !predicate.trim().is_empty())
                    else {
                        return binding_invalid();
                    };
                    let dir = match object.get("dir") {
                        None => "incoming",
                        Some(Value::String(dir))
                            if ["incoming", "outgoing"].contains(&dir.as_str()) =>
                        {
                            dir.as_str()
                        }
                        Some(_) => return binding_invalid(),
                    };
                    let depth = match object.get("depth") {
                        None => predicates
                            .definitions
                            .get(predicate)
                            .and_then(|definition| definition.max_depth)
                            .unwrap_or(12),
                        Some(Value::Number(depth)) => {
                            match depth.as_u64().filter(|depth| (1..=32).contains(depth)) {
                                Some(depth) => depth as u8,
                                None => return binding_invalid(),
                            }
                        }
                        Some(_) => return binding_invalid(),
                    };
                    Some(crate::views::SavedViewTree {
                        predicate: predicate.to_string(),
                        dir: Some(dir.to_string()),
                        depth: Some(depth),
                    })
                } else if source
                    .as_object()
                    .is_some_and(|source| source.contains_key("view"))
                {
                    None
                } else {
                    return binding_invalid();
                }
            } else {
                if ["predicate", "dir", "depth"]
                    .iter()
                    .any(|field| object.contains_key(*field))
                {
                    return binding_invalid();
                }
                None
            };
            match kind {
                "list" => LayoutPanelEntry::List {
                    id,
                    name,
                    source,
                    follow_focus,
                    raw,
                },
                "table" => LayoutPanelEntry::Table {
                    id,
                    name,
                    source,
                    follow_focus,
                    raw,
                },
                "board" => LayoutPanelEntry::Board {
                    id,
                    name,
                    source,
                    follow_focus,
                    raw,
                },
                "tree" => LayoutPanelEntry::Tree {
                    id,
                    name,
                    source,
                    follow_focus,
                    target,
                    tree,
                    raw,
                },
                "graph" => LayoutPanelEntry::Graph {
                    id,
                    name,
                    source,
                    follow_focus,
                    raw,
                },
                _ => unreachable!(),
            }
        }
        "canvas" => {
            if ["source", "scope", "target", "follow_focus"]
                .iter()
                .any(|field| object.contains_key(*field))
            {
                return binding_invalid();
            }
            let Some(view) = object
                .get("view")
                .and_then(Value::as_str)
                .filter(|view| !view.trim().is_empty())
            else {
                return binding_invalid();
            };
            LayoutPanelEntry::Canvas {
                id,
                name,
                view: view.to_string(),
                raw,
            }
        }
        _ => unreachable!("panel kind was checked above"),
    }
}

fn panel_label(kind: &str) -> Option<&'static str> {
    match kind {
        "editor" => Some("Editor"),
        "file_tree" => Some("File Tree"),
        "record" => Some("Inspector"),
        "list" => Some("List"),
        "table" => Some("Table"),
        "board" => Some("Board"),
        "tree" => Some("Tree"),
        "graph" => Some("Graph"),
        "diagnostics" => Some("Diagnostics"),
        "conflicts" => Some("Conflicts"),
        "canvas" => Some("Canvas"),
        _ => None,
    }
}

fn valid_view_source(source: &Value) -> bool {
    let Some(object) = source.as_object() else {
        return false;
    };
    if object.len() != 1 {
        return false;
    }
    let Some((key, value)) = object.iter().next() else {
        return false;
    };
    match key.as_str() {
        "folder" => value.as_str().is_some_and(crate::views::safe_view_folder),
        "tag" | "view" | "schema" | "expression" => {
            value.as_str().is_some_and(|name| !name.trim().is_empty())
        }
        "focus" => value == true,
        _ => false,
    }
}

fn source_needs_focus(source: &Value) -> bool {
    source
        .as_object()
        .is_some_and(|object| object.contains_key("focus"))
}

fn node_placeholder(
    id: Option<String>,
    type_name: Option<&str>,
    raw: &Value,
    path: &str,
    code: &str,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> LayoutNode {
    let message = diagnostic_message(code);
    diagnostics.push(LayoutDiagnostic {
        path: path.into(),
        code: code.into(),
        message: message.clone(),
    });
    LayoutNode::Placeholder {
        id,
        type_name: type_name.map(str::to_string),
        message,
        raw: raw.clone(),
    }
}

fn panel_placeholder(
    id: Option<String>,
    name: Option<String>,
    raw: &Value,
    path: &str,
    code: &str,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> LayoutPanelEntry {
    let message = diagnostic_message(code);
    diagnostics.push(LayoutDiagnostic {
        path: path.into(),
        code: code.into(),
        message: message.clone(),
    });
    LayoutPanelEntry::Placeholder {
        id,
        name,
        message,
        raw: raw.clone(),
    }
}

fn diagnostic_message(code: &str) -> String {
    match code {
        "layout_node_invalid" => "This layout node is not an object.".into(),
        "layout_node_id_invalid" => "This layout node needs a non-empty string ID.".into(),
        "layout_node_id_duplicate" => "This node ID is already used in the layout.".into(),
        "layout_node_type_missing" => "This layout node has no type.".into(),
        "layout_split_direction_invalid" => "Split direction must be row or column.".into(),
        "layout_split_children_invalid" => "Split children must be an array.".into(),
        "layout_split_empty" => "This split has no children.".into(),
        "layout_tabs_panels_invalid" => "Tabs panels must be an array.".into(),
        "layout_node_type_unknown" => "This node type is not supported by this app version.".into(),
        "layout_panel_invalid" => "This panel is not an object.".into(),
        "layout_panel_member_missing" => "This panel is missing a required member.".into(),
        "layout_panel_kind_missing" => "This panel needs a kind.".into(),
        "layout_panel_id_invalid" => "Panel ID must be a non-empty string when present.".into(),
        "layout_panel_name_invalid" => "Panel name must be a non-empty string when present.".into(),
        "layout_panel_id_duplicate" => "This panel ID is already used in the layout.".into(),
        "layout_panel_binding_invalid" => {
            "This panel's kind-specific binding is missing or invalid.".into()
        }
        "layout_panel_kind_unknown" => {
            "This panel kind is not supported by this app version.".into()
        }
        "layout_docks_invalid" => "Docks must be an array.".into(),
        "layout_dock_invalid" => "This dock is not an object.".into(),
        "layout_dock_id_invalid" => "A dock needs a non-empty string ID.".into(),
        "layout_dock_id_duplicate" => "This dock ID is already used in the layout.".into(),
        "layout_dock_side_invalid" => "Dock side must be left, right, top, or bottom.".into(),
        "layout_dock_side_duplicate" => "Only one dock may use each side.".into(),
        "layout_dock_size_invalid" => "Dock size must be a finite number.".into(),
        "layout_dock_size_clamped" => {
            "Dock size was clamped to the supported range 0.05–0.5.".into()
        }
        "layout_dock_strip_invalid" => "Dock strip must be folded or always.".into(),
        "layout_dock_root_missing" => "A dock needs a split or tabs root.".into(),
        "layout_dock_nested" => "A dock cannot contain another dock.".into(),
        _ => "This layout entry is unavailable.".into(),
    }
}

struct UniqueJsonValue(Value);

impl<'de> Deserialize<'de> for UniqueJsonValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(UniqueValueVisitor)
    }
}

struct UniqueValueVisitor;

impl<'de> Visitor<'de> for UniqueValueVisitor {
    type Value = UniqueJsonValue;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON value without duplicate object members")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(UniqueJsonValue(Value::Bool(value)))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        Ok(UniqueJsonValue(Value::Number(Number::from(value))))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
        Ok(UniqueJsonValue(Value::Number(Number::from(value))))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Number::from_f64(value)
            .map(|number| UniqueJsonValue(Value::Number(number)))
            .ok_or_else(|| E::custom("JSON number is not finite"))
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
        Ok(UniqueJsonValue(Value::String(value.into())))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(UniqueJsonValue(Value::String(value)))
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(UniqueJsonValue(Value::Null))
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(UniqueJsonValue(Value::Null))
    }

    fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        while let Some(value) = sequence.next_element::<UniqueJsonValue>()? {
            values.push(value.0);
        }
        Ok(UniqueJsonValue(Value::Array(values)))
    }

    fn visit_map<A>(self, mut object: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut values = Map::new();
        while let Some(key) = object.next_key::<String>()? {
            if values.contains_key(&key) {
                return Err(serde::de::Error::custom(format!(
                    "duplicate JSON member '{key}'"
                )));
            }
            let value = object.next_value::<UniqueJsonValue>()?;
            values.insert(key, value.0);
        }
        Ok(UniqueJsonValue(Value::Object(values)))
    }
}

#[cfg(test)]
mod tests;
