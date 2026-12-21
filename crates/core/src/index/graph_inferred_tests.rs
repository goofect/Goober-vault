//! A graph view draws the edges the declared rules imply beside the stored ones (roadmap
//! section 6, tier 5), tagged with the origin `inferred`.

use super::*;

fn edges_of(view: &str, notes: &[(&str, &str)]) -> Vec<(String, String, String, Vec<String>)> {
    edges_focused(view, notes, None)
}

fn edges_focused(
    view: &str,
    notes: &[(&str, &str)],
    focused_note: Option<&str>,
) -> Vec<(String, String, String, Vec<String>)> {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::write(
        dir.path().join(".notes-app/predicates.json"),
        r#"{"part":{"transitive":true,"max_depth":3},"peer":{"symmetric":true}}"#,
    )
    .unwrap();
    fs::write(dir.path().join(".notes-app/views/v.json"), view).unwrap();
    for (path, text) in notes {
        let full = dir.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    }
    let vault = Vault::open(dir.path()).unwrap();
    let index_dir = tempfile::tempdir().unwrap();
    let (mut index, _) = Index::open(&index_dir.path().join("v.sqlite")).unwrap();
    index.sync(&vault).unwrap();
    let result = index
        .reader()
        .unwrap()
        .run_saved_view(
            &vault,
            &crate::views::SavedViewRequest {
                id: "v".into(),
                focused_note: focused_note.map(str::to_string),
                cursor: None,
                page_size: 10,
                today: "2026-12-14".into(),
                view: None,
                overrides: None,
            },
        )
        .unwrap();
    let mut edges = result
        .edges
        .into_iter()
        .map(|e| (e.predicate, e.source, e.target, e.origins))
        .collect::<Vec<_>>();
    edges.sort();
    edges
}

const CHAIN: [(&str, &str); 3] = [
    ("A.md", "---\npart: \"[[B]]\"\n---\n"),
    ("B.md", "---\npart: \"[[C]]\"\n---\n"),
    ("C.md", "C\n"),
];

fn edge(p: &str, s: &str, t: &str, origin: &str) -> (String, String, String, Vec<String>) {
    (p.into(), s.into(), t.into(), vec![origin.into()])
}

#[test]
fn a_graph_view_adds_inferred_edges_and_never_repeats_a_stored_one() {
    let edges = edges_of(
        r#"{"id":"v","name":"V","kind":"graph","source":"notes","edge_predicates":["part"]}"#,
        &CHAIN,
    );
    assert_eq!(
        edges,
        [
            edge("part", "A.md", "B.md", "authored"),
            edge("part", "A.md", "C.md", "inferred"),
            edge("part", "B.md", "C.md", "authored"),
        ]
    );
}

#[test]
fn the_edge_predicate_filter_and_the_row_filter_apply_to_inferred_edges_too() {
    let other = edges_of(
        r#"{"id":"v","name":"V","kind":"graph","source":"notes","edge_predicates":["peer"]}"#,
        &CHAIN,
    );
    assert!(other.is_empty(), "{other:?}");
    let grouped = [
        ("G/A.md", "---\npart: \"[[B]]\"\n---\n"),
        ("G/B.md", "---\npart: \"[[C]]\"\n---\n"),
        ("C.md", "C\n"),
    ];
    let narrowed = edges_of(
        r#"{"id":"v","name":"V","kind":"graph","source":{"folder":"G"},"edge_predicates":["part"]}"#,
        &grouped,
    );
    assert_eq!(narrowed, [edge("part", "G/A.md", "G/B.md", "authored")]);
}

#[test]
fn only_a_graph_view_gets_inferred_edges() {
    let tree = edges_focused(
        r#"{"id":"v","name":"V","kind":"tree","source":"notes","tree":{"predicate":"part","dir":"outgoing"}}"#,
        &CHAIN,
        Some("A.md"),
    );
    assert!(!tree.is_empty());
    assert!(
        tree.iter().all(|(_, _, _, o)| o != &["inferred"]),
        "{tree:?}"
    );
}

#[test]
fn a_lens_can_turn_inferred_edges_off() {
    let off = edges_of(
        r#"{"id":"v","name":"V","kind":"graph","source":"notes","edge_predicates":["part"],"lens":{"include_inferred":false}}"#,
        &CHAIN,
    );
    assert_eq!(
        off,
        [
            edge("part", "A.md", "B.md", "authored"),
            edge("part", "B.md", "C.md", "authored"),
        ]
    );
    let on = edges_of(
        r#"{"id":"v","name":"V","kind":"graph","source":"notes","edge_predicates":["part"],"lens":{"include_inferred":true}}"#,
        &CHAIN,
    );
    assert_eq!(on.len(), 3);
}

#[test]
fn a_lens_key_that_is_not_built_is_rejected_instead_of_ignored() {
    let parsed = serde_json::from_str::<crate::views::SavedViewSpec>(
        r#"{"id":"v","name":"V","kind":"graph","source":"notes","lens":{"as_of":"2026-01-01"}}"#,
    );
    assert!(parsed.is_err());
}
