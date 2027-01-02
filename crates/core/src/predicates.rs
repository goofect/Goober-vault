//! Declarations for typed relation properties. Predicate names come only from
//! `.notes-app/predicates.json` or a schema field's inverse mirror annotation.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::source_offset::without_bom;

/// Most steps in one chain.
pub const MAX_CHAIN_STEPS: usize = 4;
/// Most qualifier keys one rule may propagate.
pub const MAX_PROPAGATED_KEYS: usize = 16;

/// One step of a chain: a predicate, walked forward or, with a `^` prefix, backward.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Step {
    pub predicate: String,
    pub reverse: bool,
}

impl Step {
    pub fn text(&self) -> String {
        if self.reverse {
            format!("^{}", self.predicate)
        } else {
            self.predicate.clone()
        }
    }
}

/// Parses `["^a", "b"]` into steps. A chain has 1 to [`MAX_CHAIN_STEPS`] steps.
pub fn parse_chain(items: &[String]) -> Result<Vec<Step>, String> {
    if items.is_empty() || items.len() > MAX_CHAIN_STEPS {
        return Err(format!(
            "a chain needs between 1 and {MAX_CHAIN_STEPS} steps, not {}",
            items.len()
        ));
    }
    items
        .iter()
        .map(|item| {
            let (reverse, name) = match item.strip_prefix('^') {
                Some(rest) => (true, rest),
                None => (false, item.as_str()),
            };
            if name.trim().is_empty() || name.starts_with('^') {
                Err(format!(
                    "'{item}' is not a relation name, optionally prefixed with ^"
                ))
            } else {
                Ok(Step {
                    predicate: name.to_string(),
                    reverse,
                })
            }
        })
        .collect()
}

/// A predicate name that a rule may produce: non-empty and not a `^` step.
pub fn valid_predicate_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.starts_with('^')
}

