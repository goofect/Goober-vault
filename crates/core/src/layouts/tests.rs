use super::*;
use serde_json::json;
use std::fs;
use std::path::Path;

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

    assert!(validator.is_valid(&layout(json!({
        "kind": "file_tree",
        "items": [{ "command": "new-note" }]
    }))));

    for panel in [
        json!({ "kind": "file_tree", "items": "new-note" }),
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
            if id == "main:/root/tabs/0:diagnostics" && name == "Problems"
    ));
    assert!(document.diagnostics.is_empty());
}

#[test]
fn sidebar_lists_are_panel_kinds_that_need_nothing_chosen() {
    let document = parse(json!({
        "format": 2,
        "id": "main",
        "root": { "tabs": [
            { "kind": "search" }, { "kind": "tags" }, { "kind": "outline" }, { "kind": "links" }, { "kind": "relations" }, { "kind": "trash" },
            { "kind": "tags", "source": { "tag": "Alpha" } }
        ] }
    }));
    let LayoutNode::Tabs { panels, .. } = document.spec.root else {
        panic!("root should be tabs");
    };
    let kinds: Vec<_> = panels.iter().map(LayoutPanelEntry::kind).collect();
    assert_eq!(
        kinds[..6],
        ["search", "tags", "outline", "links", "relations", "trash"]
    );
    assert!(matches!(&panels[6], LayoutPanelEntry::Placeholder { .. }));
    assert_eq!(document.diagnostics.len(), 1);
}

#[test]
fn floating_pieces_are_read_and_a_bad_one_is_reported() {
    let document = parse(json!({
        "format": 2,
        "id": "main",
        "root": { "tabs": [{ "kind": "editor" }] },
        "floating": [
            { "tabs": [{ "kind": "outline" }], "x": 12, "y": 0, "width": 200, "height": 100, "anchor": "bottom-right", "bare": true },
            { "tabs": [{ "kind": "tags" }], "x": -1, "y": 0, "width": 200, "height": 100 }
        ]
    }));
    assert_eq!(document.spec.floating.len(), 1);
    assert_eq!(
        document.spec.floating[0].place,
        LayoutFloatingPlace {
            x: 12,
            y: 0,
            width: 200,
            height: 100,
            anchor: LayoutAnchor::BottomRight,
            bare: true,
            group: None,
            locked: false,
            hidden: false,
        }
    );
    assert_eq!(document.diagnostics.len(), 1);
    assert_eq!(document.diagnostics[0].code, "layout_floating_invalid");
}

#[test]
fn arranging_lifts_a_panel_over_the_window_and_puts_it_back() {
    let before = serde_json::to_vec(&json!({
        "format": 2,
        "id": "main",
        "root": { "tabs": [{ "kind": "editor" }, { "kind": "outline", "id": "mine" }] },
        "floating": [{ "tabs": [], "x": "later" }]
    }))
    .unwrap();
    let place = LayoutFloatingPlace {
        x: 10,
        y: 20,
        width: 300,
        height: 200,
        anchor: LayoutAnchor::TopRight,
        bare: false,
        group: None,
        locked: false,
        hidden: false,
    };
    let panel = |from: &str, index: usize| LayoutArrangedPanel::Keep {
        from: vec![
            LayoutPathSegment::Key(from.into()),
            LayoutPathSegment::Key("tabs".into()),
            LayoutPathSegment::Index(index),
        ],
    };
    let lifted = apply_layout_edit(
        &before,
        "main",
        LayoutEdit::Arrange {
            root: LayoutArrangement::Tabs {
                from: Some(vec![LayoutPathSegment::Key("root".into())]),
                panels: vec![panel("root", 0)],
                keep: None,
            },
            docks: Vec::new(),
            floating: vec![LayoutArrangedFloating {
                from: None,
                panels: vec![panel("root", 1)],
                place,
                look: None,
            }],
        },
    )
    .unwrap();
    let raw: Value = serde_json::from_slice(&lifted).unwrap();
    assert_eq!(raw["floating"][0]["tabs"][0]["id"], "mine");
    assert_eq!(raw["floating"][0]["anchor"], "top-right");
    // An entry the app cannot show stays as it was written.
    assert_eq!(raw["floating"][1]["x"], "later");

    // A floating panel goes into a space beside what is there.
    let joined = apply_layout_edit(
        &lifted,
        "main",
        LayoutEdit::Arrange {
            root: LayoutArrangement::Tabs {
                from: Some(vec![LayoutPathSegment::Key("root".into())]),
                panels: vec![
                    panel("root", 0),
                    LayoutArrangedPanel::Keep {
                        from: vec![
                            LayoutPathSegment::Key("floating".into()),
                            LayoutPathSegment::Index(0),
                            LayoutPathSegment::Key("tabs".into()),
                            LayoutPathSegment::Index(0),
                        ],
                    },
                ],
                keep: None,
            },
            docks: Vec::new(),
            floating: Vec::new(),
        },
    )
    .unwrap();
    let raw: Value = serde_json::from_slice(&joined).unwrap();
    assert_eq!(raw["root"]["tabs"][1]["id"], "mine");
    assert_eq!(raw["floating"].as_array().unwrap().len(), 1);

    let back = apply_layout_edit(
        &lifted,
        "main",
        LayoutEdit::Arrange {
            root: LayoutArrangement::Tabs {
                from: Some(vec![
                    LayoutPathSegment::Key("floating".into()),
                    LayoutPathSegment::Index(0),
                ]),
                panels: Vec::new(),
                keep: None,
            },
            docks: Vec::new(),
            floating: Vec::new(),
        },
    )
    .unwrap();
    let raw: Value = serde_json::from_slice(&back).unwrap();
    assert_eq!(raw["root"], json!({ "tabs": [] }));
}

