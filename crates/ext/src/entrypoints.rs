use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::fs::Metadata;

#[cfg(unix)]
use rustix::fs::{AtFlags, Dir, Mode, OFlags, mkdirat, openat, statat, unlinkat};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
#[cfg(windows)]
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
#[cfg(unix)]
use std::path::Component;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Capability, Entrypoint, EntrypointKind, ExtensionDiagnostic};

const MAX_RESULT_BYTES: usize = 1_048_576;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "result", rename_all = "snake_case")]
pub enum EntrypointResult {
    Command(CommandResult),
    Importer(ImporterResult),
    Exporter(ExporterResult),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patches: Option<Vec<NotePatchRequest>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotePatchRequest {
    pub note_id: String,
    pub expected_rev: String,
    pub ops: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum NotePatchOutcome {
    Saved(Value),
    Conflict(Value),
}

/// Command patches have one path to application: the host's revision-checked `note.patch` API.
pub trait NotePatchHost {
    fn note_patch(&mut self, request: &NotePatchRequest) -> NotePatchOutcome;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImporterResult {
    pub notes: Vec<ImportedNote>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportedNote {
    pub path: String,
    pub markdown: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedImport {
    pub path: String,
    pub markdown: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExporterResult {
    pub files: Vec<ExportedFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportedFile {
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandRegistration {
    pub id: String,
    pub title: String,
    pub category: Option<String>,
    pub when: Option<String>,
}

/// Validates the result shape for the manifest-declared kind before the host uses it.
pub fn validate_entrypoint_result(
    entrypoint: &Entrypoint,
    capabilities: &[Capability],
    bytes: &[u8],
) -> Result<EntrypointResult, ExtensionDiagnostic> {
    if bytes.len() > MAX_RESULT_BYTES {
        return Err(bad_result("The result exceeds the 1 MiB limit."));
    }
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| bad_result("The result is not valid UTF-8 JSON."))?;
    let object = value
        .as_object()
        .ok_or_else(|| bad_result("The result must be a JSON object."))?;

    match entrypoint.kind {
        EntrypointKind::Command => {
            reject_unknown_fields(object, &["message", "patches"])?;
            let message = match object.get("message") {
                Some(value) => Some(
                    value
                        .as_str()
                        .ok_or_else(|| bad_result("command.message must be a string."))?
                        .to_owned(),
                ),
                None => None,
            };
            let patches = match object.get("patches") {
                Some(value) => {
                    if !capabilities.contains(&Capability::ProposePatches) {
                        return Err(diagnostic(
                            "extension.capability_denied",
                            "The command returned patches without the propose_patches capability.",
                        ));
                    }
                    let values = value
                        .as_array()
                        .ok_or_else(|| bad_result("command.patches must be an array."))?;
                    Some(
                        values
                            .iter()
                            .map(parse_note_patch)
                            .collect::<Result<Vec<_>, _>>()?,
                    )
                }
                None => None,
            };
            Ok(EntrypointResult::Command(CommandResult {
                message,
                patches,
            }))
        }
        EntrypointKind::Importer => {
            reject_unknown_fields(object, &["notes"])?;
            let notes = object
                .get("notes")
                .and_then(Value::as_array)
                .ok_or_else(|| bad_result("importer.notes must be an array."))?
                .iter()
                .map(parse_imported_note)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(EntrypointResult::Importer(ImporterResult { notes }))
        }
        EntrypointKind::Exporter => {
            reject_unknown_fields(object, &["files"])?;
            let extension = entrypoint
                .produces
                .as_deref()
                .ok_or_else(|| bad_result("The exporter has no declared output extension."))?;
            let files = object
                .get("files")
                .and_then(Value::as_array)
                .ok_or_else(|| bad_result("exporter.files must be an array."))?
                .iter()
                .map(|value| parse_exported_file(value, extension))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(EntrypointResult::Exporter(ExporterResult { files }))
        }
    }
}

/// Validates a host-created invocation payload against its declared kind.
pub fn validate_entrypoint_payload(
    entrypoint: &Entrypoint,
    bytes: &[u8],
) -> Result<(), ExtensionDiagnostic> {
    if bytes.len() > MAX_RESULT_BYTES {
        return Err(bad_request(
            "The invocation payload exceeds the 1 MiB limit.",
        ));
    }
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| bad_request("The invocation payload is not valid UTF-8 JSON."))?;
    let object = value
        .as_object()
        .ok_or_else(|| bad_request("The invocation payload must be a JSON object."))?;
    match entrypoint.kind {
        EntrypointKind::Command => {
            reject_unknown_payload_fields(object, &["note"])?;
            if object
                .get("note")
                .is_some_and(|note| note.as_str().is_none_or(str::is_empty))
            {
                return Err(bad_request("command.note must be a non-empty string."));
            }
        }
        EntrypointKind::Importer => {
            reject_unknown_payload_fields(object, &["name", "text"])?;
            let name = required_nonempty_string(object, "name").map_err(as_bad_request)?;
            validate_importer_name(entrypoint, &name)?;
            if object.get("text").and_then(Value::as_str).is_none() {
                return Err(bad_request("importer.text must be a string."));
            }
        }
        EntrypointKind::Exporter => {
            reject_unknown_payload_fields(object, &["note"])?;
            required_nonempty_string(object, "note").map_err(as_bad_request)?;
        }
    }
    Ok(())
}

/// Reads one user-selected importer file after checking its type and size, then creates the
/// kind-specific JSON payload. Only declared extensions with valid UTF-8 contents are offered.
pub fn read_importer_payload(
    entrypoint: &Entrypoint,
    path: &Path,
) -> Result<Vec<u8>, ExtensionDiagnostic> {
    if entrypoint.kind != EntrypointKind::Importer {
        return Err(bad_request("Only importer entrypoints accept files."));
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| bad_request("The selected file name is invalid."))?;
    validate_importer_name(entrypoint, name)?;
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| bad_request(format!("Could not inspect the selected file: {error}")))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(bad_request(
            "The selected importer input must be a regular file.",
        ));
    }
    if metadata.len() > MAX_RESULT_BYTES as u64 {
        return Err(bad_request(
            "The selected file exceeds the 1 MiB payload limit.",
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    File::open(path)
        .map_err(|error| bad_request(format!("Could not read the selected file: {error}")))?
        .take(MAX_RESULT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| bad_request(format!("Could not read the selected file: {error}")))?;
    if bytes.len() > MAX_RESULT_BYTES {
        return Err(bad_request(
            "The selected file exceeds the 1 MiB payload limit.",
        ));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| bad_request("The selected importer file is not valid UTF-8."))?;
    let payload = serde_json::to_vec(&json!({ "name": name, "text": text }))
        .map_err(|error| bad_request(format!("Could not encode importer payload: {error}")))?;
    validate_entrypoint_payload(entrypoint, &payload)?;
    Ok(payload)
}

/// Converts a command entrypoint into the W1 registry descriptor.
pub fn command_registration(
    extension_id: &str,
    entrypoint: &Entrypoint,
) -> Option<CommandRegistration> {
    (entrypoint.kind == EntrypointKind::Command).then(|| CommandRegistration {
        id: format!("ext.{extension_id}.{}", entrypoint.name),
        title: entrypoint.title.clone(),
        category: entrypoint.category.clone(),
        when: entrypoint.when.clone(),
    })
}

/// Leaves the confirmation decision to the host and forwards confirmed requests only to
/// `note.patch`, where each `expected_rev` is checked against the current note revision.
pub fn apply_command_patches(
    result: &CommandResult,
    confirmed: bool,
    host: &mut impl NotePatchHost,
) -> Vec<NotePatchOutcome> {
    if !confirmed {
        return Vec::new();
    }
    result
        .patches
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|patch| host.note_patch(patch))
        .collect()
}

/// Builds the confirmation list with the 4.6 imported-name collision rule applied.
pub fn plan_importer(
    vault_root: &Path,
    result: &ImporterResult,
) -> Result<Vec<PlannedImport>, ExtensionDiagnostic> {
    let root = fs::canonicalize(vault_root)
        .map_err(|error| bad_result(format!("The vault folder is unavailable: {error}")))?;
    if !root.is_dir() {
        return Err(bad_result("The vault folder is not a directory."));
    }
    let mut claimed = HashSet::new();
    let mut plan = Vec::with_capacity(result.notes.len());
    for note in &result.notes {
        validate_import_path(&note.path)?;
        check_import_parent(&root, &note.path)?;
        let path = free_import_path(&root, &note.path, &claimed)?;
        claimed.insert(path.to_lowercase());
        plan.push(PlannedImport {
            path,
            markdown: note.markdown.clone(),
        });
    }
    validate_import_paths(
        &plan
            .iter()
            .map(|note| note.path.clone())
            .collect::<Vec<_>>(),
    )?;
    Ok(plan)
}

/// Writes a confirmed import plan without replacing an existing file. If the destination
/// changed after confirmation, the write fails and the caller can show a refreshed list.
pub fn apply_importer_plan(
    vault_root: &Path,
    plan: &[PlannedImport],
    confirmed: bool,
) -> Result<Vec<String>, ExtensionDiagnostic> {
    apply_importer_plan_with_writer(vault_root, plan, confirmed, |file, note| {
        file.write_all(note.markdown.as_bytes())?;
        file.sync_all()
    })
}

fn apply_importer_plan_with_writer(
    vault_root: &Path,
    plan: &[PlannedImport],
    confirmed: bool,
    mut write_note: impl FnMut(&mut File, &PlannedImport) -> io::Result<()>,
) -> Result<Vec<String>, ExtensionDiagnostic> {
    if !confirmed {
        return Ok(Vec::new());
    }
    let root = fs::canonicalize(vault_root)
        .map_err(|error| bad_result(format!("The vault folder is unavailable: {error}")))?;
    let paths = plan
        .iter()
        .map(|note| note.path.clone())
        .collect::<Vec<_>>();
    validate_import_paths(&paths)?;
    let root_directory = open_import_root(&root)
        .map_err(|error| bad_result(format!("Could not open the vault folder: {error}")))?;
    for note in plan {
        validate_import_path(&note.path)?;
        let parent = open_import_parent(&root_directory, &note.path)
            .map_err(|error| bad_result(format!("Could not inspect import path: {error}")))?;
        if let Some(parent) = parent
            && import_parent_has_name(&parent, import_file_name(&note.path))
                .map_err(|error| bad_result(format!("Could not inspect import folder: {error}")))?
        {
            return Err(bad_result(format!(
                "The import path '{}' changed after confirmation.",
                note.path
            )));
        }
    }

    let mut created_files = Vec::with_capacity(plan.len());
    let mut created_directories = Vec::new();
    let apply_result = (|| {
        for note in plan {
            let parent =
                create_import_parent(&root_directory, &note.path, &mut created_directories)
                    .map_err(|error| {
                        bad_result(format!(
                            "Could not create import folder for '{}': {error}",
                            note.path
                        ))
                    })?;
            let name = import_file_name(&note.path);
            if import_parent_has_name(&parent, name)
                .map_err(|error| bad_result(format!("Could not inspect import folder: {error}")))?
            {
                return Err(bad_result(format!(
                    "The import path '{}' changed after confirmation.",
                    note.path
                )));
            }
            let cleanup_parent = clone_import_directory(&parent).map_err(|error| {
                bad_result(format!("Could not protect '{}': {error}", note.path))
            })?;
            let file = create_import_file(&parent, name).map_err(|error| {
                bad_result(format!("Could not create '{}': {error}", note.path))
            })?;
            let identity = match import_file_identity(&file) {
                Ok(identity) => identity,
                Err(error) => {
                    // Just created and still empty, and rollback cannot know it yet.
                    remove_new_file(&parent, name);
                    return Err(bad_result(format!(
                        "Could not inspect '{}': {error}",
                        note.path
                    )));
                }
            };
            let created = CreatedImport {
                parent: cleanup_parent,
                name: name.to_owned(),
                identity,
                expected: note.markdown.as_bytes().to_vec(),
                written: false,
                file,
            };
            created_files.push(created);
            write_note(
                &mut created_files.last_mut().expect("just pushed import").file,
                note,
            )
            .map_err(|error| bad_result(format!("Could not write '{}': {error}", note.path)))?;
            created_files
                .last_mut()
                .expect("just pushed import")
                .written = true;
        }
        Ok(())
    })();
    if let Err(error) = apply_result {
        rollback_import(&mut created_files, &mut created_directories);
        return Err(error);
    }
    Ok(paths)
}

struct ImportDirectory {
    path: PathBuf,
    #[cfg(unix)]
    handle: File,
    #[cfg(windows)]
    handles: Vec<File>,
}

struct CreatedImport {
    parent: ImportDirectory,
    name: String,
    identity: ImportFileIdentity,
    expected: Vec<u8>,
    written: bool,
    file: File,
}

struct CreatedImportDirectory {
    parent: ImportDirectory,
    _directory: ImportDirectory,
    name: std::ffi::OsString,
    identity: ImportFileIdentity,
}

#[cfg(unix)]
#[derive(PartialEq)]
struct ImportFileIdentity {
    device: u64,
    inode: u64,
}

#[cfg(windows)]
#[derive(PartialEq)]
struct ImportFileIdentity {
    volume: u32,
    index: u64,
}

fn import_file_name(path: &str) -> &str {
    path.rsplit('/')
        .next()
        .expect("validated import path has a name")
}

fn open_import_parent(root: &ImportDirectory, path: &str) -> io::Result<Option<ImportDirectory>> {
    let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
    let mut current = clone_import_directory(root)?;
    for component in parent.split('/').filter(|component| !component.is_empty()) {
        match open_import_child(&current, component.as_ref()) {
            Ok(child) => current = child,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        }
    }
    Ok(Some(current))
}

fn create_import_parent(
    root: &ImportDirectory,
    path: &str,
    created: &mut Vec<CreatedImportDirectory>,
) -> io::Result<ImportDirectory> {
    let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
    let mut current = clone_import_directory(root)?;
    for component in parent.split('/').filter(|component| !component.is_empty()) {
        match open_import_child(&current, component.as_ref()) {
            Ok(child) => current = child,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                match create_import_directory(&current, component.as_ref()) {
                    Ok(()) => {
                        let child = open_import_child(&current, component.as_ref())?;
                        created.push(CreatedImportDirectory {
                            parent: clone_import_directory(&current)?,
                            _directory: clone_import_directory(&child)?,
                            name: component.into(),
                            identity: import_directory_identity(&child)?,
                        });
                        current = child;
                    }
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        current = open_import_child(&current, component.as_ref())?;
                    }
                    Err(error) => return Err(error),
                }
            }
            Err(error) => return Err(error),
        }
    }
    Ok(current)
}

fn rollback_import(files: &mut [CreatedImport], directories: &mut [CreatedImportDirectory]) {
    for file in files.iter_mut().rev() {
        remove_created_file(file);
    }
    #[cfg(windows)]
    {
        for file in files {
            file.parent.handles.clear();
        }
        for directory in directories.iter_mut() {
            directory.parent.handles.clear();
            directory._directory.handles.clear();
        }
    }
    for directory in directories.iter().rev() {
        remove_created_directory(directory);
    }
}

#[cfg(unix)]
fn open_import_root(root: &Path) -> io::Result<ImportDirectory> {
    let mut current = ImportDirectory {
        path: PathBuf::from("/"),
        handle: File::open("/")?,
    };
    for component in root.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(name) => current = open_import_child(&current, name)?,
            _ => return Err(io::Error::other("vault path is not canonical")),
        }
    }
    Ok(current)
}

#[cfg(windows)]
fn open_import_root(root: &Path) -> io::Result<ImportDirectory> {
    let mut ancestors = root.ancestors().map(Path::to_path_buf).collect::<Vec<_>>();
    ancestors.reverse();
    let mut handles = Vec::with_capacity(ancestors.len());
    for path in ancestors {
        handles.push(open_locked_import_directory(&path)?);
    }
    Ok(ImportDirectory {
        path: root.to_path_buf(),
        handles,
    })
}

#[cfg(unix)]
fn clone_import_directory(directory: &ImportDirectory) -> io::Result<ImportDirectory> {
    Ok(ImportDirectory {
        path: directory.path.clone(),
        handle: directory.handle.try_clone()?,
    })
}

#[cfg(windows)]
fn clone_import_directory(directory: &ImportDirectory) -> io::Result<ImportDirectory> {
    Ok(ImportDirectory {
        path: directory.path.clone(),
        handles: directory
            .handles
            .iter()
            .map(File::try_clone)
            .collect::<io::Result<Vec<_>>>()?,
    })
}

#[cfg(unix)]
fn open_import_child(
    parent: &ImportDirectory,
    name: &std::ffi::OsStr,
) -> io::Result<ImportDirectory> {
    let handle = openat(
        &parent.handle,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map(File::from)
    .map_err(io::Error::from)?;
    Ok(ImportDirectory {
        path: parent.path.join(name),
        handle,
    })
}

#[cfg(windows)]
fn open_import_child(
    parent: &ImportDirectory,
    name: &std::ffi::OsStr,
) -> io::Result<ImportDirectory> {
    let path = parent.path.join(name);
    let mut child = clone_import_directory(parent)?;
    child.handles.push(open_locked_import_directory(&path)?);
    child.path = path;
    Ok(child)
}

#[cfg(unix)]
fn create_import_directory(parent: &ImportDirectory, name: &std::ffi::OsStr) -> io::Result<()> {
    mkdirat(&parent.handle, name, Mode::from_raw_mode(0o755)).map_err(io::Error::from)
}

#[cfg(windows)]
fn create_import_directory(parent: &ImportDirectory, name: &std::ffi::OsStr) -> io::Result<()> {
    fs::create_dir(parent.path.join(name))
}

#[cfg(unix)]
fn create_import_file(parent: &ImportDirectory, name: &str) -> io::Result<File> {
    openat(
        &parent.handle,
        name,
        OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o666),
    )
    .map(File::from)
    .map_err(io::Error::from)
}

#[cfg(windows)]
fn create_import_file(parent: &ImportDirectory, name: &str) -> io::Result<File> {
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_DELETE: u32 = 0x0000_0004;

    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE);
    options.open(parent.path.join(name))
}

#[cfg(unix)]
fn remove_new_file(parent: &ImportDirectory, name: &str) {
    let _ = unlinkat(&parent.handle, name, AtFlags::empty());
}

#[cfg(windows)]
fn remove_new_file(parent: &ImportDirectory, name: &str) {
    let _ = fs::remove_file(parent.path.join(name));
}

#[cfg(windows)]
fn open_locked_import_directory(path: &Path) -> io::Result<File> {
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;

    let mut options = OpenOptions::new();
    options
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
    let directory = options.open(path)?;
    let metadata = directory.metadata()?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "import path traverses a reparse point or non-directory",
        ));
    }
    Ok(directory)
}

