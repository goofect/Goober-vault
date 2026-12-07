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

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::catalog::{AppPropertyEntry, BlockFingerprint, Catalog};
use crate::markdown::{Analysis, AnchorStatus, LinkKind, analyze, link_name};
use crate::metadata::{
    EffectiveProperty, ExtractedProperty, FieldSchema, PropertyOrigin, PropertyType,
    ResolvedSchema, SchemaRegistry, block_fingerprints, extract_properties,
    resolve_effective_properties,
};
use crate::note::{NoteFile, Revision};
use crate::vault::{Diagnostic, DiagnosticKind, EntryKind, TreeEntry, Vault};
use crate::{Error, Result};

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

/// A tag and how many notes carry it (in the body or in front matter `tags`).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct TagCount {
    pub name: String,
    pub notes: u32,
}

/// A note offered while typing a link: matched by its name or one of its aliases.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LinkSuggestion {
    pub path: String,
    pub title: String,
    /// The alias that matched, when it was not the name.
    pub alias: Option<String>,
}

/// A heading a link can point at (`[[Note#Heading]]`).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct HeadingAnchor {
    pub text: String,
    /// The full path Obsidian accepts, e.g. "Intro#Details".
    pub path: String,
    pub line: u32,
}

/// An authored block ID a link can point at (`[[Note#^id]]`).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct BlockAnchor {
    pub id: String,
    pub kind: String,
    pub line: u32,
}

/// A revision-independent handle for a block. Authored anchors stay portable; generated
/// IDs are catalog identities (or deterministic provisional handles until first write).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockRef {
    pub note: String,
    pub block_id: String,
}

/// One block in a note listing. Source ranges stay inside the core.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct IndexedBlock {
    pub block: BlockRef,
    pub kind: String,
    pub line: u32,
    pub authored_anchor: Option<String>,
    pub heading_path: Option<String>,
    pub can_make_portable: bool,
    pub can_move: bool,
}

/// Blocks from one exact indexed note revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct NoteBlocks {
    pub revision: Revision,
    pub blocks: Vec<IndexedBlock>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexedBlockReferrer {
    pub note: String,
    pub revision: Revision,
}

/// What can follow `#` in a link to one note.
#[derive(Debug, Clone, Default, PartialEq, Serialize, TS)]
pub struct NoteAnchors {
    pub headings: Vec<HeadingAnchor>,
    pub blocks: Vec<BlockAnchor>,
}

/// A front matter key and how many notes use it.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct PropertyKey {
    pub key: String,
    pub notes: u32,
}

/// Bump when the schema changes; an index with another version is rebuilt.
const SCHEMA_VERSION: i64 = 8;
/// Notes read and parsed in parallel per step, so only this many bodies are in memory.
const CHUNK: usize = 16;
/// How long either side waits on a lock before giving up with a retryable error.
const BUSY_TIMEOUT: Duration = Duration::from_millis(2000);
/// Keep a large WAL from lingering after an idle checkpoint.
const JOURNAL_SIZE_LIMIT_BYTES: i64 = 64 * 1024 * 1024;
const SQLITE_3_51_3: i32 = 3_051_003;
const SQLITE_3_52_0: i32 = 3_052_000;
const SQLITE_3_53_0: i32 = 3_053_000;

fn sqlite_version_is_supported(version: i32) -> bool {
    (SQLITE_3_51_3..SQLITE_3_52_0).contains(&version) || version >= SQLITE_3_53_0
}

fn check_sqlite_version(version: i32, label: &str) -> Result<()> {
    if sqlite_version_is_supported(version) {
        Ok(())
    } else {
        Err(Error::UnsupportedSqliteVersion(label.to_owned()))
    }
}

pub(crate) fn ensure_supported_sqlite_version() -> Result<()> {
    check_sqlite_version(rusqlite::version_number(), rusqlite::version())
}

const SCHEMA: &str = "
CREATE TABLE files(
  id INTEGER PRIMARY KEY,          -- the note's identity; kept across renames
  path TEXT NOT NULL UNIQUE,       -- its current location
  size INTEGER NOT NULL,
  mtime_ms INTEGER,
  hash TEXT NOT NULL,              -- BLAKE3 of the bytes indexed
  title TEXT NOT NULL,
  title_key TEXT NOT NULL,         -- title in lower case, for lookups
  lossy INTEGER NOT NULL DEFAULT 0,
  frontmatter_raw TEXT,            -- exact YAML text: the authority
  frontmatter_json TEXT            -- the same data as a JSON tree, NULL if the YAML is invalid
);
CREATE TABLE blocks(
  block_id TEXT NOT NULL UNIQUE,  -- durable identity minted in the vault catalog
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  parent_id TEXT REFERENCES blocks(block_id) DEFERRABLE INITIALLY DEFERRED,
  ordinal INTEGER NOT NULL,        -- location
  kind TEXT NOT NULL,
  task_status TEXT,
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
CREATE INDEX blocks_by_id ON blocks(block_id);
CREATE INDEX blocks_by_parent ON blocks(parent_id);
CREATE TABLE block_aliases(alias_id TEXT PRIMARY KEY, canonical_id TEXT NOT NULL);
CREATE VIEW block_resolution AS
  SELECT block_id AS ref_id, block_id, file_id FROM blocks
  UNION ALL SELECT a.alias_id, b.block_id, b.file_id FROM block_aliases a JOIN blocks b ON b.block_id=a.canonical_id;
CREATE TABLE links(
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  ordinal INTEGER NOT NULL,
  target TEXT NOT NULL,
  kind TEXT NOT NULL,
  line INTEGER NOT NULL,
  PRIMARY KEY(file_id, ordinal)
);
CREATE INDEX links_by_target ON links(target);
CREATE TABLE properties(
  property_id INTEGER PRIMARY KEY,
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  block_id TEXT REFERENCES blocks(block_id) ON DELETE CASCADE,
  key TEXT NOT NULL,
  origin TEXT NOT NULL CHECK(origin IN ('frontmatter','line','span','catalog')),
  value_type TEXT NOT NULL CHECK(value_type IN ('text','number','boolean','date','datetime','link','enum','list')),
  value_text TEXT,
  value_num REAL,
  value_json TEXT CHECK(value_json IS NULL OR json_valid(value_json)),
  span_start INTEGER,
  span_end INTEGER,
  conflict INTEGER NOT NULL DEFAULT 0 CHECK(conflict IN (0,1)),
  CHECK((span_start IS NULL)=(span_end IS NULL))
);
CREATE INDEX properties_by_block ON properties(block_id,key);
CREATE INDEX properties_by_file ON properties(file_id,key) WHERE block_id IS NULL;
CREATE TABLE field_rules(
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  key TEXT NOT NULL,
  value_type TEXT NOT NULL,
  merge_mode TEXT NOT NULL DEFAULT 'override' CHECK(merge_mode IN ('override','nearest','union','intersect','min','max')),
  storage TEXT NOT NULL DEFAULT 'markdown' CHECK(storage IN ('markdown','app')),
  schema_id TEXT,
  default_json TEXT CHECK(default_json IS NULL OR json_valid(default_json)),
  placement TEXT,
  enum_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(enum_json)),
  minimum REAL,
  maximum REAL,
  auto_link INTEGER NOT NULL DEFAULT 0 CHECK(auto_link IN (0,1)),
  canonicalize_aliases INTEGER NOT NULL DEFAULT 0 CHECK(canonicalize_aliases IN (0,1)),
  widget TEXT,
  formula TEXT,
  mirror TEXT,
  relation INTEGER NOT NULL DEFAULT 0 CHECK(relation IN (0,1)),
  PRIMARY KEY(file_id,key)
) WITHOUT ROWID;
CREATE TABLE metadata_diagnostics(
  diagnostic_id INTEGER PRIMARY KEY,
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  block_id TEXT,
  property_id INTEGER,
  code TEXT NOT NULL,
  severity TEXT NOT NULL CHECK(severity IN ('error','warning','info')),
  message TEXT NOT NULL,
  schema_id TEXT,
  key TEXT,
  span_start INTEGER,
  span_end INTEGER
);
CREATE TABLE metadata_state(key TEXT PRIMARY KEY,value TEXT NOT NULL) WITHOUT ROWID;
CREATE VIEW block_ancestry AS
  WITH RECURSIVE walk(block_id,ancestor_id,depth) AS (
    SELECT block_id,block_id,0 FROM blocks
    UNION ALL
    SELECT w.block_id,b.parent_id,w.depth+1 FROM walk w JOIN blocks b ON b.block_id=w.ancestor_id
      WHERE b.parent_id IS NOT NULL AND w.depth<256
  ) SELECT block_id,ancestor_id,depth FROM walk;
CREATE VIEW property_candidates AS
  SELECT a.block_id AS target_id,p.key,p.property_id,a.depth FROM block_ancestry a JOIN properties p ON p.block_id=a.ancestor_id
  UNION ALL
  SELECT b.block_id,p.key,p.property_id,1+(SELECT MAX(x.depth) FROM block_ancestry x WHERE x.block_id=b.block_id)
    FROM blocks b JOIN properties p ON p.file_id=b.file_id AND p.block_id IS NULL;
CREATE VIEW effective_properties AS
  WITH ranked AS (
    SELECT c.target_id,c.key,c.property_id,c.depth,
      ROW_NUMBER() OVER(PARTITION BY c.target_id,c.key ORDER BY c.depth,p.conflict DESC,p.property_id) AS rn
    FROM property_candidates c JOIN properties p ON p.property_id=c.property_id
  )
  SELECT r.target_id,r.key,p.value_type,
    CASE WHEN p.conflict=1 THEN NULL ELSE p.value_text END AS value_text,
    CASE WHEN p.conflict=1 THEN NULL ELSE p.value_num END AS value_num,
    CASE WHEN p.conflict=1 THEN NULL ELSE p.value_json END AS value_json,
    p.block_id AS source_block_id,p.origin,r.depth AS inheritance_depth,p.conflict AS has_conflict
  FROM ranked r JOIN properties p ON p.property_id=r.property_id WHERE r.rn=1;
CREATE TABLE tasks(
  block_id TEXT PRIMARY KEY REFERENCES blocks(block_id) ON DELETE CASCADE,
  status_char TEXT NOT NULL,
  done INTEGER NOT NULL CHECK(done IN (0,1)),
  counts INTEGER NOT NULL DEFAULT 1 CHECK(counts IN (0,1)),
  CHECK(counts=1 OR done=0)
);
CREATE VIEW block_task_rollup AS
  SELECT a.ancestor_id AS block_id,SUM(t.counts) AS task_count,SUM(t.done) AS completed_task_count,
    CASE WHEN SUM(t.counts)=0 THEN NULL ELSE 1.0*SUM(t.done)/SUM(t.counts) END AS task_progress
  FROM block_ancestry a JOIN tasks t ON t.block_id=a.block_id GROUP BY a.ancestor_id;
CREATE VIEW file_task_rollup AS
  SELECT b.file_id,SUM(t.counts) AS task_count,SUM(t.done) AS completed_task_count,
    CASE WHEN SUM(t.counts)=0 THEN NULL ELSE 1.0*SUM(t.done)/SUM(t.counts) END AS task_progress
  FROM tasks t JOIN blocks b ON b.block_id=t.block_id GROUP BY b.file_id;
