//! Read-only import, Obsidian export, and verified workspace backups.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use walkdir::WalkDir;

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TransferItem {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ImportReport {
    pub copied: Vec<String>,
    pub skipped: Vec<TransferItem>,
    pub renamed: Vec<(String, String)>,
    pub mismatched: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BackupOptions {
    /// The data model: schemas, predicates, and task statuses (D61).
    pub data_model: bool,
    pub catalog: bool,
    pub themes_and_rules: bool,
    pub views: bool,
    pub layouts_and_keymap: bool,
    pub migrations_and_contexts: bool,
    pub yrs_logs: bool,
    /// A snapshot of the device-local unsaved-draft store. Off by default (D61).
    pub drafts: bool,
}

impl Default for BackupOptions {
    fn default() -> Self {
        Self {
            data_model: true,
            catalog: true,
            themes_and_rules: true,
            views: true,
            layouts_and_keymap: true,
            migrations_and_contexts: true,
            yrs_logs: true,
            drafts: false,
        }
    }
}

/// Where the backed-up draft store sits inside a workspace backup.
pub const DRAFT_BACKUP_PATH: &str = "unsaved-drafts.sqlite";

/// The device-local draft store to snapshot, and the identity of the vault it belongs to.
#[derive(Debug, Clone, Copy)]
pub struct DraftSource<'a> {
    pub path: &'a Path,
    pub vault_identity: &'a str,
}

/// A verified draft snapshot found in a workspace backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftBackup {
    pub path: PathBuf,
    pub vault_identity: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ManifestEntry {
    pub path: String,
    #[ts(type = "number")]
    pub size: u64,
    pub blake3: String,
    /// Set only on the draft snapshot: the vault (on this device) the drafts belong to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub vault_identity: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BackupReport {
    pub files: Vec<ManifestEntry>,
    pub manifest_blake3: String,
}

fn io_error(path: &Path, source: io::Error) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn rel_path(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
    Some(parts?.join("/"))
}

fn has_hidden_component(path: &str) -> bool {
    path.split('/').any(|part| part.starts_with('.'))
}

fn exists_case_insensitive(dir: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    if !dir.exists() {
        return Ok(None);
    }
    let wanted = name.to_lowercase();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().to_lowercase() == wanted {
            return Ok(Some(entry.path()));
        }
    }
    Ok(None)
}

fn imported_name(dir: &Path, name: &str) -> io::Result<String> {
    let path = Path::new(name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    for n in 2u64.. {
        let candidate = format!("{stem} (imported {n}){ext}");
        if exists_case_insensitive(dir, &candidate)?.is_none() {
            return Ok(candidate);
        }
    }
    unreachable!()
}

fn file_hash(path: &Path) -> io::Result<(u64, String)> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut size = 0u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        size += n as u64;
    }
    Ok((size, hasher.finalize().to_hex().to_string()))
}

/// Copies to an absent destination through a same-directory temporary file, then hashes
/// the installed bytes. It never follows a source symlink or replaces a destination.
fn safe_parent(root: &Path, relative_parent: &Path) -> io::Result<PathBuf> {
    let mut current = root.to_path_buf();
    for component in relative_parent.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "destination path must stay inside its root",
            ));
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "destination path contains a symlink or non-folder",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir(&current)?,
            Err(error) => return Err(error),
        }
    }
    Ok(current)
}

/// Runs after a copy is installed and before it is read back and compared. Production
/// code does nothing here; tests use it to corrupt the copy.
type AfterInstall<'a> = &'a dyn Fn(&Path);