/// Shared by both declaration files: at most [`MAX_PROPAGATED_KEYS`] non-empty keys.
pub fn check_propagated_keys(keys: &[String]) -> Result<(), String> {
    if keys.len() > MAX_PROPAGATED_KEYS {
        return Err(format!(
            "propagate_qualifiers lists more than {MAX_PROPAGATED_KEYS} keys"
        ));
    }
    if keys.iter().any(|key| key.trim().is_empty()) {
        return Err("propagate_qualifiers keys must be non-empty".into());
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PredicateCardinality {
    One,
    Many,
}

/// What a cycle among one predicate's stored edges costs (REQ-ONT-30).
/// Open-world: no policy ever blocks a save or indexing, `error` only raises the severity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CyclePolicy {
    Ignore,
    #[default]
    Warn,
    Error,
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
    /// Legacy spelling of `cycle_policy: "error"`; kept so older declarations still load.
    pub acyclic: bool,
    /// `cycle_policy` when declared, else `error` for `acyclic`, else the shipped default `warn`.
    pub cycle_policy: CyclePolicy,
    /// An edge `a -> b` and an edge `b -> a` of this predicate may not both exist.
    pub asymmetric: bool,
    /// An edge `a -> a` of this predicate may not exist.
    pub irreflexive: bool,
    /// Predicates that may not hold between the same pair of notes in the same direction.
    pub disjoint_with: Vec<String>,
    pub cardinality: Option<PredicateCardinality>,
    pub inherits: bool,
    pub domain: Vec<String>,
    pub range: Vec<String>,
    pub promote: Vec<PromotionSelector>,
    /// Predicates this one implies: an edge of this predicate also holds under each of them.
    pub sub_property_of: Vec<String>,
    /// Qualifier keys copied onto the edges this predicate's rules produce.
    pub propagate_qualifiers: Vec<String>,
    /// The vocabulary term this relation stands for: an IRI or `prefix:name` (REQ-ONT-37).
    pub term: Option<String>,
    /// Relations whose `domain`, `range`, `graph` and `qualifiers` this one reuses where it
    /// declares none of its own (REQ-ONT-36).
    pub extends: Vec<String>,
    /// The named graph this relation's statements belong to: an IRI template (REQ-ONT-37).
    pub graph: Option<String>,
    /// What may or must be said under a statement of this relation (REQ-ONT-36).
    pub qualifiers: BTreeMap<String, QualifierRule>,
    /// Warn about a qualifier that `qualifiers` does not name. `None` takes what `extends`
    /// says, else no (REQ-ONT-40).
    pub closed_qualifiers: Option<bool>,
    /// A readable name and what the relation means. They change no check.
    pub label: Option<String>,
    pub description: Option<String>,
    /// Writing the relation warns. `replaced_by` names what to write instead and implies it.
    pub deprecated: bool,
    pub replaced_by: Option<String>,
    /// Declared only to be extended: writing it warns.
    #[serde(rename = "abstract")]
    pub abstract_relation: bool,
    /// Most distinct targets one note may name. 1 is the same as `cardinality: "one"`.
    pub max: Option<u32>,
    /// Fewest distinct targets a note in the `domain` names.
    pub min: Option<u32>,
    /// Most distinct notes that may name one target.
    pub target_max: Option<u32>,
}

/// One rule for a qualifier written under a relation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualifierRule {
    pub required: bool,
    /// The value type it must have, as `.notes-app/schemas` name them.
    pub value_type: Option<String>,
    /// Schema IDs the note it links to must match one of.
    pub range: Vec<String>,
    /// Another relation: the value is a link that relation could point at.
    pub relation: Option<String>,
    /// The vocabulary term the qualifier stands for.
    pub term: Option<String>,
    /// The only values it may take, as written.
    pub values: Vec<String>,
    /// The least and greatest number it may be.
    pub min: Option<serde_json::Number>,
    pub max: Option<serde_json::Number>,
    /// It may be said once under a statement.
    pub single: bool,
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
        let value = match serde_json::from_slice::<Value>(without_bom(bytes)) {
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
                    message: format!("Relation '{name}' must contain an object."),
                    predicate: Some(name.clone()),
                });
                continue;
            };
            if name.trim().is_empty() {
                registry.diagnostics.push(PredicateDiagnostic {
                    code: "predicate_empty_name".into(),
                    message: "A relation declaration has an empty name.".into(),
                    predicate: None,
                });
                continue;
            }

            unknown_keys(object, &KEYS, "field", name, &mut registry);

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
                                "Relation '{name}' cardinality must be 'one' or 'many'."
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
                asymmetric: boolean(object, "asymmetric", false, name, &mut registry),
                irreflexive: boolean(object, "irreflexive", false, name, &mut registry),
                disjoint_with: disjoint_predicates(object, name, &mut registry),
                inherits: boolean(object, "inherits", false, name, &mut registry),
                cardinality,
                domain: string_list(object, "domain", name, &mut registry),
                range: string_list(object, "range", name, &mut registry),
                promote: promotion_selectors(object, name, &mut registry),
                sub_property_of: sub_properties(object, name, &mut registry),
                propagate_qualifiers: propagated_qualifiers(object, name, &mut registry),
                term: optional_string(object, "term", name, &mut registry),
                extends: extended(object, name, &mut registry),
                graph: optional_string(object, "graph", name, &mut registry),
                qualifiers: qualifier_rules(object, name, &mut registry),
                closed_qualifiers: object
                    .contains_key("closed_qualifiers")
                    .then(|| boolean(object, "closed_qualifiers", false, name, &mut registry)),
                label: optional_string(object, "label", name, &mut registry),
                description: optional_string(object, "description", name, &mut registry),
                deprecated: boolean(object, "deprecated", false, name, &mut registry),
                replaced_by: replacement(object, name, &mut registry),
                abstract_relation: boolean(object, "abstract", false, name, &mut registry),
                max: count(object, "max", name, &mut registry),
                min: count(object, "min", name, &mut registry),
                target_max: count(object, "target_max", name, &mut registry),
                ..PredicateDefinition::default()
            };
            definition.deprecated |= definition.replaced_by.is_some();
            if definition.cardinality == Some(PredicateCardinality::One)
                && definition.max.is_some_and(|max| max > 1)
            {
                invalid_rule(
                    &mut registry,
                    name,
                    "max is above 1 but cardinality is 'one'".into(),
                );
                definition.max = None;
            }
            definition.cycle_policy = cycle_policy(object, definition.acyclic, name, &mut registry);
            if definition.symmetric && definition.asymmetric {
                registry.diagnostics.push(PredicateDiagnostic {
                    code: "predicate_contradictory_declaration".into(),
                    message: format!(
                        "Relation '{name}' is both symmetric and asymmetric; asymmetric wins and every pair is reported."
                    ),
                    predicate: Some(name.clone()),
                });
            }
            if definition.inherits {
                registry.diagnostics.push(PredicateDiagnostic {
                    code: "inheritance_axis_deferred_info".into(),
                    message: format!(
                        "Relation '{name}' is marked for inheritance, but the second inheritance axis is deferred; the declaration is loaded and ignored."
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
                        message: format!("Relation '{name}' max_depth must be positive."),
                        predicate: Some(name.clone()),
                    });
                }
                if requested_depth > 32 {
                    registry.diagnostics.push(PredicateDiagnostic {
                        code: "predicate_depth_capped".into(),
                        message: format!("Relation '{name}' max_depth exceeds the hard cap of 32."),
                        predicate: Some(name.clone()),
                    });
                }
                definition.max_depth = Some(requested_depth.clamp(1, 32) as u8);
            } else if object.contains_key("max_depth") {
                registry.diagnostics.push(PredicateDiagnostic {
                    code: "predicate_depth_without_transitive".into(),
                    message: format!(
                        "Relation '{name}' max_depth is ignored because transitive is false."
                    ),
                    predicate: Some(name.clone()),
                });
            }
            if object.contains_key("property_chain") {
                invalid_rule(
                    &mut registry,
                    name,
                    "property_chain was removed; write the chain as a [[derive_edge]] rule in .notes-app/rules/".into(),
                );
            }
            registry.definitions.insert(name.clone(), definition);
        }
        registry.inherit_extended();
        registry.settle_counts();
        registry.synthesize_inverse_definitions();
        registry
    }

    /// Makes `cardinality: "one"` and `max: 1` say the same thing, and reports a `min` that
    /// cannot be checked. It runs after `extends`, which may supply the domain or the maximum.
    fn settle_counts(&mut self) {
        let mut problems = Vec::new();
        for (name, definition) in &mut self.definitions {
            if definition.cardinality == Some(PredicateCardinality::One) {
                definition.max = Some(1);
            } else if definition.max == Some(1) {
                definition.cardinality = Some(PredicateCardinality::One);
            }
            let Some(min) = definition.min else {
                continue;
            };
            if definition.domain.is_empty() {
                problems.push((
                    name.clone(),
                    "min needs a domain that says which notes it is for",
                ));
                definition.min = None;
            } else if definition.max.is_some_and(|max| min > max) {
                problems.push((name.clone(), "min is above max"));
                definition.min = None;
            }
        }
        for (name, message) in problems {
            invalid_rule(self, &name, message.into());
        }
    }

    /// Fills what an `extends` relation leaves unsaid from the ones it names, nearest first.
    /// A relation that extends itself, through any number of others, is reported and keeps
    /// only what it declares.
    fn inherit_extended(&mut self) {
        let declared = self.definitions.clone();
        for (name, definition) in &declared {
            if definition.extends.is_empty() {
                continue;
            }
            let mut queue = definition
                .extends
                .iter()
                .collect::<std::collections::VecDeque<_>>();
            let mut seen = std::collections::BTreeSet::new();
            let mut parents = Vec::new();
            let mut cycle = false;
            while let Some(parent) = queue.pop_front() {
                if parent == name {
                    cycle = true;
                    break;
                }
                if !seen.insert(parent) {
                    continue;
                }
                match declared.get(parent) {
                    Some(found) => {
                        parents.push(found);
                        queue.extend(&found.extends);
                    }
                    None => invalid_rule(
                        self,
                        name,
                        format!("extends names '{parent}', which is not declared"),
                    ),
                }
            }
            if cycle {
                invalid_rule(self, name, "extends leads back to itself".into());
                continue;
            }
            let Some(child) = self.definitions.get_mut(name) else {
                continue;
            };
            for parent in parents {
                if child.domain.is_empty() {
                    child.domain.clone_from(&parent.domain);
                }
                if child.range.is_empty() {
                    child.range.clone_from(&parent.range);
                }
                if child.graph.is_none() {
                    child.graph.clone_from(&parent.graph);
                }
                for (key, rule) in &parent.qualifiers {
                    child
                        .qualifiers
                        .entry(key.clone())
                        .or_insert_with(|| rule.clone());
                }
                child.closed_qualifiers = child.closed_qualifiers.or(parent.closed_qualifiers);
                // `cardinality: "many"` is a declaration: it keeps a parent's maximum out.
                if child.max.is_none() && child.cardinality.is_none() {
                    child.max = parent.max;
                    child.cardinality = parent.cardinality;
                }
                child.min = child.min.or(parent.min);
                child.target_max = child.target_max.or(parent.target_max);
            }
        }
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
                            cycle_policy: definition.cycle_policy,
                            asymmetric: definition.asymmetric,
                            irreflexive: definition.irreflexive,
                            domain: definition.range.clone(),
                            range: definition.domain.clone(),
                            deprecated: definition.deprecated,
                            abstract_relation: definition.abstract_relation,
                            // Seen from the other end the two maxima trade places.
                            max: definition.target_max,
                            cardinality: (definition.target_max == Some(1))
                                .then_some(PredicateCardinality::One),
                            target_max: definition.max,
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
                    "Schema mirror for '{field}' conflicts with its relation declaration."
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
                    "Relation '{predicate}' field '{key}' must be a non-empty string."
                ),
                predicate: Some(predicate.to_string()),
            });
            None
        }
    }
}

