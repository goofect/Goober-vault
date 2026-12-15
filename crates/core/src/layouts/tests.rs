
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
    let schema = serde_json::from_str(include_str!("../../../../spec/schemas/layouts.schema.json"))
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
fn appendix_b_layout_tree_loads_with_required_panel_members() {
    let roadmap = include_str!("../../../../docs/implementation-roadmap.md");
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
