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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(untagged)]
pub enum LayoutPathSegment {
    Key(String),
    Index(usize),
}

pub type LayoutPath = Vec<LayoutPathSegment>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum LayoutTreeNodeKind {
    Tabs,
    Row,
    Column,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum LayoutEdit {
    AddPanel {
        group: LayoutPath,
        index: usize,
        #[ts(type = "unknown")]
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
        #[ts(type = "number")]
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
    /// Hides or shows the `left`, `right`, or `bottom` dock. `dock` is `["docks", "<side>"]`.
    /// Showing removes the `hidden` member so a hide then show restores the original bytes.
    SetDockHidden {
        dock: LayoutPath,
        hidden: bool,
    },
    /// Replaces the arrangement of the root and the shown docks in one step. Nodes and panels are
    /// named by their path in the file as it was read, so what they hold moves with them. A shown
    /// dock that `docks` does not name is removed; a hidden dock is left alone.
    Arrange {
        root: LayoutArrangement,
        docks: Vec<LayoutArrangedDock>,
        /// The pieces over the window, from the one underneath to the one on top (REQ-WRK-43). One
        /// in the file that this does not name is removed.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[ts(optional, as = "Option<Vec<LayoutArrangedFloating>>")]
        floating: Vec<LayoutArrangedFloating>,
    },
    /// Gives a space or dock a look by its name, or takes its look away (REQ-WRK-31).
    SetLook {
        node_path: LayoutPath,
        look: Option<String>,
    },
    /// Says where the status bar sits and what it shows, or leaves both to the app (REQ-WRK-45).
    SetStatus {
        status: Option<LayoutStatus>,
    },
    /// Names the theme the layout is drawn with, or leaves it to the person's (REQ-WRK-46).
    SetTheme {
        theme: Option<String>,
    },
    /// Hides the bar over each note, or shows it again (REQ-WRK-47).
    SetNoteBar {
        hidden: bool,
    },
}

/// Where the status bar sits and what it shows. Warnings and errors are not part of this: they
/// always show.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutStatus {
    #[serde(default)]
    pub place: LayoutStatusPlace,
    /// What is shown, in order. Absent means the app's own items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub items: Option<Vec<LayoutStatusItem>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum LayoutStatusPlace {
    #[default]
    Bottom,
    Top,
    Hidden,
}

/// One of the app's own items by name, or a button as a `buttons` panel holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(untagged)]
pub enum LayoutStatusItem {
    Part(LayoutStatusPart),
    Button(LayoutButton),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum LayoutStatusPart {
    Notes,
    Layout,
    Arrange,
    Position,
}

/// One node of an arrangement. `from` names the node in the file that it continues, whose other
/// members it keeps; a node without one is new.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "node", rename_all = "snake_case", deny_unknown_fields)]
pub enum LayoutArrangement {
    Split {
        from: Option<LayoutPath>,
        direction: LayoutDirection,
        weights: Vec<f64>,
        children: Vec<Self>,
        /// The line before each child after the first, or none for the app's own.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[ts(optional, as = "Option<Vec<Option<LayoutLine>>>")]
        lines: Vec<Option<LayoutLine>>,
    },
    Tabs {
        from: Option<LayoutPath>,
        panels: Vec<LayoutArrangedPanel>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        keep: Option<LayoutKeep>,
    },
    /// A node this version does not understand, moved as it is.
    Unknown { from: LayoutPath },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "panel", rename_all = "snake_case", deny_unknown_fields)]
pub enum LayoutArrangedPanel {
    /// The panel at this path.
    Keep { from: LayoutPath },
    /// A new panel, as it would be written in the file.
    Add {
        #[ts(type = "unknown")]
        value: Value,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutArrangedDock {
    pub side: LayoutDockSide,
    /// The share of the window's width (left, right) or height (bottom).
    pub size: f64,
    pub panels: Vec<LayoutArrangedPanel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub keep: Option<LayoutKeep>,
    /// The line between the dock and the rest of the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub line: Option<LayoutLine>,
}

/// How a picture fills its space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutPictureFit {
    /// All of it shows.
    Contain,
    /// It fills the space, and what does not fit is cut off.
    Cover,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutOrnament {
    Burst,
    Sparkle,
    Curl,
    Dots,
    Arch,
}

/// The corner of the window a floating piece is measured from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutAnchor {
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Where a floating piece is, in pixels. `x` and `y` are its distances from its corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct LayoutFloatingPlace {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub anchor: LayoutAnchor,
    /// Without a frame or a background of its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub bare: bool,
    /// Pieces with the same number are picked, moved and removed as one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub group: Option<u32>,
    /// Arrange does not move, resize or remove it until it is unlocked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub locked: bool,
    /// Kept in the file and not shown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutArrangedFloating {
    /// The floating piece or space in the file that this continues.
    pub from: Option<LayoutPath>,
    pub panels: Vec<LayoutArrangedPanel>,
    pub place: LayoutFloatingPlace,
    /// The look a new piece takes, as a copy of another's does. One that continues keeps its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub look: Option<String>,
}

/// A space that lies over the window instead of taking a share of it.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LayoutFloating {
    pub place: LayoutFloatingPlace,
    pub root: LayoutNode,
}

/// How the line before a part of a row or column is drawn. What it does not say is the app's own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutLine {
    /// Pixels, from 0 to 40.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub style: Option<LayoutLineStyle>,
    /// `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<String>,
}

/// Where an open note shows its properties. Without one, they are in a card that a button opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum NotePropertiesPlace {
    Card,
    Above,
    Below,
    Strip,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum LayoutLineStyle {
    Solid,
    Dashed,
    Dotted,
    Double,
}

/// The width or height, in pixels, that a space keeps while the others take up a change of the
/// window's size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutKeep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub height: Option<f64>,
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

/// Refuses JSON that repeats an object member, which an ordinary parse would silently drop.
pub(crate) fn check_unique_members(bytes: &[u8]) -> Result<(), String> {
    serde_json::from_slice::<OrderedLayoutValue>(bytes)
        .map(|_| ())
        .map_err(|error| error.to_string())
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
    /// From the one underneath to the one on top (REQ-WRK-43).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<LayoutFloating>>")]
    pub floating: Vec<LayoutFloating>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub status: Option<LayoutStatus>,
    /// The theme this layout is drawn with.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub theme: Option<String>,
    /// Some when the layout hides the bar over each note.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note_bar_hidden: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LayoutDock {
    pub id: String,
    pub side: LayoutDockSide,
    pub size: f64,
    pub strip: LayoutDockStrip,
    /// True when the file sets `hidden: true`. A hidden dock keeps its panels in the file.
    pub hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub keep: Option<LayoutKeep>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub look: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub line: Option<LayoutLine>,
    pub root: LayoutNode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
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
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        keep: Option<LayoutKeep>,
        /// The style tag of the look it has.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        look: Option<String>,
    },
    Placeholder {
        id: Option<String>,
        type_name: Option<String>,
        message: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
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
    /// The line between this child and the one before it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub line: Option<LayoutLine>,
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
    Search {
        id: String,
        name: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Tags {
        id: String,
        name: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Outline {
        id: String,
        name: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Links {
        id: String,
        name: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
    /// A row of buttons that run commands or go to a layout.
    Buttons {
        id: String,
        name: String,
        items: Vec<LayoutButton>,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Heading {
        id: String,
        name: String,
        text: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
    /// A few lines of plain text (REQ-WRK-44).
    Text {
        id: String,
        name: String,
        text: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
    /// An image of the folder, by name or path. Empty until one is chosen.
    Picture {
        id: String,
        name: String,
        image: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        fit: Option<LayoutPictureFit>,
        #[ts(type = "unknown")]
        raw: Value,
    },
    /// A rule along the longer side of its space.
    Line {
        id: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        line: Option<LayoutLine>,
        #[ts(type = "unknown")]
        raw: Value,
    },
    /// One of the drawn shapes the app supplies.
    Ornament {
        id: String,
        name: String,
        ornament: LayoutOrnament,
        /// `#rrggbb`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        color: Option<String>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        properties: Option<NotePropertiesPlace>,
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

/// One button of a `buttons` panel. It holds a command ID or a layout ID, never both. Whether
/// either exists is for the UI to say, since only it knows every command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct LayoutButton {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub layout: Option<String>,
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
            Self::Search { .. } => "search",
            Self::Tags { .. } => "tags",
            Self::Outline { .. } => "outline",
            Self::Links { .. } => "links",
            Self::Buttons { .. } => "buttons",
            Self::Heading { .. } => "heading",
            Self::Text { .. } => "text",
            Self::Picture { .. } => "picture",
            Self::Line { .. } => "line",
            Self::Ornament { .. } => "ornament",
            Self::Editor { .. } => "editor",
            Self::Record { .. } => "record",
            Self::List { .. } => "list",
            Self::Table { .. } => "table",
            Self::Board { .. } => "board",
            Self::Tree { .. } => "tree",
            Self::Canvas { .. } => "canvas",
        }
    }

    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Placeholder { id, .. } => id.as_deref(),
            Self::FileTree { id, .. }
            | Self::Diagnostics { id, .. }
            | Self::Search { id, .. }
            | Self::Tags { id, .. }
            | Self::Outline { id, .. }
            | Self::Links { id, .. }
            | Self::Buttons { id, .. }
            | Self::Heading { id, .. }
            | Self::Text { id, .. }
            | Self::Picture { id, .. }
            | Self::Line { id, .. }
            | Self::Ornament { id, .. }
            | Self::Editor { id, .. }
            | Self::Record { id, .. }
            | Self::List { id, .. }
            | Self::Table { id, .. }
            | Self::Board { id, .. }
            | Self::Tree { id, .. }
            | Self::Canvas { id, .. } => Some(id),
        }
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Placeholder { name, .. } => name.as_deref(),
            Self::FileTree { name, .. }
            | Self::Diagnostics { name, .. }
            | Self::Search { name, .. }
            | Self::Tags { name, .. }
            | Self::Outline { name, .. }
            | Self::Links { name, .. }
            | Self::Buttons { name, .. }
            | Self::Heading { name, .. }
            | Self::Text { name, .. }
            | Self::Picture { name, .. }
            | Self::Line { name, .. }
            | Self::Ornament { name, .. }
            | Self::Editor { name, .. }
            | Self::Record { name, .. }
            | Self::List { name, .. }
            | Self::Table { name, .. }
            | Self::Board { name, .. }
            | Self::Tree { name, .. }
            | Self::Canvas { name, .. } => Some(name),
        }
    }

    pub fn raw(&self) -> &Value {
        match self {
            Self::Placeholder { raw, .. }
            | Self::FileTree { raw, .. }
            | Self::Diagnostics { raw, .. }
            | Self::Search { raw, .. }
            | Self::Tags { raw, .. }
            | Self::Outline { raw, .. }
            | Self::Links { raw, .. }
            | Self::Buttons { raw, .. }
            | Self::Heading { raw, .. }
            | Self::Text { raw, .. }
            | Self::Picture { raw, .. }
            | Self::Line { raw, .. }
            | Self::Ornament { raw, .. }
            | Self::Editor { raw, .. }
            | Self::Record { raw, .. }
            | Self::List { raw, .. }
            | Self::Table { raw, .. }
            | Self::Board { raw, .. }
            | Self::Tree { raw, .. }
            | Self::Canvas { raw, .. } => raw,
        }
    }

    /// The panel's source as the reader took it: a tree that follows focus has one even when
    /// the file omits it.
    pub(crate) fn source(&self) -> Option<&Value> {
        match self {
            Self::List { source, .. }
            | Self::Table { source, .. }
            | Self::Board { source, .. }
            | Self::Tree { source, .. } => Some(source),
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
            | Self::Search { name, .. }
            | Self::Tags { name, .. }
            | Self::Outline { name, .. }
            | Self::Links { name, .. }
            | Self::Buttons { name, .. }
            | Self::Heading { name, .. }
            | Self::Text { name, .. }
            | Self::Picture { name, .. }
            | Self::Line { name, .. }
            | Self::Ornament { name, .. }
            | Self::Editor { name, .. }
            | Self::Record { name, .. }
            | Self::List { name, .. }
            | Self::Table { name, .. }
            | Self::Board { name, .. }
            | Self::Tree { name, .. }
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
    /// The layout the folder opens in, from `.notes-app/layouts.json` (REQ-WRK-50).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default: Option<String>,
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

/// A draft edit applied to unsaved layout text. Nothing is written; the editor saves the result
/// through the revision-checked save path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutDraftEditRequest {
    pub id: String,
    pub raw_json: String,
    pub edit: LayoutEdit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct LayoutDraftEditResult {
    pub raw_json: String,
    /// False when the edit was inapplicable and the text is returned unchanged.
    pub changed: bool,
}

/// Applies one core layout edit to draft text, so Rust owns structure, panel-ID
/// materialization and reader validation for every editor action.
pub fn apply_layout_draft_edit(
    request: LayoutDraftEditRequest,
) -> Result<LayoutDraftEditResult, String> {
    let bytes = request.raw_json.as_bytes();
    let edited = apply_layout_edit(bytes, &request.id, request.edit)?;
    let changed = edited != bytes;
    let raw_json = if changed {
        String::from_utf8(edited).map_err(|_| "edited layout is not valid UTF-8".to_string())?
    } else {
        request.raw_json
    };
    Ok(LayoutDraftEditResult { raw_json, changed })
}

/// A missing file names no layout. A name of a layout that is not there opens the built-in one.
fn default_layout(root: &Path) -> Result<Option<String>, LayoutDiagnostic> {
    #[derive(Deserialize)]
    struct Named {
        default: String,
    }
    let invalid = |message: &str| LayoutDiagnostic {
        path: ".notes-app/layouts.json".into(),
        code: "layout_default_invalid".into(),
        message: message.into(),
    };
    let path = root.join(".notes-app/layouts.json");
    let found = match fs::symlink_metadata(&path) {
        Ok(found) => found,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(invalid("Could not read the default layout.")),
    };
    if !found.is_file() || found.len() > 4096 {
        return Err(invalid(
            "The default layout file is not a small regular file.",
        ));
    }
    let bytes = fs::read(&path).map_err(|_| invalid("Could not read the default layout."))?;
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    serde_json::from_slice::<Named>(bytes)
        .map(|named| Some(named.default))
        .map_err(|_| invalid("Expected {\"default\": \"<layout id>\"}."))
}

impl LayoutRegistry {
    pub fn load(root: &Path) -> Self {
        let mut registry = Self::load_files(root);
        match default_layout(root) {
            Ok(default) => registry.default = default,
            Err(diagnostic) => registry.diagnostics.push(diagnostic),
        }
        registry
    }

    fn load_files(root: &Path) -> Self {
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

/// Reads one layout file's exact bytes, with the same safety and size checks as the reader.
pub(crate) fn read_layout_bytes(root: &Path, id: &str) -> Result<Vec<u8>, String> {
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
    Ok(bytes)
}

pub fn read_layout(root: &Path, id: &str) -> Result<LayoutDocument, String> {
    let bytes = read_layout_bytes(root, id)?;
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
        LayoutEdit::SetDockHidden { dock, hidden } => {
            set_layout_dock_hidden(&mut raw, &dock, hidden)
        }
        LayoutEdit::Arrange {
            root,
            docks,
            floating,
        } => arrange_layout(&mut raw, id, &root, &docks, &floating),
        LayoutEdit::SetLook { node_path, look } => {
            set_layout_look(&mut raw, &node_path, look.as_deref())
        }
        LayoutEdit::SetStatus { status } => set_layout_status(&mut raw, status.as_ref())?,
        LayoutEdit::SetTheme { theme } => set_layout_theme(&mut raw, theme.as_deref())?,
        LayoutEdit::SetNoteBar { hidden: true } => raw
            .insert("note_bar", OrderedLayoutValue::String("hidden".into()))
            .unwrap_or(false),
        LayoutEdit::SetNoteBar { hidden: false } => raw.remove("note_bar"),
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

/// One layout-maker change to the file as it is on disk. `base_json` is the text the maker last
/// read (its hash is `expected_hash`); it lets the core tell whether the part being edited changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutMakerEditRequest {
    pub id: String,
    pub edit: LayoutEdit,
    pub expected_hash: String,
    pub base_json: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LayoutMakerEditResult {
    pub document: LayoutDocument,
    /// The file text after the change, for the maker's undo history.
    pub text: String,
    /// The file text the change was applied to.
    pub previous_text: String,
    /// False when the change altered nothing; the file was not written.
    pub changed: bool,
    /// True when the file changed on disk after the maker read it and the single change was
    /// applied again to the newer text.
    pub reapplied: bool,
}

/// A layout file's exact text and revision, which the maker keeps as the text it last read.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LayoutTextRead {
    pub text: String,
    pub hash: String,
}

/// Restores exact file text (undo and redo) when the file still has the revision the maker wrote.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutRestoreTextRequest {
    pub id: String,
    pub text: String,
    pub expected_hash: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutCopyRequest {
    pub source_id: String,
    pub new_id: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutDeleteRequest {
    pub id: String,
    pub expected_hash: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct LayoutDeleteResult {
    /// The file name the layout now has inside `.notes-app/layouts/.deleted/`.
    pub deleted_as: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutUndeleteRequest {
    pub id: String,
    pub deleted_as: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutMakerError {
    /// The file no longer reads as a layout. Nothing is written.
    Unreadable(String),
    /// The part being edited changed on disk. Nothing is written.
    Conflict(String),
    /// The reader or the edit refused the result.
    Rejected(String),
}

impl LayoutMakerError {
    pub fn message(&self) -> &str {
        match self {
            Self::Unreadable(message) | Self::Conflict(message) | Self::Rejected(message) => {
                message
            }
        }
    }
}

/// The containers an edit reads and rewrites. A change is applied again to a newer file only when
/// every one of them is still what the maker last read. Edits that move nodes across levels also
/// cover the container above.
fn layout_edit_regions(edit: &LayoutEdit) -> Vec<LayoutPath> {
    fn container(path: &[LayoutPathSegment]) -> LayoutPath {
        match path {
            [
                rest @ ..,
                LayoutPathSegment::Key(array),
                LayoutPathSegment::Index(_),
            ] if array == "children" || array == "tabs" => rest.to_vec(),
            [rest @ .., LayoutPathSegment::Key(array)]
                if array == "children" || array == "tabs" =>
            {
                rest.to_vec()
            }
            _ => path.to_vec(),
        }
    }
    let wide = |path: &[LayoutPathSegment]| container(&container(path));
    match edit {
        LayoutEdit::AddPanel { group, .. } => vec![container(group)],
        LayoutEdit::AddNode { node, .. }
        | LayoutEdit::DuplicateNode { node }
        | LayoutEdit::MoveSibling { node, .. }
        | LayoutEdit::DeleteNode { node }
        | LayoutEdit::SplitPane { node, .. } => vec![wide(node)],
        LayoutEdit::IndentNode { node } | LayoutEdit::OutdentNode { node } => vec![wide(node)],
        LayoutEdit::MoveNode {
            node, destination, ..
        } => vec![wide(node), wide(destination)],
        LayoutEdit::MergePanes { source, target } => vec![wide(source), wide(target)],
        LayoutEdit::RemovePanel { panel }
        | LayoutEdit::RenamePanel { panel, .. }
        | LayoutEdit::SetFollowFocus { panel, .. } => vec![container(panel)],
        LayoutEdit::ResizeSplit { node, .. } => vec![container(node)],
        LayoutEdit::SetLayoutName { .. }
        | LayoutEdit::SetStatus { .. }
        | LayoutEdit::SetTheme { .. }
        | LayoutEdit::SetNoteBar { .. } => Vec::new(),
        LayoutEdit::SetDockHidden { dock, .. } => vec![dock.clone()],
        // It rewrites the whole arrangement, so any other change to the file is a conflict.
        LayoutEdit::Arrange { .. } => vec![Vec::new()],
        LayoutEdit::SetLook { node_path, .. } => vec![node_path.clone()],
    }
}

/// Applies one maker edit to `current`, the file as it is now. When `current` differs from `base`
/// (the text the maker last read) the edit is applied again only if the containers it touches are
/// unchanged; a layout that no longer reads, or a touched part that changed, writes nothing.
/// The result is `current` itself when the edit alters nothing.
pub fn apply_layout_maker_edit(
    base: &[u8],
    current: &[u8],
    id: &str,
    edit: LayoutEdit,
) -> Result<(Vec<u8>, bool), LayoutMakerError> {
    let reapplied = base != current;
    if reapplied {
        if let Err(message) = parse_layout(current, id) {
            return Err(LayoutMakerError::Unreadable(format!(
                "The layout file changed and no longer reads as a layout, so nothing was written: {message}"
            )));
        }
        let conflict = || {
            LayoutMakerError::Conflict(
                "The layout file changed on disk in the part you were editing, so nothing was written. Reload the layout and try again."
                    .into(),
            )
        };
        let base_value =
            serde_json::from_slice::<OrderedLayoutValue>(base).map_err(|_| conflict())?;
        let current_value =
            serde_json::from_slice::<OrderedLayoutValue>(current).map_err(|_| conflict())?;
        for region in layout_edit_regions(&edit) {
            let before = layout_value_at_path(&base_value, &region);
            let now = layout_value_at_path(&current_value, &region);
            if before.is_none() || before != now {
                return Err(conflict());
            }
        }
    }
    let edited = apply_layout_edit(current, id, edit).map_err(LayoutMakerError::Rejected)?;
    Ok((edited, reapplied))
}

/// Checks text the maker is about to restore with the layout reader.
pub fn validate_layout_text(bytes: &[u8], id: &str) -> Result<(), String> {
    if bytes.len() as u64 > MAX_LAYOUT_BYTES {
        return Err(format!(
            "layout file exceeds the {MAX_LAYOUT_BYTES}-byte size limit"
        ));
    }
    let document = parse_layout(bytes, id)?;
    if document.read_only {
        return Err("a layout with a newer format cannot be rewritten".into());
    }
    Ok(())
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
    collect_floating_panel_ids(root, id, &mut used_ids);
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

fn collect_floating_panel_ids(root: &OrderedLayoutValue, id: &str, ids: &mut HashSet<String>) {
    if let Some(floating) = root.get("floating").and_then(OrderedLayoutValue::array) {
        for (index, piece) in floating.iter().enumerate() {
            collect_layout_panel_ids_for_id(piece, id, &format!("/floating/{index}"), ids);
        }
    }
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
    collect_floating_panel_ids(root, id, &mut ids);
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
        "editor" | "record" | "list" | "table" | "board" | "tree"
    ) {
        return false;
    }
    let default_follow_focus = match kind {
        "record" | "tree" => panel.get("target").is_none(),
        "list" | "table" | "board" => {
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

fn set_layout_dock_hidden(
    root: &mut OrderedLayoutValue,
    dock_path: &[LayoutPathSegment],
    hidden: bool,
) -> bool {
    let [LayoutPathSegment::Key(docks), LayoutPathSegment::Key(side)] = dock_path else {
        return false;
    };
    if docks != "docks" || !matches!(side.as_str(), "left" | "right" | "bottom") {
        return false;
    }
    let Some(dock) = layout_value_at_path_mut(root, dock_path) else {
        return false;
    };
    if dock.object().is_none() {
        return false;
    }
    if hidden {
        if matches!(dock.get("hidden"), Some(OrderedLayoutValue::Bool(true))) {
            return false;
        }
        dock.insert("hidden", OrderedLayoutValue::Bool(true))
            .unwrap_or(false)
    } else {
        // Absent stays absent. An explicit `false` or a malformed value is also cleared.
        dock.remove("hidden")
    }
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

/// Weights that sum to 1, fine enough that a one-pixel move on a wide screen is kept.
fn arranged_layout_weights(weights: &[f64]) -> Option<Vec<f64>> {
    const STEPS: f64 = 100_000.0;
    if weights
        .iter()
        .any(|weight| !weight.is_finite() || *weight <= 0.0)
    {
        return None;
    }
    let maximum = weights.iter().copied().fold(0.0, f64::max);
    let total = weights.iter().map(|weight| weight / maximum).sum::<f64>();
    Some(
        weights
            .iter()
            .map(|weight| ((weight / maximum / total * STEPS).round() / STEPS).max(1.0 / STEPS))
            .collect(),
    )
}

/// Writes the sizes a space keeps. A size within a pixel and a half of the file's is the file's
/// own, so rounding on screen rewrites nothing.
fn write_layout_keep(value: &mut OrderedLayoutValue, keep: LayoutKeep) -> Option<()> {
    let mut written = match value.get("keep") {
        Some(before) if before.object().is_some() => before.clone(),
        // A `keep` this version cannot read stays, unless there is a size to write.
        Some(_) if keep == LayoutKeep::default() => return Some(()),
        _ => OrderedLayoutValue::Object(Vec::new()),
    };
    for (axis, size) in [("width", keep.width), ("height", keep.height)] {
        let Some(size) = size else {
            written.remove(axis);
            continue;
        };
        if !valid_layout_keep(size) {
            return None;
        }
        let size = size.round();
        let same = matches!(
            written.get(axis),
            Some(OrderedLayoutValue::Number(number))
                if number.as_f64().is_some_and(|before| (before - size).abs() <= 1.5)
        );
        if !same {
            let _ = written.insert(axis, OrderedLayoutValue::Number(Number::from(size as u32)));
        }
    }
    if written.object().is_some_and(<[_]>::is_empty) {
        value.remove("keep");
    } else {
        value.insert("keep", written).ok()?;
    }
    Some(())
}

/// Reads the sizes a space keeps. A size it cannot use is reported and left out.
fn parse_layout_keep(
    object: &Map<String, Value>,
    path: &str,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> Option<LayoutKeep> {
    let value = object.get("keep")?;
    let mut report = |path: String| {
        diagnostics.push(LayoutDiagnostic {
            path,
            code: "layout_keep_invalid".into(),
            message: "keep must hold a width or a height from 20 to 10000 pixels; this space stretches instead."
                .into(),
        });
    };
    let Some(sizes) = value.as_object() else {
        report(format!("{path}/keep"));
        return None;
    };
    let mut read = |axis: &str| {
        let size = sizes.get(axis)?;
        let valid = size.as_f64().filter(|size| valid_layout_keep(*size));
        if valid.is_none() {
            report(format!("{path}/keep/{axis}"));
        }
        valid
    };
    let keep = LayoutKeep {
        width: read("width"),
        height: read("height"),
    };
    (keep != LayoutKeep::default()).then_some(keep)
}

/// Writes how a line is drawn on the part after it. Members this version does not know stay.
fn write_layout_line(value: &mut OrderedLayoutValue, line: Option<&LayoutLine>) -> Option<()> {
    let own = LayoutLine::default();
    let line = line.unwrap_or(&own);
    let mut written = match value.get("line") {
        Some(before) if before.object().is_some() => before.clone(),
        Some(_) if *line == own => return Some(()),
        _ => OrderedLayoutValue::Object(Vec::new()),
    };
    match line.width {
        Some(width) if !valid_line_width(width) => return None,
        Some(width) => {
            let width = (width * 10.0).round() / 10.0;
            let same = matches!(written.get("width"), Some(OrderedLayoutValue::Number(number)) if number.as_f64() == Some(width));
            if !same {
                let number = if width.fract() == 0.0 {
                    Number::from(width as u32)
                } else {
                    Number::from_f64(width)?
                };
                written
                    .insert("width", OrderedLayoutValue::Number(number))
                    .ok()?;
            }
        }
        None => {
            written.remove("width");
        }
    }
    match line.style {
        Some(style) => {
            let name = match style {
                LayoutLineStyle::Solid => "solid",
                LayoutLineStyle::Dashed => "dashed",
                LayoutLineStyle::Dotted => "dotted",
                LayoutLineStyle::Double => "double",
            };
            written
                .insert("style", OrderedLayoutValue::String(name.into()))
                .ok()?;
        }
        None => {
            written.remove("style");
        }
    }
    match &line.color {
        Some(color) if !valid_line_color(color) => return None,
        Some(color) => {
            written
                .insert("color", OrderedLayoutValue::String(color.clone()))
                .ok()?;
        }
        None => {
            written.remove("color");
        }
    }
    if written.object().is_some_and(<[_]>::is_empty) {
        value.remove("line");
    } else {
        value.insert("line", written).ok()?;
    }
    Some(())
}

fn valid_line_width(width: f64) -> bool {
    (0.0..=40.0).contains(&width)
}

fn valid_line_color(color: &str) -> bool {
    color.len() == 7
        && color.starts_with('#')
        && color[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Reads how a line is drawn. A member it cannot use is reported and left out.
fn parse_layout_line(
    object: &Map<String, Value>,
    path: &str,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> Option<LayoutLine> {
    let value = object.get("line")?;
    let mut report = |path: String| {
        diagnostics.push(LayoutDiagnostic {
            path,
            code: "layout_line_invalid".into(),
            message: "A line has a width from 0 to 40 pixels, a style (solid, dashed, dotted or double) and a color like #336699. What it cannot use is drawn as usual."
                .into(),
        });
    };
    let Some(members) = value.as_object() else {
        report(format!("{path}/line"));
        return None;
    };
    let mut line = LayoutLine::default();
    if let Some(width) = members.get("width") {
        line.width = width.as_f64().filter(|width| valid_line_width(*width));
        if line.width.is_none() {
            report(format!("{path}/line/width"));
        }
    }
    if let Some(style) = members.get("style") {
        line.style = serde_json::from_value(style.clone()).ok();
        if line.style.is_none() {
            report(format!("{path}/line/style"));
        }
    }
    if let Some(color) = members.get("color") {
        line.color = color
            .as_str()
            .filter(|color| valid_line_color(color))
            .map(str::to_owned);
        if line.color.is_none() {
            report(format!("{path}/line/color"));
        }
    }
    (line != LayoutLine::default()).then_some(line)
}

/// Reads the name of the look a space has. A name no look can have is reported and left out.
fn parse_layout_look(
    object: &Map<String, Value>,
    path: &str,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> Option<String> {
    let value = object.get("look")?;
    let look = value
        .as_str()
        .filter(|look| crate::style_maker::valid_style_tag(look));
    if look.is_none() {
        diagnostics.push(LayoutDiagnostic {
            path: format!("{path}/look"),
            code: "layout_look_invalid".into(),
            message: "look must be the name of a look: a lowercase letter, then up to 31 lowercase letters, digits and hyphens. This space has the app's own."
                .into(),
        });
    }
    look.map(str::to_owned)
}

fn set_layout_look(
    root: &mut OrderedLayoutValue,
    node_path: &[LayoutPathSegment],
    look: Option<&str>,
) -> bool {
    if look.is_some_and(|look| !crate::style_maker::valid_style_tag(look)) {
        return false;
    }
    let Some(space) = layout_value_at_path_mut(root, node_path) else {
        return false;
    };
    if layout_is_split(space)
        || space
            .get("tabs")
            .and_then(OrderedLayoutValue::array)
            .is_none()
    {
        return false;
    }
    match look {
        Some(look) => space
            .insert("look", OrderedLayoutValue::String(look.into()))
            .unwrap_or(false),
        None => space.remove("look"),
    }
}

fn valid_layout_keep(size: f64) -> bool {
    (20.0..=10_000.0).contains(&size)
}

struct LayoutArranger<'a> {
    original: &'a OrderedLayoutValue,
    id: &'a str,
    /// Every path already placed: a node or panel is moved, never copied.
    used: HashSet<String>,
    /// Where the new panels went, so they can be given IDs nothing else has.
    added: Vec<LayoutPath>,
}

impl LayoutArranger<'_> {
    fn take(&mut self, from: &[LayoutPathSegment]) -> Option<OrderedLayoutValue> {
        if !self.used.insert(layout_path_text(from)) {
            return None;
        }
        layout_value_at_path(self.original, from).cloned()
    }

    fn node(
        &mut self,
        node: &LayoutArrangement,
        path: &[LayoutPathSegment],
    ) -> Option<OrderedLayoutValue> {
        match node {
            LayoutArrangement::Split {
                from,
                direction,
                weights,
                children,
                lines,
            } => {
                if children.len() < 2
                    || weights.len() != children.len()
                    || (!lines.is_empty() && lines.len() + 1 != children.len())
                {
                    return None;
                }
                let mut value = match from {
                    Some(from) => self.take(from).filter(layout_is_split)?,
                    None => OrderedLayoutValue::Object(Vec::new()),
                };
                let direction = match direction {
                    LayoutDirection::Row => "row",
                    LayoutDirection::Column => "column",
                };
                value
                    .insert("type", OrderedLayoutValue::String(direction.into()))
                    .ok()?;
                let weights = arranged_layout_weights(weights)?;
                let before = (0..children.len())
                    .map(|index| {
                        layout_weight_fraction(
                            value.get("weights").and_then(OrderedLayoutValue::array),
                            index,
                            children.len(),
                        )
                    })
                    .collect::<Vec<_>>();
                // Shares that did not move keep the numbers the file has.
                if from.is_none() || arranged_layout_weights(&before)? != weights {
                    let weights = weights
                        .into_iter()
                        .map(|weight| Number::from_f64(weight).map(OrderedLayoutValue::Number))
                        .collect::<Option<Vec<_>>>()?;
                    value
                        .insert("weights", OrderedLayoutValue::Array(weights))
                        .ok()?;
                }
                let children_path = layout_key_path(path, "children");
                let children = children
                    .iter()
                    .enumerate()
                    .map(|(index, child)| {
                        let mut value =
                            self.node(child, &layout_index_path(&children_path, index))?;
                        let line = index.checked_sub(1).and_then(|line| lines.get(line));
                        let line = line.and_then(Option::as_ref);
                        // A node this version does not understand moves as it is.
                        let whole = matches!(child, LayoutArrangement::Unknown { .. });
                        if value.object().is_some() && (line.is_some() || !whole) {
                            write_layout_line(&mut value, line)?;
                        }
                        Some(value)
                    })
                    .collect::<Option<Vec<_>>>()?;
                value
                    .insert("children", OrderedLayoutValue::Array(children))
                    .ok()?;
                Some(value)
            }
            LayoutArrangement::Tabs { from, panels, keep } => {
                let mut value = match from {
                    Some(from) => {
                        let mut value = self.take(from).filter(|value| {
                            !layout_is_split(value)
                                && value
                                    .get("tabs")
                                    .and_then(OrderedLayoutValue::array)
                                    .is_some()
                        })?;
                        if layout_dock_side(from).is_some() {
                            value.remove("size");
                            value.remove("hidden");
                        }
                        if layout_is_floating(from) {
                            for member in FLOATING_MEMBERS {
                                value.remove(member);
                            }
                        }
                        value
                    }
                    None => OrderedLayoutValue::Object(Vec::new()),
                };
                let panels = self.panels(panels, path)?;
                value
                    .insert("tabs", OrderedLayoutValue::Array(panels))
                    .ok()?;
                write_layout_keep(&mut value, keep.unwrap_or_default())?;
                Some(value)
            }
            LayoutArrangement::Unknown { from } => self.take(from).filter(|value| {
                !layout_is_split(value)
                    && value
                        .get("tabs")
                        .and_then(OrderedLayoutValue::array)
                        .is_none()
            }),
        }
    }

    fn panels(
        &mut self,
        panels: &[LayoutArrangedPanel],
        path: &[LayoutPathSegment],
    ) -> Option<Vec<OrderedLayoutValue>> {
        let tabs_path = layout_key_path(path, "tabs");
        panels
            .iter()
            .enumerate()
            .map(|(index, panel)| {
                let panel_path = layout_index_path(&tabs_path, index);
                match panel {
                    LayoutArrangedPanel::Keep { from } => {
                        let context = layout_array_context(from)
                            .filter(|context| context.array_name == "tabs")?;
                        // A hidden dock keeps its panels, so taking one would leave two.
                        if layout_dock_side(&context.owner_path).is_some()
                            && matches!(
                                layout_value_at_path(self.original, &context.owner_path)?
                                    .get("hidden"),
                                Some(OrderedLayoutValue::Bool(true))
                            )
                        {
                            return None;
                        }
                        let mut value = self.take(from)?;
                        // Its ID came from its old place, and saved panel state is kept by ID.
                        if *from != panel_path {
                            materialize_panel_entry(&mut value, self.id, &layout_path_text(from));
                        }
                        Some(value)
                    }
                    LayoutArrangedPanel::Add { value } => {
                        self.added.push(panel_path);
                        Some(value.clone().into())
                    }
                }
            })
            .collect()
    }
}

const FLOATING_MEMBERS: [&str; 9] = [
    "x", "y", "width", "height", "anchor", "bare", "group", "locked", "hidden",
];

fn layout_is_floating(path: &[LayoutPathSegment]) -> bool {
    matches!(path, [LayoutPathSegment::Key(key), LayoutPathSegment::Index(_)] if key == "floating")
}

/// Whether the app shows this entry under `floating`. Anything else there stays as written.
fn shown_floating(value: &OrderedLayoutValue) -> bool {
    serde_json::to_value(value).is_ok_and(|value| floating_place(&value).is_some())
}

fn arrange_floating(
    original: &OrderedLayoutValue,
    edited: &mut OrderedLayoutValue,
    arranger: &mut LayoutArranger<'_>,
    pieces: &[LayoutArrangedFloating],
) -> Option<()> {
    let before = original.get("floating");
    let entries = match before {
        None => &[][..],
        Some(value) => match value.array() {
            Some(entries) => entries,
            None => return pieces.is_empty().then_some(()),
        },
    };
    let mut after = Vec::new();
    for (index, piece) in pieces.iter().enumerate() {
        let path = [
            LayoutPathSegment::Key("floating".into()),
            LayoutPathSegment::Index(index),
        ];
        let mut value = match &piece.from {
            Some(from) => arranger.take(from).filter(|value| {
                !layout_is_split(value)
                    && value
                        .get("tabs")
                        .and_then(OrderedLayoutValue::array)
                        .is_some()
            })?,
            None => OrderedLayoutValue::Object(Vec::new()),
        };
        // What only a space or a dock in the window has.
        for member in ["keep", "size", "hidden", "line"] {
            value.remove(member);
        }
        let place = piece.place;
        if !valid_floating_place(&place) {
            return None;
        }
        let panels = arranger.panels(&piece.panels, &path)?;
        value
            .insert("tabs", OrderedLayoutValue::Array(panels))
            .ok()?;
        for (member, number) in [
            ("x", place.x),
            ("y", place.y),
            ("width", place.width),
            ("height", place.height),
        ] {
            value
                .insert(member, OrderedLayoutValue::Number(number.into()))
                .ok()?;
        }
        let anchor = serde_json::to_value(place.anchor).ok()?;
        value.insert("anchor", anchor.into()).ok()?;
        for (member, on) in [
            ("bare", place.bare),
            ("locked", place.locked),
            ("hidden", place.hidden),
        ] {
            if on {
                value.insert(member, OrderedLayoutValue::Bool(true)).ok()?;
            } else {
                value.remove(member);
            }
        }
        if let Some(group) = place.group {
            value
                .insert("group", OrderedLayoutValue::Number(group.into()))
                .ok()?;
        } else {
            value.remove("group");
        }
        // Only a piece that is new takes a look from the edit; one already in the file keeps its own.
        if let Some(look) = piece.look.as_ref().filter(|_| piece.from.is_none()) {
            if !crate::style_maker::valid_style_tag(look) {
                return None;
            }
            value
                .insert("look", serde_json::Value::String(look.clone()).into())
                .ok()?;
        }
        after.push(value);
    }
    after.extend(
        entries
            .iter()
            .filter(|entry| !shown_floating(entry))
            .cloned(),
    );
    if after.is_empty() {
        if !entries.is_empty() {
            edited.remove("floating");
        }
    } else {
        edited
            .insert("floating", OrderedLayoutValue::Array(after))
            .ok()?;
    }
    Some(())
}

fn layout_dock_side(path: &[LayoutPathSegment]) -> Option<&str> {
    match path {
        [LayoutPathSegment::Key(docks), LayoutPathSegment::Key(side)] if docks == "docks" => {
            Some(side)
        }
        _ => None,
    }
}

fn arrange_layout(
    root: &mut OrderedLayoutValue,
    id: &str,
    arrangement: &LayoutArrangement,
    docks: &[LayoutArrangedDock],
    floating: &[LayoutArrangedFloating],
) -> bool {
    let original = root.clone();
    let mut arranger = LayoutArranger {
        original: &original,
        id,
        used: HashSet::new(),
        added: Vec::new(),
    };
    let Some(arranged) = arranger.node(arrangement, &[LayoutPathSegment::Key("root".into())])
    else {
        return false;
    };
    let mut edited = original.clone();
    if edited.insert("root", arranged).is_err() {
        return false;
    }

    let empty = OrderedLayoutValue::Object(Vec::new());
    let before = original.get("docks").unwrap_or(&empty);
    if before.object().is_none() && !docks.is_empty() {
        return false;
    }
    let mut after = before.clone();
    // Only a dock the app shows can be arranged; anything else under `docks` stays as written.
    let shown = |side: &str| {
        before.get(side).is_some_and(|dock| {
            dock.get("tabs")
                .and_then(OrderedLayoutValue::array)
                .is_some()
                && !matches!(dock.get("hidden"), Some(OrderedLayoutValue::Bool(true)))
        })
    };
    let mut sides = HashSet::new();
    for dock in docks {
        let side = match dock.side {
            LayoutDockSide::Left => "left",
            LayoutDockSide::Right => "right",
            LayoutDockSide::Bottom => "bottom",
            LayoutDockSide::Top => return false,
        };
        if !shown(side) || !sides.insert(side) || !valid_dock_size(dock.size) {
            return false;
        }
        let path = layout_key_path(&[LayoutPathSegment::Key("docks".into())], side);
        let (Some(mut value), Some(panels)) =
            (arranger.take(&path), arranger.panels(&dock.panels, &path))
        else {
            return false;
        };
        let _ = value.insert("tabs", OrderedLayoutValue::Array(panels));
        if write_layout_keep(&mut value, dock.keep.unwrap_or_default()).is_none()
            || write_layout_line(&mut value, dock.line.as_ref()).is_none()
        {
            return false;
        }
        let size = (dock.size * 100_000.0).round() / 100_000.0;
        let current = match value.get("size") {
            Some(OrderedLayoutValue::Number(number)) => number.as_f64().unwrap_or(0.0),
            _ => DEFAULT_DOCK_SIZE,
        };
        if (current - size).abs() > 0.000_01 {
            let Some(size) = Number::from_f64(size) else {
                return false;
            };
            let _ = value.insert("size", OrderedLayoutValue::Number(size));
        }
        let _ = after.insert(side, value);
    }
    for side in ["left", "right", "bottom"] {
        if shown(side) && !sides.contains(side) {
            after.remove(side);
        }
    }
    if after.object().is_some_and(<[_]>::is_empty) && before.object() != Some(&[]) {
        edited.remove("docks");
    } else if original.get("docks").is_some() && edited.insert("docks", after).is_err() {
        return false;
    }

    if arrange_floating(&original, &mut edited, &mut arranger, floating).is_none() {
        return false;
    }

    // A new panel must not land on an ID that a moved panel took with it.
    let added = arranger.added;
    let mut panels = Vec::new();
    for path in &added {
        let Some(slot) = layout_value_at_path_mut(&mut edited, path) else {
            return false;
        };
        panels.push(std::mem::replace(slot, OrderedLayoutValue::Null));
    }
    let mut ids = layout_panel_ids(&edited, id);
    for (path, mut panel) in added.iter().zip(panels) {
        assign_one_duplicate_panel_id(&mut panel, id, &layout_path_text(path), &mut ids);
        if let Some(slot) = layout_value_at_path_mut(&mut edited, path) {
            *slot = panel;
        }
    }
    if edited == original {
        return false;
    }
    *root = edited;
    true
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

/// Members of `status` that this version does not know are kept.
fn set_layout_status(
    root: &mut OrderedLayoutValue,
    status: Option<&LayoutStatus>,
) -> Result<bool, String> {
    let Some(status) = status else {
        return Ok(root.remove("status"));
    };
    let encode = |value: Result<Value, serde_json::Error>| {
        value
            .map(OrderedLayoutValue::from)
            .map_err(|error| format!("the status bar setting could not be encoded: {error}"))
    };
    let mut member = root
        .get("status")
        .filter(|value| value.object().is_some())
        .cloned()
        .unwrap_or_else(|| OrderedLayoutValue::Object(Vec::new()));
    let mut changed = member
        .insert("place", encode(serde_json::to_value(status.place))?)
        .unwrap_or(false);
    changed |= match &status.items {
        Some(items) => member
            .insert("items", encode(serde_json::to_value(items))?)
            .unwrap_or(false),
        None => member.remove("items"),
    };
    let inserted = root.insert("status", member).unwrap_or(false);
    Ok(changed || inserted)
}

fn set_layout_theme(root: &mut OrderedLayoutValue, theme: Option<&str>) -> Result<bool, String> {
    let Some(theme) = theme else {
        return Ok(root.remove("theme"));
    };
    if !crate::theme::valid_theme_id(theme) {
        return Err("the theme ID is invalid".into());
    }
    Ok(root
        .insert("theme", OrderedLayoutValue::String(theme.into()))
        .unwrap_or(false))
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

/// `.notes-app`, or the folder `child` inside it, created when missing and refused when
/// either is not a real directory.
pub(crate) fn ensure_app_directory(root: &Path, child: Option<&str>) -> crate::Result<PathBuf> {
    let mut directory = root.to_path_buf();
    for name in std::iter::once(".notes-app").chain(child) {
        directory.push(name);
        match fs::create_dir(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(source) => {
                return Err(crate::Error::Io {
                    path: directory,
                    source,
                });
            }
        }
        let metadata = fs::symlink_metadata(&directory).map_err(|source| crate::Error::Io {
            path: directory.clone(),
            source,
        })?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(crate::Error::UnsafePatch(format!(
                "{} must be a real directory",
                directory.display()
            )));
        }
    }
    Ok(directory)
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
    let floating = parse_floating(
        object.get("floating"),
        &id,
        predicates,
        &mut node_ids,
        &mut diagnostics,
    );
    let status = parse_status(object.get("status"), &mut diagnostics);
    let theme = parse_layout_theme(object.get("theme"), &mut diagnostics);
    let note_bar_hidden = parse_note_bar(object.get("note_bar"), &mut diagnostics);
    Ok(LayoutDocument {
        spec: LayoutSpec {
            format,
            id,
            name,
            root,
            docks,
            floating,
            status,
            theme,
            note_bar_hidden,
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
        let hidden = match object.get("hidden") {
            None => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => {
                diagnostics.push(LayoutDiagnostic {
                    path: format!("{path}/hidden"),
                    code: "layout_dock_hidden_invalid".into(),
                    message: "A dock's hidden member must be true or false; the dock is shown."
                        .into(),
                });
                false
            }
        };
        let size = match object.get("size") {
            None => DEFAULT_DOCK_SIZE,
            Some(value) => value
                .as_f64()
                .filter(|size| valid_dock_size(*size))
                .unwrap_or_else(|| {
                    diagnostics.push(LayoutDiagnostic {
                        path: format!("{path}/size"),
                        code: "layout_dock_size_invalid".into(),
                        message: "A dock's size must be a number from 0.02 to 0.9; the usual size is used."
                            .into(),
                    });
                    DEFAULT_DOCK_SIZE
                }),
        };
        let id = side_key.to_string();
        let root = LayoutNode::Tabs {
            id: format!("{layout_id}:{path}"),
            panels,
            keep: None,
            look: None,
        };
        parsed.push(LayoutDock {
            id,
            side,
            size,
            strip: LayoutDockStrip::Folded,
            hidden,
            keep: parse_layout_keep(object, &path, diagnostics),
            look: parse_layout_look(object, &path, diagnostics),
            line: parse_layout_line(object, &path, diagnostics),
            root,
        });
    }
    parsed
}

fn valid_floating_place(place: &LayoutFloatingPlace) -> bool {
    place.x <= 10_000
        && place.y <= 10_000
        && (40..=10_000).contains(&place.width)
        && (16..=10_000).contains(&place.height)
        && place
            .group
            .is_none_or(|group| (1..=10_000).contains(&group))
}

/// Where a floating piece is, when its entry says so in a way the app can use.
fn floating_place(value: &Value) -> Option<LayoutFloatingPlace> {
    let object = value.as_object()?;
    object.get("tabs")?.as_array()?;
    let number = |member: &str| u32::try_from(object.get(member)?.as_u64()?).ok();
    let anchor = match object.get("anchor") {
        None => LayoutAnchor::default(),
        Some(anchor) => LayoutAnchor::deserialize(anchor).ok()?,
    };
    let flag = |member: &str| match object.get(member) {
        None => Some(false),
        Some(value) => value.as_bool(),
    };
    let place = LayoutFloatingPlace {
        x: number("x")?,
        y: number("y")?,
        width: number("width")?,
        height: number("height")?,
        anchor,
        bare: flag("bare")?,
        locked: flag("locked")?,
        hidden: flag("hidden")?,
        group: match object.get("group") {
            None => None,
            Some(_) => Some(number("group")?),
        },
    };
    valid_floating_place(&place).then_some(place)
}

fn parse_floating(
    value: Option<&Value>,
    layout_id: &str,
    predicates: &crate::predicates::PredicateRegistry,
    node_ids: &mut HashSet<String>,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> Vec<LayoutFloating> {
    let Some(value) = value else {
        return Vec::new();
    };
    let invalid = |path: String| {
        LayoutDiagnostic {
        path,
        code: "layout_floating_invalid".into(),
        message: "A floating piece needs tabs, x and y from 0 to 10000, a width from 40 and a height from 16."
            .into(),
    }
    };
    let Some(pieces) = value.as_array() else {
        diagnostics.push(invalid("/floating".into()));
        return Vec::new();
    };
    let mut parsed = Vec::new();
    for (index, value) in pieces.iter().enumerate() {
        let path = format!("/floating/{index}");
        let (Some(place), Some(panels)) = (
            floating_place(value),
            value.get("tabs").and_then(Value::as_array),
        ) else {
            diagnostics.push(invalid(path));
            continue;
        };
        let panels = panels
            .iter()
            .enumerate()
            .map(|(tab, panel)| {
                parse_panel(
                    panel,
                    layout_id,
                    &format!("{path}/tabs/{tab}"),
                    predicates,
                    node_ids,
                    diagnostics,
                )
            })
            .collect();
        let look = value
            .as_object()
            .and_then(|object| parse_layout_look(object, &path, diagnostics));
        parsed.push(LayoutFloating {
            place,
            root: LayoutNode::Tabs {
                id: format!("{layout_id}:{path}"),
                panels,
                keep: None,
                look,
            },
        });
    }
    parsed
}

/// A dock's share of the window when its file does not say.
const DEFAULT_DOCK_SIZE: f64 = 0.2;

fn valid_dock_size(size: f64) -> bool {
    (0.02..=0.9).contains(&size)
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
        let keep = parse_layout_keep(object, path, diagnostics);
        let look = parse_layout_look(object, path, diagnostics);
        return LayoutNode::Tabs {
            id,
            panels,
            keep,
            look,
        };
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
                    let line = child
                        .as_object()
                        .filter(|_| index > 0)
                        .and_then(|child| parse_layout_line(child, &child_path, diagnostics));
                    LayoutChild { weight, line, node }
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
        "file_tree" | "diagnostics" | "search" | "tags" | "outline" | "links" => {
            if ["source", "scope", "follow_focus", "target", "view"]
                .iter()
                .any(|field| object.contains_key(*field))
            {
                return binding_invalid();
            }
            match kind {
                "file_tree" => LayoutPanelEntry::FileTree { id, name, raw },
                "diagnostics" => LayoutPanelEntry::Diagnostics { id, name, raw },
                "search" => LayoutPanelEntry::Search { id, name, raw },
                "tags" => LayoutPanelEntry::Tags { id, name, raw },
                "outline" => LayoutPanelEntry::Outline { id, name, raw },
                "links" => LayoutPanelEntry::Links { id, name, raw },
                _ => unreachable!(),
            }
        }
        "buttons" => {
            let items = match object.get("items") {
                None => Vec::new(),
                Some(Value::Array(items)) => {
                    let mut buttons = Vec::with_capacity(items.len());
                    for (index, item) in items.iter().enumerate() {
                        match read_button(item) {
                            Some(button) => buttons.push(button),
                            None => diagnostics.push(LayoutDiagnostic {
                                path: format!("{path}/items/{index}"),
                                code: "layout_button_invalid".into(),
                                message: "A button needs either a command or a layout, and its label must be text. This one is left out."
                                    .into(),
                            }),
                        }
                    }
                    buttons
                }
                Some(_) => return binding_invalid(),
            };
            LayoutPanelEntry::Buttons {
                id,
                name,
                items,
                raw,
            }
        }
        "heading" => {
            let text = match object.get("text") {
                None => String::new(),
                Some(Value::String(text)) => text.clone(),
                Some(_) => return binding_invalid(),
            };
            LayoutPanelEntry::Heading {
                id,
                name,
                text,
                raw,
            }
        }
        "text" => {
            let text = match object.get("text") {
                None => String::new(),
                Some(Value::String(text)) => text.clone(),
                Some(_) => return binding_invalid(),
            };
            LayoutPanelEntry::Text {
                id,
                name,
                text,
                raw,
            }
        }
        "picture" => {
            let image = match object.get("image") {
                None => String::new(),
                Some(Value::String(image)) => image.clone(),
                Some(_) => return binding_invalid(),
            };
            let fit = match object.get("fit").map(LayoutPictureFit::deserialize) {
                None => None,
                Some(Ok(fit)) => Some(fit),
                Some(Err(_)) => return binding_invalid(),
            };
            LayoutPanelEntry::Picture {
                id,
                name,
                image,
                fit,
                raw,
            }
        }
        "line" => LayoutPanelEntry::Line {
            line: parse_layout_line(object, path, diagnostics),
            id,
            name,
            raw,
        },
        "ornament" => {
            let Some(Ok(ornament)) = object.get("ornament").map(LayoutOrnament::deserialize) else {
                return binding_invalid();
            };
            let color = match object.get("color") {
                None => None,
                Some(Value::String(color)) if valid_line_color(color) => Some(color.clone()),
                Some(_) => return binding_invalid(),
            };
            LayoutPanelEntry::Ornament {
                id,
                name,
                ornament,
                color,
                raw,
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
                "editor" => {
                    // A place it does not know is reported, and the note keeps the usual one.
                    let properties = object.get("properties").and_then(|value| {
                        let place = NotePropertiesPlace::deserialize(value).ok();
                        if place.is_none() {
                            diagnostics.push(LayoutDiagnostic {
                                path: format!("{path}/properties"),
                                code: "layout_properties_invalid".into(),
                                message: "A note's properties can be in a card, above, below, in a strip, or hidden."
                                    .into(),
                            });
                        }
                        place
                    });
                    LayoutPanelEntry::Editor {
                        id,
                        name,
                        follow_focus,
                        target,
                        properties,
                        raw,
                    }
                }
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
        "list" | "table" | "board" | "tree" => {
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

/// The `theme` member: the ID of a file in `.notes-app/themes/`.
fn parse_layout_theme(
    value: Option<&Value>,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> Option<String> {
    let value = value?;
    let theme = value.as_str().filter(|id| crate::theme::valid_theme_id(id));
    if theme.is_none() {
        diagnostics.push(LayoutDiagnostic {
            path: "/theme".into(),
            code: "layout_theme_invalid".into(),
            message: "The theme must be the ID of a theme file.".into(),
        });
    }
    theme.map(str::to_owned)
}

/// The `note_bar` member: `"hidden"` or `"shown"`.
fn parse_note_bar(value: Option<&Value>, diagnostics: &mut Vec<LayoutDiagnostic>) -> Option<bool> {
    match value?.as_str() {
        Some("hidden") => Some(true),
        Some("shown") => None,
        _ => {
            diagnostics.push(LayoutDiagnostic {
                path: "/note_bar".into(),
                code: "layout_note_bar_invalid".into(),
                message: "The note bar setting must be \"shown\" or \"hidden\".".into(),
            });
            None
        }
    }
}

/// The `status` member. What cannot be read is reported, and that part is left to the app.
fn parse_status(
    value: Option<&Value>,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> Option<LayoutStatus> {
    let mut report = |path: String, message: &str| {
        diagnostics.push(LayoutDiagnostic {
            path,
            code: "layout_status_invalid".into(),
            message: message.into(),
        });
    };
    let Some(object) = value?.as_object() else {
        report(
            "/status".into(),
            "The status bar setting must be an object.",
        );
        return None;
    };
    let place = match object.get("place") {
        None => LayoutStatusPlace::Bottom,
        Some(value) => LayoutStatusPlace::deserialize(value).unwrap_or_else(|_| {
            report(
                "/status/place".into(),
                "The status bar's place is bottom, top or hidden. It stays at the bottom.",
            );
            LayoutStatusPlace::Bottom
        }),
    };
    let items = match object.get("items") {
        None => None,
        Some(Value::Array(values)) => {
            let mut items: Vec<LayoutStatusItem> = Vec::with_capacity(values.len());
            for (index, value) in values.iter().enumerate() {
                let item = match value {
                    Value::String(_) => LayoutStatusPart::deserialize(value)
                        .ok()
                        .map(LayoutStatusItem::Part)
                        .filter(|part| !items.contains(part)),
                    _ => read_button(value).map(LayoutStatusItem::Button),
                };
                match item {
                    Some(item) => items.push(item),
                    None => report(
                        format!("/status/items/{index}"),
                        "An item is notes, layout, arrange or position, each once, or a button with a command or a layout. This one is left out.",
                    ),
                }
            }
            Some(items)
        }
        Some(_) => {
            report(
                "/status/items".into(),
                "The status bar's items must be a list. The app's own are shown.",
            );
            None
        }
    };
    Some(LayoutStatus { place, items })
}

fn read_button(item: &Value) -> Option<LayoutButton> {
    let item = item.as_object()?;
    let text = |key: &str| match item.get(key) {
        None => Some(None),
        Some(Value::String(text)) if !text.trim().is_empty() => Some(Some(text.clone())),
        Some(_) => None,
    };
    let button = LayoutButton {
        label: text("label")?,
        command: text("command")?,
        layout: text("layout")?,
    };
    (button.command.is_some() != button.layout.is_some()).then_some(button)
}

fn panel_label(kind: &str) -> Option<&'static str> {
    match kind {
        "editor" => Some("Note"),
        "file_tree" => Some("Files"),
        "record" => Some("Properties"),
        "list" => Some("List"),
        "table" => Some("Table"),
        "board" => Some("Board"),
        "tree" => Some("Tree"),
        "diagnostics" => Some("Problems"),
        "search" => Some("Search"),
        "tags" => Some("Tags"),
        "outline" => Some("Outline"),
        "links" => Some("Links"),
        "buttons" => Some("Buttons"),
        "heading" => Some("Heading"),
        "text" => Some("Text"),
        "picture" => Some("Picture"),
        "line" => Some("Line"),
        "ornament" => Some("Ornament"),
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