fn copy_verified(
    source: &Path,
    destination_root: &Path,
    relative: &Path,
    after_install: AfterInstall<'_>,
) -> io::Result<(u64, String, bool)> {
    let parent_rel = relative.parent().unwrap_or_else(|| Path::new(""));
    let parent = safe_parent(destination_root, parent_rel)?;
    let name = relative
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "destination has no name"))?;
    let destination = parent.join(name);
    let tmp = parent.join(format!(".transfer-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut input = File::open(source)?;
        let mut output = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        let mut hasher = blake3::Hasher::new();
        let mut size = 0u64;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            output.write_all(&buf[..n])?;
            hasher.update(&buf[..n]);
            size += n as u64;
        }
        output.sync_all()?;
        let source_hash = hasher.finalize().to_hex().to_string();
        match fs::hard_link(&tmp, &destination) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
            Err(_) => {
                let mut installed = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&destination)?;
                let mut prepared = File::open(&tmp)?;
                io::copy(&mut prepared, &mut installed)?;
                installed.sync_all()?;
            }
        }
        after_install(&destination);
        let (dest_size, dest_hash) = file_hash(&destination)?;
        let matches = size == dest_size && source_hash == dest_hash;
        if !matches {
            // A copy that does not match the source is not left behind to be mistaken for it.
            let _ = fs::remove_file(&destination);
        }
        Ok((size, source_hash, matches))
    })();
    let _ = fs::remove_file(tmp);
    result
}

fn canonical_dir(path: &Path) -> Result<PathBuf> {
    let canonical = path.canonicalize().map_err(|e| io_error(path, e))?;
    if !canonical.is_dir() {
        return Err(Error::Transfer(format!(
            "{} is not a folder",
            path.display()
        )));
    }
    Ok(canonical)
}

fn destination_dir(source_root: &Path, path: &Path, must_be_new: bool) -> Result<PathBuf> {
    let candidate = match fs::symlink_metadata(path) {
        Ok(_) if must_be_new => return Err(Error::AlreadyExists(path.display().to_string())),
        Ok(_) => canonical_dir(path)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let parent = parent.canonicalize().map_err(|e| io_error(parent, e))?;
            let name = path
                .file_name()
                .ok_or_else(|| Error::Transfer("destination must name a new folder".into()))?;
            let candidate = parent.join(name);
            if candidate == source_root || candidate.starts_with(source_root) {
                return Err(Error::Transfer(
                    "the destination cannot be inside the source vault".into(),
                ));
            }
            fs::create_dir(&candidate).map_err(|e| io_error(&candidate, e))?;
            canonical_dir(&candidate)?
        }
        Err(error) => return Err(io_error(path, error)),
    };
    if candidate.starts_with(source_root) || source_root.starts_with(&candidate) {
        return Err(Error::Transfer(
            "the destination cannot be inside the source vault or contain it".into(),
        ));
    }
    Ok(candidate)
}

/// Copies an entire source vault into `destination`. The source is only read. Hidden files
/// and `.obsidian` are copied too; symlinks are reported and never followed.
pub fn import_vault(source: &Path, destination: &Path) -> Result<ImportReport> {
    import_vault_with(source, destination, &|_| {})
}

