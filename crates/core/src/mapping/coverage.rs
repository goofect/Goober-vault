//! What the RDF mapping has no term for, and what `trig-1.1` leaves out (ONT-44). Reads only.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use ts_rs::TS;

use serde_json::Value;

use super::{GraphFacts, Mapped, Mapping, scalar, without_links};
use crate::predicates::PredicateRegistry;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct CoverageItem {
    pub name: String,
    /// Notes matching the type or holding the property, or statements of the relation.
    pub count: u32,
    /// Why a term that was written cannot be used.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct CoverageGroup {
    pub total: u32,
    pub missing: Vec<CoverageItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct Coverage {
    pub types: CoverageGroup,
    pub properties: CoverageGroup,
    pub relations: CoverageGroup,
    pub left_out: Vec<String>,
}

/// `uses` maps each name to its count; `term` says whether it has one, and why not.
fn group(
    uses: BTreeMap<&str, u32>,
    term: impl Fn(&str) -> (bool, Option<String>),
) -> CoverageGroup {
    CoverageGroup {
        total: uses.len() as u32,
        missing: uses
            .into_iter()
            .filter_map(|(name, count)| {
                let (covered, problem) = term(name);
                (!covered).then(|| CoverageItem {
                    name: name.to_string(),
                    count,
                    problem,
                })
            })
            .collect(),
    }
}

/// Whether `trig` writes a literal or IRI for the value: a blank or unset one gives none.
fn written(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().any(written),
        _ => scalar(value).is_some(),
    }
}

/// `types` are the IDs of the schemas that apply to notes.
pub fn coverage(
    mapping: &Mapping,
    predicates: &PredicateRegistry,
    facts: &GraphFacts,
    types: &[String],
) -> Coverage {
    let usable = |term: Option<&str>, what: String| {
        let Some(term) = term else {
            return (false, None);
        };
        let mut report = Vec::new();
        let iri = mapping.declared_iri(term, &what, &mut report);
        (iri.is_some(), report.pop())
    };

    let type_uses = types
        .iter()
        .map(|id| {
            let notes = facts.notes.iter().filter(|note| note.schemas.contains(id));
            (id.as_str(), notes.count() as u32)
        })
        .collect();

    let mut property_uses = BTreeMap::new();
    for (key, value_type, value) in facts.notes.iter().flat_map(|note| &note.properties) {
        // The same values `trig` writes as properties: links are relations.
        if value_type != "link" && without_links(value).is_some_and(|value| written(&value)) {
            *property_uses.entry(key.as_str()).or_insert(0) += 1;
        }
    }

    let mut relation_uses: BTreeMap<&str, u32> = predicates
        .definitions
        .keys()
        .map(|name| (name.as_str(), 0))
        .collect();
    for statement in facts.statements.iter().filter(|s| !s.inferred) {
        *relation_uses.entry(&statement.predicate).or_insert(0) += 1;
    }

    let mut mapped = Mapped::new(mapping, predicates, facts);
    mapped.trig();
    let mut left_out = mapped.report;
    let mut seen = BTreeSet::new();
    left_out.retain(|line| seen.insert(line.clone()));
    left_out.push("Block properties are never exported.".into());

    Coverage {
        types: group(type_uses, |id| {
            let rule = mapping.subjects.iter().find(|rule| rule.schema == id);
            let mut problem = None;
            let mut covered = false;
            for term in rule.map(|rule| &rule.types).into_iter().flatten() {
                match usable(Some(term), format!("Type '{id}'")) {
                    (true, _) => covered = true,
                    (false, why) => problem = why,
                }
            }
            // Only the first rule a note matches is applied to it, as `Mapped::new` does.
            let applied = facts
                .notes
                .iter()
                .filter(|note| note.schemas.iter().any(|schema| schema == id))
                .filter_map(|note| {
                    mapping
                        .subjects
                        .iter()
                        .find(|rule| note.schemas.contains(&rule.schema))
                })
                .map(|rule| rule.schema.as_str())
                .collect::<Vec<_>>();
            if covered && !applied.is_empty() && !applied.contains(&id) {
                covered = false;
                problem = Some(format!(
                    "Its class is never written: the rule for '{}' comes first for its notes.",
                    applied[0]
                ));
            }
            (covered, problem)
        }),
        properties: group(property_uses, |name| {
            let term = mapping.properties.get(name).and_then(|r| r.term.as_deref());
            usable(term, format!("Property '{name}'"))
        }),
        relations: group(relation_uses, |name| {
            let term = predicates
                .definitions
                .get(name)
                .and_then(|definition| definition.term.as_deref());
            let (covered, problem) = usable(term, format!("Relation '{name}'"));
            if covered || mapping.scheme_terms.contains_key(name) {
                (true, None)
            } else {
                (false, problem)
            }
        }),
        left_out,
    }
}
