//! Declarations the app can write for the person: relation definitions and new types. A write
//! is checked against the file the person last saw, never replaces a file it has not read, and
//! never drops what the app does not understand.

use serde::ser::{SerializeMap, Serializer};

mod relations;
mod rename;
mod schema_files;
pub use relations::{RelationSchema, RelationSchemas};
pub use rename::{RelationRename, RenameLine};
pub use schema_files::SchemaFile;

use super::*;
use crate::metadata::PropertyType;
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

/// Which notes a new type applies to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum TypeMatch {
    /// Notes where the property is this text.
    Property { key: String, value: String },
    /// Notes in this folder and the folders below it.
    Folder(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TypeField {
    pub key: String,
    pub value_type: PropertyType,
    pub required: bool,
}

/// A new type, as the person described it from a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TypeDraft {
    pub id: String,
    pub matches: TypeMatch,
    pub fields: Vec<TypeField>,
}

const TYPE_NAME_RULE: &str = "A type name uses lowercase letters, digits and hyphens, starts with a letter or digit, and has at most 64 characters.";

/// A type's ID is also its file name: lowercase letters, digits and inner hyphens.
fn safe_type_id(id: &str) -> bool {
    let word = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    id.len() <= 64
        && id.bytes().next().is_some_and(word)
        && id.bytes().all(|byte| word(byte) || byte == b'-')
}

fn selector(matches: &TypeMatch) -> Result<Value> {
    let refuse = |message: &str| Err(Error::InvalidQuery(message.into()));
    match matches {
        TypeMatch::Property { key, value } => {
            if key.trim().is_empty() || value.trim().is_empty() {
                return refuse("Choose a property and the value that marks this type.");
            }
            Ok(serde_json::json!({"property": key, "equals": value}))
        }
        TypeMatch::Folder(folder) => {
            let folder = folder.trim().trim_end_matches('/');
            if folder.is_empty()
                || folder
                    .split('/')
                    .any(|part| part.is_empty() || part == "." || part == "..")
            {
                return refuse("Name a folder inside the vault.");
            }
            Ok(serde_json::json!({"folder": folder}))
        }
    }
}

fn field_schema(value_type: PropertyType) -> Value {
    match value_type {
        PropertyType::Text | PropertyType::Enum => serde_json::json!({"type": "string"}),
        PropertyType::Number => serde_json::json!({"type": "number"}),
        PropertyType::Boolean => serde_json::json!({"type": "boolean"}),
        PropertyType::Date => serde_json::json!({"type": "string", "format": "date"}),
        PropertyType::Datetime => serde_json::json!({"type": "string", "format": "date-time"}),
        PropertyType::Link => serde_json::json!({"type": "string", "x-notes": {"kind": "link"}}),
        PropertyType::List => serde_json::json!({"type": "array"}),
    }
}

/// Fields in the order given, which is the order the inspector shows them in.
struct InOrder<'a>(&'a [TypeField]);

impl Serialize for InOrder<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for field in self.0 {
            map.serialize_entry(&field.key, &field_schema(field.value_type))?;
        }
        map.end()
    }
}

