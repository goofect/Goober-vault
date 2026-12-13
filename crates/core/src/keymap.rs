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
    parse_when_expression(when)?;
    Ok(Some(when.to_owned()))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WhenValueKind {
    Boolean,
    String,
}

#[derive(Clone, Copy)]
struct WhenExprInfo {
    kind: WhenValueKind,
    terms: usize,
    nodes: usize,
    depth: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum WhenToken {
    Identifier(String),
    String,
    Boolean,
    Equal,
    NotEqual,
    Not,
    And,
    Or,
    LeftParen,
    RightParen,
    End,
}

const MAX_WHEN_BYTES: usize = 4096;
const MAX_WHEN_NODES: usize = 128;
const MAX_WHEN_DEPTH: usize = 16;

fn parse_when_expression(source: &str) -> Result<WhenExprInfo, String> {
    if source.trim().is_empty() {
        return Err("A when condition cannot be empty.".into());
    }
    if source.len() > MAX_WHEN_BYTES {
        return Err("A when condition exceeds 4,096 bytes.".into());
    }
    let mut parser = WhenParser {
        tokens: lex_when(source)?,
        at: 0,
    };
    let expression = parser.parse_or(0)?;
    if parser.peek() != &WhenToken::End {
        return Err("Unexpected token after the when expression.".into());
    }
    if expression.kind != WhenValueKind::Boolean {
        return Err("A when expression must evaluate to a boolean.".into());
    }
    if expression.nodes > MAX_WHEN_NODES {
        return Err("A when expression exceeds 128 AST nodes.".into());
    }
    if expression.depth > MAX_WHEN_DEPTH {
        return Err("A when expression exceeds depth 16.".into());
    }
    Ok(expression)
}

fn lex_when(source: &str) -> Result<Vec<WhenToken>, String> {
    let characters = source.chars().collect::<Vec<_>>();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < characters.len() {
        let character = characters[at];
        if character.is_whitespace() {
            at += 1;
            continue;
        }
        let pair = characters.get(at..at + 2);
        let paired = match pair {
            Some(['=', '=']) => Some(WhenToken::Equal),
            Some(['!', '=']) => Some(WhenToken::NotEqual),
            Some(['&', '&']) => Some(WhenToken::And),
            Some(['|', '|']) => Some(WhenToken::Or),
            _ => None,
        };
        if let Some(token) = paired {
            tokens.push(token);
            at += 2;
            continue;
        }
        match character {
            '!' => tokens.push(WhenToken::Not),
            '(' => tokens.push(WhenToken::LeftParen),
            ')' => tokens.push(WhenToken::RightParen),
            '\'' | '"' => {
                let quote = character;
                at += 1;
                let mut closed = false;
                while at < characters.len() {
                    match characters[at] {
                        value if value == quote => {
                            closed = true;
                            break;
                        }
                        '\\' => {
                            at += 1;
                            match characters.get(at) {
                                Some(value) if *value == quote || *value == '\\' => {}
                                Some('n') | Some('r') | Some('t') => {}
                                Some(_) => {
                                    return Err("Unsupported escape in a when string.".into());
                                }
                                None => return Err("Unterminated escape in a when string.".into()),
                            }
                        }
                        _ => {}
                    }
                    at += 1;
                }
                if !closed {
                    return Err("Unterminated string in a when expression.".into());
                }
                tokens.push(WhenToken::String);
            }
            value if value.is_ascii_alphabetic() || value == '_' => {
                let start = at;
                at += 1;
                while at < characters.len()
                    && (characters[at].is_ascii_alphanumeric() || characters[at] == '_')
                {
                    at += 1;
                }
                let identifier = characters[start..at].iter().collect::<String>();
                match identifier.as_str() {
                    "true" | "false" => tokens.push(WhenToken::Boolean),
                    "panel" | "editor_mode" | "schema" => {
                        tokens.push(WhenToken::Identifier(identifier));
                    }
                    "has_active_note" | "is_dirty" | "has_selection" => {
                        tokens.push(WhenToken::Identifier(identifier));
                    }
                    _ => return Err(format!("Unsupported keymap variable '{identifier}'.")),
                }
                continue;
            }
            _ => {
                return Err(format!(
                    "Unsupported character '{character}' in a when expression."
                ));
            }
        }
        at += 1;
    }
    tokens.push(WhenToken::End);
    Ok(tokens)
}

struct WhenParser {
    tokens: Vec<WhenToken>,
    at: usize,
}

impl WhenParser {
    fn peek(&self) -> &WhenToken {
        self.tokens.get(self.at).unwrap_or(&WhenToken::End)
    }

    fn take(&mut self) -> WhenToken {
        let token = self.peek().clone();
        if token != WhenToken::End {
            self.at += 1;
        }
        token
    }

