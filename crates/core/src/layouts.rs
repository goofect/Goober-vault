//! Declared workspace layout files from `.notes-app/layouts/*.json`.

use std::collections::HashSet;

use crate::ordered_json::OrderedValue as OrderedLayoutValue;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

mod arrange;
mod directory;
mod edit;
mod forms;
mod motion;
mod ordered;
mod parse;
mod parse_panel;
mod registry;
mod tree_edits;

pub(crate) use directory::{ensure_app_directory, ensure_layout_directory, layout_directory};
pub use edit::{apply_layout_edit, apply_layout_maker_edit, validate_layout_text};
pub use forms::{LayoutLabelValue, LayoutOrnament, LayoutPieceForm};
pub use motion::{
    LayoutMotion, LayoutMotionChange, LayoutMotionEase, LayoutMotionMark, LayoutMotionMarkPlace,
    LayoutMotionOrder, LayoutMotionParts, LayoutMotionPath, LayoutMotionPathShape,
    LayoutMotionPlay, LayoutMotionStep, LayoutMotionSwap, LayoutMotionWhen,
};
pub(crate) use ordered::check_unique_members;
pub use parse::{parse_layout, safe_layout_id};
pub(crate) use registry::read_layout_bytes;
pub use registry::{
    apply_layout_draft_edit, copy_layout, encode_layout_for_save, layout_looks, read_layout,
};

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
    /// Gives a space or dock the names the person's own CSS selects it by, or takes them all
    /// away (REQ-WRK-64). A list the reader would not keep whole changes nothing.
    SetHooks {
        node_path: LayoutPath,
        hooks: Vec<String>,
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
    /// The side the file has it at, when this moves it to another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub from: Option<LayoutDockSide>,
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
        /// The names the person gives it, for their own CSS (REQ-WRK-64).
        #[serde(skip_serializing_if = "Vec::is_empty")]
        #[ts(optional, as = "Option<Vec<String>>")]
        hooks: Vec<String>,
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
        /// The buttons beside the folder's name. Absent means the app's own (REQ-WRK-32).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        items: Option<Vec<LayoutButton>>,
        /// The menu on the folder's name. Absent means the app's own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        menu: Option<Vec<LayoutButton>>,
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
        /// `field`: the box alone, with what it finds under it while it is used.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        form: Option<LayoutPieceForm>,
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
    Relations {
        id: String,
        name: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Trash {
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
        /// How they are drawn: `filled`, `toggle`, `switch`, `link` or `bar`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        form: Option<LayoutPieceForm>,
        #[ts(type = "unknown")]
        raw: Value,
    },
    Heading {
        id: String,
        name: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        motion: Option<LayoutMotion>,
        #[ts(type = "unknown")]
        raw: Value,
    },
    /// A few lines of plain text (REQ-WRK-44).
    Text {
        id: String,
        name: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        motion: Option<LayoutMotion>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        motion: Option<LayoutMotion>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        motion: Option<LayoutMotion>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        motion: Option<LayoutMotion>,
        #[ts(type = "unknown")]
        raw: Value,
    },
    /// A few words with something the app knows in them (REQ-WRK-73).
    Label {
        id: String,
        name: String,
        /// `{}` in it stands for the value. Without any, the value shows with its own words.
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        value: Option<LayoutLabelValue>,
        /// Which property, where the value is one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        property: Option<String>,
        /// `badge`, or plain words.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        form: Option<LayoutPieceForm>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        motion: Option<LayoutMotion>,
        #[ts(type = "unknown")]
        raw: Value,
    },
    /// One property of the open note. Empty until one is named.
    Property {
        id: String,
        name: String,
        property: String,
        /// The box of a property that no type declares: `text`, `number`, `date`, `select` or
        /// `checkbox`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        form: Option<LayoutPieceForm>,
        /// What a `select` offers.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[ts(optional, as = "Option<Vec<String>>")]
        options: Vec<String>,
        #[ts(type = "unknown")]
        raw: Value,
    },
    /// The folders the open note is in, and its name.
    Path {
        id: String,
        name: String,
        #[ts(type = "unknown")]
        raw: Value,
    },
    /// An empty card, for other pieces to stand on.
    Surface {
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        properties: Option<NotePropertiesPlace>,
        /// The menu at the end of the bar over the note. Absent means the app's own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        menu: Option<Vec<LayoutButton>>,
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

/// What a menu can list that no layout file can name ahead: it is there or not in each folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum LayoutMenuList {
    /// The saved views.
    Views,
    /// The layouts, with the built-in one.
    Layouts,
    /// What installed extensions add.
    Extensions,
}

/// One button, or one entry of a button's menu. It holds exactly one of a command ID, a layout
/// ID, a note, a menu and a list. A menu is only for a button and a list only for an entry, so menus do
/// not nest. Whether what it names exists is for the UI to say, since only it knows every command.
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
    /// A note, as a link in a note would name it. Empty until one is chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
    /// What pressing the button offers, in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub menu: Option<Vec<LayoutButton>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub list: Option<LayoutMenuList>,
    /// The name of one of the app's pictures. The UI shows the words for a name it does not know.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub icon: Option<String>,
    /// Draws a line above this entry of a menu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub line: Option<bool>,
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
            Self::Relations { .. } => "relations",
            Self::Trash { .. } => "trash",
            Self::Buttons { .. } => "buttons",
            Self::Heading { .. } => "heading",
            Self::Text { .. } => "text",
            Self::Picture { .. } => "picture",
            Self::Line { .. } => "line",
            Self::Ornament { .. } => "ornament",
            Self::Surface { .. } => "surface",
            Self::Path { .. } => "path",
            Self::Property { .. } => "property",
            Self::Label { .. } => "label",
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
            | Self::Relations { id, .. }
            | Self::Trash { id, .. }
            | Self::Buttons { id, .. }
            | Self::Heading { id, .. }
            | Self::Text { id, .. }
            | Self::Picture { id, .. }
            | Self::Line { id, .. }
            | Self::Ornament { id, .. }
            | Self::Surface { id, .. }
            | Self::Path { id, .. }
            | Self::Property { id, .. }
            | Self::Label { id, .. }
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
            | Self::Relations { name, .. }
            | Self::Trash { name, .. }
            | Self::Buttons { name, .. }
            | Self::Heading { name, .. }
            | Self::Text { name, .. }
            | Self::Picture { name, .. }
            | Self::Line { name, .. }
            | Self::Ornament { name, .. }
            | Self::Surface { name, .. }
            | Self::Path { name, .. }
            | Self::Property { name, .. }
            | Self::Label { name, .. }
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
            | Self::Relations { raw, .. }
            | Self::Trash { raw, .. }
            | Self::Buttons { raw, .. }
            | Self::Heading { raw, .. }
            | Self::Text { raw, .. }
            | Self::Picture { raw, .. }
            | Self::Line { raw, .. }
            | Self::Ornament { raw, .. }
            | Self::Surface { raw, .. }
            | Self::Path { raw, .. }
            | Self::Property { raw, .. }
            | Self::Label { raw, .. }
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
            | Self::Relations { name, .. }
            | Self::Trash { name, .. }
            | Self::Buttons { name, .. }
            | Self::Heading { name, .. }
            | Self::Text { name, .. }
            | Self::Picture { name, .. }
            | Self::Line { name, .. }
            | Self::Ornament { name, .. }
            | Self::Surface { name, .. }
            | Self::Path { name, .. }
            | Self::Property { name, .. }
            | Self::Label { name, .. }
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

struct LayoutArrayContext {
    array_path: LayoutPath,
    owner_path: LayoutPath,
    array_name: String,
    index: usize,
}

struct LayoutArranger<'a> {
    original: &'a OrderedLayoutValue,
    id: &'a str,
    /// Every path already placed: a node or panel is moved, never copied.
    used: HashSet<String>,
    /// Where the new panels went, so they can be given IDs nothing else has.
    added: Vec<LayoutPath>,
}

const FLOATING_MEMBERS: [&str; 9] = [
    "x", "y", "width", "height", "anchor", "bare", "group", "locked", "hidden",
];

/// A dock's share of the window when its file does not say.
const DEFAULT_DOCK_SIZE: f64 = 0.2;

struct UniqueJsonValue(Value);

struct UniqueValueVisitor;

#[cfg(test)]
mod tests;
