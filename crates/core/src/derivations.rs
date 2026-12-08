//! Read-only property derivation rules from `.notes-app/rules/*.toml`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::formula::FormulaProgram;

#[derive(Debug, Clone)]
pub struct DerivationRule {
    pub id: String,
    pub when: String,
    pub set: BTreeMap<String, Value>,
    dependencies: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivationDiagnostic {
    pub code: String,
    pub message: String,
    pub rule_id: Option<String>,
    pub property: Option<String>,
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
                    diagnostics: vec![DerivationDiagnostic {
                        code: "rules_unreadable".into(),
                        message: format!("Could not read .notes-app/rules: {error}"),
                        rule_id: None,
                        property: None,
                    }],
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
        for path in paths {
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let contents = match fs::read_to_string(&path) {
                Ok(contents) => contents,
                Err(error) => {
                    registry.diagnostics.push(DerivationDiagnostic {
                        code: "rules_unreadable".into(),
                        message: format!("Could not read {relative}: {error}"),
                        rule_id: None,
                        property: None,
                    });
                    continue;
                }
            };
            if contents.len() > 1_048_576 {
                registry.diagnostics.push(DerivationDiagnostic {
                    code: "rules_size_limit".into(),
                    message: format!("{relative} exceeds the 1 MiB rule file limit."),
                    rule_id: None,
                    property: None,
                });
                continue;
            }
            let document = match toml::from_str::<toml::Value>(&contents) {
                Ok(document) => document,
                Err(error) => {
                    registry.diagnostics.push(DerivationDiagnostic {
                        code: "rules_invalid_toml".into(),
                        message: format!("Could not parse {relative}: {error}"),
                        rule_id: None,
                        property: None,
                    });
                    continue;
                }
            };
            let Some(derives) = document.get("derive").and_then(toml::Value::as_array) else {
                continue;
            };
            for declaration in derives {
                let Some(table) = declaration.as_table() else {
                    registry.diagnostics.push(DerivationDiagnostic {
                        code: "derive_invalid_shape".into(),
                        message: format!("A derivation in {relative} must be a table."),
                        rule_id: None,
                        property: None,
                    });
                    continue;
                };
                let id = table.get("id").and_then(toml::Value::as_str);
                let when = table.get("when").and_then(toml::Value::as_str);
                let set = table.get("set").and_then(toml::Value::as_table);
                let (Some(id), Some(when), Some(set)) = (id, when, set) else {
                    registry.diagnostics.push(DerivationDiagnostic {
                        code: "derive_invalid_shape".into(),
                        message: format!(
                            "A derivation in {relative} requires string 'id', string 'when', and table 'set'."
                        ),
                        rule_id: id.map(str::to_string),
                        property: None,
                    });
                    continue;
                };
                if id.trim().is_empty() || set.is_empty() {
                    registry.diagnostics.push(DerivationDiagnostic {
                        code: "derive_invalid_shape".into(),
                        message: format!(
                            "Derivation in {relative} needs an ID and at least one value."
                        ),
                        rule_id: Some(id.to_string()),
                        property: None,
                    });
                    continue;
                }
                if !seen_ids.insert(id.to_string()) {
                    registry.diagnostics.push(DerivationDiagnostic {
                        code: "derive_duplicate_id".into(),
                        message: format!("Derivation ID '{id}' is declared more than once."),
                        rule_id: Some(id.to_string()),
                        property: None,
                    });
                    continue;
                }
                let program = match FormulaProgram::compile(when) {
                    Ok(program) => program,
                    Err(error) => {
                        registry.diagnostics.push(DerivationDiagnostic {
                            code: "derive_invalid_expression".into(),
                            message: format!("Derivation '{id}' could not compile: {error}"),
                            rule_id: Some(id.to_string()),
                            property: None,
                        });
                        continue;
                    }
                };
                let set = set
                    .iter()
                    .filter_map(|(key, value)| match serde_json::to_value(value) {
                        Ok(value) => Some((key.clone(), value)),
                        Err(error) => {
                            registry.diagnostics.push(DerivationDiagnostic {
                                code: "derive_invalid_value".into(),
                                message: format!(
                                    "Derivation '{id}' value for '{key}' could not be read: {error}"
                                ),
                                rule_id: Some(id.to_string()),
                                property: Some(key.clone()),
                            });
                            None
                        }
                    })
                    .collect::<BTreeMap<_, _>>();
                if set.is_empty() {
                    continue;
                }
                registry.rules.push(DerivationRule {
                    id: id.to_string(),
                    when: when.to_string(),
                    set,
                    dependencies: program.referenced_properties().into_iter().collect(),
                });
            }
        }
        registry.resolve_cycles();
        registry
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
            self.diagnostics.push(DerivationDiagnostic {
                code: "derive_cycle".into(),
                message: format!(
                    "Derivation '{id}' is disabled because it is in a dependency cycle."
                ),
                rule_id: Some(id.clone()),
                property: None,
            });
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
    }
}
