//! What a relation declares may or must be said: the qualifiers under a statement
//! (REQ-ONT-36) and the fewest targets a note names (REQ-ONT-40). These are stored, so the
//! Problems panel lists them. Every finding is a warning on the note; nothing is refused.

use super::*;
use crate::predicates::{PredicateRegistry, QualifierRule};

const MISSING: &str = "relation_qualifier_missing";
const TYPE: &str = "relation_qualifier_type";
const RANGE: &str = "relation_qualifier_range";
const VALUE: &str = "relation_qualifier_value";
const REPEATED: &str = "relation_qualifier_repeated";
const UNDECLARED: &str = "relation_qualifier_undeclared";
const MINIMUM: &str = "relation_min_cardinality";

struct Said {
    value_type: String,
    target: Option<String>,
    /// The value as written, for `values`.
    text: Option<String>,
    number: Option<f64>,
}

/// Whether `value` keeps inside the rule's `values`, `min` and `max`.
fn value_fits(rule: &QualifierRule, value: &Said) -> bool {
    if !rule.values.is_empty()
        && !value
            .text
            .as_ref()
            .is_some_and(|text| rule.values.contains(text))
    {
        return false;
    }
    let bound = |bound: &Option<serde_json::Number>| bound.as_ref().and_then(|n| n.as_f64());
    let (min, max) = (bound(&rule.min), bound(&rule.max));
    if min.is_none() && max.is_none() {
        return true;
    }
    value.number.is_some_and(|number| {
        min.is_none_or(|min| number >= min) && max.is_none_or(|max| number <= max)
    })
}

fn type_fits(declared: &str, found: &str) -> bool {
    declared == found || (declared == "text" && found == "enum")
}

/// `min`: every note in the domain names at least that many targets. A note that names none
/// has no statement to mark, so the finding sits on the note under the relation's name.
fn refresh_minimums(tx: &Transaction<'_>, predicates: &PredicateRegistry) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM diagnostics WHERE source_tag='metadata' AND code=?1",
        [MINIMUM],
    )?;
    let mut short = tx.prepare_cached(
        "SELECT DISTINCT m.file_id FROM schema_matches m
          WHERE m.schema_id=?2
            AND (SELECT COUNT(DISTINCT COALESCE(e.target_file_id, e.target_raw))
                   FROM relation_edges e
                  WHERE e.predicate=?1 AND e.source_file_id=m.file_id) < ?3",
    )?;
    let mut insert = tx.prepare_cached(
        "INSERT INTO diagnostics(file_id,code,severity,message,source_tag,key)
         VALUES(?1,?2,'warning',?3,'metadata',?4)",
    )?;
    for (predicate, definition) in &predicates.definitions {
        let Some(min) = definition.min else {
            continue;
        };
        let mut notes = std::collections::BTreeSet::<String>::new();
        for schema in &definition.domain {
            let found = short.query_map(params![predicate, schema, min], |r| r.get(0))?;
            for note in found {
                notes.insert(note?);
            }
        }
        let wanted = match min {
            1 => "a target".to_string(),
            min => format!("at least {min} targets"),
        };
        let message = format!("Relation '{predicate}' needs {wanted} here.");
        for note in notes {
            insert.execute(params![note, MINIMUM, message, predicate])?;
        }
    }
    Ok(())
}

