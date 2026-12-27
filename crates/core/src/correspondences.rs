//! How concepts correspond to terms elsewhere (REQ-ONT-43): SSSOM TSV files in
//! `.notes-app/mappings/`. The files are read as written and never rewritten.
//!
//! Nothing here names a relation. Each row's `predicate_id` is whatever its author wrote. A
//! file with any problem is skipped whole and reported.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use yaml_rust2::{Yaml, YamlLoader};

use crate::concepts::{ConceptDecl, ConceptRegistry, entity_id};

pub const MAPPINGS_DIR: &str = ".notes-app/mappings";
const SUFFIX: &str = ".sssom.tsv";
pub const MAX_MAPPING_SET_BYTES: u64 = 16 * 1024 * 1024;
/// Most rows all the files may hold together.
pub const MAX_CORRESPONDENCES: usize = 200_000;
/// The column SSSOM requires of every row, beside the three terms.
const REQUIRED: [&str; 4] = [
    "subject_id",
    "predicate_id",
    "object_id",
    "mapping_justification",
];

/// One row of a mapping file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Correspondence {
    pub subject: String,
    pub predicate: String,
    pub object: String,
    pub justification: String,
    /// `predicate_modifier` is `Not`: the row says this does not hold.
    pub negated: bool,
    pub subject_label: String,
    pub object_label: String,
    pub comment: String,
    /// The file's `curie_map`.
    pub prefixes: Arc<BTreeMap<String, String>>,
    /// Vault-relative path of the file that holds the row.
    pub path: String,
}

/// Something wrong with a mapping file or a row. Never stops anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorrespondenceProblem {
    pub code: &'static str,
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Default)]
pub struct Correspondences {
    pub rows: Vec<Correspondence>,
    pub problems: Vec<CorrespondenceProblem>,
}

impl Correspondences {
    pub fn load(root: &Path) -> Self {
        let mut out = Self::default();
        let folder = root.join(MAPPINGS_DIR);
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return out,
            Err(error) => {
                out.invalid(MAPPINGS_DIR, format!("it cannot be listed ({error})"));
                return out;
            }
        };
        let mut names = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.ends_with(SUFFIX))
            .collect::<Vec<_>>();
        names.sort();
        for name in names {
            let shown = format!("{MAPPINGS_DIR}/{name}");
            let path = folder.join(&name);
            let read = match fs::metadata(&path) {
                Ok(meta) if meta.len() > MAX_MAPPING_SET_BYTES => {
                    Err(format!("it is larger than {MAX_MAPPING_SET_BYTES} bytes"))
                }
                Ok(_) => fs::read(&path).map_err(|error| format!("it cannot be read ({error})")),
                Err(error) => Err(format!("it cannot be read ({error})")),
            };
            match read.and_then(|bytes| parse(&shown, &bytes)) {
                Ok(rows) if out.rows.len() + rows.len() > MAX_CORRESPONDENCES => out.invalid(
                    &shown,
                    format!("it would take the rows past {MAX_CORRESPONDENCES}"),
                ),
                Ok(rows) => out.rows.extend(rows),
                Err(reason) => out.invalid(&shown, reason),
            }
        }
        out
    }

    fn invalid(&mut self, path: &str, reason: String) {
        self.problems.push(CorrespondenceProblem {
            code: "concept_mapping_invalid",
            path: path.to_string(),
            message: format!("{path} was skipped: {reason}."),
        });
    }

    /// The files' problems, and the rows that name a concept the vault's own scheme does not
    /// have, or one that is no longer active. Ontologies change; a row does not follow by
    /// itself.
    pub fn problems_with(&self, registry: &ConceptRegistry) -> Vec<CorrespondenceProblem> {
        let concepts = by_entity(registry);
        let mut out = self.problems.clone();
        for row in &self.rows {
            for term in [&row.subject, &row.object] {
                let Some((scheme, id)) = term.split_once(':') else {
                    continue;
                };
                match concepts.get(&entity_id(scheme, id)) {
                    Some(concept) if concept.status != "active" => {
                        let now = concept
                            .redirects
                            .iter()
                            .map(|r| format!("{scheme}:{}", r.to))
                            .collect::<Vec<_>>();
                        let instead = if now.is_empty() {
                            String::new()
                        } else {
                            format!(" See {}.", now.join(", "))
                        };
                        out.push(CorrespondenceProblem {
                            code: "concept_mapping_stale",
                            path: row.path.clone(),
                            message: format!(
                                "A mapping names '{term}', which is {}.{instead}",
                                concept.status
                            ),
                        });
                    }
                    Some(_) => {}
                    None if !row.prefixes.contains_key(scheme)
                        && registry
                            .concepts
                            .iter()
                            .any(|c| c.scheme_id == scheme && !c.from_pack) =>
                    {
                        out.push(CorrespondenceProblem {
                            code: "concept_mapping_unknown",
                            path: row.path.clone(),
                            message: format!(
                                "A mapping names '{term}', which scheme '{scheme}' does not have."
                            ),
                        });
                    }
                    None => {}
                }
            }
        }
        out.sort_by(|a, b| (&a.path, a.code, &a.message).cmp(&(&b.path, b.code, &b.message)));
        out.dedup();
        out
    }
}

