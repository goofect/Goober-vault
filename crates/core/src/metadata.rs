//! Typed Markdown properties, schema matching, and revision-checked byte patches.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
use yaml_rust2::{Yaml, YamlLoader};

use crate::catalog::{BlockFingerprint, Catalog};
use crate::markdown::{Analysis, AnchorStatus, Block, analyze};
use crate::note::{Revision, SaveOutcome};
use crate::source_offset::{LineTerminator, SourceOffsetMap};
use crate::vault::Vault;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PropertyOrigin {
    Frontmatter,
    Line,
    Span,
    Catalog,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PropertyType {
    Text,
    Number,
    Boolean,
    Date,
    Datetime,
    Link,
    Enum,
    List,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ByteSpan {
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtractedProperty {
    pub block_id: Option<String>,
    pub block_ordinal: Option<u32>,
    pub key: String,
    pub origin: PropertyOrigin,
    pub value_type: PropertyType,
    pub value: Value,
    /// Byte span of the value only. Unsupported YAML structures have no safe value span.
    pub value_span: Option<ByteSpan>,
    /// Full line or delimiter span used only for a safe remove operation.
    pub remove_span: ByteSpan,
    pub conflicted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct MetadataDiagnostic {
    pub code: String,
    pub message: String,
    pub block_id: Option<String>,
    pub span: Option<ByteSpan>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Metadata {
    pub properties: Vec<ExtractedProperty>,
    pub diagnostics: Vec<MetadataDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct EffectiveProperty {
    pub key: String,
    pub value_type: PropertyType,
    #[ts(type = "unknown | null")]
    pub value: Option<Value>,
    /// `None` denotes the file root.
    pub source_block_id: Option<String>,
    pub origin: PropertyOrigin,
    pub inheritance_depth: u32,
    pub conflicted: bool,
    pub diagnostics: Vec<MetadataDiagnostic>,
}

impl PropertyType {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "text" => Some(Self::Text),
            "number" => Some(Self::Number),
            "boolean" => Some(Self::Boolean),
            "date" => Some(Self::Date),
            "datetime" => Some(Self::Datetime),
            "link" => Some(Self::Link),
            "enum" => Some(Self::Enum),
            "list" => Some(Self::List),
            _ => None,
        }
    }
}

fn json_from_yaml(yaml: &Yaml) -> Value {
    match yaml {
        Yaml::Integer(v) => Value::from(*v),
        Yaml::Real(v) => v
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(v.clone())),
        Yaml::String(v) => Value::String(v.clone()),
        Yaml::Boolean(v) => Value::Bool(*v),
        Yaml::Array(values) => Value::Array(values.iter().map(json_from_yaml).collect()),
        Yaml::Hash(values) => Value::Object(
            values
                .iter()
                .map(|(k, v)| {
                    let key = match k {
                        Yaml::String(s) => s.clone(),
                        _ => json_from_yaml(k).to_string(),
                    };
                    (key, json_from_yaml(v))
                })
                .collect(),
        ),
        _ => Value::Null,
    }
}

fn parse_value(raw: &str) -> Value {
    let raw = raw.trim();
    if raw.is_empty() {
        return Value::Null;
    }
    if raw.starts_with("[[") && raw.ends_with("]]") {
        return Value::String(raw.to_string());
    }
    YamlLoader::load_from_str(&format!("value: {raw}\n"))
        .ok()
        .and_then(|docs| docs.first().cloned())
        .and_then(|root| {
            root["value"]
                .clone()
                .into_string()
                .map(Value::String)
                .or_else(|| {
                    let v = root["value"].clone();
                    match v {
                        Yaml::BadValue => None,
                        other => Some(json_from_yaml(&other)),
                    }
                })
        })
        .unwrap_or_else(|| Value::String(raw.to_string()))
}

pub(crate) fn property_type(value: &Value) -> PropertyType {
    match value {
        Value::Bool(_) => PropertyType::Boolean,
        Value::Number(_) => PropertyType::Number,
        Value::Array(_) | Value::Object(_) => PropertyType::List,
        Value::String(s) if s.starts_with("[[") && s.ends_with("]]") => PropertyType::Link,
        Value::String(s) if is_date(s) => PropertyType::Date,
        Value::String(s) if is_datetime(s) => PropertyType::Datetime,
        _ => PropertyType::Text,
    }
}

fn is_date(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

fn is_datetime(value: &str) -> bool {
    value.contains('T') && value.len() >= 16
}

fn line_table(source: &str) -> Vec<(usize, usize, usize)> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (i, b) in source.bytes().enumerate() {
        if b == b'\n' {
            let end = if i > start && source.as_bytes()[i - 1] == b'\r' {
                i - 1
            } else {
                i
            };
            lines.push((start, end, i + 1));
            start = i + 1;
        } else if b == b'\r' && source.as_bytes().get(i + 1) != Some(&b'\n') {
            lines.push((start, i, i + 1));
            start = i + 1;
        }
    }
    if start <= source.len() {
        lines.push((start, source.len(), source.len()));
    }
    lines
}

fn frontmatter_bounds(source: &str, lines: &[(usize, usize, usize)]) -> Option<(usize, usize)> {
    let first = *lines.first()?;
    let mut first_text = source.get(first.0..first.1)?;
    if let Some(rest) = first_text.strip_prefix('\u{feff}') {
        first_text = rest;
    }
    if first_text.trim() != "---" {
        return None;
    }
    for &(start, end, _) in lines.iter().skip(1) {
        if source.get(start..end)?.trim() == "---" {
            let yaml_start = lines.first().map(|line| line.2).unwrap_or(start);
            return Some((yaml_start, start));
        }
    }
    None
}

/// Index of the last line that belongs to the front matter key at `index`.
/// Continuation lines are blank, indented, or `- ` items of a block list written
/// at the key's own indent. Trailing blank lines are not part of the value.
fn frontmatter_value_last_line(
    source: &str,
    lines: &[(usize, usize, usize)],
    index: usize,
    fm_end: usize,
) -> usize {
    let mut last = index;
    for (offset, &(start, end, _)) in lines.iter().enumerate().skip(index + 1) {
        if start >= fm_end {
            break;
        }
        let text = &source[start..end];
        let continues = text.trim().is_empty()
            || text.starts_with(char::is_whitespace)
            || text == "-"
            || text.starts_with("- ");
        if !continues {
            break;
        }
        if !text.trim().is_empty() {
            last = offset;
        }
    }
    last
}

fn parse_multiline_value(text: &str, key: &str) -> Option<Value> {
    let docs = YamlLoader::load_from_str(text).ok()?;
    let root = docs.first()?;
    match root {
        Yaml::Hash(map) => map
            .iter()
            .find(|(k, _)| k.as_str() == Some(key))
            .map(|(_, v)| json_from_yaml(v)),
        _ => None,
    }
}

fn split_key_value(line: &str, delimiter: &str) -> Option<(String, usize, usize)> {
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let key_end = trimmed.find(delimiter)?;
    let key = trimmed[..key_end].trim();
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ' '))
    {
        return None;
    }
    let value_start = indent + key_end + delimiter.len();
    let mut start = value_start;
    while line
        .as_bytes()
        .get(start)
        .is_some_and(u8::is_ascii_whitespace)
    {
        start += 1;
    }
    let value_end = yaml_value_end(line, start);
    Some((key.to_string(), start, value_end))
}

fn yaml_value_end(line: &str, start: usize) -> usize {
    let bytes = line.as_bytes();
    let mut quote = None;
    let mut escaped = false;
    let mut end = line.len();
    for i in start..bytes.len() {
        let c = bytes[i] as char;
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' && quote == Some('"') {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        } else if c == '#' && (i == start || bytes[i - 1].is_ascii_whitespace()) {
            end = i;
            break;
        }
    }
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    end
}

fn block_for_offset(analysis: &Analysis, offset: usize) -> Option<&Block> {
    analysis
        .blocks
        .iter()
        .filter(|b| b.byte_start as usize <= offset && offset < b.byte_end as usize)
        .min_by_key(|b| b.byte_end - b.byte_start)
}

fn block_id(block: Option<&Block>, ids: &[String]) -> (Option<String>, Option<u32>) {
    let Some(block) = block else {
        return (None, None);
    };
    let id = ids.get(block.ordinal as usize).cloned();
    (id, Some(block.ordinal))
}

/// Extracts frontmatter, `key:: value` lines, and `[key:: value]` / `(key:: value)` spans.
/// Scope IDs come from the catalog-minted identity vector in block order.
pub fn extract_properties(source: &str, analysis: &Analysis, block_ids: &[String]) -> Metadata {
    let mut metadata = Metadata::default();
    let lines = line_table(source);
    let frontmatter = frontmatter_bounds(source, &lines);
    if let Some((fm_start, fm_end)) = frontmatter {
        let mut seen = HashMap::<String, Vec<usize>>::new();
        for (line_index, &(line_start, line_end, _)) in lines.iter().enumerate() {
            if line_start < fm_start || line_start >= fm_end {
                continue;
            }
            let line = &source[line_start..line_end];
            if line.starts_with(char::is_whitespace) || line.trim_start().starts_with('#') {
                continue;
            }
            let Some((key, value_start, value_end)) = split_key_value(line, ":") else {
                continue;
            };
            if value_start < key.len() + 1 {
                continue;
            }
            // A value owns every following line that is not itself a top-level key:
            // block lists, nested maps, block scalars and wrapped flow or quoted values.
            let last_line = frontmatter_value_last_line(source, &lines, line_index, fm_end);
            let block_end = lines[last_line].1;
            let multiline = last_line > line_index;
            let (value, patchable) = if multiline {
                match parse_multiline_value(&source[line_start..block_end], &key) {
                    Some(value) => (value, true),
                    None => (
                        Value::String(source[line_start + value_start..block_end].to_string()),
                        false,
                    ),
                }
            } else if value_start < value_end {
                (parse_value(&line[value_start..value_end]), true)
            } else {
                (Value::Null, true)
            };
            let index = metadata.properties.len();
            seen.entry(key.to_lowercase()).or_default().push(index);
            let span_end = if multiline {
                block_end
            } else {
                line_start + value_end
            };
            metadata.properties.push(ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key,
                origin: PropertyOrigin::Frontmatter,
                value_type: property_type(&value),
                value,
                value_span: patchable.then_some(ByteSpan {
                    start: (line_start + value_start) as u32,
                    end: span_end as u32,
                }),
                remove_span: ByteSpan {
                    start: line_start as u32,
                    end: lines[last_line].2.max(block_end) as u32,
                },
                conflicted: false,
            });
        }
        mark_duplicates(&mut metadata, seen, None);
    }

    let mut line_property_offsets = Vec::new();
    let mut scopes = HashMap::<String, Vec<usize>>::new();
    for &(line_start, line_end, after) in &lines {
        if frontmatter.is_some_and(|(_, end)| line_start < end) {
            continue;
        }
        let line = &source[line_start..line_end];
        let Some((key, value_start, value_end)) = split_key_value(line, "::") else {
            continue;
        };
        let block = block_for_offset(analysis, line_start);
        if block.is_some_and(|b| b.kind == "code") {
            continue;
        }
        let (mut scope_id, mut ordinal) = block_id(block, block_ids);
        // A property-only paragraph immediately after a heading is a heading declaration.
        if let Some(current) = block.filter(|b| b.kind == "paragraph")
            && source
                .get(current.byte_start as usize..current.byte_end as usize)
                .is_some_and(|s| s.lines().all(|l| split_key_value(l, "::").is_some()))
            && let Some(heading) = analysis
                .blocks
                .iter()
                .take(current.ordinal as usize)
                .rev()
                .find(|b| b.kind == "heading")
            && heading.line_end + 2 >= current.line_start
        {
            (scope_id, ordinal) = block_id(Some(heading), block_ids);
        }
        let value = parse_value(&line[value_start..value_end]);
        let index = metadata.properties.len();
        if let Some(id) = &scope_id {
            scopes.entry(id.clone()).or_default().push(index);
        }
        metadata.properties.push(ExtractedProperty {
            block_id: scope_id,
            block_ordinal: ordinal,
            key: key.clone(),
            origin: PropertyOrigin::Line,
            value_type: property_type(&value),
            value,
            value_span: Some(ByteSpan {
                start: (line_start + value_start) as u32,
                end: (line_start + value_end) as u32,
            }),
            remove_span: ByteSpan {
                start: line_start as u32,
                end: after.max(line_end) as u32,
            },
            conflicted: false,
        });
        line_property_offsets.push((line_start, line_end));
    }

    for (offset, key, value_start, value_end, full_start, full_end) in span_properties(source, 0) {
        let Some(block) = block_for_offset(analysis, offset) else {
            continue;
        };
        if block.kind == "code" {
            continue;
        }
        if line_property_offsets
            .iter()
            .any(|(a, b)| offset >= *a && offset <= *b)
        {
            continue;
        }
        let (scope, ordinal) = block_id(Some(block), block_ids);
        let value = parse_value(&source[value_start..value_end]);
        let index = metadata.properties.len();
        if let Some(id) = &scope {
            scopes.entry(id.clone()).or_default().push(index);
        }
        metadata.properties.push(ExtractedProperty {
            block_id: scope,
            block_ordinal: ordinal,
            key,
            origin: PropertyOrigin::Span,
            value_type: property_type(&value),
            value,
            value_span: Some(ByteSpan {
                start: value_start as u32,
                end: value_end as u32,
            }),
            remove_span: ByteSpan {
                start: full_start as u32,
                end: full_end as u32,
            },
            conflicted: false,
        });
    }

    for indices in scopes.into_values() {
        let mut by_key = HashMap::<String, Vec<usize>>::new();
        for index in indices {
            by_key
                .entry(metadata.properties[index].key.to_lowercase())
                .or_default()
                .push(index);
        }
        mark_duplicates(&mut metadata, by_key, None);
    }
    metadata
}

