//! What the Relations panel reads and writes: every relation of the vault with its declaration,
//! and the save and delete of one (REQ-ONT-41). Neither ever changes a note; renaming, which
//! does, is `rename` (REQ-ONT-42).

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::migrate::{NAME_LISTS, NAMES};

/// One relation as the panel shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct RelationSchema {
    pub name: String,
    /// The definition file has an entry under this name.
    pub declared: bool,
    /// The entry's JSON object, members the app does not know included. `{}` when undeclared.
    pub entry: String,
    /// Statements written in notes under this name.
    pub uses: u32,
    /// Notes that write them.
    pub notes: u32,
    /// Other declared relations that name it.
    pub referenced_by: Vec<String>,
    /// Other declaration files that name it. They are never changed.
    pub files: Vec<String>,
    /// What is wrong with the declaration.
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct RelationSchemas {
    pub relations: Vec<RelationSchema>,
    /// The types a `domain` or `range` can name.
    pub schema_ids: Vec<String>,
    /// The definition file's revision, or null when there is no file yet.
    pub file_hash: Option<String>,
    /// Why the definition file cannot be rewritten, when it cannot.
    pub unreadable: Option<String>,
}

/// Where else a relation's name can be written, under `.notes-app/`.
const NAMING_PLACES: [&str; 7] = [
    "rules",
    "schemas",
    "schemes",
    "views",
    "contexts",
    "layouts",
    "mapping.json",
];
const MAX_NAMING_FILE: u64 = 1 << 20;

fn lists(value: &Value, name: &str) -> bool {
    match value {
        Value::String(one) => one == name,
        Value::Array(all) => all.iter().any(|one| one.as_str() == Some(name)),
        _ => false,
    }
}

fn names(entry: &Value, name: &str) -> bool {
    NAME_LISTS
        .iter()
        .any(|key| entry.get(key).is_some_and(|value| lists(value, name)))
        || NAMES
            .iter()
            .any(|key| entry.get(key).and_then(Value::as_str) == Some(name))
        || entry
            .get("qualifiers")
            .and_then(Value::as_object)
            .is_some_and(|rules| {
                rules
                    .values()
                    .any(|rule| rule.get("relation").and_then(Value::as_str) == Some(name))
            })
}

/// Removes every mention of `name` from another relation's declaration.
fn forget(entry: &mut serde_json::Map<String, Value>, name: &str) {
    for key in NAME_LISTS {
        if !entry.get(key).is_some_and(|value| lists(value, name)) {
            continue;
        }
        match entry.get_mut(key) {
            Some(Value::Array(all)) => {
                all.retain(|one| one.as_str() != Some(name));
                if all.is_empty() {
                    entry.remove(key);
                }
            }
            _ => {
                entry.remove(key);
            }
        }
    }
    if entry.get("inverse").and_then(Value::as_str) == Some(name) {
        entry.remove("inverse");
    }
    if entry.get("replaced_by").and_then(Value::as_str) == Some(name) {
        entry.remove("replaced_by");
        // Naming a successor is what made it deprecated; losing the successor must not undo that.
        entry.insert("deprecated".into(), Value::Bool(true));
    }
    if let Some(rules) = entry.get_mut("qualifiers").and_then(Value::as_object_mut) {
        for rule in rules.values_mut().filter_map(Value::as_object_mut) {
            if rule.get("relation").and_then(Value::as_str) == Some(name) {
                rule.remove("relation");
            }
        }
    }
}

/// The text of every declaration file that can name a relation, with its vault path.
pub(super) fn naming_files(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut pending = NAMING_PLACES
        .iter()
        .map(|place| format!(".notes-app/{place}"))
        .collect::<Vec<_>>();
    while let Some(path) = pending.pop() {
        let full = root.join(&path);
        // A link is not followed: it may lead out of the vault.
        let Ok(metadata) = fs::symlink_metadata(&full) else {
            continue;
        };
        if metadata.is_dir() {
            let Ok(entries) = fs::read_dir(&full) else {
                continue;
            };
            pending.extend(entries.filter_map(|entry| {
                let name = entry.ok()?.file_name();
                // The app keeps old versions in hidden folders; nothing reads them as declarations.
                let name = name.to_str().filter(|name| !name.starts_with('.'))?;
                Some(format!("{path}/{name}"))
            }));
        } else if metadata.is_file()
            && metadata.len() <= MAX_NAMING_FILE
            && let Ok(text) = fs::read_to_string(&full)
        {
            out.push((path, text));
        }
    }
    out.sort();
    out
}

/// Whether the text writes `name` as a quoted value or key, `^name` in a chain included.
pub(super) fn quotes(text: &str, name: &str) -> bool {
    // `\"` is how a formula inside a JSON string quotes a name.
    ["\"", "'", "\\\""].iter().any(|quote| {
        text.contains(&format!("{quote}{name}{quote}"))
            || text.contains(&format!("{quote}^{name}{quote}"))
    })
}

