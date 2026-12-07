//! The index: a SQLite database OUTSIDE the vault, derived entirely from the vault's files
//! and safe to delete at any time. It never holds note bodies:
//!
//! - `fts` is a contentless FTS5 table (`content=''`, `contentless_delete=1`). It stores
//!   the search terms only; snippets are cut from the file itself, read on demand.
//! - There are no triggers. Every change to a note is written by `write_note` inside the
//!   sync transaction, which deletes the note's old FTS row and inserts the new one.
//!
//! One writer: `Index` is owned by a single worker thread (see `session.rs`); everything
//! else reads through `IndexReader`, a separate read-only connection. WAL lets readers
//! run while the writer writes, but a read can still wait (for example on a checkpoint),
//! so both sides set a busy timeout, and a read that still times out returns the
//! retryable `index_busy` error rather than blocking the UI.
//!
//! Rebuild: when SQLite reports corruption/not-a-database, the schema version differs, or
//! `PRAGMA quick_check` fails, `Index::open` deletes the derived cache and starts again
//! (and says why). Busy, permission, and other operational errors are returned without
//! deleting the index. `Index::rebuild` clears every table in place and re-syncs from the
//! vault, so readers keep a valid connection throughout.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use serde::Serialize;
use ts_rs::TS;

use crate::Result;
use crate::markdown::{Analysis, AnchorStatus, analyze};
use crate::note::{NoteFile, Revision};
use crate::vault::{Diagnostic, DiagnosticKind, EntryKind, TreeEntry, Vault};

/// One indexed link that resolves to a note, without loading either note body.
#[derive(Debug, Clone, Serialize, TS)]
pub struct Backlink {
    /// The vault-relative path of the note containing this link.
    pub source_path: String,
    /// The source text's target, including any heading or block fragment.
    pub target: String,
    /// The 1-based source line containing the link.
    pub line: u32,
}

/// Bump when the schema changes; an index with another version is rebuilt.
const SCHEMA_VERSION: i64 = 1;
/// Notes read and parsed in parallel per step, so only this many bodies are in memory.
const CHUNK: usize = 16;
/// How long either side waits on a lock before giving up with a retryable error.
const BUSY_TIMEOUT: Duration = Duration::from_millis(2000);

const SCHEMA: &str = "
CREATE TABLE files(
  id INTEGER PRIMARY KEY,          -- the note's identity; kept across renames
  path TEXT NOT NULL UNIQUE,       -- its current location
  size INTEGER NOT NULL,
  mtime_ms INTEGER,
  hash TEXT NOT NULL,              -- BLAKE3 of the bytes indexed
  title TEXT NOT NULL,
  lossy INTEGER NOT NULL DEFAULT 0,
  frontmatter_raw TEXT,            -- exact YAML text: the authority
  frontmatter_json TEXT            -- the same data as a JSON tree, NULL if the YAML is invalid
);
CREATE TABLE blocks(
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  ordinal INTEGER NOT NULL,        -- location
  kind TEXT NOT NULL,
  line_start INTEGER NOT NULL,     -- location (1-based, inclusive)
  line_end INTEGER NOT NULL,
  byte_start INTEGER NOT NULL,     -- location: exact source range, end exclusive,
  byte_end INTEGER NOT NULL,       --   valid for the revision in files.hash only
  anchor TEXT,                     -- identity: an authored ^id, or NULL
  anchor_status TEXT,              -- 'primary' | 'duplicate' | NULL
  heading_path TEXT,               -- generated location for headings, e.g. 'Intro#Details'
  PRIMARY KEY(file_id, ordinal)
);
CREATE INDEX blocks_by_anchor ON blocks(file_id, anchor COLLATE NOCASE) WHERE anchor IS NOT NULL;
CREATE TABLE links(
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  ordinal INTEGER NOT NULL,
  target TEXT NOT NULL,
  kind TEXT NOT NULL,
  line INTEGER NOT NULL,
  PRIMARY KEY(file_id, ordinal)
);
CREATE INDEX links_by_target ON links(target);
CREATE TABLE file_diagnostics(
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  kind TEXT NOT NULL,
  message TEXT NOT NULL
);
CREATE VIRTUAL TABLE fts USING fts5(
  title, body,
  content='', contentless_delete=1,
  tokenize='unicode61 remove_diacritics 2'
);
";