pub(super) fn refresh_qualifier_rules(
    tx: &Transaction<'_>,
    predicates: &PredicateRegistry,
) -> rusqlite::Result<()> {
    refresh_minimums(tx, predicates)?;
    tx.execute(
        "DELETE FROM diagnostics WHERE source_tag='metadata' AND code IN (?1,?2,?3,?4,?5,?6)",
        params![MISSING, TYPE, RANGE, VALUE, REPEATED, UNDECLARED],
    )?;
    if predicates.definitions.values().all(|definition| {
        definition.qualifiers.is_empty() && definition.closed_qualifiers != Some(true)
    }) {
        return Ok(());
    }
    let edges = {
        let mut stmt = tx.prepare_cached(
            "SELECT edge_id,predicate,source_file_id,target_raw,byte_start,byte_end
               FROM relation_edges WHERE origin IN ('authored','both') ORDER BY edge_id",
        )?;
        stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, Option<i64>>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut said = std::collections::BTreeMap::<(i64, String), Vec<Said>>::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT edge_id,key,value_type,target_entity_id,
                    COALESCE(value_text, CAST(value_int AS TEXT),
                             CASE WHEN value_num = CAST(value_num AS INTEGER)
                                  THEN CAST(CAST(value_num AS INTEGER) AS TEXT)
                                  ELSE CAST(value_num AS TEXT) END),
                    COALESCE(value_num, value_int)
               FROM assertion_qualifiers WHERE edge_id IS NOT NULL ORDER BY qual_id",
        )?;
        for row in stmt.query_map([], |r| {
            Ok((
                (r.get::<_, i64>(0)?, r.get::<_, String>(1)?),
                Said {
                    value_type: r.get(2)?,
                    target: r.get(3)?,
                    text: r.get(4)?,
                    number: r.get(5)?,
                },
            ))
        })? {
            let (key, value) = row?;
            said.entry(key).or_default().push(value);
        }
    }
    let mut matches = tx.prepare_cached(
        "SELECT schema_id FROM schema_matches
          WHERE file_id=COALESCE((SELECT file_id FROM blocks WHERE block_id=?1),?1)",
    )?;
    let mut insert = tx.prepare_cached(
        "INSERT INTO diagnostics(file_id,code,severity,message,source_tag,key,byte_start,byte_end)
         VALUES(?1,?2,'warning',?3,'metadata',?4,?5,?6)",
    )?;
    for (edge_id, predicate, source, target, start, end) in edges {
        let Some(definition) = predicates.definitions.get(&predicate) else {
            continue;
        };
        let mut warn = |code: &str, message: String| {
            insert.execute(params![source, code, message, predicate, start, end])
        };
        let under = format!("under '{predicate}:: {target}'");
        if definition.closed_qualifiers == Some(true) {
            let undeclared = said
                .range((edge_id, String::new())..)
                .take_while(|((edge, _), _)| *edge == edge_id)
                .filter(|((_, key), _)| !definition.qualifiers.contains_key(key));
            for ((_, key), _) in undeclared {
                warn(
                    UNDECLARED,
                    format!("'{key}' {under} is not a qualifier '{predicate}' declares."),
                )?;
            }
        }
        for (key, rule) in &definition.qualifiers {
            let Some(values) = said.get(&(edge_id, key.clone())) else {
                if rule.required {
                    warn(MISSING, format!("'{key}' is required {under}."))?;
                }
                continue;
            };
            if rule.single && values.len() > 1 {
                warn(REPEATED, format!("'{key}' {under} may be said only once."))?;
            }
            for value in values {
                if !value_fits(rule, value) {
                    let wanted = if rule.values.is_empty() {
                        match (&rule.min, &rule.max) {
                            (Some(min), Some(max)) => format!("a number from {min} to {max}"),
                            (Some(min), None) => format!("a number, {min} or more"),
                            (None, max) => format!(
                                "a number, {} or less",
                                max.as_ref().map(ToString::to_string).unwrap_or_default()
                            ),
                        }
                    } else {
                        format!("one of: {}", rule.values.join(", "))
                    };
                    warn(VALUE, format!("'{key}' {under} must be {wanted}."))?;
                    continue;
                }
                let QualifierRule {
                    value_type,
                    range,
                    relation,
                    ..
                } = rule;
                // A range or another relation both mean the value names something.
                let wanted = value_type
                    .as_deref()
                    .or((!range.is_empty() || relation.is_some()).then_some("link"));
                if let Some(wanted) = wanted
                    && !type_fits(wanted, &value.value_type)
                {
                    warn(TYPE, format!("'{key}' {under} must be a {wanted}."))?;
                    continue;
                }
                let inherited = relation
                    .as_deref()
                    .and_then(|name| predicates.definitions.get(name))
                    .map(|definition| definition.range.as_slice())
                    .unwrap_or_default();
                for allowed in [range.as_slice(), inherited] {
                    if allowed.is_empty() {
                        continue;
                    }
                    let fits = match &value.target {
                        Some(entity) => matches
                            .query_map([entity], |r| r.get::<_, String>(0))?
                            .collect::<rusqlite::Result<Vec<_>>>()?
                            .iter()
                            .any(|schema| allowed.contains(schema)),
                        None => false,
                    };
                    if !fits {
                        warn(
                            RANGE,
                            format!("'{key}' {under} must link to: {}.", allowed.join(", ")),
                        )?;
                        break;
                    }
                }
            }
        }
    }
    Ok(())
}