#[cfg(unix)]
fn import_parent_has_name(parent: &ImportDirectory, name: &str) -> io::Result<bool> {
    for entry in Dir::read_from(&parent.handle)? {
        let entry = entry.map_err(io::Error::from)?;
        if entry
            .file_name()
            .to_str()
            .is_ok_and(|existing| existing.eq_ignore_ascii_case(name))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(windows)]
fn import_parent_has_name(parent: &ImportDirectory, name: &str) -> io::Result<bool> {
    for entry in fs::read_dir(&parent.path)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|existing| existing.eq_ignore_ascii_case(name))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(unix)]
fn import_file_identity(file: &File) -> io::Result<ImportFileIdentity> {
    import_metadata_identity(&file.metadata()?)
}

#[cfg(windows)]
fn import_file_identity(file: &File) -> io::Result<ImportFileIdentity> {
    let (volume, index) = notes_core::windows_file_id(file)?;
    Ok(ImportFileIdentity { volume, index })
}

/// The identity of what `path` names now, without following a link.
#[cfg(windows)]
fn import_path_identity(path: &Path) -> io::Result<ImportFileIdentity> {
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

    // No access is asked for, so this opens beside the handle that wrote the file.
    let handle = OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    import_file_identity(&handle)
}

fn import_directory_identity(directory: &ImportDirectory) -> io::Result<ImportFileIdentity> {
    #[cfg(unix)]
    {
        import_file_identity(&directory.handle)
    }
    #[cfg(windows)]
    {
        import_file_identity(
            directory
                .handles
                .last()
                .expect("opened import directory has a handle"),
        )
    }
}

