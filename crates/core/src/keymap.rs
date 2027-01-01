//! Parsing and validating the declared `.notes-app/keymap.json` overlay.
//!
//! The bindings preserve source order so a later binding can override an earlier one
//! after the UI combines this file with the in-code fallback keymap.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde::de::{SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::source_offset::without_bom;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
pub struct KeymapFile {
    pub bindings: Vec<KeymapBinding>,
    pub diagnostics: Vec<KeymapDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct KeymapBinding {
    /// The canonical chord used for matching, with modifiers in stable order.
    pub chord: String,
    /// The command ID is opaque to core; the UI resolves it against its registry.
    /// `null` unbinds every built-in default on the chord, `-<id>` only that command's.
    pub command: Option<String>,
    /// Retained for the UI to evaluate against focus and panel context.
    pub when: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct KeymapDiagnostic {
    pub path: String,
    pub code: String,
    pub message: String,
}

#[derive(Debug)]
struct OrderedBindings(Vec<Value>);

impl<'de> Deserialize<'de> for OrderedBindings {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_seq(OrderedBindingsVisitor)
    }
}

struct OrderedBindingsVisitor;

impl<'de> Visitor<'de> for OrderedBindingsVisitor {
    type Value = OrderedBindings;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON array of keymap bindings")
    }

    fn visit_seq<A>(self, mut array: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut bindings = Vec::new();
        while let Some(binding) = array.next_element::<Value>()? {
            bindings.push(binding);
        }
        Ok(OrderedBindings(bindings))
    }
}

impl KeymapFile {
    /// Reads the synced keymap overlay. A missing file means no overlay; unsafe or
    /// unreadable paths return diagnostics and never write into the vault.
    pub fn load(root: &Path) -> Self {
        let directory = root.join(".notes-app");
        match fs::symlink_metadata(&directory) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return file_diagnostic(
                    "keymap_directory_unsafe",
                    "The .notes-app path must be a real directory.",
                );
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Self::default();
            }
            Err(error) => {
                return file_diagnostic("keymap_directory_unreadable", &error.to_string());
            }
        }

        let path = directory.join("keymap.json");
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
                return file_diagnostic(
                    "keymap_file_unsafe",
                    "The keymap entry must be a regular file.",
                );
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Self::default();
            }
            Err(error) => return file_diagnostic("keymap_file_unreadable", &error.to_string()),
        }
        match fs::read(path) {
            Ok(bytes) => Self::parse(&bytes),
            Err(error) => file_diagnostic("keymap_file_unreadable", &error.to_string()),
        }
    }

    /// Parses an ordered keymap array. Invalid entries are diagnostics and do not
    /// prevent valid neighboring bindings from being returned.
    pub fn parse(bytes: &[u8]) -> Self {
        let parsed = match serde_json::from_slice::<OrderedBindings>(without_bom(bytes)) {
            Ok(parsed) => parsed,
            Err(error) => {
                return Self {
                    bindings: Vec::new(),
                    diagnostics: vec![KeymapDiagnostic {
                        path: ".notes-app/keymap.json".into(),
                        code: "keymap_file_invalid".into(),
                        message: format!("Keymap JSON is invalid: {error}"),
                    }],
                };
            }
        };

        let mut result = Self::default();
        let mut seen = HashSet::new();
        for (index, value) in parsed.0.into_iter().enumerate() {
            let path = format!("/{index}");
            let (source_key, command, source_when) = match binding_value(value) {
                Ok(value) => value,
                Err(message) => {
                    result.diagnostics.push(KeymapDiagnostic {
                        path,
                        code: "keymap_binding_invalid".into(),
                        message,
                    });
                    continue;
                }
            };
            let chord = match normalize_chord(&source_key) {
                Ok(chord) => chord,
                Err(message) => {
                    result.diagnostics.push(KeymapDiagnostic {
                        path: format!("{path}/key"),
                        code: "keymap_chord_invalid".into(),
                        message,
                    });
                    continue;
                }
            };
            let when = match normalize_when(source_when.as_deref()) {
                Ok(when) => when,
                Err(message) => {
                    result.diagnostics.push(KeymapDiagnostic {
                        path: format!("{path}/when"),
                        code: "keymap_when_invalid".into(),
                        message,
                    });
                    continue;
                }
            };
            let unbinds = command.as_deref().is_none_or(|id| id.starts_with('-'));
            if !unbinds && !seen.insert((chord.clone(), when.clone())) {
                result.diagnostics.push(KeymapDiagnostic {
                    path,
                    code: "keymap_chord_conflict".into(),
                    message: format!(
                        "A later binding for '{chord}' in this context replaces an earlier binding."
                    ),
                });
            }
            result.bindings.push(KeymapBinding {
                chord,
                command,
                when,
            });
        }
        result
    }
}

