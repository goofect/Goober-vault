//! `cache_inferred_edges`: edges implied by the declared predicate rules (roadmap section 7
//! stage 3, O2). The rules come from `predicate_rules`, which is filled from
//! `.notes-app/predicates.json` and schema mirrors; nothing here names a predicate.
//!
//! Inferred rows are keyed by entity id, never counted in link metrics, and never include a
//! stored edge or a self edge. Stored edges are the authored and promoted rows of
//! `relation_edge_sources` whose target resolves to a note.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use rusqlite::{Transaction, params};

/// One declared predicate rule, as `predicate_rules` holds it.
#[derive(Debug, Clone)]
pub(super) struct Rule {
    pub name: String,
    pub inverse: Option<String>,
    pub symmetric: bool,
    pub transitive: bool,
    pub max_depth: i64,
}

type Stored = BTreeSet<(String, String, String)>;

/// `(predicate, source entity, target entity, rule kind, rule id)` to `(depth, derivation)`.
type Derived = BTreeMap<(String, String, String, String, String), (i64, String)>;

pub(super) fn derive(rules: &[Rule], stored: &Stored) -> Derived {
    let mut out = Derived::new();
    let mut add = |predicate: &str,
                   source: &str,
                   target: &str,
                   kind: &str,
                   rule: &str,
                   depth,
                   trace: String| {
        out.entry((
            predicate.to_string(),
            source.to_string(),
            target.to_string(),
            kind.to_string(),
            rule.to_string(),
        ))
        .or_insert((depth, trace));
    };
    let exists =
        |p: &str, s: &str, o: &str| stored.contains(&(p.to_string(), s.to_string(), o.to_string()));
    for rule in rules {
        let edges = stored.iter().filter(|(p, _, _)| *p == rule.name);
        for (p, s, o) in edges {
            let via = serde_json::json!({"predicate": p, "source": s, "target": o});
            if rule.symmetric && !exists(p, o, s) {
                add(
                    p,
                    o,
                    s,
                    "symmetric",
                    &rule.name,
                    1,
                    serde_json::json!({"rule": "symmetric", "via": via}).to_string(),
                );
            }
            if let Some(inverse) = rule
                .inverse
                .as_deref()
                .filter(|inverse| *inverse != rule.name)
                && !exists(inverse, o, s)
            {
                add(
                    inverse,
                    o,
                    s,
                    "inverse",
                    &rule.name,
                    1,
                    serde_json::json!({"rule": "inverse", "via": via}).to_string(),
                );
            }
        }
        if rule.transitive {
            let mut next: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
            for (p, s, o) in stored {
                if *p == rule.name {
                    next.entry(s).or_default().push(o);
                }
            }
            for source in next.keys() {
                // Breadth-first, so the first time a target is reached is its shortest depth.
                let mut parent: BTreeMap<&str, (&str, i64)> = BTreeMap::new();
                let mut queue = VecDeque::from([(*source, 0_i64)]);
                while let Some((node, depth)) = queue.pop_front() {
                    if depth >= rule.max_depth {
                        continue;
                    }
                    for target in next.get(node).into_iter().flatten() {
                        if target == source || parent.contains_key(target) {
                            continue;
                        }
                        parent.insert(target, (node, depth + 1));
                        queue.push_back((target, depth + 1));
                    }
                }
                for (target, (_, depth)) in &parent {
                    if *depth < 2 || exists(&rule.name, source, target) {
                        continue;
                    }
                    let mut path = vec![*target];
                    let mut at = *target;
                    while let Some((before, _)) = parent.get(at) {
                        path.push(before);
                        at = before;
                    }
                    path.reverse();
                    add(&rule.name, source, target, "transitive", &rule.name, *depth, serde_json::json!({"rule": "transitive", "predicate": rule.name, "path": path}).to_string());
                }
            }
        }
    }
    out
}

