use super::*;

struct CountingReader {
    remaining: usize,
    bytes_read: usize,
}

impl Read for CountingReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = buffer.len().min(self.remaining);
        buffer[..count].fill(b'x');
        self.remaining -= count;
        self.bytes_read += count;
        Ok(count)
    }
}

fn vault_with(files: &[(&str, &str)]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let rules = root.path().join(RULES_DIR);
    fs::create_dir_all(&rules).unwrap();
    for (name, contents) in files {
        fs::write(rules.join(name), contents).unwrap();
    }
    root
}

fn codes(registry: &RuleRegistry) -> Vec<&str> {
    registry
        .diagnostics
        .iter()
        .map(|issue| issue.code.as_str())
        .collect()
}

#[test]
fn rule_text_reader_stops_at_one_byte_past_the_limit() {
    let mut reader = CountingReader {
        remaining: MAX_RULE_FILE_BYTES + 100,
        bytes_read: 0,
    };
    assert!(matches!(
        read_bounded_rule_text(&mut reader),
        Err(RuleFileReadError::TooLarge)
    ));
    assert_eq!(reader.bytes_read, MAX_RULE_FILE_BYTES + 1);
}

#[test]
fn oversized_rule_files_are_reported_and_skipped() {
    let root = vault_with(&[("10-large.toml", "")]);
    fs::write(
        root.path().join(RULES_DIR).join("10-large.toml"),
        vec![b'x'; MAX_RULE_FILE_BYTES + 1],
    )
    .unwrap();
    let (files, diagnostics) = read_rule_files(root.path());
    assert!(files.is_empty());
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, "rules_size_limit");
}

#[test]
fn unknown_style_properties_warn_but_known_optional_properties_may_be_missing() {
    let root = vault_with(&[(
        "10-properties.toml",
        concat!(
            "[[style]]\nid = \"unknown\"\nwhen = 'property(\"statuz\") == \"Alpha\" and property(\"missing\") == \"Bravo\"'\ntarget = \"note\"\nset = { accent = \"red\" }\n\n",
            "[[style]]\nid = \"optional\"\nwhen = 'property(\"status\") == \"Alpha\"'\ntarget = \"note\"\nset = { accent = \"blue\" }\n",
        ),
    )]);
    let registry = RuleRegistry::load(root.path());
    let known = BTreeSet::from(["status".to_string()]);
    let mut engine = FormulaEngine::default();
    let result = registry.evaluate_with_known_properties(
        &mut engine,
        &FormulaData {
            entity_id: "item".into(),
            today: "2026-12-11".into(),
            ..FormulaData::default()
        },
        Some(&known),
    );

    assert!(result.styles.is_empty());
    assert_eq!(result.diagnostics.len(), 1);
    assert_eq!(result.diagnostics[0].code, "rule_evaluation_failed");
    assert!(
        result.diagnostics[0]
            .message
            .contains("unknown property key(s): missing, statuz")
    );
    let file_diagnostics = registry.unknown_property_diagnostics(&known);
    assert_eq!(file_diagnostics.len(), 1);
    assert_eq!(file_diagnostics[0].code, "style_unknown_property");
    assert_eq!(
        file_diagnostics[0].path.as_deref(),
        Some(".notes-app/rules/10-properties.toml")
    );
    assert_eq!(file_diagnostics[0].line, Some(1));
    assert!(file_diagnostics[0].message.contains("missing, statuz"));
}

#[test]
fn unknown_morph_properties_are_reported_on_the_rule_file() {
    let root = vault_with(&[(
        "10-morph.toml",
        "[[morph]]\nid = 'item-morph'\nwhen = 'property(\"missing\") == \"Alpha\"'\nmorph = 'columns'\n",
    )]);
    let known = BTreeSet::from(["status".to_string()]);
    let diagnostics = unknown_morph_property_diagnostics(root.path(), &known);

    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, "morph_unknown_property");
    assert_eq!(
        diagnostics[0].path.as_deref(),
        Some(".notes-app/rules/10-morph.toml")
    );
    assert_eq!(diagnostics[0].line, Some(1));
    assert!(
        diagnostics[0]
            .message
            .contains("unknown property key(s): missing")
    );
}