fn import_vault_with(
    source: &Path,
    destination: &Path,
    after_install: AfterInstall<'_>,
) -> Result<ImportReport> {
    let source = canonical_dir(source)?;
    let destination = destination_dir(&source, destination, false)?;
    let mut report = ImportReport::default();
    let mut mapped_dirs = HashMap::<String, PathBuf>::new();
    for item in WalkDir::new(&source)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
    {
        let entry = match item {
            Ok(entry) => entry,
            Err(error) => {
                report.skipped.push(TransferItem {
                    path: error
                        .path()
                        .and_then(|p| rel_path(&source, p))
                        .unwrap_or_default(),
                    reason: error.to_string(),
                });
                continue;
            }
        };
        if entry.depth() == 0 {
            continue;
        }
        let Some(rel) = rel_path(&source, entry.path()) else {
            report.skipped.push(TransferItem {
                path: entry.path().display().to_string(),
                reason: "path is not valid UTF-8".into(),
            });
            continue;
        };
        if rel == format!(".notes-app/{}", crate::identity::VAULT_FILE) {
            // An import is a copy, and a copy gets its own vault ID on first open (D67).
            report.skipped.push(TransferItem {
                path: rel,
                reason: "an imported copy gets its own vault identity".into(),
            });
            continue;
        }
        let metadata = match fs::symlink_metadata(entry.path()) {
            Ok(m) => m,
            Err(e) => {
                report.skipped.push(TransferItem {
                    path: rel,
                    reason: e.to_string(),
                });
                continue;
            }
        };
        if metadata.file_type().is_symlink() {
            report.skipped.push(TransferItem {
                path: rel,
                reason: "symbolic links are not followed".into(),
            });
            continue;
        }
        let parent_rel = Path::new(&rel)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or("")
            .replace('\\', "/");
        let parent = if parent_rel.is_empty() {
            destination.clone()
        } else {
            mapped_dirs
                .get(&parent_rel)
                .cloned()
                .unwrap_or_else(|| destination.join(parent_rel))
        };
        let name = Path::new(&rel)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if metadata.is_dir() {
            let mut mapped_name = name.to_string();
            if let Some(existing) =
                exists_case_insensitive(&parent, name).map_err(|e| io_error(&parent, e))?
            {
                let existing_metadata =
                    fs::symlink_metadata(&existing).map_err(|e| io_error(&existing, e))?;
                if existing_metadata.is_dir() && !existing_metadata.file_type().is_symlink() {
                    mapped_dirs.insert(rel, existing);
                    continue;
                }
                mapped_name = imported_name(&parent, name).map_err(|e| io_error(&parent, e))?;
            }
            let output = parent.join(&mapped_name);
            fs::create_dir(&output).map_err(|e| io_error(&output, e))?;
            if mapped_name != name {
                report.renamed.push((
                    rel.clone(),
                    output
                        .strip_prefix(&destination)
                        .unwrap_or(&output)
                        .to_string_lossy()
                        .replace('\\', "/"),
                ));
            }
            mapped_dirs.insert(rel, output);
        } else if metadata.is_file() {
            let mut mapped_name = name.to_string();
            if exists_case_insensitive(&parent, name)
                .map_err(|e| io_error(&parent, e))?
                .is_some()
            {
                mapped_name = imported_name(&parent, name).map_err(|e| io_error(&parent, e))?;
            }
            let output = parent.join(&mapped_name);
            let output_rel = output.strip_prefix(&destination).unwrap_or(&output);
            match copy_verified(entry.path(), &destination, output_rel, after_install) {
                Ok((_, _, true)) => {
                    let new_rel = output
                        .strip_prefix(&destination)
                        .unwrap_or(&output)
                        .to_string_lossy()
                        .replace('\\', "/");
                    report.copied.push(new_rel.clone());
                    if mapped_name != name {
                        report.renamed.push((rel, new_rel));
                    }
                }
                Ok(_) => report.mismatched.push(rel),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    report.skipped.push(TransferItem {
                        path: rel,
                        reason: "destination name was taken during copy".into(),
                    })
                }
                Err(e) => report.skipped.push(TransferItem {
                    path: rel,
                    reason: e.to_string(),
                }),
            }
        } else {
            report.skipped.push(TransferItem {
                path: rel,
                reason: "not a regular file or folder".into(),
            });
        }
    }
    report.copied.sort();
    report.skipped.sort_by(|a, b| a.path.cmp(&b.path));
    report.renamed.sort_by(|a, b| a.0.cmp(&b.0));
    report.mismatched.sort();
    Ok(report)
}