#[cfg(unix)]
fn import_metadata_identity(metadata: &Metadata) -> io::Result<ImportFileIdentity> {
    Ok(ImportFileIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
    })
}

#[cfg(unix)]
fn remove_created_file(file: &mut CreatedImport) {
    if imported_contents_match(file)
        && entry_matches_identity(&file.parent, file.name.as_ref(), &file.identity)
    {
        let _ = unlinkat(&file.parent.handle, file.name.as_str(), AtFlags::empty());
    }
}

#[cfg(windows)]
fn remove_created_file(file: &mut CreatedImport) {
    let path = file.parent.path.join(&file.name);
    if imported_contents_match(file)
        && import_path_identity(&path).is_ok_and(|identity| identity == file.identity)
    {
        let _ = fs::remove_file(path);
    }
}

fn imported_contents_match(file: &mut CreatedImport) -> bool {
    if file.file.seek(SeekFrom::Start(0)).is_err() {
        return false;
    }
    let mut contents = Vec::new();
    if file.file.read_to_end(&mut contents).is_err() {
        return false;
    }
    if file.written {
        contents == file.expected
    } else {
        file.expected.starts_with(&contents)
    }
}

#[cfg(unix)]
fn remove_created_directory(directory: &CreatedImportDirectory) {
    if entry_matches_identity(&directory.parent, &directory.name, &directory.identity) {
        let _ = unlinkat(
            &directory.parent.handle,
            &directory.name,
            AtFlags::REMOVEDIR,
        );
    }
}

