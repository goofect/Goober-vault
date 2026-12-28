//! Saved-view row values, sorting and filters, and relation reachability helpers.

use super::*;

pub(super) fn link_targets_block_anchor(
    vault: &Vault,
    referrer_note: &str,
    target: &str,
    kind: LinkKind,
    source_note: &str,
    anchor: &str,
) -> bool {
    let target = link_name(target, kind);
    let before_alias = target.split('|').next().unwrap_or(&target);
    let Some((note_target, fragment)) = before_alias.split_once('#') else {
        return false;
    };
    if !fragment
        .strip_prefix('^')
        .is_some_and(|id| id.eq_ignore_ascii_case(anchor))
    {
        return false;
    }
    if note_target.trim().is_empty() {
        return referrer_note == source_note;
    }
    vault
        .resolve_link(&target)
        .is_some_and(|entry| entry.path == source_note)
}

pub(super) fn relation_link_targets(value: &Value) -> Vec<String> {
    typed_link_targets(value)
        .into_iter()
        .map(|(_, target)| target)
        .collect()
}

/// Each target with the relation its own `[[name:: target]]` states, if it states one.
pub(super) fn typed_link_targets(value: &Value) -> Vec<(Option<String>, String)> {
    match value {
        Value::String(raw) => {
            let target = raw.trim();
            let bracketed = target
                .strip_prefix("[[")
                .and_then(|target| target.strip_suffix("]]"));
            let target = bracketed.unwrap_or(target);
            let target = target.split('|').next().unwrap_or(target).trim();
            // Only a link states a relation: a bare value of a declared relation is a name.
            let (relation, target) = match bracketed {
                Some(_) => crate::markdown::split_relation(target),
                None => (None, target),
            };
            (!target.is_empty())
                .then(|| (relation.map(str::to_string), target.to_string()))
                .into_iter()
                .collect()
        }
        Value::Array(values) => values.iter().flat_map(typed_link_targets).collect(),
        _ => Vec::new(),
    }
}

/// Targets of the values written as `[[...]]`, and nothing else. An undeclared list is often
/// plain words (`tags: [one, two]`), which are not links.
pub(super) fn bracketed_link_targets(value: &Value) -> Vec<(Option<String>, String)> {
    match value {
        Value::String(raw) => {
            let is_link = raw
                .trim()
                .strip_prefix("[[")
                .and_then(|target| target.strip_suffix("]]"))
                .is_some_and(|inner| !inner.contains("[[") && !inner.contains("]]"));
            if is_link {
                typed_link_targets(value)
            } else {
                Vec::new()
            }
        }
        Value::Array(values) => values.iter().flat_map(bracketed_link_targets).collect(),
        _ => Vec::new(),
    }
}

pub(super) fn push_relation_diagnostic(
    relations: &mut RelationMetrics,
    edge: &RelationEdge,
    code: &str,
    message: String,
) {
    push_relation_diagnostic_with_severity(relations, edge, code, message, None);
}

pub(super) fn push_relation_diagnostic_with_severity(
    relations: &mut RelationMetrics,
    edge: &RelationEdge,
    code: &str,
    message: String,
    severity: Option<crate::metadata::DiagnosticSeverity>,
) {
    for origin in &edge.origins {
        relations
            .diagnostics
            .entry(origin.note.clone())
            .or_default()
            .push(RelationDiagnostic {
                severity,
                key: origin.key.clone(),
                block_id: origin.block_id.clone(),
                code: code.to_string(),
                message: message.clone(),
                span: origin.span.clone(),
            });
    }
}

pub(super) fn relation_reaches(
    adjacency: &HashMap<String, HashSet<String>>,
    from: &str,
    to: &str,
) -> bool {
    let mut pending = vec![from.to_string()];
    let mut visited = HashSet::new();
    while let Some(current) = pending.pop() {
        if !visited.insert(current.clone()) {
            continue;
        }
        if let Some(next) = adjacency.get(&current) {
            if next.contains(to) {
                return true;
            }
            pending.extend(next.iter().cloned());
        }
    }
    false
}

