//! Reading one panel entry, and the placeholder for one that cannot be shown.

use std::collections::HashSet;

use serde::Deserialize;
use serde_json::Value;

use super::arrange::{parse_layout_line, valid_line_color};
use super::forms::has_form;
use super::motion::parse_motion;
use super::{
    LayoutButton, LayoutDiagnostic, LayoutLabelValue, LayoutMenuList, LayoutNode, LayoutOrnament,
    LayoutPanelEntry, LayoutPanelTarget, LayoutPictureFit, LayoutPieceForm, LayoutStatus,
    LayoutStatusItem, LayoutStatusPart, LayoutStatusPlace, NotePropertiesPlace,
};

pub(super) fn parse_panel(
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
    let words = |key: &str| -> Option<String> {
        match object.get(key) {
            None => Some(String::new()),
            Some(Value::String(text)) => Some(text.clone()),
            Some(_) => None,
        }
    };
    let form = || -> Option<Option<LayoutPieceForm>> {
        match object.get("form") {
            None => Some(None),
            Some(form) => LayoutPieceForm::deserialize(form)
                .ok()
                .filter(|form| has_form(kind, *form))
                .map(Some),
        }
    };
    let raw = raw.clone();

    match kind {
        "file_tree" => {
            if ["source", "scope", "follow_focus", "target", "view"]
                .iter()
                .any(|field| object.contains_key(*field))
            {
                return binding_invalid();
            }
            let items = own_buttons(object.get("items"), path, "items", diagnostics);
            let menu = own_buttons(object.get("menu"), path, "menu", diagnostics);
            LayoutPanelEntry::FileTree {
                id,
                name,
                items,
                menu,
                raw,
            }
        }
        "diagnostics" | "search" | "tags" | "outline" | "links" | "relations" | "trash"
        | "path" | "surface" => {
            if ["source", "scope", "follow_focus", "target", "view"]
                .iter()
                .any(|field| object.contains_key(*field))
            {
                return binding_invalid();
            }
            let Some(form) = form() else {
                return binding_invalid();
            };
            match kind {
                "diagnostics" => LayoutPanelEntry::Diagnostics { id, name, raw },
                "search" => LayoutPanelEntry::Search {
                    id,
                    name,
                    form,
                    raw,
                },
                "tags" => LayoutPanelEntry::Tags { id, name, raw },
                "outline" => LayoutPanelEntry::Outline { id, name, raw },
                "links" => LayoutPanelEntry::Links { id, name, raw },
                "relations" => LayoutPanelEntry::Relations { id, name, raw },
                "trash" => LayoutPanelEntry::Trash { id, name, raw },
                "path" => LayoutPanelEntry::Path { id, name, raw },
                "surface" => LayoutPanelEntry::Surface { id, name, raw },
                _ => unreachable!(),
            }
        }
        "buttons" => {
            let Some(form) = form() else {
                return binding_invalid();
            };
            let items = match object.get("items") {
                None => Vec::new(),
                Some(Value::Array(items)) => read_buttons(items, path, "items", diagnostics),
                Some(_) => return binding_invalid(),
            };
            LayoutPanelEntry::Buttons {
                id,
                name,
                items,
                form,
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
                motion: parse_motion(object, path, diagnostics),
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
                motion: parse_motion(object, path, diagnostics),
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
                motion: parse_motion(object, path, diagnostics),
                raw,
            }
        }
        "line" => LayoutPanelEntry::Line {
            line: parse_layout_line(object, path, diagnostics),
            motion: parse_motion(object, path, diagnostics),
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
                motion: parse_motion(object, path, diagnostics),
                raw,
            }
        }
        "label" => {
            let (Some(text), Some(property), Some(form)) =
                (words("text"), words("property"), form())
            else {
                return binding_invalid();
            };
            let value = match object.get("value").map(LayoutLabelValue::deserialize) {
                None => None,
                Some(Ok(value)) => Some(value),
                Some(Err(_)) => return binding_invalid(),
            };
            LayoutPanelEntry::Label {
                id,
                name,
                text,
                value,
                property: Some(property.trim().to_string()).filter(|key| !key.is_empty()),
                form,
                motion: parse_motion(object, path, diagnostics),
                raw,
            }
        }
        "property" => {
            let (Some(property), Some(form)) = (words("property"), form()) else {
                return binding_invalid();
            };
            let options = match object.get("options").map(Vec::<String>::deserialize) {
                None => Vec::new(),
                Some(Ok(options)) => options,
                Some(Err(_)) => return binding_invalid(),
            };
            LayoutPanelEntry::Property {
                id,
                name,
                property: property.trim().to_string(),
                form,
                options,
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
                    let menu = own_buttons(object.get("menu"), path, "menu", diagnostics);
                    LayoutPanelEntry::Editor {
                        id,
                        name,
                        follow_focus,
                        target,
                        properties,
                        menu,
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
pub(super) fn parse_layout_theme(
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
pub(super) fn parse_note_bar(
    value: Option<&Value>,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> Option<bool> {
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
pub(super) fn parse_status(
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
                        "An item is notes, layout, arrange or position, each once, or a button with a command, a layout or a menu. This one is left out.",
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

/// Buttons or a menu that the app has its own of. A list that cannot be used must not take the
/// panel away with it, so the app's own are shown.
fn own_buttons(
    value: Option<&Value>,
    path: &str,
    member: &str,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> Option<Vec<LayoutButton>> {
    match value? {
        Value::Array(items) => Some(read_buttons(items, path, member, diagnostics)),
        _ => {
            diagnostics.push(LayoutDiagnostic {
                path: format!("{path}/{member}"),
                code: "layout_button_invalid".into(),
                message: "The buttons must be a list. The app's own are shown.".into(),
            });
            None
        }
    }
}

fn read_buttons(
    items: &[Value],
    path: &str,
    member: &str,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> Vec<LayoutButton> {
    let mut buttons = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let read = if member == "menu" {
            read_entry(item)
        } else {
            read_button(item)
        };
        match read {
            Some(button) => buttons.push(button),
            None => diagnostics.push(LayoutDiagnostic {
                path: format!("{path}/{member}/{index}"),
                code: "layout_button_invalid".into(),
                message: "A button needs one of a command, a layout and a menu, and an entry of a menu one of a command, a layout and a list. Its label and icon must be text. This one is left out."
                    .into(),
            }),
        }
    }
    buttons
}

/// One button. An entry that cannot be used makes its whole menu one that cannot.
pub(super) fn read_button(item: &Value) -> Option<LayoutButton> {
    read_either(item).filter(|button| button.list.is_none() && button.line.is_none())
}

fn read_entry(item: &Value) -> Option<LayoutButton> {
    read_either(item).filter(|entry| entry.menu.is_none())
}

fn read_either(item: &Value) -> Option<LayoutButton> {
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
        note: match item.get("note") {
            None => None,
            Some(note) => Some(note.as_str()?.trim().to_string()),
        },
        menu: match item.get("menu") {
            None => None,
            Some(Value::Array(entries)) => {
                Some(entries.iter().map(read_entry).collect::<Option<_>>()?)
            }
            Some(_) => return None,
        },
        list: match item.get("list") {
            None => None,
            Some(list) => Some(LayoutMenuList::deserialize(list).ok()?),
        },
        icon: text("icon")?,
        line: match item.get("line") {
            None => None,
            Some(line) => Some(line.as_bool()?),
        },
    };
    let does = [
        button.command.is_some(),
        button.layout.is_some(),
        button.note.is_some(),
        button.menu.is_some(),
        button.list.is_some(),
    ];
    (does.into_iter().filter(|each| *each).count() == 1).then_some(button)
}

pub(super) fn panel_label(kind: &str) -> Option<&'static str> {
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
        "relations" => Some("Relations"),
        "trash" => Some("Trash"),
        "buttons" => Some("Buttons"),
        "heading" => Some("Heading"),
        "text" => Some("Text"),
        "picture" => Some("Picture"),
        "line" => Some("Line"),
        "ornament" => Some("Ornament"),
        "label" => Some("Label"),
        "property" => Some("Property"),
        "path" => Some("Path"),
        "surface" => Some("Surface"),
        "canvas" => Some("Canvas"),
        _ => None,
    }
}

pub(super) fn valid_view_source(source: &Value) -> bool {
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

pub(super) fn source_needs_focus(source: &Value) -> bool {
    source
        .as_object()
        .is_some_and(|object| object.contains_key("focus"))
}

pub(super) fn node_placeholder(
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

pub(super) fn panel_placeholder(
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

pub(super) fn diagnostic_message(code: &str) -> String {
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
