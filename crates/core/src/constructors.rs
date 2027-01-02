//! Declared constructor templates and deterministic schema selection (REQ-WRK-12).

use std::collections::{BTreeMap, HashSet};

use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// A constructor recipe as declared by one schema. Template text stays literal until a
/// later creation operation supplies its values.
#[derive(Debug, Clone, PartialEq)]
pub struct ConstructorDefinition {
    pub schema_id: String,
    pub path: String,
    pub properties: BTreeMap<String, Value>,
    pub defaults: BTreeMap<String, Value>,
    pub body: String,
}

impl ConstructorDefinition {
    pub(crate) fn parse(fallback_schema_id: &str, schema: &Value) -> Option<Self> {
        let recipe = schema.get("x-notes")?.get("constructor")?.as_object()?;
        let path = recipe.get("path")?.as_str()?;
        if path.trim().is_empty() {
            return None;
        }
        let properties = match recipe.get("properties") {
            None => BTreeMap::new(),
            Some(Value::Object(properties)) => properties
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            Some(_) => return None,
        };
        let defaults = schema
            .get("properties")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|properties| properties.iter())
            .filter_map(|(name, property)| {
                property
                    .get("default")
                    .map(|value| (name.clone(), value.clone()))
            })
            .collect();
        let body = match recipe.get("body") {
            None => String::new(),
            Some(Value::String(body)) => body.clone(),
            Some(_) => return None,
        };

        Some(Self {
            schema_id: schema
                .get("$id")
                .and_then(Value::as_str)
                .unwrap_or(fallback_schema_id)
                .to_string(),
            path: path.to_string(),
            properties,
            defaults,
            body,
        })
    }

    pub(crate) fn render_note(&self, title: &str) -> Result<(String, String)> {
        let title = title.trim();
        if title.is_empty() || title.contains(['\r', '\n']) {
            return Err(Error::InvalidPath(title.to_string()));
        }
        let slug = slug(title);
        if slug.is_empty() {
            return Err(Error::InvalidPath(title.to_string()));
        }

        let mut values = self.defaults.clone();
        values.extend(self.properties.clone());
        let values = values
            .iter()
            .map(|(name, value)| (name.clone(), expand_value(value, title, &slug, &values)))
            .collect::<BTreeMap<_, _>>();
        let mut path = interpolate(&self.path, title, &slug, &values);
        if std::path::Path::new(&path).extension().is_none() {
            path.push_str(".md");
        } else if !std::path::Path::new(&path)
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        {
            return Err(Error::InvalidPath(path));
        }

        let body = interpolate(&self.body, title, &slug, &values);
        let properties = values
            .iter()
            .map(|(name, value)| {
                format!(
                    "{}: {}",
                    serde_json::to_string(name).expect("string keys serialize"),
                    value
                )
            })
            .collect::<Vec<_>>();
        let text = if properties.is_empty() {
            body
        } else {
            format!("---\n{}\n---\n{body}", properties.join("\n"))
        };
        Ok((path, text))
    }
}

/// A name in lower case, each run of characters that are not part of a word as one hyphen. An
/// accent typed apart from its letter gives the same slug as the composed letter. Empty when
/// the name has nothing to make one from.
pub(crate) fn slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.nfc().flat_map(char::to_lowercase) {
        let in_word = !slug.is_empty() && !slug.ends_with('-');
        if c.is_alphanumeric() || (in_word && is_combining_mark(c)) {
            slug.push(c);
        } else if in_word {
            slug.push('-');
        }
    }
    slug.truncate(slug.trim_end_matches('-').len());
    slug
}

fn expand_value(
    value: &Value,
    title: &str,
    slug: &str,
    properties: &BTreeMap<String, Value>,
) -> Value {
    match value {
        Value::String(template) => Value::String(interpolate(template, title, slug, properties)),
        Value::Array(values) => Value::Array(
            values
                .iter()
                .map(|value| expand_value(value, title, slug, properties))
                .collect(),
        ),
        Value::Object(values) => Value::Object(
            values
                .iter()
                .map(|(key, value)| (key.clone(), expand_value(value, title, slug, properties)))
                .collect(),
        ),
        value => value.clone(),
    }
}

fn interpolate(
    template: &str,
    title: &str,
    slug: &str,
    properties: &BTreeMap<String, Value>,
) -> String {
    let mut output = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        output.push_str(&rest[..start]);
        let Some(end) = rest[start + 2..].find("}}") else {
            output.push_str(&rest[start..]);
            return output;
        };
        let end = start + 2 + end;
        let key = &rest[start + 2..end];
        let value = match key {
            "title" => Some(title.to_string()),
            "slug" => Some(slug.to_string()),
            property => properties.get(property).map(|value| match value {
                Value::String(value) => value.clone(),
                value => value.to_string(),
            }),
        };
        if let Some(value) = value {
            output.push_str(&value);
        } else {
            output.push_str(&rest[start..end + 2]);
        }
        rest = &rest[end + 2..];
    }
    output.push_str(rest);
    output
}

/// Ordered options and the sole schema that a predicate hint may preselect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ConstructorSelection {
    pub schema_ids: Vec<String>,
    pub selected_schema_id: Option<String>,
}

/// Put hinted schemas first, preserving hint order, and preselect only one distinct match.
/// No hint, or a hint with no matches, leaves all options in registry order.
pub fn constructor_selection(
    constructors: Vec<ConstructorDefinition>,
    schema_hints: &[String],
) -> ConstructorSelection {
    let mut known = HashSet::new();
    let constructors = constructors
        .into_iter()
        .filter(|constructor| known.insert(constructor.schema_id.clone()))
        .collect::<Vec<_>>();
    let constructor_ids = constructors
        .iter()
        .map(|constructor| constructor.schema_id.as_str())
        .collect::<HashSet<_>>();
    let mut hinted = HashSet::new();
    let hinted_ids = schema_hints
        .iter()
        .filter_map(|hint| {
            (constructor_ids.contains(hint.as_str()) && hinted.insert(hint.as_str()))
                .then_some(hint.clone())
        })
        .collect::<Vec<_>>();
    let selected_schema_id = (hinted_ids.len() == 1).then(|| hinted_ids[0].clone());
    let hinted_set = hinted_ids.iter().cloned().collect::<HashSet<_>>();
    let schema_ids = hinted_ids
        .into_iter()
        .chain(
            constructors
                .into_iter()
                .map(|constructor| constructor.schema_id)
                .filter(|schema_id| !hinted_set.contains(schema_id)),
        )
        .collect();

    ConstructorSelection {
        schema_ids,
        selected_schema_id,
    }
}

#[cfg(test)]
mod tests;