    fn parse_or(&mut self, depth: usize) -> Result<WhenExprInfo, String> {
        let mut left = self.parse_and(depth)?;
        while self.peek() == &WhenToken::Or {
            self.take();
            let right = self.parse_and(depth)?;
            ensure_boolean(left)?;
            ensure_boolean(right)?;
            left = WhenExprInfo {
                kind: WhenValueKind::Boolean,
                terms: left.terms + right.terms,
                nodes: left.nodes + right.nodes + 1,
                depth: left.depth.max(right.depth) + 1,
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self, depth: usize) -> Result<WhenExprInfo, String> {
        let mut left = self.parse_unary(depth)?;
        while self.peek() == &WhenToken::And {
            self.take();
            let right = self.parse_unary(depth)?;
            ensure_boolean(left)?;
            ensure_boolean(right)?;
            left = WhenExprInfo {
                kind: WhenValueKind::Boolean,
                terms: left.terms + right.terms,
                nodes: left.nodes + right.nodes + 1,
                depth: left.depth.max(right.depth) + 1,
            };
        }
        Ok(left)
    }

    fn parse_unary(&mut self, depth: usize) -> Result<WhenExprInfo, String> {
        if depth > MAX_WHEN_DEPTH {
            return Err("A when expression exceeds depth 16.".into());
        }
        if self.peek() == &WhenToken::Not {
            self.take();
            let value = self.parse_unary(depth + 1)?;
            ensure_boolean(value)?;
            return Ok(WhenExprInfo {
                nodes: value.nodes + 1,
                depth: value.depth + 1,
                ..value
            });
        }
        if self.peek() == &WhenToken::LeftParen {
            self.take();
            let value = self.parse_or(depth + 1)?;
            if self.take() != WhenToken::RightParen {
                return Err("A when expression is missing a closing parenthesis.".into());
            }
            return Ok(value);
        }
        self.parse_comparison()
    }

    fn parse_comparison(&mut self) -> Result<WhenExprInfo, String> {
        let left = self.parse_value()?;
        if matches!(self.peek(), WhenToken::Equal | WhenToken::NotEqual) {
            self.take();
            let right = self.parse_value()?;
            if left.kind != right.kind {
                return Err("A when comparison must compare values of the same type.".into());
            }
            return Ok(WhenExprInfo {
                kind: WhenValueKind::Boolean,
                terms: 1,
                nodes: left.nodes + right.nodes + 1,
                depth: left.depth.max(right.depth) + 1,
            });
        }
        Ok(left)
    }

    fn parse_value(&mut self) -> Result<WhenExprInfo, String> {
        let kind = match self.take() {
            WhenToken::String => WhenValueKind::String,
            WhenToken::Boolean => WhenValueKind::Boolean,
            WhenToken::Identifier(name)
                if matches!(name.as_str(), "panel" | "editor_mode" | "schema") =>
            {
                WhenValueKind::String
            }
            WhenToken::Identifier(_) => WhenValueKind::Boolean,
            _ => return Err("Expected a keymap variable or literal.".into()),
        };
        Ok(WhenExprInfo {
            kind,
            terms: usize::from(kind == WhenValueKind::Boolean),
            nodes: 1,
            depth: 1,
        })
    }
}

fn ensure_boolean(expression: WhenExprInfo) -> Result<(), String> {
    if expression.kind == WhenValueKind::Boolean {
        Ok(())
    } else {
        Err("A when boolean operator needs a boolean expression.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bindings_in_source_order_and_keeps_when_contexts() {
        let keymap = KeymapFile::parse(
            br#"[{"key":"Mod-p","command":"command-a"},{"key":"Mod-Enter","command":"command-b","when":"panel == 'editor'"}]"#,
        );

        assert_eq!(keymap.diagnostics, []);
        assert_eq!(
            keymap.bindings,
            vec![
                KeymapBinding {
                    chord: "mod+p".into(),
                    command: Some("command-a".into()),
                    when: None,
                },
                KeymapBinding {
                    chord: "mod+enter".into(),
                    command: Some("command-b".into()),
                    when: Some("panel == 'editor'".into()),
                },
            ]
        );
    }

    #[test]
    fn null_and_minus_commands_are_unbindings_that_never_conflict() {
        let keymap = KeymapFile::parse(
            br#"[{"key":"Mod-p","command":null},{"key":"Mod-p","command":"-command-a"},{"key":"Mod-p","command":"command-b"},{"key":"Mod-b","command":"-"},{"key":"Mod-c"}]"#,
        );

        assert_eq!(
            keymap
                .bindings
                .iter()
                .map(|binding| binding.command.as_deref())
                .collect::<Vec<_>>(),
            [None, Some("-command-a"), Some("command-b")]
        );
        assert_eq!(
            keymap
                .diagnostics
                .iter()
                .map(|diagnostic| (diagnostic.path.as_str(), diagnostic.code.as_str()))
                .collect::<Vec<_>>(),
            [
                ("/3", "keymap_binding_invalid"),
                ("/4", "keymap_binding_invalid")
            ]
        );
    }

    #[test]
    fn normalizes_modifier_order_and_reports_same_context_chord_conflicts() {
        let keymap = KeymapFile::parse(
            br#"[{"key":"Mod-Shift-p","command":"command-a"},{"key":"Shift-Mod-P","command":"command-b"},{"key":"Mod-p","command":"command-c","when":"has_active_note"}]"#,
        );

        assert_eq!(keymap.bindings.len(), 3);
        assert_eq!(keymap.bindings[0].chord, "mod+shift+p");
        assert_eq!(keymap.bindings[1].chord, "mod+shift+p");
        assert_eq!(keymap.bindings[2].when.as_deref(), Some("has_active_note"));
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
    fn parses_expression_conditions_without_changing_the_authored_text() {
        let keymap = KeymapFile::parse(
            br#"[{"key":"Mod-b","command":"command-a","when":"panel == 'Item' && editor_mode == 'live_preview'"},{"key":"f","command":"command-b","when":"schema != 'unknown'"}]"#,
        );

        assert!(keymap.diagnostics.is_empty());
        assert_eq!(keymap.bindings[0].chord, "mod+b");
        assert_eq!(
            keymap.bindings[0].when.as_deref(),
            Some("panel == 'Item' && editor_mode == 'live_preview'")
        );
        assert_eq!(
            keymap.bindings[1].when.as_deref(),
            Some("schema != 'unknown'")
        );
    }

    #[test]
    fn accepts_boolean_focus_variables_and_rejects_the_old_context_tokens() {
        let keymap = KeymapFile::parse(
            br#"[{"key":"Mod-a","command":"command-a"},{"key":"Mod-b","command":"command-b","when":"!is_dirty"},{"key":"Mod-c","command":"command-c","when":"editor"}]"#,
        );

        assert_eq!(keymap.diagnostics.len(), 1);
        assert_eq!(keymap.bindings[0].when, None);
        assert_eq!(keymap.bindings[1].when.as_deref(), Some("!is_dirty"));
        assert_eq!(keymap.diagnostics[0].code, "keymap_when_invalid");
    }

    #[test]
    fn rejects_unknown_variables_and_keeps_later_entries() {
        let keymap = KeymapFile::parse(
            br#"[{"key":"Mod-b","command":"command-a","when":"panel == 'editor' && modal"},{"key":"f","command":"command-b"}]"#,
        );

        assert_eq!(keymap.bindings.len(), 1);
        assert_eq!(keymap.bindings[0].command.as_deref(), Some("command-b"));
        assert_eq!(keymap.diagnostics[0].code, "keymap_when_invalid");
    }

    #[test]
    fn keymap_specificity_counts_atomic_terms_and_enforces_expression_limits() {
        assert_eq!(
            parse_when_expression("!(panel == 'editor') || has_selection && !is_dirty")
                .unwrap()
                .terms,
            3
        );
        assert!(parse_when_expression("panel == true").is_err());
        assert!(parse_when_expression("panel == 'editor' &&").is_err());
        assert!(parse_when_expression(&" ".repeat(MAX_WHEN_BYTES + 1)).is_err());
        assert!(parse_when_expression(&format!("{}true", "!".repeat(17))).is_err());
        assert!(parse_when_expression(&["has_active_note"; 17].join(" && ")).is_err());
    }

    #[test]
    fn invalid_bindings_are_diagnostics_without_dropping_valid_neighbors() {
        let keymap = KeymapFile::parse(
            br#"[{"key":"Mod-","command":"command-a"},{"key":"Alt-x","command":"","when":true},{"key":"F2","command":"command-c"}]"#,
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
        let keymap = KeymapFile::parse(br#"["#);

        assert!(keymap.bindings.is_empty());
        assert_eq!(keymap.diagnostics.len(), 1);
        assert_eq!(keymap.diagnostics[0].code, "keymap_file_invalid");
    }

    #[test]
    fn missing_keymap_file_is_an_empty_overlay_and_a_regular_file_loads() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(KeymapFile::load(root.path()), KeymapFile::default());

        let app_data = root.path().join(".notes-app");
        std::fs::create_dir(&app_data).unwrap();
        std::fs::write(
            app_data.join("keymap.json"),
            r#"[{"key":"Mod-p","command":"command-a"}]"#,
        )
        .unwrap();
        let loaded = KeymapFile::load(root.path());
        assert_eq!(loaded.bindings.len(), 1);
        assert_eq!(loaded.bindings[0].command.as_deref(), Some("command-a"));
        assert!(loaded.diagnostics.is_empty());
    }

    #[test]
    fn rejects_a_non_directory_app_data_path_and_a_non_file_keymap_path() {
        let bad_app_root = tempfile::tempdir().unwrap();
        std::fs::write(bad_app_root.path().join(".notes-app"), "not a directory").unwrap();
        let bad_app = KeymapFile::load(bad_app_root.path());
        assert_eq!(bad_app.diagnostics[0].code, "keymap_directory_unsafe");

        let bad_file_root = tempfile::tempdir().unwrap();
        let app_data = bad_file_root.path().join(".notes-app");
        std::fs::create_dir(&app_data).unwrap();
        std::fs::create_dir(app_data.join("keymap.json")).unwrap();
        let bad_file = KeymapFile::load(bad_file_root.path());
        assert_eq!(bad_file.diagnostics[0].code, "keymap_file_unsafe");
    }
}
