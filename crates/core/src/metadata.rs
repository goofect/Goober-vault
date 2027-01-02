//! Typed Markdown properties, schema matching, and revision-checked byte patches.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{LazyLock, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
use unicode_normalization::UnicodeNormalization;
use yaml_rust2::Yaml;

use crate::catalog::{BlockFingerprint, Catalog};
use crate::constructors::{ConstructorDefinition, ConstructorSelection, constructor_selection};
#[cfg(test)]
pub(crate) use crate::fingerprint::block_fingerprints;
pub(crate) use crate::fingerprint::portable_anchor;
use crate::formula::{FormulaData, FormulaEngine, FormulaValue};
use crate::markdown::{Analysis, AnchorStatus, Block, analyze, front_matter};
use crate::note::{Revision, SaveOutcome};
use crate::source_offset::{LineTerminator, SourceEdit, SourceOffsetMap, without_bom};
pub use crate::value_type::PropertyType;
pub(crate) use crate::value_type::{is_date, is_datetime, property_type};
use crate::vault::Vault;
use crate::{Error, Result};

mod effective;
mod extraction;
mod identity_preservation;
mod patch_check;
mod patching;
mod portable_anchors;
mod schema_parse;
mod schema_registry;
mod selectors;
mod source_edits;
mod task_statuses;
mod yaml_text;
pub(crate) use effective::SCOPE_MAX_DEPTH;
pub use effective::resolve_effective_properties;
#[allow(unused_imports)]
use effective::*;
pub use extraction::extract_properties;
pub(crate) use extraction::schema_statuses;
#[allow(unused_imports)]
use extraction::*;
#[allow(unused_imports)]
use identity_preservation::*;
pub(crate) use identity_preservation::{
    AppEdit, carry_app_edit, preserve_app_edit_identities, preserve_moved_note_identities,
    snapshot_block_identities,
};
use patch_check::*;
#[allow(unused_imports)]
use patching::*;
pub use patching::{
    make_block_portable, normalize_line_endings, patch_property, preview_property_patch,
    toggle_task,
};
pub(crate) use patching::{migration_property_patch_text, preview_property_patch_text};
#[allow(unused_imports)]
use portable_anchors::*;
pub(crate) use portable_anchors::{
    anchor_line, recover_portable_identities, unique_portable_anchor,
};
#[allow(unused_imports)]
use schema_parse::*;
pub(crate) use schema_parse::{declared_schema_id, glob_match, validate_property_placement};
#[allow(unused_imports)]
use schema_registry::*;
#[allow(unused_imports)]
use selectors::*;
pub(crate) use selectors::{note_matches, shape_constraint};
pub(crate) use source_edits::migration_key_yaml_string;
#[allow(unused_imports)]
use source_edits::*;
#[allow(unused_imports)]
use task_statuses::*;
pub(crate) use yaml_text::line_table;
#[allow(unused_imports)]
use yaml_text::*;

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

/// Largest magnitude a JavaScript number holds exactly.
const MAX_SAFE_INTEGER: u64 = 1 << 53;

fn exact_integers_as_strings(value: &Value) -> Value {
    match value {
        Value::Number(number) => match (number.as_i64(), number.as_u64()) {
            (Some(int), _) if int.unsigned_abs() > MAX_SAFE_INTEGER => {
                Value::String(int.to_string())
            }
            (_, Some(int)) if int > MAX_SAFE_INTEGER => Value::String(int.to_string()),
            _ => value.clone(),
        },
        Value::Array(items) => Value::Array(items.iter().map(exact_integers_as_strings).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), exact_integers_as_strings(item)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

fn serialize_exact_integers<S: serde::Serializer>(
    value: &Option<Value>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    value
        .as_ref()
        .map(exact_integers_as_strings)
        .serialize(serializer)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct EffectiveProperty {
    pub key: String,
    pub value_type: PropertyType,
    /// Integers beyond 2^53 serialize as decimal strings so a JavaScript reader cannot round
    /// them (REQ-PRP-11).
    #[ts(type = "unknown | null")]
    #[serde(serialize_with = "serialize_exact_integers")]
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
    /// Why the value is conflicted: `duplicate` (the scope holds the key twice), `storage`
    /// (markdown and catalog both hold it), `catalog_heads` (the catalog has diverging
    /// heads), `invalid_type` (a combining merge reached a value of the wrong type) or
    /// `type_conflict` (`min` or `max` reached both numbers and dates). `None` when not
    /// conflicted or when the source is not an indexed row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub conflict_kind: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SchemaDiagnostic {
    pub code: String,
    pub message: String,
    pub schema_id: Option<String>,
    pub key: Option<String>,
    pub span: Option<ByteSpan>,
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
    applies_to: AppliesTo,
    extends: Vec<String>,
    inherit_from_declared: bool,
    children_predicate: Option<String>,
    fields: BTreeMap<String, FieldSchema>,
    field_order: Vec<String>,
    required: Vec<String>,
    shapes: Vec<Value>,
    transitions: Vec<Value>,
}

/// What a schema describes (`applies_to`, REQ-PRP-16).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum AppliesTo {
    #[default]
    Note,
    Block,
    Both,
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

type SelectorSpecificity = (usize, usize, String, String);

#[derive(Deserialize)]
struct SchemaPropertyOrder {
    properties: Option<OrderedPropertyNames>,
}

struct OrderedPropertyNames(Vec<String>);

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

#[derive(Debug, Clone)]
pub(crate) struct BlockIdentitySnapshot {
    pub(crate) fingerprints: Vec<BlockFingerprint>,
    /// The text they were read from.
    source: String,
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

struct PreparedPropertyPatch {
    text: String,
    identity: Option<(String, usize, BlockFingerprint)>,
}

#[cfg(test)]
mod tests;