#[test]
fn a_side_of_the_window_moves_to_another_side_whole() {
    let before = |right: &str| {
        format!(
            r#"{{"format":2,"id":"main","root":{{"tabs":[{{"kind":"editor"}}]}},"docks":{{"left":{{"tabs":[{{"kind":"file_tree"}}],"size":0.25,"hooks":["alpha"],"note":1}}{right}}}}}"#
        )
    };
    let moved = |text: &str| {
        apply_layout_edit(
            text.as_bytes(),
            "main",
            LayoutEdit::Arrange {
                root: LayoutArrangement::Tabs {
                    from: Some(vec![LayoutPathSegment::Key("root".into())]),
                    panels: vec![LayoutArrangedPanel::Keep {
                        from: vec![
                            LayoutPathSegment::Key("root".into()),
                            LayoutPathSegment::Key("tabs".into()),
                            LayoutPathSegment::Index(0),
                        ],
                    }],
                    keep: None,
                },
                docks: vec![LayoutArrangedDock {
                    side: LayoutDockSide::Right,
                    from: Some(LayoutDockSide::Left),
                    size: 0.3,
                    panels: vec![LayoutArrangedPanel::Keep {
                        from: vec![
                            LayoutPathSegment::Key("docks".into()),
                            LayoutPathSegment::Key("left".into()),
                            LayoutPathSegment::Key("tabs".into()),
                            LayoutPathSegment::Index(0),
                        ],
                    }],
                    keep: None,
                    line: None,
                }],
                floating: Vec::new(),
            },
        )
    };
    let raw: Value = serde_json::from_slice(&moved(&before("")).unwrap()).unwrap();
    assert!(raw["docks"].get("left").is_none());
    let right = &raw["docks"]["right"];
    assert_eq!(right["size"], 0.3);
    assert_eq!(right["hooks"], json!(["alpha"]));
    assert_eq!(right["note"], 1);
    assert_eq!(right["tabs"][0]["id"], "main:/docks/left/tabs/0:file_tree");

    // What is hidden at the other side is not written over.
    let hidden = before(r#","right":{"tabs":[],"hidden":true}"#);
    assert_eq!(moved(&hidden).unwrap(), hidden.as_bytes());
}

#[test]
fn text_pictures_lines_and_ornaments_are_read_and_a_wrong_one_is_reported() {
    let document = parse(json!({
        "format": 2,
        "id": "main",
        "root": { "tabs": [
            { "kind": "text", "text": "Alpha" },
            { "kind": "picture", "image": "alpha.png", "fit": "cover" },
            { "kind": "line", "line": { "width": 2 } },
            { "kind": "ornament", "ornament": "curl", "color": "#336699" },
            { "kind": "ornament", "ornament": "comet" }
        ] }
    }));
    let LayoutNode::Tabs { panels, .. } = &document.spec.root else {
        panic!("tabs");
    };
    assert_eq!(
        panels
            .iter()
            .map(LayoutPanelEntry::kind)
            .collect::<Vec<_>>(),
        ["text", "picture", "line", "ornament", "placeholder"]
    );
    assert_eq!(panels[2].name(), Some("Line"));
    assert_eq!(document.diagnostics.len(), 1);
}

#[test]
fn small_pieces_are_read_and_a_form_of_another_kind_is_reported() {
    let document = parse(json!({
        "format": 2,
        "id": "main",
        "root": { "tabs": [
            { "kind": "buttons", "form": "link", "items": [{ "note": "Alpha" }, { "note": "" }, { "note": "Alpha", "command": "new-note" }] },
            { "kind": "search", "form": "field" },
            { "kind": "label", "value": "notes", "text": "{} notes", "form": "badge" },
            { "kind": "property", "property": "state", "form": "select", "options": ["open", "done"] },
            { "kind": "path" },
            { "kind": "surface" },
            { "kind": "search", "form": "badge" },
            { "kind": "path", "form": "filled" },
            { "kind": "label", "value": "weather" },
            { "kind": "property", "property": "state", "options": [1] }
        ] }
    }));
    let LayoutNode::Tabs { panels, .. } = &document.spec.root else {
        panic!("tabs");
    };
    assert_eq!(
        panels
            .iter()
            .map(LayoutPanelEntry::kind)
            .collect::<Vec<_>>(),
        [
            "buttons",
            "search",
            "label",
            "property",
            "path",
            "surface",
            "placeholder",
            "placeholder",
            "placeholder",
            "placeholder"
        ]
    );
    let LayoutPanelEntry::Buttons { items, form, .. } = &panels[0] else {
        panic!("buttons");
    };
    assert_eq!(form, &Some(LayoutPieceForm::Link));
    assert_eq!(items.len(), 2);
    assert!(matches!(
        &panels[3],
        LayoutPanelEntry::Property { options, .. } if options == &["open", "done"]
    ));
    // The button that does two things, and the four that cannot be drawn.
    assert_eq!(document.diagnostics.len(), 5);
}

#[test]
fn a_piece_says_how_it_moves_and_a_motion_that_cannot_be_used_is_reported() {
    let document = parse(json!({
        "format": 2,
        "id": "main",
        "root": { "tabs": [
            { "kind": "heading", "text": "Alpha", "motion": {
                "parts": "letters", "cut": true,
                "steps": [{ "on": "show", "change": { "down": 60, "opacity": 0 }, "gap": 0.03, "ease": "spring" }],
                "mark": { "place": "under", "color": "#336699" },
                "swap": { "words": ["Bravo"], "every": 3 }
            } },
            { "kind": "ornament", "ornament": "burst", "motion": { "path": { "shape": "circle", "copies": 6 }, "steps": [{ "on": "always", "change": { "along": 100 }, "play": "loop" }] } },
            { "kind": "text", "text": "Alpha", "motion": { "steps": [{ "on": "show", "change": { "opacity": 7 } }] } },
            { "kind": "line", "motion": { "steps": [{ "on": "later", "change": {} }] } },
            { "kind": "picture", "motion": { "steps": [], "swap": { "words": [] } } },
            { "kind": "heading", "motion": { "steps": [{ "on": "show", "change": { "color": "red" } }] } },
            { "kind": "heading", "motion": { "steps": [], "path": { "shape": "row", "copies": 1000 } } }
        ] }
    }));
    let LayoutNode::Tabs { panels, .. } = &document.spec.root else {
        panic!("tabs");
    };
    let LayoutPanelEntry::Heading {
        motion: Some(motion),
        ..
    } = &panels[0]
    else {
        panic!("the heading moves");
    };
    assert_eq!(motion.steps[0].change.down, Some(60.0));
    assert!(matches!(
        &panels[1],
        LayoutPanelEntry::Ornament {
            motion: Some(_),
            ..
        }
    ));
    // The pieces show all the same, at rest.
    assert!(
        matches!(&panels[2], LayoutPanelEntry::Text { motion: None, text, .. } if text == "Alpha")
    );
    assert!(matches!(
        &panels[3],
        LayoutPanelEntry::Line { motion: None, .. }
    ));
    let found: Vec<_> = document
        .diagnostics
        .iter()
        .map(|each| (each.code.as_str(), each.path.as_str()))
        .collect();
    assert_eq!(
        found,
        [2, 3, 4, 5, 6]
            .map(|index| format!("/root/tabs/{index}/motion"))
            .iter()
            .map(|path| ("layout_motion_invalid", path.as_str()))
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_note_says_where_its_properties_go_and_an_unknown_place_is_reported() {
    let document = parse(json!({
        "format": 2,
        "id": "main",
        "root": { "tabs": [
            { "kind": "editor", "properties": "strip" },
            { "kind": "editor" },
            { "kind": "editor", "properties": "elsewhere" }
        ] }
    }));
    let LayoutNode::Tabs { panels, .. } = document.spec.root else {
        panic!("root should be tabs");
    };
    let places: Vec<_> = panels
        .iter()
        .map(|panel| match panel {
            LayoutPanelEntry::Editor { properties, .. } => *properties,
            _ => panic!("every panel should be a note"),
        })
        .collect();
    assert_eq!(places, [Some(NotePropertiesPlace::Strip), None, None]);
    assert_eq!(document.diagnostics.len(), 1);
    assert_eq!(document.diagnostics[0].code, "layout_properties_invalid");
}

#[test]
fn buttons_and_a_heading_are_panels_and_a_bad_button_is_reported() {
    let document = parse(json!({
        "format": 2,
        "id": "main",
        "root": { "tabs": [
            { "kind": "buttons", "items": [
                { "label": "Add", "command": "new-note" },
                { "layout": "alpha" },
                { "command": "new-note", "layout": "alpha" },
                { "label": "Nothing" }
            ] },
            { "kind": "heading", "text": "Alpha" },
            { "kind": "buttons" },
            { "kind": "heading", "text": 4 }
        ] }
    }));
    let LayoutNode::Tabs { panels, .. } = document.spec.root else {
        panic!("root should be tabs");
    };
    let LayoutPanelEntry::Buttons { items, .. } = &panels[0] else {
        panic!("buttons should be read");
    };
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].command.as_deref(), Some("new-note"));
    assert_eq!(items[1].layout.as_deref(), Some("alpha"));
    assert!(matches!(&panels[1], LayoutPanelEntry::Heading { text, .. } if text == "Alpha"));
    assert!(matches!(&panels[2], LayoutPanelEntry::Buttons { items, .. } if items.is_empty()));
    assert!(matches!(&panels[3], LayoutPanelEntry::Placeholder { .. }));
    let codes: Vec<_> = document
        .diagnostics
        .iter()
        .map(|each| each.code.as_str())
        .collect();
    assert_eq!(
        codes,
        [
            "layout_button_invalid",
            "layout_button_invalid",
            "layout_panel_binding_invalid"
        ]
    );
}

#[test]
fn the_buttons_beside_the_folder_name_come_from_the_layout() {
    let document = parse(json!({
        "format": 2,
        "id": "main",
        "root": { "tabs": [
            { "kind": "file_tree", "items": [{ "command": "new-note" }, { "label": "Nothing" }] },
            { "kind": "file_tree", "items": [] },
            { "kind": "file_tree", "items": "new-note" },
            { "kind": "file_tree" }
        ] }
    }));
    let LayoutNode::Tabs { panels, .. } = document.spec.root else {
        panic!("root should be tabs");
    };
    // A list that cannot be read leaves the app's own buttons, and the files stay.
    let read: Vec<_> = panels
        .iter()
        .map(|panel| match panel {
            LayoutPanelEntry::FileTree { items, .. } => items.as_ref().map(Vec::len),
            _ => panic!("every panel should be a file tree"),
        })
        .collect();
    assert_eq!(read, [Some(1), Some(0), None, None]);
    let found: Vec<_> = document
        .diagnostics
        .iter()
        .map(|each| (each.path.rsplit('/').next().unwrap(), each.code.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("1", "layout_button_invalid"),
            ("items", "layout_button_invalid")
        ]
    );
}

#[test]
fn a_button_can_open_a_menu_and_a_menu_can_hold_a_list() {
    let document = parse(json!({
        "format": 2,
        "id": "main",
        "root": { "tabs": [
            { "kind": "buttons", "items": [
                { "icon": "layout", "label": "Layout", "menu": [{ "list": "layouts" }, { "command": "zoom-in", "line": true }] },
                { "menu": [{ "menu": [] }] },
                { "list": "views" },
                { "menu": [{ "list": "recipes" }] }
            ] },
            { "kind": "editor", "menu": [{ "command": "trash" }, { "menu": [] }] },
            { "kind": "file_tree", "menu": [{ "list": "extensions" }] }
        ] }
    }));
    let LayoutNode::Tabs { panels, .. } = document.spec.root else {
        panic!("root should be tabs");
    };
    let LayoutPanelEntry::Buttons { items, .. } = &panels[0] else {
        panic!("buttons should be read");
    };
    // A button opens a menu, but a menu opens no other, and a list stands only in a menu.
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].icon.as_deref(), Some("layout"));
    let menu = items[0].menu.as_ref().unwrap();
    assert_eq!(menu[0].list, Some(LayoutMenuList::Layouts));
    assert_eq!(menu[1].line, Some(true));
    assert!(
        matches!(&panels[1], LayoutPanelEntry::Editor { menu: Some(menu), .. } if menu.len() == 1)
    );
    assert!(
        matches!(&panels[2], LayoutPanelEntry::FileTree { menu: Some(menu), .. } if menu.len() == 1)
    );
    assert_eq!(document.diagnostics.len(), 4);
}

