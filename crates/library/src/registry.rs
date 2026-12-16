//! Store layer: the library registry, `library/library.sqlite`. It lists the works, their
//! indexing status, which vaults use them, pins and dismissals, and library settings.
//! It is device-local app data and never sits in a vault (E1, D50).

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::Result;
use crate::source::SourceFormat;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WorkStatus {
    /// Waiting for the indexer.
    Queued,
    Indexing,
    Paused,
    /// Every pass is done.
    Ready,
    Failed,
    /// The source cannot be read (moved, unplugged, evicted). Its index is kept.
    Unavailable,
}

impl WorkStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Indexing => "indexing",
            Self::Paused => "paused",
            Self::Ready => "ready",
            Self::Failed => "failed",
            Self::Unavailable => "unavailable",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "indexing" => Self::Indexing,
            "paused" => Self::Paused,
            "ready" => Self::Ready,
            "failed" => Self::Failed,
            "unavailable" => Self::Unavailable,
            _ => Self::Queued,
        }
    }
}

/// A work as the library manager shows it.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct WorkInfo {
    pub id: String,
    pub name: String,
    pub format: SourceFormat,
    pub source_path: String,
    pub status: WorkStatus,
    /// The last pass every article has finished (0 to 4).
    pub passes_done: u8,
    #[ts(type = "number")]
    pub article_count: u64,
    #[ts(type = "number")]
    pub source_bytes: u64,
    #[ts(type = "number")]
    pub index_bytes: u64,
    /// Entries that could not be read and were left out.
    #[ts(type = "number")]
    pub skipped_entries: u64,
    /// Higher ranks first among equal matches.
    pub priority: i32,
    /// Indexed with titles, aliases and leads only.
    pub light: bool,
    /// Whether the vault the request named uses this work.
    pub enabled: bool,
    pub license: Option<String>,
    pub attribution: Option<String>,
    pub source_url: Option<String>,
    pub language: Option<String>,
    pub error: Option<String>,
}

/// A person's mark on an article for one note (E4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    Pin,
    Dismiss,
}

impl Mark {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pin => "pin",
            Self::Dismiss => "dismiss",
        }
    }
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS works(
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  format TEXT NOT NULL,
  source_path TEXT NOT NULL UNIQUE,
  added_at TEXT NOT NULL,
  status TEXT NOT NULL,
  passes_done INTEGER NOT NULL DEFAULT 0,
  article_count INTEGER NOT NULL DEFAULT 0,
  source_bytes INTEGER NOT NULL DEFAULT 0,
  index_bytes INTEGER NOT NULL DEFAULT 0,
  skipped_entries INTEGER NOT NULL DEFAULT 0,
  priority INTEGER NOT NULL DEFAULT 0,
  light INTEGER NOT NULL DEFAULT 0,
  license TEXT,
  attribution TEXT,
  source_url TEXT,
  language TEXT,
  error TEXT
);
CREATE TABLE IF NOT EXISTS vault_works(
  vault_key TEXT NOT NULL,
  work_id TEXT NOT NULL REFERENCES works(id) ON DELETE CASCADE,
  enabled INTEGER NOT NULL,
  PRIMARY KEY(vault_key, work_id)
);
CREATE TABLE IF NOT EXISTS marks(
  vault_key TEXT NOT NULL,
  note_key TEXT NOT NULL,
  work_id TEXT NOT NULL REFERENCES works(id) ON DELETE CASCADE,
  article_id TEXT NOT NULL,
  mark TEXT NOT NULL CHECK (mark IN ('pin', 'dismiss')),
  PRIMARY KEY(vault_key, note_key, work_id, article_id)
);
CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
"#;

const WORK_COLUMNS: &str = "w.id, w.name, w.format, w.source_path, w.status, w.passes_done, \
    w.article_count, w.source_bytes, w.index_bytes, w.skipped_entries, w.priority, w.light, \
    w.license, w.attribution, w.source_url, w.language, w.error";

