use super::*;

fn vault(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let full = dir.path().join(".notes-app").join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    }
    dir
}

fn codes(registry: &ConceptRegistry) -> Vec<&'static str> {
    registry.diagnostics.iter().map(|d| d.code).collect()
}

#[test]
fn no_declarations_is_an_empty_registry() {
    let dir = tempfile::tempdir().unwrap();
    let registry = ConceptRegistry::load(dir.path());
    assert!(registry.schemes.is_empty() && registry.concepts.is_empty());
    assert!(registry.diagnostics.is_empty());
}

#[test]
fn schemes_and_concepts_load_with_defaults() {
    let dir = vault(&[
        (
            "schemes/alpha.json",
            r#"{"title":"Alpha","base_uri":"https://example.org/alpha/","pack_id":"pack1"}"#,
        ),
        (
            "concepts/alpha.ndjson",
            concat!(
                r#"{"id":"c1","uri":"https://example.org/alpha/c1","labels":[{"label":"Item"},{"label":"Entry","kind":"alt","lang":"en","scope_note":"n"}]}"#,
                "\n\n",
                r#"{"id":"c2","status":"merged","redirects":[{"to":"c1","kind":"merged_into","effective_year":2020}]}"#,
                "\n"
            ),
        ),
    ]);
    let registry = ConceptRegistry::load(dir.path());
    assert!(
        registry.diagnostics.is_empty(),
        "{:?}",
        registry.diagnostics
    );
    let scheme = &registry.schemes["alpha"];
    assert_eq!(scheme.title, "Alpha");
    assert_eq!(scheme.pack_id.as_deref(), Some("pack1"));
    assert_eq!(registry.concepts.len(), 2);
    let first = &registry.concepts[0];
    assert_eq!(first.entity_id(), "concept:alpha:c1");
    assert_eq!(first.status, "active");
    assert_eq!(first.labels[0].kind, "pref");
    assert_eq!(first.labels[1].lang, "en");
    assert_eq!(registry.concepts[1].redirects[0].effective_year, Some(2020));
}

#[test]
fn a_concepts_file_with_any_bad_line_is_skipped_whole_with_a_diagnostic() {
    let dir = vault(&[(
        "concepts/alpha.ndjson",
        "{\"id\":\"c1\"}\nnot json\n{\"id\":\"c1\"}\n{\"id\":\"c3\",\"labels\":[{\"label\":\"x\",\"kind\":\"bogus\"}]}\n",
    )]);
    let registry = ConceptRegistry::load(dir.path());
    assert!(registry.concepts.is_empty());
    assert_eq!(codes(&registry), ["concepts_invalid"]);
    let message = &registry.diagnostics[0].message;
    assert!(message.contains("3 problem(s)"), "{message}");
    assert!(message.contains("line 2") && message.contains("declared twice"));
}