fn data(properties: &[(&str, &str)], today: &str) -> FormulaData {
    FormulaData {
        entity_id: "Record.md".into(),
        properties: properties
            .iter()
            .map(|(key, value)| {
                (
                    key.to_string(),
                    FormulaValue::from_json(&serde_json::Value::String(value.to_string())),
                )
            })
            .collect(),
        today: today.into(),
        ..FormulaData::default()
    }
}

#[test]
fn missing_folder_loads_nothing_and_reports_nothing() {
    let root = tempfile::tempdir().unwrap();
    let registry = RuleRegistry::load(root.path());
    assert!(registry.rules.is_empty());
    assert!(registry.diagnostics.is_empty());
}

#[test]
fn loads_styles_in_filename_then_entry_order_with_exact_targets() {
    let root = vault_with(&[
        (
            "20-second.toml",
            r#"[[style]]
id = "c"
when = 'property("status") == "open"'
target = "node"
set = { accent = "red" }
"#,
        ),
        (
            "10-first.toml",
            r#"[[style]]
id = "a"
when = 'property("level") == "high"'
target = "card"
set = { accent = "blue" }

[[style]] # second
id = "b"
when = 'in_degree_distinct > 15'
target = "node"
set = { opacity = 0.5 }
"#,
        ),
        ("notes.txt", "[[style]]\nid = \"ignored\"\n"),
    ]);
    let registry = RuleRegistry::load(root.path());
    assert!(
        registry.diagnostics.is_empty(),
        "{:?}",
        registry.diagnostics
    );
    assert_eq!(
        registry
            .rules
            .iter()
            .map(|rule| rule.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "b", "c"]
    );
    assert_eq!(
        registry
            .rules
            .iter()
            .map(|rule| rule.order)
            .collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(registry.rules[0].path, ".notes-app/rules/10-first.toml");
    assert_eq!(registry.rules[1].line, 7);
    assert_eq!(registry.rules[0].target, RuleTarget::Card);
    assert_eq!(registry.rules[1].target, RuleTarget::Node);
    assert_eq!(
        registry
            .for_target(RuleTarget::Node)
            .map(|rule| rule.id.as_str())
            .collect::<Vec<_>>(),
        ["b", "c"]
    );
    assert_eq!(registry.for_target(RuleTarget::Note).count(), 0);
}

#[test]
fn filename_order_is_byte_order_of_the_name() {
    let root = vault_with(&[
        (
            "9-b.toml",
            r#"[[style]]
id = "nine"
when = 'in_degree_distinct > 1'
target = "note"
set = { accent = "blue" }
"#,
        ),
        (
            "10-a.toml",
            r#"[[style]]
id = "ten"
when = 'in_degree_distinct > 1'
target = "note"
set = { accent = "red" }
"#,
        ),
    ]);
    let registry = RuleRegistry::load(root.path());
    assert_eq!(
        registry
            .rules
            .iter()
            .map(|rule| rule.id.as_str())
            .collect::<Vec<_>>(),
        ["ten", "nine"]
    );
}

#[test]
fn derive_and_morph_entries_are_left_to_their_own_loaders() {
    let root = vault_with(&[(
        "mixed.toml",
        r#"[[derive]]
id = "d"
when = 'in_degree_distinct > 1'
set = { group = "Alpha" }

[[morph]]
id = "m"
when = 'property("group") == "Alpha"'
morph = "columns"

[[style]]
id = "s"
when = 'in_degree_distinct > 1'
target = "row"
set = { surface = "var(--surface)" }
"#,
    )]);
    let registry = RuleRegistry::load(root.path());
    assert!(
        registry.diagnostics.is_empty(),
        "{:?}",
        registry.diagnostics
    );
    assert_eq!(registry.rules.len(), 1);
    assert_eq!(registry.rules[0].id, "s");
    assert_eq!(registry.rules[0].line, 11);
}

#[test]
fn old_rule_section_is_rejected_without_loading_legacy_attributes() {
    let root = vault_with(&[(
        "old.toml",
        r#"[[rule]]
id = "old"
when = '1 == 1'
set = { "data-level" = "high" }
"#,
    )]);
    let registry = RuleRegistry::load(root.path());
    assert!(registry.rules.is_empty());
    assert_eq!(codes(&registry), ["rules_unknown_section"]);
}

#[test]
fn style_section_must_be_an_array_of_tables() {
    let root = vault_with(&[("bad.toml", "style = \"not an array of tables\"\n")]);
    let registry = RuleRegistry::load(root.path());
    assert!(registry.rules.is_empty());
    assert_eq!(codes(&registry), ["style_invalid_shape"]);
    assert_eq!(registry.diagnostics[0].line, None);
}

#[test]
fn a_broken_file_is_reported_once_and_other_files_still_load() {
    let root = vault_with(&[
        ("10-broken.toml", "[[style]\nid = \"x\"\n"),
        (
            "20-good.toml",
            r#"[[style]]
id = "good"
when = 'in_degree_distinct > 1'
target = "block"
set = { border = "red" }
"#,
        ),
    ]);
    let registry = RuleRegistry::load(root.path());
    assert_eq!(codes(&registry), ["rules_invalid_toml"]);
    assert_eq!(
        registry.diagnostics[0].path.as_deref(),
        Some(".notes-app/rules/10-broken.toml")
    );
    assert_eq!(registry.diagnostics[0].line, Some(1));
    assert_eq!(registry.rules.len(), 1);
}

#[test]
fn style_shapes_targets_keys_and_values_are_closed_and_typed() {
    let root = vault_with(&[(
        "rules.toml",
        concat!(
            "[[style]]\nid = \"no-set\"\nwhen = '1 == 1'\ntarget = \"note\"\n\n",
            "[[style]]\nid = \"bad-target\"\nwhen = '1 == 1'\ntarget = \"graph-node\"\nset = { accent = \"red\" }\n\n",
            "[[style]]\nid = \"bad-key\"\nwhen = '1 == 1'\ntarget = \"note\"\nset = { color = \"red\" }\n\n",
            "[[style]]\nid = \"bad-opacity\"\nwhen = '1 == 1'\ntarget = \"note\"\nset = { opacity = 2 }\n\n",
            "[[style]]\nid = \"bad-css\"\nwhen = '1 == 1'\ntarget = \"note\"\nset = { surface = \"red; color: blue\" }\n\n",
            "[[style]]\nid = \"extra\"\nwhen = '1 == 1'\ntarget = \"note\"\nset = { accent = \"red\" }\nextra = true\n\n",
            "[[style]]\nid = \"good\"\nwhen = '1 == 1'\ntarget = \"note\"\nset = { accent = \"var(--color-danger)\", strikethrough = true }\n",
        ),
    )]);
    let registry = RuleRegistry::load(root.path());
    assert_eq!(
        codes(&registry),
        [
            "style_invalid_shape",
            "style_invalid_shape",
            "style_unknown_token",
            "style_invalid_token_value",
            "style_invalid_token_value",
            "style_unknown_key",
        ]
    );
    assert_eq!(registry.rules.len(), 1);
    assert_eq!(registry.rules[0].id, "good");
}

#[test]
fn duplicate_style_ids_and_unknown_top_level_sections_are_reported() {
    let root = vault_with(&[
        (
            "10-a.toml",
            r#"[[style]]
id = "same"
when = '1 == 1'
target = "note"
set = { accent = "red" }
"#,
        ),
        (
            "20-b.toml",
            r#"[[style]]
id = "same"
when = '1 == 1'
target = "row"
set = { ink = "blue" }

[unknown]
"#,
        ),
    ]);
    let registry = RuleRegistry::load(root.path());
    assert_eq!(
        codes(&registry),
        ["rules_unknown_section", "style_duplicate_id"]
    );
    assert_eq!(registry.rules.len(), 1);
}

#[test]
fn expressions_compile_with_stage_3_grammar_and_never_sql() {
    let root = vault_with(&[(
        "rules.toml",
        concat!(
            "[[style]]\nid = \"sql\"\nwhen = 'SELECT * FROM notes'\ntarget = \"note\"\nset = { accent = \"red\" }\n\n",
            "[[style]]\nid = \"relation\"\nwhen = 'incoming_count(\"undeclared\") > 1'\ntarget = \"note\"\nset = { accent = \"red\" }\n\n",
            "[[style]]\nid = \"stale\"\nwhen = 'days_between(property(\"updated\"), today()) > 90'\ntarget = \"row\"\nset = { opacity = 0.5 }\n",
        ),
    )]);
    let registry = RuleRegistry::load(root.path());
    assert_eq!(
        codes(&registry),
        ["style_invalid_expression", "style_unavailable_name"]
    );
    assert_eq!(registry.rules.len(), 1);
    assert_eq!(registry.rules[0].id, "stale");
}

#[test]
fn later_matching_styles_override_individual_tokens_in_file_order() {
    let root = vault_with(&[
        (
            "10-first.toml",
            r#"[[style]]
id = "open"
when = 'property("status") == "open"'
target = "card"
set = { accent = "blue", surface = "white", opacity = 0.8 }
"#,
        ),
        (
            "20-second.toml",
            r#"[[style]]
id = "also"
when = 'property("status") == "open"'
target = "card"
set = { accent = "red", strikethrough = true }

[[style]]
id = "closed"
when = 'property("status") == "closed"'
target = "card"
set = { accent = "gray" }
"#,
        ),
    ]);
    let registry = RuleRegistry::load(root.path());
    assert!(
        registry.diagnostics.is_empty(),
        "{:?}",
        registry.diagnostics
    );
    let mut engine = FormulaEngine::default();
    let result = registry.evaluate(&mut engine, &data(&[("status", "open")], "2026-12-11"));
    let card = result.for_target(RuleTarget::Card).unwrap();
    assert_eq!(card.accent.as_deref(), Some("red"));
    assert_eq!(card.surface.as_deref(), Some("white"));
    assert_eq!(card.opacity, Some(0.8));
    assert_eq!(card.strikethrough, Some(true));
    assert!(result.diagnostics.is_empty());

    let none = registry.evaluate(&mut engine, &data(&[("status", "other")], "2026-12-11"));
    assert!(none.styles.is_empty());
}

#[test]
fn style_tag_names_are_validated_without_dropping_the_other_tokens() {
    let root = vault_with(&[(
        "rules.toml",
        concat!(
            "[[style]]\nid = \"array\"\nwhen = '1 == 1'\ntarget = \"node\"\n",
            "set = { accent = \"red\", style_tag = [\"a\", \"a1-b\", \"Upper\", \"1start\", \"bad_name\", \"abcdefghijklmnopqrstuvwxyzabcdefg\"] }\n\n",
            "[[style]]\nid = \"single\"\nwhen = '1 == 1'\ntarget = \"row\"\n",
            "set = { style_tag = \"single\" }\n",
        ),
    )]);
    let registry = RuleRegistry::load(root.path());
    assert_eq!(registry.rules.len(), 2);
    assert_eq!(
        registry
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect::<Vec<_>>(),
        [
            "style_invalid_tag",
            "style_invalid_tag",
            "style_invalid_tag",
            "style_invalid_tag"
        ]
    );
    assert!(registry.diagnostics.iter().all(|diagnostic| {
        diagnostic.path.as_deref() == Some(".notes-app/rules/rules.toml")
            && diagnostic.line == Some(1)
    }));

    let mut engine = FormulaEngine::default();
    let result = registry.evaluate(&mut engine, &data(&[], "2026-12-11"));
    let node = result.for_target(RuleTarget::Node).unwrap();
    assert_eq!(node.accent.as_deref(), Some("red"));
    assert_eq!(
        node.style_tag.as_deref(),
        Some(["a".to_string(), "a1-b".to_string()].as_slice())
    );
    assert_eq!(
        result
            .for_target(RuleTarget::Row)
            .unwrap()
            .style_tag
            .as_deref(),
        Some(["single".to_string()].as_slice())
    );
}

#[test]
fn style_tags_handle_crlf_unicode_names_and_empty_arrays() {
    let source = concat!(
        "[[style]]\r\n",
        "id = \"note\"\r\n",
        "when = '1 == 1'\r\n",
        "target = \"note\"\r\n",
        "set = { accent = \"red\", style_tag = [\"alpha\", \"éclair\"] }\r\n\r\n",
        "[[style]]\r\n",
        "id = \"empty\"\r\n",
        "when = '1 == 1'\r\n",
        "target = \"row\"\r\n",
        "set = { style_tag = [] }\r\n",
    );
    let source = format!("\u{feff}{source}");
    let root = vault_with(&[("10-style.toml", &source)]);
    let registry = RuleRegistry::load(root.path());

    assert_eq!(registry.rules.len(), 2);
    assert_eq!(codes(&registry), ["style_invalid_tag"]);
    assert_eq!(
        registry.diagnostics[0].path.as_deref(),
        Some(".notes-app/rules/10-style.toml")
    );
    assert_eq!(registry.diagnostics[0].line, Some(1));

    let mut engine = FormulaEngine::default();
    let result = registry.evaluate(&mut engine, &data(&[], "2026-12-11"));
    let note = result.for_target(RuleTarget::Note).unwrap();
    assert_eq!(note.accent.as_deref(), Some("red"));
    assert_eq!(
        note.style_tag.as_deref(),
        Some(["alpha".to_string()].as_slice())
    );
    assert!(result.for_target(RuleTarget::Row).is_none());
}

#[test]
fn matching_style_tags_accumulate_in_order_deduplicate_and_stop_at_eight() {
    let root = vault_with(&[
        (
            "10-first.toml",
            "[[style]]\nid = \"first\"\nwhen = '1 == 1'\ntarget = \"node\"\nset = { accent = \"blue\", style_tag = [\"alpha\", \"beta\", \"alpha\", \"gamma\", \"delta\"] }\n",
        ),
        (
            "20-second.toml",
            "[[style]]\nid = \"second\"\nwhen = '1 == 1'\ntarget = \"node\"\nset = { accent = \"red\", style_tag = [\"epsilon\", \"beta\", \"zeta\", \"eta\", \"theta\", \"iota\"] }\n",
        ),
    ]);
    let registry = RuleRegistry::load(root.path());
    assert!(
        registry.diagnostics.is_empty(),
        "{:?}",
        registry.diagnostics
    );

    let mut engine = FormulaEngine::default();
    let result = registry.evaluate(&mut engine, &data(&[], "2026-12-11"));
    let node = result.for_target(RuleTarget::Node).unwrap();
    assert_eq!(node.accent.as_deref(), Some("red"));
    assert_eq!(
        node.style_tag.as_deref(),
        Some(
            [
                "alpha".to_string(),
                "beta".to_string(),
                "gamma".to_string(),
                "delta".to_string(),
                "epsilon".to_string(),
                "zeta".to_string(),
                "eta".to_string(),
                "theta".to_string(),
            ]
            .as_slice()
        )
    );
    assert_eq!(result.diagnostics.len(), 1);
    assert_eq!(result.diagnostics[0].code, "rule_style_tag_limit");
    assert_eq!(result.diagnostics[0].severity, FormulaSeverity::Warning);
    assert!(
        result.diagnostics[0]
            .message
            .contains(".notes-app/rules/20-second.toml line 1")
    );
}

#[test]
fn today_rules_change_with_the_date_and_report_their_use() {
    let root = vault_with(&[(
        "10-due.toml",
        r#"[[style]]
id = "overdue"
when = 'property("due") < today()'
target = "card"
set = { badge_text = "late" }
"#,
    )]);
    let registry = RuleRegistry::load(root.path());
    assert!(registry.uses_today());
    let mut engine = FormulaEngine::default();
    let before = registry.evaluate(&mut engine, &data(&[("due", "2026-12-11")], "2026-12-11"));
    assert!(before.styles.is_empty(), "{before:?}");
    let after = registry.evaluate(&mut engine, &data(&[("due", "2026-12-11")], "2026-12-12"));
    assert_eq!(
        after
            .for_target(RuleTarget::Card)
            .unwrap()
            .badge_text
            .as_deref(),
        Some("late")
    );
}

#[test]
fn a_condition_that_is_not_true_or_false_warns_once_and_sets_nothing() {
    let root = vault_with(&[(
        "10-odd.toml",
        r#"[[style]]
id = "odd"
when = 'property("status")'
target = "block"
set = { accent = "red" }
"#,
    )]);
    let registry = RuleRegistry::load(root.path());
    assert!(!registry.uses_today());
    let mut engine = FormulaEngine::default();
    let result = registry.evaluate(&mut engine, &data(&[("status", "open")], "2026-12-11"));
    assert!(result.styles.is_empty());
    assert_eq!(result.diagnostics.len(), 1);
    assert_eq!(result.diagnostics[0].code, "rule_evaluation_failed");
    assert_eq!(result.diagnostics[0].severity, FormulaSeverity::Warning);
    assert!(result.diagnostics[0].message.contains("'odd'"));
}
