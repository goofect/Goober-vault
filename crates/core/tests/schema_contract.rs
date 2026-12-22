//! Executable checks for the reference schema in `docs/contracts/schema.sql` (REQ-STO-25).
//! They run against the reference file itself, so the contract is proven before the index adopts it.
//! The tests that a REQ-PRP rule names also run against the schema the app creates its index from.

use rusqlite::{Connection, params};

const SCHEMA: &str = include_str!("../../../docs/contracts/schema.sql");

fn db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    conn
}

/// The reference schema and the one the app creates its index from. Their `files` columns differ.
fn both() -> [(&'static str, Connection); 2] {
    let app = Connection::open_in_memory().unwrap();
    app.execute_batch(notes_core::index::live_index_schema())
        .unwrap();
    app.pragma_update(None, "foreign_keys", "ON").unwrap();
    [("contract", db()), ("live", app)]
}

fn file(conn: &Connection, id: &str, path: &str) {
    let sql = if conn.prepare("SELECT size FROM files").is_err() {
        "INSERT INTO files(file_id, path, title, content_hash, revision, line_ending) VALUES (?1, ?2, ?1, 'h', 1, 'lf')"
    } else {
        "INSERT INTO files(file_id, path, size, content_hash, title, title_key, revision, line_ending) VALUES (?1, ?2, 1, 'h', ?1, ?1, 1, 'lf')"
    };
    conn.execute(sql, params![id, path]).unwrap();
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

/// The live index with one note, a block `p` and its child `ch`, and one combining field.
fn live(mode: &str, declared: Option<&str>) -> Connection {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch(notes_core::index::live_index_schema())
        .unwrap();
    c.pragma_update(None, "foreign_keys", "ON").unwrap();
    c.execute("INSERT INTO files(file_id,path,size,content_hash,title,title_key,revision,line_ending) VALUES('fa','a.md',1,'h','a','a',1,'lf')", [])
        .unwrap();
    for (id, parent, ordinal) in [("p", None, 0), ("ch", Some("p"), 1)] {
        c.execute(
            "INSERT INTO blocks(block_id,file_id,parent_id,ordinal,kind,line_start,line_end,byte_start,byte_end) VALUES(?1,'fa',?2,?3,'paragraph',1,1,0,1)",
            params![id, parent, ordinal],
        )
        .unwrap();
    }
    c.execute(
        "INSERT INTO field_rules(file_id,key,value_type,object_value,merge_mode) VALUES('fa','k',?1,?2,?3)",
        params![declared.unwrap_or("text"), declared.is_none(), mode],
    )
    .unwrap();
    c
}

/// One live property row; `block` is `None` for the note itself.
#[allow(clippy::too_many_arguments)]
fn live_prop(
    c: &Connection,
    block: Option<&str>,
    value_type: &str,
    text: Option<&str>,
    num: Option<f64>,
    int: Option<i64>,
    json: Option<&str>,
) {
    c.execute(
        "INSERT INTO properties(file_id,scope_id,key,origin,value_type,value_text,value_num,value_int,value_json) VALUES('fa',?1,'k','line',?2,?3,?4,?5,?6)",
        params![block.unwrap_or("fa"), value_type, text, num, int, json],
    )
    .unwrap();
}

#[derive(Debug)]
struct Live {
    status: String,
    num: Option<f64>,
    int: Option<i64>,
    text: Option<String>,
    json: Option<String>,
    conflicted: bool,
}

/// What the live index gives the child block.
fn live_effective(c: &Connection) -> Live {
    c.query_row(
        "SELECT status,value_num,value_int,value_text,value_json,has_conflict FROM effective_properties WHERE scope_id='ch' AND key='k'",
        [],
        |r| {
            Ok(Live {
                status: r.get(0)?,
                num: r.get(1)?,
                int: r.get(2)?,
                text: r.get(3)?,
                json: r.get(4)?,
                conflicted: r.get(5)?,
            })
        },
    )
    .unwrap()
}

fn assert_live_has_no_value(c: &Connection, status: &str, context: &str) {
    let got = live_effective(c);
    assert_eq!(got.status, status, "{context}: {got:?}");
    assert!(
        got.num.is_none() && got.int.is_none() && got.text.is_none() && got.json.is_none(),
        "{context}: {got:?}"
    );
    assert!(got.conflicted, "{context}: {got:?}");
}

#[test]
fn integers_above_two_to_the_53_stay_exact_in_max() {
    let app = live("max", Some("number"));
    live_prop(
        &app,
        Some("p"),
        "number",
        None,
        None,
        Some(9007199254740993),
        None,
    );
    live_prop(
        &app,
        None,
        "number",
        None,
        Some(9007199254740992.0),
        None,
        None,
    );
    let got = live_effective(&app);
    assert_eq!((got.int, got.num), (Some(9007199254740993), None), "live");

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
    for (mode, parent, child, length) in [
        ("union", r#"[1,"1",true]"#, r#"[1.0,null,{"a":1}]"#, 6),
        ("intersect", r#"[1,"1",true]"#, r#"["1",1.0]"#, 1),
    ] {
        let app = live(mode, Some("list"));
        live_prop(&app, Some("p"), "list", None, None, None, Some(parent));
        live_prop(&app, Some("ch"), "list", None, None, None, Some(child));
        let got = live_effective(&app);
        assert_eq!(got.status, "valid", "live {mode}");
        let items: serde_json::Value = serde_json::from_str(&got.json.unwrap()).unwrap();
        assert_eq!(
            items.as_array().unwrap().len(),
            length,
            "live {mode}: {items}"
        );
    }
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
    let app = live("min", None);
    live_prop(&app, Some("p"), "number", None, Some(5.0), None, None);
    let date = Some(1_700_000_000_000.0);
    live_prop(
        &app,
        Some("ch"),
        "date",
        Some("2023-11-14"),
        date,
        None,
        None,
    );
    assert_live_has_no_value(&app, "type_conflict", "live");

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

/// One row of a combining field in a reference fixture: `fits` picks a value the mode counts.
fn reference_value(c: &Connection, scope: &str, mode: &str, origin: &str, fits: bool) {
    let list = matches!(mode, "union" | "intersect");
    let (value_type, text, int) = match (fits, list) {
        (true, true) => ("list", Some(r#"["x"]"#), None),
        (true, false) => ("number", None, Some(5)),
        (false, _) => ("text", Some("oops"), None),
    };
    c.execute(
        "INSERT INTO properties(file_id, scope_id, key, value_text, value_int, value_type, origin) VALUES ('fa', ?1, 'k', ?2, ?3, ?4, ?5)",
        params![scope, text, int, value_type, origin],
    )
    .unwrap();
}

/// `leaf` under `mid` under `top`, with `k` combined by `mode`.
fn reference_chain(mode: &str) -> Connection {
    let c = db();
    file(&c, "fa", "a.md");
    c.execute(
        "INSERT INTO field_rules(file_id, key, merge_mode) VALUES ('fa','k',?1)",
        params![mode],
    )
    .unwrap();
    block(&c, "top", "fa", None).unwrap();
    block(&c, "mid", "fa", Some("top")).unwrap();
    block(&c, "leaf", "fa", Some("mid")).unwrap();
    c
}

/// The status and value the reference schema gives the leaf, or `None` for no row.
fn reference_effective(c: &Connection) -> Option<(String, Option<String>, Option<i64>)> {
    c.query_row(
        "SELECT status, value_text, value_int FROM effective_properties WHERE scope_id = 'leaf' AND key = 'k'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .ok()
}

/// REQ-PRP-09 on the reference schema, as `combining_modes_skip_a_conflicted_scope` checks it in
/// the resolver. The nearest conflict names the status only when nothing else is left to say.
#[test]
fn a_conflicted_scope_adds_nothing_to_a_combining_merge_in_the_reference_schema() {
    for mode in ["union", "intersect", "min", "max"] {
        let list = matches!(mode, "union" | "intersect");
        let good = if list {
            (Some(r#"["x"]"#.to_string()), None)
        } else {
            (None, Some(5))
        };
        let status = |status: &str| Some((status.to_string(), None, None));
        for (second, conflict) in [
            ("span", "duplicate_conflict"),
            ("catalog", "storage_conflict"),
        ] {
            let conflicted = |scope: &str, c: &Connection| {
                reference_value(c, scope, mode, "line", true);
                reference_value(c, scope, mode, second, true);
            };

            let c = reference_chain(mode);
            conflicted("leaf", &c);
            assert_eq!(
                reference_effective(&c),
                status(conflict),
                "{mode} {conflict} alone"
            );

            reference_value(&c, "top", mode, "line", true);
            let want = Some(("valid".to_string(), good.0.clone(), good.1));
            assert_eq!(
                reference_effective(&c),
                want,
                "{mode} {conflict} beside a value"
            );

            let c = reference_chain(mode);
            conflicted("leaf", &c);
            reference_value(&c, "top", mode, "line", false);
            assert_eq!(
                reference_effective(&c),
                status("invalid_type"),
                "{mode} {conflict} beside a wrong type"
            );

            // An `!unset` above the conflict leaves the field unset, which is no row here.
            let c = reference_chain(mode);
            conflicted("leaf", &c);
            prop(&c, "fa", "mid", "k", None, "unset", "line").unwrap();
            reference_value(&c, "top", mode, "line", true);
            assert_eq!(
                reference_effective(&c),
                None,
                "{mode} {conflict} under unset"
            );
        }
        // Two kinds of conflict: the nearer one is reported.
        for (leaf, mid, want) in [
            ("span", "catalog", "duplicate_conflict"),
            ("catalog", "span", "storage_conflict"),
        ] {
            let c = reference_chain(mode);
            for (scope, second) in [("leaf", leaf), ("mid", mid)] {
                reference_value(&c, scope, mode, "line", true);
                reference_value(&c, scope, mode, second, true);
            }
            assert_eq!(reference_effective(&c), status(want), "{mode} nearest");
        }
    }
}

/// A scope with the wrong type next to a good one must not be reported as `valid`, whichever
/// scope (block or file) holds the wrong value. The value, source and origin are withheld.
#[test]
fn one_wrong_typed_scope_is_an_invalid_type_in_every_combining_mode() {
    for mode in ["union", "intersect", "min", "max"] {
        let list = matches!(mode, "union" | "intersect");
        for wrong_on_file in [false, true] {
            let app = live(mode, Some(if list { "list" } else { "number" }));
            let (wrong, good) = if wrong_on_file {
                (None, Some("ch"))
            } else {
                (Some("ch"), None)
            };
            if list {
                live_prop(&app, good, "list", None, None, None, Some(r#"["x"]"#));
            } else {
                live_prop(&app, good, "number", None, Some(5.0), None, None);
            }
            live_prop(&app, wrong, "text", Some("oops"), None, None, None);
            let context = format!("live {mode} wrong_on_file={wrong_on_file}");
            assert_live_has_no_value(&app, "invalid_type", &context);
        }
    }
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
    for (schema, c) in both() {
        survives_an_edge_rebuild(&c, schema);
    }
}

fn survives_an_edge_rebuild(c: &Connection, schema: &str) {
    file(c, "fa", "a.md");
    let first = edge(c, "key1");
    qualifier(c, "key1", Some(first), "child_block").unwrap();
    qualifier(c, "key1", None, "catalog").unwrap();
    // Re-indexing deletes and re-inserts the edge, which gets a new integer id.
    c.execute(
        "DELETE FROM relation_edges WHERE edge_id = ?1",
        params![first],
    )
    .unwrap();
    let second = edge(c, "key1");
    assert_ne!(first, second);
    assert_eq!(
        count(
            c,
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
    assert_eq!(joined, 1, "{schema}");
}

#[test]
fn qualifier_origin_decides_whether_an_edge_id_is_allowed() {
    for (schema, c) in both() {
        file(&c, "fa", "a.md");
        let id = edge(&c, "key1");
        for (edge_id, origin, allowed) in [
            (Some(id), "catalog", false),
            (Some(id), "pack", false),
            (None, "span", false),
            (None, "child_block", false),
            (Some(id), "span", true),
            (None, "pack", true),
        ] {
            let inserted = qualifier(&c, "key1", edge_id, origin).is_ok();
            assert_eq!(inserted, allowed, "{schema}: {origin} {edge_id:?}");
        }
    }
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