#[test]
fn the_default_layout_of_the_app_is_a_layout_file_like_any_other() {
    let mut raw: Value = serde_json::from_str(include_str!(
        "../../../../app/src/features/workspace/defaultLayout.json"
    ))
    .unwrap();
    raw["id"] = json!("main");
    assert_eq!(parse(raw).diagnostics, []);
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
            if id == "main:/root/tabs/0:file_tree" && name == "Files"
    ));
    assert!(matches!(&panels[1], LayoutPanelEntry::Placeholder { .. }));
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
    assert!(matches!(&panels[9], LayoutPanelEntry::Placeholder { .. }));
    assert!(matches!(
        &panels[10],
        LayoutPanelEntry::Canvas { view, name, .. }
            if view == "saved" && name == "Canvas"
    ));
    // The removed conflicts and graph panels are reported, and every other panel still loads.
    assert_eq!(document.diagnostics.len(), 2);
    assert!(
        document
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code == "layout_panel_kind_unknown")
    );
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
    let copied = copy_layout(
        bytes,
        "main",
        "entry",
        Some("Alpha"),
        None,
        &Default::default(),
    )
    .unwrap();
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
    let bytes =
        br#"{"format":2,"id":"main","root":{"type":"row","children":[{"tabs":[]},{"tabs":[]}]}}"#;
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
    let edited = apply_layout_edit(&bom, "main", edit.clone()).unwrap();
    assert!(edited.starts_with(b"\xef\xbb\xbf{"));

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
    let examples = include_str!("../../../../spec/fixtures/appendix-b.md");
    let marker = "`.notes-app/layouts/workbench.json`";
    let start = examples.find(marker).expect("Appendix B layout example") + marker.len();
    let example = &examples[start..];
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

#[test]
fn draft_edit_requests_use_the_wire_form_and_return_reader_valid_text() {
    let request: LayoutDraftEditRequest = serde_json::from_value(json!({
        "id": "alpha",
        "raw_json": serde_json::to_string(&json!({
            "format": 2,
            "id": "alpha",
            "root": {"tabs": [{"kind": "editor"}]},
            "future": {"keep": true}
        }))
        .unwrap(),
        "edit": {"op": "split_pane", "node": ["root"], "direction": "row"}
    }))
    .unwrap();
    let result = apply_layout_draft_edit(request).unwrap();
    assert!(result.changed);
    let document = parse_layout(result.raw_json.as_bytes(), "alpha").unwrap();
    assert!(
        document.diagnostics.is_empty(),
        "{:?}",
        document.diagnostics
    );
    assert_eq!(document.raw["future"], json!({"keep": true}));
    // Splitting writes the existing panel's synthesized ID so its saved overrides survive (D124, D100).
    assert!(result.raw_json.contains("\"id\""));
    assert!(result.raw_json.ends_with('\n'));
}

#[test]
fn draft_edit_returns_inapplicable_edits_unchanged_and_refuses_bad_drafts() {
    let text =
        serde_json::to_string(&json!({"format": 2, "id": "alpha", "root": {"tabs": []}})).unwrap();
    let unchanged = apply_layout_draft_edit(LayoutDraftEditRequest {
        id: "alpha".into(),
        raw_json: text.clone(),
        edit: LayoutEdit::MergePanes {
            source: vec![LayoutPathSegment::Key("root".into())],
            target: vec![LayoutPathSegment::Key("root".into())],
        },
    })
    .unwrap();
    assert!(!unchanged.changed);
    assert_eq!(unchanged.raw_json, text);

    let duplicate_key = r#"{"format": 2, "id": "alpha", "root": {"tabs": []}, "id": "beta"}"#;
    assert!(
        apply_layout_draft_edit(LayoutDraftEditRequest {
            id: "alpha".into(),
            raw_json: duplicate_key.into(),
            edit: LayoutEdit::SetLayoutName {
                name: Some("Alpha".into())
            },
        })
        .is_err()
    );
    assert!(
        apply_layout_draft_edit(LayoutDraftEditRequest {
            id: "../alpha".into(),
            raw_json: text,
            edit: LayoutEdit::SetLayoutName {
                name: Some("Alpha".into())
            },
        })
        .is_err()
    );
    assert!(
        serde_json::from_value::<LayoutEdit>(json!({"op": "write_file", "path": "x"})).is_err()
    );
}

fn dock_path(side: &str) -> Vec<LayoutPathSegment> {
    vec![
        LayoutPathSegment::Key("docks".into()),
        LayoutPathSegment::Key(side.into()),
    ]
}

fn pretty_layout_with_docks() -> Vec<u8> {
    let mut raw = layout_file("main");
    raw["docks"] = json!({
        "left": { "tabs": [panel("dock-panel")], "future_dock_member": "keep" },
        "bottom": { "tabs": [panel("bottom-panel")] }
    });
    let mut bytes = serde_json::to_vec_pretty(&raw).unwrap();
    bytes.push(b'\n');
    bytes
}

