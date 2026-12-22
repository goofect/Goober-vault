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
                &format!("SELECT value_num,value_int FROM {table} WHERE target_id=?1 AND key=?2"),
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
    for (mode, file, heading) in [("max", "9007199254740993", "9007199254740992.0")] {
        let opened = open_vault(&total(mode), &scopes(file, heading));
        assert_exact(&opened, BIG);
    }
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
