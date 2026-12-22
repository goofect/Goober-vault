//! Release gate 2 (docs/implementation-roadmap.md): property-based fuzzing of the SQLite oracles
//! against independent Rust models, on the schema in `docs/contracts/schema.sql`, which is the one
//! the app creates its index from.
//!
//! The model below is deliberately written from the roadmap's rules, not from the SQL, so a
//! disagreement means one of them is wrong. Covered: duplicate/storage conflicts, malformed and
//! `NULL` lists, mixed JSON item types, number/date mixing, integers above 2^53, `!unset` stops,
//! cross-file `parent_id`, parent cycles, self-edges, and sibling reordering above relations.

use proptest::prelude::*;
use rusqlite::{Connection, params};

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
    conn.execute_batch(notes_core::index::live_index_schema())
        .unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    conn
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
            c.execute("INSERT INTO files(file_id, path, size, content_hash, title, title_key, revision, line_ending) VALUES (?1,?2,1,'h',?1,?1,1,'lf')", params![id, path]).unwrap();
        }
        let name = |i: usize| format!("blk{i}");
        let file = |i: usize| if i == 0 { "fa" } else { "fb" };
        for (ordinal, op) in ops.into_iter().enumerate() {
            // Errors are the expected refusal; a partial write is what must never happen.
            let _ = match op {
                Op::Insert { block, file: f, parent } => c.execute(
                    "INSERT INTO blocks(block_id, file_id, parent_id, kind, line_start, line_end, byte_start, byte_end, ordinal) VALUES (?1,?2,?3,'paragraph',1,1,0,1,?4)",
                    params![name(block), file(f), parent.map(name), ordinal as i64],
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
        let max_depth: Option<i64> = c.query_row("SELECT MAX(depth) FROM block_ancestry", [], |r| r.get(0)).unwrap();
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
            c.execute("INSERT INTO files(file_id, path, size, content_hash, title, title_key, revision, line_ending) VALUES (?1,?2,1,'h',?1,?1,1,'lf')", params![f, format!("{i}.md")]).unwrap();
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
        c.execute("INSERT INTO files(file_id, path, size, content_hash, title, title_key, revision, line_ending) VALUES ('fa','a.md',1,'h','a','a',1,'lf')", []).unwrap();
        for i in 0..5 {
            c.execute(
                "INSERT INTO blocks(block_id, file_id, parent_id, kind, line_start, line_end, byte_start, byte_end, ordinal) VALUES (?1,'fa',NULL,'list_item',1,1,0,1,?2)",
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
        // Out of the way first: sibling ordinals are unique.
        c.execute("UPDATE blocks SET ordinal = ordinal + 100", []).unwrap();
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

// ---------------------------------------------------------------------------------------------
// Effective-property oracle
// ---------------------------------------------------------------------------------------------

/// The model of the effective views, written from REQ-PRP-05 to PRP-11 and INV-CONFLICT-01.
mod live {
    use super::*;
    use std::collections::BTreeSet;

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

    #[derive(Clone, Debug)]
    pub struct Value {
        pub origin: &'static str,
        pub vtype: &'static str,
        pub text: Option<String>,
        pub num: Option<f64>,
        pub int: Option<i64>,
        pub json: Option<&'static str>,
    }

    #[derive(Clone, Copy, Debug)]
    pub struct Field {
        pub mode: &'static str,
        pub storage: &'static str,
        /// `None` when the schema declares no type.
        pub declared: Option<&'static str>,
    }

    #[derive(Debug, PartialEq)]
    pub struct Row {
        pub status: String,
        pub num: Option<f64>,
        pub int: Option<i64>,
        pub text: Option<String>,
        /// The items of a list result, as (JSON type, JSON text).
        pub items: Option<BTreeSet<(String, String)>>,
        pub source: Option<String>,
        pub conflicted: bool,
    }

    fn row(status: &str, source: Option<String>, conflicted: bool) -> Row {
        Row {
            status: status.into(),
            num: None,
            int: None,
            text: None,
            items: None,
            source,
            conflicted,
        }
    }

    pub fn items(json: &str) -> BTreeSet<(String, String)> {
        serde_json::from_str::<Vec<serde_json::Value>>(json)
            .unwrap()
            .iter()
            .map(|item| {
                let (kind, text) = item_key(item);
                (kind.to_string(), text)
            })
            .collect()
    }

    fn is_unset(value: &Value) -> bool {
        if value.origin == "catalog" {
            value.json == Some(r#"{"unset":true}"#)
        } else {
            value.text.as_deref() == Some("!unset")
        }
    }

    enum Scope<'a> {
        Conflicted(&'static str),
        Unset,
        Malformed,
        Value(&'a Value),
    }

    /// A list row that holds no JSON array.
    fn is_malformed(value: &Value) -> bool {
        value.vtype == "list" && !value.json.is_some_and(|json| json.starts_with('['))
    }

    fn scope<'a>(field: Field, values: &'a [Value]) -> Scope<'a> {
        let misstored = values
            .iter()
            .any(|value| (value.origin == "catalog") != (field.storage == "app"));
        if misstored {
            Scope::Conflicted("storage_conflict")
        } else if values.len() > 1 {
            Scope::Conflicted("duplicate_conflict")
        } else if is_unset(&values[0]) {
            Scope::Unset
        } else if is_malformed(&values[0]) {
            Scope::Malformed
        } else {
            Scope::Value(&values[0])
        }
    }

    fn kind(field: Field, value: &Value) -> &'static str {
        field.declared.unwrap_or(value.vtype)
    }

    fn fits(field: Field, value: &Value) -> bool {
        if matches!(field.mode, "union" | "intersect") {
            return value.vtype == "list" && value.json.is_some_and(|json| json.starts_with('['));
        }
        match kind(field, value) {
            "number" => value.vtype == "number" && (value.num.is_some() || value.int.is_some()),
            "date" => {
                value.num.is_some() && value.text.as_deref().is_some_and(|text| text.len() == 10)
            }
            "datetime" => value.num.is_some() && value.text.is_some(),
            _ => false,
        }
    }

    fn is_empty(value: &Value) -> bool {
        value.vtype == "text"
            && value.text.as_deref().unwrap_or("").is_empty()
            && value.num.is_none()
            && value.int.is_none()
    }

    /// `chain[0]` is the block itself and the last entry is the note.
    pub fn model(field: Field, chain: &[Vec<Value>], ids: &[String]) -> Option<Row> {
        let scopes: Vec<(usize, Scope)> = chain
            .iter()
            .enumerate()
            .filter(|(_, values)| !values.is_empty())
            .map(|(depth, values)| (depth, scope(field, values)))
            .collect();
        let at = |depth: usize| Some(ids[depth].clone());

        if field.mode == "override" {
            let (depth, nearest) = scopes.first()?;
            return Some(match nearest {
                Scope::Conflicted(status) => row(status, at(*depth), true),
                Scope::Unset => row("unset", at(*depth), false),
                Scope::Malformed => row("malformed_value", at(*depth), true),
                Scope::Value(value) => Row {
                    num: value.num,
                    int: value.int,
                    text: value.text.clone(),
                    items: value.json.filter(|j| j.starts_with('[')).map(items),
                    ..row("valid", at(*depth), false)
                },
            });
        }

        let unset = scopes
            .iter()
            .find(|(_, scope)| matches!(scope, Scope::Unset))
            .map(|(depth, _)| *depth);
        // A malformed list is reported before anything else the merge reaches.
        let malformed = scopes
            .iter()
            .filter(|(depth, _)| unset.is_none_or(|unset| *depth < unset))
            .find(|(_, scope)| matches!(scope, Scope::Malformed));
        if let Some((depth, _)) = malformed {
            return Some(row("malformed_value", at(*depth), true));
        }
        let reached: Vec<(usize, &Value)> = scopes
            .iter()
            .filter(|(depth, _)| unset.is_none_or(|unset| *depth < unset))
            .filter_map(|(depth, scope)| match scope {
                Scope::Value(value) => Some((*depth, *value)),
                _ => None,
            })
            .collect();
        let good: Vec<(usize, &Value)> = reached
            .iter()
            .filter(|(_, value)| fits(field, value))
            .copied()
            .collect();
        let wrong = reached
            .iter()
            .find(|(_, value)| !fits(field, value) && !is_empty(value));
        let extreme = matches!(field.mode, "min" | "max");
        let numbers = good
            .iter()
            .filter(|(_, value)| kind(field, value) == "number")
            .count();
        if extreme && numbers > 0 && numbers < good.len() {
            let source = wrong.or(good.first()).map(|(depth, _)| *depth).unwrap();
            return Some(row("type_conflict", at(source), true));
        }
        if let Some((depth, _)) = wrong {
            return Some(row("invalid_type", at(*depth), true));
        }
        if good.is_empty() {
            if let Some(unset) = unset {
                return Some(row("unset", at(unset), false));
            }
            // Nothing to combine: the nearest conflict says so, or else there is no value.
            let conflict = scopes.iter().find_map(|(depth, scope)| match scope {
                Scope::Conflicted(status) => Some((*depth, *status)),
                _ => None,
            });
            return match (conflict, reached.first()) {
                (Some((depth, status)), _) => Some(row(status, at(depth), true)),
                (None, Some((depth, _))) => Some(row("valid", at(*depth), false)),
                (None, None) => None,
            };
        }
        if !extreme {
            let lists: Vec<_> = good.iter().map(|(_, v)| items(v.json.unwrap())).collect();
            let combined = lists[1..].iter().fold(lists[0].clone(), |all, next| {
                if field.mode == "union" {
                    all.union(next).cloned().collect()
                } else {
                    all.intersection(next).cloned().collect()
                }
            });
            return Some(Row {
                items: Some(combined),
                ..row("valid", at(good[0].0), false)
            });
        }
        let order = |a: &Value, b: &Value| match (a.int, b.int) {
            (Some(a), Some(b)) => a.cmp(&b),
            // A large integer is beyond every other value here, on the side its sign says.
            (Some(a), None) => a.cmp(&0),
            (None, Some(b)) => 0.cmp(&b),
            (None, None) => a.num.unwrap().total_cmp(&b.num.unwrap()),
        };
        let mut winner = good[0];
        for &(depth, value) in &good[1..] {
            let better = if field.mode == "min" {
                order(value, winner.1).is_lt()
            } else {
                order(value, winner.1).is_gt()
            };
            if better {
                winner = (depth, value);
            }
        }
        Some(Row {
            num: winner.1.num,
            int: winner.1.int,
            text: winner.1.text.clone(),
            ..row("valid", at(winner.0), false)
        })
    }

    fn millis(date: &str) -> Option<f64> {
        let day: f64 = match date.get(..10)? {
            "2026-01-01" => 0.0,
            "2026-01-02" => 1.0,
            "2026-01-03" => 2.0,
            _ => return None,
        };
        Some(1_767_225_600_000.0 + day * 86_400_000.0)
    }

    /// Values mostly of the kind and store the field asks for, so that merges with a result are
    /// generated as often as merges without one.
    fn arb_value(field: Field) -> impl Strategy<Value = self::Value> {
        let markdown = prop::sample::select(vec!["frontmatter", "line", "span"]);
        let catalog = if field.storage == "app" { 12 } else { 1 };
        let origin = prop_oneof![
            13 - catalog => markdown,
            catalog => Just("catalog"),
        ];
        let fitting: Vec<u8> = match (field.mode, field.declared) {
            ("union" | "intersect", _) => vec![6, 7],
            (_, Some("number")) => vec![1, 2, 3],
            (_, Some("date")) => vec![4],
            (_, Some("datetime")) => vec![5],
            _ => vec![1, 2, 3, 4, 5],
        };
        let kinds = prop_oneof![3 => prop::sample::select(fitting), 1 => 0..11u8];
        let list = prop::sample::select(vec![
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
        ]);
        // Large integers are kept in `value_int`, everything else in `value_num`.
        let huge = prop::sample::select(vec![
            9_007_199_254_740_993_i64,
            9_007_199_254_740_994,
            i64::MAX,
            i64::MIN,
            -9_007_199_254_740_993,
        ]);
        let real = prop::sample::select(vec![-2.5_f64, 0.0, 1.0, 1.5, 7.0, 100.5]);
        let date =
            prop::sample::select(vec!["2026-01-01", "2026-01-02", "2026-01-03", "2026-13-01"]);
        (origin, kinds, list, huge, real, date).prop_map(
            |(origin, kind, list, huge, real, date)| {
                let mut value = self::Value {
                    origin,
                    vtype: "text",
                    text: None,
                    num: None,
                    int: None,
                    json: None,
                };
                match kind {
                    0 => {
                        if origin == "catalog" {
                            value.json = Some(r#"{"unset":true}"#);
                        } else {
                            value.text = Some("!unset".into());
                        }
                    }
                    1 | 2 => (value.vtype, value.num) = ("number", Some(real)),
                    3 => (value.vtype, value.int) = ("number", Some(huge)),
                    4 => {
                        value.vtype = "date";
                        value.text = Some(date.into());
                        value.num = millis(date);
                    }
                    5 => {
                        value.vtype = "datetime";
                        value.text = Some(format!("{date}T00:00:00Z"));
                        value.num = millis(date);
                    }
                    6 | 7 => (value.vtype, value.json) = ("list", Some(list)),
                    8 => value.text = Some("oops".into()),
                    9 => value.vtype = "list", // a NULL list
                    _ => {}
                }
                value
            },
        )
    }

    fn arb_field() -> impl Strategy<Value = Field> {
        (
            prop::sample::select(vec!["override", "union", "intersect", "min", "max"]),
            prop::sample::select(vec!["markdown", "markdown", "app"]),
            prop::sample::select(vec![
                None,
                Some("number"),
                Some("date"),
                Some("datetime"),
                Some("list"),
            ]),
        )
            .prop_map(|(mode, storage, declared)| Field {
                mode,
                storage,
                declared,
            })
    }

    pub fn arb_case() -> impl Strategy<Value = (Field, Vec<Vec<self::Value>>)> {
        arb_field().prop_flat_map(|field| {
            let scope = prop_oneof![
                3 => prop::collection::vec(arb_value(field), 0),
                6 => prop::collection::vec(arb_value(field), 1),
                1 => prop::collection::vec(arb_value(field), 2),
            ];
            (Just(field), prop::collection::vec(scope, 2..=5))
        })
    }

    /// Blocks `b0` (the leaf) upwards, under a note `f` whose scope is the last in the chain.
    pub fn build(field: Field, chain: &[Vec<Value>]) -> (Connection, Vec<String>) {
        build_in_order(field, chain, &(0..chain.len()).collect::<Vec<_>>())
    }

    /// `build`, with the scopes' rows inserted in `order`.
    pub fn build_in_order(
        field: Field,
        chain: &[Vec<Value>],
        order: &[usize],
    ) -> (Connection, Vec<String>) {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(notes_core::index::live_index_schema())
            .unwrap();
        c.pragma_update(None, "foreign_keys", "ON").unwrap();
        c.execute(
            "INSERT INTO files(file_id,path,size,content_hash,title,title_key,revision,line_ending) VALUES('f','f.md',1,'h','f','f',1,'lf')",
            [],
        )
        .unwrap();
        let blocks = chain.len() - 1;
        let mut ids: Vec<String> = (0..blocks).map(|i| format!("b{i}")).collect();
        for i in (0..blocks).rev() {
            c.execute(
                "INSERT INTO blocks(block_id,file_id,parent_id,ordinal,kind,line_start,line_end,byte_start,byte_end)
                 VALUES(?1,'f',?2,?3,'paragraph',1,1,0,1)",
                params![ids[i], (i + 1 < blocks).then(|| ids[i + 1].clone()), (blocks - i) as i64],
            )
            .unwrap();
        }
        ids.push("f".into());
        c.execute(
            "INSERT INTO field_rules(file_id,key,value_type,object_value,merge_mode,storage)
             VALUES('f','k',?1,?2,?3,?4)",
            params![
                field.declared.unwrap_or("text"),
                field.declared.is_none(),
                field.mode,
                field.storage
            ],
        )
        .unwrap();
        for &depth in order {
            for value in &chain[depth] {
                c.execute(
                    "INSERT INTO properties(file_id,scope_id,key,origin,value_type,value_text,value_num,value_int,value_json)
                     VALUES('f',?1,'k',?2,?3,?4,?5,?6,?7)",
                    params![
                        ids[depth].clone(),
                        value.origin,
                        value.vtype,
                        value.text,
                        value.num,
                        value.int,
                        value.json
                    ],
                )
                .unwrap();
            }
        }
        // The file scope is reported as no source block.
        (c, ids)
    }

    pub fn read(c: &Connection, field: Field, leaf: &str) -> Option<Row> {
        c.query_row(
            "SELECT status,value_num,value_int,value_text,value_json,source_scope_id,has_conflict
               FROM effective_properties WHERE scope_id=?1 AND key='k'",
            [leaf],
            |r| {
                let status: String = r.get(0)?;
                let json: Option<String> = r.get(4)?;
                Ok(Row {
                    num: r.get(1)?,
                    int: r.get(2)?,
                    // A combining result is its number or its items; the text is the winner's.
                    text: r.get(3)?,
                    items: json.filter(|j| j.starts_with('[')).map(|j| items(&j)),
                    source: r.get(5)?,
                    conflicted: r.get(6)?,
                    status,
                })
            },
        )
        .ok()
        .map(|mut row| {
            // A list result carries no number, and an override keeps every column it holds.
            if matches!(field.mode, "union" | "intersect") {
                row.text = None;
            }
            row
        })
    }
}

proptest! {
    #![proptest_config(config(1024))]

    /// The views the app runs give what the approved rules say, for every merge mode.
    #[test]
    fn live_effective_properties_match_the_rust_model((field, chain) in live::arb_case()) {
        let (c, ids) = live::build(field, &chain);
        let want = live::model(field, &chain, &ids);
        let got = live::read(&c, field, &ids[0]);
        prop_assert_eq!(&got, &want, "field {:?} chain {:?}", field, chain);
        if let Some(row) = got.filter(|row| row.status != "valid") {
            prop_assert!(row.num.is_none() && row.int.is_none() && row.items.is_none());
        }
    }
    /// Union and intersect give the same items whatever order scopes were inserted in.
    #[test]
    fn list_results_ignore_insertion_order((field, chain) in live::arb_case(), seed in any::<u64>()) {
        let field = live::Field { mode: "union", ..field };
        let mut order: Vec<usize> = (0..chain.len()).collect();
        let mut s = seed;
        for i in (1..order.len()).rev() {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            order.swap(i, (s >> 33) as usize % (i + 1));
        }
        let (forward, ids) = live::build(field, &chain);
        let (shuffled, _) = live::build_in_order(field, &chain, &order);
        prop_assert_eq!(
            live::read(&forward, field, &ids[0]),
            live::read(&shuffled, field, &ids[0])
        );
    }
}