pub(super) fn relation_tree_reachable(
    edges: &[crate::views::SavedViewEdge],
    predicate: &str,
    focus: &str,
    direction: &str,
    max_depth: u8,
) -> HashSet<String> {
    let mut reached = HashSet::from([focus.to_string()]);
    let mut pending = std::collections::VecDeque::from([(focus.to_string(), 0_u8)]);
    while let Some((current, depth)) = pending.pop_front() {
        if depth >= max_depth {
            continue;
        }
        for edge in edges.iter().filter(|edge| edge.predicate == predicate) {
            let neighbor = match direction {
                "outgoing" if edge.source == current => Some(edge.target.as_str()),
                "incoming" if edge.target == current => Some(edge.source.as_str()),
                _ => None,
            };
            if let Some(neighbor) = neighbor
                && reached.insert(neighbor.to_string())
            {
                pending.push_back((neighbor.to_string(), depth.saturating_add(1)));
            }
        }
    }
    reached
}

/// Whether a row passes a view's `where`. A filter stopped by a limit is an error:
/// dropping the row would show a partial view as if it were complete.
pub(super) fn view_source_verdict(
    result: &crate::formula::FormulaResult,
    note: &str,
) -> Result<bool> {
    let limit = result
        .diagnostics
        .iter()
        .find(|d| d.code == "scan_limit" || d.code == "formula_depth");
    if let (FormulaValue::Null, Some(limit)) = (&result.value, limit) {
        return Err(Error::InvalidQuery(format!(
            "this view's `where` failed on '{note}', so no rows are shown: {}",
            limit.message
        )));
    }
    Ok(result.value == FormulaValue::Bool(true))
}

/// Whether `where` came to no answer, so leaving the row out has to be said.
pub(super) fn view_source_unjudged(result: &crate::formula::FormulaResult) -> bool {
    result.value == FormulaValue::Null
        && result
            .diagnostics
            .iter()
            .any(|d| d.code == "cycle" || d.code == "candidate_unavailable")
}

pub(super) fn saved_view_field_value(row: &QueryRow, field: &str) -> Option<Value> {
    row.properties
        .iter()
        .find(|property| property.key.eq_ignore_ascii_case(field))
        .and_then(|property| property.value.clone())
        .or_else(|| {
            row.formulas
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(field))
                .and_then(|(_, result)| formula_value_as_json(&result.value))
        })
}

pub(super) fn saved_view_spec_field_value(
    row: &QueryRow,
    field: &crate::views::SavedViewField,
) -> Option<Value> {
    match field {
        crate::views::SavedViewField::Property(key) => saved_view_field_value(row, key),
        crate::views::SavedViewField::File { file } => match file {
            crate::views::IntrinsicFileField::Name => {
                Some(Value::String(note_name_for_path(&row.note)))
            }
            crate::views::IntrinsicFileField::Path => Some(Value::String(row.note.clone())),
            crate::views::IntrinsicFileField::Modified => {
                row.modified.map(|modified| Value::Number(modified.into()))
            }
        },
    }
}

/// Whether the note's folder and name, or one of the shown values, holds the lowercased `text`.
/// The modified time is left out: it is drawn in the reader's own date format.
pub(super) fn saved_view_row_holds(
    row: &QueryRow,
    fields: &[crate::views::SavedViewField],
    text: &str,
) -> bool {
    fn holds(value: &Value, text: &str) -> bool {
        match value {
            Value::Null => false,
            Value::String(value) => value.to_lowercase().contains(text),
            Value::Array(items) => items.iter().any(|item| holds(item, text)),
            other => other.to_string().to_lowercase().contains(text),
        }
    }
    let path = row.note.strip_suffix(".md").unwrap_or(&row.note);
    path.to_lowercase().contains(text)
        || fields.iter().any(|field| match field {
            crate::views::SavedViewField::Property(_) => {
                saved_view_spec_field_value(row, field).is_some_and(|value| holds(&value, text))
            }
            crate::views::SavedViewField::File { .. } => false,
        })
}

pub(super) fn formula_properties(
    properties: &[EffectiveProperty],
) -> BTreeMap<String, FormulaValue> {
    properties
        .iter()
        .map(|property| {
            let value = property.value.as_ref().map(FormulaValue::from_json);
            (property.key.clone(), value.unwrap_or(FormulaValue::Null))
        })
        .collect()
}