#[test]
fn bad_scheme_files_and_ids_are_reported_and_not_loaded() {
    let dir = vault(&[
        ("schemes/alpha.json", r#"{"base_uri":"x"}"#),
        ("schemes/beta.json", "[1]"),
        ("schemes/gamma.json", "{"),
        ("schemes/has:colon.json", r#"{"title":"T"}"#),
    ]);
    let registry = ConceptRegistry::load(dir.path());
    assert!(registry.schemes.is_empty());
    let mut found = codes(&registry);
    found.sort();
    assert_eq!(
        found,
        [
            "scheme_id_invalid",
            "scheme_invalid_json",
            "scheme_invalid_shape",
            "scheme_missing_title"
        ]
    );
}

#[test]
fn limits_skip_the_file_with_a_diagnostic() {
    let many = (0..=MAX_LABELS_PER_CONCEPT)
        .map(|i| format!(r#"{{"label":"l{i}"}}"#))
        .collect::<Vec<_>>()
        .join(",");
    let dir = vault(&[(
        "concepts/alpha.ndjson",
        &format!(r#"{{"id":"c1","labels":[{many}]}}"#),
    )]);
    let registry = ConceptRegistry::load(dir.path());
    assert!(registry.concepts.is_empty());
    assert!(
        registry.diagnostics[0]
            .message
            .contains("more than 64 labels")
    );
}

#[test]
fn the_content_hash_changes_with_any_declaration_and_not_without() {
    let a = vault(&[("schemes/alpha.json", r#"{"title":"A"}"#)]);
    let same = vault(&[("schemes/alpha.json", r#"{"title":"A"}"#)]);
    let other = vault(&[("schemes/alpha.json", r#"{"title":"B"}"#)]);
    let hash = |dir: &tempfile::TempDir| ConceptRegistry::load(dir.path()).content_hash;
    assert_eq!(hash(&a), hash(&same));
    assert_ne!(hash(&a), hash(&other));
}

#[test]
fn redirects_to_unknown_concepts_or_that_close_a_cycle_are_dropped_with_a_diagnostic() {
    let dir = vault(&[(
        "concepts/alpha.ndjson",
        concat!(
            r#"{"id":"a","redirects":[{"to":"b","kind":"merged_into"},{"to":"zzz","kind":"replaced_by"}]}"#,
            "\n",
            r#"{"id":"b","redirects":[{"to":"c","kind":"split_into"}]}"#,
            "\n",
            r#"{"id":"c","redirects":[{"to":"a","kind":"merged_into"}]}"#,
            "\n"
        ),
    )]);
    let registry = ConceptRegistry::load(dir.path());
    let redirects = |id: &str| {
        registry
            .concepts
            .iter()
            .find(|c| c.id == id)
            .unwrap()
            .redirects
            .iter()
            .map(|r| r.to.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(redirects("a"), ["b"]);
    assert_eq!(redirects("b"), ["c"]);
    assert!(redirects("c").is_empty());
    assert_eq!(codes(&registry), ["redirect_unusable", "redirect_unusable"]);
}

#[test]
fn packs_load_in_folder_order_with_the_same_formats_and_the_vault_shadows_a_clash() {
    let vault_dir = vault(&[
        ("schemes/shared.json", r#"{"title":"Vault"}"#),
        ("concepts/shared.ndjson", "{\"id\":\"v\"}\n"),
    ]);
    let packs = tempfile::tempdir().unwrap();
    let write = |pack: &str, path: &str, text: &str| {
        let full = packs.path().join(pack).join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    };
    write("b-pack", "schemes/own.json", r#"{"title":"Own B"}"#);
    write("a-pack", "schemes/own.json", r#"{"title":"Own A"}"#);
    write("a-pack", "concepts/own.ndjson", "{\"id\":\"x\"}\n");
    write("a-pack", "schemes/shared.json", r#"{"title":"Pack"}"#);
    write("a-pack", "concepts/shared.ndjson", "{\"id\":\"p\"}\n");
    write(".hidden", "schemes/h.json", r#"{"title":"H"}"#);
    let mut registry = ConceptRegistry::load(vault_dir.path());
    let before = registry.content_hash.clone();
    registry.add_packs(packs.path());
    assert_ne!(registry.content_hash, before);
    // a-pack comes first, so it keeps `own`; b-pack's clash is reported and dropped.
    assert_eq!(registry.schemes["own"].title, "Own A");
    assert!(registry.schemes["own"].from_pack);
    assert_eq!(registry.schemes["own"].pack_id.as_deref(), Some("a-pack"));
    assert_eq!(registry.schemes["shared"].title, "Vault");
    assert!(!registry.schemes["shared"].from_pack);
    let ids: Vec<_> = registry.concepts.iter().map(|c| c.entity_id()).collect();
    assert_eq!(ids, ["concept:shared:v", "concept:own:x"]);
    assert!(registry.concepts[1].from_pack && !registry.concepts[0].from_pack);
    let found = codes(&registry);
    assert_eq!(
        found
            .iter()
            .filter(|c| **c == "pack_scheme_shadowed")
            .count(),
        2,
        "{:?}",
        registry.diagnostics
    );
    assert!(found.contains(&"pack_id_invalid"));
}

#[test]
fn a_missing_vocab_folder_is_no_packs_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = ConceptRegistry::load(dir.path());
    let before = registry.content_hash.clone();
    registry.add_packs(&dir.path().join("vocab"));
    assert_eq!(registry.content_hash, before);
    assert!(registry.diagnostics.is_empty());
}

#[test]
fn a_bad_concepts_file_in_a_pack_skips_that_file_only_and_names_the_pack() {
    let packs = tempfile::tempdir().unwrap();
    let full = packs.path().join("pk/concepts");
    fs::create_dir_all(&full).unwrap();
    fs::write(full.join("bad.ndjson"), "not json\n").unwrap();
    fs::write(full.join("good.ndjson"), "{\"id\":\"g\"}\n").unwrap();
    let mut registry = ConceptRegistry::default();
    registry.add_packs(packs.path());
    assert_eq!(registry.concepts.len(), 1);
    assert_eq!(registry.diagnostics.len(), 1);
    assert_eq!(registry.diagnostics[0].path, "vocab/pk/concepts/bad.ndjson");
}

#[test]
fn a_suggested_id_is_the_name_in_lower_case_with_hyphens() {
    for (name, id) in [
        ("Free Will", "free-will"),
        ("  C++ / notes!  ", "c-notes"),
        ("Area 51", "area-51"),
        ("\u{c9}ternit\u{e9}", "\u{e9}ternit\u{e9}"),
        ("E\u{301}ternite\u{301}", "\u{e9}ternit\u{e9}"),
        (
            "\u{939}\u{93f}\u{928}\u{94d}\u{926}\u{940}",
            "\u{939}\u{93f}\u{928}\u{94d}\u{926}\u{940}",
        ),
        ("!!!", ""),
    ] {
        assert_eq!(suggested_id(name), id, "{name:?}");
    }
    // Long names are cut to 64 characters, never ending in a hyphen.
    assert_eq!(
        suggested_id(&format!("{} b", "a".repeat(63))),
        "a".repeat(63)
    );
}