CREATE TABLE tags(
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  tag TEXT NOT NULL,               -- as written, without '#'
  key TEXT NOT NULL,               -- lower case: tags compare case-insensitively
  line INTEGER                     -- body line; NULL for a front matter tag
);
CREATE INDEX tags_by_key ON tags(key);
CREATE TABLE aliases(
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  alias TEXT NOT NULL,             -- from front matter `aliases`
  key TEXT NOT NULL
);
CREATE INDEX aliases_by_key ON aliases(key);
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
    /// Durable block IDs that disappeared during this pass, with exact candidates only.
    pub identity_reviews: Vec<IdentityReview>,
    pub unchanged: u32,
    /// Notes read from disk to check their content hash.
    pub hashed: u32,
    /// Why the index was rebuilt from scratch, if it was.
    pub rebuilt: Option<String>,
    pub ms: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum IdentityMatch {
    AuthoredAnchor,
    ContentHash,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct IdentityCandidate {
    pub block_id: String,
    pub path: String,
    pub matched_by: IdentityMatch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct IdentityReview {
    pub block_id: String,
    pub from_path: String,
    pub anchor: Option<String>,
    pub fingerprint: BlockFingerprint,
    pub candidates: Vec<IdentityCandidate>,
    /// True only when one exact anchor/content candidate exists elsewhere and the
    /// same evidence is gone from the source note.
    pub probable_move: bool,
}

#[derive(Debug, Clone)]
struct PreviousBlockIdentity {
    block_id: String,
    path: String,
    anchor: Option<String>,
    fingerprint: BlockFingerprint,
}

#[derive(Debug, Clone)]
struct CurrentBlockIdentity {
    block_id: String,
    path: String,
    anchor: Option<String>,
    fingerprint: BlockFingerprint,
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
    size: i64,
    mtime_ms: Option<i64>,
}

/// How much of the vault a sync re-reads.
#[derive(Debug, Clone, Copy)]
pub enum SyncScope<'a> {
    /// Hash every note, even those whose size and modification time look unchanged
    /// (external tools can preserve both). Used on open, after missed events, on request.
    Full,
    /// Hash only notes that are new, whose size or modification time changed, or that are
    /// named here (paths the watcher or the app reported). Used for passes after events.
    Changed(&'a std::collections::HashSet<String>),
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
        conn.pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT_BYTES)?;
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
            DiagnosticKind::IndexInSyncRoot => "index_in_sync_root",
            DiagnosticKind::FileUnavailable => "file_unavailable",
            DiagnosticKind::Downloading => "downloading",
            DiagnosticKind::HydrationTimeout => "hydration_timeout",
            DiagnosticKind::ConflictCopy => "conflict_copy",
            DiagnosticKind::CaseCollision => "case_collision",
            DiagnosticKind::LayeredSync => "layered_sync",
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
            DiagnosticKind::IndexInSyncRoot,
            DiagnosticKind::FileUnavailable,
            DiagnosticKind::Downloading,
            DiagnosticKind::HydrationTimeout,
            DiagnosticKind::ConflictCopy,
            DiagnosticKind::CaseCollision,
            DiagnosticKind::LayeredSync,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }
}

/// The strings under a front matter key: a list's items, or a single value (which, for
/// `tags`, may be several separated by commas or spaces).
fn frontmatter_strings(
    value: Option<&serde_json::Value>,
    keys: &[&str],
    split: bool,
) -> Vec<String> {
    use serde_json::Value;
    let Some(Value::Object(map)) = value else {
        return Vec::new();
    };
    let scalar = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let mut out = Vec::new();
    for key in keys {
        let found = map
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v);
        let items: Vec<String> = match found {
            Some(Value::Array(items)) => items.iter().filter_map(scalar).collect(),
            Some(v) => scalar(v).into_iter().collect(),
            None => continue,
        };
        for item in items {
            if split {
                out.extend(
                    item.split(|c: char| c == ',' || c.is_whitespace())
                        .map(|t| t.trim_start_matches('#'))
                        .filter(|t| !t.is_empty())
                        .map(String::from),
                );
            } else if !item.trim().is_empty() {
                out.push(item.trim().to_string());
            }
        }
    }
    out
}

/// Front matter tags (`tags`, or the older `tag`), without any `#`.
pub fn frontmatter_tags(value: Option<&serde_json::Value>) -> Vec<String> {
    frontmatter_strings(value, &["tags", "tag"], true)
}

/// Front matter aliases (`aliases`, or the older `alias`).
pub fn frontmatter_aliases(value: Option<&serde_json::Value>) -> Vec<String> {
    frontmatter_strings(value, &["aliases", "alias"], false)
}

/// `LIKE` pattern text with its wildcards escaped (by `\`).
fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// A JSON path to one top-level key, quoted so any key works.
fn json_key_path(key: &str) -> String {
    format!("$.\"{}\"", key.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Writes everything the index knows about one note, replacing what was there.
#[derive(Clone, Copy)]
struct NoteWriteOptions<'a> {
    block_ids: &'a [String],
    app_properties: &'a HashMap<String, Vec<AppPropertyEntry>>,
    schemas: &'a SchemaRegistry,
    lossy: bool,
}

fn write_note(
    tx: &Transaction<'_>,
    id: Option<i64>,
    entry: &TreeEntry,
    file: &NoteFile,
    analysis: &Analysis,
    options: NoteWriteOptions<'_>,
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
                 frontmatter_raw=?8, frontmatter_json=?9, title_key=?10 WHERE id=?1",
                params![
                    id,
                    entry.path,
                    r.size as i64,
                    r.mtime_ms.map(|m| m as i64),
                    r.hash,
                    title,
                    options.lossy,
                    fm_raw,
                    fm_json,
                    title.to_lowercase()
                ],
            )?;
            tx.execute("DELETE FROM blocks WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM properties WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM metadata_diagnostics WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM field_rules WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM tags WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM aliases WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM links WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM file_diagnostics WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM fts WHERE rowid=?1", [id])?;
            id
        }
        None => {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO files(path, size, mtime_ms, hash, title, lossy, frontmatter_raw, frontmatter_json, title_key)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            stmt.execute(params![
                entry.path,
                r.size as i64,
                r.mtime_ms.map(|m| m as i64),
                r.hash,
                title,
                options.lossy,
                fm_raw,
                fm_json,
                title.to_lowercase()
            ])?;
            drop(stmt);
            tx.last_insert_rowid()
        }
    };
    let mut fts_stmt =
        tx.prepare_cached("INSERT INTO fts(rowid, title, body) VALUES(?1, ?2, ?3)")?;
    fts_stmt.execute(params![id, title, analysis.text])?;
    drop(fts_stmt);

    let mut stmt = tx.prepare_cached(
        "INSERT INTO blocks(block_id, file_id, parent_id, ordinal, kind, task_status, line_start, line_end, byte_start, byte_end, anchor, anchor_status, heading_path)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )?;
    for b in &analysis.blocks {
        let kind = if b.task_status.is_some() {
            "task"
        } else {
            b.kind
        };
        let status = b.anchor_status.map(|s| match s {
            AnchorStatus::Primary => "primary",
            AnchorStatus::Duplicate => "duplicate",
        });
        let parent_id = b
            .parent_ordinal
            .and_then(|ordinal| options.block_ids.get(ordinal as usize));
        stmt.execute(params![
            options
                .block_ids
                .get(b.ordinal as usize)
                .map(String::as_str)
                .unwrap_or(""),
            id,
            parent_id,
            b.ordinal,
            kind,
            b.task_status.map(|c| c.to_string()),
            b.line_start,
            b.line_end,
            b.byte_start,
            b.byte_end,
            b.anchor,
            status,
            b.heading_path
        ])?;
    }
    let source = file.text();
    if let Some(source) = source {
        let mut metadata = extract_properties(source, analysis, options.block_ids);
        for entry in options
            .app_properties
            .get(&entry.path)
            .into_iter()
            .flatten()
        {
            if entry.state.value.is_none() && !entry.state.conflicted {
                continue;
            }
            let value = entry.state.value.clone().unwrap_or(Value::Null);
            metadata
                .properties
                .push(crate::metadata::ExtractedProperty {
                    block_id: None,
                    block_ordinal: None,
                    key: entry.key.clone(),
                    origin: PropertyOrigin::Catalog,
                    value_type: crate::metadata::property_type(&value),
                    value,
                    value_span: None,
                    remove_span: crate::metadata::ByteSpan { start: 0, end: 0 },
                    conflicted: entry.state.conflicted,
                });
        }
        for (ordinal, block_id) in options.block_ids.iter().enumerate() {
            for entry in options.app_properties.get(block_id).into_iter().flatten() {
                if entry.state.value.is_none() && !entry.state.conflicted {
                    continue;
                }
                let value = entry.state.value.clone().unwrap_or(Value::Null);
                metadata
                    .properties
                    .push(crate::metadata::ExtractedProperty {
                        block_id: Some(block_id.clone()),
                        block_ordinal: Some(ordinal as u32),
                        key: entry.key.clone(),
                        origin: PropertyOrigin::Catalog,
                        value_type: crate::metadata::property_type(&value),
                        value,
                        value_span: None,
                        remove_span: crate::metadata::ByteSpan { start: 0, end: 0 },
                        conflicted: entry.state.conflicted,
                    });
            }
        }
        let mut origins = HashMap::<String, (bool, bool)>::new();
        for property in &metadata.properties {
            let seen = origins.entry(property.key.to_lowercase()).or_default();
            if property.origin == PropertyOrigin::Catalog {
                seen.1 = true;
            } else {
                seen.0 = true;
            }
        }
        for property in &mut metadata.properties {
            if origins
                .get(&property.key.to_lowercase())
                .is_some_and(|(markdown, catalog)| *markdown && *catalog)
            {
                property.conflicted = true;
            }
        }
        let body_tags = analysis
            .tags
            .iter()
            .map(|tag| tag.name.clone())
            .collect::<Vec<_>>();
        let resolved =
            options
                .schemas
                .resolve_with_tags(&entry.path, &metadata.properties, &body_tags);
        let mut stmt=tx.prepare_cached("INSERT INTO properties(file_id,block_id,key,origin,value_type,value_text,value_num,value_json,span_start,span_end,conflict) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)")?;
        for p in &metadata.properties {
            let origin = match p.origin {
                crate::metadata::PropertyOrigin::Frontmatter => "frontmatter",
                crate::metadata::PropertyOrigin::Line => "line",
                crate::metadata::PropertyOrigin::Span => "span",
                crate::metadata::PropertyOrigin::Catalog => "catalog",
                crate::metadata::PropertyOrigin::Virtual => {
                    unreachable!("virtual properties are query-only")
                }
                crate::metadata::PropertyOrigin::Default => {
                    unreachable!("seed defaults are derived, not extracted rows")
                }
            };
            let mut property_type = p.value_type;
            if resolved
                .fields
                .get(&p.key)
                .is_some_and(|field| !field.enum_values.is_empty())
            {
                property_type = PropertyType::Enum;
            }
            let value_type = match property_type {
                PropertyType::Text => "text",
                PropertyType::Number => "number",
                PropertyType::Boolean => "boolean",
                PropertyType::Date => "date",
                PropertyType::Datetime => "datetime",
                PropertyType::Link => "link",
                PropertyType::Enum => "enum",
                PropertyType::List => "list",
            };
            let value_text = p
                .value
                .as_str()
                .map(str::to_string)
                .or_else(|| p.value.as_bool().map(|v| v.to_string()));
            let value_num = p.value.as_f64();
            let value_json = matches!(property_type, PropertyType::List | PropertyType::Link)
                .then(|| p.value.to_string());
            stmt.execute(params![
                id,
                p.block_id,
                p.key,
                origin,
                value_type,
                value_text,
                value_num,
                value_json,
                p.value_span.as_ref().map(|s| s.start),
                p.value_span.as_ref().map(|s| s.end),
                p.conflicted
            ])?;
        }
        drop(stmt);
        let mut stmt=tx.prepare_cached("INSERT INTO metadata_diagnostics(file_id,block_id,code,severity,message,span_start,span_end) VALUES(?1,?2,?3,'warning',?4,?5,?6)")?;
        for d in &metadata.diagnostics {
            stmt.execute(params![
                id,
                d.block_id,
                d.code,
                d.message,
                d.span.as_ref().map(|s| s.start),
                d.span.as_ref().map(|s| s.end)
            ])?;
        }
        let mut rule_stmt = tx.prepare_cached(
            "INSERT INTO field_rules(file_id,key,value_type,merge_mode,storage,schema_id,
              default_json,placement,enum_json,minimum,maximum,auto_link,
              canonicalize_aliases,widget,formula,mirror,relation)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
        )?;
        for (key, field) in &resolved.fields {
            let value_type = match field.value_type.unwrap_or(PropertyType::Text) {
                PropertyType::Text => "text",
                PropertyType::Number => "number",
                PropertyType::Boolean => "boolean",
                PropertyType::Date => "date",
                PropertyType::Datetime => "datetime",
                PropertyType::Link => "link",
                PropertyType::Enum => "enum",
                PropertyType::List => "list",
            };
            let merge = field.merge.as_str();
            let storage = if field.storage == "app" {
                "app"
            } else {
                "markdown"
            };
            rule_stmt.execute(params![
                id,
                key,
                value_type,
                merge,
                storage,
                resolved.field_sources.get(key),
                field.default.as_ref().map(Value::to_string),
                field.placement,
                Value::Array(field.enum_values.clone()).to_string(),
                field.minimum,
                field.maximum,
                field.auto_link,
                field.canonicalize_aliases,
                field.widget,
                field.formula,
                field.mirror,
                field.relation
            ])?;
        }
        drop(rule_stmt);
        let validation_diagnostics = options.schemas.validate(&resolved, &metadata);
        let schema_diagnostics = resolved
            .diagnostics
            .iter()
            .chain(validation_diagnostics.iter())
            .collect::<Vec<_>>();
        let mut diag_stmt = tx.prepare_cached(
            "INSERT INTO metadata_diagnostics(file_id,code,severity,message,schema_id,key,span_start,span_end)
             VALUES(?1,?2,'warning',?3,?4,?5,?6,?7)",
        )?;
        for diagnostic in schema_diagnostics {
            diag_stmt.execute(params![
                id,
                diagnostic.code,
                diagnostic.message,
                diagnostic.schema_id,
                diagnostic.key,
                diagnostic.span.as_ref().map(|span| span.start),
                diagnostic.span.as_ref().map(|span| span.end),
            ])?;
        }
    }
    let mut stmt = tx
        .prepare_cached("INSERT INTO tasks(block_id,status_char,done,counts) VALUES(?1,?2,?3,1)")?;
    for block in &analysis.blocks {
        if let Some(status) = block.task_status {
            stmt.execute(params![
                options
                    .block_ids
                    .get(block.ordinal as usize)
                    .map(String::as_str)
                    .unwrap_or(""),
                status.to_string(),
                matches!(status, 'x' | 'X')
            ])?;
        }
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
    let fm_value = fm.and_then(|f| f.value.as_ref());
    let mut stmt =
        tx.prepare_cached("INSERT INTO tags(file_id, tag, key, line) VALUES(?1, ?2, ?3, ?4)")?;
    for t in frontmatter_tags(fm_value) {
        stmt.execute(params![id, t, t.to_lowercase(), None::<u32>])?;
    }
    for t in &analysis.tags {
        stmt.execute(params![id, t.name, t.name.to_lowercase(), t.line])?;
    }
    let mut stmt =
        tx.prepare_cached("INSERT INTO aliases(file_id, alias, key) VALUES(?1, ?2, ?3)")?;
    for a in frontmatter_aliases(fm_value) {
        stmt.execute(params![id, a, a.to_lowercase()])?;
    }
    let mut stmt = tx.prepare_cached(
        "INSERT INTO file_diagnostics(file_id, kind, message) VALUES(?1, ?2, ?3)",
    )?;
    if options.lossy {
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

fn renamed_file_by_identity(
    tx: &Transaction<'_>,
    gone: &[(String, Row)],
    block_ids: &[String],
) -> rusqlite::Result<Option<usize>> {
    if block_ids.is_empty() || gone.is_empty() {
        return Ok(None);
    }
    let current = block_ids.iter().map(String::as_str).collect::<HashSet<_>>();
    let mut stmt = tx.prepare_cached("SELECT block_id FROM blocks WHERE file_id=?1")?;
    let mut best = 0usize;
    let mut candidate = None;
    let mut tied = false;
    for (index, (_, row)) in gone.iter().enumerate() {
        let old_ids = stmt.query_map([row.id], |record| record.get::<_, String>(0))?;
        let mut overlap = 0usize;
        for id in old_ids {
            if current.contains(id?.as_str()) {
                overlap += 1;
            }
        }
        if overlap > best {
            best = overlap;
            candidate = Some(index);
            tied = false;
        } else if overlap > 0 && overlap == best {
            tied = true;
        }
    }
    Ok((best > 0 && !tied).then_some(candidate).flatten())
}

fn legacy_identity_ids(fingerprints: &[crate::catalog::BlockFingerprint]) -> Result<Vec<String>> {
    fingerprints
        .iter()
        .map(|fingerprint| {
            let encoded =
                serde_json::to_vec(fingerprint).map_err(|e| Error::Catalog(e.to_string()))?;
            Ok(format!("legacy:{}", blake3::hash(&encoded).to_hex()))
        })
        .collect()
}

fn previous_block_identities(
    conn: &Connection,
    paths: &HashSet<String>,
    all: bool,
    catalog: &Catalog,
) -> Result<Vec<PreviousBlockIdentity>> {
    if !all && paths.is_empty() {
        return Ok(Vec::new());
    }
    let sql = if all {
        "SELECT f.path,b.block_id,b.anchor FROM blocks b JOIN files f ON f.id=b.file_id ORDER BY f.path,b.ordinal"
    } else {
        "SELECT f.path,b.block_id,b.anchor FROM blocks b JOIN files f ON f.id=b.file_id WHERE f.path=?1 ORDER BY b.ordinal"
    };
    let mut stmt = conn.prepare(sql)?;
    let mut previous_rows = Vec::new();
    let mut append_rows = |mut rows: rusqlite::Rows<'_>| -> Result<()> {
        while let Some(row) = rows.next()? {
            previous_rows.push((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ));
        }
        Ok(())
    };
    if all {
        append_rows(stmt.query([])?)?;
    } else {
        for path in paths {
            append_rows(stmt.query([path])?)?;
        }
    }
    let relevant_ids = previous_rows
        .iter()
        .map(|(_, block_id, _)| block_id.clone())
        .collect::<HashSet<_>>();
    let fingerprints_by_id = catalog.identity_fingerprints_by_id(&relevant_ids)?;
    let mut identities = previous_rows
        .into_iter()
        .filter_map(|(path, block_id, anchor)| {
            let candidates = fingerprints_by_id.get(&block_id)?;
            let fingerprint = candidates
                .iter()
                .find(|candidate| candidate.path == path)
                .or_else(|| candidates.first())
                .cloned()?;
            Some(PreviousBlockIdentity {
                block_id,
                path,
                anchor,
                fingerprint,
            })
        })
        .collect::<Vec<_>>();
    identities.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then_with(|| a.block_id.cmp(&b.block_id))
    });
    Ok(identities)
}