impl VaultSession {
    /// Every relation the vault declares or writes. Read-only.
    pub fn relation_schemas(&self) -> Result<RelationSchemas> {
        let path = self.shared.root.join(".notes-app/predicates.json");
        let (file, unreadable) = match read_definition_file(&path) {
            Ok(file) => (Some(file), None),
            Err(Error::UnsafePatch(reason)) => (None, Some(reason)),
            Err(error) => return Err(error),
        };
        let entries = file
            .as_ref()
            .map(|file| file.entries.clone())
            .unwrap_or_default();
        let registry = PredicateRegistry::load(&self.shared.root).map_err(|source| Error::Io {
            path: path.clone(),
            source,
        })?;
        let usage = self.shared.reader.lock().unwrap().relation_usage()?;

        let all = entries
            .keys()
            .chain(registry.definitions.keys())
            .chain(usage.keys())
            .cloned()
            .collect::<BTreeSet<_>>();
        let mut referenced = BTreeMap::<&str, Vec<String>>::new();
        for name in &all {
            for (other, entry) in &entries {
                if other != name && names(entry, name) {
                    referenced.entry(name).or_default().push(other.clone());
                }
            }
        }
        let files = naming_files(&self.shared.root);
        let relations = all
            .iter()
            .map(|name| {
                let (uses, notes) = usage.get(name).copied().unwrap_or_default();
                RelationSchema {
                    name: name.clone(),
                    declared: entries.contains_key(name),
                    entry: entries
                        .get(name)
                        .map_or_else(|| "{}".into(), Value::to_string),
                    uses,
                    notes,
                    referenced_by: referenced.remove(name.as_str()).unwrap_or_default(),
                    files: files
                        .iter()
                        .filter(|(_, text)| quotes(text, name))
                        .map(|(path, _)| path.clone())
                        .collect(),
                    problems: registry
                        .diagnostics
                        .iter()
                        .filter(|d| d.predicate.as_ref() == Some(name))
                        .map(|d| d.message.clone())
                        .collect(),
                }
            })
            .collect();
        Ok(RelationSchemas {
            relations,
            schema_ids: crate::metadata::SchemaRegistry::load(&self.shared.root)?
                .ids()
                .into_iter()
                .collect(),
            file_hash: file.and_then(|file| file.hash),
            unreadable,
        })
    }

    /// Replaces one relation's declaration with `entry`, a JSON object, keeping every other
    /// entry. A save that would add a problem is refused. `expected_hash` is the revision the
    /// person read (`None` for no file).
    pub fn relation_schema_save(
        &self,
        name: &str,
        entry: &str,
        expected_hash: Option<&str>,
    ) -> Result<RelationSchemas> {
        let Ok(entry @ Value::Object(_)) = serde_json::from_str::<Value>(entry) else {
            return Err(Error::InvalidQuery(
                "A relation's declaration is a JSON object.".into(),
            ));
        };
        self.change_relations(expected_hash, true, |entries| {
            if !entries.contains_key(name)
                && let Some(problem) = name_problem(name)
            {
                return Err(Error::InvalidQuery(problem.into()));
            }
            entries.insert(name.to_string(), entry);
            Ok(())
        })
    }

    /// Removes one declaration and every mention of it in other relations. Notes and other
    /// declaration files are left as they are.
    pub fn relation_schema_delete(
        &self,
        name: &str,
        expected_hash: Option<&str>,
    ) -> Result<RelationSchemas> {
        self.change_relations(expected_hash, false, |entries| {
            if entries.remove(name).is_none() {
                return Err(Error::StalePlan(format!(
                    "no relation named '{name}' is declared"
                )));
            }
            for entry in entries.values_mut().filter_map(Value::as_object_mut) {
                forget(entry, name);
            }
            Ok(())
        })
    }

    fn change_relations(
        &self,
        expected_hash: Option<&str>,
        refuse_new: bool,
        change: impl FnOnce(&mut serde_json::Map<String, Value>) -> Result<()>,
    ) -> Result<RelationSchemas> {
        self.writable()?;
        {
            let _save = self.shared.save_lock.lock().unwrap();
            let path = self.shared.root.join(".notes-app/predicates.json");
            let file = read_definition_file(&path)?;
            if file.hash.as_deref() != expected_hash {
                return Err(Error::StalePlan(
                    "the relation definitions changed since they were read".into(),
                ));
            }
            let mut entries = file.entries.clone();
            change(&mut entries)?;
            self.write_relation_entries(&path, &file, entries, refuse_new)?;
        }
        self.relation_schemas()
    }
}
