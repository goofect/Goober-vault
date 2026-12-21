//! Declarations the app can write for the person: relation definitions. Each write is checked
//! against the file the person last saw, and never drops what the app does not understand.

use super::*;
use crate::predicates::{PredicateCardinality, PredicateRegistry, valid_predicate_name};

/// The answers the person gives about one relation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RelationDraft {
    /// What the relation is called from the other note.
    pub inverse: Option<String>,
    /// It means the same in both directions.
    pub symmetric: bool,
    /// It carries on through a chain.
    pub transitive: bool,
    /// A note can have only one.
    pub single: bool,
}

/// One relation as `.notes-app/predicates.json` has it now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct RelationDefinition {
    pub name: String,
    /// The file has an entry under this name.
    pub declared: bool,
    pub draft: RelationDraft,
    /// The file's revision, or null when there is no file yet.
    pub file_hash: Option<String>,
}

/// The definition file as read once: its bytes and their parsed object.
struct DefinitionFile {
    bytes: Option<Vec<u8>>,
    hash: Option<String>,
    entries: serde_json::Map<String, Value>,
}

fn unreadable(reason: impl std::fmt::Display) -> Error {
    Error::UnsafePatch(format!(
        ".notes-app/predicates.json cannot be read, so it was left as it is: {reason}"
    ))
}

