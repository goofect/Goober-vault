//! Declared inference rules beyond a predicate's own flags (roadmap section 7 stage 3, O2).
//!
//! Two files can declare them, and neither names a predicate in code:
//!
//! - `.notes-app/predicates.json`: per predicate, `sub_property_of`, `property_chain` and
//!   `propagate_qualifiers` (read by `predicates.rs`, which calls [`parse_chain`] here).
//! - `.notes-app/rules/*.toml`: `[[derive_edge]]` entries, loaded by [`InferenceRules`].
//!
//! The formats are recorded in `docs/adr/A003-inference-rules.md`. A rule that is malformed or
//! over a limit is skipped as a whole with a diagnostic; the rest still load.

use std::collections::BTreeSet;
use std::path::Path;

pub use crate::predicates::{
    MAX_CHAIN_STEPS, MAX_CHAINS_PER_PREDICATE, MAX_PROPAGATED_KEYS, Step, check_propagated_keys,
    parse_chain, valid_predicate_name,
};

/// Most `[[derive_edge]]` rules in a vault.
pub const MAX_DERIVE_EDGE_RULES: usize = 256;

/// One `[[derive_edge]]` rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeriveEdge {
    pub id: String,
    /// The predicate of the edges it produces.
    pub predicate: String,
    pub steps: Vec<Step>,
    pub propagate_qualifiers: Vec<String>,
    /// A formula over the source note's own properties; the rule fires for a source only
    /// when it is `true` (docs/adr/A006).
    pub when: Option<String>,
    pub path: String,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InferenceDiagnostic {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Default)]
pub struct InferenceRules {
    pub derive_edges: Vec<DeriveEdge>,
    pub diagnostics: Vec<InferenceDiagnostic>,
    /// Hash of the accepted rules, so a change to any other rule section is not a change here.
    pub content_hash: String,
}

impl InferenceRules {
    pub fn load(root: &Path) -> Self {
        // Unreadable files and bad TOML are reported by the visual-rule loader; only the
        // files that parsed are read here.
        let (files, _) = crate::rules::read_rule_files(root);
        let mut rules = Self::default();
        let mut seen = BTreeSet::new();
        for file in &files {
            let Some(entries) = file.document.get("derive_edge") else {
                continue;
            };
            let Some(entries) = entries.as_array() else {
                rules.problem(
                    &file.path,
                    format!(
                        "'derive_edge' in {} must be an array of tables, written [[derive_edge]].",
                        file.path
                    ),
                );
                continue;
            };
            let lines = file.table_lines("derive_edge");
            for (index, entry) in entries.iter().enumerate() {
                let line = lines.get(index).copied().unwrap_or(1);
                match parse_entry(entry, &file.path, line) {
                    Ok(rule) => {
                        if rules.derive_edges.len() >= MAX_DERIVE_EDGE_RULES {
                            rules.problem(
                                &file.path,
                                format!(
                                    "{} line {line}: more than {MAX_DERIVE_EDGE_RULES} derive_edge rules; the rule was skipped.",
                                    file.path
                                ),
                            );
                        } else if !seen.insert(rule.id.clone()) {
                            rules.problem(
                                &file.path,
                                format!(
                                    "{} line {line}: derive_edge id '{}' is already used; the rule was skipped.",
                                    file.path, rule.id
                                ),
                            );
                        } else {
                            rules.derive_edges.push(rule);
                        }
                    }
                    Err(message) => rules.problem(
                        &file.path,
                        format!(
                            "{} line {line}: {message}; the rule was skipped.",
                            file.path
                        ),
                    ),
                }
            }
        }
        let canonical = serde_json::json!(
            rules
                .derive_edges
                .iter()
                .map(|rule| serde_json::json!({
                    "id": rule.id,
                    "predicate": rule.predicate,
                    "steps": rule.steps.iter().map(Step::text).collect::<Vec<_>>(),
                    "propagate": rule.propagate_qualifiers,
                    "when": rule.when,
                }))
                .collect::<Vec<_>>()
        );
        rules.content_hash = blake3::hash(canonical.to_string().as_bytes())
            .to_hex()
            .to_string();
        rules
    }

