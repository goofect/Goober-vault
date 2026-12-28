//! Effective property resolution and the per-note query caches.

use super::*;
use crate::metadata::SCOPE_MAX_DEPTH;

pub(super) fn remove_db(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

/// Replaces an index that must be rebuilt (REQ-STO-07). The new
/// database is created beside the old one under a temporary name and closed cleanly, then
/// the old file's `-wal` and `-shm` sidecars are removed and the new file is renamed over
/// it in one step. The index is never absent from its path for longer than that rename, and
/// a stale sidecar can never be read against the new file.
pub(super) fn rebuild_db(path: &Path) -> std::result::Result<Connection, OpenFailure> {
    let temp = PathBuf::from(format!("{}.rebuild", path.display()));
    remove_db(&temp);
    let built = try_open(&temp).and_then(|conn| {
        // Leave one self-contained file: no WAL to carry over, nothing to checkpoint later.
        conn.pragma_update(None, "wal_checkpoint", "TRUNCATE")
            .and_then(|()| conn.pragma_update(None, "journal_mode", "DELETE"))
            .map_err(OpenFailure::from_sql)?;
        conn.close()
            .map_err(|(_, error)| OpenFailure::from_sql(error))
    });
    if let Err(error) = built {
        remove_db(&temp);
        return Err(error);
    }
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", path.display()));
    }
    if fs::rename(&temp, path).is_err() {
        // Some platforms refuse to rename over an open file. Fall back to delete then rename.
        let _ = fs::remove_file(path);
        if let Err(error) = fs::rename(&temp, path) {
            remove_db(&temp);
            return Err(OpenFailure::Fatal(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CANTOPEN),
                Some(format!(
                    "could not move the rebuilt index into place: {error}"
                )),
            )));
        }
    }
    try_open(path)
}

pub(super) fn delete_query_caches_for_file(
    tx: &Transaction<'_>,
    file_id: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM cache_block_ancestry
          WHERE block_id IN (SELECT block_id FROM blocks WHERE file_id=?1)",
        [&file_id],
    )?;
    tx.execute(
        "DELETE FROM cache_effective_properties
          WHERE scope_id IN (SELECT block_id FROM blocks WHERE file_id=?1)",
        [&file_id],
    )?;
    Ok(())
}

pub(super) fn is_unset_property(property: &ExtractedProperty) -> bool {
    if property.origin == PropertyOrigin::Catalog {
        is_catalog_unset_value(&property.value)
    } else {
        property.value.as_str() == Some("!unset")
    }
}

