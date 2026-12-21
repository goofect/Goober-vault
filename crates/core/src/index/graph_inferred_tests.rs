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
    edges_declared(
        view,
        notes,
        focused_note,
        r#"{"part":{"transitive":true,"max_depth":3},"peer":{"symmetric":true}}"#,
    )
}

fn edges_declared(
    view: &str,
    notes: &[(&str, &str)],
    focused_note: Option<&str>,
    predicates: &str,
) -> Vec<(String, String, String, Vec<String>)> {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/views")).unwrap();
    fs::write(dir.path().join(".notes-app/predicates.json"), predicates).unwrap();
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

const QUALIFIED: [(&str, &str); 3] = [
    ("A.md", "- part:: [[B]]\n  - conditions:: wet\n"),
    ("B.md", "- part:: [[C]]\n  - conditions:: dry\n"),
    ("C.md", "C\n"),
];
const QUALIFIED_PREDICATES: &str =
    r#"{"part":{"transitive":true,"max_depth":3,"propagate_qualifiers":["conditions"]}}"#;

fn lensed(lens: &str) -> Vec<(String, String, String, Vec<String>)> {
    edges_declared(
        &format!(
            r#"{{"id":"v","name":"V","kind":"graph","source":"notes","edge_predicates":["part"],"lens":{lens}}}"#
        ),
        &QUALIFIED,
        None,
        QUALIFIED_PREDICATES,
    )
}

#[test]
fn max_inference_hops_cuts_inferred_edges_deeper_than_it_but_not_stored_ones() {
    let one = lensed(r#"{"max_inference_hops":1}"#);
    assert_eq!(
        one,
        [
            edge("part", "A.md", "B.md", "authored"),
            edge("part", "B.md", "C.md", "authored"),
        ]
    );
    let two = lensed(r#"{"max_inference_hops":2}"#);
    assert_eq!(two.len(), 3);
}

#[test]
fn a_qualifier_filter_keeps_stored_and_inferred_edges_that_carry_the_qualifier() {
    let wet = lensed(r#"{"qualifier_filter":[{"key":"conditions","equals":"wet"}]}"#);
    assert_eq!(
        wet,
        [
            edge("part", "A.md", "B.md", "authored"),
            edge("part", "A.md", "C.md", "inferred"),
        ]
    );
    let dry = lensed(r#"{"qualifier_filter":[{"key":"conditions","equals":"dry"}]}"#);
    assert_eq!(
        dry,
        [
            edge("part", "A.md", "C.md", "inferred"),
            edge("part", "B.md", "C.md", "authored"),
        ]
    );
    let present = lensed(r#"{"qualifier_filter":[{"key":"conditions"}]}"#);
    assert_eq!(present.len(), 3);
    let none = lensed(r#"{"qualifier_filter":[{"key":"conditions","equals":"damp"}]}"#);
    assert!(none.is_empty(), "{none:?}");
    let both = lensed(
        r#"{"qualifier_filter":[{"key":"conditions","equals":"wet"},{"key":"conditions","equals":"dry"}]}"#,
    );
    assert_eq!(both, [edge("part", "A.md", "C.md", "inferred")]);
}

#[test]
fn a_lens_with_out_of_range_values_is_invalid() {
    for lens in [
        r#"{"max_inference_hops":0}"#,
        r#"{"max_inference_hops":33}"#,
        r#"{"qualifier_filter":[{"key":" "}]}"#,
    ] {
        let spec: crate::views::SavedViewSpec = serde_json::from_str(&format!(
            r#"{{"id":"v","name":"V","kind":"graph","source":"notes","lens":{lens}}}"#
        ))
        .unwrap();
        assert!(spec.validate().is_err(), "{lens}");
    }
}
