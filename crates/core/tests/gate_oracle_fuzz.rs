//! Release gate 2 (docs/implementation-roadmap.md): property-based fuzzing of the SQLite oracles in
//! `docs/contracts/schema.sql` against an independent Rust model.
//!
//! The model below is deliberately written from the roadmap's rules, not from the SQL, so a
//! disagreement means one of them is wrong. Covered: duplicate/storage conflicts, malformed JSON,
//! mixed JSON item types, `NULL` lists, number/date mixing, integers above 2^53, `!unset` stops,
//! cross-file `parent_id`, parent cycles, self-edges, and sibling reordering above relations.

use proptest::prelude::*;
use rusqlite::{Connection, params};
use std::cmp::Ordering;

const SCHEMA: &str = include_str!("../../../docs/contracts/schema.sql");

/// `PROPTEST_CASES` raises the case count in CI; otherwise each test uses its own default.
fn config(default_cases: u32) -> ProptestConfig {
    let mut config = ProptestConfig::default();
    if std::env::var_os("PROPTEST_CASES").is_none() {
        config.cases = default_cases;
    }
    config.failure_persistence = None;
    config
}

fn db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    conn
}

// ---------------------------------------------------------------------------------------------
// Effective-property oracle
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Entry {
    origin: &'static str,
    vtype: &'static str,
    text: Option<String>,
    num: Option<f64>,
    int: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
struct Effective {
    status: String,
    text: Option<String>,
    num: Option<f64>,
    int: Option<i64>,
    vtype: Option<String>,
    source: Option<String>,
    origin: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ScopeStatus {
    Valid,
    Unset,
    Storage,
    Duplicate,
    Malformed,
}

impl ScopeStatus {
    fn name(self) -> &'static str {
        match self {
            Self::Valid => "valid",
            Self::Unset => "unset",
            Self::Storage => "storage_conflict",
            Self::Duplicate => "duplicate_conflict",
            Self::Malformed => "malformed_value",
        }
    }
}

fn is_json_array(text: &Option<String>) -> bool {
    text.as_deref()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
        .is_some_and(|v| v.is_array())
}

fn scope_status(entries: &[Entry]) -> ScopeStatus {
    let catalog = entries.iter().filter(|e| e.origin == "catalog").count();
    let markdown = entries.len() - catalog;
    if entries.len() > 1 && catalog > 0 && markdown > 0 {
        ScopeStatus::Storage
    } else if entries.len() > 1 {
        ScopeStatus::Duplicate
    } else if entries[0].vtype == "unset" {
        ScopeStatus::Unset
    } else if entries[0].vtype == "list" && !is_json_array(&entries[0].text) {
        ScopeStatus::Malformed
    } else {
        ScopeStatus::Valid
    }
}

/// One row of the combining walk: a scope at `depth` (0 = the leaf being resolved).
struct Row<'a> {
    depth: usize,
    scope: String,
    status: ScopeStatus,
    entry: Option<&'a Entry>,
}

fn walk<'a>(chain: &'a [Vec<Entry>], ids: &[String]) -> Vec<Row<'a>> {
    let mut rows: Vec<Row> = Vec::new();
    for (depth, entries) in chain.iter().enumerate() {
        if entries.is_empty() {
            continue;
        }
        let status = scope_status(entries);
        rows.push(Row {
            depth,
            scope: ids[depth].clone(),
            status,
            entry: (status == ScopeStatus::Valid).then(|| &entries[0]),
        });
    }
    // `!unset` stops the walk: only strictly nearer scopes count.
    let stop = rows
        .iter()
        .filter(|r| r.status == ScopeStatus::Unset)
        .map(|r| r.depth)
        .min();
    rows.retain(|r| stop.is_none_or(|s| r.depth < s));
    rows
}

fn conflict_status(rows: &[Row]) -> Option<&'static str> {
    let has = |s: ScopeStatus| rows.iter().any(|r| r.status == s);
    if has(ScopeStatus::Storage) {
        Some("storage_conflict")
    } else if has(ScopeStatus::Duplicate) {
        Some("duplicate_conflict")
    } else if has(ScopeStatus::Malformed) {
        Some("malformed_value")
    } else {
        None
    }
}

