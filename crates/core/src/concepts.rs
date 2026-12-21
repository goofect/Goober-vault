//! Declared schemes and reference concepts (roadmap sections 5 and 6, O1).
//!
//! `.notes-app/schemes/<scheme-id>.json` declares a scheme. `.notes-app/concepts/<scheme-id>.ndjson`
//! declares reference concepts that are not files: one JSON object per line. Both are optional.
//! The formats are recorded in `docs/adr/A001-ontology-sources.md`. Nothing here names a scheme, a
//! concept or a label; with no files the registry is empty.
//!
//! A breach of a limit, an unreadable file or a malformed line yields a diagnostic, never a
//! partial result: a concepts file with any problem line is skipped as a whole.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::Value;

/// Largest accepted concepts file.
pub const MAX_CONCEPTS_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Most concepts one file may declare.
pub const MAX_CONCEPTS_PER_FILE: usize = 200_000;
/// Most labels one concept may declare.
pub const MAX_LABELS_PER_CONCEPT: usize = 64;
/// Largest accepted scheme file.
pub const MAX_SCHEME_FILE_BYTES: u64 = 1024 * 1024;

const LABEL_KINDS: [&str; 5] = ["pref", "alt", "notation", "symbol", "hidden"];
const REDIRECT_KINDS: [&str; 3] = ["merged_into", "split_into", "replaced_by"];
const STATUSES: [&str; 4] = ["active", "deprecated", "split", "merged"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemeDecl {
    pub id: String,
    pub title: String,
    pub base_uri: Option<String>,
    pub pack_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelDecl {
    pub label: String,
    pub lang: String,
    pub kind: String,
    pub scope_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedirectDecl {
    /// Another concept id in the same scheme.
    pub to: String,
    pub kind: String,
    pub effective_year: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConceptDecl {
    pub scheme_id: String,
    pub id: String,
    pub uri: Option<String>,
    pub status: String,
    pub labels: Vec<LabelDecl>,
    pub redirects: Vec<RedirectDecl>,
}

impl ConceptDecl {
    /// The index entity id: `concept:<scheme>:<id>`. Scheme ids never contain `:`, so the
    /// pair is unambiguous, and the prefix cannot collide with a note or block id.
    pub fn entity_id(&self) -> String {
        entity_id(&self.scheme_id, &self.id)
    }
}

pub fn entity_id(scheme_id: &str, concept_id: &str) -> String {
    format!("concept:{scheme_id}:{concept_id}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConceptDiagnostic {
    pub code: &'static str,
    /// Vault-relative path of the declaring file.
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Default)]
pub struct ConceptRegistry {
    pub schemes: BTreeMap<String, SchemeDecl>,
    pub concepts: Vec<ConceptDecl>,
    pub diagnostics: Vec<ConceptDiagnostic>,
    pub content_hash: String,
}

impl ConceptRegistry {
    pub fn load(root: &Path) -> Self {
        let mut registry = Self::default();
        let mut hasher = blake3::Hasher::new();
        for (dir, extension) in [("schemes", "json"), ("concepts", "ndjson")] {
            for (stem, path, relative) in declaration_files(root, dir, extension, &mut registry) {
                let limit = if dir == "schemes" {
                    MAX_SCHEME_FILE_BYTES
                } else {
                    MAX_CONCEPTS_FILE_BYTES
                };
                let bytes = match read_limited(&path, limit) {
                    Ok(bytes) => bytes,
                    Err(message) => {
                        registry.problem("declaration_unreadable", &relative, message);
                        continue;
                    }
                };
                hasher.update(relative.as_bytes());
                hasher.update(&[0]);
                hasher.update(&bytes);
                hasher.update(&[0]);
                if !valid_scheme_id(&stem) {
                    registry.problem(
                        "scheme_id_invalid",
                        &relative,
                        format!(
                            "'{stem}' cannot be a scheme id: it must be non-empty and contain no ':'."
                        ),
                    );
                    continue;
                }
                if dir == "schemes" {
                    registry.read_scheme(&stem, &relative, &bytes);
                } else {
                    registry.read_concepts(&stem, &relative, &bytes);
                }
            }
        }
        registry.content_hash = hasher.finalize().to_hex().to_string();
        registry.drop_unusable_redirects();
        registry
    }

    /// Removes redirects to a concept the scheme does not declare, and redirects that
    /// would close a cycle (in declaration order), each with a diagnostic.
    fn drop_unusable_redirects(&mut self) {
        let known: std::collections::BTreeSet<(String, String)> = self
            .concepts
            .iter()
            .map(|c| (c.scheme_id.clone(), c.id.clone()))
            .collect();
        let mut edges: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        let mut problems = Vec::new();
        for concept in &mut self.concepts {
            let scheme = concept.scheme_id.clone();
            let from = concept.id.clone();
            let path = format!(".notes-app/concepts/{scheme}.ndjson");
            concept.redirects.retain(|redirect| {
                if !known.contains(&(scheme.clone(), redirect.to.clone())) {
                    problems.push((
                        path.clone(),
                        format!(
                            "Concept '{from}' redirects to '{}', which {scheme}.ndjson does not declare; the redirect was ignored.",
                            redirect.to
                        ),
                    ));
                    return false;
                }
                // Reachability from the target back to this concept means a cycle.
                let mut stack = vec![redirect.to.clone()];
                let mut seen = std::collections::BTreeSet::new();
                while let Some(next) = stack.pop() {
                    if next == from {
                        problems.push((
                            path.clone(),
                            format!(
                                "Concept '{from}' redirect to '{}' would close a cycle; the redirect was ignored.",
                                redirect.to
                            ),
                        ));
                        return false;
                    }
                    if seen.insert(next.clone()) {
                        stack.extend(
                            edges
                                .get(&(scheme.clone(), next))
                                .into_iter()
                                .flatten()
                                .cloned(),
                        );
                    }
                }
                edges
                    .entry((scheme.clone(), from.clone()))
                    .or_default()
                    .push(redirect.to.clone());
                true
            });
        }
        for (path, message) in problems {
            self.problem("redirect_unusable", &path, message);
        }
    }

    fn problem(&mut self, code: &'static str, path: &str, message: String) {
        self.diagnostics.push(ConceptDiagnostic {
            code,
            path: path.to_string(),
            message,
        });
    }

    fn read_scheme(&mut self, id: &str, path: &str, bytes: &[u8]) {
        let value = match serde_json::from_slice::<Value>(bytes) {
            Ok(Value::Object(map)) => map,
            Ok(_) => {
                self.problem(
                    "scheme_invalid_shape",
                    path,
                    format!("{path} must contain a JSON object."),
                );
                return;
            }
            Err(error) => {
                self.problem(
                    "scheme_invalid_json",
                    path,
                    format!("Could not parse {path}: {error}"),
                );
                return;
            }
        };
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
        let Some(title) = text("title").filter(|title| !title.trim().is_empty()) else {
            self.problem(
                "scheme_missing_title",
                path,
                format!("{path} needs a non-empty string \"title\"."),
            );
            return;
        };
        self.schemes.insert(
            id.to_string(),
            SchemeDecl {
                id: id.to_string(),
                title,
                base_uri: text("base_uri"),
                pack_id: text("pack_id"),
            },
        );
    }

    fn read_concepts(&mut self, scheme_id: &str, path: &str, bytes: &[u8]) {
        let Ok(text) = std::str::from_utf8(bytes) else {
            self.problem(
                "concepts_not_utf8",
                path,
                format!("{path} is not valid UTF-8 and was skipped."),
            );
            return;
        };
        let mut concepts = Vec::<ConceptDecl>::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut problems = Vec::<String>::new();
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            if concepts.len() >= MAX_CONCEPTS_PER_FILE {
                problems.push(format!(
                    "more than {MAX_CONCEPTS_PER_FILE} concepts; the file was skipped"
                ));
                break;
            }
            match parse_concept(scheme_id, line) {
                Ok(concept) => {
                    if seen.insert(concept.id.clone()) {
                        concepts.push(concept);
                    } else {
                        problems.push(format!(
                            "line {}: concept id '{}' is declared twice",
                            index + 1,
                            concept.id
                        ));
                    }
                }
                Err(message) => problems.push(format!("line {}: {message}", index + 1)),
            }
        }
        if !problems.is_empty() {
            let shown = problems
                .iter()
                .take(5)
                .cloned()
                .collect::<Vec<_>>()
                .join("; ");
            self.problem(
                "concepts_invalid",
                path,
                format!("{path} was skipped: {} problem(s): {shown}", problems.len()),
            );
            return;
        }
        self.concepts.extend(concepts);
    }
}

fn parse_concept(scheme_id: &str, line: &str) -> Result<ConceptDecl, String> {
    let value: Value = serde_json::from_str(line).map_err(|error| error.to_string())?;
    let object = value.as_object().ok_or("not a JSON object")?;
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or("needs a non-empty string \"id\"")?
        .to_string();
    let status = match object.get("status") {
        None => "active".to_string(),
        Some(Value::String(status)) if STATUSES.contains(&status.as_str()) => status.clone(),
        Some(_) => return Err(format!("\"status\" must be one of {}", STATUSES.join(", "))),
    };
    let mut labels = Vec::new();
    for label in array(object.get("labels"))? {
        let label = label.as_object().ok_or("a label must be an object")?;
        let text = label
            .get("label")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .ok_or("a label needs a non-empty string \"label\"")?;
        let kind = match label.get("kind") {
            None => "pref",
            Some(Value::String(kind)) if LABEL_KINDS.contains(&kind.as_str()) => kind,
            Some(_) => {
                return Err(format!(
                    "a label \"kind\" must be one of {}",
                    LABEL_KINDS.join(", ")
                ));
            }
        };
        labels.push(LabelDecl {
            label: text.to_string(),
            lang: label
                .get("lang")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            kind: kind.to_string(),
            scope_note: label
                .get("scope_note")
                .and_then(Value::as_str)
                .map(str::to_string),
        });
    }
    if labels.len() > MAX_LABELS_PER_CONCEPT {
        return Err(format!(
            "'{id}' has more than {MAX_LABELS_PER_CONCEPT} labels"
        ));
    }
    let mut redirects = Vec::new();
    for redirect in array(object.get("redirects"))? {
        let redirect = redirect.as_object().ok_or("a redirect must be an object")?;
        let to = redirect
            .get("to")
            .and_then(Value::as_str)
            .filter(|to| !to.is_empty())
            .ok_or("a redirect needs a string \"to\"")?;
        let kind = redirect
            .get("kind")
            .and_then(Value::as_str)
            .filter(|kind| REDIRECT_KINDS.contains(kind))
            .ok_or_else(|| {
                format!(
                    "a redirect \"kind\" must be one of {}",
                    REDIRECT_KINDS.join(", ")
                )
            })?;
        redirects.push(RedirectDecl {
            to: to.to_string(),
            kind: kind.to_string(),
            effective_year: redirect.get("effective_year").and_then(Value::as_i64),
        });
    }
    Ok(ConceptDecl {
        scheme_id: scheme_id.to_string(),
        id,
        uri: object
            .get("uri")
            .and_then(Value::as_str)
            .map(str::to_string),
        status,
        labels,
        redirects,
    })
}

fn array(value: Option<&Value>) -> Result<&[Value], &'static str> {
    match value {
        None => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => Err("\"labels\" and \"redirects\" must be arrays"),
    }
}

fn valid_scheme_id(id: &str) -> bool {
    !id.trim().is_empty() && !id.contains(':')
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let length = fs::metadata(path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?
        .len();
    if length > limit {
        return Err(format!(
            "{} is {length} bytes; the limit is {limit}. It was skipped.",
            path.display()
        ));
    }
    fs::read(path).map_err(|error| format!("Could not read {}: {error}", path.display()))
}

/// `(stem, absolute path, vault-relative path)` of each regular file in
/// `.notes-app/<dir>/` with the extension, in name order. A missing folder is empty.
fn declaration_files(
    root: &Path,
    dir: &str,
    extension: &str,
    registry: &mut ConceptRegistry,
) -> Vec<(String, std::path::PathBuf, String)> {
    let folder = root.join(".notes-app").join(dir);
    let entries = match fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            registry.problem(
                "declaration_folder_unreadable",
                &format!(".notes-app/{dir}"),
                format!("Could not list .notes-app/{dir}: {error}"),
            );
            return Vec::new();
        }
    };
    let mut files = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| {
            let path = entry.path();
            (path.extension().and_then(|e| e.to_str()) == Some(extension)).then(|| {
                let stem = path.file_stem()?.to_str()?.to_string();
                let relative = format!(".notes-app/{dir}/{}", path.file_name()?.to_str()?);
                Some((stem, path, relative))
            })?
        })
        .collect::<Vec<_>>();
    files.sort();
    files
}

#[cfg(test)]
mod tests;
