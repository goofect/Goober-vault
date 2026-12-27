//! Safe planning and journaled execution of declared vault migrations.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;

use crate::catalog::{AppPropertyEntry, AppPropertyState, BlockFingerprint, Catalog};
use crate::markdown::analyze;
use crate::metadata::{
    ExtractedProperty, PropertyOrigin, PropertyPatch, PropertyTarget, PropertyType, SchemaRegistry,
    extract_properties,
};
use crate::note::{Revision, write_atomic_in_root_bounded};
use crate::storage::{FilesystemKind, SyncSettings};
use crate::vault::{EntryKind, Vault};
use crate::{Error, Result};

mod rename;
pub(crate) use rename::{NAME_LISTS, NAMES, preview, spec_directory};

const JOURNAL_VERSION: u32 = 1;
const MAX_MIGRATION_SPEC_BYTES: u64 = 1024 * 1024;
const MAX_MIGRATION_CONFIG_BYTES: u64 = 16 * 1024 * 1024;
const MAX_MIGRATION_JOURNAL_BYTES: u64 = 512 * 1024 * 1024;

type SchemaFile = (String, Value, Vec<u8>, Revision, bool);
type ConfigFileChange = (Vec<u8>, Vec<u8>, Revision);

struct ConfigChangePlan {
    changes: BTreeMap<String, ConfigFileChange>,
    skipped: Vec<MigrationSkip>,
    dependencies: Vec<String>,
}

