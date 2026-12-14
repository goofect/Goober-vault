//! Typed Markdown properties, schema matching, and revision-checked byte patches.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::Path;
use std::sync::{LazyLock, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
use unicode_normalization::UnicodeNormalization;
use yaml_rust2::{Yaml, YamlLoader};

use crate::catalog::{BlockFingerprint, Catalog};
use crate::constructors::{ConstructorDefinition, ConstructorSelection, constructor_selection};
use crate::formula::{FormulaData, FormulaEngine, FormulaValue};
use crate::markdown::{Analysis, AnchorStatus, Block, analyze};
use crate::note::{Revision, SaveOutcome};
use crate::source_offset::{LineTerminator, SourceEdit, SourceOffsetMap};
use crate::vault::Vault;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PropertyOrigin {
    Frontmatter,
    Line,
    Span,
    Catalog,
    Virtual,
    Default,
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
    pub source: Option<String>,
    pub severity: Option<DiagnosticSeverity>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Info,
}

/// One vault-wide problem for the W1 diagnostics panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct WorkspaceProblem {
    pub path: String,
    pub code: String,
    pub message: String,
    pub severity: Option<DiagnosticSeverity>,
    pub key: Option<String>,
}

/// Conflicts presented by the vault-global W1 panel. The renderer resolves each item
/// through the existing revision-checked catalog operation or opens the sync copy.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkspaceConflict {
    AppProperty {
        entity: String,
        key: String,
        #[ts(type = "unknown | null")]
        value: Option<Value>,
        present: bool,
        heads: Vec<String>,
    },
    Schema {
        schema_id: String,
        path: String,
        working_hash: Option<String>,
        heads: Vec<String>,
    },
    SyncCopy {
        copy: String,
        original: String,
        provider: String,
    },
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
    /// Origin label for rule-derived, default, or projected values.
    pub source: Option<String>,
    /// `None` denotes the file root.
    pub source_block_id: Option<String>,
    pub origin: PropertyOrigin,
    /// Reserved for the inheritance source. Stage 2 uses only structural inheritance.
    pub axis: Option<String>,
    pub inheritance_depth: u32,
    pub conflicted: bool,
    pub diagnostics: Vec<MetadataDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct InspectorField {
    pub key: String,
    pub value_type: PropertyType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "unknown")]
    pub items: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub relation_cardinality: Option<RelationCardinality>,
    #[ts(type = "unknown[]")]
    pub enum_values: Vec<Value>,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub storage: String,
    pub placement: Option<String>,
    pub widget: Option<String>,
    pub required: bool,
    pub prompt: bool,
    pub computed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RelationCardinality {
    One,
    Many,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PropertyScope {
    pub target: PropertyTarget,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct PropertyInspector {
    pub revision: Revision,
    pub target: PropertyTarget,
    pub breadcrumb: Vec<PropertyScope>,
    pub fields: Vec<InspectorField>,
    pub properties: Vec<EffectiveProperty>,
    /// What a block target itself holds for fields that combine with farther scopes.
    pub local: Vec<EffectiveProperty>,
    pub diagnostics: Vec<SchemaDiagnostic>,
    pub task_statuses: Vec<TaskStatusDefinition>,
    pub transitions: Vec<InspectorTransition>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct InspectorTransition {
    pub schema_id: String,
    pub field: String,
    #[ts(type = "unknown")]
    pub from: Value,
    #[ts(type = "unknown")]
    pub to: Value,
    pub enabled: bool,
    pub guard: Option<String>,
    pub disabled_reason: Option<String>,
    pub require_input: Vec<String>,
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
    // `!unset` is a Notes sentinel, not a YAML tag. Preserve it as ordinary text
    // before the YAML reader can interpret the leading `!` as a tag marker.
    if raw == "!unset" {
        return Value::String(raw.to_string());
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

/// A top-level front matter `key:` line. Unlike `key::` lines, YAML allows quoted keys
/// and punctuation; a key left unread here could be added a second time.
fn split_yaml_key(line: &str) -> Option<(String, usize, usize)> {
    let first = line.chars().next()?;
    let (key, colon) = if matches!(first, '"' | '\'') {
        let mut chars = line.char_indices().skip(1).peekable();
        let close = loop {
            let (i, c) = chars.next()?;
            if c == '\\' && first == '"' {
                chars.next();
            } else if c == first {
                // `''` is an escaped quote inside a single quoted key.
                if first == '\'' && chars.peek().is_some_and(|&(_, next)| next == first) {
                    chars.next();
                } else {
                    break i;
                }
            }
        };
        let colon = close + 1 + line[close + 1..].find(|c: char| !c.is_whitespace())?;
        if !line[colon..].starts_with(':') {
            return None;
        }
        let docs = YamlLoader::load_from_str(&line[..=close]).ok()?;
        (docs.first()?.as_str()?.to_string(), colon)
    } else {
        if "[]{},#&*!|>%@`".contains(first)
            || ["-", "?", ":"].contains(&line.split_whitespace().next()?)
        {
            return None;
        }
        let Some(colon) = line
            .match_indices(':')
            .map(|(i, _)| i)
            .find(|&i| line[i + 1..].chars().next().is_none_or(char::is_whitespace))
        else {
            return split_key_value(line, ":");
        };
        let key = line[..colon].trim();
        if key.contains(" #") {
            return None;
        }
        (key.to_string(), colon)
    };
    let value = &line[colon + 1..];
    let start = line.len() - value.trim_start().len();
    Some((key, start, yaml_value_end(line, start)))
}

/// Bytes taken by indentation and a `- `, `* `, `+ ` or `1. ` list marker; 0 without one.
fn list_marker_len(line: &str) -> usize {
    let rest = line.trim_start();
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let marker = match rest[digits..].chars().next() {
        Some('.' | ')') if digits > 0 => digits + 1,
        Some('-' | '*' | '+') if digits == 0 => 1,
        _ => return 0,
    };
    let after = &rest[marker..];
    if after.starts_with([' ', '\t']) {
        line.len() - after.trim_start().len()
    } else {
        0
    }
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
        // A one-item list spans exactly its item: the item owns what is written there.
        .min_by_key(|b| (b.byte_end - b.byte_start, b.kind == "list"))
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
            let Some((key, value_start, value_end)) = split_yaml_key(line) else {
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
    for (line_index, &(line_start, line_end, after)) in lines.iter().enumerate() {
        if frontmatter.is_some_and(|(_, end)| line_start < end) {
            continue;
        }
        let line = &source[line_start..line_end];
        let marker = list_marker_len(line);
        let Some((key, value_start, value_end)) = split_key_value(&line[marker..], "::") else {
            continue;
        };
        let (value_start, value_end) = (marker + value_start, marker + value_end);
        let block = block_for_offset(analysis, line_start + marker);
        let key_at = line.len() - line[marker..].trim_start().len();
        if analysis.in_code(line_start + key_at) {
            continue;
        }
        let (mut scope_id, mut ordinal) = block_id(block, block_ids);
        // A property-only paragraph immediately after a heading is a heading declaration.
        if let Some(current) = block.filter(|b| b.kind == "paragraph")
            && source
                .get(current.byte_start as usize..current.byte_end as usize)
                .is_some_and(|s| {
                    s.split(['\r', '\n'])
                        .filter(|l| !l.is_empty())
                        .all(|l| split_key_value(l, "::").is_some())
                })
            && let Some(heading) = analysis
                .blocks
                .iter()
                .take(current.ordinal as usize)
                .next_back()
                .filter(|b| b.kind == "heading")
            && heading.line_end.saturating_add(2) >= current.line_start
        {
            (scope_id, ordinal) = block_id(Some(heading), block_ids);
        }
        // A block anchor ending the line is the block's identity, not part of the value.
        let anchor_at = block.and_then(|b| b.anchor.as_deref()).and_then(|anchor| {
            let before = line[..value_end]
                .trim_end()
                .strip_suffix(&format!("^{anchor}"))?;
            before
                .ends_with([' ', '\t'])
                .then(|| before.trim_end().len().max(value_start))
        });
        let value_end = anchor_at.unwrap_or(value_end);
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
            remove_span: {
                // Nested lines hang from the bullet, so it stays when the property goes.
                let indent = |text: &str| text.len() - text.trim_start().len();
                let nests = marker > 0
                    && lines.get(line_index + 1).is_some_and(|&(start, end, _)| {
                        let next = &source[start..end];
                        !next.trim().is_empty() && indent(next) > indent(line)
                    });
                let (start, end) = if anchor_at.is_some() {
                    // Removing the line must leave the anchor on the block: the text
                    // above takes it back, or it stays alone where the property was.
                    let continues = block.is_some_and(|b| {
                        lines
                            .get(b.line_start.saturating_sub(1) as usize)
                            .is_some_and(|&(start, _, _)| start < line_start)
                    });
                    match line_index.checked_sub(1).filter(|_| continues) {
                        Some(previous) => (lines[previous].1, line_start + value_end),
                        None => (line_start + marker, line_start + value_end),
                    }
                } else if nests {
                    (line_start + marker, line_end)
                } else {
                    (line_start, after.max(line_end))
                };
                ByteSpan {
                    start: start as u32,
                    end: end as u32,
                }
            },
            conflicted: false,
        });
        line_property_offsets.push((line_start, line_end));
    }

    for (offset, key, value_start, value_end, full_start, full_end) in span_properties(source, 0) {
        let Some(block) = block_for_offset(analysis, offset) else {
            continue;
        };
        if analysis.in_code(offset) {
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
                source: None,
                severity: None,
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
        // Nested pairs belong to the value: `[key:: [[link]]]`.
        let mut depth = 0usize;
        let Some(end_rel) = bytes[i + 1..].iter().position(|&b| {
            if b == bytes[i] {
                depth += 1;
            } else if b == close {
                if depth == 0 {
                    return true;
                }
                depth -= 1;
            }
            false
        }) else {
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
    pub span: Option<ByteSpan>,
}

fn is_schema_level_diagnostic(diagnostic: &SchemaDiagnostic) -> bool {
    matches!(
        diagnostic.code.as_str(),
        "formula_unavailable_name"
            | "shape_condition_compile"
            | "shape_condition_unavailable_name"
            | "transition_guard_compile"
            | "transition_guard_unavailable_name"
            | "unsupported_schema_keyword_info"
            | "constructor_invalid"
    )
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
            severity: if diagnostic.code.ends_with("_info") {
                SchemaSeverity::Info
            } else {
                SchemaSeverity::Error
            },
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
    pub items: Option<Value>,
    pub relation_cardinality: Option<RelationCardinality>,
    pub enum_values: Vec<Value>,
    pub enum_declared: bool,
    pub const_value: Option<Value>,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub exclusive_minimum: Option<f64>,
    pub exclusive_maximum: Option<f64>,
    pub min_length: Option<u64>,
    pub max_length: Option<u64>,
    pub pattern: Option<String>,
    pub format: Option<String>,
    pub storage: String,
    pub merge: String,
    pub default: Option<Value>,
    pub placement: Option<String>,
    pub auto_link: bool,
    pub canonicalize_aliases: bool,
    pub widget: Option<String>,
    pub mirror: Option<String>,
    pub disambiguate_by: Vec<String>,
    pub relation: bool,
    pub formula: Option<String>,
    pub prompt: bool,
}

impl FieldSchema {
    pub fn enum_values_for_control(&self) -> Vec<Value> {
        match &self.const_value {
            Some(constant) if self.enum_declared => self
                .enum_values
                .iter()
                .filter(|value| *value == constant)
                .cloned()
                .collect(),
            Some(constant) => vec![constant.clone()],
            None => self.enum_values.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ResolvedSchema {
    pub fields: BTreeMap<String, FieldSchema>,
    pub field_order: Vec<String>,
    pub field_sources: BTreeMap<String, String>,
    pub required: HashSet<String>,
    pub matched: Vec<String>,
    pub children_predicate: Option<String>,
    pub(crate) shapes: Vec<(String, Value)>,
    transitions: Vec<(String, Value)>,
    pub diagnostics: Vec<SchemaDiagnostic>,
}

#[derive(Debug, Clone)]
struct SchemaDocument {
    id: String,
    constructor: Option<ConstructorDefinition>,
    constructor_diagnostic: Option<SchemaDiagnostic>,
    unsupported_keywords: Vec<String>,
    selectors: Vec<MatchSelector>,
    extends: Vec<String>,
    inherit_from_declared: bool,
    children_predicate: Option<String>,
    fields: BTreeMap<String, FieldSchema>,
    field_order: Vec<String>,
    required: Vec<String>,
    shapes: Vec<Value>,
    transitions: Vec<Value>,
}

#[derive(Debug, Clone)]
enum MatchSelector {
    Property {
        property: String,
        operator: String,
        value: Option<Value>,
    },
    Tag(String),
    Folder(String),
    All(Vec<MatchSelector>),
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
                Ok(doc) => {
                    if !doc.unsupported_keywords.is_empty() {
                        registry
                            .diagnostics
                            .push(unsupported_schema_keyword_diagnostic(
                                &doc.id,
                                &doc.unsupported_keywords,
                            ));
                    }
                    if let Some(diagnostic) = &doc.constructor_diagnostic {
                        registry.diagnostics.push(diagnostic.clone());
                    }
                    registry.documents.push(doc);
                }
                Err(e) => registry.diagnostics.push(SchemaDiagnostic {
                    code: "invalid_schema".into(),
                    message: e.to_string(),
                    schema_id: path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .map(|stem| stem.strip_suffix(".schema").unwrap_or(stem).to_string()),
                    key: None,
                    span: None,
                }),
            }
        }
        registry.content_hash = hasher.finalize().to_hex().to_string();
        registry.documents.sort_by(|a, b| a.id.cmp(&b.id));
        let predicates = crate::predicates::PredicateRegistry::load(root)
            .map_err(|error| Error::Catalog(error.to_string()))?;
        registry.validate_formula_relation_names(&predicates);
        Ok(registry)
    }

    pub fn constructor_selection(&self, schema_hints: &[String]) -> ConstructorSelection {
        let mut counts = HashMap::<&str, usize>::new();
        for document in &self.documents {
            *counts.entry(&document.id).or_default() += 1;
        }
        let duplicates = counts
            .into_iter()
            .filter_map(|(schema_id, count)| (count > 1).then_some(schema_id))
            .collect::<HashSet<_>>();
        let constructors = self
            .documents
            .iter()
            .filter(|document| !duplicates.contains(document.id.as_str()))
            .filter_map(|document| document.constructor.clone())
            .collect();
        constructor_selection(constructors, schema_hints)
    }

    pub(crate) fn constructor_definition(&self, schema_id: &str) -> Option<&ConstructorDefinition> {
        let mut documents = self
            .documents
            .iter()
            .filter(|document| document.id == schema_id);
        let document = documents.next()?;
        if documents.next().is_some() {
            return None;
        }
        document.constructor.as_ref()
    }

    pub fn from_json_documents(documents: impl IntoIterator<Item = (String, Value)>) -> Self {
        let mut registry = Self::default();
        let mut hasher = blake3::Hasher::new();
        for (id, value) in documents {
            hasher.update(id.as_bytes());
            hasher.update(value.to_string().as_bytes());
            match parse_schema_value(&value, &id) {
                Ok(doc) => {
                    if !doc.unsupported_keywords.is_empty() {
                        registry
                            .diagnostics
                            .push(unsupported_schema_keyword_diagnostic(
                                &doc.id,
                                &doc.unsupported_keywords,
                            ));
                    }
                    if let Some(diagnostic) = &doc.constructor_diagnostic {
                        registry.diagnostics.push(diagnostic.clone());
                    }
                    registry.documents.push(doc);
                }
                Err(e) => registry.diagnostics.push(SchemaDiagnostic {
                    code: "invalid_schema".into(),
                    message: e.to_string(),
                    schema_id: Some(id),
                    key: None,
                    span: None,
                }),
            }
        }
        registry.content_hash = hasher.finalize().to_hex().to_string();
        registry.documents.sort_by(|a, b| a.id.cmp(&b.id));
        registry.validate_formula_relation_names(&crate::predicates::PredicateRegistry::default());
        registry
    }

    /// Every field name declared in a valid schema document, including schemas that do
    /// not currently match a note. Used to distinguish an unknown rule reference from a
    /// known optional field that has no value on a particular note.
    pub(crate) fn declared_property_names(&self) -> BTreeSet<String> {
        self.documents
            .iter()
            .flat_map(|document| {
                let mirrors = document
                    .fields
                    .values()
                    .filter_map(|field| field.mirror.clone());
                document.fields.keys().cloned().chain(mirrors)
            })
            .collect()
    }

    pub fn resolve(&self, path: &str, properties: &[ExtractedProperty]) -> ResolvedSchema {
        self.resolve_with_tags(path, properties, &[])
    }

    pub(crate) fn requires_if_schema_ids(&self) -> Vec<String> {
        self.documents
            .iter()
            .filter(|document| {
                document.shapes.iter().any(|shape| {
                    shape_constraint(shape).is_some_and(|(kind, _)| kind == "requires_if")
                })
            })
            .map(|document| document.id.clone())
            .collect()
    }

    pub fn resolve_with_tags(
        &self,
        path: &str,
        properties: &[ExtractedProperty],
        body_tags: &[String],
    ) -> ResolvedSchema {
        let mut tags: Vec<String> = properties
            .iter()
            .filter(|p| p.block_id.is_none() && p.key.eq_ignore_ascii_case("tags"))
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
        tags.extend(
            body_tags
                .iter()
                .map(|tag| tag.trim_start_matches('#').to_lowercase()),
        );
        tags.sort();
        tags.dedup();
        let mut matches = self
            .documents
            .iter()
            .filter_map(|document| {
                let matching = document
                    .selectors
                    .iter()
                    .filter(|selector| selector_matches(selector, path, properties, &tags))
                    .collect::<Vec<_>>();
                if matching.is_empty() {
                    return None;
                }
                let class = matching
                    .iter()
                    .map(|selector| selector_class(selector))
                    .min()
                    .unwrap_or(3);
                let specificity: SelectorSpecificity = match class {
                    0 => matching
                        .iter()
                        .flat_map(|selector| property_specificities(selector))
                        .min()
                        .unwrap_or_default(),
                    1 => matching
                        .iter()
                        .flat_map(|selector| tag_specificities(selector))
                        .min()
                        .unwrap_or_default(),
                    _ => matching
                        .iter()
                        .flat_map(|selector| folder_specificities(selector, path))
                        .min()
                        .unwrap_or_default(),
                };
                Some((class, specificity, document))
            })
            .collect::<Vec<_>>();
        matches.sort_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then_with(|| left.1.cmp(&right.1))
                .then_with(|| left.2.id.cmp(&right.2.id))
        });
        let ordered = matches.into_iter().map(|(_, _, document)| document);
        let mut resolved = ResolvedSchema::default();
        for doc in ordered {
            let mut composed = ResolvedSchema::default();
            self.compose_document(doc, &mut Vec::new(), &mut HashSet::new(), &mut composed);
            let mut field_keys = composed.field_order.clone();
            for key in composed.fields.keys() {
                if !field_keys.contains(key) {
                    field_keys.push(key.clone());
                }
            }
            for key in field_keys {
                let Some(field) = composed.fields.get(&key).cloned() else {
                    continue;
                };
                if resolved.fields.contains_key(&key) {
                    let previous = resolved
                        .field_sources
                        .get(&key)
                        .cloned()
                        .unwrap_or_else(|| "another schema".into());
                    let source = composed
                        .field_sources
                        .get(&key)
                        .cloned()
                        .unwrap_or_else(|| doc.id.clone());
                    // One declaration reached twice through a shared parent is not a tie.
                    if previous == source {
                        continue;
                    }
                    resolved.diagnostics.push(SchemaDiagnostic {
                        code: "schema_field_tie".into(),
                        message: format!(
                            "Field '{key}' is defined by both '{previous}' and '{source}'; the first match wins."
                        ),
                        schema_id: Some(source),
                        key: Some(key),
                        span: None,
                    });
                } else {
                    resolved.field_sources.insert(
                        key.clone(),
                        composed
                            .field_sources
                            .get(&key)
                            .cloned()
                            .unwrap_or_else(|| doc.id.clone()),
                    );
                    resolved.field_order.push(key.clone());
                    resolved.fields.insert(key, field);
                }
            }
            resolved.required.extend(composed.required);
            if let Some(predicate) = composed.children_predicate {
                if resolved
                    .children_predicate
                    .as_ref()
                    .is_some_and(|existing| existing != &predicate)
                {
                    resolved.diagnostics.push(SchemaDiagnostic {
                        code: "schema_children_tie".into(),
                        message: format!(
                            "Matched schemas bind relational_children to different predicates; '{predicate}' is ignored."
                        ),
                        schema_id: Some(doc.id.clone()),
                        key: None,
                        span: None,
                    });
                } else {
                    resolved.children_predicate = Some(predicate);
                }
            }
            for schema_id in composed.matched {
                if !resolved.matched.contains(&schema_id) {
                    resolved.matched.push(schema_id);
                }
            }
            resolved.shapes.extend(composed.shapes);
            resolved.transitions.extend(composed.transitions);
            resolved.diagnostics.extend(composed.diagnostics);
        }
        // The index accepts only these, so anything else must not reach it.
        for (key, field) in &mut resolved.fields {
            if !matches!(
                field.merge.as_str(),
                "override" | "nearest" | "union" | "intersect" | "min" | "max"
            ) {
                resolved.diagnostics.push(SchemaDiagnostic {
                    code: "unknown_merge_mode".into(),
                    message: format!(
                        "Field '{key}' declares unknown merge mode '{}'; 'override' is used.",
                        field.merge
                    ),
                    schema_id: resolved.field_sources.get(key).cloned(),
                    key: Some(key.clone()),
                    span: None,
                });
                field.merge = "override".into();
            }
        }
        resolved.diagnostics.extend(
            self.diagnostics
                .iter()
                .filter(|diagnostic| !is_schema_level_diagnostic(diagnostic))
                .cloned(),
        );
        resolved
    }

    pub(crate) fn transitions_for_matches(&self, matched_ids: &[String]) -> Vec<(String, Value)> {
        let mut transitions = Vec::new();
        let mut seen = HashSet::new();
        for id in matched_ids {
            let Some(document) = self.documents.iter().find(|document| document.id == *id) else {
                continue;
            };
            let mut composed = ResolvedSchema::default();
            self.compose_document(
                document,
                &mut Vec::new(),
                &mut HashSet::new(),
                &mut composed,
            );
            for (schema_id, transition) in composed.transitions {
                if seen.insert((schema_id.clone(), transition.to_string())) {
                    transitions.push((schema_id, transition));
                }
            }
        }
        transitions
    }

    fn validate_formula_relation_names(
        &mut self,
        predicates: &crate::predicates::PredicateRegistry,
    ) {
        let mut reports = Vec::new();
        let mut seen = HashSet::new();
        for document in self.documents.clone() {
            let mut resolved = ResolvedSchema::default();
            self.compose_document(
                &document,
                &mut Vec::new(),
                &mut HashSet::new(),
                &mut resolved,
            );
            for (key, field) in resolved.fields {
                let Some(source) = field.formula.as_deref() else {
                    continue;
                };
                let source_schema = resolved
                    .field_sources
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| document.id.clone());
                let mut unavailable = Vec::new();
                match crate::formula::FormulaProgram::compile(source) {
                    Ok(program) => {
                        let references = program.relation_references();
                        unavailable.extend(
                            references
                                .predicates
                                .iter()
                                .filter(|predicate| {
                                    !predicates.definitions.contains_key(*predicate)
                                })
                                .cloned(),
                        );
                        if references.relational_children {
                            match resolved.children_predicate.as_deref() {
                                Some(predicate)
                                    if predicates.definitions.contains_key(predicate) => {}
                                Some(predicate) => unavailable.push(predicate.to_string()),
                                None => unavailable.push(
                                    "relational_children has no x-notes.children binding".into(),
                                ),
                            }
                        }
                    }
                    Err(error) => {
                        if let Some(metric) = crate::formula::unknown_metric_name(&error) {
                            unavailable.push(format!("unknown metric {metric}"));
                        }
                    }
                }
                unavailable.sort();
                unavailable.dedup();
                for name in unavailable {
                    if seen.insert((source_schema.clone(), key.clone(), name.clone())) {
                        reports.push(SchemaDiagnostic {
                            code: "formula_unavailable_name".into(),
                            message: format!(
                                "Formula for '{key}' refers to unavailable name '{name}'."
                            ),
                            schema_id: Some(source_schema.clone()),
                            key: Some(key.clone()),
                            span: None,
                        });
                    }
                }
            }
            let mut control_expressions = Vec::<(&str, String, &str)>::new();
            for shape in &document.shapes {
                if let Some(("requires_if", body)) = shape_constraint(shape)
                    && let Some(source) = body.get("when").and_then(Value::as_str)
                {
                    let key = body
                        .get("require")
                        .or_else(|| body.get("fields"))
                        .and_then(Value::as_array)
                        .and_then(|fields| fields.first())
                        .and_then(Value::as_str)
                        .unwrap_or("shape")
                        .to_string();
                    control_expressions.push(("shape_condition", key, source));
                }
            }
            for transition in &document.transitions {
                let key = transition
                    .get("field")
                    .and_then(Value::as_str)
                    .unwrap_or("transition")
                    .to_string();
                for edge in transition
                    .get("edges")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(source) = edge.get("guard").and_then(Value::as_str) {
                        control_expressions.push(("transition_guard", key.clone(), source));
                    }
                }
            }
            for (kind, key, source) in control_expressions {
                let mut unavailable = Vec::new();
                match crate::formula::FormulaProgram::compile(source) {
                    Ok(program) => {
                        let references = program.relation_references();
                        unavailable.extend(
                            references
                                .predicates
                                .iter()
                                .filter(|predicate| {
                                    !predicates.definitions.contains_key(*predicate)
                                })
                                .cloned(),
                        );
                        if references.relational_children {
                            match resolved.children_predicate.as_deref() {
                                Some(predicate)
                                    if predicates.definitions.contains_key(predicate) => {}
                                Some(predicate) => unavailable.push(predicate.to_string()),
                                None => unavailable.push(
                                    "relational_children has no x-notes.children binding".into(),
                                ),
                            }
                        }
                    }
                    Err(error) => {
                        if let Some(metric) = crate::formula::unknown_metric_name(&error) {
                            unavailable.push(format!("unknown metric {metric}"));
                        } else {
                            let code = format!("{kind}_compile");
                            let detail = error.to_string();
                            if seen.insert((document.id.clone(), key.clone(), detail.clone())) {
                                reports.push(SchemaDiagnostic {
                                    code,
                                    message: format!(
                                        "Expression for '{key}' could not compile: {detail}."
                                    ),
                                    schema_id: Some(document.id.clone()),
                                    key: Some(key.clone()),
                                    span: None,
                                });
                            }
                            continue;
                        }
                    }
                }
                unavailable.sort();
                unavailable.dedup();
                for name in unavailable {
                    if seen.insert((document.id.clone(), key.clone(), name.clone())) {
                        reports.push(SchemaDiagnostic {
                            code: format!("{kind}_unavailable_name"),
                            message: format!(
                                "Expression for '{key}' refers to unavailable name '{name}'."
                            ),
                            schema_id: Some(document.id.clone()),
                            key: Some(key.clone()),
                            span: None,
                        });
                    }
                }
            }
        }
        self.diagnostics.extend(reports);
    }

    fn compose_document(
        &self,
        document: &SchemaDocument,
        active: &mut Vec<String>,
        seen: &mut HashSet<String>,
        output: &mut ResolvedSchema,
    ) {
        if active.iter().any(|id| id == &document.id) {
            output.diagnostics.push(SchemaDiagnostic {
                code: "schema_extends_cycle".into(),
                message: format!(
                    "Schema composition contains a cycle through '{}'.",
                    document.id
                ),
                schema_id: Some(document.id.clone()),
                key: None,
                span: None,
            });
            return;
        }
        if !seen.insert(document.id.clone()) {
            return;
        }
        active.push(document.id.clone());
        if document.inherit_from_declared {
            output.diagnostics.push(SchemaDiagnostic {
                code: "inheritance_axis_deferred_info".into(),
                message: "Non-structural inheritance is deferred; this declaration is loaded but ignored.".into(),
                schema_id: Some(document.id.clone()),
                key: None,
                span: None,
            });
        }
        for parent_id in &document.extends {
            if let Some(parent) = self.documents.iter().find(|item| item.id == *parent_id) {
                self.compose_document(parent, active, seen, output);
            } else {
                output.diagnostics.push(SchemaDiagnostic {
                    code: "schema_extends_missing".into(),
                    message: format!(
                        "Schema '{}' extends missing schema '{parent_id}'.",
                        document.id
                    ),
                    schema_id: Some(document.id.clone()),
                    key: None,
                    span: None,
                });
            }
        }
        active.pop();

        for key in &document.field_order {
            if !output.field_order.contains(key) {
                output.field_order.push(key.clone());
            }
        }
        for key in document.fields.keys() {
            if !output.field_order.contains(key) {
                output.field_order.push(key.clone());
            }
        }
        for (key, field) in &document.fields {
            output.fields.insert(key.clone(), field.clone());
            output
                .field_sources
                .insert(key.clone(), document.id.clone());
        }
        output.required.extend(document.required.iter().cloned());
        if document.children_predicate.is_some() {
            output.children_predicate = document.children_predicate.clone();
        }
        output.matched.push(document.id.clone());
        output.shapes.extend(
            document
                .shapes
                .iter()
                .cloned()
                .map(|shape| (document.id.clone(), shape)),
        );
        output.transitions.extend(
            document
                .transitions
                .iter()
                .cloned()
                .map(|transition| (document.id.clone(), transition)),
        );
    }

    pub fn validate(
        &self,
        resolved: &ResolvedSchema,
        metadata: &Metadata,
    ) -> Vec<SchemaDiagnostic> {
        self.validate_with_diagnostic_count(resolved, metadata, 0)
    }

    pub(crate) fn validate_with_diagnostic_count(
        &self,
        resolved: &ResolvedSchema,
        metadata: &Metadata,
        diagnostic_count: usize,
    ) -> Vec<SchemaDiagnostic> {
        let mut out = Vec::new();
        let mut formula_data = FormulaData {
            today: chrono::Local::now().date_naive().to_string(),
            ..FormulaData::default()
        };
        for property in metadata
            .properties
            .iter()
            .filter(|property| property.block_id.is_none())
        {
            formula_data.properties.insert(
                property.key.clone(),
                if property.conflicted || is_unset_value(&property.value) {
                    FormulaValue::Null
                } else {
                    FormulaValue::from_json(&property.value)
                },
            );
        }
        for (key, field) in &resolved.fields {
            if let Some(default) = &field.default {
                formula_data
                    .properties
                    .entry(key.clone())
                    .or_insert_with(|| FormulaValue::from_json(default));
            }
        }
        formula_data.metrics.insert(
            "diagnostic_count".into(),
            FormulaValue::Number(diagnostic_count as f64),
        );
        for required in &resolved.required {
            let asserted = metadata.properties.iter().any(|property| {
                property.block_id.is_none()
                    && property.key.eq_ignore_ascii_case(required)
                    && !property.conflicted
                    && !is_unset_value(&property.value)
            });
            let has_default = resolved
                .fields
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(required))
                .is_some_and(|(_, field)| field.default.is_some());
            if !asserted && !has_default {
                out.push(SchemaDiagnostic {
                    code: "required_property".into(),
                    message: format!("Required property '{required}' is missing."),
                    schema_id: None,
                    key: Some(required.clone()),
                    span: None,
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
                        span: property.value_span.clone(),
                    });
                }
                continue;
            };
            if field.storage != "app"
                && let Some(placement) = field.placement.as_deref()
                && ((property.block_id.is_some() && placement == "frontmatter")
                    || (property.block_id.is_none() && placement == "inline"))
            {
                out.push(SchemaDiagnostic {
                    code: "placement_scope".into(),
                    message: format!(
                        "Property '{}' uses an unrepresentable Markdown placement for this scope.",
                        property.key
                    ),
                    schema_id: resolved.field_sources.get(&property.key).cloned(),
                    key: Some(property.key.clone()),
                    span: property.value_span.clone(),
                });
            }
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
                    span: property.value_span.clone(),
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
                    schema_id: resolved.field_sources.get(&property.key).cloned(),
                    key: Some(property.key.clone()),
                    span: property.value_span.clone(),
                });
            }
            if field.enum_declared && !field.enum_values.contains(&property.value) {
                out.push(SchemaDiagnostic {
                    code: "property_enum".into(),
                    message: format!(
                        "Property '{}' is not one of its allowed values.",
                        property.key
                    ),
                    schema_id: resolved.field_sources.get(&property.key).cloned(),
                    key: Some(property.key.clone()),
                    span: property.value_span.clone(),
                });
            }
            if field
                .const_value
                .as_ref()
                .is_some_and(|constant| constant != &property.value)
            {
                out.push(SchemaDiagnostic {
                    code: "property_const".into(),
                    message: format!(
                        "Property '{}' does not match its declared constant value.",
                        property.key
                    ),
                    schema_id: resolved.field_sources.get(&property.key).cloned(),
                    key: Some(property.key.clone()),
                    span: property.value_span.clone(),
                });
            }
            if let Some(n) = property.value.as_f64()
                && (field.minimum.is_some_and(|min| n < min)
                    || field.maximum.is_some_and(|max| n > max)
                    || field.exclusive_minimum.is_some_and(|min| n <= min)
                    || field.exclusive_maximum.is_some_and(|max| n >= max))
            {
                out.push(SchemaDiagnostic {
                    code: "property_range".into(),
                    message: format!("Property '{}' is outside its allowed range.", property.key),
                    schema_id: resolved.field_sources.get(&property.key).cloned(),
                    key: Some(property.key.clone()),
                    span: property.value_span.clone(),
                });
            }
            if let Some(text) = property.value.as_str() {
                let length = text.chars().count() as u64;
                if field.min_length.is_some_and(|minimum| length < minimum)
                    || field.max_length.is_some_and(|maximum| length > maximum)
                {
                    out.push(SchemaDiagnostic {
                        code: "property_length".into(),
                        message: format!(
                            "Property '{}' is outside its allowed length.",
                            property.key
                        ),
                        schema_id: resolved.field_sources.get(&property.key).cloned(),
                        key: Some(property.key.clone()),
                        span: property.value_span.clone(),
                    });
                }
                if field
                    .pattern
                    .as_deref()
                    .and_then(pattern_regex)
                    .is_some_and(|pattern| !pattern.is_match(text))
                {
                    out.push(SchemaDiagnostic {
                        code: "property_pattern".into(),
                        message: format!(
                            "Property '{}' does not match its declared pattern.",
                            property.key
                        ),
                        schema_id: resolved.field_sources.get(&property.key).cloned(),
                        key: Some(property.key.clone()),
                        span: property.value_span.clone(),
                    });
                }
                if field
                    .format
                    .as_deref()
                    .is_some_and(|format| !matches_format(format, text))
                {
                    out.push(SchemaDiagnostic {
                        code: "property_format".into(),
                        message: format!(
                            "Property '{}' does not match its declared format.",
                            property.key
                        ),
                        schema_id: resolved.field_sources.get(&property.key).cloned(),
                        key: Some(property.key.clone()),
                        span: property.value_span.clone(),
                    });
                }
            }
        }

        for (schema_id, shape) in &resolved.shapes {
            let Some((kind, body)) = shape_constraint(shape) else {
                continue;
            };
            match kind {
                "exactly_one_of" | "mutually_exclusive" => {
                    let fields = shape_fields(body);
                    let present = fields
                        .iter()
                        .filter(|key| schema_field_is_asserted(key, resolved, metadata))
                        .collect::<Vec<_>>();
                    let invalid = if kind == "exactly_one_of" {
                        present.len() != 1
                    } else {
                        present.len() > 1
                    };
                    if invalid {
                        let offenders = if present.is_empty() {
                            fields.first().into_iter().collect::<Vec<_>>()
                        } else {
                            present
                        };
                        for key in offenders {
                            let span = metadata
                                .properties
                                .iter()
                                .find(|property| {
                                    property.block_id.is_none()
                                        && property.key.eq_ignore_ascii_case(key)
                                })
                                .and_then(|property| property.value_span.clone());
                            out.push(SchemaDiagnostic {
                                code: format!("shape_{kind}"),
                                message: if kind == "exactly_one_of" {
                                    format!("Exactly one of {} must be set.", fields.join(", "))
                                } else {
                                    format!(
                                        "These fields cannot be set together: {}.",
                                        fields.join(", ")
                                    )
                                },
                                schema_id: Some(schema_id.clone()),
                                key: Some(key.clone()),
                                span,
                            });
                        }
                    }
                }
                "disjoint_with" => {
                    for disallowed in shape_fields(body) {
                        if resolved
                            .matched
                            .iter()
                            .any(|matched| matched == &disallowed)
                        {
                            out.push(SchemaDiagnostic {
                                code: "shape_disjoint_with".into(),
                                message: format!(
                                    "Schema '{schema_id}' cannot be combined with '{disallowed}'."
                                ),
                                schema_id: Some(schema_id.clone()),
                                key: None,
                                span: None,
                            });
                        }
                    }
                }
                "requires_if" => {}
                _ => {}
            }
        }

        for (schema_id, transition) in &resolved.transitions {
            let Some(field) = transition.get("field").and_then(Value::as_str) else {
                continue;
            };
            let Some(current) = metadata.properties.iter().find(|property| {
                property.block_id.is_none() && property.key.eq_ignore_ascii_case(field)
            }) else {
                continue;
            };
            if current.conflicted || is_unset_value(&current.value) {
                continue;
            }
            let edges = transition.get("edges").and_then(Value::as_array);
            let known_state = edges.into_iter().flatten().any(|edge| {
                edge.get("from") == Some(&current.value) || edge.get("to") == Some(&current.value)
            });
            if !known_state {
                out.push(SchemaDiagnostic {
                    code: "transition_state".into(),
                    message: format!(
                        "Value of '{field}' is outside the declared transition edges."
                    ),
                    schema_id: Some(schema_id.clone()),
                    key: Some(field.to_string()),
                    span: current.value_span.clone(),
                });
            }
        }
        out.extend(self.validate_requires_if_with_data(resolved, metadata, &formula_data));
        out
    }

    pub(crate) fn validate_requires_if_with_data(
        &self,
        resolved: &ResolvedSchema,
        metadata: &Metadata,
        formula_data: &FormulaData,
    ) -> Vec<SchemaDiagnostic> {
        let mut out = Vec::new();
        let mut engine = FormulaEngine::default();
        for (schema_id, shape) in &resolved.shapes {
            let Some(("requires_if", body)) = shape_constraint(shape) else {
                continue;
            };
            let Some(when) = body.get("when").and_then(Value::as_str) else {
                continue;
            };
            if engine.insert("__shape_when", when).is_err()
                || !engine
                    .evaluate("__shape_when", formula_data)
                    .is_ok_and(|result| result.value == FormulaValue::Bool(true))
            {
                continue;
            }
            let fields = body
                .get("require")
                .or_else(|| body.get("fields"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>();
            for key in fields {
                if schema_field_is_asserted(&key, resolved, metadata) {
                    continue;
                }
                let span = metadata
                    .properties
                    .iter()
                    .find(|property| {
                        property.block_id.is_none() && property.key.eq_ignore_ascii_case(&key)
                    })
                    .and_then(|property| property.value_span.clone());
                out.push(SchemaDiagnostic {
                    code: "shape_requires_if".into(),
                    message: format!(
                        "Property '{key}' is required when the declared condition is true."
                    ),
                    schema_id: Some(schema_id.clone()),
                    key: Some(key),
                    span,
                });
            }
        }
        out
    }
}

fn normalized_selector_text(value: &str) -> String {
    value.trim().nfc().collect()
}

fn selector_property_matches(
    property: &str,
    operator: &str,
    expected: Option<&Value>,
    properties: &[ExtractedProperty],
) -> bool {
    let found = properties.iter().filter(|candidate| {
        candidate.block_id.is_none()
            && !candidate.conflicted
            && candidate.key.eq_ignore_ascii_case(property)
    });
    let equal = |left: &Value, right: &Value| match (left.as_str(), right.as_str()) {
        (Some(left), Some(right)) => {
            normalized_selector_text(left) == normalized_selector_text(right)
        }
        _ => left == right,
    };
    match operator {
        "exists" => {
            found.into_iter().next().is_some() == expected.and_then(Value::as_bool).unwrap_or(true)
        }
        "equals" => expected.is_some_and(|expected| {
            found
                .into_iter()
                .any(|candidate| equal(&candidate.value, expected))
        }),
        "in" => expected.and_then(Value::as_array).is_some_and(|expected| {
            found
                .into_iter()
                .any(|candidate| expected.iter().any(|value| equal(&candidate.value, value)))
        }),
        "contains" => expected.is_some_and(|expected| {
            found.into_iter().any(|candidate| match &candidate.value {
                Value::Array(values) => values.iter().any(|value| equal(value, expected)),
                Value::String(text) => expected.as_str().is_some_and(|part| {
                    normalized_selector_text(text).contains(&normalized_selector_text(part))
                }),
                _ => false,
            })
        }),
        _ => false,
    }
}

fn selector_matches(
    selector: &MatchSelector,
    path: &str,
    properties: &[ExtractedProperty],
    tags: &[String],
) -> bool {
    match selector {
        MatchSelector::Property {
            property,
            operator,
            value,
        } => selector_property_matches(property, operator, value.as_ref(), properties),
        MatchSelector::Tag(tag) => {
            let tag = normalized_selector_text(tag.trim_start_matches('#')).to_lowercase();
            tags.iter()
                .any(|candidate| candidate == &tag || candidate.starts_with(&format!("{tag}/")))
        }
        MatchSelector::Folder(folder) => {
            let pattern = if folder.contains('*') || folder.is_empty() {
                folder.clone()
            } else {
                format!("{}/**", folder.trim_end_matches('/'))
            };
            glob_match(&pattern, path)
        }
        MatchSelector::All(items) => {
            !items.is_empty()
                && items
                    .iter()
                    .all(|item| selector_matches(item, path, properties, tags))
        }
    }
}

fn selector_class(selector: &MatchSelector) -> u8 {
    match selector {
        MatchSelector::Property { .. } => 0,
        MatchSelector::Tag(_) => 1,
        MatchSelector::Folder(_) => 2,
        MatchSelector::All(items) => items.iter().map(selector_class).min().unwrap_or(3),
    }
}

type SelectorSpecificity = (usize, usize, String, String);

fn property_specificities(selector: &MatchSelector) -> Vec<SelectorSpecificity> {
    match selector {
        MatchSelector::Property {
            property, value, ..
        } => vec![(
            0,
            0,
            property.clone(),
            value
                .as_ref()
                .map(|value| match value.as_str() {
                    Some(text) => normalized_selector_text(text),
                    None => value.to_string(),
                })
                .unwrap_or_default(),
        )],
        MatchSelector::All(items) => items.iter().flat_map(property_specificities).collect(),
        _ => Vec::new(),
    }
}

/// The selector already matched; only its shape decides the specificity.
fn tag_specificities(selector: &MatchSelector) -> Vec<SelectorSpecificity> {
    match selector {
        MatchSelector::Tag(tag) => vec![(
            0,
            0,
            normalized_selector_text(tag.trim_start_matches('#')).to_lowercase(),
            String::new(),
        )],
        MatchSelector::All(items) => items.iter().flat_map(tag_specificities).collect(),
        _ => Vec::new(),
    }
}

fn folder_specificities(selector: &MatchSelector, path: &str) -> Vec<SelectorSpecificity> {
    match selector {
        MatchSelector::Folder(folder) => {
            let segments = folder.split('/').collect::<Vec<_>>();
            let literal_segments = segments
                .iter()
                .filter(|segment| !segment.contains('*') && !segment.is_empty())
                .count();
            let wildcards = folder.matches('*').count();
            if selector_matches(selector, path, &[], &[]) {
                vec![(
                    usize::MAX - literal_segments,
                    wildcards,
                    String::new(),
                    String::new(),
                )]
            } else {
                Vec::new()
            }
        }
        MatchSelector::All(items) => items
            .iter()
            .flat_map(|item| folder_specificities(item, path))
            .collect(),
        _ => Vec::new(),
    }
}

fn schema_field_is_asserted(key: &str, resolved: &ResolvedSchema, metadata: &Metadata) -> bool {
    let found = metadata
        .properties
        .iter()
        .find(|property| property.block_id.is_none() && property.key.eq_ignore_ascii_case(key));
    if let Some(property) = found {
        return !property.conflicted && !is_unset_value(&property.value);
    }
    resolved
        .fields
        .iter()
        .find(|(field, _)| field.eq_ignore_ascii_case(key))
        .is_some_and(|(_, schema)| schema.default.is_some())
}

pub(crate) fn shape_constraint(shape: &Value) -> Option<(&str, &Value)> {
    let object = shape.as_object()?;
    if let Some(kind) = object
        .get("kind")
        .or_else(|| object.get("constraint"))
        .and_then(Value::as_str)
    {
        return Some((kind, shape));
    }
    [
        "exactly_one_of",
        "mutually_exclusive",
        "requires_if",
        "disjoint_with",
    ]
    .into_iter()
    .find_map(|kind| object.get(kind).map(|body| (kind, body)))
}

fn shape_fields(body: &Value) -> Vec<String> {
    body.as_array()
        .or_else(|| body.get("fields").and_then(Value::as_array))
        .or_else(|| body.get("schemas").and_then(Value::as_array))
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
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
            if depth > 256 || !seen.insert(id.clone()) {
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
    for key in schema.fields.keys() {
        keys.insert(key.to_lowercase(), ());
    }
    let mut out = Vec::new();
    for normalized in keys.keys() {
        let spelling = properties
            .iter()
            .find(|p| p.key.to_lowercase() == *normalized)
            .map(|p| &p.key)
            .or_else(|| {
                schema
                    .fields
                    .keys()
                    .find(|key| key.to_lowercase() == *normalized)
            })
            .unwrap_or(normalized)
            .clone();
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
        let scope_candidates = |scope: &Option<String>| {
            candidates
                .iter()
                .filter(|p| &p.block_id == scope)
                .copied()
                .collect::<Vec<_>>()
        };

        let strategy = field
            .map(|field| field.merge.as_str())
            .unwrap_or("override");
        let mut chosen: Option<(&ExtractedProperty, u32, bool)> = None;
        let mut merged: Option<Value> = None;
        let mut blocked = false;
        let mut cleared = false;
        let combining = matches!(strategy, "union" | "intersect" | "min" | "max");
        let mut skipped: Option<(&ExtractedProperty, u32)> = None;
        let mut misstored = false;
        for (scope, depth) in &scopes {
            let found = scope_candidates(scope);
            if found.is_empty() {
                continue;
            }
            // A value in the undeclared store, alone or beside the declared one, conflicts
            // at this scope only (D32).
            if let Some(&wrong) = found
                .iter()
                .find(|p| (p.origin == PropertyOrigin::Catalog) != (storage == "app"))
            {
                let app = found.iter().find(|p| p.origin == PropertyOrigin::Catalog);
                chosen = Some((app.copied().unwrap_or(wrong), *depth, true));
                misstored = true;
                break;
            }
            if found.len() > 1 || found.iter().any(|p| p.conflicted) {
                // A conflicted scope contributes nothing to a combining mode (D103).
                if combining {
                    skipped.get_or_insert((found[0], *depth));
                    continue;
                }
                chosen = Some((found[0], *depth, true));
                blocked = true;
                break;
            }
            let property = found[0];
            if chosen.is_none() {
                chosen = Some((property, *depth, false));
            }
            if is_unset_value(&property.value) {
                if merged.is_none() {
                    chosen = Some((property, *depth, false));
                }
                cleared = true;
                break;
            }
            match strategy {
                "override" | "nearest" => {
                    merged = Some(property.value.clone());
                    break;
                }
                "union" | "intersect" => {
                    let Some(items) = property.value.as_array() else {
                        chosen = Some((property, *depth, true));
                        blocked = true;
                        break;
                    };
                    if let Some(Value::Array(current)) = merged.as_mut() {
                        if strategy == "union" {
                            for item in items {
                                if !current.contains(item) {
                                    current.push(item.clone());
                                }
                            }
                        } else {
                            current.retain(|item| items.contains(item));
                        }
                    } else {
                        merged = Some(Value::Array(items.clone()));
                    }
                }
                "min" | "max" => {
                    let Some(current) = merged.as_ref() else {
                        merged = Some(property.value.clone());
                        continue;
                    };
                    let Some(ordering) = compare_merge_values(current, &property.value) else {
                        chosen = Some((property, *depth, true));
                        blocked = true;
                        break;
                    };
                    let replace = if strategy == "min" {
                        ordering.is_gt()
                    } else {
                        ordering.is_lt()
                    };
                    if replace {
                        merged = Some(property.value.clone());
                        chosen = Some((property, *depth, false));
                    }
                }
                _ => {
                    chosen = Some((property, *depth, true));
                    blocked = true;
                    break;
                }
            }
        }
        // With nothing left to combine, the conflict still keeps a default from filling in.
        let chosen = chosen.or_else(|| skipped.map(|(property, depth)| (property, depth, true)));
        let Some((property, depth, conflicted)) = chosen else {
            if let Some(field) = field
                && let Some(default) = &field.default
            {
                out.push(EffectiveProperty {
                    key: spelling,
                    value_type: field.value_type.unwrap_or_else(|| property_type(default)),
                    value: Some(default.clone()),
                    source: Some("default".into()),
                    source_block_id: None,
                    origin: PropertyOrigin::Default,
                    axis: None,
                    inheritance_depth: 0,
                    conflicted: false,
                    diagnostics: Vec::new(),
                });
            }
            continue;
        };
        let value = if conflicted {
            None
        } else if merged.is_some() {
            merged
        } else if cleared {
            None
        } else {
            Some(property.value.clone())
        };
        let diagnostics = if misstored {
            let app_only = property.origin == PropertyOrigin::Catalog && field.is_none();
            vec![MetadataDiagnostic {
                code: "storage_conflict".into(),
                message: if app_only {
                    format!("App-only property '{spelling}' has no schema storage declaration.")
                } else {
                    format!("Property '{spelling}' conflicts with its declared storage.")
                },
                block_id: property.block_id.clone(),
                span: property.value_span.clone(),
                source: None,
                severity: None,
            }]
        } else if conflicted {
            vec![MetadataDiagnostic {
                code: if blocked {
                    "property_merge_conflict".into()
                } else {
                    "property_conflict".into()
                },
                message: if blocked {
                    format!(
                        "The '{strategy}' merge cannot combine this value; inheritance is blocked."
                    )
                } else {
                    "Property is conflicted.".into()
                },
                block_id: property.block_id.clone(),
                span: property.value_span.clone(),
                source: None,
                severity: None,
            }]
        } else if let Some((property, _)) = skipped {
            vec![MetadataDiagnostic {
                code: "property_conflict".into(),
                message: "A conflicted scope was left out of the combined value.".into(),
                block_id: property.block_id.clone(),
                span: property.value_span.clone(),
                source: None,
                severity: None,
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
            source: None,
            source_block_id: property.block_id.clone(),
            origin: property.origin,
            axis: (depth > 0).then(|| "structural".to_string()),
            inheritance_depth: depth,
            conflicted,
            diagnostics,
        });
    }
    out
}

fn is_unset_value(value: &Value) -> bool {
    value.as_str() == Some("!unset")
}

fn compare_merge_values(left: &Value, right: &Value) -> Option<std::cmp::Ordering> {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => left.as_f64()?.partial_cmp(&right.as_f64()?),
        (Value::String(left), Value::String(right))
            if is_date(left) && is_date(right) || is_datetime(left) && is_datetime(right) =>
        {
            Some(left.cmp(right))
        }
        _ => None,
    }
}

fn parse_schema(bytes: &[u8], path: &Path) -> Result<SchemaDocument> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|e| Error::Catalog(format!("{}: {e}", path.display())))?;
    let fallback = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("schema");
    let mut document = parse_schema_value(&value, fallback)?;
    if let Some(order) = serde_json::from_slice::<SchemaPropertyOrder>(bytes)
        .ok()
        .and_then(|schema| schema.properties)
    {
        let mut seen = HashSet::new();
        let mut field_order = order
            .0
            .into_iter()
            .filter(|key| document.fields.contains_key(key) && seen.insert(key.clone()))
            .collect::<Vec<_>>();
        field_order.extend(
            document
                .field_order
                .iter()
                .filter(|key| seen.insert((*key).clone()))
                .cloned(),
        );
        document.field_order = field_order;
    }
    Ok(document)
}

