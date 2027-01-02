//! `cache_inferred_edges`: edges implied by the declared inference rules (REQ-ONT-26). Nothing here names a predicate; the rules come from `predicate_rules` (filled
//! from `.notes-app/predicates.json` and schema mirrors), from the algebra fields on the same
//! predicate declarations (`sub_property_of`, `propagate_qualifiers`), and
//! from `[[derive_edge]]` entries in `.notes-app/rules/*.toml`.
//!
//! Inferred rows are keyed by entity id, never counted in link metrics, and never include a
//! stored edge or a self edge. Stored edges are the authored and promoted rows of
//! `relation_edges` whose target resolves to a note. Inference reads stored edges only,
//! so a derived row never feeds another rule.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use rusqlite::{Transaction, params};

use crate::inference_rules::{DeriveEdge, InferenceRules, Step};

/// Most rows the cache may hold. A breach clears the cache and reports a diagnostic, never a
/// partial result (INV-SAFE-01).
pub(super) const MAX_INFERRED_ROWS: usize = 500_000;

/// One declared predicate rule, as `predicate_rules` and the predicate declaration hold it.
#[derive(Debug, Clone, Default)]
pub(super) struct Rule {
    pub name: String,
    pub inverse: Option<String>,
    pub symmetric: bool,
    pub transitive: bool,
    pub max_depth: i64,
    pub sub_property_of: Vec<String>,
    pub propagate: Vec<String>,
}

/// A `[[derive_edge]]` rule.
#[derive(Debug, Clone)]
pub(super) struct EdgeRule {
    pub id: String,
    pub predicate: String,
    pub steps: Vec<Step>,
    pub propagate: Vec<String>,
    /// The guard formula, if the rule has one.
    pub when: Option<String>,
    /// The source notes the guard lets through; `None` when the rule is unguarded.
    pub allowed_sources: Option<BTreeSet<String>>,
}

impl From<&DeriveEdge> for EdgeRule {
    fn from(rule: &DeriveEdge) -> Self {
        Self {
            id: rule.id.clone(),
            predicate: rule.predicate.clone(),
            steps: rule.steps.clone(),
            propagate: rule.propagate_qualifiers.clone(),
            when: rule.when.clone(),
            allowed_sources: None,
        }
    }
}

type Edge = (String, String, String);
type Stored = BTreeSet<Edge>;

/// Markdown qualifiers by stored edge, then key, as canonical JSON values.
pub(super) type Quals = BTreeMap<Edge, BTreeMap<String, BTreeSet<String>>>;

/// `(predicate, source entity, target entity, rule kind, rule id)` to the row's content.
type Derived = BTreeMap<(String, String, String, String, String), Row>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Row {
    pub depth: i64,
    pub trace: String,
    pub propagated: Option<String>,
}

/// More rows than [`MAX_INFERRED_ROWS`] would be derived.
#[derive(Debug)]
pub(super) struct LimitExceeded;

struct Collector<'a> {
    out: Derived,
    stored: &'a Stored,
    quals: &'a Quals,
    limit: usize,
    overflow: bool,
}

impl Collector<'_> {
    fn exists(&self, p: &str, s: &str, o: &str) -> bool {
        self.stored
            .contains(&(p.to_string(), s.to_string(), o.to_string()))
    }

    /// Adds a row unless it is a self edge, a stored edge, or already derived by this rule.
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        predicate: &str,
        source: &str,
        target: &str,
        kind: &str,
        rule: &str,
        trace: serde_json::Value,
        premises: &[Edge],
        propagate: &[String],
    ) {
        if self.overflow || source == target || self.exists(predicate, source, target) {
            return;
        }
        if self.out.len() >= self.limit {
            self.overflow = true;
            return;
        }
        let depth = match kind {
            "derived_rule" | "transitive" => premises.len() as i64,
            _ => 1,
        };
        let propagated = propagated_json(self.quals, premises, propagate);
        self.out
            .entry((
                predicate.to_string(),
                source.to_string(),
                target.to_string(),
                kind.to_string(),
                rule.to_string(),
            ))
            .or_insert(Row {
                depth,
                trace: trace.to_string(),
                propagated,
            });
    }
}

fn via(edge: &Edge) -> serde_json::Value {
    serde_json::json!({"predicate": edge.0, "source": edge.1, "target": edge.2})
}

/// `{key: [value, ...]}` over the premises, for the listed keys only; NULL when none match.
/// Values are `{"type", "value"}` objects (plus `"target"`, the entity id, for a resolved
/// link), deduplicated and sorted by their JSON text.
fn propagated_json(quals: &Quals, premises: &[Edge], keys: &[String]) -> Option<String> {
    if keys.is_empty() {
        return None;
    }
    let mut merged: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for premise in premises {
        for key in keys {
            if let Some(values) = quals.get(premise).and_then(|by_key| by_key.get(key)) {
                merged
                    .entry(key.as_str())
                    .or_default()
                    .extend(values.iter().map(String::as_str));
            }
        }
    }
    if merged.is_empty() {
        return None;
    }
    let object: serde_json::Map<String, serde_json::Value> = merged
        .into_iter()
        .map(|(key, values)| {
            let values = values
                .into_iter()
                .filter_map(|text| serde_json::from_str(text).ok())
                .collect::<Vec<serde_json::Value>>();
            (key.to_string(), serde_json::Value::Array(values))
        })
        .collect();
    Some(serde_json::Value::Object(object).to_string())
}