/// One byte-span replacement in a file's planned patch.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
pub struct MigrationPatch {
    #[ts(type = "number")]
    pub start: u64,
    #[ts(type = "number")]
    pub end: u64,
    pub replacement: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
pub struct MigrationFile {
    pub path: String,
    pub before_hash: String,
    pub after_hash: String,
    pub patches: Vec<MigrationPatch>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
pub struct MigrationSkip {
    pub path: String,
    pub reason: String,
}

/// A migration plan (`status` "planned") or the result of a run ("applied", "partial" or
/// "already_applied"). A plan lists every byte-span patch, app-value change and skipped file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
pub struct MigrationReport {
    pub id: String,
    pub description: Option<String>,
    pub spec_hash: String,
    pub status: String,
    pub files: Vec<MigrationFile>,
    pub catalog_changes: Vec<MigrationCatalogChange>,
    pub skipped: Vec<MigrationSkip>,
    pub applied: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
pub struct MigrationCatalogChange {
    pub path: String,
    pub target: PropertyTarget,
    pub key: String,
    pub operation: String,
    #[ts(type = "unknown | null")]
    pub value: Option<Value>,
}

/// A declared migration in `.notes-app/migrations/`, as a picker lists it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
pub struct MigrationSummary {
    pub id: String,
    pub description: Option<String>,
    /// A `migration.apply` event with this spec's hash is in the catalog (D35).
    pub applied: bool,
    /// Why the spec cannot be planned, such as invalid JSON or an applied ID whose spec
    /// changed since. A listed problem never hides the other migrations.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum CatalogPhase {
    BeforeFiles,
    #[serde(alias = "before_notes")]
    AfterNotes,
    AfterFiles,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct JournalCatalogAction {
    path: String,
    target: PropertyTarget,
    fingerprint: Option<BlockFingerprint>,
    #[serde(default)]
    entity: Option<String>,
    key: String,
    value: Option<Value>,
    expected_heads: Vec<String>,
    #[serde(default)]
    dependencies: Vec<String>,
    phase: CatalogPhase,
    requires_file: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct JournalFile {
    path: String,
    before_hash: String,
    before_size: u64,
    before: String,
    after_hash: String,
    after: String,
    #[serde(default)]
    dependencies: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MigrationJournal {
    version: u32,
    report: MigrationReport,
    changes: Vec<JournalFile>,
    catalog_actions: Vec<JournalCatalogAction>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MigrationSpec {
    id: String,
    #[serde(default)]
    description: Option<String>,
    steps: Vec<MigrationStep>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum MigrationStep {
    RenamePredicate(RenamePredicateStep),
    RenameField(RenameFieldStep),
    RemapValue(RemapValueStep),
    SplitSlot(SplitSlotStep),
    ChangeStorage(ChangeStorageStep),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenamePredicateStep {
    rename_predicate: RenamePair,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameFieldStep {
    rename_field: ScopedRename,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RemapValueStep {
    remap_value: RemapValue,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SplitSlotStep {
    split_slot: SplitSlot,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeStorageStep {
    change_storage: ChangeStorage,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenamePair {
    from: String,
    to: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScopedRename {
    from: String,
    to: String,
    schema: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RemapValue {
    field: String,
    map: Map<String, Value>,
    schema: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SplitSlot {
    field: String,
    delimiter: String,
    schema: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeStorage {
    field: String,
    from: String,
    to: String,
    placement: Option<String>,
}

fn invalid(message: impl Into<String>) -> Error {
    Error::InvalidPath(message.into())
}

fn io_error(path: &Path, source: std::io::Error) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn data_dir(vault: &Vault, data_dir: &Path) -> Result<PathBuf> {
    let preliminary = crate::index::inspect_storage_location(data_dir, vault.root(), &[]);
    if preliminary.inside_vault {
        return Err(Error::IndexInsideVault(preliminary.path));
    }
    if preliminary.unresolved_symlink {
        return Err(Error::Catalog(format!(
            "migration data directory contains an unresolved symlink: {}",
            preliminary.path.display()
        )));
    }
    if matches!(
        preliminary.filesystem,
        FilesystemKind::Network | FilesystemKind::Fuse
    ) {
        return Err(Error::IndexOnNetworkDrive(preliminary.path));
    }
    let settings = SyncSettings::load(data_dir);
    if !settings.problems.is_empty() {
        return Err(Error::Catalog(settings.problems.join("; ")));
    }
    let location =
        crate::index::inspect_storage_location(data_dir, vault.root(), &settings.sync_roots);
    if location.inside_vault {
        return Err(Error::IndexInsideVault(location.path));
    }
    if location.unresolved_symlink {
        return Err(Error::Catalog(format!(
            "migration data directory contains an unresolved symlink: {}",
            location.path.display()
        )));
    }
    if let Some((sync_root, reason)) = location.sync_root {
        return Err(Error::Catalog(format!(
            "migration journal must be outside sync root {} ({reason})",
            sync_root.display()
        )));
    }
    if matches!(
        location.filesystem,
        FilesystemKind::Network | FilesystemKind::Fuse
    ) {
        return Err(Error::IndexOnNetworkDrive(location.path));
    }
    Ok(location.path)
}

fn read_app_file(
    root: &Path,
    relative: &str,
    max_size: Option<u64>,
) -> Result<Option<(Vec<u8>, Revision)>> {
    let path = root.join(relative);
    match crate::note::read_file_bounded_in_root(&path, Some(root), max_size) {
        Ok(file) => Ok(Some((file.bytes, file.revision))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(io_error(&path, source)),
    }
}

fn read_spec(vault: &Vault, id: &str) -> Result<(MigrationSpec, String)> {
    if !valid_id(id) {
        return Err(invalid(
            "migration ID may contain only letters, digits, '-' and '_'",
        ));
    }
    let path = format!(".notes-app/migrations/{id}.json");
    let (bytes, _) = read_app_file(vault.root(), &path, Some(MAX_MIGRATION_SPEC_BYTES))?
        .ok_or_else(|| invalid(format!("migration not found: {id}")))?;
    parse_spec(id, &bytes)
}

fn parse_spec(id: &str, bytes: &[u8]) -> Result<(MigrationSpec, String)> {
    let json = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let spec: MigrationSpec = serde_json::from_slice(json)
        .map_err(|error| Error::Catalog(format!("invalid migration spec '{id}': {error}")))?;
    if spec.id != id || spec.steps.is_empty() {
        return Err(Error::Catalog(format!(
            "migration spec '{id}' must have the requested ID and at least one step"
        )));
    }
    for step in &spec.steps {
        match step {
            MigrationStep::RenamePredicate(step) => {
                validate_rename(&step.rename_predicate.from, &step.rename_predicate.to)?
            }
            MigrationStep::RenameField(step) => {
                validate_rename(&step.rename_field.from, &step.rename_field.to)?;
                validate_schema_selector(step.rename_field.schema.as_deref())?;
            }
            MigrationStep::RemapValue(step) => {
                validate_field_selector(&step.remap_value.field, "remap_value")?;
                validate_schema_selector(step.remap_value.schema.as_deref())?;
            }
            MigrationStep::SplitSlot(step) => {
                validate_field_selector(&step.split_slot.field, "split_slot")?;
                validate_schema_selector(step.split_slot.schema.as_deref())?;
            }
            MigrationStep::ChangeStorage(step) => {
                let change = &step.change_storage;
                validate_field_selector(&change.field, "change_storage")?;
                if !matches!(change.from.as_str(), "markdown" | "app")
                    || !matches!(change.to.as_str(), "markdown" | "app")
                    || change.from == change.to
                {
                    return Err(Error::Catalog(
                        "change_storage must move between markdown and app".into(),
                    ));
                }
                if change
                    .placement
                    .as_deref()
                    .is_some_and(|placement| !matches!(placement, "frontmatter" | "inline"))
                {
                    return Err(Error::Catalog(
                        "change_storage placement must be frontmatter or inline".into(),
                    ));
                }
            }
        }
    }
    let hash = blake3::hash(bytes).to_hex().to_string();
    Ok((spec, hash))
}

fn validate_field_selector(field: &str, operation: &str) -> Result<()> {
    if field.trim().is_empty() {
        return Err(Error::Catalog(format!("{operation} field cannot be empty")));
    }
    Ok(())
}

fn validate_schema_selector(schema: Option<&str>) -> Result<()> {
    if schema.is_some_and(|schema| schema.trim().is_empty()) {
        return Err(Error::Catalog(
            "migration schema selector cannot be empty".into(),
        ));
    }
    Ok(())
}

fn validate_rename(from: &str, to: &str) -> Result<()> {
    if from.trim().is_empty()
        || to.trim().is_empty()
        || from == to
        || from.contains(['\n', '\r'])
        || to.contains(['\n', '\r'])
        || from.contains("::")
        || to.contains("::")
    {
        return Err(Error::Catalog(
            "migration rename needs distinct, non-empty names".into(),
        ));
    }
    Ok(())
}

fn schema_id(path: &str, value: &Value) -> String {
    value
        .get("$id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            Path::new(path)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .strip_suffix(".schema.json")
                .unwrap_or_default()
                .to_string()
        })
}

fn safe_schema_files(root: &Path) -> Result<Vec<SchemaFile>> {
    if !safe_dir(root, ".notes-app")? {
        return Ok(Vec::new());
    }
    let relative_dir = ".notes-app/schemas";
    let dir = root.join(relative_dir);
    let metadata = match fs::symlink_metadata(&dir) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(io_error(&dir, source)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(invalid(format!("{} must be a real folder", dir.display())));
    }
    let entries = fs::read_dir(&dir).map_err(|source| io_error(&dir, source))?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| io_error(&dir, source))?;
        let file_type = entry
            .file_type()
            .map_err(|source| io_error(&entry.path(), source))?;
        if entry.path().extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if file_type.is_symlink() {
            return Err(invalid(format!(
                "{} must be a regular schema file",
                entry.path().display()
            )));
        }
        if !file_type.is_file() {
            continue;
        }
        paths.push(entry.file_name().to_string_lossy().into_owned());
    }
    paths.sort();
    let mut files = Vec::new();
    for name in paths {
        let relative = format!("{relative_dir}/{name}");
        let (bytes, revision) = read_app_file(root, &relative, Some(MAX_MIGRATION_CONFIG_BYTES))?
            .ok_or_else(|| Error::FileUnavailable(relative.clone()))?;
        let json = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        let value = serde_json::from_slice(json).map_err(|error| {
            Error::Catalog(format!("invalid schema file '{relative}': {error}"))
        })?;
        files.push((relative, value, bytes, revision, false));
    }
    Ok(files)
}

fn mutate_schema(value: &mut Value, step: &MigrationStep, current_id: &str) -> Result<bool> {
    let Some(properties) = value.get_mut("properties").and_then(Value::as_object_mut) else {
        return Ok(false);
    };
    match step {
        MigrationStep::RenamePredicate(step) => {
            let rename = &step.rename_predicate;
            rename_object_key_case_insensitive(properties, &rename.from, &rename.to)
        }
        MigrationStep::RenameField(step) => {
            let rename = &step.rename_field;
            if rename
                .schema
                .as_deref()
                .is_some_and(|schema| schema != current_id)
            {
                return Ok(false);
            }
            rename_object_key_case_insensitive(properties, &rename.from, &rename.to)
        }
        MigrationStep::RemapValue(step) => {
            let remap = &step.remap_value;
            if remap
                .schema
                .as_deref()
                .is_some_and(|schema| schema != current_id)
            {
                return Ok(false);
            }
            let Some(field_key) = case_insensitive_object_key(properties, &remap.field)? else {
                return Ok(false);
            };
            let field = properties.get_mut(&field_key).expect("key was found above");
            let mut changed = false;
            if let Some(values) = field.get_mut("enum").and_then(Value::as_array_mut) {
                for value in values {
                    if let Some(replacement) = remap.map.get(&value_key(value))
                        && value != replacement
                    {
                        *value = replacement.clone();
                        changed = true;
                    }
                }
            }
            if let Some(value) = field.get_mut("const")
                && let Some(replacement) = remap.map.get(&value_key(value))
                && value != replacement
            {
                *value = replacement.clone();
                changed = true;
            }
            Ok(changed)
        }
        MigrationStep::SplitSlot(step) => {
            let _ = (&step.split_slot, current_id);
            Ok(false)
        }
        MigrationStep::ChangeStorage(step) => {
            let change = &step.change_storage;
            let Some(field_key) = case_insensitive_object_key(properties, &change.field)? else {
                return Ok(false);
            };
            let field = properties.get_mut(&field_key).expect("key was found above");
            if field
                .get("x-notes")
                .and_then(Value::as_object)
                .is_some_and(|notes| notes.contains_key("formula"))
            {
                return Ok(false);
            }
            let current_storage = field
                .get("x-notes")
                .and_then(Value::as_object)
                .and_then(|notes| notes.get("storage"))
                .and_then(Value::as_str)
                .unwrap_or("markdown");
            if current_storage != change.from {
                return Ok(false);
            }
            let notes = field
                .as_object_mut()
                .ok_or_else(|| Error::Catalog("schema field must be an object".into()))?
                .entry("x-notes")
                .or_insert_with(|| Value::Object(Map::new()));
            let notes = notes
                .as_object_mut()
                .ok_or_else(|| Error::Catalog("schema field x-notes must be an object".into()))?;
            notes.insert("storage".into(), Value::String(change.to.clone()));
            if let Some(placement) = &change.placement {
                notes.insert("placement".into(), Value::String(placement.clone()));
            }
            Ok(true)
        }
    }
}

fn rename_object_key(map: &mut Map<String, Value>, from: &str, to: &str) -> Result<bool> {
    if !map.contains_key(from) {
        return Ok(false);
    }
    if map.contains_key(to) {
        return Err(Error::Catalog(format!(
            "migration cannot rename '{from}' to existing key '{to}'"
        )));
    }
    let value = map.remove(from).expect("key checked above");
    map.insert(to.to_string(), value);
    Ok(true)
}

fn case_insensitive_object_key(map: &Map<String, Value>, wanted: &str) -> Result<Option<String>> {
    let mut matches = map.keys().filter(|key| key.eq_ignore_ascii_case(wanted));
    let Some(found) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some() {
        return Err(Error::Catalog(format!(
            "migration field '{wanted}' is ambiguous in the schema"
        )));
    }
    Ok(Some(found.clone()))
}

fn rename_object_key_case_insensitive(
    map: &mut Map<String, Value>,
    from: &str,
    to: &str,
) -> Result<bool> {
    let Some(existing) = case_insensitive_object_key(map, from)? else {
        return Ok(false);
    };
    if !from.eq_ignore_ascii_case(to) && map.keys().any(|key| key.eq_ignore_ascii_case(to)) {
        return Err(Error::Catalog(format!(
            "migration cannot rename '{from}' to existing key '{to}'"
        )));
    }
    let value = map.remove(&existing).expect("key was found above");
    map.insert(to.to_string(), value);
    Ok(true)
}

fn value_key(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        Value::Null => "null".into(),
        _ => value.to_string(),
    }
}

fn json_bytes(original: &[u8], value: &Value) -> Result<Vec<u8>> {
    let mut saw_lf = false;
    let mut saw_crlf = false;
    let mut saw_cr = false;
    let mut index = usize::from(original.starts_with(b"\xEF\xBB\xBF")) * 3;
    while index < original.len() {
        match original[index] {
            b'\r' if original.get(index + 1) == Some(&b'\n') => {
                saw_crlf = true;
                index += 2;
            }
            b'\r' => {
                saw_cr = true;
                index += 1;
            }
            b'\n' => {
                saw_lf = true;
                index += 1;
            }
            _ => index += 1,
        }
    }
    if usize::from(saw_lf) + usize::from(saw_crlf) + usize::from(saw_cr) > 1 {
        return Err(Error::UnsafePatch(
            "mixed line endings cannot be preserved in this JSON file".into(),
        ));
    }
    let newline: &[u8] = if saw_crlf {
        b"\r\n"
    } else if saw_cr {
        b"\r"
    } else {
        b"\n"
    };
    let had_final_newline = original.ends_with(b"\n") || original.ends_with(b"\r");
    let mut formatted = serde_json::to_vec_pretty(value)
        .map_err(|error| Error::Catalog(format!("could not encode migration JSON: {error}")))?;
    if newline != b"\n" {
        let mut converted = Vec::with_capacity(formatted.len() + formatted.len() / 16);
        for byte in formatted.drain(..) {
            if byte == b'\n' {
                converted.extend_from_slice(newline);
            } else {
                converted.push(byte);
            }
        }
        formatted = converted;
    }
    if had_final_newline {
        formatted.extend_from_slice(newline);
    }
    if original.starts_with(b"\xEF\xBB\xBF") {
        let mut with_bom = Vec::with_capacity(formatted.len() + 3);
        with_bom.extend_from_slice(b"\xEF\xBB\xBF");
        with_bom.extend(formatted);
        return Ok(with_bom);
    }
    Ok(formatted)
}

fn property_key_range(
    source: &str,
    property: &ExtractedProperty,
) -> Option<std::ops::Range<usize>> {
    let value_start = property.value_span.as_ref()?.start as usize;
    if value_start > source.len() || !source.is_char_boundary(value_start) {
        return None;
    }
    let line_start = source[..value_start]
        .rfind(['\n', '\r'])
        .map_or(0, |at| at + 1);
    let prefix = &source[line_start..value_start];
    match property.origin {
        PropertyOrigin::Frontmatter => {
            let colon = prefix.rfind(':')?;
            let raw = &prefix[..colon];
            let leading = raw.len() - raw.trim_start().len();
            let end = raw.trim_end().len();
            Some(line_start + leading..line_start + end)
        }
        PropertyOrigin::Line => {
            let separator = prefix.rfind("::")?;
            let raw = &prefix[..separator];
            let trimmed = raw.trim();
            let key = trimmed
                .strip_prefix("- ")
                .or_else(|| trimmed.strip_prefix("* "))
                .or_else(|| trimmed.strip_prefix("+ "))
                .unwrap_or(trimmed);
            let start = raw.rfind(key)?;
            Some(line_start + start..line_start + start + key.len())
        }
        PropertyOrigin::Span => {
            let separator = prefix.rfind("::")?;
            let raw = &prefix[..separator];
            let open = raw.rfind(['[', '('])? + 1;
            let key = raw[open..].trim();
            let start = raw[open..].find(key)? + open;
            Some(line_start + start..line_start + start + key.len())
        }
        _ => None,
    }
}

fn property_key_replacement(property: &ExtractedProperty, key: &str) -> Result<String> {
    if key.contains(['\n', '\r']) || key.contains("::") {
        return Err(Error::UnsafePatch(
            "a property name cannot be represented in this Markdown syntax".into(),
        ));
    }
    match property.origin {
        PropertyOrigin::Frontmatter => Ok(crate::metadata::migration_key_yaml_string(key)),
        PropertyOrigin::Line => Ok(key.to_string()),
        PropertyOrigin::Span if key.contains(['[', ']', '(', ')']) => Err(Error::UnsafePatch(
            "a property name cannot be represented in this inline span syntax".into(),
        )),
        PropertyOrigin::Span => Ok(key.to_string()),
        _ => Err(Error::UnsafePatch(
            "this property origin cannot be renamed in Markdown".into(),
        )),
    }
}

fn apply_edits(source: &str, mut edits: Vec<(std::ops::Range<usize>, String)>) -> Result<String> {
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    if edits.windows(2).any(|pair| pair[0].0.end > pair[1].0.start) {
        return Err(Error::UnsafePatch("migration edits overlap".into()));
    }
    let mut output = source.to_string();
    for (range, replacement) in edits.into_iter().rev() {
        if range.end > output.len()
            || !output.is_char_boundary(range.start)
            || !output.is_char_boundary(range.end)
        {
            return Err(Error::UnsafePatch(
                "migration edit is outside the note".into(),
            ));
        }
        output.replace_range(range, &replacement);
    }
    Ok(output)
}

fn matches_schema(
    registry: &SchemaRegistry,
    path: &str,
    source: &str,
    block_ids: &[String],
    schema: Option<&str>,
    app_properties: &[ExtractedProperty],
) -> Result<bool> {
    let Some(schema) = schema else {
        return Ok(true);
    };
    let analysis = analyze(source);
    let metadata = extract_properties(source, &analysis, block_ids);
    let mut properties = metadata.properties;
    properties.extend_from_slice(app_properties);
    let resolved = registry.resolve(path, &properties);
    Ok(resolved.matched.iter().any(|id| id == schema))
}

fn validate_note_rename(properties: &[ExtractedProperty], from: &str, to: &str) -> Result<()> {
    let sources = properties
        .iter()
        .filter(|property| property.key.eq_ignore_ascii_case(from))
        .collect::<Vec<_>>();
    for source in &sources {
        if source.conflicted
            || sources
                .iter()
                .filter(|candidate| candidate.block_id == source.block_id)
                .count()
                != 1
            || properties.iter().any(|candidate| {
                candidate.key.eq_ignore_ascii_case(to) && candidate.block_id == source.block_id
            })
        {
            return Err(Error::UnsafePatch(format!(
                "cannot safely rename '{}' to '{}' in one property scope",
                from, to
            )));
        }
    }
    Ok(())
}

fn split_slot_value(value: &str, delimiter: &str) -> Value {
    Value::Array(
        value
            .split(delimiter)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| {
                Value::String(if value.starts_with("[[") && value.ends_with("]]") {
                    value.to_string()
                } else {
                    format!("[[{value}]]")
                })
            })
            .collect(),
    )
}

fn apply_note_step(
    registry: &SchemaRegistry,
    path: &str,
    source: &str,
    block_ids: &[String],
    app_properties: &[ExtractedProperty],
    step: &MigrationStep,
) -> Result<String> {
    let analysis = analyze(source);
    let metadata = extract_properties(source, &analysis, block_ids);
    let mut key_edits = Vec::new();
    let mut value_edits = Vec::new();
    match step {
        MigrationStep::RenamePredicate(step) => {
            let (from, to) = (&step.rename_predicate.from, &step.rename_predicate.to);
            rename::validate_relation_rename(&metadata.properties, from, to)?;
            value_edits = rename::typed_link_edits(source, &analysis, from, to)?;
            for property in &metadata.properties {
                if property
                    .key
                    .eq_ignore_ascii_case(&step.rename_predicate.from)
                    && let Some(range) = property_key_range(source, property)
                {
                    key_edits.push((
                        range,
                        property_key_replacement(property, &step.rename_predicate.to)?,
                    ));
                }
            }
        }
        MigrationStep::RenameField(step) => {
            let rename = &step.rename_field;
            if !matches_schema(
                registry,
                path,
                source,
                block_ids,
                rename.schema.as_deref(),
                app_properties,
            )? {
                return Ok(source.to_string());
            }
            validate_note_rename(&metadata.properties, &rename.from, &rename.to)?;
            for property in &metadata.properties {
                if property.key.eq_ignore_ascii_case(&rename.from)
                    && let Some(range) = property_key_range(source, property)
                {
                    key_edits.push((range, property_key_replacement(property, &rename.to)?));
                }
            }
        }
        MigrationStep::RemapValue(step) => {
            let remap = &step.remap_value;
            if !matches_schema(
                registry,
                path,
                source,
                block_ids,
                remap.schema.as_deref(),
                app_properties,
            )? {
                return Ok(source.to_string());
            }
            for property in &metadata.properties {
                if !property.key.eq_ignore_ascii_case(&remap.field) || property.conflicted {
                    continue;
                }
                if let Some(value) = remap.map.get(&value_key(&property.value))
                    && let Some(span) = &property.value_span
                {
                    value_edits.push((span.start as usize..span.end as usize, value.to_string()));
                }
            }
        }
        MigrationStep::SplitSlot(step) => {
            let split = &step.split_slot;
            if !matches_schema(
                registry,
                path,
                source,
                block_ids,
                split.schema.as_deref(),
                app_properties,
            )? {
                return Ok(source.to_string());
            }
            for property in &metadata.properties {
                if !property.key.eq_ignore_ascii_case(&split.field) || property.conflicted {
                    continue;
                }
                let (Some(value), Some(span)) =
                    (property.value.as_str(), property.value_span.as_ref())
                else {
                    continue;
                };
                value_edits.push((
                    span.start as usize..span.end as usize,
                    split_slot_value(value, &split.delimiter).to_string(),
                ));
            }
        }
        MigrationStep::ChangeStorage(_) => return Ok(source.to_string()),
    }
    apply_edits(source, key_edits.into_iter().chain(value_edits).collect())
}

#[derive(Clone)]
struct MigrationScope {
    target: PropertyTarget,
    fingerprint: Option<BlockFingerprint>,
    entity: Option<String>,
}

type CatalogMigrationValues = Vec<(ExtractedProperty, MigrationScope, AppPropertyState, String)>;

struct MigrationNoteContext<'a> {
    registry: &'a SchemaRegistry,
    catalog: &'a Catalog,
    path: &'a str,
    source: &'a str,
    block_ids: &'a [String],
    scopes: &'a [MigrationScope],
    catalog_values: &'a CatalogMigrationValues,
}

struct StorageStepPlan {
    source: String,
    actions: Vec<JournalCatalogAction>,
    changes: Vec<MigrationCatalogChange>,
    skipped: Vec<MigrationSkip>,
}

fn property_type(value: &Value) -> PropertyType {
    match value {
        Value::Bool(_) => PropertyType::Boolean,
        Value::Number(_) => PropertyType::Number,
        Value::Array(_) => PropertyType::List,
        _ => PropertyType::Text,
    }
}

fn app_properties_for_scopes(
    catalog: &Catalog,
    scopes: &[MigrationScope],
    app_properties: &HashMap<String, Vec<AppPropertyEntry>>,
) -> Result<CatalogMigrationValues> {
    let mut out = Vec::new();
    for scope in scopes {
        let Some(entity) = &scope.entity else {
            continue;
        };
        let canonical = catalog.resolve_identity(entity)?;
        let Some(entries) = app_properties.get(&canonical) else {
            continue;
        };
        for entry in entries {
            let value = entry.state.value.clone().unwrap_or(Value::Null);
            out.push((
                ExtractedProperty {
                    block_id: match scope.target {
                        PropertyTarget::File => None,
                        PropertyTarget::Block(ref id) => Some(id.clone()),
                    },
                    block_ordinal: None,
                    key: entry.key.clone(),
                    origin: PropertyOrigin::Catalog,
                    value_type: property_type(&value),
                    value,
                    value_span: None,
                    remove_span: crate::metadata::ByteSpan { start: 0, end: 0 },
                    conflicted: entry.state.conflicted,
                },
                scope.clone(),
                entry.state.clone(),
                entry.entity.clone(),
            ));
        }
    }
    Ok(out)
}

fn target_for_property(
    property: &ExtractedProperty,
    scopes: &[MigrationScope],
) -> Option<MigrationScope> {
    scopes
        .iter()
        .find(|scope| match (&scope.target, &property.block_id) {
            (PropertyTarget::File, None) => true,
            (PropertyTarget::Block(scope_id), Some(property_id)) => scope_id == property_id,
            _ => false,
        })
        .cloned()
}

fn migration_catalog_change(
    path: &str,
    scope: &MigrationScope,
    key: &str,
    operation: &str,
    value: Option<Value>,
) -> MigrationCatalogChange {
    MigrationCatalogChange {
        path: path.to_string(),
        target: scope.target.clone(),
        key: key.to_string(),
        operation: operation.to_string(),
        value,
    }
}

fn storage_step_plan(
    note: &MigrationNoteContext<'_>,
    change: &ChangeStorage,
) -> Result<StorageStepPlan> {
    let analysis = analyze(note.source);
    let markdown = extract_properties(note.source, &analysis, note.block_ids);
    let mut all_properties = markdown.properties.clone();
    all_properties.extend(
        note.catalog_values
            .iter()
            .filter(|(_, _, state, _)| state.present || state.conflicted)
            .map(|(property, _, _, _)| property.clone()),
    );
    let resolved = note.registry.resolve(note.path, &all_properties);
    let Some((field_name, field)) = resolved
        .fields
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(&change.field))
    else {
        return Ok(StorageStepPlan {
            source: note.source.to_string(),
            actions: Vec::new(),
            changes: Vec::new(),
            skipped: Vec::new(),
        });
    };
    if field.storage != change.from {
        return Ok(StorageStepPlan {
            source: note.source.to_string(),
            actions: Vec::new(),
            changes: Vec::new(),
            skipped: Vec::new(),
        });
    }
    if field.formula.is_some() {
        return Ok(StorageStepPlan {
            source: note.source.to_string(),
            actions: Vec::new(),
            changes: Vec::new(),
            skipped: vec![MigrationSkip {
                path: note.path.to_string(),
                reason: format!("derived_field:{}", field_name),
            }],
        });
    }

    let mut out = note.source.to_string();
    let mut actions = Vec::new();
    let mut changes = Vec::new();
    let mut skipped = Vec::new();
    if change.from == "markdown" {
        let matching = markdown
            .properties
            .iter()
            .filter(|property| property.key.eq_ignore_ascii_case(field_name))
            .cloned()
            .collect::<Vec<_>>();
        for property in matching {
            let Some(scope) = target_for_property(&property, note.scopes) else {
                continue;
            };
            if property.conflicted
                || markdown
                    .properties
                    .iter()
                    .filter(|candidate| {
                        candidate.key.eq_ignore_ascii_case(&property.key)
                            && candidate.block_id == property.block_id
                    })
                    .count()
                    != 1
            {
                skipped.push(MigrationSkip {
                    path: note.path.to_string(),
                    reason: format!("property_conflict:{}", property.key),
                });
                continue;
            }
            let entity = match (&scope.target, &scope.entity) {
                (PropertyTarget::File, Some(entity)) => entity.clone(),
                (PropertyTarget::File, None) => String::new(),
                (PropertyTarget::Block(id), _) => id.clone(),
            };
            let existing_apps = note
                .catalog_values
                .iter()
                .filter(|(candidate, candidate_scope, _, _)| {
                    candidate.key.eq_ignore_ascii_case(&property.key)
                        && candidate_scope.target == scope.target
                })
                .collect::<Vec<_>>();
            if existing_apps.len() > 1 {
                skipped.push(MigrationSkip {
                    path: note.path.to_string(),
                    reason: format!("catalog_conflict:{}", property.key),
                });
                continue;
            }
            let existing_app = existing_apps.first().copied();
            let (app_entity, state) = if let Some((_, _, state, app_entity)) = existing_app {
                (Some(app_entity.clone()), state.clone())
            } else if entity.is_empty() {
                (
                    None,
                    AppPropertyState {
                        value: None,
                        heads: Vec::new(),
                        conflicted: false,
                        present: false,
                    },
                )
            } else {
                (
                    Some(entity.clone()),
                    note.catalog.app_property(&entity, &property.key),
                )
            };
            if state.conflicted || (state.present && state.value.as_ref() != Some(&property.value))
            {
                skipped.push(MigrationSkip {
                    path: note.path.to_string(),
                    reason: format!("catalog_conflict:{}", property.key),
                });
                continue;
            }
            if !state.present {
                actions.push(JournalCatalogAction {
                    path: note.path.to_string(),
                    target: scope.target.clone(),
                    fingerprint: scope.fingerprint.clone(),
                    entity: app_entity
                        .filter(|entity| !entity.starts_with(crate::catalog::PROVISIONAL_PREFIX)),
                    key: property.key.clone(),
                    value: Some(property.value.clone()),
                    expected_heads: state.heads,
                    dependencies: Vec::new(),
                    phase: CatalogPhase::AfterNotes,
                    requires_file: false,
                });
                changes.push(migration_catalog_change(
                    note.path,
                    &scope,
                    &property.key,
                    "set",
                    Some(property.value.clone()),
                ));
            }
            out = crate::metadata::migration_property_patch_text(
                note.catalog,
                note.path,
                &out,
                note.block_ids,
                scope.target.clone(),
                &property.key,
                PropertyPatch::Remove,
            )?;
        }
    } else {
        for (property, scope, state, entity) in note.catalog_values {
            if !property.key.eq_ignore_ascii_case(field_name) {
                continue;
            }
            if note
                .catalog_values
                .iter()
                .filter(|(candidate, candidate_scope, _, _)| {
                    candidate.key.eq_ignore_ascii_case(&property.key)
                        && candidate_scope.target == scope.target
                })
                .count()
                > 1
            {
                skipped.push(MigrationSkip {
                    path: note.path.to_string(),
                    reason: format!("catalog_conflict:{}", property.key),
                });
                continue;
            }
            if state.conflicted {
                skipped.push(MigrationSkip {
                    path: note.path.to_string(),
                    reason: format!("catalog_conflict:{}", property.key),
                });
                continue;
            }
            if !state.present {
                continue;
            }
            let placement = change
                .placement
                .as_deref()
                .or(field.placement.as_deref())
                .or(Some(match scope.target {
                    PropertyTarget::File => "frontmatter",
                    PropertyTarget::Block(_) => "inline",
                }));
            if crate::metadata::validate_property_placement("markdown", placement, &scope.target)
                .is_err()
            {
                skipped.push(MigrationSkip {
                    path: note.path.to_string(),
                    reason: format!("unrepresentable_placement:{}", property.key),
                });
                continue;
            }
            let existing = markdown
                .properties
                .iter()
                .filter(|candidate| {
                    candidate.key.eq_ignore_ascii_case(&property.key)
                        && candidate.block_id == property.block_id
                })
                .collect::<Vec<_>>();
            if existing.len() > 1 || existing.iter().any(|candidate| candidate.conflicted) {
                skipped.push(MigrationSkip {
                    path: note.path.to_string(),
                    reason: format!("property_conflict:{}", property.key),
                });
                continue;
            }
            let already_equal = existing
                .first()
                .is_some_and(|candidate| candidate.value == property.value);
            if !existing.is_empty() && !already_equal {
                skipped.push(MigrationSkip {
                    path: note.path.to_string(),
                    reason: format!("property_conflict:{}", property.key),
                });
                continue;
            }
            if !already_equal {
                out = crate::metadata::migration_property_patch_text(
                    note.catalog,
                    note.path,
                    &out,
                    note.block_ids,
                    scope.target.clone(),
                    &property.key,
                    PropertyPatch::Add(property.value.clone()),
                )?;
            }
            actions.push(JournalCatalogAction {
                path: note.path.to_string(),
                target: scope.target.clone(),
                fingerprint: scope.fingerprint.clone(),
                entity: Some(entity.clone()),
                key: property.key.clone(),
                value: None,
                expected_heads: state.heads.clone(),
                dependencies: Vec::new(),
                phase: CatalogPhase::AfterFiles,
                requires_file: !already_equal,
            });
            changes.push(migration_catalog_change(
                note.path,
                scope,
                &property.key,
                "retire",
                None,
            ));
        }
    }
    Ok(StorageStepPlan {
        source: out,
        actions,
        changes,
        skipped,
    })
}

fn app_step_plan(
    registry: &SchemaRegistry,
    catalog: &Catalog,
    path: &str,
    source: &str,
    block_ids: &[String],
    catalog_values: &CatalogMigrationValues,
    step: &MigrationStep,
) -> Result<(
    Vec<JournalCatalogAction>,
    Vec<MigrationCatalogChange>,
    Vec<MigrationSkip>,
)> {
    let analysis = analyze(source);
    let metadata = extract_properties(source, &analysis, block_ids);
    let mut properties = metadata.properties;
    properties.extend(
        catalog_values
            .iter()
            .filter(|(_, _, state, _)| state.present || state.conflicted)
            .map(|(property, _, _, _)| property.clone()),
    );
    let resolved = registry.resolve(path, &properties);
    let schema_matches = |schema: Option<&str>| {
        schema.is_none_or(|schema| resolved.matched.iter().any(|id| id == schema))
    };
    let (from, to, schema) = match step {
        MigrationStep::RenamePredicate(step) => (
            step.rename_predicate.from.as_str(),
            Some(step.rename_predicate.to.as_str()),
            None,
        ),
        MigrationStep::RenameField(step) => (
            step.rename_field.from.as_str(),
            Some(step.rename_field.to.as_str()),
            step.rename_field.schema.as_deref(),
        ),
        MigrationStep::RemapValue(step) => (
            step.remap_value.field.as_str(),
            None,
            step.remap_value.schema.as_deref(),
        ),
        MigrationStep::SplitSlot(step) => (
            step.split_slot.field.as_str(),
            None,
            step.split_slot.schema.as_deref(),
        ),
        _ => return Ok((Vec::new(), Vec::new(), Vec::new())),
    };
    if !schema_matches(schema) {
        return Ok((Vec::new(), Vec::new(), Vec::new()));
    }
    let mut actions = Vec::new();
    let mut changes = Vec::new();
    let mut skipped = Vec::new();
    for (property, scope, state, entity) in catalog_values {
        if !property.key.eq_ignore_ascii_case(from) || !state.present {
            continue;
        }
        if catalog_values
            .iter()
            .filter(|(candidate, candidate_scope, _, _)| {
                candidate.key.eq_ignore_ascii_case(&property.key)
                    && candidate_scope.target == scope.target
            })
            .count()
            > 1
        {
            skipped.push(MigrationSkip {
                path: path.to_string(),
                reason: format!("catalog_conflict:{}", property.key),
            });
            continue;
        }
        if state.conflicted {
            skipped.push(MigrationSkip {
                path: path.to_string(),
                reason: format!("catalog_conflict:{}", property.key),
            });
            continue;
        }
        if let Some(to) = to {
            let destination = catalog.app_property(entity, to);
            if destination.conflicted
                || (destination.present && destination.value.as_ref() != Some(&property.value))
            {
                skipped.push(MigrationSkip {
                    path: path.to_string(),
                    reason: format!("catalog_conflict:{to}"),
                });
                continue;
            }
            if !destination.present {
                actions.push(JournalCatalogAction {
                    path: path.to_string(),
                    target: scope.target.clone(),
                    fingerprint: scope.fingerprint.clone(),
                    entity: Some(entity.clone()),
                    key: to.to_string(),
                    value: Some(property.value.clone()),
                    expected_heads: destination.heads,
                    dependencies: Vec::new(),
                    phase: CatalogPhase::AfterNotes,
                    requires_file: false,
                });
                changes.push(migration_catalog_change(
                    path,
                    scope,
                    to,
                    "set",
                    Some(property.value.clone()),
                ));
            }
            actions.push(JournalCatalogAction {
                path: path.to_string(),
                target: scope.target.clone(),
                fingerprint: scope.fingerprint.clone(),
                entity: Some(entity.clone()),
                key: property.key.clone(),
                value: None,
                expected_heads: state.heads.clone(),
                dependencies: Vec::new(),
                phase: CatalogPhase::AfterFiles,
                requires_file: false,
            });
            changes.push(migration_catalog_change(
                path,
                scope,
                &property.key,
                "retire",
                None,
            ));
        } else if let MigrationStep::RemapValue(remap) = step
            && let Some(replacement) = remap.remap_value.map.get(&value_key(&property.value))
            && replacement != &property.value
        {
            actions.push(JournalCatalogAction {
                path: path.to_string(),
                target: scope.target.clone(),
                fingerprint: scope.fingerprint.clone(),
                entity: Some(entity.clone()),
                key: property.key.clone(),
                value: Some(replacement.clone()),
                expected_heads: state.heads.clone(),
                dependencies: Vec::new(),
                phase: CatalogPhase::AfterNotes,
                requires_file: false,
            });
            changes.push(migration_catalog_change(
                path,
                scope,
                &property.key,
                "set",
                Some(replacement.clone()),
            ));
        } else if let MigrationStep::SplitSlot(split) = step
            && let Some(value) = property.value.as_str()
        {
            let replacement = split_slot_value(value, &split.split_slot.delimiter);
            if replacement != property.value {
                actions.push(JournalCatalogAction {
                    path: path.to_string(),
                    target: scope.target.clone(),
                    fingerprint: scope.fingerprint.clone(),
                    entity: Some(entity.clone()),
                    key: property.key.clone(),
                    value: Some(replacement.clone()),
                    expected_heads: state.heads.clone(),
                    dependencies: Vec::new(),
                    phase: CatalogPhase::AfterNotes,
                    requires_file: false,
                });
                changes.push(migration_catalog_change(
                    path,
                    scope,
                    &property.key,
                    "set",
                    Some(replacement),
                ));
            }
        }
    }
    Ok((actions, changes, skipped))
}

fn diff_patch(before: &str, after: &str) -> Vec<MigrationPatch> {
    if before == after {
        return Vec::new();
    }
    let before_bytes = before.as_bytes();
    let after_bytes = after.as_bytes();
    let mut prefix = before_bytes
        .iter()
        .zip(after_bytes)
        .take_while(|(left, right)| left == right)
        .count();
    while !before.is_char_boundary(prefix) || !after.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let mut suffix = before_bytes[prefix..]
        .iter()
        .rev()
        .zip(after_bytes[prefix..].iter().rev())
        .take_while(|(left, right)| left == right)
        .count();
    while suffix > 0
        && (!before.is_char_boundary(before.len() - suffix)
            || !after.is_char_boundary(after.len() - suffix))
    {
        suffix -= 1;
    }
    vec![MigrationPatch {
        start: prefix as u64,
        end: (before.len() - suffix) as u64,
        replacement: after[prefix..after.len() - suffix].to_string(),
    }]
}

fn safe_dir(root: &Path, relative: &str) -> Result<bool> {
    let mut path = root.to_path_buf();
    for component in Path::new(relative).components() {
        let std::path::Component::Normal(component) = component else {
            return Err(invalid("migration directory path is not relative"));
        };
        path.push(component);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(invalid(format!("{} must be a real folder", path.display())));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(source) => return Err(io_error(&path, source)),
        }
    }
    Ok(true)
}

fn config_changes(root: &Path, spec: &MigrationSpec) -> Result<ConfigChangePlan> {
    let mut changed = BTreeMap::new();
    let mut skipped = Vec::new();
    let mut dependencies = Vec::new();
    let mut schema_files = safe_schema_files(root)?;
    let predicates_path = ".notes-app/predicates.json";
    let predicates = read_app_file(root, predicates_path, Some(MAX_MIGRATION_CONFIG_BYTES))?;
    let mut predicate_doc = predicates
        .map(|(bytes, revision)| {
            let json = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
            let value = serde_json::from_slice::<Value>(json)
                .map_err(|error| Error::Catalog(format!("invalid relation file: {error}")))?;
            Ok::<_, Error>((value, bytes, revision, false))
        })
        .transpose()?;
    let mut other_docs = Vec::new();
    for step in &spec.steps {
        if let MigrationStep::RenamePredicate(rename) = step
            && let Some((value, _, _, modified)) = predicate_doc.as_mut()
        {
            let object = value
                .as_object_mut()
                .ok_or_else(|| Error::Catalog("predicates.json must contain an object".into()))?;
            let (from, to) = (&rename.rename_predicate.from, &rename.rename_predicate.to);
            *modified |= rename_object_key(object, from, to)?;
            for entry in object.values_mut().filter_map(Value::as_object_mut) {
                *modified |= rename::rename_references(entry, from, to);
            }
        }
        for (path, value, _, _, modified) in &mut schema_files {
            let id = schema_id(path, value);
            *modified |= mutate_schema(value, step, &id)?;
            if let MigrationStep::RenamePredicate(step) = step {
                let pair = &step.rename_predicate;
                *modified |= rename::rename_in_schema(value, &pair.from, &pair.to);
            }
        }
        if let MigrationStep::RenamePredicate(step) = step {
            let pair = &step.rename_predicate;
            rename::rename_mapped_terms(root, &pair.from, &pair.to, &mut other_docs)?;
        }
    }
    if let Some((value, original, revision, true)) = predicate_doc {
        dependencies.push(predicates_path.to_string());
        match json_bytes(&original, &value) {
            Ok(after) => {
                changed.insert(predicates_path.to_string(), (original, after, revision));
            }
            Err(Error::UnsafePatch(_)) => skipped.push(MigrationSkip {
                path: predicates_path.to_string(),
                reason: "mixed_line_endings".into(),
            }),
            Err(error) => return Err(error),
        }
    }
    for (path, value, original, revision, modified) in schema_files.into_iter().chain(other_docs) {
        if modified {
            dependencies.push(path.clone());
            match json_bytes(&original, &value) {
                Ok(after) => {
                    changed.insert(path, (original, after, revision));
                }
                Err(Error::UnsafePatch(_)) => skipped.push(MigrationSkip {
                    path,
                    reason: "mixed_line_endings".into(),
                }),
                Err(error) => return Err(error),
            }
        }
    }
    let _ = safe_dir(root, ".notes-app/migrations")?;
    dependencies.sort();
    skipped.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.reason.cmp(&right.reason))
    });
    Ok(ConfigChangePlan {
        changes: changed,
        skipped,
        dependencies,
    })
}

fn build_journal(
    vault: &Vault,
    data_dir: &Path,
    catalog: &Catalog,
    spec: &MigrationSpec,
    spec_hash: &str,
) -> Result<MigrationJournal> {
    let schemas = SchemaRegistry::load(vault.root())?;
    let config_plan = config_changes(vault.root(), spec)?;
    let mut changed = config_plan.changes;
    let mut skipped = config_plan.skipped;
    let config_dependencies = config_plan.dependencies;
    for dependency in &config_dependencies {
        if !crate::note::can_lock_file_in_root(&vault.root().join(dependency), vault.root())
            .map_err(|source| io_error(&vault.root().join(dependency), source))?
        {
            changed.remove(dependency);
            skipped.push(MigrationSkip {
                path: dependency.clone(),
                reason: "external_lock".into(),
            });
        }
    }
    let mut app_properties = HashMap::<String, Vec<AppPropertyEntry>>::new();
    for entry in catalog.all_app_properties() {
        let entity = catalog.resolve_identity(&entry.entity)?;
        app_properties.entry(entity).or_default().push(entry);
    }
    let mut note_sources = BTreeMap::<String, (String, String, Revision, u64)>::new();
    let mut catalog_actions = Vec::new();
    let mut catalog_changes = Vec::new();
    for entry in vault
        .entries()
        .iter()
        .filter(|entry| entry.kind == EntryKind::Note)
    {
        let meta = vault.meta(entry.id).unwrap_or_default();
        let file = match vault.read_note_with_max_size(&entry.path, Some(meta.size)) {
            Ok(file) => file,
            Err(error) => {
                skipped.push(MigrationSkip {
                    path: entry.path.clone(),
                    reason: format!("unavailable: {error}"),
                });
                continue;
            }
        };
        let Some(source) = file.text() else {
            skipped.push(MigrationSkip {
                path: entry.path.clone(),
                reason: "invalid_utf8".into(),
            });
            continue;
        };
        let analysis = analyze(source);
        let fingerprints = catalog.fingerprints(&entry.path, source, &analysis);
        let block_ids = catalog.identities_or_provisional(&fingerprints, source)?;
        let note_id = catalog
            .note_identity_for_path(&entry.path)
            .map(|identity| identity.id);
        let mut scopes = vec![MigrationScope {
            target: PropertyTarget::File,
            fingerprint: None,
            entity: note_id,
        }];
        for (fingerprint, id) in fingerprints.iter().zip(&block_ids) {
            let canonical = catalog.resolve_identity(id)?;
            scopes.push(MigrationScope {
                target: PropertyTarget::Block(canonical.clone()),
                fingerprint: Some(fingerprint.clone()),
                entity: Some(canonical),
            });
        }
        let catalog_values = app_properties_for_scopes(catalog, &scopes, &app_properties)?;
        let catalog_metadata = catalog_values
            .iter()
            .filter(|(_, _, state, _)| state.present || state.conflicted)
            .map(|(property, _, _, _)| property.clone())
            .collect::<Vec<_>>();
        let note_action_start = catalog_actions.len();
        let note_change_start = catalog_changes.len();
        let mut after = source.to_string();
        let plan_result = (|| -> Result<()> {
            for step in &spec.steps {
                match step {
                    MigrationStep::ChangeStorage(step) => {
                        let context = MigrationNoteContext {
                            registry: &schemas,
                            catalog,
                            path: &entry.path,
                            source: &after,
                            block_ids: &block_ids,
                            scopes: &scopes,
                            catalog_values: &catalog_values,
                        };
                        let planned = storage_step_plan(&context, &step.change_storage)?;
                        after = planned.source;
                        catalog_actions.extend(planned.actions);
                        catalog_changes.extend(planned.changes);
                        skipped.extend(planned.skipped);
                    }
                    MigrationStep::SplitSlot(_) => {
                        let (actions, changes, app_skipped) = app_step_plan(
                            &schemas,
                            catalog,
                            &entry.path,
                            &after,
                            &block_ids,
                            &catalog_values,
                            step,
                        )?;
                        catalog_actions.extend(actions);
                        catalog_changes.extend(changes);
                        skipped.extend(app_skipped);
                        after = apply_note_step(
                            &schemas,
                            &entry.path,
                            &after,
                            &block_ids,
                            &catalog_metadata,
                            step,
                        )?;
                    }
                    _ => {
                        let (actions, changes, app_skipped) = app_step_plan(
                            &schemas,
                            catalog,
                            &entry.path,
                            &after,
                            &block_ids,
                            &catalog_values,
                            step,
                        )?;
                        catalog_actions.extend(actions);
                        catalog_changes.extend(changes);
                        skipped.extend(app_skipped);
                        after = apply_note_step(
                            &schemas,
                            &entry.path,
                            &after,
                            &block_ids,
                            &catalog_metadata,
                            step,
                        )?;
                    }
                }
            }
            Ok(())
        })();
        if let Err(error) = plan_result {
            match error {
                Error::UnsafePatch(message) => {
                    catalog_actions.truncate(note_action_start);
                    catalog_changes.truncate(note_change_start);
                    let reason = if message.to_ascii_lowercase().contains("line ending") {
                        "unpreservable_line_endings"
                    } else {
                        "unsafe_patch"
                    };
                    skipped.push(MigrationSkip {
                        path: entry.path.clone(),
                        reason: reason.into(),
                    });
                    continue;
                }
                error => return Err(error),
            }
        }
        let has_planned_work = after != source
            || catalog_actions.len() > note_action_start
            || catalog_changes.len() > note_change_start;
        if has_planned_work
            && config_dependencies
                .iter()
                .any(|dependency| !changed.contains_key(dependency))
        {
            catalog_actions.truncate(note_action_start);
            catalog_changes.truncate(note_change_start);
            skipped.push(MigrationSkip {
                path: entry.path.clone(),
                reason: "migration_dependency_not_applied".into(),
            });
            continue;
        }
        if after != source {
            if !crate::note::can_lock_file_in_root(&vault.root().join(&entry.path), vault.root())
                .map_err(|source| io_error(&vault.root().join(&entry.path), source))?
            {
                catalog_actions.truncate(note_action_start);
                catalog_changes.truncate(note_change_start);
                skipped.push(MigrationSkip {
                    path: entry.path.clone(),
                    reason: "external_lock".into(),
                });
                continue;
            }
            if crate::drafts::note_has_unsaved_draft(vault.root(), data_dir, &entry.path)? {
                catalog_actions.truncate(note_action_start);
                catalog_changes.truncate(note_change_start);
                skipped.push(MigrationSkip {
                    path: entry.path.clone(),
                    reason: "dirty_open_note".into(),
                });
                continue;
            }
            note_sources.insert(
                entry.path.clone(),
                (source.to_string(), after, file.revision, meta.size),
            );
        }
    }
    let changed_note_paths = note_sources.keys().cloned().collect::<BTreeSet<_>>();
    for (path, (before, after, revision, _size)) in note_sources {
        changed.insert(path, (before.into_bytes(), after.into_bytes(), revision));
    }
    for action in &mut catalog_actions {
        action.dependencies.clone_from(&config_dependencies);
        action.requires_file |= changed_note_paths.contains(&action.path);
    }
    let mut files = Vec::new();
    let mut changes = Vec::new();
    for (path, (before_bytes, after_bytes, before_revision)) in changed {
        if !crate::note::can_lock_file_in_root(&vault.root().join(&path), vault.root())
            .map_err(|source| io_error(&vault.root().join(&path), source))?
        {
            skipped.push(MigrationSkip {
                path,
                reason: "external_lock".into(),
            });
            continue;
        }
        let before =
            String::from_utf8(before_bytes).map_err(|_| Error::InvalidEncoding(path.clone()))?;
        let after =
            String::from_utf8(after_bytes).map_err(|_| Error::InvalidEncoding(path.clone()))?;
        let patch = diff_patch(&before, &after);
        if patch.is_empty() {
            continue;
        }
        let after_hash = blake3::hash(after.as_bytes()).to_hex().to_string();
        files.push(MigrationFile {
            path: path.clone(),
            before_hash: before_revision.hash.clone(),
            after_hash: after_hash.clone(),
            patches: patch,
        });
        let dependencies = if path.starts_with(".notes-app/") {
            Vec::new()
        } else {
            config_dependencies.clone()
        };
        changes.push(JournalFile {
            path,
            before_hash: before_revision.hash,
            before_size: before_revision.size,
            before,
            after_hash,
            after,
            dependencies,
        });
    }
    skipped.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.reason.cmp(&right.reason))
    });
    files.sort_by(|left, right| left.path.cmp(&right.path));
    changes.sort_by(|left, right| {
        left.path
            .starts_with(".notes-app/")
            .cmp(&right.path.starts_with(".notes-app/"))
            .reverse()
            .then_with(|| left.path.cmp(&right.path))
    });
    Ok(MigrationJournal {
        version: JOURNAL_VERSION,
        report: MigrationReport {
            id: spec.id.clone(),
            description: spec.description.clone(),
            spec_hash: spec_hash.to_string(),
            status: "planned".into(),
            files,
            catalog_changes,
            skipped,
            applied: Vec::new(),
        },
        changes,
        catalog_actions,
    })
}

fn already_applied(id: &str, spec_hash: &str) -> MigrationReport {
    MigrationReport {
        id: id.to_string(),
        description: None,
        spec_hash: spec_hash.to_string(),
        status: "already_applied".into(),
        files: Vec::new(),
        catalog_changes: Vec::new(),
        skipped: Vec::new(),
        applied: Vec::new(),
    }
}

fn ensure_real_directory(path: &Path, create: bool) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            Err(invalid(format!("{} must be a real folder", path.display())))
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && create => {
            match fs::create_dir(path) {
                Ok(()) => ensure_real_directory(path, false),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    ensure_real_directory(path, false)
                }
                Err(source) => Err(io_error(path, source)),
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(io_error(path, error)),
        Err(source) => Err(io_error(path, source)),
    }
}

fn ensure_lock_file(path: &Path) -> Result<()> {
    loop {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
                return Err(invalid(format!(
                    "{} must be a regular migration lock file",
                    path.display()
                )));
            }
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match OpenOptions::new().write(true).create_new(true).open(path) {
                    Ok(file) => {
                        file.sync_all().map_err(|source| io_error(path, source))?;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(source) => return Err(io_error(path, source)),
                }
            }
            Err(source) => return Err(io_error(path, source)),
        }
    }
}

fn acquire_migration_lock(path: &Path) -> Result<crate::lock::LockedFile> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("migration lock path has no parent"))?;
    ensure_real_directory(parent, true)?;
    loop {
        ensure_lock_file(path)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|source| io_error(path, source))?;
        let locked = crate::lock::lock(file).map_err(|source| io_error(path, source))?;
        let metadata = fs::symlink_metadata(path).map_err(|source| io_error(path, source))?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(invalid(format!(
                "{} must be a regular migration lock file",
                path.display()
            )));
        }
        let current = fs::File::open(path).map_err(|source| io_error(path, source))?;
        if crate::lock::same_file(&current, locked.file())
            .map_err(|source| io_error(path, source))?
        {
            return Ok(locked);
        }
    }
}

