//! `[[` completion offers declared concepts beside notes (roadmap sections 1, 6 and 10;
//! docs/adr/A007): homonym labels from one or more schemes, alt labels, and vocabulary packs.

use super::*;

const ALPHA: &str = concat!(
    r#"{"id":"k1","labels":[{"label":"Field","scope_note":"algebra"},{"label":"Corps","lang":"fr","kind":"alt"},{"label":"Secret","kind":"hidden"}]}"#,
    "\n",
    r#"{"id":"k2","status":"deprecated","labels":[{"label":"Field old"}]}"#,
    "\n",
    r#"{"id":"k3","labels":[{"label":"Ring"}]}"#,
    "\n"
);
const BETA: &str = concat!(
    r#"{"id":"p1","labels":[{"label":"Field","scope_note":"physics"}]}"#,
    "\n"
);

fn write(root: &std::path::Path, path: &str, text: &str) {
    let full = root.join(path);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(full, text).unwrap();
}

fn synced(
    notes: &[(&str, &str)],
    declared: &[(&str, &str)],
) -> (tempfile::TempDir, tempfile::TempDir, Index) {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in notes {
        write(dir.path(), path, text);
    }
    for (path, text) in declared {
        write(&dir.path().join(".notes-app"), path, text);
    }
    let index_dir = tempfile::tempdir().unwrap();
    let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    (dir, index_dir, index)
}

fn declared() -> Vec<(&'static str, &'static str)> {
    vec![
        ("schemes/alpha.json", r#"{"title":"Algebra"}"#),
        ("concepts/alpha.ndjson", ALPHA),
        ("schemes/beta.json", r#"{"title":"Physics"}"#),
        ("concepts/beta.ndjson", BETA),
    ]
}

#[test]
fn homonym_concepts_from_two_schemes_are_both_offered_with_their_own_scheme_and_scope() {
    let (_dir, _index_dir, index) = synced(&[("Fieldwork.md", "Body\n")], &declared());
    let found = index.reader().unwrap().suggest_links("field", 10).unwrap();
    let concepts: Vec<_> = found
        .iter()
        .filter_map(|s| {
            s.concept
                .as_deref()
                .map(|target| (target, s.title.as_str(), s.label.as_deref()))
        })
        .collect();
    assert_eq!(
        concepts,
        [
            ("alpha:k1", "Field", Some("Algebra: algebra")),
            ("beta:p1", "Field", Some("Physics: physics")),
        ],
        "{found:?}"
    );
    // The note whose name starts with the query sorts after the exact shorter names.
    assert_eq!(found.last().unwrap().path, "Fieldwork.md");
    assert!(
        found
            .iter()
            .filter(|s| s.concept.is_none())
            .all(|s| s.path.ends_with(".md"))
    );
    assert!(
        found
            .iter()
            .all(|s| s.concept.is_none() == !s.path.is_empty())
    );
}

#[test]
fn an_alt_label_matches_and_shows_as_the_alias_of_the_preferred_label() {
    let (_dir, _index_dir, index) = synced(&[], &declared());
    let found = index.reader().unwrap().suggest_links("corps", 10).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].concept.as_deref(), Some("alpha:k1"));
    assert_eq!(found[0].title, "Field");
    assert_eq!(found[0].alias.as_deref(), Some("Corps"));
}

#[test]
fn deprecated_concepts_are_not_offered_and_a_concept_appears_once() {
    let (_dir, _index_dir, index) = synced(&[], &declared());
    let reader = index.reader().unwrap();
    assert!(reader.suggest_links("field old", 10).unwrap().is_empty());
    // "e" matches several labels of k1 (Field, Secret hidden); k1 is still one suggestion.
    let found = reader.suggest_links("e", 20).unwrap();
    assert_eq!(
        found
            .iter()
            .filter(|s| s.concept.as_deref() == Some("alpha:k1"))
            .count(),
        1
    );
}

#[test]
fn a_link_field_with_a_declared_range_offers_notes_only() {
    let (_dir, _index_dir, index) =
        synced(&[("Fieldwork.md", "---\nowner: x\n---\n")], &declared());
    let found = index
        .reader()
        .unwrap()
        .suggest_links_in_range(
            "Fieldwork.md",
            "owner",
            "field",
            10,
            &["no_such_schema".into()],
        )
        .unwrap();
    assert!(found.iter().all(|s| s.concept.is_none()), "{found:?}");
}

#[test]
fn the_limit_covers_notes_and_concepts_together() {
    let (_dir, _index_dir, index) =
        synced(&[("Field a.md", "x\n"), ("Field b.md", "x\n")], &declared());
    let found = index.reader().unwrap().suggest_links("field", 3).unwrap();
    assert_eq!(found.len(), 3);
}

#[test]
fn pack_concepts_are_offered_too_and_a_vault_without_declarations_is_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "Entry.md", "Body\n");
    let packs = tempfile::tempdir().unwrap();
    write(
        packs.path(),
        "pk/schemes/gamma.json",
        r#"{"title":"Gamma"}"#,
    );
    write(
        packs.path(),
        "pk/concepts/gamma.ndjson",
        "{\"id\":\"g1\",\"labels\":[{\"label\":\"Entry term\"}]}\n",
    );
    let index_dir = tempfile::tempdir().unwrap();
    let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let plain = index.reader().unwrap().suggest_links("entry", 10).unwrap();
    assert_eq!(plain.len(), 1);
    assert!(plain[0].concept.is_none());

    index.set_vocab_dir(Some(packs.path().to_path_buf()));
    index.sync(&Vault::open(dir.path()).unwrap()).unwrap();
    let found = index.reader().unwrap().suggest_links("entry", 10).unwrap();
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(found[1].concept.as_deref(), Some("gamma:g1"));
}