fn file_diagnostic(code: &str, message: &str) -> KeymapFile {
    KeymapFile {
        bindings: Vec::new(),
        diagnostics: vec![KeymapDiagnostic {
            path: ".notes-app/keymap.json".into(),
            code: code.into(),
            message: message.into(),
        }],
    }
}

type BindingValue = (String, Option<String>, Option<String>);

fn binding_value(value: Value) -> Result<BindingValue, String> {
    let Value::Object(object) = value else {
        return Err("A keymap array entry must be an object.".into());
    };
    let key = object
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| "A binding needs a string key chord.".to_string())?;
    let command = match object.get("command") {
        Some(Value::Null) => None,
        Some(Value::String(id)) if !matches!(id.trim(), "" | "-") => Some(id.clone()),
        _ => return Err("A binding needs a command ID, or null to unbind.".into()),
    };
    let when = match object.get("when") {
        None => None,
        Some(Value::String(when)) => Some(when.clone()),
        Some(_) => return Err("A binding when condition must be a string.".into()),
    };
    Ok((key.to_string(), command, when))
}

fn normalize_chord(chord: &str) -> Result<String, String> {
    let mut remaining = chord.trim();
    if remaining.is_empty() || remaining.contains('+') {
        return Err("Key chords use hyphens between modifiers and the key.".into());
    }

    let mut modifiers = HashSet::new();
    while let Some((prefix, suffix)) = remaining.split_once('-') {
        let modifier = prefix.trim().to_ascii_lowercase();
        if !matches!(modifier.as_str(), "mod" | "shift" | "alt") {
            break;
        }
        if !modifiers.insert(modifier.clone()) {
            return Err(format!("Key chord modifier '{modifier}' is repeated."));
        }
        remaining = suffix;
    }

    let key = remaining.trim().to_lowercase();
    if key.is_empty() || matches!(key.as_str(), "mod" | "shift" | "alt") {
        return Err("A key chord needs a non-modifier key.".into());
    }

    let mut normalized = Vec::new();
    for modifier in ["mod", "shift", "alt"] {
        if modifiers.contains(modifier) {
            normalized.push(modifier);
        }
    }
    normalized.push(key.as_str());
    Ok(normalized.join("+"))
}

fn normalize_when(when: Option<&str>) -> Result<Option<String>, String> {
    let Some(when) = when else {
        return Ok(None);
    };
    parse_when_clause(when)?;
    Ok(Some(when.to_owned()))
}

fn parse_when_clause(source: &str) -> Result<(), String> {
    if source.trim().is_empty() {
        return Err("A when clause cannot be empty.".into());
    }
    for atom in source.split("&&") {
        let atom = atom.trim();
        let atom = atom.strip_prefix('!').unwrap_or(atom);
        if atom.is_empty()
            || atom.starts_with('!')
            || atom.chars().any(|character| {
                character.is_whitespace() || matches!(character, '&' | '|' | '!' | '(' | ')')
            })
        {
            return Err("A when clause must contain &&-joined D120 atoms.".into());
        }
        if matches!(atom, "selection" | "dirty" | "clean") {
            continue;
        }
        if ["panel:", "schema:"].iter().any(|prefix| {
            atom.strip_prefix(prefix)
                .is_some_and(|value| !value.is_empty())
        }) {
            continue;
        }
        return Err(format!("Unknown when atom '{atom}'."));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
