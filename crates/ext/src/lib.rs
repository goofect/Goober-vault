use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use notes_core::keymap::KeymapFile;
use serde_json::{Map, Value, json};

mod entrypoints;
mod host;
mod runtime;
pub use entrypoints::{
    CommandRegistration, CommandResult, EntrypointResult, ExportedFile, ExporterResult,
    ImportedNote, ImporterResult, NotePatchHost, NotePatchOutcome, NotePatchRequest, PlannedImport,
    apply_command_patches, apply_importer_plan, command_registration, plan_importer,
    read_importer_payload, validate_entrypoint_payload, validate_entrypoint_result, write_exports,
};
pub use host::{
    HostQuerySpec, HostRequestContext, HostRequestHandler, HostTraverseSpec, SessionHost,
};
pub use runtime::ExtensionRuntime;

const MANIFEST_KEYS: &[&str] = &[
    "manifest_version",
    "id",
    "name",
    "version",
    "module",
    "capabilities",
    "entrypoints",
    "limits",
];
const ENTRYPOINT_KEYS: &[&str] = &[
    "name", "kind", "title", "export", "category", "when", "accepts", "produces",
];
const LIMIT_KEYS: &[&str] = &["memory_mib", "fuel", "timeout_ms"];
const MAX_MANIFEST_BYTES: u64 = 1_048_576;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionDiagnostic {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionManifest {
    pub manifest_version: u8,
    pub id: String,
    pub name: String,
    pub version: String,
    pub module: String,
    pub capabilities: Vec<Capability>,
    pub entrypoints: Vec<Entrypoint>,
    pub limits: Option<Limits>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Capability {
    ReadNotes,
    ReadIndex,
    ProposePatches,
    RegisterCommand,
    RegisterImporter,
    RegisterExporter,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadNotes => "read_notes",
            Self::ReadIndex => "read_index",
            Self::ProposePatches => "propose_patches",
            Self::RegisterCommand => "register_command",
            Self::RegisterImporter => "register_importer",
            Self::RegisterExporter => "register_exporter",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntrypointKind {
    Command,
    Importer,
    Exporter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entrypoint {
    pub name: String,
    pub kind: EntrypointKind,
    pub title: String,
    pub export: String,
    pub category: Option<String>,
    pub when: Option<String>,
    pub accepts: Option<Vec<String>>,
    pub produces: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    pub memory_mib: Option<u32>,
    pub fuel: Option<u32>,
    pub timeout_ms: Option<u32>,
}

struct RawManifest {
    id: String,
    name: String,
    version: String,
    module: String,
    capabilities: Vec<String>,
    entrypoints: Vec<RawEntrypoint>,
    limits: Option<Limits>,
}

struct RawEntrypoint {
    name: String,
    kind: String,
    title: String,
    export: String,
    category: Option<String>,
    when: Option<String>,
    accepts: Option<Vec<String>>,
    produces: Option<String>,
}

/// Reads and validates one extension folder. No module code is loaded here.
pub fn load_manifest(extension_dir: &Path) -> Result<ExtensionManifest, ExtensionDiagnostic> {
    let manifest_path = extension_dir.join("manifest.json");
    let metadata = fs::symlink_metadata(&manifest_path)
        .map_err(|error| manifest_invalid(format!("Could not read manifest.json: {error}")))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(manifest_invalid(
            "manifest.json must be a regular file.".into(),
        ));
    }
    if metadata.len() > MAX_MANIFEST_BYTES {
        return Err(manifest_invalid(format!(
            "manifest.json exceeds the {MAX_MANIFEST_BYTES}-byte size limit."
        )));
    }
    let mut bytes = Vec::new();
    fs::File::open(&manifest_path)
        .map_err(|error| manifest_invalid(format!("Could not read manifest.json: {error}")))?
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| manifest_invalid(format!("Could not read manifest.json: {error}")))?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(manifest_invalid(format!(
            "manifest.json exceeds the {MAX_MANIFEST_BYTES}-byte size limit."
        )));
    }
    let json_bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let value: Value = serde_json::from_slice(json_bytes)
        .map_err(|error| manifest_invalid(format!("Manifest JSON is invalid: {error}")))?;
    let object = value
        .as_object()
        .ok_or_else(|| manifest_invalid("The manifest must be a JSON object.".into()))?;

    if object.get("manifest_version").and_then(Value::as_u64) != Some(1) {
        return Err(diagnostic(
            "extension.manifest_version",
            "manifest_version must be the integer 1.",
        ));
    }

    let raw = parse_manifest_object(object)?;
    let folder_name = extension_dir
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| manifest_invalid("The extension folder name is invalid.".into()))?;
    if raw.id != folder_name {
        return Err(diagnostic(
            "extension.id_mismatch",
            "The manifest id must match the extension folder name.",
        ));
    }
    validate_module_path(extension_dir, &raw.module)?;

    let capabilities = raw
        .capabilities
        .into_iter()
        .map(|name| parse_capability(&name))
        .collect::<Result<Vec<_>, _>>()?;
    let entrypoints = raw
        .entrypoints
        .into_iter()
        .map(parse_entrypoint_kind)
        .collect::<Result<Vec<_>, _>>()?;

    for entrypoint in &entrypoints {
        let required = match entrypoint.kind {
            EntrypointKind::Command => Capability::RegisterCommand,
            EntrypointKind::Importer => Capability::RegisterImporter,
            EntrypointKind::Exporter => Capability::RegisterExporter,
        };
        if !capabilities.contains(&required) {
            return Err(diagnostic(
                "extension.kind_without_capability",
                format!(
                    "Entrypoint '{}' requires the '{}' capability.",
                    entrypoint.name,
                    required.as_str()
                ),
            ));
        }
    }

    Ok(ExtensionManifest {
        manifest_version: 1,
        id: raw.id,
        name: raw.name,
        version: raw.version,
        module: raw.module,
        capabilities,
        entrypoints,
        limits: raw.limits,
    })
}

fn parse_manifest_object(object: &Map<String, Value>) -> Result<RawManifest, ExtensionDiagnostic> {
    reject_unknown_keys(object, MANIFEST_KEYS, "manifest")?;

    let id = required_string(object, "id")?;
    if !matches_pattern(&id, Pattern::ExtensionId) {
        return Err(manifest_invalid(
            "id does not match the extension ID pattern.".into(),
        ));
    }
    let name = required_string(object, "name")?;
    if !length_is_valid(&name, 1, 80) {
        return Err(manifest_invalid(
            "name must contain 1 to 80 characters.".into(),
        ));
    }
    let version = required_string(object, "version")?;
    let module = required_string(object, "module")?;

    let mut capabilities = Vec::new();
    let mut seen_capabilities = HashSet::new();
    for capability in required_array(object, "capabilities")? {
        let capability = capability
            .as_str()
            .ok_or_else(|| manifest_invalid("capabilities entries must be strings.".into()))?;
        if !seen_capabilities.insert(capability) {
            return Err(manifest_invalid(
                "capabilities entries must be unique.".into(),
            ));
        }
        capabilities.push(capability.to_owned());
    }

    let mut entrypoints = Vec::new();
    let mut seen_names = HashSet::new();
    for value in required_array(object, "entrypoints")? {
        let entrypoint = value
            .as_object()
            .ok_or_else(|| manifest_invalid("Each entrypoint must be an object.".into()))?;
        reject_unknown_keys(entrypoint, ENTRYPOINT_KEYS, "entrypoint")?;

        let name = required_string(entrypoint, "name")?;
        if !matches_pattern(&name, Pattern::EntrypointName) {
            return Err(manifest_invalid(
                "An entrypoint name does not match the required pattern.".into(),
            ));
        }
        if !seen_names.insert(name.clone()) {
            return Err(manifest_invalid(
                "Entrypoint names must be unique within an extension.".into(),
            ));
        }
        let kind = required_string(entrypoint, "kind")?;
        let title = required_string(entrypoint, "title")?;
        if !length_is_valid(&title, 1, 80) {
            return Err(manifest_invalid(
                "An entrypoint title must contain 1 to 80 characters.".into(),
            ));
        }
        let export = optional_string(entrypoint, "export")?.unwrap_or_else(|| name.clone());
        let category = optional_string(entrypoint, "category")?;
        let when = optional_string(entrypoint, "when")?;
        let accepts = optional_extensions(entrypoint, "accepts")?;
        let produces = optional_extension(entrypoint, "produces")?;

        match kind.as_str() {
            "command" if accepts.is_some() || produces.is_some() => {
                return Err(manifest_invalid(
                    "accepts and produces are only valid for importers and exporters.".into(),
                ));
            }
            "command" if when.as_deref().is_some_and(|when| !valid_when_clause(when)) => {
                return Err(manifest_invalid(
                    "when must be a valid host when clause.".into(),
                ));
            }
            "importer"
                if category.is_some()
                    || when.is_some()
                    || produces.is_some()
                    || accepts.is_none() =>
            {
                return Err(manifest_invalid(
                    "An importer needs accepts and cannot use command or exporter fields.".into(),
                ));
            }
            "exporter"
                if category.is_some()
                    || when.is_some()
                    || accepts.is_some()
                    || produces.is_none() =>
            {
                return Err(manifest_invalid(
                    "An exporter needs produces and cannot use command or importer fields.".into(),
                ));
            }
            _ => {}
        }

        entrypoints.push(RawEntrypoint {
            name,
            kind,
            title,
            export,
            category,
            when,
            accepts,
            produces,
        });
    }

    let limits = object.get("limits").map(parse_limits).transpose()?;

    Ok(RawManifest {
        id,
        name,
        version,
        module,
        capabilities,
        entrypoints,
        limits,
    })
}

fn parse_limits(value: &Value) -> Result<Limits, ExtensionDiagnostic> {
    let object = value
        .as_object()
        .ok_or_else(|| manifest_invalid("limits must be an object.".into()))?;
    reject_unknown_keys(object, LIMIT_KEYS, "limits")?;
    Ok(Limits {
        memory_mib: optional_limit(object, "memory_mib", 32)?,
        fuel: optional_limit(object, "fuel", 5_000_000)?,
        timeout_ms: optional_limit(object, "timeout_ms", 250)?,
    })
}

fn optional_limit(
    object: &Map<String, Value>,
    key: &str,
    maximum: u32,
) -> Result<Option<u32>, ExtensionDiagnostic> {
    let Some(value) = object.get(key) else {
        return Ok(None);
    };
    let value = value
        .as_u64()
        .filter(|value| (1..=u64::from(maximum)).contains(value))
        .ok_or_else(|| manifest_invalid(format!("limits.{key} is outside its allowed range.")))?;
    Ok(Some(value as u32))
}

fn parse_capability(name: &str) -> Result<Capability, ExtensionDiagnostic> {
    match name {
        "read_notes" => Ok(Capability::ReadNotes),
        "read_index" => Ok(Capability::ReadIndex),
        "propose_patches" => Ok(Capability::ProposePatches),
        "register_command" => Ok(Capability::RegisterCommand),
        "register_importer" => Ok(Capability::RegisterImporter),
        "register_exporter" => Ok(Capability::RegisterExporter),
        _ => Err(diagnostic(
            "extension.unknown_capability",
            format!("Unknown extension capability '{name}'."),
        )),
    }
}

fn parse_entrypoint_kind(entrypoint: RawEntrypoint) -> Result<Entrypoint, ExtensionDiagnostic> {
    let kind = match entrypoint.kind.as_str() {
        "command" => EntrypointKind::Command,
        "importer" => EntrypointKind::Importer,
        "exporter" => EntrypointKind::Exporter,
        _ => {
            return Err(diagnostic(
                "extension.unsupported_kind",
                format!(
                    "Entrypoint '{}' has unsupported kind '{}'.",
                    entrypoint.name, entrypoint.kind
                ),
            ));
        }
    };
    Ok(Entrypoint {
        name: entrypoint.name,
        kind,
        title: entrypoint.title,
        export: entrypoint.export,
        category: entrypoint.category,
        when: entrypoint.when,
        accepts: entrypoint.accepts,
        produces: entrypoint.produces,
    })
}