/// Lists `.notes-app/migrations/*.json` by ID, reading only. A file whose name is not a
/// valid ID is left out, as `notes migrate` could not name it.
pub fn list(vault: &Vault) -> Result<Vec<MigrationSummary>> {
    let directory = vault.root().join(".notes-app/migrations");
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(io_error(&directory, source)),
    };
    let mut ids = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| io_error(&directory, source))?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".json")) else {
            continue;
        };
        if valid_id(id) {
            ids.push(id.to_string());
        }
    }
    ids.sort();
    let catalog = Catalog::open_read_only(vault.root())?;
    Ok(ids
        .into_iter()
        .map(|id| match read_spec(vault, &id) {
            Ok((spec, spec_hash)) => {
                let recorded = catalog.migration_application(&id).map(|(hash, _)| hash);
                MigrationSummary {
                    applied: recorded.as_deref() == Some(spec_hash.as_str()),
                    problem: recorded.filter(|hash| *hash != spec_hash).map(|_| {
                        format!("migration '{id}' was already recorded with a different spec")
                    }),
                    description: spec.description,
                    id,
                }
            }
            Err(error) => MigrationSummary {
                id,
                description: None,
                applied: false,
                problem: Some(error.to_string()),
            },
        })
        .collect())
}

/// Plans a migration without creating a catalog writer, database, or journal.
pub fn plan(vault: &Vault, migration_id: &str, data_path: &Path) -> Result<MigrationReport> {
    let data_dir = data_dir(vault, data_path)?;
    let (spec, spec_hash) = read_spec(vault, migration_id)?;
    let catalog = Catalog::open_read_only(vault.root())?;
    if let Some((applied_hash, _)) = catalog.migration_application(migration_id) {
        if applied_hash != spec_hash {
            return Err(Error::Catalog(format!(
                "migration '{migration_id}' was already recorded with a different spec"
            )));
        }
        return Ok(already_applied(migration_id, &spec_hash));
    }
    Ok(build_journal(vault, &data_dir, &catalog, &spec, &spec_hash)?.report)
}