fn none(status: &str) -> Effective {
    Effective {
        status: status.to_string(),
        text: None,
        num: None,
        int: None,
        vtype: None,
        source: None,
        origin: None,
    }
}

fn model_override(chain: &[Vec<Entry>], ids: &[String]) -> Option<Effective> {
    let depth = chain.iter().position(|e| !e.is_empty())?;
    let status = scope_status(&chain[depth]);
    match status {
        ScopeStatus::Unset => None,
        ScopeStatus::Valid => {
            let e = &chain[depth][0];
            Some(Effective {
                status: "valid".into(),
                text: e.text.clone(),
                num: e.num,
                int: e.int,
                vtype: Some(e.vtype.into()),
                source: Some(ids[depth].clone()),
                origin: Some(e.origin.into()),
            })
        }
        // A conflict keeps pointing at the scope that holds it, so the UI can open it.
        other => Some(Effective {
            source: Some(ids[depth].clone()),
            ..none(other.name())
        }),
    }
}

/// Canonical (JSON type, JSON text) of a list item, matching the schema's typed-item rules.
fn item_key(v: &serde_json::Value) -> (&'static str, String) {
    use serde_json::Value::*;
    match v {
        Null => ("null", "null".into()),
        Bool(true) => ("true", "true".into()),
        Bool(false) => ("false", "false".into()),
        String(s) => ("text", serde_json::to_string(s).unwrap()),
        Number(n) if n.is_i64() || n.is_u64() => ("integer", n.to_string()),
        Number(n) => {
            let t = n.as_f64().unwrap().to_string();
            ("real", if t.contains('.') { t } else { format!("{t}.0") })
        }
        other => ("object", other.to_string()),
    }
}

/// The list modes always report the `list` type, even when a conflict leaves no value.
fn model_list(chain: &[Vec<Entry>], ids: &[String], union: bool) -> Option<Effective> {
    model_list_inner(chain, ids, union).map(|e| Effective {
        vtype: Some("list".into()),
        ..e
    })
}

fn model_list_inner(chain: &[Vec<Entry>], ids: &[String], union: bool) -> Option<Effective> {
    let rows = walk(chain, ids);
    if rows.is_empty() {
        return None;
    }
    let list_rows: Vec<&Row> = rows
        .iter()
        .filter(|r| r.entry.is_some_and(|e| e.vtype == "list"))
        .collect();
    let bad_type = rows
        .iter()
        .filter(|r| r.entry.is_some_and(|e| e.vtype != "list"))
        .count();
    if let Some(s) = conflict_status(&rows) {
        return Some(none(s));
    }
    // One wrong-typed scope is reported, never hidden behind `valid`, even beside good lists.
    if bad_type > 0 {
        return Some(none("invalid_type"));
    }
    if list_rows.is_empty() {
        return Some(none("valid"));
    }
    let scopes = list_rows.len();
    let mut counts: std::collections::BTreeMap<(&'static str, String), usize> = Default::default();
    for r in &list_rows {
        let parsed: serde_json::Value =
            serde_json::from_str(r.entry.unwrap().text.as_deref().unwrap()).unwrap();
        let mut seen = std::collections::BTreeSet::new();
        for item in parsed.as_array().unwrap() {
            seen.insert(item_key(item));
        }
        for k in seen {
            *counts.entry(k).or_default() += 1;
        }
    }
    let items: Vec<String> = counts
        .into_iter()
        .filter(|(_, n)| union || *n == scopes)
        .map(|((_, json), _)| json)
        .collect();
    let single = scopes == 1;
    Some(Effective {
        status: "valid".into(),
        text: Some(format!("[{}]", items.join(","))),
        num: None,
        int: None,
        vtype: Some("list".into()),
        source: single.then(|| list_rows[0].scope.clone()),
        origin: single.then(|| list_rows[0].entry.unwrap().origin.to_string()),
    })
}

fn magnitude(e: &Entry) -> f64 {
    e.int.map(|i| i as f64).or(e.num).unwrap()
}

fn cmp_value(a: &Entry, b: &Entry) -> Ordering {
    match (a.int, b.int) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => magnitude(a).partial_cmp(&magnitude(b)).unwrap(),
    }
}