/// A whole number, 1 or more.
fn count(
    object: &serde_json::Map<String, Value>,
    key: &str,
    predicate: &str,
    registry: &mut PredicateRegistry,
) -> Option<u32> {
    let value = object.get(key).filter(|value| !value.is_null())?;
    let number = value
        .as_u64()
        .and_then(|number| u32::try_from(number).ok())
        .filter(|number| *number > 0);
    if number.is_none() {
        invalid_rule(
            registry,
            predicate,
            format!("{key} must be a whole number, 1 or more"),
        );
    }
    number
}

fn replacement(
    object: &serde_json::Map<String, Value>,
    predicate: &str,
    registry: &mut PredicateRegistry,
) -> Option<String> {
    let name = optional_string(object, "replaced_by", predicate, registry)?;
    if name == predicate {
        invalid_rule(
            registry,
            predicate,
            "replaced_by names the relation itself".into(),
        );
        return None;
    }
    Some(name)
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
                message: format!("Relation '{predicate}' field '{key}' must be a boolean."),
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
                    "Relation '{predicate}' field '{key}' must be a list of schema IDs."
                ),
                predicate: Some(predicate.to_string()),
            });
            Vec::new()
        }
        _ => {
            registry.diagnostics.push(PredicateDiagnostic {
                code: "predicate_invalid_list".into(),
                message: format!(
                    "Relation '{predicate}' field '{key}' must be a list of schema IDs."
                ),
                predicate: Some(predicate.to_string()),
            });
            Vec::new()
        }
    }
}