fn read_definition_file(path: &Path) -> Result<DefinitionFile> {
    let bytes = match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.is_file() => {
            return Err(unreadable("it is not a regular file"));
        }
        Ok(_) => Some(fs::read(path).map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(source) => {
            return Err(Error::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    let hash = bytes
        .as_deref()
        .map(|bytes| blake3::hash(bytes).to_hex().to_string());
    let entries = match bytes.as_deref() {
        None | Some([]) => serde_json::Map::new(),
        Some(bytes) => {
            // A repeated member would be dropped by a rewrite, so it stops one.
            crate::layouts::check_unique_members(bytes).map_err(unreadable)?;
            let Value::Object(entries) = serde_json::from_slice(bytes).map_err(unreadable)? else {
                return Err(unreadable("it must contain an object"));
            };
            if let Some(name) = entries
                .iter()
                .find_map(|(name, entry)| (!entry.is_object()).then_some(name))
            {
                return Err(unreadable(format!("'{name}' must contain an object")));
            }
            entries
        }
    };
    Ok(DefinitionFile {
        bytes,
        hash,
        entries,
    })
}

/// Why a relation name cannot be written, or `None` when it can.
fn name_problem(name: &str) -> Option<&'static str> {
    if !valid_predicate_name(name) || name.trim() != name {
        Some("A relation name cannot be empty, start with ^, or have spaces around it.")
    } else if name.contains([':', '[', ']', '\n', '\r']) {
        Some("A relation name cannot contain a colon, square brackets, or a line break.")
    } else {
        None
    }
}

fn set_flag(entry: &mut serde_json::Map<String, Value>, key: &str, value: bool) {
    if value {
        entry.insert(key.into(), Value::Bool(true));
    } else {
        entry.remove(key);
    }
}

fn with_sorted_keys(value: Value) -> Value {
    match value {
        Value::Object(members) => {
            let mut members = members.into_iter().collect::<Vec<_>>();
            members.sort_by(|left, right| left.0.cmp(&right.0));
            Value::Object(
                members
                    .into_iter()
                    .map(|(key, value)| (key, with_sorted_keys(value)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.into_iter().map(with_sorted_keys).collect()),
        other => other,
    }
}

impl VaultSession {
    /// One relation's answers as the definition file has them now. Read-only.
    pub fn relation_definition(&self, name: &str) -> Result<RelationDefinition> {
        let file = read_definition_file(&self.shared.root.join(".notes-app/predicates.json"))?;
        Ok(relation_in(name, &file))
    }

    /// Writes one relation's answers into `.notes-app/predicates.json`, keeping every other
    /// entry and member. `expected_hash` is the revision the person read (`None` for no file).
    pub fn define_relation(
        &self,
        name: &str,
        draft: &RelationDraft,
        expected_hash: Option<&str>,
    ) -> Result<RelationDefinition> {
        self.writable()?;
        if let Some(problem) = name_problem(name) {
            return Err(Error::InvalidQuery(problem.into()));
        }
        if let Some(inverse) = draft.inverse.as_deref() {
            if let Some(problem) = name_problem(inverse) {
                return Err(Error::InvalidQuery(problem.into()));
            }
            if inverse == name {
                return Err(Error::InvalidQuery(
                    "The name from the other note must differ. If it means the same in both directions, say so instead.".into(),
                ));
            }
            if draft.symmetric {
                return Err(Error::InvalidQuery(
                    "A relation that means the same in both directions has no other name.".into(),
                ));
            }
        }

        let _save = self.shared.save_lock.lock().unwrap();
        let path = self.shared.root.join(".notes-app/predicates.json");
        let file = read_definition_file(&path)?;
        if file.hash.as_deref() != expected_hash {
            return Err(Error::StalePlan(
                "the relation definitions changed since they were read".into(),
            ));
        }

        let mut entries = file.entries.clone();
        let entry = entries
            .entry(name.to_string())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        let entry = entry
            .as_object_mut()
            .ok_or_else(|| unreadable(format!("'{name}' must contain an object")))?;
        match draft.inverse.as_deref() {
            Some(inverse) => {
                entry.insert("inverse".into(), Value::String(inverse.into()));
            }
            None => {
                entry.remove("inverse");
            }
        }
        set_flag(entry, "symmetric", draft.symmetric);
        set_flag(entry, "transitive", draft.transitive);
        if !draft.transitive {
            entry.remove("max_depth");
        }
        if draft.single {
            entry.insert("cardinality".into(), Value::String("one".into()));
        } else if entry.get("cardinality").and_then(Value::as_str) == Some("one") {
            entry.remove("cardinality");
        }

        let mut text = serde_json::to_string_pretty(&with_sorted_keys(Value::Object(entries)))
            .map_err(|error| Error::InvalidQuery(error.to_string()))?;
        text.push('\n');
        let previous = file.bytes.as_deref().unwrap_or_default();
        // Keep the file's line endings.
        if previous.windows(2).any(|pair| pair == b"\r\n") {
            text = text.replace('\n', "\r\n");
        }
        let bytes = text.into_bytes();

        let known = PredicateRegistry::from_bytes(previous).diagnostics;
        if let Some(problem) = PredicateRegistry::from_bytes(&bytes)
            .diagnostics
            .into_iter()
            .find(|diagnostic| !known.contains(diagnostic))
        {
            return Err(Error::InvalidQuery(problem.message));
        }

        match file.hash.as_deref() {
            None => {
                let directory = crate::layouts::ensure_app_directory(&self.shared.root)?;
                write_new_file(&path, &directory, "the relation definitions", &bytes)?;
            }
            Some(hash) => {
                if crate::note::write_atomic(&path, &bytes, hash)
                    .map_err(|source| Error::Io {
                        path: path.clone(),
                        source,
                    })?
                    .is_some()
                {
                    return Err(Error::StalePlan(
                        "the relation definitions changed while they were being saved".into(),
                    ));
                }
            }
        }
        // The watcher ignores the app's own writes, so ask for the new rules to be read.
        self.enqueue(Job::Reconcile);
        Ok(relation_in(name, &read_definition_file(&path)?))
    }
}

fn relation_in(name: &str, file: &DefinitionFile) -> RelationDefinition {
    // The registry also answers for a name that only appears as another relation's inverse.
    let registry = PredicateRegistry::from_bytes(file.bytes.as_deref().unwrap_or_default());
    let draft = registry
        .definitions
        .get(name)
        .map(|definition| RelationDraft {
            inverse: definition.inverse.clone(),
            symmetric: definition.symmetric,
            transitive: definition.transitive,
            single: definition.cardinality == Some(PredicateCardinality::One),
        })
        .unwrap_or_default();
    RelationDefinition {
        name: name.to_string(),
        declared: file.entries.contains_key(name),
        draft,
        file_hash: file.hash.clone(),
    }
}