fn model_extreme(chain: &[Vec<Entry>], ids: &[String], max: bool) -> Option<Effective> {
    let rows = walk(chain, ids);
    if rows.is_empty() {
        return None;
    }
    let numeric = |e: &Entry| e.num.is_some() || e.int.is_some();
    let counted = |kinds: &[&str]| {
        rows.iter()
            .filter(|r| {
                r.entry
                    .is_some_and(|e| kinds.contains(&e.vtype) && numeric(e))
            })
            .count()
    };
    let num_cnt = counted(&["number"]);
    let temporal_cnt = counted(&["date", "datetime"]);
    let bad_type = rows
        .iter()
        .filter(|r| {
            r.entry
                .is_some_and(|e| !["number", "date", "datetime"].contains(&e.vtype) || !numeric(e))
        })
        .count();
    if let Some(s) = conflict_status(&rows) {
        return Some(none(s));
    }
    if num_cnt > 0 && temporal_cnt > 0 {
        return Some(none("type_conflict"));
    }
    // One wrong-typed scope is reported, never hidden behind `valid`, even beside good values.
    if bad_type > 0 {
        return Some(none("invalid_type"));
    }
    if num_cnt + temporal_cnt == 0 {
        return Some(none("valid"));
    }
    let mut cands: Vec<&Row> = rows
        .iter()
        .filter(|r| {
            r.entry
                .is_some_and(|e| ["number", "date", "datetime"].contains(&e.vtype) && numeric(e))
        })
        .collect();
    cands.sort_by(|a, b| {
        let (ea, eb) = (a.entry.unwrap(), b.entry.unwrap());
        let by_value = cmp_value(ea, eb);
        let by_value = if max { by_value.reverse() } else { by_value };
        by_value
            .then(a.depth.cmp(&b.depth))
            .then(a.scope.cmp(&b.scope))
            .then(ea.origin.cmp(eb.origin))
            .then(
                ea.text
                    .as_deref()
                    .unwrap_or("")
                    .cmp(eb.text.as_deref().unwrap_or("")),
            )
    });
    let w = cands[0];
    let e = w.entry.unwrap();
    Some(Effective {
        status: "valid".into(),
        text: e.text.clone(),
        num: e.num,
        int: e.int,
        vtype: Some(e.vtype.into()),
        source: Some(w.scope.clone()),
        origin: Some(e.origin.into()),
    })
}

fn model(mode: &str, chain: &[Vec<Entry>], ids: &[String]) -> Option<Effective> {
    match mode {
        "override" => model_override(chain, ids),
        "union" => model_list(chain, ids, true),
        "intersect" => model_list(chain, ids, false),
        "min" => model_extreme(chain, ids, false),
        _ => model_extreme(chain, ids, true),
    }
}

fn arb_entry() -> impl Strategy<Value = Entry> {
    let origin = prop::sample::select(vec!["frontmatter", "line", "span", "catalog"]);
    let list_text = prop::sample::select(vec![
        "[]",
        "[1]",
        "[1.0]",
        "[true]",
        "[\"1\"]",
        "[null]",
        "[1,\"1\",true,null]",
        "[\"a\",\"b\"]",
        "[\"b\",\"c\",\"a\"]",
        "[1,1,2]",
        "{\"a\":1}",
        "\"x\"",
        "1",
        "not json",
        "[1,",
    ]);
    let huge = prop::sample::select(vec![
        9_007_199_254_740_993_i64,
        9_007_199_254_740_992,
        9_007_199_254_740_994,
        i64::MAX,
        i64::MIN,
        -9_007_199_254_740_993,
        0,
        7,
        -3,
    ]);
    let real = prop::sample::select(vec![-2.5_f64, 0.0, 1.0, 1.5, 7.0, 100.5]);
    let kind = 0..9u8;
    (origin, kind, list_text, huge, real, prop::bool::ANY).prop_map(
        |(origin, kind, list_text, huge, real, as_int)| match kind {
            0 => Entry {
                origin,
                vtype: "unset",
                text: None,
                num: None,
                int: None,
            },
            1 | 2 => Entry {
                origin,
                vtype: "number",
                text: None,
                num: (!as_int).then_some(real),
                int: as_int.then_some(huge),
            },
            3 => Entry {
                origin,
                vtype: "date",
                text: Some("2026-01-02".into()),
                num: (!as_int).then_some(real),
                int: as_int.then_some(huge),
            },
            4 => Entry {
                origin,
                vtype: "datetime",
                text: Some("2026-01-02T03:04:05Z".into()),
                num: None,
                int: Some(huge),
            },
            5 | 6 => Entry {
                origin,
                vtype: "list",
                text: Some(list_text.to_string()),
                num: None,
                int: None,
            },
            7 => Entry {
                origin,
                vtype: "list",
                text: None, // a NULL list
                num: None,
                int: None,
            },
            _ => Entry {
                origin,
                vtype: "text",
                text: Some("1".into()),
                num: None,
                int: None,
            },
        },
    )
}