/// `cycle_policy`: `ignore`, `warn` (the default) or `error`. A bad value falls back to what
/// `acyclic` implies and is reported.
fn cycle_policy(
    object: &serde_json::Map<String, Value>,
    acyclic: bool,
    predicate: &str,
    registry: &mut PredicateRegistry,
) -> CyclePolicy {
    let fallback = if acyclic {
        CyclePolicy::Error
    } else {
        CyclePolicy::Warn
    };
    match object.get("cycle_policy") {
        None => fallback,
        Some(Value::String(value)) => match value.as_str() {
            "ignore" => CyclePolicy::Ignore,
            "warn" => CyclePolicy::Warn,
            "error" => CyclePolicy::Error,
            _ => {
                registry.diagnostics.push(PredicateDiagnostic {
                    code: "predicate_invalid_cycle_policy".into(),
                    message: format!(
                        "Relation '{predicate}' cycle_policy must be 'ignore', 'warn' or 'error'."
                    ),
                    predicate: Some(predicate.to_string()),
                });
                fallback
            }
        },
        Some(_) => {
            registry.diagnostics.push(PredicateDiagnostic {
                code: "predicate_invalid_cycle_policy".into(),
                message: format!(
                    "Relation '{predicate}' cycle_policy must be 'ignore', 'warn' or 'error'."
                ),
                predicate: Some(predicate.to_string()),
            });
            fallback
        }
    }
}

/// `disjoint_with`: a predicate name or an array of them. The predicate itself is dropped.
fn disjoint_predicates(
    object: &serde_json::Map<String, Value>,
    predicate: &str,
    registry: &mut PredicateRegistry,
) -> Vec<String> {
    let names: Vec<&Value> = match object.get("disjoint_with") {
        None => return Vec::new(),
        Some(Value::Array(items)) => items.iter().collect(),
        Some(single) => vec![single],
    };
    let mut out = Vec::new();
    for name in names {
        match name.as_str().filter(|n| valid_predicate_name(n)) {
            Some(name) if name != predicate => {
                if !out.iter().any(|seen| seen == name) {
                    out.push(name.to_string());
                }
            }
            Some(_) => invalid_rule(
                registry,
                predicate,
                "disjoint_with names the relation itself".into(),
            ),
            None => invalid_rule(
                registry,
                predicate,
                "disjoint_with must be a relation name or an array of names".into(),
            ),
        }
    }
    out
}