fn ensure_journal(path: &Path, initial: Option<&MigrationJournal>) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| invalid("journal path has no parent"))?;
    let store = dir
        .parent()
        .ok_or_else(|| invalid("migration journal directory has no store parent"))?;
    ensure_real_directory(store, false)?;
    ensure_real_directory(dir, true)?;
    if let Some(journal) = initial {
        let bytes = serde_json::to_vec(journal).map_err(|error| {
            Error::Catalog(format!("could not encode migration journal: {error}"))
        })?;
        if bytes.len() as u64 > MAX_MIGRATION_JOURNAL_BYTES {
            return Err(Error::Catalog("migration journal exceeds 512 MiB".into()));
        }
        let temporary = dir.join(format!(
            ".{}.{}.tmp",
            path.file_name().unwrap_or_default().to_string_lossy(),
            uuid::Uuid::new_v4()
        ));
        let result = (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            match fs::hard_link(&temporary, path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
                Err(error) => Err(error),
            }
        })();
        let _ = fs::remove_file(&temporary);
        result.map_err(|source| io_error(path, source))?;
    }
    let metadata = fs::symlink_metadata(path).map_err(|source| io_error(path, source))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(invalid(format!(
            "{} must be a regular journal file",
            path.display()
        )));
    }
    Ok(())
}