fn arb_chain() -> impl Strategy<Value = Vec<Vec<Entry>>> {
    // Index 0 is the leaf scope, the last index is the file. Each scope has 0..=2 entries.
    prop::collection::vec(prop::collection::vec(arb_entry(), 0..=2), 1..=4)
}

fn build_chain(c: &Connection, depth_count: usize) -> Vec<String> {
    c.execute(
        "INSERT INTO files(file_id, path, title, content_hash, revision, line_ending) VALUES ('f','f.md','f','h',1,'lf')",
        [],
    )
    .unwrap();
    // Scope ids from leaf (index 0) to the file (last).
    let mut ids: Vec<String> = (0..depth_count - 1).map(|i| format!("b{i}")).collect();
    ids.push("f".into());
    for i in (0..depth_count - 1).rev() {
        let parent = (i + 1 < depth_count - 1).then(|| ids[i + 1].clone());
        c.execute(
            "INSERT INTO blocks(block_id, file_id, parent_id, kind, heading_path, byte_start, byte_end, ordinal) VALUES (?1,'f',?2,'paragraph','',0,1,0)",
            params![ids[i], parent],
        )
        .unwrap();
    }
    ids
}

fn read_effective(c: &Connection, leaf: &str, key: &str) -> Option<Effective> {
    c.query_row(
        "SELECT status, value_text, value_num, value_int, value_type, source_scope_id, origin
         FROM effective_properties WHERE scope_id = ?1 AND key = ?2",
        params![leaf, key],
        |r| {
            Ok(Effective {
                status: r.get(0)?,
                text: r.get(1)?,
                num: r.get(2)?,
                int: r.get(3)?,
                vtype: r.get(4)?,
                source: r.get(5)?,
                origin: r.get(6)?,
            })
        },
    )
    .ok()
}

fn insert_chain(c: &Connection, chain: &[Vec<Entry>], ids: &[String]) {
    for (i, entries) in chain.iter().enumerate() {
        for e in entries {
            c.execute(
                "INSERT INTO properties(file_id, scope_id, key, value_text, value_num, value_int, value_type, origin) VALUES ('f',?1,'k',?2,?3,?4,?5,?6)",
                params![ids[i], e.text, e.num, e.int, e.vtype, e.origin],
            )
            .unwrap();
        }
    }
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn effective_properties_match_the_rust_model(
        mode in prop::sample::select(vec!["override", "union", "intersect", "min", "max"]),
        chain in arb_chain(),
    ) {
        let c = db();
        let ids = build_chain(&c, chain.len());
        c.execute("INSERT INTO field_rules(file_id, key, merge_mode) VALUES ('f','k',?1)", params![mode]).unwrap();
        insert_chain(&c, &chain, &ids);
        let want = model(mode, &chain, &ids);
        let got = read_effective(&c, &ids[0], "k");
        prop_assert_eq!(&got, &want, "mode {} chain {:?}", mode, chain);
        // Honesty: a non-valid status never carries a value.
        if let Some(g) = got.filter(|g| g.status != "valid") {
            prop_assert!(g.text.is_none() && g.num.is_none() && g.int.is_none());
        }
    }

    /// Union and intersect never depend on the order scopes or items were inserted.
    #[test]
    fn list_results_ignore_insertion_order(chain in arb_chain(), seed in any::<u64>()) {
        let forward = {
            let c = db();
            let ids = build_chain(&c, chain.len());
            c.execute("INSERT INTO field_rules(file_id, key, merge_mode) VALUES ('f','k','union')", []).unwrap();
            insert_chain(&c, &chain, &ids);
            read_effective(&c, &ids[0], "k")
        };
        let shuffled = {
            let c = db();
            let ids = build_chain(&c, chain.len());
            c.execute("INSERT INTO field_rules(file_id, key, merge_mode) VALUES ('f','k','union')", []).unwrap();
            let mut order: Vec<usize> = (0..chain.len()).collect();
            let mut s = seed;
            for i in (1..order.len()).rev() {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                order.swap(i, (s >> 33) as usize % (i + 1));
            }
            for i in order {
                for e in &chain[i] {
                    c.execute(
                        "INSERT INTO properties(file_id, scope_id, key, value_text, value_num, value_int, value_type, origin) VALUES ('f',?1,'k',?2,?3,?4,?5,?6)",
                        params![ids[i], e.text, e.num, e.int, e.vtype, e.origin],
                    ).unwrap();
                }
            }
            read_effective(&c, &ids[0], "k")
        };
        prop_assert_eq!(forward, shuffled);
    }
}