/// A rule problem in one field: the field is dropped as a whole, the predicate still loads.
fn invalid_rule(registry: &mut PredicateRegistry, predicate: &str, message: String) {
    registry.diagnostics.push(PredicateDiagnostic {
        code: "predicate_invalid_inference_rule".into(),
        message: format!("Relation '{predicate}': {message}; it was ignored."),
        predicate: Some(predicate.to_string()),
    });
}

fn sub_properties(
    object: &serde_json::Map<String, Value>,
    predicate: &str,
    registry: &mut PredicateRegistry,
) -> Vec<String> {
    let names: Vec<&Value> = match object.get("sub_property_of") {
        None => return Vec::new(),
        Some(Value::Array(items)) => items.iter().collect(),
        Some(single) => vec![single],
    };
    let mut out = Vec::new();
    for name in names {
        match name.as_str().filter(|n| valid_predicate_name(n)) {
            Some(name) if name != predicate => {
                if !out.iter().any(|seen| seen == name) {
                    out.push(name.to_string());
                }
            }
            Some(_) => invalid_rule(
                registry,
                predicate,
                "sub_property_of names the relation itself".into(),
            ),
            None => invalid_rule(
                registry,
                predicate,
                "sub_property_of must be a relation name or an array of names".into(),
            ),
        }
    }
    out
}

fn extended(
    object: &serde_json::Map<String, Value>,
    predicate: &str,
    registry: &mut PredicateRegistry,
) -> Vec<String> {
    let names: Vec<&Value> = match object.get("extends") {
        None => return Vec::new(),
        Some(Value::Array(items)) => items.iter().collect(),
        Some(single) => vec![single],
    };
    let mut out = Vec::new();
    for name in names {
        match name.as_str().filter(|n| valid_predicate_name(n)) {
            Some(name) => out.push(name.to_string()),
            None => invalid_rule(
                registry,
                predicate,
                "extends must be a relation name or an array of names".into(),
            ),
        }
    }
    out
}

/// `qualifiers`: an object from qualifier key to `required`, `type`, `range`, `relation`,
/// `term`, `values`, `min`, `max` and `single`. A rule that cannot be read is dropped and reported; the others still apply.
fn qualifier_rules(
    object: &serde_json::Map<String, Value>,
    predicate: &str,
    registry: &mut PredicateRegistry,
) -> BTreeMap<String, QualifierRule> {
    const TYPES: [&str; 6] = ["text", "number", "boolean", "date", "datetime", "link"];
    let mut out = BTreeMap::new();
    let Some(rules) = object.get("qualifiers") else {
        return out;
    };
    let Some(rules) = rules.as_object() else {
        invalid_rule(registry, predicate, "qualifiers must be an object".into());
        return out;
    };
    for (key, rule) in rules {
        let Some(rule) = rule.as_object() else {
            invalid_rule(
                registry,
                predicate,
                format!("qualifier '{key}' must be an object"),
            );
            continue;
        };
        let parsed = QualifierRule {
            required: boolean(rule, "required", false, predicate, registry),
            value_type: optional_string(rule, "type", predicate, registry),
            range: string_list(rule, "range", predicate, registry),
            relation: optional_string(rule, "relation", predicate, registry),
            term: optional_string(rule, "term", predicate, registry),
            values: allowed_values(rule, key, predicate, registry),
            min: bound(rule, "min", key, predicate, registry),
            max: bound(rule, "max", key, predicate, registry),
            single: boolean(rule, "single", false, predicate, registry),
        };
        if let Some(kind) = &parsed.value_type
            && !TYPES.contains(&kind.as_str())
        {
            invalid_rule(
                registry,
                predicate,
                format!("qualifier '{key}' has an unknown type '{kind}'"),
            );
            continue;
        }
        unknown_keys(
            rule,
            &QUALIFIER_KEYS,
            &format!("qualifier '{key}' field"),
            predicate,
            registry,
        );
        out.insert(key.clone(), parsed);
    }
    out
}

