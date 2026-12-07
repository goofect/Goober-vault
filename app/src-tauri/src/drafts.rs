//! Conflict text stored outside the vault and scoped to one vault's app-data database.

use std::path::{Component, Path};
use std::sync::Mutex;

use rusqlite::{Connection, params};

use crate::{HostError, HostResult};

pub struct DraftStore {
    connection: Mutex<Connection>,
}

impl DraftStore {
    pub fn open(path: &Path) -> HostResult<DraftStore> {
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

use rusqlite::OptionalExtension;
