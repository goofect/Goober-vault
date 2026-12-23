//! The edits that add, move, split, merge and remove panels and panes.

use std::collections::HashSet;

use serde_json::Number;

use super::edit::{
    aligned_layout_weights, assign_duplicate_panel_ids, assign_one_duplicate_panel_id,
    clear_duplicated_panel_ids, collect_layout_panel_ids_for_id, insert_layout_array_value,
    layout_array_context, layout_index_path, layout_is_split, layout_key_path, layout_path_text,
    layout_value_at_path, layout_value_at_path_mut, materialize_panels_at_path,
    remove_layout_array_value, typical_layout_weight,
};
use super::{
    LayoutArrayContext, LayoutDirection, LayoutPath, LayoutPathSegment, LayoutTreeNodeKind,
    OrderedLayoutValue,
};

pub(super) fn add_layout_node(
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

pub(super) fn duplicate_layout_node(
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

pub(super) fn move_layout_sibling(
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

pub(super) fn delete_layout_node(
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

pub(super) fn remove_layout_panel(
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

pub(super) fn collect_floating_panel_ids(
    root: &OrderedLayoutValue,
    id: &str,
    ids: &mut HashSet<String>,
) {
    if let Some(floating) = root.get("floating").and_then(OrderedLayoutValue::array) {
        for (index, piece) in floating.iter().enumerate() {
            collect_layout_panel_ids_for_id(piece, id, &format!("/floating/{index}"), ids);
        }
    }
}

pub(super) fn layout_panel_ids(root: &OrderedLayoutValue, id: &str) -> HashSet<String> {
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

pub(super) fn add_layout_panel(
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

pub(super) fn adjust_path_after_array_removal(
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

pub(super) fn move_layout_node(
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

pub(super) fn set_layout_value(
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

pub(super) fn split_layout_pane(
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

pub(super) fn merge_layout_panes(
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

pub(super) fn rename_layout_panel(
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

pub(super) fn set_layout_panel_follow_focus(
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

pub(super) fn set_layout_dock_hidden(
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
