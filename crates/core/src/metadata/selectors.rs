//! Schema selectors: matching notes by property, tag and folder, and their specificity.

use super::*;

pub(super) fn normalized_selector_text(value: &str) -> String {
    value.trim().nfc().collect()
}

pub(super) fn selector_property_matches(
    property: &str,
    operator: &str,
    expected: Option<&Value>,
    properties: &[ExtractedProperty],
) -> bool {
    let found = properties.iter().filter(|candidate| {
        candidate.block_id.is_none()
            && !candidate.conflicted
            && candidate.key.eq_ignore_ascii_case(property)
    });
    let equal = |left: &Value, right: &Value| match (left.as_str(), right.as_str()) {
        (Some(left), Some(right)) => {
            normalized_selector_text(left) == normalized_selector_text(right)
        }
        _ => left == right,
    };
    match operator {
        "exists" => {
            found.into_iter().next().is_some() == expected.and_then(Value::as_bool).unwrap_or(true)
        }
        "equals" => expected.is_some_and(|expected| {
            found
                .into_iter()
                .any(|candidate| equal(&candidate.value, expected))
        }),
        "in" => expected.and_then(Value::as_array).is_some_and(|expected| {
            found
                .into_iter()
                .any(|candidate| expected.iter().any(|value| equal(&candidate.value, value)))
        }),
        "contains" => expected.is_some_and(|expected| {
            found.into_iter().any(|candidate| match &candidate.value {
                Value::Array(values) => values.iter().any(|value| equal(value, expected)),
                Value::String(text) => expected.as_str().is_some_and(|part| {
                    normalized_selector_text(text).contains(&normalized_selector_text(part))
                }),
                _ => false,
            })
        }),
        _ => false,
    }
}

pub(super) fn selector_matches(
    selector: &MatchSelector,
    // None for a block, which a folder selector never matches.
    path: Option<&str>,
    properties: &[ExtractedProperty],
    tags: &[String],
) -> bool {
    match selector {
        MatchSelector::Property {
            property,
            operator,
            value,
        } => selector_property_matches(property, operator, value.as_ref(), properties),
        MatchSelector::Tag(tag) => {
            let tag = normalized_selector_text(tag.trim_start_matches('#')).to_lowercase();
            tags.iter()
                .any(|candidate| candidate == &tag || candidate.starts_with(&format!("{tag}/")))
        }
        MatchSelector::Folder(folder) => {
            let pattern = if folder.contains('*') || folder.is_empty() {
                folder.clone()
            } else {
                format!("{}/**", folder.trim_end_matches('/'))
            };
            path.is_some_and(|path| glob_match(&pattern, path))
        }
        MatchSelector::All(items) => {
            !items.is_empty()
                && items
                    .iter()
                    .all(|item| selector_matches(item, path, properties, tags))
        }
    }
}

/// Whether a note matches one entry of a schema's `match` list, read as the registry reads it.
pub(crate) fn note_matches(selector: &Value, path: &str, properties: &[ExtractedProperty]) -> bool {
    parse_match_selectors(&serde_json::json!([selector]))
        .iter()
        .any(|selector| selector_matches(selector, Some(path), properties, &[]))
}

pub(super) fn selector_class(selector: &MatchSelector) -> u8 {
    match selector {
        MatchSelector::Property { .. } => 0,
        MatchSelector::Tag(_) => 1,
        MatchSelector::Folder(_) => 2,
        MatchSelector::All(items) => items.iter().map(selector_class).min().unwrap_or(3),
    }
}

pub(super) fn property_specificities(selector: &MatchSelector) -> Vec<SelectorSpecificity> {
    match selector {
        MatchSelector::Property {
            property, value, ..
        } => vec![(
            0,
            0,
            property.clone(),
            value
                .as_ref()
                .map(|value| match value.as_str() {
                    Some(text) => normalized_selector_text(text),
                    None => value.to_string(),
                })
                .unwrap_or_default(),
        )],
        MatchSelector::All(items) => items.iter().flat_map(property_specificities).collect(),
        _ => Vec::new(),
    }
}

/// The selector already matched; only its shape decides the specificity.
pub(super) fn tag_specificities(selector: &MatchSelector) -> Vec<SelectorSpecificity> {
    match selector {
        MatchSelector::Tag(tag) => vec![(
            0,
            0,
            normalized_selector_text(tag.trim_start_matches('#')).to_lowercase(),
            String::new(),
        )],
        MatchSelector::All(items) => items.iter().flat_map(tag_specificities).collect(),
        _ => Vec::new(),
    }
}

pub(super) fn folder_specificities(
    selector: &MatchSelector,
    path: &str,
) -> Vec<SelectorSpecificity> {
    match selector {
        MatchSelector::Folder(folder) => {
            let segments = folder.split('/').collect::<Vec<_>>();
            let literal_segments = segments
                .iter()
                .filter(|segment| !segment.contains('*') && !segment.is_empty())
                .count();
            let wildcards = folder.matches('*').count();
            if selector_matches(selector, Some(path), &[], &[]) {
                vec![(
                    usize::MAX - literal_segments,
                    wildcards,
                    String::new(),
                    String::new(),
                )]
            } else {
                Vec::new()
            }
        }
        MatchSelector::All(items) => items
            .iter()
            .flat_map(|item| folder_specificities(item, path))
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn schema_field_is_asserted(
    key: &str,
    resolved: &ResolvedSchema,
    metadata: &Metadata,
) -> bool {
    let found = metadata
        .properties
        .iter()
        .find(|property| property.block_id.is_none() && property.key.eq_ignore_ascii_case(key));
    if let Some(property) = found {
        return !property.conflicted && !is_unset_value(&property.value);
    }
    resolved
        .fields
        .iter()
        .find(|(field, _)| field.eq_ignore_ascii_case(key))
        .is_some_and(|(_, schema)| schema.default.is_some())
}

pub(crate) fn shape_constraint(shape: &Value) -> Option<(&str, &Value)> {
    let object = shape.as_object()?;
    if let Some(kind) = object
        .get("kind")
        .or_else(|| object.get("constraint"))
        .and_then(Value::as_str)
    {
        return Some((kind, shape));
    }
    [
        "exactly_one_of",
        "mutually_exclusive",
        "requires_if",
        "disjoint_with",
    ]
    .into_iter()
    .find_map(|kind| object.get(kind).map(|body| (kind, body)))
}

pub(super) fn shape_fields(body: &Value) -> Vec<String> {
    body.as_array()
        .or_else(|| body.get("fields").and_then(Value::as_array))
        .or_else(|| body.get("schemas").and_then(Value::as_array))
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}
