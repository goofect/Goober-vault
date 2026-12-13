//! Read-only property derivation rules from `.notes-app/rules/*.toml`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::formula::FormulaProgram;
use crate::rules::{RuleFileReadError, read_bounded_rule_text};

#[derive(Debug, Clone)]
pub struct DerivationRule {
    pub id: String,
    pub when: String,
    pub set: BTreeMap<String, Value>,
    pub path: String,
    pub line: u32,
    dependencies: Vec<String>,
}

impl DerivationRule {
    pub(crate) fn unknown_property_keys(&self, known: &BTreeSet<String>) -> Vec<String> {
        self.dependencies
            .iter()
            .filter(|key| !known.contains(*key))
            .cloned()
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivationDiagnostic {
    pub code: String,
    pub message: String,
    pub rule_id: Option<String>,
    pub property: Option<String>,
    pub path: Option<String>,
    pub line: Option<u32>,
}

/// An on-demand Problems-view rollup for per-note failures of one rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RuleFailureSummary {
    pub rule_id: String,
    pub path: String,
    pub line: u32,
    pub failed_notes: u32,
}

fn diagnostic(
    path: Option<&str>,
    line: Option<u32>,
    code: &str,
    message: impl Into<String>,
    rule_id: Option<&str>,
    property: Option<&str>,
) -> DerivationDiagnostic {
    DerivationDiagnostic {
        code: code.into(),
        message: message.into(),
        rule_id: rule_id.map(str::to_string),
        property: property.map(str::to_string),
        path: path.map(str::to_string),
        line,
    }
}

fn line_at(contents: &str, offset: usize) -> u32 {
    contents
        .get(..offset.min(contents.len()))
        .unwrap_or_default()
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count()
        .saturating_add(1)
        .try_into()
        .unwrap_or(u32::MAX)
}

fn derivation_table_lines(contents: &str) -> Vec<u32> {
    contents
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let header = line.trim();
            (header == "[[derive]]" || header.starts_with("[[derive]] #"))
                .then(|| u32::try_from(index + 1).unwrap_or(u32::MAX))
        })
        .collect()
}

#[derive(Debug, Clone, Default)]
pub struct DerivationRegistry {
    pub rules: Vec<DerivationRule>,
    pub evaluation_order: Vec<usize>,
    pub disabled: HashSet<String>,
    pub diagnostics: Vec<DerivationDiagnostic>,
}