// ---------------------------------------------------------------------------------------------
// Structure fuzzing: parent cycles, cross-file parents, self-edges, reordering above relations
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum Op {
    Insert {
        block: usize,
        file: usize,
        parent: Option<usize>,
    },
    Reparent {
        block: usize,
        parent: Option<usize>,
    },
}

fn arb_ops() -> impl Strategy<Value = Vec<Op>> {
    let op = prop_oneof![
        (0..6usize, 0..2usize, prop::option::of(0..6usize)).prop_map(|(block, file, parent)| {
            Op::Insert {
                block,
                file,
                parent,
            }
        }),
        (0..6usize, prop::option::of(0..6usize))
            .prop_map(|(block, parent)| Op::Reparent { block, parent }),
    ];
    prop::collection::vec(op, 1..40)
}

proptest! {
    #![proptest_config(config(256))]

    /// Whatever sequence of inserts and reparents is attempted, the stored forest stays acyclic and
    /// within one file, and the recursive ancestry view terminates within its depth guard.
    #[test]
    fn parent_links_never_form_cycles_or_cross_files(ops in arb_ops()) {
        let c = db();
        for (id, path) in [("fa", "a.md"), ("fb", "b.md")] {
            c.execute("INSERT INTO files(file_id, path, title, content_hash, revision, line_ending) VALUES (?1,?2,?1,'h',1,'lf')", params![id, path]).unwrap();
        }
        let name = |i: usize| format!("blk{i}");
        let file = |i: usize| if i == 0 { "fa" } else { "fb" };
        for op in ops {
            // Errors are the expected refusal; a partial write is what must never happen.
            let _ = match op {
                Op::Insert { block, file: f, parent } => c.execute(
                    "INSERT INTO blocks(block_id, file_id, parent_id, kind, heading_path, byte_start, byte_end, ordinal) VALUES (?1,?2,?3,'paragraph','',0,1,0)",
                    params![name(block), file(f), parent.map(name)],
                ),
                Op::Reparent { block, parent } => c.execute(
                    "UPDATE blocks SET parent_id = ?2 WHERE block_id = ?1",
                    params![name(block), parent.map(name)],
                ),
            };
        }
        let rows: Vec<(String, String, Option<String>)> = c
            .prepare("SELECT block_id, file_id, parent_id FROM blocks").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
            .map(Result::unwrap).collect();
        let by_id: std::collections::HashMap<_, _> =
            rows.iter().map(|(b, f, p)| (b.clone(), (f.clone(), p.clone()))).collect();
        for (block, (f, _)) in &by_id {
            let mut cur = block.clone();
            for _ in 0..=by_id.len() {
                match by_id[&cur].1.clone() {
                    None => break,
                    Some(parent) => {
                        prop_assert_eq!(&by_id[&parent].0, f, "cross-file parent");
                        cur = parent;
                    }
                }
            }
            prop_assert!(by_id[&cur].1.is_none(), "cycle through {}", block);
        }
        let max_depth: Option<i64> = c.query_row("SELECT MAX(depth) FROM scope_ancestry", [], |r| r.get(0)).unwrap();
        prop_assert!(max_depth.unwrap_or(0) <= by_id.len() as i64);
    }

    /// `in_degree_distinct` and `in_edge_count` equal a direct count that excludes self-edges.
    #[test]
    fn relation_metrics_exclude_self_edges(
        edges in prop::collection::vec((0..3usize, 0..3usize, 0..2usize, prop::sample::select(vec!["authored","promoted","both"])), 0..30),
    ) {
        let c = db();
        let files = ["fa", "fb", "fc"];
        for (i, f) in files.iter().enumerate() {
            c.execute("INSERT INTO files(file_id, path, title, content_hash, revision, line_ending) VALUES (?1,?2,?1,'h',1,'lf')", params![f, format!("{i}.md")]).unwrap();
        }
        let preds = ["p", "q"];
        for (n, (s, t, p, origin)) in edges.iter().enumerate() {
            c.execute(
                "INSERT INTO relation_edges(assertion_key, predicate, source_file_id, source_scope_id, target_raw, target_file_id, origin) VALUES (?1,?2,?3,?3,'t',?4,?5)",
                params![format!("k{n}"), preds[*p], files[*s], files[*t], origin],
            ).unwrap();
        }
        for (ti, target) in files.iter().enumerate() {
            let incoming: Vec<&(usize, usize, usize, &str)> =
                edges.iter().filter(|(s, t, _, _)| *t == ti && *s != ti).collect();
            let distinct: std::collections::HashSet<_> = incoming.iter().map(|(s, _, p, _)| (*s, *p)).collect();
            let got: (i64, i64) = c.query_row(
                "SELECT in_degree_distinct, in_edge_count FROM note_link_metrics WHERE file_id = ?1",
                params![target], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            prop_assert_eq!(got, (distinct.len() as i64, incoming.len() as i64));
        }
    }

    /// Reordering siblings (rewriting `ordinal`) never touches relation edges or their
    /// catalog-origin qualifiers, because both key on `assertion_key`, not on position.
    #[test]
    fn reordering_blocks_keeps_assertions_anchored(perm in Just((0..5usize).collect::<Vec<_>>()).prop_shuffle()) {
        let c = db();
        c.execute("INSERT INTO files(file_id, path, title, content_hash, revision, line_ending) VALUES ('fa','a.md','a','h',1,'lf')", []).unwrap();
        for i in 0..5 {
            c.execute(
                "INSERT INTO blocks(block_id, file_id, parent_id, kind, heading_path, byte_start, byte_end, ordinal) VALUES (?1,'fa',NULL,'list_item','',0,1,?2)",
                params![format!("b{i}"), i as i64],
            ).unwrap();
            c.execute(
                "INSERT INTO relation_edges(assertion_key, predicate, source_file_id, source_scope_id, target_raw, origin) VALUES (?1,'p','fa',?2,'t','authored')",
                params![format!("anchor-{i}"), format!("b{i}")],
            ).unwrap();
            c.execute(
                "INSERT INTO assertion_qualifiers(assertion_key, edge_id, key, value_text, value_type, origin) VALUES (?1,NULL,'since',?2,'text','catalog')",
                params![format!("anchor-{i}"), format!("v{i}")],
            ).unwrap();
        }
        for (i, ord) in perm.iter().enumerate() {
            c.execute("UPDATE blocks SET ordinal = ?2 WHERE block_id = ?1", params![format!("b{i}"), *ord as i64]).unwrap();
        }
        let mismatched: i64 = c.query_row(
            "SELECT COUNT(*) FROM relation_edges e
             JOIN assertion_qualifiers q ON q.assertion_key = e.assertion_key
             WHERE q.value_text <> 'v' || substr(e.source_scope_id, 2)",
            [], |r| r.get(0)).unwrap();
        prop_assert_eq!(mismatched, 0);
        let joined: i64 = c.query_row(
            "SELECT COUNT(*) FROM relation_edges e JOIN assertion_qualifiers q ON q.assertion_key = e.assertion_key",
            [], |r| r.get(0)).unwrap();
        prop_assert_eq!(joined, 5);
    }
}