/// A formula shares the derived tier with rules, and fills a missing value or schema default.
pub(super) fn merge_formula_property(
    properties: &mut Vec<EffectiveProperty>,
    formula: EffectiveProperty,
) {
    let formula_value = formula.value.clone();
    let formula_key = formula.key.clone();
    match properties
        .iter_mut()
        .find(|property| property.key.eq_ignore_ascii_case(&formula.key))
    {
        Some(existing) if existing.origin == PropertyOrigin::Default => *existing = formula,
        Some(existing)
            if existing.origin == PropertyOrigin::Virtual
                && existing
                    .source
                    .as_deref()
                    .is_some_and(|source| source.starts_with("rule:")) =>
        {
            if existing
                .value
                .as_ref()
                .is_some_and(|value| Some(value) != formula_value.as_ref())
            {
                existing.value = None;
                existing.conflicted = true;
                existing.diagnostics.push(crate::metadata::MetadataDiagnostic {
                    code: "derived_conflict".into(),
                    message: format!(
                        "More than one derivation produces a different value for '{formula_key}'."
                    ),
                    block_id: existing.source_block_id.clone(),
                    span: None,
                    source: existing.source.clone(),
                    severity: Some(crate::metadata::DiagnosticSeverity::Error),
                });
            } else if existing.value.is_none() && !existing.conflicted {
                existing.value = formula.value;
                existing.value_type = formula.value_type;
                existing.source = Some("formula".into());
            }
        }
        Some(_) => {}
        None => properties.push(formula),
    }
}

pub(super) fn formula_value_as_json(value: &FormulaValue) -> Option<Value> {
    match value {
        FormulaValue::Null => Some(Value::Null),
        FormulaValue::Bool(value) => Some(Value::Bool(*value)),
        FormulaValue::Number(value) => serde_json::Number::from_f64(*value).map(Value::Number),
        FormulaValue::Text(value) | FormulaValue::Date(value) => Some(Value::String(value.clone())),
        FormulaValue::List(values) => Some(Value::Array(
            values
                .iter()
                .map(|value| formula_value_as_json(value).unwrap_or(Value::Null))
                .collect(),
        )),
    }
}

pub(super) fn compare_saved_view_rows(
    left: &QueryRow,
    right: &QueryRow,
    sort: &[crate::views::SavedViewSort],
) -> std::cmp::Ordering {
    for selector in sort {
        let target = selector.target();
        let left_value = saved_view_spec_field_value(left, &target);
        let right_value = saved_view_spec_field_value(right, &target);
        let (ordering, missing_modified) = match &selector.field {
            crate::views::SavedViewField::File {
                file: crate::views::IntrinsicFileField::Name,
            } => (
                normalized_file_name(&left.note).cmp(&normalized_file_name(&right.note)),
                false,
            ),
            crate::views::SavedViewField::File {
                file: crate::views::IntrinsicFileField::Path,
            } => (left.note.cmp(&right.note), false),
            crate::views::SavedViewField::File {
                file: crate::views::IntrinsicFileField::Modified,
            } => {
                let ordering = match (left.modified, right.modified) {
                    (None, None) => std::cmp::Ordering::Equal,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (Some(left), Some(right)) => left.cmp(&right),
                };
                (
                    ordering,
                    left.modified.is_none() || right.modified.is_none(),
                )
            }
            crate::views::SavedViewField::Property(_) => (
                compare_saved_view_values(left_value.as_ref(), right_value.as_ref()),
                false,
            ),
        };
        let ordering = match (selector.dir(), missing_modified) {
            (_, true) => ordering,
            (crate::views::SavedViewSortDirection::Asc, false) => ordering,
            (crate::views::SavedViewSortDirection::Desc, false) => ordering.reverse(),
        };
        if !ordering.is_eq() {
            return ordering;
        }
    }
    // Equal values read by name, then path; the ID only parts two rows of one note.
    normalized_file_name(&left.note)
        .cmp(&normalized_file_name(&right.note))
        .then_with(|| left.note.cmp(&right.note))
        .then_with(|| left.entity_id.cmp(&right.entity_id))
}

pub(super) fn normalized_file_name(path: &str) -> String {
    note_name_for_path(path)
        .nfc()
        .flat_map(char::to_lowercase)
        .collect()
}

pub(super) fn note_name_for_path(path: &str) -> String {
    note_title_for_path(path.rsplit('/').next().unwrap_or(path))
}