/// Exports Markdown notes only. Authored anchors remain in their original text;
/// `.notes-app/`, attachments, and other hidden files are omitted.
pub fn export_obsidian(vault: &Path, destination: &Path) -> Result<ImportReport> {
    let vault = canonical_dir(vault)?;
    let destination = destination_dir(&vault, destination, false)?;
    let mut report = ImportReport::default();
    for item in WalkDir::new(&vault)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
    {
        let entry = match item {
            Ok(e) => e,
            Err(e) => {
                report.skipped.push(TransferItem {
                    path: e
                        .path()
                        .and_then(|p| rel_path(&vault, p))
                        .unwrap_or_default(),
                    reason: e.to_string(),
                });
                continue;
            }
        };
        if entry.depth() == 0 {
            continue;
        }
        let Some(rel) = rel_path(&vault, entry.path()) else {
            continue;
        };
        if has_hidden_component(&rel) {
            continue;
        }
        let meta = match fs::symlink_metadata(entry.path()) {
            Ok(m) => m,
            Err(e) => {
                report.skipped.push(TransferItem {
                    path: rel,
                    reason: e.to_string(),
                });
                continue;
            }
        };
        if meta.file_type().is_symlink() {
            report.skipped.push(TransferItem {
                path: rel,
                reason: "symbolic links are not followed".into(),
            });
            continue;
        }
        if meta.is_dir() {
            continue;
        }
        if !meta.is_file()
            || !Path::new(&rel)
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("md"))
        {
            continue;
        }
        match copy_verified(entry.path(), &destination, Path::new(&rel), &|_| {}) {
            Ok((_, _, true)) => report.copied.push(rel),
            Ok(_) => report.mismatched.push(rel),
            Err(e) => report.skipped.push(TransferItem {
                path: rel,
                reason: e.to_string(),
            }),
        }
    }
    Ok(report)
}

fn selected_backup_path(path: &str, options: BackupOptions) -> bool {
    path.starts_with(".notes-app/") && {
        let tail = &path[".notes-app/".len()..];
        let top = tail.split('/').next().unwrap_or("");
        match top {
            // The vault identity always goes with a backup (D67).
            crate::identity::VAULT_FILE => true,
            // Part of `.notes-app/`, with no option of its own to turn it off (§4.6).
            "extensions" => true,
            "schemas" | "predicates.json" | "tasks.json" => options.data_model,
            "catalog" => options.catalog,
            "themes" | "rules" => options.themes_and_rules,
            "views" => options.views,
            "layouts" | "keymap.json" => options.layouts_and_keymap,
            "migrations" | "contexts" => options.migrations_and_contexts,
            "yrs" | "materializations" => options.yrs_logs,
            _ => false,
        }
    }
}

/// Writes a selected workspace backup into a new destination folder and verifies every
/// copied file against a BLAKE3 manifest after the writes finish.
pub fn backup_workspace(
    vault: &Path,
    destination: &Path,
    options: BackupOptions,
) -> Result<BackupReport> {
    backup_workspace_with(vault, destination, options, None, &|_| {})
}

/// A workspace backup that may include the unsaved-draft store. `drafts` is required when
/// `options.drafts` is set. The index and `sync.json` are never included.
pub fn backup_workspace_with_drafts(
    vault: &Path,
    destination: &Path,
    options: BackupOptions,
    drafts: Option<DraftSource<'_>>,
) -> Result<BackupReport> {
    backup_workspace_with(vault, destination, options, drafts, &|_| {})
}