fn work_row(row: &rusqlite::Row<'_>, enabled: bool) -> rusqlite::Result<WorkInfo> {
    let format: String = row.get(2)?;
    let status: String = row.get(4)?;
    Ok(WorkInfo {
        id: row.get(0)?,
        name: row.get(1)?,
        format: SourceFormat::parse(&format).unwrap_or(SourceFormat::Folder),
        source_path: row.get(3)?,
        status: WorkStatus::parse(&status),
        passes_done: row.get(5)?,
        article_count: row.get::<_, i64>(6)? as u64,
        source_bytes: row.get::<_, i64>(7)? as u64,
        index_bytes: row.get::<_, i64>(8)? as u64,
        skipped_entries: row.get::<_, i64>(9)? as u64,
        priority: row.get(10)?,
        light: row.get(11)?,
        enabled,
        license: row.get(12)?,
        attribution: row.get(13)?,
        source_url: row.get(14)?,
        language: row.get(15)?,
        error: row.get(16)?,
    })
}

/// What the indexer reports back into the registry after a step.
#[derive(Debug, Clone, Default)]
pub struct WorkCounts {
    pub passes_done: u8,
    pub article_count: u64,
    pub index_bytes: u64,
    pub skipped_entries: u64,
}

pub struct NewWork<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub format: SourceFormat,
    pub source_path: &'a str,
    pub source_bytes: u64,
    pub light: bool,
    pub license: Option<&'a str>,
    pub attribution: Option<&'a str>,
    pub source_url: Option<&'a str>,
    pub language: Option<&'a str>,
}

pub struct Registry {
    connection: Connection,
}

impl Registry {
    pub fn open(path: &Path) -> Result<Self> {
        notes_core::index::ensure_supported_sqlite_version()?;
        let connection = Connection::open(path)?;
        crate::store::configure(&connection, true)?;
        connection.execute_batch(SCHEMA)?;
        Ok(Self { connection })
    }

    /// A free work ID made from `name`.
    pub fn unique_id(&self, name: &str) -> Result<String> {
        let base = crate::normalize::slug(name);
        let mut candidate = base.clone();
        let mut n = 2;
        while self.work(&candidate, None)?.is_some() {
            candidate = format!("{base}-{n}");
            n += 1;
        }
        Ok(candidate)
    }

