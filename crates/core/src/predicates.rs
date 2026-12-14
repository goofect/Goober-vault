//! Declarations for typed relation properties. Predicate names come only from
//! `.notes-app/predicates.json` or a schema field's inverse mirror annotation.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PredicateCardinality {
    One,
    Many,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PromotionSelector {
    Where {
        #[serde(rename = "where")]
        expression: String,
    },
    Heading {
        heading: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PredicateDefinition {
    pub inverse: Option<String>,
    pub symmetric: bool,
    pub transitive: bool,
    pub max_depth: Option<u8>,
    pub acyclic: bool,
    pub cardinality: Option<PredicateCardinality>,
    pub inherits: bool,
    pub domain: Vec<String>,
    pub range: Vec<String>,
    pub promote: Vec<PromotionSelector>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PredicateDiagnostic {
    pub code: String,
    pub message: String,
    pub predicate: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct PredicateRegistry {
    pub definitions: BTreeMap<String, PredicateDefinition>,
    pub diagnostics: Vec<PredicateDiagnostic>,
    pub content_hash: String,
}

impl PredicateRegistry {
    pub fn load(root: &Path) -> std::io::Result<Self> {
        let path = root.join(".notes-app/predicates.json");
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error),
        };
        Ok(Self::from_bytes(&bytes))
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut registry = Self {
            content_hash: blake3::hash(bytes).to_hex().to_string(),
            ..Self::default()
        };
        if bytes.is_empty() {
            return registry;
        }
        let value = match serde_json::from_slice::<Value>(bytes) {
            Ok(value) => value,
            Err(error) => {
                registry.diagnostics.push(PredicateDiagnostic {
                    code: "predicates_invalid_json".into(),
                    message: format!("Could not parse .notes-app/predicates.json: {error}"),
                    predicate: None,
                });
                return registry;
            }
        };
        let Some(entries) = value.as_object() else {
            registry.diagnostics.push(PredicateDiagnostic {
                code: "predicates_invalid_shape".into(),
                message: ".notes-app/predicates.json must contain an object.".into(),
                predicate: None,
            });
            return registry;
        };

        for (name, value) in entries {
            let Some(object) = value.as_object() else {
                registry.diagnostics.push(PredicateDiagnostic {
                    code: "predicate_invalid_shape".into(),
                    message: format!("Predicate '{name}' must contain an object."),
                    predicate: Some(name.clone()),
                });
                continue;
            };
            if name.trim().is_empty() {
                registry.diagnostics.push(PredicateDiagnostic {
                    code: "predicate_empty_name".into(),
                    message: "A predicate declaration has an empty name.".into(),
                    predicate: None,
                });
                continue;
            }

            let cardinality = object
                .get("cardinality")
                .and_then(Value::as_str)
                .and_then(|value| match value {
                    "one" => Some(PredicateCardinality::One),
                    "many" => Some(PredicateCardinality::Many),
                    _ => {
                        registry.diagnostics.push(PredicateDiagnostic {
                            code: "predicate_invalid_cardinality".into(),
                            message: format!(
                                "Predicate '{name}' cardinality must be 'one' or 'many'."
                            ),
                            predicate: Some(name.clone()),
                        });
                        None
                    }
                });
            let mut definition = PredicateDefinition {
                inverse: optional_string(object, "inverse", name, &mut registry),
                symmetric: boolean(object, "symmetric", false, name, &mut registry),
                transitive: boolean(object, "transitive", false, name, &mut registry),
                acyclic: boolean(object, "acyclic", false, name, &mut registry),
                inherits: boolean(object, "inherits", false, name, &mut registry),
                cardinality,
                domain: string_list(object, "domain", name, &mut registry),
                range: string_list(object, "range", name, &mut registry),
                promote: promotion_selectors(object, name, &mut registry),
                ..PredicateDefinition::default()
            };
            if definition.inherits {
                registry.diagnostics.push(PredicateDiagnostic {
                    code: "inheritance_axis_deferred_info".into(),
                    message: format!(
                        "Predicate '{name}' is marked for inheritance, but the second inheritance axis is deferred; the declaration is loaded and ignored."
                    ),
                    predicate: Some(name.clone()),
                });
            }
            if definition.transitive {
                let requested_depth = object
                    .get("max_depth")
                    .and_then(Value::as_u64)
                    .unwrap_or(12);
                if requested_depth == 0 {
                    registry.diagnostics.push(PredicateDiagnostic {
                        code: "predicate_invalid_depth".into(),
                        message: format!("Predicate '{name}' max_depth must be positive."),
                        predicate: Some(name.clone()),
                    });
                }
                if requested_depth > 32 {
                    registry.diagnostics.push(PredicateDiagnostic {
                        code: "predicate_depth_capped".into(),
                        message: format!(
                            "Predicate '{name}' max_depth exceeds the hard cap of 32."
                        ),
                        predicate: Some(name.clone()),
                    });
                }
                definition.max_depth = Some(requested_depth.clamp(1, 32) as u8);
            } else if object.contains_key("max_depth") {
                registry.diagnostics.push(PredicateDiagnostic {
                    code: "predicate_depth_without_transitive".into(),
                    message: format!(
                        "Predicate '{name}' max_depth is ignored because transitive is false."
                    ),
                    predicate: Some(name.clone()),
                });
            }
            registry.definitions.insert(name.clone(), definition);
        }
        registry.synthesize_inverse_definitions();
        registry
    }

    fn synthesize_inverse_definitions(&mut self) {
        let inverse_definitions = self
            .definitions
            .iter()
            .filter_map(|(name, definition)| {
                definition
                    .inverse
                    .as_ref()
                    .filter(|inverse| !self.definitions.contains_key(*inverse))
                    .map(|inverse| {
                        let mut inverse_definition = PredicateDefinition {
                            inverse: Some(name.clone()),
                            transitive: definition.transitive,
                            max_depth: definition.max_depth,
                            acyclic: definition.acyclic,
                            domain: definition.range.clone(),
                            range: definition.domain.clone(),
                            ..PredicateDefinition::default()
                        };
                        if !inverse_definition.transitive {
                            inverse_definition.max_depth = None;
                        }
                        (inverse.clone(), inverse_definition)
                    })
            })
            .collect::<Vec<_>>();
        for (name, definition) in inverse_definitions {
            self.definitions.entry(name).or_insert(definition);
        }
    }

    /// A schema field's `mirror` names the inverse key for that declared field.
    /// Explicit predicate declarations remain authoritative when they agree.
    pub fn add_schema_mirror(&mut self, field: &str, inverse: &str) {
        if field.is_empty() || inverse.is_empty() {
            self.diagnostics.push(PredicateDiagnostic {
                code: "predicate_invalid_mirror".into(),
                message: "A schema mirror must name both its field and inverse.".into(),
                predicate: Some(field.to_string()),
            });
            return;
        }
        let definition = self.definitions.entry(field.to_string()).or_default();
        if definition
            .inverse
            .as_deref()
            .is_some_and(|existing| existing != inverse)
        {
            self.diagnostics.push(PredicateDiagnostic {
                code: "predicate_mirror_conflict".into(),
                message: format!(
                    "Schema mirror for '{field}' conflicts with its predicate declaration."
                ),
                predicate: Some(field.to_string()),
            });
        } else {
            definition.inverse = Some(inverse.to_string());
        }
        self.synthesize_inverse_definitions();
    }
}

fn optional_string(
    object: &serde_json::Map<String, Value>,
    key: &str,
    predicate: &str,
    registry: &mut PredicateRegistry,
) -> Option<String> {
    match object.get(key) {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) if !value.trim().is_empty() => Some(value.clone()),
        _ => {
            registry.diagnostics.push(PredicateDiagnostic {
                code: "predicate_invalid_string".into(),
                message: format!(
                    "Predicate '{predicate}' field '{key}' must be a non-empty string."
                ),
                predicate: Some(predicate.to_string()),
            });
            None
        }
    }
}

fn boolean(
    object: &serde_json::Map<String, Value>,
    key: &str,
    default: bool,
    predicate: &str,
    registry: &mut PredicateRegistry,
) -> bool {
    match object.get(key) {
        None => default,
        Some(Value::Bool(value)) => *value,
        _ => {
            registry.diagnostics.push(PredicateDiagnostic {
                code: "predicate_invalid_boolean".into(),
                message: format!("Predicate '{predicate}' field '{key}' must be a boolean."),
                predicate: Some(predicate.to_string()),
            });
            default
        }
    }
}

fn string_list(
    object: &serde_json::Map<String, Value>,
    key: &str,
    predicate: &str,
    registry: &mut PredicateRegistry,
) -> Vec<String> {
    match object.get(key) {
        None => Vec::new(),
        Some(Value::Array(values)) if values.iter().all(Value::is_string) => values
            .iter()
            .filter_map(|value| value.as_str().map(str::to_string))
            .collect(),
        Some(Value::Array(_)) => {
            registry.diagnostics.push(PredicateDiagnostic {
                code: "predicate_invalid_list".into(),
                message: format!(
                    "Predicate '{predicate}' field '{key}' must be a list of schema IDs."
                ),
                predicate: Some(predicate.to_string()),
            });
            Vec::new()
        }
        _ => {
            registry.diagnostics.push(PredicateDiagnostic {
                code: "predicate_invalid_list".into(),
                message: format!(
                    "Predicate '{predicate}' field '{key}' must be a list of schema IDs."
                ),
                predicate: Some(predicate.to_string()),
            });
            Vec::new()
        }
    }
}

fn promotion_selectors(
    object: &serde_json::Map<String, Value>,
    predicate: &str,
    registry: &mut PredicateRegistry,
) -> Vec<PromotionSelector> {
    match object.get("promote") {
        None => Vec::new(),
        Some(Value::Array(values)) => values
            .iter()
            .filter_map(|value| match serde_json::from_value(value.clone()) {
                Ok(selector) => Some(selector),
                Err(error) => {
                    registry.diagnostics.push(PredicateDiagnostic {
                        code: "predicate_invalid_promotion".into(),
                        message: format!(
                            "Predicate '{predicate}' has an invalid promotion selector: {error}"
                        ),
                        predicate: Some(predicate.to_string()),
                    });
                    None
                }
            })
            .collect(),
        _ => {
            registry.diagnostics.push(PredicateDiagnostic {
                code: "predicate_invalid_promotion".into(),
                message: format!("Predicate '{predicate}' promote must be a list."),
                predicate: Some(predicate.to_string()),
            });
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_predicate_options_and_caps_transitive_depth() {
        let registry = PredicateRegistry::from_bytes(
            br#"{
              "fixture_relation": {
                "inverse":"fixture_inverse",
                "transitive":true,
                "max_depth":40,
                "acyclic":true,
                "cardinality":"one",
                "inherits":true,
                "domain":["fixture_schema"],
                "range":["fixture_target"],
                "promote":[{"where":"property(\"fixture_flag\") == true"},{"heading":"Fixture heading"}]
              }
            }"#,
        );
        let definition = &registry.definitions["fixture_relation"];
        assert_eq!(definition.inverse.as_deref(), Some("fixture_inverse"));
        assert_eq!(definition.max_depth, Some(32));
        assert_eq!(definition.cardinality, Some(PredicateCardinality::One));
        assert!(definition.transitive && definition.acyclic && definition.inherits);
        assert_eq!(definition.domain, ["fixture_schema"]);
        assert_eq!(definition.range, ["fixture_target"]);
        assert_eq!(definition.promote.len(), 2);
        let inverse = &registry.definitions["fixture_inverse"];
        assert_eq!(inverse.inverse.as_deref(), Some("fixture_relation"));
        assert!(inverse.transitive);
        assert_eq!(inverse.max_depth, Some(32));
        assert!(
            registry
                .diagnostics
                .iter()
                .any(|d| d.code == "predicate_depth_capped")
        );
        assert!(
            registry
                .diagnostics
                .iter()
                .any(|diagnostic| { diagnostic.code == "inheritance_axis_deferred_info" })
        );
    }

    #[test]
    fn invalid_predicate_documents_are_diagnostics_not_load_failures() {
        let registry = PredicateRegistry::from_bytes(br#"{"fixture":{"cardinality":"many-ish"}}"#);
        assert!(registry.definitions.contains_key("fixture"));
        assert!(
            registry
                .diagnostics
                .iter()
                .any(|d| d.code == "predicate_invalid_cardinality")
        );
        assert!(!PredicateRegistry::from_bytes(b"{").diagnostics.is_empty());
    }

    #[test]
    fn schema_mirror_adds_an_inverse_without_a_builtin_name() {
        let mut registry = PredicateRegistry::default();
        registry.add_schema_mirror("fixture_edge", "fixture_reverse");
        assert_eq!(
            registry.definitions["fixture_edge"].inverse.as_deref(),
            Some("fixture_reverse")
        );
    }
}
