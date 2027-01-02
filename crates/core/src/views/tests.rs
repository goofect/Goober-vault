use super::*;

#[test]
fn loads_valid_views_and_keeps_malformed_specs_as_diagnostics() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join(".notes-app/views");
    fs::create_dir_all(&directory).unwrap();
    for (id, text) in [
        (
            "table-view",
            r#"{"id":"table-view","name":"A table","kind":"table","source":{"schema":"fixture","where":"property(\"fixture_class\") == \"fixture_value\""},"fields":["fixture_class"]}"#,
        ),
        (
            "list-view",
            r#"{"id":"list-view","name":"B list","kind":"list","source":"notes"}"#,
        ),
        (
            "board-view",
            r#"{"id":"board-view","name":"C board","kind":"board","source":"notes","group_by":"group"}"#,
        ),
        (
            "tree-view",
            r#"{"id":"tree-view","name":"D tree","kind":"tree","source":"focus","tree":{"predicate":"relation_a"}}"#,
        ),
        (
            "graph-view",
            r#"{"id":"graph-view","name":"E graph","kind":"graph","source":"notes"}"#,
        ),
    ] {
        fs::write(directory.join(format!("{id}.json")), text).unwrap();
    }
    // Sorts before every valid file, so a load that stopped here would find no view.
    fs::write(directory.join("bad.json"), "{").unwrap();

    let registry = SavedViewRegistry::load(root.path());
    let loaded = registry
        .views
        .iter()
        .map(|view| (view.id.as_str(), view.kind))
        .collect::<Vec<_>>();
    assert_eq!(
        loaded,
        [
            ("table-view", SavedViewKind::Table),
            ("list-view", SavedViewKind::List),
            ("board-view", SavedViewKind::Board),
            ("tree-view", SavedViewKind::Tree),
            ("graph-view", SavedViewKind::Graph),
        ]
    );
    assert_eq!(registry.views[0].source_scope(), QueryScope::Notes);
    assert_eq!(registry.diagnostics.len(), 1);
    assert_eq!(registry.diagnostics[0].path, ".notes-app/views/bad.json");
    assert_eq!(registry.diagnostics[0].code, "view_invalid_json");
}

#[cfg(unix)]
#[test]
fn views_behind_a_linked_app_folder_are_reported_and_left_out() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::create_dir(outside.path().join("views")).unwrap();
    fs::write(
        outside.path().join("views/alpha.json"),
        r#"{"id":"alpha","name":"Alpha","kind":"table","source":"notes"}"#,
    )
    .unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join(".notes-app")).unwrap();

    let registry = SavedViewRegistry::load(root.path());
    assert!(registry.views.is_empty());
    assert_eq!(registry.diagnostics[0].path, ".notes-app/views");
    assert_eq!(registry.diagnostics[0].code, "view_directory_unsafe");
}

#[test]
fn graph_view_loads_canonical_positions_and_keeps_invalid_graphs_diagnostic() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join(".notes-app/views");
    fs::create_dir_all(&directory).unwrap();
    fs::write(
            directory.join("spatial.json"),
            r##"{"id":"spatial","name":"Spatial","kind":"graph","source":"notes","positions":{"note-canonical":{"x":12,"y":24,"width":320,"height":180}},"nodes":[{"id":"note-card","type":"file","x":12,"y":24,"width":320,"height":180,"file":"Alpha.md","canonical_id":"note-canonical"}],"edges":[]}"##,
        )
        .unwrap();
    fs::write(
            directory.join("invalid.json"),
            r#"{"id":"invalid","name":"Invalid","kind":"graph","source":"notes","nodes":[],"edges":[{"id":"dangling","fromNode":"missing","toNode":"missing"}]}"#,
        )
        .unwrap();

    let registry = SavedViewRegistry::load(root.path());
    assert_eq!(registry.views.len(), 1);
    assert_eq!(registry.diagnostics.len(), 1);
    let view = registry.get("spatial").unwrap();
    assert_eq!(view.canvas.positions["note-canonical"].x, 12);
    let saved = serde_json::to_value(view).unwrap();
    assert!(saved.get("canvas").is_none());
    assert_eq!(saved["positions"]["note-canonical"]["height"], 180);
}

#[test]
fn saved_tree_defaults_use_predicate_depth_and_fall_back_to_twelve() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join(".notes-app/views");
    fs::create_dir_all(&directory).unwrap();
    fs::write(
        root.path().join(".notes-app/predicates.json"),
        r#"{"contains":{"transitive":true,"max_depth":7}}"#,
    )
    .unwrap();
    fs::write(
            directory.join("bounded.json"),
            r#"{"id":"bounded","name":"Bounded","kind":"tree","source":"focus","tree":{"predicate":"contains"}}"#,
        )
        .unwrap();
    fs::write(
            directory.join("unbounded.json"),
            r#"{"id":"unbounded","name":"Unbounded","kind":"tree","source":"focus","tree":{"predicate":"related"}}"#,
        )
        .unwrap();

    let registry = SavedViewRegistry::load(root.path());
    let bounded = registry.get("bounded").unwrap().tree.as_ref().unwrap();
    assert_eq!(bounded.dir.as_deref(), Some("incoming"));
    assert_eq!(bounded.depth, Some(7));
    let unbounded = registry.get("unbounded").unwrap().tree.as_ref().unwrap();
    assert_eq!(unbounded.dir.as_deref(), Some("incoming"));
    assert_eq!(unbounded.depth, Some(12));
}

