//! Predicate shape rules over stored edges: `asymmetric`, `irreflexive`, `disjoint_with` and
//! `cycle_policy` (roadmap sections 6, 7 and 11; docs/adr/A005). Every finding is a
//! non-blocking diagnostic on the edge's own property.

use super::*;
use crate::metadata::DiagnosticSeverity;

/// Syncs a vault of `(path, text)` notes under `predicates` and returns, per note, the
/// `(property key, diagnostic code, severity)` triples the query surfaces.
fn diagnostics(
    predicates: &str,
    notes: &[(&str, &str)],
) -> Vec<(String, String, Option<DiagnosticSeverity>)> {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app")).unwrap();
    fs::write(dir.path().join(".notes-app/predicates.json"), predicates).unwrap();
    for (path, text) in notes {
        fs::write(dir.path().join(path), text).unwrap();
    }
    let vault = Vault::open(dir.path()).unwrap();
    let index_dir = tempfile::tempdir().unwrap();
    let (mut index, _) = Index::open(&index_dir.path().join("v.sqlite")).unwrap();
    index.sync(&vault).unwrap();
    let reader = index.reader().unwrap();
    let page = reader
        .query(
            &vault,
            &QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: Vec::new(),
                cursor: None,
                page_size: 50,
                today: "2026-12-07".into(),
                note: None,
            },
        )
        .unwrap();
    let mut found = Vec::new();
    for row in &page.rows {
        for property in &row.properties {
            for diagnostic in &property.diagnostics {
                found.push((
                    format!("{}:{}", row.note, property.key),
                    diagnostic.code.clone(),
                    diagnostic.severity,
                ));
            }
        }
    }
    found.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    found
}

fn has(found: &[(String, String, Option<DiagnosticSeverity>)], key: &str, code: &str) -> bool {
    found.iter().any(|(k, c, _)| k == key && c == code)
}

#[test]
fn an_irreflexive_predicate_flags_a_note_that_relates_to_itself() {
    let found = diagnostics(
        r#"{"rel_a":{"irreflexive":true}}"#,
        &[
            ("A.md", "---\nrel_a: \"[[A]]\"\n---\n"),
            ("B.md", "---\nrel_a: \"[[A]]\"\n---\n"),
        ],
    );
    assert!(
        has(&found, "A.md:rel_a", "relation_irreflexive"),
        "{found:?}"
    );
    assert!(
        !has(&found, "B.md:rel_a", "relation_irreflexive"),
        "{found:?}"
    );
}

#[test]
fn an_asymmetric_predicate_flags_both_directions_of_a_pair() {
    let found = diagnostics(
        r#"{"rel_a":{"asymmetric":true}}"#,
        &[
            ("A.md", "---\nrel_a: \"[[B]]\"\n---\n"),
            ("B.md", "---\nrel_a: \"[[A]]\"\n---\n"),
            ("C.md", "---\nrel_a: \"[[A]]\"\n---\n"),
        ],
    );
    assert!(
        has(&found, "A.md:rel_a", "relation_asymmetric"),
        "{found:?}"
    );
    assert!(
        has(&found, "B.md:rel_a", "relation_asymmetric"),
        "{found:?}"
    );
    assert!(
        !has(&found, "C.md:rel_a", "relation_asymmetric"),
        "{found:?}"
    );
}

#[test]
fn disjoint_predicates_flag_the_same_pair_in_the_same_direction_once_per_edge() {
    // Declared from one side only, and the other side is checked too.
    let found = diagnostics(
        r#"{"rel_a":{"disjoint_with":["rel_b"]},"rel_b":{}}"#,
        &[
            ("A.md", "---\nrel_a: \"[[B]]\"\nrel_b: \"[[B]]\"\n---\n"),
            ("B.md", "---\nrel_a: \"[[A]]\"\nrel_b: \"[[C]]\"\n---\n"),
            ("C.md", "---\n---\n"),
        ],
    );
    assert!(has(&found, "A.md:rel_a", "relation_disjoint"), "{found:?}");
    assert!(has(&found, "A.md:rel_b", "relation_disjoint"), "{found:?}");
    assert!(!has(&found, "B.md:rel_a", "relation_disjoint"), "{found:?}");
    assert!(!has(&found, "B.md:rel_b", "relation_disjoint"), "{found:?}");
    assert_eq!(
        found
            .iter()
            .filter(|(_, code, _)| code == "relation_disjoint")
            .count(),
        2,
        "a pair declared from both sides is still reported once per edge"
    );
    let both = diagnostics(
        r#"{"rel_a":{"disjoint_with":"rel_b"},"rel_b":{"disjoint_with":["rel_a"]}}"#,
        &[
            ("A.md", "---\nrel_a: \"[[B]]\"\nrel_b: \"[[B]]\"\n---\n"),
            ("B.md", "B\n"),
        ],
    );
    assert_eq!(
        both.iter()
            .filter(|(_, code, _)| code == "relation_disjoint")
            .count(),
        2,
        "{both:?}"
    );
}

#[test]
fn a_cycle_warns_by_default_errors_on_request_and_is_silent_when_ignored() {
    let notes = [
        ("A.md", "---\nrel_a: \"[[B]]\"\n---\n"),
        ("B.md", "---\nrel_a: \"[[A]]\"\n---\n"),
    ];
    let severity_of = |predicates: &str| {
        diagnostics(predicates, &notes)
            .into_iter()
            .find(|(key, code, _)| key == "A.md:rel_a" && code == "relation_cycle")
            .map(|(_, _, severity)| severity)
    };
    assert_eq!(
        severity_of(r#"{"rel_a":{}}"#),
        Some(Some(DiagnosticSeverity::Warning)),
        "the shipped default is warn"
    );
    assert_eq!(
        severity_of(r#"{"rel_a":{"cycle_policy":"error"}}"#),
        Some(Some(DiagnosticSeverity::Error))
    );
    assert_eq!(
        severity_of(r#"{"rel_a":{"acyclic":true}}"#),
        Some(Some(DiagnosticSeverity::Error)),
        "acyclic is the legacy spelling of cycle_policy error"
    );
    assert_eq!(
        severity_of(r#"{"rel_a":{"acyclic":true,"cycle_policy":"warn"}}"#),
        Some(Some(DiagnosticSeverity::Warning)),
        "an explicit cycle_policy wins over acyclic"
    );
    assert_eq!(severity_of(r#"{"rel_a":{"cycle_policy":"ignore"}}"#), None);
    assert_eq!(
        severity_of(r#"{"rel_a":{"symmetric":true}}"#),
        None,
        "a symmetric predicate is a cycle by definition"
    );
}

#[test]
fn bad_declarations_are_reported_and_never_stop_indexing() {
    let found = diagnostics(
        r#"{"rel_a":{"cycle_policy":"sometimes","disjoint_with":["rel_a",""],"symmetric":true,"asymmetric":true}}"#,
        &[("A.md", "---\nrel_a: \"[[B]]\"\n---\n"), ("B.md", "B\n")],
    );
    for code in [
        "predicate_invalid_cycle_policy",
        "predicate_invalid_inference_rule",
        "predicate_contradictory_declaration",
    ] {
        assert!(has(&found, "A.md:rel_a", code), "{code}: {found:?}");
    }
}