fn read_journal(path: &Path) -> Result<MigrationJournal> {
    let metadata = fs::symlink_metadata(path).map_err(|source| io_error(path, source))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(invalid(format!(
            "{} must be a regular journal file",
            path.display()
        )));
    }
    let input = File::open(path).map_err(|source| io_error(path, source))?;
    let size = input
        .metadata()
        .map_err(|source| io_error(path, source))?
        .len();
    if size > MAX_MIGRATION_JOURNAL_BYTES {
        return Err(Error::Catalog("migration journal exceeds 512 MiB".into()));
    }
    let mut bytes = Vec::new();
    input
        .take(size.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| io_error(path, source))?;
    if bytes.len() as u64 != size {
        return Err(Error::Catalog(
            "migration journal changed while it was read".into(),
        ));
    }
    let journal: MigrationJournal = serde_json::from_slice(&bytes)
        .map_err(|error| Error::Catalog(format!("invalid migration journal: {error}")))?;
    if journal.version != JOURNAL_VERSION {
        return Err(Error::Catalog(
            "unsupported migration journal version".into(),
        ));
    }
    Ok(journal)
}

fn writable_store(vault: &Vault, data_dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(data_dir).map_err(|source| io_error(data_dir, source))?;
    ensure_real_directory(data_dir, false)?;
    let identity = crate::identity::read_or_mint(vault.root())?;
    let identity = crate::identity::resolve(data_dir, vault.root(), identity, None)?;
    let store = crate::identity::store_dir(data_dir, &identity.key);
    let vaults = store
        .parent()
        .ok_or_else(|| invalid("device-local store has no parent"))?;
    ensure_real_directory(vaults, true)?;
    ensure_real_directory(&store, true)?;
    Ok(store)
}

