//! Declared workspace layout files from `.notes-app/layouts/*.json`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Number, Value};
use ts_rs::TS;

pub const CURRENT_LAYOUT_FORMAT: u64 = 2;
pub const MAX_LAYOUT_BYTES: u64 = 1_048_576;
pub const MAX_LAYOUT_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutPathSegment {
    Key(String),
    Index(usize),
}

pub type LayoutPath = Vec<LayoutPathSegment>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutTreeNodeKind {
    Tabs,
    Row,
    Column,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LayoutEdit {
    AddPanel {
        group: LayoutPath,
        index: usize,
        panel: Value,
    },
    AddNode {
        node: LayoutPath,
        kind: LayoutTreeNodeKind,
    },
    MoveNode {
        node: LayoutPath,
        destination: LayoutPath,
        index: usize,
    },
    SplitPane {
        node: LayoutPath,
        direction: LayoutDirection,
    },
    MergePanes {
        source: LayoutPath,
        target: LayoutPath,
    },
    DuplicateNode {
        node: LayoutPath,
    },
    MoveSibling {
        node: LayoutPath,
        offset: isize,
    },
    IndentNode {
        node: LayoutPath,
    },
    OutdentNode {
        node: LayoutPath,
    },
    DeleteNode {
        node: LayoutPath,
    },
    RemovePanel {
        panel: LayoutPath,
    },
    RenamePanel {
        panel: LayoutPath,
        name: Option<String>,
    },
    SetFollowFocus {
        panel: LayoutPath,
        follow_focus: bool,
    },
    ResizeSplit {
        node: LayoutPath,
        weights: Vec<f64>,
    },
    SetLayoutName {
        name: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
enum OrderedLayoutValue {
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Array(Vec<Self>),
    Object(Vec<(String, Self)>),
}

impl OrderedLayoutValue {
    fn object(&self) -> Option<&[(String, Self)]> {
        match self {
            Self::Object(members) => Some(members),
            _ => None,
        }
    }

    fn object_mut(&mut self) -> Option<&mut Vec<(String, Self)>> {
        match self {
            Self::Object(members) => Some(members),
            _ => None,
        }
    }

    fn array(&self) -> Option<&[Self]> {
        match self {
            Self::Array(values) => Some(values),
            _ => None,
        }
    }

    fn array_mut(&mut self) -> Option<&mut Vec<Self>> {
        match self {
            Self::Array(values) => Some(values),
            _ => None,
        }
    }

    fn get(&self, key: &str) -> Option<&Self> {
        self.object()?
            .iter()
            .find_map(|(member, value)| (member == key).then_some(value))
    }

    fn get_mut(&mut self, key: &str) -> Option<&mut Self> {
        self.object_mut()?
            .iter_mut()
            .find_map(|(member, value)| (member == key).then_some(value))
    }

    fn string(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    fn insert(&mut self, key: &str, value: Self) -> Result<bool, String> {
        let members = self
            .object_mut()
            .ok_or_else(|| "layout edit target is not an object".to_string())?;
        if let Some((_, old)) = members.iter_mut().find(|(member, _)| member == key) {
            if *old == value {
                return Ok(false);
            }
            *old = value;
            return Ok(true);
        }
        members.push((key.to_string(), value));
        Ok(true)
    }

    fn remove(&mut self, key: &str) -> bool {
        let Some(members) = self.object_mut() else {
            return false;
        };
        let Some(index) = members.iter().position(|(member, _)| member == key) else {
            return false;
        };
        members.remove(index);
        true
    }
}

impl<'de> Deserialize<'de> for OrderedLayoutValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(OrderedLayoutValueVisitor)
    }
}

struct OrderedLayoutValueVisitor;

impl<'de> Visitor<'de> for OrderedLayoutValueVisitor {
    type Value = OrderedLayoutValue;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON value without duplicate object members")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(OrderedLayoutValue::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        Ok(OrderedLayoutValue::Number(Number::from(value)))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
        Ok(OrderedLayoutValue::Number(Number::from(value)))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Number::from_f64(value)
            .map(OrderedLayoutValue::Number)
            .ok_or_else(|| E::custom("JSON number is not finite"))
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
        Ok(OrderedLayoutValue::String(value.into()))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(OrderedLayoutValue::String(value))
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(OrderedLayoutValue::Null)
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(OrderedLayoutValue::Null)
    }

    fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        while let Some(value) = sequence.next_element::<OrderedLayoutValue>()? {
            values.push(value);
        }
        Ok(OrderedLayoutValue::Array(values))
    }

    fn visit_map<A>(self, mut object: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut members = Vec::new();
        let mut seen = HashSet::new();
        while let Some(key) = object.next_key::<String>()? {
            if !seen.insert(key.clone()) {
                return Err(serde::de::Error::custom(format!(
                    "duplicate JSON member '{key}'"
                )));
            }
            members.push((key, object.next_value::<OrderedLayoutValue>()?));
        }
        Ok(OrderedLayoutValue::Object(members))
    }
}

impl Serialize for OrderedLayoutValue {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Null => serializer.serialize_unit(),
            Self::Bool(value) => serializer.serialize_bool(*value),
            Self::Number(value) => value.serialize(serializer),
            Self::String(value) => serializer.serialize_str(value),
            Self::Array(values) => {
                let mut sequence = serializer.serialize_seq(Some(values.len()))?;
                for value in values {
                    sequence.serialize_element(value)?;
                }
                sequence.end()
            }
            Self::Object(members) => {
                let mut object = serializer.serialize_map(Some(members.len()))?;
                for (key, value) in members {
                    object.serialize_entry(key, value)?;
                }
                object.end()
            }
        }
    }
}

impl From<Value> for OrderedLayoutValue {
    fn from(value: Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(value) => Self::Bool(value),
            Value::Number(value) => Self::Number(value),
            Value::String(value) => Self::String(value),
            Value::Array(values) => Self::Array(values.into_iter().map(Self::from).collect()),
            Value::Object(values) => Self::Object(
                values
                    .into_iter()
                    .map(|(key, value)| (key, Self::from(value)))
                    .collect(),
            ),
        }
    }
}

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

/// Applies one reversible layout-tree edit and validates the complete result with the layout reader.
/// An inapplicable edit returns the original bytes unchanged.
pub fn apply_layout_edit(bytes: &[u8], id: &str, edit: LayoutEdit) -> Result<Vec<u8>, String> {
    let original = parse_layout(bytes, id)?;
    if original.read_only {
        return Err("a layout with a newer format cannot be edited".into());
    }
    let mut raw = serde_json::from_slice::<OrderedLayoutValue>(bytes)
        .map_err(|error| format!("layout JSON is invalid: {error}"))?;
    // A copy of a node carries its existing reader issues along; every other edit must not add any.
    let copies_existing_issues = matches!(edit, LayoutEdit::DuplicateNode { .. });
    let changed = match edit {
        LayoutEdit::AddPanel {
            group,
            index,
            panel,
        } => add_layout_panel(&mut raw, id, &group, index, panel.into()),
        LayoutEdit::AddNode { node, kind } => add_layout_node(&mut raw, &node, kind),
        LayoutEdit::MoveNode {
            node,
            destination,
            index,
        } => move_layout_node(&mut raw, id, &node, &destination, index),
        LayoutEdit::SplitPane { node, direction } => {
            split_layout_pane(&mut raw, id, &node, direction)
        }
        LayoutEdit::MergePanes { source, target } => {
            merge_layout_panes(&mut raw, id, &source, &target)
        }
        LayoutEdit::DuplicateNode { node } => duplicate_layout_node(&mut raw, id, &node),
        LayoutEdit::MoveSibling { node, offset } => {
            move_layout_sibling(&mut raw, id, &node, offset)
        }
        LayoutEdit::IndentNode { node } => indent_layout_node(&mut raw, id, &node),
        LayoutEdit::OutdentNode { node } => outdent_layout_node(&mut raw, id, &node),
        LayoutEdit::DeleteNode { node } => delete_layout_node(&mut raw, id, &node),
        LayoutEdit::RemovePanel { panel } => remove_layout_panel(&mut raw, id, &panel),
        LayoutEdit::RenamePanel { panel, name } => {
            rename_layout_panel(&mut raw, &panel, name.as_deref())
        }
        LayoutEdit::SetFollowFocus {
            panel,
            follow_focus,
        } => set_layout_panel_follow_focus(&mut raw, &panel, follow_focus),
        LayoutEdit::ResizeSplit { node, weights } => resize_layout_split(&mut raw, &node, &weights),
        LayoutEdit::SetLayoutName { name } => set_layout_name(&mut raw, name.as_deref()),
    };
    if !changed {
        return Ok(bytes.to_vec());
    }

    let mut edited = serde_json::to_vec_pretty(&raw)
        .map_err(|error| format!("layout JSON could not be encoded: {error}"))?;
    edited.push(b'\n');
    if edited.len() as u64 > MAX_LAYOUT_BYTES {
        return Err(format!(
            "layout file exceeds the {MAX_LAYOUT_BYTES}-byte size limit"
        ));
    }
    let document = parse_layout(&edited, id)?;
    if document.read_only {
        return Err("a layout with a newer format cannot be edited".into());
    }
    // Existing placeholders may remain, but an edit must not add reader diagnostics.
    let diagnostic_counts = |diagnostics: &[LayoutDiagnostic]| {
        let mut counts = HashMap::new();
        for diagnostic in diagnostics {
            *counts
                .entry((diagnostic.code.clone(), diagnostic.message.clone()))
                .or_insert(0usize) += 1;
        }
        counts
    };
    let original_diagnostics = diagnostic_counts(&original.diagnostics);
    let edited_diagnostics = diagnostic_counts(&document.diagnostics);
    if let Some((diagnostic, _)) = edited_diagnostics.iter().find(|(diagnostic, count)| {
        let before = original_diagnostics
            .get(*diagnostic)
            .copied()
            .unwrap_or_default();
        if copies_existing_issues && before > 0 && diagnostic.0 != "layout_panel_id_duplicate" {
            return false;
        }
        **count > before
    }) {
        return Err(if diagnostic.0 == "layout_panel_id_duplicate" {
            "layout edit would create duplicate panel IDs".into()
        } else {
            "layout edit would introduce a reader diagnostic".into()
        });
    }
    Ok(edited)
}

/// Produces the bytes for a new layout based on an existing declaration.
pub fn copy_layout(
    bytes: &[u8],
    source_id: &str,
    new_id: &str,
    name: Option<&str>,
) -> Result<Vec<u8>, String> {
    let original = parse_layout(bytes, source_id)?;
    if original.read_only {
        return Err("a layout with a newer format cannot be copied".into());
    }
    if !safe_layout_id(new_id) || new_id == source_id {
        return Err("a copied layout needs a new simple ID".into());
    }
    let mut raw = serde_json::from_slice::<OrderedLayoutValue>(bytes)
        .map_err(|error| format!("layout JSON is invalid: {error}"))?;
    raw.insert("id", OrderedLayoutValue::String(new_id.into()))?;
    match name {
        Some(name) => {
            raw.insert("name", OrderedLayoutValue::String(name.into()))?;
        }
        None => {
            raw.remove("name");
        }
    }
    let mut copied = serde_json::to_vec_pretty(&raw)
        .map_err(|error| format!("layout JSON could not be encoded: {error}"))?;
    copied.push(b'\n');
    if copied.len() as u64 > MAX_LAYOUT_BYTES {
        return Err(format!(
            "layout file exceeds the {MAX_LAYOUT_BYTES}-byte size limit"
        ));
    }
    parse_layout(&copied, new_id)?;
    Ok(copied)
}

struct LayoutArrayContext {
    array_path: LayoutPath,
    owner_path: LayoutPath,
    array_name: String,
    index: usize,
}

fn layout_array_context(path: &[LayoutPathSegment]) -> Option<LayoutArrayContext> {
    let (LayoutPathSegment::Index(index), before_index) = path.split_last()? else {
        return None;
    };
    let (array_member, owner) = before_index.split_last()?;
    let LayoutPathSegment::Key(array_name) = array_member else {
        return None;
    };
    if array_name != "children" && array_name != "tabs" {
        return None;
    }
    Some(LayoutArrayContext {
        array_path: before_index.to_vec(),
        owner_path: owner.to_vec(),
        array_name: array_name.clone(),
        index: *index,
    })
}

fn layout_value_at_path<'a>(
    value: &'a OrderedLayoutValue,
    path: &[LayoutPathSegment],
) -> Option<&'a OrderedLayoutValue> {
    let Some((head, tail)) = path.split_first() else {
        return Some(value);
    };
    let child = match head {
        LayoutPathSegment::Key(key) => value.get(key)?,
        LayoutPathSegment::Index(index) => value.array()?.get(*index)?,
    };
    layout_value_at_path(child, tail)
}

