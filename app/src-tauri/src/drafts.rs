//! Conflict text stored outside the vault and scoped to one vault's app-data database.

use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{Connection, params};
use serde::Serialize;
use ts_rs::TS;

/// What restoring unsaved drafts from a workspace backup did or would do (D61).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DraftRestoreOutcome {
    /// Nothing was written. `drafts` is how many the snapshot holds; ask, then call again
    /// with confirmation.
    ConfirmationRequired { drafts: u32 },
    /// Drafts with no entry here were added. A draft already here was kept, not replaced.
    Restored {
        restored: Vec<String>,
        kept: Vec<String>,
    },
}

/// One draft read from a backup snapshot.
pub struct SnapshotDraft {
    path: String,
    text: String,
    updated_at: i64,
}

/// Reads the drafts in a backup snapshot. The snapshot is copied to a temporary file
/// first, so opening it never writes journal files into the backup folder.
pub fn read_snapshot(snapshot: &Path) -> HostResult<Vec<SnapshotDraft>> {
    notes_core::index::ensure_supported_sqlite_version().map_err(core_storage_error)?;
    let copy = TempCopy::new(snapshot)?;
    let connection = Connection::open(&copy.0).map_err(storage_error)?;
    connection
        .execute_batch("PRAGMA query_only = ON;")
        .map_err(storage_error)?;
    let mut statement = connection
        .prepare("SELECT path, text, updated_at FROM drafts ORDER BY path")
        .map_err(storage_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok(SnapshotDraft {
                path: row.get(0)?,
                text: row.get(1)?,
                updated_at: row.get(2)?,
            })
        })
        .map_err(storage_error)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(storage_error)
}

struct TempCopy(PathBuf);

impl TempCopy {
    fn new(source: &Path) -> HostResult<TempCopy> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let path = std::env::temp_dir().join(format!(
            "notes-app-draft-restore-{}-{nanos}.sqlite",
            std::process::id()
        ));
        std::fs::copy(source, &path).map_err(|error| HostError {
            code: "storage",
            message: format!("Could not read the draft snapshot: {error}"),
        })?;
        Ok(TempCopy(path))
    }
}

impl Drop for TempCopy {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut name = self.0.clone().into_os_string();
            name.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(name));
        }
    }
}

use crate::{HostError, HostResult};

pub struct DraftStore {
    connection: Mutex<Connection>,
}

impl DraftStore {
    pub fn open(path: &Path) -> HostResult<DraftStore> {
        notes_core::index::ensure_supported_sqlite_version().map_err(core_storage_error)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| HostError {
                code: "storage",
                message: format!("Could not create the draft storage folder: {error}"),
            })?;
        }

        let connection = Connection::open(path).map_err(storage_error)?;
        connection
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 PRAGMA synchronous = FULL;
                 PRAGMA foreign_keys = ON;
                 PRAGMA busy_timeout = 2000;
                 PRAGMA journal_size_limit = 67108864;
                 CREATE TABLE IF NOT EXISTS drafts (
                   path TEXT PRIMARY KEY NOT NULL,
                   text TEXT NOT NULL,
                   updated_at INTEGER NOT NULL DEFAULT (unixepoch())
                 );",
            )
            .map_err(storage_error)?;

        Ok(DraftStore {
            connection: Mutex::new(connection),
        })
    }

    pub fn put(&self, path: &str, text: &str) -> HostResult<()> {
        validate_path(path)?;
        self.connection
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO drafts (path, text, updated_at) VALUES (?1, ?2, unixepoch())
                 ON CONFLICT(path) DO UPDATE SET text = excluded.text, updated_at = excluded.updated_at",
                params![path, text],
            )
            .map_err(storage_error)?;
        Ok(())
    }

    pub fn list(&self) -> HostResult<Vec<String>> {
        let connection = self.connection.lock().unwrap();
        let mut statement = connection
            .prepare("SELECT path FROM drafts ORDER BY updated_at DESC, path ASC")
            .map_err(storage_error)?;
        let rows = statement
            .query_map([], |row| row.get(0))
            .map_err(storage_error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(storage_error)
    }

    /// Reads without deleting. The UI deletes only after restoring or resolving the draft.
    pub fn read(&self, path: &str) -> HostResult<Option<String>> {
        validate_path(path)?;
        self.connection
            .lock()
            .unwrap()
            .query_row("SELECT text FROM drafts WHERE path = ?1", [path], |row| {
                row.get(0)
            })
            .optional()
            .map_err(storage_error)
    }

    /// Adds the snapshot's drafts that have no entry here, in one transaction. A draft
    /// already here is newer local work and is kept; one with an unsafe path is skipped.
    pub fn merge(&self, drafts: &[SnapshotDraft]) -> HostResult<(Vec<String>, Vec<String>)> {
        let mut connection = self.connection.lock().unwrap();
        let transaction = connection.transaction().map_err(storage_error)?;
        let (mut restored, mut kept) = (Vec::new(), Vec::new());
        for draft in drafts {
            if validate_path(&draft.path).is_err() {
                kept.push(draft.path.clone());
                continue;
            }
            let added = transaction
                .execute(
                    "INSERT INTO drafts (path, text, updated_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT(path) DO NOTHING",
                    params![draft.path, draft.text, draft.updated_at],
                )
                .map_err(storage_error)?;
            if added == 1 {
                restored.push(draft.path.clone());
            } else {
                kept.push(draft.path.clone());
            }
        }
        transaction.commit().map_err(storage_error)?;
        Ok((restored, kept))
    }

    pub fn delete(&self, path: &str) -> HostResult<()> {
        validate_path(path)?;
        self.connection
            .lock()
            .unwrap()
            .execute("DELETE FROM drafts WHERE path = ?1", [path])
            .map_err(storage_error)?;
        Ok(())
    }
}