#[derive(Debug, Clone, Default, Serialize)]
pub struct SyncReport {
    pub added: Vec<String>,
    /// Notes whose content changed since the index last saw them, with the new revision.
    pub changed: Vec<(String, Revision)>,
    pub removed: Vec<String>,
    /// Detected by content hash: a note that disappeared and one that appeared with the
    /// same bytes in the same sync. The index keeps its identity (files.id).
    pub renamed: Vec<(String, String)>,
    pub unchanged: u32,
    /// Why the index was rebuilt from scratch, if it was.
    pub rebuilt: Option<String>,
    pub ms: f64,
}

impl SyncReport {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.changed.is_empty()
            && self.removed.is_empty()
            && self.renamed.is_empty()
    }
}

struct Row {
    id: i64,
    hash: String,
}

pub struct Index {
    conn: Connection,
    path: PathBuf,
}

fn remove_db(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

enum OpenFailure {
    Rebuild(String),
    Fatal(rusqlite::Error),
}

impl OpenFailure {
    fn from_sql(error: rusqlite::Error) -> Self {
        match &error {
            rusqlite::Error::SqliteFailure(code, _)
                if matches!(
                    code.code,
                    rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
                ) =>
            {
                Self::Rebuild(error.to_string())
            }
            _ => Self::Fatal(error),
        }
    }

    fn into_sql(self) -> rusqlite::Error {
        match self {
            Self::Rebuild(reason) => rusqlite::Error::InvalidParameterName(reason),
            Self::Fatal(error) => error,
        }
    }
}

fn try_open(path: &Path) -> std::result::Result<Connection, OpenFailure> {
    let conn = Connection::open(path).map_err(OpenFailure::from_sql)?;
    let setup = || -> rusqlite::Result<i64> {
        // The index can always be rebuilt, so durability is traded for speed.
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_query_value(None, "user_version", |r| r.get(0))
    };
    match setup().map_err(OpenFailure::from_sql)? {
        0 => {
            conn.execute_batch(SCHEMA).map_err(OpenFailure::from_sql)?;
            conn.pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(OpenFailure::from_sql)?;
        }
        SCHEMA_VERSION => {
            let check: String = conn
                .query_row("PRAGMA quick_check", [], |r| r.get(0))
                .map_err(OpenFailure::from_sql)?;
            if check != "ok" {
                return Err(OpenFailure::Rebuild(format!(
                    "integrity check failed: {check}"
                )));
            }
        }
        other => {
            return Err(OpenFailure::Rebuild(format!(
                "schema version {other}, expected {SCHEMA_VERSION}"
            )));
        }
    }
    Ok(conn)
}

/// Turns what a person types into an FTS5 query: every word must match, as a prefix,
/// and nothing they type can be read as FTS5 syntax.
fn fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split_whitespace()
        .filter(|t| t.chars().any(char::is_alphanumeric))
        .map(|t| format!("\"{}\"*", t.replace('"', "\"\"")))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

fn note_title(entry: &TreeEntry) -> String {
    entry
        .name
        .strip_suffix(".md")
        .or_else(|| entry.name.strip_suffix(".MD"))
        .unwrap_or(&entry.name)
        .to_string()
}

impl DiagnosticKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DiagnosticKind::UnreadableFolder => "unreadable_folder",
            DiagnosticKind::UnreadableFile => "unreadable_file",
            DiagnosticKind::NameNotUtf8 => "name_not_utf8",
            DiagnosticKind::NotUtf8 => "not_utf8",
            DiagnosticKind::Symlink => "symlink",
            DiagnosticKind::SpecialFile => "special_file",
            DiagnosticKind::InvalidFrontmatter => "invalid_frontmatter",
            DiagnosticKind::DuplicateBlockId => "duplicate_block_id",
        }
    }

    fn parse(s: &str) -> Option<DiagnosticKind> {
        [
            DiagnosticKind::UnreadableFolder,
            DiagnosticKind::UnreadableFile,
            DiagnosticKind::NameNotUtf8,
            DiagnosticKind::NotUtf8,
            DiagnosticKind::Symlink,
            DiagnosticKind::SpecialFile,
            DiagnosticKind::InvalidFrontmatter,
            DiagnosticKind::DuplicateBlockId,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }
}