/// Forward and backward adjacency of the stored edges, by predicate.
struct Adjacency<'a> {
    forward: BTreeMap<&'a str, BTreeMap<&'a str, Vec<&'a str>>>,
    backward: BTreeMap<&'a str, BTreeMap<&'a str, Vec<&'a str>>>,
}

impl<'a> Adjacency<'a> {
    fn new(stored: &'a Stored) -> Self {
        let mut forward: BTreeMap<&str, BTreeMap<&str, Vec<&str>>> = BTreeMap::new();
        let mut backward: BTreeMap<&str, BTreeMap<&str, Vec<&str>>> = BTreeMap::new();
        for (p, s, o) in stored {
            forward.entry(p).or_default().entry(s).or_default().push(o);
            backward.entry(p).or_default().entry(o).or_default().push(s);
        }
        Self { forward, backward }
    }

    fn side(&self, step: &Step) -> Option<&BTreeMap<&'a str, Vec<&'a str>>> {
        let map = if step.reverse {
            &self.backward
        } else {
            &self.forward
        };
        map.get(step.predicate.as_str())
    }

    /// Where one step leads from `node`, with the stored edge walked.
    fn neighbors(&self, step: &Step, node: &str) -> Vec<(&'a str, Edge)> {
        let Some(next) = self.side(step).and_then(|side| side.get(node)) else {
            return Vec::new();
        };
        next.iter()
            .map(|other| {
                let edge = if step.reverse {
                    (step.predicate.clone(), other.to_string(), node.to_string())
                } else {
                    (step.predicate.clone(), node.to_string(), other.to_string())
                };
                (*other, edge)
            })
            .collect()
    }
}

/// Every `(start, end, premises)` of a chain over the stored edges. A pair reachable by several
/// paths keeps the one found first in name order, so the choice is deterministic.
/// Calls `found` once per walk, one start node at a time, until it returns false: the walks of
/// a whole rule are never held at once, so the row limit also bounds memory.
fn walk_chain(
    steps: &[Step],
    adjacency: &Adjacency<'_>,
    mut found: impl FnMut(&str, &str, &[Edge]) -> bool,
) {
    let Some(first) = steps.first().and_then(|step| adjacency.side(step)) else {
        return;
    };
    for start in first.keys() {
        let mut frontier: BTreeMap<String, Vec<Edge>> =
            BTreeMap::from([(start.to_string(), Vec::new())]);
        for step in steps {
            let mut next: BTreeMap<String, Vec<Edge>> = BTreeMap::new();
            for (node, path) in &frontier {
                for (other, edge) in adjacency.neighbors(step, node) {
                    next.entry(other.to_string()).or_insert_with(|| {
                        let mut path = path.clone();
                        path.push(edge);
                        path
                    });
                }
            }
            frontier = next;
        }
        for (end, path) in &frontier {
            if !found(start, end, path) {
                return;
            }
        }
    }
}

fn chain_trace(predicate: &str, id: &str, steps: &[Step], premises: &[Edge]) -> serde_json::Value {
    let mut path: Vec<&str> = Vec::new();
    // The node sequence along the walk: each premise's far end from the previous node.
    if let Some(first) = premises.first() {
        let reverse_first = steps.first().is_some_and(|step| step.reverse);
        path.push(if reverse_first { &first.2 } else { &first.1 });
    }
    for (premise, step) in premises.iter().zip(steps) {
        path.push(if step.reverse { &premise.1 } else { &premise.2 });
    }
    serde_json::json!({
        "rule": "derived_rule",
        "id": id,
        "predicate": predicate,
        "chain": steps.iter().map(Step::text).collect::<Vec<_>>(),
        "path": path,
        "via": premises.iter().map(via).collect::<Vec<_>>(),
    })
}

pub(super) fn derive(
    rules: &[Rule],
    edge_rules: &[EdgeRule],
    stored: &Stored,
    quals: &Quals,
    limit: usize,
) -> Result<Derived, LimitExceeded> {
    let mut collector = Collector {
        out: Derived::new(),
        stored,
        quals,
        limit,
        overflow: false,
    };
    let adjacency = Adjacency::new(stored);
    let by_name: BTreeMap<&str, &Rule> = rules.iter().map(|r| (r.name.as_str(), r)).collect();
    for rule in rules {
        if collector.overflow {
            break;
        }
        let edges = stored.iter().filter(|(p, _, _)| *p == rule.name);
        // The predicates this one implies, nearest first, each with the declaration path.
        let supers = super_predicates(rule, &by_name);
        for edge in edges {
            let (p, s, o) = edge;
            let one = std::slice::from_ref(edge);
            if rule.symmetric {
                collector.add(
                    p,
                    o,
                    s,
                    "symmetric",
                    &rule.name,
                    serde_json::json!({"rule": "symmetric", "via": via(edge)}),
                    one,
                    &rule.propagate,
                );
            }
            if let Some(inverse) = rule
                .inverse
                .as_deref()
                .filter(|inverse| *inverse != rule.name)
            {
                collector.add(
                    inverse,
                    o,
                    s,
                    "inverse",
                    &rule.name,
                    serde_json::json!({"rule": "inverse", "via": via(edge)}),
                    one,
                    &rule.propagate,
                );
            }
            for (sup, hierarchy) in &supers {
                collector.add(
                    sup,
                    s,
                    o,
                    "sub_property",
                    &rule.name,
                    serde_json::json!({"rule": "sub_property", "hierarchy": hierarchy, "via": via(edge)}),
                    one,
                    &rule.propagate,
                );
            }
        }
        if rule.transitive {
            derive_transitive(rule, &adjacency, &mut collector);
        }
    }
    for rule in edge_rules {
        if collector.overflow {
            break;
        }
        walk_chain(&rule.steps, &adjacency, |s, o, premises| {
            if rule
                .allowed_sources
                .as_ref()
                .is_none_or(|allowed| allowed.contains(s))
            {
                let trace = chain_trace(&rule.predicate, &rule.id, &rule.steps, premises);
                collector.add(
                    &rule.predicate,
                    s,
                    o,
                    "derived_rule",
                    &rule.id,
                    trace,
                    premises,
                    &rule.propagate,
                );
            }
            !collector.overflow
        });
    }
    if collector.overflow {
        Err(LimitExceeded)
    } else {
        Ok(collector.out)
    }
}