fn mark_duplicates(
    metadata: &mut Metadata,
    seen: HashMap<String, Vec<usize>>,
    block_id: Option<String>,
) {
    for (key, indices) in seen {
        if indices.len() > 1 {
            for &i in &indices {
                metadata.properties[i].conflicted = true;
            }
            metadata.diagnostics.push(MetadataDiagnostic {
                code: "duplicate_property".into(),
                message: format!("Property '{key}' appears more than once in this scope."),
                block_id: block_id.clone(),
                span: indices
                    .first()
                    .and_then(|i| metadata.properties[*i].value_span.clone()),
            });
        }
    }
}

fn span_properties(slice: &str, base: usize) -> Vec<(usize, String, usize, usize, usize, usize)> {
    let bytes = slice.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let open = bytes[i] as char;
        if open != '[' && open != '(' {
            i += 1;
            continue;
        }
        let close = if open == '[' { b']' } else { b')' };
        let Some(end_rel) = bytes[i + 1..].iter().position(|b| *b == close) else {
            i += 1;
            continue;
        };
        let end = i + 1 + end_rel;
        let inside = &slice[i + 1..end];
        if let Some((key, value_start, value_end)) = split_key_value(inside, "::") {
            let absolute_value_start = base + i + 1 + value_start;
            let absolute_value_end = base + i + 1 + value_end;
            out.push((
                base + i,
                key,
                absolute_value_start,
                absolute_value_end,
                base + i,
                base + end + 1,
            ));
            i = end + 1;
        } else {
            i += 1;
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SchemaDiagnostic {
    pub code: String,
    pub message: String,
    pub schema_id: Option<String>,
    pub key: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SchemaSeverity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SchemaState {
    InSync,
    WorkingDiffers,
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(rename = "SchemaDiagnostic")]
pub struct SchemaStatusDiagnostic {
    pub code: String,
    pub severity: SchemaSeverity,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SchemaStatus {
    pub schema_id: String,
    pub path: String,
    pub working_hash: Option<String>,
    pub active_hash: Option<String>,
    pub heads: Vec<String>,
    pub state: SchemaState,
    pub diagnostics: Vec<SchemaStatusDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SchemaOutcome {
    Done { status: SchemaStatus },
    Stale { status: SchemaStatus },
}

pub(crate) fn schema_statuses(root: &Path, catalog: &Catalog) -> Result<Vec<SchemaStatus>> {
    catalog.refresh()?;
    let working = catalog.working_schema_files()?;
    let registry = SchemaRegistry::load(root)?;
    let mut by_id = BTreeMap::<String, Vec<&crate::catalog::WorkingSchemaFile>>::new();
    for file in &working {
        by_id.entry(file.schema_id.clone()).or_default().push(file);
    }
    let duplicate_ids = by_id
        .iter()
        .filter(|(_, files)| files.len() > 1)
        .map(|(id, _)| id.clone())
        .collect::<HashSet<_>>();
    let mut ids = catalog.schema_ids().into_iter().collect::<BTreeSet<_>>();
    ids.extend(by_id.keys().cloned());
    let mut statuses = Vec::new();
    for schema_id in ids {
        let files = by_id.get(&schema_id).cloned().unwrap_or_default();
        let missing_path = || {
            let suffix = blake3::hash(schema_id.as_bytes()).to_hex();
            format!(".notes-app/schemas/schema-{suffix}.json")
        };
        if files.is_empty() {
            statuses.push(make_schema_status(
                &schema_id,
                missing_path(),
                None,
                catalog,
                &registry,
                false,
            ));
        } else {
            for file in files {
                statuses.push(make_schema_status(
                    &schema_id,
                    file.path.clone(),
                    Some(file.hash.clone()),
                    catalog,
                    &registry,
                    duplicate_ids.contains(&schema_id),
                ));
            }
        }
    }
    statuses.sort_by(|left, right| {
        left.schema_id
            .cmp(&right.schema_id)
            .then_with(|| left.path.cmp(&right.path))
    });
    Ok(statuses)
}

fn make_schema_status(
    schema_id: &str,
    path: String,
    working_hash: Option<String>,
    catalog: &Catalog,
    registry: &SchemaRegistry,
    duplicate_id: bool,
) -> SchemaStatus {
    let active_hash = catalog.active_schema_hash(schema_id);
    let heads = catalog.schema_heads(schema_id);
    let state = if heads.len() > 1 {
        SchemaState::Conflict
    } else if working_hash.is_some() && working_hash == active_hash {
        SchemaState::InSync
    } else {
        SchemaState::WorkingDiffers
    };
    let mut diagnostics = registry
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.schema_id.as_deref() == Some(schema_id))
        .map(|diagnostic| SchemaStatusDiagnostic {
            code: diagnostic.code.clone(),
            severity: SchemaSeverity::Error,
            message: diagnostic.message.clone(),
        })
        .collect::<Vec<_>>();
    if duplicate_id {
        diagnostics.push(SchemaStatusDiagnostic {
            code: "duplicate_schema_id".into(),
            severity: SchemaSeverity::Error,
            message: format!("More than one schema file declares '{schema_id}'."),
        });
    }
    SchemaStatus {
        schema_id: schema_id.into(),
        path,
        working_hash,
        active_hash,
        heads,
        state,
        diagnostics,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldSchema {
    pub value_type: Option<PropertyType>,
    pub enum_values: Vec<Value>,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub storage: String,
    pub merge: String,
    pub widget: Option<String>,
    pub mirror: Option<String>,
    pub formula: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ResolvedSchema {
    pub fields: BTreeMap<String, FieldSchema>,
    pub field_sources: BTreeMap<String, String>,
    pub required: HashSet<String>,
    pub matched: Vec<String>,
    pub diagnostics: Vec<SchemaDiagnostic>,
}

#[derive(Debug, Clone)]
struct SchemaDocument {
    id: String,
    kind: Option<String>,
    tags: Vec<String>,
    folders: Vec<String>,
    fields: BTreeMap<String, FieldSchema>,
    required: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SchemaRegistry {
    documents: Vec<SchemaDocument>,
    pub diagnostics: Vec<SchemaDiagnostic>,
    pub content_hash: String,
}

fn parse_property_type(name: &str) -> Option<PropertyType> {
    match name {
        "string" => Some(PropertyType::Text),
        "number" | "integer" => Some(PropertyType::Number),
        "boolean" => Some(PropertyType::Boolean),
        "array" => Some(PropertyType::List),
        _ => None,
    }
}

impl SchemaRegistry {
    pub fn load(root: &Path) -> Result<Self> {
        let dir = root.join(".notes-app/schemas");
        let mut registry = Self::default();
        let entries = match fs::read_dir(&dir) {
            Ok(v) => v,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                registry.content_hash = blake3::hash(b"").to_hex().to_string();
                return Ok(registry);
            }
            Err(e) => {
                return Err(Error::Io {
                    path: dir,
                    source: e,
                });
            }
        };
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|source| Error::Io {
                path: dir.clone(),
                source,
            })?;
            let path = entry.path();
            if !entry
                .file_type()
                .map_err(|source| Error::Io {
                    path: path.clone(),
                    source,
                })?
                .is_file()
                || path.extension().and_then(|s| s.to_str()) != Some("json")
            {
                continue;
            }
            paths.push(path);
        }
        paths.sort();
        let mut hasher = blake3::Hasher::new();
        for path in paths {
            let bytes = fs::read(&path).map_err(|source| Error::Io {
                path: path.clone(),
                source,
            })?;
            hasher.update(
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .as_bytes(),
            );
            hasher.update(&[0]);
            hasher.update(&bytes);
            match parse_schema(&bytes, &path) {
                Ok(doc) => registry.documents.push(doc),
                Err(e) => registry.diagnostics.push(SchemaDiagnostic {
                    code: "invalid_schema".into(),
                    message: e.to_string(),
                    schema_id: path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .map(|stem| stem.strip_suffix(".schema").unwrap_or(stem).to_string()),
                    key: None,
                }),
            }
        }
        registry.content_hash = hasher.finalize().to_hex().to_string();
        registry.documents.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(registry)
    }

    pub fn from_json_documents(documents: impl IntoIterator<Item = (String, Value)>) -> Self {
        let mut registry = Self::default();
        let mut hasher = blake3::Hasher::new();
        for (id, value) in documents {
            hasher.update(id.as_bytes());
            hasher.update(value.to_string().as_bytes());
            match parse_schema_value(&value, &id) {
                Ok(doc) => registry.documents.push(doc),
                Err(e) => registry.diagnostics.push(SchemaDiagnostic {
                    code: "invalid_schema".into(),
                    message: e.to_string(),
                    schema_id: Some(id),
                    key: None,
                }),
            }
        }
        registry.content_hash = hasher.finalize().to_hex().to_string();
        registry.documents.sort_by(|a, b| a.id.cmp(&b.id));
        registry
    }

    pub fn resolve(&self, path: &str, properties: &[ExtractedProperty]) -> ResolvedSchema {
        let note_type = properties
            .iter()
            .find(|p| p.block_id.is_none() && p.key.eq_ignore_ascii_case("type") && !p.conflicted)
            .and_then(|p| p.value.as_str())
            .map(str::to_string);
        let mut tags: Vec<String> = properties
            .iter()
            .filter(|p| {
                p.block_id.is_none()
                    && (p.key.eq_ignore_ascii_case("tags") || p.key.eq_ignore_ascii_case("tag"))
            })
            .flat_map(|p| match &p.value {
                Value::Array(items) => items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
                Value::String(s) => s
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .map(str::to_string)
                    .collect(),
                _ => Vec::new(),
            })
            .map(|t| t.trim_start_matches('#').to_lowercase())
            .collect();
        tags.sort();
        tags.dedup();
        let mut types: Vec<_> = self
            .documents
            .iter()
            .filter(|d| {
                d.kind
                    .as_deref()
                    .is_some_and(|k| note_type.as_deref() == Some(k))
            })
            .collect();
        types.sort_by(|a, b| a.id.cmp(&b.id));
        let mut tag_matches: Vec<_> = self
            .documents
            .iter()
            .filter_map(|d| {
                d.tags
                    .iter()
                    .filter(|tag| tags.contains(&tag.to_lowercase()))
                    .map(|tag| tag.to_lowercase())
                    .min()
                    .map(|tag| (tag, d))
            })
            .collect();
        tag_matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
        let mut folder_matches: Vec<_> = self
            .documents
            .iter()
            .filter_map(|d| {
                d.folders
                    .iter()
                    .filter(|glob| glob_match(glob, path))
                    .max_by_key(|glob| glob_specificity(glob))
                    .map(|glob| (glob_specificity(glob), glob.clone(), d))
            })
            .collect();
        folder_matches.sort_by(|a, b| {
            b.0.0
                .cmp(&a.0.0)
                .then_with(|| b.0.1.cmp(&a.0.1))
                .then_with(|| a.2.id.cmp(&b.2.id))
        });
        let ordered: Vec<&SchemaDocument> = types
            .into_iter()
            .chain(tag_matches.into_iter().map(|(_, d)| d))
            .chain(folder_matches.into_iter().map(|(_, _, d)| d))
            .collect();
        let mut resolved = ResolvedSchema::default();
        for doc in ordered {
            resolved.matched.push(doc.id.clone());
            resolved.required.extend(doc.required.iter().cloned());
            for (key, field) in &doc.fields {
                if resolved.fields.contains_key(key) {
                    let previous = resolved
                        .field_sources
                        .get(key)
                        .cloned()
                        .unwrap_or_else(|| "another schema".into());
                    resolved.diagnostics.push(SchemaDiagnostic { code:"schema_field_tie".into(), message:format!("Field '{key}' is also defined by another matching schema; the first match wins."), schema_id:Some(doc.id.clone()), key:Some(key.clone()) });
                    if let Some(diagnostic) = resolved.diagnostics.last_mut() {
                        diagnostic.message = format!(
                            "Field '{key}' is defined by both '{previous}' and '{}'; the first match wins.",
                            doc.id
                        );
                    }
                } else {
                    resolved.field_sources.insert(key.clone(), doc.id.clone());
                    resolved.fields.insert(key.clone(), field.clone());
                }
            }
        }
        resolved.diagnostics.extend(self.diagnostics.clone());
        resolved
    }

    pub fn validate(
        &self,
        resolved: &ResolvedSchema,
        metadata: &Metadata,
    ) -> Vec<SchemaDiagnostic> {
        let mut out = Vec::new();
        for required in &resolved.required {
            if !metadata
                .properties
                .iter()
                .any(|p| p.block_id.is_none() && p.key == *required && !p.conflicted)
            {
                out.push(SchemaDiagnostic {
                    code: "required_property".into(),
                    message: format!("Required property '{required}' is missing."),
                    schema_id: None,
                    key: Some(required.clone()),
                });
            }
        }
        for property in &metadata.properties {
            let Some(field) = resolved.fields.get(&property.key) else {
                if property.origin == PropertyOrigin::Catalog {
                    out.push(SchemaDiagnostic {
                        code: "app_storage_undeclared".into(),
                        message: format!(
                            "App-only property '{}' has no schema declaration.",
                            property.key
                        ),
                        schema_id: None,
                        key: Some(property.key.clone()),
                    });
                }
                continue;
            };
            if (field.storage == "app" && property.origin != PropertyOrigin::Catalog)
                || (field.storage != "app" && property.origin == PropertyOrigin::Catalog)
            {
                out.push(SchemaDiagnostic {
                    code: "storage_conflict".into(),
                    message: format!(
                        "Property '{}' conflicts with its declared storage.",
                        property.key
                    ),
                    schema_id: resolved.field_sources.get(&property.key).cloned(),
                    key: Some(property.key.clone()),
                });
                continue;
            }
            if property.conflicted {
                continue;
            }
            let actual = property_type(&property.value);
            if field
                .value_type
                .is_some_and(|expected| !compatible_type(expected, actual))
            {
                out.push(SchemaDiagnostic {
                    code: "property_type".into(),
                    message: format!("Property '{}' has the wrong type.", property.key),
                    schema_id: None,
                    key: Some(property.key.clone()),
                });
            }
            if !field.enum_values.is_empty() && !field.enum_values.contains(&property.value) {
                out.push(SchemaDiagnostic {
                    code: "property_enum".into(),
                    message: format!(
                        "Property '{}' is not one of its allowed values.",
                        property.key
                    ),
                    schema_id: None,
                    key: Some(property.key.clone()),
                });
            }
            if let Some(n) = property.value.as_f64()
                && (field.minimum.is_some_and(|min| n < min)
                    || field.maximum.is_some_and(|max| n > max))
            {
                out.push(SchemaDiagnostic {
                    code: "property_range".into(),
                    message: format!("Property '{}' is outside its allowed range.", property.key),
                    schema_id: None,
                    key: Some(property.key.clone()),
                });
            }
        }
        out
    }
}

/// Resolves a block's properties over its parent chain and file root. `parents` maps each
/// catalog block ID to its direct parent ID; `None` means the file root. Catalog rows are
/// passed in `properties` with `origin = Catalog` and no source span.
pub fn resolve_effective_properties(
    target: Option<&str>,
    parents: &HashMap<String, Option<String>>,
    properties: &[ExtractedProperty],
    schema: &ResolvedSchema,
) -> Vec<EffectiveProperty> {
    let mut scopes = Vec::<(Option<String>, u32)>::new();
    if let Some(target) = target {
        let mut current = Some(target.to_string());
        let mut depth = 0u32;
        let mut seen = HashSet::new();
        while let Some(id) = current {
            if depth >= 256 || !seen.insert(id.clone()) {
                break;
            }
            current = parents.get(&id).cloned().flatten();
            scopes.push((Some(id), depth));
            depth += 1;
        }
        scopes.push((None, depth));
    } else {
        scopes.push((None, 0));
    }

    let mut keys = BTreeMap::<String, ()>::new();
    let applicable_scopes = scopes
        .iter()
        .map(|(scope, _)| scope.clone())
        .collect::<HashSet<_>>();
    for property in properties {
        if applicable_scopes.contains(&property.block_id) {
            keys.insert(property.key.to_lowercase(), ());
        }
    }
    let mut out = Vec::new();
    for normalized in keys.keys() {
        let spelling = properties
            .iter()
            .find(|p| p.key.to_lowercase() == *normalized)
            .map(|p| p.key.clone())
            .unwrap_or_else(|| normalized.clone());
        let candidates = properties
            .iter()
            .filter(|p| {
                p.key.eq_ignore_ascii_case(&spelling) && applicable_scopes.contains(&p.block_id)
            })
            .collect::<Vec<_>>();
        let field = schema.fields.get(&spelling).or_else(|| {
            schema
                .fields
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(&spelling))
                .map(|(_, field)| field)
        });
        let storage = field.map(|f| f.storage.as_str()).unwrap_or("markdown");
        let markdown = candidates
            .iter()
            .any(|p| p.origin != PropertyOrigin::Catalog);
        let app = candidates
            .iter()
            .any(|p| p.origin == PropertyOrigin::Catalog);
        let mixed = markdown && app;
        let scope_candidates = |scope: &Option<String>| {
            candidates
                .iter()
                .filter(|p| {
                    &p.block_id == scope
                        && (storage == "app" && p.origin == PropertyOrigin::Catalog
                            || storage != "app" && p.origin != PropertyOrigin::Catalog)
                })
                .copied()
                .collect::<Vec<_>>()
        };

        if mixed
            || (app && field.is_none())
            || (app && storage != "app")
            || (markdown && storage == "app")
        {
            let message = if app && field.is_none() {
                format!("App-only property '{spelling}' has no schema storage declaration.")
            } else {
                format!("Property '{spelling}' conflicts with its declared storage.")
            };
            out.push(EffectiveProperty {
                key: spelling,
                value_type: field
                    .and_then(|f| f.value_type)
                    .unwrap_or(PropertyType::Text),
                value: None,
                source_block_id: None,
                origin: if app {
                    PropertyOrigin::Catalog
                } else {
                    PropertyOrigin::Frontmatter
                },
                inheritance_depth: 0,
                conflicted: true,
                diagnostics: vec![MetadataDiagnostic {
                    code: "storage_conflict".into(),
                    message,
                    block_id: None,
                    span: None,
                }],
            });
            continue;
        }

        let merge_union = field.is_some_and(|f| f.merge == "union");
        let mut chosen = None;
        let mut union = Vec::<Value>::new();
        let mut blocked = false;
        for (scope, depth) in &scopes {
            let found = scope_candidates(scope);
            if found.is_empty() {
                continue;
            }
            if found.len() > 1 || found.iter().any(|p| p.conflicted) {
                chosen = Some((found[0], *depth, true));
                blocked = true;
                break;
            }
            let property = found[0];
            if chosen.is_none() {
                chosen = Some((property, *depth, false));
            }
            if merge_union {
                let Some(items) = property.value.as_array() else {
                    chosen = Some((property, *depth, true));
                    blocked = true;
                    break;
                };
                for item in items {
                    if !union.contains(item) {
                        union.push(item.clone());
                    }
                }
            } else {
                break;
            }
        }
        let Some((property, depth, conflicted)) = chosen else {
            continue;
        };
        let value = if conflicted {
            None
        } else if merge_union {
            Some(Value::Array(union))
        } else {
            Some(property.value.clone())
        };
        let diagnostics = if conflicted {
            vec![MetadataDiagnostic {
                code: "property_conflict".into(),
                message: if blocked {
                    "Duplicate or invalid value blocks inheritance.".into()
                } else {
                    "Property is conflicted.".into()
                },
                block_id: property.block_id.clone(),
                span: property.value_span.clone(),
            }]
        } else {
            Vec::new()
        };
        out.push(EffectiveProperty {
            key: spelling,
            value_type: field
                .and_then(|f| f.value_type)
                .unwrap_or(property.value_type),
            value,
            source_block_id: property.block_id.clone(),
            origin: property.origin,
            inheritance_depth: depth,
            conflicted,
            diagnostics,
        });
    }
    out
}

fn parse_schema(bytes: &[u8], path: &Path) -> Result<SchemaDocument> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|e| Error::Catalog(format!("{}: {e}", path.display())))?;
    let fallback = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("schema");
    parse_schema_value(&value, fallback)
}

fn parse_schema_value(value: &Value, fallback_id: &str) -> Result<SchemaDocument> {
    let id = value
        .get("$id")
        .and_then(Value::as_str)
        .unwrap_or(fallback_id)
        .to_string();
    let notes = value.get("x-notes").and_then(Value::as_object);
    let matching = notes
        .and_then(|o| o.get("match"))
        .and_then(Value::as_object);
    let kind = matching
        .and_then(|m| m.get("type"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let tags = matching
        .and_then(|m| m.get("tags"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let folders = matching
        .and_then(|m| m.get("folders"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let required = value
        .get("required")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let mut fields = BTreeMap::new();
    if let Some(properties) = value.get("properties").and_then(Value::as_object) {
        for (key, field) in properties {
            let notes = field.get("x-notes").and_then(Value::as_object);
            let value_type = field
                .get("enum")
                .and_then(Value::as_array)
                .filter(|values| !values.is_empty())
                .map(|_| PropertyType::Enum)
                .or_else(|| {
                    field.get("type").and_then(Value::as_str).and_then(|kind| {
                        match field.get("format").and_then(Value::as_str) {
                            Some("date") if kind == "string" => Some(PropertyType::Date),
                            Some("date-time") if kind == "string" => Some(PropertyType::Datetime),
                            _ => parse_property_type(kind),
                        }
                    })
                })
                .or_else(|| {
                    field
                        .get("items")
                        .and_then(|i| i.get("x-notes"))
                        .and_then(|x| x.get("kind"))
                        .and_then(Value::as_str)
                        .map(|_| PropertyType::List)
                });
            fields.insert(
                key.clone(),
                FieldSchema {
                    value_type,
                    enum_values: field
                        .get("enum")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default(),
                    minimum: field.get("minimum").and_then(Value::as_f64),
                    maximum: field.get("maximum").and_then(Value::as_f64),
                    storage: notes
                        .and_then(|o| o.get("storage"))
                        .and_then(Value::as_str)
                        .unwrap_or("markdown")
                        .to_string(),
                    merge: notes
                        .and_then(|o| o.get("merge"))
                        .and_then(Value::as_str)
                        .unwrap_or("nearest")
                        .to_string(),
                    widget: notes
                        .and_then(|o| o.get("widget"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    mirror: notes
                        .and_then(|o| o.get("mirror"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    formula: notes
                        .and_then(|o| o.get("formula"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                },
            );
        }
    }
    Ok(SchemaDocument {
        id,
        kind,
        tags,
        folders,
        fields,
        required,
    })
}

fn compatible_type(expected: PropertyType, actual: PropertyType) -> bool {
    expected == actual
        || (expected == PropertyType::Enum && actual == PropertyType::Text)
        || (expected == PropertyType::List && actual == PropertyType::Link)
}

fn glob_specificity(glob: &str) -> (usize, usize) {
    let segments: Vec<_> = glob.split('/').collect();
    let literal = segments
        .iter()
        .filter(|s| !s.contains('*') && !s.contains('?'))
        .count();
    let wildcards = glob.chars().filter(|c| matches!(c, '*' | '?')).count();
    (literal, usize::MAX - wildcards)
}

fn glob_match(glob: &str, path: &str) -> bool {
    let pattern = glob.split('/').collect::<Vec<_>>();
    let parts = path.split('/').collect::<Vec<_>>();
    fn match_parts(p: &[&str], s: &[&str]) -> bool {
        if p.is_empty() {
            return s.is_empty();
        }
        if p[0] == "**" {
            return match_parts(&p[1..], s) || (!s.is_empty() && match_parts(p, &s[1..]));
        }
        if s.is_empty() || !segment_match(p[0], s[0]) {
            return false;
        }
        match_parts(&p[1..], &s[1..])
    }
    fn segment_match(p: &str, s: &str) -> bool {
        if p == "*" {
            return true;
        }
        if !p.contains('*') {
            return p == s;
        }
        let parts: Vec<_> = p.split('*').collect();
        let mut at = 0;
        for (i, part) in parts.iter().enumerate() {
            if part.is_empty() {
                continue;
            }
            let Some(found) = s[at..].find(part) else {
                return false;
            };
            if i == 0 && !p.starts_with('*') && found != 0 {
                return false;
            }
            at += found + part.len();
        }
        p.ends_with('*') || at == s.len()
    }
    match_parts(&pattern, &parts)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "scope", content = "block_id", rename_all = "snake_case")]
pub enum PropertyTarget {
    File,
    Block(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum PropertyPatch {
    Set(#[ts(type = "unknown")] Value),
    Add(#[ts(type = "unknown")] Value),
    Remove,
}

#[derive(Debug, Clone)]
pub struct TaskStatusMap {
    pub completed: HashSet<char>,
    pub excluded: HashSet<char>,
}

impl Default for TaskStatusMap {
    fn default() -> Self {
        Self {
            completed: HashSet::from(['x', 'X']),
            excluded: HashSet::new(),
        }
    }
}

impl TaskStatusMap {
    pub fn is_complete(&self, status: char) -> bool {
        self.completed.contains(&status)
    }
    pub fn counts(&self, status: char) -> bool {
        !self.excluded.contains(&status)
    }
}

pub(crate) fn block_fingerprints(
    path: &str,
    source: &str,
    analysis: &Analysis,
) -> Vec<BlockFingerprint> {
    let mut ranks = HashMap::<(String, String, String), u32>::new();
    analysis
        .blocks
        .iter()
        .map(|block| {
            let start = (block.byte_start as usize).min(source.len());
            let end = (block.byte_end as usize).min(source.len());
            let raw = source.get(start..end).unwrap_or("");
            let without_anchor = raw
                .rsplit_once('^')
                .filter(|(prefix, id)| {
                    prefix.chars().last().is_some_and(char::is_whitespace)
                        && !id.is_empty()
                        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                })
                .map(|(prefix, _)| prefix.trim_end())
                .unwrap_or(raw);
            let headings = block.enclosing_headings.to_vec();
            let base_fingerprint = BlockFingerprint::new(
                path,
                &headings,
                if block.task_status.is_some() {
                    "task"
                } else {
                    block.kind
                },
                without_anchor,
                0,
            );
            let base = (
                block.kind.to_string(),
                headings.join("\u{1f}"),
                base_fingerprint.content_hash.clone(),
            );
            let rank = ranks.entry(base).or_default();
            let current = *rank;
            *rank += 1;
            BlockFingerprint {
                occurrence_rank: current,
                ..base_fingerprint
            }
        })
        .collect()
}

fn fingerprint_group_key(fingerprint: &BlockFingerprint) -> String {
    serde_json::json!({
        "path": fingerprint.path,
        "heading_path": fingerprint.heading_path,
        "kind": fingerprint.kind,
        "content_hash": fingerprint.content_hash,
    })
    .to_string()
}

#[derive(Debug, Clone)]
pub(crate) struct BlockIdentitySnapshot {
    pub(crate) fingerprints: Vec<BlockFingerprint>,
    kinds: Vec<String>,
    anchors: Vec<Option<String>>,
    primary_anchors: Vec<bool>,
}

pub(crate) fn snapshot_block_identities(path: &str, source: &str) -> BlockIdentitySnapshot {
    let analysis = analyze(source);
    BlockIdentitySnapshot {
        fingerprints: block_fingerprints(path, source, &analysis),
        kinds: analysis
            .blocks
            .iter()
            .map(|block| {
                if block.task_status.is_some() {
                    "task".to_string()
                } else {
                    block.kind.to_string()
                }
            })
            .collect(),
        anchors: analysis
            .blocks
            .iter()
            .map(|block| block.anchor.clone())
            .collect(),
        primary_anchors: analysis
            .blocks
            .iter()
            .map(|block| block.anchor_status == Some(AnchorStatus::Primary))
            .collect(),
    }
}

/// Carries generated block IDs across a successful app edit. Exact fingerprints and
/// unique authored anchors are matched first. Changed blocks are paired by order only
/// inside intervals bounded by those stable matches and only when the interval shape
/// remains the same.
pub(crate) fn preserve_app_edit_identities(
    catalog: &Catalog,
    path: &str,
    old_source: &str,
    new_source: &str,
) -> Result<()> {
    let old = snapshot_block_identities(path, old_source);
    let new = snapshot_block_identities(path, new_source);
    preserve_identity_snapshots(catalog, &old, &new)
}

pub(crate) fn preserve_moved_note_identities(
    catalog: &Catalog,
    old: &BlockIdentitySnapshot,
    new_path: &str,
    new_source: &str,
) -> Result<()> {
    let new = snapshot_block_identities(new_path, new_source);
    preserve_identity_snapshots(catalog, old, &new)
}

fn preserve_identity_snapshots(
    catalog: &Catalog,
    old: &BlockIdentitySnapshot,
    new: &BlockIdentitySnapshot,
) -> Result<()> {
    let old_fingerprints = &old.fingerprints;
    let new_fingerprints = &new.fingerprints;
    if old_fingerprints.is_empty() || new_fingerprints.is_empty() {
        return Ok(());
    }

    let mut old_by_anchor = HashMap::<String, Vec<usize>>::new();
    let mut new_by_anchor = HashMap::<String, Vec<usize>>::new();
    for ordinal in 0..old.anchors.len() {
        if old.primary_anchors[ordinal]
            && let Some(anchor) = &old.anchors[ordinal]
        {
            old_by_anchor
                .entry(anchor.to_lowercase())
                .or_default()
                .push(ordinal);
        }
    }
    for ordinal in 0..new.anchors.len() {
        if new.primary_anchors[ordinal]
            && let Some(anchor) = &new.anchors[ordinal]
        {
            new_by_anchor
                .entry(anchor.to_lowercase())
                .or_default()
                .push(ordinal);
        }
    }

    let mut pairs = Vec::<(usize, usize)>::new();
    let mut matched_old = HashSet::new();
    let mut matched_new = HashSet::new();
    for (anchor, old_ordinals) in &old_by_anchor {
        let Some(new_ordinals) = new_by_anchor.get(anchor) else {
            continue;
        };
        if old_ordinals.len() == 1 && new_ordinals.len() == 1 {
            let pair = (old_ordinals[0], new_ordinals[0]);
            pairs.push(pair);
            matched_old.insert(pair.0);
            matched_new.insert(pair.1);
        }
    }

    let mut old_group_counts = HashMap::<String, usize>::new();
    let mut new_group_counts = HashMap::<String, usize>::new();
    for fingerprint in old_fingerprints {
        *old_group_counts
            .entry(fingerprint_group_key(fingerprint))
            .or_default() += 1;
    }
    for fingerprint in new_fingerprints {
        *new_group_counts
            .entry(fingerprint_group_key(fingerprint))
            .or_default() += 1;
    }
    let mut new_by_fingerprint = HashMap::<String, VecDeque<usize>>::new();
    for (ordinal, fingerprint) in new_fingerprints.iter().enumerate() {
        if new_group_counts.get(&fingerprint_group_key(fingerprint))
            == old_group_counts.get(&fingerprint_group_key(fingerprint))
        {
            new_by_fingerprint
                .entry(fingerprint.key()?)
                .or_default()
                .push_back(ordinal);
        }
    }
    for (ordinal, fingerprint) in old_fingerprints.iter().enumerate() {
        if matched_old.contains(&ordinal)
            || old_group_counts.get(&fingerprint_group_key(fingerprint))
                != new_group_counts.get(&fingerprint_group_key(fingerprint))
        {
            continue;
        }
        let Some(new_ordinal) = new_by_fingerprint
            .get_mut(&fingerprint.key()?)
            .and_then(VecDeque::pop_front)
        else {
            continue;
        };
        if !matched_new.contains(&new_ordinal) {
            pairs.push((ordinal, new_ordinal));
            matched_old.insert(ordinal);
            matched_new.insert(new_ordinal);
        }
    }

    // Keep exact matches even if blocks moved, and use their longest increasing subset
    // as boundaries for safe positional matching of changed blocks between them.
    pairs.sort_by_key(|(old, _)| *old);
    let mut tails = Vec::<usize>::new();
    let mut tail_pair = Vec::<usize>::new();
    let mut predecessor = vec![None; pairs.len()];
    for (pair_index, (_, new_ordinal)) in pairs.iter().enumerate() {
        let position = tails.partition_point(|value| value < new_ordinal);
        if position > 0 {
            predecessor[pair_index] = Some(tail_pair[position - 1]);
        }
        if position == tails.len() {
            tails.push(*new_ordinal);
            tail_pair.push(pair_index);
        } else {
            tails[position] = *new_ordinal;
            tail_pair[position] = pair_index;
        }
    }
    let mut anchors = Vec::new();
    let mut at = tail_pair.last().copied();
    while let Some(pair_index) = at {
        anchors.push(pairs[pair_index]);
        at = predecessor[pair_index];
    }
    anchors.reverse();

    let mut boundaries = anchors;
    boundaries.push((old_fingerprints.len(), new_fingerprints.len()));
    let mut previous = None::<(usize, usize)>;
    for next in boundaries {
        let old_start = previous.map_or(0, |(old, _)| old + 1);
        let new_start = previous.map_or(0, |(_, new)| new + 1);
        let old_count = next.0.saturating_sub(old_start);
        let new_count = next.1.saturating_sub(new_start);
        if old_count == new_count {
            let interval = (0..old_count)
                .map(|offset| (old_start + offset, new_start + offset))
                .collect::<Vec<_>>();
            let compatible = interval.iter().all(|(old_index, new_index)| {
                !matched_old.contains(old_index)
                    && !matched_new.contains(new_index)
                    && old.kinds[*old_index] == new.kinds[*new_index]
            });
            if compatible {
                for (old, new) in interval {
                    pairs.push((old, new));
                    matched_old.insert(old);
                    matched_new.insert(new);
                }
            }
        }
        if next.0 < old_fingerprints.len() && next.1 < new_fingerprints.len() {
            previous = Some(next);
        }
    }

    // Only blocks that already carry a minted identity have anything to preserve;
    // saving a note must not mint (and so write) identities for every other block.
    let mut transitions = Vec::new();
    for (old, new) in pairs {
        let from = &old_fingerprints[old];
        let to = &new_fingerprints[new];
        if from == to {
            continue;
        }
        let Some(id) = &catalog.identity_for(from)? else {
            continue;
        };
        if catalog
            .identity_for(to)?
            .is_some_and(|existing| existing != *id)
        {
            continue;
        }
        transitions.push((id.clone(), from.clone(), to.clone()));
    }
    catalog.transition_identities(&transitions)
}

fn serialize_patch_value(value: &Value, origin: PropertyOrigin) -> String {
    match (value, origin) {
        (Value::String(s), PropertyOrigin::Line | PropertyOrigin::Span) => s.clone(),
        (Value::String(s), _) => yaml_string(s),
        _ => value.to_string(),
    }
}

/// A YAML scalar for `s`: plain when that reads back as exactly the same string,
/// double-quoted otherwise (empty, reserved words, numbers, `: `, ` #`, links...).
fn yaml_string(s: &str) -> String {
    let special_start = s
        .chars()
        .next()
        .is_none_or(|c| "-?:,[]{}#&*!|>'\"%@`".contains(c));
    let plain_ok = !special_start
        && s == s.trim()
        && !s.contains(['\n', '\r', '\t'])
        && YamlLoader::load_from_str(&format!("v: {s}\n"))
            .ok()
            .and_then(|docs| docs.first().map(|doc| doc["v"].clone()))
            == Some(Yaml::String(s.to_string()));
    if plain_ok {
        s.to_string()
    } else {
        serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
    }
}

fn newline_for(offsets: &SourceOffsetMap) -> &'static str {
    match offsets.dominant_terminator() {
        LineTerminator::Lf => "\n",
        LineTerminator::CrLf => "\r\n",
        LineTerminator::Cr => "\r",
    }
}

fn replace_source_span(
    offsets: &SourceOffsetMap,
    range: std::ops::Range<usize>,
    replacement: &str,
) -> Result<String> {
    offsets
        .apply_source_edit(range, replacement)
        .map_err(|error| {
            Error::UnsafePatch(format!("source span cannot be edited safely: {error}"))
        })
}

pub(crate) fn portable_anchor(fingerprint: &BlockFingerprint, collision: u32) -> Result<String> {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let key = fingerprint.key()?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"notes-app:portable-anchor:v1\0");
    hasher.update(key.as_bytes());
    hasher.update(&collision.to_le_bytes());
    let digest = hasher.finalize();
    let mut output = String::with_capacity(8);
    let mut accumulator = 0u32;
    let mut bits = 0u32;
    for byte in digest.as_bytes().iter().take(5) {
        accumulator = (accumulator << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            output.push(ALPHABET[((accumulator >> bits) & 0x1f) as usize] as char);
        }
    }
    Ok(output)
}

pub(crate) fn unique_portable_anchor(
    fingerprint: &BlockFingerprint,
    analysis: &Analysis,
    target_ordinal: usize,
) -> Result<String> {
    let last_collision = analysis.blocks.len().min(u32::MAX as usize) as u32;
    for collision in 0..=last_collision {
        let candidate = portable_anchor(fingerprint, collision)?;
        if analysis.blocks.iter().enumerate().all(|(ordinal, block)| {
            ordinal == target_ordinal
                || block
                    .anchor
                    .as_deref()
                    .is_none_or(|anchor| !anchor.eq_ignore_ascii_case(&candidate))
        }) {
            return Ok(candidate);
        }
    }
    Err(Error::UnsafePatch(
        "could not find a unique portable block anchor".into(),
    ))
}

fn is_derived_portable_anchor(
    fingerprint: &BlockFingerprint,
    anchor: &str,
    last_collision: u32,
) -> Result<bool> {
    if anchor.len() != 8
        || !anchor
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || (b'2'..=b'7').contains(&byte))
    {
        return Ok(false);
    }
    for collision in 0..=last_collision {
        if portable_anchor(fingerprint, collision)?.eq_ignore_ascii_case(anchor) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Repairs the catalog step if the process stopped after the authored-anchor save. Only
/// an exact match to a deterministic anchor on a unique authored block is evidence.
pub(crate) fn recover_portable_identities(
    catalog: &Catalog,
    analysis: &Analysis,
    fingerprints: &[BlockFingerprint],
    block_ids: &mut [String],
) -> Result<()> {
    let last_collision = analysis.blocks.len().min(u32::MAX as usize) as u32;
    for (ordinal, block) in analysis.blocks.iter().enumerate() {
        let (Some(anchor), Some(fingerprint), Some(block_id)) = (
            block.anchor.as_deref(),
            fingerprints.get(ordinal),
            block_ids.get_mut(ordinal),
        ) else {
            continue;
        };
        if block.anchor_status != Some(AnchorStatus::Primary)
            || !is_derived_portable_anchor(fingerprint, anchor, last_collision)?
        {
            continue;
        }
        let provisional = Catalog::provisional_id(fingerprint)?;
        let canonical = catalog.mint_identity(fingerprint)?;
        catalog.add_alias(&provisional, &canonical)?;
        *block_id = canonical;
    }
    Ok(())
}

/// The 1-based line an authored anchor goes on. For a list item it is the last line of the
/// item's own text, before its first nested item: a nested item is a block of its own, and
/// an anchor on its line would identify the child, not the parent. Every other block uses
/// its last line.
pub(crate) fn anchor_line(source: &str, analysis: &Analysis, block: &Block) -> u32 {
    if block.kind != "list_item" {
        return block.line_end;
    }
    let Some(child_start) = analysis
        .blocks
        .iter()
        .filter(|other| {
            other.ordinal != block.ordinal
                && other.line_start > block.line_start
                && other.line_end <= block.line_end
        })
        .map(|other| other.line_start)
        .min()
    else {
        return block.line_end;
    };
    let lines = line_table(source);
    let mut line = child_start - 1;
    while line > block.line_start
        && lines
            .get(line as usize - 1)
            .is_some_and(|(start, end, _)| source[*start..*end].trim().is_empty())
    {
        line -= 1;
    }
    line
}

fn portable_anchor_edit(
    source: &str,
    offsets: &SourceOffsetMap,
    analysis: &Analysis,
    block: &Block,
    anchor: &str,
) -> Result<String> {
    let lines = line_table(source);
    let line_index = (anchor_line(source, analysis, block) as usize)
        .checked_sub(1)
        .ok_or_else(|| Error::UnsafePatch("target block has no source line".into()))?;
    let (_, line_end, _) = lines
        .get(line_index)
        .copied()
        .ok_or_else(|| Error::UnsafePatch("target block line is outside the source".into()))?;
    let marker = format!("^{anchor}");
    match block.kind {
        "paragraph" | "list_item" => {
            replace_source_span(offsets, line_end..line_end, &format!(" {marker}"))
        }
        "quote" | "callout" | "table" | "code" => {
            let newline = newline_for(offsets);
            // The block's own line terminator stays after the marker, so no blank line is
            // added after it.
            let addition = format!("{newline}{newline}{marker}");
            replace_source_span(offsets, line_end..line_end, &addition)
        }
        "heading" => Err(Error::BlockNotPortable(
            "headings cannot carry authored block anchors".into(),
        )),
        other => Err(Error::BlockNotPortable(format!(
            "blocks of kind '{other}' cannot be made portable"
        ))),
    }
}

fn patch_source(
    source: &str,
    analysis: &Analysis,
    block_ids: &[String],
    metadata: &Metadata,
    target: &PropertyTarget,
    key: &str,
    patch: &PropertyPatch,
) -> Result<String> {
    let offsets = SourceOffsetMap::new(source.as_bytes())
        .map_err(|error| Error::UnsafePatch(format!("source cannot be mapped safely: {error}")))?;
    let matches: Vec<_> = metadata
        .properties
        .iter()
        .filter(|p| {
            p.key.eq_ignore_ascii_case(key)
                && match target {
                    PropertyTarget::File => p.block_id.is_none(),
                    PropertyTarget::Block(id) => p.block_id.as_deref() == Some(id),
                }
        })
        .collect();
    if matches.iter().any(|p| p.conflicted) || matches.len() > 1 {
        return Err(Error::UnsafePatch(format!(
            "property '{key}' has duplicate values in this scope"
        )));
    }
    match (patch, matches.first()) {
        (PropertyPatch::Set(_), None) => Err(Error::UnsafePatch(format!(
            "property '{key}' does not exist in this scope"
        ))),
        (PropertyPatch::Set(value), Some(property)) => {
            if property.value == *value {
                return Ok(source.to_string());
            }
            let span = property.value_span.as_ref().ok_or_else(|| {
                Error::UnsafePatch("this value's formatting cannot be patched safely".into())
            })?;
            let (start, end) = (span.start as usize, span.end as usize);
            let mut serialized = serialize_patch_value(value, property.origin);
            let bytes = source.as_bytes();
            // Blank first line (`key:`, `key: # note`, or `key:` over a block list):
            // keep the colon separated from the value and the comment valid.
            if start > 0 && bytes[start - 1] == b':' {
                serialized.insert(0, ' ');
            }
            if start == end && bytes.get(end) == Some(&b'#') {
                serialized.push(' ');
            }
            replace_source_span(&offsets, start..end, &serialized)
        }
        (PropertyPatch::Add(_), Some(_)) => Err(Error::UnsafePatch(format!(
            "property '{key}' already exists in this scope"
        ))),
        (PropertyPatch::Remove, None) => Ok(source.to_string()),
        (PropertyPatch::Remove, Some(property)) => replace_source_span(
            &offsets,
            property.remove_span.start as usize..property.remove_span.end as usize,
            "",
        ),
        (PropertyPatch::Add(value), None) => {
            let serialized = serialize_patch_value(
                value,
                match target {
                    PropertyTarget::File => PropertyOrigin::Frontmatter,
                    PropertyTarget::Block(_) => PropertyOrigin::Line,
                },
            );
            match target {
                PropertyTarget::File => {
                    let lines = line_table(source);
                    if let Some((_, fm_end)) = frontmatter_bounds(source, &lines) {
                        let newline = newline_for(&offsets);
                        let insert = fm_end;
                        let text = format!("{key}: {serialized}{newline}");
                        replace_source_span(&offsets, insert..insert, &text)
                    } else {
                        let bom = usize::from(source.starts_with('\u{feff}')) * 3;
                        let newline = newline_for(&offsets);
                        let prefix =
                            format!("---{newline}{key}: {serialized}{newline}---{newline}");
                        replace_source_span(&offsets, bom..bom, &prefix)
                    }
                }
                PropertyTarget::Block(id) => {
                    let ordinal = block_ids
                        .iter()
                        .position(|block_id| block_id == id)
                        .ok_or_else(|| {
                            Error::UnsafePatch("target block has no current source range".into())
                        })?;
                    let block = analysis.blocks.get(ordinal).ok_or_else(|| {
                        Error::UnsafePatch("target block has no current source range".into())
                    })?;
                    let newline = newline_for(&offsets);
                    let lines = line_table(source);
                    let mut at = (block.byte_end as usize).min(source.len());
                    let insertion = if block.kind == "heading" {
                        // A heading's properties are the `key:: value` paragraph directly
                        // after it. Add to the end of that paragraph so the existing ones
                        // stay attached; otherwise start one, separated from what follows.
                        let last_property = metadata
                            .properties
                            .iter()
                            .filter(|p| {
                                p.block_id.as_deref() == Some(id.as_str())
                                    && matches!(p.origin, PropertyOrigin::Line)
                            })
                            .map(|p| p.remove_span.start as usize)
                            .max();
                        if let Some(start) = last_property {
                            at = lines
                                .iter()
                                .find(|(line_start, line_end, _)| {
                                    start >= *line_start && start <= *line_end
                                })
                                .map(|(_, line_end, _)| *line_end)
                                .ok_or_else(|| {
                                    Error::UnsafePatch(
                                        "the heading's property line is outside the source".into(),
                                    )
                                })?;
                            format!("{newline}{key}:: {serialized}")
                        } else {
                            let text_follows = lines.get(block.line_end as usize).is_some_and(
                                |(start, end, _)| !source[*start..*end].trim().is_empty(),
                            );
                            if text_follows {
                                format!("{newline}{key}:: {serialized}{newline}")
                            } else {
                                format!("{newline}{key}:: {serialized}")
                            }
                        }
                    } else if block.kind == "list_item"
                        && anchor_line(source, analysis, block) != block.line_end
                    {
                        return Err(Error::UnsafePatch(
                            "this list item has nested items, so a property line would attach to \
                             a nested item"
                                .into(),
                        ));
                    } else {
                        format!("{newline}{key}:: {serialized}")
                    };
                    if !source.is_char_boundary(at) {
                        return Err(Error::UnsafePatch(
                            "target block ends inside a UTF-8 character".into(),
                        ));
                    }
                    replace_source_span(&offsets, at..at, &insertion)
                }
            }
        }
    }
}

/// A committed (or refused) edit. The note is the source of truth, so trouble recording
/// block identities after the write must not hide that the write happened: it is carried
/// here for the caller to report, and the next reconciliation reviews the block instead.
#[derive(Debug)]
pub struct Edit {
    pub outcome: SaveOutcome,
    pub identity_error: Option<Error>,
}

/// Result of making a generated block identity portable in Markdown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PortableEdit {
    Saved {
        revision: Revision,
        /// The authored anchor the block now carries.
        anchor: String,
        already_portable: bool,
        /// Markdown was saved; catalog bookkeeping trouble is a warning, not an error.
        identity_warning: Option<String>,
    },
    Conflict {
        disk: Revision,
    },
}

/// Explicitly normalizes a note to LF while preserving a UTF-8 BOM and all non-newline
/// bytes. The exact source revision is checked before the atomic save.
pub fn normalize_line_endings(vault: &Vault, path: &str, base: &Revision) -> Result<Edit> {
    let file = vault.read_note(path)?;
    if file.revision.hash != base.hash {
        return Ok(Edit {
            outcome: SaveOutcome::Conflict {
                disk: file.revision,
            },
            identity_error: None,
        });
    }
    let source = file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(path.to_string()))?;
    let offsets = SourceOffsetMap::new(source.as_bytes())
        .map_err(|error| Error::UnsafePatch(format!("source cannot be mapped safely: {error}")))?;
    let normalized = offsets.normalize_to_lf();
    let outcome = vault.save_note(path, &normalized, base)?;
    Ok(Edit {
        outcome,
        identity_error: None,
    })
}

/// Adds a deterministic authored anchor to the block identified at `base`. A stale
/// revision never writes Markdown or records an alias. Catalog identity bookkeeping
/// follows the successful Markdown commit.
pub fn make_block_portable(
    vault: &Vault,
    catalog: &Catalog,
    path: &str,
    base: &Revision,
    block_id: &str,
) -> Result<PortableEdit> {
    let file = vault.read_note(path)?;
    if file.revision.hash != base.hash {
        return Ok(PortableEdit::Conflict {
            disk: file.revision,
        });
    }
    let source = file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(path.to_string()))?;
    let offsets = SourceOffsetMap::new(source.as_bytes())
        .map_err(|error| Error::UnsafePatch(format!("source cannot be mapped safely: {error}")))?;
    catalog.refresh()?;
    let analysis = analyze(source);
    let fingerprints = block_fingerprints(path, source, &analysis);
    let raw_ids = catalog.identities_or_provisional(&fingerprints)?;
    let wanted = catalog.resolve_identity(block_id)?;
    let matches = raw_ids
        .iter()
        .enumerate()
        .filter_map(|(ordinal, id)| {
            (catalog.resolve_identity(id).ok().as_deref() == Some(wanted.as_str()))
                .then_some(ordinal)
        })
        .collect::<Vec<_>>();
    let [ordinal] = matches.as_slice() else {
        return Err(if matches.is_empty() {
            Error::BlockGone("the target block is no longer present in this revision".into())
        } else {
            Error::BlockAmbiguous("the target block identity is ambiguous in this note".into())
        });
    };
    let ordinal = *ordinal;
    let block = analysis
        .blocks
        .get(ordinal)
        .ok_or_else(|| Error::BlockGone("the target block is no longer present".into()))?;
    if block.kind == "heading" {
        return Err(Error::BlockNotPortable(
            "headings cannot carry authored block anchors".into(),
        ));
    }
    if let Some(anchor) = block.anchor.as_deref() {
        if block.anchor_status != Some(AnchorStatus::Primary) {
            return Err(Error::DuplicateAnchor(
                "the target block has a duplicate authored anchor".into(),
            ));
        }
        return Ok(PortableEdit::Saved {
            revision: file.revision,
            anchor: anchor.to_string(),
            already_portable: true,
            identity_warning: None,
        });
    }
    let fingerprint = fingerprints
        .get(ordinal)
        .ok_or_else(|| Error::UnsafePatch("the target block fingerprint is missing".into()))?;
    let anchor = unique_portable_anchor(fingerprint, &analysis, ordinal)?;
    let edited = portable_anchor_edit(source, &offsets, &analysis, block, &anchor)?;
    let outcome = vault.save_note(path, &edited, base)?;
    match outcome {
        SaveOutcome::Saved { revision } => {
            let identity_warning = catalog
                .mint_identity(fingerprint)
                .and_then(|canonical| catalog.add_alias(&raw_ids[ordinal], &canonical))
                .err()
                .map(|error| error.to_string());
            Ok(PortableEdit::Saved {
                revision,
                anchor,
                already_portable: false,
                identity_warning,
            })
        }
        SaveOutcome::Conflict { disk } => Ok(PortableEdit::Conflict { disk }),
    }
}

/// Applies one property change to a note after checking its exact Markdown revision.
/// Existing YAML formatting, comments, and all unrelated bytes are preserved.
pub fn patch_property(
    vault: &Vault,
    catalog: &Catalog,
    path: &str,
    base: &Revision,
    target: PropertyTarget,
    key: &str,
    patch: PropertyPatch,
) -> Result<Edit> {
    let file = vault.read_note(path)?;
    if file.revision.hash != base.hash {
        return Ok(Edit {
            outcome: SaveOutcome::Conflict {
                disk: file.revision,
            },
            identity_error: None,
        });
    }
    let source = file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(path.to_string()))?;
    catalog.refresh()?;
    let analysis = analyze(source);
    let fingerprints = block_fingerprints(path, source, &analysis);
    let mut raw_ids = catalog.identities_or_provisional(&fingerprints)?;
    let target_ordinal = match &target {
        PropertyTarget::File => None,
        PropertyTarget::Block(id) => {
            let wanted = catalog.resolve_identity(id)?;
            Some(
                raw_ids
                    .iter()
                    .position(|candidate| {
                        catalog.resolve_identity(candidate).ok().as_deref() == Some(wanted.as_str())
                    })
                    .ok_or_else(|| {
                        Error::UnsafePatch(
                            "the target block is no longer present in this revision".into(),
                        )
                    })?,
            )
        }
    };
    // An edit aimed at one block is the moment that block needs a durable identity.
    if let Some(ordinal) = target_ordinal
        && raw_ids[ordinal].starts_with(crate::catalog::PROVISIONAL_PREFIX)
    {
        raw_ids[ordinal] = catalog.mint_identity(&fingerprints[ordinal])?;
    }
    let block_ids = raw_ids
        .iter()
        .map(|id| catalog.resolve_identity(id))
        .collect::<Result<Vec<_>>>()?;
    let old_fingerprint = target_ordinal.and_then(|i| fingerprints.get(i).cloned());
    let resolved_target = match target_ordinal {
        None => PropertyTarget::File,
        Some(ordinal) => PropertyTarget::Block(block_ids[ordinal].clone()),
    };
    let metadata = extract_properties(source, &analysis, &block_ids);
    let edited = patch_source(
        source,
        &analysis,
        &block_ids,
        &metadata,
        &resolved_target,
        key,
        &patch,
    )?;
    let outcome = vault.save_note(path, &edited, base)?;
    let mut identity_error = None;
    if let (SaveOutcome::Saved { .. }, Some(ordinal), Some(old)) =
        (&outcome, target_ordinal, old_fingerprint)
    {
        let new_analysis = analyze(&edited);
        if let Some(new) = block_fingerprints(path, &edited, &new_analysis).get(ordinal)
            && *new != old
        {
            identity_error = catalog
                .transition_identity(&block_ids[ordinal], &old, new)
                .err();
        }
    }
    Ok(Edit {
        outcome,
        identity_error,
    })
}

/// Toggles only the status character in a task marker such as `[ ]` or `[x]`.
pub fn toggle_task(
    vault: &Vault,
    catalog: &Catalog,
    path: &str,
    base: &Revision,
    block_id: &str,
) -> Result<Edit> {
    let file = vault.read_note(path)?;
    if file.revision.hash != base.hash {
        return Ok(Edit {
            outcome: SaveOutcome::Conflict {
                disk: file.revision,
            },
            identity_error: None,
        });
    }
    let source = file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(path.to_string()))?;
    let offsets = SourceOffsetMap::new(source.as_bytes())
        .map_err(|error| Error::UnsafePatch(format!("source cannot be mapped safely: {error}")))?;
    catalog.refresh()?;
    let analysis = analyze(source);
    let fingerprints = block_fingerprints(path, source, &analysis);
    let ids = catalog.identities_or_provisional(&fingerprints)?;
    let canonical = catalog.resolve_identity(block_id)?;
    let ordinal = ids
        .iter()
        .position(|id| catalog.resolve_identity(id).ok().as_deref() == Some(canonical.as_str()))
        .ok_or_else(|| {
            Error::UnsafePatch("the task is no longer present in this revision".into())
        })?;
    let block = analysis.blocks.get(ordinal).ok_or_else(|| {
        Error::UnsafePatch("the task is no longer present in this revision".into())
    })?;
    let current = block
        .task_status
        .ok_or_else(|| Error::UnsafePatch("the target block is not a task".into()))?;
    let slice = source
        .get(block.byte_start as usize..block.byte_end as usize)
        .ok_or_else(|| Error::UnsafePatch("task byte range is invalid".into()))?;
    let mut marker = None;
    for (start, _) in slice.match_indices('[') {
        let after_open = start + 1;
        let Some(ch) = slice[after_open..].chars().next() else {
            continue;
        };
        let after_char = after_open + ch.len_utf8();
        if slice.as_bytes().get(after_char) == Some(&b']') {
            marker = Some((block.byte_start as usize + after_open, ch));
            break;
        }
    }
    let (status_at, observed) = marker.ok_or_else(|| {
        Error::UnsafePatch("task marker has no safely patchable status character".into())
    })?;
    if observed != current {
        return Err(Error::UnsafePatch(
            "task marker changed since it was parsed".into(),
        ));
    }
    let replacement = if matches!(current, 'x' | 'X') {
        ' '
    } else {
        'x'
    };
    let edited = replace_source_span(
        &offsets,
        status_at..status_at + current.len_utf8(),
        &replacement.to_string(),
    )?;
    let outcome = vault.save_note(path, &edited, base)?;
    let mut identity_error = None;
    if matches!(outcome, SaveOutcome::Saved { .. }) {
        let changed = analyze(&edited);
        if let (Some(old), Some(new)) = (
            fingerprints.get(ordinal),
            block_fingerprints(path, &edited, &changed).get(ordinal),
        ) && old != new
        {
            // A task that was never minted has no durable identity to carry across.
            identity_error = catalog
                .identity_for(old)
                .and_then(|id| match id {
                    Some(id) => catalog.transition_identity(&id, old, new),
                    None => Ok(()),
                })
                .err();
        }
    }
    Ok(Edit {
        outcome,
        identity_error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;
    use crate::vault::Vault;

    fn patched(source: &str, key: &str, patch: PropertyPatch) -> Result<String> {
        let analysis = analyze(source);
        let ids = Vec::new();
        let metadata = extract_properties(source, &analysis, &ids);
        patch_source(
            source,
            &analysis,
            &ids,
            &metadata,
            &PropertyTarget::File,
            key,
            &patch,
        )
    }

    fn front_matter(note: &str) -> Yaml {
        let body = note.strip_prefix("---\n").expect("front matter");
        let end = body.find("\n---").expect("closing fence");
        YamlLoader::load_from_str(&body[..end])
            .unwrap_or_else(|e| panic!("invalid YAML {e:?}: {note:?}"))
            .remove(0)
    }

    #[test]
    fn set_replaces_the_whole_multi_line_value() {
        let cases = [
            "---\ntags:\n  - a\n  - b\nother: 1\n---\nbody\n",
            "---\ntags:\n- a\n- b\nother: 1\n---\nbody\n",
            "---\ntags: |\n  line one\n  line two\nother: 1\n---\nbody\n",
            "---\ntags: >-\n  folded\n  text\nother: 1\n---\nbody\n",
            "---\ntags: [a,\n  b]\nother: 1\n---\nbody\n",
            "---\ntags: \"wrapped\n  quote\"\nother: 1\n---\nbody\n",
            "---\ntags:\n  nested: 1\n  deeper:\n    x: 2\nother: 1\n---\nbody\n",
        ];
        for source in cases {
            let out = patched(
                source,
                "tags",
                PropertyPatch::Set(Value::String("new".into())),
            )
            .unwrap_or_else(|e| panic!("{source:?}: {e}"));
            let yaml = front_matter(&out);
            assert_eq!(yaml["tags"].as_str(), Some("new"), "{out:?}");
            assert_eq!(yaml["other"].as_i64(), Some(1), "{out:?}");
            assert!(out.ends_with("---\nbody\n"), "{out:?}");
        }
    }

    #[test]
    fn remove_takes_every_line_of_the_value() {
        let cases = [
            "---\ntags:\n  - a\n  - b\nother: 1\n---\nbody\n",
            "---\ntags:\n- a\n- b\nother: 1\n---\nbody\n",
            "---\ntags: |\n  one\n\n  two\nother: 1\n---\nbody\n",
            "---\ntags:\n  nested: 1\n  deeper:\n    x: 2\nother: 1\n---\nbody\n",
        ];
        for source in cases {
            let out = patched(source, "tags", PropertyPatch::Remove).unwrap();
            assert_eq!(out, "---\nother: 1\n---\nbody\n", "{source:?}");
        }
    }

    #[test]
    fn multi_line_values_are_read_whole() {
        let source = "---\ntags:\n  - a\n  - b\n---\n";
        let analysis = analyze(source);
        let metadata = extract_properties(source, &analysis, &[]);
        assert_eq!(metadata.properties[0].value, serde_json::json!(["a", "b"]));
    }

    #[test]
    fn set_on_a_blank_value_writes_after_the_colon() {
        let out = patched(
            "---\nstatus:\nother: 1\n---\n",
            "status",
            PropertyPatch::Set(Value::String("done".into())),
        )
        .unwrap();
        assert_eq!(out, "---\nstatus: done\nother: 1\n---\n");
        let out = patched(
            "---\nstatus: # pending\n---\n",
            "status",
            PropertyPatch::Set(Value::String("done".into())),
        )
        .unwrap();
        assert_eq!(front_matter(&out)["status"].as_str(), Some("done"));
    }

    #[test]
    fn strings_are_written_plain_unless_yaml_would_misread_them() {
        let note = |value: &str| {
            patched(
                "---\nk: old\n---\n",
                "k",
                PropertyPatch::Set(Value::String(value.into())),
            )
            .unwrap()
        };
        assert_eq!(note("done"), "---\nk: done\n---\n");
        assert_eq!(note("two words"), "---\nk: two words\n---\n");
        assert_eq!(note("2024-01-31"), "---\nk: 2024-01-31\n---\n");
        for tricky in [
            "",
            "true",
            "No",
            "null",
            "~",
            "42",
            "1.5",
            "0x1f",
            "a: b",
            "a #b",
            "[[Note]]",
            "- x",
            "@at",
            "# h",
            "trailing ",
            " leading",
            "multi\nline",
            "tab\there",
        ] {
            let out = note(tricky);
            assert_eq!(
                front_matter(&out)["k"].as_str(),
                Some(tricky),
                "{tricky:?} -> {out:?}"
            );
        }
    }

    #[test]
    fn setting_the_value_it_already_has_changes_no_bytes() {
        for source in [
            "---\nk: \"quoted\"\n---\n",
            "---\nk: 'single'   # note\n---\n",
            "---\nk: 007\n---\n",
            "---\nk:\n  - a\n---\n",
        ] {
            let analysis = analyze(source);
            let metadata = extract_properties(source, &analysis, &[]);
            let value = metadata.properties[0].value.clone();
            assert_eq!(
                patched(source, "k", PropertyPatch::Set(value)).unwrap(),
                source
            );
        }
    }

    #[test]
    fn extracts_typed_values_and_flags_duplicate_scope_keys() {
        let source = "---\ntitle: Example\ncount: 3\n---\n# H\nstatus:: open\nstatus:: done\nText [priority:: high]";
        let analysis = analyze(source);
        let metadata = extract_properties(
            source,
            &analysis,
            &["id1".into(), "id2".into(), "id3".into(), "id4".into()],
        );
        assert!(
            metadata
                .properties
                .iter()
                .any(|p| p.key == "count" && p.value_type == PropertyType::Number)
        );
        assert!(
            metadata
                .properties
                .iter()
                .filter(|p| p.key == "status")
                .all(|p| p.conflicted)
        );
        assert!(
            metadata
                .properties
                .iter()
                .any(|p| p.origin == PropertyOrigin::Span && p.key == "priority")
        );
    }

    #[test]
    fn schema_match_precedence_and_validation_are_stable() {
        let docs = vec![
            (
                "folder".into(),
                serde_json::json!({"$id":"folder","x-notes":{"match":{"folders":["Library/**"]}},"properties":{"rating":{"type":"integer","minimum":1,"maximum":5}}}),
            ),
            (
                "tag".into(),
                serde_json::json!({"$id":"tag","x-notes":{"match":{"tags":["book"]}},"properties":{"status":{"enum":["read"]}}}),
            ),
            (
                "type".into(),
                serde_json::json!({"$id":"type","x-notes":{"match":{"type":"book"}},"properties":{"status":{"enum":["new"]}}}),
            ),
        ];
        let registry = SchemaRegistry::from_json_documents(docs);
        let mut metadata = Metadata::default();
        metadata.properties.push(ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "type".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::Text,
            value: Value::String("book".into()),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        });
        metadata.properties.push(ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "tags".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::List,
            value: serde_json::json!(["book"]),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        });
        metadata.properties.push(ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "rating".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::Number,
            value: Value::from(8),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        });
        let schema = registry.resolve("Library/One.md", &metadata.properties);
        assert_eq!(schema.matched, vec!["type", "tag", "folder"]);
        assert!(
            registry
                .validate(&schema, &metadata)
                .iter()
                .any(|d| d.code == "property_range")
        );
    }

    #[test]
    fn portable_anchor_format_and_collision_derivation_are_stable() {
        let source = "target\n\nother\n";
        let analysis = analyze(source);
        let fingerprint = block_fingerprints("A.md", source, &analysis)[0].clone();
        let first = portable_anchor(&fingerprint, 0).unwrap();
        assert_eq!(portable_anchor(&fingerprint, 0).unwrap(), first);
        assert_eq!(first.len(), 8);
        assert!(
            first
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ('2'..='7').contains(&ch))
        );

        let with_collision = format!("target\n\nother ^{first}\n");
        let collision_analysis = analyze(&with_collision);
        assert_eq!(
            unique_portable_anchor(&fingerprint, &collision_analysis, 0).unwrap(),
            portable_anchor(&fingerprint, 1).unwrap()
        );
    }

    #[test]
    fn portable_anchor_placement_matches_block_kinds() {
        let cases = [
            ("A paragraph.\n", "paragraph", "A paragraph. ^id\n"),
            ("- [ ] work\n", "list_item", "- [ ] work ^id\n"),
        ];
        for (source, kind, expected) in cases {
            let analysis = analyze(source);
            let block = analysis.blocks.iter().find(|b| b.kind == kind).unwrap();
            let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
            assert_eq!(
                portable_anchor_edit(source, &offsets, &analysis, block, "id").unwrap(),
                expected
            );
        }

        for (source, kind) in [
            ("> quote\n", "quote"),
            ("| A |\n| --- |\n| B |\n", "table"),
            ("```txt\nx\n```\n", "code"),
        ] {
            let analysis = analyze(source);
            let block = analysis.blocks.iter().find(|b| b.kind == kind).unwrap();
            let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
            let edited = portable_anchor_edit(source, &offsets, &analysis, block, "id").unwrap();
            assert!(edited.contains("\n\n^id\n"), "{kind}: {edited:?}");
        }

        let source = "# Heading\n";
        let analysis = analyze(source);
        let block = analysis.blocks.first().unwrap();
        let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
        let refused = portable_anchor_edit(source, &offsets, &analysis, block, "id").unwrap_err();
        assert_eq!(refused.code(), "block_not_portable");
    }

    #[test]
    fn an_anchor_goes_on_the_items_own_line_and_adds_no_blank_lines() {
        // A parent item keeps its anchor off its nested child's line.
        let source = "- item\n  - nested\n- other\n";
        let analysis = analyze(source);
        let parent = analysis
            .blocks
            .iter()
            .find(|b| b.kind == "list_item")
            .unwrap();
        let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
        assert_eq!(
            portable_anchor_edit(source, &offsets, &analysis, parent, "id").unwrap(),
            "- item ^id\n  - nested\n- other\n"
        );
        // Blank lines between an item's text and its child do not take the anchor.
        let source = "- item\n\n  - nested\n";
        let analysis = analyze(source);
        let parent = analysis
            .blocks
            .iter()
            .find(|b| b.kind == "list_item")
            .unwrap();
        let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
        assert_eq!(
            portable_anchor_edit(source, &offsets, &analysis, parent, "id").unwrap(),
            "- item ^id\n\n  - nested\n"
        );
        // A standalone anchor line keeps the block's own terminator: no extra blank line.
        for (source, expected) in [
            ("> quote\n", "> quote\n\n^id\n"),
            ("> quote\n\nNext\n", "> quote\n\n^id\n\nNext\n"),
            ("> quote", "> quote\n\n^id"),
        ] {
            let analysis = analyze(source);
            let block = analysis.blocks.iter().find(|b| b.kind == "quote").unwrap();
            let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
            assert_eq!(
                portable_anchor_edit(source, &offsets, &analysis, block, "id").unwrap(),
                expected
            );
        }
    }

    #[test]
    fn making_a_block_portable_is_revision_checked_and_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("A.md"), "A paragraph.\n").unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let local = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
        let base = vault.read_note("A.md").unwrap();
        let analysis = analyze(base.text().unwrap());
        let fingerprint = block_fingerprints("A.md", base.text().unwrap(), &analysis)[0].clone();
        let block_id = catalog.identities_or_provisional(&[fingerprint]).unwrap()[0].clone();

        let first =
            make_block_portable(&vault, &catalog, "A.md", &base.revision, &block_id).unwrap();
        let PortableEdit::Saved {
            anchor,
            already_portable,
            ..
        } = first
        else {
            panic!("the current revision should save");
        };
        assert!(!already_portable);
        assert_eq!(
            fs::read_to_string(dir.path().join("A.md")).unwrap(),
            format!("A paragraph. ^{anchor}\n")
        );
        assert!(catalog.resolve_identity(&block_id).unwrap() != block_id);

        let after_first_events = catalog.events().len();
        let current = vault.read_note("A.md").unwrap();
        let again =
            make_block_portable(&vault, &catalog, "A.md", &current.revision, &block_id).unwrap();
        assert!(matches!(
            again,
            PortableEdit::Saved {
                already_portable: true,
                anchor: ref found,
                ..
            } if found == &anchor
        ));
        assert_eq!(catalog.events().len(), after_first_events);

        let stale =
            make_block_portable(&vault, &catalog, "A.md", &base.revision, &block_id).unwrap();
        assert!(matches!(stale, PortableEdit::Conflict { .. }));
        assert_eq!(catalog.events().len(), after_first_events);
        assert_eq!(
            fs::read_to_string(dir.path().join("A.md")).unwrap(),
            format!("A paragraph. ^{anchor}\n")
        );
    }

    #[test]
    fn indexing_recovery_links_a_saved_deterministic_anchor_to_its_identity() {
        let dir = tempfile::tempdir().unwrap();
        let local = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
        let original = "A paragraph.\n";
        let original_analysis = analyze(original);
        let fingerprint = block_fingerprints("A.md", original, &original_analysis)[0].clone();
        let anchor = portable_anchor(&fingerprint, 0).unwrap();
        let anchored = format!("A paragraph. ^{anchor}\n");
        let analysis = analyze(&anchored);
        let fingerprints = block_fingerprints("A.md", &anchored, &analysis);
        assert_eq!(fingerprints[0], fingerprint);
        let provisional = Catalog::provisional_id(&fingerprint).unwrap();
        let mut ids = vec![provisional.clone()];

        recover_portable_identities(&catalog, &analysis, &fingerprints, &mut ids).unwrap();

        assert!(!ids[0].starts_with(crate::catalog::PROVISIONAL_PREFIX));
        assert_eq!(catalog.resolve_identity(&provisional).unwrap(), ids[0]);
    }

    #[test]
    fn line_ending_normalization_is_revision_checked_and_keeps_bom() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("A.md"),
            b"\xef\xbb\xbffirst\r\nsecond\rthird\n",
        )
        .unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let base = vault.read_note("A.md").unwrap();
        let edit = normalize_line_endings(&vault, "A.md", &base.revision).unwrap();
        assert!(matches!(edit.outcome, SaveOutcome::Saved { .. }));
        assert_eq!(
            fs::read(dir.path().join("A.md")).unwrap(),
            b"\xef\xbb\xbffirst\nsecond\nthird\n"
        );
        let stale = normalize_line_endings(&vault, "A.md", &base.revision).unwrap();
        assert!(matches!(stale.outcome, SaveOutcome::Conflict { .. }));
    }

    #[test]
    fn patch_changes_only_the_yaml_value_and_rejects_stale_revision() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("A.md"),
            "---\ntitle: 'Old' # keep\n---\nBody",
        )
        .unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let file = vault.read_note("A.md").unwrap();
        let local = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
        let outcome = patch_property(
            &vault,
            &catalog,
            "A.md",
            &file.revision,
            PropertyTarget::File,
            "title",
            PropertyPatch::Set(Value::String("New".into())),
        )
        .unwrap()
        .outcome;
        assert!(matches!(outcome, SaveOutcome::Saved { .. }));
        assert_eq!(
            fs::read_to_string(dir.path().join("A.md")).unwrap(),
            "---\ntitle: New # keep\n---\nBody"
        );
        let stale = patch_property(
            &vault,
            &catalog,
            "A.md",
            &file.revision,
            PropertyTarget::File,
            "title",
            PropertyPatch::Set(Value::String("Again".into())),
        )
        .unwrap()
        .outcome;
        assert!(matches!(stale, SaveOutcome::Conflict { .. }));
    }

    #[test]
    fn property_edits_mint_only_the_block_they_target() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("A.md"),
            "---\ntitle: Old\n---\n# One\n\nfirst\n\n## Two\n\nsecond\n",
        )
        .unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let local = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
        let minted = |catalog: &Catalog| {
            catalog
                .events()
                .iter()
                .filter(|e| e.kind == "identity.mint")
                .map(|e| e.payload["identities"].as_array().unwrap().len())
                .sum::<usize>()
        };

        let base = vault.read_note("A.md").unwrap().revision;
        patch_property(
            &vault,
            &catalog,
            "A.md",
            &base,
            PropertyTarget::File,
            "title",
            PropertyPatch::Set(Value::String("New".into())),
        )
        .unwrap();
        assert_eq!(minted(&catalog), 0, "a note-level edit needs no block IDs");

        let file = vault.read_note("A.md").unwrap();
        let source = file.text().unwrap();
        let analysis = analyze(source);
        let fingerprints = block_fingerprints("A.md", source, &analysis);
        let ids = catalog.identities_or_provisional(&fingerprints).unwrap();
        assert!(ids.iter().all(|id| id.starts_with("provisional:")));
        let second = analysis
            .blocks
            .iter()
            .position(|b| {
                b.kind == "heading" && source[b.byte_start as usize..].starts_with("## Two")
            })
            .unwrap();
        patch_property(
            &vault,
            &catalog,
            "A.md",
            &file.revision,
            PropertyTarget::Block(ids[second].clone()),
            "status",
            PropertyPatch::Add(Value::String("open".into())),
        )
        .unwrap();
        assert_eq!(minted(&catalog), 1, "only the targeted block is minted");
    }

    fn fingerprints_of(path: &str, source: &str) -> Vec<BlockFingerprint> {
        block_fingerprints(path, source, &analyze(source))
    }

    #[test]
    fn fingerprints_ignore_position_but_not_the_section_a_block_sits_in() {
        let source = "# One\n\nshared\n\n## Two\n\nshared\n";
        let before = fingerprints_of("A.md", source);
        let shifted = fingerprints_of("A.md", &format!("intro line\n\nanother line\n\n{source}"));
        // Unrelated lines above move every byte offset but change no existing identity.
        assert_eq!(&shifted[2..], &before[..]);

        let shared = before
            .iter()
            .filter(|f| f.kind == "paragraph")
            .collect::<Vec<_>>();
        assert_eq!(shared.len(), 2);
        assert_eq!(shared[0].content_hash, shared[1].content_hash);
        assert_ne!(shared[0].heading_path, shared[1].heading_path);
        assert_eq!(shared[0].heading_path, ["One"]);
        assert_eq!(shared[1].heading_path, ["One", "Two"]);
        // The sections differ, so neither needs a rank to tell them apart.
        assert_eq!(
            (shared[0].occurrence_rank, shared[1].occurrence_rank),
            (0, 0)
        );
    }

    #[test]
    fn deleting_one_of_two_identical_blocks_does_not_pass_its_identity_to_the_other() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(dir.path(), &dir.path().join("local-device.json")).unwrap();
        let both = "# A\n\nTODO\n\n# B\n\nTODO\n";
        let fingerprints = fingerprints_of("N.md", both);
        let ids = fingerprints
            .iter()
            .map(|f| catalog.mint_identity(f).unwrap())
            .collect::<Vec<_>>();
        let (in_a, in_b) = (ids[1].clone(), ids[3].clone());
        assert_ne!(in_a, in_b);

        // Section A is deleted outside the app: B's block keeps B's identity.
        let remaining = fingerprints_of("N.md", "# B\n\nTODO\n");
        let found = catalog.identities_or_provisional(&remaining).unwrap();
        assert_eq!(found[1], in_b);
        assert_ne!(found[1], in_a);
    }

    #[test]
    fn a_hash_in_a_heading_does_not_split_its_path() {
        let fingerprints = fingerprints_of("N.md", "# C# and F#\n\ntext\n");
        assert_eq!(fingerprints[1].heading_path, ["C# and F#"]);
    }
}