#[cfg(windows)]
fn remove_created_directory(directory: &CreatedImportDirectory) {
    let path = directory.parent.path.join(&directory.name);
    if import_path_identity(&path).is_ok_and(|identity| identity == directory.identity) {
        let _ = fs::remove_dir(path);
    }
}

#[cfg(unix)]
// `st_dev` is i32 on macOS and u64 on Linux, so the cast is needed on only one.
#[allow(clippy::unnecessary_cast)]
fn entry_matches_identity(
    parent: &ImportDirectory,
    name: &std::ffi::OsStr,
    identity: &ImportFileIdentity,
) -> bool {
    statat(&parent.handle, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|metadata| {
        metadata.st_dev as u64 == identity.device && metadata.st_ino == identity.inode
    })
}

/// Writes exporter files into the folder selected by the user and refuses any folder
/// inside the vault. Existing files are never overwritten.
pub fn write_exports(
    vault_root: &Path,
    picked_folder: &Path,
    result: &ExporterResult,
    extension: &str,
) -> Result<(), ExtensionDiagnostic> {
    let vault = fs::canonicalize(vault_root)
        .map_err(|error| bad_result(format!("The vault folder is unavailable: {error}")))?;
    let destination = fs::canonicalize(picked_folder)
        .map_err(|error| bad_result(format!("The selected folder is unavailable: {error}")))?;
    if !destination.is_dir() || destination.starts_with(&vault) {
        return Err(bad_result(
            "Export folder must be a directory outside the vault.",
        ));
    }
    let mut names = HashSet::new();
    for file in &result.files {
        validate_export_name(&file.name)?;
        if Path::new(&file.name)
            .extension()
            .and_then(|value| value.to_str())
            != Some(extension)
        {
            return Err(bad_result(format!(
                "Export file '{}' must use the declared .{extension} extension.",
                file.name
            )));
        }
        if !names.insert(file.name.to_lowercase()) {
            return Err(bad_result(format!(
                "Exporter result repeats the file name '{}'.",
                file.name
            )));
        }
        if directory_has_case_insensitive_name(&destination, &file.name)? {
            return Err(bad_result(format!(
                "Export file '{}' already exists.",
                file.name
            )));
        }
    }
    for file in &result.files {
        let path = destination.join(&file.name);
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| bad_result(format!("Could not create '{}': {error}", file.name)))?;
        output
            .write_all(file.text.as_bytes())
            .and_then(|()| output.sync_all())
            .map_err(|error| bad_result(format!("Could not write '{}': {error}", file.name)))?;
    }
    Ok(())
}

fn parse_note_patch(value: &Value) -> Result<NotePatchRequest, ExtensionDiagnostic> {
    let object = value
        .as_object()
        .ok_or_else(|| bad_result("Each command patch must be an object."))?;
    reject_unknown_fields(object, &["note_id", "expected_rev", "ops"])?;
    let note_id = required_nonempty_string(object, "note_id")?;
    let expected_rev = required_nonempty_string(object, "expected_rev")?;
    let ops = object
        .get("ops")
        .and_then(Value::as_array)
        .ok_or_else(|| bad_result("Each command patch needs an ops array."))?;
    if ops.iter().any(|operation| !operation.is_object()) {
        return Err(bad_result(
            "Each command patch operation must be an object.",
        ));
    }
    Ok(NotePatchRequest {
        note_id,
        expected_rev,
        ops: ops.clone(),
    })
}

fn parse_imported_note(value: &Value) -> Result<ImportedNote, ExtensionDiagnostic> {
    let object = value
        .as_object()
        .ok_or_else(|| bad_result("Each imported note must be an object."))?;
    reject_unknown_fields(object, &["path", "markdown"])?;
    let path = required_nonempty_string(object, "path")?;
    validate_import_path(&path)?;
    let markdown = object
        .get("markdown")
        .and_then(Value::as_str)
        .ok_or_else(|| bad_result("Each imported note needs a markdown string."))?
        .to_owned();
    Ok(ImportedNote { path, markdown })
}

fn parse_exported_file(
    value: &Value,
    extension: &str,
) -> Result<ExportedFile, ExtensionDiagnostic> {
    let object = value
        .as_object()
        .ok_or_else(|| bad_result("Each exported file must be an object."))?;
    reject_unknown_fields(object, &["name", "text"])?;
    let name = required_nonempty_string(object, "name")?;
    validate_export_name(&name)?;
    if Path::new(&name)
        .extension()
        .and_then(|value| value.to_str())
        != Some(extension)
    {
        return Err(bad_result(format!(
            "Export file '{}' must use the declared .{extension} extension.",
            name
        )));
    }
    let text = object
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| bad_result("Each exported file needs a text string."))?
        .to_owned();
    Ok(ExportedFile { name, text })
}