/// The predicates implied by `rule`'s `sub_property_of`, transitively and cycle-safe, each
/// with the names walked from `rule` to it. The rule's own name is never included.
fn super_predicates(rule: &Rule, by_name: &BTreeMap<&str, &Rule>) -> Vec<(String, Vec<String>)> {
    let mut seen: BTreeSet<String> = BTreeSet::from([rule.name.clone()]);
    let mut queue: VecDeque<(String, Vec<String>)> = VecDeque::new();
    let mut out = Vec::new();
    for sup in &rule.sub_property_of {
        queue.push_back((sup.clone(), vec![rule.name.clone(), sup.clone()]));
    }
    while let Some((name, hierarchy)) = queue.pop_front() {
        if !seen.insert(name.clone()) {
            continue;
        }
        if let Some(declared) = by_name.get(name.as_str()) {
            for sup in &declared.sub_property_of {
                let mut next = hierarchy.clone();
                next.push(sup.clone());
                queue.push_back((sup.clone(), next));
            }
        }
        out.push((name, hierarchy));
    }
    out
}

fn derive_transitive(rule: &Rule, adjacency: &Adjacency<'_>, collector: &mut Collector<'_>) {
    let Some(next) = adjacency.forward.get(rule.name.as_str()) else {
        return;
    };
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
            if *depth < 2 {
                continue;
            }
            let mut path = vec![*target];
            let mut at = *target;
            while let Some((before, _)) = parent.get(at) {
                path.push(before);
                at = before;
            }
            path.reverse();
            let premises: Vec<Edge> = path
                .windows(2)
                .map(|pair| (rule.name.clone(), pair[0].to_string(), pair[1].to_string()))
                .collect();
            collector.add(
                &rule.name,
                source,
                target,
                "transitive",
                &rule.name,
                serde_json::json!({"rule": "transitive", "predicate": rule.name, "path": path}),
                &premises,
                &rule.propagate,
            );
        }
    }
}

