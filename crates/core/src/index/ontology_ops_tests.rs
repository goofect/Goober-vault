//! The read-only ontology queries extensions get (roadmap section 8, W4; docs/adr/A012): declared schemes and a bounded walk along one predicate.

use super::*;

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

const PREDICATES: (&str, &str) = (
    "predicates.json",
    r#"{"part":{"inverse":"has_part","transitive":true,"max_depth":3}}"#,
);
const CHAIN: [(&str, &str); 4] = [
    ("A.md", "---\npart: \"[[B]]\"\n---\n"),
    ("B.md", "---\npart: \"[[C]]\"\n---\n"),
    ("C.md", "---\npart: \"[[D]]\"\n---\n"),
    ("D.md", "D\n"),
];

fn paths(t: &Traversal) -> Vec<(&str, u8)> {
    t.nodes.iter().map(|n| (n.path.as_str(), n.depth)).collect()
}

#[test]
fn schemes_are_listed_with_their_concept_counts() {
    let (_d, _i, index) = synced(
        &[("A.md", "A\n")],
        &[
            ("schemes/alpha.json", r#"{"title":"Alpha scheme"}"#),
            (
                "concepts/alpha.ndjson",
                "{\"id\":\"k1\",\"labels\":[{\"label\":\"One\"}]}\n{\"id\":\"k2\",\"labels\":[{\"label\":\"Two\"}]}\n",
            ),
            ("schemes/empty.json", r#"{"title":"Empty"}"#),
        ],
    );
    let schemes = index.reader().unwrap().ontology_schemes().unwrap();
    let listed: Vec<_> = schemes
        .iter()
        .map(|s| (s.scheme_id.as_str(), s.title.as_str(), s.concepts))
        .collect();
    assert_eq!(
        listed,
        [("alpha", "Alpha scheme", 2), ("empty", "Empty", 0)]
    );
}

#[test]
fn a_walk_follows_a_predicate_outward_and_stops_at_max_depth() {
    let (_d, _i, index) = synced(&CHAIN, &[PREDICATES]);
    let reader = index.reader().unwrap();
    let walk = reader
        .traverse("A.md", "part", TraverseDirection::Outgoing, 2, 100, false)
        .unwrap();
    assert_eq!(paths(&walk), [("A.md", 0), ("B.md", 1), ("C.md", 2)]);
    assert!(!walk.truncated);
    assert!(walk.edges.iter().all(|e| e.origins == ["stored"]));
}

#[test]
fn a_walk_can_run_against_the_direction_of_the_edges() {
    let (_d, _i, index) = synced(&CHAIN, &[PREDICATES]);
    let walk = index
        .reader()
        .unwrap()
        .traverse("D.md", "part", TraverseDirection::Incoming, 3, 100, false)
        .unwrap();
    assert_eq!(
        paths(&walk),
        [("D.md", 0), ("C.md", 1), ("B.md", 2), ("A.md", 3)]
    );
    let first = walk.edges.iter().find(|e| e.target == "D.md").unwrap();
    assert_eq!(first.source, "C.md");
}

#[test]
fn inferred_edges_are_walked_only_when_asked_for() {
    let (_d, _i, index) = synced(&CHAIN[..3], &[PREDICATES]);
    let reader = index.reader().unwrap();
    let stored = reader
        .traverse("A.md", "part", TraverseDirection::Outgoing, 1, 100, false)
        .unwrap();
    assert_eq!(paths(&stored), [("A.md", 0), ("B.md", 1)]);
    let both = reader
        .traverse("A.md", "part", TraverseDirection::Outgoing, 1, 100, true)
        .unwrap();
    assert_eq!(paths(&both), [("A.md", 0), ("B.md", 1), ("C.md", 1)]);
    let inferred = both
        .edges
        .iter()
        .find(|e| e.target == "C.md" && e.source == "A.md")
        .unwrap();
    assert_eq!(inferred.origins, ["inferred"]);
}

#[test]
fn a_walk_that_hits_the_note_limit_says_so_and_keeps_what_it_found() {
    let (_d, _i, index) = synced(&CHAIN, &[PREDICATES]);
    let walk = index
        .reader()
        .unwrap()
        .traverse("A.md", "part", TraverseDirection::Outgoing, 3, 2, false)
        .unwrap();
    assert_eq!(walk.nodes.len(), 2);
    assert!(walk.truncated);
}

#[test]
fn an_undeclared_predicate_walks_nowhere() {
    let (_d, _i, index) = synced(&CHAIN, &[PREDICATES]);
    let walk = index
        .reader()
        .unwrap()
        .traverse("A.md", "missing", TraverseDirection::Outgoing, 3, 10, true)
        .unwrap();
    assert_eq!(paths(&walk), [("A.md", 0)]);
    assert!(walk.edges.is_empty() && !walk.truncated);
}

#[test]
fn export_edges_lists_stored_edges_and_inferred_ones_only_on_request() {
    let (_d, _i, index) = synced(&CHAIN[..3], &[PREDICATES]);
    let reader = index.reader().unwrap();
    let stored: Vec<_> = reader
        .export_edges(false)
        .unwrap()
        .into_iter()
        .map(|e| (e.predicate, e.source, e.target, e.origins))
        .collect();
    let stored_edge = |s: &str, t: &str| {
        (
            "part".into(),
            s.into(),
            t.into(),
            vec!["stored".to_string()],
        )
    };
    assert_eq!(
        stored,
        [stored_edge("A.md", "B.md"), stored_edge("B.md", "C.md")]
    );

    let all = reader.export_edges(true).unwrap();
    let inferred = all
        .iter()
        .find(|e| e.source == "A.md" && e.target == "C.md")
        .unwrap();
    assert_eq!(inferred.origins, ["inferred"]);
    // The declared inverse `has_part` is inferred once for each of the two stored edges.
    assert_eq!(
        all.iter().filter(|e| e.predicate == "has_part").count(),
        2,
        "{all:?}"
    );
    assert_eq!(all.len(), 5);
}

#[test]
fn the_skos_lint_reports_disjoint_label_and_preferred_label_findings() {
    let concepts = concat!(
        r#"{"id":"k1","labels":[{"label":"Field"},{"label":"Field","kind":"alt"},{"label":"Corps","lang":"fr"},{"label":"Champ","lang":"fr"}]}"#,
        "\n",
        r#"{"id":"k2","labels":[{"label":"Ring"},{"label":"Rings","kind":"alt"}]}"#,
        "\n"
    );
    let (_d, _i, index) = synced(
        &[("A.md", "A\n")],
        &[
            ("schemes/alpha.json", r#"{"title":"Alpha"}"#),
            ("concepts/alpha.ndjson", concepts),
        ],
    );
    let findings = index.reader().unwrap().skos_label_findings().unwrap();
    let codes: Vec<_> = findings
        .iter()
        .map(|f| (f.code, f.entity_id.as_str()))
        .collect();
    assert_eq!(
        codes,
        [("S13", "concept:alpha:k1"), ("S14", "concept:alpha:k1")]
    );
}
