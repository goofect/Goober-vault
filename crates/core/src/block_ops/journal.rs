//! The move journal on disk, and the revision-checked writes it records.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use uuid::Uuid;

use crate::note::write_atomic;
use crate::vault::is_note;
use crate::{Error, Result};

use super::note_fs::{
    note_parents_match, open_note_file_at, open_note_parent, validated_note_path,
};
use super::{JOURNAL_PREFIX, JOURNAL_VERSION, MoveJournal, io_error};

pub(super) fn atomic_journal_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| Error::Catalog("move journal has no parent folder".into()))?;
    fs::create_dir_all(parent).map_err(|error| io_error(parent, error))?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temporary = parent.join(format!(".move-{}.{}.tmp", std::process::id(), nanos));
    let result = (|| -> io::Result<()> {
        let mut file = File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, path)?;
        crate::ops::sync_dir(parent);
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|error| io_error(path, error))
}

pub(super) fn journal_path(dir: &Path, move_id: &str) -> PathBuf {
    dir.join(format!("{JOURNAL_PREFIX}{move_id}.json"))
}

pub(super) fn validate_journal_dir(root: &Path, dir: &Path) -> Result<()> {
    if !dir.is_absolute()
        || dir
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(Error::Catalog(
            "block move journal directory must be an absolute path outside the vault".into(),
        ));
    }
    let root = root.canonicalize().map_err(|source| Error::Io {
        path: root.to_path_buf(),
        source,
    })?;
    let canonical_dir = if dir.exists() {
        dir.canonicalize().map_err(|source| Error::Io {
            path: dir.to_path_buf(),
            source,
        })?
    } else {
        let parent = dir
            .parent()
            .ok_or_else(|| Error::Catalog("block move journal directory has no parent".into()))?;
        let parent = parent.canonicalize().map_err(|source| Error::Io {
            path: parent.to_path_buf(),
            source,
        })?;
        parent.join(
            dir.file_name()
                .ok_or_else(|| Error::Catalog("block move journal directory has no name".into()))?,
        )
    };
    if canonical_dir.starts_with(&root) {
        return Err(Error::IndexInsideVault(canonical_dir));
    }
    Ok(())
}

pub(super) fn validate_journal_paths(root: &Path, journal: &MoveJournal) -> Result<()> {
    for note in std::iter::once(&journal.source)
        .chain(std::iter::once(&journal.destination))
        .chain(journal.referrers.iter().map(|referrer| &referrer.note))
    {
        let relative = Path::new(note);
        if !is_note(relative)
            || !relative
                .components()
                .all(|component| matches!(component, std::path::Component::Normal(_)))
        {
            return Err(Error::Catalog(
                "block move journal contains an unsafe note path".into(),
            ));
        }
        let path = root.join(relative);
        if let Ok(canonical) = path.canonicalize()
            && !canonical.starts_with(root)
        {
            return Err(Error::Catalog(
                "block move journal escapes the vault".into(),
            ));
        }
        if let Some(parent) = path.parent()
            && let Ok(canonical_parent) = parent.canonicalize()
            && !canonical_parent.starts_with(root)
        {
            return Err(Error::Catalog(
                "block move journal escapes the vault".into(),
            ));
        }
    }
    Ok(())
}

pub(super) fn save_journal(dir: &Path, journal: &MoveJournal) -> Result<()> {
    let path = journal_path(dir, &journal.move_id);
    let bytes = serde_json::to_vec_pretty(journal).map_err(|error| Error::Io {
        path: path.clone(),
        source: io::Error::other(error),
    })?;
    atomic_journal_write(&path, &bytes)
}

pub(super) fn read_journals(dir: &Path) -> Result<Vec<(PathBuf, MoveJournal)>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error(dir, error)),
    };
    let mut journals = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| io_error(dir, error))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(JOURNAL_PREFIX) || !name.ends_with(".json") {
            continue;
        }
        let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
        let journal: MoveJournal = serde_json::from_slice(&bytes).map_err(|error| Error::Io {
            path: path.clone(),
            source: io::Error::other(error),
        })?;
        if Uuid::parse_str(&journal.move_id).is_err() || journal_path(dir, &journal.move_id) != path
        {
            return Err(Error::Catalog("block move journal ID is invalid".into()));
        }
        if journal.version == JOURNAL_VERSION {
            journals.push((path, journal));
        }
    }
    journals.sort_by(|a, b| a.1.move_id.cmp(&b.1.move_id));
    Ok(journals)
}

pub(super) fn disk_hash(root: &Path, note: &str) -> Option<String> {
    crate::platform::read_local(&root.join(note))
        .ok()
        .map(|bytes| blake3::hash(&bytes).to_hex().to_string())
}

pub(super) fn create_only_hash(
    root: &Path,
    note: &str,
    expected_len: usize,
) -> Result<Option<String>> {
    create_only_hash_after_check(root, note, expected_len, || {})
}

pub(super) fn create_only_hash_after_check(
    root: &Path,
    note: &str,
    expected_len: usize,
    after_check: impl FnOnce(),
) -> Result<Option<String>> {
    let (path, missing_parent) = validated_note_path(root, note)?;
    if missing_parent {
        return Ok(None);
    }
    let parent = open_note_parent(root, note)?;
    let name = Path::new(note)
        .file_name()
        .ok_or_else(|| Error::InvalidPath(note.to_string()))?;
    after_check();

    let file = match open_note_file_at(&parent, name) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(&path, error)),
    };
    let metadata = file.metadata().map_err(|error| io_error(&path, error))?;
    #[cfg(windows)]
    let is_reparse_point = {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    };
    #[cfg(not(windows))]
    let is_reparse_point = metadata.file_type().is_symlink();
    if is_reparse_point || !metadata.is_file() {
        return Err(Error::InvalidPath(note.to_string()));
    }
    if metadata.len() != expected_len as u64 {
        return Ok(Some(String::new()));
    }

    let mut bytes = Vec::with_capacity(expected_len);
    file.take(expected_len.saturating_add(1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(&path, error))?;
    if bytes.len() != expected_len {
        return Ok(Some(String::new()));
    }
    let current_parent = open_note_parent(root, note)?;
    if !note_parents_match(&parent, &current_parent).map_err(|error| io_error(&path, error))? {
        return Err(Error::InvalidPath(note.to_string()));
    }
    Ok(Some(blake3::hash(&bytes).to_hex().to_string()))
}

pub(super) fn write_revision(root: &Path, note: &str, text: &str, expected: &str) -> Result<bool> {
    let path = root.join(note);
    Ok(write_atomic(&path, text.as_bytes(), expected)
        .map_err(|error| crate::note::write_error(&path, error))?
        .is_none())
}

pub(super) fn write_revision_with_lock(
    root: &Path,
    note: &str,
    text: &str,
    expected: &str,
    save_lock: Option<&Mutex<()>>,
) -> Result<bool> {
    if let Some(save_lock) = save_lock {
        let _save = save_lock.lock().unwrap();
        write_revision(root, note, text, expected)
    } else {
        write_revision(root, note, text, expected)
    }
}