    fn problem(&mut self, path: &str, message: String) {
        self.diagnostics.push(InferenceDiagnostic {
            path: path.to_string(),
            message,
        });
    }
}

fn parse_entry(entry: &toml::Value, path: &str, line: u32) -> Result<DeriveEdge, String> {
    let table = entry.as_table().ok_or("a derive_edge must be a table")?;
    for key in table.keys() {
        if !["id", "predicate", "chain", "propagate_qualifiers", "when"].contains(&key.as_str()) {
            return Err(format!("unknown key '{key}'"));
        }
    }
    let text = |key: &str| -> Result<String, String> {
        table
            .get(key)
            .and_then(toml::Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
            .ok_or_else(|| format!("needs a non-empty string \"{key}\""))
    };
    let id = text("id")?;
    let predicate = text("predicate")?;
    if !valid_predicate_name(&predicate) {
        return Err(format!("'{predicate}' cannot be a derived predicate"));
    }
    let items = string_array(table.get("chain"), "chain")?
        .ok_or("needs a \"chain\" array of predicate names")?;
    let steps = parse_chain(&items, 1)?;
    let propagate_qualifiers = propagated_keys(table.get("propagate_qualifiers"))?;
    let when = match table.get("when") {
        None => None,
        Some(value) => Some(guard(value)?),
    };
    Ok(DeriveEdge {
        id,
        predicate,
        steps,
        propagate_qualifiers,
        when,
        path: path.to_string(),
        line,
    })
}

/// A guard is a formula over the source note's own properties. It must compile, and it may
/// not read relations or today's date: the inferred cache is rebuilt from stored edges and
/// properties only, so anything else could not keep it current.
fn guard(value: &toml::Value) -> Result<String, String> {
    let source = value
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .ok_or("\"when\" must be a non-empty string")?;
    let program = crate::formula::FormulaProgram::compile(source)
        .map_err(|error| format!("\"when\" does not compile: {error}"))?;
    let relations = program.relation_references();
    if !relations.predicates.is_empty()
        || relations.relational_children
        || !relations.nearest_properties.is_empty()
        || program.calls("today")
    {
        return Err("\"when\" may read only the source note's own properties".into());
    }
    Ok(source.to_string())
}

fn string_array(value: Option<&toml::Value>, key: &str) -> Result<Option<Vec<String>>, String> {
    match value {
        None => Ok(None),
        Some(toml::Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("\"{key}\" must be an array of strings"))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(_) => Err(format!("\"{key}\" must be an array of strings")),
    }
}

fn propagated_keys(value: Option<&toml::Value>) -> Result<Vec<String>, String> {
    let keys = string_array(value, "propagate_qualifiers")?.unwrap_or_default();
    check_propagated_keys(&keys)?;
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn load(files: &[(&str, &str)]) -> InferenceRules {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/rules")).unwrap();
        for (name, text) in files {
            fs::write(dir.path().join(".notes-app/rules").join(name), text).unwrap();
        }
        InferenceRules::load(dir.path())
    }

    #[test]
    fn chain_steps_read_a_caret_as_backward() {
        let steps = parse_chain(&["^a".into(), "b".into()], 1).unwrap();
        assert_eq!(
            steps[0],
            Step {
                predicate: "a".into(),
                reverse: true
            }
        );
        assert_eq!(steps[1].text(), "b");
        assert!(parse_chain(&[], 1).is_err());
        assert!(parse_chain(&["a".into()], 2).is_err());
        assert!(parse_chain(&vec!["a".to_string(); 5], 1).is_err());
        assert!(parse_chain(&["^".into()], 1).is_err());
        assert!(parse_chain(&["^^a".into()], 1).is_err());
    }

    #[test]
    fn derive_edge_rules_load_in_file_order_and_a_bad_rule_skips_only_itself() {
        let rules = load(&[
            (
                "10-a.toml",
                "[[derive_edge]]\nid='one'\npredicate='x'\nchain=['a','^b']\npropagate_qualifiers=['q']\n\n[[derive_edge]]\nid='bad'\npredicate='x'\nchain=[]\n",
            ),
            (
                "20-b.toml",
                "[[derive_edge]]\nid='one'\npredicate='y'\nchain=['a']\n\n[[derive_edge]]\nid='two'\npredicate='y'\nchain=['a']\nextra=1\n\n[[derive_edge]]\nid='three'\npredicate='y'\nchain=['c']\n",
            ),
        ]);
        let ids: Vec<_> = rules.derive_edges.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["one", "three"]);
        assert_eq!(rules.derive_edges[0].steps.len(), 2);
        assert_eq!(rules.derive_edges[0].propagate_qualifiers, ["q"]);
        assert_eq!(rules.derive_edges[0].line, 1);
        assert_eq!(rules.diagnostics.len(), 3, "{:?}", rules.diagnostics);
    }

    #[test]
    fn a_when_guard_must_compile_and_read_only_the_source_notes_properties() {
        let rules = load(&[(
            "a.toml",
            "[[derive_edge]]\nid='ok'\npredicate='x'\nchain=['a']\nwhen='property(\"status\") == \"open\"'\n\n\
             [[derive_edge]]\nid='syntax'\npredicate='x'\nchain=['a']\nwhen='(('\n\n\
             [[derive_edge]]\nid='empty'\npredicate='x'\nchain=['a']\nwhen=' '\n\n\
             [[derive_edge]]\nid='kind'\npredicate='x'\nchain=['a']\nwhen=3\n\n\
             [[derive_edge]]\nid='relation'\npredicate='x'\nchain=['a']\nwhen='incoming_count(\"a\") > 0'\n\n\
             [[derive_edge]]\nid='today'\npredicate='x'\nchain=['a']\nwhen='today() == \"2026-01-01\"'\n",
        )]);
        let ids: Vec<_> = rules.derive_edges.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["ok"], "{:?}", rules.diagnostics);
        assert_eq!(rules.diagnostics.len(), 5, "{:?}", rules.diagnostics);
        assert!(rules.derive_edges[0].when.is_some());
    }

    #[test]
    fn the_hash_follows_the_guard() {
        let plain = "[[derive_edge]]\nid='r'\npredicate='x'\nchain=['a']\n";
        let guarded = "[[derive_edge]]\nid='r'\npredicate='x'\nchain=['a']\nwhen='true'\n";
        assert_ne!(
            load(&[("a.toml", plain)]).content_hash,
            load(&[("a.toml", guarded)]).content_hash
        );
    }

    #[test]
    fn the_hash_ignores_other_sections_and_follows_the_accepted_rules() {
        let a = load(&[(
            "a.toml",
            "[[derive_edge]]\nid='r'\npredicate='x'\nchain=['a']\n",
        )]);
        let b = load(&[(
            "a.toml",
            "[[derive_edge]]\nid='r'\npredicate='x'\nchain=['a']\n\n[[derive]]\nid='d'\nwhen='true'\nset={g='h'}\n",
        )]);
        let c = load(&[(
            "a.toml",
            "[[derive_edge]]\nid='r'\npredicate='x'\nchain=['b']\n",
        )]);
        assert_eq!(a.content_hash, b.content_hash);
        assert_ne!(a.content_hash, c.content_hash);
    }

    #[test]
    fn no_rules_folder_is_an_empty_rule_set() {
        let dir = tempfile::tempdir().unwrap();
        let rules = InferenceRules::load(dir.path());
        assert!(rules.derive_edges.is_empty() && rules.diagnostics.is_empty());
    }
}