fn validate_module_path(extension_dir: &Path, module: &str) -> Result<(), ExtensionDiagnostic> {
    let components = module_components(module).ok_or_else(bad_module_path)?;
    let extensions_dir = extension_dir.parent().ok_or_else(bad_module_path)?;
    let extensions_metadata =
        fs::symlink_metadata(extensions_dir).map_err(|_| bad_module_path())?;
    if extensions_metadata.file_type().is_symlink() || !extensions_metadata.is_dir() {
        return Err(bad_module_path());
    }
    if let Some(app_state_dir) = extensions_dir
        .parent()
        .filter(|path| path.file_name().and_then(|name| name.to_str()) == Some(".notes-app"))
    {
        let app_state_metadata =
            fs::symlink_metadata(app_state_dir).map_err(|_| bad_module_path())?;
        if app_state_metadata.file_type().is_symlink() || !app_state_metadata.is_dir() {
            return Err(bad_module_path());
        }
    }
    let root_metadata = fs::symlink_metadata(extension_dir).map_err(|_| bad_module_path())?;
    if root_metadata.file_type().is_symlink() || !root_metadata.is_dir() {
        return Err(bad_module_path());
    }

    let mut path = PathBuf::from(extension_dir);
    for (index, component) in components.iter().enumerate() {
        path.push(component);
        let metadata = fs::symlink_metadata(&path).map_err(|_| bad_module_path())?;
        let last = index + 1 == components.len();
        if metadata.file_type().is_symlink()
            || if last {
                !metadata.is_file()
            } else {
                !metadata.is_dir()
            }
        {
            return Err(bad_module_path());
        }
    }
    Ok(())
}

fn module_components(module: &str) -> Option<Vec<&str>> {
    let bytes = module.as_bytes();
    let drive_prefixed = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if module.is_empty()
        || Path::new(module).is_absolute()
        || module.starts_with(['/', '\\'])
        || drive_prefixed
        || !module.ends_with(".wasm")
    {
        return None;
    }
    let parts = module.split(['/', '\\']).collect::<Vec<_>>();
    if parts.contains(&"..") {
        return None;
    }
    let components = parts
        .into_iter()
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>();
    (!components.is_empty()).then_some(components)
}

fn required_array<'a>(
    object: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a [Value], ExtensionDiagnostic> {
    object
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| manifest_invalid(format!("{key} must be an array.")))
}

fn required_string(object: &Map<String, Value>, key: &str) -> Result<String, ExtensionDiagnostic> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| manifest_invalid(format!("{key} is required and must be a string.")))
}

fn optional_string(
    object: &Map<String, Value>,
    key: &str,
) -> Result<Option<String>, ExtensionDiagnostic> {
    object
        .get(key)
        .map(|value| {
            value
                .as_str()
                .map(ToOwned::to_owned)
                .ok_or_else(|| manifest_invalid(format!("{key} must be a string.")))
        })
        .transpose()
}

