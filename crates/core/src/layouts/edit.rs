//! Applying one edit to a layout's text, and finding the place it names.

use std::collections::{HashMap, HashSet};

use super::arrange::{
    arrange_layout, indent_layout_node, outdent_layout_node, resize_layout_split, set_layout_hooks,
    set_layout_look, set_layout_name, set_layout_status, set_layout_theme,
};
use super::parse::parse_layout;
use super::parse_panel::panel_label;
use super::tree_edits::{
    add_layout_node, add_layout_panel, delete_layout_node, duplicate_layout_node,
    merge_layout_panes, move_layout_node, move_layout_sibling, remove_layout_panel,
    rename_layout_panel, set_layout_dock_hidden, set_layout_panel_follow_focus, split_layout_pane,
};
use super::{
    LayoutArrayContext, LayoutDiagnostic, LayoutEdit, LayoutMakerError, LayoutPath,
    LayoutPathSegment, MAX_LAYOUT_BYTES, OrderedLayoutValue,
};

/// Applies one reversible layout-tree edit and validates the complete result with the layout reader.
/// An inapplicable edit returns the original bytes unchanged.
pub fn apply_layout_edit(bytes: &[u8], id: &str, edit: LayoutEdit) -> Result<Vec<u8>, String> {
    let original = parse_layout(bytes, id)?;
    if original.read_only {
        return Err("a layout with a newer format cannot be edited".into());
    }
    let mut raw = serde_json::from_slice::<OrderedLayoutValue>(super::parse::without_bom(bytes))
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
        LayoutEdit::SetHooks { node_path, hooks } => set_layout_hooks(&mut raw, &node_path, &hooks),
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
    if super::parse::without_bom(bytes).len() < bytes.len() {
        edited.splice(0..0, *b"\xEF\xBB\xBF");
    }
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

/// The containers an edit reads and rewrites. A change is applied again to a newer file only when
/// every one of them is still what the maker last read. Edits that move nodes across levels also
/// cover the container above.
pub(super) fn layout_edit_regions(edit: &LayoutEdit) -> Vec<LayoutPath> {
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
        LayoutEdit::SetLook { node_path, .. } | LayoutEdit::SetHooks { node_path, .. } => {
            vec![node_path.clone()]
        }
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
            serde_json::from_slice::<OrderedLayoutValue>(super::parse::without_bom(base))
                .map_err(|_| conflict())?;
        let current_value =
            serde_json::from_slice::<OrderedLayoutValue>(super::parse::without_bom(current))
                .map_err(|_| conflict())?;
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

pub(super) fn layout_array_context(path: &[LayoutPathSegment]) -> Option<LayoutArrayContext> {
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

pub(super) fn layout_value_at_path<'a>(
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

pub(super) fn layout_value_at_path_mut<'a>(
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

pub(super) fn layout_key_path(path: &[LayoutPathSegment], key: &str) -> LayoutPath {
    let mut result = path.to_vec();
    result.push(LayoutPathSegment::Key(key.into()));
    result
}

pub(super) fn layout_index_path(path: &[LayoutPathSegment], index: usize) -> LayoutPath {
    let mut result = path.to_vec();
    result.push(LayoutPathSegment::Index(index));
    result
}

pub(super) fn layout_path_text(path: &[LayoutPathSegment]) -> String {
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

pub(super) fn layout_is_split(value: &OrderedLayoutValue) -> bool {
    matches!(
        value.get("type").and_then(OrderedLayoutValue::string),
        Some("row" | "column")
    )
}

pub(super) fn materialize_panels(value: &mut OrderedLayoutValue, id: &str, path: &str) {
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

pub(super) fn materialize_panel_entry(panel: &mut OrderedLayoutValue, id: &str, path: &str) {
    let Some(kind) = panel.get("kind").and_then(OrderedLayoutValue::string) else {
        return;
    };
    if panel.get("id").is_none() && panel_label(kind).is_some() {
        let panel_id = format!("{id}:{path}:{kind}");
        let _ = panel.insert("id", OrderedLayoutValue::String(panel_id));
    }
}

pub(super) fn materialize_panels_at_path(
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

pub(super) fn clear_duplicated_panel_ids(value: &mut OrderedLayoutValue) {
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

pub(super) fn collect_layout_panel_ids_for_id(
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

pub(super) fn assign_duplicate_panel_ids(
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

pub(super) fn assign_one_duplicate_panel_id(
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

pub(super) fn unique_duplicate_panel_id(base: &str, ids: &mut HashSet<String>) -> String {
    let base = format!("{base}:copy");
    let mut id = base.clone();
    let mut suffix = 2_u64;
    while !ids.insert(id.clone()) {
        id = format!("{base}:{suffix}");
        suffix += 1;
    }
    id
}

pub(super) fn aligned_layout_weights(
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

pub(super) fn insert_layout_array_value(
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

pub(super) fn remove_layout_array_value(
    root: &mut OrderedLayoutValue,
    path: &[LayoutPathSegment],
    index: usize,
) -> Option<OrderedLayoutValue> {
    let array = layout_value_at_path_mut(root, path)?.array_mut()?;
    (index < array.len()).then(|| array.remove(index))
}

pub(super) fn replace_layout_array_value(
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

pub(super) fn is_positive_layout_weight(value: &OrderedLayoutValue) -> bool {
    matches!(value, OrderedLayoutValue::Number(number) if number.as_f64().is_some_and(|weight| weight.is_finite() && weight > 0.0))
}

pub(super) fn typical_layout_weight(weights: &[OrderedLayoutValue]) -> f64 {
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

pub(super) fn layout_weight_fraction(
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