pub(super) fn resolve_index_effective_properties(
    target: Option<&str>,
    parents: &HashMap<String, Option<String>>,
    properties: &[ExtractedProperty],
    schema: &ResolvedSchema,
) -> Vec<EffectiveProperty> {
    let mut scope_depths = HashMap::<Option<String>, u32>::new();
    let mut scope_limit_exceeded = false;
    if let Some(target) = target {
        let mut current = Some(target.to_string());
        let mut depth = 0;
        let mut seen = HashSet::new();
        while let Some(scope) = current {
            if depth > SCOPE_MAX_DEPTH || !seen.insert(scope.clone()) {
                break;
            }
            scope_limit_exceeded |= depth == SCOPE_MAX_DEPTH;
            current = parents.get(&scope).cloned().flatten();
            scope_depths.insert(Some(scope), depth);
            depth += 1;
        }
        scope_depths.insert(None, depth);
    } else {
        scope_depths.insert(None, 0);
    }
    // Only the target's chain takes part: another scope must not choose a key's spelling
    // (Appendix A takes it from the target's candidates).
    let properties = properties
        .iter()
        .filter(|property| scope_depths.contains_key(&property.block_id))
        .cloned()
        .collect::<Vec<_>>();

    let mut remove = HashSet::<usize>::new();
    let mut ignored = BTreeMap::<String, Vec<MetadataDiagnostic>>::new();
    let mut fallback = HashMap::<String, (ExtractedProperty, u32, bool)>::new();
    let mut nearest_contributor_depth = HashMap::<String, u32>::new();
    let mut unset_keys = HashSet::<String>::new();
    // Combining merges with no value, by key: the status and the scope to point at.
    let mut problems = BTreeMap::<String, (&str, ExtractedProperty, u32)>::new();
    for (key, field) in &schema.fields {
        if !matches!(field.merge.as_str(), "union" | "intersect" | "min" | "max") {
            continue;
        }
        let normalized = key.to_lowercase();
        let mut scopes = HashMap::<Option<String>, Vec<usize>>::new();
        for (index, property) in properties.iter().enumerate() {
            if property.key.eq_ignore_ascii_case(key) {
                scopes
                    .entry(property.block_id.clone())
                    .or_default()
                    .push(index);
            }
        }
        let unset_depth = scopes
            .iter()
            .filter_map(|(scope, indices)| {
                if indices.len() != 1 {
                    return None;
                }
                let property = &properties[indices[0]];
                (is_unset_property(property)
                    && !property.conflicted
                    && (property.origin == PropertyOrigin::Catalog) == (field.storage == "app"))
                    .then(|| scope_depths.get(scope).copied())
                    .flatten()
            })
            .min();
        if unset_depth.is_some() {
            unset_keys.insert(normalized.clone());
        }
        let extreme = matches!(field.merge.as_str(), "min" | "max");
        let mut wrong: Option<(ExtractedProperty, u32)> = None;
        // The nearest number and the nearest date a `min` or `max` reaches.
        let (mut number, mut date) = (None::<u32>, None::<u32>);
        let mut reached = Vec::<(ExtractedProperty, u32)>::new();
        for (scope, indices) in scopes {
            let depth = scope_depths.get(&scope).copied().unwrap_or(0);
            if unset_depth.is_some_and(|unset_depth| depth >= unset_depth) {
                continue;
            }
            let values = indices
                .iter()
                .map(|index| &properties[*index])
                .collect::<Vec<_>>();
            let misplaced = values.iter().find(|property| {
                (property.origin == PropertyOrigin::Catalog) != (field.storage == "app")
            });
            if let Some(property) = misplaced {
                let name = scope.as_deref().unwrap_or("file root");
                ignored
                    .entry(normalized.clone())
                    .or_default()
                    .push(MetadataDiagnostic {
                        code: "storage_conflict".into(),
                        message: format!(
                            "The '{}' merge ignored scope '{name}' for key '{key}' because its stored value conflicts with the declared storage.",
                            field.merge
                        ),
                        block_id: scope.clone(),
                        span: property.value_span.clone(),
                        source: None,
                        severity: None,
                    });
                let replace =
                    fallback
                        .get(&normalized)
                        .is_none_or(|(_, current_depth, current_conflict)| {
                            !current_conflict || depth < *current_depth
                        });
                if replace {
                    let source = values
                        .iter()
                        .find(|property| property.origin == PropertyOrigin::Catalog)
                        .copied()
                        .unwrap_or(*property);
                    fallback.insert(normalized.clone(), (source.clone(), depth, true));
                }
                remove.extend(indices);
                continue;
            }
            if values.len() != 1 || values[0].conflicted {
                let source = values
                    .iter()
                    .find(|property| property.origin == PropertyOrigin::Catalog)
                    .copied()
                    .unwrap_or(values[0]);
                let replace =
                    fallback
                        .get(&normalized)
                        .is_none_or(|(_, current_depth, current_conflict)| {
                            !current_conflict || depth < *current_depth
                        });
                if replace {
                    fallback.insert(normalized.clone(), (source.clone(), depth, true));
                }
                continue;
            }
            if is_unset_property(values[0]) {
                continue;
            }
            let property = values[0];
            if merge_value_fits(&field.merge, field.value_type, property) {
                if extreme {
                    let kind = field.value_type.unwrap_or(property.value_type);
                    let nearest = if kind == PropertyType::Number {
                        &mut number
                    } else {
                        &mut date
                    };
                    *nearest = Some(nearest.map_or(depth, |current| current.min(depth)));
                    reached.push((property.clone(), depth));
                }
                nearest_contributor_depth
                    .entry(normalized.clone())
                    .and_modify(|nearest| *nearest = (*nearest).min(depth))
                    .or_insert(depth);
                continue;
            }

            let name = scope.as_deref().unwrap_or("file root");
            // An empty value is no value, not a wrong one: the scope is only left out.
            let empty = property.value.is_null() || property.value.as_str() == Some("");
            ignored
                .entry(normalized.clone())
                .or_default()
                .push(MetadataDiagnostic {
                    code: "merge_value_type".into(),
                    message: if empty {
                        format!(
                            "The '{}' merge for key '{key}' left out scope '{name}' because its value is empty.",
                            field.merge
                        )
                    } else {
                        format!(
                            "The '{}' merge for key '{key}' has no value because scope '{name}' holds a value of the wrong type.",
                            field.merge
                        )
                    },
                    block_id: scope.clone(),
                    span: property.value_span.clone(),
                    source: None,
                    severity: Some(DiagnosticSeverity::Info),
                });
            if !empty && wrong.as_ref().is_none_or(|(_, current)| depth < *current) {
                wrong = Some((property.clone(), depth));
            }
            let replace =
                fallback
                    .get(&normalized)
                    .is_none_or(|(_, current_depth, current_conflict)| {
                        !*current_conflict && depth < *current_depth
                    });
            if replace {
                fallback.insert(normalized.clone(), (property.clone(), depth, false));
            }
            remove.extend(indices);
        }
        let mixed = number.is_some() && date.is_some();
        let offending = wrong.or_else(|| {
            mixed
                .then(|| reached.into_iter().min_by_key(|(_, depth)| *depth))
                .flatten()
        });
        if let Some((property, depth)) = offending {
            let status = if mixed {
                let diagnostics = ignored.entry(normalized.clone()).or_default();
                diagnostics.push(MetadataDiagnostic {
                    code: "merge_type_conflict".into(),
                    message: format!(
                        "The '{}' merge for key '{key}' has no value because its scopes hold both numbers and dates.",
                        field.merge
                    ),
                    block_id: property.block_id.clone(),
                    span: property.value_span.clone(),
                    source: None,
                    severity: Some(DiagnosticSeverity::Info),
                });
                // Without this the diagnostic is dropped when every scope fits.
                fallback
                    .entry(normalized.clone())
                    .or_insert_with(|| (property.clone(), depth, false));
                "type_conflict"
            } else {
                "invalid_type"
            };
            problems.insert(normalized.clone(), (status, property, depth));
        }
    }

    let mut filtered = properties
        .iter()
        .enumerate()
        .filter(|(index, _)| !remove.contains(index))
        .map(|(_, property)| property.clone())
        .collect::<Vec<_>>();
    for property in &mut filtered {
        if is_unset_property(property) {
            property.value = Value::String("!unset".into());
        } else if property.origin == PropertyOrigin::Catalog
            && property.value.as_str() == Some("!unset")
        {
            property.value = Value::Null;
        }
    }
    let list_merge_keys = schema
        .fields
        .iter()
        .filter(|(_, field)| matches!(field.merge.as_str(), "union" | "intersect"))
        .map(|(key, _)| key.to_lowercase())
        .collect::<HashSet<_>>();
    for property in &mut filtered {
        if !list_merge_keys.contains(&property.key.to_lowercase()) {
            continue;
        }
        let Some(items) = property.value.as_array_mut() else {
            continue;
        };
        let mut unique = Vec::with_capacity(items.len());
        for item in std::mem::take(items) {
            if !unique.contains(&item) {
                unique.push(item);
            }
        }
        *items = unique;
    }
    let temporal_keys = schema
        .fields
        .iter()
        .filter(|(key, field)| {
            matches!(field.merge.as_str(), "min" | "max")
                && (matches!(
                    field.value_type,
                    Some(PropertyType::Date) | Some(PropertyType::Datetime)
                ) || properties.iter().any(|property| {
                    property.key.eq_ignore_ascii_case(key)
                        && matches!(
                            property.value_type,
                            PropertyType::Date | PropertyType::Datetime
                        )
                }))
        })
        .map(|(key, _)| key.to_lowercase())
        .collect::<HashSet<_>>();
    let temporal_value_type = |key: &str, value_type| {
        schema
            .fields
            .iter()
            .find(|(field_key, _)| field_key.eq_ignore_ascii_case(key))
            .and_then(|(_, field)| {
                matches!(
                    field.value_type,
                    Some(PropertyType::Date) | Some(PropertyType::Datetime)
                )
                .then_some(field.value_type)
                .flatten()
            })
            .unwrap_or(value_type)
    };
    for property in &mut filtered {
        if temporal_keys.contains(&property.key.to_lowercase()) {
            let value_type = temporal_value_type(&property.key, property.value_type);
            // Only dates become numbers here: a number stays as written (REQ-PRP-11).
            if matches!(value_type, PropertyType::Date | PropertyType::Datetime)
                && let Some(value) = indexed_value_number(value_type, &property.value)
            {
                property.value = Value::from(value);
            }
        }
    }
    let mut resolved = resolve_effective_properties(target, parents, &filtered, schema);
    for property in &mut resolved {
        if property.conflicted
            || property.origin != PropertyOrigin::Catalog
            || property.value != Some(Value::Null)
            || !schema.fields.iter().any(|(key, field)| {
                key.eq_ignore_ascii_case(&property.key) && field.merge == "override"
            })
        {
            continue;
        }
        if properties.iter().any(|source| {
            source.origin == PropertyOrigin::Catalog
                && source.block_id == property.source_block_id
                && source.key.eq_ignore_ascii_case(&property.key)
                && source.value.as_str() == Some("!unset")
        }) {
            property.value = Some(Value::String("!unset".into()));
        }
    }
    for property in &mut resolved {
        if let Some(depth) = nearest_contributor_depth.get(&property.key.to_lowercase()) {
            property.inheritance_depth = *depth;
        }
        if !temporal_keys.contains(&property.key.to_lowercase()) || property.value.is_none() {
            continue;
        }
        if let Some(source) = properties.iter().find(|candidate| {
            candidate.key.eq_ignore_ascii_case(&property.key)
                && candidate.block_id == property.source_block_id
                && candidate.origin == property.origin
                && indexed_value_number(
                    temporal_value_type(&candidate.key, candidate.value_type),
                    &candidate.value,
                )
                .is_some()
        }) {
            property.value = Some(source.value.clone());
        }
    }
    for (key, mut diagnostics) in ignored {
        diagnostics.sort_by(|left, right| {
            scope_depths
                .get(&left.block_id)
                .cmp(&scope_depths.get(&right.block_id))
                .then_with(|| left.code.cmp(&right.code))
                .then_with(|| left.message.cmp(&right.message))
        });
        let Some((template, depth, conflict)) = fallback.remove(&key) else {
            continue;
        };
        if let Some(property) = resolved
            .iter_mut()
            .find(|property| property.key.eq_ignore_ascii_case(&key))
        {
            if !nearest_contributor_depth.contains_key(&key) && !unset_keys.contains(&key) {
                property.value = None;
                property.conflicted = conflict;
                property.source_block_id = template.block_id.clone();
                property.origin = template.origin;
                property.inheritance_depth = depth;
                property.axis = (depth > 0).then(|| "structural".into());
                property.source = None;
            }
            property.diagnostics.extend(diagnostics);
        } else {
            let value_type = schema
                .fields
                .iter()
                .find(|(field_key, _)| field_key.eq_ignore_ascii_case(&key))
                .and_then(|(_, field)| field.value_type)
                .unwrap_or(template.value_type);
            resolved.push(EffectiveProperty {
                key: template.key,
                value_type,
                value: None,
                source: None,
                source_block_id: template.block_id,
                origin: template.origin,
                axis: (depth > 0).then(|| "structural".into()),
                inheritance_depth: depth,
                conflicted: conflict,
                conflict_kind: None,
                diagnostics,
            });
        }
    }
    // No value and no default: the merge has a result, and it is that there is none.
    for (key, (status, template, depth)) in problems {
        let Some(property) = resolved
            .iter_mut()
            .find(|property| property.key.eq_ignore_ascii_case(&key))
        else {
            continue;
        };
        property.value = None;
        property.conflicted = true;
        property.conflict_kind = Some(status.to_string());
        property.source_block_id = template.block_id;
        property.origin = template.origin;
        property.inheritance_depth = depth;
        property.axis = (depth > 0).then(|| "structural".into());
        property.source = None;
    }
    if scope_limit_exceeded {
        for property in &mut resolved {
            property.value = None;
            property.diagnostics.push(MetadataDiagnostic {
                code: "scope_depth_limit".into(),
                message: format!(
                    "Structural inheritance for key '{}' from scope '{}' exceeded the {SCOPE_MAX_DEPTH}-depth limit; no effective value is available.",
                    property.key,
                    target.unwrap_or("file root")
                ),
                block_id: target.map(str::to_owned),
                span: None,
                source: None,
                severity: Some(DiagnosticSeverity::Info),
            });
        }
    }
    resolved
}