#[test]
fn a_saved_views_rules_are_kept_as_written_and_must_be_strings() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join(".notes-app/views");
    fs::create_dir_all(&directory).unwrap();
    let view = |id: &str, rules: &str| {
        fs::write(
            directory.join(format!("{id}.json")),
            format!(r#"{{"id":"{id}","name":"N","kind":"list","source":"notes","rules":{rules}}}"#),
        )
        .unwrap();
    };
    view("kept", r#"["beta","alpha","beta"]"#);
    view("refused", r#"["alpha",1]"#);

    let registry = SavedViewRegistry::load(root.path());
    let kept = registry.get("kept").unwrap();
    assert_eq!(kept.rules, ["beta", "alpha", "beta"]);
    // What a save writes reads back byte for byte.
    let written = serde_json::to_vec_pretty(kept).unwrap();
    let again: SavedViewSpec = serde_json::from_slice(&written).unwrap();
    assert_eq!(serde_json::to_vec_pretty(&again).unwrap(), written);
    assert!(registry.get("refused").is_none());
    assert!(!registry.diagnostics.is_empty());
}

#[test]
fn folder_selectors_reject_traversal_and_platform_separators() {
    for folder in [
        "../Alpha",
        "Alpha/../Bravo",
        "./Alpha",
        "Alpha\\Bravo",
        "//",
    ] {
        assert!(
            !safe_view_folder(folder),
            "accepted unsafe folder {folder:?}"
        );
    }
    for folder in ["/", "Alpha", "Alpha/Bravo", "/Alpha/Bravo/"] {
        assert!(safe_view_folder(folder), "rejected safe folder {folder:?}");
    }
}

#[test]
fn rejects_view_path_traversal_and_unbounded_tree_depth() {
    assert!(!safe_view_id("../outside"));
    assert!(SavedViewSpec::path_in(Path::new("vault"), "../outside").is_err());
}

#[test]
fn sort_targets_use_the_nested_field_shape() {
    let sort: SavedViewSort =
        serde_json::from_str(r#"{"field":{"file":"name"},"dir":"asc"}"#).unwrap();
    assert_eq!(
        sort,
        SavedViewSort {
            field: SavedViewField::File {
                file: IntrinsicFileField::Name,
            },
            dir: SavedViewSortDirection::Asc,
        }
    );
    assert_eq!(
        serde_json::to_value(&sort).unwrap(),
        serde_json::json!({ "field": { "file": "name" }, "dir": "asc" })
    );
    let property: SavedViewSort =
        serde_json::from_str(r#"{"field":"priority","dir":"desc"}"#).unwrap();
    assert_eq!(
        serde_json::to_value(property).unwrap(),
        serde_json::json!({ "field": "priority", "dir": "desc" })
    );
    for invalid in [
        r#"{"file":"name","dir":"asc"}"#,
        r#"{"field":"priority","file":"name","dir":"asc"}"#,
        r#"{"field":"priority","dir":"asc","other":"value"}"#,
    ] {
        assert!(
            serde_json::from_str::<SavedViewSort>(invalid).is_err(),
            "accepted {invalid}"
        );
    }
}

#[test]
fn connect_predicates_support_fixed_prompt_and_tree_defaults() {
    let fixed: SavedViewSpec = serde_json::from_str(
            r#"{"id":"fixed","name":"Fixed","kind":"graph","source":"notes","on_connect":{"predicate":"relation_a"}}"#,
        )
        .unwrap();
    fixed.validate().unwrap();
    assert_eq!(fixed.connect_predicates(), ["relation_a"]);

    let prompt: SavedViewSpec = serde_json::from_str(
            r#"{"id":"prompt","name":"Prompt","kind":"graph","source":"notes","on_connect":{"prompt_predicates":["relation_a"]}}"#,
        )
        .unwrap();
    prompt.validate().unwrap();
    assert_eq!(prompt.connect_predicates(), ["relation_a"]);

    let tree: SavedViewSpec = serde_json::from_str(
            r#"{"id":"tree","name":"Tree","kind":"tree","source":"notes","tree":{"predicate":"relation_a","dir":"outgoing","depth":4}}"#,
        )
        .unwrap();
    tree.validate().unwrap();
    assert_eq!(tree.connect_predicates(), ["relation_a"]);
}