/// Writes everything the index knows about one note, replacing what was there.
fn write_note(
    tx: &Transaction<'_>,
    id: Option<i64>,
    entry: &TreeEntry,
    file: &NoteFile,
    analysis: &Analysis,
    lossy: bool,
) -> rusqlite::Result<i64> {
    let fm = analysis.frontmatter.as_ref();
    let fm_raw = fm.map(|f| f.raw.as_str());
    let fm_json = fm.and_then(|f| f.value.as_ref()).map(|v| v.to_string());
    let title = note_title(entry);
    let r = &file.revision;
    let id = match id {
        Some(id) => {
            tx.execute(
                "UPDATE files SET path=?2, size=?3, mtime_ms=?4, hash=?5, title=?6, lossy=?7,
                 frontmatter_raw=?8, frontmatter_json=?9 WHERE id=?1",
                params![
                    id,
                    entry.path,
                    r.size as i64,
                    r.mtime_ms.map(|m| m as i64),
                    r.hash,
                    title,
                    lossy,
                    fm_raw,
                    fm_json
                ],
            )?;
            tx.execute("DELETE FROM blocks WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM links WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM file_diagnostics WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM fts WHERE rowid=?1", [id])?;
            id
        }
        None => {
            tx.execute(
                "INSERT INTO files(path, size, mtime_ms, hash, title, lossy, frontmatter_raw, frontmatter_json)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![entry.path, r.size as i64, r.mtime_ms.map(|m| m as i64), r.hash, title, lossy, fm_raw, fm_json],
            )?;
            tx.last_insert_rowid()
        }
    };
    tx.execute(
        "INSERT INTO fts(rowid, title, body) VALUES(?1, ?2, ?3)",
        params![id, title, analysis.text],
    )?;

    let mut stmt = tx.prepare_cached(
        "INSERT INTO blocks(file_id, ordinal, kind, line_start, line_end, byte_start, byte_end, anchor, anchor_status, heading_path)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    for b in &analysis.blocks {
        let status = b.anchor_status.map(|s| match s {
            AnchorStatus::Primary => "primary",
            AnchorStatus::Duplicate => "duplicate",
        });
        stmt.execute(params![
            id,
            b.ordinal,
            b.kind,
            b.line_start,
            b.line_end,
            b.byte_start,
            b.byte_end,
            b.anchor,
            status,
            b.heading_path
        ])?;
    }
    let mut stmt = tx.prepare_cached(
        "INSERT INTO links(file_id, ordinal, target, kind, line) VALUES(?1, ?2, ?3, ?4, ?5)",
    )?;
    for (i, l) in analysis.links.iter().enumerate() {
        let kind = serde_json::to_value(l.kind)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default();
        stmt.execute(params![id, i as i64, l.target, kind, l.line])?;
    }
    let mut stmt = tx.prepare_cached(
        "INSERT INTO file_diagnostics(file_id, kind, message) VALUES(?1, ?2, ?3)",
    )?;
    if lossy {
        stmt.execute(params![
            id,
            DiagnosticKind::NotUtf8.as_str(),
            "Not valid UTF-8: shown with replacement characters and read-only."
        ])?;
    }
    for (kind, message) in &analysis.diagnostics {
        stmt.execute(params![id, kind.as_str(), message])?;
    }
    Ok(id)
}