fn layout_value_at_path_mut<'a>(
    value: &'a mut OrderedLayoutValue,
    path: &[LayoutPathSegment],
) -> Option<&'a mut OrderedLayoutValue> {
    let Some((head, tail)) = path.split_first() else {
        return Some(value);
    };
    let child = match head {
        LayoutPathSegment::Key(key) => value.get_mut(key)?,
        LayoutPathSegment::Index(index) => value.array_mut()?.get_mut(*index)?,
    };
    layout_value_at_path_mut(child, tail)
}

fn layout_key_path(path: &[LayoutPathSegment], key: &str) -> LayoutPath {
    let mut result = path.to_vec();
    result.push(LayoutPathSegment::Key(key.into()));
    result
}

fn layout_index_path(path: &[LayoutPathSegment], index: usize) -> LayoutPath {
    let mut result = path.to_vec();
    result.push(LayoutPathSegment::Index(index));
    result
}

fn layout_path_text(path: &[LayoutPathSegment]) -> String {
    let mut result = String::new();
    for segment in path {
        result.push('/');
        match segment {
            LayoutPathSegment::Key(key) => result.push_str(key),
            LayoutPathSegment::Index(index) => result.push_str(&index.to_string()),
        }
    }
    result
}

fn layout_is_split(value: &OrderedLayoutValue) -> bool {
    matches!(
        value.get("type").and_then(OrderedLayoutValue::string),
        Some("row" | "column")
    )
}

fn materialize_panels(value: &mut OrderedLayoutValue, id: &str, path: &str) {
    if layout_is_split(value) {
        if let Some(children) = value
            .get_mut("children")
            .and_then(OrderedLayoutValue::array_mut)
        {
            for (index, child) in children.iter_mut().enumerate() {
                materialize_panels(child, id, &format!("{path}/children/{index}"));
            }
        }
        return;
    }
    if let Some(panels) = value
        .get_mut("tabs")
        .and_then(OrderedLayoutValue::array_mut)
    {
        for (index, panel) in panels.iter_mut().enumerate() {
            materialize_panel_entry(panel, id, &format!("{path}/tabs/{index}"));
        }
    } else {
        materialize_panel_entry(value, id, path);
    }
}

fn materialize_panel_entry(panel: &mut OrderedLayoutValue, id: &str, path: &str) {
    let Some(kind) = panel.get("kind").and_then(OrderedLayoutValue::string) else {
        return;
    };
    if panel.get("id").is_none() && panel_label(kind).is_some() {
        let panel_id = format!("{id}:{path}:{kind}");
        let _ = panel.insert("id", OrderedLayoutValue::String(panel_id));
    }
}

fn materialize_panels_at_path(
    root: &mut OrderedLayoutValue,
    id: &str,
    path: &[LayoutPathSegment],
) -> bool {
    let Some(value) = layout_value_at_path_mut(root, path) else {
        return false;
    };
    materialize_panels(value, id, &layout_path_text(path));
    true
}

fn clear_duplicated_panel_ids(value: &mut OrderedLayoutValue) {
    if layout_is_split(value) {
        if let Some(children) = value
            .get_mut("children")
            .and_then(OrderedLayoutValue::array_mut)
        {
            for child in children {
                clear_duplicated_panel_ids(child);
            }
        }
    } else if let Some(panels) = value
        .get_mut("tabs")
        .and_then(OrderedLayoutValue::array_mut)
    {
        for panel in panels {
            if panel
                .get("kind")
                .and_then(OrderedLayoutValue::string)
                .is_some()
            {
                panel.remove("id");
            }
        }
    } else if value
        .get("kind")
        .and_then(OrderedLayoutValue::string)
        .is_some()
    {
        value.remove("id");
    }
}

fn collect_layout_panel_ids_for_id(
    value: &OrderedLayoutValue,
    layout_id: &str,
    path: &str,
    ids: &mut HashSet<String>,
) {
    if layout_is_split(value) {
        if let Some(children) = value.get("children").and_then(OrderedLayoutValue::array) {
            for (index, child) in children.iter().enumerate() {
                collect_layout_panel_ids_for_id(
                    child,
                    layout_id,
                    &format!("{path}/children/{index}"),
                    ids,
                );
            }
        }
    } else if let Some(panels) = value.get("tabs").and_then(OrderedLayoutValue::array) {
        for (index, panel) in panels.iter().enumerate() {
            let panel_path = format!("{path}/tabs/{index}");
            let panel_id = panel
                .get("id")
                .and_then(OrderedLayoutValue::string)
                .filter(|id| !id.is_empty())
                .map(str::to_string);
            if let Some(panel_id) = panel_id {
                ids.insert(panel_id);
            } else if let Some(kind) = panel
                .get("kind")
                .and_then(OrderedLayoutValue::string)
                .filter(|kind| panel_label(kind).is_some())
            {
                ids.insert(format!("{layout_id}:{panel_path}:{kind}"));
            }
        }
    }
}

fn assign_duplicate_panel_ids(
    value: &mut OrderedLayoutValue,
    layout_id: &str,
    path: &str,
    ids: &mut HashSet<String>,
) {
    if layout_is_split(value) {
        if let Some(children) = value
            .get_mut("children")
            .and_then(OrderedLayoutValue::array_mut)
        {
            for (index, child) in children.iter_mut().enumerate() {
                assign_duplicate_panel_ids(
                    child,
                    layout_id,
                    &format!("{path}/children/{index}"),
                    ids,
                );
            }
        }
        return;
    }
    if let Some(panels) = value
        .get_mut("tabs")
        .and_then(OrderedLayoutValue::array_mut)
    {
        for (index, panel) in panels.iter_mut().enumerate() {
            let panel_path = format!("{path}/tabs/{index}");
            assign_one_duplicate_panel_id(panel, layout_id, &panel_path, ids);
        }
    } else if value.get("kind").is_some() {
        assign_one_duplicate_panel_id(value, layout_id, path, ids);
    }
}

fn assign_one_duplicate_panel_id(
    panel: &mut OrderedLayoutValue,
    layout_id: &str,
    path: &str,
    ids: &mut HashSet<String>,
) {
    let Some(kind) = panel.get("kind").and_then(OrderedLayoutValue::string) else {
        let Some(id) = panel
            .get("id")
            .and_then(OrderedLayoutValue::string)
            .filter(|id| !id.is_empty())
        else {
            return;
        };
        let id = unique_duplicate_panel_id(id, ids);
        let _ = panel.insert("id", OrderedLayoutValue::String(id));
        return;
    };
    let generated = format!("{layout_id}:{path}:{kind}");
    if ids.insert(generated.clone()) {
        if panel_label(kind).is_some() {
            return;
        }
        let _ = panel.insert("id", OrderedLayoutValue::String(generated));
        return;
    }
    let id = unique_duplicate_panel_id(&generated, ids);
    let _ = panel.insert("id", OrderedLayoutValue::String(id));
}

fn unique_duplicate_panel_id(base: &str, ids: &mut HashSet<String>) -> String {
    let base = format!("{base}:copy");
    let mut id = base.clone();
    let mut suffix = 2_u64;
    while !ids.insert(id.clone()) {
        id = format!("{base}:{suffix}");
        suffix += 1;
    }
    id
}

fn aligned_layout_weights(
    root: &OrderedLayoutValue,
    context: &LayoutArrayContext,
    array_len: usize,
) -> Option<Vec<OrderedLayoutValue>> {
    if context.array_name != "children" {
        return None;
    }
    let weights_path = layout_key_path(&context.owner_path, "weights");
    let weights = layout_value_at_path(root, &weights_path)?.array()?;
    (weights.len() == array_len).then(|| weights.to_vec())
}

fn insert_layout_array_value(
    root: &mut OrderedLayoutValue,
    path: &[LayoutPathSegment],
    index: usize,
    value: OrderedLayoutValue,
) -> bool {
    let Some(array) = layout_value_at_path_mut(root, path).and_then(OrderedLayoutValue::array_mut)
    else {
        return false;
    };
    if index > array.len() {
        return false;
    }
    array.insert(index, value);
    true
}

fn remove_layout_array_value(
    root: &mut OrderedLayoutValue,
    path: &[LayoutPathSegment],
    index: usize,
) -> Option<OrderedLayoutValue> {
    let array = layout_value_at_path_mut(root, path)?.array_mut()?;
    (index < array.len()).then(|| array.remove(index))
}

fn replace_layout_array_value(
    root: &mut OrderedLayoutValue,
    path: &[LayoutPathSegment],
    index: usize,
    value: OrderedLayoutValue,
) -> bool {
    let Some(array) = layout_value_at_path_mut(root, path).and_then(OrderedLayoutValue::array_mut)
    else {
        return false;
    };
    let Some(slot) = array.get_mut(index) else {
        return false;
    };
    *slot = value;
    true
}

fn is_positive_layout_weight(value: &OrderedLayoutValue) -> bool {
    matches!(value, OrderedLayoutValue::Number(number) if number.as_f64().is_some_and(|weight| weight.is_finite() && weight > 0.0))
}

fn typical_layout_weight(weights: &[OrderedLayoutValue]) -> f64 {
    let positive = weights
        .iter()
        .filter_map(|weight| match weight {
            OrderedLayoutValue::Number(number) => number.as_f64(),
            _ => None,
        })
        .filter(|weight| weight.is_finite() && *weight > 0.0)
        .collect::<Vec<_>>();
    let Some(maximum) = positive.iter().copied().reduce(f64::max) else {
        return 1.0;
    };
    maximum
        * (positive.iter().map(|weight| weight / maximum).sum::<f64>() / positive.len() as f64)
            .min(1.0)
}

fn layout_weight_fraction(
    weights: Option<&[OrderedLayoutValue]>,
    index: usize,
    count: usize,
) -> f64 {
    let Some(weights) = weights
        .filter(|weights| weights.len() == count && weights.iter().all(is_positive_layout_weight))
    else {
        return 1.0 / count as f64;
    };
    let maximum = weights
        .iter()
        .filter_map(|weight| match weight {
            OrderedLayoutValue::Number(number) => number.as_f64(),
            _ => None,
        })
        .fold(0.0, f64::max);
    let total = weights
        .iter()
        .filter_map(|weight| match weight {
            OrderedLayoutValue::Number(number) => number.as_f64(),
            _ => None,
        })
        .map(|weight| weight / maximum)
        .sum::<f64>();
    let selected = match &weights[index] {
        OrderedLayoutValue::Number(number) => number.as_f64().unwrap_or_default(),
        _ => return 1.0 / count as f64,
    };
    (selected / maximum) / total
}

fn add_layout_node(
    root: &mut OrderedLayoutValue,
    node_path: &[LayoutPathSegment],
    kind: LayoutTreeNodeKind,
) -> bool {
    let Some(split) = layout_value_at_path(root, node_path) else {
        return false;
    };
    if !layout_is_split(split) {
        return false;
    }
    let Some(children_value) = split.get("children") else {
        return false;
    };
    let Some(children) = children_value.array() else {
        return false;
    };
    let child_count = children.len();
    let context = LayoutArrayContext {
        array_path: layout_key_path(node_path, "children"),
        owner_path: node_path.to_vec(),
        array_name: "children".into(),
        index: child_count,
    };
    let weights = aligned_layout_weights(root, &context, child_count);
    let next_weight = weights
        .as_ref()
        .and_then(|weights| Number::from_f64(typical_layout_weight(weights)));
    let added = match kind {
        LayoutTreeNodeKind::Tabs => {
            OrderedLayoutValue::Object(vec![("tabs".into(), OrderedLayoutValue::Array(Vec::new()))])
        }
        LayoutTreeNodeKind::Row | LayoutTreeNodeKind::Column => {
            let direction = match kind {
                LayoutTreeNodeKind::Row => "row",
                LayoutTreeNodeKind::Column => "column",
                LayoutTreeNodeKind::Tabs => unreachable!(),
            };
            OrderedLayoutValue::Object(vec![
                ("type".into(), OrderedLayoutValue::String(direction.into())),
                (
                    "children".into(),
                    OrderedLayoutValue::Array(vec![OrderedLayoutValue::Object(vec![(
                        "tabs".into(),
                        OrderedLayoutValue::Array(Vec::new()),
                    )])]),
                ),
            ])
        }
    };
    let Some(children) =
        layout_value_at_path_mut(root, &context.array_path).and_then(OrderedLayoutValue::array_mut)
    else {
        return false;
    };
    children.push(added);
    if let Some(next_weight) = next_weight {
        let weights_path = layout_key_path(node_path, "weights");
        let Some(weights) =
            layout_value_at_path_mut(root, &weights_path).and_then(OrderedLayoutValue::array_mut)
        else {
            return false;
        };
        weights.push(OrderedLayoutValue::Number(next_weight));
    }
    true
}

