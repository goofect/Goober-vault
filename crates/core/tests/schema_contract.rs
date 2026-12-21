//! Executable checks for the reference schema in `docs/contracts/schema.sql` (roadmap section 9).
//! They run against the reference file itself, so the contract is proven before the index adopts it.

use rusqlite::{Connection, params};

const SCHEMA: &str = include_str!("../../../docs/contracts/schema.sql");

fn db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    conn
}

fn file(conn: &Connection, id: &str, path: &str) {
    conn.execute(
        "INSERT INTO files(file_id, path, title, content_hash, revision, line_ending) VALUES (?1, ?2, ?1, 'h', 1, 'lf')",
        params![id, path],
    )
    .unwrap();
}

fn block(conn: &Connection, id: &str, file: &str, parent: Option<&str>) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO blocks(block_id, file_id, parent_id, kind, heading_path, byte_start, byte_end, ordinal) VALUES (?1, ?2, ?3, 'paragraph', '', 0, 1, 0)",
        params![id, file, parent],
    )
}

fn prop(
    conn: &Connection,
    file: &str,
    scope: &str,
    key: &str,
    text: Option<&str>,
    ty: &str,
    origin: &str,
) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO properties(file_id, scope_id, key, value_text, value_type, origin) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![file, scope, key, text, ty, origin],
    )
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn status(conn: &Connection, scope: &str, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT status FROM effective_properties WHERE scope_id = ?1 AND key = ?2",
        params![scope, key],
        |r| r.get(0),
    )
    .ok()
}

#[test]
fn foreign_keys_and_id_namespaces_are_enforced() {
    let c = db();
    file(&c, "fa", "a.md");
    file(&c, "fb", "b.md");
    block(&c, "ba1", "fa", None).unwrap();
    // A property cannot point at a scope that does not exist, or at another file's block.
    assert!(prop(&c, "fa", "nope", "k", Some("v"), "text", "line").is_err());
    assert!(prop(&c, "fb", "ba1", "k", Some("v"), "text", "line").is_err());
    // The two id namespaces stay disjoint in both directions.
    assert!(block(&c, "fa", "fb", None).is_err());
    assert!(c
        .execute("INSERT INTO files(file_id, path, title, content_hash, revision, line_ending) VALUES ('ba1','c.md','c','h',1,'lf')", [])
        .is_err());
    // A parent in another file, a self parent and cycles are all refused.
    assert!(block(&c, "bb1", "fb", Some("ba1")).is_err());
    assert!(block(&c, "bx", "fa", Some("bx")).is_err());
    block(&c, "ba2", "fa", Some("ba1")).unwrap();
    assert!(
        c.execute(
            "UPDATE blocks SET parent_id = 'ba2' WHERE block_id = 'ba1'",
            []
        )
        .is_err()
    );
}

#[test]
fn deleting_a_block_cascades_through_scopes_and_dependants() {
    let c = db();
    file(&c, "fa", "a.md");
    block(&c, "ba1", "fa", None).unwrap();
    prop(&c, "fa", "ba1", "k", Some("v"), "text", "line").unwrap();
    c.execute(
        "INSERT INTO relation_edges(assertion_key, predicate, source_file_id, source_scope_id, target_raw, origin) VALUES ('k','p','fa','ba1','t','authored')",
        [],
    )
    .unwrap();
    c.execute("INSERT INTO scope_schema_matches(scope_id, file_id, schema_id, priority) VALUES ('ba1','fa','s',1)", []).unwrap();
    assert_eq!(count(&c, "SELECT COUNT(*) FROM scopes"), 2);
    c.execute("DELETE FROM blocks WHERE block_id = 'ba1'", [])
        .unwrap();
    for table in ["properties", "relation_edges", "scope_schema_matches"] {
        assert_eq!(
            count(&c, &format!("SELECT COUNT(*) FROM {table}")),
            0,
            "{table}"
        );
    }
    assert_eq!(count(&c, "SELECT COUNT(*) FROM scopes"), 1);
}

