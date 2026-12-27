//! What a relation declares may or must be said under it (REQ-ONT-36). Every finding is a
//! warning on the note that wrote the relation; nothing is refused.

use super::*;
use crate::predicates::{PredicateRegistry, QualifierRule};

const MISSING: &str = "relation_qualifier_missing";
const TYPE: &str = "relation_qualifier_type";
const RANGE: &str = "relation_qualifier_range";

struct Said {
    value_type: String,
    target: Option<String>,
}

fn type_fits(declared: &str, found: &str) -> bool {
    declared == found || (declared == "text" && found == "enum")
}

pub(super) fn refresh_qualifier_rules(
    tx: &Transaction<'_>,
    predicates: &PredicateRegistry,
) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM diagnostics WHERE source_tag='metadata' AND code IN (?1,?2,?3)",
        params![MISSING, TYPE, RANGE],
    )?;
    if predicates
        .definitions
        .values()
        .all(|definition| definition.qualifiers.is_empty())
    {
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
    let mut said = HashMap::<(i64, String), Vec<Said>>::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT edge_id,key,value_type,target_entity_id FROM assertion_qualifiers
              WHERE edge_id IS NOT NULL",
        )?;
        for row in stmt.query_map([], |r| {
            Ok((
                (r.get::<_, i64>(0)?, r.get::<_, String>(1)?),
                Said {
                    value_type: r.get(2)?,
                    target: r.get(3)?,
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
        for (key, rule) in &definition.qualifiers {
            let under = format!("under '{predicate}:: {target}'");
            let Some(values) = said.get(&(edge_id, key.clone())) else {
                if rule.required {
                    warn(MISSING, format!("'{key}' is required {under}."))?;
                }
                continue;
            };
            for value in values {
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
