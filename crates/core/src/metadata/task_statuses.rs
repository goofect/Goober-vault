//! Declared task statuses and the fallback map.

use super::*;

impl Default for TaskStatusMap {
    fn default() -> Self {
        Self {
            statuses: ['x', 'X']
                .into_iter()
                .map(|character| {
                    (
                        character,
                        TaskStatusDefinition {
                            character: character.to_string(),
                            label: "Complete".into(),
                            counts: TaskStatusCounts::Complete,
                        },
                    )
                })
                .collect(),
            diagnostics: Vec::new(),
            content_hash: blake3::hash(b"task-status-fallback-v1")
                .to_hex()
                .to_string(),
            declared: false,
        }
    }
}

impl TaskStatusMap {
    pub(crate) fn load(root: &Path) -> Self {
        let path = root.join(".notes-app/tasks.json");
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(error) => {
                let mut fallback = Self::default();
                fallback.diagnostics.push(format!(
                    "Could not read .notes-app/tasks.json; built-in task status defaults are in use: {error}"
                ));
                return fallback;
            }
        };
        let content_hash = blake3::hash(&bytes).to_hex().to_string();
        let value = match serde_json::from_slice::<Value>(without_bom(&bytes)) {
            Ok(value) => value,
            Err(error) => {
                return Self {
                    content_hash,
                    diagnostics: vec![format!(
                        "Could not parse .notes-app/tasks.json; built-in task status defaults are in use: {error}"
                    )],
                    ..Self::default()
                };
            }
        };
        let Some(entries) = value.as_array() else {
            return Self {
                content_hash,
                diagnostics: vec![
                    ".notes-app/tasks.json must contain a list of task status declarations; built-in defaults are in use.".into(),
                ],
                ..Self::default()
            };
        };

        let mut map = Self {
            statuses: BTreeMap::new(),
            diagnostics: Vec::new(),
            content_hash,
            declared: true,
        };
        for (index, entry) in entries.iter().enumerate() {
            let location = format!(".notes-app/tasks.json entry {}", index + 1);
            let Some(entry) = entry.as_object() else {
                map.diagnostics
                    .push(format!("{location} must be an object."));
                continue;
            };
            let Some(character) = entry.get("char").and_then(Value::as_str) else {
                map.diagnostics
                    .push(format!("{location} needs a one-character 'char'."));
                continue;
            };
            let mut chars = character.chars();
            let Some(code) = chars
                .next()
                // `- [ ]` is the usual open task, so a plain space is a valid status character.
                .filter(|code| *code == ' ' || (!code.is_whitespace() && !code.is_control()))
            else {
                map.diagnostics.push(format!(
                    "{location} needs a printable one-character 'char'."
                ));
                continue;
            };
            if chars.next().is_some() {
                map.diagnostics
                    .push(format!("{location} needs a one-character 'char'."));
                continue;
            }
            let Some(label) = entry.get("label").and_then(Value::as_str) else {
                map.diagnostics
                    .push(format!("{location} needs a string 'label'."));
                continue;
            };
            let Some(counts) = entry
                .get("counts")
                .and_then(Value::as_str)
                .and_then(|value| match value {
                    "open" => Some(TaskStatusCounts::Open),
                    "complete" => Some(TaskStatusCounts::Complete),
                    "excluded" => Some(TaskStatusCounts::Excluded),
                    _ => None,
                })
            else {
                map.diagnostics.push(format!(
                    "{location} 'counts' must be 'open', 'complete', or 'excluded'."
                ));
                continue;
            };
            if map
                .statuses
                .insert(
                    code,
                    TaskStatusDefinition {
                        character: character.into(),
                        label: label.to_string(),
                        counts,
                    },
                )
                .is_some()
            {
                map.diagnostics.push(format!(
                    "{location} repeats a task status character; the last declaration is used."
                ));
            }
        }
        map
    }

    pub(crate) fn content_hash(&self) -> &str {
        &self.content_hash
    }

    pub(crate) fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    pub(crate) fn definitions(&self) -> Vec<TaskStatusDefinition> {
        self.statuses.values().cloned().collect()
    }

    pub(crate) fn classify(&self, status: char) -> Option<&TaskStatusDefinition> {
        self.statuses.get(&status)
    }

    /// A status `tasks.json` does not declare: it counts as open and is reported (D53).
    /// The code fallback reports nothing, and a space is the plain open status, which
    /// the file cannot declare.
    pub(crate) fn is_undeclared(&self, status: char) -> bool {
        self.declared && status != ' ' && !self.statuses.contains_key(&status)
    }

    pub fn is_complete(&self, status: char) -> bool {
        self.classify(status)
            .is_some_and(|definition| definition.counts == TaskStatusCounts::Complete)
    }
    pub(crate) fn complete_character(&self) -> Option<char> {
        self.statuses
            .get(&'x')
            .filter(|definition| definition.counts == TaskStatusCounts::Complete)
            .map(|definition| definition.character.chars().next().unwrap_or('x'))
            .or_else(|| {
                self.statuses
                    .iter()
                    .find(|(_, definition)| definition.counts == TaskStatusCounts::Complete)
                    .map(|(_, definition)| definition.character.chars().next().unwrap_or('x'))
            })
    }
    pub fn counts(&self, status: char) -> bool {
        self.classify(status)
            .is_none_or(|definition| definition.counts != TaskStatusCounts::Excluded)
    }
}
