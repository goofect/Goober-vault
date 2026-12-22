//! Effective property resolution across scopes and merge modes.

use super::*;

/// How many ancestors a value is inherited through (`docs/contracts/defaults.toml`,
/// `block_ancestry.max_depth`). The schema's views hold the same number.
pub(crate) const SCOPE_MAX_DEPTH: u32 = 128;

/// Resolves a block's properties over its parent chain and file root. `parents` maps each
/// catalog block ID to its direct parent ID; `None` means the file root. Catalog rows are
/// passed in `properties` with `origin = Catalog` and no source span.
pub fn resolve_effective_properties(
    target: Option<&str>,
    parents: &HashMap<String, Option<String>>,
    properties: &[ExtractedProperty],
    schema: &ResolvedSchema,
) -> Vec<EffectiveProperty> {
    let mut scopes = Vec::<(Option<String>, u32)>::new();
    if let Some(target) = target {
        let mut current = Some(target.to_string());
        let mut depth = 0u32;
        let mut seen = HashSet::new();
        while let Some(id) = current {
            if depth > SCOPE_MAX_DEPTH || !seen.insert(id.clone()) {
                break;
            }
            current = parents.get(&id).cloned().flatten();
            scopes.push((Some(id), depth));
            depth += 1;
        }
        scopes.push((None, depth));
    } else {
        scopes.push((None, 0));
    }

    let mut keys = BTreeMap::<String, ()>::new();
    let applicable_scopes = scopes
        .iter()
        .map(|(scope, _)| scope.clone())
        .collect::<HashSet<_>>();
    for property in properties {
        if applicable_scopes.contains(&property.block_id) {
            keys.insert(property.key.to_lowercase(), ());
        }
    }
    for key in schema.fields.keys() {
        keys.insert(key.to_lowercase(), ());
    }
    let mut out = Vec::new();
    for normalized in keys.keys() {
        let spelling = properties
            .iter()
            .find(|p| p.key.to_lowercase() == *normalized)
            .map(|p| &p.key)
            .or_else(|| {
                schema
                    .fields
                    .keys()
                    .find(|key| key.to_lowercase() == *normalized)
            })
            .unwrap_or(normalized)
            .clone();
        let candidates = properties
            .iter()
            .filter(|p| {
                p.key.eq_ignore_ascii_case(&spelling) && applicable_scopes.contains(&p.block_id)
            })
            .collect::<Vec<_>>();
        let field = schema.fields.get(&spelling).or_else(|| {
            schema
                .fields
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(&spelling))
                .map(|(_, field)| field)
        });
        let storage = field.map(|f| f.storage.as_str()).unwrap_or("markdown");
        let scope_candidates = |scope: &Option<String>| {
            candidates
                .iter()
                .filter(|p| &p.block_id == scope)
                .copied()
                .collect::<Vec<_>>()
        };

        let strategy = field
            .map(|field| field.merge.as_str())
            .unwrap_or("override");
        let mut chosen: Option<(&ExtractedProperty, u32, bool)> = None;
        let mut merged: Option<Value> = None;
        let mut blocked = false;
        let mut cleared = false;
        let combining = matches!(strategy, "union" | "intersect" | "min" | "max");
        let mut skipped: Option<(&ExtractedProperty, u32)> = None;
        let mut misstored = false;
        for (scope, depth) in &scopes {
            let found = scope_candidates(scope);
            if found.is_empty() {
                continue;
            }
            // A value in the undeclared store, alone or beside the declared one, conflicts
            // at this scope only (D32).
            if let Some(&wrong) = found
                .iter()
                .find(|p| (p.origin == PropertyOrigin::Catalog) != (storage == "app"))
            {
                let app = found.iter().find(|p| p.origin == PropertyOrigin::Catalog);
                chosen = Some((app.copied().unwrap_or(wrong), *depth, true));
                misstored = true;
                break;
            }
            if found.len() > 1 || found.iter().any(|p| p.conflicted) {
                // A conflicted scope contributes nothing to a combining mode (D103).
                if combining {
                    skipped.get_or_insert((found[0], *depth));
                    continue;
                }
                chosen = Some((found[0], *depth, true));
                blocked = true;
                break;
            }
            let property = found[0];
            if chosen.is_none() {
                chosen = Some((property, *depth, false));
            }
            if is_unset_value(&property.value) {
                if merged.is_none() {
                    chosen = Some((property, *depth, false));
                }
                cleared = true;
                break;
            }
            match strategy {
                "override" | "nearest" => {
                    merged = Some(property.value.clone());
                    break;
                }
                "union" | "intersect" => {
                    let Some(items) = property.value.as_array() else {
                        chosen = Some((property, *depth, true));
                        blocked = true;
                        break;
                    };
                    if let Some(Value::Array(current)) = merged.as_mut() {
                        if strategy == "union" {
                            for item in items {
                                if !current.contains(item) {
                                    current.push(item.clone());
                                }
                            }
                        } else {
                            current.retain(|item| items.contains(item));
                        }
                    } else {
                        merged = Some(Value::Array(items.clone()));
                    }
                }
                "min" | "max" => {
                    let Some(current) = merged.as_ref() else {
                        merged = Some(property.value.clone());
                        continue;
                    };
                    let Some(ordering) = compare_merge_values(current, &property.value) else {
                        chosen = Some((property, *depth, true));
                        blocked = true;
                        break;
                    };
                    let replace = if strategy == "min" {
                        ordering.is_gt()
                    } else {
                        ordering.is_lt()
                    };
                    if replace {
                        merged = Some(property.value.clone());
                        chosen = Some((property, *depth, false));
                    }
                }
                _ => {
                    chosen = Some((property, *depth, true));
                    blocked = true;
                    break;
                }
            }
        }
        // With nothing left to combine, the conflict still keeps a default from filling in.
        let chosen = chosen.or_else(|| skipped.map(|(property, depth)| (property, depth, true)));
        let Some((property, depth, conflicted)) = chosen else {
            if let Some(field) = field
                && let Some(default) = &field.default
            {
                out.push(EffectiveProperty {
                    key: spelling,
                    value_type: field.value_type.unwrap_or_else(|| property_type(default)),
                    value: Some(default.clone()),
                    source: Some("default".into()),
                    source_block_id: None,
                    origin: PropertyOrigin::Default,
                    axis: None,
                    inheritance_depth: 0,
                    conflicted: false,
                    conflict_kind: None,
                    diagnostics: Vec::new(),
                });
            }
            continue;
        };
        let value = if conflicted {
            None
        } else if merged.is_some() {
            merged
        } else if cleared {
            None
        } else {
            Some(property.value.clone())
        };
        let diagnostics = if misstored {
            let app_only = property.origin == PropertyOrigin::Catalog && field.is_none();
            vec![MetadataDiagnostic {
                code: "storage_conflict".into(),
                message: if app_only {
                    format!("App-only property '{spelling}' has no schema storage declaration.")
                } else {
                    format!("Property '{spelling}' conflicts with its declared storage.")
                },
                block_id: property.block_id.clone(),
                span: property.value_span.clone(),
                source: None,
                severity: None,
            }]
        } else if conflicted {
            vec![MetadataDiagnostic {
                code: if blocked {
                    "property_merge_conflict".into()
                } else {
                    "property_conflict".into()
                },
                message: if blocked {
                    format!(
                        "The '{strategy}' merge cannot combine this value; inheritance is blocked."
                    )
                } else {
                    "Property is conflicted.".into()
                },
                block_id: property.block_id.clone(),
                span: property.value_span.clone(),
                source: None,
                severity: None,
            }]
        } else if let Some((property, _)) = skipped {
            vec![MetadataDiagnostic {
                code: "property_conflict".into(),
                message: "A conflicted scope was left out of the combined value.".into(),
                block_id: property.block_id.clone(),
                span: property.value_span.clone(),
                source: None,
                severity: None,
            }]
        } else {
            Vec::new()
        };
        out.push(EffectiveProperty {
            key: spelling,
            value_type: field
                .and_then(|f| f.value_type)
                .unwrap_or(property.value_type),
            value,
            source: None,
            source_block_id: property.block_id.clone(),
            origin: property.origin,
            axis: (depth > 0).then(|| "structural".to_string()),
            inheritance_depth: depth,
            conflicted,
            conflict_kind: None,
            diagnostics,
        });
    }
    out
}