fn writable_catalog(vault: &Vault, store: &Path) -> Result<Catalog> {
    let catalog = Catalog::open(vault.root(), &store.join("device.json"))?;
    Ok(catalog)
}

fn migration_action_entity(catalog: &Catalog, action: &JournalCatalogAction) -> Result<String> {
    match &action.target {
        PropertyTarget::File => {
            let canonical = catalog.ensure_note_identity(&action.path)?;
            if let Some(entity) = &action.entity {
                if catalog.resolve_identity(entity)? != canonical {
                    return Err(Error::Catalog(
                        "migration journal note identity changed after planning".into(),
                    ));
                }
                Ok(entity.clone())
            } else {
                Ok(canonical)
            }
        }
        PropertyTarget::Block(id) => {
            if let Some(fingerprint) = &action.fingerprint {
                if fingerprint.path != action.path {
                    return Err(Error::Catalog(
                        "migration journal block identity belongs to another path".into(),
                    ));
                }
                let minted = catalog.mint_identity(fingerprint)?;
                if let Some(entity) = &action.entity {
                    if catalog.resolve_identity(entity)? != minted {
                        return Err(Error::Catalog(
                            "migration journal block identity changed after planning".into(),
                        ));
                    }
                    return Ok(entity.clone());
                }
                catalog.resolve_identity(&minted)
            } else {
                action.entity.as_deref().map_or_else(
                    || catalog.resolve_identity(id),
                    |entity| Ok(entity.to_string()),
                )
            }
        }
    }
}

