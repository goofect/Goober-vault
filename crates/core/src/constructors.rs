//! Declared constructor templates and deterministic schema selection (5.9, D79).

use std::collections::{BTreeMap, HashSet};

use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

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

fn slug(title: &str) -> String {
    let mut slug = String::new();
    let mut separator = false;
    for character in title.chars() {
        if character.is_alphanumeric() {
            if separator && !slug.is_empty() {
                slug.push('-');
            }
            slug.extend(character.to_lowercase());
            separator = false;
        } else {
            separator = true;
        }
    }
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
mod tests {
    use serde_json::json;

    use super::{ConstructorDefinition, constructor_selection};
    use crate::metadata::SchemaRegistry;

    fn constructor(schema_id: &str) -> ConstructorDefinition {
        ConstructorDefinition {
            schema_id: schema_id.into(),
            path: format!("{schema_id}/{{{{slug}}}}.md"),
            properties: Default::default(),
            defaults: Default::default(),
            body: "# {{title}}".into(),
        }
    }

    #[test]
    fn parses_declared_templates_without_expanding_them() {
        let schema = json!({
            "$id": "Alpha",
            "x-notes": {
                "constructor": {
                    "path": "Entry/{{slug}}.md",
                    "properties": {"group": "[[Alpha]]"},
                    "body": "# {{title}}\n\n{{group}}"
                }
            }
        });

        let parsed = ConstructorDefinition::parse("fallback", &schema).unwrap();

        assert_eq!(parsed.schema_id, "Alpha");
        assert_eq!(parsed.path, "Entry/{{slug}}.md");
        assert_eq!(parsed.properties["group"], "[[Alpha]]");
        assert_eq!(parsed.body, "# {{title}}\n\n{{group}}");
    }

    #[test]
    fn keeps_unicode_constructor_templates_literal() {
        let schema = json!({
            "$id": "Élève/α",
            "x-notes": {
                "constructor": {
                    "path": "Entrées/{{slug}}.md",
                    "properties": {"label": "東京"},
                    "body": "## 😀\n{{title}}"
                }
            }
        });

        let parsed = ConstructorDefinition::parse("fallback", &schema).unwrap();

        assert_eq!(parsed.schema_id, "Élève/α");
        assert_eq!(parsed.path, "Entrées/{{slug}}.md");
        assert_eq!(parsed.properties["label"], "東京");
        assert_eq!(parsed.body, "## 😀\n{{title}}");
    }

    #[test]
    fn ignores_absent_or_malformed_constructor_recipes() {
        assert!(ConstructorDefinition::parse("Alpha", &json!({"x-notes": {}})).is_none());
        assert!(
            ConstructorDefinition::parse(
                "Alpha",
                &json!({"x-notes": {"constructor": {"path": "", "properties": []}}})
            )
            .is_none()
        );
    }

    #[test]
    fn one_matching_hint_is_preselected_but_other_options_remain_available() {
        let selected = constructor_selection(
            vec![constructor("Alpha"), constructor("Bravo")],
            &["Bravo".into()],
        );

        assert_eq!(selected.schema_ids, ["Bravo", "Alpha"]);
        assert_eq!(selected.selected_schema_id.as_deref(), Some("Bravo"));
    }

    #[test]
    fn multiple_hints_order_matching_options_without_preselecting() {
        let selected = constructor_selection(
            vec![
                constructor("Alpha"),
                constructor("Bravo"),
                constructor("Charlie"),
            ],
            &["Charlie".into(), "Bravo".into()],
        );

        assert_eq!(selected.schema_ids, ["Charlie", "Bravo", "Alpha"]);
        assert_eq!(selected.selected_schema_id, None);
    }

    #[test]
    fn empty_or_unmatched_hints_show_every_constructor_without_preselection() {
        let all = vec![constructor("Alpha"), constructor("Bravo")];

        let no_hint = constructor_selection(all.clone(), &[]);
        let unmatched = constructor_selection(all, &["missing".into()]);

        assert_eq!(no_hint.schema_ids, ["Alpha", "Bravo"]);
        assert_eq!(no_hint.selected_schema_id, None);
        assert_eq!(unmatched.schema_ids, ["Alpha", "Bravo"]);
        assert_eq!(unmatched.selected_schema_id, None);
    }

    #[test]
    fn repeated_hints_and_duplicate_schema_ids_do_not_duplicate_choices() {
        let selected = constructor_selection(
            vec![
                constructor("Alpha"),
                constructor("Bravo"),
                constructor("Bravo"),
            ],
            &["Bravo".into(), "Bravo".into()],
        );

        assert_eq!(selected.schema_ids, ["Bravo", "Alpha"]);
        assert_eq!(selected.selected_schema_id.as_deref(), Some("Bravo"));
    }

    #[test]
    fn registry_omits_constructor_ids_declared_by_duplicate_schemas() {
        let registry = SchemaRegistry::from_json_documents([
            (
                "Alpha".into(),
                json!({"$id":"Alpha", "x-notes":{"constructor":{"path":"one/{{slug}}.md"}}}),
            ),
            (
                "Alpha".into(),
                json!({"$id":"Alpha", "x-notes":{"constructor":{"path":"two/{{slug}}.md"}}}),
            ),
            (
                "Bravo".into(),
                json!({"$id":"Bravo", "x-notes":{"constructor":{"path":"Bravo/{{slug}}.md"}}}),
            ),
        ]);

        assert_eq!(registry.constructor_selection(&[]).schema_ids, ["Bravo"]);
    }

    #[test]
    fn malformed_declared_constructor_is_reported_as_a_schema_diagnostic() {
        let registry = SchemaRegistry::from_json_documents([(
            "Alpha".into(),
            json!({"$id":"Alpha", "x-notes":{"constructor":{"properties":[]}}}),
        )]);

        assert!(registry.constructor_selection(&[]).schema_ids.is_empty());
        assert!(registry.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "constructor_invalid"
                && diagnostic.schema_id.as_deref() == Some("Alpha")
        }));
    }

    #[test]
    fn schema_files_contribute_only_declared_constructor_recipes() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join(".notes-app/schemas");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("Alpha.schema.json"),
            r##"{"$id":"Alpha","x-notes":{"constructor":{"path":"Entry/{{slug}}.md","body":"# {{title}}"}}}"##,
        )
        .unwrap();
        std::fs::write(directory.join("Bravo.schema.json"), r#"{"$id":"Bravo"}"#).unwrap();

        let registry = SchemaRegistry::load(root.path()).unwrap();
        let selection = registry.constructor_selection(&[]);

        assert_eq!(selection.schema_ids, ["Alpha"]);
        assert_eq!(selection.selected_schema_id, None);
    }

    #[test]
    fn schema_file_with_utf8_bom_crlf_and_unicode_is_loaded() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join(".notes-app/schemas");
        std::fs::create_dir_all(&directory).unwrap();
        let schema = json!({
            "$id": "Élève/α",
            "x-notes": {"constructor": {"path": "Entrées/{{slug}}.md", "body": "# 😀"}}
        });
        let json = serde_json::to_string_pretty(&schema).unwrap();
        let crlf = json.replace('\n', "\r\n");
        let mut bytes = vec![0xef, 0xbb, 0xbf];
        bytes.extend_from_slice(crlf.as_bytes());
        std::fs::write(directory.join("Unicode.schema.json"), bytes).unwrap();
        std::fs::write(directory.join("Broken.schema.json"), b"{\r\n").unwrap();

        let registry = SchemaRegistry::load(root.path()).unwrap();

        assert_eq!(registry.constructor_selection(&[]).schema_ids, ["Élève/α"]);
        assert_eq!(
            registry
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code == "invalid_schema")
                .count(),
            1
        );
    }

    #[test]
    fn missing_schema_directory_has_no_constructor_choices() {
        let root = tempfile::tempdir().unwrap();

        let registry = SchemaRegistry::load(root.path()).unwrap();

        assert!(registry.constructor_selection(&[]).schema_ids.is_empty());
        assert!(registry.diagnostics.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_schema_file_is_reported_instead_of_returning_partial_choices() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join(".notes-app/schemas");
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("Alpha.schema.json");
        std::fs::write(
            &path,
            r#"{"$id":"Alpha","x-notes":{"constructor":{"path":"{{slug}}.md"}}}"#,
        )
        .unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o000);
        std::fs::set_permissions(&path, permissions).unwrap();

        if std::fs::read(&path).is_ok() {
            return;
        }
        let error = SchemaRegistry::load(root.path()).unwrap_err();

        assert!(error.to_string().contains("Alpha.schema.json"));
    }
}