#[test]
fn dock_hidden_defaults_to_false_and_reads_true() {
    let mut raw = layout_file("main");
    raw["docks"] = json!({
        "left": { "tabs": [panel("a")], "hidden": true },
        "right": { "tabs": [panel("b")], "hidden": false },
        "bottom": { "tabs": [panel("c")] }
    });
    let document = parse(raw);
    let is_hidden = |side: &str| {
        document
            .spec
            .docks
            .iter()
            .find(|dock| dock.id == side)
            .unwrap()
            .hidden
    };
    assert!(is_hidden("left"));
    assert!(!is_hidden("right"));
    assert!(!is_hidden("bottom"));
    assert!(
        document.diagnostics.is_empty(),
        "{:?}",
        document.diagnostics
    );
    // A hidden dock's panels are still read and keep their IDs.
    let left = document
        .spec
        .docks
        .iter()
        .find(|dock| dock.id == "left")
        .unwrap();
    let LayoutNode::Tabs { panels, .. } = &left.root else {
        panic!("dock root is a tab group");
    };
    assert_eq!(panels.len(), 1);
}

#[test]
fn dock_hidden_of_unknown_type_is_a_diagnostic_not_a_crash() {
    let mut raw = layout_file("main");
    raw["docks"] = json!({ "left": { "tabs": [panel("a")], "hidden": "yes" } });
    let document = parse(raw);
    assert!(!document.spec.docks[0].hidden);
    assert!(
        document
            .diagnostics
            .iter()
            .any(|item| item.code == "layout_dock_hidden_invalid"
                && item.path == "/docks/left/hidden")
    );
}

#[test]
fn hiding_then_showing_a_dock_restores_the_original_bytes() {
    let bytes = pretty_layout_with_docks();
    let hidden = apply_layout_edit(
        &bytes,
        "main",
        LayoutEdit::SetDockHidden {
            dock: dock_path("left"),
            hidden: true,
        },
    )
    .unwrap();
    let document = parse_layout(&hidden, "main").unwrap();
    assert!(
        document
            .spec
            .docks
            .iter()
            .any(|dock| dock.id == "left" && dock.hidden)
    );
    assert_eq!(document.raw["docks"]["left"]["hidden"], true);
    assert_eq!(document.raw["docks"]["left"]["future_dock_member"], "keep");
    assert!(
        document.diagnostics.is_empty(),
        "{:?}",
        document.diagnostics
    );

    let shown = apply_layout_edit(
        &hidden,
        "main",
        LayoutEdit::SetDockHidden {
            dock: dock_path("left"),
            hidden: false,
        },
    )
    .unwrap();
    assert_eq!(shown, bytes);
}

#[test]
fn dock_hidden_edits_that_change_nothing_keep_the_bytes() {
    let bytes = pretty_layout_with_docks();
    // Showing a dock that is already shown (key absent) writes nothing.
    assert_eq!(
        apply_layout_edit(
            &bytes,
            "main",
            LayoutEdit::SetDockHidden {
                dock: dock_path("left"),
                hidden: false
            }
        )
        .unwrap(),
        bytes
    );
    let hidden = apply_layout_edit(
        &bytes,
        "main",
        LayoutEdit::SetDockHidden {
            dock: dock_path("left"),
            hidden: true,
        },
    )
    .unwrap();
    assert_eq!(
        apply_layout_edit(
            &hidden,
            "main",
            LayoutEdit::SetDockHidden {
                dock: dock_path("left"),
                hidden: true
            }
        )
        .unwrap(),
        hidden
    );
    // A missing dock, the top side, and a non-dock path are not applicable.
    for path in [
        dock_path("right"),
        dock_path("top"),
        vec![LayoutPathSegment::Key("root".into())],
    ] {
        assert_eq!(
            apply_layout_edit(
                &bytes,
                "main",
                LayoutEdit::SetDockHidden {
                    dock: path,
                    hidden: true
                }
            )
            .unwrap(),
            bytes
        );
    }
}

#[test]
fn dock_hidden_edit_is_revision_checked_and_undoable() {
    let bytes = pretty_layout_with_docks();
    let edit = || LayoutEdit::SetDockHidden {
        dock: dock_path("bottom"),
        hidden: true,
    };
    // The file changed in the dock being edited: nothing is written.
    let mut raw: Value = serde_json::from_slice(&bytes).unwrap();
    raw["docks"]["bottom"]["tabs"] = json!([]);
    let changed = serde_json::to_vec_pretty(&raw).unwrap();
    assert!(matches!(
        apply_layout_maker_edit(&bytes, &changed, "main", edit()),
        Err(LayoutMakerError::Conflict(_))
    ));
    // The file changed elsewhere: the edit is applied again to the newer text.
    let mut raw: Value = serde_json::from_slice(&bytes).unwrap();
    raw["name"] = json!("Alpha");
    let mut newer = serde_json::to_vec_pretty(&raw).unwrap();
    newer.push(b'\n');
    let (edited, reapplied) = apply_layout_maker_edit(&bytes, &newer, "main", edit()).unwrap();
    assert!(reapplied);
    let document = parse_layout(&edited, "main").unwrap();
    assert_eq!(document.raw["name"], "Alpha");
    assert!(
        document
            .spec
            .docks
            .iter()
            .any(|dock| dock.id == "bottom" && dock.hidden)
    );
    // Undo is the maker's restore of the previous text: it still reads and the dock is shown.
    assert!(validate_layout_text(&newer, "main").is_ok());
    assert!(
        parse_layout(&newer, "main")
            .unwrap()
            .spec
            .docks
            .iter()
            .all(|dock| !dock.hidden)
    );
}

#[test]
fn hidden_dock_edit_serializes_as_a_layout_edit() {
    let edit: LayoutEdit = serde_json::from_value(
        json!({"op": "set_dock_hidden", "dock": ["docks", "right"], "hidden": true}),
    )
    .unwrap();
    assert_eq!(
        edit,
        LayoutEdit::SetDockHidden {
            dock: dock_path("right"),
            hidden: true
        }
    );
}

fn arrange(raw: &Value, edit: Value) -> Result<Value, String> {
    let bytes = serde_json::to_vec(raw).unwrap();
    let edit = serde_json::from_value::<LayoutEdit>(edit).unwrap();
    let edited = apply_layout_edit(&bytes, "main", edit)?;
    Ok(serde_json::from_slice(&edited).unwrap())
}

fn arranged_file() -> Value {
    json!({
        "format": 2,
        "id": "main",
        "future_file_member": "keep",
        "root": {
            "type": "row",
            "future_split_member": "keep",
            "weights": [2, 6, 2],
            "children": [
                { "tabs": [{ "kind": "file_tree" }, panel("alpha")], "future_tabs_member": "keep" },
                { "tabs": [{ "kind": "editor", "future_panel_member": "keep" }] },
                { "type": "future_node", "value": 1 }
            ]
        },
        "docks": {
            "right": { "tabs": [{ "kind": "record", "follow_focus": true }], "future_dock_member": "keep" },
            "bottom": { "tabs": [panel("bravo")], "hidden": true }
        }
    })
}