/// Rebuilds `cache_inferred_edges` from the stored relation edges.
pub(super) fn refresh_inferred_edges(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    let rules = {
        let mut stmt = tx.prepare_cached(
            "SELECT name, inverse, symmetric, transitive, max_depth FROM predicate_rules ORDER BY name",
        )?;
        stmt.query_map([], |row| {
            Ok(Rule {
                name: row.get(0)?,
                inverse: row.get(1)?,
                symmetric: row.get::<_, i64>(2)? != 0,
                transitive: row.get::<_, i64>(3)? != 0,
                max_depth: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    tx.execute("DELETE FROM cache_inferred_edges", [])?;
    if rules.is_empty() {
        return Ok(());
    }
    let stored: Stored = {
        let mut stmt = tx.prepare_cached(
            "SELECT DISTINCT e.predicate, s.file_id, t.file_id
               FROM relation_edge_sources e
               JOIN files s ON s.path = e.source_path
               JOIN files t ON t.path = e.target_path
              WHERE s.file_id <> t.file_id",
        )?;
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut insert = tx.prepare_cached(
        "INSERT INTO cache_inferred_edges(predicate, source_entity_id, target_entity_id, depth, rule_kind, rule_id, derivation_json)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for ((predicate, source, target, kind, rule), (depth, trace)) in derive(&rules, &stored) {
        insert.execute(params![predicate, source, target, depth, kind, rule, trace])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::Rule;
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;

    /// A small deterministic generator, so a failing run can be replayed from its seed.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self, bound: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 33) as usize) % bound
        }
    }

    const NOTES: usize = 7;
    const PREDICATES: &str = r#"{
        "peer":{"symmetric":true},
        "part":{"transitive":true,"max_depth":3},
        "up":{"inverse":"down"},
        "link_to":{}
    }"#;

    fn name(i: usize) -> String {
        format!("n{i}")
    }

    fn write_notes(
        dir: &std::path::Path,
        edges: &BTreeSet<(usize, &'static str, usize)>,
        gone: &BTreeSet<usize>,
    ) {
        for i in 0..NOTES {
            let path = dir.join(format!("{}.md", name(i)));
            if gone.contains(&i) {
                let _ = fs::remove_file(path);
                continue;
            }
            let mut front = String::new();
            for predicate in ["peer", "part", "up", "down", "link_to"] {
                let targets: Vec<String> = edges
                    .iter()
                    .filter(|(s, p, _)| *s == i && *p == predicate)
                    .map(|(_, _, o)| format!("\"[[{}]]\"", name(*o)))
                    .collect();
                if !targets.is_empty() {
                    front.push_str(&format!("{predicate}: [{}]\n", targets.join(", ")));
                }
            }
            fs::write(path, format!("---\n{front}---\nBody\n")).unwrap();
        }
    }

    /// Reads what the index stored, by note path: the oracle's only input besides the rules.
    fn stored_and_rules(index: &Index) -> (BTreeSet<(String, String, String)>, Vec<Rule>) {
        let mut stmt = index
            .conn
            .prepare(
                "SELECT DISTINCT e.predicate, e.source_path, e.target_path FROM relation_edge_sources e
                  WHERE e.target_path IS NOT NULL AND e.source_path <> e.target_path",
            )
            .unwrap();
        let stored = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .collect();
        let mut stmt = index
            .conn
            .prepare("SELECT name, inverse, symmetric, transitive, max_depth FROM predicate_rules")
            .unwrap();
        let rules = stmt
            .query_map([], |r| {
                Ok(Rule {
                    name: r.get(0)?,
                    inverse: r.get(1)?,
                    symmetric: r.get::<_, i64>(2)? != 0,
                    transitive: r.get::<_, i64>(3)? != 0,
                    max_depth: r.get(4)?,
                })
            })
            .unwrap()
            .map(|row| row.unwrap())
            .collect();
        (stored, rules)
    }

    /// The reference: set operations and depth layers, sharing no code with `derive`.
    fn oracle(
        stored: &BTreeSet<(String, String, String)>,
        rules: &[Rule],
    ) -> BTreeSet<(String, String, String, String, i64)> {
        let mut out = BTreeSet::new();
        for rule in rules {
            let base: BTreeSet<(&str, &str)> = stored
                .iter()
                .filter(|(p, _, _)| *p == rule.name)
                .map(|(_, s, o)| (s.as_str(), o.as_str()))
                .collect();
            if rule.symmetric {
                for (s, o) in &base {
                    if !base.contains(&(*o, *s)) {
                        out.insert((
                            rule.name.clone(),
                            o.to_string(),
                            s.to_string(),
                            "symmetric".into(),
                            1,
                        ));
                    }
                }
            }
            if let Some(inverse) = rule.inverse.as_ref().filter(|i| **i != rule.name) {
                for (s, o) in &base {
                    if !stored.contains(&(inverse.clone(), o.to_string(), s.to_string())) {
                        out.insert((
                            inverse.clone(),
                            o.to_string(),
                            s.to_string(),
                            "inverse".into(),
                            1,
                        ));
                    }
                }
            }
            if rule.transitive {
                let mut seen: BTreeSet<(&str, &str)> = base.clone();
                let mut layer = base.clone();
                for depth in 2..=rule.max_depth {
                    let mut next = BTreeSet::new();
                    for (a, b) in &layer {
                        for (c, d) in &base {
                            if b == c && a != d && !seen.contains(&(*a, *d)) {
                                next.insert((*a, *d));
                            }
                        }
                    }
                    for (a, d) in &next {
                        out.insert((
                            rule.name.clone(),
                            a.to_string(),
                            d.to_string(),
                            "transitive".into(),
                            depth,
                        ));
                    }
                    seen.extend(next.iter().copied());
                    layer = next;
                }
            }
        }
        out
    }

    fn cache(index: &Index) -> BTreeSet<(String, String, String, String, i64)> {
        let paths: BTreeMap<String, String> = index
            .conn
            .prepare("SELECT file_id, path FROM files")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .collect();
        index
            .conn
            .prepare("SELECT predicate, source_entity_id, target_entity_id, rule_kind, depth FROM cache_inferred_edges")
            .unwrap()
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get(3)?, r.get(4)?))
            })
            .unwrap()
            .map(|row| {
                let (p, s, o, k, d) = row.unwrap();
                (p, paths[&s].clone(), paths[&o].clone(), k, d)
            })
            .collect()
    }

    #[test]
    fn the_cache_matches_the_oracle_across_random_edits_deletes_and_dangling_links() {
        let mut kinds = BTreeSet::new();
        for seed in 1..=10_u64 {
            let mut rng = Lcg(seed);
            let vault_dir = tempfile::tempdir().unwrap();
            fs::create_dir_all(vault_dir.path().join(".notes-app")).unwrap();
            fs::write(
                vault_dir.path().join(".notes-app/predicates.json"),
                PREDICATES,
            )
            .unwrap();
            let index_dir = tempfile::tempdir().unwrap();
            let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
            let mut edges = BTreeSet::new();
            let mut gone = BTreeSet::new();
            for round in 0..16 {
                for _ in 0..2 + rng.next(4) {
                    // Targets may be a deleted note, which leaves a dangling link.
                    let edge = (
                        rng.next(NOTES),
                        ["peer", "part", "part", "part", "part", "up", "link_to"][rng.next(7)],
                        rng.next(NOTES),
                    );
                    match rng.next(8) {
                        0 => {
                            edges.remove(&edge);
                        }
                        1 => {
                            let note = rng.next(NOTES);
                            if !gone.remove(&note) {
                                gone.insert(note);
                            }
                        }
                        _ => {
                            edges.insert(edge);
                        }
                    }
                }
                write_notes(vault_dir.path(), &edges, &gone);
                index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
                let (stored, rules) = stored_and_rules(&index);
                let actual = cache(&index);
                assert_eq!(
                    actual,
                    oracle(&stored, &rules),
                    "seed {seed}, round {round}"
                );
                kinds.extend(actual.into_iter().map(|row| (row.3, row.4)));
            }
        }
        // The runs must have exercised every rule kind, and transitive depth beyond two.
        for expected in [
            ("symmetric", 1),
            ("inverse", 1),
            ("transitive", 2),
            ("transitive", 3),
        ] {
            assert!(
                kinds.contains(&(expected.0.to_string(), expected.1)),
                "never produced {expected:?}"
            );
        }
    }

    #[test]
    fn inferred_rows_carry_a_trace_and_are_not_stored_edges() {
        let vault_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(vault_dir.path().join(".notes-app")).unwrap();
        fs::write(
            vault_dir.path().join(".notes-app/predicates.json"),
            PREDICATES,
        )
        .unwrap();
        let edges = BTreeSet::from([(0, "part", 1), (1, "part", 2), (3, "peer", 4)]);
        write_notes(vault_dir.path(), &edges, &BTreeSet::new());
        let index_dir = tempfile::tempdir().unwrap();
        let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        let trace: String = index
            .conn
            .query_row(
                "SELECT derivation_json FROM cache_inferred_edges WHERE rule_kind='transitive'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let trace: serde_json::Value = serde_json::from_str(&trace).unwrap();
        assert_eq!(trace["path"].as_array().unwrap().len(), 3);
        assert_eq!(trace["rule"], "transitive");
        // Entities exist for both ends of every inferred edge, and it is stable after a
        // second sync with nothing changed.
        let before = cache(&index);
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(before, cache(&index));
        // Link metrics read only `relation_edge_sources`, which inference never writes.
        let stored: i64 = index
            .conn
            .query_row("SELECT COUNT(*) FROM relation_edge_sources", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(stored, 3);
        assert_eq!(
            before.len(),
            2,
            "one transitive and one symmetric row: {before:?}"
        );
    }

    #[test]
    fn with_no_declared_rules_nothing_is_inferred() {
        let vault_dir = tempfile::tempdir().unwrap();
        fs::write(vault_dir.path().join("a.md"), "[[b]]\n").unwrap();
        fs::write(vault_dir.path().join("b.md"), "Body\n").unwrap();
        let index_dir = tempfile::tempdir().unwrap();
        let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        let count: i64 = index
            .conn
            .query_row("SELECT COUNT(*) FROM cache_inferred_edges", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(count, 0);
    }
}
