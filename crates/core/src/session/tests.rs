use super::*;
use crate::metadata::{PropertyType, block_fingerprints};
use crate::vault::tests::sample;
use std::fs;
use std::sync::mpsc::Receiver;

fn open(dir: &tempfile::TempDir) -> (tempfile::TempDir, VaultSession, Receiver<Vec<VaultEvent>>) {
    let idx = tempfile::tempdir().unwrap();
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let s = VaultSession::open(dir.path(), idx.path(), move |e| {
        let _ = tx.lock().unwrap().send(e);
    })
    .unwrap();
    (idx, s, rx)
}

#[test]
fn opening_an_empty_folder_saves_no_theme_or_layout() {
    let dir = tempfile::tempdir().unwrap();
    let _open = open(&dir);
    for name in ["themes", "layouts", "layouts.json"] {
        assert!(!dir.path().join(".notes-app").join(name).exists(), "{name}");
    }
}

#[test]
fn constructor_creation_expands_the_declared_recipe_and_uses_free_paths() {
    let dir = tempfile::tempdir().unwrap();
    let schemas = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
        schemas.join("Alpha.json"),
        r##"{
              "$id":"Alpha",
              "properties":{"status":{"type":"string","default":"draft"}},
              "x-notes":{"constructor":{
                "path":"Entries/{{slug}}.md",
                "properties":{"label":"{{title}}"},
                "body":"# {{title}}\n\n{{status}} / {{label}}\n"
              }}
            }"##,
    )
    .unwrap();
    let (_idx, session, _events) = open(&dir);

    let created = session
        .create_constructor_note("Alpha", "Alpha item")
        .unwrap();
    let second = session
        .create_constructor_note("Alpha", "Alpha item")
        .unwrap();

    assert_eq!(created, "Entries/alpha-item.md");
    assert_eq!(second, "Entries/alpha-item 2.md");
    let text = fs::read_to_string(dir.path().join(&created)).unwrap();
    assert!(text.starts_with("---\n\"label\": \"Alpha item\"\n\"status\": \"draft\"\n---\n"));
    assert!(text.ends_with("# Alpha item\n\ndraft / Alpha item\n"));
}

#[test]
fn constructor_creation_preserves_bom_schema_crlf_template_and_unicode_output() {
    let dir = tempfile::tempdir().unwrap();
    let schemas = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    let schema = serde_json::json!({
        "$id": "Alpha",
        "x-notes": {"constructor": {
            "path": "Entries/{{slug}}.md",
            "body": "# {{title}}\r\nText 😀\r\n"
        }}
    });
    let json = serde_json::to_string_pretty(&schema)
        .unwrap()
        .replace('\n', "\r\n");
    let mut bytes = b"\xEF\xBB\xBF".to_vec();
    bytes.extend_from_slice(json.as_bytes());
    fs::write(schemas.join("Alpha.schema.json"), bytes).unwrap();
    let (_idx, session, _events) = open(&dir);

    let created = session
        .create_constructor_note("Alpha", "Élève 東京")
        .unwrap();
    assert_eq!(created, "Entries/élève-東京.md");
    assert_eq!(
        fs::read(dir.path().join(&created)).unwrap(),
        "# Élève 東京\r\nText 😀\r\n".as_bytes()
    );

    assert!(session.create_constructor_note("Alpha", "  ").is_err());
    assert_eq!(fs::read_dir(dir.path().join("Entries")).unwrap().count(), 1);
}

#[test]
fn constructor_creation_keeps_two_racing_actions_from_overwriting_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let schemas = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
            schemas.join("Alpha.json"),
            r##"{"$id":"Alpha","x-notes":{"constructor":{"path":"Entries/{{slug}}.md","body":"# {{title}}\n"}}}"##,
        )
        .unwrap();
    let (_idx, session, _events) = open(&dir);
    let start = std::sync::Barrier::new(3);

    let (first, second) = std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            start.wait();
            session.create_constructor_note("Alpha", "Alpha item")
        });
        let second = scope.spawn(|| {
            start.wait();
            session.create_constructor_note("Alpha", "Alpha item")
        });
        start.wait();
        (
            first.join().unwrap().unwrap(),
            second.join().unwrap().unwrap(),
        )
    });

    let mut paths = [first, second];
    paths.sort();
    assert_eq!(paths, ["Entries/alpha-item 2.md", "Entries/alpha-item.md"]);
    assert_eq!(
        fs::read_to_string(dir.path().join("Entries/alpha-item.md")).unwrap(),
        "# Alpha item\n"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("Entries/alpha-item 2.md")).unwrap(),
        "# Alpha item\n"
    );
}

#[test]
fn constructor_hints_return_empty_for_empty_source_and_error_for_missing_source() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"related":{"range":["Alpha"]}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("Alpha.md"), "").unwrap();
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();

    assert!(
        session
            .constructor_schema_hints("Alpha.md", 0)
            .unwrap()
            .is_empty()
    );
    assert!(
        session
            .constructor_schema_hints("Alpha.md", u32::MAX)
            .is_err()
    );
    assert!(session.constructor_schema_hints("Missing.md", 0).is_err());
}

#[cfg(unix)]
#[test]
fn constructor_hints_reject_symlinked_source_notes() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"related":{"range":["Alpha"]}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("Alpha.md"), "[[Missing]]\n").unwrap();
    symlink(dir.path().join("Alpha.md"), dir.path().join("Linked.md")).unwrap();
    let (_idx, session, _events) = open(&dir);

    assert!(session.constructor_schema_hints("Linked.md", 0).is_err());
}

#[test]
fn constructor_creation_refuses_an_invalid_declared_recipe() {
    let dir = tempfile::tempdir().unwrap();
    let schemas = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
        schemas.join("Alpha.json"),
        r#"{"$id":"Alpha","x-notes":{"constructor":{"path":""}}}"#,
    )
    .unwrap();
    let (_idx, session, _events) = open(&dir);

    assert!(
        session
            .create_constructor_note("Alpha", "Alpha item")
            .is_err()
    );
    assert!(!dir.path().join("Alpha/alpha-item.md").exists());
}

#[cfg(unix)]
#[test]
fn constructor_creation_refuses_symlinked_parent_directories() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let schemas = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
        schemas.join("Alpha.json"),
        r#"{"$id":"Alpha","x-notes":{"constructor":{"path":"Entries/{{slug}}.md"}}}"#,
    )
    .unwrap();
    symlink(outside.path(), dir.path().join("Entries")).unwrap();
    let (_idx, session, _events) = open(&dir);

    assert!(
        session
            .create_constructor_note("Alpha", "Alpha item")
            .is_err()
    );
    assert!(!outside.path().join("alpha-item.md").exists());
}

#[test]
fn constructor_hints_use_unresolved_edge_spans_and_join_ranges_in_registry_order() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{
              "zeta":{"range":["Shared","Zulu"],"promote":[{"heading":"Scope"}]},
              "alpha":{"range":["Alpha","Shared"],"promote":[{"heading":"Scope"}]},
              "related":{"range":["Related"]}
            }"#,
    )
    .unwrap();
    let source = "\u{feff}😀\r\n## Scope\r\nA [[Missing]]\r\n## Other\r\nB [[Missing]]\r\nrelated:: [[Missing]]\r\n";
    fs::write(dir.path().join("Alpha.md"), source).unwrap();
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();

    let editor = crate::source_offset::SourceOffsetMap::new(source.as_bytes()).unwrap();
    let text = editor.editor_text();
    let positions = text
        .match_indices("[[Missing]]")
        .map(|(byte, _)| text[..byte + 2].encode_utf16().count() as u32)
        .collect::<Vec<_>>();

    assert_eq!(
        session
            .constructor_schema_hints("Alpha.md", positions[0])
            .unwrap(),
        ["Alpha", "Shared", "Zulu"]
    );
    assert!(
        session
            .constructor_schema_hints("Alpha.md", positions[1])
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        session
            .constructor_schema_hints("Alpha.md", positions[2])
            .unwrap(),
        ["Related"]
    );

    let changed_source = "😀\r\n## Scope\r\n[[Missing]]\r\n";
    fs::write(dir.path().join("Alpha.md"), changed_source).unwrap();
    let changed_editor =
        crate::source_offset::SourceOffsetMap::new(changed_source.as_bytes()).unwrap();
    let changed_text = changed_editor.editor_text();
    let target_start = changed_text.find("[[Missing]]").unwrap();
    let position = changed_text[..target_start + 2].encode_utf16().count() as u32;
    assert!(
        session
            .constructor_schema_hints("Alpha.md", position)
            .unwrap()
            .is_empty()
    );
}

fn write_connect_fixture(dir: &tempfile::TempDir, source: &[u8], target: &str) {
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::write(
        dir.path().join(".notes-app/views/graph.json"),
        r#"{
              "id":"graph","name":"Graph","kind":"graph","source":"notes",
              "on_connect":{"predicate":"related"}
            }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"related":{"cardinality":"many"}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("Alpha.md"), source).unwrap();
    let target_path = dir.path().join(target);
    fs::create_dir_all(target_path.parent().unwrap()).unwrap();
    fs::write(target_path, "Target.\n").unwrap();
}

fn connect_request(
    source_path: &str,
    target_path: &str,
    base: Revision,
) -> crate::views::SavedViewWriteBack {
    crate::views::SavedViewWriteBack::Connect {
        view_id: "graph".into(),
        source_path: source_path.into(),
        target_path: target_path.into(),
        base,
        target: PropertyTarget::File,
        predicate: "related".into(),
        replace_of: None,
        replace_app_revision: None,
        confirmed_domain_range: None,
    }
}

fn write_schema_connect_fixture(
    dir: &tempfile::TempDir,
    source_schema: &str,
    target_schema: &str,
    predicate_declaration: &str,
) {
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/views/graph.json"),
        r#"{
              "id":"graph","name":"Graph","kind":"graph","source":"notes",
              "on_connect":{"predicate":"related"}
            }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        predicate_declaration,
    )
    .unwrap();
    for (folder, file, schema_id) in [
        ("source", "source.schema.json", source_schema),
        ("target", "target.schema.json", target_schema),
    ] {
        let schema = serde_json::json!({
            "$id": schema_id,
            "x-notes": { "match": [{ "folder": format!("{folder}/**") }] },
            "properties": {
                "related": {
                    "type": "array",
                    "items": { "type": "string", "x-notes": { "kind": "link" } }
                }
            }
        });
        fs::write(
            dir.path().join(".notes-app/schemas").join(file),
            serde_json::to_vec(&schema).unwrap(),
        )
        .unwrap();
    }
    fs::create_dir_all(dir.path().join("source")).unwrap();
    fs::create_dir_all(dir.path().join("target")).unwrap();
    fs::write(dir.path().join("source/Alpha.md"), "Alpha.\n").unwrap();
    fs::write(dir.path().join("target/Bravo.md"), "Bravo.\n").unwrap();
}

fn schema_connect_request(
    base: Revision,
    confirmed_domain_range: Vec<crate::views::SavedViewConnectFailureSide>,
) -> crate::views::SavedViewWriteBack {
    crate::views::SavedViewWriteBack::Connect {
        view_id: "graph".into(),
        source_path: "source/Alpha.md".into(),
        target_path: "target/Bravo.md".into(),
        base,
        target: PropertyTarget::File,
        predicate: "related".into(),
        replace_of: None,
        replace_app_revision: None,
        confirmed_domain_range: Some(confirmed_domain_range),
    }
}

#[test]
fn saved_view_connect_requires_confirmation_when_source_is_outside_domain() {
    let dir = tempfile::tempdir().unwrap();
    write_schema_connect_fixture(
        &dir,
        "actual_source_schema",
        "target_schema",
        r#"{"related":{"cardinality":"many","domain":["required_source_schema"],"range":["target_schema"]}}"#,
    );
    let (_index_dir, session, _events) = open(&dir);
    let base = session
        .read_note_source("source/Alpha.md")
        .unwrap()
        .revision;

    let outcome = session
        .saved_view_write_back(schema_connect_request(base, Vec::new()))
        .unwrap();

    assert_eq!(
        outcome,
        crate::views::SavedViewWriteBackOutcome::DomainRangeConfirmationRequired {
            failed_sides: vec![crate::views::SavedViewConnectFailureSide::Domain],
        }
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("source/Alpha.md")).unwrap(),
        "Alpha.\n"
    );
}

#[test]
fn saved_view_connect_requires_confirmation_when_target_is_outside_range() {
    let dir = tempfile::tempdir().unwrap();
    write_schema_connect_fixture(
        &dir,
        "source_schema",
        "actual_target_schema",
        r#"{"related":{"cardinality":"many","domain":["source_schema"],"range":["required_target_schema"]}}"#,
    );
    let (_index_dir, session, _events) = open(&dir);
    let base = session
        .read_note_source("source/Alpha.md")
        .unwrap()
        .revision;

    let outcome = session
        .saved_view_write_back(schema_connect_request(base, Vec::new()))
        .unwrap();

    assert_eq!(
        outcome,
        crate::views::SavedViewWriteBackOutcome::DomainRangeConfirmationRequired {
            failed_sides: vec![crate::views::SavedViewConnectFailureSide::Range],
        }
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("source/Alpha.md")).unwrap(),
        "Alpha.\n"
    );
}

#[test]
fn saved_view_connect_writes_only_after_confirming_failed_domain_and_range() {
    let dir = tempfile::tempdir().unwrap();
    write_schema_connect_fixture(
        &dir,
        "actual_source_schema",
        "actual_target_schema",
        r#"{"related":{"cardinality":"many","domain":["required_source_schema"],"range":["required_target_schema"]}}"#,
    );
    let (_index_dir, session, _events) = open(&dir);
    let base = session
        .read_note_source("source/Alpha.md")
        .unwrap()
        .revision;

    let prompt = session
        .saved_view_write_back(schema_connect_request(base.clone(), Vec::new()))
        .unwrap();
    assert_eq!(
        prompt,
        crate::views::SavedViewWriteBackOutcome::DomainRangeConfirmationRequired {
            failed_sides: vec![
                crate::views::SavedViewConnectFailureSide::Domain,
                crate::views::SavedViewConnectFailureSide::Range,
            ],
        }
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("source/Alpha.md")).unwrap(),
        "Alpha.\n"
    );

    let confirmed = session
        .saved_view_write_back(schema_connect_request(
            base,
            vec![
                crate::views::SavedViewConnectFailureSide::Domain,
                crate::views::SavedViewConnectFailureSide::Range,
            ],
        ))
        .unwrap();
    assert!(matches!(
        confirmed,
        crate::views::SavedViewWriteBackOutcome::Saved { .. }
    ));
    assert!(
        fs::read_to_string(dir.path().join("source/Alpha.md"))
            .unwrap()
            .contains("[[target/Bravo]]")
    );
    session.wait_for_index_barrier().unwrap();
    let inspector = session
        .property_inspector("source/Alpha.md", None, None, "2026-12-14")
        .unwrap();
    let relation = inspector
        .properties
        .iter()
        .find(|property| property.key == "related")
        .expect("the written relation remains visible in the inspector");
    assert!(
        relation
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "relation_domain")
    );
    assert!(
        relation
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "relation_range")
    );
}

#[test]
fn saved_view_connect_does_not_write_after_the_source_changes_during_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    write_schema_connect_fixture(
        &dir,
        "actual_source_schema",
        "target_schema",
        r#"{"related":{"cardinality":"many","domain":["required_source_schema"]}}"#,
    );
    let (_index_dir, session, _events) = open(&dir);
    let base = session
        .read_note_source("source/Alpha.md")
        .unwrap()
        .revision;

    let prompt = session
        .saved_view_write_back(schema_connect_request(base.clone(), Vec::new()))
        .unwrap();
    assert_eq!(
        prompt,
        crate::views::SavedViewWriteBackOutcome::DomainRangeConfirmationRequired {
            failed_sides: vec![crate::views::SavedViewConnectFailureSide::Domain],
        }
    );
    fs::write(dir.path().join("source/Alpha.md"), "External edit.\n").unwrap();

    let confirmed = session
        .saved_view_write_back(schema_connect_request(
            base,
            vec![crate::views::SavedViewConnectFailureSide::Domain],
        ))
        .unwrap();

    assert!(matches!(
        confirmed,
        crate::views::SavedViewWriteBackOutcome::Conflict { .. }
    ));
    assert_eq!(
        fs::read_to_string(dir.path().join("source/Alpha.md")).unwrap(),
        "External edit.\n"
    );
}

#[test]
fn saved_view_connect_refuses_invalid_domain_or_range_declarations() {
    for (predicate_declaration, side) in [
        (
            r#"{"related":{"cardinality":"many","domain":[7]}}"#,
            "domain",
        ),
        (
            r#"{"related":{"cardinality":"many","range":[false]}}"#,
            "range",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_connect_fixture(&dir, b"Alpha.\n", "Bravo.md");
        fs::write(
            dir.path().join(".notes-app/predicates.json"),
            predicate_declaration,
        )
        .unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let base = session.read_note_source("Alpha.md").unwrap().revision;

        let error = session
            .saved_view_write_back(connect_request("Alpha.md", "Bravo.md", base))
            .unwrap_err();

        assert!(matches!(error, Error::InvalidQuery(message) if message.contains(side)));
        assert_eq!(fs::read(dir.path().join("Alpha.md")).unwrap(), b"Alpha.\n");
    }
}

#[test]
fn saved_view_connect_does_not_check_undeclared_domain_or_range() {
    let dir = tempfile::tempdir().unwrap();
    write_schema_connect_fixture(
        &dir,
        "actual_source_schema",
        "actual_target_schema",
        r#"{"related":{"cardinality":"many"}}"#,
    );
    let (_index_dir, session, _events) = open(&dir);
    let base = session
        .read_note_source("source/Alpha.md")
        .unwrap()
        .revision;

    let outcome = session
        .saved_view_write_back(schema_connect_request(base, Vec::new()))
        .unwrap();

    assert!(matches!(
        outcome,
        crate::views::SavedViewWriteBackOutcome::Saved { .. }
    ));
}

#[test]
fn property_link_suggestions_use_the_range_and_field_ranking() {
    let dir = tempfile::tempdir().unwrap();
    let schemas = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"link_field":{"range":["fixture_target"]}}"#,
    )
    .unwrap();
    fs::write(
            schemas.join("current.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"property":"fixture_class","equals":"current"}]},
              "properties":{
                "fixture_class":{"type":"string"},
                "attribute_a":{"type":"string"},
                "non_link_field":{"type":"string","x-notes":{"disambiguate_by":["attribute_a"]}},
                "link_field":{"type":"string","x-notes":{"kind":"link","disambiguate_by":["attribute_a"]}}
              }
            }"#,
        )
        .unwrap();
    fs::write(
        schemas.join("target.schema.json"),
        r#"{
              "$id":"fixture_target",
              "x-notes":{"match":[{"property":"fixture_class","equals":"target"}]},
              "properties":{"fixture_class":{"type":"string"}}
            }"#,
    )
    .unwrap();
    fs::write(schemas.join("broken.schema.json"), "{").unwrap();
    fs::write(
        dir.path().join("Current.md"),
        "---\nfixture_class: current\nattribute_a: local\n---\n",
    )
    .unwrap();
    fs::create_dir_all(dir.path().join("0")).unwrap();
    fs::create_dir_all(dir.path().join("A")).unwrap();
    fs::create_dir_all(dir.path().join("M")).unwrap();
    fs::write(
        dir.path().join("0/Alpha.md"),
        "---\nfixture_class: other\nattribute_a: local\n---\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("A/Alpha.md"),
        "---\nfixture_class: target\nATTRIBUTE_A: different\n---\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("M/Alpha.md"),
        "---\nfixture_class: target\nATTRIBUTE_A: local\n---\n",
    )
    .unwrap();
    let (_index, session, _events) = open(&dir);

    assert!(matches!(
        session.suggest_links_for_note("Missing.md", "link_field", "alpha", 10),
        Err(crate::Error::NotANote(_))
    ));

    let completion_order = session
        .suggest_links("alpha", 10)
        .unwrap()
        .into_iter()
        .map(|suggestion| suggestion.path)
        .collect::<Vec<_>>();
    assert_eq!(completion_order, ["0/Alpha.md", "A/Alpha.md", "M/Alpha.md"]);

    let suggestions = session
        .suggest_links_for_property("Current.md", "link_field", "alpha", 2)
        .unwrap();
    assert_eq!(
        suggestions
            .iter()
            .map(|suggestion| suggestion.path.as_str())
            .collect::<Vec<_>>(),
        ["M/Alpha.md", "A/Alpha.md"]
    );
    assert_eq!(
        session
            .suggest_links_for_property("Current.md", "link_field", "alpha", 1)
            .unwrap()[0]
            .path,
        "M/Alpha.md"
    );
    assert_eq!(
        session
            .suggest_links_for_property("Current.md", "link_field", "", 1)
            .unwrap()[0]
            .path,
        "M/Alpha.md"
    );

    let case_variant_field_order = session
        .suggest_links_for_note("Current.md", "LINK_FIELD", "alpha", 10)
        .unwrap()
        .into_iter()
        .map(|suggestion| suggestion.path)
        .collect::<Vec<_>>();
    assert_eq!(
        case_variant_field_order,
        ["0/Alpha.md", "M/Alpha.md", "A/Alpha.md"]
    );

    let non_link_field_order = session
        .suggest_links_for_note("Current.md", "non_link_field", "alpha", 10)
        .unwrap()
        .into_iter()
        .map(|suggestion| suggestion.path)
        .collect::<Vec<_>>();
    assert_eq!(non_link_field_order, completion_order);
}

#[test]
fn property_link_suggestions_apply_the_range_before_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let schemas = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"link_field":{"range":["fixture_target"]}}"#,
    )
    .unwrap();
    fs::write(
        schemas.join("current.schema.json"),
        r#"{
              "$id":"fixture_current",
              "x-notes":{"match":[{"property":"fixture_class","equals":"current"}]},
              "properties":{"link_field":{"type":"string","x-notes":{"kind":"link"}}}
            }"#,
    )
    .unwrap();
    fs::write(
        schemas.join("target.schema.json"),
        r#"{
              "$id":"fixture_target",
              "x-notes":{"match":[{"property":"fixture_class","equals":"target"}]},
              "properties":{"fixture_class":{"type":"string"}}
            }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Current.md"),
        "---\nfixture_class: current\n---\n",
    )
    .unwrap();
    for index in 0..13 {
        let path = dir.path().join(format!("other/Alpha{index:02}.md"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "---\nfixture_class: other\n---\n").unwrap();
    }
    let target = dir.path().join("target/ZZZZZZZZ.md");
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, "---\nfixture_class: target\n---\n").unwrap();
    let (_index, session, _events) = open(&dir);

    let suggestions = session
        .suggest_links_for_property("Current.md", "link_field", "", 1)
        .unwrap();
    assert_eq!(suggestions.len(), 1);
    assert_eq!(suggestions[0].path, "target/ZZZZZZZZ.md");
}

#[test]
fn property_link_suggestions_do_not_include_notes_when_the_range_schema_is_invalid() {
    let dir = tempfile::tempdir().unwrap();
    let schemas = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"link_field":{"range":["fixture_target"]}}"#,
    )
    .unwrap();
    fs::write(
        schemas.join("current.schema.json"),
        r#"{
              "$id":"fixture_current",
              "x-notes":{"match":[{"property":"fixture_class","equals":"current"}]},
              "properties":{"link_field":{"type":"string","x-notes":{"kind":"link"}}}
            }"#,
    )
    .unwrap();
    fs::write(schemas.join("target.schema.json"), "not JSON").unwrap();
    fs::write(
        dir.path().join("Current.md"),
        "---\nfixture_class: current\n---\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "---\nfixture_class: target\n---\n",
    )
    .unwrap();
    let (_index, session, _events) = open(&dir);

    assert_eq!(
        session
            .suggest_links_for_note("Current.md", "link_field", "alpha", 12)
            .unwrap()
            .len(),
        1,
        "the note remains available to unfiltered completion"
    );
    assert!(
        session
            .suggest_links_for_property("Current.md", "link_field", "alpha", 12)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn revision_checked_link_slot_patch_preserves_bom_and_crlf() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("item.md"),
        b"\xef\xbb\xbf---\r\nfixture_class: item\r\n---\r\nEntry.\r\n",
    )
    .unwrap();
    let (_index, session, _events) = open(&dir);
    let base = session.vault().read_note("item.md").unwrap().revision;

    let saved = session
        .patch_property(
            "item.md",
            &base,
            PropertyTarget::File,
            "owner",
            PropertyPatch::Add(Value::String("[[Alpha]]".into())),
        )
        .unwrap();
    assert!(matches!(saved, SaveOutcome::Saved { .. }));
    let after = fs::read(dir.path().join("item.md")).unwrap();
    assert!(after.starts_with(b"\xef\xbb\xbf"));
    assert!(after.windows(2).any(|pair| pair == b"\r\n"));
    assert!(
        after
            .iter()
            .enumerate()
            .all(|(index, byte)| *byte != b'\n' || index > 0 && after[index - 1] == b'\r')
    );
    assert!(
        String::from_utf8(after.clone())
            .unwrap()
            .contains("[[Alpha]]")
    );

    let stale = session
        .patch_property(
            "item.md",
            &base,
            PropertyTarget::File,
            "owner",
            PropertyPatch::Set(Value::String("[[Bravo]]".into())),
        )
        .unwrap();
    assert!(matches!(stale, SaveOutcome::Conflict { .. }));
    assert_eq!(fs::read(dir.path().join("item.md")).unwrap(), after);
}

#[test]
fn link_slot_patch_does_not_recreate_a_note_that_disappeared() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
    let (_index, session, _events) = open(&dir);
    let base = session.vault().read_note("item.md").unwrap().revision;
    fs::remove_file(dir.path().join("item.md")).unwrap();

    assert!(
        session
            .patch_property(
                "item.md",
                &base,
                PropertyTarget::File,
                "owner",
                PropertyPatch::Add(Value::String("[[Alpha]]".into())),
            )
            .is_err()
    );
    assert!(!dir.path().join("item.md").exists());
}

#[test]
fn link_slot_patch_does_not_overwrite_an_unreadable_path() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
    let (_index, session, _events) = open(&dir);
    let base = session.vault().read_note("item.md").unwrap().revision;
    fs::remove_file(dir.path().join("item.md")).unwrap();
    fs::create_dir(dir.path().join("item.md")).unwrap();

    assert!(
        session
            .patch_property(
                "item.md",
                &base,
                PropertyTarget::File,
                "owner",
                PropertyPatch::Add(Value::String("[[Alpha]]".into())),
            )
            .is_err()
    );
    assert!(dir.path().join("item.md").is_dir());
}

#[test]
fn link_slot_patch_does_not_treat_an_evicted_note_as_empty() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
    let (_index, session, _events) = open(&dir);
    let mut vault = crate::vault::Vault::open(dir.path()).unwrap();
    let base = vault.read_note("item.md").unwrap().revision;
    vault.mark_unavailable_for_test("item.md");
    *session.shared.vault.write().unwrap() = std::sync::Arc::new(vault);
    fs::remove_file(dir.path().join("item.md")).unwrap();

    let result = session.patch_property(
        "item.md",
        &base,
        PropertyTarget::File,
        "owner",
        PropertyPatch::Add(Value::String("[[Alpha]]".into())),
    );
    assert!(matches!(result, Err(crate::Error::FileUnavailable(_))));
    assert!(!dir.path().join("item.md").exists());
}

#[test]
fn link_slot_patch_refuses_a_non_utf8_note_without_changing_its_bytes() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("item.md"), b"Entry.\n\xff\n").unwrap();
    let (_index, session, _events) = open(&dir);
    let base = session.vault().read_note("item.md").unwrap().revision;
    let before = fs::read(dir.path().join("item.md")).unwrap();

    assert!(
        session
            .patch_property(
                "item.md",
                &base,
                PropertyTarget::File,
                "owner",
                PropertyPatch::Add(Value::String("[[Alpha]]".into())),
            )
            .is_err()
    );
    assert_eq!(fs::read(dir.path().join("item.md")).unwrap(), before);
}

#[test]
#[ignore = "D143 does not decide whether an invalid range suppresses suggestions or falls back to unfiltered completion."]
fn invalid_predicate_range_does_not_offer_unfiltered_link_suggestions() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"link_field":{"range":"fixture_target"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Current.md"),
        "---\nfixture_class: current\n---\n",
    )
    .unwrap();
    fs::write(dir.path().join("Alpha.md"), "Alpha.\n").unwrap();
    let (_index, session, _events) = open(&dir);

    let suggestions = session
        .suggest_links_for_property("Current.md", "link_field", "alpha", 12)
        .unwrap();
    assert!(suggestions.is_empty());
}

fn next(rx: &Receiver<Vec<VaultEvent>>) -> Vec<VaultEvent> {
    rx.recv_timeout(Duration::from_secs(5))
        .expect("an event batch")
}

/// The batches published until one reports `from` renamed to `to`, that one included.
fn until_renamed(rx: &Receiver<Vec<VaultEvent>>, from: &str, to: &str) -> Vec<VaultEvent> {
    let mut seen = Vec::new();
    loop {
        seen.extend(next(rx));
        if seen.iter().any(|event| {
            matches!(event, VaultEvent::FileRenamed { from: f, to: t, .. } if f == from && t == to)
        }) {
            return seen;
        }
    }
}

fn reports_change(dir: &tempfile::TempDir, events: &[VaultEvent], note: &str) -> bool {
    let hash = blake3::hash(&fs::read(dir.path().join(note)).unwrap())
        .to_hex()
        .to_string();
    events.iter().any(|event| {
        matches!(event, VaultEvent::FileChanged { path, revision } if path == note && revision.hash == hash)
    })
}

#[test]
fn an_in_app_rename_reports_the_links_it_rewrote_in_the_renamed_note() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("group")).unwrap();
    fs::write(dir.path().join("Alpha.md"), "a [[Alpha]]\n\nbody\n").unwrap();
    fs::write(dir.path().join("group/Beta.md"), "see [[group/Gamma]]\n").unwrap();
    fs::write(dir.path().join("group/Gamma.md"), "no links\n").unwrap();
    let (_idx, session, events) = open(&dir);

    // An open editor follows the rename, so it must hear that the bytes changed too.
    session.rename("Alpha.md", "Omega.md").unwrap();
    let seen = until_renamed(&events, "Alpha.md", "Omega.md");
    assert!(reports_change(&dir, &seen, "Omega.md"), "{seen:?}");

    session.undo_rename().unwrap();
    let seen = until_renamed(&events, "Omega.md", "Alpha.md");
    assert!(reports_change(&dir, &seen, "Alpha.md"), "{seen:?}");

    session.rename("group", "moved").unwrap();
    let seen = until_renamed(&events, "group/Beta.md", "moved/Beta.md");
    assert!(reports_change(&dir, &seen, "moved/Beta.md"), "{seen:?}");
    // A moved note whose bytes did not change is only renamed.
    assert!(!reports_change(&dir, &seen, "moved/Gamma.md"), "{seen:?}");
}

#[test]
fn a_migration_run_in_the_app_reports_the_notes_it_rewrote() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/migrations")).unwrap();
    fs::write(dir.path().join("Alpha.md"), "[status:: open] text\n").unwrap();
    fs::write(
        dir.path().join(".notes-app/migrations/rename-status.json"),
        r#"{"id":"rename-status","steps":[{"rename_field":{"from":"status","to":"state"}}]}"#,
    )
    .unwrap();
    let (_idx, session, events) = open(&dir);

    let plan = session.plan_migration("rename-status").unwrap();
    let applied = session.apply_migration(&plan).unwrap();
    assert_eq!(applied.status, "applied", "{:?}", applied.skipped);

    // The watcher ignores the app's own writes, so an open note hears of it only from this.
    let mut seen = Vec::new();
    while !reports_change(&dir, &seen, "Alpha.md") {
        seen.extend(next(&events));
    }
}

#[test]
fn save_completes_while_a_large_vault_index_pass_is_active() {
    let temp = tempfile::tempdir().unwrap();
    let vault = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(&vault).unwrap();
    let source = "entry\n";
    fs::write(vault.join("target.md"), source).unwrap();
    let session = Arc::new(VaultSession::open(&vault, &data_dir, |_| {}).unwrap());
    let base = Revision::of(source.as_bytes(), None);
    for note in 0..10_000 {
        fs::write(vault.join(format!("item-{note:05}.md")), "entry\n").unwrap();
    }

    let (indexing_tx, indexing_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    *session.shared.index_pass_gate.lock().unwrap() = Some((indexing_tx, resume_rx));
    session.enqueue(Job::Rebuild);
    indexing_rx.recv().unwrap();
    assert!(session.shared.index_building.load(Ordering::SeqCst));

    let (saved_tx, saved_rx) = mpsc::channel();
    let saving_session = Arc::clone(&session);
    let barrier_requests = session.shared.index_barrier_requests.load(Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(10);
    let saving = std::thread::spawn(move || {
        let result = saving_session.save_note("target.md", "saved\n", &base);
        let _ = saved_tx.send(result);
    });
    let progress = loop {
        if session.shared.writer_lock_requests.load(Ordering::SeqCst) != 0
            || session.shared.index_barrier_requests.load(Ordering::SeqCst) != barrier_requests
        {
            break None;
        }
        if let Ok(result) = saved_rx.try_recv() {
            break Some(result);
        }
        if Instant::now() >= deadline {
            break None;
        }
        std::thread::yield_now();
    };
    let completed_during_index = progress.is_some();
    let _ = resume_tx.send(());
    let result = progress.unwrap_or_else(|| saved_rx.recv().unwrap());
    saving.join().unwrap();
    session.wait_for_index_barrier().unwrap();

    assert!(
        completed_during_index,
        "a note save must not queue behind the index writer"
    );
    assert!(matches!(result.unwrap(), SaveOutcome::Saved { .. }));
    assert_eq!(session.vault().notes().count(), 10_001);
}

#[test]
fn revision_checked_patch_does_not_create_an_evicted_note_as_empty() {
    let temp = tempfile::tempdir().unwrap();
    let vault = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(&vault).unwrap();
    let source = "---\nstatus: before\n---\nEntry.\n";
    let note_path = vault.join("Alpha.md");
    fs::write(&note_path, source).unwrap();
    let session = VaultSession::open(&vault, &data_dir, |_| {}).unwrap();
    let base = Revision::of(source.as_bytes(), None);
    let mut unavailable = crate::vault::Vault::open(&vault).unwrap();
    unavailable.mark_unavailable_for_test("Alpha.md");
    fs::remove_file(&note_path).unwrap();
    *session.shared.vault.write().unwrap() = Arc::new(unavailable);

    let result = session.patch_property(
        "Alpha.md",
        &base,
        PropertyTarget::File,
        "status",
        PropertyPatch::Set(Value::String("after".into())),
    );

    assert!(
        matches!(result, Err(crate::Error::FileUnavailable(_))),
        "an evicted note must stay unavailable, got {result:?}"
    );
    assert!(!note_path.exists());
    assert_eq!(session.note_kind("Alpha.md"), Some(EntryKind::Note));
}

#[test]
fn dirty_live_edits_do_not_create_note_lock_files() {
    let temp = tempfile::tempdir().unwrap();
    let vault = temp.path().join("vault");
    let data_dir = temp.path().join("app-data");
    fs::create_dir_all(&vault).unwrap();
    let source = "---\nstatus: old\n---\nEntry.\n";
    fs::write(vault.join("Alpha.md"), source).unwrap();
    let base = Revision::of(source.as_bytes(), None);
    let session = VaultSession::open(&vault, &data_dir, |_| {}).unwrap();
    session.live_open("editor", "Alpha.md", None, 1).unwrap();
    let append = |text: &str, insert: &str| {
        let end = text.encode_utf16().count() as u32;
        vec![vec![crate::source_offset::SourceEdit {
            from: end,
            to: end,
            insert: insert.into(),
        }]]
    };
    let discarded_text = format!("{source}discarded\n");
    session
        .live_edit("editor", 2, &append(source, "discarded\n"))
        .unwrap();
    let note_locks = session.store_dir().unwrap().join("note-locks");
    assert!(!note_locks.exists());
    session
        .live_edit(
            "editor",
            3,
            &[vec![crate::source_offset::SourceEdit {
                from: 0,
                to: discarded_text.encode_utf16().count() as u32,
                insert: source.into(),
            }]],
        )
        .unwrap();
    assert_eq!(
        session
            .live
            .lock()
            .unwrap()
            .get("editor")
            .unwrap()
            .doc
            .source(),
        source
    );
    assert!(!note_locks.exists());

    let saved_text = format!("{source}saved\n");
    session
        .live_edit("editor", 4, &append(source, "saved\n"))
        .unwrap();
    assert!(matches!(
        session.save_note("Alpha.md", &saved_text, &base).unwrap(),
        SaveOutcome::Saved { .. }
    ));
    assert!(!note_locks.exists());

    session
        .live_edit("editor", 5, &append(&saved_text, "after save\n"))
        .unwrap();
    drop(session);
    let reopened = VaultSession::open(&vault, &data_dir, |_| {}).unwrap();
    assert!(!reopened.store_dir().unwrap().join("note-locks").exists());
}

#[test]
fn cross_store_property_conflict_waits_for_an_explicit_choice() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/item.schema.json"),
        r#"{"$id":"item_schema","x-notes":{"match":[{"folder":"**"}]},
              "properties":{"status":{"type":"string","x-notes":{"storage":"app"}}}}"#,
    )
    .unwrap();
    let original = "\u{feff}---\r\nstatus: \"markdown_é\"\r\n---\r\nEntry.\r\n";
    fs::write(dir.path().join("item.md"), original).unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let initial_revision = session.vault().read_note("item.md").unwrap().revision;
    session
        .set_app_property("item.md", "status", Value::String(String::new()), &[])
        .unwrap();
    session.wait_for_index_barrier().unwrap();

    let inspector = session
        .property_inspector("item.md", None, None, "2026-12-13")
        .unwrap();
    let status = inspector
        .properties
        .iter()
        .find(|property| property.key == "status")
        .unwrap();
    assert_eq!(status.value, None);
    assert!(status.conflicted);
    assert!(
        status
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "storage_conflict")
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("item.md")).unwrap(),
        original
    );
    assert_eq!(
        session.app_property("item.md", "status").unwrap().value,
        Some(Value::String(String::new()))
    );

    let unrelated_edit = format!("{original}Unrelated edit café.\r\n");
    assert!(matches!(
        session
            .save_note("item.md", &unrelated_edit, &initial_revision)
            .unwrap(),
        SaveOutcome::Saved { .. }
    ));
    session.wait_for_index_barrier().unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join("item.md")).unwrap(),
        unrelated_edit
    );

    let inspector = session
        .property_inspector("item.md", None, None, "2026-12-13")
        .unwrap();
    let status = inspector
        .properties
        .iter()
        .find(|property| property.key == "status")
        .unwrap();
    assert_eq!(status.value, None);
    assert!(status.conflicted);
    assert!(
        status
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "storage_conflict")
    );

    assert!(matches!(
        session
            .patch_property(
                "item.md",
                &initial_revision,
                PropertyTarget::File,
                "status",
                crate::metadata::PropertyPatch::Remove,
            )
            .unwrap(),
        SaveOutcome::Conflict { .. }
    ));
    assert_eq!(
        fs::read_to_string(dir.path().join("item.md")).unwrap(),
        unrelated_edit
    );
    let inspector = session
        .property_inspector("item.md", None, None, "2026-12-13")
        .unwrap();
    let status = inspector
        .properties
        .iter()
        .find(|property| property.key == "status")
        .unwrap();
    assert!(status.conflicted);
    assert!(
        status
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "storage_conflict")
    );

    let current_revision = session.vault().read_note("item.md").unwrap().revision;
    assert!(matches!(
        session
            .patch_property(
                "item.md",
                &current_revision,
                PropertyTarget::File,
                "status",
                crate::metadata::PropertyPatch::Remove,
            )
            .unwrap(),
        SaveOutcome::Saved { .. }
    ));
    session.wait_for_index_barrier().unwrap();

    let inspector = session
        .property_inspector("item.md", None, None, "2026-12-13")
        .unwrap();
    let status = inspector
        .properties
        .iter()
        .find(|property| property.key == "status")
        .unwrap();
    assert_eq!(status.value, Some(Value::String(String::new())));
    assert!(!status.conflicted);
    assert!(
        !status
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "storage_conflict")
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("item.md")).unwrap(),
        "\u{feff}---\r\n---\r\nEntry.\r\nUnrelated edit café.\r\n"
    );
}

#[test]
fn racing_markdown_and_app_writes_report_the_cross_store_conflict() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/item.schema.json"),
        r#"{"$id":"item_schema","x-notes":{"match":[{"folder":"**"}]},
              "properties":{"status":{"type":"string","x-notes":{"storage":"app"}}}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();
    let base = session.vault().read_note("item.md").unwrap().revision;
    let barrier = std::sync::Barrier::new(3);

    std::thread::scope(|scope| {
        let markdown_barrier = &barrier;
        let markdown_session = &session;
        let markdown_base = &base;
        let markdown = scope.spawn(move || {
            markdown_barrier.wait();
            markdown_session.patch_property(
                "item.md",
                markdown_base,
                PropertyTarget::File,
                "status",
                crate::metadata::PropertyPatch::Add(Value::String("markdown_é".into())),
            )
        });
        let app_barrier = &barrier;
        let app_session = &session;
        let app = scope.spawn(move || {
            app_barrier.wait();
            app_session.set_app_property("item.md", "status", Value::String("app_選択".into()), &[])
        });

        barrier.wait();
        assert!(matches!(
            markdown.join().unwrap().unwrap(),
            SaveOutcome::Saved { .. }
        ));
        assert_eq!(
            app.join().unwrap().unwrap().value,
            Some(Value::String("app_選択".into()))
        );
    });

    session.wait_for_index_barrier().unwrap();
    let inspector = session
        .property_inspector("item.md", None, None, "2026-12-13")
        .unwrap();
    let status = inspector
        .properties
        .iter()
        .find(|property| property.key == "status")
        .unwrap();
    assert_eq!(status.value, None);
    assert!(status.conflicted);
    assert!(
        status
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "storage_conflict")
    );
    assert!(
        fs::read_to_string(dir.path().join("item.md"))
            .unwrap()
            .contains("markdown_é")
    );
    assert_eq!(
        session.app_property("item.md", "status").unwrap().value,
        Some(Value::String("app_選択".into()))
    );
}

#[test]
fn rule_compile_errors_are_reported_once_on_the_rule_file_with_a_line() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
    fs::write(
            dir.path().join(".notes-app/rules/derive.toml"),
            "[[derive]]\nid = 'missing_relation'\nwhen = 'incoming_count(\"absent\") > 0'\nset = { field = 'value' }\n",
        )
        .unwrap();
    fs::write(dir.path().join("Alpha.md"), "Alpha.\n").unwrap();
    fs::write(dir.path().join("Bravo.md"), "Bravo.\n").unwrap();

    let (_index_dir, session, _events) = open(&dir);
    let rule_errors = session
        .diagnostics()
        .into_iter()
        .filter(|diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::RuleCompileError)
        .collect::<Vec<_>>();
    assert_eq!(rule_errors.len(), 1);
    assert_eq!(rule_errors[0].path, ".notes-app/rules/derive.toml");
    assert!(rule_errors[0].message.contains("Line 1"));
    assert!(rule_errors[0].message.contains("absent"));
}

#[test]
fn visual_rule_errors_join_the_rule_file_diagnostic_and_parse_errors_list_once() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
    fs::write(
            dir.path().join(".notes-app/rules/10-visual.toml"),
            "[[derive]]\nid = 'missing_relation'\nwhen = 'incoming_count(\"absent\") > 0'\nset = { field = 'value' }\n\n[[style]]\nid = 'unsafe'\nwhen = 'in_degree_distinct > 1'\ntarget = 'block'\nset = { accent = 'red; color: blue' }\n",
        )
        .unwrap();
    fs::write(
        dir.path().join(".notes-app/rules/20-broken.toml"),
        "[[style]\n",
    )
    .unwrap();
    fs::write(dir.path().join("Alpha.md"), "Alpha.\n").unwrap();

    let (_index_dir, session, _events) = open(&dir);
    let rule_errors = session
        .diagnostics()
        .into_iter()
        .filter(|diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::RuleCompileError)
        .collect::<Vec<_>>();
    assert_eq!(rule_errors.len(), 2);
    let visual = rule_errors
        .iter()
        .find(|d| d.path == ".notes-app/rules/10-visual.toml")
        .unwrap();
    assert!(visual.message.contains("absent"));
    assert!(visual.message.contains("Line 6"));
    assert!(visual.message.contains("'accent'"));
    let broken = rule_errors
        .iter()
        .find(|d| d.path == ".notes-app/rules/20-broken.toml")
        .unwrap();
    assert_eq!(
        broken.message.matches("Could not parse").count(),
        1,
        "{}",
        broken.message
    );
}

#[test]
fn undoing_an_app_value_appends_a_restore_and_a_later_write_makes_it_stale() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let before = session.app_property("Alpha.md", "status").unwrap();
    assert!(!before.present);
    let step = session
        .set_app_property("Alpha.md", "status", Value::Null, &before.heads)
        .unwrap();
    assert!(step.present, "an explicit empty value is a value");

    let undo = |heads: &[String]| {
        [crate::catalog::AppPropertyRestore {
            key: "status".into(),
            value: Value::Null,
            retire: true,
            expected_heads: heads.to_vec(),
        }]
    };
    let undone = session
        .restore_app_properties("Alpha.md", &undo(&step.heads))
        .unwrap();
    assert!(!undone[0].present);
    assert_ne!(undone[0].heads, step.heads, "undo appends, never removes");

    // Another writer lands after the step: its undo is refused with the catalog code.
    let redone = session
        .restore_app_properties(
            "Alpha.md",
            &[crate::catalog::AppPropertyRestore {
                key: "status".into(),
                value: Value::String("ready".into()),
                retire: false,
                expected_heads: undone[0].heads.clone(),
            }],
        )
        .unwrap();
    session
        .set_app_property(
            "Alpha.md",
            "status",
            Value::String("other".into()),
            &redone[0].heads,
        )
        .unwrap();
    let stale = session
        .restore_app_properties("Alpha.md", &undo(&redone[0].heads))
        .unwrap_err();
    assert_eq!(stale.code(), "catalog");
    assert_eq!(
        session.app_property("Alpha.md", "status").unwrap().value,
        Some(Value::String("other".into()))
    );
}

#[test]
fn promote_and_demote_use_the_shared_journaled_move_path() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/entry.schema.json"),
        r#"{"$id":"entry_schema","x-notes":{"match":[{"folder":"**"}]},
              "properties":{"status":{"type":"string","x-notes":{"storage":"app"}}}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let base = session.vault().read_note("Alpha.md").unwrap().revision;
    let app = session
        .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
        .unwrap();

    assert!(matches!(
        session
            .promote_property(
                "Alpha.md",
                &base,
                PropertyTarget::File,
                "status",
                &app.heads
            )
            .unwrap(),
        SaveOutcome::Saved { .. }
    ));
    session.wait_for_index_barrier().unwrap();
    assert_eq!(
        indexed_property_value(
            &session.shared,
            "Alpha.md",
            &PropertyTarget::File,
            "status",
            crate::metadata::PropertyStorage::Markdown,
        )
        .unwrap(),
        Some(Value::String("ready".into()))
    );
    let app = session.app_property("Alpha.md", "status").unwrap();
    assert_eq!(app.value, None);

    let base = session.vault().read_note("Alpha.md").unwrap().revision;
    assert!(matches!(
        session
            .demote_property(
                "Alpha.md",
                &base,
                PropertyTarget::File,
                "status",
                &app.heads
            )
            .unwrap(),
        SaveOutcome::Saved { .. }
    ));
    session.wait_for_index_barrier().unwrap();
    assert_eq!(
        session.app_property("Alpha.md", "status").unwrap().value,
        Some(Value::String("ready".into()))
    );
    assert_eq!(
        indexed_property_value(
            &session.shared,
            "Alpha.md",
            &PropertyTarget::File,
            "status",
            crate::metadata::PropertyStorage::Markdown,
        )
        .unwrap(),
        None
    );
}

#[test]
fn demote_is_refused_unless_the_field_declares_app_storage() {
    let dir = tempfile::tempdir().unwrap();
    let original = "---\nstatus: ready\n---\nEntry.\n";
    fs::write(dir.path().join("Alpha.md"), original).unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let base = session.vault().read_note("Alpha.md").unwrap().revision;

    assert!(
        session
            .demote_property("Alpha.md", &base, PropertyTarget::File, "status", &[])
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("Alpha.md")).unwrap(),
        original
    );
    assert_eq!(
        session.app_property("Alpha.md", "status").unwrap().value,
        None
    );
}

#[test]
fn property_move_to_another_note_is_rejected_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let alpha = "---\nstatus: ready\n---\nEntry.\n";
    fs::write(dir.path().join("Alpha.md"), alpha).unwrap();
    fs::write(dir.path().join("Bravo.md"), "Other.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let other_block = session
        .shared
        .reader
        .lock()
        .unwrap()
        .blocks("Bravo.md")
        .unwrap()
        .blocks[0]
        .block
        .block_id
        .clone();
    let base = session.vault().read_note("Alpha.md").unwrap().revision;
    let request = crate::metadata::PropertyMoveRequest {
        source_path: "Alpha.md".into(),
        source_revision: base.clone(),
        source_target: PropertyTarget::File,
        source_storage: crate::metadata::PropertyStorage::Markdown,
        source_app_revision: None,
        destination_path: "Bravo.md".into(),
        destination_revision: session.vault().read_note("Bravo.md").unwrap().revision,
        destination_target: PropertyTarget::File,
        destination_storage: crate::metadata::PropertyStorage::Markdown,
        destination_app_revision: None,
        key: "status".into(),
    };
    // The same move, naming the other note's block while claiming to stay in Alpha.
    let smuggled = crate::metadata::PropertyMoveRequest {
        destination_path: "Alpha.md".into(),
        destination_revision: base,
        destination_target: PropertyTarget::Block(other_block.clone()),
        ..request.clone()
    };
    for request in [request, smuggled] {
        assert_eq!(
            session.move_property_value(request).unwrap_err().code(),
            "cross_note_move"
        );
    }
    assert_eq!(
        fs::read_to_string(dir.path().join("Alpha.md")).unwrap(),
        alpha
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("Bravo.md")).unwrap(),
        "Other.\n"
    );
    assert_eq!(
        session.app_property(&other_block, "status").unwrap().value,
        None
    );
    assert!(
        property_move_journals(&session.shared.journal_dir)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn general_property_move_changes_note_scope_and_storage_safely() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "---\nstatus: ready\n---\nEntry.\n",
    )
    .unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let destination_block = session
        .shared
        .reader
        .lock()
        .unwrap()
        .blocks("Alpha.md")
        .unwrap()
        .blocks[0]
        .block
        .block_id
        .clone();
    let destination_text = session
        .vault()
        .read_note("Alpha.md")
        .unwrap()
        .text()
        .unwrap()
        .to_string();
    let destination_analysis = crate::markdown::analyze(&destination_text);
    let destination_fingerprints =
        crate::metadata::block_fingerprints("Alpha.md", &destination_text, &destination_analysis);
    assert_eq!(
        session
            .shared
            .catalog
            .identities_or_provisional(&destination_fingerprints, &destination_text)
            .unwrap()[0],
        destination_block
    );
    let request = crate::metadata::PropertyMoveRequest {
        source_path: "Alpha.md".into(),
        source_revision: session.vault().read_note("Alpha.md").unwrap().revision,
        source_target: PropertyTarget::File,
        source_storage: crate::metadata::PropertyStorage::Markdown,
        source_app_revision: None,
        destination_path: "Alpha.md".into(),
        destination_revision: session.vault().read_note("Alpha.md").unwrap().revision,
        destination_target: PropertyTarget::Block(destination_block.clone()),
        destination_storage: crate::metadata::PropertyStorage::Markdown,
        destination_app_revision: None,
        key: "status".into(),
    };
    assert!(
        crate::metadata::preview_property_patch_text(
            &session.vault(),
            &session.shared.catalog,
            "Alpha.md",
            &request.destination_revision,
            request.destination_target.clone(),
            "status",
            crate::metadata::PropertyPatch::Add(Value::String("ready".into())),
        )
        .unwrap()
        .is_some()
    );
    assert_ne!(
        session
            .shared
            .catalog
            .resolve_handle(&destination_block)
            .unwrap(),
        destination_block
    );

    assert!(matches!(
        session.move_property_value(request).unwrap(),
        crate::metadata::PropertyMoveOutcome::Saved { .. }
    ));
    session.wait_for_index_barrier().unwrap();
    assert_eq!(
        indexed_property_value(
            &session.shared,
            "Alpha.md",
            &PropertyTarget::File,
            "status",
            crate::metadata::PropertyStorage::Markdown,
        )
        .unwrap(),
        None
    );
    // The move rewrote the note, so the block is now named by its stored ID.
    let stored = session
        .blocks("Alpha.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.kind == "paragraph")
        .unwrap()
        .block
        .block_id;
    assert!(!stored.starts_with("provisional:"));
    assert_eq!(
        indexed_property_value(
            &session.shared,
            "Alpha.md",
            &PropertyTarget::Block(stored),
            "status",
            crate::metadata::PropertyStorage::Markdown,
        )
        .unwrap(),
        Some(Value::String("ready".into()))
    );
}

#[test]
fn a_number_from_a_declared_list_of_values_can_be_moved() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/fixture.schema.json"),
        r#"{"$id":"fixture","x-notes":{"match":[{"folder":"**"}]},"properties":{"level":{"enum":[1,2]}}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("Alpha.md"), "---\nlevel: 1\n---\nEntry.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let block = session.blocks("Alpha.md").unwrap().blocks[0].block.clone();
    let revision = session.vault().read_note("Alpha.md").unwrap().revision;
    let outcome = session.move_property_value(crate::metadata::PropertyMoveRequest {
        source_path: "Alpha.md".into(),
        source_revision: revision.clone(),
        source_target: PropertyTarget::File,
        source_storage: crate::metadata::PropertyStorage::Markdown,
        source_app_revision: None,
        destination_path: "Alpha.md".into(),
        destination_revision: revision,
        destination_target: PropertyTarget::Block(block.block_id),
        destination_storage: crate::metadata::PropertyStorage::Markdown,
        destination_app_revision: None,
        key: "level".into(),
    });
    assert!(
        matches!(
            outcome,
            Ok(crate::metadata::PropertyMoveOutcome::Saved { .. })
        ),
        "{outcome:?}"
    );
}

#[test]
fn app_property_move_changes_scope_without_touching_markdown() {
    let dir = tempfile::tempdir().unwrap();
    let original = "Entry.\n";
    fs::write(dir.path().join("Alpha.md"), original).unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let block_id = session
        .shared
        .reader
        .lock()
        .unwrap()
        .blocks("Alpha.md")
        .unwrap()
        .blocks[0]
        .block
        .block_id
        .clone();
    let source = session
        .set_app_property(&block_id, "status", Value::String("ready".into()), &[])
        .unwrap();
    session.wait_for_index_barrier().unwrap();

    let base = session.vault().read_note("Alpha.md").unwrap().revision;
    let destination = session.app_property("Alpha.md", "status").unwrap();
    assert!(destination.value.is_none());
    assert!(destination.heads.is_empty());
    let request = crate::metadata::PropertyMoveRequest {
        source_path: "Alpha.md".into(),
        source_revision: base.clone(),
        source_target: PropertyTarget::Block(block_id.clone()),
        source_storage: crate::metadata::PropertyStorage::App,
        source_app_revision: Some(source.heads),
        destination_path: "Alpha.md".into(),
        destination_revision: base,
        destination_target: PropertyTarget::File,
        destination_storage: crate::metadata::PropertyStorage::App,
        destination_app_revision: Some(destination.heads),
        key: "status".into(),
    };

    assert!(matches!(
        session.move_property_value(request).unwrap(),
        crate::metadata::PropertyMoveOutcome::Saved { .. }
    ));
    session.wait_for_index_barrier().unwrap();

    assert_eq!(
        session.app_property(&block_id, "status").unwrap().value,
        None
    );
    assert_eq!(
        session.app_property("Alpha.md", "status").unwrap().value,
        Some(Value::String("ready".into()))
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("Alpha.md")).unwrap(),
        original
    );
}

#[test]
fn property_move_rejects_an_occupied_destination_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let original = "---\nstatus: ready\n---\nEntry.\nstatus:: waiting\n";
    fs::write(dir.path().join("Alpha.md"), original).unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let block_id = session
        .shared
        .reader
        .lock()
        .unwrap()
        .blocks("Alpha.md")
        .unwrap()
        .blocks[0]
        .block
        .block_id
        .clone();
    let base = session.vault().read_note("Alpha.md").unwrap().revision;
    let request = crate::metadata::PropertyMoveRequest {
        source_path: "Alpha.md".into(),
        source_revision: base.clone(),
        source_target: PropertyTarget::File,
        source_storage: crate::metadata::PropertyStorage::Markdown,
        source_app_revision: None,
        destination_path: "Alpha.md".into(),
        destination_revision: base,
        destination_target: PropertyTarget::Block(block_id),
        destination_storage: crate::metadata::PropertyStorage::Markdown,
        destination_app_revision: None,
        key: "status".into(),
    };

    let error = session.move_property_value(request).unwrap_err();
    assert!(error.to_string().contains("already has a value"), "{error}");
    assert_eq!(
        fs::read_to_string(dir.path().join("Alpha.md")).unwrap(),
        original
    );
    assert!(
        property_move_journals(&session.shared.journal_dir)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn interrupted_property_move_is_reported_and_retry_retires_source() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let base = session.vault().read_note("Alpha.md").unwrap().revision;
    let app = session
        .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
        .unwrap();
    session.wait_for_index_barrier().unwrap();
    let request = crate::metadata::PropertyMoveRequest {
        source_path: "Alpha.md".into(),
        source_revision: base.clone(),
        source_target: PropertyTarget::File,
        source_storage: crate::metadata::PropertyStorage::App,
        source_app_revision: Some(app.heads),
        destination_path: "Alpha.md".into(),
        destination_revision: base.clone(),
        destination_target: PropertyTarget::File,
        destination_storage: crate::metadata::PropertyStorage::Markdown,
        destination_app_revision: None,
        key: "status".into(),
    };
    let text = crate::metadata::preview_property_patch_text(
        &session.vault(),
        &session.shared.catalog,
        "Alpha.md",
        &base,
        PropertyTarget::File,
        "status",
        crate::metadata::PropertyPatch::Add(Value::String("ready".into())),
    )
    .unwrap()
    .unwrap();
    let destination_hash = blake3::hash(text.as_bytes()).to_hex().to_string();
    let journal = PropertyMoveJournal {
        request: request.clone(),
        value: Value::String("ready".into()),
        destination_hash: Some(destination_hash),
    };
    write_property_move_journal(&session.shared.journal_dir, &journal).unwrap();
    session
        .patch_property(
            "Alpha.md",
            &base,
            PropertyTarget::File,
            "status",
            crate::metadata::PropertyPatch::Add(Value::String("ready".into())),
        )
        .unwrap();
    session.wait_for_index_barrier().unwrap();
    assert!(session.diagnostics().iter().any(|diagnostic| {
        diagnostic.kind == crate::vault::DiagnosticKind::PropertyMoveInterrupted
            && diagnostic.path == "Alpha.md"
    }));

    assert!(matches!(
        session.move_property_value(request).unwrap(),
        crate::metadata::PropertyMoveOutcome::Saved { .. }
    ));
    assert!(
        property_move_journals(&session.shared.journal_dir)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        session.app_property("Alpha.md", "status").unwrap().value,
        None
    );
    assert_eq!(
        indexed_property_value(
            &session.shared,
            "Alpha.md",
            &PropertyTarget::File,
            "status",
            crate::metadata::PropertyStorage::Markdown,
        )
        .unwrap(),
        Some(Value::String("ready".into()))
    );
}

#[test]
fn app_property_write_refuses_an_unindexed_note_path() {
    let dir = tempfile::tempdir().unwrap();
    let (_index_dir, session, _events) = open(&dir);

    assert!(
        session
            .set_app_property("item.md", "status", Value::String("ready".into()), &[])
            .is_err()
    );
    assert!(
        session
            .resolve_app_property(
                "item.md",
                "status",
                true,
                Value::String("ready".into()),
                &["old-head".into()],
            )
            .is_err()
    );
    assert_eq!(
        session
            .shared
            .catalog
            .app_property("item.md", "status")
            .value,
        None
    );
    assert_eq!(
        session.app_property("item.md", "status").unwrap().value,
        None
    );
}

#[test]
fn note_app_properties_follow_in_app_renames_by_catalog_entity_id() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let identity = session
        .shared
        .catalog
        .note_identity_for_path("Alpha.md")
        .unwrap()
        .id;
    session
        .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
        .unwrap();
    assert_eq!(
        session
            .shared
            .catalog
            .app_property("Alpha.md", "status")
            .value,
        None
    );

    session.wait_for_index_barrier().unwrap();
    session.rename("Alpha.md", "Bravo.md").unwrap();
    session.wait_for_index_barrier().unwrap();

    assert_eq!(
        session
            .shared
            .catalog
            .note_identity_for_path("Bravo.md")
            .unwrap()
            .id,
        identity
    );
    assert_eq!(
        session.app_property("Bravo.md", "status").unwrap().value,
        Some(Value::String("ready".into()))
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("Bravo.md")).unwrap(),
        "Entry.\n"
    );
}

#[test]
fn a_rename_finished_at_open_moves_identities_like_one_finished_in_session() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
    fs::write(dir.path().join("Uses.md"), "Refers to [[Alpha]].\n").unwrap();
    let (index_dir, session, _events) = open(&dir);
    let block = |session: &VaultSession| {
        let reader = session.shared.reader.lock().unwrap();
        reader.blocks("Uses.md").unwrap().blocks[0]
            .block
            .block_id
            .clone()
    };
    // Minted directly: whether writing a value mints an ID is D130's concern.
    let text = "Refers to [[Alpha]].\n";
    let fingerprints =
        crate::metadata::block_fingerprints("Uses.md", text, &crate::markdown::analyze(text));
    let referrer = session
        .shared
        .catalog
        .mint_identity(&fingerprints[0])
        .unwrap();
    for entity in ["Alpha.md", referrer.as_str()] {
        session
            .set_app_property(entity, "status", Value::String("ready".into()), &[])
            .unwrap();
    }
    session.wait_for_index_barrier().unwrap();
    let journal_dir = session.shared.journal_dir.clone();
    drop(session);

    // The app stopped after moving the file and rewriting links, before identities followed.
    let vault = Vault::open(dir.path()).unwrap();
    let other = tempfile::tempdir().unwrap();
    let (mut index, _) = Index::open(&other.path().join("index.sqlite")).unwrap();
    index.sync(&vault).unwrap();
    ops::rename(
        &vault,
        &index.reader().unwrap(),
        &journal_dir,
        "Alpha.md",
        "Bravo.md",
    )
    .unwrap();

    let session = VaultSession::open(dir.path(), index_dir.path(), |_| {}).unwrap();
    assert_eq!(
        session.recovered.as_ref().unwrap().moved,
        [("Alpha.md".to_string(), "Bravo.md".to_string())]
    );
    let ready = Some(Value::String("ready".into()));
    assert_eq!(
        session.app_property("Bravo.md", "status").unwrap().value,
        ready
    );
    // The rewritten block's text changed, and its ID and value still follow it.
    assert_eq!(block(&session), referrer);
    assert_eq!(
        session.app_property(&referrer, "status").unwrap().value,
        ready
    );
    drop(session);
    let again = VaultSession::open(dir.path(), index_dir.path(), |_| {}).unwrap();
    assert!(again.recovered.is_none(), "the journal is finished");
}

#[test]
fn trashing_releases_the_path_so_a_new_note_inherits_nothing() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("group")).unwrap();
    fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
    fs::write(dir.path().join("group/item.md"), "Item.\n").unwrap();
    fs::write(dir.path().join("Bravo.md"), "Other.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let block = |session: &VaultSession, path: &str| {
        let reader = session.shared.reader.lock().unwrap();
        reader.blocks(path).unwrap().blocks[0]
            .block
            .block_id
            .clone()
    };
    let value = |session: &VaultSession, entity: &str| {
        session.app_property(entity, "status").unwrap().value
    };
    let ready = Value::String("ready".into());
    for path in ["Alpha.md", "group/item.md"] {
        session
            .set_app_property(path, "status", ready.clone(), &[])
            .unwrap();
    }
    let analysis = crate::markdown::analyze("Entry.\n");
    let fingerprints = crate::metadata::block_fingerprints("Alpha.md", "Entry.\n", &analysis);
    let old_block = session
        .shared
        .catalog
        .mint_identity(&fingerprints[0])
        .unwrap();
    session
        .set_app_property(&old_block, "status", ready.clone(), &[])
        .unwrap();
    session.wait_for_index_barrier().unwrap();

    assert_eq!(session.trash("Alpha.md").unwrap(), ".trash/Alpha.md");
    assert_eq!(value(&session, ".trash/Alpha.md"), Some(ready.clone()));
    session.create_note("Alpha.md", "Entry.\n").unwrap();
    session.wait_for_index_barrier().unwrap();
    assert_eq!(value(&session, "Alpha.md"), None);
    assert_eq!(value(&session, &block(&session, "Alpha.md")), None);

    assert_eq!(session.trash("group").unwrap(), ".trash/group");
    session.wait_for_index_barrier().unwrap();
    assert_eq!(value(&session, ".trash/group/item.md"), Some(ready.clone()));
    session.rename("Bravo.md", "group/item.md").unwrap();
    session.wait_for_index_barrier().unwrap();
    assert_eq!(value(&session, "group/item.md"), None);

    // The trash was emptied outside the app: its names stay claimed by their values.
    fs::remove_file(dir.path().join(".trash/Alpha.md")).unwrap();
    assert_eq!(session.trash("Alpha.md").unwrap(), ".trash/Alpha 2.md");
    assert_eq!(value(&session, ".trash/Alpha.md"), Some(ready));
}

#[test]
fn restoring_brings_app_values_back_with_the_note() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("group")).unwrap();
    fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
    fs::write(dir.path().join("group/item.md"), "Item.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let value = |entity: &str| session.app_property(entity, "status").unwrap().value;
    let ready = Value::String("ready".into());
    let analysis = crate::markdown::analyze("Entry.\n");
    let fingerprints = crate::metadata::block_fingerprints("Alpha.md", "Entry.\n", &analysis);
    let block = session
        .shared
        .catalog
        .mint_identity(&fingerprints[0])
        .unwrap();
    for entity in ["Alpha.md", "group/item.md", block.as_str()] {
        session
            .set_app_property(entity, "status", ready.clone(), &[])
            .unwrap();
    }
    let shown_block = |path: &str| {
        let reader = session.shared.reader.lock().unwrap();
        reader.blocks(path).unwrap().blocks[0]
            .block
            .block_id
            .clone()
    };

    session.trash("Alpha.md").unwrap();
    session.trash("group").unwrap();
    session.wait_for_index_barrier().unwrap();
    assert_eq!(session.trash_list().unwrap().len(), 2);
    assert_eq!(session.restore("Alpha.md").unwrap(), "Alpha.md");
    assert_eq!(session.restore("group").unwrap(), "group");
    session.wait_for_index_barrier().unwrap();
    assert_eq!(value("Alpha.md"), Some(ready.clone()));
    assert_eq!(value("group/item.md"), Some(ready.clone()));
    assert_eq!(shown_block("Alpha.md"), block);

    // A new note took the place, with values of its own: both keep theirs.
    session.trash("Alpha.md").unwrap();
    session.create_note("Alpha.md", "Other.\n").unwrap();
    session.wait_for_index_barrier().unwrap();
    let open_value = Value::String("open".into());
    session
        .set_app_property("Alpha.md", "status", open_value.clone(), &[])
        .unwrap();
    assert_eq!(session.restore("Alpha.md").unwrap(), "Alpha 2.md");
    session.wait_for_index_barrier().unwrap();
    assert_eq!(value("Alpha.md"), Some(open_value));
    assert_eq!(value("Alpha 2.md"), Some(ready));
}

#[test]
fn link_rewrites_from_rename_and_undo_keep_referrer_block_identities() {
    let dir = tempfile::tempdir().unwrap();
    let text = "About [[Alpha]].\n";
    fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
    fs::write(dir.path().join("Referrer.md"), text).unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let analysis = crate::markdown::analyze(text);
    let fingerprints = crate::metadata::block_fingerprints("Referrer.md", text, &analysis);
    let id = session
        .shared
        .catalog
        .mint_identity(&fingerprints[0])
        .unwrap();
    let block = || {
        session.wait_for_index_barrier().unwrap();
        let reader = session.shared.reader.lock().unwrap();
        reader.blocks("Referrer.md").unwrap().blocks[0]
            .block
            .block_id
            .clone()
    };

    session.rename("Alpha.md", "Bravo.md").unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join("Referrer.md")).unwrap(),
        "About [[Bravo]].\n"
    );
    assert_eq!(block(), id);

    session.undo_rename().unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join("Referrer.md")).unwrap(),
        text
    );
    assert_eq!(block(), id);
}

#[test]
fn pinned_note_identity_follows_in_app_rename_and_does_not_guess_external_moves() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let identity = session.note_identity_id("item.md").unwrap().unwrap();

    assert_eq!(
        session.note_identity_path(&identity).unwrap().as_deref(),
        Some("item.md")
    );

    session.rename("item.md", "group/entry.md").unwrap();
    session.wait_for_index_barrier().unwrap();
    assert_eq!(
        session.note_identity_path(&identity).unwrap().as_deref(),
        Some("group/entry.md")
    );

    fs::create_dir_all(dir.path().join("moved")).unwrap();
    fs::rename(
        dir.path().join("group/entry.md"),
        dir.path().join("moved/entry.md"),
    )
    .unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();
    assert_eq!(session.note_identity_path(&identity).unwrap(), None);
}

#[test]
fn external_note_move_keeps_values_orphaned_until_unique_relink_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let identity = session
        .shared
        .catalog
        .note_identity_for_path("Alpha.md")
        .unwrap()
        .id;
    session
        .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
        .unwrap();
    fs::rename(dir.path().join("Alpha.md"), dir.path().join("Bravo.md")).unwrap();
    session.enqueue(Job::Reconcile);
    session.wait_for_index_barrier().unwrap();

    let reviews = session.note_identity_reviews().unwrap();
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].note_id, identity);
    assert_eq!(reviews[0].from_path, "Alpha.md");
    assert_eq!(reviews[0].candidate_paths, ["Bravo.md"]);
    assert!(session.diagnostics().iter().any(|diagnostic| {
        diagnostic.kind == crate::vault::DiagnosticKind::OrphanedNoteProperties
            && diagnostic.path == "Alpha.md"
    }));

    assert_eq!(
        session
            .relink_note_identity("Alpha.md", "Bravo.md")
            .unwrap(),
        identity
    );
    session.wait_for_index_barrier().unwrap();
    assert_eq!(
        session
            .shared
            .catalog
            .note_identity_for_path("Bravo.md")
            .unwrap()
            .id,
        identity
    );
    assert_eq!(
        session.app_property("Bravo.md", "status").unwrap().value,
        Some(Value::String("ready".into()))
    );
    assert!(session.note_identity_reviews().unwrap().is_empty());
}

#[test]
fn block_identity_reviews_survive_restart_and_dismissal_tracks_candidates() {
    let dir = tempfile::tempdir().unwrap();
    let source = "old wording ^move-me\n";
    fs::write(dir.path().join("Alpha.md"), source).unwrap();
    let (index_dir, session, _events) = open(&dir);
    let old_fingerprint = block_fingerprints("Alpha.md", source, &analyze(source))[0].clone();
    let old_id = session
        .shared
        .catalog
        .mint_identity(&old_fingerprint)
        .unwrap();
    // Only an ID that carries something raises a review.
    session
        .set_app_property(&old_id, "mark", "x".into(), &[])
        .unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();

    fs::write(dir.path().join("Alpha.md"), "").unwrap();
    fs::write(dir.path().join("Bravo.md"), source).unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();
    let original_candidates = session.identity_reviews()[0]
        .candidates
        .iter()
        .map(|candidate| candidate.block_id.clone())
        .collect::<Vec<_>>();
    let dismissal_file = session.store_dir().unwrap().join("dismissed-reviews.json");
    drop(session);

    let reopened = VaultSession::open(dir.path(), index_dir.path(), |_| {}).unwrap();
    assert_eq!(
        reopened.identity_reviews().len(),
        1,
        "open recomputes the orphan review"
    );
    reopened.dismiss_identity_review(&old_id).unwrap();
    assert!(reopened.identity_reviews().is_empty());
    assert!(
        dismissal_file.exists(),
        "dismissal is stored in per-vault app data"
    );
    drop(reopened);

    let read_only = VaultSession::open_with(
        dir.path(),
        &SessionStorage {
            data_dir: index_dir.path().to_path_buf(),
            read_only: true,
            ..SessionStorage::default()
        },
        |_| {},
    )
    .unwrap();
    assert!(read_only.identity_reviews().is_empty());
    drop(read_only);

    let reopened = VaultSession::open(dir.path(), index_dir.path(), |_| {}).unwrap();
    assert!(
        reopened.identity_reviews().is_empty(),
        "dismissal survives restart"
    );
    fs::write(dir.path().join("Charlie.md"), source).unwrap();
    reopened.reconcile();
    reopened.wait_for_index_barrier().unwrap();
    let reviews = reopened.identity_reviews();
    assert_eq!(
        reviews.len(),
        1,
        "a changed candidate set brings the review back"
    );
    assert_eq!(reviews[0].block_id, old_id);
    assert_eq!(reviews[0].candidates.len(), 2);
    assert!(matches!(
        reopened.dismiss_identity_review_for_candidates(&old_id, &original_candidates),
        Err(Error::StalePlan(_))
    ));
    assert_eq!(reopened.identity_reviews().len(), 1);

    fs::remove_file(dir.path().join("Bravo.md")).unwrap();
    fs::remove_file(dir.path().join("Charlie.md")).unwrap();
    reopened.reconcile();
    reopened.wait_for_index_barrier().unwrap();
    let reviews = reopened.identity_reviews();
    assert_eq!(reviews.len(), 1);
    assert!(reviews[0].candidates.is_empty());
}

#[test]
fn block_review_dismissal_rechecks_candidates_after_pending_reconciliation() {
    let dir = tempfile::tempdir().unwrap();
    let source = "old wording ^move-me\n";
    fs::write(dir.path().join("Alpha.md"), source).unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let fingerprint = block_fingerprints("Alpha.md", source, &analyze(source))[0].clone();
    let old_id = session.shared.catalog.mint_identity(&fingerprint).unwrap();
    // Only an ID that carries something raises a review.
    session
        .set_app_property(&old_id, "mark", "x".into(), &[])
        .unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();

    fs::write(dir.path().join("Alpha.md"), "").unwrap();
    fs::write(dir.path().join("Bravo.md"), source).unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();
    let original_candidates = session.identity_reviews()[0]
        .candidates
        .iter()
        .map(|candidate| candidate.block_id.clone())
        .collect::<Vec<_>>();

    fs::write(dir.path().join("Charlie.md"), source).unwrap();
    session.reconcile();
    let barriers_before_dismissal = session.shared.index_barrier_requests.load(Ordering::SeqCst);
    assert!(matches!(
        session.dismiss_identity_review_for_candidates(&old_id, &original_candidates),
        Err(Error::StalePlan(_))
    ));
    assert!(
        session.shared.index_barrier_requests.load(Ordering::SeqCst) > barriers_before_dismissal,
        "dismissal waits for queued reconciliation before checking candidates"
    );
    assert_eq!(session.identity_reviews()[0].candidates.len(), 2);
    assert!(
        load_dismissed_reviews(&session.store_dir().unwrap().join(DISMISSED_REVIEWS_FILE))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn note_identity_reviews_survive_restart_and_match_dismissed_candidate_sets() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
    let (index_dir, session, _events) = open(&dir);
    let note_id = session.note_identity_id("Alpha.md").unwrap().unwrap();
    session
        .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
        .unwrap();
    fs::rename(dir.path().join("Alpha.md"), dir.path().join("Bravo.md")).unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();
    let reviews = session.note_identity_reviews().unwrap();
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].note_id, note_id);
    let dismissal_file = session.store_dir().unwrap().join("dismissed-reviews.json");
    drop(session);

    let reopened = VaultSession::open(dir.path(), index_dir.path(), |_| {}).unwrap();
    let review = reopened.note_identity_reviews().unwrap().remove(0);
    assert_eq!(review.note_id, note_id, "open recomputes the relink review");
    reopened
        .dismiss_note_identity_review(&note_id, &review.candidate_paths)
        .unwrap();
    assert!(reopened.note_identity_reviews().unwrap().is_empty());
    assert!(
        dismissal_file.exists(),
        "dismissal is stored in per-vault app data"
    );
    drop(reopened);

    let reopened = VaultSession::open(dir.path(), index_dir.path(), |_| {}).unwrap();
    assert!(reopened.note_identity_reviews().unwrap().is_empty());

    fs::write(dir.path().join("Charlie.md"), "Entry.\n").unwrap();
    reopened.reconcile();
    reopened.wait_for_index_barrier().unwrap();
    let reviews = reopened.note_identity_reviews().unwrap();
    assert_eq!(
        reviews.len(),
        1,
        "a changed candidate set brings the review back"
    );
    assert_eq!(reviews[0].note_id, note_id);
    assert_eq!(reviews[0].candidate_paths, ["Bravo.md", "Charlie.md"]);
    assert!(matches!(
        reopened.dismiss_note_identity_review(&note_id, &["Bravo.md".to_string()]),
        Err(Error::StalePlan(_))
    ));
    assert_eq!(reopened.note_identity_reviews().unwrap().len(), 1);
}

#[test]
fn note_identity_review_returns_when_an_empty_candidate_set_changes() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), b"").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let note_id = session.note_identity_id("Alpha.md").unwrap().unwrap();
    session
        .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
        .unwrap();

    fs::remove_file(dir.path().join("Alpha.md")).unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();
    let review = session.note_identity_reviews().unwrap().remove(0);
    assert!(review.candidate_paths.is_empty());
    session
        .dismiss_note_identity_review(&note_id, &review.candidate_paths)
        .unwrap();
    assert!(session.note_identity_reviews().unwrap().is_empty());

    fs::write(dir.path().join("Bravo.md"), b"").unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();
    let reviews = session.note_identity_reviews().unwrap();
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].candidate_paths, ["Bravo.md"]);
}

#[test]
fn unavailable_source_note_does_not_become_a_relink_review() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    session
        .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
        .unwrap();
    fs::write(dir.path().join("Bravo.md"), "Entry.\n").unwrap();

    let mut unavailable = Vault::open(dir.path()).unwrap();
    unavailable.mark_unavailable_for_test("Alpha.md");
    fs::remove_file(dir.path().join("Alpha.md")).unwrap();
    *session.shared.vault.write().unwrap() = std::sync::Arc::new(unavailable);

    assert!(session.current_note_identity_reviews().unwrap().is_empty());
}

#[test]
fn note_identity_review_matches_bom_crlf_content_at_a_unicode_path() {
    let dir = tempfile::tempdir().unwrap();
    let source = b"\xEF\xBB\xBF# Alpha\r\n\r\nUnicode \xE2\x9C\xA8.\r\n";
    fs::write(dir.path().join("Alpha.md"), source).unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let note_id = session.note_identity_id("Alpha.md").unwrap().unwrap();
    session
        .set_app_property("Alpha.md", "status", Value::String("ready".into()), &[])
        .unwrap();

    fs::create_dir_all(dir.path().join("Group")).unwrap();
    fs::rename(
        dir.path().join("Alpha.md"),
        dir.path().join("Group/Éntry.md"),
    )
    .unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();

    let reviews = session.note_identity_reviews().unwrap();
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].note_id, note_id);
    assert_eq!(reviews[0].candidate_paths, ["Group/Éntry.md"]);
    assert_eq!(fs::read(dir.path().join("Group/Éntry.md")).unwrap(), source);
}

#[test]
fn dismissed_review_loading_handles_missing_and_unusable_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(DISMISSED_REVIEWS_FILE);
    assert!(load_dismissed_reviews(&path).unwrap().is_empty());

    fs::create_dir(&path).unwrap();
    assert!(matches!(
        load_dismissed_reviews(&path),
        Err(Error::UnsafePatch(_))
    ));
    fs::remove_dir(&path).unwrap();

    fs::write(&path, b"not json").unwrap();
    assert!(matches!(
        load_dismissed_reviews(&path),
        Err(Error::Catalog(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), b"not json");
}

#[test]
fn concurrent_review_dismissals_keep_both_persisted_records() {
    let dir = tempfile::tempdir().unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
    let mut workers = Vec::new();
    for identity in ["block:alpha", "block:bravo"] {
        let store_dir = dir.path().to_path_buf();
        let barrier = barrier.clone();
        let identity = identity.to_string();
        workers.push(std::thread::spawn(move || {
            barrier.wait();
            persist_dismissed_review(
                &store_dir,
                DismissedReview::new(
                    DismissedReviewKind::BlockOrphan,
                    identity,
                    vec!["block:candidate".into()],
                ),
            )
            .unwrap()
        }));
    }
    barrier.wait();
    for worker in workers {
        worker.join().unwrap();
    }

    let reviews = load_dismissed_reviews(&dir.path().join(DISMISSED_REVIEWS_FILE)).unwrap();
    assert_eq!(reviews.len(), 2);
    assert!(
        reviews
            .iter()
            .any(|review| review.identity == "block:alpha")
    );
    assert!(
        reviews
            .iter()
            .any(|review| review.identity == "block:bravo")
    );
}

#[test]
fn sequential_review_dismissals_keep_existing_records() {
    let dir = tempfile::tempdir().unwrap();
    for identity in ["block:alpha", "block:bravo"] {
        persist_dismissed_review(
            dir.path(),
            DismissedReview::new(
                DismissedReviewKind::BlockOrphan,
                identity.into(),
                vec!["block:candidate".into()],
            ),
        )
        .unwrap();
    }

    let reviews = load_dismissed_reviews(&dir.path().join(DISMISSED_REVIEWS_FILE)).unwrap();
    assert_eq!(reviews.len(), 2);
    assert!(
        reviews
            .iter()
            .any(|review| review.identity == "block:alpha")
    );
    assert!(
        reviews
            .iter()
            .any(|review| review.identity == "block:bravo")
    );
}

#[test]
fn recreated_note_at_same_path_gets_new_identity_and_keeps_old_values_for_review() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();
    let old_id = session
        .shared
        .catalog
        .note_identity_for_path("item.md")
        .unwrap()
        .id;
    session
        .set_app_property("item.md", "status", Value::String("ready".into()), &[])
        .unwrap();

    fs::remove_file(dir.path().join("item.md")).unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();
    assert_eq!(session.note_identity_reviews().unwrap()[0].note_id, old_id);

    fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();

    let new_id = session
        .shared
        .catalog
        .note_identity_for_path("item.md")
        .unwrap()
        .id;
    assert_ne!(new_id, old_id);
    let reviews = session.note_identity_reviews().unwrap();
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].note_id, old_id);
    assert_eq!(reviews[0].from_path, "item.md");
    assert_eq!(reviews[0].candidate_paths, ["item.md"]);
    assert_eq!(
        session.shared.catalog.app_property(&old_id, "status").value,
        Some(Value::String("ready".into()))
    );
    assert_eq!(
        session.app_property("item.md", "status").unwrap().value,
        None
    );
    assert_eq!(session.note_identity_path(&old_id).unwrap(), None);

    assert_eq!(
        session.relink_note_identity("item.md", "item.md").unwrap(),
        old_id
    );
    session.wait_for_index_barrier().unwrap();
    assert_eq!(
        session
            .shared
            .catalog
            .note_identity_for_path("item.md")
            .unwrap()
            .id,
        old_id
    );
    assert_eq!(
        session.app_property("item.md", "status").unwrap().value,
        Some(Value::String("ready".into()))
    );
    assert!(session.note_identity_reviews().unwrap().is_empty());
}

#[test]
fn recreated_note_is_a_review_candidate_even_when_its_content_changed() {
    let dir = tempfile::tempdir().unwrap();
    let path = "entrée🙂.md";
    fs::write(dir.path().join(path), "Original entry.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();
    let old_id = session
        .shared
        .catalog
        .note_identity_for_path(path)
        .unwrap()
        .id;
    session
        .set_app_property(path, "status", Value::String("ready".into()), &[])
        .unwrap();

    fs::remove_file(dir.path().join(path)).unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();
    fs::write(dir.path().join(path), "Recreated entry.\n").unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();

    let new_id = session
        .shared
        .catalog
        .note_identity_for_path(path)
        .unwrap()
        .id;
    assert_ne!(new_id, old_id);
    let reviews = session.note_identity_reviews().unwrap();
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].note_id, old_id);
    assert_eq!(reviews[0].candidate_paths, [path]);
    assert_eq!(
        session.shared.catalog.app_property(&old_id, "status").value,
        Some(Value::String("ready".into()))
    );
    assert_eq!(session.app_property(path, "status").unwrap().value, None);
}

#[test]
fn an_orphaned_identity_does_not_block_a_move_to_its_former_path() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("source.md"), "Source.\n").unwrap();
    fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();
    let old_id = session
        .shared
        .catalog
        .note_identity_for_path("item.md")
        .unwrap()
        .id;
    let source_id = session
        .shared
        .catalog
        .note_identity_for_path("source.md")
        .unwrap()
        .id;
    session
        .set_app_property("item.md", "status", Value::String("ready".into()), &[])
        .unwrap();

    fs::remove_file(dir.path().join("item.md")).unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();

    session.rename("source.md", "item.md").unwrap();
    session.wait_for_index_barrier().unwrap();
    assert_eq!(
        session
            .shared
            .catalog
            .note_identity_for_path("item.md")
            .unwrap()
            .id,
        source_id
    );
    assert_eq!(
        session.shared.catalog.app_property(&old_id, "status").value,
        Some(Value::String("ready".into()))
    );
    assert_eq!(
        session.app_property("item.md", "status").unwrap().value,
        None
    );
}

#[test]
fn embed_resolution_follows_the_stored_block_id_to_its_portable_anchor() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("A.md"), "# Alpha\n\nPortable block.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let before = session.blocks("A.md").unwrap();
    let block = before
        .blocks
        .iter()
        .find(|block| block.kind == "paragraph")
        .unwrap();
    let old_id = block.block.block_id.clone();
    let portable = session
        .make_block_portable("A.md", &before.revision, &old_id)
        .unwrap();
    let anchor = match portable {
        crate::metadata::PortableEdit::Saved { anchor, .. } => anchor,
        other => panic!("expected portable anchor, got {other:?}"),
    };
    session.wait_for_index_barrier().unwrap();

    // The handle went with the text it was read from; the block now has a stored ID.
    let stored = block_on_line(&session, "A.md", 3);
    assert_ne!(stored, old_id);
    let by_id = session
        .embed_slice("A.md", &format!("^{stored}"))
        .unwrap()
        .unwrap();
    assert_eq!(by_id.anchor.as_deref(), Some(anchor.as_str()));
    assert_eq!(by_id.line, Some(3));
    let by_anchor = session
        .embed_slice("A.md", &format!("^{anchor}"))
        .unwrap()
        .unwrap();
    assert_eq!(by_anchor.block_id, by_id.block_id);
}

#[test]
fn embed_resolution_returns_an_unanchored_canonical_blocks_ordinal() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("A.md"), "# Alpha\n\nEntry text.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let blocks = session.blocks("A.md").unwrap();
    let block = blocks
        .blocks
        .iter()
        .find(|block| block.kind == "paragraph")
        .unwrap();
    assert!(block.authored_anchor.is_none());

    let slice = session
        .embed_slice("A.md", &format!("^{}", block.block.block_id))
        .unwrap()
        .unwrap();

    assert_eq!(
        slice.block_id.as_deref(),
        Some(block.block.block_id.as_str())
    );
    assert_eq!(slice.ordinal, Some(1));
    assert!(slice.anchor.is_none());
    assert!(slice.heading_path.is_none());
}

#[test]
fn saved_view_specs_round_trip_and_conflicting_updates_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("A.md"), "Note body.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let view = crate::views::SavedViewSpec {
        id: "example".into(),
        name: "Example".into(),
        kind: crate::views::SavedViewKind::List,
        source: crate::views::SavedViewSource::Name("notes".into()),
        fields: Vec::new(),
        sort: Vec::new(),
        group_by: None,
        column_field: None,
        tree: None,
        edge_predicates: Vec::new(),
        rules: Vec::new(),
        on_drop: None,
        on_connect: None,
        lens: None,
        canvas: crate::graph::GraphCanvas::default(),
    };
    assert!(session.validate_saved_view(&view).valid);
    let created = session
        .save_saved_view(crate::views::SavedViewSaveRequest {
            view: view.clone(),
            expected_hash: None,
        })
        .unwrap();
    assert_eq!(session.read_saved_view("example").unwrap(), created);
    assert!(
        fs::read_to_string(dir.path().join("A.md"))
            .unwrap()
            .contains("Note body.")
    );

    let mut changed = view.clone();
    changed.name = "Renamed".into();
    let updated = session
        .save_saved_view(crate::views::SavedViewSaveRequest {
            view: changed,
            expected_hash: Some(created.hash.clone()),
        })
        .unwrap();
    assert_eq!(updated.view.name, "Renamed");
    assert!(matches!(
        session.save_saved_view(crate::views::SavedViewSaveRequest {
            view,
            expected_hash: Some(created.hash),
        }),
        Err(Error::StalePlan(_))
    ));
}

#[test]
fn graph_view_positions_persist_through_saved_view_writes() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "A generic note.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let view: crate::views::SavedViewSpec = serde_json::from_value(serde_json::json!({
        "id": "spatial",
        "name": "Spatial",
        "kind": "graph",
        "source": "notes",
        "positions": {
            "note-canonical": {"x": 12, "y": 24, "width": 320, "height": 180}
        },
        "nodes": [{
            "id": "note-card",
            "type": "file",
            "x": 12,
            "y": 24,
            "width": 320,
            "height": 180,
            "file": "Alpha.md",
            "canonical_id": "note-canonical"
        }],
        "edges": []
    }))
    .unwrap();
    assert!(session.validate_saved_view(&view).valid);

    let saved = session
        .save_saved_view(crate::views::SavedViewSaveRequest {
            view,
            expected_hash: None,
        })
        .unwrap();
    let bytes = fs::read(dir.path().join(".notes-app/views/spatial.json")).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["positions"]["note-canonical"]["x"], 12);
    assert_eq!(value["nodes"][0]["canonical_id"], "note-canonical");
    assert_eq!(session.read_saved_view("spatial").unwrap(), saved);
}

#[test]
fn racing_graph_view_updates_reject_the_stale_revision() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "A generic note.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let view: crate::views::SavedViewSpec = serde_json::from_value(serde_json::json!({
        "id": "spatial",
        "name": "Spatial",
        "kind": "graph",
        "source": "notes",
        "positions": {
            "note-canonical": {"x": 12, "y": 24, "width": 320, "height": 180}
        },
        "nodes": [{
            "id": "note-card",
            "type": "file",
            "x": 12,
            "y": 24,
            "width": 320,
            "height": 180,
            "file": "Alpha.md",
            "canonical_id": "note-canonical"
        }],
        "edges": []
    }))
    .unwrap();
    let created = session
        .save_saved_view(crate::views::SavedViewSaveRequest {
            view,
            expected_hash: None,
        })
        .unwrap();
    let mut left_view = created.view.clone();
    left_view
        .canvas
        .positions
        .get_mut("note-canonical")
        .unwrap()
        .x = 40;
    let mut right_view = created.view.clone();
    right_view
        .canvas
        .positions
        .get_mut("note-canonical")
        .unwrap()
        .x = 80;
    let left_request = crate::views::SavedViewSaveRequest {
        view: left_view,
        expected_hash: Some(created.hash.clone()),
    };
    let right_request = crate::views::SavedViewSaveRequest {
        view: right_view,
        expected_hash: Some(created.hash),
    };
    let barrier = std::sync::Barrier::new(2);
    let (left_result, right_result) = std::thread::scope(|scope| {
        let left_barrier = &barrier;
        let left_session = &session;
        let left = scope.spawn(move || {
            left_barrier.wait();
            left_session.save_saved_view(left_request)
        });
        let right_barrier = &barrier;
        let right_session = &session;
        let right = scope.spawn(move || {
            right_barrier.wait();
            right_session.save_saved_view(right_request)
        });
        (left.join().unwrap(), right.join().unwrap())
    });

    assert_ne!(left_result.is_ok(), right_result.is_ok());
    assert!(
        matches!(left_result, Err(Error::StalePlan(_)))
            || matches!(right_result, Err(Error::StalePlan(_)))
    );
    let saved = session.read_saved_view("spatial").unwrap();
    assert!([40, 80].contains(&saved.view.canvas.positions["note-canonical"].x));
}

#[test]
fn app_property_write_emits_index_update_for_saved_view_refresh() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path()
            .join(".notes-app/schemas/fixture_schema.schema.json"),
        r#"{
              "$id": "fixture_schema",
              "x-notes": {"match": [{"property":"fixture_state","equals":"value_ready"}]},
              "properties": {
                "fixture_state": {"type":"string","x-notes":{"storage":"app"}}
              }
            }"#,
    )
    .unwrap();
    fs::write(dir.path().join("Entry.md"), "A generic note.\n").unwrap();

    let (_index_dir, session, events) = open(&dir);
    session.wait_for_index_barrier().unwrap();
    while events.try_recv().is_ok() {}

    let view = crate::views::SavedViewSpec {
        id: "fixture_view".into(),
        name: "Fixture view".into(),
        kind: crate::views::SavedViewKind::Table,
        source: crate::views::SavedViewSource::Selector(crate::views::SavedViewSelector {
            scope: Some(crate::query::QueryScope::Notes),
            schema: Some("fixture_schema".into()),
            folder: None,
            tag: None,
            links_to: None,
            links_from: None,
            expression: None,
        }),
        fields: vec![crate::views::SavedViewField::Property(
            "fixture_state".into(),
        )],
        sort: Vec::new(),
        group_by: None,
        column_field: None,
        tree: None,
        edge_predicates: Vec::new(),
        rules: Vec::new(),
        on_drop: None,
        on_connect: None,
        lens: None,
        canvas: crate::graph::GraphCanvas::default(),
    };
    session
        .save_saved_view(crate::views::SavedViewSaveRequest {
            view,
            expected_hash: None,
        })
        .unwrap();
    let request = crate::views::SavedViewRequest {
        id: "fixture_view".into(),
        focused_note: None,
        cursor: None,
        page_size: 20,
        today: "2026-12-13".into(),
        view: None,
        overrides: None,
    };
    assert!(
        session
            .run_saved_view(&request)
            .unwrap()
            .page
            .rows
            .is_empty()
    );

    let subscription = session
        .query_subscribe(QueryRequest {
            scope: crate::query::QueryScope::Notes,
            filters: vec![crate::query::QueryFilter {
                property: "fixture_state".into(),
                operator: crate::query::QueryOperator::Equal,
                value: Some(Value::String("value_ready".into())),
            }],
            formula_ids: Vec::new(),
            cursor: None,
            page_size: 20,
            today: "2026-12-13".into(),
            note: None,
        })
        .unwrap();
    assert!(subscription.initial.rows.is_empty());

    session
        .set_app_property(
            "Entry.md",
            "fixture_state",
            Value::String("value_ready".into()),
            &[],
        )
        .unwrap();
    session.wait_for_index_barrier().unwrap();

    let batches = events.try_iter().collect::<Vec<_>>();
    assert!(
        batches
            .iter()
            .flatten()
            .any(|event| matches!(event, VaultEvent::IndexUpdated { .. })),
        "app-only property writes must publish an index update for saved views: {batches:?}"
    );
    let rows = session.run_saved_view(&request).unwrap().page.rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].entity_id, "Entry.md");
    assert_eq!(
        rows[0].properties[0].value,
        Some(Value::String("value_ready".into()))
    );
    // D133: the live query sees the write too, without any file change. The delta follows
    // the barrier reply, so wait for it.
    let mut later = batches.into_iter();
    loop {
        let batch = later
            .next()
            .unwrap_or_else(|| events.recv_timeout(Duration::from_secs(5)).unwrap());
        if batch.iter().any(|event| {
            matches!(
                event,
                VaultEvent::QueryUpdated { delta }
                    if delta.subscription_id == subscription.subscription_id
                        && delta.added.iter().any(|row| row.note == "Entry.md")
            )
        }) {
            break;
        }
    }
}

#[test]
fn cancelled_saved_view_stops_waiting_for_the_shared_reader() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "Alpha.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let session = Arc::new(session);
    let reader = session.shared.reader.lock().unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    let checks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let request = crate::views::SavedViewRequest {
        id: "missing".into(),
        focused_note: None,
        cursor: None,
        page_size: 1,
        today: "2026-12-13".into(),
        view: None,
        overrides: None,
    };
    let (done_tx, done_rx) = mpsc::channel();
    let worker = {
        let session = Arc::clone(&session);
        let cancelled = Arc::clone(&cancelled);
        let checks = Arc::clone(&checks);
        std::thread::spawn(move || {
            let result = session.run_saved_view_cancellable(&request, move || {
                checks.fetch_add(1, Ordering::SeqCst);
                cancelled.load(Ordering::SeqCst)
            });
            let _ = done_tx.send(result);
        })
    };

    let deadline = Instant::now() + Duration::from_secs(1);
    while checks.load(Ordering::SeqCst) < 4 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    cancelled.store(true, Ordering::SeqCst);
    let before_unlock = done_rx.recv_timeout(Duration::from_millis(100));
    let stopped_before_unlock = before_unlock.is_ok();
    drop(reader);
    let result = match before_unlock {
        Ok(result) => result,
        Err(_) => done_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("query exits after the reader lock is released"),
    };
    worker.join().unwrap();

    assert!(
        checks.load(Ordering::SeqCst) >= 4,
        "query waited on the reader"
    );
    assert!(
        stopped_before_unlock,
        "query stopped before the reader unlocked"
    );
    assert!(matches!(
        result,
        Err(Error::InvalidQuery(message)) if message.contains("cancelled")
    ));
}

#[test]
fn query_cancellation_interrupts_sql_running_on_reader() {
    let index_dir = tempfile::tempdir().unwrap();
    let (index, _) = crate::index::Index::open(&index_dir.path().join("index.sqlite"))
        .expect("open temporary index");
    let reader = index.reader().expect("open index reader");
    drop(index);

    let (sql_started_tx, sql_started_rx) = mpsc::sync_channel(1);
    let progress_handler = reader.install_test_progress_handler(sql_started_tx);
    let interrupt = reader.interrupt_handle();
    let cancelled = Arc::new(AtomicBool::new(false));
    let query_finished = Arc::new(AtomicBool::new(false));
    let (cancel_result_tx, cancel_result_rx) = mpsc::channel();
    let canceller = {
        let cancelled = Arc::clone(&cancelled);
        let query_finished = Arc::clone(&query_finished);
        std::thread::spawn(move || {
            let sql_started = sql_started_rx.recv_timeout(Duration::from_secs(2)).is_ok();
            if sql_started {
                cancelled.store(true, Ordering::SeqCst);
            }
            let deadline = Instant::now() + Duration::from_secs(1);
            while !query_finished.load(Ordering::SeqCst) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            let stopped_before_fallback = query_finished.load(Ordering::SeqCst);
            if !stopped_before_fallback {
                interrupt.interrupt();
            }
            let _ = cancel_result_tx.send((sql_started, stopped_before_fallback));
        })
    };
    let result = run_query_with_cancellation(
        &reader,
        Arc::new({
            let cancelled = Arc::clone(&cancelled);
            move || cancelled.load(Ordering::SeqCst)
        }),
        || reader.run_long_recursive_query_for_test(),
    );
    query_finished.store(true, Ordering::SeqCst);
    let (sql_started, stopped_before_fallback) = cancel_result_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("canceller completed");
    canceller.join().unwrap();
    drop(progress_handler);

    assert!(sql_started, "the recursive query reached SQLite execution");
    assert!(
        stopped_before_fallback,
        "cancellation did not interrupt the active SQLite query"
    );
    assert!(matches!(
        result,
        Err(Error::InvalidQuery(message)) if message.contains("cancelled")
    ));
}

#[test]
fn reading_an_unavailable_note_keeps_its_indexed_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Alpha.md");
    fs::write(&path, "Alpha.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let blocks = session.blocks("Alpha.md").unwrap();

    session.watcher.lock().unwrap().take();
    let mut vault = session.shared.vault.write().unwrap();
    Arc::get_mut(&mut *vault)
        .unwrap()
        .mark_unavailable_for_test("Alpha.md");
    drop(vault);
    fs::remove_file(path).unwrap();

    assert!(matches!(
        session.vault().read_note("Alpha.md"),
        Err(Error::FileUnavailable(_))
    ));
    assert_eq!(session.blocks("Alpha.md").unwrap(), blocks);
}

#[test]
fn declared_layouts_are_readable_in_writable_and_read_only_sessions() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
    fs::write(
            dir.path().join(".notes-app/layouts/Alpha.json"),
            r#"{"format":2,"id":"Alpha","root":{"tabs":[{"id":"item","name":"item","kind":"list","source":{"focus":true},"follow_focus":true}]}}"#,
        )
        .unwrap();

    let (_index_dir, writable, _events) = open(&dir);
    assert!(writable.layouts().get("Alpha").is_some());
    drop(writable);

    let data = tempfile::tempdir().unwrap();
    let storage = SessionStorage {
        data_dir: data.path().to_path_buf(),
        read_only: true,
        ..SessionStorage::default()
    };
    let before = tree_snapshot(dir.path());
    let read_only = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
    assert!(read_only.read_only());
    assert!(read_only.layouts().get("Alpha").is_some());
    drop(read_only);
    assert_eq!(tree_snapshot(dir.path()), before);
    assert!(tree_snapshot(data.path()).is_empty());
}

#[test]
fn layout_panel_view_reads_expression_from_layout_file_and_rejects_unknown_ids() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
    fs::write(
            dir.path().join(".notes-app/layouts/main.json"),
            r#"{"format":2,"id":"main","root":{"tabs":[{"id":"item-panel","name":"item","kind":"table","source":{"expression":"property(\"status\") == \"ready\""},"follow_focus":false}]}}"#,
        )
        .unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "---\nstatus: ready\n---\nEntry.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Beta.md"),
        "---\nstatus: waiting\n---\nEntry.\n",
    )
    .unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let request = crate::views::LayoutPanelViewRequest {
        layout_id: "main".into(),
        panel_id: "item-panel".into(),
        focused_note: None,
        cursor: None,
        page_size: 10,
        today: "2026-12-13".into(),
        overrides: Some(crate::views::SavedViewOverrides {
            fields: vec![crate::views::SavedViewField::Property("status".into())],
            sort: Vec::new(),
        }),
        filter: None,
    };

    let result = session.run_layout_panel_view(&request).unwrap();
    assert_eq!(
        result
            .page
            .rows
            .iter()
            .map(|row| row.note.as_str())
            .collect::<Vec<_>>(),
        ["Alpha.md"]
    );
    assert_eq!(result.fields, request.overrides.as_ref().unwrap().fields);
    let request_json = serde_json::to_value(&request).unwrap();
    assert!(request_json.get("view").is_none());
    assert!(request_json.get("where").is_none());

    let unknown_layout = crate::views::LayoutPanelViewRequest {
        layout_id: "missing".into(),
        ..request.clone()
    };
    assert!(matches!(
        session.run_layout_panel_view(&unknown_layout),
        Err(Error::InvalidQuery(message)) if message.contains("missing")
    ));
    let unknown_panel = crate::views::LayoutPanelViewRequest {
        panel_id: "missing".into(),
        ..request
    };
    assert!(matches!(
        session.run_layout_panel_view(&unknown_panel),
        Err(Error::InvalidQuery(message)) if message.contains("missing")
    ));
}

#[test]
fn layout_board_panel_reads_saved_view_and_returns_page_local_groups() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::write(
            dir.path().join(".notes-app/layouts/main.json"),
            r#"{"format":2,"id":"main","root":{"tabs":[{"id":"board-panel","name":"Board","kind":"board","source":{"view":"board-view"}}]}}"#,
        )
        .unwrap();
    fs::write(
            dir.path().join(".notes-app/views/board-view.json"),
            r#"{"id":"board-view","name":"Board","kind":"board","source":"notes","fields":["status"],"group_by":"status","sort":[{"field":{"file":"name"},"dir":"asc"}]}"#,
        )
        .unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "---\nstatus: open\n---\nEntry.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Bravo.md"),
        "---\nstatus: open\n---\nEntry.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Charlie.md"),
        "---\nstatus: closed\n---\nEntry.\n",
    )
    .unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let request = crate::views::LayoutPanelViewRequest {
        layout_id: "main".into(),
        panel_id: "board-panel".into(),
        focused_note: None,
        cursor: None,
        page_size: 1,
        today: "2026-12-13".into(),
        overrides: None,
        filter: None,
    };

    let first = session.run_layout_panel_view(&request).unwrap();
    assert_eq!(first.view_id, "board-view");
    assert_eq!(first.total, Some(3));
    assert_eq!(first.page.rows[0].note, "Alpha.md");
    assert_eq!(first.groups.len(), 1);
    assert_eq!(first.groups[0].value, Some(Value::String("open".into())));
    assert_eq!(
        first.groups[0].entity_ids,
        [first.page.rows[0].entity_id.clone()]
    );

    let second = session
        .run_layout_panel_view(&crate::views::LayoutPanelViewRequest {
            cursor: first.page.next_cursor,
            ..request
        })
        .unwrap();
    assert_eq!(second.page.rows[0].note, "Bravo.md");
    assert_eq!(second.groups.len(), 1);
    assert_eq!(second.groups[0].value, Some(Value::String("open".into())));
    assert_eq!(
        second.groups[0].entity_ids,
        [second.page.rows[0].entity_id.clone()]
    );
}

#[test]
fn saving_an_expression_panel_resolves_its_source_from_the_layout() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
    let expression = r#"property("status") == "ready""#;
    fs::write(
            dir.path().join(".notes-app/layouts/main.json"),
            format!(
                r#"{{"format":2,"id":"main","root":{{"tabs":[{{"id":"item-panel","name":"Entries","kind":"table","source":{{"expression":{}}},"follow_focus":false}}]}}}}"#,
                serde_json::to_string(expression).unwrap()
            ),
        )
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
    let request = crate::views::LayoutPanelViewSaveRequest {
        layout_id: "main".into(),
        panel_id: "item-panel".into(),
        id: "item-copy".into(),
        name: "Item copy".into(),
        fields: Vec::new(),
        sort: Vec::new(),
        kind: None,
    };
    let request_json = serde_json::to_value(&request).unwrap();
    assert!(!request_json.to_string().contains(expression));
    let mut request_with_expression = request_json;
    request_with_expression
        .as_object_mut()
        .unwrap()
        .insert("expression".into(), Value::String(expression.into()));
    assert!(
        serde_json::from_value::<crate::views::LayoutPanelViewSaveRequest>(request_with_expression)
            .is_err()
    );

    let saved = session.save_layout_panel_view(request.clone()).unwrap();
    assert!(matches!(
        saved.view.source,
        crate::views::SavedViewSource::Selector(selector)
            if selector.expression.as_deref() == Some(expression)
    ));
    assert_eq!(saved.view.id, "item-copy");

    // A list can be kept as a table, but not as a kind that draws other things.
    let as_table = crate::views::LayoutPanelViewSaveRequest {
        id: "item-table".into(),
        kind: Some(crate::views::SavedViewKind::Table),
        ..request.clone()
    };
    let saved_as_table = session.save_layout_panel_view(as_table).unwrap();
    assert_eq!(saved_as_table.view.kind, crate::views::SavedViewKind::Table);
    let as_board = crate::views::LayoutPanelViewSaveRequest {
        id: "item-board".into(),
        kind: Some(crate::views::SavedViewKind::Board),
        ..request
    };
    assert!(session.save_layout_panel_view(as_board).is_err());
}

#[test]
fn layout_saves_preserve_unknown_members_and_reject_stale_revisions() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let raw = serde_json::json!({
        "format": 2,
        "id": "Alpha",
        "root": { "tabs": [
            { "id": "item", "name": "item", "kind": "list", "source": { "focus": true }, "follow_focus": true }
        ] },
        "future_member": { "keep": true }
    });
    let created = session
        .save_layout(crate::layouts::LayoutSaveRequest {
            id: "Alpha".into(),
            raw: raw.clone(),
            expected_hash: None,
        })
        .unwrap();
    assert_eq!(created.raw["future_member"]["keep"], true);

    let mut changed = raw;
    changed["name"] = serde_json::json!("Bravo");
    let updated = session
        .save_layout(crate::layouts::LayoutSaveRequest {
            id: "Alpha".into(),
            raw: changed,
            expected_hash: Some(created.hash.clone()),
        })
        .unwrap();
    assert_eq!(updated.raw["name"], "Bravo");
    assert_eq!(updated.raw["future_member"]["keep"], true);

    let path = dir.path().join(".notes-app/layouts/Alpha.json");
    let bytes_before_stale_write = fs::read(&path).unwrap();
    let stale = session.save_layout(crate::layouts::LayoutSaveRequest {
        id: "Alpha".into(),
        raw: created.raw,
        expected_hash: Some(created.hash),
    });
    assert!(matches!(stale, Err(Error::StalePlan(_))));
    assert_eq!(fs::read(path).unwrap(), bytes_before_stale_write);
}

#[test]
fn concurrent_layout_updates_from_one_revision_have_one_winner() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let created = session
        .save_layout(crate::layouts::LayoutSaveRequest {
            id: "Alpha".into(),
            raw: serde_json::json!({
                "format": 2,
                "id": "Alpha",
                "root": { "tabs": [] }
            }),
            expected_hash: None,
        })
        .unwrap();
    let session = Arc::new(session);
    let barrier = Arc::new(std::sync::Barrier::new(3));
    let launch = |name: &'static str| {
        let session = Arc::clone(&session);
        let barrier = Arc::clone(&barrier);
        let expected_hash = created.hash.clone();
        std::thread::spawn(move || {
            barrier.wait();
            session.save_layout(crate::layouts::LayoutSaveRequest {
                id: "Alpha".into(),
                raw: serde_json::json!({
                    "format": 2,
                    "id": "Alpha",
                    "name": name,
                    "root": { "tabs": [] }
                }),
                expected_hash: Some(expected_hash),
            })
        })
    };
    let first = launch("Bravo");
    let second = launch("Charlie");
    barrier.wait();

    let outcomes = [first.join().unwrap(), second.join().unwrap()];
    assert_eq!(outcomes.iter().filter(|outcome| outcome.is_ok()).count(), 1);
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, Err(Error::StalePlan(_))))
            .count(),
        1
    );
    let saved = session.layouts();
    assert!(matches!(
        saved
            .get("Alpha")
            .and_then(|layout| layout.raw["name"].as_str()),
        Some("Bravo" | "Charlie")
    ));
}

#[test]
fn layout_save_refuses_removed_or_replaced_files_without_recreating_them() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let raw = serde_json::json!({
        "format": 2,
        "id": "Alpha",
        "root": { "tabs": [] }
    });
    let created = session
        .save_layout(crate::layouts::LayoutSaveRequest {
            id: "Alpha".into(),
            raw: raw.clone(),
            expected_hash: None,
        })
        .unwrap();
    let path = dir.path().join(".notes-app/layouts/Alpha.json");
    fs::remove_file(&path).unwrap();

    let removed = session.save_layout(crate::layouts::LayoutSaveRequest {
        id: "Alpha".into(),
        raw: raw.clone(),
        expected_hash: Some(created.hash.clone()),
    });
    assert!(matches!(removed, Err(Error::StalePlan(_))));
    assert!(!path.exists());

    fs::create_dir(&path).unwrap();
    let replaced = session.save_layout(crate::layouts::LayoutSaveRequest {
        id: "Alpha".into(),
        raw,
        expected_hash: Some(created.hash),
    });
    assert!(matches!(replaced, Err(Error::UnsafePatch(_))));
    assert!(path.is_dir());
    assert_eq!(fs::read_dir(path).unwrap().count(), 0);
}

#[test]
fn stale_layout_update_does_not_recreate_a_removed_layout_directory() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let created = session
        .save_layout(crate::layouts::LayoutSaveRequest {
            id: "Alpha".into(),
            raw: serde_json::json!({
                "format": 2,
                "id": "Alpha",
                "root": { "tabs": [] }
            }),
            expected_hash: None,
        })
        .unwrap();
    let layout_directory = dir.path().join(".notes-app/layouts");
    fs::remove_dir_all(&layout_directory).unwrap();

    let result = session.save_layout(crate::layouts::LayoutSaveRequest {
        id: "Alpha".into(),
        raw: created.raw.clone(),
        expected_hash: Some(created.hash),
    });

    assert!(matches!(result, Err(Error::StalePlan(_))));
    assert!(!layout_directory.exists());
}

#[test]
fn oversized_layout_text_update_leaves_the_existing_file_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let created = session
        .save_layout_text(crate::layouts::LayoutSaveTextRequest {
            id: "Alpha".into(),
            raw_json: r#"{"format":2,"id":"Alpha","root":{"tabs":[]}}"#.into(),
            expected_hash: None,
        })
        .unwrap();
    let path = dir.path().join(".notes-app/layouts/Alpha.json");
    let before = fs::read(&path).unwrap();
    let oversized = format!(
        r#"{{"format":2,"id":"Alpha","root":{{"tabs":[]}},"future_member":"{}"}}"#,
        "x".repeat(crate::layouts::MAX_LAYOUT_BYTES as usize),
    );

    let result = session.save_layout_text(crate::layouts::LayoutSaveTextRequest {
        id: "Alpha".into(),
        raw_json: oversized,
        expected_hash: Some(created.hash),
    });

    assert!(matches!(result, Err(Error::InvalidQuery(_))));
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn empty_layout_text_update_leaves_the_existing_file_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let created = session
        .save_layout_text(crate::layouts::LayoutSaveTextRequest {
            id: "Alpha".into(),
            raw_json: r#"{"format":2,"id":"Alpha","root":{"tabs":[]}}"#.into(),
            expected_hash: None,
        })
        .unwrap();
    let path = dir.path().join(".notes-app/layouts/Alpha.json");
    let before = fs::read(&path).unwrap();

    let result = session.save_layout_text(crate::layouts::LayoutSaveTextRequest {
        id: "Alpha".into(),
        raw_json: String::new(),
        expected_hash: Some(created.hash),
    });

    assert!(matches!(result, Err(Error::InvalidQuery(_))));
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn layout_text_save_round_trips_unicode_panel_names_from_crlf_json() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let name = "Māori café — 東京 🧑🏽‍💻";
    let raw_json = format!(
        "{{\r\n  \"format\": 2,\r\n  \"id\": \"Alpha\",\r\n  \"root\": {{ \"tabs\": [{{ \"kind\": \"list\", \"name\": {}, \"source\": {{ \"focus\": true }} }}] }}\r\n}}",
        serde_json::to_string(name).unwrap(),
    );

    let saved = session
        .save_layout_text(crate::layouts::LayoutSaveTextRequest {
            id: "Alpha".into(),
            raw_json,
            expected_hash: None,
        })
        .unwrap();

    assert_eq!(saved.raw["root"]["tabs"][0]["name"], name);
    let bytes = fs::read(dir.path().join(".notes-app/layouts/Alpha.json")).unwrap();
    assert!(std::str::from_utf8(&bytes).unwrap().contains(name));
}

#[test]
fn layout_text_save_rejects_duplicate_keys_and_preserves_unknown_members() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let raw_json = r#"{
          "format": 2,
          "id": "Alpha",
          "root": { "tabs": [] },
          "future_member": { "keep": true }
        }"#;
    let saved = session
        .save_layout_text(crate::layouts::LayoutSaveTextRequest {
            id: "Alpha".into(),
            raw_json: raw_json.into(),
            expected_hash: None,
        })
        .unwrap();
    assert_eq!(saved.raw["future_member"]["keep"], true);

    let path = dir.path().join(".notes-app/layouts/Alpha.json");
    let before_duplicate = fs::read(&path).unwrap();
    let duplicate = r#"{"format":2,"id":"Alpha","root":{"tabs":[]},"root":{"tabs":[]}}"#;
    let error = session.save_layout_text(crate::layouts::LayoutSaveTextRequest {
        id: "Alpha".into(),
        raw_json: duplicate.into(),
        expected_hash: Some(saved.hash),
    });
    assert!(matches!(error, Err(Error::InvalidQuery(_))));
    assert_eq!(fs::read(path).unwrap(), before_duplicate);
}

#[test]
fn layout_save_is_refused_in_read_only_sessions_and_for_newer_formats() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
    let raw = serde_json::json!({
        "format": 2,
        "id": "Alpha",
        "root": { "tabs": [
            { "id": "item", "name": "item", "kind": "list", "source": { "focus": true }, "follow_focus": true }
        ] }
    });
    let path = dir.path().join(".notes-app/layouts/Alpha.json");
    fs::write(
        &path,
        serde_json::to_vec(&serde_json::json!({
            "format": 3,
            "id": "Alpha",
            "root": raw["root"].clone()
        }))
        .unwrap(),
    )
    .unwrap();
    let original = fs::read(&path).unwrap();
    let data = tempfile::tempdir().unwrap();
    let storage = SessionStorage {
        data_dir: data.path().to_path_buf(),
        read_only: true,
        ..SessionStorage::default()
    };
    let session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
    let current = session.layouts().get("Alpha").unwrap().clone();
    assert!(matches!(
        session.save_layout(crate::layouts::LayoutSaveRequest {
            id: "Alpha".into(),
            raw,
            expected_hash: Some(current.hash),
        }),
        Err(Error::ReadOnly)
    ));
    assert_eq!(fs::read(&path).unwrap(), original);
    drop(session);

    let (_index_dir, writable, _events) = open(&dir);
    let current = writable.layouts().get("Alpha").unwrap().clone();
    assert!(matches!(
        writable.save_layout(crate::layouts::LayoutSaveRequest {
            id: "Alpha".into(),
            raw: current.raw.clone(),
            expected_hash: Some(current.hash),
        }),
        Err(Error::InvalidQuery(_)) | Err(Error::UnsafePatch(_))
    ));
    assert_eq!(fs::read(path).unwrap(), original);
}

#[test]
fn saved_view_drop_and_connect_use_revision_checked_property_patches() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::write(
        dir.path().join(".notes-app/views/board.json"),
        r#"{
              "id":"board","name":"Board","kind":"board","source":"notes",
              "group_by":"field_state","on_drop":{"set":"field_state"},
              "on_connect":{"prompt_predicates":["related"]}
            }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"related":{"cardinality":"many"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("A.md"),
        "---\nfield_state: todo\n---\nA note.\n",
    )
    .unwrap();
    fs::write(dir.path().join("B.md"), "B note.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let initial = session.read_note_source("A.md").unwrap();
    let dropped = session
        .saved_view_write_back(crate::views::SavedViewWriteBack::Drop {
            view_id: "board".into(),
            note_path: "A.md".into(),
            base: initial.revision.clone(),
            target: PropertyTarget::File,
            value: Value::String("done".into()),
        })
        .unwrap();
    let revision = match dropped {
        crate::views::SavedViewWriteBackOutcome::Saved { revision } => revision,
        crate::views::SavedViewWriteBackOutcome::Conflict { .. }
        | crate::views::SavedViewWriteBackOutcome::ConfirmationRequired { .. }
        | crate::views::SavedViewWriteBackOutcome::DomainRangeConfirmationRequired { .. } => {
            panic!("the initial drop should save")
        }
    };
    let connected = session
        .saved_view_write_back(crate::views::SavedViewWriteBack::Connect {
            view_id: "board".into(),
            source_path: "A.md".into(),
            target_path: "B.md".into(),
            base: revision,
            target: PropertyTarget::File,
            predicate: "related".into(),
            replace_of: None,
            replace_app_revision: None,
            confirmed_domain_range: None,
        })
        .unwrap();
    assert!(matches!(
        connected,
        crate::views::SavedViewWriteBackOutcome::Saved { .. }
    ));
    let current = fs::read_to_string(dir.path().join("A.md")).unwrap();
    assert!(current.contains("field_state: done"));
    assert!(current.contains("related:"));
    assert!(current.contains("[[B]]"));

    assert!(matches!(
        session.saved_view_write_back(crate::views::SavedViewWriteBack::Drop {
            view_id: "board".into(),
            note_path: "A.md".into(),
            base: initial.revision,
            target: PropertyTarget::File,
            value: Value::String("stale".into()),
        }),
        Ok(crate::views::SavedViewWriteBackOutcome::Conflict { .. })
    ));
    assert!(matches!(
        session.saved_view_write_back(crate::views::SavedViewWriteBack::Connect {
            view_id: "board".into(),
            source_path: "A.md".into(),
            target_path: "B.md".into(),
            base: session.read_note_source("A.md").unwrap().revision,
            target: PropertyTarget::File,
            predicate: "unlisted".into(),
            replace_of: None,
            replace_app_revision: None,
            confirmed_domain_range: None,
        }),
        Err(Error::InvalidQuery(_))
    ));
}

#[test]
fn saved_view_connect_preserves_bom_crlf_and_unicode_target_paths() {
    let dir = tempfile::tempdir().unwrap();
    let source = "\u{feff}---\r\nfield_state: 'before' # keep\r\n---\r\nAlpha.\r\n";
    write_connect_fixture(&dir, source.as_bytes(), "Grøup/東京.md");
    let (_index, session, _events) = open(&dir);
    let base = session.read_note_source("Alpha.md").unwrap().revision;

    let result = session
        .saved_view_write_back(connect_request("Alpha.md", "Grøup/東京.md", base))
        .unwrap();

    assert!(matches!(
        result,
        crate::views::SavedViewWriteBackOutcome::Saved { .. }
    ));
    let bytes = fs::read(dir.path().join("Alpha.md")).unwrap();
    assert!(bytes.starts_with(&[0xef, 0xbb, 0xbf]));
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("field_state: 'before' # keep"));
    assert!(text.contains("[[Grøup/東京]]"));
    assert!(!text.replace("\r\n", "").contains('\n'));
}

#[test]
fn saved_view_connect_adds_a_relation_to_an_empty_note() {
    let dir = tempfile::tempdir().unwrap();
    write_connect_fixture(&dir, b"", "Bravo.md");
    let (_index, session, _events) = open(&dir);
    let base = session.read_note_source("Alpha.md").unwrap().revision;

    let result = session
        .saved_view_write_back(connect_request("Alpha.md", "Bravo.md", base))
        .unwrap();

    assert!(matches!(
        result,
        crate::views::SavedViewWriteBackOutcome::Saved { .. }
    ));
    assert!(
        fs::read_to_string(dir.path().join("Alpha.md"))
            .unwrap()
            .contains("[[Bravo]]")
    );
}

#[test]
fn saved_view_connect_rejects_stale_missing_unreadable_and_evicted_sources() {
    let stale_dir = tempfile::tempdir().unwrap();
    write_connect_fixture(&stale_dir, b"Alpha.\n", "Bravo.md");
    let (_index, session, _events) = open(&stale_dir);
    let base = session.read_note_source("Alpha.md").unwrap().revision;
    session
        .save_note("Alpha.md", "External edit.\n", &base)
        .unwrap();

    let stale = session
        .saved_view_write_back(connect_request("Alpha.md", "Bravo.md", base))
        .unwrap();
    assert!(matches!(
        stale,
        crate::views::SavedViewWriteBackOutcome::Conflict { .. }
    ));
    assert_eq!(
        fs::read_to_string(stale_dir.path().join("Alpha.md")).unwrap(),
        "External edit.\n"
    );

    let missing_dir = tempfile::tempdir().unwrap();
    write_connect_fixture(&missing_dir, b"Alpha.\n", "Bravo.md");
    let (_index, missing_session, _events) = open(&missing_dir);
    let missing_base = missing_session
        .read_note_source("Alpha.md")
        .unwrap()
        .revision;
    fs::remove_file(missing_dir.path().join("Alpha.md")).unwrap();
    assert!(matches!(
        missing_session.saved_view_write_back(connect_request(
            "Alpha.md",
            "Bravo.md",
            missing_base,
        )),
        Err(Error::NotANote(_))
    ));
    assert!(!missing_dir.path().join("Alpha.md").exists());

    let unreadable_dir = tempfile::tempdir().unwrap();
    write_connect_fixture(&unreadable_dir, b"Alpha.\n\xff\n", "Bravo.md");
    let (_index, unreadable_session, _events) = open(&unreadable_dir);
    let unreadable_base = unreadable_session
        .read_note_source("Alpha.md")
        .unwrap()
        .revision;
    let unreadable_before = fs::read(unreadable_dir.path().join("Alpha.md")).unwrap();
    assert!(
        unreadable_session
            .saved_view_write_back(connect_request("Alpha.md", "Bravo.md", unreadable_base,))
            .is_err()
    );
    assert_eq!(
        fs::read(unreadable_dir.path().join("Alpha.md")).unwrap(),
        unreadable_before
    );

    let evicted_dir = tempfile::tempdir().unwrap();
    write_connect_fixture(&evicted_dir, b"Alpha.\n", "Bravo.md");
    let (_index, evicted_session, _events) = open(&evicted_dir);
    let evicted_base = evicted_session
        .read_note_source("Alpha.md")
        .unwrap()
        .revision;
    let mut unavailable = crate::vault::Vault::open(evicted_dir.path()).unwrap();
    unavailable.mark_unavailable_for_test("Alpha.md");
    *evicted_session.shared.vault.write().unwrap() = Arc::new(unavailable);
    fs::remove_file(evicted_dir.path().join("Alpha.md")).unwrap();

    assert!(matches!(
        evicted_session.saved_view_write_back(connect_request(
            "Alpha.md",
            "Bravo.md",
            evicted_base,
        )),
        Err(Error::FileUnavailable(_))
    ));
    assert!(!evicted_dir.path().join("Alpha.md").exists());
}

#[test]
fn racing_saved_view_connections_do_not_overwrite_each_other() {
    let dir = tempfile::tempdir().unwrap();
    write_connect_fixture(&dir, b"Alpha.\n", "Bravo.md");
    fs::write(dir.path().join("Charlie.md"), "Other target.\n").unwrap();
    let (_index, session, _events) = open(&dir);
    let base = session.read_note_source("Alpha.md").unwrap().revision;
    let barrier = std::sync::Barrier::new(3);

    let (left, right) = std::thread::scope(|scope| {
        let left_barrier = &barrier;
        let left_session = &session;
        let left_base = base.clone();
        let left = scope.spawn(move || {
            left_barrier.wait();
            left_session
                .saved_view_write_back(connect_request("Alpha.md", "Bravo.md", left_base))
                .unwrap()
        });
        let right_barrier = &barrier;
        let right_session = &session;
        let right = scope.spawn(move || {
            right_barrier.wait();
            right_session
                .saved_view_write_back(connect_request("Alpha.md", "Charlie.md", base))
                .unwrap()
        });
        barrier.wait();
        (left.join().unwrap(), right.join().unwrap())
    });

    let outcomes = [left, right];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(
                outcome,
                crate::views::SavedViewWriteBackOutcome::Saved { .. }
            ))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(
                outcome,
                crate::views::SavedViewWriteBackOutcome::Conflict { .. }
            ))
            .count(),
        1
    );
    let written = fs::read_to_string(dir.path().join("Alpha.md")).unwrap();
    assert_ne!(
        written.contains("[[Bravo]]"),
        written.contains("[[Charlie]]")
    );
}

#[test]
fn cardinality_one_connect_requires_confirmation_and_rechecks_the_seen_value() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::write(
        dir.path().join(".notes-app/views/entry.json"),
        r#"{
              "id":"entry","name":"Entry","kind":"board","source":"notes",
              "group_by":"related",
              "on_connect":{"predicate":"related"}
            }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"related":{"cardinality":"one"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "---\nrelated: '[[Bravo]]'\n---\nEntry.\n",
    )
    .unwrap();
    fs::write(dir.path().join("Bravo.md"), "Bravo.\n").unwrap();
    fs::write(dir.path().join("item.md"), "Item.\n").unwrap();

    let (_index_dir, session, _events) = open(&dir);
    let source = session.read_note_source("Alpha.md").unwrap();
    let request = |base, replace_of| crate::views::SavedViewWriteBack::Connect {
        view_id: "entry".into(),
        source_path: "Alpha.md".into(),
        target_path: "item.md".into(),
        base,
        target: PropertyTarget::File,
        predicate: "related".into(),
        replace_of,
        replace_app_revision: None,
        confirmed_domain_range: None,
    };
    let first = session
        .saved_view_write_back(request(source.revision.clone(), None))
        .unwrap();
    assert!(matches!(
        first,
        crate::views::SavedViewWriteBackOutcome::ConfirmationRequired {
            existing: Value::String(ref value),
            app_revision: None,
        } if value == "[[Bravo]]"
    ));
    assert_eq!(
        fs::read_to_string(dir.path().join("Alpha.md")).unwrap(),
        "---\nrelated: '[[Bravo]]'\n---\nEntry.\n"
    );

    let confirmed = session
        .saved_view_write_back(request(
            source.revision.clone(),
            Some(Value::String("[[Bravo]]".into())),
        ))
        .unwrap();
    assert!(matches!(
        confirmed,
        crate::views::SavedViewWriteBackOutcome::Saved { .. }
    ));
    assert!(
        fs::read_to_string(dir.path().join("Alpha.md"))
            .unwrap()
            .contains("[[item]]")
    );

    fs::write(
        dir.path().join("Alpha.md"),
        "---\nrelated: '[[Bravo]]'\n---\nEntry.\n",
    )
    .unwrap();
    session.enqueue(Job::Reconcile);
    session.wait_for_index_barrier().unwrap();
    let changed = session.read_note_source("Alpha.md").unwrap();
    let stale = session
        .saved_view_write_back(request(
            changed.revision,
            Some(Value::String("[[item]]".into())),
        ))
        .unwrap();
    assert!(matches!(
        stale,
        crate::views::SavedViewWriteBackOutcome::Conflict {
            disk: None,
            reason: Some(_),
        }
    ));
    assert!(
        fs::read_to_string(dir.path().join("Alpha.md"))
            .unwrap()
            .contains("[[Bravo]]")
    );
}

#[test]
fn tree_connect_defaults_to_its_predicate_and_app_storage_stays_out_of_markdown() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/views/tree.json"),
        r#"{
              "id":"tree","name":"Tree","kind":"tree","source":"notes",
              "tree":{"predicate":"relation_a","dir":"outgoing","depth":4}
            }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"relation_a":{"cardinality":"many"}}"#,
    )
    .unwrap();
    fs::write(
            dir.path().join(".notes-app/schemas/fixture.schema.json"),
            r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{"relation_a":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}},"x-notes":{"storage":"app"}}}
            }"#,
        )
        .unwrap();
    fs::write(dir.path().join("A.md"), "A note.\n").unwrap();
    fs::write(dir.path().join("B.md"), "B note.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let source = session.read_note_source("A.md").unwrap();
    let outcome = session
        .saved_view_write_back(crate::views::SavedViewWriteBack::Connect {
            view_id: "tree".into(),
            source_path: "A.md".into(),
            target_path: "B.md".into(),
            base: source.revision.clone(),
            target: PropertyTarget::File,
            predicate: "relation_a".into(),
            replace_of: None,
            replace_app_revision: None,
            confirmed_domain_range: None,
        })
        .unwrap();
    assert!(matches!(
        outcome,
        crate::views::SavedViewWriteBackOutcome::Saved { .. }
    ));
    assert_eq!(
        fs::read_to_string(dir.path().join("A.md")).unwrap(),
        "A note.\n"
    );
    assert_eq!(
        session.app_property("A.md", "relation_a").unwrap().value,
        Some(Value::Array(vec![Value::String("[[B]]".into())]))
    );
}

#[test]
fn cardinality_one_app_connect_rechecks_value_and_catalog_heads_after_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/views/tree.json"),
        r#"{
              "id":"tree","name":"Tree","kind":"tree","source":"notes",
              "tree":{"predicate":"related","dir":"outgoing","depth":4}
            }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"related":{"cardinality":"one"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/entry.schema.json"),
        r#"{
              "$id":"entry_schema",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{"related":{"type":"string","x-notes":{"kind":"link","storage":"app"}}}
            }"#,
    )
    .unwrap();
    fs::write(dir.path().join("Alpha.md"), "Alpha.\n").unwrap();
    fs::write(dir.path().join("Bravo.md"), "Bravo.\n").unwrap();
    fs::write(dir.path().join("item.md"), "Item.\n").unwrap();

    let (_index_dir, session, _events) = open(&dir);
    let source = session.read_note_source("Alpha.md").unwrap();
    let app_state = session
        .set_app_property(
            "Alpha.md",
            "related",
            Value::String("[[Bravo]]".into()),
            &[],
        )
        .unwrap();
    let request = |target_path: &str,
                   replace_of: Option<Value>,
                   replace_app_revision: Option<Vec<String>>| {
        crate::views::SavedViewWriteBack::Connect {
            view_id: "tree".into(),
            source_path: "Alpha.md".into(),
            target_path: target_path.into(),
            base: source.revision.clone(),
            target: PropertyTarget::File,
            predicate: "related".into(),
            replace_of,
            replace_app_revision,
            confirmed_domain_range: None,
        }
    };
    let confirmation = session
        .saved_view_write_back(request("item.md", None, None))
        .unwrap();
    assert!(matches!(
        confirmation,
        crate::views::SavedViewWriteBackOutcome::ConfirmationRequired {
            existing: Value::String(ref value),
            app_revision: Some(ref heads),
        } if value == "[[Bravo]]" && heads == &app_state.heads
    ));

    let saved = session
        .saved_view_write_back(request(
            "item.md",
            Some(Value::String("[[Bravo]]".into())),
            Some(app_state.heads.clone()),
        ))
        .unwrap();
    assert!(matches!(
        saved,
        crate::views::SavedViewWriteBackOutcome::Saved { .. }
    ));
    let replaced = session.app_property("Alpha.md", "related").unwrap();
    assert_eq!(replaced.value, Some(Value::String("[[item]]".into())));

    let second_confirmation = session
        .saved_view_write_back(request("Bravo.md", None, None))
        .unwrap();
    let heads_seen = match second_confirmation {
        crate::views::SavedViewWriteBackOutcome::ConfirmationRequired {
            existing: Value::String(value),
            app_revision: Some(heads),
        } => {
            assert_eq!(value, "[[item]]");
            heads
        }
        other => panic!("expected replacement confirmation, got {other:?}"),
    };
    let changed = session
        .set_app_property(
            "Alpha.md",
            "related",
            Value::String("[[Bravo]]".into()),
            &heads_seen,
        )
        .unwrap();
    let stale = session
        .saved_view_write_back(request(
            "Bravo.md",
            Some(Value::String("[[item]]".into())),
            Some(heads_seen),
        ))
        .unwrap();
    assert!(matches!(
        stale,
        crate::views::SavedViewWriteBackOutcome::Conflict {
            disk: None,
            reason: Some(_),
        }
    ));
    assert_eq!(
        session.app_property("Alpha.md", "related").unwrap().heads,
        changed.heads
    );
}

#[test]
fn declared_sync_root_is_reported_by_session_startup() {
    let temporary = tempfile::tempdir().unwrap();
    let vault = temporary.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("entry.md"), "# Entry\n").unwrap();

    let declared_root = temporary.path().join("group");
    let index_dir = declared_root.join("app-data");
    let settings_dir = temporary.path().join("settings");
    fs::create_dir_all(&index_dir).unwrap();
    fs::create_dir_all(&settings_dir).unwrap();
    let declared_root = declared_root.canonicalize().unwrap();
    let index_dir = index_dir.canonicalize().unwrap();
    let declared_root_text = declared_root.display().to_string();
    fs::write(
        settings_dir.join(crate::storage::SYNC_SETTINGS_FILE),
        serde_json::to_vec(&serde_json::json!({
            "sync_roots": [declared_root_text],
        }))
        .unwrap(),
    )
    .unwrap();

    let storage = SessionStorage {
        data_dir: index_dir.clone(),
        settings_dir: Some(settings_dir),
        ..SessionStorage::default()
    };
    let error = VaultSession::open_with(&vault, &storage, |_| {})
        .err()
        .expect("an index folder inside a declared sync root is refused");

    assert!(
        matches!(&error, crate::Error::IndexInSyncRoot(dir, root) if *dir == index_dir && *root == declared_root),
        "{error}"
    );
    assert!(fs::read_dir(&index_dir).unwrap().next().is_none());
}

#[test]
fn schema_validation_diagnostics_do_not_block_revision_checked_saves() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
            dir.path().join("A.md"),
            "---\nfixture_class: fixture_value\nfixture_field: 1\nfixture_state: value_active\n---\nBody.\n",
        )
        .unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/fixture.json"),
        r#"{
              "$id":"fixture_schema",
              "x-notes":{
                "match":[{"property":"fixture_class","equals":"fixture_value"}],
                "shapes":[{
                  "requires_if":{
                    "when":"property(\"fixture_state\") == \"value_active\"",
                    "require":["fixture_owner"]
                  }
                }]
              },
              "type":"object",
              "required":["fixture_field"],
              "properties":{"fixture_field":{"type":"number","minimum":10}}
            }"#,
    )
    .unwrap();
    let (_index, session, events) = open(&dir);
    let file = session.vault().read_note("A.md").unwrap();
    assert!(matches!(
            session
                .save_note(
                    "A.md",
                    "---\nfixture_class: fixture_value\nfixture_field: 2\nfixture_state: value_active\n---\nBody.\n",
                    &file.revision
                )
                .unwrap(),
            SaveOutcome::Saved { .. }
        ));

    loop {
        let batch = events
            .recv_timeout(Duration::from_secs(5))
            .expect("saved revision is indexed");
        if batch
            .iter()
            .any(|event| matches!(event, VaultEvent::NoteSaved { path, .. } if path == "A.md"))
        {
            break;
        }
    }
    assert_eq!(session.note_schema_ids("A.md").unwrap(), ["fixture_schema"]);
    let inspector = session
        .property_inspector("A.md", None, None, "2026-12-07")
        .unwrap();
    assert!(
        inspector
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.key.as_deref() == Some("fixture_field"))
    );
    assert!(inspector.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "shape_requires_if" && diagnostic.key.as_deref() == Some("fixture_owner")
    }));
}

#[test]
fn workspace_problems_aggregate_active_vault_schema_shape_and_rule_issues() {
    let dir = tempfile::tempdir().unwrap();
    let schemas = dir.path().join(".notes-app/schemas");
    let rules = dir.path().join(".notes-app/rules");
    fs::create_dir_all(&schemas).unwrap();
    fs::create_dir_all(&rules).unwrap();
    fs::write(
            dir.path().join("A.md"),
            "---\nfixture_class: fixture_value\nfixture_field: 1\nfixture_state: value_active\nfield_measure: text\n---\nEntry.\n",
        )
        .unwrap();
    fs::write(dir.path().join("broken.md"), "---\nfield: [\n---\n").unwrap();
    fs::write(
        schemas.join("fixture.schema.json"),
        r#"{
              "$id":"fixture_schema",
              "$defs":{"note":{"type":"object"}},
              "x-notes":{
                "match":[{"property":"fixture_class","equals":"fixture_value"}],
                "shapes":[{
                  "requires_if":{
                    "when":"property(\"fixture_state\") == \"value_active\"",
                    "require":["fixture_owner"]
                  }
                }]
              },
              "type":"object",
              "required":["fixture_field"],
              "properties":{"fixture_field":{"type":"number","minimum":10}}
            }"#,
    )
    .unwrap();
    fs::write(
            rules.join("broken.toml"),
            "[[derive]]\nid = 'broken_rule'\nwhen = 'incoming_count(\"absent\") > 0'\nset = { field_bad = 'ready' }\n",
        )
        .unwrap();
    fs::write(
            rules.join("runtime.toml"),
            "[[derive]]\nid = 'measure_rule'\nwhen = 'property(\"field_measure\") + 1 > 2'\nset = { field_computed = 'ready' }\n",
        )
        .unwrap();

    let layouts = dir.path().join(".notes-app/layouts");
    fs::create_dir_all(&layouts).unwrap();
    fs::write(layouts.join("broken.json"), "{").unwrap();
    fs::write(
        layouts.join("main.json"),
        r#"{"format":2,"id":"main","root":{"tabs":[{"kind":"editor","name":""}]}}"#,
    )
    .unwrap();

    let (_index_dir, session, _events) = open(&dir);
    let problems = session.workspace_problems("2026-12-12").unwrap();
    let has = |code: &str, path: &str| {
        problems
            .iter()
            .any(|problem| problem.code == code && problem.path == path)
    };

    assert!(has("invalid_frontmatter", "broken.md"), "{problems:?}");
    assert!(
        has("layout_file_invalid", ".notes-app/layouts/broken.json"),
        "{problems:?}"
    );
    assert!(
        has("layout_panel_name_invalid", ".notes-app/layouts/main.json"),
        "{problems:?}"
    );
    assert!(has("shape_requires_if", "A.md"), "{problems:?}");
    assert!(
        has(
            "unsupported_schema_keyword_info",
            ".notes-app/schemas/fixture.schema.json"
        ),
        "{problems:?}"
    );
    assert!(
        has("rule_compile_error", ".notes-app/rules/broken.toml"),
        "{problems:?}"
    );
    assert!(
        problems.iter().any(|problem| {
            problem.code == "rule_runtime_failure"
                && problem.path == ".notes-app/rules/runtime.toml"
                && problem.severity == Some(crate::metadata::DiagnosticSeverity::Warning)
        }),
        "{problems:?}"
    );
}

#[test]
fn structured_property_writes_refuse_unrepresentable_placements_without_touching_text() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    let source = "---\nfield_inline: value_a\n---\n# Alpha\nfield_frontmatter:: value_b\n";
    fs::write(dir.path().join("item.md"), source).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/fixture.schema.json"),
        r#"{
              "$id":"fixture_schema",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{
                "field_inline":{"type":"string","x-notes":{"placement":"inline"}},
                "field_frontmatter":{"type":"string","x-notes":{"placement":"frontmatter"}}
              }
            }"#,
    )
    .unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let file = session.vault().read_note("item.md").unwrap();
    assert!(
        session
            .patch_property(
                "item.md",
                &file.revision,
                PropertyTarget::File,
                "field_inline",
                PropertyPatch::Set(Value::String("value_c".into())),
            )
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("item.md")).unwrap(),
        source
    );

    let block = session.blocks("item.md").unwrap().blocks[0]
        .block
        .block_id
        .clone();
    assert!(
        session
            .patch_property(
                "item.md",
                &file.revision,
                PropertyTarget::Block(block),
                "field_frontmatter",
                PropertyPatch::Set(Value::String("value_c".into())),
            )
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("item.md")).unwrap(),
        source
    );
}

#[test]
fn layered_cloud_and_syncthing_roots_produce_a_vault_warning() {
    let cloud = tempfile::tempdir().unwrap();
    let vault = cloud.path().join("Vault");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(cloud.path().join(".stfolder")).unwrap();
    let warning = layered_sync_diagnostic(&vault, &[cloud.path().to_path_buf()])
        .expect("a layered sync root warning");
    assert_eq!(warning.kind, crate::vault::DiagnosticKind::LayeredSync);
    assert!(warning.message.contains("Eviction can be propagated"));
}

#[test]
fn same_size_conflict_copies_are_reported_only_when_indexed_content_differs() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Note.md"), "abc").unwrap();
    fs::write(dir.path().join("Note-PC.md"), "xyz").unwrap();
    fs::write(dir.path().join("Same.md"), "abc").unwrap();
    fs::write(dir.path().join("Same-PC.md"), "abc").unwrap();
    let (_index, session, _events) = open(&dir);
    let flagged = session
        .diagnostics()
        .into_iter()
        .filter(|diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::ConflictCopy)
        .map(|diagnostic| diagnostic.path)
        .collect::<Vec<_>>();
    assert_eq!(flagged, ["Note-PC.md"]);
    let conflicts = session.workspace_conflicts().unwrap();
    let sync_copies = conflicts
        .into_iter()
        .filter_map(|conflict| match conflict {
            crate::metadata::WorkspaceConflict::SyncCopy { copy, .. } => Some(copy),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(sync_copies, ["Note-PC.md"]);
}

#[test]
fn explicit_app_watch_paths_are_visible_but_other_hidden_paths_stay_ignored() {
    let root = tempfile::tempdir().unwrap();
    let allowed = [
        ".notes-app/schemas/a.json",
        ".notes-app/predicates.json",
        ".notes-app/tasks.json",
        ".notes-app/catalog/device/1.ndjson",
        ".notes-app/rules/a.toml",
        ".notes-app/views/a.json",
        ".notes-app/layouts/a.json",
        ".notes-app/keymap.json",
        ".notes-app/migrations/a.json",
        ".notes-app/contexts/a.json",
        ".notes-app/themes/a.json",
        ".notes-app/materializations/a.json",
        ".notes-app/yrs/a.log",
    ];
    for path in allowed {
        assert!(
            !is_hidden_below(root.path(), &root.path().join(path)),
            "{path} should be watched"
        );
    }
    for path in [
        ".notes-app/schemas/item.schema.json",
        ".notes-app/schemas",
        ".notes-app/rules/10-status.toml",
        ".notes-app/rules",
        ".notes-app/predicates.json",
    ] {
        assert!(
            is_rule_vocabulary_path(path),
            "{path} must refresh W3 rules"
        );
    }
    assert!(!is_rule_vocabulary_path(".notes-app/rules/.10-status.tmp"));
    assert!(!is_rule_vocabulary_path(".notes-app/schemas/item.json"));
    assert!(is_hidden_below(
        root.path(),
        &root.path().join(".notes-app/other/settings.json")
    ));
    assert!(is_hidden_below(
        root.path(),
        &root.path().join(".obsidian/app.json")
    ));
    assert!(is_hidden_below(
        root.path(),
        &root.path().join(".notes-app/views/.a.123.tmp")
    ));
}

#[test]
fn an_external_layout_edit_notifies_the_open_session_for_reload() {
    let dir = tempfile::tempdir().unwrap();
    let layouts = dir.path().join(".notes-app/layouts");
    fs::create_dir_all(&layouts).unwrap();
    let path = layouts.join("Alpha.json");
    let write = |name: &str| {
        fs::write(
                &path,
                format!(
                    r#"{{"format":2,"id":"Alpha","name":"{name}","root":{{"tabs":[{{"id":"item","name":"item","kind":"list","source":{{"focus":true}},"follow_focus":true}}]}}}}"#
                ),
            )
            .unwrap();
    };
    write("Alpha");
    let (_index_dir, session, events) = open(&dir);
    session.watch().unwrap();
    write("Bravo");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut notified = false;
    while Instant::now() < deadline {
        if let Ok(batch) = events.recv_timeout(Duration::from_millis(100))
            && batch
                .iter()
                .any(|event| matches!(event, VaultEvent::LayoutsChanged))
        {
            notified = true;
            break;
        }
    }
    assert!(
        notified,
        "the changed layout should request a registry reload"
    );
    assert_eq!(
        session.layouts().get("Alpha").unwrap().spec.name.as_deref(),
        Some("Bravo")
    );
}

/// Makes one new settings file of every kind that is created by name, and returns their paths.
fn create_settings_files(root: &Path, session: &VaultSession) -> Vec<std::path::PathBuf> {
    session
        .save_layout(crate::layouts::LayoutSaveRequest {
            id: "Alpha".into(),
            raw: serde_json::json!({ "format": 2, "id": "Alpha", "root": { "tabs": [] } }),
            expected_hash: None,
        })
        .unwrap();
    let view = serde_json::json!({
        "id": "item", "name": "Item", "kind": "list", "source": "notes", "fields": []
    });
    session
        .save_saved_view(crate::views::SavedViewSaveRequest {
            view: serde_json::from_value(view).unwrap(),
            expected_hash: None,
        })
        .unwrap();
    session
        .define_type(&item_type("item", TypeMatch::Folder("Items".into())))
        .unwrap();
    session
        .define_relation("linked", &inverse_draft("linked_from"), None)
        .unwrap();
    session
        .concept_add(&NewConcept {
            new_scheme: Some("Topics".into()),
            ..new_concept("Entry", "topics", "entry", None)
        })
        .unwrap();
    [
        "layouts/Alpha.json",
        "views/item.json",
        "schemas/item.schema.json",
        "predicates.json",
        "schemes/topics.json",
        "concepts/topics.ndjson",
    ]
    .map(|path| root.join(".notes-app").join(path))
    .into()
}

#[test]
fn a_settings_file_the_app_creates_is_not_reported_as_an_outside_change() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
    let keymap = dir.path().join(".notes-app/keymap.json");
    fs::write(&keymap, "[]").unwrap();
    let (_index_dir, session, events) = open(&dir);
    session.watch().unwrap();

    for path in create_settings_files(dir.path(), &session) {
        assert!(
            crate::write_token::is_own_write(&path),
            "{} looks like someone else's file",
            path.display()
        );
    }

    // Someone else's edit, made last, is the first change the watcher reports.
    fs::write(&keymap, "[ ]").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "the outside edit is reported");
        for event in events
            .recv_timeout(Duration::from_millis(100))
            .unwrap_or_default()
        {
            match event {
                VaultEvent::LayoutsChanged => panic!("the app's own layout was reported"),
                VaultEvent::KeymapChanged => return,
                _ => {}
            }
        }
    }
}

#[test]
fn settings_files_are_created_on_a_disk_without_hard_links() {
    let dir = tempfile::tempdir().unwrap();
    crate::write_token::NO_HARD_LINKS.set(true);
    let (_index_dir, session, _events) = open(&dir);
    for path in create_settings_files(dir.path(), &session) {
        assert!(path.is_file(), "{}", path.display());
    }
    // A name that is taken is still refused there, and the file in it stays.
    let path = dir.path().join(".notes-app/views/item.json");
    let before = fs::read(&path).unwrap();
    let taken = crate::write_token::write_new_atomic(&path, b"other").unwrap_err();
    assert_eq!(taken.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&path).unwrap(), before);
    crate::write_token::NO_HARD_LINKS.set(false);
}

#[test]
fn an_external_keymap_edit_notifies_the_open_session_for_reload() {
    let dir = tempfile::tempdir().unwrap();
    let app_data = dir.path().join(".notes-app");
    fs::create_dir_all(&app_data).unwrap();
    let path = app_data.join("keymap.json");
    let write = |command: &str| {
        fs::write(
            &path,
            format!(r#"[{{"key":"Mod-p","command":"{command}"}}]"#),
        )
        .unwrap();
    };
    write("command-a");
    let (_index_dir, session, events) = open(&dir);
    assert_eq!(
        session.keymap().bindings[0].command.as_deref(),
        Some("command-a")
    );
    session.watch().unwrap();
    write("command-b");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut notified = false;
    while Instant::now() < deadline {
        if let Ok(batch) = events.recv_timeout(Duration::from_millis(100))
            && batch
                .iter()
                .any(|event| matches!(event, VaultEvent::KeymapChanged))
        {
            notified = true;
            break;
        }
    }
    assert!(notified, "the changed keymap should request a reload");
    assert_eq!(
        session.keymap().bindings[0].command.as_deref(),
        Some("command-b")
    );
}

#[test]
fn an_external_theme_binding_edit_notifies_the_open_session_for_reload() {
    let dir = tempfile::tempdir().unwrap();
    let themes = dir.path().join(".notes-app/themes");
    fs::create_dir_all(&themes).unwrap();
    let path = themes.join("bindings.json");
    let write = |theme: &str| {
        fs::write(&path, format!(r#"{{"default":"{theme}"}}"#)).unwrap();
    };
    write("Alpha");
    let (_index_dir, session, events) = open(&dir);
    session.watch().unwrap();
    write("Bravo");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut notified = false;
    while Instant::now() < deadline {
        if let Ok(batch) = events.recv_timeout(Duration::from_millis(100))
            && batch
                .iter()
                .any(|event| matches!(event, VaultEvent::ThemesChanged))
        {
            notified = true;
            break;
        }
    }
    assert!(
        notified,
        "the changed theme binding should request a reload"
    );
}

#[test]
fn an_external_theme_token_edit_notifies_the_open_session_for_reload() {
    let dir = tempfile::tempdir().unwrap();
    let themes = dir.path().join(".notes-app/themes");
    fs::create_dir_all(&themes).unwrap();
    let path = themes.join("Alpha.tokens.json");
    let write = |name: &str| {
        fs::write(
            &path,
            format!(r#"{{"id":"Alpha","name":"{name}","tokens":{{}}}}"#),
        )
        .unwrap();
    };
    write("Alpha");
    let (_index_dir, session, events) = open(&dir);
    session.watch().unwrap();
    write("Bravo");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut notified = false;
    while Instant::now() < deadline {
        if let Ok(batch) = events.recv_timeout(Duration::from_millis(100))
            && batch
                .iter()
                .any(|event| matches!(event, VaultEvent::ThemesChanged))
        {
            notified = true;
            break;
        }
    }
    assert!(notified, "the changed theme tokens should request a reload");
}

#[test]
fn writer_truncates_wal_after_an_idle_index_batch() {
    let dir = sample();
    let (index_dir, session, _rx) = open(&dir);
    let source = session.read_note_source("A note.md").unwrap();
    session
        .save_note("A note.md", "# A\nupdated", &source.revision)
        .unwrap();
    session.wait_for_index_barrier().unwrap();

    let _ = &index_dir;
    let database = session.store_dir().unwrap().join(INDEX_FILE);
    let wal = database.with_extension("sqlite-wal");
    assert_eq!(fs::metadata(wal).unwrap().len(), 0);
}

fn move_session(
    dir: &tempfile::TempDir,
) -> (
    tempfile::TempDir,
    VaultSession,
    crate::index::BlockRef,
    Revision,
    Revision,
) {
    fs::write(
        dir.path().join("Source.md"),
        "Before.\n\nMoved paragraph ^block-a\n",
    )
    .unwrap();
    fs::write(dir.path().join("Destination.md"), "Destination.\n").unwrap();
    let (index_dir, session, _rx) = open(dir);
    let vault = session.vault();
    let source_file = vault.read_note("Source.md").unwrap();
    let source_text = source_file.text().unwrap();
    let analysis = analyze(source_text);
    let fingerprints = block_fingerprints("Source.md", source_text, &analysis);
    let ordinal = analysis
        .blocks
        .iter()
        .position(|block| block.anchor.as_deref() == Some("block-a"))
        .unwrap();
    let block_id = session
        .shared
        .catalog
        .mint_identity(&fingerprints[ordinal])
        .unwrap();
    let destination_revision = vault.read_note("Destination.md").unwrap().revision;
    (
        index_dir,
        session,
        crate::index::BlockRef {
            note: "Source.md".into(),
            block_id,
        },
        source_file.revision,
        destination_revision,
    )
}

fn schema_file(root: &Path) -> PathBuf {
    let dir = root.join(".notes-app/schemas");
    fs::create_dir_all(&dir).unwrap();
    dir.join("fixture_schema.schema.json")
}

#[test]
fn the_index_must_not_live_inside_the_vault() {
    let dir = sample();
    let inside = dir.path().join("cache").join("index");
    assert!(matches!(
        VaultSession::open(dir.path(), &inside, |_| {}),
        Err(Error::IndexInsideVault(_))
    ));
    // Refused before anything is created in the vault.
    assert!(!dir.path().join("cache").exists());
    assert!(!dir.path().join(".notes-app/vault.json").exists());
}

#[test]
fn writable_index_and_draft_paths_are_derived_outside_the_vault() {
    let dir = sample();
    let (_index_dir, session, _events) = open(&dir);
    let store_dir = session.store_dir().expect("writable vault has a store");

    assert!(!store_dir.starts_with(dir.path()));
    assert!(!store_dir.join(INDEX_FILE).starts_with(dir.path()));
    assert!(!store_dir.join("drafts.sqlite").starts_with(dir.path()));
}

#[test]
fn schema_adoption_checks_both_hashes_and_replaces_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let path = schema_file(dir.path());
    let active = br#"{"$id":"fixture_schema","title":"one"}"#;
    fs::write(&path, active).unwrap();
    let (index_dir, session, events) = open(&dir);
    let initial = session.schema_status().unwrap();
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].schema_id, "fixture_schema");
    assert_eq!(initial[0].state, crate::metadata::SchemaState::InSync);

    let changed = br#"{"$id":"fixture_schema","title":"two"}"#;
    fs::write(&path, changed).unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();
    assert!(events.try_iter().flatten().any(|event| {
        matches!(event, VaultEvent::SchemaStatusUpdated { statuses }
                if statuses.iter().any(|status| status.schema_id == "fixture_schema"))
    }));
    let indexed = session.schema_status().unwrap();
    let active_hash = indexed[0].active_hash.clone().unwrap();
    let working_hash = indexed[0].working_hash.clone().unwrap();
    assert_eq!(indexed[0].state, crate::metadata::SchemaState::InSync);

    let divergent = br#"{"$id":"fixture_schema","title":"local edit"}"#;
    fs::write(&path, divergent).unwrap();
    let status = session.schema_status().unwrap().remove(0);
    let divergent_hash = blake3::hash(divergent).to_hex().to_string();
    assert_eq!(status.state, crate::metadata::SchemaState::WorkingDiffers);
    assert_eq!(
        status.working_hash.as_deref(),
        Some(divergent_hash.as_str())
    );

    let outcome = session
        .schema_adopt_active("fixture_schema", Some(&active_hash), Some(&divergent_hash))
        .unwrap();
    assert!(matches!(
        outcome,
        crate::metadata::SchemaOutcome::Done { status }
            if status.state == crate::metadata::SchemaState::InSync
                && status.working_hash.as_deref() == Some(working_hash.as_str())
    ));
    assert_eq!(fs::read(path).unwrap(), changed);

    let stale = session
        .schema_adopt_active("fixture_schema", Some(&active_hash), Some(&divergent_hash))
        .unwrap();
    assert!(matches!(
        stale,
        crate::metadata::SchemaOutcome::Stale { .. }
    ));
    assert_eq!(fs::read(schema_file(dir.path())).unwrap(), changed);
    drop(session);
    drop(index_dir);
}

#[test]
fn unsupported_schema_keywords_are_reported_once_as_info_on_the_schema_file() {
    let dir = tempfile::tempdir().unwrap();
    let schema_dir = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schema_dir).unwrap();
    let path = schema_dir.join("Alpha.schema.json");
    fs::write(
        &path,
        r##"{
              "$schema":"https://json-schema.org/draft/2020-12/schema",
              "$id":"Alpha",
              "$ref":"#/$defs/status",
              "$defs":{"status":{"type":"boolean"}},
              "allOf":[{"type":"number"}],
              "anyOf":[{"type":"string"}],
              "oneOf":[{"type":"boolean"}],
              "not":{"type":"number"},
              "additionalProperties":false,
              "patternProperties":{"^x":{"type":"number"}},
              "dependentRequired":{"status":["owner"]},
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{
                "status":{
                  "type":"string",
                  "$ref":"#/$defs/status",
                  "allOf":[{"type":"boolean"}],
                  "not":{"type":"number"},
                  "additionalProperties":false
                }
              }
            }"##,
    )
    .unwrap();
    fs::write(dir.path().join("Alpha.md"), "status:: Alpha\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);

    let status = session
        .schema_status()
        .unwrap()
        .into_iter()
        .find(|status| status.schema_id == "Alpha")
        .unwrap();
    assert_eq!(status.path, ".notes-app/schemas/Alpha.schema.json");
    assert_eq!(status.diagnostics.len(), 1, "{status:?}");
    assert_eq!(
        status.diagnostics[0].code,
        "unsupported_schema_keyword_info"
    );
    assert_eq!(
        status.diagnostics[0].message,
        "Unsupported JSON Schema keywords are ignored: $defs, $ref, additionalProperties, allOf, anyOf, dependentRequired, not, oneOf, patternProperties."
    );
    assert_eq!(
        status.diagnostics[0].severity,
        crate::metadata::SchemaSeverity::Info
    );

    let inspector = session
        .property_inspector("Alpha.md", None, None, "2026-12-07")
        .unwrap();
    assert_eq!(
        inspector
            .fields
            .iter()
            .find(|field| field.key == "status")
            .unwrap()
            .value_type,
        crate::metadata::PropertyType::Text
    );
    assert!(inspector.diagnostics.is_empty());
}

#[test]
fn schema_const_limits_the_control_and_reports_without_blocking_save() {
    let dir = tempfile::tempdir().unwrap();
    let schema_dir = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schema_dir).unwrap();
    fs::write(
        schema_dir.join("Alpha.schema.json"),
        r#"{
              "$id":"Alpha",
              "x-notes":{"match":[{"folder":"**"}]},
              "properties":{"status":{"type":"string","const":"Alpha"}}
            }"#,
    )
    .unwrap();
    fs::write(dir.path().join("Alpha.md"), "status:: Alpha\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);

    let initial = session
        .property_inspector("Alpha.md", None, None, "2026-12-07")
        .unwrap();
    let field = initial
        .fields
        .iter()
        .find(|field| field.key == "status")
        .unwrap();
    assert_eq!(field.enum_values, [serde_json::json!("Alpha")]);

    let file = session.vault().read_note("Alpha.md").unwrap();
    assert!(matches!(
        session
            .save_note("Alpha.md", "status:: Bravo\n", &file.revision)
            .unwrap(),
        crate::note::SaveOutcome::Saved { .. }
    ));
    session.wait_for_index_barrier().unwrap();
    let updated = session
        .property_inspector("Alpha.md", None, None, "2026-12-07")
        .unwrap();
    assert!(updated.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "property_const" && diagnostic.key.as_deref() == Some("status")
    }));
}

#[test]
fn keeping_working_schema_resolves_all_current_heads_and_rejects_duplicates() {
    let dir = tempfile::tempdir().unwrap();
    let path = schema_file(dir.path());
    let base = br#"{"$id":"fixture_schema","title":"base"}"#;
    fs::write(&path, base).unwrap();
    let (index_dir, session, _events) = open(&dir);
    let base_hash = blake3::hash(base).to_hex().to_string();
    let left = br#"{"$id":"fixture_schema","title":"left"}"#;
    let right = br#"{"$id":"fixture_schema","title":"right"}"#;
    session
        .shared
        .catalog
        .store_schema_version("fixture_schema", left, std::slice::from_ref(&base_hash))
        .unwrap();
    let other_local = tempfile::tempdir().unwrap();
    let other = Catalog::open(dir.path(), &other_local.path().join("catalog-device.json")).unwrap();
    other
        .store_schema_version("fixture_schema", right, std::slice::from_ref(&base_hash))
        .unwrap();
    let status = session.schema_status().unwrap().remove(0);
    assert_eq!(status.state, crate::metadata::SchemaState::Conflict);
    assert_eq!(status.heads.len(), 2);

    let resolution = session
        .schema_keep_working("fixture_schema", Some(&base_hash), &status.heads)
        .unwrap();
    assert!(matches!(
        resolution,
        crate::metadata::SchemaOutcome::Done { status }
            if status.state == crate::metadata::SchemaState::InSync
                && status.working_hash.as_deref() == Some(base_hash.as_str())
    ));

    fs::write(dir.path().join(".notes-app/schemas/duplicate.json"), base).unwrap();
    let duplicate = session.schema_status().unwrap();
    assert!(duplicate.iter().any(|status| {
        status.schema_id == "fixture_schema"
            && status
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "duplicate_schema_id")
    }));
    let error = session
        .schema_keep_working("fixture_schema", Some(&base_hash), &status.heads)
        .unwrap_err();
    assert_eq!(error.code(), "duplicate_schema_id");
    drop(session);
    drop(index_dir);
}

#[test]
fn app_saves_are_reported_as_saves_not_external_changes() {
    let dir = sample();
    let (_i, s, rx) = open(&dir);
    let base = s.vault().read_note("A note.md").unwrap().revision;
    assert!(matches!(
        s.save_note("A note.md", "# A\nsaved", &base).unwrap(),
        SaveOutcome::Saved { .. }
    ));
    let events = next(&rx);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, VaultEvent::NoteSaved { path, .. } if path == "A note.md")),
        "{events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, VaultEvent::FileChanged { .. })),
        "{events:?}"
    );
    assert_eq!(s.search("saved", 10).unwrap()[0].path, "A note.md");
}

#[test]
fn finished_move_reports_are_pruned_but_unfinished_ones_stay() {
    fn report(id: usize, finished: bool) -> BlockMoveReport {
        BlockMoveReport {
            move_id: format!("move-{id}"),
            state: crate::block_ops::BlockMoveState::Completed,
            source: "A.md".into(),
            destination: "B.md".into(),
            anchor: "x".into(),
            source_revision: None,
            destination_revision: None,
            rewritten_notes: Vec::new(),
            skipped_referrers: Vec::new(),
            pending_notes: Vec::new(),
            sweep_pending: !finished,
            sweep_error: None,
            catalog_pending: false,
            identity_error: None,
            written_hashes: Default::default(),
            sweep_written_hashes: Default::default(),
        }
    }
    let mut reports = HashMap::new();
    remember_move_report(&mut reports, report(0, false));
    for id in 1..=(FINISHED_REPORTS_KEPT * 2) {
        remember_move_report(&mut reports, report(id, true));
    }
    assert!(reports.contains_key("move-0"), "an unfinished move is kept");
    assert!(reports.contains_key(&format!("move-{}", FINISHED_REPORTS_KEPT * 2)));
    assert_eq!(reports.len(), FINISHED_REPORTS_KEPT + 1);
}

#[test]
fn index_barrier_includes_referrers_the_watcher_has_reported() {
    let dir = sample();
    let (_i, session, source, source_revision, destination_revision) = move_session(&dir);
    fs::write(dir.path().join("Referrer.md"), "[[Source#^block-a]]\n").unwrap();
    session
        .shared
        .touched
        .lock()
        .unwrap()
        .insert("Referrer.md".into());
    session.enqueue(Job::Changed);

    let plan = session
        .plan_block_move(
            &source,
            BlockMoveDestination {
                note: "Destination.md".into(),
                position: crate::block_ops::BlockMovePosition::EndOfNote,
            },
            &source_revision,
            &destination_revision,
        )
        .unwrap();
    assert!(
        plan.summary
            .referrers
            .iter()
            .any(|referrer| referrer.note == "Referrer.md")
    );
}

#[test]
fn extract_commit_rejects_an_indexed_referrer_added_after_planning() {
    let dir = sample();
    let (_i, session, source, source_revision, _destination_revision) = move_session(&dir);
    let plan = session
        .plan_block_extract(&source, None, "Fresh", &source_revision, &[])
        .unwrap();
    fs::write(dir.path().join("Referrer.md"), "Unrelated [[Source]].\n").unwrap();
    session
        .shared
        .touched
        .lock()
        .unwrap()
        .insert("Referrer.md".into());
    session.enqueue(Job::Changed);
    session.wait_for_index_barrier().unwrap();

    let error = session.commit_block_extract(plan).unwrap_err();
    assert_eq!(error.code(), "stale_plan");
    assert!(!dir.path().join("Fresh.md").exists());
    assert!(
        fs::read_to_string(dir.path().join("Source.md"))
            .unwrap()
            .contains("Moved paragraph")
    );
}

#[test]
fn commit_rejects_an_indexed_referrer_added_after_planning() {
    let dir = sample();
    let (_i, session, source, source_revision, destination_revision) = move_session(&dir);
    let plan = session
        .plan_block_move(
            &source,
            BlockMoveDestination {
                note: "Destination.md".into(),
                position: crate::block_ops::BlockMovePosition::EndOfNote,
            },
            &source_revision,
            &destination_revision,
        )
        .unwrap();
    fs::write(dir.path().join("Referrer.md"), "[[Source#^block-a]]\n").unwrap();
    session
        .shared
        .touched
        .lock()
        .unwrap()
        .insert("Referrer.md".into());
    session.enqueue(Job::Changed);
    session.wait_for_index_barrier().unwrap();

    let error = session.commit_block_move(plan).unwrap_err();
    assert_eq!(error.code(), "stale_plan");
    assert!(
        fs::read_to_string(dir.path().join("Source.md"))
            .unwrap()
            .contains("Moved paragraph")
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("Destination.md")).unwrap(),
        "Destination.\n"
    );
}

#[test]
fn background_move_sweep_rewrites_a_referrer_racing_the_commit_barrier() {
    let dir = sample();
    let (_i, session, source, source_revision, destination_revision) = move_session(&dir);
    let plan = session
        .plan_block_move(
            &source,
            BlockMoveDestination {
                note: "Destination.md".into(),
                position: crate::block_ops::BlockMovePosition::EndOfNote,
            },
            &source_revision,
            &destination_revision,
        )
        .unwrap();
    let move_id = plan.summary.move_id.clone();
    fs::write(
        dir.path().join("LateReferrer.md"),
        "See [[Source#^block-a]].\n",
    )
    .unwrap();
    // Model a writer landing just after commit's index-set recheck. The commit's
    // per-note checks still protect every note named in the reviewed plan.
    let vault = session.vault();
    let report = crate::block_ops::commit_block_move(
        &vault,
        &session.shared.catalog,
        &session.shared.journal_dir,
        plan,
    )
    .unwrap();
    session.after_block_move(&report);
    assert_eq!(report.state, crate::block_ops::BlockMoveState::Completed);
    assert!(report.sweep_pending);

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if session
            .block_move_report(&move_id)
            .is_some_and(|report| !report.sweep_pending)
        {
            break;
        }
        assert!(Instant::now() < deadline, "background sweep did not finish");
        std::thread::sleep(Duration::from_millis(20));
    }
    let referrer = fs::read_to_string(dir.path().join("LateReferrer.md")).unwrap();
    assert!(referrer.contains("[[Destination#^block-a]]"));
}

#[test]
fn catalog_failure_keeps_move_journal_until_startup_retry_and_sweep() {
    let dir = sample();
    let (index_dir, session, source, source_revision, destination_revision) = move_session(&dir);
    let plan = session
        .plan_block_move(
            &source,
            BlockMoveDestination {
                note: "Destination.md".into(),
                position: crate::block_ops::BlockMovePosition::EndOfNote,
            },
            &source_revision,
            &destination_revision,
        )
        .unwrap();
    let move_id = plan.summary.move_id.clone();
    session.shared.catalog.fail_next_append_for_test();
    let vault = session.vault();
    let first = crate::block_ops::commit_block_move(
        &vault,
        &session.shared.catalog,
        &session.shared.journal_dir,
        plan,
    )
    .unwrap();
    assert_eq!(first.state, crate::block_ops::BlockMoveState::Completed);
    assert!(first.catalog_pending);
    assert!(first.identity_error.is_none());
    assert!(first.sweep_pending);
    assert_eq!(
        session
            .incomplete_block_moves()
            .unwrap()
            .iter()
            .map(|move_| move_.move_id.as_str())
            .collect::<Vec<_>>(),
        [move_id.as_str()]
    );

    // A later failed retry is the first point where identity_error is reported.
    session.shared.catalog.fail_next_append_for_test();
    let reader = session.shared.reader.lock().unwrap();
    let retry = crate::block_ops::resume_block_move(
        &vault,
        &reader,
        &session.shared.catalog,
        &session.shared.journal_dir,
        &move_id,
    )
    .unwrap();
    assert_eq!(retry.state, crate::block_ops::BlockMoveState::Completed);
    assert!(retry.catalog_pending);
    assert!(retry.identity_error.is_some());
    drop(reader);
    drop(session);

    let (tx, _rx) = mpsc::channel();
    let reopened = VaultSession::open(dir.path(), index_dir.path(), move |events| {
        let _ = tx.send(events);
    })
    .unwrap();
    assert_eq!(reopened.recovered_block_moves.len(), 1);
    let startup_retry = &reopened.recovered_block_moves[0];
    assert_eq!(startup_retry.move_id, move_id);
    assert_eq!(
        startup_retry.state,
        crate::block_ops::BlockMoveState::Completed
    );
    assert!(!startup_retry.catalog_pending);
    assert!(startup_retry.identity_error.is_none());
    assert!(startup_retry.sweep_pending);

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let Some(report) = reopened.block_move_report(&move_id) else {
            panic!("startup recovery report disappeared");
        };
        if !report.catalog_pending && !report.sweep_pending {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "startup move sweep did not finish"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(reopened.incomplete_block_moves().unwrap().is_empty());
}

#[test]
fn app_edits_keep_generated_ids_for_the_changed_block() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("A.md"), "# Heading\n\nbefore\n").unwrap();
    let (_index, session, _events) = open(&dir);
    let old_file = session.vault().read_note("A.md").unwrap();
    let old_source = old_file.text().unwrap();
    let old_analysis = crate::markdown::analyze(old_source);
    let old_fingerprints = crate::metadata::block_fingerprints("A.md", old_source, &old_analysis);
    let paragraph_ordinal = old_analysis
        .blocks
        .iter()
        .position(|block| block.kind == "paragraph")
        .unwrap();
    // Opening mints nothing; an edit aimed at the block (here: minting it) does.
    assert_eq!(
        session
            .shared
            .catalog
            .identity_for(&old_fingerprints[paragraph_ordinal])
            .unwrap(),
        None
    );
    let identity = session
        .shared
        .catalog
        .mint_identity(&old_fingerprints[paragraph_ordinal])
        .unwrap();

    let changed = "# Heading\n\nbefore and after\n";
    assert!(matches!(
        session
            .save_note("A.md", changed, &old_file.revision)
            .unwrap(),
        SaveOutcome::Saved { .. }
    ));
    let new_analysis = crate::markdown::analyze(changed);
    let new_fingerprints = crate::metadata::block_fingerprints("A.md", changed, &new_analysis);
    assert_eq!(
        session
            .shared
            .catalog
            .identity_for(&new_fingerprints[paragraph_ordinal])
            .unwrap(),
        Some(identity)
    );
}

#[test]
fn a_catalog_failure_after_a_save_is_reported_and_does_not_hide_the_save() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("A.md"), "# Heading\n\nbefore\n").unwrap();
    let (_index, session, events) = open(&dir);
    // The gap below is a missing per-event file; segments have their own tests (D40).
    session
        .shared
        .catalog
        .set_event_layout(crate::catalog::EventLayout::PerEvent);
    let old_file = session.vault().read_note("A.md").unwrap();
    let old_source = old_file.text().unwrap();
    let fingerprints = crate::metadata::block_fingerprints(
        "A.md",
        old_source,
        &crate::markdown::analyze(old_source),
    );
    let paragraph = fingerprints
        .iter()
        .position(|fingerprint| fingerprint.kind == "paragraph")
        .unwrap();
    session
        .shared
        .catalog
        .mint_identity(&fingerprints[paragraph])
        .unwrap();

    // A later event file goes missing (a sync gap): the minted ID is still known, but
    // local event creation pauses until the gap is repaired.
    for key in ["first", "second"] {
        session
            .shared
            .catalog
            .set_app_property("note", key, 1.into(), &[])
            .unwrap();
    }
    let device = session.shared.catalog.device_id();
    let last_sequence = session
        .shared
        .catalog
        .devices()
        .into_iter()
        .find(|device_state| device_state.device_id == device)
        .unwrap()
        .last_sequence;
    let prefix = format!("{:020}-", last_sequence.saturating_sub(1));
    let gap = fs::read_dir(dir.path().join(".notes-app/catalog").join(&device))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&prefix)
        })
        .unwrap();
    fs::remove_file(gap).unwrap();
    session.shared.catalog.refresh().unwrap();
    assert!(
        !session
            .shared
            .catalog
            .sync_state()
            .incomplete_devices
            .is_empty()
    );

    let outcome = session
        .save_note("A.md", "# Heading\n\nafter\n", &old_file.revision)
        .expect("the file was written, so the save must not fail");
    assert!(matches!(outcome, SaveOutcome::Saved { .. }));
    assert_eq!(
        fs::read_to_string(dir.path().join("A.md")).unwrap(),
        "# Heading\n\nafter\n"
    );
    let mut reported = false;
    while let Ok(batch) = events.recv_timeout(Duration::from_secs(2)) {
        reported |= batch.iter().any(|event| {
            matches!(event, VaultEvent::IndexFailed { message }
                    if message.contains("A.md was saved"))
        });
        if reported {
            break;
        }
    }
    assert!(reported, "the identity problem is reported as an event");
}

#[test]
fn an_in_app_rename_the_walk_has_not_seen_yet_stays_in_app() {
    let dir = sample();
    fs::write(dir.path().join("Alpha.md"), "# Alpha\n").unwrap();
    let (_i, s, rx) = open(&dir);
    // The rename is recorded before a pass whose walk cannot see it yet.
    s.shared
        .pending_renames
        .lock()
        .unwrap()
        .push(("Alpha.md".into(), "Group/Alpha.md".into()));
    s.wait_for_index_barrier().unwrap();
    while rx.try_recv().is_ok() {}
    assert_eq!(
        s.shared.pending_renames.lock().unwrap().len(),
        1,
        "kept for the next pass"
    );
    // The file moves; the next pass reports the rename as the app's own.
    fs::create_dir_all(dir.path().join("Group")).unwrap();
    fs::rename(
        dir.path().join("Alpha.md"),
        dir.path().join("Group/Alpha.md"),
    )
    .unwrap();
    s.reconcile();
    let events = next(&rx);
    assert!(
        events.iter().any(
            |e| matches!(e, VaultEvent::FileRenamed { from, to, in_app: true }
                if from == "Alpha.md" && to == "Group/Alpha.md")
        ),
        "{events:?}"
    );
    assert!(s.shared.pending_renames.lock().unwrap().is_empty());
}

#[test]
fn a_rename_is_reported_as_a_rename_even_when_its_links_were_rewritten() {
    let dir = sample();
    let source = "# A\nsee [[A note]]";
    fs::write(dir.path().join("A note.md"), source).unwrap();
    let (_i, s, rx) = open(&dir);
    let old_snapshot =
        crate::metadata::snapshot_block_identities(&s.shared.catalog, "A note.md", source);
    let paragraph_ordinal = old_snapshot
        .fingerprints
        .iter()
        .position(|fingerprint| fingerprint.kind == "paragraph")
        .unwrap();
    let identity = s
        .shared
        .catalog
        .mint_identity(&old_snapshot.fingerprints[paragraph_ordinal])
        .unwrap();
    let r = s.rename("A note.md", "Moved/B note.md").unwrap();
    assert_eq!(r.rewritten, ["Moved/B note.md"]);
    let events = next(&rx);
    assert!(
        events.iter().any(
            |e| matches!(e, VaultEvent::FileRenamed { from, to, in_app: true }
                if from == "A note.md" && to == "Moved/B note.md")
        ),
        "{events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, VaultEvent::FileRemoved { path } if path == "A note.md")),
        "{events:?}"
    );
    assert_eq!(s.search("note", 10).unwrap()[0].path, "Moved/B note.md");
    let moved = s.vault().read_note("Moved/B note.md").unwrap();
    let moved_source = moved.text().unwrap();
    let moved_snapshot = crate::metadata::snapshot_block_identities(
        &s.shared.catalog,
        "Moved/B note.md",
        moved_source,
    );
    assert_eq!(
        s.shared
            .catalog
            .identity_for(&moved_snapshot.fingerprints[paragraph_ordinal])
            .unwrap(),
        Some(identity)
    );
    s.undo_rename().unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join("A note.md")).unwrap(),
        "# A\nsee [[A note]]"
    );
}

#[test]
fn a_pass_after_an_edit_hashes_only_what_changed() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..200 {
        fs::write(dir.path().join(format!("n{i}.md")), format!("note {i}")).unwrap();
    }
    let (_i, s, rx) = open(&dir);
    assert_eq!(s.opened.hashed, 200, "opening checks everything");
    let base = s.vault().read_note("n7.md").unwrap().revision;
    s.save_note("n7.md", "note seven, edited", &base).unwrap();
    next(&rx);
    let r = s.shared.last_report.lock().unwrap().clone().unwrap();
    assert_eq!((r.hashed, r.changed.len()), (1, 1), "{r:?}");
    assert_eq!(r.unchanged, 199);
    // A full reconciliation still reads everything.
    s.reconcile();
    s.save_note(
        "n8.md",
        "x",
        &s.vault().read_note("n8.md").unwrap().revision,
    )
    .unwrap();
    next(&rx);
    assert_eq!(
        s.shared
            .last_report
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .hashed,
        200
    );
}

#[test]
fn external_changes_are_detected_without_the_watcher() {
    let dir = sample();
    let (_i, s, rx) = open(&dir);
    let base = s.vault().read_note("A note.md").unwrap().revision;
    fs::write(dir.path().join("A note.md"), "edited elsewhere").unwrap();
    assert!(matches!(
        s.check_note("A note.md", &base).unwrap(),
        NoteState::Changed { .. }
    ));
    // A stale save is a conflict and writes nothing.
    assert!(matches!(
        s.save_note("A note.md", "mine", &base).unwrap(),
        SaveOutcome::Conflict { .. }
    ));
    assert_eq!(
        fs::read_to_string(dir.path().join("A note.md")).unwrap(),
        "edited elsewhere"
    );

    s.reconcile();
    let events = next(&rx);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, VaultEvent::FileChanged { path, .. } if path == "A note.md")),
        "{events:?}"
    );
    fs::remove_file(dir.path().join("A note.md")).unwrap();
    assert!(matches!(
        s.check_note("A note.md", &base).unwrap(),
        NoteState::Missing
    ));
}

#[test]
fn queue_overflow_forces_full_reconciliation() {
    let dir = sample();
    let (_i, s, rx) = open(&dir);
    fs::write(dir.path().join("New.md"), "fresh").unwrap();
    let (full_jobs, _full_rx) = mpsc::sync_channel(1);
    enqueue(&full_jobs, &s.shared, Job::Changed);
    enqueue(&full_jobs, &s.shared, Job::Changed); // deterministic queue overflow
    s.reconcile();
    s.wait_for_index_barrier().unwrap();
    let mut saw_created = false;
    let mut saw_full = false;
    while let Ok(events) = rx.recv_timeout(Duration::from_millis(100)) {
        saw_created |= events
            .iter()
            .any(|e| matches!(e, VaultEvent::FileCreated { path } if path == "New.md"));
        saw_full |= events
            .iter()
            .any(|e| matches!(e, VaultEvent::IndexUpdated { full: true, .. }));
        if saw_created && saw_full {
            break;
        }
    }
    assert!(saw_created, "new path must be found after overflow");
    assert!(saw_full);
}

#[test]
fn renames_and_fragments() {
    let dir = sample();
    fs::write(dir.path().join("Doc.md"), "# Top\n\nx ^blk\n").unwrap();
    let (_i, s, rx) = open(&dir);
    let t = s.resolve_link("Doc#^blk").unwrap().unwrap();
    assert_eq!(
        (t.path.as_str(), t.line, t.fragment_missing),
        ("Doc.md", Some(3), false)
    );
    assert!(
        s.resolve_link("Doc#^nope")
            .unwrap()
            .unwrap()
            .fragment_missing
    );

    fs::rename(dir.path().join("Doc.md"), dir.path().join("Group/Doc.md")).unwrap();
    s.reconcile();
    let events = next(&rx);
    assert!(events.iter().any(|e| matches!(e, VaultEvent::FileRenamed { from, to, in_app: false } if from == "Doc.md" && to == "Group/Doc.md")), "{events:?}");
    assert_eq!(
        s.resolve_link("Doc#^blk").unwrap().unwrap().path,
        "Group/Doc.md"
    );
}

#[test]
fn block_identity_path_tracks_an_in_app_note_rename() {
    let dir = tempfile::tempdir().unwrap();
    let source = "# Alpha\n\nBlock content.\n";
    fs::write(dir.path().join("A.md"), source).unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let analysis = crate::markdown::analyze(source);
    let fingerprints = crate::metadata::block_fingerprints("A.md", source, &analysis);
    let paragraph_ordinal = fingerprints
        .iter()
        .position(|fingerprint| fingerprint.kind == "paragraph")
        .unwrap();
    let block_id = session
        .shared
        .catalog
        .mint_identity(&fingerprints[paragraph_ordinal])
        .unwrap();
    session.wait_for_index_barrier().unwrap();

    assert_eq!(
        session.block_identity_path(&block_id).unwrap().as_deref(),
        Some("A.md")
    );
    session.rename("A.md", "Moved/B.md").unwrap();
    session.wait_for_index_barrier().unwrap();
    assert_eq!(
        session.block_identity_path(&block_id).unwrap().as_deref(),
        Some("Moved/B.md")
    );
    fs::remove_file(dir.path().join("Moved/B.md")).unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();
    assert_eq!(session.block_identity_path(&block_id).unwrap(), None);
}

#[test]
fn live_query_emits_row_removal_after_index_publication_and_unsubscribes() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path()
            .join(".notes-app/schemas/fixture_schema.schema.json"),
        r#"{
              "$id": "fixture_schema",
              "x-notes": {"match": [{"property":"fixture_class","equals":"fixture_value"}]},
              "properties": {
                "fixture_state": {"type": "string"},
                "fixture_computed": {"type": "number", "x-notes": {"formula": "1 + 1"}}
              }
            }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Record.md"),
        "---\nfixture_class: fixture_value\nfixture_state: value_a\n---\nA generic note.\n",
    )
    .unwrap();
    let (_index_dir, session, events) = open(&dir);
    let subscription = session
        .query_subscribe(QueryRequest {
            scope: crate::query::QueryScope::Notes,
            filters: vec![crate::query::QueryFilter {
                property: "fixture_state".into(),
                operator: crate::query::QueryOperator::Equal,
                value: Some(serde_json::Value::String("value_a".into())),
            }],
            formula_ids: vec!["fixture_computed".into()],
            cursor: None,
            page_size: 20,
            today: "2026-12-07".into(),
            note: None,
        })
        .unwrap();
    assert_eq!(subscription.initial.rows.len(), 1);
    assert_eq!(subscription.initial.rows[0].entity_id, "Record.md");
    assert!(subscription.initial.rows[0].rules.is_none());
    assert_eq!(
        subscription.initial.rows[0].formulas["fixture_computed"].value,
        crate::formula::FormulaValue::Number(2.0)
    );

    let base = session.vault().read_note("Record.md").unwrap().revision;
    assert!(matches!(
        session
            .save_note(
                "Record.md",
                "---\nfixture_class: fixture_value\nfixture_state: value_b\n---\nA generic note.\n",
                &base
            )
            .unwrap(),
        SaveOutcome::Saved { .. }
    ));
    session.wait_for_index_barrier().unwrap();

    let mut refreshing_row = None;
    let delta = loop {
        let batch = events
            .recv_timeout(Duration::from_secs(5))
            .expect("query delta after publication");
        if let Some(delta) = batch.into_iter().find_map(|event| match event {
            VaultEvent::QueryUpdated { delta }
                if delta.subscription_id == subscription.subscription_id =>
            {
                Some(delta)
            }
            _ => None,
        }) {
            if let Some(row) = delta.refreshing.first() {
                refreshing_row = Some(row.clone());
            }
            if !delta.removed.is_empty() {
                break delta;
            }
        }
    };
    let refreshing_row = refreshing_row.expect("refreshing query row before final delta");
    assert_eq!(refreshing_row.entity_id, "Record.md");
    assert_eq!(
        refreshing_row.formulas["fixture_computed"].value,
        crate::formula::FormulaValue::Null
    );
    assert!(
        refreshing_row.formulas["fixture_computed"]
            .diagnostics
            .iter()
            .any(|diagnostic| {
                diagnostic.code == "index_building"
                    && diagnostic.severity == crate::formula::FormulaSeverity::Info
            })
    );
    assert_eq!(delta.removed, ["Record.md"]);
    assert!(delta.added.is_empty());
    assert!(delta.changed.is_empty());
    assert_eq!(delta.refreshed, ["Record.md"]);
    assert!(session.query_unsubscribe(&subscription.subscription_id));
    assert!(!session.query_unsubscribe(&subscription.subscription_id));
}

#[test]
fn live_query_rows_carry_typed_rule_styles_and_turn_over_at_local_midnight() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
    fs::write(
            dir.path().join(".notes-app/rules/10-due.toml"),
            "[[style]]\nid = \"overdue\"\nwhen = 'property(\"fixture_due\") < today()'\ntarget = \"card\"\nset = { badge_text = \"overdue\" }\n",
        )
        .unwrap();
    fs::write(
        dir.path().join("Record.md"),
        "---\nfixture_due: 2026-12-11\n---\nA generic note.\n",
    )
    .unwrap();
    let (_index_dir, session, events) = open(&dir);
    let request = |today: &str| QueryRequest {
        scope: crate::query::QueryScope::Notes,
        filters: Vec::new(),
        formula_ids: Vec::new(),
        cursor: None,
        page_size: 20,
        today: today.into(),
        note: None,
    };
    let following = session.query_subscribe(request("2026-12-11")).unwrap();
    let pinned = session.query_subscribe(request("2026-12-01")).unwrap();
    let row = &following.initial.rows[0];
    assert_eq!(row.entity_id, "Record.md");
    let rules = row
        .rules
        .as_ref()
        .expect("rules evaluated when the vault declares them");
    assert!(rules.styles.is_empty(), "{rules:?}");
    assert!(rules.diagnostics.is_empty(), "{rules:?}");

    refresh_query_day(&session.shared, "2026-12-11", "2026-12-12");
    let delta = loop {
        let batch = events
            .recv_timeout(Duration::from_secs(5))
            .expect("query delta after the date turned over");
        if let Some(delta) = batch.into_iter().find_map(|event| match event {
            VaultEvent::QueryUpdated { delta } => Some(delta),
            _ => None,
        }) {
            break delta;
        }
    };
    assert_eq!(delta.subscription_id, following.subscription_id);
    assert_eq!(delta.changed.len(), 1);
    let style = delta.changed[0]
        .rules
        .as_ref()
        .unwrap()
        .for_target(crate::rules::RuleTarget::Card)
        .unwrap();
    assert_eq!(style.badge_text.as_deref(), Some("overdue"));
    {
        let subscriptions = &session.shared.query_subscriptions;
        assert_eq!(
            subscriptions
                .request(&following.subscription_id)
                .unwrap()
                .today,
            "2026-12-12"
        );
        assert_eq!(
            subscriptions
                .request(&pinned.subscription_id)
                .unwrap()
                .today,
            "2026-12-01"
        );
    }

    // Editing the rules file reaches live rows on the next pass, with no note change.
    fs::write(
            dir.path().join(".notes-app/rules/10-due.toml"),
            "[[style]]\nid = \"overdue\"\nwhen = 'property(\"fixture_due\") < today()'\ntarget = \"card\"\nset = { badge_text = \"late\" }\n",
        )
        .unwrap();
    session.reconcile();
    let delta = loop {
        let batch = events
            .recv_timeout(Duration::from_secs(5))
            .expect("query delta after the rules file changed");
        if let Some(delta) = batch.into_iter().find_map(|event| match event {
            VaultEvent::QueryUpdated { delta }
                if delta.subscription_id == following.subscription_id
                    && !delta.changed.is_empty() =>
            {
                Some(delta)
            }
            _ => None,
        }) {
            break delta;
        }
    };
    assert_eq!(
        delta.changed[0]
            .rules
            .as_ref()
            .unwrap()
            .for_target(crate::rules::RuleTarget::Card)
            .unwrap()
            .badge_text
            .as_deref(),
        Some("late")
    );
}

#[test]
fn live_style_rows_report_unknown_properties_instead_of_treating_them_as_null() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/item.schema.json"),
        r#"{
              "$id": "item",
              "x-notes": {"match": [{"property":"group","equals":"Alpha"}]},
              "properties": {"optional": {"type":"string"}}
            }"#,
    )
    .unwrap();
    fs::write(
            dir.path().join(".notes-app/rules/10-status.toml"),
            concat!(
                "[[style]]\nid = \"unknown\"\nwhen = 'property(\"statuz\") == \"Alpha\"'\ntarget = \"note\"\nset = { accent = \"red\" }\n\n",
                "[[style]]\nid = \"optional\"\nwhen = 'property(\"optional\") == \"Alpha\"'\ntarget = \"note\"\nset = { accent = \"blue\" }\n",
            ),
        )
        .unwrap();
    fs::write(
        dir.path().join("item.md"),
        "---\ngroup: Alpha\nstatus: Alpha\n---\nentry\n",
    )
    .unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let row = session
        .query_subscribe(QueryRequest {
            scope: crate::query::QueryScope::Notes,
            filters: Vec::new(),
            formula_ids: Vec::new(),
            cursor: None,
            page_size: 10,
            today: "2026-12-11".into(),
            note: Some("item.md".into()),
        })
        .unwrap()
        .initial
        .rows
        .remove(0);
    let evaluation = row.rules.unwrap();
    assert!(evaluation.styles.is_empty());
    assert_eq!(evaluation.diagnostics.len(), 1);
    assert_eq!(evaluation.diagnostics[0].code, "rule_evaluation_failed");
    assert!(evaluation.diagnostics[0].message.contains("statuz"));
    let file_diagnostics = session
        .diagnostics()
        .into_iter()
        .filter(|diagnostic| {
            diagnostic.kind == crate::vault::DiagnosticKind::RuleCompileError
                && diagnostic.path == ".notes-app/rules/10-status.toml"
        })
        .collect::<Vec<_>>();
    assert_eq!(file_diagnostics.len(), 1);
    assert!(file_diagnostics[0].message.contains("statuz"));
}

#[test]
fn visual_styles_revalidate_when_another_note_adds_a_known_property_key() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/item.schema.json"),
        r#"{
              "$id":"item",
              "x-notes":{"match":[{"folder":"**"}]},
              "type":"object",
              "properties":{"status":{"type":"string"}}
            }"#,
    )
    .unwrap();
    fs::write(
            dir.path().join(".notes-app/rules/10-status.toml"),
            "[[style]]\nid = 'optional-owner'\nwhen = 'property(\"owner\") == \"Alpha\"'\ntarget = \"note\"\nset = { accent = \"blue\" }\n",
        )
        .unwrap();
    fs::write(
        dir.path().join("item.md"),
        "---\nstatus: Alpha\n---\nitem\n",
    )
    .unwrap();

    let (_index_dir, session, events) = open(&dir);
    let request = QueryRequest {
        scope: crate::query::QueryScope::Notes,
        filters: Vec::new(),
        formula_ids: Vec::new(),
        cursor: None,
        page_size: 10,
        today: "2026-12-11".into(),
        note: Some("item.md".into()),
    };
    let subscription = session.query_subscribe(request).unwrap();
    let initial = &subscription.initial.rows[0];
    assert_eq!(initial.rules.as_ref().unwrap().diagnostics.len(), 1);
    assert!(
        initial.rules.as_ref().unwrap().diagnostics[0]
            .message
            .contains("owner")
    );
    assert!(session.diagnostics().iter().any(|diagnostic| {
        diagnostic.path == ".notes-app/rules/10-status.toml" && diagnostic.message.contains("owner")
    }));

    fs::write(
        dir.path().join("entry.md"),
        "---\nowner: Alpha\n---\nentry\n",
    )
    .unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();

    let changed = loop {
        let batch = events
            .recv_timeout(Duration::from_secs(5))
            .expect("query delta after indexing the newly known key");
        if let Some(row) = batch.into_iter().find_map(|event| match event {
            VaultEvent::QueryUpdated { delta }
                if delta.subscription_id == subscription.subscription_id =>
            {
                delta.changed.into_iter().find(|row| row.note == "item.md")
            }
            _ => None,
        }) {
            break row;
        }
    };
    assert!(changed.rules.as_ref().unwrap().diagnostics.is_empty());
    assert!(changed.rules.as_ref().unwrap().styles.is_empty());
    assert!(!session.diagnostics().iter().any(|diagnostic| {
        diagnostic.path == ".notes-app/rules/10-status.toml"
            && diagnostic
                .message
                .contains("unknown property key(s): owner")
    }));
    assert!(session.query_unsubscribe(&subscription.subscription_id));
}

#[test]
fn visual_styles_revalidate_when_a_schema_declares_a_known_property_key() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    let schema_path = dir.path().join(".notes-app/schemas/item.schema.json");
    fs::write(
        &schema_path,
        r#"{
              "$id":"item",
              "x-notes":{"match":[{"folder":"**"}]},
              "type":"object",
              "properties":{"status":{"type":"string"}}
            }"#,
    )
    .unwrap();
    fs::write(
            dir.path().join(".notes-app/rules/10-status.toml"),
            "[[style]]\nid = 'optional-owner'\nwhen = 'property(\"owner\") == \"Alpha\"'\ntarget = \"note\"\nset = { accent = \"blue\" }\n",
        )
        .unwrap();
    fs::write(
        dir.path().join("item.md"),
        "---\nstatus: Alpha\n---\nitem\n",
    )
    .unwrap();

    let (_index_dir, session, events) = open(&dir);
    let subscription = session
        .query_subscribe(QueryRequest {
            scope: crate::query::QueryScope::Notes,
            filters: Vec::new(),
            formula_ids: Vec::new(),
            cursor: None,
            page_size: 10,
            today: "2026-12-11".into(),
            note: Some("item.md".into()),
        })
        .unwrap();
    assert_eq!(
        subscription.initial.rows[0]
            .rules
            .as_ref()
            .unwrap()
            .diagnostics
            .len(),
        1
    );

    fs::write(
        &schema_path,
        r#"{
              "$id":"item",
              "x-notes":{"match":[{"folder":"**"}]},
              "type":"object",
              "properties":{"status":{"type":"string"},"owner":{"type":"string"}}
            }"#,
    )
    .unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();

    let changed = loop {
        let batch = events
            .recv_timeout(Duration::from_secs(5))
            .expect("query delta after the schema declared the key");
        if let Some(row) = batch.into_iter().find_map(|event| match event {
            VaultEvent::QueryUpdated { delta }
                if delta.subscription_id == subscription.subscription_id =>
            {
                delta.changed.into_iter().find(|row| row.note == "item.md")
            }
            _ => None,
        }) {
            break row;
        }
    };
    assert!(changed.rules.as_ref().unwrap().diagnostics.is_empty());
    assert!(changed.rules.as_ref().unwrap().styles.is_empty());
    assert!(session.query_unsubscribe(&subscription.subscription_id));
}

#[test]
fn derivation_unknown_properties_are_reported_on_the_rule_and_affected_note() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
    fs::write(
            dir.path().join(".notes-app/rules/10-status.toml"),
            "[[derive]]\nid = 'owner-rule'\nwhen = 'property(\"missing\") == \"Alpha\"'\nset = { owner = \"Bravo\" }\n",
        )
        .unwrap();
    fs::write(
        dir.path().join("item.md"),
        "---\nstatus: Alpha\n---\nitem\n",
    )
    .unwrap();

    let (_index_dir, session, _events) = open(&dir);
    let row = session
        .query_subscribe(QueryRequest {
            scope: crate::query::QueryScope::Notes,
            filters: Vec::new(),
            formula_ids: Vec::new(),
            cursor: None,
            page_size: 10,
            today: "2026-12-11".into(),
            note: Some("item.md".into()),
        })
        .unwrap()
        .initial
        .rows
        .remove(0);
    let owner = row
        .properties
        .iter()
        .find(|property| property.key == "owner")
        .unwrap();
    assert!(owner.value.is_none());
    assert_eq!(owner.diagnostics.len(), 1);
    assert_eq!(
        owner.diagnostics[0].severity,
        Some(crate::metadata::DiagnosticSeverity::Warning)
    );
    assert!(owner.diagnostics[0].message.contains("missing"));

    let file_diagnostics = session
        .diagnostics()
        .into_iter()
        .filter(|diagnostic| {
            diagnostic.path == ".notes-app/rules/10-status.toml"
                && diagnostic.kind == crate::vault::DiagnosticKind::RuleCompileError
        })
        .collect::<Vec<_>>();
    assert_eq!(file_diagnostics.len(), 1);
    assert!(
        file_diagnostics[0]
            .message
            .contains("unknown property key(s): missing")
    );
}

#[test]
fn a_note_limited_block_query_returns_only_that_notes_blocks_with_rule_styles() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
    fs::write(
            dir.path().join(".notes-app/rules/10-all.toml"),
            "[[style]]\nid = \"every\"\nwhen = '1 == 1'\ntarget = \"block\"\nset = { badge_text = \"seen\" }\n",
        )
        .unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "First block.\n\nSecond block.\n",
    )
    .unwrap();
    fs::write(dir.path().join("Bravo.md"), "Other block.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let request = |scope, note: Option<&str>| QueryRequest {
        scope,
        filters: Vec::new(),
        formula_ids: Vec::new(),
        cursor: None,
        page_size: 100,
        today: "2026-12-11".into(),
        note: note.map(str::to_string),
    };
    let blocks = session
        .query_subscribe(request(crate::query::QueryScope::Blocks, Some("Alpha.md")))
        .unwrap()
        .initial
        .rows;
    assert!(!blocks.is_empty());
    assert!(
        blocks.iter().all(|row| row.note == "Alpha.md"),
        "{blocks:?}"
    );
    assert!(blocks.iter().all(|row| {
        row.rules.as_ref().is_some_and(|rules| {
            rules
                .for_target(crate::rules::RuleTarget::Block)
                .and_then(|style| style.badge_text.as_deref())
                == Some("seen")
        })
    }));
    let notes = session
        .query(&request(crate::query::QueryScope::Notes, Some("Bravo.md")))
        .unwrap()
        .rows;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].note, "Bravo.md");
    let all = session
        .query(&request(crate::query::QueryScope::Notes, None))
        .unwrap()
        .rows;
    assert_eq!(all.len(), 2);
}

#[test]
fn note_block_subscriptions_cover_every_page_and_keep_the_last_page_live() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
    fs::write(
            dir.path().join(".notes-app/rules/10-all.toml"),
            "[[style]]\nid = \"every\"\nwhen = '1 == 1'\ntarget = \"block\"\nset = { badge_text = \"yes\" }\n",
        )
        .unwrap();
    let body = "entry\n\n".repeat(1001);
    fs::write(dir.path().join("item.md"), &body).unwrap();
    let (_index_dir, session, events) = open(&dir);
    let request = QueryRequest {
        scope: crate::query::QueryScope::Blocks,
        filters: Vec::new(),
        formula_ids: Vec::new(),
        cursor: None,
        page_size: 1000,
        today: "2026-12-11".into(),
        note: Some("item.md".into()),
    };
    let subscription = session.query_subscribe(request).unwrap();
    assert_eq!(subscription.initial.rows.len(), 1001);
    assert_eq!(subscription.initial.next_cursor, None);
    assert!(subscription.initial.rows.iter().all(|row| {
        row.rules.as_ref().is_some_and(|rules| {
            rules
                .for_target(crate::rules::RuleTarget::Block)
                .and_then(|style| style.badge_text.as_deref())
                == Some("yes")
        })
    }));

    let revision = session.vault().read_note("item.md").unwrap().revision;
    session
        .save_note("item.md", &format!("{body}entry\n\n"), &revision)
        .unwrap();
    session.wait_for_index_barrier().unwrap();
    let delta = loop {
        let batch = events
            .recv_timeout(Duration::from_secs(60))
            .expect("query delta for the appended block");
        if let Some(delta) = batch.into_iter().find_map(|event| match event {
            VaultEvent::QueryUpdated { delta }
                if delta.subscription_id == subscription.subscription_id
                    && !delta.added.is_empty() =>
            {
                Some(delta)
            }
            _ => None,
        }) {
            break delta;
        }
    };
    // A block with no stored ID has a new handle after every save, so all of this
    // note's rows come again, the appended one among them.
    assert_eq!(delta.added.len(), 1002);
    assert_eq!(delta.removed.len(), 1001);
    assert_eq!(delta.added[0].note, "item.md");
    assert_eq!(
        delta.added[0]
            .rules
            .as_ref()
            .unwrap()
            .for_target(crate::rules::RuleTarget::Block)
            .and_then(|style| style.badge_text.as_deref()),
        Some("yes")
    );
    assert!(session.query_unsubscribe(&subscription.subscription_id));
}

#[test]
fn a_moved_vault_reuses_its_index_and_stores() {
    let parent = tempfile::tempdir().unwrap();
    let before = parent.path().join("Alpha");
    fs::create_dir(&before).unwrap();
    fs::write(before.join("entry.md"), "# Entry\n").unwrap();
    let index = tempfile::tempdir().unwrap();
    let first = VaultSession::open(&before, index.path(), |_| {}).unwrap();
    let key = first.vault_key().to_string();
    let file = first.store_dir().unwrap().to_path_buf();
    assert!(before.join(".notes-app/vault.json").is_file());
    drop(first);

    let after = parent.path().join("Beta");
    fs::rename(&before, &after).unwrap();
    let moved = VaultSession::open(&after, index.path(), |_| {}).unwrap();
    assert_eq!(moved.vault_key(), key);
    assert_eq!(moved.store_dir().unwrap(), file);
    assert!(moved.opened.rebuilt.is_none());
    assert!(moved.opened.added.is_empty(), "{:?}", moved.opened.added);
}

#[test]
fn a_copied_vault_is_refused_until_the_person_answers() {
    let parent = tempfile::tempdir().unwrap();
    let first = parent.path().join("Alpha");
    fs::create_dir(&first).unwrap();
    let index = tempfile::tempdir().unwrap();
    let original = VaultSession::open(&first, index.path(), |_| {}).unwrap();
    let key = original.vault_key().to_string();
    drop(original);
    let second = parent.path().join("Alpha copy");
    fs::create_dir_all(second.join(".notes-app")).unwrap();
    fs::copy(
        first.join(".notes-app/vault.json"),
        second.join(".notes-app/vault.json"),
    )
    .unwrap();

    let asked = VaultSession::open(&second, index.path(), |_| {})
        .err()
        .unwrap();
    assert_eq!(asked.code(), "duplicate_vault_id");
    let storage = SessionStorage {
        data_dir: index.path().to_path_buf(),
        duplicate: Some(crate::identity::DuplicateChoice::Copy),
        ..SessionStorage::default()
    };
    let copy = VaultSession::open_with(&second, &storage, |_| {}).unwrap();
    assert_ne!(copy.vault_key(), key);
}

#[test]
fn sync_settings_reload_when_the_file_changes() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("A.md"), "a\n").unwrap();
    let (index_dir, session, _events) = open(&dir);
    session.watch().unwrap();
    let invalid = |session: &VaultSession| {
        session
            .diagnostics()
            .iter()
            .any(|d| d.kind == crate::vault::DiagnosticKind::InvalidSyncSettings)
    };
    assert!(!invalid(&session));
    fs::write(index_dir.path().join("sync.json"), "{ not json").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !invalid(&session) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(invalid(&session), "a malformed sync.json is reported");
    fs::write(index_dir.path().join("sync.json"), "{}").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while invalid(&session) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!invalid(&session), "a fixed sync.json clears the warning");
}

fn tree_snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                out.insert(path.clone(), Vec::new());
                stack.push(path);
            } else {
                out.insert(path.clone(), fs::read(&path).unwrap());
            }
        }
    }
    out
}

#[test]
fn live_documents_follow_editor_batches_and_refuse_stale_feeds() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "# Alpha\r\n\r\n- item ^a1\r\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let before = tree_snapshot(dir.path());
    let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
    let parse = session
        .live_open("vault:Alpha.md", "Alpha.md", None, 1)
        .unwrap();
    assert_eq!(parse.revision, 1);
    let anchored = |parse: &crate::live::LiveParse| {
        parse
            .blocks
            .iter()
            .find(|b| b.anchor.as_deref() == Some("a1"))
            .map(|b| (b.from, b.to))
    };
    assert_eq!(anchored(&parse), Some((9, 19)));
    let edit = crate::source_offset::SourceEdit {
        from: 8,
        to: 8,
        insert: "Intro\n\n".into(),
    };
    let parse = session
        .live_edit("vault:Alpha.md", 2, &[vec![edit.clone()]])
        .unwrap();
    assert_eq!((parse.revision, anchored(&parse)), (2, Some((16, 26))));
    assert_eq!(
        session
            .live_edit("vault:Alpha.md", 2, &[vec![edit]])
            .unwrap_err()
            .code(),
        "live_stale"
    );
    // A restored draft starts from its own text.
    let parse = session
        .live_open("vault:Alpha.md", "Alpha.md", Some("Draft ^d1\n"), 3)
        .unwrap();
    assert_eq!(parse.blocks[0].anchor.as_deref(), Some("d1"));
    session.live_close("vault:Alpha.md");
    assert_eq!(
        session.live_parse("vault:Alpha.md").unwrap_err().code(),
        "live"
    );
    drop(session);
    // The live parse never writes to the note.
    let after = tree_snapshot(dir.path());
    assert_eq!(
        after.get(&dir.path().join("Alpha.md")),
        before.get(&dir.path().join("Alpha.md"))
    );
}

#[test]
fn live_block_identity_ordinal_tracks_crlf_bom_and_unicode_edits() {
    let dir = tempfile::tempdir().unwrap();
    let source = "\u{feff}# topic\r\n\r\nFirst entry.\r\n\r\nTarget é😀.\r\n";
    fs::write(dir.path().join("entry.md"), source).unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let analysis = crate::markdown::analyze(source);
    let fingerprints = crate::metadata::block_fingerprints("entry.md", source, &analysis);
    let target_ordinal = analysis
        .blocks
        .iter()
        .position(|block| {
            let start = block.byte_start as usize;
            let end = block.byte_end as usize;
            source
                .get(start..end)
                .is_some_and(|text| text.contains("Target"))
        })
        .unwrap();
    let block_id = session
        .shared
        .catalog
        .mint_identity(&fingerprints[target_ordinal])
        .unwrap();
    session.wait_for_index_barrier().unwrap();

    let key = "vault:entry.md";
    session.live_open(key, "entry.md", None, 1).unwrap();
    assert_eq!(
        session
            .live_block_ordinal(key, "entry.md", &block_id)
            .unwrap(),
        (1, Some(target_ordinal as u32))
    );

    session
        .live_edit(
            key,
            2,
            &[vec![crate::source_offset::SourceEdit {
                from: 0,
                to: 0,
                insert: "Added.\n\n".into(),
            }]],
        )
        .unwrap();
    assert_eq!(
        session
            .live_block_ordinal(key, "entry.md", &block_id)
            .unwrap(),
        (2, Some(target_ordinal as u32 + 1))
    );

    let current_text = format!(
        "Added.\n\n{}",
        source
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .replace('\r', "\n")
    );
    let without_target = "Added.\n\n# topic\n\nFirst entry.\n";
    let editor_len = current_text.encode_utf16().count() as u32;
    session
        .live_edit(
            key,
            3,
            &[vec![crate::source_offset::SourceEdit {
                from: 0,
                to: editor_len,
                insert: without_target.into(),
            }]],
        )
        .unwrap();
    assert_eq!(
        session
            .live_block_ordinal(key, "entry.md", &block_id)
            .unwrap(),
        (3, None)
    );
    assert_eq!(
        session.live_edit(key, 3, &[]).unwrap_err().code(),
        "live_stale"
    );
}

#[test]
fn live_block_identity_ordinal_survives_an_edit_to_the_unanchored_block() {
    let dir = tempfile::tempdir().unwrap();
    let source = "# topic\n\nTarget entry.\n";
    fs::write(dir.path().join("entry.md"), source).unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let analysis = crate::markdown::analyze(source);
    let fingerprints = crate::metadata::block_fingerprints("entry.md", source, &analysis);
    let target_ordinal = analysis
        .blocks
        .iter()
        .position(|block| {
            let start = block.byte_start as usize;
            let end = block.byte_end as usize;
            source
                .get(start..end)
                .is_some_and(|text| text.contains("Target entry"))
        })
        .unwrap();
    let block_id = session
        .shared
        .catalog
        .mint_identity(&fingerprints[target_ordinal])
        .unwrap();
    session.wait_for_index_barrier().unwrap();

    let key = "vault:entry.md";
    session.live_open(key, "entry.md", None, 1).unwrap();
    assert_eq!(
        session
            .live_block_ordinal(key, "entry.md", &block_id)
            .unwrap(),
        (1, Some(target_ordinal as u32))
    );

    let from = source.find("Target entry.").unwrap() as u32;
    let to = from + "Target entry.".encode_utf16().count() as u32;
    session
        .live_edit(
            key,
            2,
            &[vec![crate::source_offset::SourceEdit {
                from,
                to,
                insert: "Updated entry.".into(),
            }]],
        )
        .unwrap();

    assert_eq!(
        session
            .live_block_ordinal(key, "entry.md", &block_id)
            .unwrap(),
        (2, Some(target_ordinal as u32))
    );
}

#[test]
fn live_block_identity_ordinal_survives_a_new_block_inserted_at_its_start() {
    let dir = tempfile::tempdir().unwrap();
    let source = "# topic\n\nTarget entry.\n";
    fs::write(dir.path().join("entry.md"), source).unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let analysis = crate::markdown::analyze(source);
    let fingerprints = crate::metadata::block_fingerprints("entry.md", source, &analysis);
    let target_ordinal = analysis
        .blocks
        .iter()
        .position(|block| {
            let start = block.byte_start as usize;
            let end = block.byte_end as usize;
            source
                .get(start..end)
                .is_some_and(|text| text.contains("Target entry"))
        })
        .unwrap();
    let block_id = session
        .shared
        .catalog
        .mint_identity(&fingerprints[target_ordinal])
        .unwrap();
    session.wait_for_index_barrier().unwrap();

    let key = "vault:entry.md";
    session.live_open(key, "entry.md", None, 1).unwrap();
    assert_eq!(
        session
            .live_block_ordinal(key, "entry.md", &block_id)
            .unwrap(),
        (1, Some(target_ordinal as u32))
    );

    let from = source.find("Target entry.").unwrap() as u32;
    session
        .live_edit(
            key,
            2,
            &[vec![crate::source_offset::SourceEdit {
                from,
                to: from,
                insert: "New entry.\n\n".into(),
            }]],
        )
        .unwrap();

    assert_eq!(
        session
            .live_block_ordinal(key, "entry.md", &block_id)
            .unwrap(),
        (2, Some(target_ordinal as u32 + 1))
    );
}

#[test]
fn fenced_view_blocks_run_from_live_and_static_editor_sessions() {
    use crate::view_block::{ViewBlockRequest, ViewBlockResult, ViewBlockTarget};
    use crate::views::{IntrinsicFileField as File, SavedViewField as Field};

    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::create_dir_all(dir.path().join("Alpha")).unwrap();
    fs::write(
        dir.path().join(".notes-app/views/entries.json"),
        r#"{"id":"entries","name":"Entries","kind":"list","source":{"folder":"Alpha"}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("Alpha/One.md"), "Links to [[Host]].\n").unwrap();
    fs::write(dir.path().join("Alpha/Two.md"), "No links.\n").unwrap();
    let host = [
        "# Host",
        "",
        "```view",
        "entries",
        "```",
        "",
        "~~~view",
        r#"{"id":"ignored","name":"Linked","kind":"list","source":{"links_to":"focus"}}"#,
        "~~~",
        "",
        "```view",
        r#"{"kind":"table","source":{"folder":"Alpha"}}"#,
        "```",
        "",
        "```view",
        "missing-view",
        "```",
        "",
        "```view",
        r#"{"kind":"board","source":"notes"}"#,
        "```",
        "",
    ]
    .join("\r\n");
    fs::write(dir.path().join("Host.md"), &host).unwrap();
    let data = tempfile::tempdir().unwrap();
    let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
    session
        .live_open("vault:Host.md", "Host.md", None, 1)
        .unwrap();
    let request = |target, sort| ViewBlockRequest {
        path: "Host.md".into(),
        target,
        sort,
        cursor: None,
        page_size: 10,
        today: "2026-12-09".into(),
    };
    let live = |block_ordinal| ViewBlockTarget::Live {
        note_id: "vault:Host.md".into(),
        rev: session.live_parse("vault:Host.md").unwrap().revision,
        block_ordinal,
    };
    let run = |target| session.run_view_block(&request(target, None)).unwrap();
    assert_eq!(
        session
            .run_view_block(&request(
                ViewBlockTarget::Live {
                    note_id: "vault:Host.md".into(),
                    rev: 0,
                    block_ordinal: 0,
                },
                None,
            ))
            .unwrap_err()
            .code(),
        "revision_conflict"
    );
    assert_eq!(
        session
            .save_view_block(&crate::view_block::ViewBlockSaveRequest {
                name: None,
                path: "Host.md".into(),
                target: ViewBlockTarget::Live {
                    note_id: "vault:Host.md".into(),
                    rev: 0,
                    block_ordinal: 1,
                },
                sort: None,
                today: "2026-12-09".into(),
            })
            .unwrap_err()
            .code(),
        "revision_conflict"
    );
    let ready = |result: ViewBlockResult| match result {
        ViewBlockResult::Ready {
            body,
            caption,
            inline,
            result,
            diagnostics,
            ..
        } => (body, caption, inline, *result, diagnostics),
        ViewBlockResult::Problem { diagnostic, .. } => panic!("{}", diagnostic.message),
    };
    let notes = |result: &crate::views::SavedViewResult| {
        result
            .page
            .rows
            .iter()
            .map(|row| row.note.clone())
            .collect::<Vec<_>>()
    };

    let (body, caption, inline, result, _) = ready(run(live(0)));
    assert_eq!(
        (body.as_str(), caption.as_deref(), inline),
        ("entries\n", Some("Entries"), false)
    );
    assert_eq!(notes(&result), ["Alpha/One.md", "Alpha/Two.md"]);

    // An inline spec: its name is the caption, its id is ignored with an info note,
    // and "focus" is the note that holds the block.
    let (_, caption, inline, result, diagnostics) = ready(run(live(1)));
    assert_eq!((caption.as_deref(), inline), (Some("Linked"), true));
    assert_eq!(notes(&result), ["Alpha/One.md"]);
    assert_eq!(diagnostics[0].code, "view_block_inline_id_ignored");

    // Only kind and source: the D96 table defaults and the name-then-path sort.
    let (_, caption, _, result, _) = ready(run(live(2)));
    assert_eq!(caption, None);
    assert_eq!(
        result.fields[..3],
        [
            Field::File { file: File::Name },
            Field::File { file: File::Path },
            Field::File {
                file: File::Modified
            },
        ]
    );
    assert_eq!(result.total, Some(2));

    for (ordinal, code) in [
        (3, "view_block_unknown_view"),
        (4, "view_block_member_missing"),
    ] {
        let ViewBlockResult::Problem { body, diagnostic } = run(live(ordinal)) else {
            panic!("block {ordinal} should draw a placeholder");
        };
        assert!(body.is_some());
        assert_eq!(diagnostic.code, code);
    }
    assert!(diagnostic_message(run(live(4))).contains("`column_field`"));
    assert!(matches!(
        run(live(5)),
        ViewBlockResult::Problem { body: None, .. }
    ));

    // The mirrored fence is the third view block in the core parse of the whole note.
    let (body, ..) = ready(run(live(2)));
    assert!(body.contains("\"table\""), "{body}");

    // A session sort applies to this run only.
    let sorted = session
        .run_view_block(&request(
            live(0),
            Some(vec![crate::views::SavedViewSort {
                field: crate::views::SavedViewField::File { file: File::Name },
                dir: crate::views::SavedViewSortDirection::Desc,
            }]),
        ))
        .unwrap();
    assert_eq!(notes(&ready(sorted).3), ["Alpha/Two.md", "Alpha/One.md"]);

    // Unsaved editor text is what a live block runs; a separate static editor session
    // keeps the parse of the saved file.
    session
        .live_edit(
            "vault:Host.md",
            2,
            &[vec![crate::source_offset::SourceEdit {
                from: 16,
                to: 23,
                insert: "missing-view".into(),
            }]],
        )
        .unwrap();
    assert!(matches!(run(live(0)), ViewBlockResult::Problem { .. }));
    let static_parse = session
        .live_open("vault:StaticHost.md", "Host.md", None, 1)
        .unwrap();
    let static_target = |block_ordinal| ViewBlockTarget::Live {
        note_id: "vault:StaticHost.md".into(),
        rev: static_parse.revision,
        block_ordinal,
    };
    let (body, ..) = ready(run(static_target(0)));
    assert_eq!(body, "entries\n");
    assert!(matches!(
        run(static_target(99)),
        ViewBlockResult::Problem { body: None, .. }
    ));
    assert_eq!(
        session
            .run_view_block(&request(
                ViewBlockTarget::Live {
                    note_id: "vault:Other.md".into(),
                    rev: 1,
                    block_ordinal: 0,
                },
                None,
            ))
            .unwrap_err()
            .code(),
        "live"
    );

    // Save as view writes a new file with a generated ID and explicit fields, and
    // leaves the block and the note as they are.
    let save = |ordinal| {
        session.save_view_block(&crate::view_block::ViewBlockSaveRequest {
            name: None,
            path: "Host.md".into(),
            target: live(ordinal),
            sort: None,
            today: "2026-12-09".into(),
        })
    };
    let first = save(1).unwrap();
    assert_eq!(
        (first.view.id.as_str(), first.view.name.as_str()),
        ("linked", "Linked")
    );
    assert!(!first.view.fields.is_empty());
    assert_eq!(first.view.sort, crate::view_block::default_view_sort());
    assert_eq!(save(1).unwrap().view.id, "linked-2");
    let unnamed = save(2).unwrap();
    assert_eq!(unnamed.view.id, "view");
    assert_eq!(unnamed.view.fields.len(), 3);
    assert!(
        save(0).is_err(),
        "a block naming a saved view is already saved"
    );
    let rerun = session
        .run_saved_view(&crate::views::SavedViewRequest {
            id: "linked".into(),
            focused_note: Some("Host.md".into()),
            cursor: None,
            page_size: 10,
            today: "2026-12-09".into(),
            view: None,
            overrides: None,
        })
        .unwrap();
    assert_eq!(notes(&rerun), ["Alpha/One.md"]);
    drop(session);
    assert_eq!(
        fs::read_to_string(dir.path().join("Host.md")).unwrap(),
        host
    );
}

fn diagnostic_message(result: crate::view_block::ViewBlockResult) -> String {
    match result {
        crate::view_block::ViewBlockResult::Problem { diagnostic, .. } => diagnostic.message,
        crate::view_block::ViewBlockResult::Ready { .. } => String::new(),
    }
}

#[test]
fn a_stale_view_block_save_conflicts_in_a_read_only_vault() {
    use crate::view_block::{ViewBlockSaveRequest, ViewBlockTarget};

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("item.md"), "```view\nitem-view\n```\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let storage = SessionStorage {
        data_dir: data.path().to_path_buf(),
        read_only: true,
        ..SessionStorage::default()
    };
    let session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
    let parse = session
        .live_open("item-session", "item.md", None, 1)
        .unwrap();

    let error = session
        .save_view_block(&ViewBlockSaveRequest {
            name: None,
            path: "item.md".into(),
            target: ViewBlockTarget::Live {
                note_id: "item-session".into(),
                rev: parse.revision + 1,
                block_ordinal: 0,
            },
            sort: None,
            today: "2026-12-13".into(),
        })
        .unwrap_err();
    assert_eq!(error.code(), "revision_conflict");
}

#[test]
fn a_fence_inside_a_multiline_comment_does_not_shift_the_live_view_ordinal() {
    use crate::view_block::{ViewBlockRequest, ViewBlockResult, ViewBlockTarget};

    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::create_dir_all(dir.path().join("group")).unwrap();
    fs::write(
        dir.path().join(".notes-app/views/item-view.json"),
        r#"{"id":"item-view","name":"Item","kind":"list","source":{"folder":"group"}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("group/entry.md"), "Entry.\n").unwrap();
    let source = [
        "%%",
        "```view",
        "missing-view",
        "```",
        "%%",
        "",
        "```view",
        "item-view",
        "```",
        "",
    ]
    .join("\n");
    fs::write(dir.path().join("item.md"), &source).unwrap();
    let data = tempfile::tempdir().unwrap();
    let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
    let parse = session
        .live_open("item-session", "item.md", None, 1)
        .unwrap();

    let result = session
        .run_view_block(&ViewBlockRequest {
            path: "item.md".into(),
            target: ViewBlockTarget::Live {
                note_id: "item-session".into(),
                rev: parse.revision,
                block_ordinal: 0,
            },
            sort: None,
            cursor: None,
            page_size: 10,
            today: "2026-12-13".into(),
        })
        .unwrap();
    let ViewBlockResult::Ready { body, .. } = result else {
        panic!("the comment fence must not run as a view block: {result:?}");
    };
    assert_eq!(body, "item-view\n");
}

#[test]
fn live_view_blocks_follow_comrak_comment_boundaries() {
    use crate::view_block::{ViewBlockRequest, ViewBlockResult, ViewBlockTarget};

    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::create_dir_all(dir.path().join("group")).unwrap();
    fs::write(
        dir.path().join(".notes-app/views/item-view.json"),
        r#"{"id":"item-view","name":"Item","kind":"list","source":{"folder":"group"}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("group/entry.md"), "Entry.\n").unwrap();
    let source = [
        "> %%",
        "> item comment",
        "> ```view",
        "> hidden-view",
        "> ```",
        "> %%",
        "",
        "```view",
        "item-view",
        "```",
        "",
        "%%",
        "item comment",
        "text %% text",
        "```view",
        "hidden-view",
        "```",
        "%%",
        "",
        "```view",
        "item-view",
        "```",
        "",
    ]
    .join("\n");
    fs::write(dir.path().join("item.md"), &source).unwrap();
    let data = tempfile::tempdir().unwrap();
    let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
    let parse = session
        .live_open("item-session", "item.md", None, 1)
        .unwrap();
    let expected_positions = [source.find("```view\nitem-view").unwrap() as u32, {
        let after_inline = source.find("text %% text").unwrap();
        (after_inline + source[after_inline..].find("```view\nhidden-view").unwrap()) as u32
    }];
    assert_eq!(parse.view_blocks, expected_positions);

    for (block_ordinal, expected_position) in expected_positions.into_iter().enumerate() {
        let result = session
            .run_view_block(&ViewBlockRequest {
                path: "item.md".into(),
                target: ViewBlockTarget::Live {
                    note_id: "item-session".into(),
                    rev: parse.revision,
                    block_ordinal: block_ordinal as u32,
                },
                sort: None,
                cursor: None,
                page_size: 10,
                today: "2026-12-13".into(),
            })
            .unwrap();
        match (block_ordinal, result) {
            (0, ViewBlockResult::Ready { body, .. }) => assert_eq!(body, "item-view\n"),
            (
                1,
                ViewBlockResult::Problem {
                    body: Some(body), ..
                },
            ) => {
                assert_eq!(body, "hidden-view\n")
            }
            (_, result) => {
                panic!("core-reported block at {expected_position} had no body: {result:?}")
            }
        }
    }
}

#[test]
fn a_live_view_block_uses_its_core_ordinal_after_bom_crlf_and_unicode_text() {
    use crate::view_block::{ViewBlockRequest, ViewBlockResult, ViewBlockTarget};

    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::create_dir_all(dir.path().join("group")).unwrap();
    fs::write(
        dir.path().join(".notes-app/views/item-view.json"),
        r#"{"id":"item-view","name":"Item","kind":"list","source":{"folder":"group"}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("group/entry.md"), "Entry.\n").unwrap();
    let source = "\u{feff}🧭 café\r\n\r\n```view\r\nmissing-view\r\n```\r\n\r\n```view\r\nitem-view\r\n```\r\n";
    fs::write(dir.path().join("item.md"), source).unwrap();
    let data = tempfile::tempdir().unwrap();
    let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
    let parse = session
        .live_open("item-session", "item.md", None, 1)
        .unwrap();
    assert_eq!(parse.view_blocks.len(), 2);

    let result = session
        .run_view_block(&ViewBlockRequest {
            path: "item.md".into(),
            target: ViewBlockTarget::Live {
                note_id: "item-session".into(),
                rev: parse.revision,
                block_ordinal: 1,
            },
            sort: None,
            cursor: None,
            page_size: 10,
            today: "2026-12-13".into(),
        })
        .unwrap();
    let ViewBlockResult::Ready { body, .. } = result else {
        panic!("the second core-parsed view block should run: {result:?}");
    };
    assert_eq!(body, "item-view\n");
}

#[test]
fn live_view_block_run_and_save_reject_a_revision_that_became_stale() {
    use crate::source_offset::SourceEdit;
    use crate::view_block::{ViewBlockRequest, ViewBlockSaveRequest, ViewBlockTarget};

    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::create_dir_all(dir.path().join("group")).unwrap();
    fs::write(dir.path().join("group/entry.md"), "Entry.\n").unwrap();
    let source = "```view\n{\"name\":\"Item view\",\"kind\":\"list\",\"source\":{\"folder\":\"group\"}}\n```\n";
    fs::write(dir.path().join("item.md"), source).unwrap();
    let data = tempfile::tempdir().unwrap();
    let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
    let parsed = session
        .live_open("item-session", "item.md", None, 1)
        .unwrap();
    let target = ViewBlockTarget::Live {
        note_id: "item-session".into(),
        rev: parsed.revision,
        block_ordinal: 0,
    };
    session
        .live_edit(
            "item-session",
            parsed.revision + 1,
            &[vec![SourceEdit {
                from: source.len() as u32,
                to: source.len() as u32,
                insert: "\n".into(),
            }]],
        )
        .unwrap();

    assert_eq!(
        session
            .run_view_block(&ViewBlockRequest {
                path: "item.md".into(),
                target: target.clone(),
                sort: None,
                cursor: None,
                page_size: 10,
                today: "2026-12-13".into(),
            })
            .unwrap_err()
            .code(),
        "revision_conflict"
    );
    assert_eq!(
        session
            .save_view_block(&ViewBlockSaveRequest {
                name: None,
                path: "item.md".into(),
                target,
                sort: None,
                today: "2026-12-13".into(),
            })
            .unwrap_err()
            .code(),
        "revision_conflict"
    );
}

#[test]
fn stale_view_block_save_is_a_revision_conflict_in_a_read_only_session() {
    use crate::source_offset::SourceEdit;
    use crate::view_block::{ViewBlockSaveRequest, ViewBlockTarget};

    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("group")).unwrap();
    fs::write(dir.path().join("group/entry.md"), "Entry.\n").unwrap();
    let source = "```view\n{\"kind\":\"list\",\"source\":{\"folder\":\"group\"}}\n```\n";
    fs::write(dir.path().join("item.md"), source).unwrap();
    let data = tempfile::tempdir().unwrap();
    let storage = SessionStorage {
        data_dir: data.path().to_path_buf(),
        read_only: true,
        ..SessionStorage::default()
    };
    let session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
    let parsed = session
        .live_open("item-session", "item.md", None, 1)
        .unwrap();
    session
        .live_edit(
            "item-session",
            parsed.revision + 1,
            &[vec![SourceEdit {
                from: source.len() as u32,
                to: source.len() as u32,
                insert: "\n".into(),
            }]],
        )
        .unwrap();

    let error = session
        .save_view_block(&ViewBlockSaveRequest {
            name: None,
            path: "item.md".into(),
            target: ViewBlockTarget::Live {
                note_id: "item-session".into(),
                rev: parsed.revision,
                block_ordinal: 0,
            },
            sort: None,
            today: "2026-12-13".into(),
        })
        .unwrap_err();
    assert_eq!(error.code(), "revision_conflict");
}

#[test]
fn static_view_block_session_does_not_parse_lossy_note_text() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("item.md"), b"```view\nitem-view\n```\n\xff").unwrap();
    let data = tempfile::tempdir().unwrap();
    let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();

    let result = session
        .live_open("item-session", "item.md", None, 1)
        .unwrap_err();
    assert_eq!(result.code(), "invalid_encoding");
}

#[test]
fn view_block_reports_an_invalid_declared_view_file() {
    use crate::view_block::{ViewBlockRequest, ViewBlockResult, ViewBlockTarget};

    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::write(
        dir.path().join(".notes-app/views/item-view.json"),
        "{invalid",
    )
    .unwrap();
    fs::write(dir.path().join("item.md"), "```view\nitem-view\n```\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
    let parse = session
        .live_open("item-session", "item.md", None, 1)
        .unwrap();

    let result = session
        .run_view_block(&ViewBlockRequest {
            path: "item.md".into(),
            target: ViewBlockTarget::Live {
                note_id: "item-session".into(),
                rev: parse.revision,
                block_ordinal: 0,
            },
            sort: None,
            cursor: None,
            page_size: 10,
            today: "2026-12-13".into(),
        })
        .unwrap();
    let ViewBlockResult::Problem { body, diagnostic } = result else {
        panic!("an invalid declared view should produce a diagnostic: {result:?}");
    };
    assert_eq!(body.as_deref(), Some("item-view\n"));
    assert_eq!(diagnostic.code, "view_block_unknown_view");
    assert!(diagnostic.message.contains("invalid"));
}

#[test]
fn a_read_only_vault_stays_current_and_refresh_rescans() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "# Alpha\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let storage = SessionStorage {
        data_dir: data.path().to_path_buf(),
        read_only: true,
        ..SessionStorage::default()
    };
    let session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
    session.watch().unwrap();
    let eventually = |found: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !found() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        found()
    };
    let hits = |word: &str| session.search(word, 10).unwrap().len();

    // An edit made outside the app reaches the in-memory index through the watcher.
    fs::write(dir.path().join("entry.md"), "Watched word.\n").unwrap();
    assert!(eventually(&|| hits("Watched") > 0), "watched edit indexed");

    // Refresh forces a full in-memory rescan.
    fs::write(dir.path().join("Alpha.md"), "# Alpha\n\nRefreshed word.\n").unwrap();
    session.reconcile();
    assert!(eventually(&|| hits("Refreshed") > 0), "refresh rescanned");

    drop(session);
    assert!(
        !dir.path().join(".notes-app").exists(),
        "nothing written into the vault"
    );
    assert!(
        tree_snapshot(data.path()).is_empty(),
        "nothing written to app data"
    );
}

#[test]
fn a_read_only_vault_has_an_in_memory_index_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
        dir.path().join(".notes-app/vault.json"),
        r#"{ "vault_id": "../escape" }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "# Alpha\n\n- item ^first\n\nSee [[entry]].\n",
    )
    .unwrap();
    fs::write(dir.path().join("entry.md"), "Entry body.\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let before = tree_snapshot(dir.path());
    let storage = SessionStorage {
        data_dir: data.path().to_path_buf(),
        read_only: true,
        ..SessionStorage::default()
    };
    {
        let session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
        session.watch().unwrap();
        assert!(session.read_only());
        assert!(session.store_dir().is_none());
        assert!(!session.search("Alpha", 10).unwrap().is_empty());
        assert_eq!(session.backlinks("entry.md").unwrap().len(), 1);
        let source = session.read_note_source("Alpha.md").unwrap();
        assert!(source.vault_read_only);
        assert!(
            session
                .diagnostics()
                .iter()
                .any(|d| d.kind == crate::vault::DiagnosticKind::ReadOnlyVault)
        );
        assert!(
            session
                .diagnostics()
                .iter()
                .any(|d| d.kind == crate::vault::DiagnosticKind::InvalidVaultIdentity)
        );
        let refused = [
            session
                .save_note("Alpha.md", "changed", &source.revision)
                .err(),
            session.create_note("New.md", "").err(),
            session.create_folder("Folder").err(),
            session.rename("entry.md", "renamed.md").err(),
            session.trash("entry.md").err(),
            session.restore("entry.md").err(),
        ];
        for error in refused {
            assert_eq!(error.expect("refused").code(), "read_only");
        }
        session.reconcile();
        session.rebuild_index();
    }
    assert_eq!(
        tree_snapshot(dir.path()),
        before,
        "nothing written into the vault"
    );
    assert!(
        tree_snapshot(data.path()).is_empty(),
        "no device ID, index or drafts written"
    );
}

#[test]
fn a_writable_open_with_an_invalid_identity_falls_back_to_read_only_and_offers_recovery() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    let identity = dir.path().join(".notes-app/vault.json");
    let contents = r#"{ "vault_id": "../escape" }"#;
    fs::write(&identity, contents).unwrap();
    fs::write(dir.path().join("item.md"), "item\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let storage = SessionStorage {
        data_dir: data.path().to_path_buf(),
        ..SessionStorage::default()
    };
    let before = tree_snapshot(dir.path());
    let session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
    assert!(session.read_only());
    assert!(session.store_dir().is_none());
    assert_eq!(fs::read_to_string(&identity).unwrap(), contents);
    assert_eq!(
        tree_snapshot(dir.path()),
        before,
        "open never changes the bad ID"
    );
    assert!(
        tree_snapshot(data.path()).is_empty(),
        "no local store is created"
    );
    assert!(session.diagnostics().iter().any(
            |diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::InvalidVaultIdentity
        ));
    let banner = session
        .diagnostics()
        .into_iter()
        .find(|diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::ReadOnlyVault)
        .unwrap();
    assert!(banner.message.contains("invalid vault identity"));

    let session_id = session.vault_key().to_string();
    drop(session);

    let recovery_session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
    assert_ne!(recovery_session.vault_key(), session_id);
    let backup = recovery_session
        .backup_and_recreate_vault_identity()
        .unwrap()
        .unwrap();
    assert_eq!(fs::read(backup).unwrap(), contents.as_bytes());
    let new_id = crate::identity::read_vault_id(dir.path()).unwrap().unwrap();
    assert_ne!(new_id, session_id);
    assert!(
        recovery_session.read_only(),
        "recovery requires an explicit reopen"
    );
    assert!(
        tree_snapshot(data.path()).is_empty(),
        "recovery creates no local store"
    );
}

#[test]
fn an_unreadable_vault_identity_falls_back_to_read_only_without_path_keying() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/vault.json")).unwrap();
    fs::write(dir.path().join("item.md"), "item\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let storage = SessionStorage {
        data_dir: data.path().to_path_buf(),
        ..SessionStorage::default()
    };

    let first = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
    assert!(first.read_only());
    assert!(first.vault_key().len() >= 32);
    assert!(first.diagnostics().iter().any(
            |diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::InvalidVaultIdentity
        ));
    let first_key = first.vault_key().to_string();
    drop(first);

    let second = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
    assert_ne!(second.vault_key(), first_key);
    assert!(tree_snapshot(data.path()).is_empty());
    assert!(dir.path().join(".notes-app/vault.json").is_dir());
}

/// D50/D65 detection against real mounts and provider folders, run by hand and
/// recorded in `docs/spec/storage-and-sync.md`. Each check runs only when its variable
/// is set: `NOTES_STORAGE_PROBE_NETWORK_DIR` is a disposable folder on a network
/// mount (written to); `NOTES_STORAGE_PROBE_SYNC_PATH` is an existing path inside a
/// provider folder and `NOTES_STORAGE_PROBE_PLACEHOLDER_FILE` an evicted file, both
/// only inspected through metadata.
#[test]
#[ignore = "needs NOTES_STORAGE_PROBE_* paths; run with tools/storage-probe/run.sh or --ignored"]
fn storage_detection_platform_probe() {
    use crate::storage::{FilesystemKind, filesystem_kind, has_cloud_attributes_above};
    let mut ran = false;
    if let Some(dir) = std::env::var_os("NOTES_STORAGE_PROBE_NETWORK_DIR") {
        ran = true;
        let dir = PathBuf::from(dir).canonicalize().unwrap();
        assert_eq!(filesystem_kind(&dir), FilesystemKind::Network, "{dir:?}");
        let hit = crate::storage::sync_root_for(&dir, &[]).expect("a network mount warns");
        eprintln!("network: {dir:?} -> {}", hit.reason);

        let run = format!("storage-probe-{}", uuid::Uuid::new_v4());
        let refused = crate::storage::usable_index_dir(&dir.join(&run).join("chosen"));
        assert!(
            matches!(refused, Err(Error::IndexOnNetworkDrive(_))),
            "{refused:?}"
        );

        let local = tempfile::tempdir().unwrap();
        let vault = local.path().join("vault");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("entry.md"), "# Entry\n").unwrap();
        let storage = SessionStorage {
            data_dir: dir.join(&run).join("data"),
            settings_dir: Some(local.path().join("settings")),
            ..SessionStorage::default()
        };
        let refused = VaultSession::open_with(&vault, &storage, |_| {});
        assert!(
            matches!(refused, Err(Error::IndexOnNetworkDrive(_))),
            "index and drafts on a network mount: {:?}",
            refused.err()
        );
        assert!(
            !dir.join(&run).exists(),
            "refused before anything is created"
        );
        eprintln!("network: chosen folder and session store refused, nothing created");

        let remote_vault = dir.join(&run).join("vault");
        fs::create_dir_all(&remote_vault).unwrap();
        fs::write(remote_vault.join("entry.md"), "# Entry\n").unwrap();
        let storage = SessionStorage {
            data_dir: local.path().join("data"),
            settings_dir: Some(local.path().join("settings")),
            ..SessionStorage::default()
        };
        let session = VaultSession::open_with(&remote_vault, &storage, |_| {}).unwrap();
        assert!(
            session
                .diagnostics()
                .iter()
                .any(|diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::PossiblyRemote),
            "a vault on a network mount opens with a warning"
        );
        eprintln!("network: index refused, vault opened with a possibly-remote warning");
    }
    if let Some(path) = std::env::var_os("NOTES_STORAGE_PROBE_SYNC_PATH") {
        ran = true;
        let path = PathBuf::from(path);
        let hit = crate::storage::sync_root_for(&path, &[]).expect("a provider folder warns");
        eprintln!("sync: {path:?} -> {:?} ({})", hit.root, hit.reason);
    }
    if let Some(file) = std::env::var_os("NOTES_STORAGE_PROBE_PLACEHOLDER_FILE") {
        ran = true;
        let file = PathBuf::from(file);
        assert!(has_cloud_attributes_above(&file), "{file:?}");
        eprintln!("placeholder: {file:?} carries cloud attributes");
    }
    if !ran {
        eprintln!("storage probe skipped: no NOTES_STORAGE_PROBE_* variable is set");
    }
}

/// `context.compile` (D127) from an open session prints the bytes `notes context` prints,
/// which compiles from a separate read-only index of the same vault.
#[test]
fn compile_context_matches_the_cli_core_call_and_reports_a_too_small_limit_by_code() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/contexts")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"related":{"max_depth":2}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "---\nstatus: active\nrelated: [\"[[Beta]]\"]\n---\n# Alpha heading\n\n- [ ] Alpha task\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("Beta.md"),
        "---\nstatus: inactive\n---\n# Beta heading\n",
    )
    .unwrap();
    let spec = |max_chars: usize| {
        format!(
            r#"{{"id":"near","name":"Near","hops":[{{"predicate":"related","dir":"outgoing","depth":1}}],
               "include":{{"fields":["status"],"blocks":["heading","task"]}},
               "max_chars":{max_chars},"format":"markdown"}}"#
        )
    };
    fs::write(
        dir.path().join(".notes-app/contexts/near.json"),
        spec(10_000),
    )
    .unwrap();

    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();
    let request = crate::context::ContextRequest {
        context_id: "near".into(),
        note_path: "Alpha.md".into(),
    };
    let from_session = session.compile_context(&request).unwrap();

    let cli_index = tempfile::tempdir().unwrap();
    let cli_index_path = cli_index.path().join("index.sqlite");
    let vault = Vault::open(dir.path()).unwrap();
    let (mut index, _) = crate::index::Index::open(&cli_index_path).unwrap();
    index.sync(&vault).unwrap();
    drop(index);
    let reader = crate::index::IndexReader::open(&cli_index_path).unwrap();
    let from_cli_call = crate::context::compile(&vault, &reader, &request).unwrap();
    assert_eq!(from_session, from_cli_call);
    assert!(from_session.text.contains("Alpha heading"));
    assert!(from_session.text.contains("Beta heading"));

    fs::write(dir.path().join(".notes-app/contexts/near.json"), spec(3)).unwrap();
    let error = session.compile_context(&request).unwrap_err();
    assert_eq!(error.code(), "context_limit_too_small");
    assert!(
        error
            .to_string()
            .starts_with("context_limit_too_small: need ")
    );
}

/// 5.8 from the app: list, a dry run that writes nothing, a stale reviewed plan refused,
/// then the reviewed plan applied once and listed as applied.
#[test]
fn migrations_from_the_app_apply_only_the_reviewed_plan() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/migrations")).unwrap();
    fs::write(
        dir.path().join("Alpha.md"),
        "---\nowner: Alpha\n---\nA neutral entry.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        "{\n  \"owner\": { \"cardinality\": \"one\" }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/migrations/rename-owner.json"),
        r#"{"id":"rename-owner","description":"Rename owner","steps":[{"rename_predicate":{"from":"owner","to":"group"}}]}"#,
    )
    .unwrap();
    fs::write(dir.path().join(".notes-app/migrations/broken.json"), "{").unwrap();
    fs::write(
        dir.path().join(".notes-app/migrations/not an id.json"),
        "{}",
    )
    .unwrap();

    let (_idx, session, _events) = open(&dir);
    let listed = session.migrations().unwrap();
    let ids = listed.iter().map(|m| m.id.as_str()).collect::<Vec<_>>();
    assert_eq!(ids, ["broken", "rename-owner"]);
    assert!(listed[0].problem.is_some());
    assert_eq!(listed[1].description.as_deref(), Some("Rename owner"));
    assert!(!listed[1].applied);

    let before = fs::read(dir.path().join("Alpha.md")).unwrap();
    let plan = session.plan_migration("rename-owner").unwrap();
    assert_eq!(plan.status, "planned");
    assert!(plan.files.iter().any(|file| file.path == "Alpha.md"));
    assert_eq!(fs::read(dir.path().join("Alpha.md")).unwrap(), before);

    // The person reviewed this plan, then the note changed: the old plan is refused.
    fs::write(
        dir.path().join("Alpha.md"),
        "---\nowner: Alpha\n---\nA neutral entry, edited.\n",
    )
    .unwrap();
    let stale = session.apply_migration(&plan).unwrap_err();
    assert_eq!(stale.code(), "stale_plan");
    assert_eq!(
        fs::read_to_string(dir.path().join("Alpha.md")).unwrap(),
        "---\nowner: Alpha\n---\nA neutral entry, edited.\n"
    );

    let reviewed = session.plan_migration("rename-owner").unwrap();
    let applied = session.apply_migration(&reviewed).unwrap();
    assert_eq!(applied.status, "applied", "{:?}", applied.skipped);
    assert!(
        fs::read_to_string(dir.path().join("Alpha.md"))
            .unwrap()
            .contains("group: Alpha")
    );
    let listed = session.migrations().unwrap();
    assert!(listed.iter().any(|m| m.id == "rename-owner" && m.applied));
    let again = session.plan_migration("rename-owner").unwrap();
    assert_eq!(again.status, "already_applied");
}

#[test]
fn collaboration_paths_name_the_shared_note_or_the_opt_in() {
    let entity = crate::collab::encode_component("dev-1:7");
    let paths = vec![
        format!(".notes-app/yrs/{entity}/dev-2/000000000001.json"),
        format!(".notes-app/materializations/{entity}.json"),
        "Alpha.md".to_string(),
    ];
    assert_eq!(
        super::collab_paths(&paths),
        Some((vec!["dev-1:7".to_string()], false))
    );
    assert_eq!(
        super::collab_paths(&[".notes-app/collab.json".to_string()]),
        Some((Vec::new(), true))
    );
    assert_eq!(super::collab_paths(&["Alpha.md".to_string()]), None);
}

#[test]
fn canvas_moves_save_coordinates_and_keep_the_rest_of_the_view() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "Alpha body.\n").unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    let path = dir.path().join(".notes-app/views/spatial.json");
    fs::write(
        &path,
        "\u{feff}{\n  \"id\": \"spatial\",\n  \"name\": \"Spatial\",\n  \"kind\": \"graph\",\n  \"source\": \"notes\",\n  \"nodes\": [\n    { \"id\": \"text\", \"type\": \"text\", \"text\": \"Item\", \"x\": 0, \"y\": 0, \"width\": 10, \"height\": 10 },\n    { \"id\": \"note\", \"type\": \"file\", \"file\": \"Alpha.md\", \"canonical_id\": \"note-alpha\", \"x\": 5, \"y\": 5, \"width\": 20, \"height\": 30 }\n  ]\n}\n",
    )
    .unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let read = session.read_saved_view("spatial").unwrap();

    let saved = session
        .save_canvas_moves(crate::views::CanvasMoveRequest {
            view_id: "spatial".into(),
            expected_hash: read.hash.clone(),
            moves: vec![
                crate::graph::CanvasCardMove {
                    node_id: "text".into(),
                    x: -40,
                    y: 12,
                },
                crate::graph::CanvasCardMove {
                    node_id: "note".into(),
                    x: 300,
                    y: 8,
                },
            ],
        })
        .unwrap();
    let bytes = fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"{"));
    assert_eq!(session.read_saved_view("spatial").unwrap(), saved);
    assert_eq!(saved.view.canvas.nodes[0].x, -40);
    let position = saved.view.canvas.positions["note-alpha"];
    assert_eq!(
        (position.x, position.y, position.width, position.height),
        (300, 8, 20, 30)
    );
    assert_eq!(saved.view.name, "Spatial");

    // The hash from the first read is stale now: the move conflicts and writes nothing.
    let stale = session.save_canvas_moves(crate::views::CanvasMoveRequest {
        view_id: "spatial".into(),
        expected_hash: read.hash,
        moves: vec![crate::graph::CanvasCardMove {
            node_id: "text".into(),
            x: 1,
            y: 1,
        }],
    });
    assert!(matches!(stale, Err(Error::StalePlan(_))));
    assert_eq!(fs::read(&path).unwrap(), bytes);

    // An unknown card is refused and leaves the file as it was.
    let missing = session.save_canvas_moves(crate::views::CanvasMoveRequest {
        view_id: "spatial".into(),
        expected_hash: saved.hash.clone(),
        moves: vec![crate::graph::CanvasCardMove {
            node_id: "gone".into(),
            x: 1,
            y: 1,
        }],
    });
    assert!(matches!(missing, Err(Error::InvalidQuery(_))));
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn canvas_moves_refuse_a_view_that_is_not_a_canvas() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::write(
        dir.path().join(".notes-app/views/items.json"),
        "{ \"id\": \"items\", \"name\": \"Items\", \"kind\": \"list\", \"source\": \"notes\" }\n",
    )
    .unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let read = session.read_saved_view("items").unwrap();
    let result = session.save_canvas_moves(crate::views::CanvasMoveRequest {
        view_id: "items".into(),
        expected_hash: read.hash,
        moves: Vec::new(),
    });
    assert!(matches!(result, Err(Error::InvalidQuery(_))));
}

fn write_canvas_view(dir: &tempfile::TempDir, nodes: &str) {
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::write(
        dir.path().join(".notes-app/views/spatial.json"),
        format!("{{ \"id\": \"spatial\", \"name\": \"Spatial\", \"kind\": \"graph\", \"source\": \"notes\", \"nodes\": {nodes} }}\n"),
    )
    .unwrap();
}

#[test]
fn canvas_cards_are_added_bound_to_note_identity_and_removed_without_touching_notes() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "Alpha body.\n").unwrap();
    write_canvas_view(
        &dir,
        "[{ \"id\": \"text\", \"type\": \"text\", \"text\": \"Item\", \"x\": 0, \"y\": 0, \"width\": 10, \"height\": 10 }]",
    );
    let (_index_dir, session, _events) = open(&dir);
    let read = session.read_saved_view("spatial").unwrap();
    let identity = session.note_identity_id("Alpha.md").unwrap();

    let saved = session
        .save_canvas_edits(crate::views::CanvasEditRequest {
            view_id: "spatial".into(),
            expected_hash: read.hash.clone(),
            add: vec![
                crate::views::CanvasCardAdd::Note {
                    path: "Alpha.md".into(),
                    x: 40,
                    y: 50,
                },
                crate::views::CanvasCardAdd::Text {
                    text: "Second".into(),
                    x: -10,
                    y: 0,
                },
            ],
            remove: vec!["text".into()],
            texts: Vec::new(),
        })
        .unwrap();
    let nodes = &saved.view.canvas.nodes;
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0].file.as_deref(), Some("Alpha.md"));
    assert_eq!((nodes[0].x, nodes[0].y), (40, 50));
    assert_eq!(
        nodes[0].canonical_id,
        identity.filter(|id| id != "Alpha.md")
    );
    assert_eq!(nodes[1].text.as_deref(), Some("Second"));
    assert_ne!(nodes[0].id, nodes[1].id);
    assert_eq!(
        fs::read_to_string(dir.path().join("Alpha.md")).unwrap(),
        "Alpha body.\n"
    );

    // Not a note, a stale hash: refused, and the view file stays as saved.
    let bytes = fs::read(dir.path().join(".notes-app/views/spatial.json")).unwrap();
    let missing = session.save_canvas_edits(crate::views::CanvasEditRequest {
        view_id: "spatial".into(),
        expected_hash: saved.hash.clone(),
        add: vec![crate::views::CanvasCardAdd::Note {
            path: "Missing.md".into(),
            x: 0,
            y: 0,
        }],
        remove: Vec::new(),
        texts: Vec::new(),
    });
    assert!(matches!(missing, Err(Error::InvalidQuery(_))));
    let stale = session.save_canvas_edits(crate::views::CanvasEditRequest {
        view_id: "spatial".into(),
        expected_hash: read.hash,
        add: Vec::new(),
        remove: vec![nodes[1].id.clone()],
        texts: Vec::new(),
    });
    assert!(matches!(stale, Err(Error::StalePlan(_))));
    assert_eq!(
        fs::read(dir.path().join(".notes-app/views/spatial.json")).unwrap(),
        bytes
    );
}

#[test]
fn obsidian_canvas_imports_as_a_new_view_and_exports_without_replacing_a_file() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "Alpha body.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let text = r#"{
  "nodes": [
    { "id": "n1", "type": "file", "file": "Alpha.md", "x": 10, "y": 20, "width": 400, "height": 300 },
    { "id": "n2", "type": "text", "text": "Item", "x": 500, "y": 20, "width": 200, "height": 100 }
  ],
  "edges": [{ "id": "e1", "fromNode": "n1", "toNode": "n2" }]
}"#;
    let first = session.import_canvas("Item map", text).unwrap();
    let second = session.import_canvas("Item map", text).unwrap();
    assert_eq!(first.view.id, "item-map");
    assert_eq!(second.view.id, "item-map-2", "a taken ID is never replaced");
    for (name, id) in [
        ("Open entries / Alpha", "open-entries-alpha"),
        ("··", "canvas"),
    ] {
        let named = session.import_canvas(name, text).unwrap();
        assert_eq!(named.view.id, id, "named as a view saved from a block is");
    }
    assert_eq!(first.view.kind, crate::views::SavedViewKind::Graph);
    assert_eq!(first.view.canvas.edges.len(), 1);
    let identity = session
        .note_identity_id("Alpha.md")
        .unwrap()
        .filter(|id| id != "Alpha.md");
    assert!(
        identity.is_some(),
        "an indexed note has a canonical identity"
    );
    assert_eq!(first.view.canvas.nodes[0].canonical_id, identity);

    fs::write(dir.path().join("Item map.canvas"), "taken").unwrap();
    let exported = session.export_canvas("item-map").unwrap();
    assert_eq!(exported, "Item map 2.canvas");
    assert_eq!(
        fs::read_to_string(dir.path().join("Item map.canvas")).unwrap(),
        "taken"
    );
    let json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join(&exported)).unwrap()).unwrap();
    assert_eq!(json["nodes"][0]["file"], "Alpha.md");
    assert!(
        json["nodes"][0].get("canonical_id").is_none(),
        "no app IDs leave the app"
    );
    assert_eq!(json["nodes"][0]["x"], 10);

    assert!(matches!(
        session.import_canvas("Bad", "{ not json"),
        Err(Error::InvalidQuery(_))
    ));
}

#[test]
fn an_attachment_is_saved_in_the_notes_folder_and_a_repeated_name_gets_a_new_one() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("Group")).unwrap();
    fs::write(dir.path().join("Group/Alpha.md"), "# Alpha\n").unwrap();
    fs::write(dir.path().join("Root.md"), "# Root\n").unwrap();
    let (_idx, session, _events) = open(&dir);

    let first = session
        .save_attachment("Group/Alpha.md", "Bravo.png", b"first")
        .unwrap();
    assert_eq!(first, "Group/Bravo.png");
    // The link to it works at once: the editor draws the image as soon as it is inserted.
    let resolved = session.resolve_link("Bravo.png").unwrap();
    assert_eq!(
        resolved.map(|target| target.path).as_deref(),
        Some(first.as_str())
    );
    let second = session
        .save_attachment("Group/Alpha.md", "Bravo.png", b"second")
        .unwrap();
    assert_eq!(second, "Group/Bravo 2.png");
    assert_eq!(fs::read(dir.path().join(&first)).unwrap(), b"first");
    assert_eq!(fs::read(dir.path().join(&second)).unwrap(), b"second");

    // A note at the vault root keeps its attachments at the root.
    let root = session
        .save_attachment("Root.md", "Charlie.webp", b"root")
        .unwrap();
    assert_eq!(root, "Charlie.webp");
}

#[test]
fn an_attachment_name_loses_what_would_break_its_embed() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "").unwrap();
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();

    for (name, saved) in [
        ("shot#1.png", "shot-1.png"),
        ("a [b]]c.png", "a -b--c.png"),
        ("x^y|z.png", "x-y-z.png"),
        // Still never replaces the file saved under the cleaned name.
        ("shot]1.png", "shot-1 2.png"),
    ] {
        let created = session.save_attachment("Alpha.md", name, b"image").unwrap();
        assert_eq!(created, saved, "{name}");
        assert!(dir.path().join(saved).is_file(), "{name}");
        // The embed's link names the whole file.
        let html = crate::render_markdown(&format!("![[{created}]]")).html;
        let href = format!("href=\"{}\"", saved.replace(' ', "%20"));
        assert!(html.contains(&href), "{name}: {html}");
    }
}

#[test]
fn an_attachment_takes_a_name_no_other_file_in_the_vault_has() {
    // `![[photo.png]]` goes to one file in the whole vault, so the new one must not share it.
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("Group")).unwrap();
    fs::write(dir.path().join("Group/Alpha.md"), "# Alpha\n").unwrap();
    fs::write(dir.path().join("Photo.png"), b"older").unwrap();
    let (_idx, session, _events) = open(&dir);
    let created = session
        .save_attachment("Group/Alpha.md", "photo.png", b"newer")
        .unwrap();
    assert_eq!(created, "Group/photo 2.png");
    let resolved = session.resolve_link("photo 2.png").unwrap();
    assert_eq!(resolved.map(|target| target.path), Some(created));
}

#[test]
fn an_attachment_name_with_a_separator_or_hidden_start_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "# Alpha\n").unwrap();
    let (_idx, session, _events) = open(&dir);
    let before = tree_snapshot(dir.path());
    for name in [
        "a/b.png",
        "..\\b.png",
        "../b.png",
        ".hidden.png",
        "",
        "a:b.png",
    ] {
        let error = session
            .save_attachment("Alpha.md", name, b"bytes")
            .expect_err(name);
        assert_eq!(error.code(), "invalid_path", "{name}");
    }
    assert_eq!(tree_snapshot(dir.path()), before, "nothing was written");
}

#[test]
fn an_attachment_must_belong_to_a_note_in_the_vault() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "# Alpha\n").unwrap();
    let (_idx, session, _events) = open(&dir);
    for note in ["../Alpha.md", "Missing.md"] {
        assert!(
            session
                .save_attachment(note, "Bravo.png", b"bytes")
                .is_err(),
            "{note}"
        );
    }
    assert!(!dir.path().join("Bravo.png").exists());
}

#[test]
fn an_attachment_over_the_size_limit_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "# Alpha\n").unwrap();
    let (_idx, session, _events) = open(&dir);
    let limit = VaultSession::ATTACHMENT_LIMIT_BYTES;
    assert_eq!(limit, 25 * 1024 * 1024);
    let at_limit = vec![0u8; limit];
    assert!(
        session
            .save_attachment("Alpha.md", "Fits.png", &at_limit)
            .is_ok()
    );
    let over = vec![0u8; limit + 1];
    let error = session
        .save_attachment("Alpha.md", "Big.png", &over)
        .expect_err("over the limit");
    assert_eq!(error.code(), "attachment_too_large");
    assert!(!dir.path().join("Big.png").exists());
}

#[test]
fn a_read_only_vault_refuses_attachments_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "# Alpha\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let before = tree_snapshot(dir.path());
    let storage = SessionStorage {
        data_dir: data.path().to_path_buf(),
        read_only: true,
        ..SessionStorage::default()
    };
    let session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
    let error = session
        .save_attachment("Alpha.md", "Bravo.png", b"bytes")
        .expect_err("refused");
    assert_eq!(error.code(), "read_only");
    drop(session);
    assert_eq!(tree_snapshot(dir.path()), before);
}

mod layout_maker {
    use super::*;
    use crate::layouts::{
        LayoutCopyRequest, LayoutDeleteRequest, LayoutEdit, LayoutMakerEditRequest,
        LayoutPathSegment, LayoutRestoreTextRequest, LayoutUndeleteRequest,
    };

    // Hand-written with four-space indentation, no final newline and unknown members.
    const HAND_WRITTEN: &str = r#"{
    "format": 2,
    "id": "main",
    "future_layout_member": { "keep": true },
    "root": {
        "type": "row",
        "weights": [2, 1],
        "future_node_member": "keep",
        "children": [
            { "tabs": [{ "name": "first", "kind": "list", "source": { "folder": "/" }, "future_panel_member": 1 }] },
            { "tabs": [{ "id": "second", "kind": "list", "source": { "folder": "/" } }] }
        ]
    }
}"#;

    fn key(name: &str) -> LayoutPathSegment {
        LayoutPathSegment::Key(name.into())
    }

    fn index(value: usize) -> LayoutPathSegment {
        LayoutPathSegment::Index(value)
    }

    fn group(position: usize) -> Vec<LayoutPathSegment> {
        vec![key("root"), key("children"), index(position)]
    }

    struct Setup {
        dir: tempfile::TempDir,
        session: VaultSession,
        _index_dir: Box<dyn std::any::Any>,
    }

    impl std::ops::Deref for Setup {
        type Target = VaultSession;
        fn deref(&self) -> &VaultSession {
            &self.session
        }
    }

    fn setup(text: &str) -> Setup {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Alpha.md"), "item\n").unwrap();
        let (_index_dir, session, _events) = open(&dir);
        let layouts = dir.path().join(".notes-app/layouts");
        fs::create_dir_all(&layouts).unwrap();
        fs::write(layouts.join("main.json"), text).unwrap();
        Setup {
            dir,
            session,
            _index_dir: Box::new(_index_dir),
        }
    }

    fn read(setup: &Setup) -> String {
        fs::read_to_string(setup.dir.path().join(".notes-app/layouts/main.json")).unwrap()
    }

    fn request(text: &str, edit: LayoutEdit) -> LayoutMakerEditRequest {
        LayoutMakerEditRequest {
            id: "main".into(),
            edit,
            expected_hash: blake3::hash(text.as_bytes()).to_hex().to_string(),
            base_json: text.into(),
        }
    }

    #[test]
    fn a_no_op_edit_leaves_the_file_byte_identical() {
        let setup = setup(HAND_WRITTEN);
        let result = setup
            .apply_layout_maker_edit(request(
                HAND_WRITTEN,
                LayoutEdit::SetLayoutName { name: None },
            ))
            .unwrap();
        assert!(!result.changed);
        assert_eq!(read(&setup), HAND_WRITTEN);
        let text = setup.read_layout_text("main").unwrap();
        assert_eq!(text.text, HAND_WRITTEN);
        assert_eq!(text.hash, result.document.hash);
    }

    #[test]
    fn moving_a_panel_writes_its_explicit_id_first_and_keeps_unknown_members() {
        let setup = setup(HAND_WRITTEN);
        let result = setup
            .apply_layout_maker_edit(request(
                HAND_WRITTEN,
                LayoutEdit::MoveSibling {
                    node: group(0),
                    offset: 1,
                },
            ))
            .unwrap();
        assert!(result.changed);
        assert_eq!(result.previous_text, HAND_WRITTEN);
        let written = read(&setup);
        assert_eq!(written, result.text);
        assert!(written.ends_with("}\n"));
        assert!(written.contains("\n  \"format\": 2"));
        assert_eq!(
            result.document.raw["root"]["children"][1]["tabs"][0]["id"],
            "main:/root/children/0/tabs/0:list"
        );
        assert_eq!(result.document.raw["future_layout_member"]["keep"], true);
        assert_eq!(result.document.raw["root"]["future_node_member"], "keep");
        assert_eq!(
            result.document.raw["root"]["children"][1]["tabs"][0]["future_panel_member"],
            1
        );
        assert_eq!(
            result.document.raw["root"]["weights"],
            serde_json::json!([1, 2])
        );
        assert!(result.document.diagnostics.is_empty());
        let positions = [
            "\"format\"",
            "\"id\"",
            "\"future_layout_member\"",
            "\"root\"",
        ]
        .map(|name| written.find(name).unwrap());
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn a_rejected_edit_writes_nothing() {
        let setup = setup(HAND_WRITTEN);
        // A list panel needs a source, so the reader would report a diagnostic.
        let outcome = setup.apply_layout_maker_edit(request(
            HAND_WRITTEN,
            LayoutEdit::AddPanel {
                group: group(0),
                index: 1,
                panel: serde_json::json!({ "kind": "list" }),
            },
        ));
        assert!(matches!(outcome, Err(Error::InvalidQuery(_))));
        assert_eq!(read(&setup), HAND_WRITTEN);
    }

    #[test]
    fn an_unparseable_file_writes_nothing_and_says_why() {
        let broken = "{ \"format\": 2, \"id\": ";
        let setup = setup(broken);
        let outcome = setup.apply_layout_maker_edit(request(
            broken,
            LayoutEdit::SetLayoutName {
                name: Some("Alpha".into()),
            },
        ));
        assert!(matches!(outcome, Err(Error::InvalidQuery(_))));
        assert_eq!(read(&setup), broken);
    }

    #[test]
    fn a_hand_edit_elsewhere_is_kept_when_the_single_change_is_applied_again() {
        let setup = setup(HAND_WRITTEN);
        let edited_by_hand = HAND_WRITTEN.replace(
            "\"id\": \"second\"",
            "\"id\": \"second\", \"name\": \"Beta\"",
        );
        fs::write(
            setup.dir.path().join(".notes-app/layouts/main.json"),
            &edited_by_hand,
        )
        .unwrap();
        let result = setup
            .apply_layout_maker_edit(request(
                HAND_WRITTEN,
                LayoutEdit::RenamePanel {
                    panel: vec![
                        key("root"),
                        key("children"),
                        index(0),
                        key("tabs"),
                        index(0),
                    ],
                    name: Some("Alpha".into()),
                },
            ))
            .unwrap();
        assert!(result.reapplied);
        assert_eq!(
            result.document.raw["root"]["children"][0]["tabs"][0]["name"],
            "Alpha"
        );
        assert_eq!(
            result.document.raw["root"]["children"][1]["tabs"][0]["name"],
            "Beta"
        );
    }

    #[test]
    fn a_hand_edit_in_the_edited_part_is_a_conflict_and_the_file_is_untouched() {
        let setup = setup(HAND_WRITTEN);
        let edited_by_hand = HAND_WRITTEN.replace("\"first\"", "\"hand\"");
        fs::write(
            setup.dir.path().join(".notes-app/layouts/main.json"),
            &edited_by_hand,
        )
        .unwrap();
        let outcome = setup.apply_layout_maker_edit(request(
            HAND_WRITTEN,
            LayoutEdit::RenamePanel {
                panel: vec![
                    key("root"),
                    key("children"),
                    index(0),
                    key("tabs"),
                    index(0),
                ],
                name: Some("Alpha".into()),
            },
        ));
        assert!(matches!(outcome, Err(Error::StalePlan(_))));
        assert_eq!(read(&setup), edited_by_hand);
    }

    #[test]
    fn a_file_that_stopped_parsing_after_the_read_is_not_written() {
        let setup = setup(HAND_WRITTEN);
        let broken = "not json";
        fs::write(
            setup.dir.path().join(".notes-app/layouts/main.json"),
            broken,
        )
        .unwrap();
        let outcome = setup.apply_layout_maker_edit(request(
            HAND_WRITTEN,
            LayoutEdit::SetLayoutName {
                name: Some("Alpha".into()),
            },
        ));
        assert!(matches!(outcome, Err(Error::InvalidQuery(_))));
        assert_eq!(read(&setup), broken);
    }

    #[test]
    fn undo_and_redo_restore_the_exact_text_and_refuse_a_changed_file() {
        let setup = setup(HAND_WRITTEN);
        let changed = setup
            .apply_layout_maker_edit(request(
                HAND_WRITTEN,
                LayoutEdit::SetLayoutName {
                    name: Some("Alpha".into()),
                },
            ))
            .unwrap();
        let undone = setup
            .restore_layout_text(LayoutRestoreTextRequest {
                id: "main".into(),
                text: changed.previous_text.clone(),
                expected_hash: changed.document.hash.clone(),
            })
            .unwrap();
        assert_eq!(read(&setup), HAND_WRITTEN);
        let redone = setup
            .restore_layout_text(LayoutRestoreTextRequest {
                id: "main".into(),
                text: changed.text.clone(),
                expected_hash: undone.hash.clone(),
            })
            .unwrap();
        assert_eq!(read(&setup), changed.text);
        // The file moved on, so undoing the old revision conflicts.
        let stale = setup.restore_layout_text(LayoutRestoreTextRequest {
            id: "main".into(),
            text: HAND_WRITTEN.into(),
            expected_hash: undone.hash,
        });
        assert!(matches!(stale, Err(Error::StalePlan(_))));
        // Text the reader rejects is never restored.
        let invalid = setup.restore_layout_text(LayoutRestoreTextRequest {
            id: "main".into(),
            text: "{".into(),
            expected_hash: redone.hash,
        });
        assert!(matches!(invalid, Err(Error::InvalidQuery(_))));
        assert_eq!(read(&setup), changed.text);
    }

    #[test]
    fn copy_delete_and_undelete_never_remove_a_layout_file() {
        let setup = setup(HAND_WRITTEN);
        let copy = setup
            .copy_layout_file(LayoutCopyRequest {
                source_id: "main".into(),
                new_id: "second".into(),
                name: Some("Second".into()),
            })
            .unwrap();
        assert_eq!(copy.spec.id, "second");
        assert_eq!(copy.raw["future_layout_member"]["keep"], true);
        assert!(matches!(
            setup.copy_layout_file(LayoutCopyRequest {
                source_id: "main".into(),
                new_id: "second".into(),
                name: None,
            }),
            Err(Error::StalePlan(_))
        ));

        let stale = setup.delete_layout_file(LayoutDeleteRequest {
            id: "second".into(),
            expected_hash: "0".into(),
        });
        assert!(matches!(stale, Err(Error::StalePlan(_))));
        let deleted = setup
            .delete_layout_file(LayoutDeleteRequest {
                id: "second".into(),
                expected_hash: copy.hash.clone(),
            })
            .unwrap();
        let layouts = setup.dir.path().join(".notes-app/layouts");
        assert!(!layouts.join("second.json").exists());
        assert!(layouts.join(".deleted").join(&deleted.deleted_as).is_file());
        assert!(setup.layouts().get("second").is_none());

        // A second deletion of the same ID does not overwrite the first.
        let again = setup
            .copy_layout_file(LayoutCopyRequest {
                source_id: "main".into(),
                new_id: "second".into(),
                name: None,
            })
            .unwrap();
        let second = setup
            .delete_layout_file(LayoutDeleteRequest {
                id: "second".into(),
                expected_hash: again.hash,
            })
            .unwrap();
        assert_ne!(second.deleted_as, deleted.deleted_as);

        let restored = setup
            .undelete_layout_file(LayoutUndeleteRequest {
                id: "second".into(),
                deleted_as: deleted.deleted_as.clone(),
            })
            .unwrap();
        assert_eq!(restored.hash, copy.hash);
        assert!(matches!(
            setup.undelete_layout_file(LayoutUndeleteRequest {
                id: "second".into(),
                deleted_as: second.deleted_as,
            }),
            Err(Error::StalePlan(_))
        ));
        assert!(matches!(
            setup.undelete_layout_file(LayoutUndeleteRequest {
                id: "other".into(),
                deleted_as: "../main.json".into(),
            }),
            Err(Error::InvalidQuery(_))
        ));
    }
}

fn relation_vault(predicates: Option<&str>) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "- linked:: [[Bravo]]\n").unwrap();
    fs::write(dir.path().join("Bravo.md"), "Entry.\n").unwrap();
    let file = dir.path().join(".notes-app/predicates.json");
    if let Some(text) = predicates {
        fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
        fs::write(&file, text).unwrap();
    }
    (dir, file)
}

fn inverse_draft(inverse: &str) -> RelationDraft {
    RelationDraft {
        inverse: Some(inverse.into()),
        ..RelationDraft::default()
    }
}

#[test]
fn defining_a_relation_creates_the_file_and_its_inverse_works() {
    let (dir, file) = relation_vault(None);
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();

    let before = session.relation_definition("linked").unwrap();
    assert!(!before.declared);
    assert_eq!(before.file_hash, None);

    let saved = session
        .define_relation("linked", &inverse_draft("linked_from"), None)
        .unwrap();
    session.wait_for_index_barrier().unwrap();

    assert!(saved.declared);
    assert_eq!(saved, session.relation_definition("linked").unwrap());
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "{\n  \"linked\": {\n    \"inverse\": \"linked_from\"\n  }\n}\n"
    );
    let inferred = session.inferred_edges("linked_from", 10).unwrap();
    assert_eq!(inferred.edges.len(), 1);
    assert_eq!(inferred.edges[0].source_path, "Bravo.md");
    assert_eq!(inferred.edges[0].target_path, "Alpha.md");
    assert_eq!(
        session.relation_definition("linked_from").unwrap().draft,
        inverse_draft("linked")
    );
}

#[test]
fn defining_a_relation_keeps_other_entries_and_unknown_keys() {
    let (dir, file) = relation_vault(Some(
        "{\r\n  \"other\": {\"symmetric\": true},\r\n  \"linked\": {\"range\": [\"item\"], \"promote\": [{\"heading\": \"Entry\"}], \"cardinality\": \"many\", \"note\": 1}\r\n}\r\n",
    ));
    let (_idx, session, _events) = open(&dir);
    let read = session.relation_definition("linked").unwrap();
    assert!(read.declared);

    let draft = RelationDraft {
        transitive: true,
        ..RelationDraft::default()
    };
    session
        .define_relation("linked", &draft, read.file_hash.as_deref())
        .unwrap();

    let text = fs::read_to_string(&file).unwrap();
    assert_eq!(
        text.matches('\n').count(),
        text.matches("\r\n").count(),
        "{text}"
    );
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "linked": {
                "cardinality": "many",
                "note": 1,
                "promote": [{"heading": "Entry"}],
                "range": ["item"],
                "transitive": true
            },
            "other": {"symmetric": true}
        })
    );
    assert!(text.find("\"linked\"").unwrap() < text.find("\"other\"").unwrap());
}

#[test]
fn answering_no_removes_what_an_earlier_yes_wrote() {
    let (dir, file) = relation_vault(Some(
        r#"{"linked":{"inverse":"linked_from","transitive":true,"max_depth":3,"cardinality":"one"}}"#,
    ));
    let (_idx, session, _events) = open(&dir);
    let read = session.relation_definition("linked").unwrap();
    assert_eq!(
        read.draft,
        RelationDraft {
            inverse: Some("linked_from".into()),
            transitive: true,
            single: true,
            symmetric: false,
        }
    );

    session
        .define_relation(
            "linked",
            &RelationDraft::default(),
            read.file_hash.as_deref(),
        )
        .unwrap();

    let value: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(value, serde_json::json!({"linked": {}}));
}

/// Every settings file a person can write by hand, saved twice: as it is, and with the byte
/// order mark that some Windows editors put before the text.
#[test]
fn settings_files_with_a_byte_order_mark_are_read_like_those_without_one() {
    let read = |mark: &str| {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join(".notes-app");
        for (file, text) in [
            ("collab.json", r#"{ "folders": ["Shared"] }"#),
            ("concepts/topic.ndjson", r#"{ "id": "alpha" }"#),
            (
                "contexts/near.json",
                r#"{ "id": "near", "name": "Near", "hops": [], "include": { "fields": [], "blocks": ["heading"] }, "max_chars": 1000, "format": "markdown" }"#,
            ),
            (
                "keymap.json",
                r#"[{ "key": "Mod-k", "command": "search", "when": "panel:editor" }]"#,
            ),
            ("mapping.json", r#"{ "base": "https://example.org/" }"#),
            ("predicates.json", r#"{ "linked": { "symmetric": true } }"#),
            (
                "schemas/other-name.schema.json",
                r#"{ "$id": "item", "type": "object", "properties": {} }"#,
            ),
            (
                "schemes/topic.json",
                r#"{ "title": "Topic", "rdf_map": { "linked": "https://example.org/linked" } }"#,
            ),
            ("sync.json", r#"{ "sync_roots": ["/alpha"] }"#),
            (
                "tasks.json",
                r#"[{ "char": "!", "label": "Urgent", "counts": "open" }]"#,
            ),
            (
                "views/alpha.json",
                r#"{ "id": "alpha", "name": "Alpha", "kind": "list", "source": { "schema": "item" }, "fields": [] }"#,
            ),
        ] {
            let path = app.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("{mark}{text}\n")).unwrap();
        }
        fs::write(dir.path().join("Alpha.md"), "# Alpha\n").unwrap();

        let relations = crate::predicates::PredicateRegistry::load(dir.path()).unwrap();
        // The hash is of the file as it is, so adding or dropping the mark is a change.
        assert_eq!(
            relations.content_hash,
            blake3::hash(&fs::read(app.join("predicates.json")).unwrap())
                .to_hex()
                .to_string()
        );
        let concepts = crate::concepts::ConceptRegistry::load(dir.path());
        let views = crate::views::SavedViewRegistry::load(dir.path());
        let keymap = crate::keymap::KeymapFile::load(dir.path());
        let mapping = crate::mapping::Mapping::load(dir.path()).unwrap();
        let tasks = crate::metadata::TaskStatusMap::load(dir.path());
        let (_idx, session, _events) = open(&dir);
        session.wait_for_index_barrier().unwrap();
        let context = session.compile_context(&crate::context::ContextRequest {
            context_id: "near".into(),
            note_path: "Alpha.md".into(),
        });
        [
            format!("{:?}", crate::collab::CollabConfig::load(dir.path())),
            format!("{:?} {:?}", concepts.schemes, concepts.concepts),
            format!("{:?}", context.map(|packet| packet.text)),
            format!("{:?}", keymap.bindings),
            format!("{mapping:?}"),
            format!("{:?}", relations.definitions),
            format!(
                "{:?}",
                session
                    .schema_status()
                    .unwrap()
                    .iter()
                    .map(|status| (&status.schema_id, status.state))
                    .collect::<Vec<_>>()
            ),
            format!("{:?}", crate::storage::SyncSettings::load(&app).sync_roots),
            format!("{:?}", tasks.diagnostics()),
            format!("{:?} {:?}", views.views, views.diagnostics),
        ]
    };
    assert_eq!(read("\u{feff}"), read(""));
}

#[test]
fn editing_a_relation_keeps_the_byte_order_mark() {
    let (dir, file) = relation_vault(Some("\u{feff}{ \"other\": {} }"));
    let (_idx, session, _events) = open(&dir);
    let read = session.relation_definition("linked").unwrap();
    session
        .define_relation(
            "linked",
            &inverse_draft("linked_from"),
            read.file_hash.as_deref(),
        )
        .unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "\u{feff}{\n  \"linked\": {\n    \"inverse\": \"linked_from\"\n  },\n  \"other\": {}\n}\n"
    );
}

#[test]
fn a_hand_edit_made_meanwhile_is_kept() {
    let (dir, file) = relation_vault(Some(r#"{"linked":{}}"#));
    let (_idx, session, _events) = open(&dir);
    let read = session.relation_definition("linked").unwrap();
    let edited = r#"{"linked":{"symmetric":true}}"#;
    fs::write(&file, edited).unwrap();

    for expected in [read.file_hash.as_deref(), None] {
        let error = session
            .define_relation("linked", &inverse_draft("linked_from"), expected)
            .unwrap_err();
        assert!(matches!(error, Error::StalePlan(_)), "{error}");
        assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    }

    fs::remove_file(&file).unwrap();
    let error = session
        .define_relation(
            "linked",
            &RelationDraft::default(),
            read.file_hash.as_deref(),
        )
        .unwrap_err();
    assert!(matches!(error, Error::StalePlan(_)), "{error}");
    assert!(!file.exists());
}

#[test]
fn an_unreadable_definition_file_is_left_alone() {
    for text in [
        "{\"linked\": {,}",
        "[1]",
        r#"{"linked": 1}"#,
        r#"{"other":{"symmetric":true},"other":{}}"#,
    ] {
        let (dir, file) = relation_vault(Some(text));
        let (_idx, session, _events) = open(&dir);
        let read = session.relation_definition("linked");
        assert!(
            matches!(read, Err(Error::UnsafePatch(_))),
            "{text}: {read:?}"
        );
        let hash = blake3::hash(text.as_bytes()).to_hex().to_string();
        let error = session
            .define_relation("linked", &RelationDraft::default(), Some(&hash))
            .unwrap_err();
        assert!(matches!(error, Error::UnsafePatch(_)), "{text}: {error}");
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }
}

#[test]
fn contradictory_relation_answers_are_refused() {
    let (dir, file) = relation_vault(Some(r#"{"linked":{"asymmetric":true}}"#));
    let (_idx, session, _events) = open(&dir);
    let hash = session.relation_definition("linked").unwrap().file_hash;
    let symmetric = RelationDraft {
        symmetric: true,
        ..RelationDraft::default()
    };
    let both_ways = RelationDraft {
        symmetric: true,
        ..inverse_draft("linked_from")
    };

    for (name, draft) in [
        ("other", both_ways),
        ("linked", inverse_draft("linked")),
        ("linked", symmetric),
        ("linked", inverse_draft("a::b")),
        ("^linked", RelationDraft::default()),
        ("  ", RelationDraft::default()),
    ] {
        let error = session
            .define_relation(name, &draft, hash.as_deref())
            .unwrap_err();
        assert!(matches!(error, Error::InvalidQuery(_)), "{name}: {error}");
    }
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        r#"{"linked":{"asymmetric":true}}"#
    );
}

#[test]
fn a_read_only_vault_refuses_definitions() {
    let (dir, file) = relation_vault(None);
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();
    let data = tempfile::tempdir().unwrap();
    let storage = SessionStorage {
        data_dir: data.path().to_path_buf(),
        read_only: true,
        ..SessionStorage::default()
    };
    let read_only = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();

    assert!(!read_only.relation_definition("linked").unwrap().declared);
    let error = read_only
        .define_relation("linked", &RelationDraft::default(), None)
        .unwrap_err();
    assert!(matches!(error, Error::ReadOnly), "{error}");
    assert!(!file.exists());
    drop(session);
}

fn item_type(id: &str, matches: TypeMatch) -> TypeDraft {
    let field = |key: &str, value_type, required| TypeField {
        key: key.into(),
        value_type,
        required,
    };
    TypeDraft {
        id: id.into(),
        matches,
        fields: vec![
            field("group", PropertyType::Text, true),
            field("count", PropertyType::Number, false),
            field("done", PropertyType::Boolean, false),
            field("on", PropertyType::Date, false),
            field("at", PropertyType::Datetime, false),
            field("owner", PropertyType::Link, false),
            field("many", PropertyType::List, false),
            field("pick", PropertyType::Enum, false),
        ],
    }
}

fn typed_vault() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("Items")).unwrap();
    fs::write(
        dir.path().join("Items/Alpha.md"),
        "---\ngroup: Bravo\ncount: 3\n---\nEntry.\n",
    )
    .unwrap();
    dir
}

fn by_group() -> TypeMatch {
    TypeMatch::Property {
        key: "group".into(),
        value: "Bravo".into(),
    }
}

const ITEM_SCHEMA: &str = r#"{
  "$id": "item",
  "title": "Item",
  "properties": { "zulu": { "type": "string" }, "alpha": { "type": "number", "x-other": 1 } },
  "x-notes": { "match": [{ "property": "group", "equals": "Bravo" }] }
}
"#;

#[test]
fn a_schema_file_is_added_changed_and_listed_as_it_was_written() {
    let dir = typed_vault();
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();
    assert_eq!(session.schema_files().unwrap(), []);

    session
        .schema_file_save("item.schema.json", ITEM_SCHEMA, None)
        .unwrap();
    session.wait_for_index_barrier().unwrap();
    let files = session.schema_files().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].id, "item");
    assert_eq!(files[0].file, "item.schema.json");
    assert_eq!(files[0].text, ITEM_SCHEMA);
    assert_eq!(files[0].notes, 1);
    // A member the app does not know is kept, and said to be ignored.
    assert!(files[0].problems[0].contains("x-other"), "{files:?}");

    // A new file never replaces one, and a stale read never overwrites a newer file.
    for hash in [None, Some("0000")] {
        let refused = session.schema_file_save("item.schema.json", ITEM_SCHEMA, hash);
        assert!(matches!(refused, Err(Error::StalePlan(_))), "{refused:?}");
    }

    let path = dir.path().join(".notes-app/schemas/item.schema.json");
    let windows = format!("\u{feff}{}", ITEM_SCHEMA.replace('\n', "\r\n"));
    fs::write(&path, &windows).unwrap();
    let read = session.schema_files().unwrap().remove(0);
    let changed = read.text.replace("\"Item\"", "\"Thing\"");
    session
        .schema_file_save(&read.file, &changed, Some(&read.hash))
        .unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        windows.replace("\"Item\"", "\"Thing\"")
    );
}

#[test]
fn a_schema_the_app_could_not_use_is_refused_and_an_unusable_file_is_listed() {
    let dir = typed_vault();
    let schemas = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(schemas.join("broken.schema.json"), "{ not json").unwrap();
    fs::write(schemas.join("odd.json"), r#"{ "$id": "item" }"#).unwrap();
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();

    let files = session.schema_files().unwrap();
    let broken = files
        .iter()
        .find(|each| each.file == "broken.schema.json")
        .unwrap();
    assert_eq!(broken.text, "{ not json");
    assert_eq!(broken.problems.len(), 1, "{:?}", broken.problems);

    for (file, text) in [
        ("new.schema.json", "{ not json"),
        ("new.schema.json", "[]"),
        ("new.schema.json", r#"{ "$id": 3 }"#),
        ("new.schema.json", r#"{ "$id": "new", "$id": "new" }"#),
        ("new.schema.json", r#"{ "$id": "other" }"#),
        ("New One.schema.json", r#"{ "$id": "New One" }"#),
        ("item.schema.json", r#"{ "$id": "item" }"#),
        ("../item.schema.json", r#"{ "$id": "item" }"#),
        (".item.schema.json", r#"{ "$id": "item" }"#),
    ] {
        let refused = session.schema_file_save(file, text, None);
        assert!(
            matches!(refused, Err(Error::InvalidQuery(_))),
            "{file} {text}"
        );
    }
    let written = fs::read_dir(&schemas)
        .unwrap()
        .map(|each| each.unwrap().file_name().into_string().unwrap())
        .filter(|name| !name.starts_with('.'))
        .count();
    assert_eq!(written, 2);
}

#[test]
fn deleting_a_schema_keeps_the_notes_and_the_file() {
    let dir = typed_vault();
    let (_idx, session, _events) = open(&dir);
    session
        .schema_file_save("item.schema.json", ITEM_SCHEMA, None)
        .unwrap();
    session
        .schema_file_save(
            "more.schema.json",
            r#"{ "$id": "more", "x-notes": { "extends": "item" } }"#,
            None,
        )
        .unwrap();
    session.wait_for_index_barrier().unwrap();
    let note = fs::read(dir.path().join("Items/Alpha.md")).unwrap();
    let item = session.schema_files().unwrap().remove(0);
    assert_eq!(item.files, [".notes-app/schemas/more.schema.json"]);

    let stale = session.schema_file_delete(&item.file, "0000");
    assert!(matches!(stale, Err(Error::StalePlan(_))), "{stale:?}");
    let left = session.schema_file_delete(&item.file, &item.hash).unwrap();
    session.wait_for_index_barrier().unwrap();

    assert_eq!(
        left.iter().map(|each| &each.id).collect::<Vec<_>>(),
        ["more"]
    );
    assert_eq!(fs::read(dir.path().join("Items/Alpha.md")).unwrap(), note);
    assert_eq!(
        fs::read_to_string(
            dir.path()
                .join(".notes-app/schemas/.deleted/item.schema.json")
        )
        .unwrap(),
        ITEM_SCHEMA
    );
    assert!(
        session
            .note_schema_ids("Items/Alpha.md")
            .unwrap()
            .is_empty()
    );
    assert_eq!(session.workspace_conflicts().unwrap(), []);
}

#[test]
fn a_defined_type_matches_the_note_it_came_from() {
    for (id, matches) in [
        ("item", by_group()),
        ("filed", TypeMatch::Folder("Items".into())),
    ] {
        let dir = typed_vault();
        let (_idx, session, _events) = open(&dir);
        session.wait_for_index_barrier().unwrap();
        assert!(
            session
                .note_schema_ids("Items/Alpha.md")
                .unwrap()
                .is_empty()
        );

        let path = session.define_type(&item_type(id, matches)).unwrap();
        session.wait_for_index_barrier().unwrap();

        assert_eq!(path, format!(".notes-app/schemas/{id}.schema.json"));
        assert_eq!(session.note_schema_ids("Items/Alpha.md").unwrap(), [id]);
        let registry = crate::metadata::SchemaRegistry::load(dir.path()).unwrap();
        assert!(
            registry.diagnostics.is_empty(),
            "{:?}",
            registry.diagnostics
        );
    }
}

#[test]
fn a_type_rule_counts_the_notes_that_the_type_then_takes() {
    let dir = typed_vault();
    let mut paths = vec!["Items/Alpha.md"];
    for (path, text) in [
        ("Items/Deep/Bravo.md", "---\nGroup: \" Bravo \"\n---\n"),
        ("Charlie.md", "group:: Bravo\n"),
        ("Delta.md", "---\ngroup: [Bravo]\n---\n"),
        (
            "Items2.md",
            "A block's own value is not the note's. [group:: Bravo] ^one\n",
        ),
        ("Echo.md", "---\ngroup: bravo\n---\n"),
    ] {
        fs::create_dir_all(dir.path().join(path).parent().unwrap()).unwrap();
        fs::write(dir.path().join(path), text).unwrap();
        paths.push(path);
    }
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();
    let rules = [by_group(), TypeMatch::Folder("Items/".into())];
    let counts = session.type_match_counts(&rules).unwrap();

    for (index, (id, rule)) in ["item", "filed"].into_iter().zip(rules).enumerate() {
        session.define_type(&item_type(id, rule)).unwrap();
        session.wait_for_index_barrier().unwrap();
        let taken = paths
            .iter()
            .filter(|path| {
                let ids = session.note_schema_ids(path).unwrap();
                ids.iter().any(|matched| matched == id)
            })
            .count();
        assert_eq!(counts[index] as usize, taken, "{id}");
        assert!(taken >= 2, "{id}");
    }

    let nowhere = TypeMatch::Folder("Items2".into());
    assert_eq!(session.type_match_counts(&[nowhere]).unwrap(), [0]);
    assert!(
        session
            .type_match_counts(&[TypeMatch::Folder("..".into())])
            .is_err()
    );
}

#[test]
fn a_defined_type_writes_each_field_in_order() {
    let dir = typed_vault();
    let (_idx, session, _events) = open(&dir);
    let path = session.define_type(&item_type("item", by_group())).unwrap();

    let text = fs::read_to_string(dir.path().join(path)).unwrap();
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "$id": "item",
            "type": "object",
            "required": ["group"],
            "properties": {
                "group": {"type": "string"},
                "count": {"type": "number"},
                "done": {"type": "boolean"},
                "on": {"type": "string", "format": "date"},
                "at": {"type": "string", "format": "date-time"},
                "owner": {"type": "string", "x-notes": {"kind": "link"}},
                "many": {"type": "array"},
                "pick": {"type": "string"}
            },
            "x-notes": {"match": [{"property": "group", "equals": "Bravo"}]}
        })
    );
    let places = [
        "group", "count", "done", "on", "at", "owner", "many", "pick",
    ]
    .map(|key| text.find(&format!("\n    \"{key}\": {{")).unwrap());
    assert!(places.is_sorted(), "{text}");
}

#[test]
fn defining_a_type_never_replaces_a_file() {
    let dir = typed_vault();
    let schemas = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    let hand = r#"{"$id":"taken"}"#;
    fs::write(schemas.join("item.schema.json"), hand).unwrap();
    fs::write(schemas.join("other.schema.json"), r#"{"$id":"used"}"#).unwrap();
    let (_idx, session, _events) = open(&dir);

    // A file with that name, or another file already claiming that ID.
    for id in ["item", "used", "taken"] {
        let error = session.define_type(&item_type(id, by_group())).unwrap_err();
        assert!(matches!(error, Error::StalePlan(_)), "{id}: {error}");
    }
    assert_eq!(
        fs::read_to_string(schemas.join("item.schema.json")).unwrap(),
        hand
    );
    let mut files = fs::read_dir(&schemas)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        // The schema version history is the app's own.
        .filter(|name| name != ".versions")
        .collect::<Vec<_>>();
    files.sort();
    assert_eq!(files, ["item.schema.json", "other.schema.json"]);
}

#[test]
fn type_ids_are_safe_file_names() {
    let dir = typed_vault();
    let (_idx, session, _events) = open(&dir);
    let long = "a".repeat(64);
    for id in ["a", "0", "item-2", long.as_str()] {
        session
            .define_type(&item_type(id, by_group()))
            .unwrap_or_else(|error| panic!("{id}: {error}"));
    }
    let longer = "a".repeat(65);
    for id in [
        "",
        "-item",
        "Item",
        "it em",
        "it.em",
        "../item",
        "a/b",
        "é",
        longer.as_str(),
    ] {
        let error = session.define_type(&item_type(id, by_group())).unwrap_err();
        assert!(matches!(error, Error::InvalidQuery(_)), "{id:?}: {error}");
    }
}

#[test]
fn a_type_needs_something_to_match_and_distinct_fields() {
    let dir = typed_vault();
    let (_idx, session, _events) = open(&dir);
    let property = |key: &str, value: &str| TypeMatch::Property {
        key: key.into(),
        value: value.into(),
    };
    for matches in [
        property("", "Bravo"),
        property("group", "  "),
        TypeMatch::Folder("  ".into()),
        TypeMatch::Folder("/".into()),
        TypeMatch::Folder("../Items".into()),
    ] {
        let error = session
            .define_type(&item_type("item", matches.clone()))
            .unwrap_err();
        assert!(
            matches!(error, Error::InvalidQuery(_)),
            "{matches:?}: {error}"
        );
    }
    let mut twice = item_type("item", by_group());
    twice.fields.push(TypeField {
        key: "Group".into(),
        value_type: PropertyType::Text,
        required: false,
    });
    let error = session.define_type(&twice).unwrap_err();
    assert!(matches!(error, Error::InvalidQuery(_)), "{error}");
    assert!(
        !dir.path()
            .join(".notes-app/schemas/item.schema.json")
            .exists()
    );
}

#[test]
fn a_read_only_vault_refuses_types() {
    let dir = typed_vault();
    let data = tempfile::tempdir().unwrap();
    let storage = SessionStorage {
        data_dir: data.path().to_path_buf(),
        read_only: true,
        ..SessionStorage::default()
    };
    let session = VaultSession::open_with(dir.path(), &storage, |_| {}).unwrap();
    let error = session
        .define_type(&item_type("item", by_group()))
        .unwrap_err();
    assert!(matches!(error, Error::ReadOnly), "{error}");
    assert!(!dir.path().join(".notes-app").exists());
}

/// Copies `from`'s catalog into `into`'s, as a file sync tool would.
fn sync_catalog(from: &std::path::Path, into: &std::path::Path) {
    let (from, into) = (
        from.join(".notes-app/catalog"),
        into.join(".notes-app/catalog"),
    );
    for device in fs::read_dir(from).unwrap().map(|e| e.unwrap()) {
        let target = into.join(device.file_name());
        fs::create_dir_all(&target).unwrap();
        for event in fs::read_dir(device.path()).unwrap().map(|e| e.unwrap()) {
            let to = target.join(event.file_name());
            // A segment grows after it first arrives; the longer copy is the newer one.
            let held = fs::metadata(&to).map_or(0, |metadata| metadata.len());
            if event.metadata().unwrap().len() > held {
                fs::copy(event.path(), to).unwrap();
            }
        }
    }
}

#[test]
fn a_vault_opens_after_two_devices_named_one_block() {
    let one = tempfile::tempdir().unwrap();
    let two = tempfile::tempdir().unwrap();
    for dir in [&one, &two] {
        fs::write(dir.path().join("A.md"), "shared block\n").unwrap();
        let (_idx, session, _events) = open(dir);
        let block = session.blocks("A.md").unwrap().blocks[0]
            .block
            .block_id
            .clone();
        let base = session.vault().read_note("A.md").unwrap().revision;
        session.make_block_portable("A.md", &base, &block).unwrap();
    }
    sync_catalog(two.path(), one.path());

    let (_idx, session, _events) = open(&one);
    session.wait_for_index_barrier().unwrap();

    assert_eq!(session.blocks("A.md").unwrap().blocks.len(), 1);
    assert!(
        session
            .shared
            .catalog
            .sync_state()
            .ambiguous_fingerprints
            .is_empty()
    );
    assert_eq!(session.identity_links().len(), 1);
}

/// A device of a two-device vault: its copy of the files and its own local data.
struct Device {
    dir: tempfile::TempDir,
    data: tempfile::TempDir,
}

impl Device {
    fn new(files: &[(&str, &str)]) -> Self {
        let device = Device {
            dir: tempfile::tempdir().unwrap(),
            data: tempfile::tempdir().unwrap(),
        };
        for (name, text) in files {
            device.write(name, text);
        }
        device
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.dir.path().join(name), text).unwrap();
    }

    fn open(&self) -> VaultSession {
        let session = VaultSession::open(self.dir.path(), self.data.path(), |_| {}).unwrap();
        session.wait_for_index_barrier().unwrap();
        session
    }
}

fn rescan(session: &VaultSession) {
    session.reconcile();
    session.wait_for_index_barrier().unwrap();
}

fn first_block(session: &VaultSession, path: &str) -> String {
    session.blocks(path).unwrap().blocks[0]
        .block
        .block_id
        .clone()
}

fn last_block(session: &VaultSession, path: &str) -> String {
    let blocks = session.blocks(path).unwrap().blocks;
    blocks.last().unwrap().block.block_id.clone()
}

fn mark_of(session: &VaultSession, entity: &str) -> Option<serde_json::Value> {
    session.app_property(entity, "mark").unwrap().value
}

#[test]
fn a_catalog_that_arrives_before_its_note_loses_nothing() {
    let one = Device::new(&[("Old.md", "x\n")]);
    let first = one.open();
    let two = Device::new(&[("Old.md", "x\n")]);
    sync_catalog(one.dir.path(), two.dir.path());
    let second = two.open();

    one.write("New.md", "entry\n");
    rescan(&first);
    first
        .set_app_property("New.md", "mark", "NOTE".into(), &[])
        .unwrap();
    first
        .set_app_property(&first_block(&first, "New.md"), "mark", "BLOCK".into(), &[])
        .unwrap();
    rescan(&first);
    let note = first.note_identity_id("New.md").unwrap();
    let block = first_block(&first, "New.md");

    // the small catalog files reach the second device before the note does
    sync_catalog(one.dir.path(), two.dir.path());
    rescan(&second);
    two.write("New.md", "entry\n");
    rescan(&second);
    sync_catalog(two.dir.path(), one.dir.path());
    rescan(&first);

    for session in [&first, &second] {
        assert_eq!(session.note_identity_id("New.md").unwrap(), note);
        assert_eq!(first_block(session, "New.md"), block);
        assert_eq!(mark_of(session, "New.md"), Some("NOTE".into()));
        assert_eq!(mark_of(session, &block), Some("BLOCK".into()));
    }
}

#[test]
fn a_catalog_that_arrives_before_an_edit_keeps_the_block_bound() {
    let one = Device::new(&[("A.md", "draft\n")]);
    let first = one.open();
    first
        .set_app_property(&first_block(&first, "A.md"), "mark", "kept".into(), &[])
        .unwrap();
    rescan(&first);
    let block = first_block(&first, "A.md");
    let two = Device::new(&[("A.md", "draft\n")]);
    sync_catalog(one.dir.path(), two.dir.path());
    let second = two.open();
    assert_eq!(first_block(&second, "A.md"), block);

    let text = |source: &str| block_fingerprints("A.md", source, &crate::markdown::analyze(source));
    one.write("A.md", "final\n");
    first
        .shared
        .catalog
        .transition_identity(&block, &text("draft\n")[0], &text("final\n")[0])
        .unwrap();
    rescan(&first);

    sync_catalog(one.dir.path(), two.dir.path());
    rescan(&second);
    two.write("A.md", "final\n");
    rescan(&second);
    sync_catalog(two.dir.path(), one.dir.path());
    rescan(&first);

    for session in [&first, &second] {
        assert_eq!(first_block(session, "A.md"), block);
        assert_eq!(mark_of(session, &block), Some("kept".into()));
    }
}

#[test]
fn a_value_set_on_retyped_text_reaches_the_other_device() {
    let text = "keep\n\nentry\n";
    let one = Device::new(&[("A.md", text)]);
    let first = one.open();
    first
        .set_app_property(&last_block(&first, "A.md"), "mark", "old".into(), &[])
        .unwrap();
    rescan(&first);
    let old = last_block(&first, "A.md");
    let two = Device::new(&[("A.md", text)]);
    sync_catalog(one.dir.path(), two.dir.path());
    let second = two.open();

    one.write("A.md", "keep\n");
    rescan(&first);
    two.write("A.md", "keep\n");
    rescan(&second);
    // Typed again in a note that has changed since: the same whole text would be the
    // recorded revision, and would bring the old ID back.
    let text = "keep\n\nfresh\n\nentry\n";
    one.write("A.md", text);
    rescan(&first);
    assert_ne!(last_block(&first, "A.md"), old);
    first
        .set_app_property(&last_block(&first, "A.md"), "mark", "new".into(), &[])
        .unwrap();
    rescan(&first);
    let new = last_block(&first, "A.md");

    sync_catalog(one.dir.path(), two.dir.path());
    two.write("A.md", text);
    rescan(&second);
    assert_eq!(last_block(&second, "A.md"), new);
    assert_eq!(mark_of(&second, &new), Some("new".into()));
}

fn block_on_line(session: &VaultSession, path: &str, line: u32) -> String {
    let blocks = session.blocks(path).unwrap().blocks;
    let block = blocks.iter().find(|block| block.line == line).unwrap();
    block.block.block_id.clone()
}

#[test]
fn a_temporary_handle_is_refused_once_its_note_changes() {
    let device = Device::new(&[("A.md", "call back\n\nabout invoices\n")]);
    let session = device.open();
    let held = block_on_line(&session, "A.md", 3);
    assert!(held.starts_with("provisional:"));

    device.write(
        "A.md",
        "call back\n\nabout the demo\n\ncall back\n\nabout invoices\n",
    );
    rescan(&session);

    assert!(
        session
            .set_app_property(&held, "mark", "x".into(), &[])
            .is_err()
    );
    let now = block_on_line(&session, "A.md", 7);
    assert_ne!(now, held);
    assert_eq!(mark_of(&session, &now), None);
}

#[test]
fn property_previews_on_unsaved_text_keep_their_block() {
    let device = Device::new(&[("A.md", "one\n\ntwo\n")]);
    let session = device.open();
    let (first, second) = (
        block_on_line(&session, "A.md", 1),
        block_on_line(&session, "A.md", 3),
    );
    let base = session.vault().read_note("A.md").unwrap().revision;
    let mut draft = "one\n\ntwo\n\nunsaved\n".to_string();
    for block in [second, first] {
        let edits = session
            .preview_property_patch(
                "A.md",
                &base,
                &draft,
                PropertyTarget::Block(block),
                "mark",
                crate::metadata::PropertyPatch::Add("x".into()),
            )
            .unwrap()
            .unwrap();
        draft = crate::source_offset::apply_editor_batches(&draft, &[edits]).unwrap();
    }
    assert_eq!(draft.matches("mark:: x").count(), 2, "{draft:?}");
}

#[test]
fn an_alias_never_starts_from_a_temporary_handle() {
    let device = Device::new(&[("A.md", "entry\n")]);
    let session = device.open();
    let held = first_block(&session, "A.md");
    session
        .set_app_property(&held, "mark", "x".into(), &[])
        .unwrap();
    rescan(&session);

    assert!(session.shared.catalog.aliases().unwrap().is_empty());
    assert!(
        session
            .shared
            .catalog
            .add_alias(&held, "canonical")
            .is_err()
    );
    assert!(session.shared.catalog.add_alias("alias", &held).is_err());
}

#[test]
fn a_block_moved_in_front_of_an_identical_one_takes_nothing_from_it() {
    let device = Device::new(&[("S.md", "call back\n"), ("D.md", "intro\n\ncall back\n")]);
    let session = device.open();
    for (path, line, value) in [("S.md", 1, "moved"), ("D.md", 3, "there")] {
        let block = block_on_line(&session, path, line);
        session
            .set_app_property(&block, "mark", value.into(), &[])
            .unwrap();
        rescan(&session);
    }
    let moved = block_on_line(&session, "S.md", 1);
    let there = block_on_line(&session, "D.md", 3);

    let plan = session
        .plan_block_move(
            &crate::index::BlockRef {
                note: "S.md".into(),
                block_id: moved.clone(),
            },
            crate::block_ops::BlockMoveDestination {
                note: "D.md".into(),
                position: crate::block_ops::BlockMovePosition::After(crate::index::BlockRef {
                    note: "D.md".into(),
                    block_id: block_on_line(&session, "D.md", 1),
                }),
            },
            &session.vault().read_note("S.md").unwrap().revision,
            &session.vault().read_note("D.md").unwrap().revision,
        )
        .unwrap();
    session.commit_block_move(plan).unwrap();
    rescan(&session);

    assert_eq!(block_on_line(&session, "D.md", 3), moved);
    assert_eq!(block_on_line(&session, "D.md", 5), there);
    assert_eq!(mark_of(&session, &moved), Some("moved".into()));
    assert_eq!(mark_of(&session, &there), Some("there".into()));
    assert!(session.shared.catalog.aliases().unwrap().is_empty());
    drop(session);
    let session = device.open();
    assert!(session.identity_links().is_empty());
    assert_eq!(mark_of(&session, &moved), Some("moved".into()));
    assert_eq!(mark_of(&session, &there), Some("there".into()));
}

const COMPOSED: &str = "Caf\u{e9}.md";
const DECOMPOSED: &str = "Cafe\u{301}.md";

#[test]
fn files_that_differ_only_by_unicode_form_open_and_stay_two_notes() {
    let dir = tempfile::tempdir().unwrap();
    for name in [COMPOSED, DECOMPOSED] {
        fs::write(dir.path().join(name), "same line\n").unwrap();
    }
    // A file system that folds the two forms cannot hold this case.
    if fs::read_dir(dir.path()).unwrap().count() < 2 {
        return;
    }
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();
    let id = |name: &str| {
        session.blocks(name).unwrap().blocks[0]
            .block
            .block_id
            .clone()
    };
    assert_ne!(id(COMPOSED), id(DECOMPOSED));

    session
        .set_app_property(&id(DECOMPOSED), "mark", "second".into(), &[])
        .unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();

    assert_eq!(
        session.app_property(&id(DECOMPOSED), "mark").unwrap().value,
        Some("second".into())
    );
    assert_eq!(
        session.app_property(&id(COMPOSED), "mark").unwrap().value,
        None
    );
}

#[test]
fn a_block_of_a_decomposed_file_name_takes_an_app_value() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(DECOMPOSED), "body\n").unwrap();
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();
    let block = session.blocks(DECOMPOSED).unwrap().blocks[0]
        .block
        .block_id
        .clone();

    session
        .set_app_property(&block, "mark", "kept".into(), &[])
        .unwrap();
}

/// The value on the only block of a note, read through whatever ID that block has now.
fn only_block(session: &VaultSession) -> (String, Option<Value>) {
    let id = first_block(session, "A.md");
    let mark = if id.starts_with("provisional:") {
        None
    } else {
        mark_of(session, &id)
    };
    (id, mark)
}

/// A note with one marked block, and the ID it was given.
fn marked_note(text: &str) -> (Device, VaultSession, String) {
    let device = Device::new(&[("A.md", text)]);
    let session = device.open();
    let held = first_block(&session, "A.md");
    session
        .set_app_property(&held, "mark", "x".into(), &[])
        .unwrap();
    rescan(&session);
    let id = first_block(&session, "A.md");
    (device, session, id)
}

fn records(session: &VaultSession) -> Vec<crate::catalog::CatalogEvent> {
    session
        .shared
        .catalog
        .events()
        .into_iter()
        .filter(|event| event.kind == "revision.record")
        .collect()
}

#[test]
fn a_note_put_back_to_a_recorded_text_gets_its_ids_again() {
    let (device, session, id) = marked_note("alpha\n");

    device.write("A.md", "something else entirely\n");
    rescan(&session);
    assert_ne!(only_block(&session).0, id);

    device.write("A.md", "alpha\n");
    rescan(&session);
    assert_eq!(only_block(&session), (id, Some("x".into())));
}

#[test]
fn a_text_put_back_while_the_app_was_closed_gets_its_ids_again() {
    let (device, session, id) = marked_note("alpha\n");
    device.write("A.md", "something else entirely\n");
    rescan(&session);
    drop(session);

    device.write("A.md", "alpha\n");
    let session = device.open();

    assert_eq!(only_block(&session), (id, Some("x".into())));
}

#[test]
fn an_index_rebuild_finds_the_recorded_ids() {
    let (mut device, session, id) = marked_note("alpha\n");
    drop(session);
    device.data = tempfile::tempdir().unwrap();

    let session = device.open();

    assert_eq!(only_block(&session), (id, Some("x".into())));
}

#[test]
fn a_saved_text_is_recorded_once_with_a_short_excerpt() {
    let long = format!("{}\n", "é".repeat(200));
    let (_device, session, id) = marked_note(&long);
    rescan(&session);

    let records = records(&session);
    assert_eq!(records.len(), 1);
    let block = &records[0].payload["blocks"][0];
    assert_eq!(block["block_id"], id.as_str());
    assert_eq!(block["ordinal"], 0);
    assert_eq!(block["excerpt"], "é".repeat(120));
    assert_eq!(records[0].payload["made"], "observed");
}

/// The `mark` value of each block that has one, by line.
fn marks(session: &VaultSession) -> Vec<(u32, String)> {
    let blocks = session.blocks("A.md").unwrap().blocks;
    blocks
        .iter()
        .filter_map(|block| {
            let mark = mark_of(session, &block.block.block_id)?;
            Some((block.line, mark.as_str().unwrap_or_default().to_string()))
        })
        .collect()
}

/// A note with a `mark` on the given lines, then changed by another program.
fn marked_then_changed(before: &str, lines: &[(u32, &str)], after: &str) -> (Device, VaultSession) {
    let device = Device::new(&[("A.md", before)]);
    let session = device.open();
    for (line, mark) in lines {
        let block = block_on_line(&session, "A.md", *line);
        session
            .set_app_property(&block, "mark", (*mark).into(), &[])
            .unwrap();
        rescan(&session);
    }
    device.write("A.md", after);
    rescan(&session);
    (device, session)
}

fn expected(marks: &[(u32, &str)]) -> Vec<(u32, String)> {
    marks
        .iter()
        .map(|(line, mark)| (*line, mark.to_string()))
        .collect()
}

#[test]
fn a_value_follows_the_one_block_it_can_have_been() {
    for (before, lines, after, then) in [
        // an identical line added above
        (
            "intro\n\ncall back\n",
            &[(3, "a")][..],
            "call back\n\nintro\n\ncall back\n",
            &[(5, "a")][..],
        ),
        // the first of two copies deleted
        (
            "call back\n\nmiddle\n\ncall back\n",
            &[(1, "a"), (5, "b")],
            "middle\n\ncall back\n",
            &[(3, "b")],
        ),
        // two items swapped, each with a child that reads the same
        (
            "- Alpha\n  - done\n- Bravo\n  - done\n",
            &[(2, "a"), (4, "b")],
            "- Bravo\n  - done\n- Alpha\n  - done\n",
            &[(2, "b"), (4, "a")],
        ),
        // a heading above renamed
        (
            "# Plan\n\n## Next\n\nalpha\n\nbravo\n",
            &[(5, "a"), (7, "b")],
            "# Plan 2027\n\n## Next\n\nalpha\n\nbravo\n",
            &[(5, "a"), (7, "b")],
        ),
        // an anchored block rewritten and moved
        (
            "# One\n\ntext ^k1\n\n# Two\n",
            &[(3, "a")],
            "# One\n\n# Two\n\nother words ^k1\n",
            &[(5, "a")],
        ),
    ] {
        let (_device, session) = marked_then_changed(before, lines, after);
        assert_eq!(marks(&session), expected(then), "{after:?}");
    }
}

#[test]
fn a_value_waits_for_a_person_when_two_blocks_could_hold_it() {
    for (before, lines, after, waiting) in [
        (
            "call back\n",
            &[(1, "a")][..],
            "call back\n\ncall back\n",
            1,
        ),
        (
            "call back\n\ncall back\n",
            &[(1, "a"), (3, "b")],
            "call back\n",
            2,
        ),
        ("alpha\n\nbravo\n", &[(3, "a")], "bravo\n\nalpha\n", 0),
    ] {
        let (device, session) = marked_then_changed(before, lines, after);
        if waiting > 0 {
            assert_eq!(marks(&session), [], "{after:?}");
            assert_eq!(session.identity_reviews().len(), waiting, "{after:?}");
        }
        // Reopening does not attach it either.
        let then = marks(&session);
        drop(session);
        assert_eq!(marks(&device.open()), then, "{after:?}");
    }
}

fn make_read_only(path: &std::path::Path) {
    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(path, permissions).unwrap();
}

#[test]
fn a_read_only_note_opens_read_only_and_refuses_every_write() {
    let dir = tempfile::tempdir().unwrap();
    let source = "---\nstatus: draft\n---\n- [ ] item\r\n";
    fs::write(dir.path().join("Alpha.md"), source).unwrap();
    make_read_only(&dir.path().join("Alpha.md"));
    let (_idx, session, _events) = open(&dir);
    let base = session.vault().read_note("Alpha.md").unwrap().revision;
    let before = tree_snapshot(dir.path());
    let task = analyze(source)
        .blocks
        .iter()
        .position(|block| block.kind == "list_item")
        .unwrap();
    let task = session
        .shared
        .catalog
        .identities_or_provisional(
            &block_fingerprints("Alpha.md", source, &analyze(source)),
            source,
        )
        .unwrap()[task]
        .clone();

    let refused = [
        session.save_note("Alpha.md", "changed\n", &base),
        session.normalize_line_endings("Alpha.md", &base),
        session.toggle_task("Alpha.md", &base, &task),
        session.patch_property(
            "Alpha.md",
            &base,
            PropertyTarget::File,
            "status",
            PropertyPatch::Set("done".into()),
        ),
    ];

    for outcome in refused {
        let error = outcome.expect_err("a read-only note must not be written");
        assert_eq!(error.code(), "read_only_file", "{error}");
        assert!(error.to_string().contains("Alpha.md"), "{error}");
    }
    assert_eq!(tree_snapshot(dir.path()), before, "nothing was written");
}

#[test]
fn a_rename_leaves_links_in_a_read_only_note_and_lists_it() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "# Alpha\n").unwrap();
    fs::write(dir.path().join("Bravo.md"), "[[Alpha]]\n").unwrap();
    fs::write(dir.path().join("Charlie.md"), "[[Alpha]]\n").unwrap();
    make_read_only(&dir.path().join("Bravo.md"));
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();

    let report = session.rename("Alpha.md", "Delta.md").unwrap();

    assert_eq!(report.skipped, ["Bravo.md"]);
    assert_eq!(report.rewritten, ["Charlie.md"]);
    assert_eq!(
        fs::read_to_string(dir.path().join("Bravo.md")).unwrap(),
        "[[Alpha]]\n"
    );
    assert!(
        fs::metadata(dir.path().join("Bravo.md"))
            .unwrap()
            .permissions()
            .readonly()
    );
}

#[test]
fn a_block_move_or_extract_from_a_read_only_note_writes_nothing() {
    let dir = sample();
    let (_i, session, source, source_revision, destination_revision) = move_session(&dir);
    let destination = BlockMoveDestination {
        note: "Destination.md".into(),
        position: crate::block_ops::BlockMovePosition::EndOfNote,
    };
    let moved = session
        .plan_block_move(
            &source,
            destination,
            &source_revision,
            &destination_revision,
        )
        .unwrap();
    let extracted = session
        .plan_block_extract(&source, None, "Fresh", &source_revision, &[])
        .unwrap();
    make_read_only(&dir.path().join("Source.md"));
    let before = tree_snapshot(dir.path());

    for outcome in [
        session.commit_block_move(moved),
        session.commit_block_extract(extracted),
    ] {
        let error = outcome.expect_err("a read-only source must refuse the whole operation");
        assert_eq!(error.code(), "read_only_file", "{error}");
    }
    assert_eq!(tree_snapshot(dir.path()), before, "nothing was written");
    assert!(session.incomplete_block_moves().unwrap().is_empty());
}

#[test]
fn a_migration_skips_a_read_only_note() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/migrations")).unwrap();
    for name in ["Alpha.md", "Bravo.md"] {
        fs::write(
            dir.path().join(name),
            "---\nowner: Alpha\n---\nA neutral entry.\n",
        )
        .unwrap();
    }
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        "{\n  \"owner\": { \"cardinality\": \"one\" }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/migrations/rename-owner.json"),
        r#"{"id":"rename-owner","steps":[{"rename_predicate":{"from":"owner","to":"group"}}]}"#,
    )
    .unwrap();
    make_read_only(&dir.path().join("Alpha.md"));
    let (_idx, session, _events) = open(&dir);
    let plan = session.plan_migration("rename-owner").unwrap();

    let applied = session.apply_migration(&plan).unwrap();

    assert!(
        applied
            .skipped
            .iter()
            .any(|skip| skip.path == "Alpha.md" && skip.reason == "read_only_file"),
        "{:?}",
        applied.skipped
    );
    assert!(
        fs::read_to_string(dir.path().join("Alpha.md"))
            .unwrap()
            .contains("owner: Alpha")
    );
    assert!(
        fs::read_to_string(dir.path().join("Bravo.md"))
            .unwrap()
            .contains("group: Alpha")
    );
}

/// A note with a `mark` on the given lines, open in the app.
fn marked(text: &str, lines: &[(u32, &str)]) -> (Device, VaultSession) {
    let device = Device::new(&[("A.md", text)]);
    let session = device.open();
    for (line, mark) in lines {
        let block = block_on_line(&session, "A.md", *line);
        session
            .set_app_property(&block, "mark", (*mark).into(), &[])
            .unwrap();
        rescan(&session);
    }
    (device, session)
}

fn saved(session: &VaultSession, text: &str) {
    let base = session.vault().read_note("A.md").unwrap().revision;
    session.save_note("A.md", text, &base).unwrap();
    rescan(session);
}

fn typed(session: &VaultSession, from: u32, to: u32, insert: &str) {
    let base = session.vault().read_note("A.md").unwrap().revision;
    let edit = crate::source_offset::SourceEdit {
        from,
        to,
        insert: insert.into(),
    };
    session
        .save_note_edits("A.md", &[vec![edit]], &base)
        .unwrap();
    rescan(session);
}

#[test]
fn an_edit_typed_in_the_app_keeps_the_ids_of_the_text_it_left() {
    // a copy inserted above: the editor says which one is new
    let (_device, session) = marked("call back\n", &[(1, "a")]);
    typed(&session, 0, 0, "call back\n\n");
    assert_eq!(marks(&session), expected(&[(3, "a")]));

    // the first of two copies deleted: the editor says which one is left
    let (device, session) = marked("call back\n\ncall back\n", &[(1, "a"), (3, "b")]);
    typed(&session, 0, 11, "");
    assert_eq!(marks(&session), expected(&[(1, "b")]));
    drop(session);
    assert_eq!(marks(&device.open()), expected(&[(1, "b")]));

    // part of one copy retyped
    let (_device, session) = marked("call back\n\ncall back\n", &[(1, "a"), (3, "b")]);
    typed(&session, 9, 9, " today");
    assert_eq!(marks(&session), expected(&[(1, "a"), (3, "b")]));

    // typed over completely: a new block
    let (_device, session) = marked("alpha\n\nbuy milk\n", &[(3, "a")]);
    typed(&session, 7, 15, "fire the vendor");
    assert_eq!(marks(&session), []);
    assert_eq!(session.identity_reviews().len(), 1);

    // split in two: a person decides which half it was
    let (_device, session) = marked("one two\n", &[(1, "a")]);
    typed(&session, 3, 4, "\n\n");
    assert_eq!(marks(&session), []);
}

#[test]
fn a_save_without_editor_ranges_keeps_only_what_the_text_decides() {
    let (_device, session) = marked("call back\n\ncall back\n", &[(1, "a"), (3, "b")]);
    saved(&session, "call back today\n\ncall back\n");
    assert_eq!(marks(&session), expected(&[(1, "a"), (3, "b")]));

    let (_device, session) = marked("call back\n", &[(1, "a")]);
    saved(&session, "call back\n\ncall back\n");
    assert_eq!(marks(&session), []);

    let (_device, session) = marked("alpha\n\nbuy milk\n\ncharlie\n", &[(3, "a")]);
    saved(&session, "alpha\n\nfire the vendor\n\ncharlie\n");
    assert_eq!(marks(&session), []);

    // moved whole, in the app: the text is all still there, once
    let (_device, session) = marked("alpha\n\nbravo\n\ncharlie\n", &[(1, "a"), (3, "b")]);
    saved(&session, "bravo\n\nalpha\n\ncharlie\n");
    assert_eq!(marks(&session), expected(&[(1, "b"), (3, "a")]));
}

#[test]
fn a_checkbox_or_property_edit_keeps_every_id_of_the_note() {
    let (_device, session) = marked("- [ ] parent\n  - [ ] child\n", &[(1, "a"), (2, "b")]);
    let base = session.vault().read_note("A.md").unwrap().revision;
    let child = block_on_line(&session, "A.md", 2);
    session.toggle_task("A.md", &base, &child).unwrap();
    rescan(&session);
    assert_eq!(marks(&session), expected(&[(1, "a"), (2, "b")]));

    // the first of two blocks that read the same gets a property
    let (_device, session) = marked("call\n\ncall\n", &[(1, "a"), (3, "b")]);
    let base = session.vault().read_note("A.md").unwrap().revision;
    let first = block_on_line(&session, "A.md", 1);
    session
        .patch_property(
            "A.md",
            &base,
            crate::metadata::PropertyTarget::Block(first),
            "due",
            crate::metadata::PropertyPatch::Add("friday".into()),
        )
        .unwrap();
    rescan(&session);
    assert_eq!(
        marks(&session)
            .into_iter()
            .map(|(_, mark)| mark)
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
}

#[test]
fn the_other_device_learns_which_of_two_copies_an_edit_left() {
    for catalog_first in [true, false] {
        let (one, first) = marked("call back\n\ncall back\n", &[(1, "a"), (3, "b")]);
        let two = Device::new(&[("A.md", "call back\n\ncall back\n")]);
        sync_catalog(one.dir.path(), two.dir.path());
        let second = two.open();
        assert_eq!(marks(&second), expected(&[(1, "a"), (3, "b")]));

        typed(&first, 0, 11, "");
        if catalog_first {
            sync_catalog(one.dir.path(), two.dir.path());
            rescan(&second);
            two.write("A.md", "call back\n");
        } else {
            two.write("A.md", "call back\n");
            rescan(&second);
            sync_catalog(one.dir.path(), two.dir.path());
        }
        rescan(&second);
        assert_eq!(marks(&second), expected(&[(1, "b")]), "{catalog_first}");
    }
}

#[test]
fn moving_one_of_two_copies_to_another_note_leaves_the_other_its_id() {
    let (_device, session) = marked("call back\n\nmiddle\n\ncall back\n", &[(1, "a"), (5, "b")]);
    fs::write(_device.dir.path().join("D.md"), "dest\n").unwrap();
    rescan(&session);
    let moved = block_on_line(&session, "A.md", 1);
    let plan = session
        .plan_block_move(
            &crate::index::BlockRef {
                note: "A.md".into(),
                block_id: moved.clone(),
            },
            crate::block_ops::BlockMoveDestination {
                note: "D.md".into(),
                position: crate::block_ops::BlockMovePosition::EndOfNote,
            },
            &session.vault().read_note("A.md").unwrap().revision,
            &session.vault().read_note("D.md").unwrap().revision,
        )
        .unwrap();
    session.commit_block_move(plan).unwrap();
    rescan(&session);
    assert_eq!(marks(&session), expected(&[(3, "b")]));
    assert_eq!(mark_of(&session, &moved), Some("a".into()));
    assert_eq!(block_on_line(&session, "D.md", 3), moved);
}

#[test]
fn an_edit_made_in_the_app_is_recorded_as_made_by_it() {
    let (_device, session) = marked("alpha\n", &[(1, "a")]);
    typed(&session, 5, 5, " bravo");
    let records = records(&session);
    let last = records.last().unwrap();
    assert_eq!(last.payload["made"], "app");
    assert_eq!(last.payload["blocks"][0]["excerpt"], "alpha bravo");
}

/// Each waiting review: the old excerpt, and the line of each candidate in its note.
#[allow(clippy::type_complexity)]
fn waiting(session: &VaultSession) -> Vec<(Option<String>, Vec<(String, u32)>)> {
    let mut found = session
        .identity_reviews()
        .into_iter()
        .map(|review| {
            let candidates = review
                .candidates
                .iter()
                .map(|candidate| (candidate.path.clone(), candidate.line))
                .collect();
            (review.excerpt, candidates)
        })
        .collect::<Vec<_>>();
    found.sort();
    found
}

fn relink(session: &VaultSession, excerpt: &str, line: u32) {
    let review = session
        .identity_reviews()
        .into_iter()
        .find(|review| review.excerpt.as_deref() == Some(excerpt))
        .unwrap();
    let candidate = review.candidates.iter().find(|c| c.line == line).unwrap();
    session
        .confirm_identity_relink(&review.block_id, &candidate.block_id)
        .unwrap();
    rescan(session);
}

#[test]
fn a_rewritten_block_shows_its_old_text_and_can_be_relinked() {
    let (device, session) = marked_then_changed(
        "alpha\n\nbuy milk today\n",
        &[(3, "a")],
        "alpha\n\nwalk the dog\n\n> buy oat milk\n",
    );
    let excerpt = "buy milk today";
    assert_eq!(
        waiting(&session),
        [(Some(excerpt.into()), vec![("A.md".into(), 5)])]
    );

    relink(&session, excerpt, 5);

    assert_eq!(marks(&session), expected(&[(5, "a")]));
    assert!(session.identity_reviews().is_empty());
    assert_eq!(
        records(&session).last().unwrap().payload["made"],
        "confirmed"
    );
    drop(session);
    let session = device.open();
    assert_eq!(marks(&session), expected(&[(5, "a")]));
    assert!(session.identity_reviews().is_empty());
}

#[test]
fn either_of_two_copies_can_be_picked_and_the_pick_holds() {
    let (device, session) =
        marked_then_changed("call back\n", &[(1, "a")], "call back\n\ncall back\n");
    let both = vec![("A.md".to_string(), 1), ("A.md".to_string(), 3)];
    assert_eq!(waiting(&session), [(Some("call back".into()), both)]);

    relink(&session, "call back", 3);

    assert_eq!(marks(&session), expected(&[(3, "a")]));
    assert!(session.identity_reviews().is_empty());
    drop(session);
    assert_eq!(marks(&device.open()), expected(&[(3, "a")]));
}

#[test]
fn a_block_that_carries_nothing_raises_no_review() {
    let device = Device::new(&[("A.md", "alpha\n\nbravo\n")]);
    let session = device.open();
    let block = block_on_line(&session, "A.md", 3);
    let _ = session.shared.catalog.pin_handle(&block).unwrap();
    rescan(&session);
    device.write("A.md", "alpha\n\ncharlie delta\n");
    rescan(&session);
    assert!(session.identity_reviews().is_empty());
}

#[test]
fn a_short_common_line_is_not_offered_as_moved_to_another_note() {
    let (device, session) = marked("todo\n", &[(1, "a")]);
    device.write("B.md", "todo\n");
    device.write("C.md", "todo\n");
    rescan(&session);
    device.write("A.md", "something else entirely\n");
    rescan(&session);
    assert_eq!(waiting(&session), [(Some("todo".into()), Vec::new())]);
}

#[test]
fn a_dismissed_review_stays_dismissed_after_an_unrelated_edit() {
    let (device, session) = marked_then_changed(
        "alpha\n\nbuy milk today\n",
        &[(3, "a")],
        "alpha\n\nwalk the dog\n\n> buy oat milk\n",
    );
    let review = session.identity_reviews().remove(0);
    let shown = vec![review.candidates[0].block_id.clone()];
    session
        .dismiss_identity_review_for_candidates(&review.block_id, &shown)
        .unwrap();
    assert!(session.identity_reviews().is_empty());

    device.write("A.md", "alpha changed\n\nwalk the dog\n\n> buy oat milk\n");
    rescan(&session);

    assert!(session.identity_reviews().is_empty());
}

#[test]
fn candidates_in_the_same_note_come_first() {
    let (device, session) = marked_then_changed(
        "alpha\n\nbuy milk today\n",
        &[(3, "a")],
        "alpha\n\n> buy oat milk\n",
    );
    device.write("B.md", "buy milk today\n");
    rescan(&session);

    assert_eq!(
        waiting(&session),
        [(
            Some("buy milk today".into()),
            vec![("A.md".into(), 3), ("B.md".into(), 1)]
        )]
    );
}

#[test]
fn a_block_that_only_a_canvas_card_holds_raises_a_review() {
    let device = Device::new(&[("A.md", "alpha\n\nbravo\n")]);
    let session = device.open();
    let source = "alpha\n\nbravo\n";
    let fingerprint = block_fingerprints("A.md", source, &analyze(source))[1].clone();
    let block = session.shared.catalog.mint_identity(&fingerprint).unwrap();
    write_canvas_view(
        &device.dir,
        &format!(
            "[{{ \"id\": \"one\", \"type\": \"file\", \"file\": \"A.md\", \"canonical_id\": \"{block}\", \"x\": 0, \"y\": 0, \"width\": 10, \"height\": 10 }}]"
        ),
    );
    rescan(&session);
    device.write("A.md", "alpha\n");
    rescan(&session);

    assert_eq!(waiting(&session).len(), 1);
}

/// Two devices that each named the one block of `A.md` before they synced.
fn named_twice(one: &str, two: &str) -> (Device, Device) {
    let devices = [one, two].map(|mark| {
        let device = Device::new(&[("A.md", "shared block\n")]);
        let session = device.open();
        let block = block_on_line(&session, "A.md", 1);
        session
            .set_app_property(&block, "mark", mark.into(), &[])
            .unwrap();
        device
    });
    let [first, second] = devices;
    sync_catalog(second.dir.path(), first.dir.path());
    (first, second)
}

fn links(session: &VaultSession) -> Vec<([String; 2], bool)> {
    session
        .identity_links()
        .into_iter()
        .map(|link| (link.ids, link.linked))
        .collect()
}

#[test]
fn two_ids_for_one_block_are_joined_and_every_device_shows_the_smaller() {
    let (first, second) = named_twice("same", "same");
    let session = first.open();

    let joined = links(&session);
    assert_eq!(joined.len(), 1);
    let ([smaller, larger], linked) = joined[0].clone();
    assert!(linked && smaller < larger);
    assert_eq!(block_on_line(&session, "A.md", 1), smaller);
    let value = session.shared.catalog.app_property(&smaller, "mark");
    assert_eq!(value.value, Some("same".into()));
    assert!(!value.conflicted);
    let excerpt = session.identity_links().remove(0).excerpt;
    assert_eq!(excerpt.as_deref(), Some("shared block"));
    drop(session);

    sync_catalog(first.dir.path(), second.dir.path());
    let session = second.open();
    assert_eq!(block_on_line(&session, "A.md", 1), smaller);
    assert_eq!(links(&session), joined);
}

#[test]
fn different_values_under_joined_ids_surface_as_a_conflict() {
    let (first, _second) = named_twice("a", "b");
    let session = first.open();
    let block = block_on_line(&session, "A.md", 1);

    let value = session.shared.catalog.app_property(&block, "mark");
    assert!(value.conflicted);
    assert_eq!(value.heads.len(), 2);

    session
        .set_app_property(&block, "mark", "settled".into(), &value.heads)
        .unwrap();
    let value = session.shared.catalog.app_property(&block, "mark");
    assert_eq!(value.value, Some("settled".into()));
    assert!(!value.conflicted);
}

#[test]
fn a_join_can_be_undone_and_is_not_made_again() {
    let (first, _second) = named_twice("a", "b");
    let session = first.open();
    let ([smaller, larger], _) = links(&session)[0].clone();
    let before = [&smaller, &larger].map(|id| {
        let events = session.shared.catalog.events();
        let written = events
            .iter()
            .find(|event| event.kind == "property.set" && event.entity == **id)
            .unwrap();
        written.payload["properties"][0]["value"].clone()
    });

    session.set_identity_link(&smaller, &larger, false).unwrap();
    rescan(&session);

    assert_eq!(
        links(&session),
        [([smaller.clone(), larger.clone()], false)]
    );
    assert_eq!(block_on_line(&session, "A.md", 1), smaller);
    for (id, value) in [&smaller, &larger].into_iter().zip(&before) {
        let state = session.shared.catalog.app_property(id, "mark");
        assert_eq!(state.value.as_ref(), Some(value));
        assert!(!state.conflicted);
    }
    drop(session);
    let session = first.open();
    assert_eq!(
        links(&session),
        [([smaller.clone(), larger.clone()], false)]
    );
    assert_eq!(block_on_line(&session, "A.md", 1), smaller);

    session.set_identity_link(&smaller, &larger, true).unwrap();
    rescan(&session);
    assert!(
        session
            .shared
            .catalog
            .app_property(&smaller, "mark")
            .conflicted
    );
}

#[test]
fn a_join_undone_after_compaction_still_has_both_values() {
    let (first, _second) = named_twice("a", "b");
    let session = first.open();
    let ([smaller, larger], _) = links(&session)[0].clone();
    session.shared.catalog.checkpoint_now().unwrap();
    drop(session);
    let session = first.open();

    session.set_identity_link(&smaller, &larger, false).unwrap();

    let values = [&smaller, &larger].map(|id| {
        let state = session.shared.catalog.app_property(id, "mark");
        assert!(!state.conflicted);
        state.value.unwrap().as_str().unwrap().to_string()
    });
    let mut values = values.to_vec();
    values.sort();
    assert_eq!(values, ["a", "b"]);
}

fn note_mark(session: &VaultSession, path: &str) -> Option<String> {
    let entity = session.shared.catalog.resolve_note_entity(path);
    let value = session.shared.catalog.app_property(&entity, "mark").value?;
    value.as_str().map(str::to_string)
}

fn block_marks(session: &VaultSession, path: &str) -> Vec<(u32, String)> {
    let blocks = session.blocks(path).unwrap().blocks;
    blocks
        .iter()
        .filter_map(|block| {
            let mark = mark_of(session, &block.block.block_id)?;
            Some((block.line, mark.as_str().unwrap_or_default().to_string()))
        })
        .collect()
}

/// A device whose notes each carry a note mark and a mark on each of the given lines.
fn marked_notes(notes: &[(&str, &str, &[u32])]) -> (Device, VaultSession) {
    let files = notes
        .iter()
        .map(|(path, text, _)| (*path, *text))
        .collect::<Vec<_>>();
    let device = Device::new(&files);
    let session = device.open();
    for (path, _, lines) in notes {
        session
            .set_app_property(path, "mark", format!("note {path}").into(), &[])
            .unwrap();
        rescan(&session);
        for line in *lines {
            let block = block_on_line(&session, path, *line);
            session
                .set_app_property(&block, "mark", format!("line {line}").into(), &[])
                .unwrap();
            rescan(&session);
        }
    }
    (device, session)
}

fn rename(device: &Device, from: &str, to: &str) {
    fs::rename(device.dir.path().join(from), device.dir.path().join(to)).unwrap();
}

#[test]
fn confirming_a_note_rename_restores_every_block_id() {
    let (device, session) = marked_notes(&[("A.md", "alpha\n\nbravo\n", &[1, 3])]);
    let ids = [1, 3].map(|line| block_on_line(&session, "A.md", line));
    rename(&device, "A.md", "B.md");
    rescan(&session);
    assert!(block_marks(&session, "B.md").is_empty());

    session.relink_note_identity("A.md", "B.md").unwrap();
    rescan(&session);

    assert_eq!(note_mark(&session, "B.md"), Some("note A.md".into()));
    assert_eq!(
        [1, 3].map(|line| block_on_line(&session, "B.md", line)),
        ids
    );
    assert_eq!(
        block_marks(&session, "B.md"),
        [(1, "line 1".into()), (3, "line 3".into())]
    );
    assert!(session.identity_reviews().is_empty());
}

#[test]
fn a_renamed_and_edited_note_is_offered_by_its_recorded_blocks() {
    let (device, session) = marked_notes(&[("A.md", "alpha\n\nbravo\n\ncharlie\n", &[1, 3])]);
    let id = block_on_line(&session, "A.md", 1);
    rename(&device, "A.md", "B.md");
    device.write("B.md", "alpha\n\nbravo\n\ncharlie edited\n");
    rescan(&session);

    let reviews = session.note_identity_reviews().unwrap();
    assert_eq!(reviews[0].candidate_paths, ["B.md"]);
    session.relink_note_identity("A.md", "B.md").unwrap();
    rescan(&session);

    assert_eq!(block_on_line(&session, "B.md", 1), id);
    assert_eq!(
        block_marks(&session, "B.md"),
        [(1, "line 1".into()), (3, "line 3".into())]
    );
}

#[test]
fn a_file_put_where_a_renamed_note_was_takes_nothing() {
    let (device, session) = marked_notes(&[("Inbox.md", "- [ ] triage\n\nplans\n", &[3])]);
    let id = block_on_line(&session, "Inbox.md", 3);
    rename(&device, "Inbox.md", "Archive.md");
    device.write("Inbox.md", "- [ ] fresh\n");
    rescan(&session);

    assert_eq!(note_mark(&session, "Inbox.md"), None);
    assert!(block_marks(&session, "Inbox.md").is_empty());
    let reviews = session.note_identity_reviews().unwrap();
    assert_eq!(reviews[0].from_path, "Inbox.md");
    assert_eq!(reviews[0].candidate_paths, ["Archive.md"]);

    session
        .relink_note_identity("Inbox.md", "Archive.md")
        .unwrap();
    rescan(&session);
    assert_eq!(
        note_mark(&session, "Archive.md"),
        Some("note Inbox.md".into())
    );
    assert_eq!(block_on_line(&session, "Archive.md", 3), id);
}

#[test]
fn swapped_file_names_offer_each_note_where_its_text_went() {
    let (device, session) = marked_notes(&[
        ("A.md", "first body\n", &[]),
        ("B.md", "second body\n", &[]),
    ]);
    rename(&device, "A.md", "T.md");
    rename(&device, "B.md", "A.md");
    rename(&device, "T.md", "B.md");
    rescan(&session);

    assert_eq!(note_mark(&session, "A.md"), None);
    assert_eq!(note_mark(&session, "B.md"), None);
    let offered = session
        .note_identity_reviews()
        .unwrap()
        .into_iter()
        .map(|review| (review.from_path, review.candidate_paths))
        .collect::<Vec<_>>();
    assert_eq!(
        offered,
        [
            ("A.md".to_string(), vec!["B.md".to_string()]),
            ("B.md".to_string(), vec!["A.md".to_string()]),
        ]
    );

    session.relink_note_identity("A.md", "B.md").unwrap();
    rescan(&session);
    session.relink_note_identity("B.md", "A.md").unwrap();
    rescan(&session);
    assert_eq!(note_mark(&session, "B.md"), Some("note A.md".into()));
    assert_eq!(note_mark(&session, "A.md"), Some("note B.md".into()));
}

#[test]
fn a_note_wholly_replaced_while_closed_is_a_new_note() {
    let (device, session) = marked_notes(&[("A.md", "Entry.\n", &[])]);
    drop(session);
    device.write("A.md", "Completely unrelated.\n");
    let session = device.open();

    assert_eq!(note_mark(&session, "A.md"), None);
    let reviews = session.note_identity_reviews().unwrap();
    assert_eq!(reviews[0].from_path, "A.md");
    assert_eq!(reviews[0].candidate_paths, ["A.md"]);

    session.relink_note_identity("A.md", "A.md").unwrap();
    rescan(&session);
    assert_eq!(note_mark(&session, "A.md"), Some("note A.md".into()));
}

#[test]
fn an_edited_note_is_still_itself_after_a_restart() {
    let (device, session) = marked_notes(&[("A.md", "Entry.\n\nmore\n", &[1])]);
    drop(session);
    device.write("A.md", "Entry.\n\nrewritten\n");
    let session = device.open();

    assert_eq!(note_mark(&session, "A.md"), Some("note A.md".into()));
    assert!(session.note_identity_reviews().unwrap().is_empty());
}

#[test]
fn a_rename_between_unicode_forms_keeps_the_note() {
    let (device, session) = marked_notes(&[("Caf\u{e9}.md", "body two\n", &[1])]);
    rename(&device, "Caf\u{e9}.md", "Cafe\u{301}.md");
    rescan(&session);

    let now = "Cafe\u{301}.md";
    assert_eq!(note_mark(&session, now), Some("note Caf\u{e9}.md".into()));
    assert_eq!(block_marks(&session, now), [(1, "line 1".into())]);
}

#[test]
fn a_canvas_card_follows_a_confirmed_note_rename() {
    let (device, session) = marked_notes(&[("A.md", "alpha\n", &[])]);
    let card = session.note_identity_id("A.md").unwrap().unwrap();
    rename(&device, "A.md", "B.md");
    rescan(&session);

    session.relink_note_identity("A.md", "B.md").unwrap();
    rescan(&session);

    assert_eq!(
        session.note_identity_path(&card).unwrap().as_deref(),
        Some("B.md")
    );
}

#[test]
fn a_note_held_only_by_a_canvas_card_gets_an_identity_review() {
    let (device, session) = marked_notes(&[("A.md", "alpha\n", &[])]);
    let card = session.note_identity_id("A.md").unwrap().unwrap();
    fs::create_dir_all(device.dir.path().join(".notes-app/views")).unwrap();
    device.write(
        ".notes-app/views/c.json",
        &format!(
            r#"{{"id":"c","name":"C","kind":"graph","source":{{}},"canvas":{{"nodes":[{{"id":"n","type":"file","x":0,"y":0,"width":10,"height":10,"file":"A.md","canonical_id":"{card}"}}]}}}}"#
        ),
    );
    rename(&device, "A.md", "B.md");
    rescan(&session);

    let reviews = session.note_identity_reviews().unwrap();
    assert_eq!(reviews.len(), 1, "{reviews:?}");
    assert_eq!(reviews[0].candidate_paths, ["B.md"]);
}

#[test]
fn undoing_the_first_write_of_an_app_value_records_a_removal() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let absent = session.app_property("Alpha.md", "status").unwrap();
    let written = session
        .set_app_property("Alpha.md", "status", "ready".into(), &absent.heads)
        .unwrap();

    session
        .restore_app_properties(
            "Alpha.md",
            &[crate::catalog::AppPropertyRestore {
                key: "status".into(),
                value: Value::Null,
                retire: true,
                expected_heads: written.heads,
            }],
        )
        .unwrap();

    let record = session
        .shared
        .catalog
        .events()
        .into_iter()
        .rfind(|event| event.kind == "property.set")
        .unwrap();
    let property = &record.payload["properties"][0];
    assert_eq!(property["remove"], true);
    assert!(property.get("value").is_none(), "{property}");
}

/// A vault with the given files under `.notes-app/`.
fn declared(files: &[(&str, &str)]) -> (Device, VaultSession) {
    let device = Device::new(&[("A.md", "Entry.\n")]);
    for (path, text) in files {
        let path = format!(".notes-app/{path}");
        fs::create_dir_all(device.dir.path().join(&path).parent().unwrap()).unwrap();
        device.write(&path, text);
    }
    let session = device.open();
    (device, session)
}

fn held(device: &Device, path: &str) -> String {
    fs::read_to_string(device.dir.path().join(".notes-app").join(path)).unwrap()
}

const TOPICS: (&str, &str) = ("schemes/topics.json", r#"{"title":"Topics"}"#);

fn check(session: &VaultSession, name: &str, scheme: &str) -> ConceptCheck {
    session
        .concept_check(&ConceptQuery {
            name: name.into(),
            scheme: Some(scheme.into()),
            ..ConceptQuery::default()
        })
        .unwrap()
}

fn new_concept(name: &str, scheme: &str, id: &str, hash: Option<String>) -> NewConcept {
    NewConcept {
        name: name.into(),
        scheme: scheme.into(),
        id: id.into(),
        expected_hash: hash,
        ..NewConcept::default()
    }
}

#[test]
fn a_concept_is_added_to_a_declared_scheme_and_completes_as_a_link() {
    let (device, session) = declared(&[TOPICS]);
    let found = check(&session, "Free Will", "topics");
    assert_eq!(found.schemes.len(), 1);
    assert_eq!(found.schemes[0].title, "Topics");
    assert_eq!(
        (found.id.as_str(), found.free_id.as_str()),
        ("free-will", "free-will")
    );
    assert!(found.matches.is_empty());

    let mut wanted = new_concept("Free Will", "topics", "free-will", found.file_hash);
    wanted.scope_note = Some("the ability to choose".into());
    assert_eq!(session.concept_add(&wanted).unwrap(), "topics:free-will");

    assert_eq!(
        held(&device, "concepts/topics.ndjson"),
        "{\"id\":\"free-will\",\"labels\":[{\"label\":\"Free Will\",\"scope_note\":\"the ability to choose\"}]}\n"
    );
    session.wait_for_index_barrier().unwrap();
    assert!(
        session
            .suggest_links("free", 10)
            .unwrap()
            .iter()
            .any(|found| found.concept.as_deref() == Some("topics:free-will"))
    );
}

#[test]
fn a_concept_is_added_with_a_new_scheme_named_by_its_title() {
    let (device, session) = declared(&[]);
    let found = session
        .concept_check(&ConceptQuery {
            name: "Alpha".into(),
            new_scheme: Some("My Topics".into()),
            ..ConceptQuery::default()
        })
        .unwrap();
    assert!(found.schemes.is_empty());
    assert_eq!(found.scheme_id, "my-topics");
    assert!(
        !device.dir.path().join(".notes-app/schemes").exists(),
        "a check writes nothing"
    );

    let mut wanted = new_concept("Alpha", "my-topics", "alpha", None);
    wanted.new_scheme = Some("My Topics".into());
    assert_eq!(session.concept_add(&wanted).unwrap(), "my-topics:alpha");

    assert_eq!(
        held(&device, "schemes/my-topics.json"),
        "{\"title\":\"My Topics\"}\n"
    );
    assert_eq!(
        held(&device, "concepts/my-topics.ndjson"),
        "{\"id\":\"alpha\",\"labels\":[{\"label\":\"Alpha\"}]}\n"
    );
    // The name is taken now: a new scheme of the same title gets the next number.
    assert_eq!(
        session.concept_add(&wanted).unwrap_err().code(),
        "stale_plan"
    );
    let again = session
        .concept_check(&ConceptQuery {
            name: "Beta".into(),
            new_scheme: Some("My Topics".into()),
            ..ConceptQuery::default()
        })
        .unwrap();
    assert_eq!(again.scheme_id, "my-topics-2");
}

#[test]
fn a_second_meaning_of_one_name_is_shown_and_takes_the_next_number() {
    let line = r#"{"id":"field","labels":[{"label":"Field","scope_note":"in algebra"}]}"#;
    let other = r#"{"id":"area","labels":[{"label":"Domain"},{"label":"field","kind":"alt"}]}"#;
    let (_device, session) = declared(&[
        TOPICS,
        ("concepts/topics.ndjson", &format!("{line}\n{other}\n")),
    ]);

    let found = check(&session, "Field", "topics");
    assert_eq!(
        found
            .matches
            .iter()
            .map(|concept| (concept.id.as_str(), concept.label.as_str()))
            .collect::<Vec<_>>(),
        [("field", "Field"), ("area", "Domain")]
    );
    assert_eq!(found.matches[0].scope_note.as_deref(), Some("in algebra"));
    // A link shows the label that matched, as completion does.
    assert_eq!(found.matches[1].shown, "field");
    assert_eq!(
        (found.id.as_str(), found.free_id.as_str()),
        ("field", "field-2")
    );

    let taken = new_concept("Field", "topics", "field", found.file_hash.clone());
    assert!(
        session.concept_add(&taken).is_err(),
        "an ID is never declared twice"
    );
    let separate = new_concept("Field", "topics", "field-2", found.file_hash);
    assert_eq!(session.concept_add(&separate).unwrap(), "topics:field-2");
}

#[test]
fn adding_a_concept_keeps_every_existing_byte() {
    let one = r#"{"id":"one","extra":1}"#;
    let line = "{\"id\":\"two\",\"labels\":[{\"label\":\"Two\"}]}";
    for (before, after) in [
        (format!("{one}\n"), format!("{one}\n{line}\n")),
        (format!("{one}\r\n\r\n"), format!("{one}\r\n\r\n{line}\r\n")),
        (one.to_string(), format!("{one}\n{line}\n")),
        (
            format!("{one}\r\n{one_b}", one_b = r#"{"id":"b"}"#),
            format!("{one}\r\n{{\"id\":\"b\"}}\r\n{line}\r\n"),
        ),
        (String::new(), format!("{line}\n")),
    ] {
        let (device, session) = declared(&[TOPICS, ("concepts/topics.ndjson", &before)]);
        let hash = check(&session, "Two", "topics").file_hash;
        session
            .concept_add(&new_concept("Two", "topics", "two", hash))
            .unwrap();
        assert_eq!(held(&device, "concepts/topics.ndjson"), after, "{before:?}");
    }
}

#[test]
fn a_concept_is_refused_when_the_file_cannot_take_it_and_nothing_is_written() {
    let good = "{\"id\":\"one\"}\n";
    let refused = |session: &VaultSession, device: &Device, wanted: NewConcept| {
        let before = tree_snapshot(&device.dir.path().join(".notes-app"));
        assert!(session.concept_add(&wanted).is_err(), "{wanted:?}");
        assert_eq!(tree_snapshot(&device.dir.path().join(".notes-app")), before);
    };
    let hash_of = |text: &str| Some(blake3::hash(text.as_bytes()).to_hex().to_string());

    // Changed since it was read.
    let (device, session) = declared(&[TOPICS, ("concepts/topics.ndjson", good)]);
    refused(
        &session,
        &device,
        new_concept("Two", "topics", "two", hash_of("older\n")),
    );
    refused(&session, &device, new_concept("Two", "topics", "two", None));
    // A name or an ID that would break the link, or a scheme nobody declared.
    refused(
        &session,
        &device,
        new_concept("Two]]", "topics", "two", hash_of(good)),
    );
    refused(
        &session,
        &device,
        new_concept("  ", "topics", "two", hash_of(good)),
    );
    refused(
        &session,
        &device,
        new_concept("Two", "topics", "two words", hash_of(good)),
    );
    refused(
        &session,
        &device,
        new_concept("Two", "topics", "", hash_of(good)),
    );
    refused(
        &session,
        &device,
        new_concept("Two", "elsewhere", "two", None),
    );
    refused(
        &session,
        &device,
        new_concept("Two", "../topics", "two", None),
    );

    // Read-only.
    make_read_only(&device.dir.path().join(".notes-app/concepts/topics.ndjson"));
    refused(
        &session,
        &device,
        new_concept("Two", "topics", "two", hash_of(good)),
    );

    // Invalid: the whole file is skipped, so nothing is added to it.
    let broken = "{\"id\":\"one\"}\nnot json\n";
    let (device, session) = declared(&[TOPICS, ("concepts/topics.ndjson", broken)]);
    assert!(
        session
            .concept_check(&ConceptQuery {
                name: "Two".into(),
                scheme: Some("topics".into()),
                ..ConceptQuery::default()
            })
            .is_err()
    );
    refused(
        &session,
        &device,
        new_concept("Two", "topics", "two", hash_of(broken)),
    );

    // Full: one more line would pass the size limit.
    let room = 10;
    let full = format!(
        "{good}{}",
        "\n".repeat(crate::concepts::MAX_CONCEPTS_FILE_BYTES as usize - good.len() - room)
    );
    let (device, session) = declared(&[TOPICS, ("concepts/topics.ndjson", &full)]);
    refused(
        &session,
        &device,
        new_concept("Two", "topics", "two", hash_of(&full)),
    );
}

#[test]
fn a_field_that_takes_only_notes_takes_no_concept() {
    let (_device, session) = declared(&[("predicates.json", r#"{"owner":{"range":["item"]}}"#)]);
    assert!(!session.field_takes_concepts("A.md", "owner").unwrap());
    assert!(session.field_takes_concepts("A.md", "topic").unwrap());
}

#[test]
fn a_new_scheme_does_not_take_the_id_of_a_vocabulary_pack_scheme() {
    let device = Device::new(&[("A.md", "Entry.\n")]);
    let pack = device.data.path().join("vocab/pk/schemes");
    fs::create_dir_all(&pack).unwrap();
    fs::write(pack.join("shared.json"), r#"{"title":"Shared"}"#).unwrap();
    let session = device.open();
    let found = session
        .concept_check(&ConceptQuery {
            name: "Alpha".into(),
            new_scheme: Some("Shared".into()),
            ..ConceptQuery::default()
        })
        .unwrap();
    assert!(found.schemes.is_empty(), "a pack takes no new concept");
    assert_eq!(found.scheme_id, "shared-2");
}

#[test]
fn a_tree_panel_that_follows_focus_needs_no_source() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"part_of":{}}"#,
    )
    .unwrap();
    // What the layout maker writes for a tree that follows the open note.
    fs::write(
        dir.path().join(".notes-app/layouts/main.json"),
        r#"{"format":2,"id":"main","root":{"tabs":[{"id":"item-panel","name":"item","kind":"tree","predicate":"part_of","follow_focus":true}]}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("Alpha.md"), "Entry.\n").unwrap();
    fs::write(
        dir.path().join("Beta.md"),
        "---\npart_of: \"[[Alpha]]\"\n---\nEntry.\n",
    )
    .unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let result = session
        .run_layout_panel_view(&crate::views::LayoutPanelViewRequest {
            layout_id: "main".into(),
            panel_id: "item-panel".into(),
            focused_note: Some("Alpha.md".into()),
            cursor: None,
            page_size: 10,
            today: "2026-12-13".into(),
            overrides: None,
            filter: None,
        })
        .unwrap();

    let mut notes: Vec<&str> = result
        .page
        .rows
        .iter()
        .map(|row| row.note.as_str())
        .collect();
    notes.sort();
    assert_eq!(notes, ["Alpha.md", "Beta.md"]);
}

#[test]
fn a_board_panel_without_a_saved_view_says_it_needs_one() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
    fs::write(
        dir.path().join(".notes-app/layouts/main.json"),
        r#"{"format":2,"id":"main","root":{"tabs":[{"id":"item-panel","name":"item","kind":"board","source":{"folder":"Items"}}]}}"#,
    )
    .unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let request = crate::views::LayoutPanelViewRequest {
        layout_id: "main".into(),
        panel_id: "item-panel".into(),
        focused_note: None,
        cursor: None,
        page_size: 10,
        today: "2026-12-13".into(),
        overrides: None,
        filter: None,
    };

    assert!(matches!(
        session.run_layout_panel_view(&request),
        Err(Error::InvalidQuery(message)) if message.contains("needs a saved view")
    ));
}

#[test]
fn a_filter_keeps_the_panel_rows_that_hold_its_text() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
    fs::write(
        dir.path().join(".notes-app/layouts/main.json"),
        r#"{"format":2,"id":"main","root":{"tabs":[{"id":"item-panel","name":"Entries","kind":"list","source":{"folder":"Items"}}]}}"#,
    )
    .unwrap();
    fs::create_dir_all(dir.path().join("Items")).unwrap();
    for (name, status) in [("Alpha", "Ready"), ("Beta", "waiting"), ("Gamma", "ready")] {
        fs::write(
            dir.path().join(format!("Items/{name}.md")),
            format!("---\nstatus: {status}\n---\nready in the body only.\n"),
        )
        .unwrap();
    }
    let (_index_dir, session, _events) = open(&dir);
    let run = |filter: &str, fields: &[&str], page_size: u32, cursor: Option<String>| {
        session.run_layout_panel_view(&crate::views::LayoutPanelViewRequest {
            layout_id: "main".into(),
            panel_id: "item-panel".into(),
            focused_note: None,
            cursor,
            page_size,
            today: "2026-12-23".into(),
            overrides: Some(crate::views::SavedViewOverrides {
                fields: fields
                    .iter()
                    .map(|key| crate::views::SavedViewField::Property((*key).into()))
                    .collect(),
                sort: Vec::new(),
            }),
            filter: Some(filter.into()),
        })
    };
    let notes = |result: &crate::views::SavedViewResult| {
        let mut notes = result
            .page
            .rows
            .iter()
            .map(|row| row.note.clone())
            .collect::<Vec<_>>();
        notes.sort();
        notes
    };

    // A shown value is searched, in either letter case, and the count is of the rows kept.
    let ready = run("rEADY", &["status"], 10, None).unwrap();
    assert_eq!(notes(&ready), ["Items/Alpha.md", "Items/Gamma.md"]);
    assert_eq!(ready.total, Some(2));
    // A value that is not shown is not searched, and neither is the body or the file ending.
    assert!(run("ready", &[], 10, None).unwrap().page.rows.is_empty());
    assert!(run(".md", &[], 10, None).unwrap().page.rows.is_empty());
    // The folder and name always are.
    assert_eq!(
        notes(&run("items/be", &[], 10, None).unwrap()),
        ["Items/Beta.md"]
    );
    // Pages are cut from the kept rows.
    let first = run("ready", &["status"], 1, None).unwrap();
    let second = run("ready", &["status"], 1, first.page.next_cursor.clone()).unwrap();
    assert_eq!(second.page.rows.len(), 1);
    assert_eq!(second.page.next_cursor, None);
    assert!(matches!(
        run(&"a".repeat(257), &[], 10, None),
        Err(Error::InvalidQuery(message)) if message.contains("at most 256")
    ));
}

#[test]
fn a_view_panel_without_an_id_of_its_own_loads() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/layouts")).unwrap();
    fs::create_dir_all(dir.path().join("Group")).unwrap();
    // As the Layout maker adds it: the panel takes its ID from where it sits.
    fs::write(
        dir.path().join(".notes-app/layouts/main.json"),
        r#"{"format":2,"id":"main","root":{"tabs":[{"kind":"table","source":{"folder":"Group"}}]}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("Group/Alpha.md"), "").unwrap();
    let (_index_dir, session, _events) = open(&dir);
    let layout = crate::layouts::read_layout(dir.path(), "main").unwrap();
    let crate::layouts::LayoutNode::Tabs { panels, .. } = &layout.spec.root else {
        panic!("a tab group: {:?}", layout.spec.root);
    };
    let panel_id = panels[0].id().unwrap().to_string();

    let result = session
        .run_layout_panel_view(&crate::views::LayoutPanelViewRequest {
            layout_id: "main".into(),
            panel_id: panel_id.clone(),
            focused_note: None,
            cursor: None,
            page_size: 10,
            today: "2026-12-13".into(),
            overrides: None,
            filter: None,
        })
        .unwrap();
    // The renderer checks that the answer is for the panel it asked about.
    assert_eq!(result.view_id, panel_id);
    assert_eq!(result.page.rows.len(), 1);
}

/// A board-and-graph vault whose one note, A.md, holds `front` with CRLF line endings.
fn empty_property_fixture(front: &str, cardinality: &str) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::write(
        dir.path().join(".notes-app/views/board.json"),
        r#"{"id":"board","name":"Board","kind":"board","source":"notes",
            "group_by":"status","on_drop":{"set":"status"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/views/graph.json"),
        r#"{"id":"graph","name":"Graph","kind":"graph","source":"notes",
            "on_connect":{"predicate":"related"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        format!(r#"{{"related":{{"cardinality":"{cardinality}"}}}}"#),
    )
    .unwrap();
    let note = format!("---\r\n{front}\r\nowner: Alpha\r\n---\r\nA note.\r\n");
    fs::write(dir.path().join("A.md"), &note).unwrap();
    fs::write(dir.path().join("B.md"), "B note.\n").unwrap();
    (dir, note)
}

#[test]
fn saved_view_drop_fills_a_property_written_with_no_value() {
    let (dir, note) = empty_property_fixture("status:", "many");
    let (_index_dir, session, _events) = open(&dir);
    let base = session.read_note_source("A.md").unwrap().revision;

    let outcome = session
        .saved_view_write_back(crate::views::SavedViewWriteBack::Drop {
            view_id: "board".into(),
            note_path: "A.md".into(),
            base,
            target: PropertyTarget::File,
            value: Value::String("done".into()),
        })
        .unwrap();

    assert!(matches!(
        outcome,
        crate::views::SavedViewWriteBackOutcome::Saved { .. }
    ));
    assert_eq!(
        fs::read_to_string(dir.path().join("A.md")).unwrap(),
        note.replace("status:", "status: done")
    );
}

#[test]
fn saved_view_connect_fills_a_relation_written_with_no_value() {
    for (cardinality, written) in [
        ("many", r#"related: ["[[B]]"]"#),
        ("one", r#"related: "[[B]]""#),
    ] {
        let (dir, note) = empty_property_fixture("related:", cardinality);
        let (_index_dir, session, _events) = open(&dir);
        let base = session.read_note_source("A.md").unwrap().revision;

        let outcome = session
            .saved_view_write_back(connect_request("A.md", "B.md", base))
            .unwrap_or_else(|error| panic!("{cardinality}: {error}"));

        assert!(matches!(
            outcome,
            crate::views::SavedViewWriteBackOutcome::Saved { .. }
        ));
        assert_eq!(
            fs::read_to_string(dir.path().join("A.md")).unwrap(),
            note.replace("related:", written),
            "{cardinality}"
        );
    }
}

/// Gives `key` app storage on every note of an empty-property fixture.
fn declare_app_storage(dir: &tempfile::TempDir, key: &str) {
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/item.schema.json"),
        format!(
            r#"{{"$id":"item_schema","x-notes":{{"match":[{{"folder":"**"}}]}},
                "properties":{{"{key}":{{"x-notes":{{"storage":"app"}}}}}}}}"#
        ),
    )
    .unwrap();
}

fn status_drop(base: Revision) -> crate::views::SavedViewWriteBack {
    crate::views::SavedViewWriteBack::Drop {
        view_id: "board".into(),
        note_path: "A.md".into(),
        base,
        target: PropertyTarget::File,
        value: Value::String("done".into()),
    }
}

#[test]
fn saved_view_write_back_refuses_an_empty_property_that_also_has_an_app_value() {
    for key in ["status", "related"] {
        let (dir, note) = empty_property_fixture(&format!("{key}:"), "many");
        declare_app_storage(&dir, key);
        let (_index_dir, session, _events) = open(&dir);
        session
            .set_app_property("A.md", key, Value::String("app".into()), &[])
            .unwrap();
        session.wait_for_index_barrier().unwrap();
        let base = session.read_note_source("A.md").unwrap().revision;

        let request = if key == "status" {
            status_drop(base)
        } else {
            connect_request("A.md", "B.md", base)
        };
        let error = session.saved_view_write_back(request).unwrap_err();

        assert!(
            error.to_string().contains("duplicate values"),
            "{key}: {error}"
        );
        assert_eq!(fs::read_to_string(dir.path().join("A.md")).unwrap(), note);
    }
}

#[test]
fn saved_view_connect_takes_the_relation_from_the_file_while_the_index_lags() {
    for (cardinality, outside, written) in [
        // Removed outside the app: it must not come back.
        ("many", "owner: Alpha", "related: [\"[[B]]\"]"),
        ("one", "owner: Alpha", "related: \"[[B]]\""),
        // Changed outside the app: the new link must not be lost.
        (
            "many",
            "related: [\"[[D]]\"]\r\nowner: Alpha",
            "related: [\"[[D]]\",\"[[B]]\"]",
        ),
    ] {
        let (dir, _) = empty_property_fixture("related: [\"[[C]]\"]", cardinality);
        let (_index_dir, session, _events) = open(&dir);
        session.wait_for_index_barrier().unwrap();
        // Dropped before the session, which waits for the index writer.
        let _paused = session.writer_lock().unwrap();
        let changed = format!("---\r\n{outside}\r\n---\r\nA note.\r\n");
        fs::write(dir.path().join("A.md"), changed).unwrap();
        let base = session.read_note_source("A.md").unwrap().revision;

        let outcome = session
            .saved_view_write_back(connect_request("A.md", "B.md", base))
            .unwrap_or_else(|error| panic!("{cardinality}: {error}"));

        assert!(matches!(
            outcome,
            crate::views::SavedViewWriteBackOutcome::Saved { .. }
        ));
        let saved = fs::read_to_string(dir.path().join("A.md")).unwrap();
        assert!(saved.contains(written), "{cardinality}: {saved}");
        assert!(!saved.contains("[[C]]"), "{cardinality}: {saved}");
    }
}

#[test]
fn saved_view_connect_does_not_copy_an_app_value_into_markdown() {
    for cardinality in ["many", "one"] {
        let (dir, note) = empty_property_fixture("status: todo", cardinality);
        let (_index_dir, session, _events) = open(&dir);
        session
            .set_app_property("A.md", "related", Value::String("[[C]]".into()), &[])
            .unwrap();
        session.wait_for_index_barrier().unwrap();
        let base = session.read_note_source("A.md").unwrap().revision;

        let result = session.saved_view_write_back(connect_request("A.md", "B.md", base));

        assert!(result.is_err(), "{cardinality}: {result:?}");
        assert_eq!(fs::read_to_string(dir.path().join("A.md")).unwrap(), note);
    }
}

#[test]
fn saved_view_connect_stores_an_app_relation_for_a_note_that_stopped_being_utf8() {
    let (dir, _) = empty_property_fixture("status: todo", "many");
    declare_app_storage(&dir, "related");
    let (_index_dir, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();
    // The index still says where `related` is stored; dropped before the session.
    let _paused = session.writer_lock().unwrap();
    fs::write(dir.path().join("A.md"), b"A note.\n\xff\n").unwrap();
    let base = session.read_note_source("A.md").unwrap().revision;

    let outcome = session
        .saved_view_write_back(connect_request("A.md", "B.md", base))
        .unwrap();

    assert!(matches!(
        outcome,
        crate::views::SavedViewWriteBackOutcome::Saved { .. }
    ));
    assert_eq!(
        fs::read(dir.path().join("A.md")).unwrap(),
        b"A note.\n\xff\n"
    );
}

#[test]
fn saved_view_drop_from_a_stale_revision_conflicts_when_the_file_cannot_be_read_as_text() {
    let (dir, _) = empty_property_fixture("topic: Alpha", "many");
    let (_index_dir, session, _events) = open(&dir);
    let base = session.read_note_source("A.md").unwrap().revision;
    fs::write(dir.path().join("A.md"), b"\xff\n").unwrap();

    let outcome = session.saved_view_write_back(status_drop(base)).unwrap();

    assert!(matches!(
        outcome,
        crate::views::SavedViewWriteBackOutcome::Conflict { .. }
    ));
    assert_eq!(fs::read(dir.path().join("A.md")).unwrap(), b"\xff\n");
}

#[test]
fn a_note_name_carries_relations_and_any_copy_of_it_finds_the_note() {
    let dir = tempfile::tempdir().unwrap();
    let (vault, data) = (dir.path().join("vault"), dir.path().join("data"));
    std::fs::create_dir_all(&vault).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(vault.join("A.md"), "[[supports:: B]]\n").unwrap();
    std::fs::write(vault.join("B.md"), "B\n").unwrap();
    let session = VaultSession::open(&vault, &data, |_| {}).unwrap();
    let name = session.note_name("A.md").unwrap().unwrap();
    let stored = session.note_identity_id("A.md").unwrap().unwrap();
    assert!(name.id.starts_with(&format!("{stored}~")), "{name:?}");
    assert_eq!(name.iri, format!("urn:notes:note/{stored}"));
    for id in [&name.id, &stored] {
        assert_eq!(
            session.note_identity_path(id).unwrap().as_deref(),
            Some("A.md")
        );
    }
    assert_eq!(
        session.note_name("B.md").unwrap().unwrap().id.len(),
        stored.len()
    );
    assert_eq!(session.note_name("Missing.md").unwrap(), None);
}

#[test]
fn the_relations_list_has_declared_and_written_relations_with_their_uses() {
    let (dir, _file) = relation_vault(Some(
        r#"{"wide":{"inverse":"narrow","label":"Wide"},"child":{"extends":"wide","min":1}}"#,
    ));
    fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
    fs::write(
        dir.path().join(".notes-app/rules/a.toml"),
        "[[derive_edge]]\nchain = [\"^wide\"]\n",
    )
    .unwrap();
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();

    let list = session.relation_schemas().unwrap();
    assert_eq!(list.unreadable, None);
    let find = |name: &str| list.relations.iter().find(|r| r.name == name).unwrap();
    let linked = find("linked");
    assert_eq!((linked.declared, linked.uses, linked.notes), (false, 1, 1));
    assert_eq!(linked.entry, "{}");
    let wide = find("wide");
    assert!(wide.declared);
    assert_eq!(wide.referenced_by, ["child"]);
    assert_eq!(wide.files, [".notes-app/rules/a.toml"]);
    assert!(!find("narrow").declared);
    assert!(
        find("child")
            .problems
            .iter()
            .any(|p| p.contains("min needs a domain")),
        "{:?}",
        find("child").problems
    );
}

#[test]
fn saving_a_relation_schema_keeps_the_rest_and_refuses_a_new_problem() {
    let (dir, file) = relation_vault(Some(r#"{"other":{"symmetric":true}}"#));
    let (_idx, session, _events) = open(&dir);
    let hash = session.relation_schemas().unwrap().file_hash;

    let saved = session
        .relation_schema_save("linked", r#"{"max":2,"mine":true}"#, hash.as_deref())
        .unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"mine\": true"), "{text}");
    assert!(text.contains("\"symmetric\": true"), "{text}");

    for (entry, expected) in [
        (r#"{"min":1}"#, saved.file_hash.clone()),
        ("[]", saved.file_hash.clone()),
        ("{}", hash.clone()),
    ] {
        assert!(
            session
                .relation_schema_save("linked", entry, expected.as_deref())
                .is_err(),
            "{entry}"
        );
    }
    assert!(
        session
            .relation_schema_save("a: b", "{}", saved.file_hash.as_deref())
            .is_err()
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
}

#[test]
fn deleting_a_relation_forgets_it_elsewhere_and_leaves_notes_alone() {
    let (dir, file) = relation_vault(Some(
        r#"{"linked":{"symmetric":true},
            "a":{"extends":["linked","b"],"disjoint_with":"linked","inverse":"linked"},
            "b":{"replaced_by":"linked","qualifiers":{"by":{"relation":"linked","required":true}}}}"#,
    ));
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();
    let hash = session.relation_schemas().unwrap().file_hash;

    let left = session
        .relation_schema_delete("linked", hash.as_deref())
        .unwrap();

    let written: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        written,
        serde_json::json!({
            "a": {"extends": ["b"]},
            "b": {"deprecated": true, "qualifiers": {"by": {"required": true}}},
        })
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("Alpha.md")).unwrap(),
        "- linked:: [[Bravo]]\n"
    );
    let linked = left.relations.iter().find(|r| r.name == "linked").unwrap();
    assert_eq!((linked.declared, linked.uses), (false, 1));
    assert!(
        session
            .relation_schema_delete("linked", left.file_hash.as_deref())
            .is_err()
    );
}

#[test]
fn renaming_a_relation_previews_then_rewrites_every_place_it_is_written() {
    let (dir, file) = relation_vault(Some(
        r#"{"linked":{"symmetric":true},
            "a":{"extends":["linked"],"inverse":"linked","qualifiers":{"by":{"relation":"linked"}}},
            "b":{"replaced_by":"linked"}}"#,
    ));
    let notes = [
        (
            "Typed.md",
            "---\r\nlinked: \"[[Bravo]]\"\r\nsee: \"[[Linked:: Bravo]]\"\r\n---\r\n\
             A [[linked:: Bravo|label]] and ![[ linked ::Bravo]] here.\r\n\r\n\
             linked:: [[Bravo]]\r\nlinked:: [[Alpha]]\r\n\r\n\
             | x |\r\n| - |\r\n| [[linked:: Bravo\\|b]] |\r\n\r\n\
             `[[linked:: Bravo]]` [linked:: [[Bravo]]] stays linked.\r\n",
        ),
        ("Both.md", "linked:: [[Bravo]]\nnear:: [[Alpha]]\n"),
    ];
    for (name, text) in notes {
        fs::write(dir.path().join(name), text).unwrap();
    }
    let app = dir.path().join(".notes-app");
    fs::create_dir_all(app.join("schemas")).unwrap();
    fs::create_dir_all(app.join("rules")).unwrap();
    fs::write(
        app.join("schemas/item.schema.json"),
        r#"{"$id":"item","x-notes":{"children":"linked"},"required":["linked"],
            "properties":{"linked":{"type":"array"}}}"#,
    )
    .unwrap();
    fs::write(
        app.join("mapping.json"),
        r#"{"properties":{"linked":{"term":"urn:x:l"}}}"#,
    )
    .unwrap();
    fs::write(app.join("rules/r.toml"), "predicate = \"linked\"\n").unwrap();
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();
    let before = fs::read_to_string(&file).unwrap();

    let rename = session.relation_rename_plan("linked", "near").unwrap_err();
    assert!(
        rename.to_string().contains("'near' is already in use"),
        "{rename}"
    );
    let rename = session.relation_rename_plan("linked", "tied to").unwrap();

    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        before,
        "a preview writes nothing"
    );
    assert!(!app.join("migrations").exists());
    assert_eq!(rename.by_hand, [".notes-app/rules/r.toml"]);
    let typed = rename.lines.iter().filter(|l| l.path == "Typed.md");
    assert_eq!(
        typed.map(|l| l.line).collect::<Vec<_>>(),
        [2, 3, 5, 7, 8, 12, 14]
    );

    session.relation_rename(&rename).unwrap();

    assert_eq!(
        fs::read_to_string(dir.path().join("Typed.md")).unwrap(),
        "---\r\ntied to: \"[[Bravo]]\"\r\nsee: \"[[tied to:: Bravo]]\"\r\n---\r\n\
         A [[tied to:: Bravo|label]] and ![[ tied to ::Bravo]] here.\r\n\r\n\
         tied to:: [[Bravo]]\r\ntied to:: [[Alpha]]\r\n\r\n\
         | x |\r\n| - |\r\n| [[tied to:: Bravo\\|b]] |\r\n\r\n\
         `[[linked:: Bravo]]` [tied to:: [[Bravo]]] stays linked.\r\n"
    );
    let declared: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        declared,
        serde_json::json!({
            "tied to": {"symmetric": true},
            "a": {"extends": ["tied to"], "inverse": "tied to",
                  "qualifiers": {"by": {"relation": "tied to"}}},
            "b": {"replaced_by": "tied to"},
        })
    );
    let schema = fs::read_to_string(app.join("schemas/item.schema.json")).unwrap();
    let schema: Value = serde_json::from_str(&schema).unwrap();
    assert_eq!(schema["x-notes"]["children"], "tied to");
    assert_eq!(schema["required"], serde_json::json!(["tied to"]));
    assert!(schema["properties"].get("tied to").is_some());
    let mapping = fs::read_to_string(app.join("mapping.json")).unwrap();
    assert!(mapping.contains("\"tied to\""), "{mapping}");
    assert!(app.join("migrations/rename-relation-1.json").is_file());
}

#[test]
fn a_rename_skips_what_it_would_merge_and_refuses_a_stale_preview() {
    let (dir, _file) = relation_vault(None);
    fs::write(
        dir.path().join("Both.md"),
        "old:: [[Bravo]]\nnew:: [[Alpha]]\n",
    )
    .unwrap();
    fs::write(dir.path().join("One.md"), "[[old:: Bravo]]\n").unwrap();
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();

    for (from, to) in [
        ("old", "a::b"),
        ("old", " x"),
        ("old", "old"),
        ("old", "Tags"),
        ("missing", "x"),
    ] {
        assert!(
            session.relation_rename_plan(from, to).is_err(),
            "{from} {to}"
        );
    }
    // Only notes write `old`, so it may join a name already written; a note that holds both
    // in one place is left alone and listed.
    let rename = session.relation_rename_plan("old", "new").unwrap();
    assert_eq!(rename.plan.skipped.len(), 1);
    assert_eq!(rename.plan.skipped[0].path, "Both.md");

    fs::write(dir.path().join("One.md"), "[[old:: Bravo]] again\n").unwrap();
    assert!(matches!(
        session.relation_rename(&rename),
        Err(Error::StalePlan(_))
    ));
    assert!(!dir.path().join(".notes-app/migrations").exists());

    let rename = session.relation_rename_plan("old", "new").unwrap();
    session.relation_rename(&rename).unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join("One.md")).unwrap(),
        "[[new:: Bravo]] again\n"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("Both.md")).unwrap(),
        "old:: [[Bravo]]\nnew:: [[Alpha]]\n"
    );
    // The skipped note can be renamed later, under a fresh record.
    fs::write(dir.path().join("Both.md"), "old:: [[Bravo]]\n").unwrap();
    session.wait_for_index_barrier().unwrap();
    let again = session.relation_rename_plan("old", "new").unwrap();
    assert_eq!(again.plan.id, "rename-relation-2");
}

#[test]
fn a_note_emptied_from_outside_is_flagged_until_it_has_text_again() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.md"), "text\n").unwrap();
    fs::write(root.join("b.md"), "text\n").unwrap();
    let storage = SessionStorage {
        data_dir: dir.path().join("data"),
        ..SessionStorage::default()
    };
    let flagged = |session: &VaultSession| {
        session
            .diagnostics()
            .into_iter()
            .filter(|diagnostic| diagnostic.kind == crate::vault::DiagnosticKind::NoteEmptied)
            .map(|diagnostic| diagnostic.path)
            .collect::<Vec<_>>()
    };
    let session = VaultSession::open_with(&root, &storage, |_| {}).unwrap();

    // The app's own save of an empty note is what the person asked for.
    let revision = session.read_note_source("b.md").unwrap().revision;
    session.save_note("b.md", "", &revision).unwrap();
    session.wait_for_index_barrier().unwrap();
    assert_eq!(flagged(&session), Vec::<String>::new());

    fs::write(root.join("a.md"), "").unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();
    assert_eq!(flagged(&session), ["a.md"]);

    drop(session);
    let session = VaultSession::open_with(&root, &storage, |_| {}).unwrap();
    assert_eq!(flagged(&session), ["a.md"], "the flag outlives a restart");

    fs::write(root.join("a.md"), "back\n").unwrap();
    session.reconcile();
    session.wait_for_index_barrier().unwrap();
    assert_eq!(flagged(&session), Vec::<String>::new());

    drop(session);
    fs::write(root.join("a.md"), "").unwrap();
    let session = VaultSession::open_with(&root, &storage, |_| {}).unwrap();
    assert_eq!(
        flagged(&session),
        ["a.md"],
        "emptied while the app was closed"
    );
}

#[test]
fn a_concept_card_shows_its_labels_replacement_and_mappings_both_ways() {
    let (_device, session) = declared(&[
        TOPICS,
        (
            "concepts/topics.ndjson",
            "{\"id\":\"alpha\",\"labels\":[{\"label\":\"Alpha\"}]}\n\
             {\"id\":\"old\",\"status\":\"merged\",\"redirects\":[{\"to\":\"alpha\",\"kind\":\"merged_into\"}]}\n",
        ),
        (
            "mappings/own.sssom.tsv",
            "subject_id\tpredicate_id\tobject_id\tmapping_justification\tobject_label\n\
             topics:alpha\tskos:exactMatch\tother:A\tsemapv:ManualMappingCuration\tOuter A\n\
             topics:old\tskos:closeMatch\ttopics:alpha\tsemapv:ManualMappingCuration\t\n",
        ),
    ]);

    let card = session.concept_card("topics:alpha|Alpha").unwrap().unwrap();
    assert_eq!((card.title.as_str(), card.mappings.len()), ("Alpha", 2));
    assert_eq!(card.mappings[0].other.label.as_deref(), Some("Outer A"));
    assert!(card.mappings[0].from_this && !card.mappings[0].other.opens);
    assert!(!card.mappings[1].from_this && card.mappings[1].other.opens);
    let old = session.concept_card("topics:old").unwrap().unwrap();
    assert_eq!(old.redirects[0].term, "topics:alpha");
    let problems = session.workspace_problems("2026-01-01").unwrap();
    assert!(problems.iter().any(|p| p.code == "concept_mapping_stale"));
    assert_eq!(session.concept_card("topics:none").unwrap(), None);
    assert_eq!(session.concept_card("no-scheme").unwrap(), None);
}

#[test]
fn a_text_card_takes_new_text_and_keeps_the_rest_of_the_view() {
    let dir = tempfile::tempdir().unwrap();
    write_canvas_view(
        &dir,
        "[{ \"id\": \"text\", \"type\": \"text\", \"text\": \"Item\", \"x\": 3, \"y\": 4, \"width\": 10, \"height\": 10, \"color\": \"1\" }]",
    );
    let (_index_dir, session, _events) = open(&dir);
    let read = session.read_saved_view("spatial").unwrap();
    let saved = session
        .save_canvas_edits(crate::views::CanvasEditRequest {
            view_id: "spatial".into(),
            expected_hash: read.hash,
            add: Vec::new(),
            remove: Vec::new(),
            texts: vec![crate::views::CanvasTextEdit {
                node_id: "text".into(),
                text: "Changed".into(),
            }],
        })
        .unwrap();
    let card = &saved.view.canvas.nodes[0];
    assert_eq!(card.text.as_deref(), Some("Changed"));
    assert_eq!((card.x, card.y, card.color.as_deref()), (3, 4, Some("1")));
}

#[test]
fn a_rename_lists_a_linking_note_that_is_not_utf8() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "# Alpha\n").unwrap();
    fs::write(dir.path().join("Bravo.md"), b"[[Alpha]] \xff\n").unwrap();
    let (_idx, session, _events) = open(&dir);
    session.wait_for_index_barrier().unwrap();

    let report = session.rename("Alpha.md", "Delta.md").unwrap();

    assert_eq!(report.skipped, ["Bravo.md"]);
    assert_eq!(
        fs::read(dir.path().join("Bravo.md")).unwrap(),
        b"[[Alpha]] \xff\n"
    );
}

#[test]
fn indexing_never_asks_to_download_and_opening_a_note_does() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "[[Beta]]").unwrap();
    fs::write(dir.path().join("Beta.md"), "Body").unwrap();
    let (_index, session, _events) = open(&dir);
    let root = session.vault().root().to_path_buf();
    session.rename("Beta.md", "Gamma.md").unwrap();
    assert_eq!(crate::note::asked_reads::under(&root), 0);
    session.read_note_source("Alpha.md").unwrap();
    assert_eq!(crate::note::asked_reads::under(&root), 1);
}

#[test]
fn a_tree_block_in_a_note_outside_the_relation_gets_every_row() {
    use crate::view_block::{ViewBlockRequest, ViewBlockResult, ViewBlockTarget};

    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"related":{}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("Alpha.md"), "").unwrap();
    fs::write(dir.path().join("Beta.md"), "[[related:: Alpha]]\n").unwrap();
    fs::write(
        dir.path().join("Host.md"),
        "```view\n{\"kind\":\"tree\",\"source\":\"notes\",\"tree\":{\"predicate\":\"related\"}}\n```\n",
    )
    .unwrap();
    let data = tempfile::tempdir().unwrap();
    let session = VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
    session
        .live_open("vault:Host.md", "Host.md", None, 1)
        .unwrap();
    let outcome = session.run_view_block(&ViewBlockRequest {
        path: "Host.md".into(),
        target: ViewBlockTarget::Live {
            note_id: "vault:Host.md".into(),
            rev: session.live_parse("vault:Host.md").unwrap().revision,
            block_ordinal: 0,
        },
        sort: None,
        cursor: None,
        page_size: 10,
        today: "2026-12-09".into(),
    });
    let Ok(ViewBlockResult::Ready { result, .. }) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(result.edges.len(), 1);
    assert_eq!(result.page.rows.len(), 3);
}

#[test]
fn a_damaged_block_move_journal_does_not_block_opening() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.md"), "a").unwrap();
    let (data, session, _events) = open(&dir);
    let store = session.shared.journal_dir.clone();
    drop(session);
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("block-move-bad.json"), "{").unwrap();
    VaultSession::open(dir.path(), data.path(), |_| {}).unwrap();
}

#[test]
fn a_connection_from_a_block_is_written_under_that_heading() {
    let dir = tempfile::tempdir().unwrap();
    write_connect_fixture(&dir, b"# Top\n\n## Scope\n\ntext\n", "Bravo.md");
    let (_index, session, _events) = open(&dir);
    let base = session.vault().read_note("Alpha.md").unwrap().revision;
    let heading = session
        .blocks("Alpha.md")
        .unwrap()
        .blocks
        .into_iter()
        .filter(|block| block.kind == "heading")
        .nth(1)
        .unwrap()
        .block
        .block_id;
    let mut request = connect_request("Alpha.md", "Bravo.md", base);
    if let crate::views::SavedViewWriteBack::Connect { target, .. } = &mut request {
        *target = PropertyTarget::Block(heading);
    }
    session.saved_view_write_back(request).unwrap();
    let written = fs::read_to_string(dir.path().join("Alpha.md")).unwrap();
    let scope = written.find("## Scope").unwrap();
    assert!(written.find("[[Bravo]]").unwrap() > scope, "{written}");
}

#[test]
fn a_save_asks_for_the_text_it_replaces_so_an_evicted_note_keeps_its_block_ids() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Alpha.md"), "Body").unwrap();
    let (_index, session, _events) = open(&dir);
    let root = session.vault().root().to_path_buf();
    let base = session.read_note_source("Alpha.md").unwrap().revision;
    let opened = crate::note::asked_reads::under(&root);
    session.save_note("Alpha.md", "Body two", &base).unwrap();
    // The text being replaced, and the revision check before the write.
    assert_eq!(crate::note::asked_reads::under(&root) - opened, 2);
}