#[test]
fn arranging_moves_panels_with_their_ids_and_keeps_unknown_members() {
    // The editor's space is divided; the new space below it holds a new editor.
    let edited = arrange(
        &arranged_file(),
        json!({
            "op": "arrange",
            "root": {
                "node": "split", "from": ["root"], "direction": "row", "weights": [20, 60, 20],
                "children": [
                    { "node": "tabs", "from": ["root", "children", 0], "panels": [
                        { "panel": "keep", "from": ["root", "children", 0, "tabs", 0] },
                        { "panel": "keep", "from": ["root", "children", 0, "tabs", 1] }
                    ] },
                    { "node": "split", "from": null, "direction": "column", "weights": [3, 1], "children": [
                        { "node": "tabs", "from": ["root", "children", 1], "panels": [
                            { "panel": "keep", "from": ["root", "children", 1, "tabs", 0] }
                        ] },
                        { "node": "tabs", "from": null, "panels": [
                            { "panel": "add", "value": { "kind": "editor" } }
                        ] }
                    ] },
                    { "node": "unknown", "from": ["root", "children", 2] }
                ]
            },
            "docks": [{ "side": "right", "size": 0.25, "panels": [
                { "panel": "keep", "from": ["docks", "right", "tabs", 0] }
            ] }]
        }),
    )
    .unwrap();

    let mut expected = arranged_file();
    // Shares that did not change keep the numbers in the file, and an unmoved panel stays as it was.
    expected["root"]["children"][1] = json!({
        "type": "column",
        "weights": [0.75, 0.25],
        "children": [
            { "tabs": [{
                "kind": "editor",
                "future_panel_member": "keep",
                "id": "main:/root/children/1/tabs/0:editor"
            }] },
            { "tabs": [{ "kind": "editor" }] }
        ]
    });
    expected["docks"]["right"]["size"] = json!(0.25);
    assert_eq!(edited, expected);
}

#[test]
fn a_space_can_keep_its_size_and_an_unusable_one_is_reported() {
    let document = parse_layout(
        json!({
            "format": 2, "id": "main",
            "root": { "type": "row", "children": [
                { "tabs": [{ "kind": "editor" }], "keep": { "width": 240, "height": "tall" } },
                { "tabs": [{ "kind": "editor" }], "keep": 5 }
            ] },
            "docks": { "left": { "tabs": [{ "kind": "file_tree" }], "keep": { "width": 264.5 } } }
        })
        .to_string()
        .as_bytes(),
        "main",
    )
    .unwrap();
    let LayoutNode::Split { children, .. } = &document.spec.root else {
        panic!("expected a split");
    };
    let keeps = children
        .iter()
        .map(|child| match &child.node {
            LayoutNode::Tabs { keep, .. } => keep.map(|keep| (keep.width, keep.height)),
            _ => panic!("expected tabs"),
        })
        .collect::<Vec<_>>();
    assert_eq!(keeps, [Some((Some(240.0), None)), None]);
    assert_eq!(document.spec.docks[0].keep.unwrap().width, Some(264.5));
    let reported = document
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "layout_keep_invalid")
        .map(|diagnostic| diagnostic.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        reported,
        ["/root/children/0/keep/height", "/root/children/1/keep"]
    );
}

#[test]
fn arranging_writes_the_sizes_spaces_keep_and_leaves_the_rest_of_keep_alone() {
    let mut file = arranged_file();
    file["docks"]["right"]["keep"] = json!({ "width": 240, "later": true });
    let edit = |space: Value, dock: Value| {
        json!({
            "op": "arrange",
            "root": { "node": "tabs", "from": null, "panels": [], "keep": space },
            "docks": [{ "side": "right", "size": 0.2, "panels": [], "keep": dock }]
        })
    };
    let edited = arrange(
        &file,
        edit(json!({ "height": 180.4 }), json!({ "width": 241 })),
    )
    .unwrap();
    assert_eq!(edited["root"]["keep"], json!({ "height": 180 }));
    assert_eq!(
        edited["docks"]["right"]["keep"],
        json!({ "width": 240, "later": true })
    );
    let edited = arrange(&file, edit(Value::Null, json!({ "width": 300 }))).unwrap();
    assert!(edited["root"].get("keep").is_none());
    assert_eq!(edited["docks"]["right"]["keep"]["width"], 300);
    let edited = arrange(&file, edit(Value::Null, Value::Null)).unwrap();
    assert_eq!(edited["docks"]["right"]["keep"], json!({ "later": true }));
    let edited = arrange(&file, edit(json!({ "width": 3 }), Value::Null)).unwrap();
    assert_eq!(edited, file);
}

#[test]
fn arranging_can_turn_a_dock_into_an_ordinary_space() {
    let edited = arrange(
        &arranged_file(),
        json!({
            "op": "arrange",
            "root": { "node": "split", "from": null, "direction": "row", "weights": [0.123456, 0.876544], "children": [
                { "node": "tabs", "from": null, "panels": [] },
                { "node": "tabs", "from": ["docks", "right"], "panels": [
                    { "panel": "keep", "from": ["docks", "right", "tabs", 0] },
                    { "panel": "keep", "from": ["root", "children", 1, "tabs", 0] }
                ] }
            ] },
            "docks": []
        }),
    )
    .unwrap();
    assert_eq!(edited["root"]["weights"], json!([0.12346, 0.87654]));
    let space = &edited["root"]["children"][1];
    assert_eq!(space["future_dock_member"], "keep");
    assert_eq!(space["tabs"][0]["id"], "main:/docks/right/tabs/0:record");
    assert_eq!(
        space["tabs"][1]["id"],
        "main:/root/children/1/tabs/0:editor"
    );
    // The hidden dock is not on screen, so arranging leaves it alone.
    assert_eq!(
        edited["docks"],
        json!({ "bottom": arranged_file()["docks"]["bottom"] })
    );
}

#[test]
fn a_new_panel_never_takes_the_id_of_a_moved_one() {
    let file = json!({ "format": 2, "id": "main", "root": { "tabs": [{ "kind": "editor" }] } });
    let edited = arrange(
        &file,
        json!({
            "op": "arrange",
            "root": { "node": "tabs", "from": ["root"], "panels": [
                { "panel": "add", "value": { "kind": "editor" } },
                { "panel": "keep", "from": ["root", "tabs", 0] }
            ] },
            "docks": []
        }),
    )
    .unwrap();
    assert_eq!(edited["root"]["tabs"][1]["id"], "main:/root/tabs/0:editor");
    assert_eq!(
        edited["root"]["tabs"][0]["id"],
        "main:/root/tabs/0:editor:copy"
    );
}

#[test]
fn an_arrangement_that_copies_or_invents_a_part_changes_nothing() {
    let file = arranged_file();
    let bytes = serde_json::to_vec(&file).unwrap();
    let editor = json!({ "panel": "keep", "from": ["root", "children", 1, "tabs", 0] });
    let tabs = |panels: Value| json!({ "node": "tabs", "from": null, "panels": panels });
    let cases = [
        json!({ "root": tabs(json!([editor, editor])), "docks": [] }),
        json!({ "root": tabs(json!([{ "panel": "keep", "from": ["root", "children", 9, "tabs", 0] }])), "docks": [] }),
        json!({ "root": tabs(json!([{ "panel": "keep", "from": ["root", "children", 0] }])), "docks": [] }),
        json!({ "root": tabs(json!([{ "panel": "keep", "from": ["docks", "bottom", "tabs", 0] }])), "docks": [] }),
        json!({ "root": { "node": "unknown", "from": ["root", "children", 1] }, "docks": [] }),
        json!({ "root": tabs(json!([])), "docks": [{ "side": "left", "size": 0.2, "panels": [] }] }),
        json!({ "root": tabs(json!([])), "docks": [{ "side": "right", "size": 2.0, "panels": [] }] }),
        json!({ "root": { "node": "split", "from": null, "direction": "row", "weights": [1], "children": [tabs(json!([]))] }, "docks": [] }),
    ];
    for mut case in cases {
        case["op"] = json!("arrange");
        let edit = serde_json::from_value(case.clone()).unwrap();
        assert_eq!(
            apply_layout_edit(&bytes, "main", edit).unwrap(),
            bytes,
            "{case}"
        );
    }
}