/// Copies a consistent snapshot of the draft store with SQLite's online backup API, so a
/// write in progress never leaves a torn copy.
fn snapshot_drafts(source: &Path, out: &Path) -> Result<()> {
    let storage = |error: rusqlite::Error| Error::Transfer(format!("draft snapshot: {error}"));
    let connection = rusqlite::Connection::open_with_flags(
        source,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(storage)?;
    connection
        .backup(
            rusqlite::MAIN_DB,
            out,
            None::<fn(rusqlite::backup::Progress)>,
        )
        .map_err(storage)?;
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(out)
        .and_then(|file| file.sync_all())
        .map_err(|error| io_error(out, error))
}

/// Finds the draft snapshot in a workspace backup and checks it against the manifest.
pub fn find_draft_backup(backup: &Path) -> Result<DraftBackup> {
    let manifest_path = backup.join("manifest.json");
    let bytes = fs::read(&manifest_path).map_err(|e| io_error(&manifest_path, e))?;
    let entries: Vec<ManifestEntry> =
        serde_json::from_slice(&bytes).map_err(|e| Error::Transfer(e.to_string()))?;
    let entry = entries
        .into_iter()
        .find(|entry| entry.path == DRAFT_BACKUP_PATH)
        .ok_or_else(|| Error::Transfer("this backup has no unsaved drafts".into()))?;
    let vault_identity = entry
        .vault_identity
        .clone()
        .ok_or_else(|| Error::Transfer("the draft snapshot names no vault".into()))?;
    let path = backup.join(DRAFT_BACKUP_PATH);
    let (size, hash) = file_hash(&path).map_err(|e| io_error(&path, e))?;
    if size != entry.size || hash != entry.blake3 {
        return Err(Error::Transfer(
            "BLAKE3 verification failed for the draft snapshot".into(),
        ));
    }
    Ok(DraftBackup {
        path,
        vault_identity,
    })
}

fn backup_workspace_with(
    vault: &Path,
    destination: &Path,
    options: BackupOptions,
    drafts: Option<DraftSource<'_>>,
    after_install: AfterInstall<'_>,
) -> Result<BackupReport> {
    let drafts = match (options.drafts, drafts) {
        (true, None) => {
            return Err(Error::Transfer(
                "unsaved drafts were requested but no draft store is open".into(),
            ));
        }
        (true, Some(drafts)) => Some(drafts),
        (false, _) => None,
    };
    let vault = canonical_dir(vault)?;
    let destination = destination_dir(&vault, destination, true)?;
    let mut files = Vec::new();
    let notes_app = vault.join(".notes-app");
    let notes_app_metadata = match fs::symlink_metadata(&notes_app) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err(Error::Transfer(".notes-app must be a real folder".into()));
        }
        Ok(metadata) => Some(metadata),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(io_error(&notes_app, error)),
    };
    for item in notes_app_metadata
        .map(|_| {
            WalkDir::new(&notes_app)
                .follow_links(false)
                .sort_by_file_name()
                .into_iter()
        })
        .into_iter()
        .flatten()
    {
        let entry = match item {
            Ok(e) => e,
            Err(e) => return Err(Error::Transfer(e.to_string())),
        };
        if entry.depth() == 0 || !entry.file_type().is_file() {
            continue;
        }
        let Some(rel) = rel_path(&vault, entry.path()) else {
            continue;
        };
        if !selected_backup_path(&rel, options) {
            continue;
        }
        let out = destination.join(&rel);
        let (size, hash, matches) =
            copy_verified(entry.path(), &destination, Path::new(&rel), after_install)
                .map_err(|e| io_error(&out, e))?;
        if !matches {
            return Err(Error::Transfer(format!(
                "BLAKE3 verification failed for {rel}"
            )));
        }
        files.push(ManifestEntry {
            path: rel,
            size,
            blake3: hash,
            vault_identity: None,
        });
    }
    if let Some(drafts) = drafts {
        let out = destination.join(DRAFT_BACKUP_PATH);
        snapshot_drafts(drafts.path, &out)?;
        let (size, hash) = file_hash(&out).map_err(|e| io_error(&out, e))?;
        files.push(ManifestEntry {
            path: DRAFT_BACKUP_PATH.into(),
            size,
            blake3: hash,
            vault_identity: Some(drafts.vault_identity.to_string()),
        });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let manifest = serde_json::to_vec_pretty(&files).map_err(|e| Error::Transfer(e.to_string()))?;
    let manifest_path = destination.join("manifest.json");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&manifest_path)
        .and_then(|mut f| {
            f.write_all(&manifest)?;
            f.sync_all()
        })
        .map_err(|e| io_error(&manifest_path, e))?;
    for entry in &files {
        let path = destination.join(&entry.path);
        let (size, hash) = file_hash(&path).map_err(|e| io_error(&path, e))?;
        if size != entry.size || hash != entry.blake3 {
            return Err(Error::Transfer(format!(
                "BLAKE3 verification failed for {}",
                entry.path
            )));
        }
    }
    Ok(BackupReport {
        files,
        manifest_blake3: blake3::hash(&manifest).to_hex().to_string(),
    })
}

#[cfg(test)]
mod tests;