fn duplicate_layout_node(
    root: &mut OrderedLayoutValue,
    id: &str,
    node_path: &[LayoutPathSegment],
) -> bool {
    let Some(context) = layout_array_context(node_path) else {
        return false;
    };
    let Some(list) =
        layout_value_at_path(root, &context.array_path).and_then(OrderedLayoutValue::array)
    else {
        return false;
    };
    if context.index >= list.len() {
        return false;
    }
    let array_len = list.len();
    let weights = aligned_layout_weights(root, &context, array_len);
    let mut duplicate = list[context.index].clone();
    clear_duplicated_panel_ids(&mut duplicate);
    let mut used_ids = HashSet::new();
    if let Some(layout_root) = root.get("root") {
        collect_layout_panel_ids_for_id(layout_root, id, "/root", &mut used_ids);
    }
    if let Some(docks) = root.get("docks").and_then(OrderedLayoutValue::object) {
        for (side, dock) in docks {
            collect_layout_panel_ids_for_id(dock, id, &format!("/docks/{side}"), &mut used_ids);
        }
    }
    let duplicate_path = layout_index_path(&context.array_path, context.index + 1);
    assign_duplicate_panel_ids(
        &mut duplicate,
        id,
        &layout_path_text(&duplicate_path),
        &mut used_ids,
    );

    for index in context.index + 1..array_len {
        let sibling_path = layout_index_path(&context.array_path, index);
        if !materialize_panels_at_path(root, id, &sibling_path) {
            return false;
        }
    }
    if !insert_layout_array_value(
        root,
        &context.array_path,
        context.index + 1,
        std::mem::replace(&mut duplicate, OrderedLayoutValue::Null),
    ) {
        return false;
    }
    if weights.is_some() {
        let weights_path = layout_key_path(&context.owner_path, "weights");
        let Some(weights) =
            layout_value_at_path_mut(root, &weights_path).and_then(OrderedLayoutValue::array_mut)
        else {
            return false;
        };
        weights.insert(context.index + 1, weights[context.index].clone());
    }
    true
}

fn move_layout_sibling(
    root: &mut OrderedLayoutValue,
    id: &str,
    node_path: &[LayoutPathSegment],
    offset: isize,
) -> bool {
    if offset != -1 && offset != 1 {
        return false;
    }
    let Some(context) = layout_array_context(node_path) else {
        return false;
    };
    let Some(list) =
        layout_value_at_path(root, &context.array_path).and_then(OrderedLayoutValue::array)
    else {
        return false;
    };
    let Some(target_index) = context.index.checked_add_signed(offset) else {
        return false;
    };
    if target_index >= list.len() {
        return false;
    }
    let weights = aligned_layout_weights(root, &context, list.len());
    for index in [context.index, target_index] {
        if !materialize_panels_at_path(root, id, &layout_index_path(&context.array_path, index)) {
            return false;
        }
    }
    let Some(list) =
        layout_value_at_path_mut(root, &context.array_path).and_then(OrderedLayoutValue::array_mut)
    else {
        return false;
    };
    list.swap(context.index, target_index);
    if weights.is_some() {
        let weights_path = layout_key_path(&context.owner_path, "weights");
        let Some(weights) =
            layout_value_at_path_mut(root, &weights_path).and_then(OrderedLayoutValue::array_mut)
        else {
            return false;
        };
        weights.swap(context.index, target_index);
    }
    true
}

fn delete_layout_node(
    root: &mut OrderedLayoutValue,
    id: &str,
    node_path: &[LayoutPathSegment],
) -> bool {
    let Some(context) = layout_array_context(node_path) else {
        return false;
    };
    if context.array_name != "children" {
        return false;
    }
    let Some(list) =
        layout_value_at_path(root, &context.array_path).and_then(OrderedLayoutValue::array)
    else {
        return false;
    };
    if list.len() <= 1 || context.index >= list.len() {
        return false;
    }
    let weights = aligned_layout_weights(root, &context, list.len());
    for index in context.index + 1..list.len() {
        if !materialize_panels_at_path(root, id, &layout_index_path(&context.array_path, index)) {
            return false;
        }
    }
    if remove_layout_array_value(root, &context.array_path, context.index).is_none() {
        return false;
    }
    if weights.is_some() {
        let weights_path = layout_key_path(&context.owner_path, "weights");
        if remove_layout_array_value(root, &weights_path, context.index).is_none() {
            return false;
        }
    }
    true
}

fn remove_layout_panel(
    root: &mut OrderedLayoutValue,
    id: &str,
    panel_path: &[LayoutPathSegment],
) -> bool {
    let Some(context) = layout_array_context(panel_path) else {
        return false;
    };
    if context.array_name != "tabs" {
        return false;
    }
    let Some(list) =
        layout_value_at_path(root, &context.array_path).and_then(OrderedLayoutValue::array)
    else {
        return false;
    };
    if context.index >= list.len() {
        return false;
    }
    for index in context.index + 1..list.len() {
        if !materialize_panels_at_path(root, id, &layout_index_path(&context.array_path, index)) {
            return false;
        }
    }
    remove_layout_array_value(root, &context.array_path, context.index).is_some()
}

fn layout_panel_ids(root: &OrderedLayoutValue, id: &str) -> HashSet<String> {
    let mut ids = HashSet::new();
    if let Some(layout_root) = root.get("root") {
        collect_layout_panel_ids_for_id(layout_root, id, "/root", &mut ids);
    }
    if let Some(docks) = root.get("docks").and_then(OrderedLayoutValue::object) {
        for (side, dock) in docks {
            collect_layout_panel_ids_for_id(dock, id, &format!("/docks/{side}"), &mut ids);
        }
    }
    ids
}

fn add_layout_panel(
    root: &mut OrderedLayoutValue,
    id: &str,
    group_path: &[LayoutPathSegment],
    index: usize,
    mut panel: OrderedLayoutValue,
) -> bool {
    let Some(panel_count) = layout_value_at_path(root, group_path)
        .and_then(|group| group.get("tabs"))
        .and_then(OrderedLayoutValue::array)
        .map(<[_]>::len)
    else {
        return false;
    };
    if index > panel_count {
        return false;
    }
    let panels_path = layout_key_path(group_path, "tabs");
    for position in index..panel_count {
        if !materialize_panels_at_path(root, id, &layout_index_path(&panels_path, position)) {
            return false;
        }
    }
    if panel.get("id").is_none() {
        let panel_path = layout_index_path(&panels_path, index);
        let mut ids = layout_panel_ids(root, id);
        assign_one_duplicate_panel_id(&mut panel, id, &layout_path_text(&panel_path), &mut ids);
    }
    insert_layout_array_value(root, &panels_path, index, panel)
}

fn adjust_path_after_array_removal(
    path: &[LayoutPathSegment],
    array_path: &[LayoutPathSegment],
    removed_index: usize,
) -> LayoutPath {
    let mut adjusted = path.to_vec();
    if adjusted.len() > array_path.len()
        && adjusted.starts_with(array_path)
        && let LayoutPathSegment::Index(index) = &mut adjusted[array_path.len()]
        && *index > removed_index
    {
        *index -= 1;
    }
    adjusted
}

fn move_layout_node(
    root: &mut OrderedLayoutValue,
    id: &str,
    node_path: &[LayoutPathSegment],
    destination_path: &[LayoutPathSegment],
    destination_index: usize,
) -> bool {
    let Some(source_context) = layout_array_context(node_path) else {
        return false;
    };
    let Some(LayoutPathSegment::Key(destination_name)) = destination_path.last() else {
        return false;
    };
    if destination_name != "children" && destination_name != "tabs" {
        return false;
    }
    if destination_path.starts_with(node_path) {
        return false;
    }
    let Some(source_len) = layout_value_at_path(root, &source_context.array_path)
        .and_then(OrderedLayoutValue::array)
        .map(<[_]>::len)
    else {
        return false;
    };
    if source_context.index >= source_len {
        return false;
    }
    let Some(destination_len) = layout_value_at_path(root, destination_path)
        .and_then(OrderedLayoutValue::array)
        .map(<[_]>::len)
    else {
        return false;
    };
    if destination_index > destination_len {
        return false;
    }
    if source_context.array_name.as_str() != destination_name.as_str()
        || (source_context.array_name == "children" && source_len <= 1)
    {
        return false;
    }
    let owner_path = destination_path[..destination_path.len() - 1].to_vec();
    let Some(destination_owner) = layout_value_at_path(root, &owner_path) else {
        return false;
    };
    if (destination_name == "children" && !layout_is_split(destination_owner))
        || (destination_name == "tabs"
            && destination_owner
                .get("tabs")
                .and_then(OrderedLayoutValue::array)
                .is_none())
    {
        return false;
    }

    let same_array = source_context.array_path == destination_path;
    if same_array && destination_index >= source_len {
        return false;
    }
    if same_array && destination_index == source_context.index {
        return false;
    }
    let source_weights = aligned_layout_weights(root, &source_context, source_len);
    let destination_context = LayoutArrayContext {
        array_path: destination_path.to_vec(),
        owner_path: owner_path.clone(),
        array_name: destination_name.clone(),
        index: destination_index,
    };
    let destination_weights = if same_array {
        source_weights.clone()
    } else {
        aligned_layout_weights(root, &destination_context, destination_len)
    };
    if same_array {
        for index in source_context.index.min(destination_index)
            ..=source_context.index.max(destination_index)
        {
            if !materialize_panels_at_path(root, id, &layout_index_path(destination_path, index)) {
                return false;
            }
        }
    } else {
        for index in source_context.index..source_len {
            if !materialize_panels_at_path(
                root,
                id,
                &layout_index_path(&source_context.array_path, index),
            ) {
                return false;
            }
        }
        for index in destination_index..destination_len {
            if !materialize_panels_at_path(root, id, &layout_index_path(destination_path, index)) {
                return false;
            }
        }
    }

    let moved_weight = if same_array {
        source_weights
            .as_ref()
            .and_then(|weights| weights.get(source_context.index))
            .cloned()
    } else {
        destination_weights.as_ref().and_then(|weights| {
            Number::from_f64(typical_layout_weight(weights)).map(OrderedLayoutValue::Number)
        })
    };
    let Some(moved) =
        remove_layout_array_value(root, &source_context.array_path, source_context.index)
    else {
        return false;
    };
    if source_weights.is_some() {
        let source_weights_path = layout_key_path(&source_context.owner_path, "weights");
        if remove_layout_array_value(root, &source_weights_path, source_context.index).is_none() {
            return false;
        }
    }
    let adjusted_destination = if same_array {
        destination_path.to_vec()
    } else {
        adjust_path_after_array_removal(
            destination_path,
            &source_context.array_path,
            source_context.index,
        )
    };
    if !insert_layout_array_value(root, &adjusted_destination, destination_index, moved) {
        return false;
    }
    if let (Some(_), Some(weight)) = (destination_weights, moved_weight) {
        let adjusted_owner = &adjusted_destination[..adjusted_destination.len() - 1];
        let destination_weights_path = layout_key_path(adjusted_owner, "weights");
        let Some(weights) = layout_value_at_path_mut(root, &destination_weights_path)
            .and_then(OrderedLayoutValue::array_mut)
        else {
            return false;
        };
        weights.insert(destination_index, weight);
    }
    true
}

fn set_layout_value(
    root: &mut OrderedLayoutValue,
    path: &[LayoutPathSegment],
    value: OrderedLayoutValue,
) -> bool {
    let Some((last, parent_path)) = path.split_last() else {
        return false;
    };
    match last {
        LayoutPathSegment::Key(key) => layout_value_at_path_mut(root, parent_path)
            .is_some_and(|parent| parent.insert(key, value).unwrap_or(false)),
        LayoutPathSegment::Index(index) => layout_value_at_path_mut(root, parent_path)
            .and_then(OrderedLayoutValue::array_mut)
            .and_then(|array| array.get_mut(*index))
            .is_some_and(|slot| {
                if *slot == value {
                    false
                } else {
                    *slot = value;
                    true
                }
            }),
    }
}

fn split_layout_pane(
    root: &mut OrderedLayoutValue,
    id: &str,
    node_path: &[LayoutPathSegment],
    direction: LayoutDirection,
) -> bool {
    let Some(node) = layout_value_at_path(root, node_path) else {
        return false;
    };
    if node
        .get("tabs")
        .and_then(OrderedLayoutValue::array)
        .is_none()
    {
        return false;
    }
    if !materialize_panels_at_path(root, id, node_path) {
        return false;
    }
    let Some(original) = layout_value_at_path(root, node_path).cloned() else {
        return false;
    };
    let direction = match direction {
        LayoutDirection::Row => "row",
        LayoutDirection::Column => "column",
    };
    let split = OrderedLayoutValue::Object(vec![
        ("type".into(), OrderedLayoutValue::String(direction.into())),
        (
            "children".into(),
            OrderedLayoutValue::Array(vec![
                original,
                OrderedLayoutValue::Object(vec![(
                    "tabs".into(),
                    OrderedLayoutValue::Array(Vec::new()),
                )]),
            ]),
        ),
    ]);
    set_layout_value(root, node_path, split)
}