#[test]
fn an_arrangement_of_a_file_that_changed_is_a_conflict() {
    let bytes = serde_json::to_vec(&arranged_file()).unwrap();
    let mut raw = arranged_file();
    raw["root"]["children"][1]["tabs"][0]["name"] = json!("Alpha");
    let newer = serde_json::to_vec(&raw).unwrap();
    let edit = serde_json::from_value(json!({
        "op": "arrange", "root": { "node": "tabs", "from": null, "panels": [] }, "docks": []
    }))
    .unwrap();
    assert!(matches!(
        apply_layout_maker_edit(&bytes, &newer, "main", edit),
        Err(LayoutMakerError::Conflict(_))
    ));
}

#[test]
fn a_dock_reads_its_size_and_reports_one_out_of_range() {
    let mut raw = layout_file("main");
    raw["docks"] = json!({
        "left": { "tabs": [panel("alpha")], "size": 0.3 },
        "right": { "tabs": [panel("bravo")], "size": 7 }
    });
    let document = parse(raw);
    let size = |id: &str| {
        document
            .spec
            .docks
            .iter()
            .find(|dock| dock.id == id)
            .unwrap()
            .size
    };
    assert_eq!((size("left"), size("right")), (0.3, 0.2));
    assert_eq!(document.diagnostics[0].code, "layout_dock_size_invalid");
}

#[test]
fn a_space_can_have_a_look_and_a_line_its_own_style() {
    let document = parse_layout(
        json!({
            "format": 2, "id": "main",
            "root": { "type": "row", "children": [
                { "tabs": [{ "kind": "editor" }], "look": "quiet", "line": { "width": 9 } },
                { "tabs": [{ "kind": "editor" }], "look": "Not a look", "line": { "width": 3, "style": "wavy", "color": "red" } }
            ] },
            "docks": { "left": { "tabs": [{ "kind": "file_tree" }], "look": "plain", "line": { "style": "dashed", "color": "#336699" } } }
        })
        .to_string()
        .as_bytes(),
        "main",
    )
    .unwrap();
    let LayoutNode::Split { children, .. } = &document.spec.root else {
        panic!("expected a split");
    };
    let looks = children
        .iter()
        .map(|child| match &child.node {
            LayoutNode::Tabs { look, .. } => look.as_deref(),
            _ => panic!("expected tabs"),
        })
        .collect::<Vec<_>>();
    assert_eq!(looks, [Some("quiet"), None]);
    assert_eq!(children[0].line, None, "nothing is before the first part");
    let line = children[1].line.as_ref().unwrap();
    assert_eq!(
        (line.width, line.style, &line.color),
        (Some(3.0), None, &None)
    );
    let dock = &document.spec.docks[0];
    assert_eq!(dock.look.as_deref(), Some("plain"));
    let line = dock.line.as_ref().unwrap();
    assert_eq!(line.style, Some(LayoutLineStyle::Dashed));
    assert_eq!(line.color.as_deref(), Some("#336699"));
    let reported = document
        .diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.path.as_str()))
        .filter(|(code, _)| ["layout_look_invalid", "layout_line_invalid"].contains(code))
        .collect::<Vec<_>>();
    assert_eq!(
        reported,
        [
            ("layout_look_invalid", "/root/children/1/look"),
            ("layout_line_invalid", "/root/children/1/line/style"),
            ("layout_line_invalid", "/root/children/1/line/color"),
        ]
    );
}

#[test]
fn a_look_is_given_to_a_space_and_taken_away() {
    let file = arranged_file();
    let set = |path: Value, look: Value| {
        arrange(
            &file,
            json!({ "op": "set_look", "node_path": path, "look": look }),
        )
        .unwrap()
    };
    let edited = set(json!(["root", "children", 0]), json!("quiet"));
    assert_eq!(edited["root"]["children"][0]["look"], "quiet");
    let mut back = edited.clone();
    back["root"]["children"][0]
        .as_object_mut()
        .unwrap()
        .remove("look");
    assert_eq!(back, file);
    let again = arrange(
        &edited,
        json!({ "op": "set_look", "node_path": ["root", "children", 0], "look": null }),
    )
    .unwrap();
    assert_eq!(again, file);
    assert_eq!(
        set(json!(["docks", "right"]), json!("quiet"))["docks"]["right"]["look"],
        "quiet"
    );
    for (path, look) in [
        (json!(["root"]), "quiet"),
        (json!(["root", "children", 2]), "quiet"),
        (json!(["root", "children", 9]), "quiet"),
        (json!(["root", "children", 0]), "Not a look"),
    ] {
        assert_eq!(set(path, json!(look)), file);
    }
}

#[test]
fn a_space_is_given_names_and_has_them_taken_away() {
    let file = arranged_file();
    let set = |path: Value, hooks: Value| {
        arrange(
            &file,
            json!({ "op": "set_hooks", "node_path": path, "hooks": hooks }),
        )
        .unwrap()
    };
    let edited = set(
        json!(["root", "children", 0]),
        json!(["alpha", "bravo", "alpha"]),
    );
    assert_eq!(
        edited["root"]["children"][0]["hooks"],
        json!(["alpha", "bravo"])
    );
    let again = arrange(
        &edited,
        json!({ "op": "set_hooks", "node_path": ["root", "children", 0], "hooks": [] }),
    )
    .unwrap();
    assert_eq!(again, file);
    assert_eq!(
        set(json!(["docks", "right"]), json!(["alpha"]))["docks"]["right"]["hooks"],
        json!(["alpha"])
    );
    let nine = json!(["a", "b", "c", "d", "e", "f", "g", "h", "i"]);
    for (path, hooks) in [
        (json!(["root"]), json!(["alpha"])),
        (json!(["root", "children", 2]), json!(["alpha"])),
        (json!(["root", "children", 0]), json!(["alpha", "Not one"])),
        (json!(["root", "children", 0]), nine),
    ] {
        assert_eq!(set(path, hooks), file);
    }
}

#[test]
fn arranging_writes_lines_and_leaves_looks_on_their_spaces() {
    let mut file = arranged_file();
    file["root"]["children"][0]["look"] = json!("quiet");
    file["root"]["children"][1]["line"] = json!({ "width": 2, "later": true });
    file["root"]["children"][2]["line"] = json!({ "later": true });
    let edit = |order: [usize; 2], lines: Value, dock: Value| {
        let tabs = |index: usize| {
            json!({ "node": "tabs", "from": ["root", "children", index], "panels": [
                { "panel": "keep", "from": ["root", "children", index, "tabs", 0] }
            ] })
        };
        json!({
            "op": "arrange",
            "root": {
                "node": "split", "from": ["root"], "direction": "row", "weights": [2, 6, 2], "lines": lines,
                "children": [tabs(order[0]), tabs(order[1]), { "node": "unknown", "from": ["root", "children", 2] }]
            },
            "docks": [{ "side": "right", "size": 0.2, "panels": [], "line": dock }]
        })
    };
    let dashed = json!({ "width": 1.5, "style": "dashed", "color": "#102030" });
    let edited = arrange(
        &file,
        edit([0, 1], json!([dashed, null]), json!({ "width": 0 })),
    )
    .unwrap();
    let children = &edited["root"]["children"];
    assert_eq!(children[0]["look"], "quiet");
    assert_eq!(
        children[1]["line"],
        json!({ "width": 1.5, "later": true, "style": "dashed", "color": "#102030" })
    );
    assert_eq!(children[2]["line"], json!({ "later": true }));
    assert_eq!(edited["docks"]["right"]["line"], json!({ "width": 0 }));
    // A line belongs to its place, and a look to its space.
    let edited = arrange(
        &file,
        edit([1, 0], json!([{ "width": 2 }, null]), Value::Null),
    )
    .unwrap();
    let children = &edited["root"]["children"];
    assert_eq!(children[0]["line"], json!({ "later": true }));
    assert_eq!(children[1]["line"], json!({ "width": 2 }));
    assert_eq!(children[1]["look"], "quiet");
    for lines in [
        json!([{ "width": 41 }, null]),
        json!([{ "color": "red" }, null]),
        json!([null]),
    ] {
        assert_eq!(
            arrange(&file, edit([0, 1], lines, Value::Null)).unwrap(),
            file
        );
    }
}

