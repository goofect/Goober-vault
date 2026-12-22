//! Merge rules checked on a real vault opened through `VaultSession`, so what is tested is the
//! live index the app runs (REQ-PRP-07, REQ-PRP-10, REQ-PRP-11).

use super::*;
use crate::metadata::EffectiveProperty;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use std::fs;

const TODAY: &str = "2026-01-01";
/// 2^53 and 2^53 + 1 round to the same double, so only an integer comparison tells them apart.
const SAFE: i64 = 9_007_199_254_740_992;
const BIG: i64 = 9_007_199_254_740_993;

struct Opened {
    _dir: tempfile::TempDir,
    index_dir: tempfile::TempDir,
    session: VaultSession,
}

/// A vault holding one schema over every note, one note `Alpha.md`, and a plain `Beta.md`.
fn open_vault(properties: &str, alpha: &str) -> Opened {
    let dir = tempfile::tempdir().unwrap();
    let schemas = dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
        schemas.join("fixture.schema.json"),
        format!(
            r#"{{"$id":"fixture","x-notes":{{"match":[{{"folder":"**"}}]}},"properties":{properties}}}"#
        ),
    )
    .unwrap();
    fs::write(dir.path().join("Alpha.md"), alpha).unwrap();
    fs::write(dir.path().join("Beta.md"), "text\n").unwrap();
    let index_dir = tempfile::tempdir().unwrap();
    let session = VaultSession::open(dir.path(), index_dir.path(), |_| {})
        .unwrap_or_else(|error| panic!("the vault must open: {error}"));
    Opened {
        _dir: dir,
        index_dir,
        session,
    }
}

impl Opened {
    fn heading(&self) -> String {
        self.session
            .blocks("Alpha.md")
            .unwrap()
            .blocks
            .into_iter()
            .find(|block| block.heading_path.as_deref() == Some("Item"))
            .expect("the heading is indexed")
            .block
            .block_id
    }

    /// What the Host sends for one key on the heading.
    fn property(&self, key: &str) -> EffectiveProperty {
        self.session
            .effective_properties(&self.heading(), TODAY)
            .unwrap()
            .into_iter()
            .find(|property| property.key == key)
            .unwrap_or_else(|| panic!("no effective property {key}"))
    }

    fn index(&self) -> Connection {
        let path = find_index(self.index_dir.path()).expect("the session wrote its index");
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
    }