fn merge_layout_panes(
    root: &mut OrderedLayoutValue,
    id: &str,
    source_path: &[LayoutPathSegment],
    target_path: &[LayoutPathSegment],
) -> bool {
    let (Some(source_context), Some(target_context)) = (
        layout_array_context(source_path),
        layout_array_context(target_path),
    ) else {
        return false;
    };
    if source_context.array_name != "children"
        || target_context.array_name != "children"
        || source_context.array_path != target_context.array_path
        || source_context.index == target_context.index
    {
        return false;
    }
    let Some(source) = layout_value_at_path(root, source_path) else {
        return false;
    };
    let Some(source_panel_count) = source
        .get("tabs")
        .and_then(OrderedLayoutValue::array)
        .map(<[_]>::len)
    else {
        return false;
    };
    if source
        .object()
        .is_some_and(|members| members.iter().any(|(key, _)| key != "tabs"))
    {
        return false;
    }
    if layout_value_at_path(root, target_path)
        .and_then(|target| target.get("tabs"))
        .and_then(OrderedLayoutValue::array)
        .is_none()
    {
        return false;
    }
    let Some(siblings) =
        layout_value_at_path(root, &source_context.array_path).and_then(OrderedLayoutValue::array)
    else {
        return false;
    };
    if siblings.len() <= 1
        || source_context.index >= siblings.len()
        || target_context.index >= siblings.len()
    {
        return false;
    }
    let siblings_count = siblings.len();
    let weights = aligned_layout_weights(root, &source_context, siblings_count);
    if !materialize_panels_at_path(root, id, source_path) {
        return false;
    }
    for index in source_context.index + 1..siblings_count {
        if !materialize_panels_at_path(
            root,
            id,
            &layout_index_path(&source_context.array_path, index),
        ) {
            return false;
        }
    }
    let moved_panels = layout_value_at_path(root, source_path)
        .and_then(|source| source.get("tabs"))
        .and_then(OrderedLayoutValue::array)
        .map(<[_]>::to_vec);
    let Some(moved_panels) = moved_panels else {
        return false;
    };
    if moved_panels.len() != source_panel_count {
        return false;
    }
    let target_tabs_path = layout_key_path(target_path, "tabs");
    let Some(target_panels) =
        layout_value_at_path_mut(root, &target_tabs_path).and_then(OrderedLayoutValue::array_mut)
    else {
        return false;
    };
    target_panels.extend(moved_panels);

    if let Some(weights) = weights.as_ref() {
        let target_index = target_context.index;
        let source_index = source_context.index;
        let merged = match (weights.get(target_index), weights.get(source_index)) {
            (
                Some(OrderedLayoutValue::Number(target)),
                Some(OrderedLayoutValue::Number(source)),
            ) => match (target.as_f64(), source.as_f64()) {
                (Some(target), Some(source)) if (target + source).is_finite() => Some(
                    OrderedLayoutValue::Number(Number::from_f64(target + source).unwrap()),
                ),
                _ => None,
            },
            _ => None,
        };
        if let Some(merged) = merged {
            let weights_path = layout_key_path(&source_context.owner_path, "weights");
            let Some(weights) = layout_value_at_path_mut(root, &weights_path)
                .and_then(OrderedLayoutValue::array_mut)
            else {
                return false;
            };
            weights[target_index] = merged;
        }
    }
    if remove_layout_array_value(root, &source_context.array_path, source_context.index).is_none() {
        return false;
    }
    if weights.is_some() {
        let weights_path = layout_key_path(&source_context.owner_path, "weights");
        if remove_layout_array_value(root, &weights_path, source_context.index).is_none() {
            return false;
        }
    }
    true
}

fn rename_layout_panel(
    root: &mut OrderedLayoutValue,
    panel_path: &[LayoutPathSegment],
    name: Option<&str>,
) -> bool {
    let Some(panel) = layout_value_at_path_mut(root, panel_path) else {
        return false;
    };
    if panel
        .get("kind")
        .and_then(OrderedLayoutValue::string)
        .is_none()
    {
        return false;
    }
    match name.filter(|name| !name.trim().is_empty()) {
        Some(name) => panel
            .insert("name", OrderedLayoutValue::String(name.into()))
            .unwrap_or(false),
        None => panel.remove("name"),
    }
}

fn set_layout_panel_follow_focus(
    root: &mut OrderedLayoutValue,
    panel_path: &[LayoutPathSegment],
    follow_focus: bool,
) -> bool {
    let Some(panel) = layout_value_at_path_mut(root, panel_path) else {
        return false;
    };
    let Some(kind) = panel.get("kind").and_then(OrderedLayoutValue::string) else {
        return false;
    };
    if !matches!(
        kind,
        "editor" | "record" | "list" | "table" | "board" | "tree" | "graph"
    ) {
        return false;
    }
    let default_follow_focus = match kind {
        "record" | "tree" => panel.get("target").is_none(),
        "list" | "table" | "board" | "graph" => {
            panel.get("target").is_none()
                && panel
                    .get("source")
                    .and_then(|source| source.get("focus"))
                    .is_some()
        }
        _ => false,
    };
    let current = match panel.get("follow_focus") {
        None => Some(default_follow_focus),
        Some(OrderedLayoutValue::Bool(value)) => Some(*value),
        Some(_) => None,
    };
    if current == Some(follow_focus) {
        return false;
    }
    panel
        .insert("follow_focus", OrderedLayoutValue::Bool(follow_focus))
        .unwrap_or(false)
}

fn normalized_layout_weights(weights: &[f64], children: usize) -> Option<Vec<OrderedLayoutValue>> {
    if weights.len() != children
        || weights.is_empty()
        || weights
            .iter()
            .any(|weight| !weight.is_finite() || *weight <= 0.0)
    {
        return None;
    }
    let maximum = weights.iter().copied().fold(0.0, f64::max);
    let scaled = weights
        .iter()
        .map(|weight| weight / maximum)
        .collect::<Vec<_>>();
    let total = scaled.iter().sum::<f64>();
    let mut thousandths = scaled
        .iter()
        .map(|weight| (weight / total * 1000.0).round() as i64)
        .collect::<Vec<_>>();
    let sum = thousandths.iter().sum::<i64>();
    let largest = weights
        .iter()
        .enumerate()
        .max_by(|(_, left), (_, right)| left.total_cmp(right))
        .map(|(index, _)| index)?;
    thousandths[largest] += 1000 - sum;
    if thousandths.iter().any(|weight| *weight <= 0) {
        return None;
    }
    thousandths
        .into_iter()
        .map(|weight| Number::from_f64(weight as f64 / 1000.0).map(OrderedLayoutValue::Number))
        .collect()
}

fn resize_layout_split(
    root: &mut OrderedLayoutValue,
    node_path: &[LayoutPathSegment],
    weights: &[f64],
) -> bool {
    let Some(split) = layout_value_at_path(root, node_path) else {
        return false;
    };
    if !layout_is_split(split) {
        return false;
    }
    let Some(child_count) = split
        .get("children")
        .and_then(OrderedLayoutValue::array)
        .map(<[_]>::len)
    else {
        return false;
    };
    let Some(weights) = normalized_layout_weights(weights, child_count) else {
        return false;
    };
    let current = layout_value_at_path(root, node_path)
        .and_then(|split| split.get("weights"))
        .and_then(OrderedLayoutValue::array);
    if current.is_some_and(|current| current == weights) {
        return false;
    }
    let Some(split) = layout_value_at_path_mut(root, node_path) else {
        return false;
    };
    split
        .insert("weights", OrderedLayoutValue::Array(weights))
        .unwrap_or(false)
}

fn set_layout_name(root: &mut OrderedLayoutValue, name: Option<&str>) -> bool {
    match name {
        Some(name) => root
            .insert("name", OrderedLayoutValue::String(name.into()))
            .unwrap_or(false),
        None => root.remove("name"),
    }
}

fn indent_layout_node(
    root: &mut OrderedLayoutValue,
    id: &str,
    node_path: &[LayoutPathSegment],
) -> bool {
    let Some(context) = layout_array_context(node_path) else {
        return false;
    };
    let Some(source) =
        layout_value_at_path(root, &context.array_path).and_then(OrderedLayoutValue::array)
    else {
        return false;
    };
    if context.array_name != "children" || context.index == 0 || source.len() < 2 {
        return false;
    }
    let target_path = layout_index_path(&context.array_path, context.index - 1);
    let Some(target) = layout_value_at_path(root, &target_path) else {
        return false;
    };
    if !layout_is_split(target)
        || target
            .get("children")
            .is_some_and(|value| value.array().is_none())
    {
        return false;
    }
    let source_weights = aligned_layout_weights(root, &context, source.len());
    let target_child_count = target
        .get("children")
        .and_then(OrderedLayoutValue::array)
        .map_or(0, <[_]>::len);
    let target_context = LayoutArrayContext {
        array_path: layout_key_path(&target_path, "children"),
        owner_path: target_path.clone(),
        array_name: "children".into(),
        index: target_child_count,
    };
    let target_weights = aligned_layout_weights(root, &target_context, target_child_count);
    let next_target_weight = target_weights.as_ref().and_then(|weights| {
        Number::from_f64(typical_layout_weight(weights)).map(OrderedLayoutValue::Number)
    });

    for index in context.index..source.len() {
        if !materialize_panels_at_path(root, id, &layout_index_path(&context.array_path, index)) {
            return false;
        }
    }
    let Some(moved) = layout_value_at_path(root, node_path).cloned() else {
        return false;
    };
    if remove_layout_array_value(root, &context.array_path, context.index).is_none() {
        return false;
    }
    if source_weights.is_some() {
        let source_weights_path = layout_key_path(&context.owner_path, "weights");
        if remove_layout_array_value(root, &source_weights_path, context.index).is_none() {
            return false;
        }
    }
    let target_children_path = layout_key_path(&target_path, "children");
    if layout_value_at_path(root, &target_children_path).is_none() {
        let Some(target) = layout_value_at_path_mut(root, &target_path) else {
            return false;
        };
        if target
            .insert("children", OrderedLayoutValue::Array(Vec::new()))
            .is_err()
        {
            return false;
        }
    }
    let Some(target_children) = layout_value_at_path_mut(root, &target_children_path)
        .and_then(OrderedLayoutValue::array_mut)
    else {
        return false;
    };
    target_children.push(moved);
    if let (Some(_), Some(weight)) = (target_weights, next_target_weight) {
        let target_weights_path = layout_key_path(&target_path, "weights");
        let Some(target_weights) = layout_value_at_path_mut(root, &target_weights_path)
            .and_then(OrderedLayoutValue::array_mut)
        else {
            return false;
        };
        target_weights.push(weight);
    }
    true
}

