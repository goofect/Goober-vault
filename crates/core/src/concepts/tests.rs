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
