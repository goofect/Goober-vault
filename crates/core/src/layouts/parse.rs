//! Reading a layout document and its docks, floating pieces and nodes, with diagnostics.

use std::collections::HashSet;

use serde::Deserialize;
use serde_json::{Map, Value};

use super::arrange::{parse_layout_hooks, parse_layout_keep, parse_layout_line, parse_layout_look};
use super::parse_panel::{
    node_placeholder, parse_layout_theme, parse_note_bar, parse_panel, parse_status,
};
use super::{
    CURRENT_LAYOUT_FORMAT, DEFAULT_DOCK_SIZE, LayoutAnchor, LayoutChild, LayoutDiagnostic,
    LayoutDirection, LayoutDock, LayoutDockSide, LayoutDockStrip, LayoutDocument, LayoutFloating,
    LayoutFloatingPlace, LayoutNode, LayoutSpec, MAX_LAYOUT_BYTES, MAX_LAYOUT_DEPTH,
    UniqueJsonValue,
};

/// Parses a layout while retaining its raw JSON for lossless unknown-member handling.
/// `expected_id` is the layout file name without its `.json` extension.
pub fn parse_layout(bytes: &[u8], expected_id: &str) -> Result<LayoutDocument, String> {
    parse_layout_with_predicates(
        bytes,
        expected_id,
        &crate::predicates::PredicateRegistry::default(),
    )
}

pub(super) fn parse_layout_with_predicates(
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

    let raw = serde_json::from_slice::<UniqueJsonValue>(without_bom(bytes))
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

pub(super) fn parse_docks(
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
            hooks: parse_layout_hooks(object, &path, diagnostics),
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

pub(super) fn valid_floating_place(place: &LayoutFloatingPlace) -> bool {
    place.x <= 10_000
        && place.y <= 10_000
        && (40..=10_000).contains(&place.width)
        && (16..=10_000).contains(&place.height)
        && place
            .group
            .is_none_or(|group| (1..=10_000).contains(&group))
}

/// Where a floating piece is, when its entry says so in a way the app can use.
pub(super) fn floating_place(value: &Value) -> Option<LayoutFloatingPlace> {
    let object = value.as_object()?;
    object.get("tabs")?.as_array()?;
    // `12.0` is the same place as `12`, and the plan drawn in the window reads it so.
    let number = |member: &str| {
        let value = object.get(member)?.as_f64()?;
        (value.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&value))
            .then_some(value as u32)
    };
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

pub(super) fn parse_floating(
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
        let hooks = value
            .as_object()
            .map(|object| parse_layout_hooks(object, &path, diagnostics))
            .unwrap_or_default();
        parsed.push(LayoutFloating {
            place,
            root: LayoutNode::Tabs {
                id: format!("{layout_id}:{path}"),
                panels,
                keep: None,
                look,
                hooks,
            },
        });
    }
    parsed
}

pub(super) fn valid_dock_size(size: f64) -> bool {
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

pub(super) fn validate_layout_depth(
    root: &Value,
    layout: &Map<String, Value>,
) -> Result<(), String> {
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

pub(super) fn validate_node_depth(node: &Value, depth: usize) -> Result<(), String> {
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

pub(super) fn parse_node(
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
        let hooks = parse_layout_hooks(object, path, diagnostics);
        return LayoutNode::Tabs {
            id,
            panels,
            keep,
            look,
            hooks,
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

pub(super) fn parse_weight(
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

/// A byte order mark is not part of the JSON; writers put it back.
pub(crate) fn without_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}