pub(crate) fn by_entity(registry: &ConceptRegistry) -> BTreeMap<String, &ConceptDecl> {
    registry
        .concepts
        .iter()
        .map(|concept| (concept.entity_id(), concept))
        .collect()
}

/// A TSV field, without the quotes a writer put round it.
fn field(text: &str) -> String {
    text.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .map_or_else(|| text.to_string(), |inner| inner.replace("\"\"", "\""))
}

fn curie_map(header: &str) -> Result<BTreeMap<String, String>, String> {
    let documents = YamlLoader::load_from_str(header)
        .map_err(|error| format!("its header is not YAML ({error})"))?;
    let mut out = BTreeMap::new();
    let Some(map) = documents.first().map(|doc| &doc["curie_map"]) else {
        return Ok(out);
    };
    match map {
        Yaml::BadValue | Yaml::Null => {}
        Yaml::Hash(entries) => {
            for (prefix, iri) in entries {
                let (Some(prefix), Some(iri)) = (prefix.as_str(), iri.as_str()) else {
                    return Err("its curie_map must map text to text".into());
                };
                out.insert(prefix.to_string(), iri.to_string());
            }
        }
        _ => return Err("its curie_map must be a map".into()),
    }
    Ok(out)
}

fn parse(path: &str, bytes: &[u8]) -> Result<Vec<Correspondence>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "it is not valid UTF-8".to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut header = String::new();
    let mut columns = None::<Vec<String>>;
    let mut prefixes = Arc::new(BTreeMap::new());
    let mut rows = Vec::new();
    for (number, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let Some(names) = &columns else {
            if let Some(yaml) = line.strip_prefix('#') {
                header.push_str(yaml);
                header.push('\n');
                continue;
            }
            let names = line.split('\t').map(field).collect::<Vec<_>>();
            if let Some(missing) = REQUIRED
                .iter()
                .find(|name| !names.iter().any(|n| n == *name))
            {
                return Err(format!("it has no '{missing}' column"));
            }
            prefixes = Arc::new(curie_map(&header)?);
            columns = Some(names);
            continue;
        };
        let values = line.split('\t').map(field).collect::<Vec<_>>();
        if values.len() > names.len() {
            return Err(format!("line {} has more fields than columns", number + 1));
        }
        let get = |name: &str| {
            names
                .iter()
                .position(|n| n == name)
                .and_then(|at| values.get(at))
                .map_or("", |value| value.trim())
                .to_string()
        };
        if let Some(missing) = REQUIRED.iter().find(|name| get(name).is_empty()) {
            return Err(format!("line {} has no {missing}", number + 1));
        }
        let negated = match get("predicate_modifier").as_str() {
            "" => false,
            "Not" => true,
            other => {
                return Err(format!(
                    "line {} has an unknown predicate_modifier '{other}'",
                    number + 1
                ));
            }
        };
        rows.push(Correspondence {
            subject: get("subject_id"),
            predicate: get("predicate_id"),
            object: get("object_id"),
            justification: get("mapping_justification"),
            negated,
            subject_label: get("subject_label"),
            object_label: get("object_label"),
            comment: get("comment"),
            prefixes: prefixes.clone(),
            path: path.to_string(),
        });
        if rows.len() > MAX_CORRESPONDENCES {
            return Err(format!("it has more than {MAX_CORRESPONDENCES} rows"));
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests;