impl Index {
    /// Opens the index at `path`, creating it, or rebuilding it if it is unusable.
    /// Returns the reason when it had to start over.
    pub fn open(path: &Path) -> Result<(Index, Option<String>)> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|source| crate::Error::Io {
                path: dir.to_path_buf(),
                source,
            })?;
        }
        let existed = path.exists();
        match try_open(path) {
            Ok(conn) => Ok((
                Index {
                    conn,
                    path: path.to_path_buf(),
                },
                None,
            )),
            Err(OpenFailure::Fatal(error)) => Err(error.into()),
            Err(OpenFailure::Rebuild(reason)) => {
                remove_db(path);
                let conn = try_open(path).map_err(OpenFailure::into_sql)?;
                let why = if existed { Some(reason) } else { None };
                Ok((
                    Index {
                        conn,
                        path: path.to_path_buf(),
                    },
                    why,
                ))
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// A read-only connection for queries. Any number may exist beside the one writer.
    pub fn reader(&self) -> Result<IndexReader> {
        let conn = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        Ok(IndexReader { conn })
    }

    /// Clears the index in place and builds it again from the vault.
    pub fn rebuild(&mut self, vault: &Vault) -> Result<SyncReport> {
        {
            let tx = self.conn.transaction()?;
            tx.execute("DELETE FROM files", [])?; // blocks, links and diagnostics cascade
            tx.execute("INSERT INTO fts(fts) VALUES('delete-all')", [])?;
            tx.commit()?;
        }
        let mut report = self.sync(vault)?;
        report.rebuilt = Some("rebuild requested".into());
        Ok(report)
    }

    /// Brings the index in line with the vault. Existing notes are streamed through BLAKE3
    /// even when size and mtime match, since external tools can preserve both. Bodies are
    /// loaded and parsed only when the hash changes, in bounded batches.
    pub fn sync(&mut self, vault: &Vault) -> Result<SyncReport> {
        let started = Instant::now();
        let mut report = SyncReport::default();

        let mut known: HashMap<String, Row> = HashMap::new();
        {
            let mut stmt = self.conn.prepare("SELECT id, path, hash FROM files")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(1)?,
                    Row {
                        id: r.get(0)?,
                        hash: r.get(2)?,
                    },
                ))
            })?;
            for row in rows {
                let (path, row) = row?;
                known.insert(path, row);
            }
        }

        let mut pending: Vec<(&TreeEntry, Option<Row>)> = Vec::new();
        let mut unchanged = Vec::new();
        let mut unreadable = Vec::new();
        for e in vault.notes() {
            match known.remove(&e.path) {
                Some(r) => match vault.note_revision(&e.path) {
                    Ok(revision) if revision.hash == r.hash => {
                        unchanged.push((r, revision));
                    }
                    Ok(_) => pending.push((e, Some(r))),
                    Err(_) => unreadable.push((e.path.clone(), r)),
                },
                None => pending.push((e, None)),
            }
        }
        // Whatever is left in `known` is gone from the vault, unless the walk could not
        // inspect that path. Keep those old rows until a later successful reconciliation
        // can distinguish a deletion from an unreadable folder or file.
        let unavailable: Vec<String> = vault
            .diagnostics()
            .into_iter()
            .filter(|d| {
                matches!(
                    d.kind,
                    DiagnosticKind::UnreadableFolder | DiagnosticKind::UnreadableFile
                )
            })
            .map(|d| d.path)
            .collect();
        let mut gone: Vec<(String, Row)> = known
            .into_iter()
            .filter(|(path, _)| {
                !unavailable.iter().any(|unreadable| {
                    path == unreadable
                        || (!unreadable.is_empty() && path.starts_with(&format!("{unreadable}/")))
                })
            })
            .collect();
        gone.sort_by(|a, b| a.0.cmp(&b.0));

        let tx = self.conn.transaction()?;
        for (row, revision) in unchanged {
            tx.execute(
                "UPDATE files SET size=?2, mtime_ms=?3 WHERE id=?1",
                params![
                    row.id,
                    revision.size as i64,
                    revision.mtime_ms.map(|m| m as i64)
                ],
            )?;
            report.unchanged += 1;
        }
        for (path, row) in unreadable {
            tx.execute("DELETE FROM fts WHERE rowid=?1", [row.id])?;
            tx.execute("DELETE FROM files WHERE id=?1", [row.id])?;
            report.removed.push(path);
        }
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        for chunk in pending.chunks(CHUNK) {
            let per = chunk.len().div_ceil(threads).max(1);
            let read: Vec<_> = std::thread::scope(|s| {
                let handles: Vec<_> = chunk
                    .chunks(per)
                    .map(|part| {
                        s.spawn(move || {
                            part.iter()
                                .map(|(e, _)| {
                                    vault.read_note_lossy(&e.path).ok().map(|(file, lossy)| {
                                        let analysis = analyze(&file.text_lossy());
                                        (file, analysis, lossy)
                                    })
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .flat_map(|h| h.join().unwrap_or_default())
                    .collect()
            });

            for ((entry, row), result) in chunk.iter().zip(read) {
                let Some((file, analysis, lossy)) = result else {
                    // Unreadable now (the read recorded a diagnostic). Drop stale index rows
                    // so search never shows content that can no longer be read.
                    if let Some(r) = row {
                        tx.execute("DELETE FROM fts WHERE rowid=?1", [r.id])?;
                        tx.execute("DELETE FROM files WHERE id=?1", [r.id])?;
                    }
                    continue;
                };
                match row {
                    Some(r) if r.hash == file.revision.hash => {
                        tx.execute(
                            "UPDATE files SET size=?2, mtime_ms=?3 WHERE id=?1",
                            params![
                                r.id,
                                file.revision.size as i64,
                                file.revision.mtime_ms.map(|m| m as i64)
                            ],
                        )?;
                        report.unchanged += 1;
                    }
                    Some(r) => {
                        write_note(&tx, Some(r.id), entry, &file, &analysis, lossy)?;
                        report
                            .changed
                            .push((entry.path.clone(), file.revision.clone()));
                    }
                    None => {
                        let renamed_from =
                            gone.iter().position(|(_, g)| g.hash == file.revision.hash);
                        if let Some(i) = renamed_from {
                            let (from, old) = gone.remove(i);
                            write_note(&tx, Some(old.id), entry, &file, &analysis, lossy)?;
                            report.renamed.push((from, entry.path.clone()));
                        } else {
                            write_note(&tx, None, entry, &file, &analysis, lossy)?;
                            report.added.push(entry.path.clone());
                        }
                    }
                }
            }
        }
        for (path, row) in gone {
            tx.execute("DELETE FROM fts WHERE rowid=?1", [row.id])?;
            tx.execute("DELETE FROM files WHERE id=?1", [row.id])?;
            report.removed.push(path);
        }
        tx.commit()?;
        report.ms = started.elapsed().as_secs_f64() * 1000.0;
        Ok(report)
    }
}

/// Read-only queries. Paths in, facts out; the frontend never sends SQL.
pub struct IndexReader {
    conn: Connection,
}

impl IndexReader {
    /// Notes matching every word (as a prefix), best first. Paths only: the caller reads
    /// the files for snippets.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<String>> {
        let Some(q) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare_cached(
            "SELECT f.path FROM fts JOIN files f ON f.id = fts.rowid
             WHERE fts MATCH ?1 ORDER BY bm25(fts, 10.0, 1.0) LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![q, limit as i64], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Finds links whose current vault resolution points at `target_path`. This scans the
    /// indexed link rows, not note bodies, so aliases, fragments, and note-name resolution
    /// follow the same rules as `Vault::resolve_link`.
    pub fn backlinks(&self, vault: &Vault, target_path: &str) -> Result<Vec<Backlink>> {
        let entry = vault.lookup(target_path)?;
        if entry.kind != EntryKind::Note {
            return Err(crate::Error::NotANote(target_path.to_string()));
        }

        let mut stmt = self.conn.prepare_cached(
            "SELECT f.path, l.target, l.line
             FROM links l JOIN files f ON f.id = l.file_id
             ORDER BY f.path, l.line, l.ordinal",
        )?;
        let mut rows = stmt.query([])?;
        let mut backlinks = Vec::new();
        while let Some(row) = rows.next()? {
            let source_path: String = row.get(0)?;
            let target: String = row.get(1)?;
            let line: u32 = row.get(2)?;
            if vault
                .resolve_link(&target)
                .is_some_and(|resolved| resolved.path == target_path)
            {
                backlinks.push(Backlink {
                    source_path,
                    target,
                    line,
                });
            }
        }
        Ok(backlinks)
    }

    /// The line of the block a link fragment points at: `^id` for an authored block ID
    /// (the first one if duplicated), otherwise a heading by its text or heading path.
    pub fn fragment_line(&self, path: &str, fragment: &str) -> Result<Option<u32>> {
        let sql = if let Some(id) = fragment.strip_prefix('^') {
            return Ok(self
                .conn
                .query_row(
                    "SELECT b.line_start FROM blocks b JOIN files f ON f.id = b.file_id
                     WHERE f.path = ?1 AND b.anchor = ?2 COLLATE NOCASE ORDER BY b.ordinal LIMIT 1",
                    params![path, id],
                    |r| r.get(0),
                )
                .optional()?);
        } else {
            "SELECT b.line_start FROM blocks b JOIN files f ON f.id = b.file_id
             WHERE f.path = ?1 AND b.kind = 'heading'
               AND (b.heading_path = ?2 COLLATE NOCASE OR b.heading_path LIKE '%#' || ?2 ESCAPE '\\' OR b.heading_path = ?2)
             ORDER BY b.ordinal LIMIT 1"
        };
        Ok(self
            .conn
            .query_row(sql, params![path, fragment], |r| r.get(0))
            .optional()?)
    }

    /// Diagnostics found in note content: invalid front matter, duplicate IDs, non-UTF-8.
    pub fn diagnostics(&self) -> Result<Vec<Diagnostic>> {
        let mut stmt = self.conn.prepare(
            "SELECT f.path, d.kind, d.message FROM file_diagnostics d JOIN files f ON f.id = d.file_id ORDER BY f.path",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (path, kind, message) = row?;
            if let Some(kind) = DiagnosticKind::parse(&kind) {
                out.push(Diagnostic {
                    path,
                    kind,
                    message,
                });
            }
        }
        Ok(out)
    }

    pub fn note_count(&self) -> Result<u64> {
        Ok(self
            .conn
            .query_row("SELECT count(*) FROM files", [], |r| r.get::<_, i64>(0))? as u64)
    }

    /// The front matter of a note: the exact YAML text and its JSON tree, if valid.
    pub fn frontmatter(&self, path: &str) -> Result<Option<(String, Option<serde_json::Value>)>> {
        let row: Option<(Option<String>, Option<String>)> = self
            .conn
            .query_row(
                "SELECT frontmatter_raw, frontmatter_json FROM files WHERE path = ?1",
                [path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.and_then(|(raw, json)| {
            raw.map(|raw| (raw, json.and_then(|j| serde_json::from_str(&j).ok())))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::sample;

    fn index_for(dir: &tempfile::TempDir) -> (tempfile::TempDir, Index) {
        let idx_dir = tempfile::tempdir().unwrap();
        let (idx, rebuilt) = Index::open(&idx_dir.path().join("v.sqlite")).unwrap();
        assert!(rebuilt.is_none());
        let _ = dir;
        (idx_dir, idx)
    }

    #[test]
    fn sync_adds_changes_renames_and_removes() {
        let dir = sample();
        let (_d, mut idx) = index_for(&dir);
        let r = idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
        assert_eq!(r.added.len(), 4);
        assert_eq!(
            idx.reader().unwrap().search("plan", 10).unwrap().len(),
            3,
            "two Plan notes by title, and 'see [[Plan]]'"
        );

        // Nothing changed: nothing is read again.
        let r = idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
        assert!(r.is_empty() && r.unchanged == 4, "{r:?}");

        fs::write(dir.path().join("A note.md"), "# A\nnew words about gardens").unwrap();
        fs::rename(
            dir.path().join("Projects/Plan.md"),
            dir.path().join("Projects/Roadmap.md"),
        )
        .unwrap();
        fs::remove_file(dir.path().join("Projects/Archive/Plan.md")).unwrap();
        let r = idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
        assert_eq!(
            r.changed.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(),
            ["A note.md"]
        );
        assert_eq!(
            r.renamed,
            [(
                "Projects/Plan.md".to_string(),
                "Projects/Roadmap.md".to_string()
            )]
        );
        assert_eq!(r.removed, ["Projects/Archive/Plan.md"]);
        assert_eq!(
            idx.reader().unwrap().search("gardens", 10).unwrap(),
            ["A note.md"]
        );
        assert_eq!(
            idx.reader().unwrap().search("roadmap", 10).unwrap(),
            ["Projects/Roadmap.md"]
        );
        assert_eq!(idx.reader().unwrap().note_count().unwrap(), 3);
    }

    #[test]
    fn rename_keeps_the_note_identity() {
        let dir = sample();
        let (_d, mut idx) = index_for(&dir);
        idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
        let id_of = |idx: &Index, p: &str| -> i64 {
            idx.conn
                .query_row("SELECT id FROM files WHERE path=?1", [p], |r| r.get(0))
                .unwrap()
        };
        let before = id_of(&idx, "Projects/Plan.md");
        fs::rename(
            dir.path().join("Projects/Plan.md"),
            dir.path().join("Moved.md"),
        )
        .unwrap();
        idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
        assert_eq!(id_of(&idx, "Moved.md"), before);
    }

    #[test]
    fn queries_cannot_inject_fts_syntax() {
        let dir = sample();
        let (_d, mut idx) = index_for(&dir);
        idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
        for q in [
            "\"",
            "NOT",
            "a OR",
            "*",
            "plan)",
            "-",
            "title:plan",
            "NEAR(a b)",
        ] {
            idx.reader()
                .unwrap()
                .search(q, 10)
                .unwrap_or_else(|e| panic!("{q}: {e}"));
        }
    }

    #[test]
    fn backlinks_resolve_names_fragments_and_markdown_targets() {
        let dir = sample();
        fs::write(
            dir.path().join("Other.md"),
            "See [[Plan#Goals]], [explicit](Projects/Plan.md), and [[Missing]].\n",
        )
        .unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let (_index_dir, mut index) = index_for(&dir);
        index.sync(&vault).unwrap();

        let backlinks = index
            .reader()
            .unwrap()
            .backlinks(&vault, "Projects/Plan.md")
            .unwrap();
        let got: Vec<_> = backlinks
            .iter()
            .map(|link| (link.source_path.as_str(), link.target.as_str(), link.line))
            .collect();
        assert_eq!(
            got,
            [
                ("Other.md", "Plan#Goals", 1),
                ("Other.md", "Projects/Plan.md", 1),
                ("b note.md", "Plan", 2),
            ]
        );
    }

    #[test]
    fn fragments_resolve_by_anchor_and_heading() {
        let dir = sample();
        fs::write(
            dir.path().join("Doc.md"),
            "# Intro\n\ntext ^first\n\n## Goals\n\nmore ^FIRST\n",
        )
        .unwrap();
        let (_d, mut idx) = index_for(&dir);
        idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
        assert_eq!(
            idx.reader()
                .unwrap()
                .fragment_line("Doc.md", "^first")
                .unwrap(),
            Some(3),
            "first of the duplicates"
        );
        assert_eq!(
            idx.reader()
                .unwrap()
                .fragment_line("Doc.md", "Goals")
                .unwrap(),
            Some(5)
        );
        assert_eq!(
            idx.reader()
                .unwrap()
                .fragment_line("Doc.md", "Intro#Goals")
                .unwrap(),
            Some(5)
        );
        assert_eq!(
            idx.reader()
                .unwrap()
                .fragment_line("Doc.md", "^missing")
                .unwrap(),
            None
        );
        let d = idx.reader().unwrap().diagnostics().unwrap();
        assert!(
            d.iter()
                .any(|d| d.path == "Doc.md" && d.kind == DiagnosticKind::DuplicateBlockId)
        );
    }

    #[test]
    fn frontmatter_is_stored_as_raw_and_tree() {
        let dir = sample();
        fs::write(
            dir.path().join("Meta.md"),
            "---\ntags: [a, b]\nnested:\n  k: 1\n---\nx\n",
        )
        .unwrap();
        let (_d, mut idx) = index_for(&dir);
        idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
        let (raw, value) = idx
            .reader()
            .unwrap()
            .frontmatter("Meta.md")
            .unwrap()
            .unwrap();
        assert_eq!(raw, "tags: [a, b]\nnested:\n  k: 1");
        assert_eq!(
            value.unwrap(),
            serde_json::json!({"tags": ["a", "b"], "nested": {"k": 1}})
        );
    }

    #[test]
    fn a_damaged_index_is_rebuilt() {
        let idx_dir = tempfile::tempdir().unwrap();
        let path = idx_dir.path().join("v.sqlite");
        fs::write(&path, b"this is not a database").unwrap();
        let (_idx, rebuilt) = Index::open(&path).unwrap();
        assert!(rebuilt.is_some());
    }
}