#[derive(Serialize)]
struct NewSchema<'a> {
    #[serde(rename = "$id")]
    id: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    required: Vec<&'a str>,
    properties: InOrder<'a>,
    #[serde(rename = "x-notes")]
    notes: Value,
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
            let bytes = crate::source_offset::without_bom(bytes);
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
    /// How many notes a new type with each of these rules would take now. Read-only.
    pub fn type_match_counts(&self, rules: &[TypeMatch]) -> Result<Vec<u32>> {
        let _published = self.shared.published.read().unwrap();
        let reader = self.shared.reader.lock().unwrap();
        rules
            .iter()
            .map(|rule| {
                let property = match rule {
                    TypeMatch::Property { key, .. } => Some(key.as_str()),
                    TypeMatch::Folder(_) => None,
                };
                reader.notes_matching(&selector(rule)?, property)
            })
            .collect()
    }

    /// Writes a new type to `.notes-app/schemas/<id>.schema.json` and returns that path.
    /// An existing type is never replaced; `schema_file_save` changes one.
    pub fn define_type(&self, draft: &TypeDraft) -> Result<String> {
        self.writable()?;
        if !safe_type_id(&draft.id) {
            return Err(Error::InvalidQuery(TYPE_NAME_RULE.into()));
        }
        let selector = selector(&draft.matches)?;
        let mut keys = HashSet::new();
        if draft
            .fields
            .iter()
            .any(|field| field.key.trim().is_empty() || !keys.insert(field.key.to_lowercase()))
        {
            return Err(Error::InvalidQuery(
                "Every property of a type needs its own name.".into(),
            ));
        }
        let schema = NewSchema {
            id: &draft.id,
            kind: "object",
            required: draft
                .fields
                .iter()
                .filter(|field| field.required)
                .map(|field| field.key.as_str())
                .collect(),
            properties: InOrder(&draft.fields),
            notes: serde_json::json!({"match": [selector]}),
        };
        let mut bytes = serde_json::to_vec_pretty(&schema)
            .map_err(|error| Error::InvalidQuery(error.to_string()))?;
        bytes.push(b'\n');

        let _save = self.shared.save_lock.lock().unwrap();
        let taken = || Error::StalePlan(format!("a type named '{}' already exists", draft.id));
        if crate::metadata::SchemaRegistry::load(&self.shared.root)?.declares(&draft.id) {
            return Err(taken());
        }
        let directory =
            crate::catalog::ensure_vault_dir(&self.shared.root, Path::new(".notes-app/schemas"))?;
        let name = format!("{}.schema.json", draft.id);
        let path = directory.join(&name);
        if fs::symlink_metadata(&path).is_ok() {
            return Err(taken());
        }
        write_new_file(&path, &format!("the type '{}'", draft.id), &bytes)?;
        // The watcher ignores the app's own writes, so ask for the new type to be read.
        self.enqueue(Job::Reconcile);
        Ok(format!(".notes-app/schemas/{name}"))
    }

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

        self.write_relation_entries(&path, &file, entries, true)?;
        Ok(relation_in(name, &read_definition_file(&path)?))
    }
}

impl VaultSession {
    /// Replaces the definition file's entries, keeping its line endings and byte order mark,
    /// provided it is still what `file` read. With `refuse_new`, a write that adds a problem is
    /// refused. The caller holds the save lock.
    fn write_relation_entries(
        &self,
        path: &Path,
        file: &DefinitionFile,
        entries: serde_json::Map<String, Value>,
        refuse_new: bool,
    ) -> Result<()> {
        let mut text = serde_json::to_string_pretty(&with_sorted_keys(Value::Object(entries)))
            .map_err(|error| Error::InvalidQuery(error.to_string()))?;
        text.push('\n');
        let previous = file.bytes.as_deref().unwrap_or_default();
        // Keep the file's line endings.
        if previous.windows(2).any(|pair| pair == b"\r\n") {
            text = text.replace('\n', "\r\n");
        }
        if crate::source_offset::without_bom(previous).len() < previous.len() {
            text.insert(0, '\u{feff}');
        }
        let bytes = text.into_bytes();

        if refuse_new {
            let known = PredicateRegistry::from_bytes(previous).diagnostics;
            if let Some(problem) = PredicateRegistry::from_bytes(&bytes)
                .diagnostics
                .into_iter()
                // A field the app does not read may be the person's own: it warns, and saves.
                .find(|d| d.code != "predicate_unknown_field" && !known.contains(d))
            {
                return Err(Error::InvalidQuery(problem.message));
            }
        }

        match file.hash.as_deref() {
            None => {
                crate::catalog::ensure_vault_dir(&self.shared.root, Path::new(".notes-app"))?;
                write_new_file(path, "the relation definitions", &bytes)?;
            }
            Some(hash) => {
                if crate::note::write_atomic(path, &bytes, hash)
                    .map_err(|source| crate::note::write_error(path, source))?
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
        Ok(())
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
