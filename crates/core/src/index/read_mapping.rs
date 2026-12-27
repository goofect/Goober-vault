//! What the ontological mapping reads from the index (REQ-ONT-37 to REQ-ONT-39).

use super::*;
use crate::mapping::{GraphFacts, NoteFacts, QualifierFacts, StatementFacts, Target};

/// The value a property row holds, whatever column it is in.
fn stored_value(
    value_type: &str,
    text: Option<String>,
    number: Option<serde_json::Number>,
    json: Option<String>,
) -> Value {
    let parsed = json.and_then(|json| serde_json::from_str::<Value>(&json).ok());
    match (value_type, parsed, number) {
        // The index keeps a small whole number as a float: `3` is written `3`, not `3.0`.
        ("number", _, Some(number)) => match number.as_f64() {
            Some(float) if float.fract() == 0.0 && float.abs() < 9_007_199_254_740_992.0 => {
                Value::from(float as i64)
            }
            _ => Value::Number(number),
        },
        ("boolean", ..) => match text.as_deref() {
            Some("true" | "1") => Value::Bool(true),
            Some("false" | "0") => Value::Bool(false),
            _ => Value::Null,
        },
        (_, Some(value), _) => value,
        (_, None, _) => text.map(Value::String).unwrap_or(Value::Null),
    }
}

impl<C> IndexReader<C>
where
    C: Deref<Target = Connection>,
{
    /// Every indexed note and relation, with `include_inferred` the inferred ones too.
    /// Virtual `inverse` and `symmetric` mirrors are not statements: they follow from the
    /// declarations.
    pub fn mapping_facts(&self, include_inferred: bool) -> Result<GraphFacts> {
        let mut notes = BTreeMap::<String, NoteFacts>::new();
        {
            let mut stmt = self.conn.prepare_cached("SELECT file_id,path FROM files")?;
            for row in stmt.query_map([], |r| {
                Ok(NoteFacts {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    ..NoteFacts::default()
                })
            })? {
                let note = row?;
                notes.insert(note.id.clone(), note);
            }
        }
        {
            let mut stmt = self.conn.prepare_cached(
                "SELECT file_id,schema_id FROM schema_matches ORDER BY file_id,ordinal",
            )?;
            for row in
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            {
                let (file_id, schema) = row?;
                if let Some(note) = notes.get_mut(&file_id) {
                    note.schemas.push(schema);
                }
            }
        }
        {
            let mut stmt = self.conn.prepare_cached(
                "SELECT file_id,key,value_type,value_text,COALESCE(value_num,value_int),value_json
                   FROM properties WHERE scope_id=file_id AND conflict=0 ORDER BY file_id,prop_id",
            )?;
            for row in stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    get_number(r, 4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })? {
                let (file_id, key, value_type, text, number, json) = row?;
                let value = stored_value(&value_type, text, number, json);
                if let Some(note) = notes.get_mut(&file_id) {
                    note.properties.push((key, value_type, value));
                }
            }
        }

        let concepts = {
            let mut stmt = self.conn.prepare_cached(
                "SELECT entity_id,canonical_uri FROM entities WHERE entity_kind='concept'",
            )?;
            stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?
        };
        // A block is named by the note that holds it: relations join notes.
        let blocks = {
            let mut stmt = self
                .conn
                .prepare_cached("SELECT block_id,file_id FROM blocks")?;
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<HashMap<_, _>>>()?
        };
        let target_of = |entity: &str| -> Option<Target> {
            if let Some(uri) = concepts.get(entity) {
                return Some(Target::Concept {
                    id: entity.trim_start_matches("concept:").to_string(),
                    uri: uri.clone(),
                });
            }
            let file_id = blocks.get(entity).map_or(entity, String::as_str);
            notes
                .contains_key(file_id)
                .then(|| Target::Note(file_id.to_string()))
        };

        let mut qualifiers = HashMap::<i64, Vec<QualifierFacts>>::new();
        {
            let mut stmt = self.conn.prepare_cached(
                "SELECT edge_id,key,value_type,value_text,COALESCE(value_num,value_int),
                        target_entity_id
                   FROM assertion_qualifiers WHERE edge_id IS NOT NULL ORDER BY edge_id,qual_id",
            )?;
            for row in stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    get_number(r, 4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })? {
                let (edge_id, key, value_type, text, number, entity) = row?;
                // A list is stored as its JSON text.
                let json = (value_type == "list").then(|| text.clone()).flatten();
                let value = stored_value(&value_type, text, number, json);
                qualifiers.entry(edge_id).or_default().push(QualifierFacts {
                    key,
                    value_type,
                    value,
                    target: entity.as_deref().and_then(target_of),
                });
            }
        }

        let mut statements = Vec::new();
        {
            let mut stmt = self.conn.prepare_cached(
                "SELECT e.edge_id,e.source_file_id,e.predicate,e.target_file_id,e.target_raw
                   FROM relation_edges e ORDER BY e.source_file_id,e.predicate,e.edge_id",
            )?;
            for row in stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })? {
                let (edge_id, source, predicate, target_file, raw) = row?;
                let name = raw.split(['#', '|']).next().unwrap_or("").trim();
                let target = match target_file {
                    Some(file_id) => Target::Note(file_id),
                    None => name
                        .split_once(':')
                        .and_then(|(scheme, id)| {
                            target_of(&crate::concepts::entity_id(scheme.trim(), id.trim()))
                        })
                        .unwrap_or_else(|| Target::Unresolved(name.to_string())),
                };
                statements.push(StatementFacts {
                    source,
                    predicate,
                    target,
                    qualifiers: qualifiers.remove(&edge_id).unwrap_or_default(),
                    inferred: false,
                });
            }
        }
        if include_inferred {
            let mut stmt = self.conn.prepare_cached(
                "SELECT source_entity_id,predicate,target_entity_id FROM cache_inferred_edges
                  ORDER BY source_entity_id,predicate,target_entity_id",
            )?;
            for row in stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })? {
                let (source, predicate, target) = row?;
                if let Some(target) = target_of(&target)
                    && notes.contains_key(&source)
                {
                    statements.push(StatementFacts {
                        source,
                        predicate,
                        target,
                        qualifiers: Vec::new(),
                        inferred: true,
                    });
                }
            }
        }
        Ok(GraphFacts {
            notes: notes.into_values().collect(),
            statements,
            concepts: concepts.into_iter().collect(),
            correspondences: Default::default(),
        })
    }
}