/// A misspelled field would otherwise change nothing and say nothing. The declaration is
/// still read.
fn unknown_keys(
    object: &serde_json::Map<String, Value>,
    known: &[&str],
    what: &str,
    predicate: &str,
    registry: &mut PredicateRegistry,
) {
    for key in object.keys().filter(|key| !known.contains(&key.as_str())) {
        registry.diagnostics.push(PredicateDiagnostic {
            code: "predicate_unknown_field".into(),
            message: format!("Relation '{predicate}' {what} '{key}' is not known and is ignored."),
            predicate: Some(predicate.to_string()),
        });
    }
}

/// The fields a relation declaration may hold. `property_chain` is reported on its own.
const KEYS: [&str; 30] = [
    "abstract",
    "acyclic",
    "asymmetric",
    "cardinality",
    "closed_qualifiers",
    "cycle_policy",
    "deprecated",
    "description",
    "disjoint_with",
    "domain",
    "extends",
    "graph",
    "inherits",
    "inverse",
    "irreflexive",
    "label",
    "max",
    "max_depth",
    "min",
    "promote",
    "propagate_qualifiers",
    "property_chain",
    "qualifiers",
    "range",
    "replaced_by",
    "sub_property_of",
    "symmetric",
    "target_max",
    "term",
    "transitive",
];

const QUALIFIER_KEYS: [&str; 9] = [
    "max", "min", "range", "relation", "required", "single", "term", "type", "values",
];

/// A qualifier's `values`: an array of text, numbers or booleans, compared as written.
fn allowed_values(
    rule: &serde_json::Map<String, Value>,
    key: &str,
    predicate: &str,
    registry: &mut PredicateRegistry,
) -> Vec<String> {
    let Some(values) = rule.get("values") else {
        return Vec::new();
    };
    let read = values.as_array().and_then(|values| {
        values
            .iter()
            .map(|value| match value {
                Value::String(text) => Some(text.clone()),
                Value::Number(_) | Value::Bool(_) => Some(value.to_string()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
    });
    read.unwrap_or_else(|| {
        invalid_rule(
            registry,
            predicate,
            format!("qualifier '{key}' values must be a list of plain values"),
        );
        Vec::new()
    })
}

fn bound(
    rule: &serde_json::Map<String, Value>,
    bound: &str,
    key: &str,
    predicate: &str,
    registry: &mut PredicateRegistry,
) -> Option<serde_json::Number> {
    match rule.get(bound)? {
        Value::Null => None,
        Value::Number(number) => Some(number.clone()),
        _ => {
            invalid_rule(
                registry,
                predicate,
                format!("qualifier '{key}' {bound} must be a number"),
            );
            None
        }
    }
}

fn propagated_qualifiers(
    object: &serde_json::Map<String, Value>,
    predicate: &str,
    registry: &mut PredicateRegistry,
) -> Vec<String> {
    let keys: Option<Vec<String>> = match object.get("propagate_qualifiers") {
        None => return Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect(),
        Some(_) => None,
    };
    match keys
        .ok_or_else(|| "propagate_qualifiers must be an array of strings".to_string())
        .and_then(|keys| check_propagated_keys(&keys).map(|()| keys))
    {
        Ok(keys) => keys,
        Err(message) => {
            invalid_rule(registry, predicate, message);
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
                            "Relation '{predicate}' has an invalid promotion selector: {error}"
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
                message: format!("Relation '{predicate}' promote must be a list."),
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
    fn a_misspelled_field_is_reported_and_the_rest_is_read() {
        let registry = PredicateRegistry::from_bytes(
            br#"{"part":{"domian":["item"],"symmetric":true,"qualifiers":{"w":{"requried":true}}}}"#,
        );
        assert!(registry.definitions["part"].symmetric);
        let messages: Vec<_> = registry
            .diagnostics
            .iter()
            .map(|d| d.message.as_str())
            .collect();
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(
            messages[0].contains("'domian'") && messages[1].contains("'requried'"),
            "{messages:?}"
        );
    }

    #[test]
    fn property_chain_points_to_derive_edge() {
        let registry = PredicateRegistry::from_bytes(
            br#"{"reachable":{"property_chain":[["a","b"]],"inverse":"reached_from"}}"#,
        );
        assert_eq!(registry.diagnostics.len(), 1);
        assert!(registry.diagnostics[0].message.contains("[[derive_edge]]"));
        assert_eq!(
            registry.definitions["reachable"].inverse.as_deref(),
            Some("reached_from")
        );
    }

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