    pub fn insert(&self, work: &NewWork<'_>) -> Result<()> {
        self.connection.execute(
            "INSERT INTO works(id, name, format, source_path, added_at, status, source_bytes,
               light, license, attribution, source_url, language)
             VALUES (?1, ?2, ?3, ?4, datetime('now'), 'queued', ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                work.id,
                work.name,
                work.format.as_str(),
                work.source_path,
                work.source_bytes as i64,
                work.light,
                work.license,
                work.attribution,
                work.source_url,
                work.language,
            ],
        )?;
        Ok(())
    }

    /// The work, with `enabled` for `vault_key` (a work no vault disabled is enabled).
    pub fn work(&self, id: &str, vault_key: Option<&str>) -> Result<Option<WorkInfo>> {
        let enabled = self.enabled(id, vault_key)?;
        Ok(self
            .connection
            .query_row(
                &format!("SELECT {WORK_COLUMNS} FROM works w WHERE w.id = ?1"),
                [id],
                |row| work_row(row, enabled),
            )
            .optional()?)
    }

    pub fn works(&self, vault_key: Option<&str>) -> Result<Vec<WorkInfo>> {
        let mut statement = self.connection.prepare(&format!(
            "SELECT {WORK_COLUMNS}, coalesce(v.enabled, 1) FROM works w
             LEFT JOIN vault_works v ON v.work_id = w.id AND v.vault_key = ?1
             ORDER BY w.priority DESC, w.name COLLATE NOCASE, w.id"
        ))?;
        let rows = statement.query_map([vault_key.unwrap_or("")], |row| {
            let enabled: bool = row.get(17)?;
            work_row(row, enabled)
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn by_source(&self, source_path: &str) -> Result<Option<String>> {
        Ok(self
            .connection
            .query_row(
                "SELECT id FROM works WHERE source_path = ?1",
                [source_path],
                |row| row.get(0),
            )
            .optional()?)
    }

    fn enabled(&self, id: &str, vault_key: Option<&str>) -> Result<bool> {
        let Some(vault_key) = vault_key else {
            return Ok(true);
        };
        Ok(self
            .connection
            .query_row(
                "SELECT enabled FROM vault_works WHERE vault_key = ?1 AND work_id = ?2",
                [vault_key, id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(true))
    }

    pub fn set_enabled(&self, vault_key: &str, id: &str, enabled: bool) -> Result<()> {
        self.connection.execute(
            "INSERT INTO vault_works(vault_key, work_id, enabled) VALUES (?1, ?2, ?3)
             ON CONFLICT(vault_key, work_id) DO UPDATE SET enabled = excluded.enabled",
            params![vault_key, id, enabled],
        )?;
        Ok(())
    }

    pub fn set_priority(&self, id: &str, priority: i32) -> Result<()> {
        self.connection.execute(
            "UPDATE works SET priority = ?2 WHERE id = ?1",
            params![id, priority],
        )?;
        Ok(())
    }

    pub fn set_light(&self, id: &str, light: bool) -> Result<()> {
        self.connection.execute(
            "UPDATE works SET light = ?2 WHERE id = ?1",
            params![id, light],
        )?;
        Ok(())
    }

    pub fn set_status(&self, id: &str, status: WorkStatus, error: Option<&str>) -> Result<()> {
        self.connection.execute(
            "UPDATE works SET status = ?2, error = ?3 WHERE id = ?1",
            params![id, status.as_str(), error],
        )?;
        Ok(())
    }

    pub fn set_counts(&self, id: &str, counts: &WorkCounts) -> Result<()> {
        self.connection.execute(
            "UPDATE works SET passes_done = ?2, article_count = ?3, index_bytes = ?4,
               skipped_entries = ?5 WHERE id = ?1",
            params![
                id,
                counts.passes_done,
                counts.article_count as i64,
                counts.index_bytes as i64,
                counts.skipped_entries as i64
            ],
        )?;
        Ok(())
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        self.connection
            .execute("DELETE FROM works WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Sets or clears a pin or dismissal for an article on one note.
    pub fn set_mark(
        &self,
        vault_key: &str,
        note_key: &str,
        work_id: &str,
        article_id: &str,
        mark: Option<Mark>,
    ) -> Result<()> {
        match mark {
            Some(mark) => self.connection.execute(
                "INSERT INTO marks(vault_key, note_key, work_id, article_id, mark)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(vault_key, note_key, work_id, article_id)
                 DO UPDATE SET mark = excluded.mark",
                params![vault_key, note_key, work_id, article_id, mark.as_str()],
            )?,
            None => self.connection.execute(
                "DELETE FROM marks WHERE vault_key = ?1 AND note_key = ?2 AND work_id = ?3
                   AND article_id = ?4",
                params![vault_key, note_key, work_id, article_id],
            )?,
        };
        Ok(())
    }

    /// `(work_id, article_id, mark)` for one note.
    pub fn marks(&self, vault_key: &str, note_key: &str) -> Result<Vec<(String, String, Mark)>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT work_id, article_id, mark FROM marks WHERE vault_key = ?1 AND note_key = ?2",
        )?;
        let rows = statement.query_map([vault_key, note_key], |row| {
            let mark: String = row.get(2)?;
            Ok((
                row.get(0)?,
                row.get(1)?,
                if mark == "pin" {
                    Mark::Pin
                } else {
                    Mark::Dismiss
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .connection
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<()> {
        match value {
            Some(value) => self.connection.execute(
                "INSERT INTO settings(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [key, value],
            )?,
            None => self
                .connection
                .execute("DELETE FROM settings WHERE key = ?1", [key])?,
        };
        Ok(())
    }
}
