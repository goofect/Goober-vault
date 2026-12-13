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
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn import_preserves_hidden_files_and_never_follows_symlinks_or_overwrites() {
        use std::os::unix::fs::symlink;
        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        fs::create_dir_all(source.path().join(".obsidian")).unwrap();
        fs::write(source.path().join(".obsidian/app.json"), "keep").unwrap();
        fs::write(source.path().join(".hidden"), "hidden").unwrap();
        fs::write(source.path().join("note.md"), "source").unwrap();
        fs::write(dest.path().join("note.md"), "existing").unwrap();
        symlink(
            source.path().join("note.md"),
            source.path().join("alias.md"),
        )
        .unwrap();
        let report = import_vault(source.path(), dest.path()).unwrap();
        assert_eq!(fs::read(dest.path().join("note.md")).unwrap(), b"existing");
        assert_eq!(
            fs::read(dest.path().join("note (imported 2).md")).unwrap(),
            b"source"
        );
        assert_eq!(
            fs::read(dest.path().join(".obsidian/app.json")).unwrap(),
            b"keep"
        );
        assert_eq!(fs::read(dest.path().join(".hidden")).unwrap(), b"hidden");
        assert_eq!(report.skipped.len(), 1);
    }

    #[test]
    fn obsidian_export_excludes_app_data_and_backup_verifies_manifest() {
        let vault = tempfile::tempdir().unwrap();
        fs::create_dir_all(vault.path().join(".notes-app/schemas")).unwrap();
        fs::write(vault.path().join("note.md"), "# note ^anchor").unwrap();
        fs::write(vault.path().join(".notes-app/schemas/a.json"), "{}").unwrap();
        fs::write(vault.path().join(".notes-app/hidden.md"), "app metadata").unwrap();
        let export = tempfile::tempdir().unwrap();
        export_obsidian(vault.path(), export.path()).unwrap();
        assert!(export.path().join("note.md").exists());
        assert!(!export.path().join(".notes-app").exists());
        assert!(!export.path().join(".notes-app/hidden.md").exists());
        let backup_parent = tempfile::tempdir().unwrap();
        let backup = backup_parent.path().join("backup");
        let report = backup_workspace(vault.path(), &backup, BackupOptions::default()).unwrap();
        assert_eq!(report.files.len(), 1);
        assert!(backup.join("manifest.json").exists());
    }

    #[test]
    fn backup_of_a_vault_without_app_data_is_an_empty_verified_backup() {
        let vault = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let destination = parent.path().join("backup");
        let report =
            backup_workspace(vault.path(), &destination, BackupOptions::default()).unwrap();
        assert!(report.files.is_empty());
        assert!(destination.join("manifest.json").exists());
    }

    /// Everything about a tree that a read-only operation must leave alone.
    fn snapshot(root: &Path) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for entry in WalkDir::new(root).follow_links(false).sort_by_file_name() {
            let entry = entry.unwrap();
            let rel = rel_path(root, entry.path()).unwrap();
            let meta = fs::symlink_metadata(entry.path()).unwrap();
            let detail = if meta.file_type().is_symlink() {
                format!("link to {:?}", fs::read_link(entry.path()).unwrap())
            } else if meta.is_file() {
                format!(
                    "{} {:?}",
                    blake3::hash(&fs::read(entry.path()).unwrap()).to_hex(),
                    meta.modified().unwrap()
                )
            } else {
                "dir".into()
            };
            out.push((rel, detail));
        }
        out
    }

    #[test]
    fn import_and_export_leave_the_source_untouched() {
        let source = tempfile::tempdir().unwrap();
        fs::create_dir_all(source.path().join("Folder/.hidden")).unwrap();
        fs::create_dir_all(source.path().join(".obsidian")).unwrap();
        fs::write(source.path().join("a.md"), "# a ^anchor").unwrap();
        fs::write(source.path().join("Folder/b.md"), "b").unwrap();
        fs::write(source.path().join("Folder/.hidden/c.md"), "c").unwrap();
        fs::write(source.path().join(".obsidian/app.json"), "{}").unwrap();
        fs::write(source.path().join("image.png"), [0u8, 159, 146, 150]).unwrap();
        let before = snapshot(source.path());

        let imported = tempfile::tempdir().unwrap();
        let report = import_vault(source.path(), imported.path()).unwrap();
        assert!(report.skipped.is_empty() && report.mismatched.is_empty());
        assert_eq!(report.copied.len(), 5);
        assert_eq!(
            fs::read(imported.path().join("image.png")).unwrap(),
            [0u8, 159, 146, 150],
            "bytes that are not UTF-8 are copied exactly"
        );
        let exported = tempfile::tempdir().unwrap();
        let report = export_obsidian(source.path(), exported.path()).unwrap();
        assert_eq!(report.copied, ["Folder/b.md", "a.md"]);
        assert_eq!(
            fs::read_to_string(exported.path().join("a.md")).unwrap(),
            "# a ^anchor"
        );
        assert!(!exported.path().join("image.png").exists());
        assert!(!exported.path().join(".obsidian").exists());
        assert_eq!(snapshot(source.path()), before);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_loops_and_links_leaving_the_vault_are_skipped_not_followed() {
        use std::os::unix::fs::symlink;
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.md"), "outside the vault").unwrap();
        let source = tempfile::tempdir().unwrap();
        fs::create_dir(source.path().join("Folder")).unwrap();
        fs::write(source.path().join("Folder/in.md"), "inside").unwrap();
        symlink(source.path(), source.path().join("Folder/loop")).unwrap();
        symlink(outside.path(), source.path().join("escape")).unwrap();
        symlink(
            outside.path().join("secret.md"),
            source.path().join("secret.md"),
        )
        .unwrap();
        symlink(
            source.path().join("missing.md"),
            source.path().join("dangling.md"),
        )
        .unwrap();

        let destination = tempfile::tempdir().unwrap();
        let report = import_vault(source.path(), destination.path()).unwrap();
        assert_eq!(report.copied, ["Folder/in.md"]);
        let mut skipped = report
            .skipped
            .iter()
            .map(|item| item.path.as_str())
            .collect::<Vec<_>>();
        skipped.sort();
        assert_eq!(
            skipped,
            ["Folder/loop", "dangling.md", "escape", "secret.md"]
        );
        assert!(!destination.path().join("secret.md").exists());
        assert!(!destination.path().join("escape").exists());
        assert!(!destination.path().join("Folder/loop").exists());

        let exported = tempfile::tempdir().unwrap();
        let report = export_obsidian(source.path(), exported.path()).unwrap();
        assert_eq!(report.copied, ["Folder/in.md"]);
        assert!(!exported.path().join("secret.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn special_files_are_reported_as_skipped() {
        let source = tempfile::tempdir().unwrap();
        fs::write(source.path().join("a.md"), "a").unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(source.path().join("pipe"))
            .status()
            .is_ok_and(|status| status.success());
        if !made {
            return;
        }
        let destination = tempfile::tempdir().unwrap();
        let report = import_vault(source.path(), destination.path()).unwrap();
        assert_eq!(report.copied, ["a.md"]);
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].path, "pipe");
    }

    #[test]
    fn a_destination_that_contains_the_source_vault_is_refused() {
        let parent = tempfile::tempdir().unwrap();
        let source = parent.path().join("Alpha");
        // A folder named like the vault maps a copy from the parent back into the vault.
        fs::create_dir_all(source.join("Alpha")).unwrap();
        fs::write(source.join("Alpha/entry.md"), "x").unwrap();
        let before = snapshot(&source);
        assert!(import_vault(&source, parent.path()).is_err());
        assert!(export_obsidian(&source, parent.path()).is_err());
        assert_eq!(snapshot(&source), before);
    }

    #[test]
    fn a_name_that_differs_only_by_case_is_a_collision_and_nothing_is_overwritten() {
        let source = tempfile::tempdir().unwrap();
        fs::create_dir(source.path().join("notes")).unwrap();
        fs::write(source.path().join("note.md"), "from the source").unwrap();
        fs::write(source.path().join("notes/x.md"), "inner").unwrap();
        let destination = tempfile::tempdir().unwrap();
        fs::write(destination.path().join("NOTE.md"), "already here").unwrap();
        fs::write(
            destination.path().join("Notes"),
            "a file with a folder's name",
        )
        .unwrap();

        let report = import_vault(source.path(), destination.path()).unwrap();
        assert_eq!(
            fs::read_to_string(destination.path().join("NOTE.md")).unwrap(),
            "already here"
        );
        assert_eq!(
            fs::read_to_string(destination.path().join("Notes")).unwrap(),
            "a file with a folder's name"
        );
        assert_eq!(
            fs::read_to_string(destination.path().join("note (imported 2).md")).unwrap(),
            "from the source"
        );
        assert_eq!(
            fs::read_to_string(destination.path().join("notes (imported 2)/x.md")).unwrap(),
            "inner"
        );
        assert_eq!(
            report.renamed,
            [
                ("note.md".to_string(), "note (imported 2).md".to_string()),
                ("notes".to_string(), "notes (imported 2)".to_string()),
            ]
        );
    }

    #[test]
    fn a_copy_that_fails_verification_is_reported_and_not_left_behind() {
        let source = tempfile::tempdir().unwrap();
        fs::write(source.path().join("good.md"), "good").unwrap();
        fs::write(source.path().join("bad.md"), "bad").unwrap();
        let destination = tempfile::tempdir().unwrap();
        let report = import_vault_with(source.path(), destination.path(), &|installed| {
            if installed.file_name().is_some_and(|name| name == "bad.md") {
                fs::OpenOptions::new()
                    .append(true)
                    .open(installed)
                    .and_then(|mut file| file.write_all(b" corrupted"))
                    .unwrap();
            }
        })
        .unwrap();
        assert_eq!(report.copied, ["good.md"]);
        assert_eq!(report.mismatched, ["bad.md"]);
        assert!(!destination.path().join("bad.md").exists());
        assert_eq!(
            fs::read_to_string(source.path().join("bad.md")).unwrap(),
            "bad",
            "the source is never touched"
        );
    }

    #[test]
    fn a_backup_that_fails_verification_is_an_error() {
        let vault = tempfile::tempdir().unwrap();
        fs::create_dir_all(vault.path().join(".notes-app/schemas")).unwrap();
        fs::write(vault.path().join(".notes-app/schemas/a.json"), "{}").unwrap();
        let parent = tempfile::tempdir().unwrap();
        let result = backup_workspace_with(
            vault.path(),
            &parent.path().join("backup"),
            BackupOptions::default(),
            None,
            &|installed| {
                fs::write(installed, "tampered").unwrap();
            },
        );
        assert!(
            matches!(result, Err(Error::Transfer(message)) if message.contains("verification failed"))
        );
    }

    #[test]
    fn backup_options_choose_what_is_included_and_the_manifest_matches_the_files() {
        let vault = tempfile::tempdir().unwrap();
        for (path, text) in [
            ("schemas/a.schema.json", "{}"),
            ("schemas/.versions/h.json", "{}"),
            ("catalog/dev/00000000000000000001.json", "{}"),
            ("predicates.json", "{}"),
            ("tasks.json", "[]"),
            ("themes/t.tokens.json", "{}"),
            ("rules/r.toml", ""),
            ("views/v.json", "{}"),
            ("layouts/main.json", "{}"),
            ("keymap.json", "{}"),
            ("migrations/m.json", "{}"),
            ("contexts/c.json", "{}"),
            ("yrs/log", "y"),
            ("materializations/m", "m"),
            ("other/ignored", "x"),
        ] {
            let path = vault.path().join(".notes-app").join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let parent = tempfile::tempdir().unwrap();
        let backup = parent.path().join("backup");
        let report = backup_workspace(
            vault.path(),
            &backup,
            BackupOptions {
                data_model: true,
                catalog: true,
                themes_and_rules: true,
                views: true,
                layouts_and_keymap: true,
                migrations_and_contexts: true,
                yrs_logs: false,
                drafts: false,
            },
        )
        .unwrap();
        let paths = report
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            [
                ".notes-app/catalog/dev/00000000000000000001.json",
                ".notes-app/contexts/c.json",
                ".notes-app/keymap.json",
                ".notes-app/layouts/main.json",
                ".notes-app/migrations/m.json",
                ".notes-app/predicates.json",
                ".notes-app/rules/r.toml",
                ".notes-app/schemas/.versions/h.json",
                ".notes-app/schemas/a.schema.json",
                ".notes-app/tasks.json",
                ".notes-app/themes/t.tokens.json",
                ".notes-app/views/v.json",
            ]
        );
        let manifest = fs::read(backup.join("manifest.json")).unwrap();
        assert_eq!(
            report.manifest_blake3,
            blake3::hash(&manifest).to_hex().to_string()
        );
        let listed: Vec<ManifestEntry> = serde_json::from_slice(&manifest).unwrap();
        assert_eq!(listed, report.files);
        for entry in &listed {
            let bytes = fs::read(backup.join(&entry.path)).unwrap();
            assert_eq!(blake3::hash(&bytes).to_hex().to_string(), entry.blake3);
            assert_eq!(bytes.len() as u64, entry.size);
        }
        assert!(
            backup_workspace(vault.path(), &backup, BackupOptions::default()).is_err(),
            "a backup never goes into a folder that exists"
        );
    }

    #[test]
    fn an_import_does_not_carry_the_source_vault_identity() {
        let source = tempfile::tempdir().unwrap();
        fs::create_dir_all(source.path().join(".notes-app")).unwrap();
        fs::write(
            source.path().join(".notes-app/vault.json"),
            r#"{"vault_id":"a1"}"#,
        )
        .unwrap();
        fs::write(source.path().join("entry.md"), "x").unwrap();
        let parent = tempfile::tempdir().unwrap();
        let destination = parent.path().join("copy");
        let report = import_vault(source.path(), &destination).unwrap();
        assert_eq!(report.copied, ["entry.md"]);
        assert_eq!(report.skipped[0].path, ".notes-app/vault.json");
        assert!(!destination.join(".notes-app/vault.json").exists());
    }

    #[test]
    fn the_vault_identity_is_backed_up_whatever_the_options() {
        let vault = tempfile::tempdir().unwrap();
        fs::create_dir_all(vault.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            vault.path().join(".notes-app/vault.json"),
            r#"{"vault_id":"a1"}"#,
        )
        .unwrap();
        fs::write(vault.path().join(".notes-app/schemas/a.schema.json"), "{}").unwrap();
        let parent = tempfile::tempdir().unwrap();
        let report = backup_workspace(
            vault.path(),
            &parent.path().join("backup"),
            BackupOptions {
                data_model: false,
                catalog: false,
                themes_and_rules: false,
                views: false,
                layouts_and_keymap: false,
                migrations_and_contexts: false,
                yrs_logs: false,
                drafts: false,
            },
        )
        .unwrap();
        let paths = report
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(paths, [".notes-app/vault.json"]);
    }

    #[test]
    fn default_workspace_backup_covers_every_declared_app_data_area() {
        let vault = tempfile::tempdir().unwrap();
        for path in [
            "schemas/a.json",
            "predicates.json",
            "tasks.json",
            "catalog/device/00000000000000000001.json",
            "themes/a.tokens.json",
            "rules/a.toml",
            "views/a.json",
            "layouts/a.json",
            "keymap.json",
            "migrations/a.json",
            "contexts/a.json",
            "materializations/a.json",
            "yrs/a.log",
            "extensions/a/manifest.json",
        ] {
            let full = vault.path().join(".notes-app").join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, "data").unwrap();
        }
        let parent = tempfile::tempdir().unwrap();
        let report = backup_workspace(
            vault.path(),
            &parent.path().join("backup"),
            BackupOptions::default(),
        )
        .unwrap();
        assert_eq!(report.files.len(), 14);
    }

    #[test]
    fn draft_snapshot_is_off_by_default_listed_with_the_vault_and_verified() {
        let vault = tempfile::tempdir().unwrap();
        fs::create_dir_all(vault.path().join(".notes-app/schemas")).unwrap();
        fs::write(vault.path().join(".notes-app/schemas/a.json"), "{}").unwrap();
        let app_data = tempfile::tempdir().unwrap();
        let drafts = app_data.path().join("vault.drafts.sqlite");
        let connection = rusqlite::Connection::open(&drafts).unwrap();
        connection
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE drafts(path TEXT PRIMARY KEY, text TEXT NOT NULL);
                 INSERT INTO drafts VALUES('A.md','unsaved');",
            )
            .unwrap();
        fs::write(app_data.path().join("sync.json"), "{}").unwrap();
        let source = DraftSource {
            path: &drafts,
            vault_identity: "vault-key",
        };

        let parent = tempfile::tempdir().unwrap();
        let default = backup_workspace_with_drafts(
            vault.path(),
            &parent.path().join("default"),
            BackupOptions::default(),
            Some(source),
        )
        .unwrap();
        assert!(!default.files.iter().any(|f| f.path == DRAFT_BACKUP_PATH));
        assert!(find_draft_backup(&parent.path().join("default")).is_err());

        let backup = parent.path().join("with-drafts");
        let report = backup_workspace_with_drafts(
            vault.path(),
            &backup,
            BackupOptions {
                drafts: true,
                ..BackupOptions::default()
            },
            Some(source),
        )
        .unwrap();
        let entry = report
            .files
            .iter()
            .find(|f| f.path == DRAFT_BACKUP_PATH)
            .unwrap();
        assert_eq!(entry.vault_identity.as_deref(), Some("vault-key"));
        assert!(
            report
                .files
                .iter()
                .all(|f| !f.path.ends_with("sync.json") && !f.path.ends_with(".sqlite-wal"))
        );
        // The snapshot is a complete database, readable on its own.
        let found = find_draft_backup(&backup).unwrap();
        assert_eq!(found.vault_identity, "vault-key");
        let copy = rusqlite::Connection::open(&found.path).unwrap();
        let text: String = copy
            .query_row("SELECT text FROM drafts WHERE path='A.md'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(text, "unsaved");

        assert!(
            backup_workspace_with_drafts(
                vault.path(),
                &parent.path().join("missing"),
                BackupOptions {
                    drafts: true,
                    ..BackupOptions::default()
                },
                None,
            )
            .is_err()
        );
    }
}
