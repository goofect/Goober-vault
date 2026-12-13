use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use notes_core::keymap::KeymapFile;
use serde_json::{Map, Value, json};

mod runtime;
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
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use serde::Deserialize;
    use serde_json::Value;
    use tempfile::tempdir;

    use super::{
        Capability, Entrypoint, EntrypointKind, ExtensionDiagnostic, ExtensionManifest,
        ExtensionRuntime, Limits, load_manifest,
    };
    use serde_json::json;

    #[derive(Deserialize)]
    struct Fixture {
        case: String,
        expect: String,
        note: String,
    }

    fn fixtures_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/extensions")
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
                    timeout_ms: Some(1),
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
        permissions.set_mode(0);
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
}