fn validate_path(path: &str) -> HostResult<()> {
    let invalid = || HostError {
        code: "invalid_path",
        message: "Draft paths must be safe, vault-relative paths.".into(),
    };

    if path.is_empty()
        || path.contains('\\')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        || Path::new(path).is_absolute()
        || Path::new(path)
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(invalid());
    }
    Ok(())
}

fn storage_error(error: rusqlite::Error) -> HostError {
    HostError {
        code: "storage",
        message: format!("Could not access saved conflict text: {error}"),
    }
}

fn core_storage_error(error: notes_core::Error) -> HostError {
    HostError {
        code: "storage",
        message: format!("The linked SQLite version is not supported: {error}"),
    }
}

use rusqlite::OptionalExtension;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_store_uses_the_supported_sqlite_floor_and_safe_profile() {
        let dir = tempfile::tempdir().unwrap();
        let store = DraftStore::open(&dir.path().join("drafts.sqlite")).unwrap();
        let connection = store.connection.lock().unwrap();
        let journal_mode: String = connection
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .unwrap();
        let synchronous: i64 = connection
            .pragma_query_value(None, "synchronous", |row| row.get(0))
            .unwrap();
        let foreign_keys: i64 = connection
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .unwrap();
        let busy_timeout: i64 = connection
            .pragma_query_value(None, "busy_timeout", |row| row.get(0))
            .unwrap();
        let journal_size_limit: i64 = connection
            .pragma_query_value(None, "journal_size_limit", |row| row.get(0))
            .unwrap();

        assert!(notes_core::index::ensure_supported_sqlite_version().is_ok());
        assert_eq!(journal_mode.to_ascii_lowercase(), "wal");
        assert_eq!(synchronous, 2, "FULL");
        assert_eq!(foreign_keys, 1);
        assert_eq!(busy_timeout, 2000);
        assert_eq!(journal_size_limit, 64 * 1024 * 1024);
    }

    #[test]
    fn restoring_a_snapshot_adds_missing_drafts_and_keeps_local_ones() {
        let dir = tempfile::tempdir().unwrap();
        let backup = DraftStore::open(&dir.path().join("backup.sqlite")).unwrap();
        backup.put("Alpha.md", "from backup").unwrap();
        backup.put("entry.md", "older text").unwrap();
        drop(backup);
        let snapshot = dir.path().join("snapshot.sqlite");
        Connection::open(dir.path().join("backup.sqlite"))
            .unwrap()
            .backup(
                rusqlite::MAIN_DB,
                &snapshot,
                None::<fn(rusqlite::backup::Progress)>,
            )
            .unwrap();

        let local = DraftStore::open(&dir.path().join("local.sqlite")).unwrap();
        local.put("entry.md", "newer local text").unwrap();
        let drafts = read_snapshot(&snapshot).unwrap();
        let (restored, kept) = local.merge(&drafts).unwrap();

        assert_eq!(restored, vec!["Alpha.md".to_string()]);
        assert_eq!(kept, vec!["entry.md".to_string()]);
        assert_eq!(
            local.read("Alpha.md").unwrap().as_deref(),
            Some("from backup")
        );
        assert_eq!(
            local.read("entry.md").unwrap().as_deref(),
            Some("newer local text")
        );
        let siblings: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with("snapshot"))
            .collect();
        assert_eq!(siblings, vec!["snapshot.sqlite".to_string()]);
    }
}