#[test]
fn a_group_is_kept_with_its_pieces_and_a_new_piece_takes_the_look_it_copies() {
    let before = serde_json::to_vec(&json!({
        "format": 2,
        "id": "main",
        "root": { "tabs": [{ "kind": "editor" }] },
        "floating": [
            { "tabs": [], "x": 1, "y": 1, "width": 200, "height": 100, "group": 3, "look": "loud" }
        ]
    }))
    .unwrap();
    let document = parse_layout(&before, "main").unwrap();
    assert_eq!(document.spec.floating[0].place.group, Some(3));
    let place = document.spec.floating[0].place;
    let entry = |from: Option<LayoutPath>, place: LayoutFloatingPlace, look: Option<&str>| {
        LayoutArrangedFloating {
            from,
            panels: Vec::new(),
            place,
            look: look.map(str::to_owned),
        }
    };
    let first = vec![
        LayoutPathSegment::Key("floating".into()),
        LayoutPathSegment::Index(0),
    ];
    let edited = apply_layout_edit(
        &before,
        "main",
        LayoutEdit::Arrange {
            root: LayoutArrangement::Tabs {
                from: Some(vec![LayoutPathSegment::Key("root".into())]),
                panels: vec![LayoutArrangedPanel::Keep {
                    from: vec![
                        LayoutPathSegment::Key("root".into()),
                        LayoutPathSegment::Key("tabs".into()),
                        LayoutPathSegment::Index(0),
                    ],
                }],
                keep: None,
            },
            docks: Vec::new(),
            floating: vec![
                entry(
                    Some(first),
                    LayoutFloatingPlace {
                        group: None,
                        ..place
                    },
                    Some("quiet"),
                ),
                entry(None, place, Some("loud")),
            ],
        },
    )
    .unwrap();
    let written: serde_json::Value = serde_json::from_slice(&edited).unwrap();
    // The piece that continues keeps its own look and loses its group.
    assert_eq!(written["floating"][0]["look"], "loud");
    assert!(written["floating"][0].get("group").is_none());
    assert_eq!(written["floating"][1]["group"], 3);
    assert_eq!(written["floating"][1]["look"], "loud");

    let bad = parse(json!({
        "format": 2,
        "id": "main",
        "root": { "tabs": [] },
        "floating": [{ "tabs": [], "x": 1, "y": 1, "width": 200, "height": 100, "group": 0 }]
    }));
    assert!(bad.spec.floating.is_empty());
    assert_eq!(bad.diagnostics[0].code, "layout_floating_invalid");
}

#[test]
fn a_locked_or_hidden_piece_is_written_so_and_stays_in_the_file() {
    let before = serde_json::to_vec(&json!({
        "format": 2,
        "id": "main",
        "root": { "tabs": [{ "kind": "editor" }] },
        "floating": [{ "tabs": [], "x": 0, "y": 0, "width": 200, "height": 100, "note": "mine" }]
    }))
    .unwrap();
    let place = |locked, hidden| LayoutFloatingPlace {
        x: 0,
        y: 0,
        width: 200,
        height: 100,
        anchor: LayoutAnchor::TopLeft,
        bare: false,
        group: None,
        locked,
        hidden,
    };
    let arrange = |from: &[u8], place| {
        let bytes = apply_layout_edit(
            from,
            "main",
            LayoutEdit::Arrange {
                root: LayoutArrangement::Tabs {
                    from: Some(vec![LayoutPathSegment::Key("root".into())]),
                    panels: vec![LayoutArrangedPanel::Keep {
                        from: vec![
                            LayoutPathSegment::Key("root".into()),
                            LayoutPathSegment::Key("tabs".into()),
                            LayoutPathSegment::Index(0),
                        ],
                    }],
                    keep: None,
                },
                docks: Vec::new(),
                floating: vec![LayoutArrangedFloating {
                    from: Some(vec![
                        LayoutPathSegment::Key("floating".into()),
                        LayoutPathSegment::Index(0),
                    ]),
                    panels: Vec::new(),
                    place,
                    look: None,
                }],
            },
        )
        .unwrap();
        let raw: Value = serde_json::from_slice(&bytes).unwrap();
        (bytes, raw)
    };
    let (kept, raw) = arrange(&before, place(true, true));
    assert_eq!(raw["floating"][0]["locked"], true);
    assert_eq!(raw["floating"][0]["hidden"], true);
    assert_eq!(raw["floating"][0]["note"], "mine");
    let (_, raw) = arrange(&kept, place(false, false));
    assert!(raw["floating"][0].get("locked").is_none());
    assert!(raw["floating"][0].get("hidden").is_none());
}

#[test]
fn the_status_bar_setting_is_read_and_what_cannot_be_is_reported() {
    let file = |status: Value| {
        parse(
            json!({ "format": 2, "id": "main", "root": { "tabs": [{ "kind": "editor" }] }, "status": status }),
        )
    };
    let plain =
        parse(json!({ "format": 2, "id": "main", "root": { "tabs": [{ "kind": "editor" }] } }));
    assert_eq!(plain.spec.status, None);
    let document = file(json!({ "place": "top", "items": [
        "arrange", { "command": "new-note", "label": "Add" }, "arrange", "clock", { "label": "Nothing" }, "notes"
    ] }));
    let status = document.spec.status.unwrap();
    assert_eq!(status.place, LayoutStatusPlace::Top);
    let items = status.items.unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0], LayoutStatusItem::Part(LayoutStatusPart::Arrange));
    assert!(
        matches!(&items[1], LayoutStatusItem::Button(button) if button.command.as_deref() == Some("new-note"))
    );
    assert_eq!(document.diagnostics.len(), 3);
    assert!(
        document
            .diagnostics
            .iter()
            .all(|each| each.code == "layout_status_invalid")
    );
    for (status, path) in [
        (json!("top"), "/status"),
        (json!({ "place": "left" }), "/status/place"),
        (json!({ "items": "notes" }), "/status/items"),
    ] {
        let document = file(status);
        assert_eq!(document.diagnostics[0].path, path);
    }
}

#[test]
fn the_status_bar_is_moved_and_put_back_keeping_what_this_version_does_not_know() {
    let file = arranged_file();
    let set = |file: &Value, status: Value| {
        arrange(file, json!({ "op": "set_status", "status": status })).unwrap()
    };
    let edited = set(&file, json!({ "place": "top", "items": ["notes"] }));
    assert_eq!(
        edited["status"],
        json!({ "place": "top", "items": ["notes"] })
    );
    assert_eq!(set(&edited, Value::Null), file);
    let mut known = edited.clone();
    known["status"]["later"] = json!(true);
    assert_eq!(
        set(&known, json!({ "place": "hidden" }))["status"],
        json!({ "place": "hidden", "later": true })
    );
}

