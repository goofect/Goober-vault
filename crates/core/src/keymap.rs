//! Parsing and validating the declared `.notes-app/keymap.json` overlay.
//!
//! The bindings preserve source order so a later binding can override an earlier one
//! after the UI combines this file with the in-code fallback keymap.

use std::collections::HashSet;

use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use ts_rs::TS;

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
    pub command: String,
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
struct OrderedBindings(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for OrderedBindings {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_map(OrderedBindingsVisitor)
    }
}

struct OrderedBindingsVisitor;

impl<'de> Visitor<'de> for OrderedBindingsVisitor {
    type Value = OrderedBindings;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON object mapping key chords to command IDs")
    }

    fn visit_map<A>(self, mut object: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut bindings = Vec::new();
        while let Some(chord) = object.next_key::<String>()? {
            bindings.push((chord, object.next_value::<Value>()?));
        }
        Ok(OrderedBindings(bindings))
    }
}

impl KeymapFile {
    /// Parses an ordered keymap object. Invalid entries are diagnostics and do not
    /// prevent valid neighboring bindings from being returned.
    pub fn parse(bytes: &[u8]) -> Self {
        let parsed = match serde_json::from_slice::<OrderedBindings>(bytes) {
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
        for (source_chord, value) in parsed.0 {
            let path = format!("/{}", pointer_escape(&source_chord));
            let chord = match normalize_chord(&source_chord) {
                Ok(chord) => chord,
                Err(message) => {
                    result.diagnostics.push(KeymapDiagnostic {
                        path,
                        code: "keymap_chord_invalid".into(),
                        message,
                    });
                    continue;
                }
            };
            let (command, when) = match binding_value(value) {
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
            if !seen.insert((chord.clone(), when.clone())) {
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

fn binding_value(value: Value) -> Result<(String, Option<String>), String> {
    let (command, when) = match value {
        Value::String(command) => (command, None),
        Value::Object(object) => {
            let command = object
                .get("command")
                .and_then(Value::as_str)
                .ok_or_else(|| "A binding object needs a string command ID.".to_string())?;
            let when = match object.get("when") {
                None => None,
                Some(Value::String(when)) if !when.trim().is_empty() => Some(when.clone()),
                Some(_) => {
                    return Err("A binding when condition must be a non-empty string.".into());
                }
            };
            (command.to_string(), when)
        }
        _ => return Err("A binding must be a command ID or a binding object.".into()),
    };
    if command.trim().is_empty() {
        return Err("A binding command ID cannot be empty.".into());
    }
    Ok((command, when))
}

fn normalize_chord(chord: &str) -> Result<String, String> {
    let parts: Vec<_> = chord.split('+').map(str::trim).collect();
    let Some(key) = parts.last() else {
        return Err("A key chord cannot be empty.".into());
    };
    let key = key.to_ascii_lowercase();
    if key.is_empty() || matches!(key.as_str(), "mod" | "shift" | "alt") {
        return Err("A key chord needs a non-modifier key.".into());
    }

    let mut modifiers = HashSet::new();
    for modifier in &parts[..parts.len() - 1] {
        let modifier = modifier.to_ascii_lowercase();
        if !matches!(modifier.as_str(), "mod" | "shift" | "alt") {
            return Err(format!("Unsupported key chord modifier '{modifier}'."));
        }
        if !modifiers.insert(modifier.clone()) {
            return Err(format!("Key chord modifier '{modifier}' is repeated."));
        }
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

fn pointer_escape(value: &str) -> String {
    value.replace('~', "~0").replace('/', "~1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bindings_in_source_order_and_keeps_when_contexts() {
        let keymap = KeymapFile::parse(
            br#"{"mod+p":"command-a","mod+enter":{"command":"command-b","when":"editor"}}"#,
        );

        assert_eq!(keymap.diagnostics, []);
        assert_eq!(
            keymap.bindings,
            vec![
                KeymapBinding {
                    chord: "mod+p".into(),
                    command: "command-a".into(),
                    when: None,
                },
                KeymapBinding {
                    chord: "mod+enter".into(),
                    command: "command-b".into(),
                    when: Some("editor".into()),
                },
            ]
        );
    }

    #[test]
    fn normalizes_modifier_order_and_reports_same_context_chord_conflicts() {
        let keymap = KeymapFile::parse(
            br#"{"mod+shift+p":"command-a","SHIFT+MOD+P":"command-b","mod+p":{"command":"command-c","when":"editor"}}"#,
        );

        assert_eq!(keymap.bindings.len(), 3);
        assert_eq!(keymap.bindings[0].chord, "mod+shift+p");
        assert_eq!(keymap.bindings[1].chord, "mod+shift+p");
        assert_eq!(keymap.bindings[2].when.as_deref(), Some("editor"));
        assert_eq!(
            keymap
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code == "keymap_chord_conflict")
                .count(),
            1
        );
    }

    #[test]
    fn invalid_bindings_are_diagnostics_without_dropping_valid_neighbors() {
        let keymap = KeymapFile::parse(
            br#"{"mod+":"command-a","alt+x":{"command":"","when":true},"F2":"command-c"}"#,
        );

        assert_eq!(keymap.bindings.len(), 1);
        assert_eq!(keymap.bindings[0].chord, "f2");
        assert!(
            keymap
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "keymap_chord_invalid")
        );
        assert!(
            keymap
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "keymap_binding_invalid")
        );
    }

    #[test]
    fn malformed_keymap_json_produces_a_non_blocking_diagnostic() {
        let keymap = KeymapFile::parse(br#"["mod+p","command-a"]"#);

        assert!(keymap.bindings.is_empty());
        assert_eq!(keymap.diagnostics.len(), 1);
        assert_eq!(keymap.diagnostics[0].code, "keymap_file_invalid");
    }
}