#[derive(Deserialize)]
struct SchemaPropertyOrder {
    properties: Option<OrderedPropertyNames>,
}

struct OrderedPropertyNames(Vec<String>);

impl<'de> Deserialize<'de> for OrderedPropertyNames {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct PropertyNamesVisitor;

        impl<'de> serde::de::Visitor<'de> for PropertyNamesVisitor {
            type Value = OrderedPropertyNames;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a schema properties object")
            }

            fn visit_map<M>(self, mut map: M) -> std::result::Result<Self::Value, M::Error>
            where
                M: serde::de::MapAccess<'de>,
            {
                let mut names = Vec::new();
                while let Some(name) = map.next_key::<String>()? {
                    let _: serde::de::IgnoredAny = map.next_value()?;
                    names.push(name);
                }
                Ok(OrderedPropertyNames(names))
            }
        }

        deserializer.deserialize_map(PropertyNamesVisitor)
    }
}

fn parse_schema_value(value: &Value, fallback_id: &str) -> Result<SchemaDocument> {
    let unsupported_keywords = unsupported_schema_keywords(value);
    let id = value
        .get("$id")
        .and_then(Value::as_str)
        .unwrap_or(fallback_id)
        .to_string();
    let notes = value.get("x-notes").and_then(Value::as_object);
    let constructor = ConstructorDefinition::parse(fallback_id, value);
    let constructor_diagnostic = notes
        .is_some_and(|notes| notes.contains_key("constructor") && constructor.is_none())
        .then(|| SchemaDiagnostic {
            code: "constructor_invalid".into(),
            message: "x-notes.constructor needs a non-empty string path; properties must be an object and body a string when present.".into(),
            schema_id: Some(id.clone()),
            key: Some("constructor".into()),
            span: None,
        });
    let selectors = notes
        .and_then(|notes| notes.get("match"))
        .map(parse_match_selectors)
        .unwrap_or_default();
    let inherit_from_declared = notes.is_some_and(|notes| notes.contains_key("inherit_from"));
    let children_predicate = notes
        .and_then(|notes| notes.get("children"))
        .and_then(Value::as_str)
        .map(str::to_string);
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
    // `extends` is an `x-notes` member (5.2); the older top-level spelling still loads.
    let extends = notes
        .and_then(|notes| notes.get("extends"))
        .or_else(|| value.get("extends"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let shapes = notes
        .and_then(|notes| notes.get("shapes"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let transitions = notes
        .and_then(|notes| notes.get("transitions"))
        .map(|transitions| match transitions {
            Value::Array(items) => items.clone(),
            Value::Object(_) => vec![transitions.clone()],
            _ => Vec::new(),
        })
        .unwrap_or_default();
    let mut fields = BTreeMap::new();
    let mut field_order = Vec::new();
    if let Some(properties) = value.get("properties").and_then(Value::as_object) {
        for (key, field) in properties {
            field_order.push(key.clone());
            let notes = field.get("x-notes").and_then(Value::as_object);
            let mut value_type = field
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
            if field.get("type").and_then(Value::as_str) == Some("string")
                && notes
                    .and_then(|notes| notes.get("kind"))
                    .and_then(Value::as_str)
                    == Some("link")
            {
                value_type = Some(PropertyType::Link);
            }
            let relation_cardinality = if notes
                .and_then(|notes| notes.get("kind"))
                .and_then(Value::as_str)
                == Some("link")
            {
                Some(RelationCardinality::One)
            } else if field
                .get("items")
                .and_then(|items| items.get("x-notes"))
                .and_then(|notes| notes.get("kind"))
                .and_then(Value::as_str)
                == Some("link")
            {
                Some(RelationCardinality::Many)
            } else {
                None
            };
            fields.insert(
                key.clone(),
                FieldSchema {
                    value_type,
                    items: field.get("items").cloned(),
                    relation_cardinality,
                    enum_values: field
                        .get("enum")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default(),
                    enum_declared: field.get("enum").is_some(),
                    const_value: field.get("const").cloned(),
                    minimum: field.get("minimum").and_then(Value::as_f64),
                    maximum: field.get("maximum").and_then(Value::as_f64),
                    exclusive_minimum: field.get("exclusiveMinimum").and_then(Value::as_f64),
                    exclusive_maximum: field.get("exclusiveMaximum").and_then(Value::as_f64),
                    min_length: field.get("minLength").and_then(Value::as_u64),
                    max_length: field.get("maxLength").and_then(Value::as_u64),
                    pattern: field
                        .get("pattern")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    format: field
                        .get("format")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    storage: notes
                        .and_then(|o| o.get("storage"))
                        .and_then(Value::as_str)
                        .unwrap_or("markdown")
                        .to_string(),
                    merge: notes.and_then(|o| o.get("merge")).map_or_else(
                        || "override".into(),
                        |mode| {
                            mode.as_str()
                                .map_or_else(|| mode.to_string(), str::to_string)
                        },
                    ),
                    default: field.get("default").cloned(),
                    placement: notes
                        .and_then(|o| o.get("placement"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    auto_link: notes
                        .and_then(|o| o.get("auto_link"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    canonicalize_aliases: notes
                        .and_then(|o| o.get("canonicalize_aliases"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    widget: notes
                        .and_then(|o| o.get("widget"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    mirror: notes
                        .and_then(|o| o.get("mirror"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    disambiguate_by: notes
                        .and_then(|o| o.get("disambiguate_by"))
                        .and_then(Value::as_array)
                        .map(|values| {
                            values
                                .iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default(),
                    relation: notes.and_then(|o| o.get("kind")).and_then(Value::as_str)
                        == Some("link")
                        || field
                            .get("items")
                            .and_then(|items| items.get("x-notes"))
                            .and_then(|notes| notes.get("kind"))
                            .and_then(Value::as_str)
                            == Some("link"),
                    formula: notes
                        .and_then(|o| o.get("formula"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    prompt: notes
                        .and_then(|o| o.get("prompt"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                },
            );
        }
    }
    Ok(SchemaDocument {
        id,
        constructor,
        constructor_diagnostic,
        unsupported_keywords,
        selectors,
        extends,
        inherit_from_declared,
        children_predicate,
        fields,
        field_order,
        required,
        shapes,
        transitions,
    })
}

const SUPPORTED_JSON_SCHEMA_KEYWORDS: &[&str] = &[
    "$schema",
    "$id",
    "title",
    "description",
    "type",
    "enum",
    "const",
    "default",
    "required",
    "properties",
    "items",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "minLength",
    "maxLength",
    "pattern",
    "format",
    "x-notes",
    // Retained for the schema composition form used by the Appendix B examples.
    "extends",
];

/// Compiled `pattern` values, shared because validation runs for every note.
fn pattern_regex(pattern: &str) -> Option<regex::Regex> {
    static CACHE: LazyLock<Mutex<HashMap<String, Option<regex::Regex>>>> =
        LazyLock::new(Default::default);
    CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(pattern.to_string())
        .or_insert_with(|| regex::Regex::new(pattern).ok())
        .clone()
}

/// The D122 formats. A date without the date shape is already a type mismatch.
fn matches_format(format: &str, text: &str) -> bool {
    match format {
        "date" => !is_date(text) || text.parse::<chrono::NaiveDate>().is_ok(),
        // Local times without an offset are valid datetimes here.
        "date-time" => {
            !is_datetime(text)
                || chrono::DateTime::parse_from_rfc3339(text).is_ok()
                || ["%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%M:%S%.f"]
                    .iter()
                    .any(|shape| chrono::NaiveDateTime::parse_from_str(text, shape).is_ok())
        }
        "email" => text.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && !domain.is_empty()
                && !domain.contains('@')
                && !text.chars().any(char::is_whitespace)
        }),
        "uri" => text.split_once(':').is_some_and(|(scheme, _)| {
            scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
                && !text.chars().any(char::is_whitespace)
        }),
        _ => true,
    }
}

fn unsupported_schema_keywords(value: &Value) -> Vec<String> {
    fn visit(value: &Value, unsupported: &mut BTreeSet<String>) {
        let Some(object) = value.as_object() else {
            return;
        };
        for (keyword, value) in object {
            // A pattern this engine cannot compile (look-around, backreferences) is ignored too.
            let unusable =
                keyword == "pattern" && value.as_str().is_some_and(|p| pattern_regex(p).is_none());
            if unusable || !SUPPORTED_JSON_SCHEMA_KEYWORDS.contains(&keyword.as_str()) {
                unsupported.insert(keyword.clone());
                continue;
            }
            match keyword.as_str() {
                "properties" => {
                    if let Some(properties) = value.as_object() {
                        for schema in properties.values() {
                            visit(schema, unsupported);
                        }
                    }
                }
                "items" => visit(value, unsupported),
                _ => {}
            }
        }
    }

    let mut unsupported = BTreeSet::new();
    visit(value, &mut unsupported);
    unsupported.into_iter().collect()
}

fn unsupported_schema_keyword_diagnostic(schema_id: &str, keywords: &[String]) -> SchemaDiagnostic {
    SchemaDiagnostic {
        code: "unsupported_schema_keyword_info".into(),
        message: format!(
            "Unsupported JSON Schema keywords are ignored: {}.",
            keywords.join(", ")
        ),
        schema_id: Some(schema_id.to_string()),
        key: None,
        span: None,
    }
}

fn parse_match_selectors(value: &Value) -> Vec<MatchSelector> {
    let mut selectors = Vec::new();
    if let Some(items) = value.as_array() {
        for item in items {
            let Some(item) = item.as_object() else {
                continue;
            };
            if let Some(property) = item.get("property").and_then(Value::as_str) {
                for operator in ["equals", "in", "contains", "exists"] {
                    if let Some(value) = item.get(operator) {
                        selectors.push(MatchSelector::Property {
                            property: property.to_string(),
                            operator: operator.to_string(),
                            value: Some(value.clone()),
                        });
                        break;
                    }
                }
            } else if let Some(tag) = item.get("tag").and_then(Value::as_str) {
                selectors.push(MatchSelector::Tag(tag.to_string()));
            } else if let Some(folder) = item.get("folder").and_then(Value::as_str) {
                selectors.push(MatchSelector::Folder(folder.to_string()));
            } else if let Some(all) = item.get("all") {
                let children = parse_match_selectors(all);
                if !children.is_empty() {
                    selectors.push(MatchSelector::All(children));
                }
            }
        }
        return selectors;
    }

    // Revision 3 schemas used an object form. Read it generically so a key such as
    // `type` is just a selector named by the schema, not a property name in core code.
    let Some(matching) = value.as_object() else {
        return selectors;
    };
    for (property, expected) in matching {
        match property.as_str() {
            "tags" => {
                if let Some(tags) = expected.as_array() {
                    selectors.extend(
                        tags.iter()
                            .filter_map(Value::as_str)
                            .map(|tag| MatchSelector::Tag(tag.to_string())),
                    );
                }
            }
            "folders" => {
                if let Some(folders) = expected.as_array() {
                    selectors.extend(
                        folders
                            .iter()
                            .filter_map(Value::as_str)
                            .map(|folder| MatchSelector::Folder(folder.to_string())),
                    );
                }
            }
            _ => selectors.push(MatchSelector::Property {
                property: property.clone(),
                operator: "equals".into(),
                value: Some(expected.clone()),
            }),
        }
    }
    selectors
}

fn compatible_type(expected: PropertyType, actual: PropertyType) -> bool {
    expected == actual
        // Membership is checked against the declared values, which may be of any scalar type.
        || (expected == PropertyType::Enum && actual != PropertyType::List)
        || (expected == PropertyType::List && actual == PropertyType::Link)
}

pub(crate) fn glob_match(glob: &str, path: &str) -> bool {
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
        // Iterative wildcard match with single-star backtracking: `*` matches any run of
        // characters within one path segment.
        let (p, s) = (p.as_bytes(), s.as_bytes());
        let (mut pi, mut si) = (0, 0);
        let mut star: Option<(usize, usize)> = None;
        while si < s.len() {
            if pi < p.len() && p[pi] == b'*' {
                star = Some((pi, si));
                pi += 1;
            } else if pi < p.len() && p[pi] == s[si] {
                pi += 1;
                si += 1;
            } else if let Some((star_pi, star_si)) = star {
                pi = star_pi + 1;
                si = star_si + 1;
                star = Some((star_pi, si));
            } else {
                return false;
            }
        }
        p[pi..].iter().all(|byte| *byte == b'*')
    }
    match_parts(&pattern, &parts)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "scope", content = "block_id", rename_all = "snake_case")]
pub enum PropertyTarget {
    File,
    Block(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum PropertyPatch {
    Set(#[ts(type = "unknown")] Value),
    SetListItem(ListItemPatch),
    RemoveListItem(usize),
    Add(#[ts(type = "unknown")] Value),
    Remove,
    Batch(Vec<PropertyPatchEntry>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct PropertyPatchEntry {
    pub key: String,
    pub operation: PropertyPatchOperation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum PropertyPatchOperation {
    Set(#[ts(type = "unknown")] Value),
    Add(#[ts(type = "unknown")] Value),
    SetListItem(ListItemPatch),
    RemoveListItem(usize),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ListItemPatch {
    pub index: usize,
    #[ts(type = "unknown")]
    pub value: Value,
}

pub(crate) fn validate_property_placement(
    storage: &str,
    placement: Option<&str>,
    target: &PropertyTarget,
) -> Result<()> {
    if storage == "app" {
        return Ok(());
    }
    let unrepresentable = matches!(
        (target, placement),
        (PropertyTarget::Block(_), Some("frontmatter")) | (PropertyTarget::File, Some("inline"))
    );
    if unrepresentable {
        return Err(Error::UnsafePatch(
            "the declared Markdown placement cannot represent this property scope".into(),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PropertyStorage {
    Markdown,
    App,
}

/// A value move across scope, storage, or both. Both note revisions are checked before
/// the move starts; app locations also carry their current catalog heads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct PropertyMoveRequest {
    pub source_path: String,
    pub source_revision: Revision,
    pub source_target: PropertyTarget,
    pub source_storage: PropertyStorage,
    pub source_app_revision: Option<Vec<String>>,
    pub destination_path: String,
    pub destination_revision: Revision,
    pub destination_target: PropertyTarget,
    pub destination_storage: PropertyStorage,
    pub destination_app_revision: Option<Vec<String>>,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PropertyMoveOutcome {
    Saved {
        source_revision: Revision,
        destination_revision: Revision,
    },
    Conflict {
        path: String,
        disk: Revision,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatusCounts {
    Open,
    Complete,
    Excluded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TaskStatusDefinition {
    /// One status character, represented as a string in JSON and Host bindings.
    pub character: String,
    pub label: String,
    pub counts: TaskStatusCounts,
}

#[derive(Debug, Clone)]
pub struct TaskStatusMap {
    statuses: BTreeMap<char, TaskStatusDefinition>,
    diagnostics: Vec<String>,
    content_hash: String,
    /// True when `.notes-app/tasks.json` supplied the statuses; false for the code
    /// fallback, under which every character but `x`/`X` is simply open (D53).
    declared: bool,
}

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
        let value = match serde_json::from_slice::<Value>(&bytes) {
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
            let mut identity_text = without_anchor.to_string();
            if block.task_status.is_some()
                && let Some((start, _)) = identity_text.match_indices('[').next()
            {
                let status_start = start + 1;
                if let Some(status) = identity_text[status_start..].chars().next() {
                    let status_end = status_start + status.len_utf8();
                    if identity_text.as_bytes().get(status_end) == Some(&b']') {
                        identity_text.replace_range(status_start..status_end, " ");
                    }
                }
            }
            let headings = block.enclosing_headings.to_vec();
            let base_fingerprint = BlockFingerprint::new(
                path,
                &headings,
                if block.task_status.is_some() {
                    "task"
                } else {
                    block.kind
                },
                &identity_text,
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

/// A scalar inside a list. Every list is YAML, `key::` lines included, so a link or a
/// comma has to be quoted to stay one item.
fn serialize_list_item(value: &Value) -> String {
    match value {
        Value::String(s) if s.contains([',', '[', ']', '{', '}']) => value.to_string(),
        Value::String(s) => yaml_string(s),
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

pub(crate) fn migration_key_yaml_string(s: &str) -> String {
    yaml_string(s)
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

fn list_item_spans(source: &str, span: &ByteSpan) -> Result<Vec<std::ops::Range<usize>>> {
    let start = span.start as usize;
    let end = span.end as usize;
    let raw = source
        .get(start..end)
        .ok_or_else(|| Error::UnsafePatch("list value span is outside the source".into()))?;
    let first_token = line_table(raw)
        .into_iter()
        .find_map(|(line_start, line_end, _)| {
            let line = &raw[line_start..line_end];
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                None
            } else {
                let indent = line.len() - trimmed.len();
                Some((line_start + indent, trimmed))
            }
        });
    let Some((token_start, token)) = first_token else {
        return Err(Error::UnsafePatch("list value has no source items".into()));
    };
    if token.starts_with('[') {
        return flow_list_item_spans(raw, start, token_start);
    }
    block_list_item_spans(raw, start)
}

fn flow_list_has_comment(raw: &str, opening: usize, closing: usize) -> bool {
    let bytes = raw.as_bytes();
    let mut position = opening + 1;
    let mut quote = None;
    let mut escaped = false;
    while position < closing {
        let byte = bytes[position];
        if let Some(active_quote) = quote {
            if active_quote == b'"' && escaped {
                escaped = false;
            } else if active_quote == b'"' && byte == b'\\' {
                escaped = true;
            } else if byte == active_quote {
                if active_quote == b'\'' && bytes.get(position + 1) == Some(&b'\'') {
                    position += 2;
                    continue;
                }
                quote = None;
            }
            position += 1;
            continue;
        }
        if byte == b'#' && (position == 0 || bytes[position - 1].is_ascii_whitespace()) {
            return true;
        }
        if matches!(byte, b'"' | b'\'') {
            quote = Some(byte);
        }
        position += 1;
    }
    false
}

fn append_list_item(
    source: &str,
    offsets: &SourceOffsetMap,
    span: &ByteSpan,
    item_spans: &[std::ops::Range<usize>],
    value: &Value,
) -> Result<String> {
    let start = span.start as usize;
    let end = span.end as usize;
    let raw = source
        .get(start..end)
        .ok_or_else(|| Error::UnsafePatch("list value span is outside the source".into()))?;
    let serialized = serialize_list_item(value);
    let (token_start, token) = line_table(raw)
        .into_iter()
        .find_map(|(line_start, line_end, _)| {
            let line = &raw[line_start..line_end];
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                None
            } else {
                let indent = line.len() - trimmed.len();
                Some((line_start + indent, trimmed))
            }
        })
        .ok_or_else(|| Error::UnsafePatch("list value has no source items".into()))?;

    if token.starts_with('[') {
        let close = raw
            .rfind(']')
            .ok_or_else(|| Error::UnsafePatch("flow list is missing its closing bracket".into()))?;
        if flow_list_has_comment(raw, token_start, close) {
            return Err(Error::UnsafePatch(
                "flow-list comments prevent a safe append".into(),
            ));
        }
        let insertion = if item_spans.is_empty() {
            serialized
        } else {
            let tail_start = item_spans
                .last()
                .map(|range| range.end.saturating_sub(start))
                .unwrap_or(close);
            let tail = raw.get(tail_start..close).ok_or_else(|| {
                Error::UnsafePatch("flow-list item spans do not match the source".into())
            })?;
            if tail.trim_end().ends_with(',') {
                format!(" {serialized}")
            } else {
                format!(", {serialized}")
            }
        };
        return replace_source_span(offsets, (start + close)..(start + close), &insertion);
    }

    let last = item_spans.last().ok_or_else(|| {
        Error::UnsafePatch("an empty block list cannot be appended safely".into())
    })?;
    let last_line_start = last.start.saturating_sub(start);
    let (line_start, line_end, after_line, indent) = line_table(raw)
        .into_iter()
        .find_map(|(line_start, line_end, after_line)| {
            if line_start <= last_line_start && last_line_start <= line_end {
                let line = &raw[line_start..line_end];
                let trimmed = line.trim_start();
                Some((line_start, line_end, after_line, line.len() - trimmed.len()))
            } else {
                None
            }
        })
        .ok_or_else(|| Error::UnsafePatch("list item line cannot be found safely".into()))?;
    let item_line = raw
        .get(line_start..line_end)
        .unwrap_or_default()
        .trim_start();
    if !(item_line == "-" || item_line.starts_with("- ")) {
        return Err(Error::UnsafePatch(
            "list is not a simple YAML sequence".into(),
        ));
    }
    let newline = newline_for(offsets);
    let indentation = " ".repeat(indent);
    let insertion = if after_line == line_end {
        format!("{newline}{indentation}- {serialized}")
    } else {
        format!("{indentation}- {serialized}{newline}")
    };
    let insertion_at = start + after_line;
    replace_source_span(offsets, insertion_at..insertion_at, &insertion)
}

fn remove_list_item(
    source: &str,
    offsets: &SourceOffsetMap,
    span: &ByteSpan,
    item_spans: &[std::ops::Range<usize>],
    index: usize,
) -> Result<String> {
    let start = span.start as usize;
    let end = span.end as usize;
    let raw = source
        .get(start..end)
        .ok_or_else(|| Error::UnsafePatch("list value span is outside the source".into()))?;
    let (token_start, token) = line_table(raw)
        .into_iter()
        .find_map(|(line_start, line_end, _)| {
            let line = &raw[line_start..line_end];
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                None
            } else {
                let indent = line.len() - trimmed.len();
                Some((line_start + indent, trimmed))
            }
        })
        .ok_or_else(|| Error::UnsafePatch("list value has no source items".into()))?;
    let item = item_spans
        .get(index)
        .ok_or_else(|| Error::UnsafePatch(format!("list has no item at index {index}")))?;
    let original = source
        .get(item.clone())
        .ok_or_else(|| Error::UnsafePatch("list item has an invalid source span".into()))?;
    if original.trim_start().starts_with(['&', '!', '*']) {
        return Err(Error::UnsafePatch(
            "anchored, aliased, or tagged list items cannot be removed safely".into(),
        ));
    }

    if token.starts_with('[') {
        let close = raw
            .rfind(']')
            .ok_or_else(|| Error::UnsafePatch("flow list is missing its closing bracket".into()))?;
        if flow_list_has_comment(raw, token_start, close) {
            return Err(Error::UnsafePatch(
                "flow-list comments prevent a safe removal".into(),
            ));
        }
        if item_spans.len() == 1 {
            return replace_source_span(offsets, start..end, "[]");
        }
        let range = if index == 0 {
            item.start..item_spans[1].start
        } else {
            item_spans[index - 1].end..item.end
        };
        return replace_source_span(offsets, range, "");
    }

    let local_item_start = item.start.saturating_sub(start);
    let (line_start, line_end, after_line, indent) = line_table(raw)
        .into_iter()
        .find_map(|(line_start, line_end, after_line)| {
            if line_start <= local_item_start && local_item_start <= line_end {
                let line = &raw[line_start..line_end];
                let trimmed = line.trim_start();
                Some((line_start, line_end, after_line, line.len() - trimmed.len()))
            } else {
                None
            }
        })
        .ok_or_else(|| Error::UnsafePatch("list item line cannot be found safely".into()))?;
    let item_line = raw
        .get(line_start..line_end)
        .unwrap_or_default()
        .trim_start();
    if !(item_line == "-" || item_line.starts_with("- ")) {
        return Err(Error::UnsafePatch(
            "list is not a simple YAML sequence".into(),
        ));
    }
    if item_spans.len() == 1 {
        let terminator = raw.get(line_end..after_line).unwrap_or_default();
        let replacement = format!("{}[]{terminator}", " ".repeat(indent));
        return replace_source_span(
            offsets,
            (start + line_start)..(start + after_line),
            &replacement,
        );
    }
    replace_source_span(offsets, (start + line_start)..(start + after_line), "")
}

fn block_list_item_spans(raw: &str, source_start: usize) -> Result<Vec<std::ops::Range<usize>>> {
    let lines = line_table(raw);
    let first = lines
        .iter()
        .find_map(|&(line_start, line_end, _)| {
            let line = &raw[line_start..line_end];
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                return None;
            }
            let indent = line.len() - trimmed.len();
            (trimmed == "-" || trimmed.starts_with("- ")).then_some((line_start, line_end, indent))
        })
        .ok_or_else(|| Error::UnsafePatch("list is not a simple YAML sequence".into()))?;
    let (_, _, sequence_indent) = first;
    let mut item_spans = Vec::new();
    for &(line_start, line_end, _) in &lines {
        let line = &raw[line_start..line_end];
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - trimmed.len();
        if indent < sequence_indent {
            break;
        }
        if indent > sequence_indent {
            return Err(Error::UnsafePatch(
                "multiline list items cannot be edited safely".into(),
            ));
        }
        let Some(after_dash) = trimmed.strip_prefix('-') else {
            break;
        };
        if !after_dash.is_empty() && !after_dash.starts_with(char::is_whitespace) {
            break;
        }
        let mut value_start = line_start + indent + 1;
        while value_start < line_end
            && raw
                .as_bytes()
                .get(value_start)
                .is_some_and(u8::is_ascii_whitespace)
        {
            value_start += 1;
        }
        let local_start = value_start - line_start;
        if matches!(line.as_bytes().get(local_start), Some(b'|') | Some(b'>')) {
            return Err(Error::UnsafePatch(
                "block scalar list items cannot be edited safely".into(),
            ));
        }
        let local_end = yaml_value_end(line, local_start);
        item_spans.push((source_start + value_start)..(source_start + line_start + local_end));
    }
    Ok(item_spans)
}

fn flow_list_item_spans(
    raw: &str,
    source_start: usize,
    opening: usize,
) -> Result<Vec<std::ops::Range<usize>>> {
    let bytes = raw.as_bytes();
    let mut position = opening + 1;
    let mut spans = Vec::new();
    let mut item_just_finished = false;
    loop {
        while position < bytes.len() {
            if bytes[position].is_ascii_whitespace() {
                position += 1;
            } else if bytes[position] == b'#'
                && (position == 0 || bytes[position - 1].is_ascii_whitespace())
            {
                while position < bytes.len() && !matches!(bytes[position], b'\r' | b'\n') {
                    position += 1;
                }
            } else {
                break;
            }
        }
        match bytes.get(position) {
            Some(b']') => return Ok(spans),
            Some(b',') if item_just_finished => {
                position += 1;
                item_just_finished = false;
                continue;
            }
            Some(b',') => {
                return Err(Error::UnsafePatch(
                    "empty flow-list items cannot be edited safely".into(),
                ));
            }
            Some(_) if item_just_finished => {
                return Err(Error::UnsafePatch(
                    "flow-list item boundaries cannot be identified safely".into(),
                ));
            }
            Some(_) => {}
            None => {
                return Err(Error::UnsafePatch(
                    "flow list is missing its closing bracket".into(),
                ));
            }
        }

        let item_start = position;
        let mut nested = Vec::<u8>::new();
        let mut quote = None;
        let mut escaped = false;
        let mut item_end = None;
        while position < bytes.len() {
            let byte = bytes[position];
            if let Some(active_quote) = quote {
                if active_quote == b'"' && escaped {
                    escaped = false;
                    position += 1;
                    continue;
                }
                if active_quote == b'"' && byte == b'\\' {
                    escaped = true;
                    position += 1;
                    continue;
                }
                if byte == active_quote {
                    if active_quote == b'\'' && bytes.get(position + 1) == Some(&b'\'') {
                        position += 2;
                        continue;
                    }
                    quote = None;
                }
                position += 1;
                continue;
            }
            match byte {
                b'"' | b'\'' => {
                    quote = Some(byte);
                    position += 1;
                }
                b'[' => {
                    nested.push(b']');
                    position += 1;
                }
                b'{' => {
                    nested.push(b'}');
                    position += 1;
                }
                b']' if nested.last() == Some(&b']') => {
                    nested.pop();
                    position += 1;
                }
                b'}' if nested.last() == Some(&b'}') => {
                    nested.pop();
                    position += 1;
                }
                b']' if nested.is_empty() => {
                    item_end = Some(position);
                    break;
                }
                b',' if nested.is_empty() => {
                    item_end = Some(position);
                    break;
                }
                b'#' if nested.is_empty()
                    && (position == item_start || bytes[position - 1].is_ascii_whitespace()) =>
                {
                    item_end = Some(position);
                    while position < bytes.len() && !matches!(bytes[position], b'\r' | b'\n') {
                        position += 1;
                    }
                    break;
                }
                _ => position += 1,
            }
        }
        let end = item_end
            .ok_or_else(|| Error::UnsafePatch("flow-list item has no safe ending".into()))?;
        let mut trimmed_end = end;
        while trimmed_end > item_start && bytes[trimmed_end - 1].is_ascii_whitespace() {
            trimmed_end -= 1;
        }
        if trimmed_end == item_start {
            return Err(Error::UnsafePatch(
                "empty flow-list items cannot be edited safely".into(),
            ));
        }
        spans.push((source_start + item_start)..(source_start + trimmed_end));
        item_just_finished = true;
    }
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
            let mut addition = format!("{newline}{newline}{marker}");
            // Text directly below would join the marker's paragraph, so keep them apart.
            if lines
                .get(line_index + 1)
                .is_some_and(|&(start, end, _)| !source[start..end].trim().is_empty())
            {
                addition.push_str(newline);
            }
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
    if let PropertyPatch::Batch(entries) = patch {
        if !matches!(target, PropertyTarget::File) || entries.is_empty() {
            return Err(Error::UnsafePatch(
                "a property batch must contain file-level edits".into(),
            ));
        }
        let mut current = source.to_string();
        for entry in entries {
            let analysis = analyze(&current);
            let metadata = extract_properties(&current, &analysis, block_ids);
            if entry.key.trim().is_empty() {
                return Err(Error::UnsafePatch(
                    "a property batch contains an empty key".into(),
                ));
            }
            let operation = match &entry.operation {
                PropertyPatchOperation::Set(value) => PropertyPatch::Set(value.clone()),
                PropertyPatchOperation::Add(value) => PropertyPatch::Add(value.clone()),
                PropertyPatchOperation::SetListItem(item) => {
                    PropertyPatch::SetListItem(item.clone())
                }
                PropertyPatchOperation::RemoveListItem(index) => {
                    PropertyPatch::RemoveListItem(*index)
                }
            };
            current = patch_source(
                &current, &analysis, block_ids, &metadata, target, &entry.key, &operation,
            )?;
        }
        return Ok(current);
    }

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
        (PropertyPatch::SetListItem(_), None) => Err(Error::UnsafePatch(format!(
            "property '{key}' does not exist in this scope"
        ))),
        (PropertyPatch::SetListItem(item), Some(property)) => {
            let items = property
                .value
                .as_array()
                .ok_or_else(|| Error::UnsafePatch(format!("property '{key}' is not a list")))?;
            if item.index > items.len() {
                return Err(Error::UnsafePatch(format!(
                    "property '{key}' has no item at index {}",
                    item.index
                )));
            }
            if !(item.value.is_null()
                || item.value.is_string()
                || item.value.is_number()
                || item.value.is_boolean())
            {
                return Err(Error::UnsafePatch(
                    "inspector list items must stay scalar values".into(),
                ));
            }
            let span = property.value_span.as_ref().ok_or_else(|| {
                Error::UnsafePatch("this list's formatting cannot be patched safely".into())
            })?;
            let item_spans = list_item_spans(source, span)?;
            if item_spans.len() != items.len() {
                return Err(Error::UnsafePatch(
                    "list item source spans do not match the parsed list".into(),
                ));
            }
            if item.index == items.len() {
                return append_list_item(source, &offsets, span, &item_spans, &item.value);
            }
            let current = items.get(item.index).ok_or_else(|| {
                Error::UnsafePatch(format!(
                    "property '{key}' has no item at index {}",
                    item.index
                ))
            })?;
            if current == &item.value {
                return Ok(source.to_string());
            }
            if !current.is_null()
                && !(current.is_string() || current.is_number() || current.is_boolean())
            {
                return Err(Error::UnsafePatch(
                    "nested list items cannot be edited by the inspector".into(),
                ));
            }
            let range = item_spans.get(item.index).ok_or_else(|| {
                Error::UnsafePatch("this list item has no safe source span".into())
            })?;
            let original = source.get(range.clone()).ok_or_else(|| {
                Error::UnsafePatch("this list item has an invalid source span".into())
            })?;
            if original.trim_start().starts_with('&') || original.trim_start().starts_with('!') {
                return Err(Error::UnsafePatch(
                    "anchored or tagged list items cannot be edited safely".into(),
                ));
            }
            let mut serialized = serialize_list_item(&item.value);
            if range.start > 0 && source.as_bytes().get(range.start - 1) == Some(&b'-') {
                serialized.insert(0, ' ');
            }
            replace_source_span(&offsets, range.clone(), &serialized)
        }
        (PropertyPatch::RemoveListItem(_), None) => Err(Error::UnsafePatch(format!(
            "property '{key}' does not exist in this scope"
        ))),
        (PropertyPatch::RemoveListItem(index), Some(property)) => {
            let items = property
                .value
                .as_array()
                .ok_or_else(|| Error::UnsafePatch(format!("property '{key}' is not a list")))?;
            if *index >= items.len() {
                return Err(Error::UnsafePatch(format!(
                    "property '{key}' has no item at index {index}"
                )));
            }
            let span = property.value_span.as_ref().ok_or_else(|| {
                Error::UnsafePatch("this list's formatting cannot be patched safely".into())
            })?;
            let item_spans = list_item_spans(source, span)?;
            if item_spans.len() != items.len() {
                return Err(Error::UnsafePatch(
                    "list item source spans do not match the parsed list".into(),
                ));
            }
            remove_list_item(source, &offsets, span, &item_spans, *index)
        }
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
            // `#` starts a comment and `^` a block anchor: both need the space.
            if start == end && matches!(bytes.get(end), Some(b'#' | b'^')) {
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
                        let text = format!("{}: {serialized}{newline}", yaml_string(key));
                        replace_source_span(&offsets, insert..insert, &text)
                    } else {
                        let bom = usize::from(source.starts_with('\u{feff}')) * 3;
                        let newline = newline_for(&offsets);
                        let prefix = format!(
                            "---{newline}{}: {serialized}{newline}---{newline}",
                            yaml_string(key)
                        );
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
                    let refused = || {
                        Error::UnsafePatch(format!(
                            "a property line added here would not belong to this {}",
                            block.kind
                        ))
                    };
                    // After a table, HTML or a list the line joins something else.
                    if !matches!(
                        block.kind,
                        "heading" | "paragraph" | "list_item" | "quote" | "callout" | "footnote"
                    ) {
                        return Err(refused());
                    }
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
                            .filter_map(|p| p.value_span.as_ref().map(|span| span.start as usize))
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
                    // An anchor stays the last token of its block (D142), so the new line goes
                    // before one that ends it. A heading's own line keeps its anchor.
                    let from = block
                        .anchor
                        .as_deref()
                        .filter(|_| block.kind != "heading")
                        .and_then(|anchor| {
                            let text = source[..at].trim_end_matches([' ', '\t']);
                            let before = text.strip_suffix(&format!("^{anchor}"))?;
                            before
                                .ends_with([' ', '\t'])
                                .then(|| before.trim_end_matches([' ', '\t']).len())
                        })
                        .unwrap_or(at);
                    let insertion = format!("{insertion}{}", &source[from..at]);
                    let patched = replace_source_span(&offsets, from..at, &insertion)?;
                    // A nested fence, or a key that lines cannot spell, leaves it unread.
                    let analysis = analyze(&patched);
                    if !extract_properties(&patched, &analysis, block_ids)
                        .properties
                        .iter()
                        .any(|p| p.block_id.as_ref() == Some(id) && p.key.eq_ignore_ascii_case(key))
                    {
                        return Err(refused());
                    }
                    Ok(patched)
                }
            }
        }
        (PropertyPatch::Batch(_), _) => Err(Error::UnsafePatch(
            "nested property batches are not supported".into(),
        )),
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
    let prepared =
        prepare_property_patch_source(vault.root(), catalog, path, source, &target, key, &patch)?;
    let outcome = vault.save_note(path, &prepared.text, base)?;
    let mut identity_error = None;
    if let (SaveOutcome::Saved { .. }, Some((block_id, ordinal, old))) =
        (&outcome, prepared.identity)
    {
        let new_analysis = analyze(&prepared.text);
        if let Some(new) = block_fingerprints(path, &prepared.text, &new_analysis).get(ordinal)
            && *new != old
        {
            identity_error = catalog.transition_identity(&block_id, &old, new).err();
        }
    }
    Ok(Edit {
        outcome,
        identity_error,
    })
}

/// Prepares the same revision-checked property patch for an open editor session. The
/// returned coordinates apply to the supplied LF editor document; writing still goes
/// through `save_note_edits`, which checks the base revision and maps them to exact bytes.
#[allow(clippy::too_many_arguments)]
pub fn preview_property_patch(
    vault: &Vault,
    catalog: &Catalog,
    path: &str,
    base: &Revision,
    source: &str,
    target: PropertyTarget,
    key: &str,
    patch: PropertyPatch,
) -> Result<Option<Vec<SourceEdit>>> {
    let file = vault.read_note(path)?;
    if file.revision.hash != base.hash {
        return Ok(None);
    }
    catalog.refresh()?;
    let prepared =
        prepare_property_patch_source(vault.root(), catalog, path, source, &target, key, &patch)?;
    Ok(Some(
        single_editor_edit(source, &prepared.text).map_or_else(Vec::new, |edit| vec![edit]),
    ))
}

/// Exact post-patch text for a revision-checked internal transaction. The caller can
/// journal its expected hash before the write, so a retry distinguishes the app's own
/// destination write from a later external edit.
pub(crate) fn preview_property_patch_text(
    vault: &Vault,
    catalog: &Catalog,
    path: &str,
    base: &Revision,
    target: PropertyTarget,
    key: &str,
    patch: PropertyPatch,
) -> Result<Option<String>> {
    let file = vault.read_note(path)?;
    if file.revision.hash != base.hash {
        return Ok(None);
    }
    let source = file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(path.to_string()))?;
    catalog.refresh()?;
    let prepared =
        prepare_property_patch_source(vault.root(), catalog, path, source, &target, key, &patch)?;
    Ok(Some(prepared.text))
}

struct PreparedPropertyPatch {
    text: String,
    identity: Option<(String, usize, BlockFingerprint)>,
}

fn prepare_property_patch_source(
    vault_root: &Path,
    catalog: &Catalog,
    path: &str,
    source: &str,
    target: &PropertyTarget,
    key: &str,
    patch: &PropertyPatch,
) -> Result<PreparedPropertyPatch> {
    if let PropertyPatch::Batch(entries) = patch {
        if !matches!(target, PropertyTarget::File) || entries.is_empty() {
            return Err(Error::UnsafePatch(
                "a property batch must contain file-level edits".into(),
            ));
        }
        if entries.iter().any(|entry| entry.key.trim().is_empty()) {
            return Err(Error::UnsafePatch(
                "a property batch contains an empty key".into(),
            ));
        }
    }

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
    let validation_metadata = extract_properties(source, &analysis, &raw_ids);
    let body_tags = analysis
        .tags
        .iter()
        .map(|tag| tag.name.clone())
        .collect::<Vec<_>>();
    let schemas = SchemaRegistry::load(vault_root)?;
    let resolved = schemas.resolve_with_tags(path, &validation_metadata.properties, &body_tags);
    if let PropertyPatch::Batch(entries) = patch {
        let derivations = crate::derivations::DerivationRegistry::load(vault_root);
        let derived_fields = derivations
            .rules
            .iter()
            .flat_map(|rule| rule.set.keys())
            .collect::<Vec<_>>();
        for entry in entries {
            let field = resolved
                .fields
                .iter()
                .find_map(|(field_key, field)| {
                    field_key.eq_ignore_ascii_case(&entry.key).then_some(field)
                })
                .ok_or_else(|| {
                    Error::UnsafePatch(format!(
                        "property '{}' is not declared by the matching schema",
                        entry.key
                    ))
                })?;
            if field.formula.is_some()
                || derived_fields
                    .iter()
                    .any(|key| key.eq_ignore_ascii_case(&entry.key))
                || field.storage != "markdown"
            {
                return Err(Error::UnsafePatch(format!(
                    "property '{}' cannot be included in a Markdown property batch",
                    entry.key
                )));
            }
            validate_property_placement(&field.storage, field.placement.as_deref(), target)?;
        }
    } else if let Some(field) = resolved
        .fields
        .iter()
        .find_map(|(field_key, field)| field_key.eq_ignore_ascii_case(key).then_some(field))
    {
        validate_property_placement(&field.storage, field.placement.as_deref(), target)?;
    }
    // An edit aimed at one block is the moment that block needs a durable identity.
    if let Some(ordinal) = target_ordinal
        && raw_ids[ordinal].starts_with(crate::catalog::PROVISIONAL_PREFIX)
    {
        let provisional = raw_ids[ordinal].clone();
        let canonical = catalog.mint_identity(&fingerprints[ordinal])?;
        catalog.add_alias(&provisional, &canonical)?;
        raw_ids[ordinal] = canonical;
    }
    let block_ids = raw_ids
        .iter()
        .map(|id| catalog.resolve_identity(id))
        .collect::<Result<Vec<_>>>()?;
    let identity = target_ordinal.and_then(|ordinal| {
        fingerprints
            .get(ordinal)
            .cloned()
            .map(|old| (block_ids[ordinal].clone(), ordinal, old))
    });
    let resolved_target = match target_ordinal {
        None => PropertyTarget::File,
        Some(ordinal) => PropertyTarget::Block(block_ids[ordinal].clone()),
    };
    let metadata = extract_properties(source, &analysis, &block_ids);
    let text = patch_source(
        source,
        &analysis,
        &block_ids,
        &metadata,
        &resolved_target,
        key,
        patch,
    )?;
    Ok(PreparedPropertyPatch { text, identity })
}

/// Prepares one migration property patch without minting block identities or writing a
/// note. The migration runner journals the resulting text before its revision-checked save.
pub(crate) fn migration_property_patch_text(
    catalog: &Catalog,
    _path: &str,
    source: &str,
    ids: &[String],
    target: PropertyTarget,
    key: &str,
    patch: PropertyPatch,
) -> Result<String> {
    let analysis = analyze(source);
    let block_ids = ids
        .iter()
        .map(|id| catalog.resolve_identity(id))
        .collect::<Result<Vec<_>>>()?;
    let target = match target {
        PropertyTarget::File => PropertyTarget::File,
        PropertyTarget::Block(id) => {
            let wanted = catalog.resolve_identity(&id)?;
            let ordinal = block_ids
                .iter()
                .position(|candidate| candidate == &wanted)
                .ok_or_else(|| Error::BlockGone("the target block is no longer present".into()))?;
            PropertyTarget::Block(block_ids[ordinal].clone())
        }
    };
    let metadata = extract_properties(source, &analysis, &block_ids);
    patch_source(
        source, &analysis, &block_ids, &metadata, &target, key, &patch,
    )
}

fn single_editor_edit(before: &str, after: &str) -> Option<SourceEdit> {
    if before == after {
        return None;
    }
    let left: Vec<char> = before.chars().collect();
    let right: Vec<char> = after.chars().collect();
    let mut prefix = 0;
    while prefix < left.len() && prefix < right.len() && left[prefix] == right[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < left.len() - prefix
        && suffix < right.len() - prefix
        && left[left.len() - suffix - 1] == right[right.len() - suffix - 1]
    {
        suffix += 1;
    }
    let from = left[..prefix]
        .iter()
        .map(|ch| ch.len_utf16())
        .sum::<usize>();
    let to = before.encode_utf16().count()
        - left[left.len() - suffix..]
            .iter()
            .map(|ch| ch.len_utf16())
            .sum::<usize>();
    Some(SourceEdit {
        from: u32::try_from(from).ok()?,
        to: u32::try_from(to).ok()?,
        insert: right[prefix..right.len() - suffix].iter().collect(),
    })
}

/// Toggles only the status character in a task marker such as `[ ]` or `[x]`.
pub fn toggle_task(
    vault: &Vault,
    catalog: &Catalog,
    path: &str,
    base: &Revision,
    block_id: &str,
    statuses: &TaskStatusMap,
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
    let replacement = if statuses.is_complete(current) {
        ' '
    } else {
        statuses.complete_character().ok_or_else(|| {
            Error::UnsafePatch("no complete task status is declared in tasks.json".into())
        })?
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

    #[test]
    fn glob_segments_backtrack_to_the_last_suffix_match() {
        assert!(glob_match("*.md", "a.md.md"));
        assert!(glob_match("notes/*-draft*.md", "notes/x-draft-2-draft.md"));
        assert!(glob_match("Group/**", "Group/a/b.md"));
        assert!(glob_match("a*b", "ab"));
        assert!(!glob_match("a*b", "abc"));
        assert!(!glob_match("*.md", "a/b.md"));
        assert!(!glob_match("Group", "Group/a.md"));
    }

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

    #[test]
    fn inline_span_brackets_are_balanced() {
        for (source, value) in [
            ("[group:: [[Beta]]]\n", "[[Beta]]"),
            ("(group:: a (b) c)\n", "a (b) c"),
        ] {
            let metadata = extract_properties(source, &analyze(source), &[]);
            assert_eq!(metadata.properties[0].value, Value::String(value.into()));
            let span = metadata.properties[0].value_span.as_ref().unwrap();
            assert_eq!(&source[span.start as usize..span.end as usize], value);
        }
    }

    #[test]
    fn list_marker_is_not_part_of_a_line_property_key() {
        let source = "- due:: x\n  - owner:: y\n1. group:: z\n";
        let analysis = analyze(source);
        let ids = (0..analysis.blocks.len())
            .map(|i| format!("b{i}"))
            .collect::<Vec<_>>();
        let metadata = extract_properties(source, &analysis, &ids);
        let keys = metadata
            .properties
            .iter()
            .map(|p| p.key.as_str())
            .collect::<Vec<_>>();
        assert_eq!(keys, ["due", "owner", "group"]);
        let blocks = metadata
            .properties
            .iter()
            .map(|p| analysis.blocks[p.block_ordinal.unwrap() as usize].line_start)
            .collect::<Vec<_>>();
        assert_eq!(blocks, [1, 2, 3], "each item owns its own line");

        // Removing a property keeps the bullet that nested items hang from.
        let target = PropertyTarget::Block(metadata.properties[0].block_id.clone().unwrap());
        let patch = PropertyPatch::Remove;
        let output = patch_source(source, &analysis, &ids, &metadata, &target, "due", &patch);
        assert_eq!(output.unwrap(), "- \n  - owner:: y\n1. group:: z\n");
    }

    #[test]
    fn quoted_and_punctuated_front_matter_keys_are_visible() {
        let source = "---\n\"my key\": a\n'it''s': b\na.b: c\n---\n";
        let metadata = extract_properties(source, &analyze(source), &[]);
        let keys = metadata
            .properties
            .iter()
            .map(|p| p.key.as_str())
            .collect::<Vec<_>>();
        assert_eq!(keys, ["my key", "it's", "a.b"]);
        for key in keys {
            let add = PropertyPatch::Add(Value::String("z".into()));
            assert!(
                patched(source, key, add).is_err(),
                "{key} would be duplicated"
            );
        }
    }

    #[test]
    fn code_creates_no_properties() {
        for source in [
            "- item\n\n  ```\n  key:: v\n  [other:: v]\n  ```\n",
            "- ```\n  key:: v\n  ```\n",
            "> ```\n> [key:: v]\n> ```\n",
            "Text `[key:: v]` here.\n",
            "- a\n  - nested `(key:: v)` here\n",
            "> quoted `[key:: v]`\n",
            "Text `open\nkey:: v\nclose` end.\n",
            "| a |\n| - |\n| `[key:: v]` |\n",
        ] {
            let metadata = extract_properties(source, &analyze(source), &[]);
            assert!(metadata.properties.is_empty(), "{source:?}");
        }
        // Code in a value or beside a property does not hide it.
        let source = "key:: `v`\n\n`x` [other:: y]\n";
        let metadata = extract_properties(source, &analyze(source), &[]);
        assert_eq!(metadata.properties.len(), 2);
    }

    #[test]
    fn a_list_wrapper_is_not_a_property_scope() {
        let source = "# Alpha\n\n- due:: x\n";
        let analysis = analyze(source);
        let ids = (0..analysis.blocks.len())
            .map(|i| format!("b{i}"))
            .collect::<Vec<_>>();
        let metadata = extract_properties(source, &analysis, &ids);
        let owner = &analysis.blocks[metadata.properties[0].block_ordinal.unwrap() as usize];
        assert_eq!(owner.kind, "list_item");
        let parent = &analysis.blocks[owner.parent_ordinal.unwrap() as usize];
        assert_eq!(parent.kind, "heading");
    }

    #[test]
    fn a_list_item_is_written_so_it_reads_back_as_itself() {
        for source in [
            "- a\n  key:: [\"[[Alpha]]\"]\n",
            "---\nkey: [\"[[Alpha]]\"]\n---\n",
        ] {
            for (index, item) in [(1, "[[Beta]]"), (1, "a, b"), (0, "[[Beta]]")] {
                let analysis = analyze(source);
                let ids = (0..analysis.blocks.len())
                    .map(|i| format!("b{i}"))
                    .collect::<Vec<_>>();
                let metadata = extract_properties(source, &analysis, &ids);
                let target = metadata.properties[0]
                    .block_id
                    .clone()
                    .map_or(PropertyTarget::File, PropertyTarget::Block);
                let patch = PropertyPatch::SetListItem(ListItemPatch {
                    index,
                    value: Value::from(item),
                });
                let output =
                    patch_source(source, &analysis, &ids, &metadata, &target, "key", &patch)
                        .unwrap();
                let value =
                    &extract_properties(&output, &analyze(&output), &[]).properties[0].value;
                assert_eq!(value[index], Value::from(item), "{output:?}");
            }
        }
    }

    #[test]
    fn property_batch_updates_multiple_root_fields_as_one_patch() {
        let source = "---\nstatus: Alpha # keep\n---\nBody\n";
        let output = patched(
            source,
            "",
            PropertyPatch::Batch(vec![
                PropertyPatchEntry {
                    key: "status".into(),
                    operation: PropertyPatchOperation::Set(Value::String("Bravo".into())),
                },
                PropertyPatchEntry {
                    key: "owner".into(),
                    operation: PropertyPatchOperation::Add(Value::String("Alpha".into())),
                },
            ]),
        )
        .unwrap();
        assert_eq!(
            output,
            "---\nstatus: Bravo # keep\nowner: Alpha\n---\nBody\n"
        );

        let rejected = patched(
            source,
            "",
            PropertyPatch::Batch(vec![
                PropertyPatchEntry {
                    key: "owner".into(),
                    operation: PropertyPatchOperation::Add(Value::String("Alpha".into())),
                },
                PropertyPatchEntry {
                    key: "status".into(),
                    operation: PropertyPatchOperation::Add(Value::String("Bravo".into())),
                },
            ]),
        );
        assert!(rejected.is_err(), "a failing entry rejects the whole batch");
    }

    #[test]
    fn property_batch_preserves_untouched_list_item_text() {
        let source = "---\nentries:\n  - first # keep first\n  - untouched # keep this\n  - removed\n---\nBody\n";
        let output = patched(
            source,
            "",
            PropertyPatch::Batch(vec![
                PropertyPatchEntry {
                    key: "entries".into(),
                    operation: PropertyPatchOperation::SetListItem(ListItemPatch {
                        index: 0,
                        value: Value::String("changed".into()),
                    }),
                },
                PropertyPatchEntry {
                    key: "entries".into(),
                    operation: PropertyPatchOperation::SetListItem(ListItemPatch {
                        index: 3,
                        value: Value::String("added".into()),
                    }),
                },
                PropertyPatchEntry {
                    key: "entries".into(),
                    operation: PropertyPatchOperation::RemoveListItem(2),
                },
            ]),
        )
        .unwrap();

        assert_eq!(
            output,
            "---\nentries:\n  - changed # keep first\n  - untouched # keep this\n  - added\n---\nBody\n"
        );
    }

    fn front_matter(note: &str) -> Yaml {
        let body = note.strip_prefix("---\n").expect("front matter");
        let end = body.find("\n---").expect("closing fence");
        YamlLoader::load_from_str(&body[..end])
            .unwrap_or_else(|e| panic!("invalid YAML {e:?}: {note:?}"))
            .remove(0)
    }

    fn extracted(
        block_id: Option<&str>,
        key: &str,
        value: Value,
        value_type: PropertyType,
    ) -> ExtractedProperty {
        ExtractedProperty {
            block_id: block_id.map(str::to_string),
            block_ordinal: None,
            key: key.into(),
            origin: if block_id.is_some() {
                PropertyOrigin::Line
            } else {
                PropertyOrigin::Frontmatter
            },
            value_type,
            value,
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        }
    }

    fn schema_with_field(key: &str, field: Value) -> ResolvedSchema {
        let mut fields = serde_json::Map::new();
        fields.insert(key.to_string(), field);
        SchemaRegistry::from_json_documents([(
            "rule".into(),
            serde_json::json!({
                "$id":"rule",
                "x-notes":{"match":[{"folder":"**"}]},
                "properties": Value::Object(fields)
            }),
        )])
        .resolve("A.md", &[])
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
            "---\nfield_state:\nother: 1\n---\n",
            "field_state",
            PropertyPatch::Set(Value::String("done".into())),
        )
        .unwrap();
        assert_eq!(out, "---\nfield_state: done\nother: 1\n---\n");
        let out = patched(
            "---\nfield_state: # pending\n---\n",
            "field_state",
            PropertyPatch::Set(Value::String("done".into())),
        )
        .unwrap();
        assert_eq!(front_matter(&out)["field_state"].as_str(), Some("done"));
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
    fn setting_one_flow_list_item_preserves_every_other_byte_and_type() {
        let source =
            "---\nentries: [\"keep as written\", old, true] # keep list note\n---\nBody.\n";
        let changed = patched(
            source,
            "entries",
            PropertyPatch::SetListItem(ListItemPatch {
                index: 1,
                value: Value::from(3),
            }),
        )
        .expect("a flow-list scalar can be patched by its item span");
        assert_eq!(
            changed,
            "---\nentries: [\"keep as written\", 3, true] # keep list note\n---\nBody.\n"
        );
        assert_eq!(front_matter(&changed)["entries"][1].as_i64(), Some(3));
    }

    #[test]
    fn setting_one_block_list_item_preserves_other_items_and_inline_comments() {
        let source = "---\nentries:\n  - \"[[Alpha]]\"\n  - old # keep item note\n---\nBody.\n";
        let changed = patched(
            source,
            "entries",
            PropertyPatch::SetListItem(ListItemPatch {
                index: 1,
                value: Value::String("[[Bravo]]".into()),
            }),
        )
        .expect("a block-list scalar can be patched by its item span");
        assert_eq!(
            changed,
            "---\nentries:\n  - \"[[Alpha]]\"\n  - \"[[Bravo]]\" # keep item note\n---\nBody.\n"
        );
        assert_eq!(
            front_matter(&changed)["entries"][1].as_str(),
            Some("[[Bravo]]")
        );
    }

    #[test]
    fn list_item_patch_rejects_an_invalid_index_without_changing_the_source() {
        let source = "---\nentries: [one, two]\n---\nBody.\n";
        assert!(
            patched(
                source,
                "entries",
                PropertyPatch::SetListItem(ListItemPatch {
                    index: 3,
                    value: Value::String("three".into()),
                }),
            )
            .is_err()
        );
        assert_eq!(
            patched(
                source,
                "entries",
                PropertyPatch::SetListItem(ListItemPatch {
                    index: 0,
                    value: Value::String("one".into()),
                })
            )
            .unwrap(),
            source
        );
    }

    #[test]
    fn list_item_patch_appends_to_a_flow_list_without_rewriting_existing_items() {
        let source = "---\nentries: [\"keep as written\", old] # keep list note\n---\nBody.\n";
        let changed = patched(
            source,
            "entries",
            PropertyPatch::SetListItem(ListItemPatch {
                index: 2,
                value: Value::String("next".into()),
            }),
        )
        .expect("an item at the list length is appended by its source span");
        assert_eq!(
            changed,
            "---\nentries: [\"keep as written\", old, next] # keep list note\n---\nBody.\n"
        );
        assert_eq!(
            front_matter(&changed)["entries"][0].as_str(),
            Some("keep as written")
        );
        assert_eq!(front_matter(&changed)["entries"][2].as_str(), Some("next"));
    }

    #[test]
    fn list_item_patch_appends_when_a_quoted_item_contains_a_hash() {
        let source = "---\nentries: [\"keep # as text\", old]\n---\nBody.\n";
        let changed = patched(
            source,
            "entries",
            PropertyPatch::SetListItem(ListItemPatch {
                index: 2,
                value: Value::String("next".into()),
            }),
        )
        .expect("a hash inside a quoted item is not a YAML comment");
        assert_eq!(
            changed,
            "---\nentries: [\"keep # as text\", old, next]\n---\nBody.\n"
        );
    }

    #[test]
    fn list_item_patch_appends_to_an_empty_flow_list() {
        let source = "---\nentries: []\n---\nBody.\n";
        let changed = patched(
            source,
            "entries",
            PropertyPatch::SetListItem(ListItemPatch {
                index: 0,
                value: Value::from(4),
            }),
        )
        .expect("the first list item can be added without replacing its property line");
        assert_eq!(changed, "---\nentries: [4]\n---\nBody.\n");
    }

    #[test]
    fn list_item_patch_appends_to_a_block_list_and_preserves_existing_text() {
        let source =
            "---\nentries:\n  - \"keep as written\"\n  - old # keep item note\n---\nBody.\n";
        let changed = patched(
            source,
            "entries",
            PropertyPatch::SetListItem(ListItemPatch {
                index: 2,
                value: Value::from(4),
            }),
        )
        .expect("a block-list item is inserted after the last source line");
        assert_eq!(
            changed,
            "---\nentries:\n  - \"keep as written\"\n  - old # keep item note\n  - 4\n---\nBody.\n"
        );
    }

    #[test]
    fn list_item_patch_uses_the_source_line_ending_when_appending_to_a_block_list() {
        let source = "---\r\nentries:\r\n  - old\r\n---\r\nBody.\r\n";
        let changed = patched(
            source,
            "entries",
            PropertyPatch::SetListItem(ListItemPatch {
                index: 1,
                value: Value::String("next".into()),
            }),
        )
        .expect("new block items use the file's dominant line ending");
        assert_eq!(
            changed,
            "---\r\nentries:\r\n  - old\r\n  - next\r\n---\r\nBody.\r\n"
        );
    }

    #[test]
    fn list_item_patch_refuses_a_flow_list_with_comments_when_appending() {
        let source = "---\nentries: [one, # keep this note\n  two]\n---\nBody.\n";
        assert!(
            patched(
                source,
                "entries",
                PropertyPatch::SetListItem(ListItemPatch {
                    index: 2,
                    value: Value::String("next".into()),
                }),
            )
            .is_err()
        );
        assert_eq!(
            source,
            "---\nentries: [one, # keep this note\n  two]\n---\nBody.\n"
        );
    }

    #[test]
    fn list_item_removal_preserves_other_flow_items_byte_for_byte() {
        let source =
            "---\nentries: [\"keep as written\", old, true] # keep list note\n---\nBody.\n";
        let changed = patched(source, "entries", PropertyPatch::RemoveListItem(1))
            .expect("one flow-list item can be removed by its source span");
        assert_eq!(
            changed,
            "---\nentries: [\"keep as written\", true] # keep list note\n---\nBody.\n"
        );
    }

    #[test]
    fn list_item_removal_preserves_other_block_items_and_removes_its_inline_comment() {
        let source = "---\nentries:\n  - \"keep as written\"\n  - old # remove with this item\n  - true\n---\nBody.\n";
        let changed = patched(source, "entries", PropertyPatch::RemoveListItem(1))
            .expect("a block-list row and its inline comment are removed together");
        assert_eq!(
            changed,
            "---\nentries:\n  - \"keep as written\"\n  - true\n---\nBody.\n"
        );
    }

    #[test]
    fn removing_the_last_block_item_keeps_an_empty_list_value() {
        let source = "---\nentries:\n  - old # remove this item\n---\nBody.\n";
        let changed = patched(source, "entries", PropertyPatch::RemoveListItem(0))
            .expect("the final block item becomes an explicit empty list");
        assert_eq!(changed, "---\nentries:\n  []\n---\nBody.\n");
        assert!(
            front_matter(&changed)["entries"]
                .as_vec()
                .is_some_and(Vec::is_empty)
        );
    }

    #[test]
    fn list_item_removal_refuses_flow_comments_and_anchored_items() {
        for (source, key) in [
            (
                "---\nentries: [one, # keep this note\n  two]\n---\n",
                "entries",
            ),
            ("---\nentries: [&base old, *base]\n---\n", "entries"),
        ] {
            assert!(patched(source, key, PropertyPatch::RemoveListItem(0)).is_err());
        }
    }

    #[test]
    fn list_item_patch_refuses_to_remove_a_shared_anchor() {
        let source = "---\nentries: [&base old, *base]\n---\nBody.\n";
        assert!(
            patched(
                source,
                "entries",
                PropertyPatch::SetListItem(ListItemPatch {
                    index: 0,
                    value: Value::String("new".into()),
                }),
            )
            .is_err()
        );
    }

    #[test]
    fn frontmatter_span_patching_preserves_the_d46_lossless_yaml_corpus() {
        let source = "---\n# keep this comment\ntarget: old # keep inline comment\nquoted: \"keep quoting\"\nflow: {first: one, second: two}\nbase: &base anchored\nalias: *base\ncustom: !custom tagged\n\nother: last\n---\nBody stays byte-for-byte.\n";
        let no_op = patched(
            source,
            "target",
            PropertyPatch::Set(Value::String("old".into())),
        )
        .expect("no-op patch remains safe");
        assert_eq!(no_op, source);

        let changed = patched(
            source,
            "target",
            PropertyPatch::Set(Value::String("replacement".into())),
        )
        .expect("a scalar value span can be patched without serializing the document");
        assert_eq!(
            changed,
            source.replacen("target: old", "target: replacement", 1)
        );
        for preserved in [
            "# keep this comment",
            "# keep inline comment",
            "quoted: \"keep quoting\"",
            "flow: {first: one, second: two}",
            "base: &base anchored",
            "alias: *base",
            "custom: !custom tagged",
            "\n\nother: last",
            "Body stays byte-for-byte.",
        ] {
            assert!(
                changed.contains(preserved),
                "lost corpus bytes: {preserved}"
            );
        }
    }

    #[test]
    fn extracts_typed_values_and_flags_duplicate_scope_keys() {
        let source = "---\nfield_text: Example\nfield_count: 3\n---\n# H\nfield_state:: open\nfield_state:: done\nText [field_rank:: high]";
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
                .any(|p| p.key == "field_count" && p.value_type == PropertyType::Number)
        );
        assert!(
            metadata
                .properties
                .iter()
                .filter(|p| p.key == "field_state")
                .all(|p| p.conflicted)
        );
        assert!(
            metadata
                .properties
                .iter()
                .any(|p| p.origin == PropertyOrigin::Span && p.key == "field_rank")
        );
    }

    #[test]
    fn heading_property_paragraph_attachment_obeys_blank_and_block_boundaries() {
        let cases = [
            ("# Alpha\nstatus:: Alpha\nowner:: Bravo\n", true),
            ("# Alpha\n\nstatus:: Alpha\nowner:: Bravo\n", true),
            ("# Alpha\n\n\nstatus:: Alpha\n", false),
            ("# Alpha\n---\nstatus:: Alpha\n", false),
            ("# Alpha\n- item\n\nstatus:: Alpha\n", false),
            ("# Alpha\nText\n\nstatus:: Alpha\n", false),
        ];

        for (source, attaches_to_heading) in cases {
            let analysis = analyze(source);
            let ids: Vec<_> = analysis
                .blocks
                .iter()
                .map(|block| format!("block-{}", block.ordinal))
                .collect();
            let heading = analysis
                .blocks
                .iter()
                .find(|block| block.kind == "heading")
                .unwrap();
            let property_offset = source.find("status::").unwrap();
            let property_block = block_for_offset(&analysis, property_offset).unwrap();
            let metadata = extract_properties(source, &analysis, &ids);
            let expected_scope = if attaches_to_heading {
                heading.ordinal
            } else {
                property_block.ordinal
            };

            let properties: Vec<_> = metadata
                .properties
                .iter()
                .filter(|property| matches!(property.key.as_str(), "status" | "owner"))
                .collect();
            assert_eq!(
                properties.len(),
                if source.contains("owner::") { 2 } else { 1 }
            );
            assert!(
                properties
                    .iter()
                    .all(|property| { property.block_ordinal == Some(expected_scope) }),
                "unexpected property scope for {source:?}"
            );
        }
    }

    #[test]
    fn schema_match_precedence_and_validation_are_stable() {
        let docs = vec![
            (
                "folder".into(),
                serde_json::json!({"$id":"folder","x-notes":{"match":[{"folder":"fixtures/**"}]},"properties":{"field_number":{"type":"integer","minimum":1,"maximum":5}}}),
            ),
            (
                "tag".into(),
                serde_json::json!({"$id":"tag","x-notes":{"match":[{"tag":"fixture_tag"}]},"properties":{"field_state":{"enum":["first"]}}}),
            ),
            (
                "property".into(),
                serde_json::json!({"$id":"property","x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]},"properties":{"field_state":{"enum":["second"]}}}),
            ),
        ];
        let registry = SchemaRegistry::from_json_documents(docs);
        let mut metadata = Metadata::default();
        metadata.properties.push(ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "fixture_class".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::Text,
            value: Value::String("fixture_value".into()),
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
            value: serde_json::json!(["fixture_tag"]),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        });
        metadata.properties.push(ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "field_number".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::Number,
            value: Value::from(8),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        });
        let schema = registry.resolve("fixtures/One.md", &metadata.properties);
        assert_eq!(schema.matched, vec!["property", "tag", "folder"]);
        assert!(
            registry
                .validate(&schema, &metadata)
                .iter()
                .any(|d| d.code == "property_range")
        );
    }

    #[test]
    fn exclusive_numeric_bounds_reject_the_boundary_values() {
        let registry = SchemaRegistry::from_json_documents([(
            "Alpha".into(),
            serde_json::json!({
                "$id":"Alpha",
                "x-notes":{"match":[{"folder":"**"}]},
                "properties":{"item":{"type":"number","exclusiveMinimum":1,"exclusiveMaximum":5}}
            }),
        )]);

        for (value, invalid) in [(1, true), (2, false), (5, true)] {
            let metadata = Metadata {
                properties: vec![ExtractedProperty {
                    block_id: None,
                    block_ordinal: None,
                    key: "item".into(),
                    origin: PropertyOrigin::Frontmatter,
                    value_type: PropertyType::Number,
                    value: Value::from(value),
                    value_span: None,
                    remove_span: ByteSpan { start: 0, end: 0 },
                    conflicted: false,
                }],
                diagnostics: Vec::new(),
            };
            let schema = registry.resolve("Alpha.md", &metadata.properties);
            let has_range_diagnostic = registry
                .validate(&schema, &metadata)
                .iter()
                .any(|diagnostic| diagnostic.code == "property_range");
            assert_eq!(has_range_diagnostic, invalid, "value {value}");
        }
    }

    #[test]
    fn lone_cr_files_yield_the_same_properties_as_lf_files() {
        let lf = "---\nalpha: 1\n---\n# Topic\n\nbeta:: 2\ngamma:: 3\n\n## Entry\n\ndelta:: 4\nplain words\n";
        let read = |source: String| {
            extract_properties(&source, &analyze(&source), &[])
                .properties
                .into_iter()
                .map(|p| (p.key, p.value, p.block_ordinal))
                .collect::<Vec<_>>()
        };
        assert_eq!(read(lf.replace('\n', "\r")), read(lf.to_string()));
    }

    #[test]
    fn pattern_and_format_report_values_that_do_not_match() {
        let registry = SchemaRegistry::from_json_documents([(
            "Alpha".into(),
            serde_json::json!({
                "$id":"Alpha",
                "x-notes":{"match":[{"folder":"**"}]},
                "properties":{
                    "code":{"type":"string","pattern":"^a[0-9]+$"},
                    "contact":{"type":"string","format":"email"},
                    "link":{"type":"string","format":"uri"},
                    "day":{"type":"string","format":"date"},
                    "at":{"type":"string","format":"date-time"},
                    "odd":{"type":"string","pattern":"(?=x)"}
                }
            }),
        )]);
        let check = |key: &str, value: &str| {
            let source = format!("---\n{key}: \"{value}\"\n---\n");
            let metadata = extract_properties(&source, &analyze(&source), &[]);
            let schema = registry.resolve("Alpha.md", &metadata.properties);
            registry
                .validate(&schema, &metadata)
                .into_iter()
                .map(|diagnostic| diagnostic.code)
                .filter(|code| code == "property_pattern" || code == "property_format")
                .collect::<Vec<_>>()
        };
        for (key, good, bad) in [
            ("code", "a12", "b12"),
            ("contact", "item@example.org", "item.example.org"),
            ("link", "https://example.org/a", "example.org/a"),
            ("day", "2026-02-28", "2026-02-30"),
            ("at", "2026-02-28T10:30", "2026-02-28T25:30"),
        ] {
            assert!(check(key, good).is_empty(), "{key} {good}");
            assert_eq!(check(key, bad).len(), 1, "{key} {bad}");
        }
        assert!(check("odd", "y").is_empty());
        assert!(registry.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "unsupported_schema_keyword_info"
                && diagnostic.message.contains("pattern")
        }));
    }

    #[test]
    fn string_length_bounds_count_unicode_code_points() {
        let registry = SchemaRegistry::from_json_documents([(
            "Alpha".into(),
            serde_json::json!({
                "$id":"Alpha",
                "x-notes":{"match":[{"folder":"**"}]},
                "properties":{"item":{"type":"string","minLength":2,"maxLength":3}}
            }),
        )]);

        for (value, invalid) in [
            ("A", true),
            ("AB", false),
            ("éé", false),
            ("😀😀", false),
            ("ABCD", true),
        ] {
            let metadata = Metadata {
                properties: vec![ExtractedProperty {
                    block_id: None,
                    block_ordinal: None,
                    key: "item".into(),
                    origin: PropertyOrigin::Frontmatter,
                    value_type: PropertyType::Text,
                    value: Value::String(value.into()),
                    value_span: None,
                    remove_span: ByteSpan { start: 0, end: 0 },
                    conflicted: false,
                }],
                diagnostics: Vec::new(),
            };
            let schema = registry.resolve("Alpha.md", &metadata.properties);
            let has_length_diagnostic = registry
                .validate(&schema, &metadata)
                .iter()
                .any(|diagnostic| diagnostic.code == "property_length");
            assert_eq!(has_length_diagnostic, invalid, "value {value:?}");
        }
    }

    #[test]
    fn schema_validation_reports_markdown_placements_that_do_not_fit_the_scope() {
        let registry = SchemaRegistry::from_json_documents([(
            "Alpha".into(),
            serde_json::json!({
                "$id":"Alpha",
                "x-notes":{"match":[{"folder":"**"}]},
                "properties":{
                    "field_frontmatter":{"type":"string","x-notes":{"placement":"frontmatter"}},
                    "field_inline":{"type":"string","x-notes":{"placement":"inline"}}
                }
            }),
        )]);
        let metadata = Metadata {
            properties: vec![
                ExtractedProperty {
                    block_id: Some("block".into()),
                    block_ordinal: Some(0),
                    key: "field_frontmatter".into(),
                    origin: PropertyOrigin::Line,
                    value_type: PropertyType::Text,
                    value: Value::String("value_a".into()),
                    value_span: None,
                    remove_span: ByteSpan { start: 0, end: 0 },
                    conflicted: false,
                },
                ExtractedProperty {
                    block_id: None,
                    block_ordinal: None,
                    key: "field_inline".into(),
                    origin: PropertyOrigin::Frontmatter,
                    value_type: PropertyType::Text,
                    value: Value::String("value_b".into()),
                    value_span: None,
                    remove_span: ByteSpan { start: 0, end: 0 },
                    conflicted: false,
                },
            ],
            diagnostics: Vec::new(),
        };
        let resolved = registry.resolve("item.md", &metadata.properties);
        let diagnostics = registry.validate(&resolved, &metadata);
        let invalid = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "placement_scope")
            .filter_map(|diagnostic| diagnostic.key.as_deref())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            invalid,
            BTreeSet::from(["field_frontmatter", "field_inline"])
        );
    }

    #[test]
    fn requires_if_shapes_evaluate_conditions_and_transitions_accept_object_form() {
        let registry = SchemaRegistry::from_json_documents([
            (
                "Alpha".into(),
                serde_json::json!({
                    "$id":"Alpha",
                    "x-notes":{
                        "match":[{"property":"fixture_class","equals":"value_item"}],
                        "shapes":[{
                            "requires_if":{
                                "when":"property(\"field_status\") == \"value_ready\"",
                                "require":["field_owner","field_source"]
                            }
                        },{
                            "exactly_one_of":["field_choice_a","field_choice_b"]
                        },{
                            "mutually_exclusive":["field_code_a","field_code_b"]
                        }],
                        "transitions":{
                            "field":"field_status",
                            "edges":[{
                                "from":"value_draft",
                                "to":"value_ready",
                                "guard":"property(\"field_owner\") != null",
                                "require_input":["field_source"]
                            }]
                        }
                    },
                    "properties":{"field_status":{"type":"string"}}
                }),
            ),
            (
                "Bravo".into(),
                serde_json::json!({
                    "$id":"Bravo",
                    "x-notes":{
                        "match":[{"property":"fixture_class","equals":"value_item"}],
                        "shapes":[{"disjoint_with":["Alpha"]}]
                    }
                }),
            ),
        ]);
        let mut metadata = Metadata::default();
        metadata.properties.extend([
            ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key: "fixture_class".into(),
                origin: PropertyOrigin::Frontmatter,
                value_type: PropertyType::Text,
                value: Value::String("value_item".into()),
                value_span: None,
                remove_span: ByteSpan { start: 0, end: 0 },
                conflicted: false,
            },
            ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key: "field_status".into(),
                origin: PropertyOrigin::Frontmatter,
                value_type: PropertyType::Text,
                value: Value::String("value_ready".into()),
                value_span: Some(ByteSpan { start: 12, end: 23 }),
                remove_span: ByteSpan { start: 0, end: 0 },
                conflicted: false,
            },
            ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key: "field_code_a".into(),
                origin: PropertyOrigin::Frontmatter,
                value_type: PropertyType::Text,
                value: Value::String("value_a".into()),
                value_span: None,
                remove_span: ByteSpan { start: 0, end: 0 },
                conflicted: false,
            },
            ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key: "field_code_b".into(),
                origin: PropertyOrigin::Frontmatter,
                value_type: PropertyType::Text,
                value: Value::String("value_b".into()),
                value_span: None,
                remove_span: ByteSpan { start: 0, end: 0 },
                conflicted: false,
            },
        ]);

        let resolved = registry.resolve("item.md", &metadata.properties);
        assert_eq!(resolved.matched, ["Alpha", "Bravo"]);
        assert_eq!(resolved.transitions.len(), 1);
        let diagnostics = registry.validate(&resolved, &metadata);
        let missing = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "shape_requires_if")
            .collect::<Vec<_>>();
        assert_eq!(missing.len(), 2);
        assert_eq!(
            missing
                .iter()
                .filter_map(|diagnostic| diagnostic.key.as_deref())
                .collect::<BTreeSet<_>>(),
            BTreeSet::from(["field_owner", "field_source"])
        );
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "shape_exactly_one_of"
                && diagnostic.key.as_deref() == Some("field_choice_a")
        }));
        assert_eq!(
            diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code == "shape_mutually_exclusive")
                .count(),
            2
        );
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "shape_disjoint_with"
                && diagnostic.schema_id.as_deref() == Some("Bravo")
        }));
        assert!(
            diagnostics
                .iter()
                .all(|diagnostic| diagnostic.code != "transition_state")
        );
    }

    #[test]
    fn shape_and_transition_expression_errors_are_reported_once_on_the_schema() {
        let registry = SchemaRegistry::from_json_documents([(
            "Alpha".into(),
            serde_json::json!({
                "$id":"Alpha",
                "x-notes":{
                    "shapes":[{
                        "requires_if":{
                            "when":"missing_metric == 1",
                            "require":["field_owner"]
                        }
                    }],
                    "transitions":{
                        "field":"field_status",
                        "edges":[{
                            "from":"value_draft",
                            "to":"value_ready",
                            "guard":"unknown_count > 0"
                        }]
                    }
                }
            }),
        )]);
        assert!(registry.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "shape_condition_unavailable_name"
                && diagnostic.schema_id.as_deref() == Some("Alpha")
        }));
        assert!(registry.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "transition_guard_unavailable_name"
                && diagnostic.schema_id.as_deref() == Some("Alpha")
        }));
        let resolved = registry.resolve("item.md", &[]);
        assert!(resolved.diagnostics.iter().all(|diagnostic| {
            diagnostic.code != "shape_condition_unavailable_name"
                && diagnostic.code != "transition_guard_unavailable_name"
        }));
    }

    #[test]
    fn schema_selector_ties_are_broken_by_id_within_each_class() {
        let registry = SchemaRegistry::from_json_documents([
            (
                "z-folder".into(),
                serde_json::json!({"$id":"z-folder","x-notes":{"match":[{"folder":"fixtures/**"}]}}),
            ),
            (
                "z-tag".into(),
                serde_json::json!({"$id":"z-tag","x-notes":{"match":[{"tag":"fixture_tag"}]}}),
            ),
            (
                "z-property".into(),
                serde_json::json!({"$id":"z-property","x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]}}),
            ),
            (
                "a-folder".into(),
                serde_json::json!({"$id":"a-folder","x-notes":{"match":[{"folder":"**"}]}}),
            ),
            (
                "a-tag".into(),
                serde_json::json!({"$id":"a-tag","x-notes":{"match":[{"tag":"fixture_tag"}]}}),
            ),
            (
                "a-property".into(),
                serde_json::json!({"$id":"a-property","x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]}}),
            ),
        ]);
        let property = ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "fixture_class".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::Text,
            value: Value::String("fixture_value".into()),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        };
        let resolved =
            registry.resolve_with_tags("fixtures/One.md", &[property], &["fixture_tag".into()]);
        assert_eq!(
            resolved.matched,
            [
                "a-property",
                "z-property",
                "a-tag",
                "z-tag",
                "z-folder",
                "a-folder"
            ]
        );
    }

    #[test]
    fn schema_link_annotations_keep_scalar_links_typed_as_links() {
        let registry = SchemaRegistry::from_json_documents([(
            "fixture".into(),
            serde_json::json!({
                "$id":"fixture",
                "x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]},
                "properties":{
                    "edge":{"type":"string","x-notes":{"kind":"link"}},
                    "edge_list":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}}}
                }
            }),
        )]);
        let mut metadata = Metadata::default();
        metadata.properties.extend([
            ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key: "fixture_class".into(),
                origin: PropertyOrigin::Frontmatter,
                value_type: PropertyType::Text,
                value: Value::String("fixture_value".into()),
                value_span: None,
                remove_span: ByteSpan { start: 0, end: 0 },
                conflicted: false,
            },
            ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key: "edge".into(),
                origin: PropertyOrigin::Frontmatter,
                value_type: PropertyType::Link,
                value: Value::String("[[Target]]".into()),
                value_span: None,
                remove_span: ByteSpan { start: 0, end: 0 },
                conflicted: false,
            },
        ]);
        let resolved = registry.resolve("A.md", &metadata.properties);
        assert_eq!(resolved.fields["edge"].value_type, Some(PropertyType::Link));
        assert_eq!(resolved.fields["edge"].items, None);
        assert_eq!(
            resolved.fields["edge"].relation_cardinality,
            Some(RelationCardinality::One)
        );
        assert_eq!(
            resolved.fields["edge_list"].value_type,
            Some(PropertyType::List)
        );
        assert_eq!(
            resolved.fields["edge_list"].relation_cardinality,
            Some(RelationCardinality::Many)
        );
        assert_eq!(
            resolved.fields["edge_list"].items,
            Some(serde_json::json!({
                "type":"string",
                "x-notes":{"kind":"link"}
            }))
        );
        assert!(
            registry
                .validate(&resolved, &metadata)
                .iter()
                .all(|diagnostic| diagnostic.code != "property_type")
        );
    }

    #[test]
    fn property_match_selectors_support_operators_composition_and_no_default_match() {
        let registry = SchemaRegistry::from_json_documents([
            (
                "by-equality".into(),
                serde_json::json!({"$id":"by-equality","x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]},"properties":{"from_equality":{"type":"boolean"}}}),
            ),
            (
                "by-contains".into(),
                serde_json::json!({"$id":"by-contains","x-notes":{"match":[{"property":"fixture_labels","contains":"fixture_label"}]},"properties":{"from_contains":{"type":"boolean"}}}),
            ),
            (
                "by-membership".into(),
                serde_json::json!({"$id":"by-membership","x-notes":{"match":[{"property":"fixture_state","in":["value_a","value_b"]}]},"properties":{"from_membership":{"type":"boolean"}}}),
            ),
            (
                "missing-field".into(),
                serde_json::json!({"$id":"missing-field","x-notes":{"match":[{"property":"missing_field","exists":false}]},"properties":{"from_absence":{"type":"boolean"}}}),
            ),
            (
                "unmatched".into(),
                serde_json::json!({"$id":"unmatched","properties":{"should_not_apply":{"type":"boolean"}}}),
            ),
        ]);
        let properties = vec![
            ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key: "fixture_class".into(),
                origin: PropertyOrigin::Frontmatter,
                value_type: PropertyType::Text,
                value: Value::String("fixture_value".into()),
                value_span: None,
                remove_span: ByteSpan { start: 0, end: 0 },
                conflicted: false,
            },
            ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key: "fixture_labels".into(),
                origin: PropertyOrigin::Frontmatter,
                value_type: PropertyType::List,
                value: serde_json::json!(["fixture_label", "other_label"]),
                value_span: None,
                remove_span: ByteSpan { start: 0, end: 0 },
                conflicted: false,
            },
            ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key: "fixture_state".into(),
                origin: PropertyOrigin::Frontmatter,
                value_type: PropertyType::Text,
                value: Value::String("value_a".into()),
                value_span: None,
                remove_span: ByteSpan { start: 0, end: 0 },
                conflicted: false,
            },
        ];
        let resolved = registry.resolve("fixtures/One.md", &properties);
        assert_eq!(
            resolved.matched,
            [
                "by-equality",
                "by-contains",
                "by-membership",
                "missing-field"
            ]
        );
        assert!(resolved.fields.contains_key("from_equality"));
        assert!(resolved.fields.contains_key("from_membership"));
        assert!(resolved.fields.contains_key("from_absence"));
        assert!(resolved.fields.contains_key("from_contains"));
        assert!(!resolved.fields.contains_key("should_not_apply"));

        let body_tag = SchemaRegistry::from_json_documents([(
            "tagged".into(),
            serde_json::json!({"$id":"tagged","x-notes":{"match":[{"tag":"fixture_tag"}]},"properties":{"tagged_field":{"type":"boolean"}}}),
        )]);
        let resolved = body_tag.resolve_with_tags("One.md", &properties, &["Fixture_Tag".into()]);
        assert_eq!(resolved.matched, ["tagged"]);
    }

    #[test]
    fn match_selectors_support_all_normalized_text_nested_tags_and_specificity() {
        assert!(glob_match("Group/Archive/**", "Group/Archive/One.md"));
        let registry = SchemaRegistry::from_json_documents([
            (
                "broad_property".into(),
                serde_json::json!({"$id":"broad_property","x-notes":{"match":[{"property":"fixture_class","equals":"café"}]},"properties":{"broad_field":{"type":"boolean"}}}),
            ),
            (
                "specific_property".into(),
                serde_json::json!({"$id":"specific_property","x-notes":{"match":[{"property":"fixture_class","equals":"café"}]},"properties":{"specific_field":{"type":"boolean"}}}),
            ),
            (
                "all".into(),
                serde_json::json!({"$id":"all","x-notes":{"match":[{"all":[{"property":"fixture_class","equals":"cafe\u{301}"},{"tag":"scope"}]}]},"properties":{"all_field":{"type":"boolean"}}}),
            ),
            (
                "tag".into(),
                serde_json::json!({"$id":"tag","x-notes":{"match":[{"tag":"scope"}]},"properties":{"tag_field":{"type":"boolean"}}}),
            ),
            (
                "broad_folder".into(),
                serde_json::json!({"$id":"broad_folder","x-notes":{"match":[{"folder":"Group/**"}]},"properties":{"folder_broad":{"type":"boolean"}}}),
            ),
            (
                "specific_folder".into(),
                serde_json::json!({"$id":"specific_folder","x-notes":{"match":[{"folder":"Group/Archive/**"}]},"properties":{"folder_specific":{"type":"boolean"}}}),
            ),
        ]);
        let properties = [extracted(
            None,
            "fixture_class",
            Value::String("cafe\u{301}".into()),
            PropertyType::Text,
        )];
        let resolved = registry.resolve_with_tags(
            "Group/Archive/One.md",
            &properties,
            &["scope/nested".into()],
        );
        assert_eq!(resolved.matched[0], "all");
        assert!(resolved.fields.contains_key("all_field"));
        assert!(resolved.fields.contains_key("tag_field"));
        assert!(resolved.fields.contains_key("folder_specific"));
        assert!(resolved.fields.contains_key("folder_broad"));

        let text_registry = SchemaRegistry::from_json_documents([(
            "by_key".into(),
            serde_json::json!({"$id":"by_key","x-notes":{"match":[{"property":"fixture_class","equals":"café"}]},"properties":{"matched":{"type":"boolean"}}}),
        )]);
        let normalized = [extracted(
            None,
            "fixture_class",
            Value::String(" cafe\u{301} ".into()),
            PropertyType::Text,
        )];
        assert_eq!(
            text_registry.resolve("One.md", &normalized).matched,
            ["by_key"]
        );
    }

    #[test]
    fn schema_extends_orders_overrides_deduplicates_ancestors_and_reports_cycles() {
        let registry = SchemaRegistry::from_json_documents([
            (
                "base".into(),
                serde_json::json!({"$id":"base","properties":{"base_field":{"type":"string"},"shared":{"type":"string"}}}),
            ),
            (
                "left".into(),
                serde_json::json!({"$id":"left","extends":["base"],"properties":{"shared":{"type":"string","enum":["left"]}}}),
            ),
            (
                "right".into(),
                serde_json::json!({"$id":"right","extends":["base"],"properties":{"shared":{"type":"string","enum":["right"]}}}),
            ),
            (
                "root".into(),
                serde_json::json!({"$id":"root","extends":["left","right"],"x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]},"properties":{"own":{"type":"boolean"}}}),
            ),
            (
                "cycle-a".into(),
                serde_json::json!({"$id":"cycle-a","extends":["cycle-b"],"x-notes":{"match":[{"property":"fixture_class","equals":"cycle_value"}]},"properties":{"a":{"type":"boolean"}}}),
            ),
            (
                "cycle-b".into(),
                serde_json::json!({"$id":"cycle-b","extends":["cycle-a"],"properties":{"b":{"type":"boolean"}}}),
            ),
        ]);
        let item = [ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "fixture_class".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::Text,
            value: Value::String("fixture_value".into()),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        }];
        let resolved = registry.resolve("Item.md", &item);
        assert_eq!(
            resolved.fields["shared"].enum_values,
            [Value::String("right".into())]
        );
        assert_eq!(resolved.field_sources["base_field"], "base");
        assert_eq!(resolved.field_sources["own"], "root");
        assert_eq!(resolved.matched, ["base", "left", "right", "root"]);

        let cycle = [ExtractedProperty {
            value: Value::String("cycle_value".into()),
            ..item[0].clone()
        }];
        let resolved = registry.resolve("Cycle.md", &cycle);
        assert!(resolved.fields.contains_key("a"));
        assert!(resolved.fields.contains_key("b"));
        assert!(
            resolved
                .diagnostics
                .iter()
                .any(|diagnostic| { diagnostic.code == "schema_extends_cycle" })
        );
    }

    #[test]
    fn merge_strategies_and_unset_resolve_structural_scopes_without_mutation() {
        let parents = HashMap::from([
            ("child".to_string(), Some("fixture_parent".to_string())),
            ("fixture_parent".to_string(), None),
        ]);
        let cases = [
            (
                "union",
                serde_json::json!(["near", "shared"]),
                serde_json::json!(["shared", "far"]),
                serde_json::json!(["near", "shared", "far"]),
            ),
            (
                "intersect",
                serde_json::json!(["near", "shared"]),
                serde_json::json!(["shared", "far"]),
                serde_json::json!(["shared"]),
            ),
            ("min", Value::from(8), Value::from(3), Value::from(3)),
            ("max", Value::from(8), Value::from(3), Value::from(8)),
        ];
        for (merge, child, parent, expected) in cases {
            let value_type = if matches!(merge, "union" | "intersect") {
                PropertyType::List
            } else {
                PropertyType::Number
            };
            let schema = schema_with_field(
                "field",
                serde_json::json!({
                    "type": if value_type == PropertyType::List { "array" } else { "number" },
                    "x-notes":{"merge":merge}
                }),
            );
            let properties = [
                extracted(Some("child"), "field", child, value_type),
                extracted(Some("fixture_parent"), "field", parent, value_type),
            ];
            let effective =
                resolve_effective_properties(Some("child"), &parents, &properties, &schema);
            assert_eq!(effective[0].value, Some(expected), "merge {merge}");
        }

        let schema = schema_with_field(
            "field",
            serde_json::json!({"type":"array","default":["seed"],"x-notes":{"merge":"union"}}),
        );
        let unset_child = [
            extracted(
                Some("child"),
                "field",
                Value::String("!unset".into()),
                PropertyType::Text,
            ),
            extracted(
                Some("fixture_parent"),
                "field",
                serde_json::json!(["fixture_parent"]),
                PropertyType::List,
            ),
        ];
        let effective =
            resolve_effective_properties(Some("child"), &parents, &unset_child, &schema);
        assert_eq!(effective[0].value, None);
        assert!(!effective[0].conflicted);

        let parent_unset = [
            extracted(
                Some("child"),
                "field",
                serde_json::json!(["child"]),
                PropertyType::List,
            ),
            extracted(
                Some("fixture_parent"),
                "field",
                Value::String("!unset".into()),
                PropertyType::Text,
            ),
        ];
        let effective =
            resolve_effective_properties(Some("child"), &parents, &parent_unset, &schema);
        assert_eq!(effective[0].value, Some(serde_json::json!(["child"])));
    }

    #[test]
    fn combining_modes_skip_a_conflicted_scope() {
        let parents = HashMap::from([("child".to_string(), None)]);
        let schema = schema_with_field(
            "field",
            serde_json::json!({"type":"array","default":["seed"],"x-notes":{"merge":"union"}}),
        );
        let duplicate = |item: &str| ExtractedProperty {
            conflicted: true,
            ..extracted(
                Some("child"),
                "field",
                serde_json::json!([item]),
                PropertyType::List,
            )
        };
        let mut properties = vec![duplicate("a"), duplicate("b")];

        let alone = resolve_effective_properties(Some("child"), &parents, &properties, &schema);
        assert_eq!(alone[0].value, None, "no default behind a conflict");
        assert!(alone[0].conflicted);

        properties.push(extracted(
            None,
            "field",
            serde_json::json!(["root"]),
            PropertyType::List,
        ));
        let effective = resolve_effective_properties(Some("child"), &parents, &properties, &schema);
        assert_eq!(effective[0].value, Some(serde_json::json!(["root"])));
        assert!(!effective[0].conflicted);
        assert_eq!(effective[0].diagnostics[0].code, "property_conflict");
    }

    #[test]
    fn a_store_conflict_belongs_to_the_scope_that_holds_it() {
        let parents = HashMap::from([("child".to_string(), None)]);
        let schema = schema_with_field(
            "field",
            serde_json::json!({"type":"string","x-notes":{"storage":"app"}}),
        );
        let root = ExtractedProperty {
            origin: PropertyOrigin::Catalog,
            ..extracted(None, "field", Value::from("app"), PropertyType::Text)
        };
        let child = extracted(
            Some("child"),
            "field",
            Value::from("note"),
            PropertyType::Text,
        );
        let properties = [root.clone(), child];

        let file = resolve_effective_properties(None, &parents, &properties, &schema);
        assert_eq!(file[0].value, Some(Value::from("app")));
        assert!(!file[0].conflicted);

        let block = resolve_effective_properties(Some("child"), &parents, &properties, &schema);
        assert!(block[0].conflicted);
        assert_eq!(block[0].source_block_id.as_deref(), Some("child"));
        assert_eq!(block[0].diagnostics[0].code, "storage_conflict");

        // A nearer clean value wins over a conflicted parent.
        let properties = [
            extracted(None, "field", Value::from("note"), PropertyType::Text),
            ExtractedProperty {
                block_id: Some("child".into()),
                ..root
            },
        ];
        let block = resolve_effective_properties(Some("child"), &parents, &properties, &schema);
        assert_eq!(block[0].value, Some(Value::from("app")));
        assert!(!block[0].conflicted);
    }

    #[test]
    fn a_default_only_field_keeps_its_declared_spelling() {
        let schema = schema_with_field("myKey", serde_json::json!({"default":"v"}));
        let effective = resolve_effective_properties(None, &HashMap::new(), &[], &schema);
        assert_eq!(effective[0].key, "myKey");
    }

    #[test]
    fn a_field_inherited_from_a_shared_parent_is_not_a_tie() {
        let schema = |id: &str, body: Value| (id.to_string(), body);
        let child = |id: &str| {
            schema(
                id,
                serde_json::json!({"$id":id,"x-notes":{"match":[{"folder":"**"}],"extends":["base"]}}),
            )
        };
        let registry = SchemaRegistry::from_json_documents([
            schema(
                "base",
                serde_json::json!({"$id":"base","properties":{"shared":{"type":"string"}}}),
            ),
            child("left"),
            child("right"),
        ]);
        let resolved = registry.resolve_with_tags("Alpha.md", &[], &[]);
        assert!(resolved.fields.contains_key("shared"));
        assert_eq!(resolved.diagnostics, []);
    }

    #[test]
    fn effective_properties_report_the_structural_axis_and_defer_declared_axes() {
        let parents = HashMap::from([("child".to_string(), None)]);
        let root_property = extracted(
            None,
            "fixture_field",
            Value::from("root"),
            PropertyType::Text,
        );
        let inherited = resolve_effective_properties(
            Some("child"),
            &parents,
            &[root_property],
            &ResolvedSchema::default(),
        );
        assert_eq!(inherited[0].axis.as_deref(), Some("structural"));

        let registry = SchemaRegistry::from_json_documents([(
            "fixture_schema".into(),
            serde_json::json!({
                "$id":"fixture_schema",
                "x-notes":{
                    "match":[{"property":"fixture_class","equals":"fixture_value"}],
                    "inherit_from":["fixture_relation"]
                },
                "properties":{"fixture_field":{"type":"string"}}
            }),
        )]);
        let selected = [extracted(
            None,
            "fixture_class",
            Value::from("fixture_value"),
            PropertyType::Text,
        )];
        let resolved = registry.resolve("One.md", &selected);
        assert!(resolved.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "inheritance_axis_deferred_info"
                && diagnostic.schema_id.as_deref() == Some("fixture_schema")
        }));
    }

    #[test]
    fn seed_defaults_are_lowest_precedence_and_empty_or_null_are_not_unset() {
        let schema = schema_with_field(
            "field",
            serde_json::json!({"type":"string","default":"seed"}),
        );
        let default = resolve_effective_properties(None, &HashMap::new(), &[], &schema);
        assert_eq!(default[0].value, Some(Value::String("seed".into())));
        assert_eq!(default[0].origin, PropertyOrigin::Default);
        for value in [Value::Null, Value::String(String::new())] {
            let properties = [extracted(None, "field", value.clone(), PropertyType::Text)];
            let effective =
                resolve_effective_properties(None, &HashMap::new(), &properties, &schema);
            assert_eq!(effective[0].value, Some(value));
            assert_ne!(effective[0].origin, PropertyOrigin::Default);
        }
        assert_eq!(parse_value("!unset"), Value::String("!unset".into()));
        assert!(is_unset_value(&Value::String("!unset".into())));
        assert!(!is_unset_value(&Value::Null));
        assert!(!is_unset_value(&Value::String(String::new())));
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
    fn an_anchor_after_a_fence_is_separated_from_the_text_below() {
        let source = "```\nx\n```\nNext\n";
        let analysis = analyze(source);
        let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
        let edited =
            portable_anchor_edit(source, &offsets, &analysis, &analysis.blocks[0], "id").unwrap();
        assert_eq!(edited, "```\nx\n```\n\n^id\n\nNext\n");
        assert_eq!(analyze(&edited).blocks[0].anchor.as_deref(), Some("id"));
    }

    #[test]
    fn an_added_property_goes_before_the_blocks_anchor() {
        for (source, kind, expected) in [
            (
                "A paragraph ^id\n",
                "paragraph",
                "A paragraph\nkey:: v ^id\n",
            ),
            (
                "- item ^id\n- other\n",
                "list_item",
                "- item\nkey:: v ^id\n- other\n",
            ),
            (
                "## Title ^id\n\nText\n",
                "heading",
                "## Title ^id\nkey:: v\n\nText\n",
            ),
            (
                "Caf\u{e9} ^id\r\nmore ^id\r\n",
                "paragraph",
                "Caf\u{e9} ^id\r\nmore\r\nkey:: v ^id\r\n",
            ),
        ] {
            let analysis = analyze(source);
            let ids = (0..analysis.blocks.len())
                .map(|i| format!("b{i}"))
                .collect::<Vec<_>>();
            let block = analysis.blocks.iter().find(|b| b.kind == kind).unwrap();
            let id = &ids[block.ordinal as usize];
            let edited = patch_source(
                source,
                &analysis,
                &ids,
                &extract_properties(source, &analysis, &ids),
                &PropertyTarget::Block(id.clone()),
                "key",
                &PropertyPatch::Add(Value::String("v".into())),
            )
            .unwrap();
            assert_eq!(edited, expected);

            let after = analyze(&edited);
            assert!(
                after
                    .blocks
                    .iter()
                    .any(|b| b.kind == kind && b.anchor.as_deref() == Some("id")),
                "{kind}: the anchor no longer resolves in {edited:?}"
            );
            let properties = extract_properties(&edited, &after, &ids).properties;
            let added = properties.iter().find(|p| p.key == "key").unwrap();
            assert_eq!(added.value, Value::String("v".into()), "{kind}");

            // Removing it again leaves the anchor on the block.
            let removed = patch_source(
                &edited,
                &after,
                &ids,
                &extract_properties(&edited, &after, &ids),
                &PropertyTarget::Block(id.clone()),
                "key",
                &PropertyPatch::Remove,
            )
            .unwrap();
            assert_eq!(removed, source, "{kind}");
        }

        // Setting an empty value keeps it apart from the anchor.
        let source = "key:: ^id\n";
        let analysis = analyze(source);
        let ids = vec!["block-1".to_string(); analysis.blocks.len()];
        let edited = patch_source(
            source,
            &analysis,
            &ids,
            &extract_properties(source, &analysis, &ids),
            &PropertyTarget::Block("block-1".into()),
            "key",
            &PropertyPatch::Set(Value::String("v".into())),
        )
        .unwrap();
        assert_eq!(edited, "key:: v ^id\n");
    }

    #[test]
    fn a_block_property_is_refused_where_the_line_would_leave_the_block() {
        let add = |source: &str, kind: &str| {
            let analysis = analyze(source);
            let ids = (0..analysis.blocks.len())
                .map(|i| format!("b{i}"))
                .collect::<Vec<_>>();
            let block = analysis.blocks.iter().find(|b| b.kind == kind).unwrap();
            patch_source(
                source,
                &analysis,
                &ids,
                &extract_properties(source, &analysis, &ids),
                &PropertyTarget::Block(ids[block.ordinal as usize].clone()),
                "key",
                &PropertyPatch::Add(Value::String("v".into())),
            )
        };
        for (source, kind) in [
            ("| a |\n| - |\n| b |\n", "table"),
            ("```\nx\n```\n", "code"),
            ("<div>x</div>\n", "html"),
            ("- a\n- b\n", "list"),
            ("- a\n\n  ```\n  x\n  ```\n", "list_item"),
            ("> ```\n> x\n> ```\n", "quote"),
        ] {
            assert!(add(source, kind).is_err(), "{kind}: {source:?}");
        }
        assert_eq!(add("Text\n", "paragraph").unwrap(), "Text\nkey:: v\n");
        assert_eq!(add("- a\n", "list_item").unwrap(), "- a\nkey:: v\n");
        assert_eq!(add("> a\n", "quote").unwrap(), "> a\nkey:: v\n");
        assert_eq!(add("# A\n", "heading").unwrap(), "# A\nkey:: v\n");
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
            "---\nfield_text: 'Old' # keep\n---\nBody",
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
            "field_text",
            PropertyPatch::Set(Value::String("New".into())),
        )
        .unwrap()
        .outcome;
        assert!(matches!(outcome, SaveOutcome::Saved { .. }));
        assert_eq!(
            fs::read_to_string(dir.path().join("A.md")).unwrap(),
            "---\nfield_text: New # keep\n---\nBody"
        );
        let stale = patch_property(
            &vault,
            &catalog,
            "A.md",
            &file.revision,
            PropertyTarget::File,
            "field_text",
            PropertyPatch::Set(Value::String("Again".into())),
        )
        .unwrap()
        .outcome;
        assert!(matches!(stale, SaveOutcome::Conflict { .. }));
    }

    #[test]
    fn property_batch_saves_all_values_under_one_revision_check() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            dir.path().join("item.md"),
            "---\nstatus: Alpha # keep\n---\nBody\n",
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/schemas/schema.json"),
            serde_json::to_vec(&serde_json::json!({
                "$id": "schema",
                "x-notes": {"match": [{"folder": "**"}]},
                "properties": {
                    "status": {"type": "string"},
                    "owner": {"type": "string"}
                }
            }))
            .unwrap(),
        )
        .unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let file = vault.read_note("item.md").unwrap();
        let local = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
        let patch = PropertyPatch::Batch(vec![
            PropertyPatchEntry {
                key: "status".into(),
                operation: PropertyPatchOperation::Set(Value::String("Bravo".into())),
            },
            PropertyPatchEntry {
                key: "owner".into(),
                operation: PropertyPatchOperation::Add(Value::String("Alpha".into())),
            },
        ]);

        let saved = patch_property(
            &vault,
            &catalog,
            "item.md",
            &file.revision,
            PropertyTarget::File,
            "status",
            patch.clone(),
        )
        .unwrap();
        assert!(matches!(saved.outcome, SaveOutcome::Saved { .. }));
        assert_eq!(
            fs::read_to_string(dir.path().join("item.md")).unwrap(),
            "---\nstatus: Bravo # keep\nowner: Alpha\n---\nBody\n"
        );

        let stale = patch_property(
            &vault,
            &catalog,
            "item.md",
            &file.revision,
            PropertyTarget::File,
            "status",
            patch,
        )
        .unwrap();
        assert!(matches!(stale.outcome, SaveOutcome::Conflict { .. }));
        assert_eq!(
            fs::read_to_string(dir.path().join("item.md")).unwrap(),
            "---\nstatus: Bravo # keep\nowner: Alpha\n---\nBody\n"
        );
    }

    #[test]
    fn preview_property_patch_targets_the_open_draft_and_returns_utf16_edits_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("A.md"),
            "---\ntitle: \"🛰️\"\nfield_text: 'Old' # keep\n---\nBody",
        )
        .unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let file = vault.read_note("A.md").unwrap();
        let local = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
        let draft = file.text().unwrap().replace("Body", "😀 draft");

        let edits = preview_property_patch(
            &vault,
            &catalog,
            "A.md",
            &file.revision,
            &draft,
            PropertyTarget::File,
            "field_text",
            PropertyPatch::Set(Value::String("New".into())),
        )
        .unwrap()
        .unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(
            edits[0].from,
            "---\ntitle: \"🛰️\"\nfield_text: ".encode_utf16().count() as u32
        );
        let updated = crate::source_offset::apply_editor_batches(&draft, &[edits]).unwrap();
        assert!(updated.contains("field_text: New # keep"));
        assert!(updated.ends_with("😀 draft"));
        assert_eq!(
            fs::read_to_string(dir.path().join("A.md")).unwrap(),
            file.text().unwrap()
        );

        fs::write(dir.path().join("A.md"), "changed on disk").unwrap();
        assert!(
            preview_property_patch(
                &vault,
                &catalog,
                "A.md",
                &file.revision,
                &draft,
                PropertyTarget::File,
                "field_text",
                PropertyPatch::Set(Value::String("Other".into())),
            )
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn property_edits_mint_only_the_block_they_target() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("A.md"),
            "---\nfield_text: Old\n---\n# One\n\nfirst\n\n## Two\n\nsecond\n",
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
            "field_text",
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
            "field_state",
            PropertyPatch::Add(Value::String("open".into())),
        )
        .unwrap();
        assert_eq!(minted(&catalog), 1, "only the targeted block is minted");
        assert!(
            catalog
                .resolve_identity(&ids[second])
                .unwrap()
                .contains(':')
        );
        assert!(
            !catalog
                .resolve_identity(&ids[second])
                .unwrap()
                .starts_with(crate::catalog::PROVISIONAL_PREFIX)
        );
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
    fn task_status_changes_do_not_change_block_identity() {
        let open = fingerprints_of("A.md", "- [?] Entry\n")
            .into_iter()
            .find(|fingerprint| fingerprint.kind == "task")
            .unwrap();
        let complete = fingerprints_of("A.md", "- [!] Entry\n")
            .into_iter()
            .find(|fingerprint| fingerprint.kind == "task")
            .unwrap();
        assert_eq!(open.kind, "task");
        assert_eq!(complete.kind, "task");
        assert_eq!(open.content_hash, complete.content_hash);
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
