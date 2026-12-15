use super::*;

#[test]
fn parses_bindings_in_source_order_and_keeps_when_contexts() {
    let keymap = KeymapFile::parse(
            br#"[{"key":"Mod-p","command":"command-a"},{"key":"Mod-Enter","command":"command-b","when":"panel:editor"}]"#,
        );

    assert_eq!(keymap.diagnostics, []);
    assert_eq!(
        keymap.bindings,
        vec![
            KeymapBinding {
                chord: "mod+p".into(),
                command: Some("command-a".into()),
                when: None,
            },
            KeymapBinding {
                chord: "mod+enter".into(),
                command: Some("command-b".into()),
                when: Some("panel:editor".into()),
            },
        ]
    );
}

#[test]
fn null_and_minus_commands_are_unbindings_that_never_conflict() {
    let keymap = KeymapFile::parse(
            br#"[{"key":"Mod-p","command":null},{"key":"Mod-p","command":"-command-a"},{"key":"Mod-p","command":"command-b"},{"key":"Mod-b","command":"-"},{"key":"Mod-c"}]"#,
        );

    assert_eq!(
        keymap
            .bindings
            .iter()
            .map(|binding| binding.command.as_deref())
            .collect::<Vec<_>>(),
        [None, Some("-command-a"), Some("command-b")]
    );
    assert_eq!(
        keymap
            .diagnostics
            .iter()
            .map(|diagnostic| (diagnostic.path.as_str(), diagnostic.code.as_str()))
            .collect::<Vec<_>>(),
        [
            ("/3", "keymap_binding_invalid"),
            ("/4", "keymap_binding_invalid")
        ]
    );
}

#[test]
fn normalizes_modifier_order_and_reports_same_context_chord_conflicts() {
    let keymap = KeymapFile::parse(
            br#"[{"key":"Mod-Shift-p","command":"command-a"},{"key":"Shift-Mod-P","command":"command-b"},{"key":"Mod-p","command":"command-c","when":"dirty"}]"#,
        );

    assert_eq!(keymap.bindings.len(), 3);
    assert_eq!(keymap.bindings[0].chord, "mod+shift+p");
    assert_eq!(keymap.bindings[1].chord, "mod+shift+p");
    assert_eq!(keymap.bindings[2].when.as_deref(), Some("dirty"));
    assert_eq!(
        keymap
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "keymap_chord_conflict")
            .count(),
        1
    );
}

#[test]
fn parses_d120_atoms_without_changing_the_authored_text() {
    let keymap = KeymapFile::parse(
            br#"[{"key":"Mod-b","command":"command-a","when":"panel:item && !clean"},{"key":"f","command":"command-b","when":"schema:entry"}]"#,
        );

    assert!(keymap.diagnostics.is_empty());
    assert_eq!(keymap.bindings[0].chord, "mod+b");
    assert_eq!(
        keymap.bindings[0].when.as_deref(),
        Some("panel:item && !clean")
    );
    assert_eq!(keymap.bindings[1].when.as_deref(), Some("schema:entry"));
}

#[test]
fn rejects_boolean_expressions_and_keeps_valid_neighbors() {
    let keymap = KeymapFile::parse(
            br#"[{"key":"Mod-a","command":"command-a","when":"panel == 'editor'"},{"key":"Mod-b","command":"command-b","when":"selection || dirty"},{"key":"Mod-c","command":"command-c","when":"selection"}]"#,
        );

    assert_eq!(keymap.diagnostics.len(), 2);
    assert_eq!(keymap.bindings.len(), 1);
    assert_eq!(keymap.bindings[0].when.as_deref(), Some("selection"));
    assert!(
        keymap
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code == "keymap_when_invalid")
    );
}

#[test]
fn rejects_unknown_variables_and_keeps_later_entries() {
    let keymap = KeymapFile::parse(
            br#"[{"key":"Mod-b","command":"command-a","when":"panel:editor && modal"},{"key":"f","command":"command-b"}]"#,
        );

    assert_eq!(keymap.bindings.len(), 1);
    assert_eq!(keymap.bindings[0].command.as_deref(), Some("command-b"));
    assert_eq!(keymap.diagnostics[0].code, "keymap_when_invalid");
}

#[test]
fn rejects_malformed_d120_clauses() {
    for clause in [
        "",
        "panel:",
        "schema:",
        "!!selection",
        "selection &&",
        "&& dirty",
        "panel:editor || dirty",
        "(selection)",
        "has_active_note",
    ] {
        assert!(parse_when_clause(clause).is_err(), "accepted {clause:?}");
    }
    assert!(parse_when_clause("panel:editor && !selection && schema:item").is_ok());
}

#[test]
fn invalid_bindings_are_diagnostics_without_dropping_valid_neighbors() {
    let keymap = KeymapFile::parse(
            br#"[{"key":"Mod-","command":"command-a"},{"key":"Alt-x","command":"command-b","when":"panel == 'editor'"},{"key":"F2","command":"command-c"}]"#,
        );

    assert_eq!(keymap.bindings.len(), 1);
    assert_eq!(keymap.bindings[0].chord, "f2");
    assert!(
        keymap
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "keymap_chord_invalid")
    );
    assert!(
        keymap
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "keymap_when_invalid")
    );
}

#[test]
fn malformed_keymap_json_produces_a_non_blocking_diagnostic() {
    let keymap = KeymapFile::parse(br#"["#);

    assert!(keymap.bindings.is_empty());
    assert_eq!(keymap.diagnostics.len(), 1);
    assert_eq!(keymap.diagnostics[0].code, "keymap_file_invalid");
}

#[test]
fn missing_keymap_file_is_an_empty_overlay_and_a_regular_file_loads() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(KeymapFile::load(root.path()), KeymapFile::default());

    let app_data = root.path().join(".notes-app");
    std::fs::create_dir(&app_data).unwrap();
    std::fs::write(
        app_data.join("keymap.json"),
        r#"[{"key":"Mod-p","command":"command-a"}]"#,
    )
    .unwrap();
    let loaded = KeymapFile::load(root.path());
    assert_eq!(loaded.bindings.len(), 1);
    assert_eq!(loaded.bindings[0].command.as_deref(), Some("command-a"));
    assert!(loaded.diagnostics.is_empty());
}

#[test]
fn rejects_a_non_directory_app_data_path_and_a_non_file_keymap_path() {
    let bad_app_root = tempfile::tempdir().unwrap();
    std::fs::write(bad_app_root.path().join(".notes-app"), "not a directory").unwrap();
    let bad_app = KeymapFile::load(bad_app_root.path());
    assert_eq!(bad_app.diagnostics[0].code, "keymap_directory_unsafe");

    let bad_file_root = tempfile::tempdir().unwrap();
    let app_data = bad_file_root.path().join(".notes-app");
    std::fs::create_dir(&app_data).unwrap();
    std::fs::create_dir(app_data.join("keymap.json")).unwrap();
    let bad_file = KeymapFile::load(bad_file_root.path());
    assert_eq!(bad_file.diagnostics[0].code, "keymap_file_unsafe");
}