pub(super) fn merge_value_fits(
    strategy: &str,
    declared_type: Option<PropertyType>,
    property: &ExtractedProperty,
) -> bool {
    match strategy {
        "union" | "intersect" => {
            property.value_type == PropertyType::List && property.value.is_array()
        }
        "min" | "max" => match declared_type.unwrap_or(property.value_type) {
            PropertyType::Number => property.value.as_f64().is_some(),
            PropertyType::Date => property.value.as_str().is_some_and(|value| {
                value.len() == 10 && chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok()
            }),
            PropertyType::Datetime => property
                .value
                .as_str()
                .is_some_and(|value| chrono::DateTime::parse_from_rfc3339(value).is_ok()),
            _ => false,
        },
        _ => true,
    }
}

pub(super) fn indexed_value_number(value_type: PropertyType, value: &Value) -> Option<f64> {
    match value_type {
        PropertyType::Number => value.as_f64(),
        PropertyType::Date => value
            .as_str()
            .and_then(|value| chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").ok())
            .and_then(|date| date.and_hms_opt(0, 0, 0))
            .map(|date| date.and_utc().timestamp_millis() as f64),
        PropertyType::Datetime => value
            .as_str()
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
            .map(|date| date.timestamp_millis() as f64),
        _ => value.as_f64(),
    }
}

pub(super) fn refresh_note_query_caches(
    tx: &Transaction<'_>,
    file_id: &str,
    analysis: &Analysis,
    block_ids: &[String],
) -> rusqlite::Result<()> {
    let mut insert_ancestry = tx.prepare_cached(
        "INSERT INTO cache_block_ancestry(block_id,ancestor_id,depth) VALUES(?1,?2,?3)",
    )?;
    for (ordinal, target_id) in block_ids.iter().enumerate() {
        let mut current = Some((ordinal, 0u32));
        while let Some((ancestor_ordinal, depth)) = current {
            if depth > SCOPE_MAX_DEPTH {
                break;
            }
            let Some(ancestor_id) = block_ids.get(ancestor_ordinal) else {
                break;
            };
            insert_ancestry.execute(params![target_id, ancestor_id, depth])?;
            current = analysis
                .blocks
                .get(ancestor_ordinal)
                .and_then(|block| block.parent_ordinal)
                .map(|parent| (parent as usize, depth + 1));
        }
    }
    drop(insert_ancestry);

    let has_properties: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM properties WHERE file_id=?1)",
        [&file_id],
        |row| row.get(0),
    )?;
    if !has_properties {
        return Ok(());
    }

    let reader = IndexReader::borrowed(tx);
    let IndexedPropertyData {
        parents,
        properties,
        schema,
        blocks,
        property_json,
    } = reader
        .indexed_property_data(file_id)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    let mut insert_effective = tx.prepare_cached(
        "INSERT INTO cache_effective_properties(
           scope_id,key,value_type,value_text,value_num,value_int,value_json,source_scope_id,
           origin,depth,has_conflict,limit_exceeded
         ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
    )?;
    let mut by_scope = HashMap::<Option<&str>, Vec<usize>>::new();
    for (index, property) in properties.iter().enumerate() {
        let scope = property.block_id.as_deref();
        by_scope.entry(scope).or_default().push(index);
    }
    for target_id in block_ids {
        // Only the chain's properties, so a block's cost does not grow with the whole note.
        let mut chain = by_scope.get(&None).cloned().unwrap_or_default();
        let mut scope = Some(target_id.as_str());
        for _ in 0..=SCOPE_MAX_DEPTH {
            let Some(id) = scope else { break };
            chain.extend(by_scope.get(&Some(id)).into_iter().flatten());
            scope = parents.get(id).and_then(Option::as_deref);
        }
        if chain.is_empty() {
            continue;
        }
        // Property order decides a key's spelling.
        chain.sort_unstable();
        chain.dedup();
        let local = chain
            .iter()
            .map(|&index| properties[index].clone())
            .collect::<Vec<_>>();
        let schema = block_schema(&schema, &blocks, target_id);
        let resolved =
            resolve_index_effective_properties(Some(target_id), &parents, &local, &schema);
        let merge_modes = schema
            .fields
            .iter()
            .map(|(key, field)| (key.to_lowercase(), field.merge.as_str()))
            .collect::<HashMap<_, _>>();
        for property in resolved {
            if matches!(
                property.origin,
                PropertyOrigin::Default | PropertyOrigin::Virtual
            ) {
                continue;
            }
            let value_type = match property.value_type {
                PropertyType::Text => "text",
                PropertyType::Number => "number",
                PropertyType::Boolean => "boolean",
                PropertyType::Date => "date",
                PropertyType::Datetime => "datetime",
                PropertyType::Link => "link",
                PropertyType::Enum => "enum",
                PropertyType::List => "list",
            };
            let origin = match property.origin {
                PropertyOrigin::Frontmatter => "frontmatter",
                PropertyOrigin::Line => "line",
                PropertyOrigin::Span => "span",
                PropertyOrigin::Catalog => "catalog",
                PropertyOrigin::Virtual | PropertyOrigin::Default => unreachable!(),
            };
            let value_text = property.value.as_ref().and_then(|value| match value {
                Value::String(value) => Some(value.clone()),
                Value::Bool(value) => Some(value.to_string()),
                _ => None,
            });
            let merge_mode = merge_modes
                .get(&property.key.to_lowercase())
                .copied()
                .unwrap_or("override");
            // The columns follow the value, not the declared type: a value of the wrong type is
            // kept as it is.
            let value_int = property.value.as_ref().and_then(integer_beyond_double);
            let value_num = property
                .value
                .as_ref()
                .filter(|_| value_int.is_none())
                .and_then(|value| match property.value_type {
                    PropertyType::Date | PropertyType::Datetime
                        if matches!(merge_mode, "min" | "max") =>
                    {
                        indexed_value_number(property.value_type, value)
                    }
                    _ if value.is_number() => value.as_f64(),
                    _ => None,
                });
            let value_json = if matches!(merge_mode, "union" | "intersect") {
                property.value.as_ref().map(Value::to_string)
            } else if property.value.is_some() {
                property_json
                    .get(&(
                        property.source_block_id.clone(),
                        property.key.to_lowercase(),
                        origin.to_string(),
                    ))
                    .cloned()
                    .flatten()
            } else {
                None
            };
            let limit_exceeded = property
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "scope_depth_limit");
            insert_effective.execute(params![
                target_id,
                property.key,
                value_type,
                value_text,
                value_num,
                value_int,
                value_json,
                // A value written on the note itself comes from the note's own scope.
                property.source_block_id.as_deref().unwrap_or(file_id),
                origin,
                property.inheritance_depth,
                property.conflicted,
                limit_exceeded
            ])?;
        }
    }
    Ok(())
}
