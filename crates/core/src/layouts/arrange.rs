//! The edits Arrange makes: sizes, lines, looks, docks and floating pieces.

use std::collections::HashSet;

use serde_json::{Map, Number, Value};

use super::edit::{
    aligned_layout_weights, assign_one_duplicate_panel_id, insert_layout_array_value,
    is_positive_layout_weight, layout_array_context, layout_index_path, layout_is_split,
    layout_key_path, layout_path_text, layout_value_at_path, layout_value_at_path_mut,
    layout_weight_fraction, materialize_panel_entry, materialize_panels_at_path,
    remove_layout_array_value, replace_layout_array_value, typical_layout_weight,
};
use super::parse::{floating_place, valid_dock_size, valid_floating_place};
use super::tree_edits::layout_panel_ids;
use super::{
    DEFAULT_DOCK_SIZE, FLOATING_MEMBERS, LayoutArrangedDock, LayoutArrangedFloating,
    LayoutArrangedPanel, LayoutArrangement, LayoutArranger, LayoutArrayContext, LayoutDiagnostic,
    LayoutDirection, LayoutDockSide, LayoutKeep, LayoutLine, LayoutLineStyle, LayoutPathSegment,
    LayoutStatus, OrderedLayoutValue,
};

const MAX_HOOKS: usize = 8;

pub(super) fn normalized_layout_weights(
    weights: &[f64],
    children: usize,
) -> Option<Vec<OrderedLayoutValue>> {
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
pub(super) fn arranged_layout_weights(weights: &[f64]) -> Option<Vec<f64>> {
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
pub(super) fn write_layout_keep(value: &mut OrderedLayoutValue, keep: LayoutKeep) -> Option<()> {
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
pub(super) fn parse_layout_keep(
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
pub(super) fn write_layout_line(
    value: &mut OrderedLayoutValue,
    line: Option<&LayoutLine>,
) -> Option<()> {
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

pub(super) fn valid_line_width(width: f64) -> bool {
    (0.0..=40.0).contains(&width)
}

pub(super) fn valid_line_color(color: &str) -> bool {
    color.len() == 7
        && color.starts_with('#')
        && color[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Reads how a line is drawn. A member it cannot use is reported and left out.
pub(super) fn parse_layout_line(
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
pub(super) fn parse_layout_look(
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

/// Reads the names a person's own CSS finds a space by. A name it cannot use is reported and
/// left out.
pub(super) fn parse_layout_hooks(
    object: &Map<String, Value>,
    path: &str,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> Vec<String> {
    let Some(value) = object.get("hooks") else {
        return Vec::new();
    };
    let mut hooks: Vec<String> = Vec::new();
    let mut unusable = !value.is_array();
    for entry in value.as_array().into_iter().flatten() {
        match entry
            .as_str()
            .filter(|name| crate::style_maker::valid_style_tag(name))
        {
            Some(name) if hooks.iter().any(|held| held == name) => {}
            Some(name) if hooks.len() < MAX_HOOKS => hooks.push(name.to_owned()),
            _ => unusable = true,
        }
    }
    if unusable {
        diagnostics.push(LayoutDiagnostic {
            path: format!("{path}/hooks"),
            code: "layout_hooks_invalid".into(),
            message: "hooks must list up to 8 names, each a lowercase letter, then up to 31 lowercase letters, digits and hyphens. What it cannot use is left out."
                .into(),
        });
    }
    hooks
}

pub(super) fn set_layout_look(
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

pub(super) fn set_layout_hooks(
    root: &mut OrderedLayoutValue,
    node_path: &[LayoutPathSegment],
    hooks: &[String],
) -> bool {
    let mut names: Vec<&str> = Vec::new();
    for name in hooks {
        if !crate::style_maker::valid_style_tag(name) {
            return false;
        }
        if !names.contains(&name.as_str()) {
            names.push(name);
        }
    }
    if names.len() > MAX_HOOKS {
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
    if names.is_empty() {
        return space.remove("hooks");
    }
    let names = names
        .into_iter()
        .map(|name| OrderedLayoutValue::String(name.into()))
        .collect();
    space
        .insert("hooks", OrderedLayoutValue::Array(names))
        .unwrap_or(false)
}

pub(super) fn valid_layout_keep(size: f64) -> bool {
    (20.0..=10_000.0).contains(&size)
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
            LayoutArrangement::Unknown { from } => self.take(from).filter(reads_as_placeholder),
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

/// Whether the reader shows this node as a placeholder: the same cases as `parse_node`.
fn reads_as_placeholder(value: &OrderedLayoutValue) -> bool {
    match value.get("type").and_then(OrderedLayoutValue::string) {
        None => value
            .get("tabs")
            .and_then(OrderedLayoutValue::array)
            .is_none(),
        Some("row" | "column") => value
            .get("children")
            .and_then(OrderedLayoutValue::array)
            .is_none_or(<[_]>::is_empty),
        Some(_) => true,
    }
}

pub(super) fn layout_is_floating(path: &[LayoutPathSegment]) -> bool {
    matches!(path, [LayoutPathSegment::Key(key), LayoutPathSegment::Index(_)] if key == "floating")
}

/// Whether the app shows this entry under `floating`. Anything else there stays as written.
pub(super) fn shown_floating(value: &OrderedLayoutValue) -> bool {
    serde_json::to_value(value).is_ok_and(|value| floating_place(&value).is_some())
}

pub(super) fn arrange_floating(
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

pub(super) fn layout_dock_side(path: &[LayoutPathSegment]) -> Option<&str> {
    match path {
        [LayoutPathSegment::Key(docks), LayoutPathSegment::Key(side)] if docks == "docks" => {
            Some(side)
        }
        _ => None,
    }
}

pub(super) fn arrange_layout(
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
        let name = |side: LayoutDockSide| match side {
            LayoutDockSide::Left => Some("left"),
            LayoutDockSide::Right => Some("right"),
            LayoutDockSide::Bottom => Some("bottom"),
            LayoutDockSide::Top => None,
        };
        let (Some(side), Some(from)) = (name(dock.side), name(dock.from.unwrap_or(dock.side)))
        else {
            return false;
        };
        // A side that holds something hidden or not understood keeps it, so nothing moves there.
        let free = side == from || shown(side) || before.get(side).is_none();
        if !free || !shown(from) || !sides.insert(side) || !valid_dock_size(dock.size) {
            return false;
        }
        let path = layout_key_path(&[LayoutPathSegment::Key("docks".into())], side);
        let taken = layout_key_path(&[LayoutPathSegment::Key("docks".into())], from);
        let (Some(mut value), Some(panels)) =
            (arranger.take(&taken), arranger.panels(&dock.panels, &path))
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

pub(super) fn resize_layout_split(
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
pub(super) fn set_layout_status(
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

pub(super) fn set_layout_theme(
    root: &mut OrderedLayoutValue,
    theme: Option<&str>,
) -> Result<bool, String> {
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

pub(super) fn set_layout_name(root: &mut OrderedLayoutValue, name: Option<&str>) -> bool {
    match name {
        Some(name) => root
            .insert("name", OrderedLayoutValue::String(name.into()))
            .unwrap_or(false),
        None => root.remove("name"),
    }
}

pub(super) fn indent_layout_node(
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

pub(super) fn outdent_layout_node(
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