#[test]
fn a_layout_names_a_theme_and_hides_the_note_bar() {
    let file = |theme: Value, note_bar: Value| {
        parse(
            json!({ "format": 2, "id": "main", "root": { "tabs": [{ "kind": "editor" }] },
            "theme": theme, "note_bar": note_bar }),
        )
    };
    let named = file(json!("quiet.one"), json!("hidden"));
    assert_eq!(named.spec.theme.as_deref(), Some("quiet.one"));
    assert_eq!(named.spec.note_bar_hidden, Some(true));
    assert!(named.diagnostics.is_empty(), "{:?}", named.diagnostics);

    let bad = file(json!("../x"), json!(true));
    assert_eq!(bad.spec.theme, None);
    assert_eq!(bad.spec.note_bar_hidden, None);
    let codes: Vec<&str> = bad.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["layout_theme_invalid", "layout_note_bar_invalid"]);

    let plain = arranged_file();
    let edit = |file: &Value, change: Value| arrange(file, change);
    let themed = edit(&plain, json!({ "op": "set_theme", "theme": "quiet" })).unwrap();
    let hidden = edit(&themed, json!({ "op": "set_note_bar", "hidden": true })).unwrap();
    assert_eq!(hidden["theme"], "quiet");
    assert_eq!(hidden["note_bar"], "hidden");
    let cleared = edit(&hidden, json!({ "op": "set_theme", "theme": null })).unwrap();
    let shown = edit(&cleared, json!({ "op": "set_note_bar", "hidden": false })).unwrap();
    assert_eq!(shown, plain);
    assert!(edit(&plain, json!({ "op": "set_theme", "theme": "a/b" })).is_err());
}

/// Four designs that share nothing but the app. Their themes are beside them in `fixtures/designs`.
#[test]
fn the_contrasting_designs_load_with_nothing_to_report() {
    for (id, text) in [
        (
            "quiet",
            include_str!("../../../../fixtures/designs/layouts/quiet.json"),
        ),
        (
            "workbench",
            include_str!("../../../../fixtures/designs/layouts/workbench.json"),
        ),
        (
            "cards",
            include_str!("../../../../fixtures/designs/layouts/cards.json"),
        ),
        (
            "poster",
            include_str!("../../../../fixtures/designs/layouts/poster.json"),
        ),
    ] {
        let document = parse_layout(text.as_bytes(), id).unwrap();
        assert_eq!(document.spec.id, id);
        assert_eq!(document.spec.theme.as_deref(), Some(id));
        assert!(
            document.diagnostics.is_empty(),
            "{id}: {:?}",
            document.diagnostics
        );
    }
}

/// A part the app cannot read is shown as a placeholder. Arranging around it has to keep saving.
#[test]
fn a_part_the_app_cannot_read_moves_as_it_is() {
    let unreadable = [
        json!({ "type": "tabs", "tabs": [{ "kind": "editor" }] }),
        json!({ "type": "row", "children": [] }),
        json!({ "type": "column", "children": "editor" }),
        json!({ "type": "row" }),
        json!({ "type": 5 }),
        json!(null),
        json!("editor"),
    ];
    for node in unreadable {
        let file = json!({
            "format": 2, "id": "main",
            "root": { "type": "row", "children": [{ "tabs": [{ "kind": "editor" }] }, node] }
        });
        let edited = arrange(
            &file,
            json!({
                "op": "arrange",
                "root": { "node": "split", "from": ["root"], "direction": "row", "weights": [1, 1], "children": [
                    { "node": "unknown", "from": ["root", "children", 1] },
                    { "node": "tabs", "from": ["root", "children", 0], "panels": [
                        { "panel": "keep", "from": ["root", "children", 0, "tabs", 0] }
                    ] }
                ] },
                "docks": []
            }),
        )
        .unwrap();
        assert_eq!(edited["root"]["children"][0], node, "{node}");
        assert_eq!(
            edited["root"]["children"][1]["tabs"][0]["kind"], "editor",
            "{node}"
        );
    }
}

/// `12.0` is a whole number, and the editor that wrote it may not be this app.
#[test]
fn a_floating_piece_written_with_decimal_points_is_the_same_piece() {
    let file = json!({
        "format": 2, "id": "main",
        "root": { "tabs": [] },
        "floating": [{ "tabs": [{ "kind": "editor" }], "x": 12.0, "y": 8.0, "width": 300.0, "height": 200.0, "group": 1.0 }]
    });
    let document = parse(file.clone());
    assert_eq!(document.diagnostics, []);
    assert_eq!(document.spec.floating.len(), 1);
    assert_eq!(document.spec.floating[0].place.x, 12);

    let moved = arrange(
        &file,
        json!({
            "op": "arrange",
            "root": { "node": "tabs", "from": ["root"], "panels": [] },
            "docks": [],
            "floating": [{
                "from": ["floating", 0],
                "panels": [{ "panel": "keep", "from": ["floating", 0, "tabs", 0] }],
                "place": { "x": 40, "y": 8, "width": 300, "height": 200, "anchor": "top-left", "bare": false, "group": 1 }
            }]
        }),
    )
    .unwrap();
    assert_eq!(moved["floating"].as_array().unwrap().len(), 1, "{moved}");
    assert_eq!(moved["floating"][0]["x"], 40);
}

/// Numbers that are not a place stay in the file, reported and not shown.
#[test]
fn a_floating_piece_with_a_fraction_or_a_huge_number_is_reported_and_kept() {
    for x in [
        json!(12.5),
        json!(-1.0),
        json!(1e18),
        json!(10_001),
        json!("12"),
    ] {
        let file = json!({
            "format": 2, "id": "main",
            "root": { "tabs": [] },
            "floating": [{ "tabs": [{ "kind": "editor" }], "x": x, "y": 0, "width": 300, "height": 200 }]
        });
        let document = parse(file.clone());
        assert_eq!(document.spec.floating.len(), 0, "{x}");
        assert_eq!(
            document.diagnostics[0].code, "layout_floating_invalid",
            "{x}"
        );
        let edited = arrange(
            &file,
            json!({ "op": "arrange", "root": { "node": "tabs", "from": null, "panels": [] }, "docks": [] }),
        )
        .unwrap();
        assert_eq!(edited["floating"], file["floating"], "{x}");
    }
}

#[test]
fn a_space_a_dock_and_a_floating_piece_carry_the_names_a_person_gives_them() {
    let document = parse_layout(
        br#"{
            "format": 2, "id": "main",
            "root": { "type": "row", "children": [
                { "tabs": [{ "kind": "editor" }], "hooks": ["alpha", "bravo-2", "alpha"] },
                { "tabs": [{ "kind": "outline" }], "hooks": ["Upper", "charlie"] },
                { "tabs": [{ "kind": "tags" }], "hooks": "delta" }
            ] },
            "docks": { "left": { "tabs": [{ "kind": "file_tree" }], "hooks": ["echo"] } },
            "floating": [{ "tabs": [{ "kind": "links" }], "x": 0, "y": 0, "width": 200, "height": 200, "hooks": ["foxtrot"] }]
        }"#,
        "main",
    )
    .unwrap();
    let hooks_of = |node: &LayoutNode| match node {
        LayoutNode::Tabs { hooks, .. } => hooks.clone(),
        _ => panic!("expected tabs"),
    };
    let LayoutNode::Split { children, .. } = &document.spec.root else {
        panic!("expected a split");
    };
    assert_eq!(hooks_of(&children[0].node), ["alpha", "bravo-2"]);
    assert_eq!(hooks_of(&children[1].node), ["charlie"]);
    assert!(hooks_of(&children[2].node).is_empty());
    assert_eq!(hooks_of(&document.spec.docks[0].root), ["echo"]);
    assert_eq!(hooks_of(&document.spec.floating[0].root), ["foxtrot"]);
    let reported = document
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "layout_hooks_invalid")
        .map(|diagnostic| diagnostic.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        reported,
        ["/root/children/1/hooks", "/root/children/2/hooks"]
    );
}