fn optional_extensions(
    object: &Map<String, Value>,
    key: &str,
) -> Result<Option<Vec<String>>, ExtensionDiagnostic> {
    let Some(value) = object.get(key) else {
        return Ok(None);
    };
    let values = value
        .as_array()
        .ok_or_else(|| manifest_invalid(format!("{key} must be an array of strings.")))?;
    if values.is_empty() {
        return Err(manifest_invalid(format!(
            "{key} must contain at least one extension."
        )));
    }
    values
        .iter()
        .map(|value| {
            let extension = value
                .as_str()
                .ok_or_else(|| manifest_invalid(format!("{key} entries must be strings.")))?;
            if !is_file_extension(extension) {
                return Err(manifest_invalid(format!(
                    "{key} entries must be lowercase extensions without a dot."
                )));
            }
            Ok(extension.to_owned())
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn optional_extension(
    object: &Map<String, Value>,
    key: &str,
) -> Result<Option<String>, ExtensionDiagnostic> {
    let Some(value) = object.get(key) else {
        return Ok(None);
    };
    let extension = value
        .as_str()
        .ok_or_else(|| manifest_invalid(format!("{key} must be a string.")))?;
    if !is_file_extension(extension) {
        return Err(manifest_invalid(format!(
            "{key} must be a lowercase extension without a dot."
        )));
    }
    Ok(Some(extension.to_owned()))
}

fn is_file_extension(extension: &str) -> bool {
    !extension.is_empty()
        && !extension.contains(['.', '/', '\\'])
        && extension.to_lowercase() == extension
}

fn valid_when_clause(source: &str) -> bool {
    let payload = json!([{
        "key": "Mod-x",
        "command": "extension.when-check",
        "when": source,
    }]);
    KeymapFile::parse(payload.to_string().as_bytes())
        .diagnostics
        .is_empty()
}

enum Pattern {
    ExtensionId,
    EntrypointName,
}

fn matches_pattern(value: &str, pattern: Pattern) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let allowed_first = first.is_ascii_lowercase();
    allowed_first
        && chars.count() <= 47
        && value.chars().skip(1).all(|character| match pattern {
            Pattern::ExtensionId => {
                character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
            }
            Pattern::EntrypointName => {
                character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
            }
        })
}

fn length_is_valid(value: &str, minimum: usize, maximum: usize) -> bool {
    let length = value.chars().count();
    (minimum..=maximum).contains(&length)
}

fn reject_unknown_keys(
    object: &Map<String, Value>,
    allowed: &[&str],
    context: &str,
) -> Result<(), ExtensionDiagnostic> {
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(manifest_invalid(format!("Unknown {context} key '{key}'.")));
    }
    Ok(())
}

fn diagnostic(code: &str, message: impl Into<String>) -> ExtensionDiagnostic {
    ExtensionDiagnostic {
        code: code.to_owned(),
        message: message.into(),
    }
}

fn manifest_invalid(message: String) -> ExtensionDiagnostic {
    diagnostic("extension.manifest_invalid", message)
}

fn bad_module_path() -> ExtensionDiagnostic {
    diagnostic(
        "extension.bad_module_path",
        "module must be an existing relative .wasm file without parent traversal or symlinks.",
    )
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    use serde::Deserialize;
    use serde_json::Value;
    use tempfile::tempdir;

    use super::{
        Capability, Entrypoint, EntrypointKind, ExtensionDiagnostic, ExtensionManifest,
        ExtensionRuntime, HostQuerySpec, HostRequestContext, HostRequestHandler, Limits,
        SessionHost, load_manifest,
    };
    use serde_json::json;

    #[derive(Deserialize)]
    struct Fixture {
        case: String,
        expect: String,
        note: String,
    }

    fn fixtures_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/extensions")
    }

    fn catalog() -> Vec<Fixture> {
        serde_json::from_slice(
            &fs::read(fixtures_dir().join("catalog.json")).expect("read extension catalog"),
        )
        .expect("parse extension catalog")
    }

    fn manifest_only_cases() -> BTreeSet<&'static str> {
        [
            "minimal",
            "all-kinds",
            "version-2",
            "missing-manifest-version",
            "not-an-object",
            "unknown-key",
            "bad-id-pattern",
            "duplicate-entrypoint-name",
            "limit-above-default",
            "id-differs-from-folder",
            "module-parent-path",
            "module-absolute",
            "module-not-wasm-name",
            "unknown-capability",
            "view-kind",
            "command-without-capability",
        ]
        .into()
    }

    fn runtime_cases() -> BTreeSet<&'static str> {
        [
            "wasi-import",
            "unknown-import",
            "missing-export",
            "memory-above-cap",
            "runaway-loop",
            "read-without-capability",
        ]
        .into()
    }

    fn required_catalog_cases() -> BTreeMap<&'static str, &'static str> {
        [
            ("minimal", "ok"),
            ("all-kinds", "ok"),
            ("version-2", "extension.manifest_version"),
            ("not-an-object", "extension.manifest_invalid"),
            ("unknown-key", "extension.manifest_invalid"),
            ("bad-id-pattern", "extension.manifest_invalid"),
            ("duplicate-entrypoint-name", "extension.manifest_invalid"),
            ("limit-above-default", "extension.manifest_invalid"),
            ("id-differs-from-folder", "extension.id_mismatch"),
            ("module-parent-path", "extension.bad_module_path"),
            ("module-absolute", "extension.bad_module_path"),
            ("module-not-wasm-name", "extension.bad_module_path"),
            ("unknown-capability", "extension.unknown_capability"),
            ("view-kind", "extension.unsupported_kind"),
            (
                "command-without-capability",
                "extension.kind_without_capability",
            ),
            ("wasi-import", "extension.bad_module"),
            ("unknown-import", "extension.bad_module"),
            ("missing-export", "extension.bad_module"),
            ("memory-above-cap", "extension.memory"),
            ("runaway-loop", "extension.fuel"),
            ("read-without-capability", "extension.capability_denied"),
        ]
        .into()
    }

    fn module_cases() -> [&'static str; 12] {
        [
            "minimal",
            "all-kinds",
            "unknown-capability",
            "view-kind",
            "command-without-capability",
            "example-ext",
            "wasi-import",
            "unknown-import",
            "missing-export",
            "memory-above-cap",
            "runaway-loop",
            "read-without-capability",
        ]
    }

    fn copy_case_to_temp(case: &str) -> (tempfile::TempDir, PathBuf) {
        let temp = tempdir().expect("create temporary extension root");
        let source_dir = fixtures_dir().join(case);
        let source = source_dir.join("manifest.json");
        let extension_dir = temp.path().join(case);
        fs::create_dir_all(&extension_dir).expect("create temporary extension folder");
        fs::copy(source, extension_dir.join("manifest.json")).expect("copy fixture manifest");

        let manifest: Value = serde_json::from_slice(
            &fs::read(extension_dir.join("manifest.json")).expect("read copied manifest"),
        )
        .unwrap_or(Value::Null);
        if module_cases().contains(&case) {
            let wat_path = extension_dir.join("module.wat");
            fs::copy(source_dir.join("module.wat"), &wat_path).expect("copy fixture module source");
            let wat_source = fs::read_to_string(wat_path).expect("read fixture module source");
            let wasm = wat::parse_str(&wat_source).expect("compile fixture module source");
            let module_path = manifest
                .get("module")
                .and_then(Value::as_str)
                .expect("module fixture has a module path");
            fs::write(extension_dir.join(module_path), wasm)
                .expect("write compiled fixture module");
        }
        (temp, extension_dir)
    }

    fn load_inline(
        extension_dir: &Path,
        manifest: &Value,
    ) -> Result<super::ExtensionManifest, ExtensionDiagnostic> {
        fs::write(
            extension_dir.join("manifest.json"),
            serde_json::to_vec(manifest).expect("serialize test manifest"),
        )
        .expect("write test manifest");
        load_manifest(extension_dir)
    }

    fn runtime_manifest(limits: Option<Limits>) -> ExtensionManifest {
        ExtensionManifest {
            manifest_version: 1,
            id: "item".into(),
            name: "Item".into(),
            version: "1".into(),
            module: "module.wasm".into(),
            capabilities: vec![Capability::RegisterCommand],
            entrypoints: vec![Entrypoint {
                name: "run_item".into(),
                kind: EntrypointKind::Command,
                title: "Run item".into(),
                export: "run_item".into(),
                category: None,
                when: None,
                accepts: None,
                produces: None,
            }],
            limits,
        }
    }

    fn runtime_manifest_with_capabilities(capabilities: &[Capability]) -> ExtensionManifest {
        let mut manifest = runtime_manifest(None);
        manifest.capabilities.extend_from_slice(capabilities);
        manifest
    }

    fn host_request_module(request: &Value) -> Vec<u8> {
        let request = serde_json::to_vec(request).expect("serialize host request");
        host_request_module_bytes(&request)
    }

    fn host_request_module_bytes(request: &[u8]) -> Vec<u8> {
        use std::fmt::Write as _;

        let mut data = String::with_capacity(request.len());
        for byte in request {
            if (0x20..=0x7e).contains(byte) && !matches!(*byte, b'"' | b'\\') {
                data.push(char::from(*byte));
            } else {
                write!(&mut data, "\\{byte:02x}").expect("write WAT data escape");
            }
        }
        let alloc_ptr = 64 + request.len() + 16;
        let memory_pages = (alloc_ptr + 2_048).div_ceil(65_536).max(1);
        let source = format!(
            r#"(module
                (import "notes_host" "request" (func $request (param i32 i32) (result i64)))
                (memory (export "memory") {memory_pages})
                (data (i32.const 64) "{data}")
                (func (export "alloc") (param i32) (result i32) (i32.const {alloc_ptr}))
                (func (export "run_item") (param i32 i32) (result i64)
                    (call $request (i32.const 64) (i32.const {}))))"#,
            request.len(),
        );
        wat::parse_str(source).expect("compile host request module")
    }

    #[derive(Default)]
    struct HostCallCounts {
        note_reads: AtomicUsize,
        queries: AtomicUsize,
        query_limits: Mutex<Vec<u32>>,
    }

    struct FixedHost {
        note_result: Result<Value, String>,
        query_result: Result<Value, String>,
        calls: Arc<HostCallCounts>,
    }

    impl HostRequestHandler for FixedHost {
        fn note_read(
            &self,
            _note: &str,
            _context: &HostRequestContext,
            response: &mut dyn Write,
        ) -> Result<(), String> {
            self.calls.note_reads.fetch_add(1, Ordering::SeqCst);
            write_host_result(&self.note_result, response)
        }

        fn query_run(
            &self,
            _spec: HostQuerySpec,
            limit: u32,
            _context: &HostRequestContext,
            response: &mut dyn Write,
        ) -> Result<(), String> {
            self.calls.queries.fetch_add(1, Ordering::SeqCst);
            self.calls.query_limits.lock().unwrap().push(limit);
            write_host_result(&self.query_result, response)
        }
    }

    fn write_host_result(
        result: &Result<Value, String>,
        response: &mut dyn Write,
    ) -> Result<(), String> {
        match result {
            Ok(value) => serde_json::to_writer(response, value).map_err(|error| error.to_string()),
            Err(error) => Err(error.clone()),
        }
    }

    fn fixed_host(
        note_result: Result<Value, String>,
        query_result: Result<Value, String>,
    ) -> (Arc<dyn HostRequestHandler>, Arc<HostCallCounts>) {
        let calls = Arc::new(HostCallCounts::default());
        let host = Arc::new(FixedHost {
            note_result,
            query_result,
            calls: Arc::clone(&calls),
        });
        (host, calls)
    }

    fn session_host(session: Arc<notes_core::VaultSession>) -> Arc<dyn HostRequestHandler> {
        Arc::new(SessionHost::new(session, "2026-12-13"))
    }

    fn runtime_for_host_request(request: &Value, capabilities: &[Capability]) -> ExtensionRuntime {
        ExtensionRuntime::new(
            &runtime_manifest_with_capabilities(capabilities),
            &host_request_module(request),
        )
        .expect("load host request module")
    }

    fn extension_host_response(
        runtime: &ExtensionRuntime,
        host: Arc<dyn HostRequestHandler>,
    ) -> Value {
        serde_json::from_slice(
            &runtime
                .invoke_with_host("run_item", b"{}", host)
                .expect("host request invocation"),
        )
        .expect("valid host response JSON")
    }

    /// A timed-out host worker is detached; it has exited once only the test holds its handler.
    fn wait_for_worker_exit<T: ?Sized>(host: &Arc<T>) {
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while Arc::strong_count(host) > 1 {
            assert!(
                std::time::Instant::now() < deadline,
                "the timed-out host worker is still running"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn runtime_cleanup_module(trap_body: &str) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(module
                (memory (export "memory") 1)
                (func (export "alloc") (param i32) (result i32) (i32.const 0))
                (func (export "run_item") (param $ptr i32) (param $len i32) (result i64)
                    (if (i32.eq (local.get $len) (i32.const 2))
                        (then
                            (if (i32.eq (memory.grow (i32.const 1)) (i32.const -1))
                                (then unreachable))
                            (if (i32.ne (memory.size) (i32.const 2))
                                (then unreachable))
                            (return (i64.const 0))))
                    {trap_body}
                    (i64.const 0)))"#
        ))
        .expect("compile store cleanup module")
    }

    #[test]
    fn fixture_catalog_covers_manifest_cases_and_reports_the_expected_code() {
        let catalog = catalog();
        let manifest_cases = manifest_only_cases();
        let runtime_cases = runtime_cases();
        let catalog_cases = catalog
            .iter()
            .map(|fixture| fixture.case.as_str())
            .collect::<BTreeSet<_>>();
        assert!(manifest_cases.is_subset(&catalog_cases));

        let fixture_dirs = fs::read_dir(fixtures_dir())
            .expect("read extension fixtures")
            .filter_map(Result::ok)
            .filter_map(|entry| {
                entry
                    .file_type()
                    .ok()
                    .filter(|kind| kind.is_dir())
                    .and_then(|_| entry.file_name().into_string().ok())
            })
            .collect::<BTreeSet<_>>();
        let catalog_case_names = catalog
            .iter()
            .map(|fixture| fixture.case.clone())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            fixture_dirs, catalog_case_names,
            "catalog and case folders differ"
        );

        for fixture in catalog {
            assert!(
                !fixture.note.trim().is_empty(),
                "{} has no note",
                fixture.case
            );
            assert!(
                !fixture.note.contains('\n'),
                "{} note is not one line",
                fixture.case
            );
            let (_temp, extension_dir) = copy_case_to_temp(&fixture.case);
            if runtime_cases.contains(fixture.case.as_str()) {
                assert!(
                    load_manifest(&extension_dir).is_ok(),
                    "{} has an invalid manifest",
                    fixture.case
                );
                continue;
            }
            match load_manifest(&extension_dir) {
                Ok(_) => assert_eq!(fixture.expect, "ok", "{}: {}", fixture.case, fixture.note),
                Err(diagnostic) => assert_eq!(
                    diagnostic.code, fixture.expect,
                    "{}: {} ({})",
                    fixture.case, fixture.note, diagnostic.message
                ),
            }
        }
    }

    #[test]
    fn fixture_catalog_includes_all_roadmap_cases() {
        let catalog = catalog()
            .into_iter()
            .map(|fixture| (fixture.case, fixture.expect))
            .collect::<BTreeMap<_, _>>();

        for (case, expect) in required_catalog_cases() {
            assert_eq!(
                catalog.get(case).map(String::as_str),
                Some(expect),
                "{case} is missing or has the wrong expectation"
            );
        }
    }

    #[test]
    fn runtime_catalog_cases_report_their_expected_diagnostics() {
        let catalog = catalog()
            .into_iter()
            .map(|fixture| (fixture.case, fixture.expect))
            .collect::<BTreeMap<_, _>>();

        for case in [
            "wasi-import",
            "unknown-import",
            "missing-export",
            "memory-above-cap",
        ] {
            let (_temp, extension_dir) = copy_case_to_temp(case);
            let manifest = load_manifest(&extension_dir).expect("runtime fixture manifest");
            let wasm = fs::read(extension_dir.join(&manifest.module)).expect("read fixture module");
            let diagnostic = match ExtensionRuntime::new(&manifest, &wasm) {
                Ok(_) => panic!("{case} unexpectedly loaded"),
                Err(diagnostic) => diagnostic,
            };
            assert_eq!(diagnostic.code, catalog[case], "{case}");
        }

        let (_temp, extension_dir) = copy_case_to_temp("runaway-loop");
        let manifest = load_manifest(&extension_dir).expect("runaway fixture manifest");
        let wasm = fs::read(extension_dir.join(&manifest.module)).expect("read fixture module");
        let runtime = ExtensionRuntime::new_with_test_fuel(&manifest, &wasm, 1_000)
            .expect("load runaway module");
        let diagnostic = runtime.invoke("run_item", b"{}").unwrap_err();
        assert_eq!(diagnostic.code, catalog["runaway-loop"]);

        let (_temp, extension_dir) = copy_case_to_temp("read-without-capability");
        let manifest = load_manifest(&extension_dir).expect("read fixture manifest");
        let wasm = fs::read(extension_dir.join(&manifest.module)).expect("read fixture module");
        let runtime = ExtensionRuntime::new(&manifest, &wasm).expect("load fixture module");
        let response: Value = serde_json::from_slice(
            &runtime
                .invoke("run_item", b"{}")
                .expect("denied request response"),
        )
        .expect("valid denied request JSON");
        assert_eq!(
            response["error"]["code"],
            catalog["read-without-capability"]
        );
        assert_eq!(
            runtime.take_diagnostics()[0].code,
            catalog["read-without-capability"]
        );
    }

    #[test]
    fn an_importer_call_has_no_read_capability() {
        let mut manifest = runtime_manifest_with_capabilities(&[Capability::ReadNotes]);
        manifest.entrypoints[0].kind = EntrypointKind::Importer;
        let runtime = ExtensionRuntime::new(
            &manifest,
            &host_request_module(&json!({"op":"note.read","note":"Alpha.md"})),
        )
        .expect("load host request module");
        let response: Value =
            serde_json::from_slice(&runtime.invoke("run_item", b"{}").expect("call returns"))
                .expect("JSON");
        assert_eq!(response["error"]["code"], "extension.capability_denied");
    }

    #[test]
    fn note_read_uses_the_read_notes_capability_and_returns_revisioned_byte_spans() {
        let temp = tempdir().expect("create sample vault");
        let vault_dir = temp.path().join("vault");
        let index_dir = temp.path().join("index");
        fs::create_dir_all(&vault_dir).expect("create vault folder");
        fs::write(vault_dir.join("Alpha.md"), "# Alpha\n\nÉ body\n").expect("write note");
        let session = Arc::new(
            notes_core::VaultSession::open(&vault_dir, &index_dir, |_| {})
                .expect("open sample vault"),
        );
        let runtime = ExtensionRuntime::new(
            &runtime_manifest_with_capabilities(&[Capability::ReadNotes]),
            &host_request_module(&json!({"op":"note.read","note":"Alpha.md"})),
        )
        .expect("load host request module");

        let response: Value = serde_json::from_slice(
            &runtime
                .invoke_with_host(
                    "run_item",
                    b"{}",
                    Arc::new(SessionHost::new(Arc::clone(&session), "2026-12-13")),
                )
                .expect("read request response"),
        )
        .expect("valid note response JSON");
        assert_eq!(response["markdown"], "# Alpha\n\nÉ body\n");
        assert!(!response["revision"].as_object().unwrap().is_empty());
        let blocks = response["blocks"].as_array().expect("block spans");
        assert!(!blocks.is_empty());
        for block in blocks {
            let start = block["start"].as_u64().unwrap() as usize;
            let end = block["end"].as_u64().unwrap() as usize;
            let id = block["block_id"].as_str().unwrap();
            assert!(!id.is_empty());
            let markdown = response["markdown"].as_str().unwrap();
            assert!(markdown.is_char_boundary(start));
            assert!(markdown.is_char_boundary(end));
            assert!(start < end && end <= markdown.len());
        }
        assert!(runtime.take_diagnostics().is_empty());

        let note_id = session
            .note_identity_id("Alpha.md")
            .expect("read note identity")
            .expect("indexed note identity");
        let by_id_runtime = runtime_for_host_request(
            &json!({"op":"note.read","note":note_id}),
            &[Capability::ReadNotes],
        );
        let by_id = extension_host_response(&by_id_runtime, session_host(session));
        assert_eq!(by_id["markdown"], "# Alpha\n\nÉ body\n");
        assert!(by_id_runtime.take_diagnostics().is_empty());
    }

    #[test]
    fn note_read_preserves_bom_crlf_unicode_offsets_and_a_stale_check_revision() {
        let temp = tempdir().expect("create sample vault");
        let vault_dir = temp.path().join("vault");
        let index_dir = temp.path().join("index");
        fs::create_dir_all(&vault_dir).expect("create vault folder");
        let original = b"\xef\xbb\xbf# item\r\n\r\n\xe6\x96\x87\xe6\xad\xa3 \xf0\x9f\x8c\xb1\r\n";
        fs::write(vault_dir.join("item.md"), original).expect("write note");
        let session = Arc::new(
            notes_core::VaultSession::open(&vault_dir, &index_dir, |_| {})
                .expect("open sample vault"),
        );
        let runtime = runtime_for_host_request(
            &json!({"op":"note.read","note":"item.md"}),
            &[Capability::ReadNotes],
        );

        let response = extension_host_response(&runtime, session_host(Arc::clone(&session)));
        let markdown = "\u{feff}# item\r\n\r\n文正 🌱\r\n";
        assert_eq!(response["markdown"], markdown);
        assert_eq!(response["revision"]["size"], original.len() as u64);
        let revision: notes_core::Revision =
            serde_json::from_value(response["revision"].clone()).expect("revision");

        let blocks = response["blocks"].as_array().expect("block spans");
        assert_eq!(blocks.len(), 2);
        let spans = blocks
            .iter()
            .map(|block| {
                (
                    block["start"].as_u64().unwrap() as usize,
                    block["end"].as_u64().unwrap() as usize,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(spans, [(3, 9), (13, 24)]);
        assert_eq!(&markdown[spans[0].0..spans[0].1], "# item");
        assert_eq!(&markdown[spans[1].0..spans[1].1], "文正 🌱");

        fs::write(vault_dir.join("item.md"), "# changed\r\n").expect("edit note externally");
        assert!(matches!(
            session.save_note("item.md", "# attempted overwrite", &revision),
            Ok(notes_core::SaveOutcome::Conflict { .. })
        ));
        assert_eq!(
            fs::read(vault_dir.join("item.md")).expect("read note after conflict"),
            b"# changed\r\n"
        );
    }

    #[test]
    fn note_read_handles_empty_missing_invalid_encoding_and_unavailable_notes() {
        let temp = tempdir().expect("create sample vault");
        let vault_dir = temp.path().join("vault");
        let index_dir = temp.path().join("index");
        fs::create_dir_all(&vault_dir).expect("create vault folder");
        fs::write(vault_dir.join("empty.md"), b"").expect("write empty note");
        fs::write(vault_dir.join("invalid.md"), b"# \xff").expect("write invalid UTF-8 note");
        fs::write(vault_dir.join("unreadable.md"), b"# item\n").expect("write note");
        let session = Arc::new(
            notes_core::VaultSession::open(&vault_dir, &index_dir, |_| {})
                .expect("open sample vault"),
        );

        let empty_runtime = runtime_for_host_request(
            &json!({"op":"note.read","note":"empty.md"}),
            &[Capability::ReadNotes],
        );
        let empty = extension_host_response(&empty_runtime, session_host(Arc::clone(&session)));
        assert_eq!(empty["markdown"], "");
        assert_eq!(empty["blocks"], json!([]));

        let denied_runtime =
            runtime_for_host_request(&json!({"op":"note.read","note":"empty.md"}), &[]);
        let (denied_host, denied_calls) = fixed_host(
            Ok(json!({"markdown":"must not be read"})),
            Err("unused".into()),
        );
        let denied = extension_host_response(&denied_runtime, denied_host);
        assert_eq!(denied["error"]["code"], "extension.capability_denied");
        assert_eq!(denied_calls.note_reads.load(Ordering::SeqCst), 0);
        assert_eq!(
            denied_runtime.take_diagnostics()[0].code,
            "extension.capability_denied"
        );

        for note in ["missing.md", "invalid.md"] {
            let runtime = runtime_for_host_request(
                &json!({"op":"note.read","note":note}),
                &[Capability::ReadNotes],
            );
            let response = extension_host_response(&runtime, session_host(Arc::clone(&session)));
            assert_eq!(response["error"]["code"], "extension.bad_request", "{note}");
            assert!(response.get("markdown").is_none(), "{note}");
            assert_eq!(runtime.take_diagnostics()[0].code, "extension.bad_request");
        }

        let unreadable_path = vault_dir.join("unreadable.md");
        fs::remove_file(&unreadable_path).expect("remove note before simulating read failure");
        fs::create_dir(&unreadable_path).expect("replace note with unreadable directory");
        let unreadable_runtime = runtime_for_host_request(
            &json!({"op":"note.read","note":"unreadable.md"}),
            &[Capability::ReadNotes],
        );
        let unreadable =
            extension_host_response(&unreadable_runtime, session_host(Arc::clone(&session)));
        assert_eq!(unreadable["error"]["code"], "extension.bad_request");
        assert!(unreadable.get("markdown").is_none());
        assert_eq!(
            unreadable_runtime.take_diagnostics()[0].code,
            "extension.bad_request"
        );
        assert!(session.vault().diagnostics().iter().any(|diagnostic| {
            diagnostic.path == "unreadable.md"
                && diagnostic.kind == notes_core::DiagnosticKind::UnreadableFile
        }));

        let unavailable_runtime = runtime_for_host_request(
            &json!({"op":"note.read","note":"item.md"}),
            &[Capability::ReadNotes],
        );
        let (unavailable_host, calls) = fixed_host(
            Err("file is temporarily unavailable".into()),
            Err("unused".into()),
        );
        let response = extension_host_response(&unavailable_runtime, unavailable_host);
        assert_eq!(response["error"]["code"], "extension.bad_request");
        assert!(response.get("markdown").is_none());
        assert_eq!(calls.note_reads.load(Ordering::SeqCst), 1);
        assert_eq!(
            unavailable_runtime.take_diagnostics()[0].code,
            "extension.bad_request"
        );
    }

    #[test]
    fn query_run_validates_typed_specs_and_the_complete_limit_range() {
        let valid_spec = json!({"id":"inline","name":"Inline","kind":"list","source":"notes"});
        let (host, calls) = fixed_host(
            Err("unused".into()),
            Ok(json!({"rows":[{"note":"item.md"}]})),
        );

        for limit in [1, 1000] {
            let runtime = runtime_for_host_request(
                &json!({"op":"query.run","spec":valid_spec,"limit":limit}),
                &[Capability::ReadIndex],
            );
            let response = extension_host_response(&runtime, Arc::clone(&host));
            assert_eq!(response["rows"][0]["note"], "item.md");
            assert!(runtime.take_diagnostics().is_empty());
        }
        let default_runtime = runtime_for_host_request(
            &json!({"op":"query.run","spec":valid_spec}),
            &[Capability::ReadIndex],
        );
        extension_host_response(&default_runtime, Arc::clone(&host));
        assert!(default_runtime.take_diagnostics().is_empty());
        assert_eq!(*calls.query_limits.lock().unwrap(), [1, 1000, 1000]);

        for request in [
            json!({"op":"unknown"}),
            json!({"op":"query.run","spec":valid_spec,"limit":0}),
            json!({"op":"query.run","spec":valid_spec,"limit":1001}),
            json!({"op":"query.run","spec":{"id":"inline","name":"Inline","kind":"other","source":"notes"}}),
            json!({"op":"query.run","spec":{"view":"missing","extra":true}}),
        ] {
            let runtime = runtime_for_host_request(&request, &[Capability::ReadIndex]);
            let (unused_host, unused_calls) =
                fixed_host(Err("unused".into()), Ok(json!({"rows":[]})));
            let response = extension_host_response(&runtime, unused_host);
            assert_eq!(response["error"]["code"], "extension.bad_request");
            assert_eq!(runtime.take_diagnostics()[0].code, "extension.bad_request");
            assert_eq!(unused_calls.queries.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn query_run_uses_valid_saved_views_and_rejects_missing_or_invalid_files() {
        let temp = tempdir().expect("create sample vault");
        let vault_dir = temp.path().join("vault");
        let index_dir = temp.path().join("index");
        let views_dir = vault_dir.join(".notes-app/views");
        fs::create_dir_all(&views_dir).expect("create saved view folder");
        fs::write(vault_dir.join("item.md"), "# item\n").expect("write note");
        fs::write(
            views_dir.join("item.json"),
            serde_json::to_vec(&json!({
                "id":"item","name":"Item","kind":"list","source":"notes"
            }))
            .expect("serialize saved view"),
        )
        .expect("write saved view");
        fs::write(views_dir.join("invalid.json"), b"{").expect("write invalid saved view");
        let session = Arc::new(
            notes_core::VaultSession::open(&vault_dir, &index_dir, |_| {})
                .expect("open sample vault"),
        );

        let runtime = runtime_for_host_request(
            &json!({"op":"query.run","spec":{"view":"item"}}),
            &[Capability::ReadIndex],
        );
        let response = extension_host_response(&runtime, session_host(Arc::clone(&session)));
        assert_eq!(response["rows"][0]["note"], "item.md");
        assert!(runtime.take_diagnostics().is_empty());

        for view in ["missing", "invalid"] {
            let runtime = runtime_for_host_request(
                &json!({"op":"query.run","spec":{"view":view}}),
                &[Capability::ReadIndex],
            );
            let response = extension_host_response(&runtime, session_host(Arc::clone(&session)));
            assert_eq!(response["error"]["code"], "extension.bad_request", "{view}");
            assert!(response.get("rows").is_none(), "{view}");
            assert_eq!(runtime.take_diagnostics()[0].code, "extension.bad_request");
        }
    }

    fn ontology_session() -> (tempfile::TempDir, Arc<notes_core::VaultSession>) {
        let temp = tempdir().expect("create sample vault");
        let vault_dir = temp.path().join("vault");
        let index_dir = temp.path().join("index");
        let declared = vault_dir.join(".notes-app");
        fs::create_dir_all(declared.join("schemes")).expect("create declarations");
        fs::write(
            declared.join("predicates.json"),
            br#"{"part":{"inverse":"has_part","transitive":true,"max_depth":3}}"#,
        )
        .expect("write predicates");
        fs::write(
            declared.join("schemes/alpha.json"),
            br#"{"title":"Alpha scheme"}"#,
        )
        .expect("write scheme");
        for (name, text) in [
            ("a.md", "---\npart: \"[[b]]\"\n---\n"),
            ("b.md", "---\npart: \"[[c]]\"\n---\n"),
            ("c.md", "c\n"),
        ] {
            fs::write(vault_dir.join(name), text).expect("write note");
        }
        let session = Arc::new(
            notes_core::VaultSession::open(&vault_dir, &index_dir, |_| {})
                .expect("open sample vault"),
        );
        (temp, session)
    }

    #[test]
    fn ontology_operations_need_read_index_and_answer_from_the_session() {
        let (_temp, session) = ontology_session();

        let denied = runtime_for_host_request(
            &json!({"op":"ontology.get_schemes"}),
            &[Capability::ReadNotes],
        );
        let response = extension_host_response(&denied, session_host(Arc::clone(&session)));
        assert_eq!(response["error"]["code"], "extension.capability_denied");

        let runtime = runtime_for_host_request(
            &json!({"op":"ontology.get_schemes"}),
            &[Capability::ReadIndex],
        );
        let response = extension_host_response(&runtime, session_host(Arc::clone(&session)));
        assert_eq!(response["schemes"][0]["scheme_id"], "alpha");
        assert_eq!(response["schemes"][0]["concepts"], 0);

        let runtime = runtime_for_host_request(
            &json!({"op":"ontology.get_predicates"}),
            &[Capability::ReadIndex],
        );
        let response = extension_host_response(&runtime, session_host(Arc::clone(&session)));
        assert_eq!(response["predicates"]["part"]["inverse"], "has_part");
        assert_eq!(response["predicates"]["part"]["max_depth"], 3);
    }

    #[test]
    fn graph_traverse_walks_a_predicate_and_validates_its_fields() {
        let (_temp, session) = ontology_session();
        let runtime = runtime_for_host_request(
            &json!({"op":"graph.traverse","start":"a.md","predicate":"part","max_depth":1,"include_inferred":false}),
            &[Capability::ReadIndex],
        );
        let response = extension_host_response(&runtime, session_host(Arc::clone(&session)));
        let walked: Vec<_> = response["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .map(|node| node["path"].as_str().expect("path").to_owned())
            .collect();
        assert_eq!(walked, ["a.md", "b.md"]);
        assert_eq!(response["edges"][0]["origins"], json!(["stored"]));

        let runtime = runtime_for_host_request(
            &json!({"op":"graph.traverse","start":"c.md","predicate":"part","direction":"incoming","max_depth":2}),
            &[Capability::ReadIndex],
        );
        let response = extension_host_response(&runtime, session_host(Arc::clone(&session)));
        assert_eq!(response["nodes"].as_array().expect("nodes").len(), 3);

        for request in [
            json!({"op":"graph.traverse","predicate":"part"}),
            json!({"op":"graph.traverse","start":"a.md"}),
            json!({"op":"graph.traverse","start":"a.md","predicate":"part","direction":"sideways"}),
            json!({"op":"graph.traverse","start":"a.md","predicate":"part","max_depth":33}),
            json!({"op":"graph.traverse","start":"a.md","predicate":"part","limit":0}),
            json!({"op":"graph.traverse","start":"a.md","predicate":"part","sql":"select 1"}),
            json!({"op":"ontology.get_schemes","extra":true}),
        ] {
            let runtime = runtime_for_host_request(&request, &[Capability::ReadIndex]);
            let response = extension_host_response(&runtime, session_host(Arc::clone(&session)));
            assert_eq!(
                response["error"]["code"], "extension.bad_request",
                "{request}"
            );
        }
    }

    #[test]
    fn query_run_rejects_rows_over_the_response_budget() {
        let temp = tempdir().expect("create sample vault");
        let vault_dir = temp.path().join("vault");
        let index_dir = temp.path().join("index");
        fs::create_dir_all(&vault_dir).expect("create vault folder");
        let large_value = "x".repeat(600_000);
        for path in ["item-a.md", "item-b.md"] {
            fs::write(
                vault_dir.join(path),
                format!("---\nlarge: {large_value}\n---\n"),
            )
            .expect("write note with large property");
        }
        let session = Arc::new(
            notes_core::VaultSession::open(&vault_dir, &index_dir, |_| {})
                .expect("open sample vault"),
        );
        let runtime = runtime_for_host_request(
            &json!({
                "op":"query.run",
                "spec":{"id":"inline","name":"Inline","kind":"list","source":"notes"}
            }),
            &[Capability::ReadIndex],
        );

        let response = extension_host_response(&runtime, session_host(session));

        assert_eq!(response["error"]["code"], "extension.bad_request");
        assert!(response.get("rows").is_none());
        assert_eq!(runtime.take_diagnostics()[0].code, "extension.bad_request");
    }

    #[test]
    fn host_requests_enforce_empty_and_one_mib_byte_boundaries() {
        let empty_runtime = ExtensionRuntime::new(
            &runtime_manifest_with_capabilities(&[Capability::ReadNotes]),
            &host_request_module_bytes(b""),
        )
        .expect("load empty request module");
        let (host, calls) = fixed_host(Ok(json!({"markdown":"ok"})), Err("unused".into()));
        let response = extension_host_response(&empty_runtime, Arc::clone(&host));
        assert_eq!(response["error"]["code"], "extension.bad_request");
        assert_eq!(calls.note_reads.load(Ordering::SeqCst), 0);
        assert_eq!(
            empty_runtime.take_diagnostics()[0].code,
            "extension.bad_request"
        );

        let mut at_limit = serde_json::to_vec(&json!({"op":"note.read","note":"item.md"}))
            .expect("serialize request");
        at_limit.resize(1_048_576, b' ');
        let at_limit_runtime = ExtensionRuntime::new(
            &runtime_manifest_with_capabilities(&[Capability::ReadNotes]),
            &host_request_module_bytes(&at_limit),
        )
        .expect("load at-limit request module");
        let response = extension_host_response(&at_limit_runtime, Arc::clone(&host));
        assert_eq!(response["markdown"], "ok", "{response}");
        assert!(at_limit_runtime.take_diagnostics().is_empty());

        at_limit.push(b' ');
        let over_limit_runtime = ExtensionRuntime::new(
            &runtime_manifest_with_capabilities(&[Capability::ReadNotes]),
            &host_request_module_bytes(&at_limit),
        )
        .expect("load over-limit request module");
        let response = extension_host_response(&over_limit_runtime, Arc::clone(&host));
        assert_eq!(response["error"]["code"], "extension.bad_request");
        assert_eq!(calls.note_reads.load(Ordering::SeqCst), 1);
        assert_eq!(
            over_limit_runtime.take_diagnostics()[0].code,
            "extension.bad_request"
        );

        let large_response_runtime = runtime_for_host_request(
            &json!({"op":"note.read","note":"item.md"}),
            &[Capability::ReadNotes],
        );
        let (large_host, _) = fixed_host(
            Ok(json!({"markdown":"x".repeat(1_048_576)})),
            Err("unused".into()),
        );
        let response = extension_host_response(&large_response_runtime, large_host);
        assert_eq!(response["error"]["code"], "extension.bad_request");
        assert_eq!(
            large_response_runtime.take_diagnostics()[0].code,
            "extension.bad_request"
        );
    }

    #[test]
    fn note_read_rejects_a_note_over_the_response_cap() {
        let temp = tempdir().expect("create sample vault");
        let vault_dir = temp.path().join("vault");
        let index_dir = temp.path().join("index");
        fs::create_dir_all(&vault_dir).expect("create vault folder");
        let note_path = vault_dir.join("item.md");
        fs::write(&note_path, "item\n").expect("write note");
        let session = Arc::new(
            notes_core::VaultSession::open(&vault_dir, &index_dir, |_| {})
                .expect("open sample vault"),
        );
        fs::OpenOptions::new()
            .write(true)
            .open(&note_path)
            .expect("open note")
            .set_len(1_048_577)
            .expect("grow note beyond the response cap");
        let runtime = runtime_for_host_request(
            &json!({"op":"note.read","note":"item.md"}),
            &[Capability::ReadNotes],
        );

        let response = extension_host_response(&runtime, session_host(session));

        assert_eq!(response["error"]["code"], "extension.bad_request");
        assert_eq!(
            response["error"]["message"],
            "The host could not complete the request."
        );
        assert_eq!(runtime.take_diagnostics()[0].code, "extension.bad_request");
    }

    #[test]
    fn repeated_refused_requests_keep_a_bounded_number_of_diagnostics() {
        let request = br#"{"op":"note.read","note":"item.md"}"#;
        let wasm = wat::parse_str(format!(
            r#"(module
                (import "notes_host" "request" (func $request (param i32 i32) (result i64)))
                (memory (export "memory") 1)
                (data (i32.const 64) "{}")
                (func (export "alloc") (param i32) (result i32) (i32.const 1024))
                (func (export "run_item") (param i32 i32) (result i64)
                    (local $count i32)
                    (loop $again
                        (drop (call $request (i32.const 64) (i32.const {})))
                        (local.set $count (i32.add (local.get $count) (i32.const 1)))
                        (br_if $again (i32.lt_u (local.get $count) (i32.const 200))))
                    (i64.const 0)))"#,
            String::from_utf8_lossy(request).replace('"', "\\22"),
            request.len(),
        ))
        .expect("compile repeated request module");
        let runtime = ExtensionRuntime::new(&runtime_manifest(None), &wasm)
            .expect("load repeated request module");

        for _ in 0..2 {
            runtime
                .invoke("run_item", b"{}")
                .expect("refusals do not trap");
        }

        let diagnostics = runtime.take_diagnostics();
        assert_eq!(diagnostics.len(), 100);
        assert!(
            diagnostics
                .iter()
                .all(|diagnostic| diagnostic.code == "extension.capability_denied")
        );
    }

    #[test]
    fn concurrent_host_requests_keep_each_invocations_handler_isolated() {
        let runtime = Arc::new(runtime_for_host_request(
            &json!({"op":"note.read","note":"item.md"}),
            &[Capability::ReadNotes],
        ));
        let calls = ["first", "second"]
            .into_iter()
            .map(|marker| {
                let runtime = Arc::clone(&runtime);
                let (host, _) = fixed_host(Ok(json!({"marker":marker})), Err("unused".into()));
                std::thread::spawn(move || {
                    extension_host_response(&runtime, host)["marker"]
                        .as_str()
                        .unwrap()
                        .to_owned()
                })
            })
            .collect::<Vec<_>>();
        let mut markers = calls
            .into_iter()
            .map(|call| call.join().expect("join host request invocation"))
            .collect::<Vec<_>>();
        markers.sort();
        assert_eq!(markers, ["first", "second"]);
        assert!(runtime.take_diagnostics().is_empty());
    }

    #[test]
    fn repeated_host_request_timeouts_do_not_leave_workers_running() {
        struct BlockingHost {
            started: mpsc::Sender<()>,
            active: Arc<AtomicUsize>,
        }

        impl HostRequestHandler for BlockingHost {
            fn note_read(
                &self,
                _note: &str,
                _context: &HostRequestContext,
                _response: &mut dyn Write,
            ) -> Result<(), String> {
                unreachable!("the request is query.run")
            }

            fn query_run(
                &self,
                _spec: HostQuerySpec,
                _limit: u32,
                context: &HostRequestContext,
                response: &mut dyn Write,
            ) -> Result<(), String> {
                self.active.fetch_add(1, Ordering::SeqCst);
                self.started.send(()).expect("report started host work");
                context.wait_cancelled();
                self.active.fetch_sub(1, Ordering::SeqCst);
                response
                    .write_all(b"{\"rows\":[]}")
                    .map_err(|error| error.to_string())
            }
        }

        let mut manifest = runtime_manifest_with_capabilities(&[Capability::ReadIndex]);
        manifest.limits = Some(Limits {
            memory_mib: None,
            fuel: None,
            timeout_ms: Some(30),
        });
        let runtime = Arc::new(
            ExtensionRuntime::new(
                &manifest,
                &host_request_module(&json!({
                    "op":"query.run",
                    "spec":{"id":"inline","name":"Inline","kind":"list","source":"notes"}
                })),
            )
            .expect("load host request module"),
        );
        let (started_tx, started_rx) = mpsc::channel();
        let active = Arc::new(AtomicUsize::new(0));
        let host = Arc::new(BlockingHost {
            started: started_tx,
            active: Arc::clone(&active),
        });
        for _ in 0..3 {
            let (done_tx, done_rx) = mpsc::channel();
            let caller = {
                let runtime = Arc::clone(&runtime);
                let host = Arc::clone(&host);
                std::thread::spawn(move || {
                    let _ = done_tx.send(runtime.invoke_with_host("run_item", b"{}", host));
                })
            };
            started_rx
                .recv_timeout(Duration::from_millis(150))
                .expect("host request started");
            let result = done_rx
                .recv_timeout(Duration::from_millis(150))
                .expect("host request returned by the invocation deadline");
            caller.join().expect("join invocation caller");
            assert_eq!(result.unwrap_err().code, "extension.timeout");
            wait_for_worker_exit(&host);
            assert_eq!(active.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn timed_out_host_request_detaches_a_worker_that_ignores_cancellation() {
        struct BlockingHost {
            started: mpsc::Sender<()>,
            release: Mutex<mpsc::Receiver<()>>,
            finished: mpsc::Sender<()>,
            calls: Arc<AtomicUsize>,
        }

        impl HostRequestHandler for BlockingHost {
            fn note_read(
                &self,
                _note: &str,
                _context: &HostRequestContext,
                response: &mut dyn Write,
            ) -> Result<(), String> {
                if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    self.started.send(()).expect("report started host work");
                    self.release
                        .lock()
                        .unwrap()
                        .recv()
                        .expect("wait for test to release host work");
                    self.finished.send(()).expect("report finished host work");
                    serde_json::to_writer(response, &json!({"markdown":"late result"}))
                        .map_err(|error| error.to_string())
                } else {
                    serde_json::to_writer(response, &json!({"markdown":"next result"}))
                        .map_err(|error| error.to_string())
                }
            }

            fn query_run(
                &self,
                _spec: HostQuerySpec,
                _limit: u32,
                _context: &HostRequestContext,
                _response: &mut dyn Write,
            ) -> Result<(), String> {
                unreachable!("the request is note.read")
            }
        }

        let mut manifest = runtime_manifest_with_capabilities(&[Capability::ReadNotes]);
        manifest.limits = Some(Limits {
            memory_mib: None,
            fuel: None,
            timeout_ms: Some(30),
        });
        let runtime = Arc::new(
            ExtensionRuntime::new(
                &manifest,
                &host_request_module(&json!({"op":"note.read","note":"item.md"})),
            )
            .expect("load host request module"),
        );
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let calls = Arc::new(AtomicUsize::new(0));
        let host: Arc<dyn HostRequestHandler> = Arc::new(BlockingHost {
            started: started_tx,
            release: Mutex::new(release_rx),
            finished: finished_tx,
            calls: Arc::clone(&calls),
        });
        let (done_tx, done_rx) = mpsc::channel();
        let caller = {
            let runtime = Arc::clone(&runtime);
            let host = Arc::clone(&host);
            std::thread::spawn(move || {
                let _ = done_tx.send(runtime.invoke_with_host("run_item", b"{}", host));
            })
        };

        started_rx
            .recv_timeout(Duration::from_millis(150))
            .expect("host request started");
        let first_result = done_rx
            .recv_timeout(Duration::from_millis(150))
            .expect("invocation returned by the wall-clock limit");
        assert_eq!(first_result.unwrap_err().code, "extension.timeout");

        let second_response = extension_host_response(&runtime, Arc::clone(&host));
        assert_eq!(second_response["error"]["code"], "extension.bad_request");
        assert!(
            started_rx.try_recv().is_err(),
            "a second worker was started"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        release_tx.send(()).expect("release blocked host work");
        caller.join().expect("join invocation caller");
        finished_rx
            .recv_timeout(Duration::from_millis(150))
            .expect("detached host worker completed");
        wait_for_worker_exit(&host);

        let third_response = extension_host_response(&runtime, Arc::clone(&host));
        assert_eq!(third_response["markdown"], "next result");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(
            runtime
                .take_diagnostics()
                .iter()
                .map(|diagnostic| diagnostic.code.as_str())
                .collect::<Vec<_>>(),
            ["extension.timeout", "extension.bad_request"]
        );
    }

    #[test]
    fn query_run_rejects_sql_and_runs_a_typed_view_spec() {
        let denied_runtime = ExtensionRuntime::new(
            &runtime_manifest(None),
            &host_request_module(&json!({
                "op":"query.run",
                "spec":{"id":"inline","name":"Inline","kind":"list","source":"notes"}
            })),
        )
        .expect("load denied query module");
        let denied: Value = serde_json::from_slice(
            &denied_runtime
                .invoke("run_item", b"{}")
                .expect("denied query response"),
        )
        .expect("valid denied query JSON");
        assert_eq!(denied["error"]["code"], "extension.capability_denied");
        assert_eq!(
            denied_runtime.take_diagnostics()[0].code,
            "extension.capability_denied"
        );

        let invalid_runtime = runtime_for_host_request(
            &json!({
                "op":"query.run",
                "spec":{
                    "id":"inline",
                    "name":"Inline",
                    "kind":"list",
                    "source":"notes",
                    "sql":"SELECT 1"
                }
            }),
            &[Capability::ReadIndex],
        );
        let (host, calls) = fixed_host(Err("unused".into()), Ok(json!({"rows":[]})));
        let response = extension_host_response(&invalid_runtime, host);
        assert_eq!(response["error"]["code"], "extension.bad_request");
        assert_eq!(calls.queries.load(Ordering::SeqCst), 0);
        assert_eq!(
            invalid_runtime.take_diagnostics()[0].code,
            "extension.bad_request"
        );

        let temp = tempdir().expect("create sample vault");
        let vault_dir = temp.path().join("vault");
        let index_dir = temp.path().join("index");
        fs::create_dir_all(&vault_dir).expect("create vault folder");
        fs::write(vault_dir.join("Alpha.md"), "# Alpha\n").expect("write note");
        let session = Arc::new(
            notes_core::VaultSession::open(&vault_dir, &index_dir, |_| {})
                .expect("open sample vault"),
        );
        let runtime = ExtensionRuntime::new(
            &runtime_manifest_with_capabilities(&[Capability::ReadIndex]),
            &host_request_module(&json!({
                "op":"query.run",
                "spec":{"id":"inline","name":"Inline","kind":"list","source":"notes"},
                "limit":10
            })),
        )
        .expect("load typed query request module");
        let response: Value = serde_json::from_slice(
            &runtime
                .invoke_with_host(
                    "run_item",
                    b"{}",
                    Arc::new(SessionHost::new(session, "2026-12-13")),
                )
                .expect("typed query response"),
        )
        .expect("valid typed query JSON");
        assert_eq!(response["rows"][0]["note"], "Alpha.md");
        assert_eq!(response["rows"].as_array().unwrap().len(), 1);
        assert!(runtime.take_diagnostics().is_empty());
    }

    #[test]
    fn runtime_invocation_uses_abi_v1_and_a_fresh_store_for_each_call() {
        let wasm = wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (data (i32.const 16) "{\"ok\":true}")
                (func (export "alloc") (param i32) (result i32) (i32.const 0))
                (func (export "run_item") (param i32 i32) (result i64)
                    (i64.const 68719476747)))"#,
        )
        .expect("compile ABI result module");
        let runtime =
            ExtensionRuntime::new(&runtime_manifest(None), &wasm).expect("load ABI result module");
        assert_eq!(
            runtime.invoke("run_item", br#"{"payload":true}"#).unwrap(),
            br#"{"ok":true}"#
        );
        assert_eq!(
            runtime.invoke("run_item", b"{}").unwrap(),
            br#"{"ok":true}"#
        );

        let wasm = wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "alloc") (param i32) (result i32) (i32.const 0))
                (func (export "run_item") (param i32 i32) (result i64)
                    (if (i32.eq (memory.grow (i32.const 1)) (i32.const -1))
                        (then unreachable))
                    (if (i32.ne (memory.size) (i32.const 2))
                        (then unreachable))
                    (i64.const 0)))"#,
        )
        .expect("compile memory growth module");
        let runtime = ExtensionRuntime::new(
            &runtime_manifest(Some(Limits {
                memory_mib: Some(2),
                fuel: None,
                timeout_ms: None,
            })),
            &wasm,
        )
        .expect("load memory growth module");
        for _ in 0..1_000 {
            assert_eq!(runtime.invoke("run_item", b"{}").unwrap(), b"{}");
        }
    }

    #[test]
    fn runtime_limits_initial_and_grown_tables() {
        let table_limit = 1_048_576 / std::mem::size_of::<usize>();
        let initial_table = wat::parse_str(format!(
            r#"(module
                (memory (export "memory") 1)
                (table {} funcref)
                (func (export "alloc") (param i32) (result i32) (i32.const 0))
                (func (export "run_item") (param i32 i32) (result i64) (i64.const 0)))"#,
            table_limit + 1
        ))
        .expect("compile initial table module");
        let runtime = ExtensionRuntime::new(
            &runtime_manifest(Some(Limits {
                memory_mib: Some(1),
                fuel: None,
                timeout_ms: None,
            })),
            &initial_table,
        )
        .expect("load initial table module");
        assert!(runtime.invoke("run_item", b"{}").is_err());

        let grow_table = wat::parse_str(format!(
            r#"(module
                (memory (export "memory") 1)
                (table 1 {} funcref)
                (func (export "alloc") (param i32) (result i32) (i32.const 0))
                (func (export "run_item") (param i32 i32) (result i64)
                    (if (i32.eq
                            (table.grow 0 (ref.null func) (i32.const {}))
                            (i32.const -1))
                        (then unreachable))
                    (i64.const 0)))"#,
            table_limit + 1,
            table_limit
        ))
        .expect("compile table growth module");
        let runtime = ExtensionRuntime::new(
            &runtime_manifest(Some(Limits {
                memory_mib: Some(1),
                fuel: None,
                timeout_ms: None,
            })),
            &grow_table,
        )
        .expect("load table growth module");
        assert!(runtime.invoke("run_item", b"{}").is_err());
    }

    #[test]
    fn runtime_drops_stores_after_fuel_memory_and_timeout_traps() {
        let cases = [
            (
                "fuel",
                "(drop (memory.grow (i32.const 1))) (loop $forever (br $forever))",
                Limits {
                    memory_mib: Some(1),
                    fuel: Some(1_000),
                    timeout_ms: Some(250),
                },
                "extension.fuel",
                None,
            ),
            (
                "memory",
                "(drop (memory.grow (i32.const 1))) (drop (memory.grow (i32.const 16)))",
                Limits {
                    memory_mib: Some(1),
                    fuel: None,
                    timeout_ms: Some(250),
                },
                "extension.memory",
                None,
            ),
            (
                "timeout",
                "(drop (memory.grow (i32.const 1))) (loop $forever (br $forever))",
                Limits {
                    memory_mib: Some(1),
                    fuel: None,
                    // The same limit also covers the clean call below, which a busy runner can
                    // hold for more than a millisecond; the endless loop times out at any limit.
                    timeout_ms: Some(250),
                },
                "extension.timeout",
                Some(u64::MAX),
            ),
        ];

        for (case, trap_body, limits, expected, test_fuel) in cases {
            let manifest = runtime_manifest(Some(limits));
            let wasm = runtime_cleanup_module(trap_body);
            let runtime = match test_fuel {
                Some(fuel) => ExtensionRuntime::new_with_test_fuel(&manifest, &wasm, fuel),
                None => ExtensionRuntime::new(&manifest, &wasm),
            }
            .unwrap_or_else(|_| panic!("load {case} cleanup module"));
            assert_eq!(
                runtime
                    .invoke("run_item", br#"{"trap":true}"#)
                    .unwrap_err()
                    .code,
                expected,
                "{case} trap"
            );
            assert_eq!(
                runtime.invoke("run_item", b"{}").unwrap(),
                b"{}",
                "{case} store cleanup"
            );
        }
    }

    #[test]
    fn runtime_bounds_bulk_memory_work_with_fuel() {
        let wasm = wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "alloc") (param i32) (result i32) (i32.const 0))
                (func (export "run_item") (param i32 i32) (result i64)
                    (memory.fill (i32.const 0) (i32.const 0) (i32.const 65536))
                    (i64.const 0)))"#,
        )
        .expect("compile bulk memory module");
        let runtime = ExtensionRuntime::new(
            &runtime_manifest(Some(Limits {
                memory_mib: Some(1),
                fuel: Some(1_000),
                timeout_ms: Some(250),
            })),
            &wasm,
        )
        .expect("load bulk memory module");

        assert_eq!(
            runtime.invoke("run_item", b"{}").unwrap_err().code,
            "extension.fuel"
        );
    }

    #[test]
    fn runtime_round_trips_crlf_and_unicode_payloads_when_calls_race() {
        let wasm = wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "alloc") (param i32) (result i32) (i32.const 0))
                (func (export "run_item") (param $ptr i32) (param $len i32) (result i64)
                    (i64.or
                        (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
                        (i64.extend_i32_u (local.get $len)))))"#,
        )
        .expect("compile echo module");
        let runtime = Arc::new(
            ExtensionRuntime::new(&runtime_manifest(None), &wasm).expect("load echo module"),
        );
        let payloads = [
            "{\r\n  \"text\": \"café 🌱\"\r\n}".as_bytes().to_vec(),
            "{\"text\":\"東京\"}".as_bytes().to_vec(),
        ];
        let calls = payloads
            .iter()
            .cloned()
            .map(|payload| {
                let runtime = Arc::clone(&runtime);
                std::thread::spawn(move || runtime.invoke("run_item", &payload).unwrap())
            })
            .collect::<Vec<_>>();

        for (call, expected) in calls.into_iter().zip(payloads) {
            assert_eq!(call.join().unwrap(), expected);
        }
    }

    #[test]
    fn runtime_checks_empty_and_size_limited_payloads() {
        let wasm = wat::parse_str(
            r#"(module
                (memory (export "memory") 17)
                (func (export "alloc") (param i32) (result i32) (i32.const 0))
                (func (export "run_item") (param i32 i32) (result i64) (i64.const 0)))"#,
        )
        .expect("compile empty result module");
        let runtime = ExtensionRuntime::new(
            &runtime_manifest(Some(Limits {
                memory_mib: Some(2),
                fuel: None,
                timeout_ms: None,
            })),
            &wasm,
        )
        .expect("load empty result module");

        assert!(runtime.invoke("run_item", b"").is_err());
        assert!(runtime.invoke("run_item", b"\xef\xbb\xbf{}").is_err());

        let mut at_limit = b"{}".to_vec();
        at_limit.resize(1_048_576, b' ');
        assert_eq!(runtime.invoke("run_item", &at_limit).unwrap(), b"{}");

        let mut over_limit = b"{}".to_vec();
        over_limit.resize(1_048_577, b' ');
        assert_eq!(
            runtime.invoke("run_item", &over_limit).unwrap_err().code,
            "extension.bad_result"
        );
    }

    #[test]
    fn runtime_rejects_invalid_and_out_of_bounds_results() {
        for (source, case) in [
            (
                r#"(module
                    (memory (export "memory") 1)
                    (func (export "alloc") (param i32) (result i32) (i32.const 0))
                    (func (export "run_item") (param i32 i32) (result i64)
                        (i64.const 281474976710657)))"#,
                "out-of-bounds result pointer",
            ),
            (
                r#"(module
                    (memory (export "memory") 1)
                    (data (i32.const 0) "\ff")
                    (func (export "alloc") (param i32) (result i32) (i32.const 0))
                    (func (export "run_item") (param i32 i32) (result i64) (i64.const 1)))"#,
                "non-JSON result bytes",
            ),
        ] {
            let wasm = wat::parse_str(source).expect("compile malformed result module");
            let runtime = ExtensionRuntime::new(&runtime_manifest(None), &wasm)
                .expect("load malformed result module");
            assert_eq!(
                runtime.invoke("run_item", b"{}").unwrap_err().code,
                "extension.bad_result",
                "{case}"
            );
        }
    }

    #[test]
    fn runtime_reports_memory_growth_limit_breaches() {
        let wasm = wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "alloc") (param i32) (result i32) (i32.const 0))
                (func (export "run_item") (param i32 i32) (result i64)
                    (drop (memory.grow (i32.const 16)))
                    (i64.const 0)))"#,
        )
        .expect("compile memory growth module");
        let runtime = ExtensionRuntime::new(
            &runtime_manifest(Some(Limits {
                memory_mib: Some(1),
                fuel: None,
                timeout_ms: None,
            })),
            &wasm,
        )
        .expect("load memory growth module");

        let diagnostic = runtime.invoke("run_item", b"{}").unwrap_err();
        assert_eq!(
            diagnostic.code, "extension.memory",
            "{}",
            diagnostic.message
        );
    }

    #[test]
    fn runtime_preserves_a_modules_declared_memory_maximum() {
        let wasm = wat::parse_str(
            r#"(module
                (memory (export "memory") 1 1)
                (func (export "alloc") (param i32) (result i32) (i32.const 0))
                (func (export "run_item") (param i32 i32) (result i64)
                    (drop (memory.grow (i32.const 1)))
                    (i64.const 0)))"#,
        )
        .expect("compile module with a fixed memory maximum");
        let runtime = ExtensionRuntime::new(&runtime_manifest(None), &wasm)
            .expect("load fixed-memory module");

        assert_eq!(runtime.invoke("run_item", b"{}").unwrap(), b"{}");
    }

    #[test]
    fn runtime_maps_other_guest_traps_to_the_trap_diagnostic() {
        let wasm = wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "alloc") (param i32) (result i32) (i32.const 0))
                (func (export "run_item") (param i32 i32) (result i64) unreachable))"#,
        )
        .expect("compile trapping module");
        let runtime =
            ExtensionRuntime::new(&runtime_manifest(None), &wasm).expect("load trapping module");

        assert_eq!(
            runtime.invoke("run_item", b"{}").unwrap_err().code,
            "extension.trap"
        );
    }

    #[test]
    fn runtime_watchdog_interrupts_a_module_at_its_lowered_timeout() {
        let wasm = wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "alloc") (param i32) (result i32) (i32.const 0))
                (func (export "run_item") (param i32 i32) (result i64)
                    (loop $forever (br $forever))
                    (i64.const 0)))"#,
        )
        .expect("compile slow module");
        let runtime = ExtensionRuntime::new_with_test_fuel(
            &runtime_manifest(Some(Limits {
                memory_mib: None,
                fuel: None,
                timeout_ms: Some(1),
            })),
            &wasm,
            u64::MAX,
        )
        .expect("load slow module");
        assert_eq!(
            runtime.invoke("run_item", b"{}").unwrap_err().code,
            "extension.timeout"
        );
    }

    #[test]
    fn runtime_watchdog_covers_guest_allocation() {
        let wasm = wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "alloc") (param $len i32) (result i32)
                    (if (i32.eq (local.get $len) (i32.const 2))
                        (then (loop $forever (br $forever))))
                    (i32.const 0))
                (func (export "run_item") (param i32 i32) (result i64)
                    (i64.const 0)))"#,
        )
        .expect("compile module with a runaway allocator");
        let runtime = ExtensionRuntime::new_with_test_fuel(
            &runtime_manifest(Some(Limits {
                memory_mib: None,
                fuel: None,
                timeout_ms: Some(10),
            })),
            &wasm,
            u64::MAX,
        )
        .expect("load module with a runaway allocator");

        assert_eq!(
            runtime.invoke("run_item", b"{}").unwrap_err().code,
            "extension.timeout"
        );
        assert_eq!(runtime.invoke("run_item", b"null").unwrap(), b"{}");
    }

    #[test]
    fn runtime_rejects_exports_and_host_imports_with_wrong_signatures() {
        let diagnostic = match ExtensionRuntime::new(&runtime_manifest(None), b"not wasm") {
            Ok(_) => panic!("invalid WebAssembly loaded"),
            Err(diagnostic) => diagnostic,
        };
        assert_eq!(diagnostic.code, "extension.bad_module");

        for (wasm, expected) in [
            (
                r#"(module
                    (memory (export "memory") 1)
                    (func (export "alloc") (param i32) (result i64) (i64.const 0))
                    (func (export "run_item") (param i32 i32) (result i64) (i64.const 0)))"#,
                "alloc signature",
            ),
            (
                r#"(module
                    (memory (export "memory") 1)
                    (func (export "alloc") (param i32) (result i32) (i32.const 0))
                    (func (export "run_item") (param i32) (result i64) (i64.const 0)))"#,
                "entrypoint signature",
            ),
            (
                r#"(module
                    (import "notes_host" "request" (func (param i32) (result i64)))
                    (memory (export "memory") 1)
                    (func (export "alloc") (param i32) (result i32) (i32.const 0))
                    (func (export "run_item") (param i32 i32) (result i64) (i64.const 0)))"#,
                "host request signature",
            ),
        ] {
            let wasm = wat::parse_str(wasm).expect("compile invalid ABI module");
            let diagnostic = match ExtensionRuntime::new(&runtime_manifest(None), &wasm) {
                Ok(_) => panic!("module with wrong {expected} loaded"),
                Err(diagnostic) => diagnostic,
            };
            assert_eq!(diagnostic.code, "extension.bad_module", "{expected}");
        }
    }

    #[test]
    fn runtime_limits_payload_and_result_sizes_and_stubs_host_requests() {
        let empty_result = wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "alloc") (param i32) (result i32) (i32.const 0))
                (func (export "run_item") (param i32 i32) (result i64) (i64.const 0)))"#,
        )
        .expect("compile empty result module");
        let runtime = ExtensionRuntime::new(&runtime_manifest(None), &empty_result)
            .expect("load empty result module");
        assert_eq!(runtime.invoke("run_item", b"{}").unwrap(), b"{}");
        assert_eq!(
            runtime
                .invoke("run_item", &vec![b' '; 1_048_577])
                .unwrap_err()
                .code,
            "extension.bad_result"
        );

        let oversized_result = wat::parse_str(
            r#"(module
                (memory (export "memory") 17)
                (func (export "alloc") (param i32) (result i32) (i32.const 0))
                (func (export "run_item") (param i32 i32) (result i64)
                    (i64.const 1048577)))"#,
        )
        .expect("compile oversized result module");
        let runtime = ExtensionRuntime::new(
            &runtime_manifest(Some(Limits {
                memory_mib: Some(2),
                fuel: None,
                timeout_ms: None,
            })),
            &oversized_result,
        )
        .expect("load oversized result module");
        assert_eq!(
            runtime.invoke("run_item", b"{}").unwrap_err().code,
            "extension.bad_result"
        );

        let host_request = wat::parse_str(
            r#"(module
                (import "notes_host" "request" (func $request (param i32 i32) (result i64)))
                (memory (export "memory") 1)
                (func (export "alloc") (param i32) (result i32) (i32.const 32))
                (func (export "run_item") (param i32 i32) (result i64)
                    (call $request (i32.const 0) (i32.const 2))))"#,
        )
        .expect("compile host request module");
        let runtime = ExtensionRuntime::new(&runtime_manifest(None), &host_request)
            .expect("load host request module");
        let response = runtime
            .invoke("run_item", b"{}")
            .expect("host error response");
        let response: Value = serde_json::from_slice(&response).expect("valid host response JSON");
        assert!(response.get("error").is_some());
        assert_eq!(response["error"]["code"], "extension.bad_request");
    }

    #[test]
    fn module_fixtures_use_wat_sources_without_committed_binaries() {
        for case in module_cases() {
            let case_dir = fixtures_dir().join(case);
            assert!(
                case_dir.join("module.wat").is_file(),
                "{case} has no module.wat"
            );
            let wat_source = fs::read_to_string(case_dir.join("module.wat"))
                .expect("read fixture module source");
            wat::parse_str(&wat_source).unwrap_or_else(|error| panic!("{case}: {error}"));
            assert!(
                !case_dir.join("module.wasm").exists(),
                "{case} commits a compiled module"
            );
        }
    }

    #[test]
    fn appendix_b_example_manifest_loads_clean() {
        let (_temp, extension_dir) = copy_case_to_temp("example-ext");
        let manifest = load_manifest(&extension_dir).expect("Appendix B extension manifest");
        assert_eq!(manifest.id, "example-ext");
        assert_eq!(manifest.entrypoints.len(), 2);
        assert_eq!(manifest.limits.unwrap().timeout_ms, Some(100));
    }

    #[test]
    fn a_missing_module_is_a_bad_module_path() {
        let temp = tempdir().expect("create temporary extension root");
        let extension_dir = temp.path().join("minimal");
        fs::create_dir_all(&extension_dir).expect("create extension folder");
        fs::write(
            extension_dir.join("manifest.json"),
            br#"{"manifest_version":1,"id":"minimal","name":"Item","version":"1","module":"module.wasm","capabilities":[],"entrypoints":[]}"#,
        )
        .expect("write manifest");

        let diagnostic = load_manifest(&extension_dir).unwrap_err();
        assert_eq!(diagnostic.code, "extension.bad_module_path");
    }

    #[test]
    fn missing_empty_and_invalid_utf8_manifests_are_diagnostics() {
        let temp = tempdir().expect("create temporary extension root");
        let extension_dir = temp.path().join("minimal");
        fs::create_dir_all(&extension_dir).expect("create extension folder");

        assert_eq!(
            load_manifest(&extension_dir).unwrap_err().code,
            "extension.manifest_invalid"
        );
        for contents in [&b""[..], &[0xff, 0xfe][..]] {
            fs::write(extension_dir.join("manifest.json"), contents).expect("write manifest");
            assert_eq!(
                load_manifest(&extension_dir).unwrap_err().code,
                "extension.manifest_invalid"
            );
        }
    }

    #[test]
    fn oversized_manifests_are_rejected() {
        let temp = tempdir().expect("create temporary extension root");
        let extension_dir = temp.path().join("minimal");
        fs::create_dir_all(&extension_dir).expect("create extension folder");
        fs::write(extension_dir.join("module.wasm"), []).expect("create module path");

        let mut contents = br#"{"manifest_version":1,"id":"minimal","name":"Item","version":"1","module":"module.wasm","capabilities":[],"entrypoints":[]}"#.to_vec();
        contents.resize(super::MAX_MANIFEST_BYTES as usize + 1, b' ');
        fs::write(extension_dir.join("manifest.json"), contents).expect("write manifest");

        assert_eq!(
            load_manifest(&extension_dir).unwrap_err().code,
            "extension.manifest_invalid"
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_manifest_is_invalid() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempdir().expect("create temporary extension root");
        let extension_dir = temp.path().join("minimal");
        fs::create_dir_all(&extension_dir).expect("create extension folder");
        let manifest_path = extension_dir.join("manifest.json");
        fs::write(
            &manifest_path,
            br#"{"manifest_version":1,"id":"minimal","name":"Item","version":"1","module":"module.wasm","capabilities":[],"entrypoints":[]}"#,
        )
        .expect("write manifest");
        let mut permissions = fs::metadata(&manifest_path)
            .expect("read manifest metadata")
            .permissions();
        permissions.set_mode(0o0);
        fs::set_permissions(&manifest_path, permissions).expect("make manifest unreadable");

        match fs::read(&manifest_path) {
            Ok(_) => return,
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {}
            Err(error) => panic!("unexpected manifest read error: {error}"),
        }
        let diagnostic = load_manifest(&extension_dir).unwrap_err();
        fs::set_permissions(&manifest_path, fs::Permissions::from_mode(0o600))
            .expect("restore manifest permissions");
        assert_eq!(diagnostic.code, "extension.manifest_invalid");
    }

    #[test]
    fn manifest_json_accepts_crlf_and_utf8_bom() {
        let temp = tempdir().expect("create temporary extension root");
        let extension_dir = temp.path().join("minimal");
        fs::create_dir_all(&extension_dir).expect("create extension folder");
        fs::write(extension_dir.join("module.wasm"), []).expect("create module path");
        let manifest = serde_json::to_string_pretty(&json!({
            "manifest_version": 1,
            "id": "minimal",
            "name": "Item",
            "version": "1",
            "module": "module.wasm",
            "capabilities": [],
            "entrypoints": []
        }))
        .expect("serialize manifest")
        .replace('\n', "\r\n");
        let mut bytes = b"\xef\xbb\xbf".to_vec();
        bytes.extend_from_slice(manifest.as_bytes());
        fs::write(extension_dir.join("manifest.json"), bytes).expect("write manifest");

        let parsed = load_manifest(&extension_dir).expect("load CRLF manifest with BOM");
        assert_eq!(parsed.id, "minimal");
    }

    #[test]
    fn manifest_diagnostics_follow_the_declared_priority() {
        let temp = tempdir().expect("create temporary extension root");
        let extension_dir = temp.path().join("priority");
        fs::create_dir_all(&extension_dir).expect("create extension folder");
        let mut manifest = json!({
            "manifest_version": 2,
            "id": "other",
            "name": "Item",
            "version": "1",
            "module": "../module.wasm",
            "capabilities": ["not_known"],
            "entrypoints": [{ "name": "run_item", "kind": "view", "title": "Run item" }],
            "extra": true
        });

        assert_eq!(
            load_inline(&extension_dir, &manifest).unwrap_err().code,
            "extension.manifest_version"
        );
        manifest["manifest_version"] = json!(1);
        assert_eq!(
            load_inline(&extension_dir, &manifest).unwrap_err().code,
            "extension.manifest_invalid"
        );
        manifest.as_object_mut().unwrap().remove("extra");
        assert_eq!(
            load_inline(&extension_dir, &manifest).unwrap_err().code,
            "extension.id_mismatch"
        );
        manifest["id"] = json!("priority");
        assert_eq!(
            load_inline(&extension_dir, &manifest).unwrap_err().code,
            "extension.bad_module_path"
        );
        manifest["module"] = json!("module.wasm");
        fs::write(extension_dir.join("module.wasm"), []).expect("create module path");
        assert_eq!(
            load_inline(&extension_dir, &manifest).unwrap_err().code,
            "extension.unknown_capability"
        );
        manifest["capabilities"] = json!([]);
        assert_eq!(
            load_inline(&extension_dir, &manifest).unwrap_err().code,
            "extension.unsupported_kind"
        );
        manifest["entrypoints"][0]["kind"] = json!("command");
        assert_eq!(
            load_inline(&extension_dir, &manifest).unwrap_err().code,
            "extension.kind_without_capability"
        );
    }

    #[test]
    fn manifest_limits_accept_both_inclusive_bounds() {
        let temp = tempdir().expect("create temporary extension root");
        for (id, values, expected) in [
            (
                "limits-min",
                json!({ "memory_mib": 1, "fuel": 1, "timeout_ms": 1 }),
                Limits {
                    memory_mib: Some(1),
                    fuel: Some(1),
                    timeout_ms: Some(1),
                },
            ),
            (
                "limits-max",
                json!({ "memory_mib": 32, "fuel": 5000000, "timeout_ms": 250 }),
                Limits {
                    memory_mib: Some(32),
                    fuel: Some(5_000_000),
                    timeout_ms: Some(250),
                },
            ),
        ] {
            let extension_dir = temp.path().join(id);
            fs::create_dir_all(&extension_dir).expect("create extension folder");
            fs::write(extension_dir.join("module.wasm"), []).expect("create module path");
            let manifest = json!({
                "manifest_version": 1,
                "id": id,
                "name": "Item",
                "version": "1",
                "module": "module.wasm",
                "capabilities": [],
                "entrypoints": [],
                "limits": values
            });
            let parsed = load_inline(&extension_dir, &manifest).expect("limits within bounds");
            assert_eq!(parsed.limits, Some(expected));
        }
    }

    #[test]
    fn manifest_limits_reject_zero() {
        let temp = tempdir().expect("create temporary extension root");
        let extension_dir = temp.path().join("limits-zero");
        fs::create_dir_all(&extension_dir).expect("create extension folder");
        fs::write(extension_dir.join("module.wasm"), []).expect("create module path");
        let manifest = json!({
            "manifest_version": 1,
            "id": "limits-zero",
            "name": "Item",
            "version": "1",
            "module": "module.wasm",
            "capabilities": [],
            "entrypoints": [],
            "limits": { "memory_mib": 0, "fuel": 0, "timeout_ms": 0 }
        });

        assert_eq!(
            load_inline(&extension_dir, &manifest).unwrap_err().code,
            "extension.manifest_invalid"
        );
    }

    #[test]
    fn manifest_name_length_counts_unicode_characters() {
        let temp = tempdir().expect("create temporary extension root");
        let extension_dir = temp.path().join("unicode-name");
        fs::create_dir_all(&extension_dir).expect("create extension folder");
        fs::write(extension_dir.join("module.wasm"), []).expect("create module path");
        let mut manifest = json!({
            "manifest_version": 1,
            "id": "unicode-name",
            "name": "Item",
            "version": "1",
            "module": "module.wasm",
            "capabilities": [],
            "entrypoints": []
        });

        manifest["name"] = json!("🧪".repeat(80));
        assert!(load_inline(&extension_dir, &manifest).is_ok());
        manifest["name"] = json!("🧪".repeat(81));
        assert_eq!(
            load_inline(&extension_dir, &manifest).unwrap_err().code,
            "extension.manifest_invalid"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_module_is_a_bad_module_path() {
        use std::os::unix::fs::symlink;

        let temp = tempdir().expect("create temporary extension root");
        let extension_dir = temp.path().join("minimal");
        fs::create_dir_all(&extension_dir).expect("create extension folder");
        fs::write(extension_dir.join("manifest.json"), br#"{"manifest_version":1,"id":"minimal","name":"Item","version":"1","module":"module.wasm","capabilities":[],"entrypoints":[]}"#).expect("write manifest");
        fs::write(extension_dir.join("actual.wasm"), []).expect("create target module");
        symlink("actual.wasm", extension_dir.join("module.wasm")).expect("symlink module");

        let diagnostic = load_manifest(&extension_dir).unwrap_err();
        assert_eq!(diagnostic.code, "extension.bad_module_path");
    }

    #[cfg(unix)]
    #[test]
    fn a_module_reached_through_a_symlinked_subdirectory_is_bad() {
        use std::os::unix::fs::symlink;

        let temp = tempdir().expect("create temporary extension root");
        let extension_dir = temp.path().join("minimal");
        let target_dir = temp.path().join("module-storage");
        fs::create_dir_all(&extension_dir).expect("create extension folder");
        fs::create_dir_all(&target_dir).expect("create module target folder");
        fs::write(
            extension_dir.join("manifest.json"),
            br#"{"manifest_version":1,"id":"minimal","name":"Item","version":"1","module":"nested/module.wasm","capabilities":[],"entrypoints":[]}"#,
        )
        .expect("write manifest");
        fs::write(target_dir.join("module.wasm"), []).expect("write module");
        symlink(&target_dir, extension_dir.join("nested")).expect("symlink module folder");

        let diagnostic = load_manifest(&extension_dir).unwrap_err();
        assert_eq!(diagnostic.code, "extension.bad_module_path");
    }

    #[cfg(unix)]
    #[test]
    fn a_module_reached_through_a_symlinked_extensions_directory_is_bad() {
        use std::os::unix::fs::symlink;

        let temp = tempdir().expect("create temporary vault");
        let vault_extensions = temp.path().join("vault/.notes-app/extensions");
        let target_extensions = temp.path().join("extension-storage");
        let target_extension = target_extensions.join("item");
        fs::create_dir_all(vault_extensions.parent().unwrap()).expect("create app state folder");
        fs::create_dir_all(&target_extension).expect("create extension folder");
        fs::write(
            target_extension.join("manifest.json"),
            br#"{"manifest_version":1,"id":"item","name":"Item","version":"1","module":"module.wasm","capabilities":[],"entrypoints":[]}"#,
        )
        .expect("write manifest");
        fs::write(target_extension.join("module.wasm"), []).expect("write module");
        symlink(&target_extensions, &vault_extensions).expect("symlink extensions folder");

        let diagnostic = load_manifest(&vault_extensions.join("item")).unwrap_err();
        assert_eq!(diagnostic.code, "extension.bad_module_path");
    }

    #[cfg(unix)]
    #[test]
    fn a_module_reached_through_a_symlinked_notes_app_directory_is_bad() {
        use std::os::unix::fs::symlink;

        let temp = tempdir().expect("create temporary vault");
        let vault = temp.path().join("vault");
        let vault_notes_app = vault.join(".notes-app");
        let target_notes_app = temp.path().join("extension-storage");
        let target_extension = target_notes_app.join("extensions/item");
        fs::create_dir_all(&vault).expect("create vault folder");
        fs::create_dir_all(&target_extension).expect("create extension folder");
        fs::write(
            target_extension.join("manifest.json"),
            br#"{"manifest_version":1,"id":"item","name":"Item","version":"1","module":"module.wasm","capabilities":[],"entrypoints":[]}"#,
        )
        .expect("write manifest");
        fs::write(target_extension.join("module.wasm"), []).expect("write module");
        symlink(&target_notes_app, &vault_notes_app).expect("symlink app state folder");

        let diagnostic = load_manifest(&vault_notes_app.join("extensions/item")).unwrap_err();
        assert_eq!(diagnostic.code, "extension.bad_module_path");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_manifest_is_invalid() {
        use std::os::unix::fs::symlink;

        let temp = tempdir().expect("create temporary extension root");
        let extension_dir = temp.path().join("minimal");
        fs::create_dir_all(&extension_dir).expect("create extension folder");
        fs::write(
            temp.path().join("manifest-source.json"),
            br#"{"manifest_version":1,"id":"minimal","name":"Item","version":"1","module":"module.wasm","capabilities":[],"entrypoints":[]}"#,
        )
        .expect("write source manifest");
        symlink(
            temp.path().join("manifest-source.json"),
            extension_dir.join("manifest.json"),
        )
        .expect("symlink manifest");

        assert_eq!(
            load_manifest(&extension_dir).unwrap_err().code,
            "extension.manifest_invalid"
        );
    }

    /// REQ-EXT-05: what a call costs without pooling. The numbers are read with `--release -- --nocapture`.
    #[test]
    #[cfg(unix)]
    fn a_thousand_calls_record_memory_and_cpu() {
        // Resident memory in KiB and CPU time, as `ps` prints them.
        let used = || {
            let out = std::process::Command::new("ps")
                .args(["-o", "rss=,time=", "-p", &std::process::id().to_string()])
                .output()
                .expect("run ps");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let (_temp, extension_dir) = copy_case_to_temp("example-ext");
        let manifest = load_manifest(&extension_dir).expect("read fixture manifest");
        let wasm = fs::read(extension_dir.join(&manifest.module)).expect("read fixture module");
        let runtime = ExtensionRuntime::new(&manifest, &wasm).expect("load fixture module");
        let entrypoint = &manifest.entrypoints[0].name;
        let before = used();
        let started = std::time::Instant::now();
        // A call on a loaded machine can pass the wall-clock limit, which is not what is measured.
        let mut late = 0;
        for _ in 0..1_000 {
            if let Err(error) = runtime.invoke(entrypoint, b"{}") {
                assert_eq!(error.code, "extension.timeout", "{error:?}");
                late += 1;
            }
        }
        eprintln!(
            "1000 calls ({late} over the time limit) in {:?}; rss KiB and CPU time before: {before}; after: {}",
            started.elapsed(),
            used()
        );
    }
}
