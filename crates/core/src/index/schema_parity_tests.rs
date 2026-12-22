//! How far the live index schema is from `docs/contracts/schema.sql` (REQ-STO-25;
//! docs/adr/A014). The two are allowed to differ only where A014 lists it. A new
//! difference, or a closed one, fails the test, so that list is always the real gap.

use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// SQL without comments, with one space between tokens and lower case outside string literals,
/// so that only a change of meaning or naming shows.
fn normalize(sql: &str) -> String {
    let mut tokens = Vec::<String>::new();
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        if c == '-' && chars.peek() == Some(&'-') {
            for next in chars.by_ref() {
                if next == '\n' {
                    break;
                }
            }
        } else if c == '\'' {
            let mut literal = String::from(c);
            for next in chars.by_ref() {
                literal.push(next);
                if next == '\'' {
                    break;
                }
            }
            tokens.push(literal);
        } else if c.is_alphanumeric() || c == '_' {
            let mut word = c.to_lowercase().to_string();
            while let Some(&next) = chars.peek() {
                if !next.is_alphanumeric() && next != '_' {
                    break;
                }
                word.extend(next.to_lowercase());
                chars.next();
            }
            tokens.push(word);
        } else {
            tokens.push(c.to_string());
        }
    }
    tokens.join(" ")
}

/// The body of every `CHECK (...)` in a table's normalized SQL.
fn checks(sql: &str) -> BTreeSet<String> {
    let tokens: Vec<&str> = sql.split(' ').collect();
    let mut out = BTreeSet::new();
    for start in 0..tokens.len() {
        if tokens[start] != "check" {
            continue;
        }
        let mut depth = 0;
        for end in start + 1..tokens.len() {
            match tokens[end] {
                "(" => depth += 1,
                ")" => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                out.insert(tokens[start + 2..end].join(" "));
                break;
            }
        }
    }
    out
}