fn outdent_layout_node(
    root: &mut OrderedLayoutValue,
    id: &str,
    node_path: &[LayoutPathSegment],
) -> bool {
    let Some(context) = layout_array_context(node_path) else {
        return false;
    };
    if context.array_name != "children" {
        return false;
    }
    let Some(source) =
        layout_value_at_path(root, &context.array_path).and_then(OrderedLayoutValue::array)
    else {
        return false;
    };
    if context.index >= source.len() {
        return false;
    }
    let parent_path = context.owner_path.clone();
    let Some(parent) = layout_value_at_path(root, &parent_path) else {
        return false;
    };
    if !layout_is_split(parent) {
        return false;
    }
    let Some(parent_context) = layout_array_context(&parent_path) else {
        return false;
    };
    if parent_context.array_name != "children" {
        return false;
    }
    let grandparent_path = parent_context.owner_path.clone();
    let Some(grandparent) = layout_value_at_path(root, &grandparent_path) else {
        return false;
    };
    if !layout_is_split(grandparent) {
        return false;
    }
    let Some(grandparent_child_count) = layout_value_at_path(root, &parent_context.array_path)
        .and_then(OrderedLayoutValue::array)
        .map(<[_]>::len)
    else {
        return false;
    };
    if parent_context.index >= grandparent_child_count {
        return false;
    }
    let child_count = source.len();
    let parent_members = parent.object().unwrap_or_default();
    if child_count == 1
        && parent_members
            .iter()
            .any(|(key, _)| !matches!(key.as_str(), "type" | "children" | "weights"))
    {
        return false;
    }

    let source_weights = aligned_layout_weights(root, &context, child_count);
    let grandparent_weights =
        aligned_layout_weights(root, &parent_context, grandparent_child_count);
    let fraction = layout_weight_fraction(source_weights.as_deref(), context.index, child_count);
    if !materialize_panels_at_path(root, id, node_path) {
        return false;
    }
    if child_count > 1 {
        for index in context.index + 1..child_count {
            if !materialize_panels_at_path(root, id, &layout_index_path(&context.array_path, index))
            {
                return false;
            }
        }
        for index in parent_context.index + 1..grandparent_child_count {
            if !materialize_panels_at_path(
                root,
                id,
                &layout_index_path(&parent_context.array_path, index),
            ) {
                return false;
            }
        }
    }
    let Some(moved) = layout_value_at_path(root, node_path).cloned() else {
        return false;
    };

    if child_count == 1 {
        return replace_layout_array_value(
            root,
            &parent_context.array_path,
            parent_context.index,
            moved,
        );
    }

    if remove_layout_array_value(root, &context.array_path, context.index).is_none() {
        return false;
    }
    if source_weights.is_some() {
        let source_weights_path = layout_key_path(&parent_path, "weights");
        if remove_layout_array_value(root, &source_weights_path, context.index).is_none() {
            return false;
        }
    }
    if !insert_layout_array_value(
        root,
        &parent_context.array_path,
        parent_context.index + 1,
        moved,
    ) {
        return false;
    }
    if let Some(grandparent_weights) = grandparent_weights {
        let weights_path = layout_key_path(&grandparent_path, "weights");
        let Some(weights) =
            layout_value_at_path_mut(root, &weights_path).and_then(OrderedLayoutValue::array_mut)
        else {
            return false;
        };
        let Some(parent_weight) = weights.get(parent_context.index).cloned() else {
            return false;
        };
        if is_positive_layout_weight(&parent_weight) {
            let OrderedLayoutValue::Number(number) = parent_weight else {
                return false;
            };
            let Some(parent_weight) = number.as_f64() else {
                return false;
            };
            let Some(remaining) = Number::from_f64(parent_weight * (1.0 - fraction)) else {
                return false;
            };
            let Some(moved) = Number::from_f64(parent_weight * fraction) else {
                return false;
            };
            weights[parent_context.index] = OrderedLayoutValue::Number(remaining);
            weights.insert(parent_context.index + 1, OrderedLayoutValue::Number(moved));
        } else {
            weights.insert(parent_context.index + 1, parent_weight);
        }
        debug_assert_eq!(weights.len(), grandparent_weights.len() + 1);
    }
    true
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
mod tests {
    use super::*;
    use serde_json::json;

    fn layout_file(id: &str) -> Value {
        json!({
            "format": 2,
            "id": id,
            "root": { "tabs": [panel("item")] }
        })
    }

    fn write_layout(root: &Path, id: &str, value: &Value) {
        let directory = root.join(".notes-app/layouts");
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join(format!("{id}.json")),
            serde_json::to_vec(value).unwrap(),
        )
        .unwrap();
    }

    fn parse(value: Value) -> LayoutDocument {
        parse_layout(&serde_json::to_vec(&value).unwrap(), "main").unwrap()
    }

    fn panel(id: &str) -> Value {
        json!({
            "id": id,
            "name": "item",
            "kind": "list",
            "source": { "folder": "/" }
        })
    }

    fn nested_layout_node(levels: usize) -> Value {
        let mut node = json!({
            "tabs": [panel("item")]
        });
        for level in 1..levels {
            node = json!({
                "type": if level % 2 == 0 { "row" } else { "column" },
                "weights": [1],
                "children": [node]
            });
        }
        node
    }

    #[test]
    fn parses_side_docks_and_rejects_unknown_sides_or_invalid_tabs() {
        let mut raw = layout_file("main");
        raw["docks"] = json!({
            "left": { "tabs": [panel("dock-panel")], "future_dock_member": "keep" },
            "right": { "tabs": [] },
            "middle": { "tabs": [] },
            "bottom": { "tabs": "invalid" }
        });

        let document = parse(raw.clone());
        assert_eq!(document.spec.docks.len(), 2);
        assert_eq!(document.spec.docks[0].id, "left");
        assert_eq!(document.spec.docks[0].side, LayoutDockSide::Left);
        assert_eq!(document.spec.docks[0].size, 0.2);
        assert_eq!(document.spec.docks[0].strip, LayoutDockStrip::Folded);
        assert_eq!(document.spec.docks[1].id, "right");
        assert_eq!(document.spec.docks[1].size, 0.2);
        assert_eq!(document.spec.docks[1].strip, LayoutDockStrip::Folded);
        assert_eq!(document.raw, raw);
        assert!(
            document
                .diagnostics
                .iter()
                .any(|item| item.code == "layout_dock_side_invalid")
        );
        assert!(
            document
                .diagnostics
                .iter()
                .any(|item| item.code == "layout_dock_tabs_invalid")
        );
    }

    #[test]
    fn parses_nested_layouts_and_retains_unknown_members() {
        let raw = json!({
            "format": 2,
            "id": "main",
            "name": "Alpha",
            "future_layout_member": { "keep": true },
            "root": {
                "type": "row",
                "weights": [2, 1],
                "future_node_member": "keep",
                "children": [
                    {
                        "tabs": [{
                            "id": "item",
                            "name": "item",
                            "kind": "list",
                            "source": { "folder": "/" },
                            "future_panel_member": ["keep"]
                        }]
                    },
                    {
                        "type": "column",
                        "weights": [1],
                        "children": [{
                            "tabs": [{
                                "id": "entry",
                                "name": "entry",
                                "kind": "editor"
                            }]
                        }]
                    }
                ]
            }
        });
        let document = parse(raw.clone());
        let LayoutNode::Split { children, .. } = &document.spec.root else {
            panic!("root should be a split");
        };
        assert_eq!(children.len(), 2);
        assert_eq!(children[0].weight, Some(2.0));
        assert!(matches!(children[1].node, LayoutNode::Split { .. }));
        assert_eq!(document.raw, raw);
        assert_eq!(
            document.hash,
            blake3::hash(&serde_json::to_vec(&raw).unwrap())
                .to_hex()
                .to_string()
        );
    }

    #[test]
    fn empty_tabs_nodes_are_retained_without_a_parse_diagnostic() {
        let raw = json!({
            "format": 2,
            "id": "main",
            "root": {
                "type": "row",
                "weights": [1, 1],
                "children": [
                    { "tabs": [], "future": "keep" },
                    { "tabs": [panel("item")] }
                ]
            }
        });

        let document = parse(raw.clone());
        let LayoutNode::Split { children, .. } = &document.spec.root else {
            panic!("root should remain a split");
        };
        let LayoutNode::Tabs { panels, .. } = &children[0].node else {
            panic!("empty group should remain a tabs node");
        };
        assert!(panels.is_empty());
        assert!(document.diagnostics.is_empty());
        assert_eq!(document.raw, raw);
    }

    #[test]
    fn panel_kinds_validate_kind_specific_bindings() {
        let raw = json!({
            "format": 2,
            "id": "main",
            "root": {
                "tabs": [
                    panel("item"),
                    { "id": "entry", "name": "entry", "kind": "list", "source": { "focus": true }, "follow_focus": true },
                    { "id": "owner", "name": "owner", "kind": "list", "source": { "where": "true" } },
                    { "id": "group", "name": "group", "kind": "record", "source": { "folder": "/" } },
                    { "id": "status", "name": "status", "kind": "list", "source": { "links_to": "focus" } }
                ]
            }
        });
        let document = parse(raw);
        let LayoutNode::Tabs { panels, .. } = document.spec.root else {
            panic!("root should be tabs");
        };
        assert!(matches!(panels[0], LayoutPanelEntry::List { .. }));
        assert!(matches!(panels[1], LayoutPanelEntry::List { .. }));
        for panel in &panels[2..] {
            assert!(matches!(panel, LayoutPanelEntry::Placeholder { .. }));
        }
        assert_eq!(
            document
                .diagnostics
                .iter()
                .filter(|item| item.code == "layout_panel_binding_invalid")
                .count(),
            3
        );
    }

    #[test]
    fn tree_panel_accepts_a_pinned_target_without_following_focus() {
        let raw = json!({
            "format": 2,
            "id": "main",
            "root": {
                "tabs": [{
                    "kind": "tree",
                    "source": { "view": "saved" },
                    "target": { "note": "entry-id" }
                }]
            }
        });

        let document = parse(raw);
        let LayoutNode::Tabs { panels, .. } = document.spec.root else {
            panic!("root should be tabs");
        };
        assert!(matches!(
            &panels[0],
            LayoutPanelEntry::Tree {
                follow_focus: false,
                target: Some(LayoutPanelTarget { note, scope: None }),
                ..
            } if note == "entry-id"
        ));
        assert!(document.diagnostics.is_empty());
    }

    #[test]
    fn pinned_tree_targets_preserve_unicode_in_crlf_layouts() {
        let raw = json!({
            "format": 2,
            "id": "main",
            "root": {
                "tabs": [{
                    "kind": "tree",
                    "source": { "view": "saved" },
                    "target": { "note": "東京-entry-🦊" }
                }]
            }
        });
        let crlf = serde_json::to_string_pretty(&raw)
            .unwrap()
            .replace('\n', "\r\n");

        let document = parse_layout(crlf.as_bytes(), "main").unwrap();
        let LayoutNode::Tabs { panels, .. } = document.spec.root else {
            panic!("root should be tabs");
        };
        assert!(matches!(
            &panels[0],
            LayoutPanelEntry::Tree {
                target: Some(LayoutPanelTarget { note, scope: None }),
                ..
            } if note == "東京-entry-🦊"
        ));
        assert_eq!(document.raw, raw);
    }

    #[test]
    fn tree_panel_targets_are_tree_only_note_references() {
        let raw = json!({
            "format": 2,
            "id": "main",
            "root": {
                "tabs": [
                    { "kind": "tree", "source": { "view": "saved" }, "target": { "note": "entry-id" }, "follow_focus": true },
                    { "kind": "tree", "source": { "view": "saved" }, "target": { "note": "entry-id", "scope": "block-id" } },
                    { "kind": "list", "source": { "folder": "/" }, "target": { "note": "entry-id" } }
                ]
            }
        });

        let document = parse(raw);
        let LayoutNode::Tabs { panels, .. } = document.spec.root else {
            panic!("root should be tabs");
        };
        assert!(
            panels
                .iter()
                .all(|panel| matches!(panel, LayoutPanelEntry::Placeholder { .. }))
        );
        assert_eq!(document.diagnostics.len(), 3);
    }

    #[test]
    fn layouts_schema_accepts_pinned_tree_targets_and_rejects_invalid_bindings() {
        let schema =
            serde_json::from_str(include_str!("../../../spec/schemas/layouts.schema.json"))
                .expect("layout schema is valid JSON");
        let validator = jsonschema::validator_for(&schema).expect("layout schema compiles");
        let layout = |panel| {
            json!({
                "id": "main",
                "root": { "tabs": [panel] }
            })
        };
        let pinned_tree = layout(json!({
            "kind": "tree",
            "source": { "view": "saved" },
            "target": { "note": "entry-id" }
        }));
        assert!(validator.is_valid(&pinned_tree));
        assert!(validator.is_valid(&layout(json!({
            "kind": "tree",
            "source": { "focus": true },
            "follow_focus": true,
            "predicate": "owner"
        }))));
        assert!(validator.is_valid(&layout(json!({
            "kind": "tree",
            "source": { "folder": "/" },
            "target": { "note": "東京-entry-🦊" },
            "predicate": "owner"
        }))));

        for panel in [
            json!({
                "kind": "tree",
                "source": { "view": "saved" },
                "target": { "note": "entry-id" },
                "follow_focus": true
            }),
            json!({
                "kind": "tree",
                "source": { "view": "saved" },
                "target": { "note": "entry-id", "scope": "block-id" }
            }),
            json!({
                "kind": "list",
                "source": { "folder": "/" },
                "target": { "note": "entry-id" }
            }),
            json!({
                "kind": "tree",
                "source": { "view": "saved" },
                "target": { "note": "  " }
            }),
            json!({
                "kind": "tree",
                "source": { "view": "saved" },
                "target": { "scope": "block-id" }
            }),
        ] {
            assert!(!validator.is_valid(&layout(panel)));
        }
    }

    #[test]
    fn tree_panel_rejects_empty_or_malformed_pinned_target_ids() {
        for target in [
            json!({ "note": "" }),
            json!({ "note": " \t " }),
            json!({ "scope": "block-id" }),
            json!({ "note": "entry-id", "extra": true }),
        ] {
            let document = parse(json!({
                "format": 2,
                "id": "main",
                "root": { "tabs": [{
                    "kind": "tree",
                    "source": { "view": "saved" },
                    "target": target
                }] }
            }));
            let LayoutNode::Tabs { panels, .. } = document.spec.root else {
                panic!("root should be tabs");
            };
            assert!(matches!(panels[0], LayoutPanelEntry::Placeholder { .. }));
            assert!(
                document
                    .diagnostics
                    .iter()
                    .any(|diagnostic| { diagnostic.code == "layout_panel_binding_invalid" })
            );
        }
    }

    #[test]
    fn diagnostics_panel_is_a_supported_builtin_panel_kind() {
        let raw = json!({
            "format": 2,
            "id": "main",
            "root": {
                "tabs": [{
                    "kind": "diagnostics"
                }]
            }
        });

        let document = parse(raw);
        let LayoutNode::Tabs { panels, .. } = document.spec.root else {
            panic!("root should be tabs");
        };
        assert!(matches!(
            &panels[0],
            LayoutPanelEntry::Diagnostics { id, name, .. }
                if id == "main:/root/tabs/0:diagnostics" && name == "Diagnostics"
        ));
        assert!(document.diagnostics.is_empty());
    }

    #[test]
    fn optional_panel_defaults_and_kind_specific_bindings_are_stable() {
        let raw = json!({
            "format": 2,
            "id": "main",
            "root": {
                "tabs": [
                    { "kind": "file_tree" },
                    { "kind": "conflicts" },
                    { "kind": "editor" },
                    { "kind": "record" },
                    { "kind": "record", "target": { "note": "note-id", "scope": "block-id" } },
                    { "kind": "tree", "follow_focus": true, "predicate": "parent" },
                    { "kind": "list", "source": { "view": "saved" } },
                    { "kind": "table", "source": { "tag": "Alpha" } },
                    { "kind": "board", "source": { "schema": "item" } },
                    { "kind": "graph", "source": { "expression": "true" } },
                    { "kind": "canvas", "view": "saved" }
                ]
            }
        });
        let document = parse(raw);
        let LayoutNode::Tabs { panels, .. } = document.spec.root else {
            panic!("root should be tabs");
        };
        assert!(matches!(
            &panels[0],
            LayoutPanelEntry::FileTree { id, name, .. }
                if id == "main:/root/tabs/0:file_tree" && name == "File Tree"
        ));
        assert!(matches!(
            &panels[1],
            LayoutPanelEntry::Conflicts { id, name, .. }
                if id == "main:/root/tabs/1:conflicts" && name == "Conflicts"
        ));
        assert!(matches!(
            &panels[2],
            LayoutPanelEntry::Editor {
                follow_focus: false,
                target: None,
                ..
            }
        ));
        assert!(matches!(
            &panels[3],
            LayoutPanelEntry::Record {
                follow_focus: true,
                target: None,
                ..
            }
        ));
        assert!(matches!(
            &panels[4],
            LayoutPanelEntry::Record {
                follow_focus: false,
                target: Some(LayoutPanelTarget { note, scope: Some(scope) }),
                ..
            } if note == "note-id" && scope == "block-id"
        ));
        assert!(matches!(
            &panels[5],
            LayoutPanelEntry::Tree { source, follow_focus: true, tree: Some(tree), .. }
                if source == &json!({ "focus": true })
                    && tree.dir.as_deref() == Some("incoming")
                    && tree.depth == Some(12)
        ));
        assert!(matches!(
            &panels[6],
            LayoutPanelEntry::List { source, follow_focus: false, name, .. }
                if source == &json!({ "view": "saved" }) && name == "List"
        ));
        assert!(matches!(
            &panels[7],
            LayoutPanelEntry::Table { source, follow_focus: false, name, .. }
                if source == &json!({ "tag": "Alpha" }) && name == "Table"
        ));
        assert!(matches!(
            &panels[8],
            LayoutPanelEntry::Board { source, follow_focus: false, name, .. }
                if source == &json!({ "schema": "item" }) && name == "Board"
        ));
        assert!(matches!(
            &panels[9],
            LayoutPanelEntry::Graph { source, follow_focus: false, name, .. }
                if source == &json!({ "expression": "true" }) && name == "Graph"
        ));
        assert!(matches!(
            &panels[10],
            LayoutPanelEntry::Canvas { view, name, .. }
                if view == "saved" && name == "Canvas"
        ));
        assert!(document.diagnostics.is_empty());
    }

    #[test]
    fn tree_panel_depth_defaults_to_the_predicate_limit() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join(".notes-app");
        fs::create_dir_all(directory.join("layouts")).unwrap();
        fs::write(
            directory.join("predicates.json"),
            br#"{"parent":{"transitive":true,"max_depth":5}}"#,
        )
        .unwrap();
        write_layout(
            root.path(),
            "main",
            &json!({
                "id": "main",
                "root": { "tabs": [
                    { "kind": "tree", "follow_focus": true, "predicate": "parent" }
                ] }
            }),
        );

        let registry = LayoutRegistry::load(root.path());
        let LayoutNode::Tabs { panels, .. } = &registry.layouts[0].spec.root else {
            panic!("root should be tabs");
        };
        assert!(matches!(
            &panels[0],
            LayoutPanelEntry::Tree { tree: Some(tree), .. }
                if tree.dir.as_deref() == Some("incoming") && tree.depth == Some(5)
        ));
        assert!(registry.diagnostics.is_empty());
    }

    #[test]
    fn panel_folder_source_rejects_traversal_and_keeps_root() {
        let raw = json!({
            "format": 2,
            "id": "main",
            "root": {
                "tabs": [
                    { "id": "item", "name": "item", "kind": "list", "source": { "folder": "../Alpha" } },
                    { "id": "entry", "name": "entry", "kind": "list", "source": { "folder": "Alpha/../Bravo" } },
                    { "id": "group", "name": "group", "kind": "list", "source": { "folder": "/" } }
                ]
            }
        });
        let document = parse(raw);
        let LayoutNode::Tabs { panels, .. } = document.spec.root else {
            panic!("root should be tabs");
        };
        assert!(matches!(panels[0], LayoutPanelEntry::Placeholder { .. }));
        assert!(matches!(panels[1], LayoutPanelEntry::Placeholder { .. }));
        assert!(matches!(panels[2], LayoutPanelEntry::List { .. }));
        assert_eq!(document.diagnostics.len(), 2);
    }

    #[test]
    fn unknown_node_type_becomes_a_placeholder_and_keeps_its_data() {
        let raw = json!({
            "format": 2,
            "id": "main",
            "root": {
                "type": "future",
                "future_member": true
            }
        });
        let document = parse(raw);
        assert!(matches!(document.spec.root, LayoutNode::Placeholder { .. }));
        assert_eq!(document.diagnostics[0].code, "layout_node_type_unknown");
        assert_eq!(document.raw["root"]["future_member"], true);
    }

    #[test]
    fn newer_layout_format_is_read_only_and_malformed_nodes_are_placeholders() {
        let mut raw = json!({
            "format": 3,
            "id": "main",
            "root": { "tabs": [panel("item")] }
        });
        let document = parse(raw.clone());
        assert!(document.read_only);
        assert!(
            document
                .diagnostics
                .iter()
                .any(|item| item.code == "layout_newer_format")
        );

        raw["format"] = json!(2);
        raw["root"]["tabs"][0]
            .as_object_mut()
            .unwrap()
            .remove("source");
        let document = parse(raw);
        let LayoutNode::Tabs { panels, .. } = document.spec.root else {
            panic!("root should remain readable");
        };
        assert!(matches!(panels[0], LayoutPanelEntry::Placeholder { .. }));
        let missing_member = document
            .diagnostics
            .iter()
            .find(|item| item.code == "layout_panel_binding_invalid")
            .unwrap();
        assert!(missing_member.message.contains("binding"));
    }

    #[test]
    fn duplicate_panel_ids_and_invalid_weights_report_diagnostics() {
        let raw = json!({
            "format": 2,
            "id": "main",
            "root": {
                "type": "row",
                "weights": [0, "bad"],
                "children": [
                    { "tabs": [panel("item")] },
                    { "tabs": [panel("item")] }
                ]
            }
        });
        let document = parse(raw);
        let LayoutNode::Split { children, .. } = document.spec.root else {
            panic!("root should be a split");
        };
        assert_eq!(children[0].weight, None);
        let LayoutNode::Tabs { panels, .. } = &children[1].node else {
            panic!("duplicate panel remains inside its tab group");
        };
        assert!(matches!(panels[0], LayoutPanelEntry::Placeholder { .. }));
        assert!(
            document
                .diagnostics
                .iter()
                .any(|item| item.code == "layout_weight_invalid")
        );
        assert!(
            document
                .diagnostics
                .iter()
                .any(|item| item.code == "layout_panel_id_duplicate")
        );
    }

    #[test]
    fn invalid_child_weights_keep_valid_siblings_and_report_each_invalid_weight() {
        let raw = json!({
            "format": 2,
            "id": "main",
            "root": {
                "type": "row",
                "weights": [0.2, 0.3, "bad"],
                "children": [
                    { "tabs": [panel("item")] },
                    { "tabs": [panel("entry")] },
                    { "tabs": [panel("owner")] }
                ]
            }
        });
        let document = parse(raw);
        let LayoutNode::Split { children, .. } = &document.spec.root else {
            panic!("root should be a split");
        };
        assert_eq!(
            children
                .iter()
                .map(|child| child.weight)
                .collect::<Vec<_>>(),
            [Some(0.2), Some(0.3), None]
        );
        let invalid = document
            .diagnostics
            .iter()
            .filter(|item| item.code == "layout_weight_invalid")
            .collect::<Vec<_>>();
        assert_eq!(invalid.len(), 1);
        assert_eq!(invalid[0].path, "/root/children/2/weights");
        assert_eq!(document.raw["root"]["weights"][0], 0.2);
        assert_eq!(document.raw["root"]["weights"][1], 0.3);
        assert_eq!(document.raw["root"]["weights"][2], "bad");
    }

    #[test]
    fn duplicate_json_members_are_rejected_before_a_rewrite_can_drop_them() {
        let bytes = br#"{"format":2,"id":"main","id":"Alpha","root":{"tabs":[]}}"#;
        assert!(
            parse_layout(bytes, "main")
                .unwrap_err()
                .contains("duplicate JSON member 'id'")
        );
    }

    #[test]
    fn copying_layouts_changes_identity_and_name_without_reordering_unknown_members() {
        let bytes = br#"{"format":2,"id":"main","future":"keep","root":{"tabs":[{"name":"item","kind":"list","source":{"folder":"/"}}]}}"#;
        let copied = copy_layout(bytes, "main", "entry", Some("Alpha")).unwrap();
        let document = parse_layout(&copied, "entry").unwrap();

        assert_eq!(document.spec.id, "entry");
        assert_eq!(document.raw["name"], "Alpha");
        assert_eq!(document.raw["future"], "keep");
        assert!(document.raw["root"]["tabs"][0].get("id").is_none());
        let LayoutNode::Tabs { panels, .. } = &document.spec.root else {
            panic!("copied root should remain a tab group");
        };
        assert_eq!(panels[0].id(), Some("entry:/root/tabs/0:list"));
        let text = std::str::from_utf8(&copied).unwrap();
        assert!(
            text.find("\"format\"").unwrap() < text.find("\"id\"").unwrap()
                && text.find("\"id\"").unwrap() < text.find("\"future\"").unwrap()
                && text.find("\"future\"").unwrap() < text.find("\"root\"").unwrap()
        );
    }

    #[test]
    fn layout_edit_moves_nodes_without_changing_panel_ids_or_unknown_member_order() {
        let bytes = br#"{
  "format": 2,
  "id": "main",
  "future_layout_member": "keep",
  "root": {
    "type": "row",
    "weights": [2, 1],
    "future_node_member": "keep",
    "children": [
      { "tabs": [{ "name": "item", "kind": "list", "source": { "folder": "/" }, "future_panel_member": "keep" }] },
      { "tabs": [{ "id": "entry", "name": "entry", "kind": "list", "source": { "folder": "/" } }] }
    ]
  }
}"#;
        let edit = LayoutEdit::MoveSibling {
            node: vec![
                LayoutPathSegment::Key("root".into()),
                LayoutPathSegment::Key("children".into()),
                LayoutPathSegment::Index(0),
            ],
            offset: 1,
        };

        let edited = apply_layout_edit(bytes, "main", edit).unwrap();
        let document = parse_layout(&edited, "main").unwrap();
        assert!(document.diagnostics.is_empty());
        assert_eq!(
            document.raw["root"]["children"][1]["tabs"][0]["id"],
            "main:/root/children/0/tabs/0:list"
        );
        assert_eq!(
            document.raw["root"]["children"][0]["tabs"][0]["id"],
            "entry"
        );
        assert_eq!(document.raw["root"]["weights"], json!([1, 2]));
        assert_eq!(
            document.raw["root"]["children"][1]["tabs"][0]["future_panel_member"],
            "keep"
        );

        let text = std::str::from_utf8(&edited).unwrap();
        let positions = [
            text.find("\"format\"").unwrap(),
            text.find("\"id\"").unwrap(),
            text.find("\"future_layout_member\"").unwrap(),
            text.find("\"root\"").unwrap(),
            text.find("\"type\"").unwrap(),
            text.find("\"weights\"").unwrap(),
            text.find("\"future_node_member\"").unwrap(),
            text.find("\"children\"").unwrap(),
        ];
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
        let item_text = &text[text.find("\"name\": \"item\"").unwrap()..];
        let panel_positions = [
            item_text.find("\"name\": \"item\"").unwrap(),
            item_text.find("\"kind\": \"list\"").unwrap(),
            item_text.find("\"source\"").unwrap(),
            item_text.find("\"future_panel_member\"").unwrap(),
            item_text
                .find("\"id\": \"main:/root/children/0/tabs/0:list\"")
                .unwrap(),
        ];
        assert!(panel_positions.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn layout_edit_noop_keeps_the_original_bytes() {
        let bytes = br#"{"format":2,"id":"main","root":{"type":"row","children":[{"tabs":[]},{"tabs":[]}]}}"#;
        let edit = LayoutEdit::MoveSibling {
            node: vec![
                LayoutPathSegment::Key("root".into()),
                LayoutPathSegment::Key("children".into()),
                LayoutPathSegment::Index(0),
            ],
            offset: -1,
        };

        assert_eq!(apply_layout_edit(bytes, "main", edit).unwrap(), bytes);
    }

    #[test]
    fn setting_default_follow_focus_to_false_keeps_original_bytes() {
        let bytes = br#"{"format":2,"id":"main","root":{"tabs":[{"kind":"editor"}]}}"#;
        let edited = apply_layout_edit(
            bytes,
            "main",
            LayoutEdit::SetFollowFocus {
                panel: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("tabs".into()),
                    LayoutPathSegment::Index(0),
                ],
                follow_focus: false,
            },
        )
        .unwrap();

        assert_eq!(edited, bytes);
    }

    #[test]
    fn layout_edits_reject_new_reader_diagnostics_but_keep_existing_ones() {
        let bytes = br#"{"format":2,"id":"main","root":{"tabs":[{"kind":"future_panel"},{"id":"item","kind":"list","source":{"focus":true},"follow_focus":true}]}}"#;
        let invalid_follow_focus = apply_layout_edit(
            bytes,
            "main",
            LayoutEdit::SetFollowFocus {
                panel: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("tabs".into()),
                    LayoutPathSegment::Index(1),
                ],
                follow_focus: false,
            },
        );
        assert!(invalid_follow_focus.is_err());

        let implicit_focus = br#"{"format":2,"id":"main","root":{"tabs":[{"id":"item","kind":"list","source":{"focus":true}}]}}"#;
        assert!(
            apply_layout_edit(
                implicit_focus,
                "main",
                LayoutEdit::SetFollowFocus {
                    panel: vec![
                        LayoutPathSegment::Key("root".into()),
                        LayoutPathSegment::Key("tabs".into()),
                        LayoutPathSegment::Index(0),
                    ],
                    follow_focus: false,
                },
            )
            .is_err()
        );

        let implicit_record = br#"{"format":2,"id":"main","root":{"tabs":[{"kind":"record"}]}}"#;
        assert_eq!(
            apply_layout_edit(
                implicit_record,
                "main",
                LayoutEdit::SetFollowFocus {
                    panel: vec![
                        LayoutPathSegment::Key("root".into()),
                        LayoutPathSegment::Key("tabs".into()),
                        LayoutPathSegment::Index(0),
                    ],
                    follow_focus: true,
                },
            )
            .unwrap(),
            implicit_record
        );

        let valid_edit = apply_layout_edit(
            bytes,
            "main",
            LayoutEdit::RenamePanel {
                panel: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("tabs".into()),
                    LayoutPathSegment::Index(1),
                ],
                name: Some("entry".into()),
            },
        )
        .unwrap();
        let edited = parse_layout(&valid_edit, "main").unwrap();
        assert_eq!(
            edited
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code == "layout_panel_kind_unknown")
                .count(),
            1
        );

        let invalid_panel = apply_layout_edit(
            bytes,
            "main",
            LayoutEdit::AddPanel {
                group: vec![LayoutPathSegment::Key("root".into())],
                index: 2,
                panel: json!({
                    "kind": "record",
                    "target": { "note": "entry" },
                    "follow_focus": true
                }),
            },
        );
        assert!(invalid_panel.is_err());
    }

    #[test]
    fn layout_edits_handle_empty_bom_crlf_unicode_and_size_boundaries() {
        let edit = LayoutEdit::SetLayoutName {
            name: Some("東京 🦊".into()),
        };
        assert!(apply_layout_edit(b"", "main", edit.clone()).is_err());

        let valid = br#"{"format":2,"id":"main","root":{"tabs":[]}}"#;
        let mut bom = b"\xef\xbb\xbf".to_vec();
        bom.extend_from_slice(valid);
        assert!(apply_layout_edit(&bom, "main", edit.clone()).is_err());

        let crlf = std::str::from_utf8(valid)
            .unwrap()
            .replace(',', ",\r\n")
            .into_bytes();
        let edited = apply_layout_edit(&crlf, "main", edit).unwrap();
        let text = std::str::from_utf8(&edited).unwrap();
        assert!(!text.contains('\r'));
        assert!(text.contains("東京 🦊"));
        let document = parse_layout(&edited, "main").unwrap();
        assert_eq!(document.raw["name"], "東京 🦊");

        let too_large = vec![b' '; MAX_LAYOUT_BYTES as usize + 1];
        assert!(
            apply_layout_edit(&too_large, "main", LayoutEdit::SetLayoutName { name: None })
                .unwrap_err()
                .contains("size limit")
        );

        let output_overflow = apply_layout_edit(
            valid,
            "main",
            LayoutEdit::SetLayoutName {
                name: Some("x".repeat(MAX_LAYOUT_BYTES as usize)),
            },
        );
        assert!(output_overflow.unwrap_err().contains("size limit"));
    }

    #[test]
    fn moving_into_a_nested_sibling_tracks_its_path_after_source_removal() {
        let bytes = br#"{"format":2,"id":"main","root":{"type":"row","children":[{"tabs":[{"name":"item","kind":"list","source":{"folder":"/"}}]},{"type":"column","children":[{"tabs":[{"name":"entry","kind":"list","source":{"folder":"/"}}]}]}]}}"#;
        let moved = apply_layout_edit(
            bytes,
            "main",
            LayoutEdit::MoveNode {
                node: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(0),
                ],
                destination: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(1),
                    LayoutPathSegment::Key("children".into()),
                ],
                index: 0,
            },
        )
        .unwrap();
        let document = parse_layout(&moved, "main").unwrap();
        assert!(
            document.diagnostics.is_empty(),
            "{:?}",
            document.diagnostics
        );
        assert_eq!(
            document.raw["root"]["children"][0]["children"][0]["tabs"][0]["id"],
            "main:/root/children/0/tabs/0:list"
        );
        assert_eq!(
            document.raw["root"]["children"][0]["children"][1]["tabs"][0]["id"],
            "main:/root/children/1/children/0/tabs/0:list"
        );
    }

    #[test]
    fn unsafe_tree_edits_leave_unknown_members_and_original_bytes_untouched() {
        let bytes = br#"{"format":2,"id":"main","root":{"type":"row","children":[{"type":"column","future":"keep","children":[{"tabs":[]}]},{"tabs":[]}]}}"#;
        let outdent = LayoutEdit::OutdentNode {
            node: vec![
                LayoutPathSegment::Key("root".into()),
                LayoutPathSegment::Key("children".into()),
                LayoutPathSegment::Index(0),
                LayoutPathSegment::Key("children".into()),
                LayoutPathSegment::Index(0),
            ],
        };
        assert_eq!(apply_layout_edit(bytes, "main", outdent).unwrap(), bytes);

        let delete = LayoutEdit::DeleteNode {
            node: vec![
                LayoutPathSegment::Key("root".into()),
                LayoutPathSegment::Key("children".into()),
                LayoutPathSegment::Index(0),
                LayoutPathSegment::Key("children".into()),
                LayoutPathSegment::Index(0),
            ],
        };
        assert_eq!(apply_layout_edit(bytes, "main", delete).unwrap(), bytes);
    }

    #[test]
    fn layout_edit_adds_moves_resizes_and_updates_declared_fields() {
        let bytes = br#"{
  "format": 2,
  "id": "main",
  "name": "Alpha",
  "root": {
    "type": "row",
    "weights": [2, 1],
    "children": [
      { "tabs": [{ "name": "item", "kind": "list", "source": { "folder": "/" } }] },
      { "tabs": [{ "name": "entry", "kind": "list", "source": { "folder": "/" } }] }
    ]
  }
}"#;
        let item = vec![
            LayoutPathSegment::Key("root".into()),
            LayoutPathSegment::Key("children".into()),
            LayoutPathSegment::Index(0),
            LayoutPathSegment::Key("tabs".into()),
            LayoutPathSegment::Index(0),
        ];
        let moved = apply_layout_edit(
            bytes,
            "main",
            LayoutEdit::MoveNode {
                node: item,
                destination: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(1),
                    LayoutPathSegment::Key("tabs".into()),
                ],
                index: 0,
            },
        )
        .unwrap();
        let renamed = apply_layout_edit(
            &moved,
            "main",
            LayoutEdit::RenamePanel {
                panel: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(1),
                    LayoutPathSegment::Key("tabs".into()),
                    LayoutPathSegment::Index(0),
                ],
                name: Some("owner".into()),
            },
        )
        .unwrap();
        let followed = apply_layout_edit(
            &renamed,
            "main",
            LayoutEdit::SetFollowFocus {
                panel: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(1),
                    LayoutPathSegment::Key("tabs".into()),
                    LayoutPathSegment::Index(0),
                ],
                follow_focus: true,
            },
        )
        .unwrap();
        let with_panel = apply_layout_edit(
            &followed,
            "main",
            LayoutEdit::AddPanel {
                group: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(0),
                ],
                index: 0,
                panel: json!({
                    "name": "status",
                    "kind": "list",
                    "source": { "folder": "/" }
                }),
            },
        )
        .unwrap();
        let resized = apply_layout_edit(
            &with_panel,
            "main",
            LayoutEdit::ResizeSplit {
                node: vec![LayoutPathSegment::Key("root".into())],
                weights: vec![2.0, 1.0],
            },
        )
        .unwrap();
        let named = apply_layout_edit(
            &resized,
            "main",
            LayoutEdit::SetLayoutName {
                name: Some("Bravo".into()),
            },
        )
        .unwrap();
        let document = parse_layout(&named, "main").unwrap();
        assert!(
            document.diagnostics.is_empty(),
            "{:?}",
            document.diagnostics
        );
        assert_eq!(document.raw["name"], "Bravo");
        assert_eq!(document.raw["root"]["weights"], json!([0.667, 0.333]));
        assert_eq!(
            document.raw["root"]["children"][1]["tabs"][0]["name"],
            "owner"
        );
        assert_eq!(
            document.raw["root"]["children"][1]["tabs"][0]["follow_focus"],
            true
        );
        assert_eq!(
            document.raw["root"]["children"][1]["tabs"][0]["id"],
            "main:/root/children/0/tabs/0:list"
        );
        assert_eq!(
            document.raw["root"]["children"][0]["tabs"][0]["name"],
            "status"
        );
        assert_eq!(
            apply_layout_edit(
                &named,
                "main",
                LayoutEdit::ResizeSplit {
                    node: vec![LayoutPathSegment::Key("root".into())],
                    weights: vec![2.0, 1.0],
                },
            )
            .unwrap(),
            named
        );
        let duplicate_panel = apply_layout_edit(
            bytes,
            "main",
            LayoutEdit::AddPanel {
                group: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(0),
                ],
                index: 0,
                panel: json!({
                    "id": "main:/root/children/1/tabs/0:list",
                    "name": "status",
                    "kind": "list",
                    "source": { "folder": "/" }
                }),
            },
        )
        .unwrap_err();
        assert!(duplicate_panel.contains("duplicate panel IDs"));
    }

    #[test]
    fn layout_edit_splits_and_merges_panes_without_losing_panel_identity() {
        let bytes = br#"{"format":2,"id":"main","root":{"tabs":[{"name":"item","kind":"list","source":{"folder":"/"}}]}}"#;
        let split = apply_layout_edit(
            bytes,
            "main",
            LayoutEdit::SplitPane {
                node: vec![LayoutPathSegment::Key("root".into())],
                direction: LayoutDirection::Row,
            },
        )
        .unwrap();
        let resized = apply_layout_edit(
            &split,
            "main",
            LayoutEdit::ResizeSplit {
                node: vec![LayoutPathSegment::Key("root".into())],
                weights: vec![2.0, 1.0],
            },
        )
        .unwrap();
        let added = apply_layout_edit(
            &resized,
            "main",
            LayoutEdit::AddPanel {
                group: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(1),
                ],
                index: 0,
                panel: json!({
                    "name": "entry",
                    "kind": "list",
                    "source": { "folder": "/" }
                }),
            },
        )
        .unwrap();
        let merged = apply_layout_edit(
            &added,
            "main",
            LayoutEdit::MergePanes {
                source: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(1),
                ],
                target: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(0),
                ],
            },
        )
        .unwrap();
        let document = parse_layout(&merged, "main").unwrap();
        assert!(
            document.diagnostics.is_empty(),
            "{:?}",
            document.diagnostics
        );
        assert_eq!(document.raw["root"]["weights"], json!([1.0]));
        assert_eq!(
            document.raw["root"]["children"][0]["tabs"][0]["id"],
            "main:/root/tabs/0:list"
        );
        assert_eq!(
            document.raw["root"]["children"][0]["tabs"][1]["id"],
            "main:/root/children/1/tabs/0:list"
        );
    }

    #[test]
    fn layout_tree_edits_add_duplicate_indent_outdent_and_remove_valid_nodes() {
        let bytes = br#"{
  "format": 2,
  "id": "main",
  "root": {
    "type": "row",
    "weights": [2, 1],
    "children": [
      {
        "type": "column",
        "weights": [1, 1],
        "children": [
          { "tabs": [{ "name": "item", "kind": "list", "source": { "folder": "/" } }, { "name": "entry", "kind": "list", "source": { "folder": "/" } }] },
          { "tabs": [{ "name": "entry", "kind": "list", "source": { "folder": "/" } }] }
        ]
      },
      { "tabs": [{ "id": "owner", "name": "owner", "kind": "list", "source": { "folder": "/" } }] }
    ]
  }
}"#;
        let split = vec![
            LayoutPathSegment::Key("root".into()),
            LayoutPathSegment::Key("children".into()),
            LayoutPathSegment::Index(0),
        ];

        let added = apply_layout_edit(
            bytes,
            "main",
            LayoutEdit::AddNode {
                node: split.clone(),
                kind: LayoutTreeNodeKind::Tabs,
            },
        )
        .unwrap();
        assert!(parse_layout(&added, "main").unwrap().diagnostics.is_empty());

        let duplicated = apply_layout_edit(
            bytes,
            "main",
            LayoutEdit::DuplicateNode {
                node: [
                    split.clone(),
                    vec![
                        LayoutPathSegment::Key("children".into()),
                        LayoutPathSegment::Index(0),
                    ],
                ]
                .concat(),
            },
        )
        .unwrap();
        let duplicated_document = parse_layout(&duplicated, "main").unwrap();
        assert!(
            duplicated_document.diagnostics.is_empty(),
            "{:?}",
            duplicated_document.diagnostics
        );

        let indented = apply_layout_edit(
            bytes,
            "main",
            LayoutEdit::IndentNode {
                node: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(1),
                ],
            },
        )
        .unwrap();
        assert!(
            parse_layout(&indented, "main")
                .unwrap()
                .diagnostics
                .is_empty()
        );
        let outdented = apply_layout_edit(
            &indented,
            "main",
            LayoutEdit::OutdentNode {
                node: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(0),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(2),
                ],
            },
        )
        .unwrap();
        assert!(
            parse_layout(&outdented, "main")
                .unwrap()
                .diagnostics
                .is_empty()
        );

        let deleted = apply_layout_edit(
            bytes,
            "main",
            LayoutEdit::DeleteNode {
                node: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(1),
                ],
            },
        )
        .unwrap();
        assert!(
            parse_layout(&deleted, "main")
                .unwrap()
                .diagnostics
                .is_empty()
        );

        let removed_panel = apply_layout_edit(
            bytes,
            "main",
            LayoutEdit::RemovePanel {
                panel: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(0),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(0),
                    LayoutPathSegment::Key("tabs".into()),
                    LayoutPathSegment::Index(0),
                ],
            },
        )
        .unwrap();
        let removed_document = parse_layout(&removed_panel, "main").unwrap();
        assert!(
            removed_document.diagnostics.is_empty(),
            "{:?}",
            removed_document.diagnostics
        );
        assert_eq!(
            removed_document.raw["root"]["children"][0]["children"][0]["tabs"][0]["id"],
            "main:/root/children/0/children/0/tabs/1:list"
        );
    }

    #[test]
    fn duplicating_a_node_preserves_unknown_panel_members_and_mints_a_distinct_id() {
        let bytes = br#"{"format":2,"id":"main","root":{"type":"row","children":[{"tabs":[{"id":"custom-id","kind":"future_panel","name":"Alpha","custom":"keep"},{"id":"opaque-id","name":"Bravo","custom":"retain"}]},{"tabs":[]}]}}"#;
        let duplicated = apply_layout_edit(
            bytes,
            "main",
            LayoutEdit::DuplicateNode {
                node: vec![
                    LayoutPathSegment::Key("root".into()),
                    LayoutPathSegment::Key("children".into()),
                    LayoutPathSegment::Index(0),
                ],
            },
        )
        .unwrap();
        let document = parse_layout(&duplicated, "main").unwrap();
        assert_eq!(
            document.raw["root"]["children"][0]["tabs"][0]["id"],
            "custom-id"
        );
        assert_eq!(
            document.raw["root"]["children"][1]["tabs"][0]["id"],
            "main:/root/children/1/tabs/0:future_panel"
        );
        assert_eq!(
            document.raw["root"]["children"][1]["tabs"][0]["custom"],
            "keep"
        );
        assert_eq!(
            document.raw["root"]["children"][1]["tabs"][1]["id"],
            "opaque-id:copy"
        );
        assert_eq!(
            document.raw["root"]["children"][1]["tabs"][1]["custom"],
            "retain"
        );
    }

    #[test]
    fn appendix_b_layout_tree_loads_with_required_panel_members() {
        let roadmap = include_str!("../../../docs/implementation-roadmap.md");
        let marker = "`.notes-app/layouts/workbench.json`";
        let start = roadmap.find(marker).expect("Appendix B layout example") + marker.len();
        let example = &roadmap[start..];
        let opening = example.find("```").expect("code fence");
        let fence = opening + example[opening..].find('\n').expect("code fence header") + 1;
        let end = example[fence..].find("```").expect("end JSON fence") + fence;
        let bytes = example[fence..end].trim().as_bytes();
        let document = parse_layout(bytes, "workbench").unwrap();
        assert!(matches!(document.spec.root, LayoutNode::Split { .. }));
        assert_eq!(
            document
                .diagnostics
                .iter()
                .filter(|item| item.code == "layout_panel_member_missing")
                .count(),
            0
        );
    }

    #[test]
    fn rejects_unsafe_or_mismatched_layout_ids() {
        assert!(safe_layout_id("résumé"));
        assert!(!safe_layout_id("Alpha/../Bravo"));
        assert!(!safe_layout_id("Alpha\\..\\Bravo"));
        assert!(!safe_layout_id("Alpha:stream"));
        assert!(parse_layout(b"{}", "../outside").is_err());
        let raw = json!({
            "format": 2,
            "id": "other",
            "root": { "tabs": [panel("item")] }
        });
        assert!(
            parse_layout(&serde_json::to_vec(&raw).unwrap(), "main")
                .unwrap_err()
                .contains("match its file name")
        );
    }

    #[test]
    fn missing_layout_directory_is_an_empty_registry() {
        let root = tempfile::tempdir().unwrap();
        let registry = LayoutRegistry::load(root.path());
        assert!(registry.layouts.is_empty());
        assert!(registry.diagnostics.is_empty());
    }

    #[test]
    fn registry_loads_json_files_in_id_order_and_ignores_other_extensions() {
        let root = tempfile::tempdir().unwrap();
        write_layout(root.path(), "Bravo", &layout_file("Bravo"));
        write_layout(root.path(), "Alpha", &layout_file("Alpha"));
        fs::write(
            root.path().join(".notes-app/layouts/ignored.txt"),
            b"not json",
        )
        .unwrap();

        let registry = LayoutRegistry::load(root.path());
        let ids = registry
            .layouts
            .iter()
            .map(|layout| layout.spec.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["Alpha", "Bravo"]);
        assert!(registry.diagnostics.is_empty());
        assert!(registry.get("Bravo").is_some());
        assert!(registry.get("missing").is_none());
    }

    #[test]
    fn unnamed_panels_use_the_referenced_saved_view_name() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join(".notes-app/views")).unwrap();
        fs::write(
            root.path().join(".notes-app/views/saved.json"),
            br#"{"id":"saved","name":"Saved entries","kind":"list","source":"notes"}"#,
        )
        .unwrap();
        write_layout(
            root.path(),
            "main",
            &json!({
                "format": 2,
                "id": "main",
                "root": { "tabs": [
                    { "kind": "list", "source": { "view": "saved" } },
                    { "kind": "canvas", "view": "saved" }
                ] }
            }),
        );

        let registry = LayoutRegistry::load(root.path());
        let LayoutNode::Tabs { panels, .. } = &registry.get("main").unwrap().spec.root else {
            panic!("root should be tabs");
        };
        assert_eq!(panels[0].name(), Some("Saved entries"));
        assert_eq!(panels[1].name(), Some("Saved entries"));
        assert!(registry.diagnostics.is_empty());
    }

    #[test]
    fn invalid_layout_file_does_not_hide_valid_registry_entries() {
        let root = tempfile::tempdir().unwrap();
        write_layout(root.path(), "Alpha", &layout_file("Alpha"));
        let directory = root.path().join(".notes-app/layouts");
        fs::write(directory.join("Bravo.json"), b"{").unwrap();

        let registry = LayoutRegistry::load(root.path());
        assert_eq!(registry.layouts.len(), 1);
        assert_eq!(registry.layouts[0].spec.id, "Alpha");
        assert_eq!(registry.diagnostics.len(), 1);
        assert_eq!(
            registry.diagnostics[0].path,
            ".notes-app/layouts/Bravo.json"
        );
        assert_eq!(registry.diagnostics[0].code, "layout_file_invalid");
    }

    #[test]
    fn read_layout_rejects_oversized_files_and_unsafe_ids() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join(".notes-app/layouts");
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("Alpha.json"),
            vec![b' '; MAX_LAYOUT_BYTES as usize + 1],
        )
        .unwrap();

        assert!(
            read_layout(root.path(), "Alpha")
                .unwrap_err()
                .contains("size limit")
        );
        assert!(read_layout(root.path(), "../Alpha").is_err());
    }

    #[test]
    fn layout_depth_limit_rejects_root_trees_without_truncation() {
        let mut at_limit = layout_file("main");
        at_limit["root"] = nested_layout_node(MAX_LAYOUT_DEPTH);
        assert!(parse_layout(&serde_json::to_vec(&at_limit).unwrap(), "main").is_ok());

        let mut too_deep = layout_file("main");
        too_deep["root"] = nested_layout_node(MAX_LAYOUT_DEPTH + 1);
        let error = parse_layout(&serde_json::to_vec(&too_deep).unwrap(), "main").unwrap_err();
        assert!(error.contains("32-level limit"));

        let root = tempfile::tempdir().unwrap();
        write_layout(root.path(), "Alpha", &{
            let mut invalid = layout_file("Alpha");
            invalid["root"] = nested_layout_node(MAX_LAYOUT_DEPTH + 1);
            invalid
        });
        let registry = LayoutRegistry::load(root.path());
        assert!(registry.layouts.is_empty());
        assert_eq!(registry.diagnostics[0].code, "layout_file_invalid");
        assert!(registry.diagnostics[0].message.contains("32-level limit"));
    }

    #[test]
    fn parse_layout_rejects_oversized_bytes_before_parsing() {
        assert!(
            parse_layout(&vec![b' '; MAX_LAYOUT_BYTES as usize + 1], "main")
                .unwrap_err()
                .contains("size limit")
        );
    }

    #[cfg(unix)]
    #[test]
    fn registry_ignores_symlinked_layout_files_and_directories() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(
            outside.path().join("Alpha.json"),
            serde_json::to_vec(&layout_file("Alpha")).unwrap(),
        )
        .unwrap();
        let directory = root.path().join(".notes-app/layouts");
        fs::create_dir_all(&directory).unwrap();
        symlink(
            outside.path().join("Alpha.json"),
            directory.join("Alpha.json"),
        )
        .unwrap();

        let registry = LayoutRegistry::load(root.path());
        assert!(registry.layouts.is_empty());
        assert_eq!(registry.diagnostics[0].code, "layout_file_unsafe");

        let app_data = root.path().join(".notes-app");
        fs::remove_dir_all(&directory).unwrap();
        symlink(outside.path(), &directory).unwrap();
        let registry = LayoutRegistry::load(root.path());
        assert_eq!(registry.diagnostics[0].code, "layout_directory_unsafe");
        fs::remove_file(&directory).unwrap();
        fs::remove_dir(&app_data).unwrap();
        symlink(outside.path(), &app_data).unwrap();
        let registry = LayoutRegistry::load(root.path());
        assert_eq!(registry.diagnostics[0].code, "layout_directory_unsafe");
    }
}