pub(super) fn compare_saved_view_values(
    left: Option<&Value>,
    right: Option<&Value>,
) -> std::cmp::Ordering {
    match (left, right) {
        (None, None) | (Some(Value::Null), Some(Value::Null)) => std::cmp::Ordering::Equal,
        (None, Some(_)) | (Some(Value::Null), Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) | (Some(_), Some(Value::Null)) => std::cmp::Ordering::Greater,
        (Some(Value::Bool(left)), Some(Value::Bool(right))) => left.cmp(right),
        (Some(Value::Number(left)), Some(Value::Number(right))) => left
            .as_f64()
            .zip(right.as_f64())
            .and_then(|(left, right)| left.partial_cmp(&right))
            .unwrap_or(std::cmp::Ordering::Equal),
        (Some(Value::String(left)), Some(Value::String(right))) => left.cmp(right),
        (Some(left), Some(right)) => left.to_string().cmp(&right.to_string()),
    }
}

pub(super) fn note_title_for_path(path: &str) -> String {
    path.strip_suffix(".md")
        .or_else(|| path.strip_suffix(".MD"))
        .unwrap_or(path)
        .to_string()
}

/// JSON equality that treats `3` and `3.0` as the same number: YAML and the UI do not
/// agree on whether a whole number is written as an integer or a float.
pub(super) fn json_values_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => left
            .as_f64()
            .zip(right.as_f64())
            .is_some_and(|(left, right)| left == right),
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| json_values_equal(left, right))
        }
        _ => left == right,
    }
}

pub(super) fn validate_query_request(request: &QueryRequest) -> Result<()> {
    if request.page_size == 0 || request.page_size > 1000 {
        return Err(Error::InvalidQuery(
            "query page size must be between 1 and 1,000".into(),
        ));
    }
    if request.filters.len() > 32 || request.formula_ids.len() > 32 {
        return Err(Error::InvalidQuery(
            "query supports at most 32 filters and formulas".into(),
        ));
    }
    if request.filters.iter().any(|filter| {
        filter.property.is_empty()
            || filter.property.len() > 256
            || matches!(
                filter.operator,
                QueryOperator::IsNull | QueryOperator::IsNotNull
            ) != filter.value.is_none()
    }) {
        return Err(Error::InvalidQuery("query filter is invalid".into()));
    }
    Ok(())
}

pub(super) fn query_filters_match(
    filters: &[QueryFilter],
    properties: &[EffectiveProperty],
) -> bool {
    filters.iter().all(|filter| {
        let found = properties
            .iter()
            .find(|property| property.key.eq_ignore_ascii_case(&filter.property))
            .and_then(|property| property.value.as_ref());
        match filter.operator {
            QueryOperator::IsNull => found.is_none_or(Value::is_null),
            QueryOperator::IsNotNull => found.is_some_and(|value| !value.is_null()),
            QueryOperator::Contains => {
                let (Some(actual), Some(expected)) = (found, filter.value.as_ref()) else {
                    return false;
                };
                match actual {
                    Value::Array(values) => values
                        .iter()
                        .any(|value| json_values_equal(value, expected)),
                    Value::String(actual) => expected
                        .as_str()
                        .is_some_and(|expected| actual.contains(expected)),
                    _ => false,
                }
            }
            operator => {
                let (Some(actual), Some(expected)) = (found, filter.value.as_ref()) else {
                    return false;
                };
                match operator {
                    QueryOperator::Equal => json_values_equal(actual, expected),
                    QueryOperator::NotEqual => !json_values_equal(actual, expected),
                    QueryOperator::Less
                    | QueryOperator::LessEqual
                    | QueryOperator::Greater
                    | QueryOperator::GreaterEqual => {
                        let ordering = match (actual, expected) {
                            (Value::Number(a), Value::Number(b)) => a
                                .as_f64()
                                .zip(b.as_f64())
                                .and_then(|(a, b)| a.partial_cmp(&b)),
                            (Value::String(a), Value::String(b)) => Some(a.cmp(b)),
                            _ => None,
                        };
                        let Some(ordering) = ordering else {
                            return false;
                        };
                        match operator {
                            QueryOperator::Less => ordering.is_lt(),
                            QueryOperator::LessEqual => !ordering.is_gt(),
                            QueryOperator::Greater => ordering.is_gt(),
                            QueryOperator::GreaterEqual => !ordering.is_lt(),
                            _ => false,
                        }
                    }
                    QueryOperator::Contains | QueryOperator::IsNull | QueryOperator::IsNotNull => {
                        false
                    }
                }
            }
        }
    })
}