fn texts(conn: &Connection, sql: &str) -> Vec<Vec<String>> {
    let mut statement = conn.prepare(sql).unwrap();
    let width = statement.column_count();
    statement
        .query_map([], |row| {
            (0..width)
                .map(|i| {
                    row.get::<_, rusqlite::types::Value>(i)
                        .map(|value| match value {
                            rusqlite::types::Value::Text(text) => text,
                            rusqlite::types::Value::Integer(number) => number.to_string(),
                            _ => "-".into(),
                        })
                })
                .collect()
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// `(kind, name)` to normalized SQL, for every object a schema declares itself.
fn objects(conn: &Connection) -> BTreeMap<(String, String), String> {
    texts(
        conn,
        "SELECT type,name,sql FROM sqlite_master
          WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'note_fts_%'",
    )
    .into_iter()
    .map(|row| ((row[0].clone(), row[1].clone()), normalize(&row[2])))
    .collect()
}

fn columns(conn: &Connection, table: &str) -> Vec<(String, String)> {
    texts(conn, &format!("PRAGMA table_xinfo({table})"))
        .into_iter()
        .map(|row| {
            let definition = format!(
                "{} notnull={} default={} pk={} hidden={}",
                row[2], row[3], row[4], row[5], row[6]
            );
            (row[1].clone(), definition)
        })
        .collect()
}

/// Foreign keys and uniqueness rules, described by what they constrain.
fn keys(conn: &Connection, table: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut foreign = BTreeMap::<String, (Vec<String>, Vec<String>, String)>::new();
    for row in texts(conn, &format!("PRAGMA foreign_key_list({table})")) {
        let entry = foreign.entry(row[0].clone()).or_default();
        entry.0.push(row[3].clone());
        entry.1.push(row[4].clone());
        entry.2 = format!("{} on update {} on delete {}", row[2], row[5], row[6]);
    }
    for (from, to, rest) in foreign.into_values() {
        out.insert(format!("foreign key {from:?} to {to:?} {rest}"));
    }
    for row in texts(conn, &format!("PRAGMA index_list({table})")) {
        // Indexes made by `CREATE INDEX` are compared by their SQL.
        if row[3] == "c" {
            continue;
        }
        let indexed: Vec<String> = texts(conn, &format!("PRAGMA index_info({})", row[1]))
            .into_iter()
            .map(|column| column[2].clone())
            .collect();
        out.insert(format!("unique {indexed:?}"));
    }
    out
}

fn short_hash(sql: &str) -> String {
    blake3::hash(sql.as_bytes()).to_hex()[..12].to_string()
}

/// One line for each way the two schemas differ.
fn differences() -> Vec<String> {
    let live = Connection::open_in_memory().unwrap();
    live.execute_batch(SCHEMA).unwrap();
    let contract = Connection::open_in_memory().unwrap();
    contract
        .execute_batch(include_str!("../../../../docs/contracts/schema.sql"))
        .unwrap();
    let (mine, theirs) = (objects(&live), objects(&contract));
    let names: BTreeSet<_> = mine.keys().chain(theirs.keys()).collect();
    let mut out = Vec::new();
    for key @ (kind, name) in names {
        let subject = format!("{kind} {name}");
        let (have, wanted) = match (mine.get(key), theirs.get(key)) {
            (Some(have), Some(wanted)) => (have, wanted),
            (Some(_), None) => {
                out.push(format!("{subject}: only in the live index"));
                continue;
            }
            _ => {
                out.push(format!("{subject}: only in the contract"));
                continue;
            }
        };
        let table = kind == "table" && !have.starts_with("create virtual");
        if kind == "view" || table {
            let (have, wanted) = (columns(&live, name), columns(&contract, name));
            for (column, definition) in &wanted {
                match have.iter().find(|(other, _)| other == column) {
                    None => out.push(format!("{subject}: contract-only column {column}")),
                    // A view's columns take their types from its query, compared below.
                    Some((_, other)) if table && other != definition => out.push(format!(
                        "{subject}: column {column} is `{other}`, contract `{definition}`"
                    )),
                    Some(_) => {}
                }
            }
            for (column, _) in &have {
                if !wanted.iter().any(|(other, _)| other == column) {
                    out.push(format!("{subject}: live-only column {column}"));
                }
            }
        }
        if table {
            for (side, have, wanted) in [
                ("check", checks(have), checks(wanted)),
                ("rule", keys(&live, name), keys(&contract, name)),
            ] {
                for item in wanted.difference(&have) {
                    out.push(format!("{subject}: contract-only {side} {item}"));
                }
                for item in have.difference(&wanted) {
                    out.push(format!("{subject}: live-only {side} {item}"));
                }
            }
            let without_rowid = |sql: &str| sql.ends_with("without rowid");
            if without_rowid(have) != without_rowid(wanted) {
                out.push(format!("{subject}: WITHOUT ROWID differs"));
            }
        } else if have != wanted {
            // Both texts are pinned, so a change to either one shows.
            out.push(format!(
                "{subject}: SQL differs (live {}, contract {})",
                short_hash(have),
                short_hash(wanted)
            ));
        }
    }
    out
}

/// Every difference left, as the `text` block in A014. Closing one means deleting its line.
const A014: &str = include_str!("../../../../docs/adr/A014-live-index-vs-contract.md");

#[test]
fn the_live_schema_differs_from_the_contract_only_where_a014_says() {
    let found = differences();
    let known: Vec<&str> = A014
        .lines()
        .skip_while(|line| *line != "```text")
        .skip(1)
        .take_while(|line| *line != "```")
        .collect();
    let new: Vec<_> = found
        .iter()
        .filter(|line| !known.contains(&line.as_str()))
        .collect();
    let closed: Vec<_> = known
        .iter()
        .filter(|line| !found.iter().any(|other| other == *line))
        .collect();
    assert!(
        new.is_empty() && closed.is_empty(),
        "the live index and docs/contracts/schema.sql differ in a way docs/adr/A014 does not list.\n\
         Update its list.\nNot listed:\n{new:#?}\nListed but gone:\n{closed:#?}"
    );
}

/// The comparison itself notices the kinds of drift that names alone miss.
#[test]
fn normalized_sql_keeps_meaning_and_drops_layout() {
    assert_eq!(
        normalize("CHECK( a IN ('X','y') ) -- why\n"),
        normalize("check(a in ('X', 'y'))")
    );
    assert_ne!(normalize("a IN ('X')"), normalize("a IN ('x')"));
    assert_ne!(normalize("a<=1"), normalize("a<1"));
    assert_eq!(
        checks(&normalize("t(a INT CHECK (a > (1)), CHECK(a<>2))")),
        BTreeSet::from(["a > ( 1 )".to_string(), "a < > 2".to_string()])
    );
}
