//! Read-only text packets compiled from `.notes-app/contexts/<id>.json`.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::index::IndexReader;
use crate::markdown::analyze;
use crate::query::QueryRow;
use crate::views::{IntrinsicFileField, SavedViewField, safe_view_id};
use crate::{Error, Result, Vault};

const BLOCK_KINDS: &[&str] = &[
    "paragraph",
    "heading",
    "list_item",
    "list",
    "task",
    "code",
    "quote",
    "callout",
    "table",
    "html",
    "rule",
    "math",
    "footnote",
];
const MAX_CONTEXT_SPEC_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ContextFormat {
    Json,
    Markdown,
}

/// Asks for one declared context slice, started at a note given by vault-relative path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ContextRequest {
    pub context_id: String,
    pub note_path: String,
}

/// The compiled packet: `text` is the exact output, already in the spec's `format`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ContextPacket {
    pub context_id: String,
    pub format: ContextFormat,
    pub text: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ContextSpec {
    id: String,
    name: String,
    hops: Vec<ContextHop>,
    include: ContextInclude,
    max_chars: usize,
    format: ContextFormat,
    /// The same lens a saved view takes. A context keeps stored edges only unless
    /// `include_inferred` is `true`.
    #[serde(default)]
    lens: Option<crate::views::ViewLens>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ContextHop {
    predicate: String,
    dir: ContextDirection,
    depth: u8,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ContextDirection {
    Incoming,
    Outgoing,
}

impl ContextDirection {
    fn as_str(self) -> &'static str {
        match self {
            Self::Incoming => "incoming",
            Self::Outgoing => "outgoing",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ContextInclude {
    fields: Vec<SavedViewField>,
    blocks: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct ContextNote {
    path: String,
    fields: Vec<ContextField>,
    blocks: Vec<ContextBlock>,
}

#[derive(Debug, Clone, Serialize)]
struct ContextField {
    field: SavedViewField,
    value: Value,
}

#[derive(Debug, Clone, Serialize)]
struct ContextBlock {
    kind: String,
    text: String,
}

#[derive(Debug, Clone, Copy, Serialize)]
struct OmittedCounts {
    notes: usize,
    blocks: usize,
}

#[derive(Serialize)]
struct JsonPacket<'a> {
    context_id: &'a str,
    name: &'a str,
    notes: &'a [ContextNote],
    #[serde(skip_serializing_if = "Option::is_none")]
    left_out: Option<OmittedCounts>,
}

/// Compiles a declared context using the published, read-only index connection.
pub fn compile(
    vault: &Vault,
    index: &IndexReader,
    request: &ContextRequest,
) -> Result<ContextPacket> {
    if !safe_view_id(&request.context_id) {
        return Err(invalid("context ID must be a simple file name"));
    }
    let spec = ContextSpec::load(vault.root(), &request.context_id)?;
    let predicates =
        crate::predicates::PredicateRegistry::load(vault.root()).map_err(|source| Error::Io {
            path: vault.root().join(".notes-app/predicates.json"),
            source,
        })?;
    spec.validate(&request.context_id, &predicates)?;

    let start = vault.lookup(&request.note_path)?;
    if start.kind != crate::EntryKind::Note {
        return Err(Error::NotANote(request.note_path.clone()));
    }
    let mut paths = vec![start.path.clone()];
    let mut frontier = vec![start.path.clone()];
    let mut seen = HashSet::from([start.path.clone()]);
    for hop in &spec.hops {
        let reached = index.context_reachable(
            vault,
            &hop.predicate,
            &frontier,
            hop.dir.as_str(),
            hop.depth,
            spec.lens.as_ref(),
        )?;
        frontier = reached.iter().map(|(_, path)| path.clone()).collect();
        for (_, path) in reached {
            if seen.insert(path.clone()) {
                paths.push(path);
            }
        }
    }

    let mut formula_ids = spec
        .include
        .fields
        .iter()
        .filter_map(|field| match field {
            SavedViewField::Property(key) => Some(key.clone()),
            SavedViewField::File { .. } => None,
        })
        .collect::<Vec<_>>();
    formula_ids.sort();
    formula_ids.dedup();
    let today = crate::index::local_today();
    let max_note_blocks = paths
        .iter()
        .try_fold(0usize, |max, path| -> Result<usize> {
            Ok(max.max(selected_block_count(
                vault,
                index,
                path,
                &spec.include.blocks,
            )?))
        })?;
    let reserved = OmittedCounts {
        notes: paths.len().saturating_sub(1),
        blocks: max_note_blocks,
    };
    let mut included = Vec::new();
    let mut cut = None;
    index.visit_context_rows(vault, &paths, &formula_ids, &today, |position, row| {
        debug_assert_eq!(position, included.len());
        let note = make_context_note(vault, index, &row, &spec.include)?;
        included.push(ContextNote {
            path: note.path,
            fields: note.fields,
            blocks: Vec::new(),
        });
        let header_chars = render(&spec, &included, Some(reserved))?.chars().count();
        if header_chars > spec.max_chars {
            included.pop();
            if position == 0 {
                return Err(Error::ContextLimitTooSmall {
                    needed: header_chars,
                });
            }
            cut = Some(OmittedCounts {
                notes: paths.len() - position,
                blocks: 0,
            });
            return Ok(false);
        }
        let note_block_count = note.blocks.len();
        for (included_note_blocks, block) in note.blocks.into_iter().enumerate() {
            included[position].blocks.push(block);
            if render(&spec, &included, Some(reserved))?.chars().count() > spec.max_chars {
                included[position].blocks.pop();
                cut = Some(OmittedCounts {
                    notes: paths.len() - position - 1,
                    blocks: note_block_count - included_note_blocks,
                });
                return Ok(false);
            }
        }
        Ok(true)
    })?;
    let text = if let Some(left_out) = cut {
        render_cut(&spec, &included, left_out)?
    } else {
        let text = render(&spec, &included, None)?;
        if text.chars().count() > spec.max_chars {
            return Err(invalid("context packet exceeded max_chars"));
        }
        text
    };

    Ok(ContextPacket {
        context_id: spec.id,
        format: spec.format,
        text,
    })
}

impl ContextSpec {
    fn load(root: &Path, id: &str) -> Result<Self> {
        let app_dir = root.join(".notes-app");
        let contexts_dir = app_dir.join("contexts");
        for directory in [&app_dir, &contexts_dir] {
            match fs::symlink_metadata(directory) {
                Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
                Ok(_) => return Err(invalid("context directory must be a real directory")),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(invalid(format!("context '{id}' is missing or invalid")));
                }
                Err(source) => {
                    return Err(Error::Io {
                        path: directory.to_path_buf(),
                        source,
                    });
                }
            }
        }
        let path = contexts_dir.join(format!("{id}.json"));
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {}
            Ok(_) => return Err(invalid(format!("context '{id}' is not a regular file"))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(invalid(format!("context '{id}' is missing or invalid")));
            }
            Err(source) => return Err(Error::Io { path, source }),
        }
        let file =
            crate::note::read_file_bounded_in_root(&path, Some(root), Some(MAX_CONTEXT_SPEC_BYTES))
                .map_err(|source| Error::Io {
                    path: path.clone(),
                    source,
                })?;
        serde_json::from_slice(crate::source_offset::without_bom(&file.bytes))
            .map_err(|error| invalid(format!("context '{id}' is invalid: {error}")))
    }

    fn validate(
        &self,
        requested_id: &str,
        predicates: &crate::predicates::PredicateRegistry,
    ) -> Result<()> {
        if self.id != requested_id || !safe_view_id(&self.id) {
            return Err(invalid("context ID must match its file name"));
        }
        if let Some(lens) = &self.lens {
            lens.validate().map_err(invalid)?;
        }
        if self.name.trim().is_empty() {
            return Err(invalid("context name must not be empty"));
        }
        if self.max_chars == 0 {
            return Err(invalid("context max_chars must be positive"));
        }
        if self.include.fields.len() > 64
            || self.include.fields.iter().any(
                |field| matches!(field, SavedViewField::Property(key) if key.trim().is_empty()),
            )
        {
            return Err(invalid("context fields are invalid or exceed 64 entries"));
        }
        if self
            .include
            .blocks
            .iter()
            .any(|kind| !BLOCK_KINDS.contains(&kind.as_str()))
        {
            return Err(invalid("context contains an unknown block kind"));
        }
        for hop in &self.hops {
            if hop.predicate.trim().is_empty() || hop.depth == 0 {
                return Err(invalid("context hops need a relation and positive depth"));
            }
            let definition = predicates.definitions.get(&hop.predicate).ok_or_else(|| {
                invalid(format!(
                    "context relation '{}' is not declared",
                    hop.predicate
                ))
            })?;
            let max_depth = definition.max_depth.unwrap_or(1);
            if hop.depth > max_depth {
                return Err(invalid(format!(
                    "context hop depth {} exceeds relation '{}' max_depth {}",
                    hop.depth, hop.predicate, max_depth
                )));
            }
        }
        Ok(())
    }
}

fn make_context_note(
    vault: &Vault,
    index: &IndexReader,
    row: &QueryRow,
    include: &ContextInclude,
) -> Result<ContextNote> {
    let fields = include
        .fields
        .iter()
        .map(|field| {
            let value = match field {
                SavedViewField::Property(key) => row
                    .formulas
                    .get(key)
                    .map(serde_json::to_value)
                    .transpose()
                    .map_err(|error| invalid(error.to_string()))?
                    .or_else(|| {
                        row.properties
                            .iter()
                            .find(|property| property.key.eq_ignore_ascii_case(key))
                            .map(|property| property.value.clone().unwrap_or(Value::Null))
                    })
                    .unwrap_or(Value::Null),
                SavedViewField::File { file } => match file {
                    IntrinsicFileField::Name => Path::new(&row.note)
                        .file_stem()
                        .map(|name| Value::String(name.to_string_lossy().into_owned()))
                        .unwrap_or(Value::Null),
                    IntrinsicFileField::Path => Value::String(row.note.clone()),
                    IntrinsicFileField::Modified => {
                        row.modified.map(Value::from).unwrap_or(Value::Null)
                    }
                },
            };
            Ok(ContextField {
                field: field.clone(),
                value,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let blocks = if include.blocks.is_empty() {
        let indexed_hash = index
            .indexed_hash(&row.note)?
            .ok_or_else(|| Error::NotANote(row.note.clone()))?;
        let revision = vault.note_revision(&row.note)?;
        if revision.hash != indexed_hash {
            return Err(invalid(format!(
                "context index is stale for '{}'; rebuild the index",
                row.note
            )));
        }
        Vec::new()
    } else {
        let indexed = index.blocks(&row.note)?;
        let file = vault.read_note_with_max_size(&row.note, Some(indexed.revision.size))?;
        if file.revision.hash != indexed.revision.hash {
            return Err(invalid(format!(
                "context index is stale for '{}'; rebuild the index",
                row.note
            )));
        }
        let text = file
            .text()
            .ok_or_else(|| invalid(format!("context note '{}' is not valid UTF-8", row.note)))?;
        let analysis = analyze(text);
        let selected = include
            .blocks
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        analysis
            .blocks
            .into_iter()
            .filter(|block| {
                selected.contains(if block.task_status.is_some() {
                    "task"
                } else {
                    block.kind
                })
            })
            .map(|block| {
                let start = block.byte_start as usize;
                let end = block.byte_end as usize;
                let text = text.get(start..end).ok_or_else(|| {
                    invalid(format!("could not read a block from '{}'", row.note))
                })?;
                Ok(ContextBlock {
                    kind: if block.task_status.is_some() {
                        "task".into()
                    } else {
                        block.kind.to_string()
                    },
                    text: text.to_string(),
                })
            })
            .collect::<Result<Vec<_>>>()?
    };
    Ok(ContextNote {
        path: row.note.clone(),
        fields,
        blocks,
    })
}

fn render_cut(
    spec: &ContextSpec,
    notes: &[ContextNote],
    left_out: OmittedCounts,
) -> Result<String> {
    let text = render(spec, notes, Some(left_out))?;
    if text.chars().count() > spec.max_chars {
        return Err(invalid("context packet exceeded max_chars"));
    }
    Ok(text)
}

fn selected_block_count(
    vault: &Vault,
    index: &IndexReader,
    path: &str,
    kinds: &[String],
) -> Result<usize> {
    if kinds.is_empty() {
        return Ok(0);
    }
    let indexed = index.blocks(path)?;
    let file = vault.read_note_with_max_size(path, Some(indexed.revision.size))?;
    if file.revision.hash != indexed.revision.hash {
        return Err(invalid(format!(
            "context index is stale for '{}'; rebuild the index",
            path
        )));
    }
    let text = file
        .text()
        .ok_or_else(|| invalid(format!("context note '{}' is not valid UTF-8", path)))?;
    let selected = kinds.iter().map(String::as_str).collect::<HashSet<_>>();
    Ok(analyze(text)
        .blocks
        .iter()
        .filter(|block| {
            selected.contains(if block.task_status.is_some() {
                "task"
            } else {
                block.kind
            })
        })
        .count())
}

fn render(
    spec: &ContextSpec,
    notes: &[ContextNote],
    omitted: Option<OmittedCounts>,
) -> Result<String> {
    let mut output = match spec.format {
        ContextFormat::Json => serde_json::to_string(&JsonPacket {
            context_id: &spec.id,
            name: &spec.name,
            notes,
            left_out: omitted,
        })
        .map_err(|error| invalid(error.to_string()))?,
        ContextFormat::Markdown => render_markdown(spec, notes, omitted),
    };
    output.push('\n');
    Ok(output)
}

fn render_markdown(
    spec: &ContextSpec,
    notes: &[ContextNote],
    omitted: Option<OmittedCounts>,
) -> String {
    let mut output = format!("# {}\n", spec.name);
    for note in notes {
        output.push_str(&render_markdown_note(note));
    }
    if let Some(omitted) = omitted {
        output.push_str(&format!(
            "\n[cut: {} notes and {} blocks left out]",
            omitted.notes, omitted.blocks
        ));
    }
    output
}

fn render_markdown_note(note: &ContextNote) -> String {
    let mut output = String::new();
    output.push_str("\n## ");
    output.push_str(&note.path.replace(['\r', '\n'], " "));
    output.push('\n');
    for field in &note.fields {
        let label = serde_json::to_string(&field.field).unwrap_or_else(|_| "null".into());
        let value = serde_json::to_string(&field.value).unwrap_or_else(|_| "null".into());
        output.push_str("- ");
        output.push_str(&label);
        output.push_str(": ");
        output.push_str(&value);
        output.push('\n');
    }
    for block in &note.blocks {
        output.push_str("\n### ");
        output.push_str(&block.kind);
        output.push_str("\n\n");
        output.push_str(&block.text);
        if !block.text.ends_with('\n') {
            output.push('\n');
        }
    }
    output
}

fn invalid(message: impl Into<String>) -> Error {
    Error::InvalidQuery(message.into())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{ContextRequest, compile, selected_block_count};
    use crate::{Error, Vault, index::Index};

    #[test]
    fn context_does_not_treat_an_evicted_note_as_empty() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join(".notes-app/contexts")).unwrap();
        fs::write(root.join(".notes-app/predicates.json"), "{}").unwrap();
        fs::write(
            root.join(".notes-app/contexts/nearby.json"),
            r#"{"id":"nearby","name":"Nearby","hops":[],"include":{"fields":[],"blocks":["heading"]},"max_chars":1000,"format":"json"}"#,
        )
        .unwrap();
        let note_path = root.join("Alpha.md");
        fs::write(&note_path, "# Alpha\n").unwrap();

        let mut vault = Vault::open(root).unwrap();
        let mut index = Index::open_in_memory().unwrap();
        index.sync(&vault).unwrap();
        let reader = index.reader().unwrap();
        vault.mark_unavailable_for_test("Alpha.md");
        fs::remove_file(note_path).unwrap();

        let result = compile(
            &vault,
            &reader,
            &ContextRequest {
                context_id: "nearby".into(),
                note_path: "Alpha.md".into(),
            },
        );
        assert!(matches!(result, Err(Error::FileUnavailable(_))));
    }

    #[test]
    fn task_blocks_keep_the_index_kind_and_context_counts_them_as_tasks() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join(".notes-app/contexts")).unwrap();
        fs::write(root.join(".notes-app/predicates.json"), "{}").unwrap();
        fs::write(
            root.join(".notes-app/contexts/nearby.json"),
            r#"{"id":"nearby","name":"Nearby","hops":[],"include":{"fields":[],"blocks":["task"]},"max_chars":1000,"format":"json"}"#,
        )
        .unwrap();
        fs::write(root.join("Alpha.md"), "- [?] One item\n").unwrap();

        let vault = Vault::open(root).unwrap();
        let mut index = Index::open_in_memory().unwrap();
        index.sync(&vault).unwrap();
        let reader = index.reader().unwrap();

        let blocks = reader.blocks("Alpha.md").unwrap();
        assert!(blocks.blocks.iter().any(|block| block.kind == "task"));

        let packet = compile(
            &vault,
            &reader,
            &ContextRequest {
                context_id: "nearby".into(),
                note_path: "Alpha.md".into(),
            },
        )
        .unwrap();
        let json: serde_json::Value = serde_json::from_str(&packet.text).unwrap();
        assert_eq!(json["notes"][0]["blocks"][0]["kind"], "task");
        assert_eq!(
            selected_block_count(&vault, &reader, "Alpha.md", &["task".into()]).unwrap(),
            1
        );
    }
}