fn validate_import_path(path: &str) -> Result<(), ExtensionDiagnostic> {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains(['\\', ':', '\0'])
        || Path::new(path).extension().and_then(|ext| ext.to_str()) != Some("md")
    {
        return Err(bad_result(
            "Importer paths must be relative .md paths using '/' separators.",
        ));
    }
    for component in path.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            return Err(bad_result(
                "Importer paths cannot traverse outside the vault.",
            ));
        }
        // The indexer ignores every hidden name, so a note written under one would vanish from
        // the vault. No hidden name, such as another tool's folder, is special-cased (INV-DIR-01).
        if component.starts_with('.') {
            return Err(bad_result(
                "Importer paths cannot use hidden folders or names, such as .notes-app/.",
            ));
        }
    }
    Ok(())
}

fn validate_export_name(name: &str) -> Result<(), ExtensionDiagnostic> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', ':', '\0'])
        || Path::new(name).is_absolute()
        || name.chars().any(char::is_control)
    {
        return Err(bad_result("Exporter names must be plain file names."));
    }
    Ok(())
}

fn validate_importer_name(entrypoint: &Entrypoint, name: &str) -> Result<(), ExtensionDiagnostic> {
    if name.contains(['/', '\\', ':', '\0']) || Path::new(name).is_absolute() {
        return Err(bad_request(
            "Importer input names must be plain file names.",
        ));
    }
    let extension = Path::new(name)
        .extension()
        .and_then(|value| value.to_str())
        .ok_or_else(|| bad_request("Importer input has no file extension."))?;
    if !entrypoint.accepts.as_ref().is_some_and(|accepts| {
        accepts
            .iter()
            .any(|accepted| accepted.eq_ignore_ascii_case(extension))
    }) {
        return Err(bad_request(format!(
            "Importer does not accept .{extension} files."
        )));
    }
    Ok(())
}

fn reject_unknown_payload_fields(
    object: &serde_json::Map<String, Value>,
    allowed: &[&str],
) -> Result<(), ExtensionDiagnostic> {
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(bad_request(format!(
            "The invocation payload contains unsupported field '{key}'."
        )));
    }
    Ok(())
}

fn check_import_parent(root: &Path, path: &str) -> Result<(), ExtensionDiagnostic> {
    let parent = Path::new(path).parent().unwrap_or_else(|| Path::new(""));
    let mut current = root.to_path_buf();
    for component in parent.components() {
        current.push(component.as_os_str());
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(bad_result(
                    "Importer paths cannot traverse a symlink or file.",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) => {
                return Err(bad_result(format!(
                    "Could not inspect import path: {error}"
                )));
            }
        }
    }
    Ok(())
}

fn directory_has_case_insensitive_name(
    directory: &Path,
    name: &str,
) -> Result<bool, ExtensionDiagnostic> {
    match fs::read_dir(directory) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry
                    .map_err(|error| bad_result(format!("Could not inspect folder: {error}")))?;
                if entry
                    .file_name()
                    .to_str()
                    .is_some_and(|existing| existing.eq_ignore_ascii_case(name))
                {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(bad_result(format!("Could not inspect folder: {error}"))),
    }
}

fn validate_import_paths(paths: &[String]) -> Result<(), ExtensionDiagnostic> {
    struct Node {
        file: bool,
        children: HashMap<String, usize>,
    }

    let mut nodes = vec![Node {
        file: false,
        children: HashMap::new(),
    }];
    for path in paths {
        validate_import_path(path)?;
        let mut node = 0;
        for component in path.split('/') {
            if nodes[node].file {
                return Err(bad_result(
                    "An imported file path is also a parent folder for another result.",
                ));
            }
            let key = component.to_lowercase();
            node = if let Some(next) = nodes[node].children.get(&key).copied() {
                next
            } else {
                let next = nodes.len();
                nodes.push(Node {
                    file: false,
                    children: HashMap::new(),
                });
                nodes[node].children.insert(key, next);
                next
            };
        }
        if nodes[node].file || !nodes[node].children.is_empty() {
            return Err(bad_result("Importer results contain colliding file paths."));
        }
        nodes[node].file = true;
    }
    Ok(())
}

fn free_import_path(
    root: &Path,
    path: &str,
    claimed: &HashSet<String>,
) -> Result<String, ExtensionDiagnostic> {
    let path = Path::new(path);
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| bad_result("Importer path has no valid file name."))?;
    let directory = root.join(parent);
    let mut existing = HashSet::new();
    match fs::read_dir(&directory) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(|error| {
                    bad_result(format!("Could not inspect import folder: {error}"))
                })?;
                if let Some(name) = entry.file_name().to_str() {
                    existing.insert(name.to_lowercase());
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(bad_result(format!(
                "Could not inspect import folder: {error}"
            )));
        }
    }
    let is_free = |candidate: &str| {
        let relative = parent.join(candidate).to_string_lossy().replace('\\', "/");
        !existing.contains(&candidate.to_lowercase()) && !claimed.contains(&relative.to_lowercase())
    };
    if is_free(name) {
        return Ok(parent.join(name).to_string_lossy().replace('\\', "/"));
    }
    let file = Path::new(name);
    let stem = file
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    let extension = file
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    (2..)
        .map(|number| format!("{stem} (imported {number}).{extension}"))
        .find(|candidate| is_free(candidate))
        .map(|candidate| parent.join(candidate).to_string_lossy().replace('\\', "/"))
        .ok_or_else(|| bad_result("Could not find an available import path."))
}

fn required_nonempty_string(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<String, ExtensionDiagnostic> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| bad_result(format!("'{key}' must be a non-empty string.")))
}

fn reject_unknown_fields(
    object: &serde_json::Map<String, Value>,
    allowed: &[&str],
) -> Result<(), ExtensionDiagnostic> {
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(bad_result(format!(
            "The result contains unsupported field '{key}'."
        )));
    }
    Ok(())
}

fn bad_result(message: impl Into<String>) -> ExtensionDiagnostic {
    diagnostic("extension.bad_result", message)
}

fn bad_request(message: impl Into<String>) -> ExtensionDiagnostic {
    diagnostic("extension.bad_request", message)
}

fn as_bad_request(mut error: ExtensionDiagnostic) -> ExtensionDiagnostic {
    error.code = "extension.bad_request".into();
    error
}