fn current_identity_evidence(
    vault: &Vault,
    tx: &Transaction<'_>,
    previous: &[PreviousBlockIdentity],
) -> Result<Vec<CurrentBlockIdentity>> {
    let wanted_anchors = previous
        .iter()
        .filter_map(|identity| identity.anchor.as_deref())
        .filter(|anchor| !anchor.is_empty())
        .map(str::to_string)
        .collect::<HashSet<_>>();
    let wanted_hashes = previous
        .iter()
        .map(|identity| identity.fingerprint.content_hash.clone())
        .collect::<HashSet<_>>();
    let mut stmt = tx.prepare(
        "SELECT b.block_id,b.anchor FROM blocks b JOIN files f ON f.id=b.file_id
         WHERE f.path=?1 ORDER BY b.ordinal",
    )?;
    let mut evidence = Vec::new();
    for entry in vault.notes() {
        let Ok((file, _lossy)) = vault.read_note_lossy(&entry.path) else {
            continue;
        };
        let text = file.text_lossy();
        let analysis = analyze(&text);
        let fingerprints = block_fingerprints(&entry.path, &text, &analysis);
        let rows = stmt.query_map([&entry.path], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?;
        for (fingerprint, row) in fingerprints.into_iter().zip(rows) {
            let (block_id, anchor) = row?;
            if anchor
                .as_deref()
                .is_some_and(|anchor| wanted_anchors.contains(anchor))
                || wanted_hashes.contains(&fingerprint.content_hash)
            {
                evidence.push(CurrentBlockIdentity {
                    block_id,
                    path: entry.path.clone(),
                    anchor,
                    fingerprint,
                });
            }
        }
    }
    evidence.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then_with(|| a.block_id.cmp(&b.block_id))
    });
    Ok(evidence)
}