/// The declared rules: `predicate_rules` rows plus each predicate's algebra fields.
fn load_rules(
    tx: &Transaction<'_>,
    predicates: &crate::predicates::PredicateRegistry,
) -> rusqlite::Result<Vec<Rule>> {
    let mut stmt = tx.prepare_cached(
        "SELECT name, inverse, symmetric, transitive, max_depth FROM predicate_rules ORDER BY name",
    )?;
    let rules = stmt
        .query_map([], |row| {
            Ok(Rule {
                name: row.get(0)?,
                inverse: row.get(1)?,
                symmetric: row.get::<_, i64>(2)? != 0,
                transitive: row.get::<_, i64>(3)? != 0,
                max_depth: row.get(4)?,
                ..Rule::default()
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rules
        .into_iter()
        .map(|mut rule| {
            if let Some(declared) = predicates.definitions.get(&rule.name) {
                rule.sub_property_of = declared.sub_property_of.clone();
                rule.propagate = declared.propagate_qualifiers.clone();
            }
            rule
        })
        .collect())
}

fn load_quals(tx: &Transaction<'_>) -> rusqlite::Result<Quals> {
    let mut stmt = tx.prepare_cached(
        "SELECT e.predicate, s.file_id, t.file_id, q.key, q.value_type, q.value_text, q.value_num, q.value_int, q.target_entity_id
           FROM assertion_qualifiers q
           JOIN relation_edges e ON e.edge_id = q.edge_id
           JOIN files s ON s.file_id = e.source_file_id
           JOIN files t ON t.file_id = e.target_file_id
          WHERE q.origin IN ('span', 'child_block') AND s.file_id <> t.file_id",
    )?;
    let mut quals = Quals::new();
    let rows = stmt.query_map([], |row| {
        let value_type: String = row.get(4)?;
        let text: Option<String> = row.get(5)?;
        let num: Option<f64> = row.get(6)?;
        let int: Option<i64> = row.get(7)?;
        let target: Option<String> = row.get(8)?;
        let value = match (int, num) {
            (Some(int), _) => serde_json::json!(int),
            (None, Some(num)) => serde_json::Number::from_f64(num)
                .map_or_else(|| serde_json::json!(text), serde_json::Value::Number),
            (None, None) => serde_json::json!(text),
        };
        Ok((
            (row.get::<_, String>(0)?, row.get(1)?, row.get(2)?),
            row.get::<_, String>(3)?,
            match target {
                Some(target) => {
                    serde_json::json!({"type": value_type, "value": value, "target": target})
                }
                None => serde_json::json!({"type": value_type, "value": value}),
            }
            .to_string(),
        ))
    })?;
    for row in rows {
        let (edge, key, value) = row?;
        quals
            .entry(edge)
            .or_default()
            .entry(key)
            .or_default()
            .insert(value);
    }
    Ok(quals)
}

/// Evaluates each `when` guard once per source note that has a stored edge. A guard reads
/// that note's own file-level properties only; anything it cannot read is null, and only a
/// `true` result lets the rule fire.
fn apply_guards(
    tx: &Transaction<'_>,
    rules: &mut [EdgeRule],
    stored: &Stored,
) -> rusqlite::Result<()> {
    use crate::formula::{FormulaData, FormulaEngine, FormulaValue};

    if rules.iter().all(|rule| rule.when.is_none()) {
        return Ok(());
    }
    let mut properties: BTreeMap<String, BTreeMap<String, FormulaValue>> = BTreeMap::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT file_id, key, value_type, value_text, COALESCE(value_num, value_int), value_json
               FROM properties
              WHERE scope_id = file_id AND conflict = 0 AND value_type <> 'unset'
              ORDER BY prop_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                super::get_number(row, 4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        })?;
        for row in rows {
            let (file_id, key, value_type, text, number, json) = row?;
            if let Some(value) =
                super::relation_cache::stored_value(&value_type, text, number, json)
            {
                properties
                    .entry(file_id)
                    .or_default()
                    .insert(key, FormulaValue::from_json(&value));
            }
        }
    }
    let sources: BTreeSet<&str> = stored
        .iter()
        .map(|(_, source, _)| source.as_str())
        .collect();
    let mut engine = FormulaEngine::default();
    for rule in rules.iter() {
        if let Some(when) = &rule.when {
            // Compiled once already at load; should it fail here, the rule stays closed.
            let _ = engine.insert(rule.id.clone(), when);
        }
    }
    let empty = BTreeMap::new();
    for rule in rules.iter_mut() {
        if rule.when.is_none() {
            continue;
        }
        let mut allowed = BTreeSet::new();
        if engine.contains(&rule.id) {
            for source in &sources {
                let data = FormulaData {
                    entity_id: (*source).to_string(),
                    properties: properties.get(*source).unwrap_or(&empty).clone(),
                    ..FormulaData::default()
                };
                if matches!(
                    engine.evaluate(&rule.id, &data).map(|result| result.value),
                    Ok(FormulaValue::Bool(true))
                ) {
                    allowed.insert((*source).to_string());
                }
            }
        }
        rule.allowed_sources = Some(allowed);
    }
    Ok(())
}

/// Rebuilds `cache_inferred_edges` from the stored relation edges. Returns `false` when the
/// row limit was breached: the cache is then empty and the caller reports it.
pub(super) fn refresh_inferred_edges(
    tx: &Transaction<'_>,
    predicates: &crate::predicates::PredicateRegistry,
    inference: &InferenceRules,
) -> rusqlite::Result<bool> {
    let rules = load_rules(tx, predicates)?;
    let mut edge_rules: Vec<EdgeRule> = inference.derive_edges.iter().map(EdgeRule::from).collect();
    tx.execute("DELETE FROM cache_inferred_edges", [])?;
    if rules.is_empty() && edge_rules.is_empty() {
        return Ok(true);
    }
    let stored: Stored = {
        let mut stmt = tx.prepare_cached(
            "SELECT DISTINCT predicate, source_file_id, target_file_id
               FROM relation_edges
              WHERE target_file_id IS NOT NULL AND source_file_id <> target_file_id",
        )?;
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    apply_guards(tx, &mut edge_rules, &stored)?;
    let quals = load_quals(tx)?;
    let Ok(derived) = derive(&rules, &edge_rules, &stored, &quals, MAX_INFERRED_ROWS) else {
        return Ok(false);
    };
    let mut insert = tx.prepare_cached(
        "INSERT INTO cache_inferred_edges(predicate, source_entity_id, target_entity_id, depth, rule_kind, rule_id, propagated_qual_json, derivation_json)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    for ((predicate, source, target, kind, rule), row) in derived {
        insert.execute(params![
            predicate,
            source,
            target,
            row.depth,
            kind,
            rule,
            row.propagated,
            row.trace
        ])?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::{Quals, Rule, Stored, derive};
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
    /// `link_to` implies `rel`, `a` implies `link_to`, and `rel` implies `a`: a cycle on purpose.
    const PREDICATES: &str = r#"{
        "peer":{"symmetric":true},
        "part":{"transitive":true,"max_depth":3,"propagate_qualifiers":["note"]},
        "up":{"inverse":"down"},
        "link_to":{"sub_property_of":["rel"],"propagate_qualifiers":["note"]},
        "a":{"sub_property_of":"link_to"},
        "rel":{"sub_property_of":["a"]},
        "b":{},
        "c":{}
    }"#;
    const RULES: &str = r#"
[[derive_edge]]
id = "sib"
predicate = "sib"
chain = ["^up", "up"]
propagate_qualifiers = ["note"]

[[derive_edge]]
id = "copy"
predicate = "copy"
chain = ["part"]

[[derive_edge]]
id = "c1"
predicate = "c"
chain = ["a", "^b"]
propagate_qualifiers = ["note", "extra"]

[[derive_edge]]
id = "c2"
predicate = "c"
chain = ["b", "b", "part"]
propagate_qualifiers = ["note", "extra"]
"#;

    fn name(i: usize) -> String {
        format!("n{i}")
    }

    type Edges = BTreeMap<(usize, &'static str, usize), Option<usize>>;

    /// Every edge is a body bullet; an edge with a qualifier gets an indented child bullet.
    fn write_notes(dir: &std::path::Path, edges: &Edges, gone: &BTreeSet<usize>) {
        for i in 0..NOTES {
            let path = dir.join(format!("{}.md", name(i)));
            if gone.contains(&i) {
                let _ = fs::remove_file(path);
                continue;
            }
            let mut body = String::from("Body\n\n");
            for ((s, predicate, o), qual) in edges {
                if *s != i {
                    continue;
                }
                body.push_str(&format!("- {predicate}:: [[{}]]\n", name(*o)));
                if let Some(q) = qual {
                    body.push_str(&format!("  - note:: v{q}\n"));
                    if q % 2 == 0 {
                        body.push_str("  - extra:: 7\n");
                    }
                }
            }
            fs::write(path, body).unwrap();
        }
    }

    type Triple = (String, String, String);

    /// What the index stored, by note path: the oracle's only input.
    fn stored_edges(index: &Index) -> BTreeSet<Triple> {
        index
            .conn
            .prepare(
                "SELECT DISTINCT e.predicate, s.path, t.path FROM relation_edges e
                   JOIN files s ON s.file_id = e.source_file_id
                   JOIN files t ON t.file_id = e.target_file_id
                  WHERE s.file_id <> t.file_id",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .collect()
    }

    type Pairs = BTreeSet<(String, String)>;

    fn step_pairs(stored: &BTreeSet<Triple>, step: &str) -> Pairs {
        let (name, reverse) = step.strip_prefix('^').map_or((step, false), |n| (n, true));
        stored
            .iter()
            .filter(|(p, _, _)| p == name)
            .map(|(_, s, o)| {
                if reverse {
                    (o.clone(), s.clone())
                } else {
                    (s.clone(), o.clone())
                }
            })
            .collect()
    }

    fn compose(left: &Pairs, right: &Pairs) -> Pairs {
        let mut out = Pairs::new();
        for (x, y) in left {
            for (y2, z) in right {
                if y == y2 {
                    out.insert((x.clone(), z.clone()));
                }
            }
        }
        out
    }

    fn chain_pairs(stored: &BTreeSet<Triple>, steps: &[&str]) -> Pairs {
        let mut pairs = step_pairs(stored, steps[0]);
        for step in &steps[1..] {
            pairs = compose(&pairs, &step_pairs(stored, step));
        }
        pairs
    }

    /// Where each declared predicate leads, written out by hand from `PREDICATES`.
    fn supers(of: &str) -> Vec<&'static str> {
        match of {
            "link_to" => vec!["rel", "a"],
            "a" => vec!["link_to", "rel"],
            "rel" => vec!["a", "link_to"],
            _ => vec![],
        }
    }

    /// `(predicate, source, target, kind, rule id, depth)`, by set operations and depth layers,
    /// sharing no code with `derive`.
    fn oracle(
        stored: &BTreeSet<Triple>,
    ) -> BTreeSet<(String, String, String, String, String, i64)> {
        let mut out = BTreeSet::new();
        let mut put = |p: &str, s: &str, o: &str, kind: &str, rule: &str, depth: i64| {
            if s != o && !stored.contains(&(p.to_string(), s.to_string(), o.to_string())) {
                out.insert((
                    p.into(),
                    s.into(),
                    o.into(),
                    kind.into(),
                    rule.into(),
                    depth,
                ));
            }
        };
        for (s, o) in step_pairs(stored, "peer") {
            put("peer", &o, &s, "symmetric", "peer", 1);
        }
        for (s, o) in step_pairs(stored, "up") {
            put("down", &o, &s, "inverse", "up", 1);
        }
        for sub in ["link_to", "a", "rel"] {
            for (s, o) in step_pairs(stored, sub) {
                for sup in supers(sub) {
                    put(sup, &s, &o, "sub_property", sub, 1);
                }
            }
        }
        let base = step_pairs(stored, "part");
        let mut seen = base.clone();
        let mut layer = base.clone();
        for depth in 2..=3 {
            let next: Pairs = compose(&layer, &base)
                .into_iter()
                .filter(|pair| pair.0 != pair.1 && !seen.contains(pair))
                .collect();
            for (a, d) in &next {
                put("part", a, d, "transitive", "part", depth);
            }
            seen.extend(next.iter().cloned());
            layer = next;
        }
        for (s, o) in chain_pairs(stored, &["a", "^b"]) {
            put("c", &s, &o, "derived_rule", "c1", 2);
        }
        for (s, o) in chain_pairs(stored, &["b", "b", "part"]) {
            put("c", &s, &o, "derived_rule", "c2", 3);
        }
        for (s, o) in chain_pairs(stored, &["^up", "up"]) {
            put("sib", &s, &o, "derived_rule", "sib", 2);
        }
        for (s, o) in chain_pairs(stored, &["part"]) {
            put("copy", &s, &o, "derived_rule", "copy", 1);
        }
        out
    }

    struct CacheRow {
        predicate: String,
        source: String,
        target: String,
        kind: String,
        rule: String,
        depth: i64,
        propagated: Option<String>,
        trace: serde_json::Value,
    }

    fn cache(index: &Index) -> Vec<CacheRow> {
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
            .prepare("SELECT predicate, source_entity_id, target_entity_id, rule_kind, rule_id, depth, propagated_qual_json, derivation_json FROM cache_inferred_edges")
            .unwrap()
            .query_map([], |r| {
                Ok(CacheRow {
                    predicate: r.get(0)?,
                    source: paths[&r.get::<_, String>(1)?].clone(),
                    target: paths[&r.get::<_, String>(2)?].clone(),
                    kind: r.get(3)?,
                    rule: r.get(4)?,
                    depth: r.get(5)?,
                    propagated: r.get(6)?,
                    trace: serde_json::from_str(&r.get::<_, String>(7)?).unwrap(),
                })
            })
            .unwrap()
            .map(|row| row.unwrap())
            .collect()
    }

    /// One qualifier row: key, value type, text, integer and float values.
    type Qualifier = (String, String, Option<String>, Option<i64>, Option<f64>);

    /// Markdown qualifiers by stored edge, read straight from `assertion_qualifiers`.
    fn qualifiers(index: &Index) -> BTreeMap<Triple, Vec<Qualifier>> {
        let mut out: BTreeMap<Triple, Vec<_>> = BTreeMap::new();
        let mut stmt = index
            .conn
            .prepare(
                "SELECT e.predicate, s.path, t.path, q.key, q.value_type, q.value_text, q.value_int, q.value_num
                   FROM assertion_qualifiers q JOIN relation_edges e ON e.edge_id = q.edge_id
                   JOIN files s ON s.file_id = e.source_file_id
                   JOIN files t ON t.file_id = e.target_file_id
                  WHERE q.origin IN ('span','child_block')",
            )
            .unwrap();
        for row in stmt
            .query_map([], |r| {
                Ok((
                    (r.get(0)?, r.get(1)?, r.get(2)?),
                    (r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?),
                ))
            })
            .unwrap()
        {
            let (edge, qualifier) = row.unwrap();
            out.entry(edge).or_default().push(qualifier);
        }
        out
    }

    /// Which qualifier keys the declarations above propagate, by rule kind and id.
    fn owner_keys(kind: &str, rule: &str) -> &'static [&'static str] {
        match (kind, rule) {
            ("sub_property", "link_to") | ("transitive", "part") | ("derived_rule", "sib") => {
                &["note"]
            }
            ("derived_rule", "c1" | "c2") => &["note", "extra"],
            _ => &[],
        }
    }

    fn walk_node<'a>(trace: &'a serde_json::Value, key: &str) -> Vec<&'a str> {
        trace[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect()
    }

    /// Each row's own trace is a valid witness (every premise is a stored edge and the premises
    /// join into a path from source to target), and its propagated qualifiers equal a fresh
    /// recomputation from the qualifier table over exactly those premises.
    fn check_witnesses(index: &Index, stored: &BTreeSet<Triple>, rows: &[CacheRow]) {
        let quals = qualifiers(index);
        // Traces name entities by id; the oracle works in paths.
        let paths: BTreeMap<String, String> = index
            .conn
            .prepare("SELECT file_id, path FROM files")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .collect();
        let path_of = |id: &str| paths[id].clone();
        for row in rows {
            let premises: Vec<Triple> = match row.kind.as_str() {
                "transitive" => {
                    let path: Vec<String> = walk_node(&row.trace, "path")
                        .into_iter()
                        .map(path_of)
                        .collect();
                    assert_eq!(path.first(), Some(&row.source));
                    assert_eq!(path.last(), Some(&row.target));
                    assert_eq!(path.len() as i64, row.depth + 1);
                    path.windows(2)
                        .map(|w| (row.rule.clone(), w[0].clone(), w[1].clone()))
                        .collect()
                }
                "derived_rule" => {
                    let path: Vec<String> = walk_node(&row.trace, "path")
                        .into_iter()
                        .map(path_of)
                        .collect();
                    let steps = walk_node(&row.trace, "chain");
                    assert_eq!(path.first(), Some(&row.source));
                    assert_eq!(path.last(), Some(&row.target));
                    assert_eq!(steps.len() as i64, row.depth);
                    steps
                        .iter()
                        .enumerate()
                        .map(|(i, step)| match step.strip_prefix('^') {
                            Some(p) => (p.to_string(), path[i + 1].clone(), path[i].clone()),
                            None => (step.to_string(), path[i].clone(), path[i + 1].clone()),
                        })
                        .collect()
                }
                _ => {
                    let via = &row.trace["via"];
                    vec![(
                        via["predicate"].as_str().unwrap().to_string(),
                        path_of(via["source"].as_str().unwrap()),
                        path_of(via["target"].as_str().unwrap()),
                    )]
                }
            };
            for premise in &premises {
                assert!(
                    stored.contains(premise),
                    "{} premise {premise:?} is not stored",
                    row.rule
                );
            }
            let mut expected: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
            for premise in &premises {
                for (key, ty, text, int, num) in quals.get(premise).into_iter().flatten() {
                    if owner_keys(&row.kind, &row.rule).contains(&key.as_str()) {
                        let value = match (int, num) {
                            (Some(int), _) => serde_json::json!(int),
                            (None, Some(num)) => serde_json::json!(num),
                            (None, None) => serde_json::json!(text),
                        };
                        expected
                            .entry(key.as_str())
                            .or_default()
                            .insert(serde_json::json!({"type": ty, "value": value}).to_string());
                    }
                }
            }
            let expected = (!expected.is_empty()).then(|| {
                serde_json::Value::Object(
                    expected
                        .into_iter()
                        .map(|(k, vs)| {
                            (
                                k.to_string(),
                                serde_json::Value::Array(
                                    vs.iter()
                                        .map(|v| serde_json::from_str(v).unwrap())
                                        .collect(),
                                ),
                            )
                        })
                        .collect(),
                )
            });
            let actual: Option<serde_json::Value> = row
                .propagated
                .as_ref()
                .map(|text| serde_json::from_str(text).unwrap());
            assert_eq!(
                actual, expected,
                "propagated qualifiers of {} {}",
                row.rule, row.source
            );
        }
    }

    fn vault_with_rules() -> tempfile::TempDir {
        let vault_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(vault_dir.path().join(".notes-app/rules")).unwrap();
        fs::write(
            vault_dir.path().join(".notes-app/predicates.json"),
            PREDICATES,
        )
        .unwrap();
        fs::write(
            vault_dir.path().join(".notes-app/rules/10-edges.toml"),
            RULES,
        )
        .unwrap();
        vault_dir
    }

    #[test]
    fn the_cache_matches_the_oracle_across_random_edits_deletes_and_dangling_links() {
        let mut seen_kinds = BTreeSet::new();
        let mut propagated_rows = 0;
        for seed in 1..=10_u64 {
            let mut rng = Lcg(seed);
            let vault_dir = vault_with_rules();
            let index_dir = tempfile::tempdir().unwrap();
            let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
            let mut edges = Edges::new();
            let mut gone = BTreeSet::new();
            for round in 0..16 {
                for _ in 0..2 + rng.next(5) {
                    // Targets may be a deleted note, which leaves a dangling link.
                    let predicate =
                        ["peer", "part", "part", "up", "link_to", "a", "b", "b", "c"][rng.next(9)];
                    let edge = (rng.next(NOTES), predicate, rng.next(NOTES));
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
                            let qualifier = (rng.next(3) > 0).then(|| rng.next(4));
                            edges.insert(edge, qualifier);
                        }
                    }
                }
                write_notes(vault_dir.path(), &edges, &gone);
                index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
                let stored = stored_edges(&index);
                let rows = cache(&index);
                let actual: BTreeSet<_> = rows
                    .iter()
                    .map(|r| {
                        (
                            r.predicate.clone(),
                            r.source.clone(),
                            r.target.clone(),
                            r.kind.clone(),
                            r.rule.clone(),
                            r.depth,
                        )
                    })
                    .collect();
                assert_eq!(
                    rows.len(),
                    actual.len(),
                    "seed {seed}, round {round}: duplicate rows"
                );
                assert_eq!(actual, oracle(&stored), "seed {seed}, round {round}");
                check_witnesses(&index, &stored, &rows);
                propagated_rows += rows.iter().filter(|r| r.propagated.is_some()).count();
                seen_kinds.extend(rows.iter().map(|r| (r.kind.clone(), r.depth)));
            }
        }
        // The runs must have exercised every rule kind, transitive depth beyond two, and propagation.
        for expected in [
            ("symmetric", 1),
            ("inverse", 1),
            ("transitive", 2),
            ("transitive", 3),
            ("sub_property", 1),
            ("derived_rule", 3),
            ("derived_rule", 1),
            ("derived_rule", 2),
        ] {
            assert!(
                seen_kinds.contains(&(expected.0.to_string(), expected.1)),
                "never produced {expected:?}"
            );
        }
        assert!(
            propagated_rows > 50,
            "only {propagated_rows} rows carried qualifiers"
        );
    }

    fn sync_files(files: &[(&str, &str)]) -> (tempfile::TempDir, tempfile::TempDir, Index) {
        let vault_dir = vault_with_rules();
        for (path, text) in files {
            fs::write(vault_dir.path().join(path), text).unwrap();
        }
        let index_dir = tempfile::tempdir().unwrap();
        let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        (vault_dir, index_dir, index)
    }

    #[test]
    fn inferred_rows_carry_a_trace_and_are_not_stored_edges() {
        let (vault_dir, _i, mut index) = sync_files(&[
            ("n0.md", "- part:: [[n1]]\n"),
            ("n1.md", "- part:: [[n2]]\n"),
            ("n2.md", "Body\n"),
            ("n3.md", "- peer:: [[n4]]\n"),
            ("n4.md", "Body\n"),
        ]);
        let rows = cache(&index);
        let transitive = rows.iter().find(|r| r.kind == "transitive").unwrap();
        assert_eq!(transitive.trace["path"].as_array().unwrap().len(), 3);
        assert_eq!(transitive.trace["rule"], "transitive");
        // A stable second sync, and link metrics read only `relation_edges`.
        let before: BTreeSet<_> = rows
            .iter()
            .map(|r| {
                (
                    r.predicate.clone(),
                    r.source.clone(),
                    r.target.clone(),
                    r.kind.clone(),
                )
            })
            .collect();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        let after: BTreeSet<_> = cache(&index)
            .iter()
            .map(|r| {
                (
                    r.predicate.clone(),
                    r.source.clone(),
                    r.target.clone(),
                    r.kind.clone(),
                )
            })
            .collect();
        assert_eq!(before, after);
        let stored: i64 = index
            .conn
            .query_row("SELECT COUNT(*) FROM relation_edges", [], |r| r.get(0))
            .unwrap();
        assert_eq!(stored, 3);
        // transitive n0->n2, its copy, the symmetric peer row.
        assert_eq!(
            rows.len(),
            4,
            "{:?}",
            rows.iter()
                .map(|r| (&r.predicate, &r.kind))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_propagated_link_qualifier_carries_the_entity_it_resolved_to() {
        let (_v, _i, index) = sync_files(&[
            ("n0.md", "- part:: [[n1]]\n  - note:: [[n2]]\n"),
            ("n1.md", "- part:: [[n2]]\n"),
            ("n2.md", "Body\n"),
        ]);
        let target: String = index
            .conn
            .query_row("SELECT file_id FROM files WHERE path = 'n2.md'", [], |r| {
                r.get(0)
            })
            .unwrap();
        let row = cache(&index)
            .into_iter()
            .find(|r| r.kind == "transitive")
            .unwrap();
        let propagated: serde_json::Value = serde_json::from_str(&row.propagated.unwrap()).unwrap();
        assert_eq!(propagated["note"][0]["type"], "link");
        assert_eq!(propagated["note"][0]["target"], target);
    }

    #[test]
    fn a_sub_property_hierarchy_cycle_terminates_and_never_infers_the_predicate_itself() {
        let (_v, _i, index) = sync_files(&[("n0.md", "- a:: [[n1]]\n"), ("n1.md", "Body\n")]);
        let got: BTreeSet<_> = cache(&index)
            .into_iter()
            .filter(|r| r.kind == "sub_property")
            .map(|r| (r.predicate, r.rule))
            .collect();
        assert_eq!(
            got,
            BTreeSet::from([
                ("link_to".to_string(), "a".to_string()),
                ("rel".to_string(), "a".to_string())
            ])
        );
    }

    #[test]
    fn a_changed_derive_edge_rule_refreshes_the_cache_without_any_note_changing() {
        let (vault_dir, _i, mut index) =
            sync_files(&[("n0.md", "- part:: [[n1]]\n"), ("n1.md", "Body\n")]);
        assert!(cache(&index).iter().any(|r| r.predicate == "copy"));
        fs::write(vault_dir.path().join(".notes-app/rules/10-edges.toml"), "").unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert!(cache(&index).iter().all(|r| r.kind != "derived_rule"));
    }

    #[test]
    fn a_malformed_rule_is_reported_and_the_other_rules_still_apply() {
        let (vault_dir, _i, mut index) =
            sync_files(&[("n0.md", "- part:: [[n1]]\n"), ("n1.md", "Body\n")]);
        fs::write(
            vault_dir.path().join(".notes-app/rules/10-edges.toml"),
            "[[derive_edge]]\nid='bad'\npredicate='x'\nchain=[]\n\n[[derive_edge]]\nid='good'\npredicate='y'\nchain=['part']\n",
        )
        .unwrap();
        let vault = Vault::open(vault_dir.path()).unwrap();
        index.sync(&vault).unwrap();
        assert!(cache(&index).iter().any(|r| r.rule == "good"));
        assert!(cache(&index).iter().all(|r| r.rule != "bad"));
        assert!(
            vault
                .diagnostics()
                .iter()
                .any(|d| matches!(d.kind, DiagnosticKind::InvalidInferenceRule))
        );
    }

    #[test]
    fn a_when_guard_lets_a_derive_edge_fire_only_for_sources_it_accepts() {
        let (vault_dir, _i, mut index) = sync_files(&[
            ("n0.md", "---\nstatus: open\n---\n- part:: [[n2]]\n"),
            ("n1.md", "---\nstatus: closed\n---\n- part:: [[n2]]\n"),
            ("n2.md", "Body\n"),
            ("n3.md", "- part:: [[n2]]\n"),
        ]);
        let gated = |index: &Index| -> BTreeSet<String> {
            cache(index)
                .into_iter()
                .filter(|row| row.kind == "derived_rule" && row.rule == "gated")
                .map(|row| row.source)
                .collect()
        };
        assert!(gated(&index).is_empty(), "no such rule yet");
        fs::write(
            vault_dir.path().join(".notes-app/rules/10-edges.toml"),
            "[[derive_edge]]\nid='gated'\npredicate='gated'\nchain=['part']\nwhen='property(\"status\") == \"open\"'\n",
        )
        .unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(gated(&index), BTreeSet::from(["n0.md".to_string()]));
        // A note edit that changes only a property, not an edge, re-evaluates the guard.
        fs::write(
            vault_dir.path().join("n1.md"),
            "---\nstatus: open\n---\n- part:: [[n2]]\n",
        )
        .unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        assert_eq!(
            gated(&index),
            BTreeSet::from(["n0.md".to_string(), "n1.md".to_string()])
        );
    }

    #[test]
    fn a_when_guard_reads_number_properties() {
        let (vault_dir, _i, mut index) = sync_files(&[
            ("n0.md", "---\nweight: 5\n---\n- part:: [[n2]]\n"),
            ("n1.md", "---\nweight: 2\n---\n- part:: [[n2]]\n"),
            ("n2.md", "Body\n"),
        ]);
        fs::write(
            vault_dir.path().join(".notes-app/rules/10-edges.toml"),
            "[[derive_edge]]\nid='heavy'\npredicate='heavy'\nchain=['part']\nwhen='property(\"weight\") > 3'\n",
        )
        .unwrap();
        index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
        let sources: Vec<String> = cache(&index)
            .into_iter()
            .filter(|row| row.rule == "heavy")
            .map(|row| row.source)
            .collect();
        assert_eq!(sources, ["n0.md"]);
    }

    #[test]
    fn a_breach_of_the_row_limit_yields_nothing_not_a_partial_result() {
        let stored: Stored = [("part", "x", "y"), ("part", "y", "z")]
            .into_iter()
            .map(|(p, s, o)| (p.to_string(), s.to_string(), o.to_string()))
            .collect();
        let rule = Rule {
            name: "part".into(),
            symmetric: true,
            max_depth: 2,
            ..Rule::default()
        };
        let quals = Quals::new();
        assert_eq!(
            derive(std::slice::from_ref(&rule), &[], &stored, &quals, 10)
                .unwrap()
                .len(),
            2
        );
        assert!(derive(&[rule], &[], &stored, &quals, 1).is_err());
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