fn diagnostic(code: &str, message: impl Into<String>) -> ExtensionDiagnostic {
    ExtensionDiagnostic {
        code: code.to_owned(),
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::{Arc, Barrier};
    use std::thread;

    use serde_json::{Value, json};
    use tempfile::tempdir;

    use crate::{Capability, Entrypoint, EntrypointKind, ExtensionDiagnostic};

    use super::{
        EntrypointResult, NotePatchHost, NotePatchOutcome, apply_command_patches,
        apply_importer_plan, command_registration, plan_importer, read_importer_payload,
        validate_entrypoint_payload, validate_entrypoint_result, write_exports,
    };

    fn entrypoint(kind: EntrypointKind, produces: Option<&str>) -> Entrypoint {
        Entrypoint {
            name: "run_item".into(),
            kind,
            title: "Run item".into(),
            export: "run_item".into(),
            category: (kind == EntrypointKind::Command).then(|| "Tools".into()),
            when: (kind == EntrypointKind::Command).then(|| "panel:editor && !dirty".into()),
            accepts: (kind == EntrypointKind::Importer).then(|| vec!["txt".into()]),
            produces: produces.map(str::to_owned),
        }
    }

    struct ConflictHost {
        calls: Vec<String>,
        current_revision: String,
    }

    impl NotePatchHost for ConflictHost {
        fn note_patch(&mut self, request: &super::NotePatchRequest) -> NotePatchOutcome {
            self.calls.push(request.expected_rev.clone());
            if request.expected_rev == self.current_revision {
                NotePatchOutcome::Saved(json!({ "outcome": "saved" }))
            } else {
                NotePatchOutcome::Conflict(json!({ "outcome": "conflict" }))
            }
        }
    }

    fn diagnostic(result: Result<EntrypointResult, ExtensionDiagnostic>) -> String {
        result.expect_err("invalid extension result").code
    }

    #[test]
    fn command_results_register_under_the_extension_id_and_apply_only_after_confirmation() {
        let entrypoint = entrypoint(EntrypointKind::Command, None);
        let capabilities = [Capability::RegisterCommand, Capability::ProposePatches];
        assert_eq!(
            command_registration("example-ext", &entrypoint).unwrap().id,
            "ext.example-ext.run_item"
        );
        let result = validate_entrypoint_result(
            &entrypoint,
            &capabilities,
            br#"{"message":"Ready","patches":[{"note_id":"item-id","expected_rev":"old-revision","ops":[{"kind":"task.toggle","block_id":"block-id"}]}]}"#,
        )
        .expect("valid command result");
        let EntrypointResult::Command(result) = result else {
            panic!("command result kind");
        };

        let mut host = ConflictHost {
            calls: Vec::new(),
            current_revision: "new-revision".into(),
        };
        assert!(apply_command_patches(&result, false, &mut host).is_empty());
        assert!(host.calls.is_empty(), "unconfirmed patches must not run");
        assert_eq!(
            apply_command_patches(&result, true, &mut host),
            [NotePatchOutcome::Conflict(json!({ "outcome": "conflict" }))]
        );
        assert_eq!(host.calls, ["old-revision"]);

        assert_eq!(
            diagnostic(validate_entrypoint_result(
                &entrypoint,
                &[Capability::RegisterCommand],
                br#"{"patches":[]}"#,
            )),
            "extension.capability_denied"
        );
    }

    #[test]
    fn importer_results_reject_reserved_paths_and_plan_collision_names_for_confirmation() {
        let entrypoint = entrypoint(EntrypointKind::Importer, None);
        let capabilities = [Capability::RegisterImporter];
        assert_eq!(
            diagnostic(validate_entrypoint_result(
                &entrypoint,
                &capabilities,
                br#"{"notes":[{"path":".notes-app/item.md","markdown":"blocked"}]}"#,
            )),
            "extension.bad_result"
        );
        assert_eq!(
            diagnostic(validate_entrypoint_result(
                &entrypoint,
                &capabilities,
                br#"{"notes":[{"path":".obsidian/item.md","markdown":"blocked"}]}"#,
            )),
            "extension.bad_result"
        );
        for hidden in [".git/item.md", "Group/.hidden/item.md", "Group/.item.md"] {
            let payload = format!(r#"{{"notes":[{{"path":"{hidden}","markdown":"blocked"}}]}}"#);
            assert_eq!(
                diagnostic(validate_entrypoint_result(
                    &entrypoint,
                    &capabilities,
                    payload.as_bytes(),
                )),
                "extension.bad_result",
                "{hidden}"
            );
        }
        assert_eq!(
            diagnostic(validate_entrypoint_result(
                &entrypoint,
                &capabilities,
                br#"{"notes":[{"path":"C:/outside.md","markdown":"blocked"}]}"#,
            )),
            "extension.bad_result"
        );
        assert_eq!(
            diagnostic(validate_entrypoint_result(
                &entrypoint,
                &capabilities,
                br#"{"notes":[{"path":".md","markdown":"blocked"}]}"#,
            )),
            "extension.bad_result"
        );

        let result = validate_entrypoint_result(
            &entrypoint,
            &capabilities,
            br#"{"notes":[{"path":"item.md","markdown":"new"},{"path":"item.md","markdown":"second"}]}"#,
        )
        .expect("valid importer result");
        let EntrypointResult::Importer(result) = result else {
            panic!("importer result kind");
        };
        let temp = tempdir().expect("temporary vault");
        fs::write(temp.path().join("item.md"), "keep").expect("existing note");
        let plan = plan_importer(temp.path(), &result).expect("plan import paths");
        assert_eq!(
            plan.iter()
                .map(|note| note.path.as_str())
                .collect::<Vec<_>>(),
            ["item (imported 2).md", "item (imported 3).md"]
        );
        assert!(
            apply_importer_plan(temp.path(), &plan, false)
                .unwrap()
                .is_empty()
        );
        assert!(!temp.path().join("item (imported 2).md").exists());
        assert_eq!(
            apply_importer_plan(temp.path(), &plan, true).unwrap(),
            ["item (imported 2).md", "item (imported 3).md"]
        );
        assert_eq!(
            fs::read_to_string(temp.path().join("item.md")).unwrap(),
            "keep"
        );
        assert_eq!(
            fs::read_to_string(temp.path().join("item (imported 3).md")).unwrap(),
            "second"
        );
        assert_eq!(
            apply_importer_plan(temp.path(), &plan, true)
                .unwrap_err()
                .code,
            "extension.bad_result"
        );

        let nested = validate_entrypoint_result(
            &entrypoint,
            &capabilities,
            br#"{"notes":[{"path":"nested/new.md","markdown":"fresh"}]}"#,
        )
        .expect("valid new nested path");
        let EntrypointResult::Importer(nested) = nested else {
            panic!("importer result kind");
        };
        let nested_plan = plan_importer(temp.path(), &nested).expect("new nested path plan");
        assert_eq!(
            apply_importer_plan(temp.path(), &nested_plan, true).unwrap(),
            ["nested/new.md"]
        );
        assert_eq!(
            fs::read_to_string(temp.path().join("nested/new.md")).unwrap(),
            "fresh"
        );

        let changed_temp = tempdir().expect("temporary vault for stale import plan");
        let changed_result = validate_entrypoint_result(
            &entrypoint,
            &capabilities,
            br#"{"notes":[{"path":"item.md","markdown":"fresh"}]}"#,
        )
        .expect("valid path");
        let EntrypointResult::Importer(changed_result) = changed_result else {
            panic!("importer result kind");
        };
        let changed_plan = plan_importer(changed_temp.path(), &changed_result)
            .expect("plan before a collision appears");
        fs::write(changed_temp.path().join("ITEM.MD"), "keep case collision")
            .expect("case-insensitive collision");
        assert_eq!(
            apply_importer_plan(changed_temp.path(), &changed_plan, true)
                .unwrap_err()
                .code,
            "extension.bad_result"
        );
        assert_eq!(
            fs::read_to_string(changed_temp.path().join("ITEM.MD")).unwrap(),
            "keep case collision"
        );

        let input = temp.path().join("source.TXT");
        fs::write(&input, "input text").unwrap();
        let payload: Value = serde_json::from_slice(
            &read_importer_payload(&entrypoint, &input).expect("importer input payload"),
        )
        .unwrap();
        assert_eq!(payload["name"], "source.TXT");
        assert_eq!(payload["text"], "input text");
        assert_eq!(
            validate_entrypoint_payload(&entrypoint, br#"{"name":"item.pdf","text":"x"}"#)
                .unwrap_err()
                .code,
            "extension.bad_request"
        );

        let large_input = temp.path().join("large.txt");
        fs::File::create(&large_input)
            .unwrap()
            .set_len(1_048_577)
            .unwrap();
        assert_eq!(
            read_importer_payload(&entrypoint, &large_input)
                .unwrap_err()
                .code,
            "extension.bad_request"
        );
    }

    #[test]
    fn exporter_results_write_only_to_the_user_picked_folder_outside_the_vault() {
        let entrypoint = entrypoint(EntrypointKind::Exporter, Some("txt"));
        let result = validate_entrypoint_result(
            &entrypoint,
            &[Capability::RegisterExporter],
            br#"{"files":[{"name":"item.txt","text":"exported"}]}"#,
        )
        .expect("valid exporter result");
        let EntrypointResult::Exporter(result) = result else {
            panic!("exporter result kind");
        };
        let temp = tempdir().expect("temporary folders");
        let vault = temp.path().join("vault");
        let picked = temp.path().join("picked");
        let nested_in_vault = vault.join("exports");
        fs::create_dir_all(&vault).expect("vault folder");
        fs::create_dir_all(&nested_in_vault).expect("nested export folder");
        fs::create_dir_all(&picked).expect("picked folder");
        write_exports(&vault, &picked, &result, "txt").expect("write export result");
        assert_eq!(
            fs::read_to_string(picked.join("item.txt")).unwrap(),
            "exported"
        );
        assert_eq!(
            write_exports(&vault, &picked, &result, "txt")
                .unwrap_err()
                .code,
            "extension.bad_result"
        );

        assert_eq!(
            diagnostic(validate_entrypoint_result(
                &entrypoint,
                &[Capability::RegisterExporter],
                br#"{"files":[{"name":"../item.txt","text":"unsafe"}]}"#,
            )),
            "extension.bad_result"
        );
        assert_eq!(
            write_exports(&vault, &vault, &result, "txt")
                .unwrap_err()
                .code,
            "extension.bad_result"
        );
        assert_eq!(
            write_exports(&vault, &nested_in_vault, &result, "txt")
                .unwrap_err()
                .code,
            "extension.bad_result"
        );
    }

    #[test]
    fn importer_payload_preserves_empty_crlf_bom_and_unicode_input() {
        let entrypoint = entrypoint(EntrypointKind::Importer, None);
        let temp = tempdir().expect("temporary importer inputs");
        let input = temp.path().join("entrée.TXT");
        let text = "\u{feff}Alpha α\r\nBeta\r\n";
        fs::write(&input, text.as_bytes()).expect("write UTF-8 input");

        let payload: Value = serde_json::from_slice(
            &read_importer_payload(&entrypoint, &input).expect("read UTF-8 input"),
        )
        .expect("JSON payload");
        assert_eq!(payload["name"], "entrée.TXT");
        assert_eq!(payload["text"], text);
        validate_entrypoint_payload(
            &entrypoint,
            &serde_json::to_vec(&payload).expect("encode payload"),
        )
        .expect("valid UTF-8 importer payload");

        let empty_input = temp.path().join("empty.txt");
        fs::write(&empty_input, []).expect("write empty input");
        let empty_payload: Value = serde_json::from_slice(
            &read_importer_payload(&entrypoint, &empty_input).expect("read empty input"),
        )
        .expect("empty JSON payload");
        assert_eq!(empty_payload["text"], "");
    }

    #[test]
    fn importer_payload_rejects_missing_non_file_and_invalid_utf8_inputs() {
        let entrypoint = entrypoint(EntrypointKind::Importer, None);
        let temp = tempdir().expect("temporary importer inputs");
        let missing = temp.path().join("missing.txt");
        assert_eq!(
            read_importer_payload(&entrypoint, &missing)
                .unwrap_err()
                .code,
            "extension.bad_request"
        );

        let directory = temp.path().join("folder.txt");
        fs::create_dir(&directory).expect("create non-file input");
        assert_eq!(
            read_importer_payload(&entrypoint, &directory)
                .unwrap_err()
                .code,
            "extension.bad_request"
        );

        let invalid_utf8 = temp.path().join("invalid.txt");
        fs::write(&invalid_utf8, [0xff, 0xfe]).expect("write invalid UTF-8 input");
        assert_eq!(
            read_importer_payload(&entrypoint, &invalid_utf8)
                .unwrap_err()
                .code,
            "extension.bad_request"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let unreadable = temp.path().join("unreadable.txt");
            fs::write(&unreadable, "content").expect("write unreadable input");
            fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000))
                .expect("remove read permission");
            assert_eq!(
                read_importer_payload(&entrypoint, &unreadable)
                    .unwrap_err()
                    .code,
                "extension.bad_request"
            );
        }
    }

    #[test]
    fn entrypoint_payload_and_result_limits_reject_the_first_oversized_byte() {
        let command = entrypoint(EntrypointKind::Command, None);
        let mut exact_result = br#"{"message":""#.to_vec();
        exact_result.resize(super::MAX_RESULT_BYTES - 2, b'x');
        exact_result.extend_from_slice(b"\"}");
        assert_eq!(exact_result.len(), super::MAX_RESULT_BYTES);
        assert!(validate_entrypoint_result(&command, &[], &exact_result).is_ok());

        exact_result.push(b' ');
        assert_eq!(
            validate_entrypoint_result(&command, &[], &exact_result)
                .unwrap_err()
                .code,
            "extension.bad_result"
        );

        let mut oversized_payload = br#"{}"#.to_vec();
        oversized_payload.resize(super::MAX_RESULT_BYTES + 1, b' ');
        assert_eq!(
            validate_entrypoint_payload(&command, &oversized_payload)
                .unwrap_err()
                .code,
            "extension.bad_request"
        );
    }

    #[test]
    fn racing_import_actions_never_overwrite_the_same_destination() {
        let temp = tempdir().expect("temporary import root");
        let first = super::PlannedImport {
            path: "item.md".into(),
            markdown: "first".into(),
        };
        let second = super::PlannedImport {
            path: "item.md".into(),
            markdown: "second".into(),
        };
        let barrier = Arc::new(Barrier::new(3));
        let root_a = temp.path().to_path_buf();
        let root_b = root_a.clone();
        let barrier_a = Arc::clone(&barrier);
        let barrier_b = Arc::clone(&barrier);

        let first_action = thread::spawn(move || {
            barrier_a.wait();
            apply_importer_plan(&root_a, &[first], true)
        });
        let second_action = thread::spawn(move || {
            barrier_b.wait();
            apply_importer_plan(&root_b, &[second], true)
        });
        barrier.wait();

        let first_result = first_action.join().expect("first import action");
        let second_result = second_action.join().expect("second import action");
        assert_ne!(first_result.is_ok(), second_result.is_ok());
        let saved = fs::read_to_string(temp.path().join("item.md")).expect("single import");
        assert!(saved == "first" || saved == "second");
    }

    #[test]
    fn runtime_invokes_each_entrypoint_kind_through_its_result_validator() {
        use crate::{ExtensionManifest, ExtensionRuntime};

        for (kind, capabilities, result, produces, expected) in [
            (
                EntrypointKind::Command,
                vec![Capability::RegisterCommand],
                "{}",
                None,
                "command",
            ),
            (
                EntrypointKind::Importer,
                vec![Capability::RegisterImporter],
                r#"{"notes":[]}"#,
                None,
                "importer",
            ),
            (
                EntrypointKind::Exporter,
                vec![Capability::RegisterExporter],
                r#"{"files":[]}"#,
                Some("txt"),
                "exporter",
            ),
        ] {
            let entrypoint = entrypoint(kind, produces);
            let manifest = ExtensionManifest {
                manifest_version: 1,
                id: "example-ext".into(),
                name: "Example extension".into(),
                version: "1".into(),
                module: "module.wasm".into(),
                capabilities,
                entrypoints: vec![entrypoint.clone()],
                limits: None,
            };
            let packed_result = ((1024_u64) << 32) | result.len() as u64;
            let escaped = result.replace('\\', "\\\\").replace('"', "\\\"");
            let wasm = wat::parse_str(format!(
                r#"(module
                    (memory (export "memory") 1)
                    (data (i32.const 1024) "{escaped}")
                    (func (export "alloc") (param i32) (result i32) (i32.const 0))
                    (func (export "run_item") (param i32 i32) (result i64)
                        (i64.const {packed_result})))"#
            ))
            .expect("compile entrypoint result module");
            let runtime = ExtensionRuntime::new(&manifest, &wasm).expect("load extension");
            let payload = match kind {
                EntrypointKind::Command => br#"{}"#.as_slice(),
                EntrypointKind::Importer => br#"{"name":"item.txt","text":"item"}"#,
                EntrypointKind::Exporter => br#"{"note":"note-id"}"#,
            };
            validate_entrypoint_payload(&entrypoint, payload)
                .expect("kind-specific entrypoint payload");
            let result = runtime
                .invoke_entrypoint("run_item", payload)
                .expect("validated entrypoint result");
            assert_eq!(
                match result {
                    EntrypointResult::Command(_) => "command",
                    EntrypointResult::Importer(_) => "importer",
                    EntrypointResult::Exporter(_) => "exporter",
                },
                expected
            );
            if kind == EntrypointKind::Command {
                assert_eq!(
                    runtime
                        .invoke_entrypoint("run_item", br#"{"other":"value"}"#)
                        .unwrap_err()
                        .code,
                    "extension.bad_request"
                );
            }
        }
    }

    #[test]
    fn importer_apply_rolls_back_files_when_a_later_write_fails() {
        let temp = tempdir().expect("temporary vault");
        let plan = [
            super::PlannedImport {
                path: "created/first.md".into(),
                markdown: "first note".into(),
            },
            super::PlannedImport {
                path: "second.md".into(),
                markdown: "second note".into(),
            },
        ];
        let mut writes = 0;

        let result =
            super::apply_importer_plan_with_writer(temp.path(), &plan, true, |file, note| {
                writes += 1;
                if writes == 2 {
                    std::io::Write::write_all(file, &note.markdown.as_bytes()[..3])?;
                    return Err(std::io::Error::other("simulated disk failure"));
                }
                std::io::Write::write_all(file, note.markdown.as_bytes())
            });

        assert!(result.is_err());
        assert!(!temp.path().join("created/first.md").exists());
        assert!(!temp.path().join("created").exists());
        assert!(!temp.path().join("second.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn importer_write_stays_on_open_parent_after_path_is_replaced_by_symlink() {
        use std::os::unix::fs::symlink;

        let temp = tempdir().expect("temporary import roots");
        let vault = temp.path().join("vault");
        let outside = temp.path().join("outside");
        fs::create_dir_all(vault.join("folder")).expect("create import parent");
        fs::create_dir_all(&outside).expect("create outside folder");

        let canonical_vault = fs::canonicalize(&vault).expect("canonicalize vault");
        let root = super::open_import_root(&canonical_vault).expect("open vault directory");
        let mut created_directories = Vec::new();
        let parent = super::create_import_parent(&root, "folder/item.md", &mut created_directories)
            .expect("open checked import parent");
        fs::rename(vault.join("folder"), vault.join("moved")).expect("move checked parent");
        symlink(&outside, vault.join("folder")).expect("replace path with symlink");

        let mut file = super::create_import_file(&parent, "item.md")
            .expect("create relative to opened parent");
        std::io::Write::write_all(&mut file, b"inside vault").expect("write imported note");

        assert_eq!(
            fs::read(vault.join("moved/item.md")).unwrap(),
            b"inside vault"
        );
        assert!(!outside.join("item.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn importer_plan_does_not_follow_a_symlinked_parent() {
        use std::os::unix::fs::symlink;

        let temp = tempdir().expect("temporary import roots");
        let vault = temp.path().join("vault");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&vault).expect("create vault");
        fs::create_dir_all(&outside).expect("create outside folder");
        symlink(&outside, vault.join("linked")).expect("create linked parent");
        let result = super::ImporterResult {
            notes: vec![super::ImportedNote {
                path: "linked/item.md".into(),
                markdown: "unsafe".into(),
            }],
        };

        assert_eq!(
            plan_importer(&vault, &result).unwrap_err().code,
            "extension.bad_result"
        );
        assert!(!outside.join("item.md").exists());
    }

    #[test]
    fn importer_path_validation_handles_deep_paths_iteratively() {
        let path = format!("{}/item.md", vec!["folder"; 10_000].join("/"));
        assert!(super::validate_import_paths(&[path]).is_ok());
    }
}
