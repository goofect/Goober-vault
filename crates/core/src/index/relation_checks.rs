//! What a relation declares about its own statements, checked against the index when it is
//! read (REQ-ONT-30 and REQ-ONT-40). Every finding is a diagnostic on the note that wrote the
//! relation; nothing is refused. What is missing altogether is in `qualifier_rules`.

use super::*;
use crate::predicates::{PredicateDefinition, PredicateRegistry};

impl<C> IndexReader<C>
where
    C: Deref<Target = Connection>,
{
    /// How often each relation is written in notes: statements, and the notes that make them.
    pub(crate) fn relation_usage(&self) -> Result<BTreeMap<String, (u32, u32)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT predicate, COUNT(*), COUNT(DISTINCT source_file_id) FROM relation_edges
              WHERE origin IN ('authored','both') GROUP BY predicate",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

pub(super) fn check_relations(
    result: &mut RelationMetrics,
    predicates: &PredicateRegistry,
    by_predicate: &HashMap<String, Vec<RelationEdge>>,
    schema_matches: &HashMap<String, HashSet<String>>,
    concepts: &HashSet<String>,
) {
    let matches = |note: &str, wanted: &[String]| {
        wanted.iter().any(|schema| {
            schema_matches
                .get(note)
                .is_some_and(|matched| matched.contains(schema))
        })
    };
    for (predicate, edges) in by_predicate {
        let Some(definition) = predicates.definitions.get(predicate) else {
            continue;
        };
        for edge in edges {
            check_life_cycle(result, predicate, definition, edge);
            // A concept is no note: it resolves, and has no schemas for a range to name.
            let target = edge.target.as_deref();
            if target.is_none() && !names_concept(&edge.target_text, concepts) {
                push_relation_diagnostic(
                    result,
                    edge,
                    "relation_unresolved",
                    format!("Relation '{predicate}' has an unresolved target."),
                );
                continue;
            }
            if !definition.domain.is_empty() && !matches(&edge.source, &definition.domain) {
                push_relation_diagnostic(
                    result,
                    edge,
                    "relation_domain",
                    format!("Relation '{predicate}' has a source outside its declared domain."),
                );
            }
            if let Some(target) = target
                && !definition.range.is_empty()
                && !matches(target, &definition.range)
            {
                push_relation_diagnostic(
                    result,
                    edge,
                    "relation_range",
                    format!("Relation '{predicate}' has a target outside its declared range."),
                );
            }
        }
        check_counts(result, predicate, definition, edges);
        check_relation_shape(result, predicate, definition, edges);
    }
    check_disjoint_predicates(result, predicates, by_predicate);
}

/// Whether a target written `scheme:id` names a concept, read as `mapping_facts` reads it.
fn names_concept(written: &str, concepts: &HashSet<String>) -> bool {
    written
        .split(['#', '|'])
        .next()
        .and_then(|name| name.trim().split_once(':'))
        .is_some_and(|(scheme, id)| {
            concepts.contains(&crate::concepts::entity_id(scheme.trim(), id.trim()))
        })
}

/// `deprecated` and `abstract`: the relation should not be written any more, or never was to be.
fn check_life_cycle(
    result: &mut RelationMetrics,
    predicate: &str,
    definition: &PredicateDefinition,
    edge: &RelationEdge,
) {
    if definition.deprecated {
        let instead = definition
            .replaced_by
            .as_ref()
            .map(|name| format!(" Write '{name}' instead."))
            .unwrap_or_default();
        push_relation_diagnostic(
            result,
            edge,
            "relation_deprecated",
            format!("Relation '{predicate}' is deprecated.{instead}"),
        );
    }
    if definition.abstract_relation {
        push_relation_diagnostic(
            result,
            edge,
            "relation_abstract",
            format!("Relation '{predicate}' is abstract: it is only there to be extended."),
        );
    }
}

/// `max` (and `cardinality: "one"`) counts one note's targets, `target_max` one target's notes.
fn check_counts(
    result: &mut RelationMetrics,
    predicate: &str,
    definition: &PredicateDefinition,
    edges: &[RelationEdge],
) {
    if definition.max.is_none() && definition.target_max.is_none() {
        return;
    }
    let mut targets = HashMap::<&str, HashSet<&str>>::new();
    let mut sources = HashMap::<&str, HashSet<&str>>::new();
    for edge in edges {
        if let Some(target) = edge.target.as_deref() {
            targets.entry(&edge.source).or_default().insert(target);
            sources.entry(target).or_default().insert(&edge.source);
        }
    }
    for edge in edges {
        let Some(target) = edge.target.as_deref() else {
            continue;
        };
        if let Some(max) = definition.max
            && targets[edge.source.as_str()].len() > max as usize
        {
            let allowed = match max {
                1 => "only one target".to_string(),
                max => format!("at most {max} targets"),
            };
            push_relation_diagnostic(
                result,
                edge,
                "relation_cardinality",
                format!("Relation '{predicate}' allows {allowed}."),
            );
        }
        if let Some(max) = definition.target_max
            && sources[target].len() > max as usize
        {
            let allowed = match max {
                1 => "only one note".to_string(),
                max => format!("at most {max} notes"),
            };
            push_relation_diagnostic(
                result,
                edge,
                "relation_target_cardinality",
                format!("Relation '{predicate}' lets {allowed} name the same target."),
            );
        }
    }
}

/// The shape rules one predicate declares over its stored edges: irreflexive, asymmetric and
/// the cycle policy. Every finding is a non-blocking diagnostic on the edge's own span.
fn check_relation_shape(
    result: &mut RelationMetrics,
    predicate: &str,
    definition: &crate::predicates::PredicateDefinition,
    edges: &[RelationEdge],
) {
    use crate::metadata::DiagnosticSeverity;
    use crate::predicates::CyclePolicy;

    if definition.irreflexive {
        for edge in edges {
            if edge.target.as_deref() == Some(edge.source.as_str()) {
                push_relation_diagnostic(
                    result,
                    edge,
                    "relation_irreflexive",
                    format!("Relation '{predicate}' may not relate a note to itself."),
                );
            }
        }
    }
    if definition.asymmetric {
        let pairs = edges
            .iter()
            .filter_map(|edge| Some((edge.source.as_str(), edge.target.as_deref()?)))
            .collect::<HashSet<_>>();
        for edge in edges {
            if let Some(target) = edge.target.as_deref()
                && pairs.contains(&(target, edge.source.as_str()))
            {
                push_relation_diagnostic(
                    result,
                    edge,
                    "relation_asymmetric",
                    format!("Relation '{predicate}' is asymmetric, but the reverse edge exists."),
                );
            }
        }
    }
    // A symmetric predicate is a cycle by definition.
    if definition.cycle_policy == CyclePolicy::Ignore || definition.symmetric {
        return;
    }
    let severity = match definition.cycle_policy {
        CyclePolicy::Error => DiagnosticSeverity::Error,
        _ => DiagnosticSeverity::Warning,
    };
    let mut adjacency = HashMap::<String, HashSet<String>>::new();
    for edge in edges {
        if let Some(target) = &edge.target {
            adjacency
                .entry(edge.source.clone())
                .or_default()
                .insert(target.clone());
        }
    }
    for edge in edges {
        if let Some(target) = edge.target.as_deref()
            && relation_reaches(&adjacency, target, &edge.source)
        {
            push_relation_diagnostic_with_severity(
                result,
                edge,
                "relation_cycle",
                format!("Relation '{predicate}' contains a cycle."),
                Some(severity),
            );
        }
    }
}

/// `disjoint_with`: two predicates that may not hold between the same pair in the same
/// direction. The relation is symmetric, so a pair declared from both sides is checked once.
fn check_disjoint_predicates(
    result: &mut RelationMetrics,
    predicates: &crate::predicates::PredicateRegistry,
    by_predicate: &HashMap<String, Vec<RelationEdge>>,
) {
    let mut checked = HashSet::<(&str, &str)>::new();
    for (predicate, definition) in &predicates.definitions {
        for other in &definition.disjoint_with {
            let pair = if predicate <= other {
                (predicate.as_str(), other.as_str())
            } else {
                (other.as_str(), predicate.as_str())
            };
            if !checked.insert(pair) {
                continue;
            }
            let (Some(first), Some(second)) = (by_predicate.get(pair.0), by_predicate.get(pair.1))
            else {
                continue;
            };
            for (edges, own, against) in [(first, pair.0, second), (second, pair.1, first)] {
                let against_name = if own == pair.0 { pair.1 } else { pair.0 };
                let held = against
                    .iter()
                    .filter_map(|edge| Some((edge.source.as_str(), edge.target.as_deref()?)))
                    .collect::<HashSet<_>>();
                for edge in edges {
                    if let Some(target) = edge.target.as_deref()
                        && held.contains(&(edge.source.as_str(), target))
                    {
                        push_relation_diagnostic(
                            result,
                            edge,
                            "relation_disjoint",
                            format!(
                                "Relation '{own}' is disjoint with '{against_name}', which also relates these notes."
                            ),
                        );
                    }
                }
            }
        }
    }
}