impl DerivationRegistry {
    pub fn load(root: &Path) -> Self {
        let directory = root.join(".notes-app/rules");
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(error) => {
                return Self {
                    diagnostics: vec![diagnostic(
                        Some(".notes-app/rules"),
                        None,
                        "rules_unreadable",
                        format!("Could not read .notes-app/rules: {error}"),
                        None,
                        None,
                    )],
                    ..Self::default()
                };
            }
        };
        let mut paths = entries
            .filter_map(std::result::Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "toml")
            })
            .collect::<Vec<_>>();
        paths.sort();

        let mut registry = Self::default();
        let mut seen_ids = HashSet::new();
        let predicates = crate::predicates::PredicateRegistry::load(root).unwrap_or_default();
        for path in paths {
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let contents = match fs::File::open(&path)
                .map_err(RuleFileReadError::Io)
                .and_then(|mut file| read_bounded_rule_text(&mut file))
            {
                Ok(contents) => contents,
                Err(RuleFileReadError::TooLarge) => {
                    registry.diagnostics.push(diagnostic(
                        Some(&relative),
                        None,
                        "rules_size_limit",
                        format!("{relative} exceeds the 1 MiB rule file limit."),
                        None,
                        None,
                    ));
                    continue;
                }
                Err(RuleFileReadError::Io(error)) => {
                    registry.diagnostics.push(diagnostic(
                        Some(&relative),
                        None,
                        "rules_unreadable",
                        format!("Could not read {relative}: {error}"),
                        None,
                        None,
                    ));
                    continue;
                }
            };
            let document = match toml::from_str::<toml::Value>(&contents) {
                Ok(document) => document,
                Err(error) => {
                    let line = error.span().map(|span| line_at(&contents, span.start));
                    registry.diagnostics.push(diagnostic(
                        Some(&relative),
                        line,
                        "rules_invalid_toml",
                        format!("Could not parse {relative}: {error}"),
                        None,
                        None,
                    ));
                    continue;
                }
            };
            let Some(derives) = document.get("derive").and_then(toml::Value::as_array) else {
                continue;
            };
            let table_lines = derivation_table_lines(&contents);
            for (index, declaration) in derives.iter().enumerate() {
                let line = table_lines.get(index).copied().unwrap_or(1);
                let Some(table) = declaration.as_table() else {
                    registry.diagnostics.push(diagnostic(
                        Some(&relative),
                        Some(line),
                        "derive_invalid_shape",
                        format!("A derivation in {relative} must be a table."),
                        None,
                        None,
                    ));
                    continue;
                };
                let id = table.get("id").and_then(toml::Value::as_str);
                let when = table.get("when").and_then(toml::Value::as_str);
                let set = table.get("set").and_then(toml::Value::as_table);
                let (Some(id), Some(when), Some(set)) = (id, when, set) else {
                    registry.diagnostics.push(diagnostic(
                        Some(&relative),
                        Some(line),
                        "derive_invalid_shape",
                        format!(
                            "A derivation in {relative} requires string 'id', string 'when', and table 'set'."
                        ),
                        id,
                        None,
                    ));
                    continue;
                };
                if id.trim().is_empty() || set.is_empty() {
                    registry.diagnostics.push(diagnostic(
                        Some(&relative),
                        Some(line),
                        "derive_invalid_shape",
                        format!("Derivation in {relative} needs an ID and at least one value."),
                        Some(id),
                        None,
                    ));
                    continue;
                }
                if !seen_ids.insert(id.to_string()) {
                    registry.diagnostics.push(diagnostic(
                        Some(&relative),
                        Some(line),
                        "derive_duplicate_id",
                        format!("Derivation ID '{id}' is declared more than once."),
                        Some(id),
                        None,
                    ));
                    continue;
                }
                let program = match FormulaProgram::compile(when) {
                    Ok(program) => program,
                    Err(error) => {
                        registry.diagnostics.push(diagnostic(
                            Some(&relative),
                            Some(line),
                            "derive_invalid_expression",
                            format!("Derivation '{id}' could not compile: {error}"),
                            Some(id),
                            None,
                        ));
                        continue;
                    }
                };
                let unavailable_predicates = program
                    .relation_references()
                    .predicates
                    .into_iter()
                    .filter(|predicate| !predicates.definitions.contains_key(predicate))
                    .collect::<Vec<_>>();
                if !unavailable_predicates.is_empty() {
                    registry.diagnostics.push(diagnostic(
                        Some(&relative),
                        Some(line),
                        "derive_unavailable_name",
                        format!(
                            "Derivation '{id}' refers to undeclared predicate(s): {}.",
                            unavailable_predicates.join(", ")
                        ),
                        Some(id),
                        None,
                    ));
                    continue;
                }
                if program.relation_hop_depth() > 2 {
                    registry.diagnostics.push(diagnostic(
                        Some(&relative),
                        Some(line),
                        "derive_relation_depth",
                        format!("Derivation '{id}' traverses more than two relation hops."),
                        Some(id),
                        None,
                    ));
                    continue;
                }
                let set = set
                    .iter()
                    .filter_map(|(key, value)| match serde_json::to_value(value) {
                        Ok(value) => Some((key.clone(), value)),
                        Err(error) => {
                            registry.diagnostics.push(diagnostic(
                                Some(&relative),
                                Some(line),
                                "derive_invalid_value",
                                format!(
                                    "Derivation '{id}' value for '{key}' could not be read: {error}"
                                ),
                                Some(id),
                                Some(key),
                            ));
                            None
                        }
                    })
                    .collect::<BTreeMap<_, _>>();
                if set.is_empty() {
                    continue;
                }
                let mut dependencies = program.referenced_properties();
                dependencies.extend(
                    program
                        .relation_references()
                        .nearest_properties
                        .into_iter()
                        .map(|(_, key)| key),
                );
                registry.rules.push(DerivationRule {
                    id: id.to_string(),
                    when: when.to_string(),
                    set,
                    path: relative.clone(),
                    line,
                    dependencies: dependencies.into_iter().collect(),
                });
            }
        }
        registry.resolve_cycles();
        registry
    }

    /// Only the rules that can change a key in `needed`, which grows to cover what those
    /// rules and the `formulas` behind the keys read.
    pub(crate) fn producing(
        &self,
        needed: &mut BTreeSet<String>,
        formulas: &BTreeMap<String, FormulaProgram>,
    ) -> Self {
        let produces = |rule: &DerivationRule, needed: &BTreeSet<String>| {
            rule.set.keys().any(|key| needed.contains(key))
        };
        loop {
            let before = needed.len();
            for (key, program) in formulas {
                if needed.contains(key) {
                    needed.extend(program.referenced_properties());
                }
            }
            for rule in &self.rules {
                if produces(rule, needed) {
                    needed.extend(rule.dependencies.iter().cloned());
                }
            }
            if needed.len() == before {
                break;
            }
        }
        Self {
            rules: self.rules.clone(),
            evaluation_order: self
                .evaluation_order
                .iter()
                .copied()
                .filter(|index| produces(&self.rules[*index], needed))
                .collect(),
            ..Self::default()
        }
    }

    pub(crate) fn unknown_property_diagnostics(
        &self,
        known_properties: &BTreeSet<String>,
    ) -> Vec<DerivationDiagnostic> {
        self.rules
            .iter()
            .filter_map(|rule| {
                let unknown = rule.unknown_property_keys(known_properties);
                (!unknown.is_empty()).then(|| {
                    diagnostic(
                        Some(&rule.path),
                        Some(rule.line),
                        "derive_unknown_property",
                        format!(
                            "Warning: Derivation '{}' refers to unknown property key(s): {}.",
                            rule.id,
                            unknown.join(", ")
                        ),
                        Some(&rule.id),
                        None,
                    )
                })
            })
            .collect()
    }

    fn resolve_cycles(&mut self) {
        let mut producers = HashMap::<&str, Vec<usize>>::new();
        for (index, rule) in self.rules.iter().enumerate() {
            for key in rule.set.keys() {
                producers.entry(key).or_default().push(index);
            }
        }
        let dependencies = self
            .rules
            .iter()
            .map(|rule| {
                rule.dependencies
                    .iter()
                    .filter_map(|key| producers.get(key.as_str()))
                    .flatten()
                    .copied()
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        for (index, rule_dependencies) in dependencies.iter().enumerate() {
            if rule_dependencies.iter().any(|dependency| {
                *dependency == index
                    || reaches_rule(*dependency, index, &dependencies, &mut HashSet::new())
            }) {
                self.disabled.insert(self.rules[index].id.clone());
            }
        }
        for id in &self.disabled {
            if let Some(rule) = self.rules.iter().find(|rule| rule.id == *id) {
                self.diagnostics.push(diagnostic(
                    Some(&rule.path),
                    Some(rule.line),
                    "derive_cycle",
                    format!("Derivation '{id}' is disabled because it is in a dependency cycle."),
                    Some(id),
                    None,
                ));
            }
        }

        fn visit(
            index: usize,
            dependencies: &[Vec<usize>],
            disabled: &HashSet<String>,
            rules: &[DerivationRule],
            seen: &mut HashSet<usize>,
            order: &mut Vec<usize>,
        ) {
            if !seen.insert(index) || disabled.contains(&rules[index].id) {
                return;
            }
            for dependency in &dependencies[index] {
                visit(*dependency, dependencies, disabled, rules, seen, order);
            }
            order.push(index);
        }
        let mut seen = HashSet::new();
        for index in 0..self.rules.len() {
            visit(
                index,
                &dependencies,
                &self.disabled,
                &self.rules,
                &mut seen,
                &mut self.evaluation_order,
            );
        }
    }
}

fn reaches_rule(
    current: usize,
    target: usize,
    dependencies: &[Vec<usize>],
    visited: &mut HashSet<usize>,
) -> bool {
    if !visited.insert(current) {
        return false;
    }
    dependencies[current]
        .iter()
        .any(|next| *next == target || reaches_rule(*next, target, dependencies, visited))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disables_only_rules_in_a_dependency_cycle() {
        let root = tempfile::tempdir().unwrap();
        let rules = root.path().join(".notes-app/rules");
        fs::create_dir_all(&rules).unwrap();
        fs::write(
            rules.join("derive.toml"),
            "[[derive]]\nid='first'\nwhen='property(\"second\") == true'\nset={ first=true }\n\
             [[derive]]\nid='second'\nwhen='property(\"first\") == true'\nset={ second=true }\n\
             [[derive]]\nid='independent'\nwhen='property(\"kind\") == \"node\"'\nset={ result='ready' }\n",
        )
        .unwrap();
        let registry = DerivationRegistry::load(root.path());
        assert_eq!(
            registry.disabled,
            HashSet::from(["first".into(), "second".into()])
        );
        assert_eq!(
            registry
                .evaluation_order
                .iter()
                .map(|index| registry.rules[*index].id.as_str())
                .collect::<Vec<_>>(),
            ["independent"]
        );
        assert!(
            registry
                .diagnostics
                .iter()
                .filter(|issue| issue.code == "derive_cycle")
                .all(
                    |issue| issue.path.as_deref() == Some(".notes-app/rules/derive.toml")
                        && issue.line.is_some()
                )
        );
    }

    #[test]
    fn nearest_property_reads_participate_in_derivation_cycle_detection() {
        let root = tempfile::tempdir().unwrap();
        let notes_app = root.path().join(".notes-app");
        fs::create_dir_all(notes_app.join("rules")).unwrap();
        fs::write(
            notes_app.join("predicates.json"),
            r#"{"relation_a":{"transitive":true,"max_depth":3}}"#,
        )
        .unwrap();
        fs::write(
            notes_app.join("rules/derive.toml"),
            "[[derive]]\nid = 'rule_nearest'\nwhen = 'nearest(\"relation_a\", \"field_loop\") == \"value_a\"'\nset = { field_loop = 'value_a' }\n",
        )
        .unwrap();

        let registry = DerivationRegistry::load(root.path());
        assert!(registry.disabled.contains("rule_nearest"));
        assert!(registry.diagnostics.iter().any(|issue| {
            issue.code == "derive_cycle" && issue.rule_id.as_deref() == Some("rule_nearest")
        }));
    }

    #[test]
    fn compile_diagnostics_include_rule_locations_and_enforce_relation_hop_limit() {
        let root = tempfile::tempdir().unwrap();
        let rules = root.path().join(".notes-app/rules");
        fs::create_dir_all(&rules).unwrap();
        fs::write(
            root.path().join(".notes-app/predicates.json"),
            r#"{"edge":{}}"#,
        )
        .unwrap();
        fs::write(
            rules.join("derive.toml"),
            "[[derive]]\nid = 'missing_predicate'\nwhen = 'incoming_count(\"absent\") > 0'\nset = { field = 'value' }\n\
             [[derive]]\nid = 'long_path'\nwhen = 'any(ancestors(\"edge\") where any(ancestors(\"edge\") where any(ancestors(\"edge\") where true)))'\nset = { field_two = 'value' }\n",
        )
        .unwrap();

        let registry = DerivationRegistry::load(root.path());
        let missing = registry
            .diagnostics
            .iter()
            .find(|issue| issue.code == "derive_unavailable_name")
            .unwrap();
        assert_eq!(
            missing.path.as_deref(),
            Some(".notes-app/rules/derive.toml")
        );
        assert_eq!(missing.line, Some(1));
        assert!(missing.message.contains("absent"));

        let too_deep = registry
            .diagnostics
            .iter()
            .find(|issue| issue.code == "derive_relation_depth")
            .unwrap();
        assert_eq!(
            too_deep.path.as_deref(),
            Some(".notes-app/rules/derive.toml")
        );
        assert_eq!(too_deep.line, Some(5));
        assert_eq!(registry.rules.len(), 0);
    }
}