pub(super) fn is_unset_value(value: &Value) -> bool {
    value.as_str() == Some("!unset")
}

pub(super) fn compare_merge_values(left: &Value, right: &Value) -> Option<std::cmp::Ordering> {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => compare_numbers(left, right),
        (Value::String(left), Value::String(right))
            if is_date(left) && is_date(right) || is_datetime(left) && is_datetime(right) =>
        {
            Some(left.cmp(right))
        }
        _ => None,
    }
}

/// Orders two numbers without converting an integer to a double (REQ-PRP-11).
fn compare_numbers(
    left: &serde_json::Number,
    right: &serde_json::Number,
) -> Option<std::cmp::Ordering> {
    let integer = |number: &serde_json::Number| {
        number
            .as_i64()
            .map(i128::from)
            .or_else(|| number.as_u64().map(i128::from))
    };
    match (integer(left), integer(right)) {
        (Some(left), Some(right)) => Some(left.cmp(&right)),
        (Some(left), None) => compare_integer_with_double(left, right.as_f64()?),
        (None, Some(right)) => {
            compare_integer_with_double(right, left.as_f64()?).map(std::cmp::Ordering::reverse)
        }
        (None, None) => left.as_f64()?.partial_cmp(&right.as_f64()?),
    }
}

/// Compares whole parts as integers, then the double's fraction. A double outside `i128`
/// saturates, which still orders it correctly against any `i64` or `u64`.
fn compare_integer_with_double(integer: i128, double: f64) -> Option<std::cmp::Ordering> {
    let whole = double.trunc();
    match integer.cmp(&(whole as i128)) {
        std::cmp::Ordering::Equal => 0.0_f64.partial_cmp(&(double - whole)),
        ordering => Some(ordering),
    }
}