#[test]
fn check_constraints_reject_invalid_rows() {
    let c = db();
    file(&c, "fa", "a.md");
    assert!(prop(&c, "fa", "fa", "k", Some("v"), "bogus", "line").is_err());
    assert!(prop(&c, "fa", "fa", "k", Some("v"), "text", "bogus").is_err());
    assert!(prop(&c, "fa", "fa", "k", Some("v"), "unset", "line").is_err());
    assert!(c
        .execute("INSERT INTO properties(file_id, scope_id, key, value_type, origin, byte_start, byte_end) VALUES ('fa','fa','k','text','catalog',0,1)", [])
        .is_err());
    assert!(c
        .execute("INSERT INTO properties(file_id, scope_id, key, value_num, value_int, value_type, origin) VALUES ('fa','fa','k',1.0,1,'number','line')", [])
        .is_err());
}

#[test]
fn integers_above_two_to_the_53_stay_exact_in_max() {
    let c = db();
    file(&c, "fa", "a.md");
    c.execute(
        "INSERT INTO field_rules(file_id, key, merge_mode) VALUES ('fa','n','max')",
        [],
    )
    .unwrap();
    block(&c, "top", "fa", None).unwrap();
    block(&c, "mid", "fa", Some("top")).unwrap();
    block(&c, "leaf", "fa", Some("mid")).unwrap();
    c.execute("INSERT INTO properties(file_id, scope_id, key, value_int, value_type, origin) VALUES ('fa','mid','n',9007199254740993,'number','line')", []).unwrap();
    c.execute("INSERT INTO properties(file_id, scope_id, key, value_num, value_type, origin) VALUES ('fa','top','n',9007199254740992.0,'number','line')", []).unwrap();
    let (int, num): (Option<i64>, Option<f64>) = c
        .query_row("SELECT value_int, value_num FROM effective_properties WHERE scope_id = 'leaf' AND key = 'n'", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((int, num), (Some(9007199254740993), None));
}

#[test]
fn override_reports_conflicts_instead_of_valid() {
    let c = db();
    file(&c, "fa", "a.md");
    block(&c, "b1", "fa", None).unwrap();
    block(&c, "b2", "fa", None).unwrap();
    prop(&c, "fa", "b1", "k", Some("x"), "text", "line").unwrap();
    prop(&c, "fa", "b1", "k", Some("y"), "text", "span").unwrap();
    assert_eq!(status(&c, "b1", "k").as_deref(), Some("duplicate_conflict"));
    c.execute("INSERT INTO properties(file_id, scope_id, key, value_text, value_type, origin) VALUES ('fa','b2','k','x','text','line')", []).unwrap();
    c.execute("INSERT INTO properties(file_id, scope_id, key, value_text, value_type, origin) VALUES ('fa','b2','k','y','text','catalog')", []).unwrap();
    assert_eq!(status(&c, "b2", "k").as_deref(), Some("storage_conflict"));
    // A conflicted scope hides its value rather than returning it stamped valid.
    let v: Option<String> = c
        .query_row(
            "SELECT value_text FROM effective_properties WHERE scope_id='b2' AND key='k'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(v, None);
}

fn list(c: &Connection, scope: &str, text: Option<&str>) {
    c.execute(
        "INSERT INTO properties(file_id, scope_id, key, value_text, value_type, origin) VALUES ('fa', ?1, 'l', ?2, 'list', 'line')",
        params![scope, text],
    )
    .unwrap();
}

fn combining_fixture(mode: &str, parent: Option<&str>, child: Option<&str>) -> Connection {
    let c = db();
    file(&c, "fa", "a.md");
    c.execute(
        "INSERT INTO field_rules(file_id, key, merge_mode) VALUES ('fa','l',?1)",
        params![mode],
    )
    .unwrap();
    block(&c, "p", "fa", None).unwrap();
    block(&c, "ch", "fa", Some("p")).unwrap();
    list(&c, "p", parent);
    list(&c, "ch", child);
    c
}

fn merged(c: &Connection) -> (Option<String>, Option<String>) {
    c.query_row(
        "SELECT value_text, status FROM effective_properties WHERE scope_id = 'ch' AND key = 'l'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap()
}

#[test]
fn union_and_intersect_keep_json_types_distinct() {
    let c = combining_fixture(
        "union",
        Some(r#"[1,"1",true]"#),
        Some(r#"[1.0,null,{"a":1}]"#),
    );
    let (value, st) = merged(&c);
    assert_eq!(st.as_deref(), Some("valid"));
    let items: serde_json::Value = serde_json::from_str(&value.unwrap()).unwrap();
    assert_eq!(items.as_array().unwrap().len(), 6, "{items}");
    let c = combining_fixture("intersect", Some(r#"[1,"1",true]"#), Some(r#"["1",1.0]"#));
    let (value, st) = merged(&c);
    assert_eq!(st.as_deref(), Some("valid"));
    assert_eq!(value.as_deref(), Some(r#"["1"]"#));
}

#[test]
fn empty_intersection_is_valid_and_null_or_malformed_lists_are_not() {
    let (value, st) = merged(&combining_fixture("intersect", Some("[]"), Some("[]")));
    assert_eq!(
        (value.as_deref(), st.as_deref()),
        (Some("[]"), Some("valid"))
    );
    for bad in [None, Some("not json"), Some("{}")] {
        let (value, st) = merged(&combining_fixture("union", Some("[1]"), bad));
        assert_eq!(value, None, "{bad:?}");
        assert_eq!(st.as_deref(), Some("malformed_value"), "{bad:?}");
    }
}

#[test]
fn intra_scope_duplicates_do_not_satisfy_a_multi_scope_intersect() {
    let (value, _) = merged(&combining_fixture("intersect", Some("[1,1]"), Some("[2]")));
    assert_eq!(value.as_deref(), Some("[]"));
}

#[test]
fn min_max_mixing_numbers_and_dates_is_a_type_conflict() {
    let c = db();
    file(&c, "fa", "a.md");
    c.execute(
        "INSERT INTO field_rules(file_id, key, merge_mode) VALUES ('fa','d','min')",
        [],
    )
    .unwrap();
    block(&c, "p", "fa", None).unwrap();
    block(&c, "ch", "fa", Some("p")).unwrap();
    c.execute("INSERT INTO properties(file_id, scope_id, key, value_int, value_type, origin) VALUES ('fa','p','d',5,'number','line')", []).unwrap();
    c.execute("INSERT INTO properties(file_id, scope_id, key, value_int, value_type, origin) VALUES ('fa','ch','d',1700000000000,'date','line')", []).unwrap();
    assert_eq!(status(&c, "ch", "d").as_deref(), Some("type_conflict"));
}

/// A scope with the wrong type next to a good one must not be reported as `valid`, whichever
/// scope (block or file) holds the wrong value. The value, source and origin are withheld.
#[test]
fn one_wrong_typed_scope_is_an_invalid_type_in_every_combining_mode() {
    // (mode, good value type, good text, good int, wrong value type, wrong text)
    let rows: [(&str, &str, Option<&str>, Option<i64>, &str, &str); 4] = [
        ("union", "list", Some(r#"["x"]"#), None, "text", "oops"),
        ("intersect", "list", Some(r#"["x"]"#), None, "text", "oops"),
        ("min", "number", None, Some(5), "text", "oops"),
        ("max", "number", None, Some(5), "text", "oops"),
    ];
    for (mode, good_type, good_text, good_int, bad_type, bad_text) in rows {
        // `wrong_on_file` false: the wrong type sits on the block; true: on the file.
        for wrong_on_file in [false, true] {
            let c = db();
            file(&c, "fa", "a.md");
            c.execute(
                "INSERT INTO field_rules(file_id, key, merge_mode) VALUES ('fa','k',?1)",
                params![mode],
            )
            .unwrap();
            block(&c, "b", "fa", None).unwrap();
            // The file scope is `fa`; the block scope `b` reads through to it.
            let (wrong_scope, good_scope) = if wrong_on_file {
                ("fa", "b")
            } else {
                ("b", "fa")
            };
            c.execute(
                "INSERT INTO properties(file_id, scope_id, key, value_text, value_int, value_type, origin) VALUES ('fa', ?1, 'k', ?2, ?3, ?4, 'line')",
                params![good_scope, good_text, good_int, good_type],
            )
            .unwrap();
            c.execute(
                "INSERT INTO properties(file_id, scope_id, key, value_text, value_type, origin) VALUES ('fa', ?1, 'k', ?2, ?3, 'line')",
                params![wrong_scope, bad_text, bad_type],
            )
            .unwrap();
            let row: (Option<String>, Option<i64>, Option<String>, Option<String>, String) = c
                .query_row(
                    "SELECT value_text, value_int, source_scope_id, origin, status FROM effective_properties WHERE scope_id = 'b' AND key = 'k'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .unwrap();
            let ctx = format!("{mode} wrong_on_file={wrong_on_file}");
            assert_eq!(row.4, "invalid_type", "{ctx}");
            assert_eq!(row.0, None, "{ctx}: value_text");
            assert_eq!(row.1, None, "{ctx}: value_int");
            assert_eq!(row.2, None, "{ctx}: source_scope_id");
            assert_eq!(row.3, None, "{ctx}: origin");
        }
    }
}

#[test]
fn extreme_ties_break_the_same_way_whatever_the_insertion_order() {
    let mut winners = Vec::new();
    for order in [["mid", "top"], ["top", "mid"]] {
        let c = db();
        file(&c, "fa", "a.md");
        c.execute(
            "INSERT INTO field_rules(file_id, key, merge_mode) VALUES ('fa','n','min')",
            [],
        )
        .unwrap();
        block(&c, "top", "fa", None).unwrap();
        block(&c, "mid", "fa", Some("top")).unwrap();
        block(&c, "leaf", "fa", Some("mid")).unwrap();
        for scope in order {
            c.execute("INSERT INTO properties(file_id, scope_id, key, value_int, value_type, origin) VALUES ('fa',?1,'n',3,'number','line')", params![scope]).unwrap();
        }
        let src: String = c
            .query_row("SELECT source_scope_id FROM effective_properties WHERE scope_id='leaf' AND key='n'", [], |r| r.get(0))
            .unwrap();
        winners.push(src);
    }
    assert_eq!(
        winners,
        ["mid", "mid"],
        "the nearest tied scope wins, not the first inserted"
    );
}

#[test]
fn link_metrics_exclude_self_edges_and_inferred_rows() {
    let c = db();
    for (id, path) in [("fa", "a.md"), ("fb", "b.md")] {
        file(&c, id, path);
    }
    for _ in 0..3 {
        c.execute("INSERT INTO relation_edges(assertion_key, predicate, source_file_id, source_scope_id, target_raw, target_file_id, origin) VALUES ('k','p','fb','fb','a','fa','authored')", []).unwrap();
    }
    c.execute("INSERT INTO relation_edges(assertion_key, predicate, source_file_id, source_scope_id, target_raw, target_file_id, origin) VALUES ('s','p','fa','fa','a','fa','authored')", []).unwrap();
    c.execute("INSERT INTO links(source_file_id, target_raw, target_file_id, byte_start, byte_end) VALUES ('fb','a','fa',0,1)", []).unwrap();
    c.execute("INSERT INTO links(source_file_id, target_raw, target_file_id, byte_start, byte_end) VALUES ('fa','a','fa',0,1)", []).unwrap();
    let row: (i64, i64, i64) = c
        .query_row("SELECT backlink_count, in_degree_distinct, in_edge_count FROM note_link_metrics WHERE file_id='fa'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    assert_eq!(row, (1, 1, 3));
}

#[test]
fn redirects_reject_self_loops_and_cycles_and_inferred_rows_deduplicate() {
    let c = db();
    for id in ["e1", "e2", "e3"] {
        c.execute(
            "INSERT INTO entities(entity_id, entity_kind) VALUES (?1, 'concept')",
            params![id],
        )
        .unwrap();
    }
    let redirect = |a: &str, b: &str| {
        c.execute("INSERT INTO entity_redirects(old_entity_id, new_entity_id, kind) VALUES (?1, ?2, 'merged_into')", params![a, b])
    };
    assert!(redirect("e1", "e1").is_err());
    redirect("e1", "e2").unwrap();
    redirect("e3", "e1").unwrap();
    assert!(redirect("e2", "e3").is_err());
    c.execute("INSERT INTO entity_redirects(old_entity_id, new_entity_id, kind) VALUES ('e2','e3','replaced_by')", []).unwrap_err();
    let infer = || {
        c.execute("INSERT INTO cache_inferred_edges(predicate, source_entity_id, target_entity_id, depth, rule_kind, derivation_json) VALUES ('p','e1','e2',1,'inverse','{}')", [])
    };
    infer().unwrap();
    assert!(infer().is_err());
}

#[test]
fn case_colliding_paths_index_and_aliases_resolve() {
    let c = db();
    file(&c, "f1", "Note.md");
    file(&c, "f2", "note.md");
    assert_eq!(
        count(&c, "SELECT COUNT(*) FROM files WHERE path_fold = 'note.md'"),
        2
    );
    block(&c, "canon", "f1", None).unwrap();
    c.execute(
        "INSERT INTO block_aliases(alias_id, canonical_id) VALUES ('old','canon')",
        [],
    )
    .unwrap();
    let id: String = c
        .query_row(
            "SELECT canonical_id FROM block_resolution WHERE query_id = 'old'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(id, "canon");
}

fn edge(c: &Connection, key: &str) -> i64 {
    c.execute(
        "INSERT INTO relation_edges(assertion_key, predicate, source_file_id, source_scope_id, target_raw, origin) VALUES (?1,'p','fa','fa','t','authored')",
        params![key],
    )
    .unwrap();
    c.last_insert_rowid()
}

fn qualifier(
    c: &Connection,
    key: &str,
    edge_id: Option<i64>,
    origin: &str,
) -> rusqlite::Result<usize> {
    c.execute(
        "INSERT INTO assertion_qualifiers(assertion_key, edge_id, key, value_text, value_type, origin) VALUES (?1, ?2, 'since', '2024', 'text', ?3)",
        params![key, edge_id, origin],
    )
}

#[test]
fn catalog_qualifiers_survive_an_edge_rebuild_and_markdown_ones_do_not() {
    let c = db();
    file(&c, "fa", "a.md");
    let first = edge(&c, "key1");
    qualifier(&c, "key1", Some(first), "child_block").unwrap();
    qualifier(&c, "key1", None, "catalog").unwrap();
    // Re-indexing deletes and re-inserts the edge, which gets a new integer id.
    c.execute(
        "DELETE FROM relation_edges WHERE edge_id = ?1",
        params![first],
    )
    .unwrap();
    let second = edge(&c, "key1");
    assert_ne!(first, second);
    assert_eq!(
        count(
            &c,
            "SELECT COUNT(*) FROM assertion_qualifiers WHERE origin = 'child_block'"
        ),
        0
    );
    let joined: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM assertion_qualifiers q JOIN relation_edges e ON e.assertion_key = q.assertion_key WHERE q.origin = 'catalog' AND e.edge_id = ?1",
            params![second],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(joined, 1);
}

#[test]
fn qualifier_origin_decides_whether_an_edge_id_is_allowed() {
    let c = db();
    file(&c, "fa", "a.md");
    let id = edge(&c, "key1");
    assert!(qualifier(&c, "key1", Some(id), "catalog").is_err());
    assert!(qualifier(&c, "key1", Some(id), "pack").is_err());
    assert!(qualifier(&c, "key1", None, "span").is_err());
    assert!(qualifier(&c, "key1", None, "child_block").is_err());
    assert!(qualifier(&c, "key1", Some(id), "span").is_ok());
    assert!(qualifier(&c, "key1", None, "pack").is_ok());
}

#[test]
fn qualifier_value_checks_match_the_property_checks() {
    let c = db();
    file(&c, "fa", "a.md");
    let id = edge(&c, "key1");
    let both = c.execute(
        "INSERT INTO assertion_qualifiers(assertion_key, edge_id, key, value_num, value_int, value_type, origin) VALUES ('key1', ?1, 'n', 1.0, 1, 'number', 'span')",
        params![id],
    );
    assert!(both.is_err());
    let unset_with_value = c.execute(
        "INSERT INTO assertion_qualifiers(assertion_key, edge_id, key, value_text, value_type, origin) VALUES ('key1', ?1, 'n', 'x', 'unset', 'span')",
        params![id],
    );
    assert!(unset_with_value.is_err());
    let catalog_span = c.execute(
        "INSERT INTO assertion_qualifiers(assertion_key, key, value_type, origin, byte_start, byte_end) VALUES ('key1', 'n', 'text', 'catalog', 0, 1)",
        [],
    );
    assert!(catalog_span.is_err());
}

#[test]
fn field_rules_carry_the_declaration_columns_with_safe_defaults() {
    let c = db();
    file(&c, "fa", "a.md");
    c.execute(
        "INSERT INTO field_rules(file_id, key) VALUES ('fa', 'k')",
        [],
    )
    .unwrap();
    let (mode, storage, enum_json): (String, String, String) = c
        .query_row(
            "SELECT merge_mode, storage, enum_json FROM field_rules WHERE key = 'k'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        (mode.as_str(), storage.as_str(), enum_json.as_str()),
        ("override", "markdown", "[]")
    );
    assert!(
        c.execute("UPDATE field_rules SET storage = 'bogus'", [])
            .is_err()
    );
    assert!(
        c.execute("UPDATE field_rules SET items_json = 'not json'", [])
            .is_err()
    );
    assert!(
        c.execute("UPDATE field_rules SET relation_cardinality = 'few'", [])
            .is_err()
    );
}