fn apply_catalog_action(catalog: &Catalog, action: &JournalCatalogAction) -> Result<()> {
    let entity = migration_action_entity(catalog, action)?;
    let current = catalog.app_property(&entity, &action.key);
    if current.conflicted {
        return Err(Error::Catalog(format!(
            "app property '{}' has conflicting heads",
            action.key
        )));
    }
    if let Some(value) = &action.value {
        if current.present && current.value.as_ref() == Some(value) {
            return Ok(());
        }
        if !same_heads(&current.heads, &action.expected_heads) {
            return Err(Error::Catalog(format!(
                "app property '{}' changed after migration planning",
                action.key
            )));
        }
        catalog.set_app_property(&entity, &action.key, value.clone(), &action.expected_heads)?;
    } else {
        if !current.present {
            return Ok(());
        }
        if !same_heads(&current.heads, &action.expected_heads) {
            return Err(Error::Catalog(format!(
                "app property '{}' changed after migration planning",
                action.key
            )));
        }
        catalog.retire_app_property(&entity, &action.key, &action.expected_heads)?;
    }
    Ok(())
}

fn same_heads(left: &[String], right: &[String]) -> bool {
    let mut left = left.to_vec();
    let mut right = right.to_vec();
    left.sort();
    right.sort();
    left == right
}