    /// `(value_num, value_int)` for one key on the heading, from a live view or cache.
    fn numbers(&self, table: &str, key: &str) -> (Option<f64>, Option<i64>) {
        self.index()
            .query_row(
                &format!("SELECT value_num,value_int FROM {table} WHERE scope_id=?1 AND key=?2"),
                [self.heading().as_str(), key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    }
}

fn find_index(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    fs::read_dir(dir).unwrap().find_map(|entry| {
        let path = entry.unwrap().path();
        if path.is_dir() {
            find_index(&path)
        } else {
            path.ends_with("index.sqlite").then_some(path)
        }
    })
}

/// The view, the cache, the resolver and the Host JSON all hold `expected` exactly.
fn assert_exact(opened: &Opened, expected: i64) {
    let stored = if expected.unsigned_abs() > SAFE.unsigned_abs() {
        (None, Some(expected))
    } else {
        (Some(expected as f64), None)
    };
    for table in ["effective_properties", "cache_effective_properties"] {
        assert_eq!(opened.numbers(table, "total"), stored, "{table}");
    }
    let property = opened.property("total");
    let sent: Value = serde_json::to_value(&property).unwrap()["value"].clone();
    if expected.unsigned_abs() > SAFE.unsigned_abs() {
        assert_eq!(property.value, Some(json!(expected)), "resolver");
        assert_eq!(sent, json!(expected.to_string()), "Host JSON");
    } else {
        // Up to 2^53 a stored number reads back as a double, which holds it exactly.
        let value = property.value.as_ref().and_then(Value::as_f64);
        assert_eq!(value, Some(expected as f64), "resolver");
        assert_eq!(sent.as_f64(), Some(expected as f64), "Host JSON");
    }
}

fn total(mode: &str) -> String {
    format!(r#"{{"total":{{"type":"number","x-notes":{{"merge":"{mode}"}}}}}}"#)
}

fn scopes(file: &str, heading: &str) -> String {
    format!("---\ntotal: {file}\n---\n## Item\ntotal:: {heading}\n")
}

/// REQ-PRP-11: a vault with a large number in a `min` or `max` field opens and keeps it exactly,
/// whether the file or the heading holds it.
#[test]
fn a_big_integer_in_a_min_or_max_field_is_merged_exactly() {
    for (mode, file, heading, expected) in [
        ("max", BIG, SAFE, BIG),
        ("max", SAFE, BIG, BIG),
        ("min", BIG, SAFE, SAFE),
        ("min", SAFE, BIG, SAFE),
        ("max", -BIG, -SAFE, -SAFE),
        ("min", -BIG, -SAFE, -BIG),
        ("min", -SAFE, -BIG, -BIG),
        ("min", BIG, BIG + 1, BIG),
        ("max", i64::MAX, i64::MAX - 1, i64::MAX),
    ] {
        let opened = open_vault(
            &total(mode),
            &scopes(&file.to_string(), &heading.to_string()),
        );
        eprintln!("{mode} of {file} and {heading}");
        assert_exact(&opened, expected);
    }
}

/// REQ-PRP-11: a large integer compares exactly against a decimal.
#[test]
fn a_big_integer_compares_exactly_with_a_decimal() {
    let alpha = scopes("9007199254740993", "9007199254740992.0");
    assert_exact(&open_vault(&total("max"), &alpha), BIG);
}

/// REQ-PRP-11: a note whose only value is large, in the file or in a heading, opens.
#[test]
fn a_single_big_integer_in_a_combining_field_opens() {
    for mode in ["min", "max"] {
        for alpha in [
            "---\ntotal: 9007199254740993\n---\n## Item\ntext\n",
            "## Item\ntotal:: 9007199254740993\n",
        ] {
            let opened = open_vault(&total(mode), alpha);
            assert_exact(&opened, BIG);
        }
    }
}

/// REQ-PRP-11: an inherited value under `override` is exact in the views too.
#[test]
fn an_inherited_big_integer_stays_exact_under_override() {
    let opened = open_vault(
        r#"{"total":{"type":"number"}}"#,
        "---\ntotal: 9007199254740993\n---\n## Item\ntext\n",
    );
    assert_exact(&opened, BIG);
}

/// The live view's `(status, value is absent, has_conflict)` for one key on the heading.
fn view_row(opened: &Opened, key: &str) -> (String, bool, bool) {
    opened
        .index()
        .query_row(
            "SELECT status,value_text IS NULL AND value_num IS NULL AND value_int IS NULL
                    AND value_json IS NULL,has_conflict
               FROM effective_properties WHERE scope_id=?1 AND key=?2",
            [opened.heading().as_str(), key],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap()
}

/// The view, the cache and the Host all report `status` and give no value.
fn assert_no_value(opened: &Opened, key: &str, status: &str) {
    let property = opened.property(key);
    assert_eq!(property.value, None, "Host value");
    assert!(property.conflicted, "Host conflicted");
    assert_eq!(property.conflict_kind.as_deref(), Some(status), "Host kind");
    assert_eq!(view_row(opened, key), (status.into(), true, true), "view");
    let cached: (bool, bool) = opened
        .index()
        .query_row(
            "SELECT value_text IS NULL AND value_num IS NULL AND value_int IS NULL
                    AND value_json IS NULL,has_conflict
               FROM cache_effective_properties WHERE scope_id=?1 AND key=?2",
            [opened.heading().as_str(), key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(cached, (true, true), "cache");
}

fn field(declaration: &str, mode: &str) -> String {
    format!(r#"{{"total":{{{declaration}"x-notes":{{"merge":"{mode}"}}}}}}"#)
}

/// REQ-PRP-07: one wrong-typed scope gives `invalid_type` and no value in every combining mode,
/// wherever it sits.
#[test]
fn a_wrong_typed_scope_is_an_invalid_type_in_the_live_app() {
    for (declaration, mode, good, bad) in [
        (r#""type":"array","#, "union", "[Alpha]", "oops"),
        (r#""type":"array","#, "intersect", "[Alpha]", "oops"),
        (r#""type":"number","#, "min", "3", "oops"),
        (r#""type":"number","#, "max", "3", "oops"),
        ("", "max", "3", "oops"),
        (
            r#""type":"string","format":"date","#,
            "min",
            "2024-01-01",
            "7",
        ),
    ] {
        for (file, heading) in [(good, bad), (bad, good)] {
            eprintln!("{mode}: file {file}, heading {heading}");
            let opened = open_vault(&field(declaration, mode), &scopes(file, heading));
            assert_no_value(&opened, "total", "invalid_type");
        }
    }
}

/// REQ-PRP-07: a single wrong-typed value is reported too, and a default does not fill in.
#[test]
fn a_lone_wrong_typed_value_is_an_invalid_type() {
    for declaration in [r#""type":"number","#, r#""type":"number","default":1,"#] {
        let opened = open_vault(&field(declaration, "max"), "## Item\ntotal:: oops\n");
        assert_no_value(&opened, "total", "invalid_type");
    }
}

/// REQ-PRP-07: `!unset` ends the walk, so a wrong value beyond it is not reached.
#[test]
fn a_wrong_typed_value_beyond_unset_is_not_reached() {
    let opened = open_vault(
        &field(r#""type":"number","#, "max"),
        &scopes("oops", "!unset"),
    );
    assert_eq!(view_row(&opened, "total"), ("unset".into(), true, false));
    assert!(!opened.property("total").conflicted);
}

/// REQ-PRP-10: `min` and `max` over mixed numbers and dates is a type conflict.
#[test]
fn mixed_numbers_and_dates_are_a_type_conflict_in_the_live_app() {
    for mode in ["min", "max"] {
        for (file, heading) in [("5", "2024-01-01"), ("2024-01-01", "5")] {
            let opened = open_vault(&field("", mode), &scopes(file, heading));
            assert_no_value(&opened, "total", "type_conflict");
        }
    }
}

/// REQ-PRP-09: a conflicted scope still adds nothing and the rest combine.
#[test]
fn a_conflicted_scope_is_skipped_and_the_rest_combine() {
    let opened = open_vault(
        &field(r#""type":"number","#, "max"),
        "---\ntotal: 3\n---\n## Item\ntotal:: 5\ntotal:: 9\n",
    );
    assert_eq!(view_row(&opened, "total"), ("valid".into(), false, false));
    assert!(!opened.property("total").conflicted);
}

/// An empty value is not a value of the wrong type: the scope adds nothing and the rest combine,
/// as `docs/spec/properties-and-schemas.md` says of `null` and empty values.
#[test]
fn an_empty_value_adds_nothing_to_a_merge() {
    for (declaration, mode, good) in [
        (r#""type":"array","#, "union", "[Alpha]"),
        (r#""type":"number","#, "max", "3"),
    ] {
        for empty in ["null", "\"\""] {
            let opened = open_vault(&field(declaration, mode), &scopes(good, empty));
            assert_eq!(view_row(&opened, "total"), ("valid".into(), false, false));
            assert!(!opened.property("total").conflicted, "{mode} {empty}");
        }
    }
}

/// REQ-PRP-10: a type conflict points at a scope that holds one of the values, not at a nearer
/// empty one, and the view and the Host agree on it.
#[test]
fn a_type_conflict_does_not_point_at_an_empty_scope() {
    let opened = open_vault(
        &field("", "min"),
        "---\ntotal: 5\n---\n## Item\ntotal:: 2024-01-01\n### Part\ntotal:: null\n",
    );
    let part = opened
        .session
        .blocks("Alpha.md")
        .unwrap()
        .blocks
        .into_iter()
        .find(|block| block.heading_path.as_deref() == Some("Item#Part"))
        .expect("the nested heading is indexed")
        .block
        .block_id;
    let view: Option<String> = opened
        .index()
        .query_row(
            "SELECT source_scope_id FROM effective_properties WHERE scope_id=?1 AND key='total'",
            [part.as_str()],
            |row| row.get(0),
        )
        .unwrap();
    let sent = opened
        .session
        .effective_properties(&part, TODAY)
        .unwrap()
        .into_iter()
        .find(|property| property.key == "total")
        .unwrap();
    assert_eq!(view, Some(opened.heading()), "view");
    assert_eq!(sent.source_block_id, Some(opened.heading()), "Host");
}

/// Under `override` a value of the wrong type is what it is, so the cache the queries read holds
/// it as the view does.
#[test]
fn a_wrong_typed_override_value_stays_in_the_cache() {
    let opened = open_vault(
        r#"{"total":{"type":"string","format":"date"}}"#,
        "## Item\ntotal:: 3\n",
    );
    for table in ["effective_properties", "cache_effective_properties"] {
        assert_eq!(opened.numbers(table, "total"), (Some(3.0), None), "{table}");
    }
}

mod parity {
    use super::*;
    use proptest::prelude::*;

    /// One authored value, as it is written after `total:` or `total::`.
    fn arb_value() -> impl Strategy<Value = &'static str> {
        prop::sample::select(vec![
            "3",
            "7",
            "2.5",
            "9007199254740992",
            "9007199254740993",
            "2024-01-01",
            "2024-02-01",
            "\"2024-01-01T00:30:00+01:00\"",
            "[Alpha]",
            "[Alpha, Beta]",
            "oops",
            "null",
            "!unset",
        ])
    }

    fn arb_field() -> impl Strategy<Value = String> {
        (
            prop::sample::select(vec!["override", "union", "intersect", "min", "max"]),
            prop::sample::select(vec![
                "",
                r#""type":"number","#,
                r#""type":"string","format":"date","#,
                r#""type":"array","#,
            ]),
        )
            .prop_map(|(mode, declaration)| field(declaration, mode))
    }

    /// The note's front matter, a heading and a nested heading, each with up to two values.
    fn arb_alpha() -> impl Strategy<Value = String> {
        let lines = || {
            prop_oneof![
                2 => prop::collection::vec(arb_value(), 0),
                6 => prop::collection::vec(arb_value(), 1),
                1 => prop::collection::vec(arb_value(), 2),
            ]
        };
        (prop::option::of(arb_value()), lines(), lines()).prop_map(|(file, outer, inner)| {
            let mut alpha = String::new();
            if let Some(file) = file {
                alpha.push_str(&format!("---\ntotal: {file}\n---\n"));
            }
            alpha.push_str("## Item\ntext\n");
            for value in outer {
                alpha.push_str(&format!("total:: {value}\n"));
            }
            alpha.push_str("\n### Part\ntext\n");
            for value in inner {
                alpha.push_str(&format!("total:: {value}\n"));
            }
            alpha
        })
    }

    /// `(absent, has_conflict, source)` for every block, from one live table.
    fn rows(opened: &Opened, table: &str) -> Vec<(String, bool, bool, Option<String>)> {
        let index = opened.index();
        let mut statement = index
            .prepare(&format!(
                "SELECT scope_id,
                        value_text IS NULL AND value_num IS NULL AND value_int IS NULL
                          AND value_json IS NULL,
                        has_conflict,
                        CASE WHEN source_scope_id IN (SELECT file_id FROM files) THEN NULL ELSE source_scope_id END
                   FROM {table} WHERE key='total' ORDER BY scope_id"
            ))
            .unwrap();
        statement
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .unwrap()
            .map(|row| row.unwrap())
            .collect()
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 96,
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        /// The views, the cache the queries read and the values the Host sends agree on every
        /// block of a real vault, whatever is written (REQ-PRP-07, REQ-PRP-10, REQ-PRP-11).
        #[test]
        fn the_views_the_cache_and_the_host_agree(properties in arb_field(), alpha in arb_alpha()) {
            let opened = open_vault(&properties, &alpha);
            let view = rows(&opened, "effective_properties");
            let cache = rows(&opened, "cache_effective_properties");
            prop_assert_eq!(&view, &cache, "{} {}", properties, alpha);
            for (target, absent, conflicted, source) in view {
                let sent = opened
                    .session
                    .effective_properties(&target, TODAY)
                    .unwrap()
                    .into_iter()
                    .find(|property| property.key == "total")
                    .unwrap();
                prop_assert_eq!(
                    (
                        // An empty value reaches the Host as `null`, which no column holds.
                        sent.value.as_ref().is_none_or(Value::is_null),
                        sent.conflicted,
                        sent.source_block_id
                    ),
                    (absent, conflicted, source),
                    "{} {}", properties, alpha
                );
            }
        }
    }
}