fn identity_candidates(
    evidence: &[CurrentBlockIdentity],
    previous: &PreviousBlockIdentity,
) -> (Vec<IdentityCandidate>, IdentityMatch, bool) {
    let anchor = previous
        .anchor
        .as_deref()
        .filter(|anchor| !anchor.is_empty());
    let anchor_candidates = anchor
        .map(|anchor| {
            evidence
                .iter()
                .filter(|current| {
                    current.path != previous.path
                        && current.block_id != previous.block_id
                        && current.anchor.as_deref() == Some(anchor)
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let (matches, matched_by) = if anchor_candidates.is_empty() {
        (
            evidence
                .iter()
                .filter(|current| {
                    current.path != previous.path
                        && current.block_id != previous.block_id
                        && current.fingerprint.content_hash == previous.fingerprint.content_hash
                })
                .collect::<Vec<_>>(),
            IdentityMatch::ContentHash,
        )
    } else {
        (anchor_candidates, IdentityMatch::AuthoredAnchor)
    };
    let source_evidence = evidence.iter().any(|current| {
        current.path == previous.path
            && match matched_by {
                IdentityMatch::AuthoredAnchor => {
                    anchor.is_some() && current.anchor.as_deref() == anchor
                }
                IdentityMatch::ContentHash => {
                    current.fingerprint.content_hash == previous.fingerprint.content_hash
                }
            }
    });
    let candidates = matches
        .into_iter()
        .map(|current| IdentityCandidate {
            block_id: current.block_id.clone(),
            path: current.path.clone(),
            matched_by: matched_by.clone(),
        })
        .collect();
    (candidates, matched_by, source_evidence)
}

impl Index {
    /// Opens the index at `path`, creating it, or rebuilding it if it is unusable.
    /// Returns the reason when it had to start over.
    pub fn open(path: &Path) -> Result<(Index, Option<String>)> {
        ensure_supported_sqlite_version()?;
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
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT_BYTES)?;
        let journal_mode: String =
            conn.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        if !journal_mode.eq_ignore_ascii_case("wal") {
            return Err(Error::Index(rusqlite::Error::InvalidParameterName(
                format!("expected WAL journal mode, got {journal_mode}"),
            )));
        }
        Ok(IndexReader { conn })
    }

    /// Truncates the WAL after an idle writer batch. A busy reader can defer the work;
    /// the next idle interval will retry it.
    pub(crate) fn checkpoint_wal_if_idle(&self) -> Result<bool> {
        let (busy, _log_frames, _checkpointed_frames): (i64, i64, i64) =
            self.conn
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?;
        Ok(busy == 0)
    }

    /// Clears the index and builds it again from the vault, in one transaction: readers
    /// see the old index until the new one is complete.
    pub fn rebuild(&mut self, vault: &Vault) -> Result<SyncReport> {
        self.prepare_rebuild(vault)?.commit()
    }

    pub fn rebuild_with_catalog(&mut self, vault: &Vault, catalog: &Catalog) -> Result<SyncReport> {
        self.prepare_rebuild_with_catalog(vault, catalog)?.commit()
    }

    /// A rebuild, ready to commit.
    pub fn prepare_rebuild(&mut self, vault: &Vault) -> Result<PendingSync<'_>> {
        let mut pending = self.prepare(vault, SyncScope::Full, true, None)?;
        pending.report.rebuilt = Some("rebuild requested".into());
        Ok(pending)
    }

    pub fn prepare_rebuild_with_catalog(
        &mut self,
        vault: &Vault,
        catalog: &Catalog,
    ) -> Result<PendingSync<'_>> {
        let mut pending = self.prepare(vault, SyncScope::Full, true, Some(catalog))?;
        pending.report.rebuilt = Some("rebuild requested".into());
        Ok(pending)
    }

    /// Brings the index in line with the vault, hashing every note (`SyncScope::Full`).
    pub fn sync(&mut self, vault: &Vault) -> Result<SyncReport> {
        self.sync_scoped(vault, SyncScope::Full)
    }

    pub fn sync_with_catalog(&mut self, vault: &Vault, catalog: &Catalog) -> Result<SyncReport> {
        self.prepare(vault, SyncScope::Full, false, Some(catalog))?
            .commit()
    }

    /// Brings the index in line with the vault. Notes are streamed through BLAKE3 as the
    /// scope says; bodies are loaded and parsed only when the hash changes, in bounded
    /// batches.
    pub fn sync_scoped(&mut self, vault: &Vault, scope: SyncScope<'_>) -> Result<SyncReport> {
        self.prepare(vault, scope, false, None)?.commit()
    }

    /// A sync, written but not committed: readers keep seeing the index as it was until
    /// `commit`, so the caller can publish it together with the matching vault snapshot.
    /// Dropping it rolls everything back.
    pub fn prepare_sync(&mut self, vault: &Vault, scope: SyncScope<'_>) -> Result<PendingSync<'_>> {
        self.prepare(vault, scope, false, None)
    }

    pub fn prepare_sync_with_catalog(
        &mut self,
        vault: &Vault,
        scope: SyncScope<'_>,
        catalog: &Catalog,
    ) -> Result<PendingSync<'_>> {
        self.prepare(vault, scope, false, Some(catalog))
    }

    fn prepare(
        &mut self,
        vault: &Vault,
        scope: SyncScope<'_>,
        clear: bool,
        catalog: Option<&Catalog>,
    ) -> Result<PendingSync<'_>> {
        if let Some(catalog) = catalog {
            catalog.refresh()?;
            catalog.observe_schema_versions()?;
        }
        let schemas = SchemaRegistry::load(vault.root())?;
        let app_property_entries = if let Some(catalog) = catalog {
            catalog
                .all_app_properties()
                .into_iter()
                .map(|mut entry| {
                    entry.entity = catalog.resolve_identity(&entry.entity)?;
                    Ok(entry)
                })
                .collect::<Result<Vec<_>>>()?
        } else {
            Vec::new()
        };
        let mut app_properties = HashMap::<String, Vec<AppPropertyEntry>>::new();
        for entry in app_property_entries.iter().cloned() {
            app_properties
                .entry(entry.entity.clone())
                .or_default()
                .push(entry);
        }
        let app_property_hash = blake3::hash(
            &serde_json::to_vec(&app_property_entries)
                .map_err(|error| Error::Catalog(error.to_string()))?,
        )
        .to_hex()
        .to_string();
        let identity_hash = match catalog {
            Some(catalog) => catalog.identity_state_hash()?,
            None => "legacy-identities".into(),
        };
        let previous_schema_hash: Option<String> = if clear {
            None
        } else {
            self.conn
                .query_row(
                    "SELECT value FROM metadata_state WHERE key='schema_hash'",
                    [],
                    |r| r.get(0),
                )
                .optional()?
        };
        let schemas_changed =
            clear || previous_schema_hash.as_deref() != Some(schemas.content_hash.as_str());
        let previous_app_property_hash: Option<String> = if clear {
            None
        } else {
            self.conn
                .query_row(
                    "SELECT value FROM metadata_state WHERE key='app_property_hash'",
                    [],
                    |r| r.get(0),
                )
                .optional()?
        };
        let app_properties_changed =
            clear || previous_app_property_hash.as_deref() != Some(app_property_hash.as_str());
        let previous_identity_hash: Option<String> = if clear {
            None
        } else {
            self.conn
                .query_row(
                    "SELECT value FROM metadata_state WHERE key='identity_hash'",
                    [],
                    |r| r.get(0),
                )
                .optional()?
        };
        let identities_changed =
            clear || previous_identity_hash.as_deref() != Some(identity_hash.as_str());
        let derived_metadata_changed =
            clear || schemas_changed || app_properties_changed || identities_changed;
        let started = Instant::now();
        let mut report = SyncReport::default();

        let mut known: HashMap<String, Row> = HashMap::new();
        let mut stmt = self
            .conn
            .prepare("SELECT id, path, hash, size, mtime_ms FROM files")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(1)?,
                Row {
                    id: r.get(0)?,
                    hash: r.get(2)?,
                    size: r.get(3)?,
                    mtime_ms: r.get(4)?,
                },
            ))
        })?;
        for row in rows {
            let (path, row) = row?;
            known.insert(path, row);
        }
        drop(stmt);

        let mut pending: Vec<(&TreeEntry, Option<Row>)> = Vec::new();
        let mut unchanged = Vec::new();
        for e in vault.notes() {
            match known.remove(&e.path) {
                Some(r)
                    if !derived_metadata_changed
                        && matches!(scope, SyncScope::Changed(hints) if !hints.contains(&e.path))
                        && vault.meta(e.id).is_some_and(|m| {
                            m.size as i64 == r.size
                                && m.mtime_ms.is_some()
                                && m.mtime_ms.map(|t| t as i64) == r.mtime_ms
                        }) =>
                {
                    report.unchanged += 1;
                }
                Some(r) => {
                    report.hashed += 1;
                    match vault.note_revision(&e.path) {
                        Ok(revision) if revision.hash == r.hash && !derived_metadata_changed => {
                            unchanged.push((r, revision));
                        }
                        Ok(_) => pending.push((e, Some(r))),
                        Err(Error::FileUnavailable(_)) => {
                            // The old rows and identities stay in place until hydration succeeds.
                        }
                        Err(_) => {
                            // A read failure does not confirm deletion. Keep the old indexed
                            // note and identity until metadata can distinguish absence.
                            let _ = r;
                        }
                    }
                }
                None => {
                    report.hashed += 1;
                    pending.push((e, None));
                }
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
                    DiagnosticKind::UnreadableFolder
                        | DiagnosticKind::UnreadableFile
                        | DiagnosticKind::FileUnavailable
                        | DiagnosticKind::HydrationTimeout
                )
            })
            .map(|d| d.path)
            .collect();
        let mut gone: Vec<(String, Row)> = known
            .into_iter()
            .filter(|(path, _)| {
                vault.confirms_note_gone(path)
                    && !unavailable.iter().any(|unreadable| {
                        path == unreadable
                            || (!unreadable.is_empty()
                                && path.starts_with(&format!("{unreadable}/")))
                    })
            })
            .collect();
        gone.sort_by(|a, b| a.0.cmp(&b.0));

        let mut identity_paths = pending
            .iter()
            .filter_map(|(entry, row)| row.as_ref().map(|_| entry.path.clone()))
            .collect::<HashSet<_>>();
        identity_paths.extend(gone.iter().map(|(path, _)| path.clone()));
        let previous_identities = if let Some(catalog) = catalog {
            previous_block_identities(&self.conn, &identity_paths, clear, catalog)?
        } else {
            Vec::new()
        };

        let tx = self.conn.transaction()?;
        // A rebuild re-reads every available note, but leaves unavailable or unreadable rows
        // in place. A path is removed only after the metadata walk confirms it is gone.
        // Block identity is globally unique. A move can assign the source's durable ID to
        // a destination note that sorts earlier in `pending`; release all rows being
        // replaced before inserting either side so row order cannot cause a transient
        // UNIQUE violation inside this transaction.
        for (_, row) in &pending {
            if let Some(row) = row {
                tx.execute("DELETE FROM blocks WHERE file_id=?1", [row.id])?;
            }
        }
        for (_, row) in &gone {
            tx.execute("DELETE FROM blocks WHERE file_id=?1", [row.id])?;
        }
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
                                    vault.read_note_lossy(&e.path).map(|(file, lossy)| {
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

            let fingerprint_groups: Vec<Option<Vec<crate::catalog::BlockFingerprint>>> = chunk
                .iter()
                .zip(&read)
                .map(|((entry, row), result)| {
                    let (file, analysis, _) = result.as_ref().ok()?;
                    if !derived_metadata_changed
                        && row.as_ref().is_some_and(|r| r.hash == file.revision.hash)
                    {
                        return None;
                    }
                    let text = file.text_lossy();
                    Some(block_fingerprints(&entry.path, &text, analysis))
                })
                .collect();
            let mut identities_by_note: Vec<Option<Vec<String>>> = if let Some(catalog) = catalog {
                // Unminted blocks use derived IDs; the sole write exception below repairs a
                // proven portable-anchor save that stopped before its catalog event.
                catalog.identities_or_provisional_groups(&fingerprint_groups)?
            } else {
                fingerprint_groups
                    .iter()
                    .map(|group| {
                        group
                            .as_ref()
                            .map(|fps| legacy_identity_ids(fps))
                            .transpose()
                    })
                    .collect::<Result<Vec<_>>>()?
            };

            if let Some(catalog) = catalog {
                for (index, result) in read.iter().enumerate() {
                    let (Some((_, analysis, false)), Some(fingerprints), Some(block_ids)) = (
                        result.as_ref().ok(),
                        fingerprint_groups[index].as_deref(),
                        identities_by_note[index].as_mut(),
                    ) else {
                        continue;
                    };
                    crate::metadata::recover_portable_identities(
                        catalog,
                        analysis,
                        fingerprints,
                        block_ids,
                    )?;
                }
            }

            for (index, ((entry, row), result)) in chunk.iter().zip(read).enumerate() {
                let (file, analysis, lossy) = match result {
                    Ok(result) => result,
                    Err(Error::FileUnavailable(message)) => {
                        // Returning drops the transaction, including any pre-delete done for
                        // a possible identity move, so neither rows nor IDs are lost.
                        if row.is_some() {
                            return Err(Error::FileUnavailable(message));
                        }
                        // A new placeholder has no prior rows to preserve. Leave it out of
                        // the index until a later read can hydrate its contents.
                        continue;
                    }
                    Err(error) => {
                        // Keep an existing note intact if the file became unavailable or
                        // unreadable after hashing. Dropping this transaction restores its
                        // blocks and identity before returning the diagnostic.
                        if row.is_some() {
                            return Err(error);
                        }
                        continue;
                    }
                };
                match row {
                    Some(r) if r.hash == file.revision.hash && !derived_metadata_changed => {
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
                    Some(r) if r.hash == file.revision.hash => {
                        let block_ids = identities_by_note[index].as_deref().unwrap_or(&[]);
                        write_note(
                            &tx,
                            Some(r.id),
                            entry,
                            &file,
                            &analysis,
                            NoteWriteOptions {
                                block_ids,
                                app_properties: &app_properties,
                                schemas: &schemas,
                                lossy,
                            },
                        )?;
                        report.unchanged += 1;
                    }
                    Some(r) => {
                        let block_ids = identities_by_note[index].as_deref().unwrap_or(&[]);
                        write_note(
                            &tx,
                            Some(r.id),
                            entry,
                            &file,
                            &analysis,
                            NoteWriteOptions {
                                block_ids,
                                app_properties: &app_properties,
                                schemas: &schemas,
                                lossy,
                            },
                        )?;
                        report
                            .changed
                            .push((entry.path.clone(), file.revision.clone()));
                    }
                    None => {
                        let block_ids = identities_by_note[index].as_deref().unwrap_or(&[]);
                        let renamed_from = gone
                            .iter()
                            .position(|(_, g)| g.hash == file.revision.hash)
                            .or(renamed_file_by_identity(&tx, &gone, block_ids)?);
                        if let Some(i) = renamed_from {
                            let (from, old) = gone.remove(i);
                            write_note(
                                &tx,
                                Some(old.id),
                                entry,
                                &file,
                                &analysis,
                                NoteWriteOptions {
                                    block_ids,
                                    app_properties: &app_properties,
                                    schemas: &schemas,
                                    lossy,
                                },
                            )?;
                            report.renamed.push((from, entry.path.clone()));
                        } else {
                            let block_ids = identities_by_note[index].as_deref().unwrap_or(&[]);
                            write_note(
                                &tx,
                                None,
                                entry,
                                &file,
                                &analysis,
                                NoteWriteOptions {
                                    block_ids,
                                    app_properties: &app_properties,
                                    schemas: &schemas,
                                    lossy,
                                },
                            )?;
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
        if catalog.is_some() {
            let mut seen = HashSet::new();
            let mut orphaned = Vec::new();
            for previous in &previous_identities {
                if previous
                    .block_id
                    .starts_with(crate::catalog::PROVISIONAL_PREFIX)
                    || previous.block_id.starts_with("legacy:")
                    || !seen.insert(previous.block_id.clone())
                {
                    continue;
                }
                let still_present: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM blocks WHERE block_id=?1)",
                    [&previous.block_id],
                    |row| row.get(0),
                )?;
                if still_present {
                    continue;
                }
                orphaned.push(previous.clone());
            }
            let evidence = if orphaned.is_empty() {
                Vec::new()
            } else {
                current_identity_evidence(vault, &tx, &orphaned)?
            };
            for previous in orphaned {
                let (candidates, _matched_by, source_evidence) =
                    identity_candidates(&evidence, &previous);
                let probable_move = candidates.len() == 1 && !source_evidence;
                report.identity_reviews.push(IdentityReview {
                    block_id: previous.block_id.clone(),
                    from_path: previous.path.clone(),
                    anchor: previous.anchor.clone(),
                    fingerprint: previous.fingerprint.clone(),
                    candidates,
                    probable_move,
                });
            }
        }
        if let Some(catalog) = catalog {
            tx.execute("DELETE FROM block_aliases", [])?;
            let mut stmt = tx
                .prepare_cached("INSERT INTO block_aliases(alias_id,canonical_id) VALUES(?1,?2)")?;
            for (alias, canonical) in catalog.aliases()? {
                stmt.execute(params![alias, canonical])?;
            }
        }
        tx.execute("INSERT INTO metadata_state(key,value) VALUES('schema_hash',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[schemas.content_hash])?;
        tx.execute("INSERT INTO metadata_state(key,value) VALUES('app_property_hash',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[app_property_hash])?;
        tx.execute("INSERT INTO metadata_state(key,value) VALUES('identity_hash',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[identity_hash])?;
        Ok(PendingSync {
            tx,
            report,
            started,
        })
    }
}

/// A sync or rebuild written in an open transaction, not yet visible to readers.
pub struct PendingSync<'a> {
    tx: Transaction<'a>,
    pub report: SyncReport,
    started: Instant,
}

impl PendingSync<'_> {
    /// Makes the new index visible to readers.
    pub fn commit(self) -> Result<SyncReport> {
        self.tx.commit()?;
        let mut report = self.report;
        report.ms = self.started.elapsed().as_secs_f64() * 1000.0;
        Ok(report)
    }
}

/// Read-only queries. Paths in, facts out; the frontend never sends SQL.
pub struct IndexReader {
    conn: Connection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockLocation {
    pub path: String,
    pub ordinal: u32,
    pub anchor: Option<String>,
    pub revision_hash: String,
}

impl IndexReader {
    /// Returns indexed notes with links to an authored block anchor. The rows carry the
    /// indexed file revision so callers can reject a watcher/index lag before writing.
    pub(crate) fn block_referrers(
        &self,
        vault: &Vault,
        source_note: &str,
        anchor: &str,
    ) -> Result<Vec<IndexedBlockReferrer>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT f.path, f.size, f.mtime_ms, f.hash, l.target, l.kind
             FROM links l JOIN files f ON f.id = l.file_id
             WHERE l.target LIKE ?1 COLLATE NOCASE OR instr(l.target, '%') > 0",
        )?;
        // Authored anchors are restricted to ASCII letters, digits, and hyphens, so they
        // need no LIKE escaping. Include percent-encoded targets too: link_name decodes
        // Markdown URLs before the exact parser-aware check below.
        let pattern = format!("%#^{anchor}%");
        let rows = stmt.query_map([pattern], |row| {
            let kind = match row.get::<_, String>(5)?.as_str() {
                "embed" => LinkKind::Embed,
                "markdown" => LinkKind::Markdown,
                _ => LinkKind::Wikilink,
            };
            Ok((
                row.get::<_, String>(0)?,
                Revision {
                    size: row.get::<_, i64>(1)? as u64,
                    mtime_ms: row.get::<_, Option<i64>>(2)?.map(|value| value as u64),
                    hash: row.get(3)?,
                },
                row.get::<_, String>(4)?,
                kind,
            ))
        })?;
        let mut referrers = std::collections::BTreeMap::new();
        for row in rows {
            let (note, revision, target, kind) = row?;
            if link_targets_block_anchor(vault, &note, &target, kind, source_note, anchor) {
                referrers.entry(note).or_insert(revision);
            }
        }
        Ok(referrers
            .into_iter()
            .map(|(note, revision)| IndexedBlockReferrer { note, revision })
            .collect())
    }

    /// Lists every indexed block in source order with the revision the IDs and locations
    /// belong to. Internal IDs are exposed as opaque strings; byte ranges are not.
    pub fn blocks(&self, path: &str) -> Result<NoteBlocks> {
        let revision = self
            .conn
            .query_row(
                "SELECT size,mtime_ms,hash FROM files WHERE path=?1",
                [path],
                |row| {
                    Ok(Revision {
                        size: row.get::<_, i64>(0)? as u64,
                        mtime_ms: row.get::<_, Option<i64>>(1)?.map(|value| value as u64),
                        hash: row.get(2)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| Error::NotANote(path.to_string()))?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT b.block_id,b.kind,b.line_start,b.anchor,b.heading_path,b.anchor_status
             FROM blocks b JOIN files f ON f.id=b.file_id
             WHERE f.path=?1 ORDER BY b.ordinal",
        )?;
        let rows = stmt.query_map([path], |row| {
            let kind = row.get::<_, String>(1)?;
            let authored_anchor = row.get::<_, Option<String>>(3)?;
            let anchor_status = row.get::<_, Option<String>>(5)?;
            let can_make_portable = matches!(
                kind.as_str(),
                "paragraph" | "list_item" | "task" | "quote" | "callout" | "table" | "code"
            ) && anchor_status.as_deref() != Some("duplicate");
            Ok(IndexedBlock {
                block: BlockRef {
                    note: path.to_string(),
                    block_id: row.get(0)?,
                },
                kind,
                line: row.get(2)?,
                authored_anchor,
                heading_path: row.get(4)?,
                can_make_portable,
                can_move: can_make_portable,
            })
        })?;
        Ok(NoteBlocks {
            revision,
            blocks: rows.collect::<rusqlite::Result<_>>()?,
        })
    }

    /// Current location and source revision for a block in the published index.
    pub fn block_location(&self, block_id: &str) -> Result<Option<BlockLocation>> {
        let row = self
            .conn
            .query_row(
                "SELECT f.path,b.ordinal,b.anchor,f.hash FROM blocks b
                 JOIN files f ON f.id=b.file_id WHERE b.block_id=?1",
                [block_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, u32>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;
        Ok(
            row.map(|(path, ordinal, anchor, revision_hash)| BlockLocation {
                path,
                ordinal,
                anchor,
                revision_hash,
            }),
        )
    }

    pub fn contains_block_id(&self, block_id: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM blocks WHERE block_id=?1)",
            [block_id],
            |row| row.get(0),
        )?)
    }

    /// Effective values for a block, nearest scope first. Duplicate conflicts are returned
    /// with no value and do not fall through to a parent.
    pub fn effective_properties(&self, block_id: &str) -> Result<Vec<EffectiveProperty>> {
        let target: Option<(i64, String)> = self
            .conn
            .query_row(
                "SELECT b.file_id,b.block_id FROM block_resolution r
                 JOIN blocks b ON b.block_id=r.block_id WHERE r.ref_id=?1 LIMIT 1",
                [block_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((file_id, canonical_id)) = target else {
            return Ok(Vec::new());
        };

        let mut parents = HashMap::new();
        let mut stmt = self
            .conn
            .prepare_cached("SELECT block_id,parent_id FROM blocks WHERE file_id=?1")?;
        let rows = stmt.query_map([file_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?;
        for row in rows {
            let (id, parent) = row?;
            parents.insert(id, parent);
        }
        drop(stmt);

        let mut properties = Vec::new();
        let mut stmt = self.conn.prepare_cached(
            "SELECT block_id,key,origin,value_type,value_text,value_num,value_json,
                    span_start,span_end,conflict
             FROM properties WHERE file_id=?1 ORDER BY property_id",
        )?;
        let rows = stmt.query_map([file_id], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<f64>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<u32>>(7)?,
                row.get::<_, Option<u32>>(8)?,
                row.get::<_, bool>(9)?,
            ))
        })?;
        for row in rows {
            let (block_id, key, origin, kind, text, number, json, start, end, conflicted) = row?;
            let origin = match origin.as_str() {
                "frontmatter" => PropertyOrigin::Frontmatter,
                "line" => PropertyOrigin::Line,
                "span" => PropertyOrigin::Span,
                "catalog" => PropertyOrigin::Catalog,
                _ => continue,
            };
            let value_type = PropertyType::parse(&kind)
                .ok_or_else(|| Error::Catalog(format!("unknown indexed property type '{kind}'")))?;
            let value = match value_type {
                PropertyType::Number => number.map(Value::from),
                PropertyType::Boolean => text
                    .as_deref()
                    .and_then(|value| value.parse::<bool>().ok())
                    .map(Value::Bool),
                PropertyType::List | PropertyType::Link => json
                    .as_deref()
                    .and_then(|value| serde_json::from_str(value).ok()),
                _ => text.map(Value::String),
            }
            .unwrap_or(Value::Null);
            let span = start
                .zip(end)
                .map(|(start, end)| crate::metadata::ByteSpan { start, end });
            properties.push(ExtractedProperty {
                block_id,
                block_ordinal: None,
                key,
                origin,
                value_type,
                value,
                value_span: span.clone(),
                remove_span: span.unwrap_or(crate::metadata::ByteSpan { start: 0, end: 0 }),
                conflicted,
            });
        }
        drop(stmt);

        let mut schema = ResolvedSchema::default();
        let mut stmt = self.conn.prepare_cached(
            "SELECT key,value_type,merge_mode,storage,schema_id,default_json,placement,
                    enum_json,minimum,maximum,auto_link,canonicalize_aliases,widget,
                    formula,mirror,relation
             FROM field_rules WHERE file_id=?1",
        )?;
        let rows = stmt.query_map([file_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, Option<f64>>(8)?,
                row.get::<_, Option<f64>>(9)?,
                row.get::<_, bool>(10)?,
                row.get::<_, bool>(11)?,
                row.get::<_, Option<String>>(12)?,
                row.get::<_, Option<String>>(13)?,
                row.get::<_, Option<String>>(14)?,
                row.get::<_, bool>(15)?,
            ))
        })?;
        for row in rows {
            let (
                key,
                kind,
                merge,
                storage,
                source,
                default_json,
                placement,
                enum_json,
                minimum,
                maximum,
                auto_link,
                canonicalize_aliases,
                widget,
                formula,
                mirror,
                relation,
            ) = row?;
            let value_type = PropertyType::parse(&kind)
                .ok_or_else(|| Error::Catalog(format!("unknown indexed property type '{kind}'")))?;
            schema.fields.insert(
                key.clone(),
                FieldSchema {
                    value_type: Some(value_type),
                    enum_values: serde_json::from_str(&enum_json)
                        .map_err(|error| Error::Catalog(error.to_string()))?,
                    minimum,
                    maximum,
                    storage,
                    merge,
                    default: default_json
                        .as_deref()
                        .map(serde_json::from_str)
                        .transpose()
                        .map_err(|error| Error::Catalog(error.to_string()))?,
                    placement,
                    auto_link,
                    canonicalize_aliases,
                    widget,
                    mirror,
                    relation,
                    formula,
                },
            );
            if let Some(source) = source {
                schema.field_sources.insert(key, source);
            }
        }
        Ok(resolve_effective_properties(
            Some(&canonical_id),
            &parents,
            &properties,
            &schema,
        ))
    }

    /// The schema fields and effective values for one selected note scope. With no explicit
    /// target, the deepest block containing `line` is selected, falling back to file scope.
    pub fn property_inspector(
        &self,
        path: &str,
        line: Option<u32>,
        requested_target: Option<crate::metadata::PropertyTarget>,
    ) -> Result<crate::metadata::PropertyInspector> {
        use crate::metadata::{InspectorField, PropertyScope};

        let (file_id, revision) = self
            .conn
            .query_row(
                "SELECT id,size,mtime_ms,hash FROM files WHERE path=?1",
                [path],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        Revision {
                            size: row.get::<_, i64>(1)? as u64,
                            mtime_ms: row.get::<_, Option<i64>>(2)?.map(|value| value as u64),
                            hash: row.get(3)?,
                        },
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| Error::NotANote(path.to_string()))?;

        #[derive(Clone)]
        struct ScopeRow {
            block_id: String,
            parent_id: Option<String>,
            kind: String,
            line_start: u32,
            line_end: u32,
            heading_path: Option<String>,
            ordinal: u32,
        }

        let mut stmt = self.conn.prepare_cached(
            "SELECT block_id,parent_id,kind,line_start,line_end,heading_path,ordinal
             FROM blocks WHERE file_id=?1 ORDER BY ordinal",
        )?;
        let scope_rows = stmt
            .query_map([file_id], |row| {
                Ok(ScopeRow {
                    block_id: row.get(0)?,
                    parent_id: row.get(1)?,
                    kind: row.get(2)?,
                    line_start: row.get(3)?,
                    line_end: row.get(4)?,
                    heading_path: row.get(5)?,
                    ordinal: row.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let by_id = scope_rows
            .iter()
            .map(|row| (row.block_id.as_str(), row))
            .collect::<HashMap<_, _>>();

        let chosen = match requested_target {
            Some(crate::metadata::PropertyTarget::Block(id)) => {
                let row = by_id.get(id.as_str()).ok_or_else(|| {
                    Error::UnsafePatch("property scope is not in this note".into())
                })?;
                Some(*row)
            }
            Some(crate::metadata::PropertyTarget::File) => None,
            None => line.and_then(|line| {
                scope_rows
                    .iter()
                    .filter(|row| row.line_start <= line && line <= row.line_end)
                    .min_by_key(|row| {
                        (
                            row.line_end.saturating_sub(row.line_start),
                            std::cmp::Reverse(row.ordinal),
                        )
                    })
            }),
        };

        let target = chosen.map_or(crate::metadata::PropertyTarget::File, |row| {
            crate::metadata::PropertyTarget::Block(row.block_id.clone())
        });
        let mut chain = Vec::new();
        let mut current = chosen;
        let mut seen = HashSet::new();
        while let Some(row) = current {
            if !seen.insert(row.block_id.as_str()) {
                return Err(Error::Catalog("block scope cycle in index".into()));
            }
            chain.push(row);
            current = row
                .parent_id
                .as_deref()
                .and_then(|parent| by_id.get(parent).copied());
        }
        chain.reverse();
        let mut breadcrumb = vec![PropertyScope {
            target: crate::metadata::PropertyTarget::File,
            label: path.to_string(),
        }];
        breadcrumb.extend(chain.iter().map(|row| {
            PropertyScope {
                target: crate::metadata::PropertyTarget::Block(row.block_id.clone()),
                label: row
                    .heading_path
                    .as_deref()
                    .and_then(|heading| heading.rsplit('#').next())
                    .filter(|heading| !heading.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{} · {}", row.kind, row.line_start)),
            }
        }));

        let properties = match &target {
            crate::metadata::PropertyTarget::File => self.note_properties(file_id)?,
            crate::metadata::PropertyTarget::Block(block_id) => {
                self.effective_properties(block_id)?
            }
        };
        let mut stmt = self.conn.prepare_cached(
            "SELECT key,value_type,enum_json,minimum,maximum,storage,placement,widget
             FROM field_rules WHERE file_id=?1 ORDER BY key COLLATE NOCASE,key",
        )?;
        let fields = stmt
            .query_map([file_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<f64>>(3)?,
                    row.get::<_, Option<f64>>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                ))
            })?
            .map(|row| {
                let (key, kind, enum_json, minimum, maximum, storage, placement, widget) = row?;
                Ok(InspectorField {
                    key,
                    value_type: PropertyType::parse(&kind)
                        .ok_or_else(|| Error::Catalog(format!("unknown property type '{kind}'")))?,
                    enum_values: serde_json::from_str(&enum_json)
                        .map_err(|error| Error::Catalog(error.to_string()))?,
                    minimum,
                    maximum,
                    storage,
                    placement,
                    widget,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT code,message,schema_id,key,span_start,span_end FROM metadata_diagnostics
             WHERE file_id=?1 AND (schema_id IS NOT NULL OR key IS NOT NULL)
             ORDER BY diagnostic_id",
        )?;
        let diagnostics = stmt
            .query_map([file_id], |row| {
                let start = row.get::<_, Option<u32>>(4)?;
                let end = row.get::<_, Option<u32>>(5)?;
                Ok(crate::metadata::SchemaDiagnostic {
                    code: row.get(0)?,
                    message: row.get(1)?,
                    schema_id: row.get(2)?,
                    key: row.get(3)?,
                    span: start
                        .zip(end)
                        .map(|(start, end)| crate::metadata::ByteSpan { start, end }),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(crate::metadata::PropertyInspector {
            revision,
            target,
            breadcrumb,
            fields,
            properties,
            diagnostics,
        })
    }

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

        let mut backlinks = Vec::new();
        for (source_path, target, kind, line) in self.links()? {
            if vault
                .resolve_link(&link_name(&target, kind))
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

    /// Every indexed link: (source note, target as written, kind, line), by note and line.
    pub fn links(&self) -> Result<Vec<(String, String, LinkKind, u32)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT f.path, l.target, l.kind, l.line
             FROM links l JOIN files f ON f.id = l.file_id
             ORDER BY f.path, l.line, l.ordinal",
        )?;
        let rows = stmt.query_map([], |r| {
            let kind = match r.get::<_, String>(2)?.as_str() {
                "embed" => LinkKind::Embed,
                "markdown" => LinkKind::Markdown,
                _ => LinkKind::Wikilink,
            };
            Ok((r.get(0)?, r.get(1)?, kind, r.get(3)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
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

    /// Every tag in the vault with the number of notes carrying it, by name. Spellings
    /// that differ only in case count as one tag, shown as most notes write it.
    pub fn tags(&self) -> Result<Vec<TagCount>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT (SELECT t2.tag FROM tags t2 WHERE t2.key = t.key
                     GROUP BY t2.tag ORDER BY count(*) DESC, t2.tag LIMIT 1),
                    count(DISTINCT t.file_id)
             FROM tags t GROUP BY t.key ORDER BY t.key",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(TagCount {
                name: r.get(0)?,
                notes: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Notes tagged `tag` or a tag nested under it (`project` finds `project/alpha`).
    pub fn notes_with_tag(&self, tag: &str) -> Result<Vec<String>> {
        let key = tag.trim_start_matches('#').to_lowercase();
        let mut stmt = self.conn.prepare_cached(
            "SELECT DISTINCT f.path FROM tags t JOIN files f ON f.id = t.file_id
             WHERE t.key = ?1 OR t.key LIKE ?2 ESCAPE '\\' ORDER BY f.path",
        )?;
        let rows = stmt.query_map(params![key, format!("{}/%", like_escape(&key))], |r| {
            r.get(0)
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Notes to offer while typing `[[query`: names and aliases containing the query, those
    /// that start with it first, then shorter names.
    pub fn suggest_links(&self, query: &str, limit: usize) -> Result<Vec<LinkSuggestion>> {
        let q = query.trim().to_lowercase();
        let pattern = format!("%{}%", like_escape(&q));
        let prefix = format!("{}%", like_escape(&q));
        let mut stmt = self.conn.prepare_cached(
            "SELECT path, title, alias FROM (
               SELECT f.path, f.title, NULL AS alias, f.title_key AS key FROM files f
               WHERE f.title_key LIKE ?1 ESCAPE '\\'
               UNION ALL
               SELECT f.path, f.title, a.alias, a.key FROM aliases a JOIN files f ON f.id = a.file_id
               WHERE a.key LIKE ?1 ESCAPE '\\'
             )
             ORDER BY key LIKE ?2 ESCAPE '\\' DESC, length(key), key, path
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![pattern, prefix, limit as i64], |r| {
            Ok(LinkSuggestion {
                path: r.get(0)?,
                title: r.get(1)?,
                alias: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The headings and block IDs of one note, in order, for `[[Note#` and `[[Note#^`.
    pub fn anchors(&self, path: &str) -> Result<NoteAnchors> {
        let mut out = NoteAnchors::default();
        let mut stmt = self.conn.prepare_cached(
            "SELECT b.kind, b.line_start, b.anchor, b.heading_path
             FROM blocks b JOIN files f ON f.id = b.file_id
             WHERE f.path = ?1 AND (b.kind = 'heading' OR b.anchor_status = 'primary')
             ORDER BY b.ordinal",
        )?;
        let mut rows = stmt.query([path])?;
        while let Some(r) = rows.next()? {
            let kind: String = r.get(0)?;
            let line: u32 = r.get(1)?;
            let anchor: Option<String> = r.get(2)?;
            let heading_path: Option<String> = r.get(3)?;
            if let Some(path) = heading_path.filter(|_| kind == "heading") {
                let text = path.rsplit('#').next().unwrap_or(&path).to_string();
                out.headings.push(HeadingAnchor { text, path, line });
            }
            if let Some(id) = anchor {
                out.blocks.push(BlockAnchor { id, kind, line });
            }
        }
        Ok(out)
    }

    /// Notes whose front matter has `key`; with `value`, only those where it equals the
    /// value or, for a list, contains it. Text compares case-insensitively.
    pub fn notes_with_property(&self, key: &str, value: Option<&str>) -> Result<Vec<String>> {
        let path = json_key_path(key);
        let rows: Vec<String> = match value {
            None => {
                let mut stmt = self.conn.prepare_cached(
                    "SELECT path FROM files
                     WHERE json_valid(frontmatter_json) AND json_type(frontmatter_json, ?1) IS NOT NULL
                     ORDER BY path",
                )?;
                stmt.query_map([path], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            }
            Some(v) => {
                let v = match v {
                    "true" => "1",
                    "false" => "0",
                    v => v,
                };
                let mut stmt = self.conn.prepare_cached(
                    "SELECT f.path FROM files f
                     WHERE json_valid(f.frontmatter_json) AND json_type(f.frontmatter_json, ?1) IS NOT NULL
                       AND EXISTS (SELECT 1 FROM json_each(f.frontmatter_json, ?1) j
                                   WHERE lower(CAST(j.value AS TEXT)) = lower(?2))
                     ORDER BY f.path",
                )?;
                stmt.query_map(params![path, v], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            }
        };
        Ok(rows)
    }

    /// Every front matter key in the vault, with how many notes use it.
    pub fn property_keys(&self) -> Result<Vec<PropertyKey>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT j.key, count(*) FROM files f, json_each(f.frontmatter_json) j
             WHERE json_valid(f.frontmatter_json) AND json_type(f.frontmatter_json) = 'object'
             GROUP BY j.key ORDER BY count(*) DESC, j.key",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(PropertyKey {
                key: r.get(0)?,
                notes: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The values used for one front matter key (list items one by one), most used first.
    pub fn property_values(&self, key: &str, limit: usize) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT CAST(j.value AS TEXT) AS v FROM files f, json_each(f.frontmatter_json, ?1) j
             WHERE json_valid(f.frontmatter_json) AND json_type(f.frontmatter_json, ?1) IS NOT NULL
               AND j.type IN ('text', 'integer', 'real', 'true', 'false')
             GROUP BY v ORDER BY count(*) DESC, v LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![json_key_path(key), limit as i64], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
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

fn link_targets_block_anchor(
    vault: &Vault,
    referrer_note: &str,
    target: &str,
    kind: LinkKind,
    source_note: &str,
    anchor: &str,
) -> bool {
    let target = link_name(target, kind);
    let before_alias = target.split('|').next().unwrap_or(&target);
    let Some((note_target, fragment)) = before_alias.split_once('#') else {
        return false;
    };
    if !fragment
        .strip_prefix('^')
        .is_some_and(|id| id.eq_ignore_ascii_case(anchor))
    {
        return false;
    }
    if note_target.trim().is_empty() {
        return referrer_note == source_note;
    }
    vault
        .resolve_link(&target)
        .is_some_and(|entry| entry.path == source_note)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::sample;

    #[test]
    fn sqlite_version_policy_rejects_releases_without_the_wal_reset_fix() {
        assert!(!sqlite_version_is_supported(3_051_002));
        assert!(sqlite_version_is_supported(3_051_003));
        assert!(!sqlite_version_is_supported(3_052_000));
        assert!(sqlite_version_is_supported(3_053_000));
        assert!(sqlite_version_is_supported(3_054_001));
        assert!(matches!(
            check_sqlite_version(3_052_000, "3.52.0"),
            Err(Error::UnsupportedSqliteVersion(version)) if version == "3.52.0"
        ));
    }

    #[test]
    fn linked_bundled_sqlite_meets_the_wal_reset_floor() {
        ensure_supported_sqlite_version().unwrap_or_else(|error| {
            panic!(
                "linked SQLite {} is unsupported: {error}",
                rusqlite::version()
            )
        });
    }

    #[test]
    fn rebuilding_with_an_unavailable_note_keeps_its_index_rows_and_block_identity() {
        let vault_dir = tempfile::tempdir().unwrap();
        let index_dir = tempfile::tempdir().unwrap();
        fs::write(vault_dir.path().join("A.md"), "A paragraph.\n").unwrap();
        let catalog =
            Catalog::open(vault_dir.path(), &index_dir.path().join("device.json")).unwrap();
        let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
        index
            .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
            .unwrap();
        let before = index.reader().unwrap().blocks("A.md").unwrap();
        let block_id = before.blocks[0].block.block_id.clone();

        let mut unavailable = Vault::open(vault_dir.path()).unwrap();
        unavailable.mark_unavailable_for_test("A.md");
        fs::remove_file(vault_dir.path().join("A.md")).unwrap();
        index.rebuild_with_catalog(&unavailable, &catalog).unwrap();

        let after = index.reader().unwrap().blocks("A.md").unwrap();
        assert_eq!(after.blocks[0].block.block_id, block_id);
        assert_eq!(index.reader().unwrap().note_count().unwrap(), 1);
        assert!(unavailable.diagnostics().iter().any(|diagnostic| {
            diagnostic.path == "A.md" && diagnostic.kind == DiagnosticKind::FileUnavailable
        }));

        let recovered_walk = Vault::open(vault_dir.path()).unwrap();
        let report = index.sync_with_catalog(&recovered_walk, &catalog).unwrap();
        assert_eq!(report.removed, ["A.md"]);
        assert_eq!(index.reader().unwrap().note_count().unwrap(), 0);
    }

    #[test]
    fn index_and_reader_connections_use_the_safe_sqlite_profile() {
        let dir = sample();
        let (_d, idx) = index_for(&dir);
        let check = |conn: &Connection| {
            let mode: String = conn
                .pragma_query_value(None, "journal_mode", |row| row.get(0))
                .unwrap();
            let synchronous: i64 = conn
                .pragma_query_value(None, "synchronous", |row| row.get(0))
                .unwrap();
            let foreign_keys: i64 = conn
                .pragma_query_value(None, "foreign_keys", |row| row.get(0))
                .unwrap();
            let journal_size_limit: i64 = conn
                .pragma_query_value(None, "journal_size_limit", |row| row.get(0))
                .unwrap();
            assert_eq!(mode.to_lowercase(), "wal");
            assert_eq!(synchronous, 1, "NORMAL");
            assert_eq!(foreign_keys, 1);
            assert_eq!(journal_size_limit, JOURNAL_SIZE_LIMIT_BYTES);
        };
        check(&idx.conn);
        check(&idx.reader().unwrap().conn);
    }

    #[test]
    fn property_inspector_returns_schema_fields_scopes_and_seed_defaults() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            dir.path().join("A.md"),
            "---\nkind: topic\n---\n\n## Heading\nscore:: 2\n\nText.\n",
        )
        .unwrap();
        fs::write(
            dir.path().join(".notes-app/schemas/topic.json"),
            r#"{
              "$id":"topic",
              "x-notes":{"match":[{"property":"kind","equals":"topic"}]},
              "type":"object",
              "properties":{
                "score":{"type":"integer","minimum":1,"maximum":5,"default":3,"x-notes":{"widget":"rating"}},
                "app_value":{"type":"string","x-notes":{"storage":"app"}}
              }
            }"#,
        )
        .unwrap();
        let (_index_dir, mut index) = index_for(&dir);
        let device_dir = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(dir.path(), &device_dir.path().join("device.json")).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        index.sync_with_catalog(&vault, &catalog).unwrap();
        catalog
            .set_app_property("A.md", "app_value", Value::from("stored"), &[])
            .unwrap();
        index.sync_with_catalog(&vault, &catalog).unwrap();
        let reader = index.reader().unwrap();

        let file_scope = reader.property_inspector("A.md", None, None).unwrap();
        assert_eq!(file_scope.target, crate::metadata::PropertyTarget::File);
        let score_field = file_scope
            .fields
            .iter()
            .find(|field| field.key == "score")
            .unwrap();
        assert_eq!(score_field.widget.as_deref(), Some("rating"));
        assert_eq!(score_field.minimum, Some(1.0));
        assert!(file_scope.properties.iter().any(|property| {
            property.key == "score"
                && property.value == Some(Value::from(3))
                && property.origin == PropertyOrigin::Default
        }));
        assert!(file_scope.properties.iter().any(|property| {
            property.key == "app_value"
                && property.value == Some(Value::from("stored"))
                && property.origin == PropertyOrigin::Catalog
        }));

        let heading = reader
            .blocks("A.md")
            .unwrap()
            .blocks
            .into_iter()
            .find(|block| block.kind == "heading")
            .unwrap();
        let selected = reader
            .property_inspector(
                "A.md",
                Some(5),
                Some(crate::metadata::PropertyTarget::Block(
                    heading.block.block_id.clone(),
                )),
            )
            .unwrap();
        assert_eq!(selected.breadcrumb.len(), 2);
        assert!(selected.properties.iter().any(|property| {
            property.key == "score"
                && property.value.as_ref().and_then(Value::as_f64) == Some(2.0)
                && property.source_block_id.as_deref() == Some(heading.block.block_id.as_str())
        }));
    }

    #[test]
    fn idle_wal_checkpoint_truncates_the_sidecar() {
        let dir = sample();
        let (_d, idx) = index_for(&dir);
        idx.conn
            .execute_batch(
                "CREATE TABLE checkpoint_probe(value); INSERT INTO checkpoint_probe VALUES (1);",
            )
            .unwrap();
        let wal_path = idx.path.with_extension("sqlite-wal");
        assert!(fs::metadata(&wal_path).unwrap().len() > 0);

        assert!(idx.checkpoint_wal_if_idle().unwrap());
        assert_eq!(fs::metadata(wal_path).unwrap().len(), 0);
    }

    fn index_for(dir: &tempfile::TempDir) -> (tempfile::TempDir, Index) {
        let idx_dir = tempfile::tempdir().unwrap();
        let (idx, rebuilt) = Index::open(&idx_dir.path().join("v.sqlite")).unwrap();
        assert!(rebuilt.is_none());
        let _ = dir;
        (idx_dir, idx)
    }

    /// Stage 0 baseline: readers are opened read-only, so a query connection can never
    /// write the index, whatever it is asked.
    #[test]
    fn reader_connection_cannot_write() {
        let dir = sample();
        let (_d, mut idx) = index_for(&dir);
        idx.rebuild(&Vault::open(dir.path()).unwrap()).unwrap();
        let reader = idx.reader().unwrap();
        let err = reader.conn.execute("DELETE FROM files", []).unwrap_err();
        assert!(err.to_string().contains("readonly"), "{err}");
        assert!(reader.note_count().unwrap() > 0);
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
    fn block_referrers_include_percent_encoded_markdown_fragments() {
        let dir = sample();
        fs::write(dir.path().join("Source.md"), "Source block ^block-a\n").unwrap();
        fs::write(
            dir.path().join("Other.md"),
            "[See the block](Source.md%23%5Eblock-a)\n",
        )
        .unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let (_index_dir, mut index) = index_for(&dir);
        index.sync(&vault).unwrap();

        let referrers = index
            .reader()
            .unwrap()
            .block_referrers(&vault, "Source.md", "block-a")
            .unwrap();
        assert_eq!(
            referrers
                .into_iter()
                .map(|referrer| referrer.note)
                .collect::<Vec<_>>(),
            ["Other.md"]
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

    fn indexed(files: &[(&str, &str)]) -> (tempfile::TempDir, tempfile::TempDir, Index) {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let p = dir.path().join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        let (idx_dir, mut idx) = index_for(&dir);
        idx.sync(&Vault::open(dir.path()).unwrap()).unwrap();
        (dir, idx_dir, idx)
    }

    #[test]
    fn readers_see_the_old_index_until_a_rebuild_commits() {
        let (v, _i, mut idx) = indexed(&[("A.md", "gardens"), ("B.md", "rivers")]);
        let reader = idx.reader().unwrap();
        fs::write(v.path().join("A.md"), "deserts").unwrap();
        let vault = Vault::open(v.path()).unwrap();
        let pending = idx.prepare_rebuild(&vault).unwrap();
        assert_eq!(
            reader.search("gardens", 10).unwrap(),
            ["A.md"],
            "not empty mid-rebuild"
        );
        assert!(reader.search("deserts", 10).unwrap().is_empty());
        pending.commit().unwrap();
        assert_eq!(reader.search("deserts", 10).unwrap(), ["A.md"]);
        assert_eq!(reader.search("rivers", 10).unwrap(), ["B.md"]);
    }

    #[test]
    fn tags_come_from_body_and_front_matter() {
        let (_v, _i, idx) = indexed(&[
            (
                "A.md",
                "---\ntags: [project/alpha, '#Draft']\n---\nBody #Project and #idea\n",
            ),
            (
                "B.md",
                "---\ntags: project, idea\n---\n`#notatag` #project/beta\n",
            ),
            ("C.md", "#Idea again #idea\n"),
        ]);
        let r = idx.reader().unwrap();
        let tags: Vec<_> = r
            .tags()
            .unwrap()
            .into_iter()
            .map(|t| (t.name, t.notes))
            .collect();
        assert_eq!(
            tags,
            [
                ("Draft".into(), 1),
                ("idea".into(), 3),
                ("Project".into(), 2), // a tie between spellings goes to the first by sort
                ("project/alpha".into(), 1),
                ("project/beta".into(), 1)
            ]
        );
        assert_eq!(r.notes_with_tag("#PROJECT").unwrap(), ["A.md", "B.md"]);
        assert_eq!(r.notes_with_tag("project/beta").unwrap(), ["B.md"]);
        assert!(
            r.notes_with_tag("proj").unwrap().is_empty(),
            "a tag is not a prefix"
        );
    }

    #[test]
    fn link_suggestions_use_names_and_aliases() {
        let (_v, _i, idx) = indexed(&[
            ("Plans/Roadmap.md", "---\naliases: [Plan of record]\n---\n"),
            ("Plan.md", ""),
            ("Explain 100%.md", ""),
            ("Other.md", "---\nalias: Planning\n---\n"),
        ]);
        let r = idx.reader().unwrap();
        let got: Vec<_> = r
            .suggest_links("plan", 10)
            .unwrap()
            .into_iter()
            .map(|s| (s.path, s.alias))
            .collect();
        assert_eq!(
            got,
            [
                ("Plan.md".into(), None),
                ("Other.md".into(), Some("Planning".into())),
                ("Plans/Roadmap.md".into(), Some("Plan of record".into())),
            ]
        );
        assert_eq!(
            r.suggest_links("0%", 10).unwrap().len(),
            1,
            "% is not a wildcard"
        );
    }

    #[test]
    fn anchors_list_headings_and_block_ids() {
        let (_v, _i, idx) = indexed(&[(
            "N.md",
            "# Intro\n\nText ^first\n\n## Details\n\n| a |\n| - |\n\n^tbl\n\nAgain ^FIRST\n",
        )]);
        let a = idx.reader().unwrap().anchors("N.md").unwrap();
        let headings: Vec<_> = a
            .headings
            .iter()
            .map(|h| (h.text.as_str(), h.path.as_str(), h.line))
            .collect();
        assert_eq!(
            headings,
            [("Intro", "Intro", 1), ("Details", "Intro#Details", 5)]
        );
        let blocks: Vec<_> = a
            .blocks
            .iter()
            .map(|b| (b.id.as_str(), b.kind.as_str()))
            .collect();
        assert_eq!(
            blocks,
            [("first", "paragraph"), ("tbl", "table")],
            "duplicates are left out"
        );

        let listing = idx.reader().unwrap().blocks("N.md").unwrap();
        assert!(!listing.revision.hash.is_empty());
        assert_eq!(listing.blocks.first().unwrap().kind, "heading");
        assert!(!listing.blocks.first().unwrap().can_make_portable);
        assert!(
            listing
                .blocks
                .iter()
                .all(|block| { block.block.note == "N.md" && !block.block.block_id.is_empty() })
        );
        assert!(
            listing
                .blocks
                .iter()
                .any(|block| block.authored_anchor.as_deref() == Some("tbl"))
        );
        assert!(
            listing
                .blocks
                .iter()
                .find(|block| block.authored_anchor.as_deref() == Some("first"))
                .unwrap()
                .can_move
        );
        assert!(
            !listing
                .blocks
                .iter()
                .find(|block| block.authored_anchor.as_deref() == Some("FIRST"))
                .unwrap()
                .can_make_portable
        );
    }

    #[test]
    fn indexing_recovers_a_portable_anchor_saved_before_catalog_aliasing() {
        let vault_dir = tempfile::tempdir().unwrap();
        let index_dir = tempfile::tempdir().unwrap();
        let original = "A paragraph.\n";
        let analysis = analyze(original);
        let fingerprint =
            crate::metadata::block_fingerprints("A.md", original, &analysis)[0].clone();
        let anchor = crate::metadata::portable_anchor(&fingerprint, 0).unwrap();
        fs::write(
            vault_dir.path().join("A.md"),
            format!("A paragraph. ^{anchor}\n"),
        )
        .unwrap();
        let catalog =
            Catalog::open(vault_dir.path(), &index_dir.path().join("device.json")).unwrap();
        let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();

        index
            .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
            .unwrap();

        let provisional = Catalog::provisional_id(&fingerprint).unwrap();
        let blocks = index.reader().unwrap().blocks("A.md").unwrap();
        assert_eq!(blocks.blocks.len(), 1);
        assert_eq!(
            catalog.resolve_identity(&provisional).unwrap(),
            blocks.blocks[0].block.block_id
        );
        assert!(
            !blocks.blocks[0]
                .block
                .block_id
                .starts_with(crate::catalog::PROVISIONAL_PREFIX)
        );
    }

    #[test]
    fn front_matter_queries() {
        let (_v, _i, idx) = indexed(&[
            (
                "A.md",
                "---\nstatus: Done\nrating: 4\ndraft: false\nup: \"[[Home]]\"\n---\n",
            ),
            (
                "B.md",
                "---\nstatus: [done, review]\n\"odd \\\" key\": 1\n---\n",
            ),
            ("C.md", "---\nstatus: open\n---\n"),
            ("D.md", "---\nbad: [unclosed\n---\n"),
            ("E.md", "no front matter"),
        ]);
        let r = idx.reader().unwrap();
        assert_eq!(
            r.notes_with_property("status", None).unwrap(),
            ["A.md", "B.md", "C.md"]
        );
        assert_eq!(
            r.notes_with_property("status", Some("done")).unwrap(),
            ["A.md", "B.md"]
        );
        assert_eq!(
            r.notes_with_property("rating", Some("4")).unwrap(),
            ["A.md"]
        );
        assert_eq!(
            r.notes_with_property("draft", Some("false")).unwrap(),
            ["A.md"]
        );
        assert_eq!(r.notes_with_property("odd \" key", None).unwrap(), ["B.md"]);
        let keys: Vec<_> = r
            .property_keys()
            .unwrap()
            .into_iter()
            .map(|k| (k.key, k.notes))
            .collect();
        assert_eq!(keys[0], ("status".into(), 3));
        assert_eq!(
            r.property_values("status", 10).unwrap(),
            ["Done", "done", "open", "review"]
        );
    }

    #[test]
    fn catalog_properties_and_schema_union_survive_index_sync() {
        let vault_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(vault_dir.path().join(".notes-app/schemas")).unwrap();
        fs::write(
            vault_dir.path().join("A.md"),
            "---\ntype: book\nlabels: [root]\n---\n# Parent\nlabels:: [parent]\n\n## Child\nbody paragraph\n",
        )
        .unwrap();
        fs::write(
            vault_dir
                .path()
                .join(".notes-app/schemas/book.schema.json"),
            r#"{
              "$id": "book",
              "x-notes": {"match": {"type": "book"}},
              "properties": {
                "labels": {"type": "array", "items": {"type": "string"}, "x-notes": {"merge": "union"}},
                "rating": {"type": "number", "x-notes": {"storage": "app"}}
              }
            }"#,
        )
        .unwrap();

        let vault = Vault::open(vault_dir.path()).unwrap();
        let (_index_dir, mut index) = index_for(&vault_dir);
        let local = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(vault_dir.path(), &local.path().join("device.json")).unwrap();
        index.sync_with_catalog(&vault, &catalog).unwrap();
        let target_id: String = index
            .conn
            .query_row(
                "SELECT b.block_id FROM blocks b JOIN files f ON f.id=b.file_id
                 WHERE f.path='A.md' AND b.line_start=9",
                [],
                |row| row.get(0),
            )
            .unwrap();

        let first = catalog
            .set_app_property(&target_id, "rating", Value::from(3), &[])
            .unwrap();
        assert_eq!(first.value, Some(Value::from(3)));
        let second = catalog
            .set_app_property(&target_id, "rating", Value::from(4), &first.heads)
            .unwrap();
        assert!(!second.conflicted);
        assert_eq!(second.value, Some(Value::from(4)));

        index.sync_with_catalog(&vault, &catalog).unwrap();
        let properties = index
            .reader()
            .unwrap()
            .effective_properties(&target_id)
            .unwrap();
        let labels = properties
            .iter()
            .find(|property| property.key == "labels")
            .unwrap();
        assert_eq!(labels.value, Some(serde_json::json!(["parent", "root"])));
        assert_eq!(labels.inheritance_depth, 2);
        let rating = properties
            .iter()
            .find(|property| property.key == "rating")
            .unwrap();
        assert_eq!(rating.value.as_ref().and_then(Value::as_f64), Some(4.0));
        assert_eq!(rating.origin, PropertyOrigin::Catalog);
    }

    #[test]
    fn external_anchor_move_is_suggested_then_keeps_id_after_confirmation() {
        let vault_dir = tempfile::tempdir().unwrap();
        let local_dir = tempfile::tempdir().unwrap();
        let index_dir = tempfile::tempdir().unwrap();
        let source = "old wording ^move-me\n";
        fs::write(vault_dir.path().join("A.md"), source).unwrap();
        let old_fingerprint = block_fingerprints("A.md", source, &analyze(source))[0].clone();
        let catalog =
            Catalog::open(vault_dir.path(), &local_dir.path().join("device.json")).unwrap();
        let old_id = catalog.mint_identity(&old_fingerprint).unwrap();
        let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
        index
            .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
            .unwrap();

        fs::write(vault_dir.path().join("A.md"), "").unwrap();
        let moved_source = "new wording ^move-me\n";
        fs::write(vault_dir.path().join("B.md"), moved_source).unwrap();
        let target_fingerprint =
            block_fingerprints("B.md", moved_source, &analyze(moved_source))[0].clone();
        let report = index
            .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
            .unwrap();
        let review = report
            .identity_reviews
            .iter()
            .find(|review| review.block_id == old_id)
            .expect("the removed durable block is reported");
        assert!(review.probable_move);
        assert_eq!(review.candidates.len(), 1);
        let candidate = &review.candidates[0];
        assert_eq!(candidate.path, "B.md");
        assert_eq!(candidate.matched_by, IdentityMatch::AuthoredAnchor);
        assert_ne!(candidate.block_id, old_id);

        catalog
            .confirm_identity_relink(&review.fingerprint, &target_fingerprint)
            .unwrap();
        index
            .sync_with_catalog(&Vault::open(vault_dir.path()).unwrap(), &catalog)
            .unwrap();
        assert_eq!(
            index
                .reader()
                .unwrap()
                .block_location(&old_id)
                .unwrap()
                .map(|location| location.path),
            Some("B.md".into())
        );
    }
}