fn run_catalog_phase(
    catalog: &Catalog,
    journal: &MigrationJournal,
    phase: CatalogPhase,
    applied_paths: &BTreeSet<String>,
    blocked_paths: &mut BTreeSet<String>,
    skipped: &mut Vec<MigrationSkip>,
) -> Result<()> {
    for action in journal
        .catalog_actions
        .iter()
        .filter(|action| action.phase == phase)
    {
        let note_change_planned = journal
            .changes
            .iter()
            .any(|change| change.path == action.path && !change.path.starts_with(".notes-app/"));
        if (action.requires_file || note_change_planned) && !applied_paths.contains(&action.path) {
            skipped.push(MigrationSkip {
                path: action.path.clone(),
                reason: "catalog_source_not_written".into(),
            });
            blocked_paths.insert(action.path.clone());
            continue;
        }
        if action
            .dependencies
            .iter()
            .any(|dependency| !applied_paths.contains(dependency))
        {
            skipped.push(MigrationSkip {
                path: action.path.clone(),
                reason: "migration_dependency_not_applied".into(),
            });
            blocked_paths.insert(action.path.clone());
            continue;
        }
        if let Err(error) = apply_catalog_action(catalog, action) {
            if matches!(error, Error::Catalog(_)) {
                blocked_paths.insert(action.path.clone());
                skipped.push(MigrationSkip {
                    path: action.path.clone(),
                    reason: "catalog_conflict".into(),
                });
            } else {
                return Err(error);
            }
        }
    }
    Ok(())
}

fn run_journal(
    vault: &Vault,
    data_dir: &Path,
    catalog: &Catalog,
    journal: &MigrationJournal,
) -> Result<MigrationReport> {
    if let Some((hash, _)) = catalog.migration_application(&journal.report.id) {
        if hash != journal.report.spec_hash {
            return Err(Error::Catalog(format!(
                "migration '{}' was already recorded with a different spec",
                journal.report.id
            )));
        }
        return Ok(already_applied(&journal.report.id, &hash));
    }
    let mut report = journal.report.clone();
    let mut skipped = report.skipped.clone();
    let mut applied = Vec::new();
    let mut blocked_paths = BTreeSet::new();
    run_catalog_phase(
        catalog,
        journal,
        CatalogPhase::BeforeFiles,
        &BTreeSet::new(),
        &mut blocked_paths,
        &mut skipped,
    )?;
    for change in &journal.changes {
        if blocked_paths.contains(&change.path) {
            continue;
        }
        if !change
            .dependencies
            .iter()
            .all(|dependency| applied.contains(dependency))
        {
            skipped.push(MigrationSkip {
                path: change.path.clone(),
                reason: "migration_dependency_not_applied".into(),
            });
            continue;
        }
        let path = vault.root().join(&change.path);
        let max_size = change.before_size.max(change.after.len() as u64);
        let current =
            match crate::note::read_file_bounded_in_root(&path, Some(vault.root()), Some(max_size))
            {
                Ok(file) => file,
                Err(error) => {
                    skipped.push(MigrationSkip {
                        path: change.path.clone(),
                        reason: format!("unavailable: {error}"),
                    });
                    continue;
                }
            };
        if current.revision.hash == change.after_hash {
            if !change.path.starts_with(".notes-app/") {
                crate::metadata::preserve_app_edit_identities(
                    catalog,
                    &change.path,
                    &change.before,
                    &change.after,
                )?;
                if catalog.note_identity_for_path(&change.path).is_some() {
                    catalog.update_note_identity_hash(&change.path, &change.after_hash)?;
                }
            }
            applied.push(change.path.clone());
            continue;
        }
        if current.revision.hash != change.before_hash {
            skipped.push(MigrationSkip {
                path: change.path.clone(),
                reason: "revision_conflict".into(),
            });
            continue;
        }
        if !change.path.starts_with(".notes-app/")
            && crate::drafts::note_has_unsaved_draft(vault.root(), data_dir, &change.path)?
        {
            skipped.push(MigrationSkip {
                path: change.path.clone(),
                reason: "dirty_open_note".into(),
            });
            continue;
        }
        match write_atomic_in_root_bounded(
            &path,
            vault.root(),
            change.after.as_bytes(),
            &change.before_hash,
            change.before_size,
        ) {
            Ok(None) => {
                if !change.path.starts_with(".notes-app/") {
                    crate::metadata::preserve_app_edit_identities(
                        catalog,
                        &change.path,
                        &change.before,
                        &change.after,
                    )?;
                    if catalog.note_identity_for_path(&change.path).is_some() {
                        catalog.update_note_identity_hash(&change.path, &change.after_hash)?;
                    }
                }
                applied.push(change.path.clone());
            }
            Ok(Some(disk)) if disk.hash == change.after_hash => {
                if !change.path.starts_with(".notes-app/") {
                    crate::metadata::preserve_app_edit_identities(
                        catalog,
                        &change.path,
                        &change.before,
                        &change.after,
                    )?;
                    if catalog.note_identity_for_path(&change.path).is_some() {
                        catalog.update_note_identity_hash(&change.path, &change.after_hash)?;
                    }
                }
                applied.push(change.path.clone());
            }
            Ok(Some(_)) => skipped.push(MigrationSkip {
                path: change.path.clone(),
                reason: "revision_conflict".into(),
            }),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                skipped.push(MigrationSkip {
                    path: change.path.clone(),
                    reason: format!("unavailable: {error}"),
                })
            }
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                skipped.push(MigrationSkip {
                    path: change.path.clone(),
                    reason: "revision_conflict".into(),
                })
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::PermissionDenied
                    && crate::note::is_read_only(&path) =>
            {
                skipped.push(MigrationSkip {
                    path: change.path.clone(),
                    reason: "read_only_file".into(),
                })
            }
            Err(source) => return Err(io_error(&path, source)),
        }
    }
    let applied_paths = applied.iter().cloned().collect::<BTreeSet<_>>();
    run_catalog_phase(
        catalog,
        journal,
        CatalogPhase::AfterNotes,
        &applied_paths,
        &mut blocked_paths,
        &mut skipped,
    )?;
    run_catalog_phase(
        catalog,
        journal,
        CatalogPhase::AfterFiles,
        &applied_paths,
        &mut blocked_paths,
        &mut skipped,
    )?;
    applied.sort();
    skipped.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.reason.cmp(&right.reason))
    });
    skipped.dedup_by(|left, right| left.path == right.path && left.reason == right.reason);
    report.status = if skipped.is_empty() {
        "applied"
    } else {
        "partial"
    }
    .into();
    report.applied = applied.clone();
    report.skipped = skipped.clone();
    let recorded = catalog.record_migration_application(
        &report.id,
        &report.spec_hash,
        serde_json::json!({"applied": applied, "skipped": skipped}),
    )?;
    if !recorded {
        return Ok(already_applied(&report.id, &report.spec_hash));
    }
    Ok(report)
}

/// Applies a migration per file and resumes an interrupted run from its local journal.
pub fn apply(vault: &Vault, migration_id: &str, data_path: &Path) -> Result<MigrationReport> {
    let data_dir = data_dir(vault, data_path)?;
    let (spec, spec_hash) = read_spec(vault, migration_id)?;
    let read_catalog = Catalog::open_read_only(vault.root())?;
    if let Some((applied_hash, _)) = read_catalog.migration_application(migration_id) {
        if applied_hash != spec_hash {
            return Err(Error::Catalog(format!(
                "migration '{migration_id}' was already recorded with a different spec"
            )));
        }
        return Ok(already_applied(migration_id, &spec_hash));
    }
    let store = writable_store(vault, &data_dir)?;
    let journal_dir = store.join("migration-journals");
    ensure_real_directory(&journal_dir, true)?;
    let lock_path = journal_dir.join(format!("{migration_id}.lock"));
    let _migration_lock = acquire_migration_lock(&lock_path)?;
    let read_catalog = Catalog::open_read_only(vault.root())?;
    if let Some((applied_hash, _)) = read_catalog.migration_application(migration_id) {
        if applied_hash != spec_hash {
            return Err(Error::Catalog(format!(
                "migration '{migration_id}' was already recorded with a different spec"
            )));
        }
        return Ok(already_applied(migration_id, &spec_hash));
    }
    let journal_path = store
        .join("migration-journals")
        .join(format!("{migration_id}.json"));
    let existing_journal = match fs::symlink_metadata(&journal_path) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(source) => return Err(io_error(&journal_path, source)),
    };
    let initial = if existing_journal {
        None
    } else {
        Some(build_journal(
            vault,
            &data_dir,
            &read_catalog,
            &spec,
            &spec_hash,
        )?)
    };
    ensure_journal(&journal_path, initial.as_ref())?;
    let current = match read_journal(&journal_path) {
        Ok(journal) => journal,
        Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            let catalog = Catalog::open_read_only(vault.root())?;
            if let Some((applied_hash, _)) = catalog.migration_application(migration_id)
                && applied_hash == spec_hash
            {
                return Ok(already_applied(migration_id, &spec_hash));
            }
            return Err(Error::Io {
                path: journal_path,
                source,
            });
        }
        Err(error) => return Err(error),
    };
    if current.report.id != migration_id || current.report.spec_hash != spec_hash {
        return Err(Error::Catalog(format!(
            "an interrupted migration journal for '{migration_id}' uses a different spec"
        )));
    }
    let catalog = writable_catalog(vault, &store)?;
    let report = run_journal(vault, &data_dir, &catalog, &current)?;
    let _ = fs::remove_file(journal_path);
    Ok(report)
}
