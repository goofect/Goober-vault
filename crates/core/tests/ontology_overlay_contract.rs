//! Executable checks for the ontology overlay tables in `docs/contracts/schema.sql`
//! (REQ-ONT-17 to REQ-ONT-20), plus the scaffold for the
//! `cache_inferred_edges` versus oracle differential test (REQ-ONT-26).
//!
//! Catalog-origin qualifiers stay behind the Dual-Authority Gate, so nothing here
//! writes them. Inference itself is not built yet: the oracle below is a small Rust
//! reference closure the real engine will be compared against.

use rusqlite::{Connection, params};
use std::collections::BTreeSet;

const SCHEMA: &str = include_str!("../../../docs/contracts/schema.sql");

fn db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    conn
}

fn count(c: &Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn file(c: &Connection, id: &str, path: &str) {
    c.execute(
        "INSERT INTO files(file_id, path, title, content_hash, revision, line_ending) VALUES (?1, ?2, ?1, 'h', 1, 'lf')",
        params![id, path],
    )
    .unwrap();
}

fn entity(c: &Connection, id: &str, kind: &str) -> rusqlite::Result<usize> {
    c.execute(
        "INSERT INTO entities(entity_id, entity_kind) VALUES (?1, ?2)",
        params![id, kind],
    )
}

#[test]
fn entities_check_kind_and_status_and_cascade_with_their_file() {
    let c = db();
    assert!(entity(&c, "e1", "bogus").is_err());
    assert!(
        c.execute(
            "INSERT INTO entities(entity_id, entity_kind, status) VALUES ('e1','concept','gone')",
            []
        )
        .is_err()
    );
    file(&c, "fa", "a.md");
    c.execute(
        "INSERT INTO entities(entity_id, entity_kind, file_id) VALUES ('n1','note','fa')",
        [],
    )
    .unwrap();
    entity(&c, "n2", "concept").unwrap();
    c.execute(
        "INSERT INTO entity_redirects(old_entity_id, new_entity_id, kind) VALUES ('n1','n2','merged_into')",
        [],
    )
    .unwrap();
    c.execute("DELETE FROM files WHERE file_id = 'fa'", [])
        .unwrap();
    assert_eq!(count(&c, "SELECT COUNT(*) FROM entities"), 1);
    assert_eq!(count(&c, "SELECT COUNT(*) FROM entity_redirects"), 0);
}

#[test]
fn redirect_updates_are_cycle_guarded_and_kind_is_checked() {
    let app = Connection::open_in_memory().unwrap();
    app.execute_batch(notes_core::index::live_index_schema())
        .unwrap();
    app.pragma_update(None, "foreign_keys", "ON").unwrap();
    for c in [db(), app] {
        redirects_are_guarded(&c);
    }
}

fn redirects_are_guarded(c: &Connection) {
    for id in ["e1", "e2", "e3"] {
        entity(c, id, "concept").unwrap();
    }
    let ins = |a: &str, b: &str, k: &str| {
        c.execute(
            "INSERT INTO entity_redirects(old_entity_id, new_entity_id, kind) VALUES (?1,?2,?3)",
            params![a, b, k],
        )
    };
    assert!(ins("e1", "e2", "bogus").is_err());
    ins("e1", "e2", "merged_into").unwrap();
    ins("e2", "e3", "split_into").unwrap();
    // Rewriting an existing row so that it closes a loop is refused too.
    ins("e3", "e1", "replaced_by").unwrap_err();
    ins("e3", "e3", "replaced_by").unwrap_err();
    let moved = c.execute(
        "UPDATE entity_redirects SET new_entity_id = 'e1' WHERE old_entity_id = 'e2'",
        [],
    );
    assert!(moved.is_err());
    // Deleting an entity removes redirects on both ends.
    c.execute("DELETE FROM entities WHERE entity_id = 'e2'", [])
        .unwrap();
    assert_eq!(count(c, "SELECT COUNT(*) FROM entity_redirects"), 0);
}

#[test]
fn schemes_and_labels_check_origin_and_kind_and_cascade() {
    let c = db();
    let scheme = |origin: &str| {
        c.execute(
            "INSERT INTO schemes(scheme_id, title, origin) VALUES (?1, 'T', ?2)",
            params![format!("s-{origin}"), origin],
        )
    };
    scheme("vault").unwrap();
    scheme("pack").unwrap();
    scheme("catalog").unwrap_err();
    entity(&c, "e1", "concept").unwrap();
    let label = |label: &str, lang: &str, kind: &str, origin: &str| {
        c.execute(
            "INSERT INTO concept_labels(entity_id, label, lang, kind, origin) VALUES ('e1',?1,?2,?3,?4)",
            params![label, lang, kind, origin],
        )
    };
    label("Alpha", "en", "pref", "frontmatter").unwrap();
    // Homonyms and multilingual labels coexist on one entity.
    label("Alpha", "fr", "alt", "pack").unwrap();
    label("Alpha", "", "notation", "scheme").unwrap();
    label("Alpha", "en", "bogus", "pack").unwrap_err();
    label("Alpha", "en", "pref", "bogus").unwrap_err();
    c.execute(
        "INSERT INTO concept_labels(entity_id, label, kind, origin) VALUES ('missing','x','pref','pack')",
        [],
    )
    .unwrap_err();
    let lang: String = c
        .query_row(
            "SELECT lang FROM concept_labels WHERE kind = 'notation'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(lang, "");
    c.execute("DELETE FROM entities WHERE entity_id = 'e1'", [])
        .unwrap();
    assert_eq!(count(&c, "SELECT COUNT(*) FROM concept_labels"), 0);
}

#[test]
fn completion_lookup_finds_homonyms_through_the_label_index() {
    let c = db();
    for id in ["e1", "e2"] {
        entity(&c, id, "concept").unwrap();
        c.execute(
            "INSERT INTO concept_labels(entity_id, label, kind, origin) VALUES (?1,'Item','pref','scheme')",
            params![id],
        )
        .unwrap();
    }
    assert_eq!(
        count(
            &c,
            "SELECT COUNT(DISTINCT entity_id) FROM concept_labels WHERE label = 'Item'"
        ),
        2
    );
    let plan: String = c
        .query_row(
            "EXPLAIN QUERY PLAN SELECT entity_id FROM concept_labels WHERE label = 'Item'",
            [],
            |r| r.get(3),
        )
        .unwrap();
    assert!(plan.contains("idx_concept_labels_lookup"), "{plan}");
}

#[test]
fn inferred_edges_check_depth_rule_kind_and_json() {
    let c = db();
    entity(&c, "e1", "concept").unwrap();
    entity(&c, "e2", "concept").unwrap();
    let ins = |depth: i64, kind: &str, qual: Option<&str>, deriv: &str| {
        c.execute(
            "INSERT INTO cache_inferred_edges(predicate, source_entity_id, target_entity_id, depth, rule_kind, rule_id, propagated_qual_json, derivation_json) VALUES ('p','e1','e2',?1,?2,?2||?1,?3,?4)",
            params![depth, kind, qual, deriv],
        )
    };
    ins(1, "inverse", None, "{}").unwrap();
    ins(0, "derived_rule", None, "{}").unwrap_err();
    ins(1, "chain", None, "{}").unwrap_err();
    ins(1, "bogus", None, "{}").unwrap_err();
    ins(2, "derived_rule", None, "not json").unwrap_err();
    ins(2, "derived_rule", Some("not json"), "{}").unwrap_err();
    ins(2, "derived_rule", Some("{\"k\":1}"), "{}").unwrap();
    // The same pair may be derived by different rules, once each.
    assert_eq!(count(&c, "SELECT COUNT(*) FROM cache_inferred_edges"), 2);
    c.execute("DELETE FROM entities WHERE entity_id = 'e2'", [])
        .unwrap();
    assert_eq!(count(&c, "SELECT COUNT(*) FROM cache_inferred_edges"), 0);
}

#[test]
fn inferred_edges_never_count_in_link_metrics() {
    let c = db();
    file(&c, "fa", "a.md");
    file(&c, "fb", "b.md");
    entity(&c, "ea", "note").unwrap();
    entity(&c, "eb", "note").unwrap();
    c.execute("INSERT INTO cache_inferred_edges(predicate, source_entity_id, target_entity_id, depth, rule_kind, derivation_json) VALUES ('p','ea','eb',1,'symmetric','{}')", []).unwrap();
    assert_eq!(
        count(
            &c,
            "SELECT in_edge_count + in_degree_distinct FROM note_link_metrics WHERE file_id = 'fb'"
        ),
        0
    );
}

#[test]
fn scope_schema_matches_follow_their_scope_and_one_schema_matches_a_scope_once() {
    let c = db();
    file(&c, "fa", "a.md");
    file(&c, "fb", "b.md");
    let m = |scope: &str, file: &str, schema: &str| {
        c.execute(
            "INSERT INTO scope_schema_matches(scope_id, file_id, schema_id, priority) VALUES (?1,?2,?3,1)",
            params![scope, file, schema],
        )
    };
    m("fa", "fa", "s1").unwrap();
    m("fa", "fa", "s2").unwrap();
    m("fa", "fa", "s1").unwrap_err();
    // The file must own the scope.
    m("fa", "fb", "s1").unwrap_err();
    m("nope", "fa", "s1").unwrap_err();
    c.execute("DELETE FROM files WHERE file_id = 'fa'", [])
        .unwrap();
    assert_eq!(count(&c, "SELECT COUNT(*) FROM scope_schema_matches"), 0);
}

#[test]
fn diagnostics_check_severity_and_cascade_but_may_be_file_less() {
    let c = db();
    file(&c, "fa", "a.md");
    let d = |file: Option<&str>, sev: &str| {
        c.execute(
            "INSERT INTO diagnostics(file_id, severity, code, message, source_tag) VALUES (?1,?2,'c','m','t')",
            params![file, sev],
        )
    };
    d(Some("fa"), "warning").unwrap();
    d(None, "info").unwrap();
    d(Some("fa"), "fatal").unwrap_err();
    d(Some("missing"), "error").unwrap_err();
    c.execute("DELETE FROM files WHERE file_id = 'fa'", [])
        .unwrap();
    assert_eq!(count(&c, "SELECT COUNT(*) FROM diagnostics"), 1);
}

#[test]
fn full_text_rows_carry_the_text_file_id() {
    let c = db();
    c.execute(
        "INSERT INTO note_fts(file_id, title, body, tags) VALUES ('fa','Alpha','body text','x')",
        [],
    )
    .unwrap();
    let id: String = c
        .query_row(
            "SELECT file_id FROM note_fts WHERE note_fts MATCH 'body'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(id, "fa");
}

// ---- Differential scaffold: cache_inferred_edges versus a Rust oracle -------------

type Triple = (String, String, String);

/// What the engine stores for one derived edge, without the trace.
type Derived = (String, String, String, String);

fn t(p: &str, s: &str, o: &str) -> Triple {
    (p.into(), s.into(), o.into())
}

/// Reference closure over stored triples: symmetric and transitive predicates, and inverse pairs.
/// It is deliberately naive. The real engine must agree with it on every fuzzed graph.
fn oracle(
    stored: &[Triple],
    symmetric: &[&str],
    transitive: &[&str],
    inverse: &[(&str, &str)],
) -> BTreeSet<Derived> {
    let base: BTreeSet<Triple> = stored.iter().cloned().collect();
    let mut out = BTreeSet::new();
    for (p, s, o) in &base {
        if symmetric.contains(&p.as_str()) && s != o && !base.contains(&t(p, o, s)) {
            out.insert((p.clone(), o.clone(), s.clone(), "symmetric".to_string()));
        }
        for (a, b) in inverse {
            let to = if p == a {
                b
            } else if p == b {
                a
            } else {
                continue;
            };
            if !base.contains(&t(to, o, s)) {
                out.insert((to.to_string(), o.clone(), s.clone(), "inverse".to_string()));
            }
        }
    }
    for pred in transitive {
        let mut reach: BTreeSet<(String, String)> = base
            .iter()
            .filter(|(p, _, _)| p == pred)
            .map(|(_, s, o)| (s.clone(), o.clone()))
            .collect();
        loop {
            let next: Vec<(String, String)> = reach
                .iter()
                .flat_map(|(a, b)| {
                    reach
                        .iter()
                        .filter(move |(c, _)| c == b)
                        .map(move |(_, d)| (a.clone(), d.clone()))
                })
                .filter(|(a, d)| a != d && !reach.contains(&(a.clone(), d.clone())))
                .collect();
            if next.is_empty() {
                break;
            }
            reach.extend(next);
        }
        for (a, d) in reach {
            if !base.contains(&t(pred, &a, &d)) {
                out.insert((pred.to_string(), a, d, "transitive".to_string()));
            }
        }
    }
    out
}

fn cache(c: &Connection) -> BTreeSet<Derived> {
    let mut stmt = c
        .prepare("SELECT predicate, source_entity_id, target_entity_id, rule_kind FROM cache_inferred_edges")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// The differential assertion the real engine's tests will call after it fills the cache.
fn assert_cache_matches_oracle(c: &Connection, expected: &BTreeSet<Derived>) {
    let actual = cache(c);
    let missing: Vec<_> = expected.difference(&actual).collect();
    let extra: Vec<_> = actual.difference(expected).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "cache differs from oracle: missing {missing:?}, extra {extra:?}"
    );
}

fn load(c: &Connection, rows: &BTreeSet<Derived>) {
    for (p, s, o, k) in rows {
        for e in [s, o] {
            let _ = entity(c, e, "concept");
        }
        c.execute(
            "INSERT INTO cache_inferred_edges(predicate, source_entity_id, target_entity_id, depth, rule_kind, derivation_json) VALUES (?1,?2,?3,1,?4,'{}')",
            params![p, s, o, k],
        )
        .unwrap();
    }
}

#[test]
fn the_oracle_derives_symmetric_inverse_and_transitive_edges_without_duplicating_stored_ones() {
    let stored = [
        t("peer", "a", "b"),
        t("part", "a", "b"),
        t("part", "b", "c"),
        t("part", "c", "a"),
        t("up", "a", "b"),
        t("down", "b", "a"),
    ];
    let got = oracle(&stored, &["peer"], &["part"], &[("up", "down")]);
    assert!(got.contains(&("peer".into(), "b".into(), "a".into(), "symmetric".into())));
    // The stored inverse pair adds nothing, and a cycle closes without self edges.
    assert!(!got.iter().any(|d| d.3 == "inverse"));
    assert!(got.contains(&("part".into(), "a".into(), "c".into(), "transitive".into())));
    assert!(!got.iter().any(|(_, s, o, _)| s == o));
}

#[test]
fn the_differential_check_passes_on_agreement_and_reports_both_directions_of_drift() {
    let stored = [t("part", "a", "b"), t("part", "b", "c")];
    let expected = oracle(&stored, &[], &["part"], &[]);
    let c = db();
    load(&c, &expected);
    assert_cache_matches_oracle(&c, &expected);
    let drifted = std::panic::catch_unwind(|| {
        let c = db();
        let mut cached = expected.clone();
        cached.insert(("part".into(), "c".into(), "a".into(), "transitive".into()));
        cached.remove(&(
            "part".to_string(),
            "a".to_string(),
            "c".to_string(),
            "transitive".to_string(),
        ));
        load(&c, &cached);
        assert_cache_matches_oracle(
            &c,
            &oracle(
                &[t("part", "a", "b"), t("part", "b", "c")],
                &[],
                &["part"],
                &[],
            ),
        );
    });
    assert!(drifted.is_err());
}
