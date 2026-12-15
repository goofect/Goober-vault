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

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::time::Instant;

use std::time::Duration;

use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
use unicode_normalization::UnicodeNormalization;

use crate::catalog::{AppPropertyEntry, BlockFingerprint, Catalog};
use crate::formula::{
    Collection, FormulaCandidate, FormulaCollections, FormulaData, FormulaEngine, FormulaProgram,
    FormulaSeverity, FormulaValue,
};
use crate::markdown::{Analysis, AnchorStatus, LinkKind, analyze, link_name};
use crate::metadata::{
    DiagnosticSeverity, EffectiveProperty, ExtractedProperty, FieldSchema, Metadata,
    MetadataDiagnostic, PropertyOrigin, PropertyType, ResolvedSchema, SchemaRegistry,
    WorkspaceProblem, block_fingerprints, extract_properties, resolve_effective_properties,
};
use crate::note::{NoteFile, Revision};
use crate::query::{QueryFilter, QueryOperator, QueryPage, QueryRequest, QueryRow, QueryScope};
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
    /// The target name plus its own link-field keys, for a colliding alias.
    pub label: Option<String>,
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

/// Current identity and location hints for a requested embed slice. The editor uses the
/// authored anchor or heading path to re-resolve offsets from `LiveParse` after changes.
/// For unanchored canonical blocks, the ordinal resolves the initial live range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct EmbedSlice {
    pub block_id: Option<String>,
    /// The current indexed block ordinal, used to bind unanchored IDs to a LiveParse range.
    pub ordinal: Option<u32>,
    pub anchor: Option<String>,
    pub heading_path: Option<String>,
    pub line: Option<u32>,
    pub ambiguous: bool,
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
const SCHEMA_VERSION: i64 = 23;
/// Notes read and parsed in parallel per step, so only this many bodies are in memory.
const CHUNK: usize = 16;
const STATEMENT_CACHE_CAPACITY: usize = 128;
/// Stage 2's release benchmark selected 64 MiB (16,384 4 KiB pages) for the index writer;
/// see `docs/spikes/index-cache-benchmark.md` (D45).
const INDEX_CACHE_PAGES: i64 = 16_384;
/// How long either side waits on a lock before giving up with a retryable error.
const BUSY_TIMEOUT: Duration = Duration::from_millis(2000);
/// Keep a large WAL from lingering after an idle checkpoint.
const JOURNAL_SIZE_LIMIT_BYTES: i64 = 64 * 1024 * 1024;

fn parse_relation_cardinality(
    value: Option<String>,
) -> Result<Option<crate::metadata::RelationCardinality>> {
    value
        .map(|value| match value.as_str() {
            "one" => Ok(crate::metadata::RelationCardinality::One),
            "many" => Ok(crate::metadata::RelationCardinality::Many),
            _ => Err(Error::Catalog(format!(
                "unknown relation cardinality '{value}'"
            ))),
        })
        .transpose()
}

fn sqlite_version_is_supported(version: i32) -> bool {
    // SQLite encodes its version as major * 1_000_000 + minor * 1_000 + patch.
    // Compare the components so the 3.52 line is rejected as a whole, while later
    // 3.x releases (including a future three-digit minor) remain accepted.
    let (major, minor, patch) = (
        version / 1_000_000,
        (version / 1_000) % 1_000,
        version % 1_000,
    );
    (major == 3 && minor == 51 && patch >= 3) || (major == 3 && minor >= 53) || major > 3
}

fn check_sqlite_version(version: i32, label: &str) -> Result<()> {
    if sqlite_version_is_supported(version) {
        Ok(())
    } else {
        Err(Error::UnsupportedSqliteVersion(label.to_owned()))
    }
}

pub fn ensure_supported_sqlite_version() -> Result<()> {
    check_sqlite_version(rusqlite::version_number(), rusqlite::version())
}

/// Resolved location checks used by one-shot commands before opening app-owned stores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageLocationStatus {
    pub path: PathBuf,
    pub inside_vault: bool,
    pub unresolved_symlink: bool,
    pub filesystem: crate::storage::FilesystemKind,
    pub sync_root: Option<(PathBuf, String)>,
}

fn resolve_storage_path(path: &Path) -> (PathBuf, PathBuf, bool) {
    let target = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut probe = target.as_path();
    let mut missing = Vec::new();
    let mut unresolved_symlink = false;
    let (resolved, filesystem_path) = loop {
        if let Ok(existing) = probe.canonicalize() {
            let mut resolved = existing.clone();
            for component in missing.iter().rev() {
                if component == std::ffi::OsStr::new("..") {
                    resolved.pop();
                } else if component != std::ffi::OsStr::new(".") {
                    resolved.push(component);
                }
            }
            break (resolved, existing);
        }
        if std::fs::symlink_metadata(probe).is_ok_and(|metadata| metadata.file_type().is_symlink())
        {
            unresolved_symlink = true;
            break (target.clone(), target.clone());
        }
        let Some(name) = probe.file_name() else {
            if probe.components().next_back() == Some(std::path::Component::ParentDir) {
                missing.push(std::ffi::OsString::from(".."));
                let Some(parent) = probe.parent() else {
                    break (target.clone(), target.clone());
                };
                probe = parent;
                continue;
            }
            break (target.clone(), target.clone());
        };
        missing.push(name.to_os_string());
        let Some(parent) = probe.parent() else {
            break (target.clone(), target.clone());
        };
        probe = parent;
    };
    (resolved, filesystem_path, unresolved_symlink)
}

/// Inspects a future or existing app-owned database path without creating it.
pub fn inspect_storage_location(
    path: &Path,
    vault_root: &Path,
    declared_sync_roots: &[PathBuf],
) -> StorageLocationStatus {
    let (resolved, filesystem_path, unresolved_symlink) = resolve_storage_path(path);
    let vault_root = vault_root
        .canonicalize()
        .unwrap_or_else(|_| vault_root.to_path_buf());
    let sync_root = crate::storage::sync_root_for(&resolved, declared_sync_roots)
        .map(|hit| (hit.root, hit.reason))
        .or_else(|| {
            declared_sync_roots.iter().find_map(|root| {
                let (root, _, _) = resolve_storage_path(root);
                resolved
                    .starts_with(&root)
                    .then(|| (root, "declared in sync.json".into()))
            })
        });
    StorageLocationStatus {
        path: resolved.clone(),
        inside_vault: resolved.starts_with(vault_root),
        unresolved_symlink,
        filesystem: crate::storage::filesystem_kind(&filesystem_path),
        sync_root,
    }
}

const SCHEMA: &str = "
CREATE TABLE files(
  id INTEGER PRIMARY KEY,          -- the note's identity; kept across renames
  path TEXT NOT NULL UNIQUE,       -- its current location
  size INTEGER NOT NULL,
  modified INTEGER,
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
  wiki INTEGER NOT NULL CHECK(wiki IN (0,1)),
  block_id TEXT REFERENCES blocks(block_id) ON DELETE CASCADE,
  span_start INTEGER,
  span_end INTEGER,
  CHECK((span_start IS NULL)=(span_end IS NULL)),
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
CREATE INDEX properties_by_file_id ON properties(file_id,property_id);
CREATE TABLE field_rules(
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  key TEXT NOT NULL,
  value_type TEXT NOT NULL,
  items_json TEXT CHECK(items_json IS NULL OR json_valid(items_json)),
  object_value INTEGER NOT NULL DEFAULT 0 CHECK(object_value IN (0,1)),
  relation_cardinality TEXT CHECK(relation_cardinality IS NULL OR relation_cardinality IN ('one','many')),
  merge_mode TEXT NOT NULL DEFAULT 'override' CHECK(merge_mode IN ('override','union','intersect','min','max')),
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
  disambiguate_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(disambiguate_json)),
  relation INTEGER NOT NULL DEFAULT 0 CHECK(relation IN (0,1)),
  display_order INTEGER NOT NULL DEFAULT 0,
  required INTEGER NOT NULL DEFAULT 0 CHECK(required IN (0,1)),
  prompt INTEGER NOT NULL DEFAULT 0 CHECK(prompt IN (0,1)),
  PRIMARY KEY(file_id,key)
) WITHOUT ROWID;
CREATE TABLE schema_matches(
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  schema_id TEXT NOT NULL,
  ordinal INTEGER NOT NULL,
  PRIMARY KEY(file_id,schema_id)
) WITHOUT ROWID;
CREATE INDEX schema_matches_by_id ON schema_matches(schema_id,file_id);
CREATE TABLE schema_bindings(
  file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
  children_predicate TEXT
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
  WITH candidates AS (
    SELECT b.file_id,a.block_id AS target_id,p.block_id AS source_block_id,p.key,p.property_id,a.depth
      FROM block_ancestry a JOIN blocks b ON b.block_id=a.block_id
      JOIN properties p ON p.block_id=a.ancestor_id
    UNION ALL
    SELECT b.file_id,b.block_id,p.block_id AS source_block_id,p.key,p.property_id,
           1+(SELECT MAX(x.depth) FROM block_ancestry x WHERE x.block_id=b.block_id)
      FROM blocks b JOIN properties p ON p.file_id=b.file_id AND p.block_id IS NULL
  )
  SELECT file_id,target_id,source_block_id,
         FIRST_VALUE(key) OVER(
           PARTITION BY file_id,target_id,key COLLATE NOCASE ORDER BY property_id
         ) AS key,
         property_id,depth
    FROM candidates;
CREATE VIEW scope_property_states AS
  WITH grouped AS (
    SELECT c.file_id,c.target_id,c.key,c.source_block_id,c.depth,
           COALESCE(fr.merge_mode,'override') AS merge_mode,
           COALESCE(fr.storage,'markdown') AS storage,
           CASE WHEN fr.object_value=1 THEN NULL ELSE fr.value_type END AS declared_type,
           COUNT(*) AS entry_count,
           MAX(p.conflict) AS property_conflict,
           MAX(CASE WHEN (COALESCE(fr.storage,'markdown')='app' AND p.origin<>'catalog')
                          OR (COALESCE(fr.storage,'markdown')<>'app' AND p.origin='catalog')
                    THEN 1 ELSE 0 END) AS storage_conflict,
           MAX(CASE WHEN (p.origin<>'catalog' AND p.value_text='!unset')
                         OR (p.origin='catalog' AND p.value_json='{\"unset\":true}')
                    THEN 1 ELSE 0 END) AS unset_value,
           COALESCE(MIN(CASE WHEN p.origin='catalog' THEN p.property_id END),MIN(p.property_id)) AS property_id
      FROM property_candidates c
      JOIN properties p ON p.property_id=c.property_id
      LEFT JOIN field_rules fr ON fr.file_id=c.file_id AND fr.key=c.key COLLATE NOCASE
     GROUP BY c.file_id,c.target_id,c.key COLLATE NOCASE,c.source_block_id,c.depth,
              COALESCE(fr.merge_mode,'override'),COALESCE(fr.storage,'markdown'),
              fr.value_type,fr.object_value
  )
  SELECT g.file_id,g.target_id,g.key,g.source_block_id,g.depth,g.merge_mode,g.storage,
         g.declared_type,g.entry_count,g.property_conflict,g.storage_conflict,g.unset_value,
         p.property_id,p.value_type,p.value_text,p.value_num,p.value_json,p.origin,
         CASE WHEN g.storage_conflict=1 THEN 'storage_conflict'
              WHEN g.property_conflict=1 OR g.entry_count>1 THEN 'duplicate_conflict'
              WHEN g.unset_value=1 THEN 'unset'
              ELSE 'valid' END AS status,
         CASE WHEN g.merge_mode IN ('union','intersect')
                    THEN p.value_type='list' AND json_type(p.value_json)='array'
              WHEN g.merge_mode IN ('min','max')
                    THEN (COALESCE(g.declared_type,p.value_type)='number'
                          AND p.value_type='number' AND p.value_num IS NOT NULL)
                      OR (COALESCE(g.declared_type,p.value_type)='date' AND p.value_text IS NOT NULL
                          AND p.value_text=substr(p.value_text,1,10)
                          AND length(CAST(p.value_text AS BLOB))=10
                          AND substr(p.value_text,1,10) GLOB '????-??-??'
                          AND p.value_num IS NOT NULL
                          AND date(substr(p.value_text,1,10))=substr(p.value_text,1,10))
                      -- value_num is derived by Rust's RFC3339 parser, so SQL accepts the same datetimes.
                      OR (COALESCE(g.declared_type,p.value_type)='datetime'
                          AND p.value_text IS NOT NULL AND p.value_num IS NOT NULL)
              ELSE 1 END AS type_fits
    FROM grouped g JOIN properties p ON p.property_id=g.property_id;
CREATE VIEW effective_properties_override AS
  WITH ranked AS (
    SELECT s.*,ROW_NUMBER() OVER(
      PARTITION BY target_id,key ORDER BY depth
    ) AS rn
      FROM scope_property_states s
     WHERE merge_mode='override'
  )
  SELECT target_id,key,COALESCE(declared_type,value_type) AS value_type,
         CASE WHEN status='valid' THEN value_text END AS value_text,
         CASE WHEN status='valid' THEN value_num END AS value_num,
         CASE WHEN status='valid' THEN value_json END AS value_json,
         source_block_id,origin,depth AS inheritance_depth,
         CASE WHEN status IN ('storage_conflict','duplicate_conflict') THEN 1 ELSE 0 END AS has_conflict
    FROM ranked WHERE rn=1;
CREATE VIEW merge_contributors AS
  WITH bounded AS (
    SELECT s.*,
           MIN(CASE WHEN status='unset' THEN depth END) OVER(
             PARTITION BY target_id,key
           ) AS unset_depth
      FROM scope_property_states s
     WHERE merge_mode<>'override'
  )
  SELECT target_id,key,merge_mode,declared_type,property_id,value_type,value_text,value_num,
         value_json,source_block_id,origin,depth
    FROM bounded
   WHERE status='valid' AND type_fits=1 AND (unset_depth IS NULL OR depth<unset_depth);
CREATE VIEW effective_list_properties AS
  WITH contributors AS (
    SELECT * FROM merge_contributors WHERE merge_mode IN ('union','intersect')
  ), scopes AS (
    SELECT target_id,key,merge_mode,COUNT(*) AS scope_count,MIN(depth) AS depth
      FROM contributors GROUP BY target_id,key,merge_mode
  ), sources AS (
    SELECT *,ROW_NUMBER() OVER(PARTITION BY target_id,key,merge_mode ORDER BY depth,property_id) AS rn
      FROM contributors
  ), items AS (
    SELECT DISTINCT c.target_id,c.key,c.merge_mode,c.depth,j.type AS item_type,j.value AS item_value
      FROM contributors c JOIN json_each(c.value_json) j
  ), counted AS (
    SELECT target_id,key,merge_mode,item_type,item_value,COUNT(DISTINCT depth) AS scope_count
      FROM items GROUP BY target_id,key,merge_mode,item_type,item_value
  )
  SELECT s.target_id,s.key,COALESCE(src.declared_type,'list') AS value_type,
         NULL AS value_text,NULL AS value_num,
         COALESCE((
           SELECT json_group_array(
                    CASE WHEN i.item_type IN ('array','object') THEN json(i.item_value)
                         WHEN i.item_type='true' THEN json('true')
                         WHEN i.item_type='false' THEN json('false')
                         ELSE i.item_value END
                  )
             FROM counted i
            WHERE i.target_id=s.target_id AND i.key=s.key AND i.merge_mode=s.merge_mode
              AND (s.merge_mode='union' OR i.scope_count=s.scope_count)
         ),'[]') AS value_json,
         src.source_block_id,src.origin,s.depth AS inheritance_depth,0 AS has_conflict
    FROM scopes s JOIN sources src
      ON src.target_id=s.target_id AND src.key=s.key AND src.merge_mode=s.merge_mode AND src.rn=1;
CREATE VIEW effective_extreme_properties AS
  WITH ranked AS (
    SELECT c.*,
           MIN(c.depth) OVER (PARTITION BY target_id,key,merge_mode) AS nearest_depth,
           ROW_NUMBER() OVER(
      PARTITION BY target_id,key,merge_mode
      ORDER BY CASE WHEN merge_mode='min' THEN value_num END ASC,
               CASE WHEN merge_mode='max' THEN value_num END DESC,
               depth,property_id
    ) AS rn
      FROM merge_contributors c WHERE merge_mode IN ('min','max')
  )
  SELECT target_id,key,COALESCE(declared_type,value_type) AS value_type,value_text,value_num,value_json,
         source_block_id,origin,nearest_depth AS inheritance_depth,0 AS has_conflict
    FROM ranked WHERE rn=1;
CREATE VIEW effective_merge_empty_properties AS
  WITH bounded AS (
    SELECT s.*,
           MIN(CASE WHEN status='unset' THEN depth END) OVER(
             PARTITION BY target_id,key
           ) AS unset_depth,
           ROW_NUMBER() OVER(
             PARTITION BY target_id,key
             ORDER BY CASE WHEN status IN ('storage_conflict','duplicate_conflict') THEN 0 ELSE 1 END,
                      depth
           ) AS rn
      FROM scope_property_states s
     WHERE merge_mode<>'override'
  )
  SELECT b.target_id,b.key,COALESCE(b.declared_type,b.value_type) AS value_type,
         NULL AS value_text,NULL AS value_num,NULL AS value_json,
         b.source_block_id,b.origin,b.depth AS inheritance_depth,
         CASE WHEN b.status IN ('storage_conflict','duplicate_conflict') THEN 1 ELSE 0 END AS has_conflict
    FROM bounded b
   WHERE b.rn=1 AND b.unset_depth IS NULL
     AND NOT EXISTS(
       SELECT 1 FROM merge_contributors c WHERE c.target_id=b.target_id AND c.key=b.key
     );
CREATE VIEW effective_unset_properties AS
  WITH ranked AS (
    SELECT s.*,ROW_NUMBER() OVER(PARTITION BY target_id,key ORDER BY depth) AS rn
      FROM scope_property_states s
     WHERE merge_mode<>'override' AND status='unset'
  )
  SELECT r.target_id,r.key,COALESCE(r.declared_type,r.value_type) AS value_type,
         NULL AS value_text,NULL AS value_num,NULL AS value_json,
         r.source_block_id,r.origin,r.depth AS inheritance_depth,0 AS has_conflict
    FROM ranked r
   WHERE r.rn=1 AND NOT EXISTS(
     SELECT 1 FROM merge_contributors c WHERE c.target_id=r.target_id AND c.key=r.key
   );
CREATE VIEW effective_properties AS
  WITH resolved AS (
    SELECT target_id,key,value_type,value_text,value_num,value_json,source_block_id,origin,
           inheritance_depth,has_conflict FROM effective_properties_override
    UNION ALL
    SELECT target_id,key,value_type,value_text,value_num,value_json,source_block_id,origin,
           inheritance_depth,has_conflict FROM effective_list_properties
    UNION ALL
    SELECT target_id,key,value_type,value_text,value_num,value_json,source_block_id,origin,
           inheritance_depth,has_conflict FROM effective_extreme_properties
    UNION ALL
    SELECT target_id,key,value_type,value_text,value_num,value_json,source_block_id,origin,
           inheritance_depth,has_conflict FROM effective_merge_empty_properties
    UNION ALL
    SELECT target_id,key,value_type,value_text,value_num,value_json,source_block_id,origin,
           inheritance_depth,has_conflict FROM effective_unset_properties
  ), depth_limited AS (
    SELECT DISTINCT a.block_id AS target_id
      FROM block_ancestry a JOIN blocks ancestor ON ancestor.block_id=a.ancestor_id
     WHERE a.depth=256
  )
  SELECT r.target_id,r.key,r.value_type,
         CASE WHEN d.target_id IS NULL THEN r.value_text END AS value_text,
         CASE WHEN d.target_id IS NULL THEN r.value_num END AS value_num,
         CASE WHEN d.target_id IS NULL THEN r.value_json END AS value_json,
         r.source_block_id,r.origin,r.inheritance_depth,r.has_conflict,
         d.target_id IS NOT NULL AS limit_exceeded
    FROM resolved r LEFT JOIN depth_limited d ON d.target_id=r.target_id;
CREATE TABLE cache_block_ancestry(
  block_id TEXT NOT NULL,
  ancestor_id TEXT NOT NULL,
  depth INTEGER NOT NULL,
  PRIMARY KEY(block_id,ancestor_id)
) WITHOUT ROWID;
CREATE INDEX cache_block_ancestry_by_ancestor
  ON cache_block_ancestry(ancestor_id,block_id);
CREATE TABLE cache_effective_properties(
  target_id TEXT NOT NULL,
  key TEXT NOT NULL,
  value_type TEXT NOT NULL,
  value_text TEXT,
  value_num REAL,
  value_json TEXT,
  source_block_id TEXT,
  origin TEXT NOT NULL,
  inheritance_depth INTEGER NOT NULL,
  has_conflict INTEGER NOT NULL,
  limit_exceeded INTEGER NOT NULL,
  PRIMARY KEY(target_id,key)
) WITHOUT ROWID;
CREATE INDEX cache_effective_properties_by_key
  ON cache_effective_properties(key,target_id);
CREATE TABLE predicate_rules(
  name TEXT PRIMARY KEY,
  inverse TEXT,
  symmetric INTEGER NOT NULL CHECK(symmetric IN (0,1)),
  transitive INTEGER NOT NULL CHECK(transitive IN (0,1)),
  max_depth INTEGER NOT NULL CHECK(max_depth BETWEEN 1 AND 32)
) WITHOUT ROWID;
CREATE TABLE relation_edge_sources(
  edge_id INTEGER PRIMARY KEY,
  predicate TEXT NOT NULL,
  origin_key TEXT NOT NULL,
  source_path TEXT NOT NULL,
  target_path TEXT,
  target_text TEXT NOT NULL,
  origin TEXT NOT NULL CHECK(origin IN ('authored','promoted')),
  block_id TEXT,
  span_start INTEGER,
  span_end INTEGER,
  CHECK((span_start IS NULL)=(span_end IS NULL))
);
CREATE INDEX relation_edge_sources_by_predicate
  ON relation_edge_sources(predicate,source_path,target_path);
CREATE INDEX relation_edge_sources_by_target
  ON relation_edge_sources(predicate,target_path,source_path);
CREATE VIEW promoted_edges AS
  SELECT predicate,origin_key,source_path,target_path,target_text,origin,block_id,span_start,span_end
    FROM relation_edge_sources WHERE origin='promoted';
CREATE VIEW relation_edges AS
  SELECT predicate,origin_key,source_path,target_path,target_text,origin,block_id,span_start,span_end
    FROM relation_edge_sources
  UNION ALL
  SELECT r.inverse,e.origin_key,e.target_path,e.source_path,e.source_path,e.origin,e.block_id,e.span_start,e.span_end
    FROM relation_edge_sources e JOIN predicate_rules r ON r.name=e.predicate
   WHERE r.inverse IS NOT NULL AND e.target_path IS NOT NULL
  UNION ALL
  SELECT e.predicate,e.origin_key,e.target_path,e.source_path,e.source_path,e.origin,e.block_id,e.span_start,e.span_end
    FROM relation_edge_sources e JOIN predicate_rules r ON r.name=e.predicate
   WHERE r.symmetric=1 AND e.target_path IS NOT NULL;
CREATE VIEW relation_closure AS
  WITH RECURSIVE walk(predicate,source_path,target_path,depth,max_depth) AS (
    SELECT e.predicate,e.source_path,e.target_path,1,
           CASE WHEN r.transitive=1 THEN COALESCE(r.max_depth,12) ELSE 1 END
      FROM relation_edges e LEFT JOIN predicate_rules r ON r.name=e.predicate
     WHERE e.target_path IS NOT NULL
    UNION
    SELECT w.predicate,w.source_path,e.target_path,w.depth+1,w.max_depth
      FROM walk w JOIN relation_edges e
        ON e.predicate=w.predicate AND e.source_path=w.target_path
     WHERE w.depth<w.max_depth AND e.target_path IS NOT NULL
  )
  SELECT predicate,source_path,target_path,MIN(depth) AS depth
    FROM walk WHERE source_path<>target_path
   GROUP BY predicate,source_path,target_path;
CREATE TABLE cache_relation_edges(
  cache_id INTEGER PRIMARY KEY,
  predicate TEXT NOT NULL,
  origin_key TEXT NOT NULL,
  source_path TEXT NOT NULL,
  target_path TEXT,
  target_text TEXT NOT NULL,
  origin TEXT NOT NULL CHECK(origin IN ('authored','promoted')),
  block_id TEXT,
  span_start INTEGER,
  span_end INTEGER
);
CREATE INDEX cache_relation_edges_by_target
  ON cache_relation_edges(predicate,target_path,source_path);
CREATE TABLE cache_relation_closure(
  predicate TEXT NOT NULL,
  source_path TEXT NOT NULL,
  target_path TEXT NOT NULL,
  depth INTEGER NOT NULL,
  PRIMARY KEY(predicate,source_path,target_path)
) WITHOUT ROWID;
CREATE INDEX cache_relation_closure_by_target
  ON cache_relation_closure(predicate,target_path,source_path);
CREATE TABLE cache_promoted_edges(
  cache_id INTEGER PRIMARY KEY,
  predicate TEXT NOT NULL,
  origin_key TEXT NOT NULL,
  source_path TEXT NOT NULL,
  target_path TEXT,
  target_text TEXT NOT NULL,
  origin TEXT NOT NULL CHECK(origin='promoted'),
  block_id TEXT,
  span_start INTEGER,
  span_end INTEGER
);
CREATE INDEX cache_promoted_edges_by_target
  ON cache_promoted_edges(predicate,target_path,source_path);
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
  severity TEXT NOT NULL DEFAULT 'warning' CHECK(severity IN ('error','warning','info')),
  message TEXT NOT NULL
);
CREATE TABLE task_statuses(
  character TEXT PRIMARY KEY NOT NULL,
  label TEXT NOT NULL,
  counts TEXT NOT NULL CHECK(counts IN ('open','complete','excluded'))
) WITHOUT ROWID;
CREATE VIRTUAL TABLE fts USING fts5(
  title, body,
  content='', contentless_delete=1,
  tokenize='unicode61 remove_diacritics 2'
);
";

fn schema_objects(conn: &Connection) -> rusqlite::Result<BTreeSet<(String, String)>> {
    let mut statement = conn.prepare(
        "SELECT type, name FROM sqlite_schema
         WHERE type IN ('table', 'index', 'view', 'trigger')
           AND (type = 'index' OR name NOT LIKE 'sqlite_%')
         ORDER BY type, name",
    )?;
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

fn is_corrupt_sqlite_error(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(code, _)
            if matches!(
                code.code,
                rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
            )
    )
}

/// Checks the full current schema without modifying the index.
///
/// `None` means the file has another schema version and normal open handling should decide
/// whether to rebuild it. `Some(false)` means its current version is missing a required
/// table, index, view, or trigger.
pub fn current_schema_is_complete(path: &Path) -> Result<Option<bool>> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version != SCHEMA_VERSION {
        return Ok(None);
    }

    let expected = Connection::open_in_memory()?;
    expected.execute_batch(SCHEMA)?;
    let expected = schema_objects(&expected)?;
    let actual = schema_objects(&conn)?;
    Ok(Some(expected.is_subset(&actual)))
}

/// Lets `Index::open` decide whether a corrupt derived index can be rebuilt.
pub fn current_schema_is_complete_for_rebuild(path: &Path) -> Result<Option<bool>> {
    match current_schema_is_complete(path) {
        Err(Error::Index(error)) if is_corrupt_sqlite_error(&error) => Ok(None),
        result => result,
    }
}

/// Refuses a path that [`Index::open`] must not be given when a person typed it. `open`
/// replaces a file it cannot use and adds its tables to an unversioned database, so this
/// allows only a missing or empty file, an index of any version, or a damaged file with
/// the index's own name. The draft store beside the index is never one of these.
pub fn ensure_replaceable_index(path: &Path) -> Result<()> {
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_file() && metadata.len() == 0 => return Ok(()),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(Error::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    }
    let tables = || -> rusqlite::Result<BTreeSet<String>> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let mut statement = conn.prepare("SELECT name FROM sqlite_schema WHERE type = 'table'")?;
        statement.query_map([], |row| row.get(0))?.collect()
    };
    let replaceable = match tables() {
        Ok(tables) => tables.is_empty() || (tables.contains("files") && tables.contains("fts")),
        Err(error) if is_corrupt_sqlite_error(&error) => {
            path.file_name() == Some(std::ffi::OsStr::new("index.sqlite"))
        }
        Err(error) => return Err(error.into()),
    };
    if !replaceable {
        return Err(Error::Index(rusqlite::Error::InvalidParameterName(
            format!(
                "{} is not a notes index; refusing to replace it",
                path.display()
            ),
        )));
    }
    Ok(())
}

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

#[derive(Debug, Clone)]
struct RelationDiagnostic {
    key: String,
    block_id: Option<String>,
    code: String,
    message: String,
    span: Option<crate::metadata::ByteSpan>,
}

#[derive(Default)]
struct RelationMetrics {
    in_degree: HashMap<String, usize>,
    declared_predicates: HashSet<String>,
    ancestors: HashMap<(String, String), Vec<String>>,
    ancestor_depths: HashMap<(String, String), Vec<(u8, String)>>,
    descendants: HashMap<(String, String), Vec<String>>,
    related: HashMap<(String, String), Vec<String>>,
    virtual_properties: HashMap<(String, String), Vec<String>>,
    diagnostics: HashMap<String, Vec<RelationDiagnostic>>,
    edges: Vec<crate::views::SavedViewEdge>,
}

#[derive(Debug, Clone)]
struct RelationEdge {
    predicate: String,
    source: String,
    target: Option<String>,
    target_text: String,
    origins: Vec<RelationOrigin>,
}

fn read_relation_edges(conn: &Connection, sql: &str) -> Result<Vec<RelationEdge>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, Option<String>>(6)?,
            row.get::<_, Option<u32>>(7)?,
            row.get::<_, Option<u32>>(8)?,
        ))
    })?;
    let mut edges = Vec::new();
    for row in rows {
        let (predicate, key, source, target, target_text, origin, block_id, start, end) = row?;
        let kind = match origin.as_str() {
            "authored" => RelationOriginKind::Authored,
            "promoted" => RelationOriginKind::Promoted,
            _ => {
                return Err(Error::Formula(format!(
                    "unknown relation origin '{origin}'"
                )));
            }
        };
        edges.push(RelationEdge {
            predicate,
            source: source.clone(),
            target,
            target_text,
            origins: vec![RelationOrigin {
                note: source,
                key,
                block_id,
                span: start
                    .zip(end)
                    .map(|(start, end)| crate::metadata::ByteSpan { start, end }),
                kind,
            }],
        });
    }
    Ok(edges)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RelationOrigin {
    note: String,
    key: String,
    block_id: Option<String>,
    span: Option<crate::metadata::ByteSpan>,
    kind: RelationOriginKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RelationOriginKind {
    Authored,
    Promoted,
}

#[derive(Default)]
struct QueryMetrics {
    backlinks: HashMap<String, usize>,
    relations: RelationMetrics,
}

/// Cycle and cost guards for one row's evaluation.
#[derive(Default)]
struct EvalGuard {
    /// `(entity, key)` pairs being resolved by `nearest` walks and candidate formulas.
    stack: HashSet<(String, String)>,
    /// Candidate formulas already evaluated, so shared targets are not walked again.
    formulas: HashMap<(String, String), CandidateFormula>,
    /// Candidate formulas nested inside one another.
    depth: usize,
}

/// A candidate's formula field: its value, and why it could not be computed.
type CandidateFormula = (
    Option<EffectiveProperty>,
    Option<crate::formula::FormulaDiagnostic>,
);

fn candidate_problem(code: &str, message: String) -> Option<crate::formula::FormulaDiagnostic> {
    Some(crate::formula::FormulaDiagnostic {
        code: code.into(),
        message,
        severity: FormulaSeverity::Warning,
    })
}

struct DerivationContext<'a> {
    registry: &'a crate::derivations::DerivationRegistry,
    request: &'a QueryRequest,
    metrics: &'a QueryMetrics,
    guard: &'a mut EvalGuard,
    exclude_shape_diagnostics: bool,
    known_properties: Option<&'a BTreeSet<String>>,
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
    /// Held only in memory (a shared-cache URI in `path`), for a read-only vault (D66).
    memory: bool,
}

fn remove_db(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

fn delete_query_caches_for_file(tx: &Transaction<'_>, file_id: i64) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM cache_block_ancestry
          WHERE block_id IN (SELECT block_id FROM blocks WHERE file_id=?1)",
        [file_id],
    )?;
    tx.execute(
        "DELETE FROM cache_effective_properties
          WHERE target_id IN (SELECT block_id FROM blocks WHERE file_id=?1)",
        [file_id],
    )?;
    Ok(())
}

fn is_unset_property(property: &ExtractedProperty) -> bool {
    if property.origin == PropertyOrigin::Catalog {
        is_catalog_unset_value(&property.value)
    } else {
        property.value.as_str() == Some("!unset")
    }
}

fn resolve_index_effective_properties(
    target: Option<&str>,
    parents: &HashMap<String, Option<String>>,
    properties: &[ExtractedProperty],
    schema: &ResolvedSchema,
) -> Vec<EffectiveProperty> {
    let mut scope_depths = HashMap::<Option<String>, u32>::new();
    let mut scope_limit_exceeded = false;
    if let Some(target) = target {
        let mut current = Some(target.to_string());
        let mut depth = 0;
        let mut seen = HashSet::new();
        while let Some(scope) = current {
            if depth > 256 || !seen.insert(scope.clone()) {
                break;
            }
            scope_limit_exceeded |= depth == 256;
            current = parents.get(&scope).cloned().flatten();
            scope_depths.insert(Some(scope), depth);
            depth += 1;
        }
        scope_depths.insert(None, depth);
    } else {
        scope_depths.insert(None, 0);
    }
    // Only the target's chain takes part: another scope must not choose a key's spelling
    // (Appendix A takes it from the target's candidates).
    let properties = properties
        .iter()
        .filter(|property| scope_depths.contains_key(&property.block_id))
        .cloned()
        .collect::<Vec<_>>();

    let mut remove = HashSet::<usize>::new();
    let mut ignored = BTreeMap::<String, Vec<MetadataDiagnostic>>::new();
    let mut fallback = HashMap::<String, (ExtractedProperty, u32, bool)>::new();
    let mut nearest_contributor_depth = HashMap::<String, u32>::new();
    let mut unset_keys = HashSet::<String>::new();
    for (key, field) in &schema.fields {
        if !matches!(field.merge.as_str(), "union" | "intersect" | "min" | "max") {
            continue;
        }
        let normalized = key.to_lowercase();
        let mut scopes = HashMap::<Option<String>, Vec<usize>>::new();
        for (index, property) in properties.iter().enumerate() {
            if property.key.eq_ignore_ascii_case(key) {
                scopes
                    .entry(property.block_id.clone())
                    .or_default()
                    .push(index);
            }
        }
        let unset_depth = scopes
            .iter()
            .filter_map(|(scope, indices)| {
                if indices.len() != 1 {
                    return None;
                }
                let property = &properties[indices[0]];
                (is_unset_property(property)
                    && !property.conflicted
                    && (property.origin == PropertyOrigin::Catalog) == (field.storage == "app"))
                    .then(|| scope_depths.get(scope).copied())
                    .flatten()
            })
            .min();
        if unset_depth.is_some() {
            unset_keys.insert(normalized.clone());
        }
        for (scope, indices) in scopes {
            let depth = scope_depths.get(&scope).copied().unwrap_or(0);
            if unset_depth.is_some_and(|unset_depth| depth >= unset_depth) {
                continue;
            }
            let values = indices
                .iter()
                .map(|index| &properties[*index])
                .collect::<Vec<_>>();
            let misplaced = values.iter().find(|property| {
                (property.origin == PropertyOrigin::Catalog) != (field.storage == "app")
            });
            if let Some(property) = misplaced {
                let name = scope.as_deref().unwrap_or("file root");
                ignored
                    .entry(normalized.clone())
                    .or_default()
                    .push(MetadataDiagnostic {
                        code: "storage_conflict".into(),
                        message: format!(
                            "The '{}' merge ignored scope '{name}' for key '{key}' because its stored value conflicts with the declared storage.",
                            field.merge
                        ),
                        block_id: scope.clone(),
                        span: property.value_span.clone(),
                        source: None,
                        severity: None,
                    });
                let replace =
                    fallback
                        .get(&normalized)
                        .is_none_or(|(_, current_depth, current_conflict)| {
                            !current_conflict || depth < *current_depth
                        });
                if replace {
                    let source = values
                        .iter()
                        .find(|property| property.origin == PropertyOrigin::Catalog)
                        .copied()
                        .unwrap_or(*property);
                    fallback.insert(normalized.clone(), (source.clone(), depth, true));
                }
                remove.extend(indices);
                continue;
            }
            if values.len() != 1 || values[0].conflicted {
                let source = values
                    .iter()
                    .find(|property| property.origin == PropertyOrigin::Catalog)
                    .copied()
                    .unwrap_or(values[0]);
                let replace =
                    fallback
                        .get(&normalized)
                        .is_none_or(|(_, current_depth, current_conflict)| {
                            !current_conflict || depth < *current_depth
                        });
                if replace {
                    fallback.insert(normalized.clone(), (source.clone(), depth, true));
                }
                continue;
            }
            if is_unset_property(values[0]) {
                continue;
            }
            let property = values[0];
            if merge_value_fits(&field.merge, field.value_type, property) {
                nearest_contributor_depth
                    .entry(normalized.clone())
                    .and_modify(|nearest| *nearest = (*nearest).min(depth))
                    .or_insert(depth);
                continue;
            }

            let name = scope.as_deref().unwrap_or("file root");
            ignored
                .entry(normalized.clone())
                .or_default()
                .push(MetadataDiagnostic {
                    code: "merge_value_type".into(),
                    message: format!(
                        "The '{}' merge ignored scope '{name}' for key '{key}' because its stored value type does not fit the mode.",
                        field.merge
                    ),
                    block_id: scope.clone(),
                    span: property.value_span.clone(),
                    source: None,
                    severity: Some(DiagnosticSeverity::Info),
                });
            let replace =
                fallback
                    .get(&normalized)
                    .is_none_or(|(_, current_depth, current_conflict)| {
                        !*current_conflict && depth < *current_depth
                    });
            if replace {
                fallback.insert(normalized.clone(), (property.clone(), depth, false));
            }
            remove.extend(indices);
        }
    }

    let mut filtered = properties
        .iter()
        .enumerate()
        .filter(|(index, _)| !remove.contains(index))
        .map(|(_, property)| property.clone())
        .collect::<Vec<_>>();
    for property in &mut filtered {
        if is_unset_property(property) {
            property.value = Value::String("!unset".into());
        } else if property.origin == PropertyOrigin::Catalog
            && property.value.as_str() == Some("!unset")
        {
            property.value = Value::Null;
        }
    }
    let list_merge_keys = schema
        .fields
        .iter()
        .filter(|(_, field)| matches!(field.merge.as_str(), "union" | "intersect"))
        .map(|(key, _)| key.to_lowercase())
        .collect::<HashSet<_>>();
    for property in &mut filtered {
        if !list_merge_keys.contains(&property.key.to_lowercase()) {
            continue;
        }
        let Some(items) = property.value.as_array_mut() else {
            continue;
        };
        let mut unique = Vec::with_capacity(items.len());
        for item in std::mem::take(items) {
            if !unique.contains(&item) {
                unique.push(item);
            }
        }
        *items = unique;
    }
    let temporal_keys = schema
        .fields
        .iter()
        .filter(|(key, field)| {
            matches!(field.merge.as_str(), "min" | "max")
                && (matches!(
                    field.value_type,
                    Some(PropertyType::Date) | Some(PropertyType::Datetime)
                ) || properties.iter().any(|property| {
                    property.key.eq_ignore_ascii_case(key)
                        && matches!(
                            property.value_type,
                            PropertyType::Date | PropertyType::Datetime
                        )
                }))
        })
        .map(|(key, _)| key.to_lowercase())
        .collect::<HashSet<_>>();
    let temporal_value_type = |key: &str, value_type| {
        schema
            .fields
            .iter()
            .find(|(field_key, _)| field_key.eq_ignore_ascii_case(key))
            .and_then(|(_, field)| {
                matches!(
                    field.value_type,
                    Some(PropertyType::Date) | Some(PropertyType::Datetime)
                )
                .then_some(field.value_type)
                .flatten()
            })
            .unwrap_or(value_type)
    };
    for property in &mut filtered {
        if temporal_keys.contains(&property.key.to_lowercase()) {
            let value_type = temporal_value_type(&property.key, property.value_type);
            if let Some(value) = indexed_value_number(value_type, &property.value) {
                property.value = Value::from(value);
            }
        }
    }
    let mut resolved = resolve_effective_properties(target, parents, &filtered, schema);
    for property in &mut resolved {
        if property.conflicted
            || property.origin != PropertyOrigin::Catalog
            || property.value != Some(Value::Null)
            || !schema.fields.iter().any(|(key, field)| {
                key.eq_ignore_ascii_case(&property.key) && field.merge == "override"
            })
        {
            continue;
        }
        if properties.iter().any(|source| {
            source.origin == PropertyOrigin::Catalog
                && source.block_id == property.source_block_id
                && source.key.eq_ignore_ascii_case(&property.key)
                && source.value.as_str() == Some("!unset")
        }) {
            property.value = Some(Value::String("!unset".into()));
        }
    }
    for property in &mut resolved {
        if let Some(depth) = nearest_contributor_depth.get(&property.key.to_lowercase()) {
            property.inheritance_depth = *depth;
        }
        if !temporal_keys.contains(&property.key.to_lowercase()) || property.value.is_none() {
            continue;
        }
        if let Some(source) = properties.iter().find(|candidate| {
            candidate.key.eq_ignore_ascii_case(&property.key)
                && candidate.block_id == property.source_block_id
                && candidate.origin == property.origin
                && indexed_value_number(
                    temporal_value_type(&candidate.key, candidate.value_type),
                    &candidate.value,
                )
                .is_some()
        }) {
            property.value = Some(source.value.clone());
        }
    }
    for (key, mut diagnostics) in ignored {
        diagnostics.sort_by(|left, right| {
            scope_depths
                .get(&left.block_id)
                .cmp(&scope_depths.get(&right.block_id))
                .then_with(|| left.code.cmp(&right.code))
                .then_with(|| left.message.cmp(&right.message))
        });
        let Some((template, depth, conflict)) = fallback.remove(&key) else {
            continue;
        };
        if let Some(property) = resolved
            .iter_mut()
            .find(|property| property.key.eq_ignore_ascii_case(&key))
        {
            if !nearest_contributor_depth.contains_key(&key) && !unset_keys.contains(&key) {
                property.value = None;
                property.conflicted = conflict;
                property.source_block_id = template.block_id.clone();
                property.origin = template.origin;
                property.inheritance_depth = depth;
                property.axis = (depth > 0).then(|| "structural".into());
                property.source = None;
            }
            property.diagnostics.extend(diagnostics);
        } else {
            let value_type = schema
                .fields
                .iter()
                .find(|(field_key, _)| field_key.eq_ignore_ascii_case(&key))
                .and_then(|(_, field)| field.value_type)
                .unwrap_or(template.value_type);
            resolved.push(EffectiveProperty {
                key: template.key,
                value_type,
                value: None,
                source: None,
                source_block_id: template.block_id,
                origin: template.origin,
                axis: (depth > 0).then(|| "structural".into()),
                inheritance_depth: depth,
                conflicted: conflict,
                diagnostics,
            });
        }
    }
    if scope_limit_exceeded {
        for property in &mut resolved {
            property.value = None;
            property.diagnostics.push(MetadataDiagnostic {
                code: "scope_depth_limit".into(),
                message: format!(
                    "Structural inheritance for key '{}' from scope '{}' exceeded the 256-depth limit; no effective value is available.",
                    property.key,
                    target.unwrap_or("file root")
                ),
                block_id: target.map(str::to_owned),
                span: None,
                source: None,
                severity: Some(DiagnosticSeverity::Info),
            });
        }
    }
    resolved
}

fn merge_value_fits(
    strategy: &str,
    declared_type: Option<PropertyType>,
    property: &ExtractedProperty,
) -> bool {
    match strategy {
        "union" | "intersect" => {
            property.value_type == PropertyType::List && property.value.is_array()
        }
        "min" | "max" => match declared_type.unwrap_or(property.value_type) {
            PropertyType::Number => property.value.as_f64().is_some(),
            PropertyType::Date => property.value.as_str().is_some_and(|value| {
                value.len() == 10 && chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok()
            }),
            PropertyType::Datetime => property
                .value
                .as_str()
                .is_some_and(|value| chrono::DateTime::parse_from_rfc3339(value).is_ok()),
            _ => false,
        },
        _ => true,
    }
}

fn indexed_value_number(value_type: PropertyType, value: &Value) -> Option<f64> {
    match value_type {
        PropertyType::Number => value.as_f64(),
        PropertyType::Date => value
            .as_str()
            .and_then(|value| chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").ok())
            .and_then(|date| date.and_hms_opt(0, 0, 0))
            .map(|date| date.and_utc().timestamp_millis() as f64),
        PropertyType::Datetime => value
            .as_str()
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
            .map(|date| date.timestamp_millis() as f64),
        _ => value.as_f64(),
    }
}

fn refresh_note_query_caches(
    tx: &Transaction<'_>,
    file_id: i64,
    analysis: &Analysis,
    block_ids: &[String],
) -> rusqlite::Result<()> {
    let mut insert_ancestry = tx.prepare_cached(
        "INSERT INTO cache_block_ancestry(block_id,ancestor_id,depth) VALUES(?1,?2,?3)",
    )?;
    for (ordinal, target_id) in block_ids.iter().enumerate() {
        let mut current = Some((ordinal, 0u32));
        while let Some((ancestor_ordinal, depth)) = current {
            if depth > 256 {
                break;
            }
            let Some(ancestor_id) = block_ids.get(ancestor_ordinal) else {
                break;
            };
            insert_ancestry.execute(params![target_id, ancestor_id, depth])?;
            current = analysis
                .blocks
                .get(ancestor_ordinal)
                .and_then(|block| block.parent_ordinal)
                .map(|parent| (parent as usize, depth + 1));
        }
    }
    drop(insert_ancestry);

    let has_properties: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM properties WHERE file_id=?1)",
        [file_id],
        |row| row.get(0),
    )?;
    if !has_properties {
        return Ok(());
    }

    let reader = IndexReader::borrowed(tx);
    let IndexedPropertyData {
        parents,
        properties,
        schema,
        property_json,
    } = reader
        .indexed_property_data(file_id)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    let merge_modes = schema
        .fields
        .iter()
        .map(|(key, field)| (key.to_lowercase(), field.merge.as_str()))
        .collect::<HashMap<_, _>>();
    let mut insert_effective = tx.prepare_cached(
        "INSERT INTO cache_effective_properties(
           target_id,key,value_type,value_text,value_num,value_json,source_block_id,
           origin,inheritance_depth,has_conflict,limit_exceeded
         ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
    )?;
    let mut by_scope = HashMap::<Option<&str>, Vec<usize>>::new();
    for (index, property) in properties.iter().enumerate() {
        let scope = property.block_id.as_deref();
        by_scope.entry(scope).or_default().push(index);
    }
    for target_id in block_ids {
        // Only the chain's properties, so a block's cost does not grow with the whole note.
        let mut chain = by_scope.get(&None).cloned().unwrap_or_default();
        let mut scope = Some(target_id.as_str());
        for _ in 0..=256 {
            let Some(id) = scope else { break };
            chain.extend(by_scope.get(&Some(id)).into_iter().flatten());
            scope = parents.get(id).and_then(Option::as_deref);
        }
        if chain.is_empty() {
            continue;
        }
        // Property order decides a key's spelling.
        chain.sort_unstable();
        chain.dedup();
        let local = chain
            .iter()
            .map(|&index| properties[index].clone())
            .collect::<Vec<_>>();
        let resolved =
            resolve_index_effective_properties(Some(target_id), &parents, &local, &schema);
        for property in resolved {
            if matches!(
                property.origin,
                PropertyOrigin::Default | PropertyOrigin::Virtual
            ) {
                continue;
            }
            let value_type = match property.value_type {
                PropertyType::Text => "text",
                PropertyType::Number => "number",
                PropertyType::Boolean => "boolean",
                PropertyType::Date => "date",
                PropertyType::Datetime => "datetime",
                PropertyType::Link => "link",
                PropertyType::Enum => "enum",
                PropertyType::List => "list",
            };
            let origin = match property.origin {
                PropertyOrigin::Frontmatter => "frontmatter",
                PropertyOrigin::Line => "line",
                PropertyOrigin::Span => "span",
                PropertyOrigin::Catalog => "catalog",
                PropertyOrigin::Virtual | PropertyOrigin::Default => unreachable!(),
            };
            let value_text = property.value.as_ref().and_then(|value| match value {
                Value::String(value) => Some(value.clone()),
                Value::Bool(value) => Some(value.to_string()),
                _ => None,
            });
            let merge_mode = merge_modes
                .get(&property.key.to_lowercase())
                .copied()
                .unwrap_or("override");
            let value_num = property
                .value
                .as_ref()
                .and_then(|value| match property.value_type {
                    PropertyType::Number => value.as_f64(),
                    PropertyType::Date | PropertyType::Datetime
                        if matches!(merge_mode, "min" | "max") =>
                    {
                        indexed_value_number(property.value_type, value)
                    }
                    _ => None,
                });
            let value_json = if matches!(merge_mode, "union" | "intersect") {
                property.value.as_ref().map(Value::to_string)
            } else if property.value.is_some() {
                property_json
                    .get(&(
                        property.source_block_id.clone(),
                        property.key.to_lowercase(),
                        origin.to_string(),
                    ))
                    .cloned()
                    .flatten()
            } else {
                None
            };
            let limit_exceeded = property
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "scope_depth_limit");
            insert_effective.execute(params![
                target_id,
                property.key,
                value_type,
                value_text,
                value_num,
                value_json,
                property.source_block_id,
                origin,
                property.inheritance_depth,
                property.conflicted,
                limit_exceeded
            ])?;
        }
    }
    Ok(())
}

pub(crate) fn local_today() -> String {
    chrono::Local::now().date_naive().to_string()
}

fn relation_property_value(
    value_type: &str,
    text: Option<String>,
    json: Option<String>,
) -> Option<Value> {
    match PropertyType::parse(value_type)? {
        PropertyType::List | PropertyType::Link | PropertyType::Enum => json
            .as_deref()
            .and_then(|value| serde_json::from_str(value).ok())
            .or_else(|| text.map(Value::String)),
        PropertyType::Number => text
            .as_deref()
            .and_then(|value| value.parse::<f64>().ok())
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number),
        PropertyType::Boolean => text
            .as_deref()
            .and_then(|value| value.parse::<bool>().ok())
            .map(Value::Bool),
        PropertyType::Text if text.is_none() => json
            .as_deref()
            .and_then(|value| serde_json::from_str(value).ok()),
        _ => text.map(Value::String),
    }
}

fn effective_property_values_for_block(
    conn: &Connection,
    block_id: &str,
) -> rusqlite::Result<BTreeMap<String, FormulaValue>> {
    let mut values = BTreeMap::new();
    let mut stmt = conn.prepare_cached(
        "SELECT key,value_type,value_text,value_num,value_json,has_conflict
           FROM effective_properties WHERE target_id=?1",
    )?;
    let rows = stmt.query_map([block_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, Option<f64>>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, bool>(5)?,
        ))
    })?;
    for row in rows {
        let (key, value_type, text, number, json, conflicted) = row?;
        if !conflicted {
            let value = match PropertyType::parse(&value_type) {
                Some(PropertyType::Number) => number.map(Value::from),
                _ => relation_property_value(&value_type, text, json),
            }
            .unwrap_or(Value::Null);
            values.insert(key, FormulaValue::from_json(&value));
        }
    }
    Ok(values)
}

fn relation_neighborhood(
    tx: &Transaction<'_>,
    predicate: &str,
    seeds: &HashSet<String>,
    max_depth: usize,
) -> Result<HashSet<String>> {
    let mut depths = HashMap::<String, usize>::new();
    let mut queue = VecDeque::new();
    for seed in seeds {
        depths.insert(seed.clone(), 0);
        queue.push_back(seed.clone());
    }
    let mut stmt = tx.prepare_cached(
        "SELECT target_path FROM relation_edges
           WHERE predicate=?1 AND source_path=?2 AND target_path IS NOT NULL
         UNION
         SELECT source_path FROM relation_edges
           WHERE predicate=?1 AND target_path=?2",
    )?;
    while let Some(path) = queue.pop_front() {
        let depth = depths[&path];
        if depth >= max_depth {
            continue;
        }
        let neighbors = stmt
            .query_map(params![predicate, path], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for neighbor in neighbors {
            if depths.get(&neighbor).is_some_and(|seen| *seen <= depth + 1) {
                continue;
            }
            depths.insert(neighbor.clone(), depth + 1);
            queue.push_back(neighbor);
        }
    }
    Ok(depths.into_keys().collect())
}

fn relation_affected_nodes(
    tx: &Transaction<'_>,
    seeds: &HashSet<String>,
) -> Result<HashSet<String>> {
    let predicates = {
        let mut stmt = tx.prepare_cached("SELECT name,max_depth FROM predicate_rules")?;
        stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as usize))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut affected = seeds.clone();
    for (predicate, max_depth) in predicates {
        affected.extend(relation_neighborhood(tx, &predicate, seeds, max_depth)?);
    }
    Ok(affected)
}

fn relation_closure_from_source(
    tx: &Transaction<'_>,
    predicate: &str,
    source: &str,
    max_depth: usize,
) -> Result<Vec<(String, usize)>> {
    let mut depths = HashMap::<String, usize>::new();
    let mut queue = VecDeque::new();
    queue.push_back(source.to_string());
    let mut stmt = tx.prepare_cached(
        "SELECT target_path FROM relation_edges
           WHERE predicate=?1 AND source_path=?2 AND target_path IS NOT NULL",
    )?;
    while let Some(path) = queue.pop_front() {
        let depth = depths.get(&path).copied().unwrap_or(0);
        if depth >= max_depth {
            continue;
        }
        let targets = stmt
            .query_map(params![predicate, path], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for target in targets {
            let next_depth = depth + 1;
            if depths.get(&target).is_some_and(|seen| *seen <= next_depth) {
                continue;
            }
            depths.insert(target.clone(), next_depth);
            queue.push_back(target);
        }
    }
    Ok(depths
        .into_iter()
        .filter(|(target, _)| target != source)
        .collect())
}

fn refresh_relation_caches(
    tx: &Transaction<'_>,
    vault: &Vault,
    declared: &crate::predicates::PredicateRegistry,
    dirty_paths: Option<&HashSet<String>>,
) -> Result<()> {
    let full_rebuild = dirty_paths.is_none();
    if !full_rebuild && dirty_paths.is_some_and(HashSet::is_empty) {
        return Ok(());
    }
    if declared.definitions.is_empty() {
        let has_schema_relations: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM field_rules
                            WHERE mirror IS NOT NULL OR relation=1)",
            [],
            |row| row.get(0),
        )?;
        if !has_schema_relations {
            if full_rebuild {
                tx.execute_batch(
                    "DELETE FROM cache_relation_edges;
                     DELETE FROM cache_relation_closure;
                     DELETE FROM cache_promoted_edges;
                     DELETE FROM relation_edge_sources;
                     DELETE FROM predicate_rules;",
                )?;
            }
            return Ok(());
        }
    }
    let note_count: i64 = tx.query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))?;
    let all_notes_dirty =
        dirty_paths.is_some_and(|paths| !paths.is_empty() && paths.len() as i64 >= note_count);
    let old_affected = if let Some(paths) = dirty_paths {
        if all_notes_dirty {
            paths.clone()
        } else {
            relation_affected_nodes(tx, paths)?
        }
    } else {
        HashSet::new()
    };
    if full_rebuild {
        tx.execute_batch(
            "DELETE FROM cache_relation_edges;
             DELETE FROM cache_relation_closure;
             DELETE FROM cache_promoted_edges;
             DELETE FROM relation_edge_sources;
             DELETE FROM predicate_rules;",
        )?;
    } else {
        tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS relation_dirty_paths(
               path TEXT PRIMARY KEY
             ) WITHOUT ROWID;
             DELETE FROM relation_dirty_paths;",
        )?;
        let mut insert =
            tx.prepare_cached("INSERT OR IGNORE INTO relation_dirty_paths(path) VALUES(?1)")?;
        for path in dirty_paths.expect("incremental refresh has dirty paths") {
            insert.execute([path])?;
        }
        tx.execute(
            "DELETE FROM relation_edge_sources
              WHERE source_path IN (SELECT path FROM relation_dirty_paths)",
            [],
        )?;
    }
    let mut predicates = declared.clone();
    let mirrors = {
        let mut stmt = tx.prepare_cached(
            "SELECT key,mirror FROM field_rules WHERE mirror IS NOT NULL ORDER BY key",
        )?;
        stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (field, inverse) in mirrors {
        predicates.add_schema_mirror(&field, &inverse);
    }
    if full_rebuild {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO predicate_rules(name,inverse,symmetric,transitive,max_depth)
             VALUES(?1,?2,?3,?4,?5)",
        )?;
        for (name, definition) in &predicates.definitions {
            stmt.execute(params![
                name,
                definition.inverse,
                definition.symmetric,
                definition.transitive,
                definition.max_depth.unwrap_or(1),
            ])?;
        }
    }

    {
        let source_filter = if full_rebuild {
            String::new()
        } else {
            "AND f.path IN (SELECT path FROM relation_dirty_paths)".to_string()
        };
        let query = format!(
            "SELECT f.path,p.key,p.block_id,p.value_type,p.value_text,p.value_json,
                    p.span_start,p.span_end
             FROM properties p JOIN files f ON f.id=p.file_id
             WHERE p.conflict=0 AND p.value_type IN ('link','list') {source_filter}
             ORDER BY f.path,p.key,p.block_id,p.property_id"
        );
        let mut stmt = tx.prepare_cached(&query)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<u32>>(6)?,
                    row.get::<_, Option<u32>>(7)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        let mut insert = tx.prepare_cached(
            "INSERT INTO relation_edge_sources(
               predicate,origin_key,source_path,target_path,target_text,origin,block_id,span_start,span_end)
             VALUES(?1,?1,?2,?3,?4,'authored',?5,?6,?7)",
        )?;
        for (source, predicate, block_id, value_type, text, json, span_start, span_end) in rows {
            let Some(value) = relation_property_value(&value_type, text, json) else {
                continue;
            };
            for target_text in relation_link_targets(&value) {
                let target_path = vault
                    .resolve_link(&link_name(&target_text, LinkKind::Wikilink))
                    .filter(|entry| entry.kind == EntryKind::Note)
                    .map(|entry| entry.path.clone());
                insert.execute(params![
                    predicate,
                    source,
                    target_path,
                    target_text,
                    block_id,
                    span_start,
                    span_end,
                ])?;
            }
        }
    }

    if predicates
        .definitions
        .values()
        .any(|definition| !definition.promote.is_empty())
    {
        let declarations = predicates
            .definitions
            .iter()
            .filter(|(_, definition)| !definition.promote.is_empty())
            .collect::<Vec<_>>();
        let today = local_today();
        let mut insert = tx.prepare_cached(
            "INSERT INTO relation_edge_sources(
               predicate,origin_key,source_path,target_path,target_text,origin,block_id,span_start,span_end)
             VALUES(?1,?1,?2,?3,?4,'promoted',?5,?6,?7)",
        )?;
        let source_filter = if full_rebuild {
            String::new()
        } else {
            "AND f.path IN (SELECT path FROM relation_dirty_paths)".to_string()
        };
        let query = format!(
            "SELECT f.path,f.id,l.target,l.block_id,l.span_start,l.span_end,
                        (SELECT h.heading_path FROM block_ancestry a
                           JOIN blocks h ON h.block_id=a.ancestor_id
                          WHERE a.block_id=l.block_id AND h.kind='heading'
                            AND h.heading_path IS NOT NULL
                          ORDER BY a.depth LIMIT 1)
                   FROM links l JOIN files f ON f.id=l.file_id
                  WHERE l.wiki=1 AND l.kind='wikilink' AND l.block_id IS NOT NULL
                    AND l.span_start IS NOT NULL AND l.span_end IS NOT NULL {source_filter}
                  ORDER BY f.path,l.ordinal"
        );
        let link_rows = {
            let mut stmt = tx.prepare_cached(&query)?;
            stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, u32>(4)?,
                    row.get::<_, u32>(5)?,
                    row.get::<_, Option<String>>(6)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (source_path, file_id, target_text, block_id, start, end, heading_path) in link_rows {
            let mut properties = effective_property_values_for_block(tx, &block_id)?;
            {
                let mut stmt = tx.prepare_cached(
                    "SELECT key,default_json FROM field_rules
                     WHERE file_id=?1 AND default_json IS NOT NULL",
                )?;
                let defaults = stmt
                    .query_map([file_id], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for (key, value) in defaults {
                    if !properties.contains_key(&key)
                        && let Ok(value) = serde_json::from_str::<Value>(&value)
                    {
                        properties.insert(key, FormulaValue::from_json(&value));
                    }
                }
            }
            let enclosing_headings = heading_path
                .as_deref()
                .into_iter()
                .flat_map(|path| path.split('#'))
                .collect::<Vec<_>>();
            for (predicate, definition) in &declarations {
                let matches_scope = definition.promote.iter().any(|selector| match selector {
                    crate::predicates::PromotionSelector::Where { expression } => {
                        let mut engine = FormulaEngine::default();
                        engine.insert("promotion_scope", expression).is_ok()
                            && engine
                                .evaluate(
                                    "promotion_scope",
                                    &FormulaData {
                                        entity_id: block_id.clone(),
                                        properties: properties.clone(),
                                        today: today.clone(),
                                        ..FormulaData::default()
                                    },
                                )
                                .is_ok_and(|result| result.value == FormulaValue::Bool(true))
                    }
                    crate::predicates::PromotionSelector::Heading { heading } => enclosing_headings
                        .iter()
                        .any(|candidate| candidate.eq_ignore_ascii_case(heading.as_str())),
                });
                if !matches_scope {
                    continue;
                }
                let target_path = vault
                    .resolve_link(&link_name(&target_text, LinkKind::Wikilink))
                    .filter(|target| target.kind == EntryKind::Note)
                    .map(|target| target.path.clone());
                insert.execute(params![
                    predicate,
                    source_path,
                    target_path,
                    target_text,
                    block_id,
                    start,
                    end,
                ])?;
            }
        }
    }

    if full_rebuild {
        tx.execute_batch(
        "INSERT INTO cache_relation_edges(
           predicate,origin_key,source_path,target_path,target_text,origin,block_id,span_start,span_end)
           SELECT predicate,origin_key,source_path,target_path,target_text,origin,block_id,span_start,span_end
             FROM relation_edges;
         INSERT INTO cache_promoted_edges(
           predicate,origin_key,source_path,target_path,target_text,origin,block_id,span_start,span_end)
           SELECT predicate,origin_key,source_path,target_path,target_text,origin,block_id,span_start,span_end
             FROM promoted_edges;
         INSERT INTO cache_relation_closure(predicate,source_path,target_path,depth)
           SELECT predicate,source_path,target_path,depth FROM relation_closure;",
        )?;
    } else {
        let mut affected = old_affected;
        let paths = dirty_paths.expect("incremental refresh has dirty paths");
        if !all_notes_dirty {
            affected.extend(relation_affected_nodes(tx, paths)?);
        }
        tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS relation_affected_paths(
               path TEXT PRIMARY KEY
             ) WITHOUT ROWID;
             DELETE FROM relation_affected_paths;",
        )?;
        let mut insert =
            tx.prepare_cached("INSERT OR IGNORE INTO relation_affected_paths(path) VALUES(?1)")?;
        for path in &affected {
            insert.execute([path])?;
        }
        tx.execute(
            "DELETE FROM cache_relation_edges
              WHERE source_path IN (SELECT path FROM relation_affected_paths)",
            [],
        )?;
        tx.execute(
            "INSERT INTO cache_relation_edges(
               predicate,origin_key,source_path,target_path,target_text,origin,block_id,span_start,span_end)
             SELECT predicate,origin_key,source_path,target_path,target_text,origin,block_id,span_start,span_end
               FROM relation_edges
              WHERE source_path IN (SELECT path FROM relation_affected_paths)",
            [],
        )?;
        tx.execute(
            "DELETE FROM cache_promoted_edges
              WHERE source_path IN (SELECT path FROM relation_dirty_paths)",
            [],
        )?;
        tx.execute(
            "INSERT INTO cache_promoted_edges(
               predicate,origin_key,source_path,target_path,target_text,origin,block_id,span_start,span_end)
             SELECT predicate,origin_key,source_path,target_path,target_text,origin,block_id,span_start,span_end
               FROM promoted_edges
              WHERE source_path IN (SELECT path FROM relation_dirty_paths)",
            [],
        )?;
        tx.execute(
            "DELETE FROM cache_relation_closure
              WHERE source_path IN (SELECT path FROM relation_affected_paths)",
            [],
        )?;
        let predicates = {
            let mut stmt = tx.prepare_cached(
                "SELECT edges.predicate,COALESCE(r.max_depth,1)
                   FROM (SELECT DISTINCT predicate FROM relation_edges) edges
                   LEFT JOIN predicate_rules r ON r.name=edges.predicate
                  ORDER BY edges.predicate",
            )?;
            stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as usize))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let affected_note_count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM files f
              WHERE f.path IN (SELECT path FROM relation_affected_paths)",
            [],
            |row| row.get(0),
        )?;
        if affected_note_count == note_count {
            // A bulk change can make every source eligible for refresh. The Appendix A
            // closure view evaluates that case set-wise and avoids one recursive query
            // per source while preserving the same transaction and oracle definition.
            tx.execute("DELETE FROM cache_relation_closure", [])?;
            tx.execute(
                "INSERT INTO cache_relation_closure(predicate,source_path,target_path,depth)
                 SELECT predicate,source_path,target_path,depth FROM relation_closure",
                [],
            )?;
        } else {
            let mut insert = tx.prepare_cached(
                "INSERT INTO cache_relation_closure(predicate,source_path,target_path,depth)
                 VALUES(?1,?2,?3,?4)",
            )?;
            for (predicate, max_depth) in predicates {
                for source in &affected {
                    for (target, depth) in
                        relation_closure_from_source(tx, &predicate, source, max_depth)?
                    {
                        insert.execute(params![predicate, source, target, depth as i64])?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn refresh_link_diagnostics(tx: &Transaction<'_>, vault: &Vault) -> Result<()> {
    tx.execute(
        "DELETE FROM metadata_diagnostics WHERE code IN ('ambiguous_link','alias_collision','unresolved_alias')",
        [],
    )?;

    let mut file_values = HashMap::<(i64, String), Value>::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT file_id,key,value_type,value_text,value_num,value_json
               FROM properties WHERE block_id IS NULL AND conflict=0",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<f64>>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        })?;
        for row in rows {
            let (file_id, key, value_type, text, number, json) = row?;
            let value = if value_type == "number" {
                number
                    .and_then(serde_json::Number::from_f64)
                    .map(Value::Number)
            } else {
                relation_property_value(&value_type, text, json)
            };
            if let Some(value) = value {
                file_values.insert((file_id, key.to_lowercase()), value);
            }
        }
    }
    {
        let mut stmt = tx.prepare_cached(
            "SELECT file_id,key,default_json FROM field_rules WHERE default_json IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (file_id, key, json) = row?;
            if let Ok(value) = serde_json::from_str(&json) {
                file_values
                    .entry((file_id, key.to_lowercase()))
                    .or_insert(value);
            }
        }
    }

    let mut policies = HashMap::<i64, Vec<String>>::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT file_id,disambiguate_json FROM field_rules
             WHERE value_type='link' AND disambiguate_json!='[]'
             ORDER BY file_id,display_order",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (file_id, json) = row?;
            if let Ok(keys) = serde_json::from_str::<Vec<String>>(&json) {
                let entry = policies.entry(file_id).or_default();
                for key in keys {
                    if !entry
                        .iter()
                        .any(|seen| seen.to_lowercase() == key.to_lowercase())
                    {
                        entry.push(key);
                    }
                }
            }
        }
    }

    let mut aliases = BTreeMap::<String, Vec<(i64, String)>>::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT a.key,f.id,f.path FROM aliases a JOIN files f ON f.id=a.file_id
             ORDER BY a.key,f.path",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (key, file_id, path) = row?;
            let group = aliases.entry(key).or_default();
            if !group.iter().any(|(seen_id, _)| *seen_id == file_id) {
                group.push((file_id, path));
            }
        }
    }

    let mut insert = tx.prepare_cached(
        "INSERT INTO metadata_diagnostics(file_id,code,severity,message,key,span_start,span_end)
         VALUES(?1,?2,'warning',?3,?4,?5,?6)",
    )?;
    for (alias, group) in aliases.iter().filter(|(_, group)| group.len() > 1) {
        for left in 0..group.len() {
            for right in left + 1..group.len() {
                let (left_id, left_path) = &group[left];
                let (right_id, right_path) = &group[right];
                let mut keys = policies.get(left_id).cloned().unwrap_or_default();
                for key in policies.get(right_id).into_iter().flatten() {
                    if !keys
                        .iter()
                        .any(|seen| seen.to_lowercase() == key.to_lowercase())
                    {
                        keys.push(key.clone());
                    }
                }
                let distinguishable = keys.iter().any(|key| {
                    match (
                        file_values.get(&(*left_id, key.to_lowercase())),
                        file_values.get(&(*right_id, key.to_lowercase())),
                    ) {
                        (Some(left), Some(right)) => left != right,
                        _ => false,
                    }
                });
                let collides = !distinguishable;
                if collides {
                    for (file_id, other_path) in [(*left_id, right_path), (*right_id, left_path)] {
                        insert.execute(params![
                            file_id,
                            "alias_collision",
                            format!(
                                "Alias '{alias}' is also declared by {other_path}; compared keys: {}.",
                                if keys.is_empty() { "(none)".into() } else { keys.join(", ") }
                            ),
                            None::<String>,
                            None::<u32>,
                            None::<u32>,
                        ])?;
                    }
                }
            }
        }
    }

    let mut stems = HashMap::<String, Vec<String>>::new();
    for entry in vault.notes() {
        if let Some(stem) = Path::new(&entry.path)
            .file_stem()
            .and_then(|stem| stem.to_str())
        {
            stems
                .entry(stem.to_lowercase())
                .or_default()
                .push(entry.path.clone());
        }
    }
    let mut aliases_by_key = HashMap::<String, Vec<(String, String)>>::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT a.key,a.alias,f.path FROM aliases a JOIN files f ON f.id=a.file_id
             ORDER BY a.key,f.path",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (key, alias, path) = row?;
            let matches = aliases_by_key.entry(key).or_default();
            // One note listing the alias twice (in another case) is still one match.
            if !matches.iter().any(|(seen, _)| *seen == path) {
                matches.push((path, alias));
            }
        }
    }
    let link_rows = {
        let mut stmt = tx.prepare_cached(
            "SELECT f.id,f.path,l.target,l.span_start,l.span_end
               FROM links l JOIN files f ON f.id=l.file_id
              WHERE l.wiki=1 AND l.span_start IS NOT NULL AND l.span_end IS NOT NULL
              ORDER BY f.path,l.ordinal",
        )?;
        stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, u32>(3)?,
                row.get::<_, u32>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (file_id, _source_path, target, span_start, span_end) in link_rows {
        if target.contains('/') {
            continue;
        }
        let name = target.split(['#', '|']).next().unwrap_or("").trim();
        if name.is_empty() {
            continue;
        }
        let exact_path = if Path::new(name).extension().is_some() {
            name.to_string()
        } else {
            format!("{name}.md")
        };
        if vault.lookup(&exact_path).is_ok() {
            continue;
        }
        let stem = Path::new(name)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(name)
            .to_lowercase();
        let candidates = stems.get(&stem).cloned().unwrap_or_default();
        if candidates.len() > 1 {
            insert.execute(params![
                file_id,
                "ambiguous_link",
                format!(
                    "Bare link '{name}' matches multiple notes: {}.",
                    candidates.join(", ")
                ),
                None::<String>,
                span_start,
                span_end,
            ])?;
        } else if candidates.is_empty()
            && let Some(matches) = aliases_by_key.get(&name.to_lowercase())
            && matches.len() == 1
        {
            let (path, alias) = &matches[0];
            let target = path.strip_suffix(".md").unwrap_or(path);
            insert.execute(params![
                file_id,
                "unresolved_alias",
                format!(
                    "Bare link '{name}' matches an alias, but aliases are not link targets. Use [[{target}|{alias}]]."
                ),
                None::<String>,
                span_start,
                span_end,
            ])?;
        }
    }
    Ok(())
}

fn refresh_shape_condition_diagnostics(
    tx: &Transaction<'_>,
    vault: &Vault,
    schemas: &SchemaRegistry,
) -> Result<()> {
    let shape_schema_ids = schemas
        .requires_if_schema_ids()
        .into_iter()
        .collect::<HashSet<_>>();
    if shape_schema_ids.is_empty() {
        tx.execute(
            "DELETE FROM metadata_diagnostics WHERE code='shape_requires_if'",
            [],
        )?;
        return Ok(());
    }
    let reader = IndexReader::borrowed(tx);
    let notes = {
        let mut stmt = tx.prepare_cached(
            "SELECT DISTINCT f.id,f.path,m.schema_id FROM schema_matches m
             JOIN files f ON f.id=m.file_id ORDER BY f.path,m.schema_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        let mut matched = BTreeMap::<i64, String>::new();
        for row in rows {
            let (file_id, path, schema_id) = row?;
            if shape_schema_ids.contains(&schema_id) {
                matched.entry(file_id).or_insert(path);
            }
        }
        matched.into_iter().collect::<Vec<_>>()
    };
    if notes.is_empty() {
        return Ok(());
    }
    let metrics = QueryMetrics {
        backlinks: reader.backlink_metrics(vault)?,
        relations: reader.relation_metrics(vault)?,
    };
    let derivations = crate::derivations::DerivationRegistry::load(vault.root());
    let request = QueryRequest {
        scope: QueryScope::Notes,
        filters: Vec::new(),
        formula_ids: Vec::new(),
        cursor: None,
        page_size: 1,
        today: local_today(),
        note: None,
    };
    let mut insert = tx.prepare_cached(
        "INSERT INTO metadata_diagnostics(file_id,code,severity,message,schema_id,key,span_start,span_end)
         VALUES(?1,'shape_requires_if','warning',?2,?3,?4,?5,?6)",
    )?;
    for (file_id, path) in notes {
        tx.execute(
            "DELETE FROM metadata_diagnostics WHERE file_id=?1 AND code='shape_requires_if'",
            [file_id],
        )?;
        let metadata = reader.note_metadata(file_id)?;
        let resolved = schemas.resolve_with_tags(
            &path,
            &metadata.properties,
            &reader.note_body_tags(file_id)?,
        );
        let mut properties = reader.note_properties(file_id)?;
        reader.add_virtual_relation_properties(&path, &metrics.relations, &mut properties);
        reader.add_relation_diagnostics(&path, &metrics.relations, &mut properties);
        let mut guard = EvalGuard::default();
        reader.add_derived_properties(
            vault,
            file_id,
            &path,
            None,
            &mut properties,
            DerivationContext {
                registry: &derivations,
                request: &request,
                metrics: &metrics,
                guard: &mut guard,
                exclude_shape_diagnostics: true,
                known_properties: None,
            },
        )?;
        let mut context = DerivationContext {
            registry: &derivations,
            request: &request,
            metrics: &metrics,
            guard: &mut guard,
            exclude_shape_diagnostics: true,
            known_properties: None,
        };
        let roots = resolved
            .shapes
            .iter()
            .filter_map(|(_, shape)| {
                let (kind, body) = crate::metadata::shape_constraint(shape)?;
                (kind == "requires_if")
                    .then(|| body.get("when").and_then(Value::as_str))
                    .flatten()
            })
            .filter_map(|source| FormulaProgram::compile(source).ok())
            .collect::<Vec<_>>();
        let data = reader.formula_data(
            vault,
            file_id,
            &path,
            None,
            &properties,
            &roots,
            &mut context,
        )?;

        for diagnostic in schemas.validate_requires_if_with_data(&resolved, &metadata, &data) {
            insert.execute(params![
                file_id,
                diagnostic.message,
                diagnostic.schema_id,
                diagnostic.key,
                diagnostic.span.as_ref().map(|span| span.start),
                diagnostic.span.as_ref().map(|span| span.end),
            ])?;
        }
    }
    Ok(())
}

enum OpenFailure {
    Rebuild(String),
    Fatal(rusqlite::Error),
}

impl OpenFailure {
    fn from_sql(error: rusqlite::Error) -> Self {
        if is_corrupt_sqlite_error(&error) {
            Self::Rebuild(error.to_string())
        } else {
            Self::Fatal(error)
        }
    }

    fn into_sql(self) -> rusqlite::Error {
        match self {
            Self::Rebuild(reason) => rusqlite::Error::InvalidParameterName(reason),
            Self::Fatal(error) => error,
        }
    }
}

fn memory_flags() -> OpenFlags {
    OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
}

fn try_open(path: &Path) -> std::result::Result<Connection, OpenFailure> {
    let mut conn = Connection::open(path).map_err(OpenFailure::from_sql)?;
    conn.set_prepared_statement_cache_capacity(STATEMENT_CACHE_CAPACITY);
    let setup = || -> rusqlite::Result<i64> {
        // The index can always be rebuilt, so durability is traded for speed.
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT_BYTES)?;
        conn.pragma_update(None, "cache_size", INDEX_CACHE_PAGES)?;
        conn.pragma_query_value(None, "user_version", |r| r.get(0))
    };
    match setup().map_err(OpenFailure::from_sql)? {
        0 => {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(OpenFailure::from_sql)?;
            let version = tx
                .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .map_err(OpenFailure::from_sql)?;
            if version == 0 {
                tx.execute_batch(SCHEMA).map_err(OpenFailure::from_sql)?;
                tx.pragma_update(None, "user_version", SCHEMA_VERSION)
                    .map_err(OpenFailure::from_sql)?;
            } else if version != SCHEMA_VERSION {
                return Err(OpenFailure::Rebuild(format!(
                    "schema version {version}, expected {SCHEMA_VERSION}"
                )));
            }
            tx.commit().map_err(OpenFailure::from_sql)?;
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
            DiagnosticKind::PossiblyRemote => "possibly_remote",
            DiagnosticKind::InvalidSyncSettings => "invalid_sync_settings",
            DiagnosticKind::InvalidVaultIdentity => "invalid_vault_identity",
            DiagnosticKind::ReadOnlyVault => "read_only_vault",
            DiagnosticKind::InvalidTaskStatuses => "invalid_task_statuses",
            DiagnosticKind::UndeclaredTaskStatus => "undeclared_task_status",
            DiagnosticKind::DeferredInheritanceAxis => "deferred_inheritance_axis",
            DiagnosticKind::RuleCompileError => "rule_compile_error",
            DiagnosticKind::OrphanedNoteProperties => "orphaned_note_properties",
            DiagnosticKind::PropertyMoveInterrupted => "property_move_interrupted",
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
            DiagnosticKind::PossiblyRemote,
            DiagnosticKind::InvalidSyncSettings,
            DiagnosticKind::InvalidVaultIdentity,
            DiagnosticKind::ReadOnlyVault,
            DiagnosticKind::InvalidTaskStatuses,
            DiagnosticKind::UndeclaredTaskStatus,
            DiagnosticKind::DeferredInheritanceAxis,
            DiagnosticKind::RuleCompileError,
            DiagnosticKind::OrphanedNoteProperties,
            DiagnosticKind::PropertyMoveInterrupted,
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

/// Obsidian front matter tags, without any `#`.
pub fn frontmatter_tags(value: Option<&serde_json::Value>) -> Vec<String> {
    frontmatter_strings(value, &["tags"], true)
}

/// Obsidian front matter aliases.
pub fn frontmatter_aliases(value: Option<&serde_json::Value>) -> Vec<String> {
    frontmatter_strings(value, &["aliases"], false)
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
    task_statuses: &'a crate::metadata::TaskStatusMap,
    lossy: bool,
}

fn catalog_property_value(value: Option<Value>) -> Value {
    match value {
        Some(value) if is_catalog_unset_value(&value) => Value::String("!unset".into()),
        Some(value) => value,
        None => Value::Null,
    }
}

fn is_catalog_unset_value(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.len() == 1 && object.get("unset") == Some(&Value::Bool(true)))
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
                "UPDATE files SET path=?2, size=?3, modified=?4, hash=?5, title=?6, lossy=?7,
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
            tx.execute("DELETE FROM schema_matches WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM schema_bindings WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM tags WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM aliases WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM links WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM file_diagnostics WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM fts WHERE rowid=?1", [id])?;
            id
        }
        None => {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO files(path, size, modified, hash, title, lossy, frontmatter_raw, frontmatter_json, title_key)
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
            let value = catalog_property_value(entry.state.value.clone());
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
                let value = catalog_property_value(entry.state.value.clone());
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
        // Both stores conflict only within one scope (D32).
        let mut origins = HashMap::<(Option<String>, String), (bool, bool)>::new();
        let scope_key = |property: &crate::metadata::ExtractedProperty| {
            (property.block_id.clone(), property.key.to_lowercase())
        };
        for property in &metadata.properties {
            let seen = origins.entry(scope_key(property)).or_default();
            if property.origin == PropertyOrigin::Catalog {
                seen.1 = true;
            } else {
                seen.0 = true;
            }
        }
        for property in &mut metadata.properties {
            if origins
                .get(&scope_key(property))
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
        let mut resolved =
            options
                .schemas
                .resolve_with_tags(&entry.path, &metadata.properties, &body_tags);
        let nearest_fields = resolved
            .fields
            .iter()
            .filter_map(|(key, field)| (field.merge == "nearest").then_some(key.clone()))
            .collect::<Vec<_>>();
        for key in nearest_fields {
            let schema_id = resolved.field_sources.get(&key).cloned();
            if let Some(field) = resolved.fields.get_mut(&key) {
                field.merge = "override".into();
            }
            resolved
                .diagnostics
                .push(crate::metadata::SchemaDiagnostic {
                    code: "unknown_merge_mode".into(),
                    message: format!(
                        "Field '{key}' declares unknown merge mode 'nearest'; 'override' is used."
                    ),
                    schema_id,
                    key: Some(key),
                    span: None,
                });
        }
        let mut schema_match_stmt = tx.prepare_cached(
            "INSERT INTO schema_matches(file_id,schema_id,ordinal) VALUES(?1,?2,?3)",
        )?;
        for (ordinal, schema_id) in resolved.matched.iter().enumerate() {
            schema_match_stmt.execute(params![id, schema_id, ordinal as i64])?;
        }
        drop(schema_match_stmt);
        tx.execute(
            "INSERT INTO schema_bindings(file_id,children_predicate) VALUES(?1,?2)",
            params![id, resolved.children_predicate],
        )?;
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
            let merge_field = resolved.fields.get(&p.key).or_else(|| {
                resolved
                    .fields
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(&p.key))
                    .map(|(_, field)| field)
            });
            let merge_type = merge_field
                .and_then(|field| field.value_type)
                .unwrap_or(property_type);
            let value_num = p.value.as_f64().or_else(|| {
                merge_field
                    .filter(|field| matches!(field.merge.as_str(), "min" | "max"))
                    .and_then(|_| indexed_value_number(merge_type, &p.value))
            });
            let catalog_unset = p.origin == PropertyOrigin::Catalog
                && options
                    .app_properties
                    .get(p.block_id.as_deref().unwrap_or(entry.path.as_str()))
                    .is_some_and(|entries| {
                        entries.iter().any(|entry| {
                            entry.key.eq_ignore_ascii_case(&p.key)
                                && entry
                                    .state
                                    .value
                                    .as_ref()
                                    .is_some_and(is_catalog_unset_value)
                        })
                    });
            // Non-text enum values keep their JSON type: text alone would drop numbers.
            let value_json = catalog_unset
                .then(|| r#"{"unset":true}"#.to_string())
                .or_else(|| {
                    (matches!(property_type, PropertyType::List | PropertyType::Link)
                        || (property_type == PropertyType::Enum && !p.value.is_string()))
                    .then(|| p.value.to_string())
                });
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
            "INSERT INTO field_rules(file_id,key,value_type,items_json,object_value,relation_cardinality,merge_mode,storage,schema_id,
              default_json,placement,enum_json,minimum,maximum,auto_link,
              canonicalize_aliases,widget,formula,mirror,disambiguate_json,relation,
              display_order,required,prompt)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24)",
        )?;
        let mut field_keys = resolved.field_order.clone();
        for key in resolved.fields.keys() {
            if !field_keys.contains(key) {
                field_keys.push(key.clone());
            }
        }
        for (display_order, key) in field_keys.iter().enumerate() {
            let Some(field) = resolved.fields.get(key) else {
                continue;
            };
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
                field.items.as_ref().map(Value::to_string),
                field.value_type.is_none(),
                field
                    .relation_cardinality
                    .map(|cardinality| match cardinality {
                        crate::metadata::RelationCardinality::One => "one",
                        crate::metadata::RelationCardinality::Many => "many",
                    }),
                merge,
                storage,
                resolved.field_sources.get(key),
                field.default.as_ref().map(Value::to_string),
                field.placement,
                Value::Array(field.enum_values_for_control()).to_string(),
                field.minimum,
                field.maximum,
                field.auto_link,
                field.canonicalize_aliases,
                field.widget,
                field.formula,
                field.mirror,
                serde_json::to_string(&field.disambiguate_by).unwrap_or_else(|_| "[]".into()),
                field.relation,
                display_order as i64,
                resolved.required.contains(key),
                field.prompt,
            ])?;
        }
        drop(rule_stmt);
        let preliminary_validation = options
            .schemas
            .validate_with_diagnostic_count(&resolved, &metadata, 0);
        let warning_count = |code: &str| !code.ends_with("_info");
        let non_shape_schema_count = preliminary_validation
            .iter()
            .filter(|diagnostic| warning_count(&diagnostic.code))
            .filter(|diagnostic| !diagnostic.code.starts_with("shape_"))
            .count();
        let existing_diagnostic_count = metadata.diagnostics.len()
            + analysis.diagnostics.len()
            + usize::from(options.lossy)
            + resolved
                .diagnostics
                .iter()
                .filter(|diagnostic| warning_count(&diagnostic.code))
                .count()
            + non_shape_schema_count;
        let validation_diagnostics = options.schemas.validate_with_diagnostic_count(
            &resolved,
            &metadata,
            existing_diagnostic_count,
        );
        let schema_diagnostics = resolved
            .diagnostics
            .iter()
            .chain(validation_diagnostics.iter())
            .collect::<Vec<_>>();
        let mut diag_stmt = tx.prepare_cached(
            "INSERT INTO metadata_diagnostics(file_id,code,severity,message,schema_id,key,span_start,span_end)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        )?;
        for diagnostic in schema_diagnostics {
            let severity = if diagnostic.code.ends_with("_info") {
                "info"
            } else {
                "warning"
            };
            diag_stmt.execute(params![
                id,
                diagnostic.code,
                severity,
                diagnostic.message,
                diagnostic.schema_id,
                diagnostic.key,
                diagnostic.span.as_ref().map(|span| span.start),
                diagnostic.span.as_ref().map(|span| span.end),
            ])?;
        }
        for (key, field) in &resolved.fields {
            if let Some(source) = &field.formula {
                match crate::formula::FormulaProgram::compile(source) {
                    Err(error) if crate::formula::unknown_metric_name(&error).is_some() => {}
                    Err(error) => {
                        diag_stmt.execute(params![
                            id,
                            "invalid_formula",
                            "warning",
                            format!("Formula for '{key}' could not compile: {error}"),
                            resolved.field_sources.get(key),
                            key,
                            Option::<u32>::None,
                            Option::<u32>::None,
                        ])?;
                    }
                    Ok(_) => {}
                }
            }
        }
    }
    let mut stmt = tx.prepare_cached(
        "INSERT INTO tasks(block_id,status_char,done,counts) VALUES(?1,?2,?3,?4)",
    )?;
    let mut status_diagnostic = tx.prepare_cached(
        "INSERT INTO file_diagnostics(file_id,kind,severity,message) VALUES(?1,'undeclared_task_status','info',?2)",
    )?;
    for block in &analysis.blocks {
        if let Some(status) = block.task_status {
            let definition = options.task_statuses.classify(status);
            let done = definition.is_some_and(|definition| {
                definition.counts == crate::metadata::TaskStatusCounts::Complete
            });
            let counts = definition.is_none_or(|definition| {
                definition.counts != crate::metadata::TaskStatusCounts::Excluded
            });
            stmt.execute(params![
                options
                    .block_ids
                    .get(block.ordinal as usize)
                    .map(String::as_str)
                    .unwrap_or(""),
                status.to_string(),
                done,
                counts,
            ])?;
            if options.task_statuses.is_undeclared(status) {
                status_diagnostic.execute(params![
                    id,
                    format!(
                        "Task status '{status}' is not declared in .notes-app/tasks.json; it counts as open."
                    )
                ])?;
            }
        }
    }
    let mut stmt = tx.prepare_cached(
        "INSERT INTO links(file_id,ordinal,target,kind,line,wiki,block_id,span_start,span_end)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
    )?;
    for (i, l) in analysis.links.iter().enumerate() {
        let kind = serde_json::to_value(l.kind)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default();
        let block_id = {
            analysis
                .blocks
                .iter()
                .filter(|block| block.byte_start <= l.start && l.end <= block.byte_end)
                .min_by_key(|block| block.byte_end.saturating_sub(block.byte_start))
                .and_then(|block| options.block_ids.get(block.ordinal as usize))
        };
        stmt.execute(params![
            id, i as i64, l.target, kind, l.line, l.wiki, block_id, l.start, l.end,
        ])?;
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
    refresh_note_query_caches(tx, id, analysis, options.block_ids)?;
    Ok(id)
}

fn rebuild_note_query_cache_indexes(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE INDEX cache_block_ancestry_by_ancestor
           ON cache_block_ancestry(ancestor_id,block_id);
         CREATE INDEX cache_effective_properties_by_key
           ON cache_effective_properties(key,target_id);",
    )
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
        // Opening can switch the journal mode or rebuild the schema; serialize that work
        // with syncs so concurrent first CLI opens cannot race SQLite initialization.
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let mut lock_name = path.file_name().unwrap_or_default().to_os_string();
        lock_name.push(".sync.lock");
        let lock_path = parent.join(lock_name);
        let open_lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|source| crate::Error::Io {
                path: lock_path.clone(),
                source,
            })?;
        open_lock.lock().map_err(|source| crate::Error::Io {
            path: lock_path,
            source,
        })?;
        let existed = path.exists();
        match try_open(path) {
            Ok(conn) => Ok((
                Index {
                    conn,
                    path: path.to_path_buf(),
                    memory: false,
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
                        memory: false,
                    },
                    why,
                ))
            }
        }
    }

    /// An index held only in memory, for a vault opened read-only because no local folder
    /// can hold one (D66). It is built on each open and never touches the disk.
    pub fn open_in_memory() -> Result<Index> {
        ensure_supported_sqlite_version()?;
        let uri = format!(
            "file:notes-index-{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4().simple()
        );
        let conn = Connection::open_with_flags(&uri, memory_flags())?;
        conn.set_prepared_statement_cache_capacity(STATEMENT_CACHE_CAPACITY);
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(SCHEMA)?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(Index {
            conn,
            path: PathBuf::from(uri),
            memory: true,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Starts a write transaction that holds SQLite's per-index writer lock until the
    /// returned transaction is dropped. Note-file writes use it to coordinate sessions.
    pub(crate) fn begin_writer_lock(&mut self) -> Result<Transaction<'_>> {
        Ok(self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?)
    }

    /// A read-only connection for queries. Any number may exist beside the one writer.
    pub fn reader(&self) -> Result<IndexReader> {
        if self.memory {
            let conn = Connection::open_with_flags(&self.path, memory_flags())?;
            conn.busy_timeout(BUSY_TIMEOUT)?;
            conn.pragma_update(None, "foreign_keys", "ON")?;
            conn.pragma_update(None, "query_only", "ON")?;
            return Ok(IndexReader {
                conn: OwnedConnection(conn),
            });
        }
        IndexReader::open(&self.path)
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

    pub fn prepare_rebuild_with_catalog<'a>(
        &'a mut self,
        vault: &Vault,
        catalog: &'a Catalog,
    ) -> Result<PendingSync<'a>> {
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

    pub fn prepare_sync_with_catalog<'a>(
        &'a mut self,
        vault: &Vault,
        scope: SyncScope<'_>,
        catalog: &'a Catalog,
    ) -> Result<PendingSync<'a>> {
        self.prepare(vault, scope, false, Some(catalog))
    }

    fn prepare<'a>(
        &'a mut self,
        vault: &Vault,
        scope: SyncScope<'_>,
        clear: bool,
        catalog: Option<&'a Catalog>,
    ) -> Result<PendingSync<'a>> {
        let sync_lock = if self.memory {
            None
        } else {
            let parent = self.path.parent().unwrap_or_else(|| Path::new("."));
            fs::create_dir_all(parent).map_err(|source| Error::Io {
                path: parent.to_path_buf(),
                source,
            })?;
            let mut lock_name = self.path.file_name().unwrap_or_default().to_os_string();
            lock_name.push(".sync.lock");
            let lock_path = parent.join(lock_name);
            let file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&lock_path)
                .map_err(|source| Error::Io {
                    path: lock_path.clone(),
                    source,
                })?;
            file.lock().map_err(|source| Error::Io {
                path: lock_path,
                source,
            })?;
            Some(file)
        };
        if let Some(catalog) = catalog {
            catalog.refresh()?;
            catalog.observe_schema_versions()?;
        }
        let schemas = SchemaRegistry::load(vault.root())?;
        let predicates = crate::predicates::PredicateRegistry::load(vault.root())
            .map_err(|error| Error::Catalog(error.to_string()))?;
        for diagnostic in predicates
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "inheritance_axis_deferred_info")
        {
            vault.record_diagnostic(
                ".notes-app/predicates.json",
                DiagnosticKind::DeferredInheritanceAxis,
                diagnostic.message.clone(),
            );
        }
        let task_statuses = crate::metadata::TaskStatusMap::load(vault.root());
        for message in task_statuses.diagnostics() {
            vault.record_diagnostic(
                ".notes-app/tasks.json",
                DiagnosticKind::InvalidTaskStatuses,
                message.clone(),
            );
        }
        let note_paths_by_id = if let Some(catalog) = catalog {
            let note_paths = vault
                .notes()
                .map(|note| note.path.clone())
                .collect::<Vec<_>>();
            catalog
                .ensure_note_identities(&note_paths)?
                .into_iter()
                .map(|(path, id)| (id, path))
                .collect()
        } else {
            HashMap::new()
        };
        let app_property_entries = if let Some(catalog) = catalog {
            catalog
                .all_app_properties()
                .into_iter()
                .map(|mut entry| {
                    entry.entity = catalog.resolve_identity(&entry.entity)?;
                    if let Some(path) = note_paths_by_id.get(&entry.entity) {
                        entry.entity = path.clone();
                    }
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
        let previous_predicate_hash: Option<String> = if clear {
            None
        } else {
            self.conn
                .query_row(
                    "SELECT value FROM metadata_state WHERE key='predicate_hash'",
                    [],
                    |r| r.get(0),
                )
                .optional()?
        };
        let predicates_changed =
            clear || previous_predicate_hash.as_deref() != Some(predicates.content_hash.as_str());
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
        let previous_task_status_hash: Option<String> = if clear {
            None
        } else {
            self.conn
                .query_row(
                    "SELECT value FROM metadata_state WHERE key='task_status_hash'",
                    [],
                    |r| r.get(0),
                )
                .optional()?
        };
        let task_statuses_changed =
            clear || previous_task_status_hash.as_deref() != Some(task_statuses.content_hash());
        let derived_metadata_changed = clear
            || schemas_changed
            || predicates_changed
            || app_properties_changed
            || identities_changed
            || task_statuses_changed;
        let started = Instant::now();
        let mut report = SyncReport::default();

        let mut known: HashMap<String, Row> = HashMap::new();
        let mut stmt = self
            .conn
            .prepare("SELECT id, path, hash, size, modified FROM files")?;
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
        let vault_note_count = vault.notes().count();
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
        let bulk_rebuild_note_caches = !pending.is_empty() && pending.len() == vault_note_count;
        let relation_dirty_paths = pending
            .iter()
            .map(|(entry, _)| entry.path.clone())
            .chain(gone.iter().map(|(path, _)| path.clone()))
            .collect::<HashSet<_>>();
        let relation_full_rebuild = clear
            || schemas_changed
            || predicates_changed
            || app_properties_changed
            || identities_changed
            || task_statuses_changed
            || !gone.is_empty()
            || pending.iter().any(|(_, row)| row.is_none());

        let mut identity_paths = pending
            .iter()
            .filter_map(|(entry, row)| row.as_ref().map(|_| entry.path.clone()))
            .collect::<HashSet<_>>();
        identity_paths.extend(gone.iter().map(|(path, _)| path.clone()));
        let mut previous_identities = if let Some(catalog) = catalog {
            previous_block_identities(&self.conn, &identity_paths, clear, catalog)?
        } else {
            Vec::new()
        };
        if matches!(scope, SyncScope::Full)
            && let Some(catalog) = catalog
        {
            // A disappeared block no longer has an index row after its first review pass.
            // On open and full reconciliation, recover its last catalog fingerprint so
            // the review can be derived again from the current files.
            let already_seen = previous_identities
                .iter()
                .map(|identity| identity.block_id.clone())
                .collect::<HashSet<_>>();
            let fingerprints = catalog.identity_fingerprints_by_id(&catalog.identity_ids())?;
            for (block_id, fingerprints) in fingerprints {
                if already_seen.contains(&block_id) {
                    continue;
                }
                if let Some(fingerprint) = fingerprints.into_iter().next() {
                    previous_identities.push(PreviousBlockIdentity {
                        block_id,
                        path: fingerprint.path.clone(),
                        anchor: None,
                        fingerprint,
                    });
                }
            }
        }
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM task_statuses", [])?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO task_statuses(character,label,counts) VALUES(?1,?2,?3)",
            )?;
            for definition in task_statuses.definitions() {
                let counts = match definition.counts {
                    crate::metadata::TaskStatusCounts::Open => "open",
                    crate::metadata::TaskStatusCounts::Complete => "complete",
                    crate::metadata::TaskStatusCounts::Excluded => "excluded",
                };
                insert.execute(params![definition.character, definition.label, counts])?;
            }
        }
        if bulk_rebuild_note_caches {
            tx.execute_batch(
                "DROP INDEX IF EXISTS cache_block_ancestry_by_ancestor;
                 DROP INDEX IF EXISTS cache_effective_properties_by_key;",
            )?;
        }
        // A rebuild re-reads every available note, but leaves unavailable or unreadable rows
        // in place. A path is removed only after the metadata walk confirms it is gone.
        // Block identity is globally unique. A move can assign the source's durable ID to
        // a destination note that sorts earlier in `pending`; release all rows being
        // replaced before inserting either side so row order cannot cause a transient
        // UNIQUE violation inside this transaction.
        for (_, row) in &pending {
            if let Some(row) = row {
                delete_query_caches_for_file(&tx, row.id)?;
                tx.execute("DELETE FROM blocks WHERE file_id=?1", [row.id])?;
            }
        }
        for (_, row) in &gone {
            delete_query_caches_for_file(&tx, row.id)?;
            tx.execute("DELETE FROM blocks WHERE file_id=?1", [row.id])?;
        }
        for (row, revision) in unchanged {
            tx.execute(
                "UPDATE files SET size=?2, modified=?3 WHERE id=?1",
                params![
                    row.id,
                    revision.size as i64,
                    revision.mtime_ms.map(|m| m as i64)
                ],
            )?;
            report.unchanged += 1;
        }
        // Every read goes through the bounded content-read queue, which refuses a job
        // when full. Keep the indexer's outstanding reads well under that bound so large
        // machines do not report readable notes as unavailable, and saves still fit.
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(crate::note::INDEX_READ_THREADS_MAX);
        let mut note_identity_hash_updates = Vec::new();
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
                if catalog.is_some() {
                    note_identity_hash_updates
                        .push((entry.path.clone(), file.revision.hash.clone()));
                }
                match row {
                    Some(r) if r.hash == file.revision.hash && !derived_metadata_changed => {
                        tx.execute(
                            "UPDATE files SET size=?2, modified=?3 WHERE id=?1",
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
                                task_statuses: &task_statuses,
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
                                task_statuses: &task_statuses,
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
                                    task_statuses: &task_statuses,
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
                                    task_statuses: &task_statuses,
                                    lossy,
                                },
                            )?;
                            report.added.push(entry.path.clone());
                        }
                    }
                }
            }
        }
        if let Some(catalog) = catalog {
            catalog.update_note_identity_hashes(&note_identity_hash_updates)?;
        }
        for (path, row) in gone {
            tx.execute("DELETE FROM fts WHERE rowid=?1", [row.id])?;
            tx.execute("DELETE FROM files WHERE id=?1", [row.id])?;
            report.removed.push(path);
        }
        let mut orphaned_identities = Vec::new();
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
            orphaned_identities.extend(
                orphaned
                    .iter()
                    .map(|previous| (previous.block_id.clone(), previous.fingerprint.clone())),
            );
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
        if bulk_rebuild_note_caches {
            rebuild_note_query_cache_indexes(&tx)?;
        }
        refresh_relation_caches(
            &tx,
            vault,
            &predicates,
            if relation_full_rebuild {
                None
            } else {
                Some(&relation_dirty_paths)
            },
        )?;
        refresh_link_diagnostics(&tx, vault)?;
        refresh_shape_condition_diagnostics(&tx, vault, &schemas)?;
        tx.execute("INSERT INTO metadata_state(key,value) VALUES('schema_hash',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[schemas.content_hash])?;
        tx.execute("INSERT INTO metadata_state(key,value) VALUES('predicate_hash',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[predicates.content_hash])?;
        tx.execute("INSERT INTO metadata_state(key,value) VALUES('app_property_hash',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[app_property_hash])?;
        tx.execute("INSERT INTO metadata_state(key,value) VALUES('identity_hash',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[identity_hash])?;
        tx.execute("INSERT INTO metadata_state(key,value) VALUES('task_status_hash',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[task_statuses.content_hash()])?;
        Ok(PendingSync {
            tx,
            report,
            started,
            _sync_lock: sync_lock,
            catalog,
            orphaned_identities,
        })
    }
}

/// A sync or rebuild written in an open transaction, not yet visible to readers.
pub struct PendingSync<'a> {
    tx: Transaction<'a>,
    pub report: SyncReport,
    started: Instant,
    _sync_lock: Option<fs::File>,
    catalog: Option<&'a Catalog>,
    orphaned_identities: Vec<(String, BlockFingerprint)>,
}

impl PendingSync<'_> {
    /// Makes the new index visible to readers.
    pub fn commit(self) -> Result<SyncReport> {
        let PendingSync {
            tx,
            report,
            started,
            _sync_lock,
            catalog,
            orphaned_identities,
        } = self;
        if let Some(catalog) = catalog {
            for (id, fingerprint) in orphaned_identities {
                catalog.orphan_identity(&id, &fingerprint)?;
            }
        }
        tx.commit()?;
        let mut report = report;
        report.ms = started.elapsed().as_secs_f64() * 1000.0;
        Ok(report)
    }
}

/// Read-only queries. Paths in, facts out; the frontend never sends SQL.
#[doc(hidden)]
pub struct OwnedConnection(Connection);

impl Deref for OwnedConnection {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

struct BorrowedConnection<'a>(&'a Connection);

impl Deref for BorrowedConnection<'_> {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        self.0
    }
}

struct IndexedPropertyData {
    parents: HashMap<String, Option<String>>,
    properties: Vec<ExtractedProperty>,
    schema: ResolvedSchema,
    property_json: HashMap<(Option<String>, String, String), Option<String>>,
}

pub struct IndexReader<C = OwnedConnection> {
    conn: C,
}

#[cfg(test)]
struct TestQueryProgressState {
    started: std::sync::mpsc::SyncSender<()>,
    calls: usize,
}

#[cfg(test)]
pub(crate) struct TestQueryProgressHook {
    database: *mut rusqlite::ffi::sqlite3,
    _state: Box<TestQueryProgressState>,
}

#[cfg(test)]
unsafe extern "C" fn test_query_progress(user_data: *mut std::ffi::c_void) -> std::ffi::c_int {
    let state = unsafe { &mut *user_data.cast::<TestQueryProgressState>() };
    state.calls += 1;
    if state.calls == 1_000 {
        // Skip progress callbacks from statement preparation and signal active VM work.
        let _ = state.started.try_send(());
    }
    0
}

#[cfg(test)]
impl Drop for TestQueryProgressHook {
    fn drop(&mut self) {
        unsafe {
            rusqlite::ffi::sqlite3_progress_handler(self.database, 0, None, std::ptr::null_mut());
        }
    }
}

fn check_saved_view_cancelled(cancelled: &dyn Fn() -> bool) -> Result<()> {
    if cancelled() {
        Err(Error::InvalidQuery("saved view query was cancelled".into()))
    } else {
        Ok(())
    }
}

impl IndexReader<OwnedConnection> {
    /// Opens an existing index without creating or modifying it. This is the entry point
    /// for one-shot readers such as the CLI, which must not start a writer or watcher.
    pub fn open(path: &Path) -> Result<IndexReader> {
        ensure_supported_sqlite_version()?;
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT_BYTES)?;
        conn.pragma_update(None, "query_only", "ON")?;
        let journal_mode: String =
            conn.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        if !journal_mode.eq_ignore_ascii_case("wal") {
            return Err(Error::Index(rusqlite::Error::InvalidParameterName(
                format!("expected WAL journal mode, got {journal_mode}"),
            )));
        }
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version != SCHEMA_VERSION {
            return Err(Error::Index(rusqlite::Error::InvalidParameterName(
                format!("schema version {version}, expected {SCHEMA_VERSION}"),
            )));
        }
        for query in [
            "SELECT id, path, hash FROM files LIMIT 0",
            "SELECT block_id, file_id, ordinal, kind FROM blocks LIMIT 0",
            "SELECT property_id, file_id, key, value_type FROM properties LIMIT 0",
            "SELECT rowid, title, body FROM fts LIMIT 0",
        ] {
            conn.prepare(query)?;
        }
        Ok(IndexReader {
            conn: OwnedConnection(conn),
        })
    }

    fn borrowed<'a>(conn: &'a Connection) -> IndexReader<BorrowedConnection<'a>> {
        IndexReader {
            conn: BorrowedConnection(conn),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockLocation {
    pub path: String,
    pub ordinal: u32,
    pub anchor: Option<String>,
    pub revision_hash: String,
}

impl<C> IndexReader<C>
where
    C: Deref<Target = Connection>,
{
    /// Returns indexed notes with links to an authored block anchor. The rows carry the
    /// indexed file revision so callers can reject a watcher/index lag before writing.
    pub(crate) fn block_referrers(
        &self,
        vault: &Vault,
        source_note: &str,
        anchor: &str,
    ) -> Result<Vec<IndexedBlockReferrer>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT f.path, f.size, f.modified, f.hash, l.target, l.kind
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

    /// The content hash the index holds for a note, or `None` when it is not indexed.
    pub(crate) fn indexed_hash(&self, path: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT hash FROM files WHERE path=?1", [path], |row| {
                row.get(0)
            })
            .optional()?)
    }

    /// Returns the predicates for unresolved source edges covering a source byte offset.
    pub(crate) fn unresolved_relation_predicates_at(
        &self,
        path: &str,
        byte_offset: u32,
    ) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT DISTINCT predicate FROM relation_edge_sources
             WHERE source_path=?1 AND target_path IS NULL
               AND span_start <= ?2 AND span_end > ?2
             ORDER BY predicate",
        )?;
        Ok(statement
            .query_map((path, byte_offset), |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The IDs of the schemas a note matches, in matching order (D10).
    pub fn note_schema_ids(&self, path: &str) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT m.schema_id FROM schema_matches m JOIN files f ON f.id=m.file_id
             WHERE f.path=?1 ORDER BY m.ordinal",
        )?;
        let ids = statement
            .query_map([path], |record| record.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(ids)
    }

    /// Lists every indexed block in source order with the revision the IDs and locations
    /// belong to. Internal IDs are exposed as opaque strings; byte ranges are not.
    pub fn blocks(&self, path: &str) -> Result<NoteBlocks> {
        let revision = self
            .conn
            .query_row(
                "SELECT size,modified,hash FROM files WHERE path=?1",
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

    /// Runs a typed, paged query over the published index. The caller supplies property
    /// filters and formula IDs only; formulas are loaded from the matched schema rows.
    pub fn query(&self, vault: &Vault, request: &QueryRequest) -> Result<QueryPage> {
        validate_query_request(request)?;
        let backlinks = self.backlink_metrics(vault)?;
        let metrics = QueryMetrics {
            backlinks,
            relations: self.relation_metrics(vault)?,
        };
        let derivations = crate::derivations::DerivationRegistry::load(vault.root());
        let known_properties = self.known_rule_properties(vault, &derivations)?;
        self.query_with_context(
            vault,
            request,
            &metrics,
            &derivations,
            known_properties.as_ref(),
        )
    }

    pub(crate) fn context_reachable(
        &self,
        vault: &Vault,
        predicate: &str,
        starts: &[String],
        direction: &str,
        depth: u8,
    ) -> Result<Vec<(u8, String)>> {
        if !matches!(direction, "incoming" | "outgoing") {
            return Err(Error::InvalidQuery("invalid context direction".into()));
        }
        let edges = self
            .relation_metrics(vault)?
            .edges
            .into_iter()
            .filter(|edge| edge.predicate == predicate);
        let mut adjacency = HashMap::<String, Vec<String>>::new();
        for edge in edges {
            let (from, to) = match direction {
                "outgoing" => (edge.source, edge.target),
                "incoming" => (edge.target, edge.source),
                _ => return Err(Error::InvalidQuery("invalid context direction".into())),
            };
            adjacency.entry(from).or_default().push(to);
        }
        for neighbors in adjacency.values_mut() {
            neighbors.sort();
            neighbors.dedup();
        }

        let mut distances = HashMap::<String, u8>::new();
        let mut pending = std::collections::VecDeque::new();
        let mut roots = starts.to_vec();
        roots.sort();
        roots.dedup();
        for root in roots {
            distances.insert(root.clone(), 0);
            pending.push_back(root);
        }
        while let Some(current) = pending.pop_front() {
            let current_depth = distances[&current];
            if current_depth >= depth {
                continue;
            }
            for neighbor in adjacency.get(&current).into_iter().flatten() {
                if !distances.contains_key(neighbor) {
                    let next_depth = current_depth + 1;
                    distances.insert(neighbor.clone(), next_depth);
                    pending.push_back(neighbor.clone());
                }
            }
        }
        let mut reached = distances
            .into_iter()
            .filter(|(_, distance)| *distance > 0)
            .map(|(path, distance)| (distance, path))
            .collect::<Vec<_>>();
        reached.sort();
        Ok(reached)
    }

    pub(crate) fn visit_context_rows(
        &self,
        vault: &Vault,
        paths: &[String],
        formula_ids: &[String],
        today: &str,
        mut visit: impl FnMut(usize, QueryRow) -> Result<bool>,
    ) -> Result<()> {
        let metrics = QueryMetrics {
            backlinks: self.backlink_metrics(vault)?,
            relations: self.relation_metrics(vault)?,
        };
        let derivations = crate::derivations::DerivationRegistry::load(vault.root());
        let known_properties = self.known_rule_properties(vault, &derivations)?;
        for (position, path) in paths.iter().enumerate() {
            let request = QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: formula_ids.to_vec(),
                cursor: None,
                page_size: 1,
                today: today.to_string(),
                note: Some(path.clone()),
            };
            validate_query_request(&request)?;
            let page = self.query_with_context(
                vault,
                &request,
                &metrics,
                &derivations,
                known_properties.as_ref(),
            )?;
            let mut row = page.rows.into_iter().next().ok_or_else(|| {
                Error::InvalidQuery(format!("context note '{path}' is not indexed"))
            })?;
            row.formulas.retain(|key, result| {
                !result
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "unknown_formula")
                    || !row
                        .properties
                        .iter()
                        .any(|property| property.key.eq_ignore_ascii_case(key))
            });
            if !visit(position, row)? {
                break;
            }
        }
        Ok(())
    }

    /// Reads all pages for a note-scoped block subscription. Ordinary queries remain
    /// capped at 1,000 rows per page; W3 note styling needs every block in its note.
    pub(crate) fn query_all_pages(
        &self,
        vault: &Vault,
        request: &QueryRequest,
    ) -> Result<QueryPage> {
        if request.scope != QueryScope::Blocks || request.note.is_none() {
            return Err(Error::InvalidQuery(
                "all-page queries require one note's blocks".into(),
            ));
        }
        validate_query_request(request)?;
        let metrics = QueryMetrics {
            backlinks: self.backlink_metrics(vault)?,
            relations: self.relation_metrics(vault)?,
        };
        let derivations = crate::derivations::DerivationRegistry::load(vault.root());
        let known_properties = self.known_rule_properties(vault, &derivations)?;
        let mut page_request = request.clone();
        let mut cursor = request.cursor.clone();
        let mut rows = Vec::new();
        loop {
            page_request.cursor = cursor.clone();
            let page = self.query_with_context(
                vault,
                &page_request,
                &metrics,
                &derivations,
                known_properties.as_ref(),
            )?;
            let Some(next) = page.next_cursor else {
                rows.extend(page.rows);
                break;
            };
            if cursor.as_deref() == Some(next.as_str()) {
                return Err(Error::InvalidQuery(
                    "query cursor did not advance while reading all pages".into(),
                ));
            }
            rows.extend(page.rows);
            cursor = Some(next);
        }
        Ok(QueryPage {
            rows,
            next_cursor: None,
        })
    }

    pub(crate) fn known_rule_properties(
        &self,
        vault: &Vault,
        derivations: &crate::derivations::DerivationRegistry,
    ) -> Result<Option<BTreeSet<String>>> {
        // If the schema directory cannot be read, do not guess that a property is
        // unknown. Query results remain available without a misleading warning.
        let Ok(schemas) = SchemaRegistry::load(vault.root()) else {
            return Ok(None);
        };
        let mut known = schemas.declared_property_names();
        known.extend(["tags", "aliases"].into_iter().map(str::to_string));
        known.extend(
            crate::predicates::PredicateRegistry::load(vault.root())
                .unwrap_or_default()
                .definitions
                .into_values()
                .filter_map(|definition| definition.inverse),
        );
        known.extend(
            derivations
                .rules
                .iter()
                .flat_map(|rule| rule.set.keys().cloned()),
        );
        let mut statement = self.conn.prepare_cached(
            "SELECT key FROM properties
                 GROUP BY key
                 HAVING SUM(CASE WHEN (origin<>'catalog' AND value_text='!unset')
                                      OR (origin='catalog' AND value_json='{\"unset\":true}')
                                 THEN 0 ELSE 1 END) > 0
                 UNION SELECT key FROM field_rules",
        )?;
        let indexed = statement.query_map([], |row| row.get::<_, String>(0))?;
        for key in indexed {
            known.insert(key?);
        }
        Ok(Some(known))
    }

    pub(crate) fn interrupt_handle(&self) -> rusqlite::InterruptHandle {
        self.conn.get_interrupt_handle()
    }

    #[cfg(test)]
    pub(crate) fn install_test_progress_handler(
        &self,
        started: std::sync::mpsc::SyncSender<()>,
    ) -> TestQueryProgressHook {
        let mut state = Box::new(TestQueryProgressState { started, calls: 0 });
        let database = unsafe { self.conn.handle() };
        unsafe {
            rusqlite::ffi::sqlite3_progress_handler(
                database,
                1,
                Some(test_query_progress),
                (&mut *state as *mut TestQueryProgressState).cast(),
            );
        }
        TestQueryProgressHook {
            database,
            _state: state,
        }
    }

    #[cfg(test)]
    pub(crate) fn run_long_recursive_query_for_test(&self) -> Result<i64> {
        self.conn
            .query_row(
                "WITH RECURSIVE sequence(value) AS (
                    VALUES(0)
                    UNION ALL
                    SELECT value + 1 FROM sequence WHERE value < 1000000000000
                )
                SELECT max(value) FROM sequence",
                [],
                |row| row.get(0),
            )
            .map_err(Error::from)
    }

    /// Loads and runs a saved view using typed query inputs. View expressions are compiled
    /// by the core; the caller supplies only a saved view ID and paging context.
    pub fn run_saved_view(
        &self,
        vault: &Vault,
        request: &crate::views::SavedViewRequest,
    ) -> Result<crate::views::SavedViewResult> {
        self.run_saved_view_cancellable(vault, request, &|| false)
    }

    pub(crate) fn run_saved_view_cancellable(
        &self,
        vault: &Vault,
        request: &crate::views::SavedViewRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<crate::views::SavedViewResult> {
        check_saved_view_cancelled(cancelled)?;
        if request.page_size == 0 || request.page_size > 1000 {
            return Err(Error::InvalidQuery(
                "saved view page size must be between 1 and 1,000".into(),
            ));
        }
        let registry = crate::views::SavedViewRegistry::load(vault.root());
        let mut view = match &request.view {
            Some(view) if view.id == request.id => view.clone(),
            Some(_) => {
                return Err(Error::InvalidQuery(
                    "in-memory view ID does not match the request".into(),
                ));
            }
            None => registry.get(&request.id).cloned().ok_or_else(|| {
                Error::InvalidQuery(format!("saved view '{}' is missing or invalid", request.id))
            })?,
        };
        view.resolve_tree_defaults(
            &crate::predicates::PredicateRegistry::load(vault.root()).unwrap_or_default(),
        );
        if view.tree.is_none()
            && matches!(&view.source, crate::views::SavedViewSource::Name(name) if name == "focus")
            && request.focused_note.is_none()
        {
            return Err(Error::InvalidQuery("this view needs a focused note".into()));
        }

        // "Reset columns" returns to the view's own fields, not to the override.
        let declared_fields = view.fields.clone();
        if let Some(overrides) = &request.overrides {
            view.fields.clone_from(&overrides.fields);
            view.sort.clone_from(&overrides.sort);
        }

        check_saved_view_cancelled(cancelled)?;
        let backlinks = self.backlink_metrics(vault)?;
        check_saved_view_cancelled(cancelled)?;
        let metrics = QueryMetrics {
            backlinks,
            relations: self.relation_metrics(vault)?,
        };
        check_saved_view_cancelled(cancelled)?;
        let derivations = crate::derivations::DerivationRegistry::load(vault.root());
        let known_properties = self.known_rule_properties(vault, &derivations)?;
        check_saved_view_cancelled(cancelled)?;
        view.validate().map_err(Error::InvalidQuery)?;
        let mut formula_ids = view
            .fields
            .iter()
            .filter_map(|field| match field {
                crate::views::SavedViewField::Property(key) => Some(key.clone()),
                crate::views::SavedViewField::File { .. } => None,
            })
            .collect::<Vec<_>>();
        formula_ids.extend(view.sort.iter().filter_map(|sort| match &sort.field {
            crate::views::SavedViewField::Property(field) => Some(field.clone()),
            crate::views::SavedViewField::File { .. } => None,
        }));
        if let Some(group) = view.group_by.as_ref().or(view.column_field.as_ref()) {
            formula_ids.push(group.clone());
        }
        formula_ids.sort();
        formula_ids.dedup();

        let source_expression = match &view.source {
            crate::views::SavedViewSource::Selector(selector) => selector
                .expression
                .as_deref()
                .map(crate::formula::FormulaProgram::compile)
                .transpose()
                .map_err(|error| Error::InvalidQuery(error.to_string()))?,
            _ => None,
        };
        let tag_paths = match &view.source {
            crate::views::SavedViewSource::Selector(selector) => {
                selector.tag.as_deref().map(|tag| {
                    self.notes_with_tag(tag)
                        .map(|paths| paths.into_iter().collect::<HashSet<_>>())
                })
            }
            _ => None,
        }
        .transpose()?;
        let link_paths = match &view.source {
            crate::views::SavedViewSource::Selector(selector) if selector.links_to.is_some() => {
                let focus = request.focused_note.as_deref().ok_or_else(|| {
                    Error::InvalidQuery("this link source needs a reference note".into())
                })?;
                Some(
                    self.backlinks(vault, focus)?
                        .into_iter()
                        .map(|backlink| backlink.source_path)
                        .collect::<HashSet<_>>(),
                )
            }
            crate::views::SavedViewSource::Selector(selector) if selector.links_from.is_some() => {
                let focus = request.focused_note.as_deref().ok_or_else(|| {
                    Error::InvalidQuery("this link source needs a reference note".into())
                })?;
                Some(
                    self.links()?
                        .into_iter()
                        .filter(|(source, _, _, _)| source == focus)
                        .filter_map(|(_, target, kind, _)| {
                            vault
                                .resolve_link(&link_name(&target, kind))
                                .filter(|entry| entry.kind == EntryKind::Note)
                                .map(|entry| entry.path.clone())
                        })
                        .collect::<HashSet<_>>(),
                )
            }
            _ => None,
        };
        check_saved_view_cancelled(cancelled)?;
        let schema_id = match &view.source {
            crate::views::SavedViewSource::Selector(selector) => selector.schema.as_deref(),
            _ => None,
        };
        let folder_glob = match &view.source {
            crate::views::SavedViewSource::Selector(selector) => selector.folder.as_deref(),
            _ => None,
        };
        let mut cursor = None;
        let mut matches = Vec::<QueryRow>::new();
        loop {
            check_saved_view_cancelled(cancelled)?;
            let page_request = QueryRequest {
                scope: view.source_scope(),
                filters: Vec::new(),
                formula_ids: formula_ids.clone(),
                cursor: cursor.clone(),
                page_size: 1000,
                today: request.today.clone(),
                note: None,
            };
            let page = self.query_with_context(
                vault,
                &page_request,
                &metrics,
                &derivations,
                known_properties.as_ref(),
            )?;
            let next = page.next_cursor.clone();
            for mut row in page.rows {
                check_saved_view_cancelled(cancelled)?;
                if !self.saved_view_source_matches(
                    vault,
                    &view,
                    request,
                    &row,
                    &metrics,
                    &derivations,
                    &page_request,
                    source_expression.as_ref(),
                    tag_paths.as_ref(),
                    link_paths.as_ref(),
                    schema_id,
                    folder_glob,
                )? {
                    continue;
                }
                row.formulas.retain(|key, result| {
                    !result
                        .diagnostics
                        .iter()
                        .any(|diagnostic| diagnostic.code == "unknown_formula")
                        || !row
                            .properties
                            .iter()
                            .any(|property| property.key.eq_ignore_ascii_case(key))
                });
                matches.push(row);
            }
            let Some(next) = next else { break };
            if next.is_empty() || cursor.as_deref() == Some(next.as_str()) {
                return Err(Error::InvalidQuery(
                    "saved view query did not advance its cursor".into(),
                ));
            }
            cursor = Some(next);
        }

        check_saved_view_cancelled(cancelled)?;
        if let Some(tree) = &view.tree {
            let focus = request
                .focused_note
                .as_deref()
                .ok_or_else(|| Error::InvalidQuery("tree views need a focused note".into()))?;
            let reachable = relation_tree_reachable(
                &metrics.relations.edges,
                &tree.predicate,
                focus,
                tree.dir.as_deref().unwrap_or("incoming"),
                tree.depth.unwrap_or(12),
            );
            matches.retain(|row| reachable.contains(&row.note));
        }

        check_saved_view_cancelled(cancelled)?;
        let inline_view = request.view.is_some();
        let default_fields = if inline_view
            && matches!(
                view.kind,
                crate::views::SavedViewKind::List | crate::views::SavedViewKind::Table
            ) {
            self.default_panel_fields(&matches, view.kind)?
        } else {
            declared_fields
        };
        let fields = if inline_view && view.fields.is_empty() {
            default_fields.clone()
        } else {
            view.fields.clone()
        };
        let available_fields = self.declared_fields_for_rows(&matches)?;
        let default_sort = [
            crate::views::SavedViewSort {
                field: crate::views::SavedViewField::File {
                    file: crate::views::IntrinsicFileField::Name,
                },
                dir: crate::views::SavedViewSortDirection::Asc,
            },
            crate::views::SavedViewSort {
                field: crate::views::SavedViewField::File {
                    file: crate::views::IntrinsicFileField::Path,
                },
                dir: crate::views::SavedViewSortDirection::Asc,
            },
        ];
        let sort = if inline_view
            && view.sort.is_empty()
            && matches!(
                view.kind,
                crate::views::SavedViewKind::List | crate::views::SavedViewKind::Table
            ) {
            &default_sort[..]
        } else {
            &view.sort
        };
        check_saved_view_cancelled(cancelled)?;
        let tree_root = request
            .focused_note
            .as_deref()
            .filter(|_| view.tree.is_some());
        matches.sort_by(|left, right| {
            if let Some(root) = tree_root {
                let left_is_root = left.note == root;
                let right_is_root = right.note == root;
                if left_is_root != right_is_root {
                    return right_is_root.cmp(&left_is_root);
                }
            }
            compare_saved_view_rows(left, right, sort)
        });
        check_saved_view_cancelled(cancelled)?;
        let matching_ids = matches
            .iter()
            .map(|row| row.note.as_str())
            .collect::<HashSet<_>>();
        let total = u32::try_from(matches.len()).unwrap_or(u32::MAX);
        let start = match request.cursor.as_deref() {
            None => 0,
            Some(cursor) => matches
                .iter()
                .position(|row| row.entity_id == cursor)
                .map(|position| position + 1)
                .ok_or_else(|| Error::InvalidQuery("saved view cursor is stale".into()))?,
        };
        let end = start
            .saturating_add(request.page_size as usize)
            .min(matches.len());
        let has_more = end < matches.len();
        let page_rows = matches[start..end].to_vec();
        let next_cursor = has_more
            .then(|| page_rows.last().map(|row| row.entity_id.clone()))
            .flatten();

        let grouping = view.group_by.as_ref().or(view.column_field.as_ref());
        let groups = grouping.map_or_else(Vec::new, |field| {
            let mut groups = Vec::<crate::views::SavedViewGroup>::new();
            for row in &page_rows {
                if cancelled() {
                    break;
                }
                let value = saved_view_field_value(row, field);
                if let Some(group) = groups.iter_mut().find(|group| group.value == value) {
                    group.entity_ids.push(row.entity_id.clone());
                } else {
                    groups.push(crate::views::SavedViewGroup {
                        value,
                        entity_ids: vec![row.entity_id.clone()],
                    });
                }
            }
            groups
        });
        let visible_ids = page_rows
            .iter()
            .map(|row| row.note.as_str())
            .collect::<HashSet<_>>();
        let requested_predicates = if let Some(tree) = &view.tree {
            vec![tree.predicate.as_str()]
        } else if view.kind == crate::views::SavedViewKind::Graph {
            view.edge_predicates.iter().map(String::as_str).collect()
        } else {
            Vec::new()
        };
        let edges = if view.tree.is_some() || view.kind == crate::views::SavedViewKind::Graph {
            metrics
                .relations
                .edges
                .into_iter()
                .filter(|edge| {
                    !cancelled()
                        && (requested_predicates.is_empty()
                            || requested_predicates.contains(&edge.predicate.as_str()))
                })
                .filter(|edge| {
                    if view.tree.is_some() {
                        matching_ids.contains(edge.source.as_str())
                            && matching_ids.contains(edge.target.as_str())
                            && (visible_ids.contains(edge.source.as_str())
                                || visible_ids.contains(edge.target.as_str()))
                    } else {
                        matching_ids.contains(edge.source.as_str())
                            && matching_ids.contains(edge.target.as_str())
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        check_saved_view_cancelled(cancelled)?;

        Ok(crate::views::SavedViewResult {
            view_id: view.id.clone(),
            fields,
            default_fields,
            available_fields,
            total: Some(total),
            page: QueryPage {
                rows: page_rows,
                next_cursor,
            },
            groups,
            edges,
        })
    }

    fn default_panel_fields(
        &self,
        rows: &[QueryRow],
        kind: crate::views::SavedViewKind,
    ) -> Result<Vec<crate::views::SavedViewField>> {
        use crate::views::{IntrinsicFileField as File, SavedViewField as Field};

        let mut fields = vec![Field::File { file: File::Name }];
        if kind == crate::views::SavedViewKind::List {
            return Ok(fields);
        }
        fields.push(Field::File { file: File::Path });
        fields.push(Field::File {
            file: File::Modified,
        });
        if rows.is_empty() {
            return Ok(fields);
        }

        let mut common = None::<HashSet<String>>;
        for row in rows {
            let note_schemas: HashSet<String> =
                self.note_schema_ids(&row.note)?.into_iter().collect();
            common = Some(match common {
                None => note_schemas,
                Some(previous) => previous.intersection(&note_schemas).cloned().collect(),
            });
            if common.as_ref().is_some_and(HashSet::is_empty) {
                return Ok(fields);
            }
        }
        let Some(common) = common else {
            return Ok(fields);
        };
        if common.len() != 1 {
            return Ok(fields);
        }
        let representative = &rows[0].note;
        let mut statement = self.conn.prepare_cached(
            "SELECT r.key,r.value_type,r.items_json,r.object_value FROM field_rules r
             JOIN files f ON f.id=r.file_id
             WHERE f.path=?1
             ORDER BY r.required DESC,r.display_order,r.key COLLATE NOCASE",
        )?;
        let properties = statement
            .query_map([representative], |record| {
                Ok((
                    record.get::<_, String>(0)?,
                    record.get::<_, String>(1)?,
                    record.get::<_, Option<String>>(2)?,
                    record.get::<_, bool>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (key, value_type, items_json, object_value) in properties {
            if object_value {
                continue;
            }
            if value_type == "list"
                && items_json
                    .as_deref()
                    .and_then(|json| serde_json::from_str::<Value>(json).ok())
                    .and_then(|items| items.get("type").and_then(Value::as_str).map(str::to_owned))
                    .is_some_and(|kind| kind == "object")
            {
                continue;
            }
            fields.push(Field::Property(key));
            if fields.len() == 7 {
                break;
            }
        }
        Ok(fields)
    }

    fn declared_fields_for_rows(&self, rows: &[QueryRow]) -> Result<Vec<String>> {
        let mut fields = Vec::new();
        let mut seen = HashSet::new();
        let mut statement = self.conn.prepare_cached(
            "SELECT r.key FROM field_rules r JOIN files f ON f.id=r.file_id
             WHERE f.path=?1
             ORDER BY r.required DESC,r.display_order,r.key COLLATE NOCASE",
        )?;
        for row in rows {
            let row_fields = statement
                .query_map([&row.note], |record| record.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for field in row_fields {
                if seen.insert(field.clone()) {
                    fields.push(field);
                }
            }
        }
        Ok(fields)
    }

    #[allow(clippy::too_many_arguments)]
    fn saved_view_source_matches(
        &self,
        vault: &Vault,
        view: &crate::views::SavedViewSpec,
        request: &crate::views::SavedViewRequest,
        row: &QueryRow,
        metrics: &QueryMetrics,
        derivations: &crate::derivations::DerivationRegistry,
        query_request: &QueryRequest,
        source_expression: Option<&crate::formula::FormulaProgram>,
        tag_paths: Option<&HashSet<String>>,
        link_paths: Option<&HashSet<String>>,
        schema_id: Option<&str>,
        folder_glob: Option<&str>,
    ) -> Result<bool> {
        match &view.source {
            crate::views::SavedViewSource::Name(name) if name == "focus" => {
                if view.tree.is_none() && request.focused_note.as_deref() != Some(row.note.as_str())
                {
                    return Ok(false);
                }
            }
            crate::views::SavedViewSource::Selector(_) => {
                if let Some(folder) = folder_glob {
                    let folder = folder.trim_matches('/');
                    // A plain folder name selects every note beneath it; a glob is
                    // matched as written.
                    let pattern = if folder.is_empty() {
                        "**".to_string()
                    } else if folder.contains('*') {
                        folder.to_string()
                    } else {
                        format!("{folder}/**")
                    };
                    if !crate::metadata::glob_match(&pattern, &row.note) {
                        return Ok(false);
                    }
                }
                if let Some(tags) = tag_paths
                    && !tags.contains(&row.note)
                {
                    return Ok(false);
                }
                if let Some(paths) = link_paths
                    && !paths.contains(&row.note)
                {
                    return Ok(false);
                }
                if let Some(schema_id) = schema_id {
                    let matched: bool = self.conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM schema_matches m JOIN files f ON f.id=m.file_id
                         WHERE f.path=?1 AND m.schema_id=?2)",
                        params![row.note, schema_id],
                        |record| record.get(0),
                    )?;
                    if !matched {
                        return Ok(false);
                    }
                }
            }
            _ => {}
        }
        let Some(source) = source_expression else {
            return Ok(true);
        };
        let file_id: i64 = self.conn.query_row(
            "SELECT id FROM files WHERE path=?1",
            [&row.note],
            |record| record.get(0),
        )?;
        let mut guard = EvalGuard::default();
        let mut context = DerivationContext {
            registry: derivations,
            request: query_request,
            metrics,
            guard: &mut guard,
            exclude_shape_diagnostics: false,
            known_properties: None,
        };
        let data = self.formula_data(
            vault,
            file_id,
            &row.note,
            row.block_id.as_deref(),
            &row.properties,
            std::slice::from_ref(source),
            &mut context,
        )?;
        // The note's formulas, so `where` reads a formula field the view does not show.
        let mut engine = self.schema_formula_engine(file_id)?;
        engine.insert_program("__view_where", source.clone());
        view_source_verdict(&engine.evaluate("__view_where", &data)?, &row.note)
    }

    fn query_with_context(
        &self,
        vault: &Vault,
        request: &QueryRequest,
        metrics: &QueryMetrics,
        derivations: &crate::derivations::DerivationRegistry,
        known_properties: Option<&BTreeSet<String>>,
    ) -> Result<QueryPage> {
        let mut candidates = Vec::new();
        let mut has_more = false;
        match request.scope {
            QueryScope::Notes => {
                let mut stmt = self.conn.prepare_cached(
                    "SELECT id,path,modified FROM files
                     WHERE (?1 IS NULL OR path>?1) AND (?2 IS NULL OR path=?2) ORDER BY path",
                )?;
                let mut rows = stmt.query([request.cursor.as_deref(), request.note.as_deref()])?;
                while let Some(row) = rows.next()? {
                    let file_id: i64 = row.get(0)?;
                    let path: String = row.get(1)?;
                    let modified: Option<i64> = row.get(2)?;
                    let mut properties = self.note_properties(file_id)?;
                    self.add_virtual_relation_properties(
                        &path,
                        &metrics.relations,
                        &mut properties,
                    );
                    self.add_relation_diagnostics(&path, &metrics.relations, &mut properties);
                    let mut guard = EvalGuard::default();
                    self.add_derived_properties(
                        vault,
                        file_id,
                        &path,
                        None,
                        &mut properties,
                        DerivationContext {
                            registry: derivations,
                            request,
                            metrics,
                            guard: &mut guard,
                            exclude_shape_diagnostics: false,
                            known_properties,
                        },
                    )?;
                    if !query_filters_match(&request.filters, &properties) {
                        continue;
                    }
                    if candidates.len() == request.page_size as usize {
                        has_more = true;
                        break;
                    }
                    candidates.push((file_id, path, modified, None, None, properties));
                }
            }
            QueryScope::Blocks => {
                let mut stmt = self.conn.prepare_cached(
                    "SELECT b.file_id,f.path,b.block_id,b.kind,f.modified
                     FROM blocks b JOIN files f ON f.id=b.file_id
                     WHERE (?1 IS NULL OR b.block_id>?1) AND (?2 IS NULL OR f.path=?2)
                     ORDER BY b.block_id",
                )?;
                let mut rows = stmt.query([request.cursor.as_deref(), request.note.as_deref()])?;
                while let Some(row) = rows.next()? {
                    let file_id: i64 = row.get(0)?;
                    let path: String = row.get(1)?;
                    let block_id: String = row.get(2)?;
                    let kind: String = row.get(3)?;
                    let modified: Option<i64> = row.get(4)?;
                    let mut properties = self.effective_properties(&block_id)?;
                    self.add_relation_diagnostics(&path, &metrics.relations, &mut properties);
                    let mut guard = EvalGuard::default();
                    self.add_derived_properties(
                        vault,
                        file_id,
                        &path,
                        Some(&block_id),
                        &mut properties,
                        DerivationContext {
                            registry: derivations,
                            request,
                            metrics,
                            guard: &mut guard,
                            exclude_shape_diagnostics: false,
                            known_properties,
                        },
                    )?;
                    if !query_filters_match(&request.filters, &properties) {
                        continue;
                    }
                    if candidates.len() == request.page_size as usize {
                        has_more = true;
                        break;
                    }
                    candidates.push((
                        file_id,
                        path,
                        modified,
                        Some(block_id),
                        Some(kind),
                        properties,
                    ));
                }
            }
        }

        let visual_rules = crate::rules::RuleRegistry::load(vault.root());
        let mut rows = Vec::with_capacity(candidates.len());
        for (file_id, note, modified, block_id, kind, properties) in candidates {
            let entity_id = block_id.clone().unwrap_or_else(|| note.clone());
            let needs_data = !request.formula_ids.is_empty() || !visual_rules.rules.is_empty();
            let (formulas, rules) = if needs_data {
                let mut guard = EvalGuard::default();
                let mut context = DerivationContext {
                    registry: derivations,
                    request,
                    metrics,
                    guard: &mut guard,
                    exclude_shape_diagnostics: false,
                    known_properties,
                };
                let fields = self.schema_formulas(file_id)?;
                let roots = request
                    .formula_ids
                    .iter()
                    .filter_map(|id| fields.get(id))
                    .chain(visual_rules.rules.iter().map(|rule| &rule.program))
                    .cloned()
                    .collect::<Vec<_>>();
                let data = self.formula_data(
                    vault,
                    file_id,
                    &note,
                    block_id.as_deref(),
                    &properties,
                    &roots,
                    &mut context,
                )?;
                let formulas = if request.formula_ids.is_empty() {
                    BTreeMap::new()
                } else {
                    self.evaluate_formulas(file_id, &request.formula_ids, &data)?
                };
                let rules = if visual_rules.rules.is_empty() {
                    None
                } else {
                    let mut engine = self.schema_formula_engine(file_id)?;
                    Some(visual_rules.evaluate_with_known_properties(
                        &mut engine,
                        &data,
                        known_properties,
                    ))
                };
                (formulas, rules)
            } else {
                (BTreeMap::new(), None)
            };
            rows.push(QueryRow {
                entity_id,
                note,
                modified,
                block_id,
                kind,
                properties,
                formulas,
                rules,
            });
        }
        let next_cursor = has_more.then(|| {
            rows.last()
                .map(|row| row.entity_id.clone())
                .unwrap_or_default()
        });
        Ok(QueryPage { rows, next_cursor })
    }

    fn note_properties(&self, file_id: i64) -> Result<Vec<EffectiveProperty>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT p.key,p.origin,p.value_type,p.value_text,p.value_num,p.value_json,p.conflict,
                    p.span_start,p.span_end
             FROM properties p WHERE p.file_id=?1 AND p.block_id IS NULL ORDER BY p.property_id",
        )?;
        let rows = stmt.query_map([file_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<f64>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, bool>(6)?,
                row.get::<_, Option<u32>>(7)?,
                row.get::<_, Option<u32>>(8)?,
            ))
        })?;
        let mut properties = Vec::new();
        for row in rows {
            let (key, origin, kind, text, number, json, conflicted, start, end) = row?;
            let value_type = PropertyType::parse(&kind)
                .ok_or_else(|| Error::Formula(format!("unknown property type {kind}")))?;
            let origin = match origin.as_str() {
                "frontmatter" => PropertyOrigin::Frontmatter,
                "line" => PropertyOrigin::Line,
                "span" => PropertyOrigin::Span,
                "catalog" => PropertyOrigin::Catalog,
                "virtual" => PropertyOrigin::Virtual,
                _ => continue,
            };
            let value = match value_type {
                PropertyType::Number => number.map(Value::from),
                PropertyType::Boolean => text
                    .as_deref()
                    .and_then(|value| value.parse::<bool>().ok())
                    .map(Value::Bool),
                PropertyType::List | PropertyType::Link | PropertyType::Enum => json
                    .as_deref()
                    .and_then(|value| serde_json::from_str(value).ok())
                    .or_else(|| text.map(Value::String)),
                _ => text.map(Value::String),
            }
            .unwrap_or(Value::Null);
            let span = start
                .zip(end)
                .map(|(start, end)| crate::metadata::ByteSpan { start, end });
            properties.push(crate::metadata::ExtractedProperty {
                block_id: None,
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
            "SELECT key,value_type,items_json,relation_cardinality,merge_mode,storage,default_json,placement,enum_json,
                    minimum,maximum,auto_link,canonicalize_aliases,widget,formula,mirror,
                    disambiguate_json,relation
             FROM field_rules WHERE file_id=?1",
        )?;
        let rows = stmt.query_map([file_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, Option<f64>>(9)?,
                row.get::<_, Option<f64>>(10)?,
                row.get::<_, bool>(11)?,
                row.get::<_, bool>(12)?,
                row.get::<_, Option<String>>(13)?,
                row.get::<_, Option<String>>(14)?,
                row.get::<_, Option<String>>(15)?,
                row.get::<_, String>(16)?,
                row.get::<_, bool>(17)?,
            ))
        })?;
        for row in rows {
            let (
                key,
                kind,
                items_json,
                relation_cardinality,
                merge,
                storage,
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
                disambiguate_json,
                relation,
            ) = row?;
            schema.fields.insert(
                key.clone(),
                FieldSchema {
                    value_type: Some(
                        PropertyType::parse(&kind).ok_or_else(|| {
                            Error::Formula(format!("unknown property type {kind}"))
                        })?,
                    ),
                    items: items_json
                        .as_deref()
                        .map(serde_json::from_str)
                        .transpose()
                        .map_err(|error| Error::Formula(error.to_string()))?,
                    relation_cardinality: parse_relation_cardinality(relation_cardinality)?,
                    enum_values: serde_json::from_str(&enum_json)
                        .map_err(|error| Error::Formula(error.to_string()))?,
                    enum_declared: enum_json != "[]",
                    const_value: None,
                    minimum,
                    maximum,
                    exclusive_minimum: None,
                    exclusive_maximum: None,
                    min_length: None,
                    max_length: None,
                    pattern: None,
                    format: None,
                    storage,
                    merge,
                    default: default_json
                        .as_deref()
                        .map(serde_json::from_str)
                        .transpose()
                        .map_err(|error| Error::Formula(error.to_string()))?,
                    placement,
                    auto_link,
                    canonicalize_aliases,
                    widget,
                    mirror,
                    disambiguate_by: serde_json::from_str(&disambiguate_json)
                        .map_err(|error| Error::Formula(error.to_string()))?,
                    relation,
                    formula,
                    prompt: false,
                },
            );
        }
        Ok(resolve_index_effective_properties(
            None,
            &HashMap::new(),
            &properties,
            &schema,
        ))
    }

    fn note_metadata(&self, file_id: i64) -> Result<Metadata> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT key,origin,value_type,value_text,value_num,value_json,conflict,
                    span_start,span_end
             FROM properties WHERE file_id=?1 AND block_id IS NULL ORDER BY property_id",
        )?;
        let rows = stmt.query_map([file_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<f64>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, bool>(6)?,
                row.get::<_, Option<u32>>(7)?,
                row.get::<_, Option<u32>>(8)?,
            ))
        })?;
        let mut metadata = Metadata::default();
        for row in rows {
            let (key, origin, kind, text, number, json, conflicted, start, end) = row?;
            let value_type = PropertyType::parse(&kind)
                .ok_or_else(|| Error::Formula(format!("unknown property type {kind}")))?;
            let origin = match origin.as_str() {
                "frontmatter" => PropertyOrigin::Frontmatter,
                "line" => PropertyOrigin::Line,
                "span" => PropertyOrigin::Span,
                "catalog" => PropertyOrigin::Catalog,
                "virtual" => PropertyOrigin::Virtual,
                _ => continue,
            };
            let value = match value_type {
                PropertyType::Number => number
                    .and_then(serde_json::Number::from_f64)
                    .map(Value::Number),
                PropertyType::Boolean => text
                    .as_deref()
                    .and_then(|value| value.parse::<bool>().ok())
                    .map(Value::Bool),
                PropertyType::List | PropertyType::Link | PropertyType::Enum => json
                    .as_deref()
                    .and_then(|value| serde_json::from_str(value).ok())
                    .or_else(|| text.map(Value::String)),
                _ => text.map(Value::String),
            }
            .unwrap_or(Value::Null);
            let span = start
                .zip(end)
                .map(|(start, end)| crate::metadata::ByteSpan { start, end });
            metadata.properties.push(ExtractedProperty {
                block_id: None,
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
        Ok(metadata)
    }

    fn note_body_tags(&self, file_id: i64) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT tag FROM tags WHERE file_id=?1 AND line IS NOT NULL ORDER BY key,tag",
        )?;
        Ok(stmt
            .query_map([file_id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn backlink_metrics(&self, vault: &Vault) -> Result<HashMap<String, usize>> {
        let mut sources = HashMap::<String, HashSet<String>>::new();
        for (source, target, kind, _) in self.links()? {
            if let Some(entry) = vault.resolve_link(&link_name(&target, kind))
                && entry.kind == EntryKind::Note
                && entry.path != source
            {
                sources
                    .entry(entry.path.clone())
                    .or_default()
                    .insert(source);
            }
        }
        Ok(sources
            .into_iter()
            .map(|(path, notes)| (path, notes.len()))
            .collect())
    }

    fn relation_metrics(&self, vault: &Vault) -> Result<RelationMetrics> {
        let mut predicates = crate::predicates::PredicateRegistry::load(vault.root())
            .map_err(|error| Error::Catalog(error.to_string()))?;
        let mut stmt = self
            .conn
            .prepare_cached("SELECT key,mirror FROM field_rules WHERE mirror IS NOT NULL")?;
        let mirrors = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        for (field, inverse) in mirrors {
            predicates.add_schema_mirror(&field, &inverse);
        }

        let mut virtual_properties = HashMap::<(String, String), Vec<String>>::new();
        let source_edges = read_relation_edges(
            &self.conn,
            "SELECT predicate,origin_key,source_path,target_path,target_text,origin,
                    block_id,span_start,span_end
               FROM relation_edge_sources
              ORDER BY predicate,source_path,target_text,edge_id",
        )?;
        for edge in &source_edges {
            if edge
                .origins
                .iter()
                .any(|origin| origin.kind == RelationOriginKind::Promoted)
            {
                let values = virtual_properties
                    .entry((edge.source.clone(), edge.predicate.clone()))
                    .or_default();
                if let Some(target) = &edge.target {
                    values.push(target.clone());
                }
            }
            let Some(target) = edge.target.as_deref() else {
                continue;
            };
            if !predicates.definitions.contains_key(&edge.predicate) {
                virtual_properties
                    .entry((target.to_string(), edge.predicate.clone()))
                    .or_default()
                    .push(edge.source.clone());
            }
            if let Some(definition) = predicates.definitions.get(&edge.predicate) {
                if let Some(inverse) = definition.inverse.as_deref() {
                    virtual_properties
                        .entry((target.to_string(), inverse.to_string()))
                        .or_default()
                        .push(edge.source.clone());
                }
                if definition.symmetric {
                    virtual_properties
                        .entry((target.to_string(), edge.predicate.clone()))
                        .or_default()
                        .push(edge.source.clone());
                }
            }
        }
        let edges = read_relation_edges(
            &self.conn,
            "SELECT predicate,origin_key,source_path,target_path,target_text,origin,
                    block_id,span_start,span_end
               FROM cache_relation_edges
              ORDER BY predicate,source_path,target_text,cache_id",
        )?;

        let mut result = RelationMetrics {
            declared_predicates: predicates.definitions.keys().cloned().collect(),
            virtual_properties,
            ..RelationMetrics::default()
        };
        for sources in result.virtual_properties.values_mut() {
            sources.sort();
            sources.dedup();
        }
        let mut unique = HashMap::<(String, String, Option<String>, Option<String>), usize>::new();
        let mut unique_edges = Vec::<RelationEdge>::new();
        for edge in edges {
            let identity = (
                edge.predicate.clone(),
                edge.source.clone(),
                edge.target.clone(),
                edge.target.is_none().then(|| edge.target_text.clone()),
            );
            if let Some(index) = unique.get(&identity).copied() {
                for origin in edge.origins {
                    if !unique_edges[index].origins.contains(&origin) {
                        unique_edges[index].origins.push(origin);
                    }
                }
            } else {
                unique.insert(identity, unique_edges.len());
                unique_edges.push(edge);
            }
        }
        let mut by_predicate = HashMap::<String, Vec<RelationEdge>>::new();
        result.edges = unique_edges
            .iter()
            .filter_map(|edge| {
                let target = edge.target.clone()?;
                let mut origins = edge
                    .origins
                    .iter()
                    .map(|origin| match origin.kind {
                        RelationOriginKind::Authored => "authored".to_string(),
                        RelationOriginKind::Promoted => "promoted".to_string(),
                    })
                    .collect::<Vec<_>>();
                origins.sort();
                origins.dedup();
                Some(crate::views::SavedViewEdge {
                    predicate: edge.predicate.clone(),
                    source: edge.source.clone(),
                    target,
                    origins,
                })
            })
            .collect();
        // Origins may have separate source rows, but each predicate/source/target is one edge.
        let mut counted_edges = HashSet::new();
        for edge in &source_edges {
            let Some(target) = edge.target.as_deref() else {
                continue;
            };
            if counted_edges.insert((edge.predicate.clone(), edge.source.clone(), target)) {
                *result.in_degree.entry(target.to_string()).or_default() += 1;
            }
        }
        for edge in unique_edges {
            by_predicate
                .entry(edge.predicate.clone())
                .or_default()
                .push(edge);
        }

        let mut schema_matches = HashMap::<String, HashSet<String>>::new();
        let mut stmt = self.conn.prepare_cached(
            "SELECT f.path,m.schema_id FROM schema_matches m JOIN files f ON f.id=m.file_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (path, schema_id) = row?;
            schema_matches.entry(path).or_default().insert(schema_id);
        }
        drop(stmt);

        for (predicate, edges) in &by_predicate {
            let definition = predicates.definitions.get(predicate);
            for edge in edges {
                let Some(target) = edge.target.as_deref() else {
                    if definition.is_some() {
                        push_relation_diagnostic(
                            &mut result,
                            edge,
                            "relation_unresolved",
                            format!("Predicate '{predicate}' has an unresolved target."),
                        );
                    }
                    continue;
                };
                let Some(definition) = definition else {
                    continue;
                };
                if !definition.domain.is_empty()
                    && !definition.domain.iter().any(|schema| {
                        schema_matches
                            .get(&edge.source)
                            .is_some_and(|matched| matched.contains(schema))
                    })
                {
                    push_relation_diagnostic(
                        &mut result,
                        edge,
                        "relation_domain",
                        format!(
                            "Predicate '{predicate}' has a source outside its declared domain."
                        ),
                    );
                }
                if !definition.range.is_empty()
                    && !definition.range.iter().any(|schema| {
                        schema_matches
                            .get(target)
                            .is_some_and(|matched| matched.contains(schema))
                    })
                {
                    push_relation_diagnostic(
                        &mut result,
                        edge,
                        "relation_range",
                        format!("Predicate '{predicate}' has a target outside its declared range."),
                    );
                }
            }

            if definition.is_some_and(|definition| {
                definition.cardinality == Some(crate::predicates::PredicateCardinality::One)
            }) {
                let mut targets = HashMap::<&str, HashSet<&str>>::new();
                for edge in edges {
                    if let Some(target) = edge.target.as_deref() {
                        targets.entry(&edge.source).or_default().insert(target);
                    }
                }
                for edge in edges {
                    if edge.target.is_some()
                        && targets
                            .get(edge.source.as_str())
                            .is_some_and(|targets| targets.len() > 1)
                    {
                        push_relation_diagnostic(
                            &mut result,
                            edge,
                            "relation_cardinality",
                            format!("Predicate '{predicate}' allows only one target."),
                        );
                    }
                }
            }

            if definition.is_some_and(|definition| definition.acyclic) {
                let mut adjacency = HashMap::<String, HashSet<String>>::new();
                for edge in edges {
                    if let Some(target) = &edge.target {
                        adjacency
                            .entry(edge.source.clone())
                            .or_default()
                            .insert(target.clone());
                    }
                }
                for edge in edges {
                    if let Some(target) = edge.target.as_deref()
                        && relation_reaches(&adjacency, target, &edge.source)
                    {
                        push_relation_diagnostic(
                            &mut result,
                            edge,
                            "relation_cycle",
                            format!("Predicate '{predicate}' contains a cycle."),
                        );
                    }
                }
            }
        }

        for diagnostic in &predicates.diagnostics {
            if diagnostic.code.ends_with("_info") {
                continue;
            }
            let matching = by_predicate
                .iter()
                .filter(|(name, _)| {
                    diagnostic
                        .predicate
                        .as_deref()
                        .is_none_or(|predicate| predicate == name.as_str())
                })
                .flat_map(|(_, edges)| edges.iter())
                .collect::<Vec<_>>();
            for edge in matching {
                push_relation_diagnostic(
                    &mut result,
                    edge,
                    &diagnostic.code,
                    diagnostic.message.clone(),
                );
            }
        }

        let mut stmt = self.conn.prepare_cached(
            "SELECT predicate,source_path,target_path,depth FROM cache_relation_closure
             ORDER BY predicate,source_path,target_path",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, u8>(3)?,
            ))
        })?;
        for row in rows {
            let (predicate, source, target, depth) = row?;
            result
                .ancestors
                .entry((predicate.clone(), source.clone()))
                .or_default()
                .push(target.clone());
            result
                .ancestor_depths
                .entry((predicate.clone(), source.clone()))
                .or_default()
                .push((depth, target.clone()));
            result
                .descendants
                .entry((predicate.clone(), target.clone()))
                .or_default()
                .push(source.clone());
            result
                .related
                .entry((predicate.clone(), source.clone()))
                .or_default()
                .push(target.clone());
            result
                .related
                .entry((predicate, target.clone()))
                .or_default()
                .push(source);
        }
        for related in result.related.values_mut() {
            related.sort();
            related.dedup();
        }
        Ok(result)
    }

    fn add_virtual_relation_properties(
        &self,
        path: &str,
        relations: &RelationMetrics,
        properties: &mut Vec<EffectiveProperty>,
    ) {
        for ((target, key), sources) in &relations.virtual_properties {
            if target != path {
                continue;
            }
            let mut values = sources
                .iter()
                .map(|source| Value::String(format!("[[{}]]", note_title_for_path(source))))
                .collect::<Vec<_>>();
            if let Some(existing) = properties
                .iter_mut()
                .find(|property| property.key.eq_ignore_ascii_case(key))
            {
                if existing.origin == PropertyOrigin::Default {
                    values.sort_by_key(Value::to_string);
                    values.dedup();
                    existing.value_type = PropertyType::List;
                    existing.value = Some(Value::Array(values));
                    existing.source = Some(format!("predicate:{key}"));
                    existing.origin = PropertyOrigin::Virtual;
                    existing.conflicted = false;
                    existing.diagnostics.clear();
                    continue;
                }
                if let Some(value) = existing.value.take() {
                    match value {
                        Value::Array(previous) => values.extend(previous),
                        value => values.push(value),
                    }
                }
                values.sort_by_key(Value::to_string);
                values.dedup();
                existing.value_type = PropertyType::List;
                existing.value = Some(Value::Array(values));
            } else {
                properties.push(EffectiveProperty {
                    key: key.clone(),
                    value_type: PropertyType::List,
                    value: Some(Value::Array(values)),
                    source: Some(format!("predicate:{key}")),
                    source_block_id: None,
                    origin: PropertyOrigin::Virtual,
                    axis: None,
                    inheritance_depth: 0,
                    conflicted: false,
                    diagnostics: Vec::new(),
                });
            }
        }
    }

    fn add_relation_diagnostics(
        &self,
        path: &str,
        relations: &RelationMetrics,
        properties: &mut [EffectiveProperty],
    ) {
        if let Some(diagnostics) = relations.diagnostics.get(path) {
            for diagnostic in diagnostics {
                if let Some(property) = properties
                    .iter_mut()
                    .find(|property| property.key.eq_ignore_ascii_case(&diagnostic.key))
                {
                    property
                        .diagnostics
                        .push(crate::metadata::MetadataDiagnostic {
                            code: diagnostic.code.clone(),
                            message: diagnostic.message.clone(),
                            block_id: diagnostic.block_id.clone(),
                            span: diagnostic.span.clone(),
                            source: None,
                            severity: None,
                        });
                }
            }
        }
    }

    /// What the `roots` programs, and the formula fields they read, need of one entity.
    #[allow(clippy::too_many_arguments)]
    fn formula_data(
        &self,
        vault: &Vault,
        file_id: i64,
        note: &str,
        block_id: Option<&str>,
        properties: &[EffectiveProperty],
        roots: &[FormulaProgram],
        context: &mut DerivationContext<'_>,
    ) -> Result<FormulaData> {
        let mut data = FormulaData {
            entity_id: block_id.unwrap_or(note).to_string(),
            properties: formula_properties(properties),
            today: context.request.today.clone(),
            ..FormulaData::default()
        };
        for property in properties {
            let key = property.key.to_lowercase();
            if property.conflicted
                || property
                    .value
                    .as_ref()
                    .and_then(Value::as_str)
                    .is_some_and(|value| value == "!unset")
            {
                data.formula_blocked.insert(key.clone());
            }
            if property
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "derived_conflict")
            {
                data.formula_conflicts.insert(key.clone());
            }
            let derived = property.origin == PropertyOrigin::Virtual
                && property
                    .source
                    .as_deref()
                    .is_some_and(|source| source == "formula" || source.starts_with("rule:"));
            if property.origin != PropertyOrigin::Default && !derived {
                data.formula_overrides.insert(key);
            }
        }
        data.metrics.insert(
            "backlink_count".into(),
            FormulaValue::Number(context.metrics.backlinks.get(note).copied().unwrap_or(0) as f64),
        );
        data.metrics.insert(
            "in_degree".into(),
            FormulaValue::Number(
                context
                    .metrics
                    .relations
                    .in_degree
                    .get(note)
                    .copied()
                    .unwrap_or(0) as f64,
            ),
        );
        let diagnostic_count: i64 = self.conn.query_row(
            "SELECT
               (SELECT COUNT(*) FROM file_diagnostics
                 WHERE file_id=?1 AND severity IN ('warning','error')) +
               (SELECT COUNT(*) FROM metadata_diagnostics
                 WHERE file_id=?1 AND severity IN ('warning','error')
                   AND code NOT IN ('invalid_formula')
                   AND code NOT LIKE 'formula_%'
                   AND code NOT LIKE 'derive_%'
                   AND code NOT LIKE 'transition_guard%')",
            [file_id],
            |row| row.get(0),
        )?;
        let excluded_shape_count = if context.exclude_shape_diagnostics {
            self.conn.query_row(
                "SELECT COUNT(*) FROM metadata_diagnostics
                 WHERE file_id=?1 AND severity IN ('warning','error')
                   AND code LIKE 'shape_%'",
                [file_id],
                |row| row.get::<_, i64>(0),
            )?
        } else {
            0
        };
        let diagnostic_count = diagnostic_count.saturating_sub(excluded_shape_count)
            + context
                .metrics
                .relations
                .diagnostics
                .get(note)
                .map_or(0, |diagnostics| diagnostics.len() as i64);
        data.metrics.insert(
            "diagnostic_count".into(),
            FormulaValue::Number(diagnostic_count as f64),
        );

        let structural_ids = if let Some(block_id) = block_id {
            let mut stmt = self.conn.prepare_cached(
                "SELECT block_id FROM blocks WHERE parent_id=?1 ORDER BY ordinal",
            )?;
            stmt.query_map([block_id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            let mut stmt = self.conn.prepare_cached(
                "SELECT block_id FROM blocks WHERE file_id=?1 AND parent_id IS NULL ORDER BY ordinal",
            )?;
            stmt.query_map([file_id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for child in structural_ids {
            data.collections
                .structural_children
                .push(self.formula_candidate_for_block(&child)?);
        }
        data.metrics.insert(
            "structural_child_count".into(),
            FormulaValue::Number(data.collections.structural_children.len() as f64),
        );

        for predicate in &context.metrics.relations.declared_predicates {
            let incoming = context
                .metrics
                .relations
                .edges
                .iter()
                .filter(|edge| edge.predicate == *predicate && edge.target == note)
                .map(|edge| edge.source.clone())
                .collect::<BTreeSet<_>>();
            let outgoing = context
                .metrics
                .relations
                .edges
                .iter()
                .filter(|edge| edge.predicate == *predicate && edge.source == note)
                .map(|edge| edge.target.clone())
                .collect::<BTreeSet<_>>();
            let incoming_candidates =
                self.formula_candidates_for_notes(&incoming.iter().cloned().collect::<Vec<_>>())?;
            let outgoing_candidates =
                self.formula_candidates_for_notes(&outgoing.iter().cloned().collect::<Vec<_>>())?;
            data.collections
                .incoming
                .insert(predicate.clone(), incoming_candidates);
            data.collections
                .outgoing
                .insert(predicate.clone(), outgoing_candidates);
        }
        let children_predicate: Option<String> = self
            .conn
            .query_row(
                "SELECT children_predicate FROM schema_bindings WHERE file_id=?1",
                [file_id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        data.collections.relational_children = children_predicate
            .and_then(|predicate| data.collections.incoming.get(&predicate).cloned());

        let task_ids = if let Some(block_id) = block_id {
            let mut stmt = self.conn.prepare_cached(
                "SELECT t.block_id FROM tasks t JOIN block_ancestry a ON a.block_id=t.block_id
                 WHERE a.ancestor_id=?1 AND t.counts=1 ORDER BY t.block_id",
            )?;
            stmt.query_map([block_id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            let mut stmt = self.conn.prepare_cached(
                "SELECT t.block_id FROM tasks t JOIN blocks b ON b.block_id=t.block_id
                 WHERE b.file_id=?1 AND t.counts=1 ORDER BY b.ordinal",
            )?;
            stmt.query_map([file_id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for task in task_ids {
            data.collections
                .tasks
                .push(self.formula_candidate_for_task(&task)?);
        }
        data.metrics.insert(
            "task_count".into(),
            FormulaValue::Number(data.collections.tasks.len() as f64),
        );
        let completed = data
            .collections
            .tasks
            .iter()
            .filter(|task| task.task_complete == Some(true))
            .count();
        data.metrics.insert(
            "completed_task_count".into(),
            FormulaValue::Number(completed as f64),
        );
        if !data.collections.tasks.is_empty() {
            data.metrics.insert(
                "task_progress".into(),
                FormulaValue::Number(completed as f64 / data.collections.tasks.len() as f64),
            );
        }
        for predicate in &context.metrics.relations.declared_predicates {
            let ancestors = context
                .metrics
                .relations
                .ancestors
                .get(&(predicate.clone(), note.to_string()))
                .cloned()
                .unwrap_or_default();
            let descendants = context
                .metrics
                .relations
                .descendants
                .get(&(predicate.clone(), note.to_string()))
                .cloned()
                .unwrap_or_default();
            let related = context
                .metrics
                .relations
                .related
                .get(&(predicate.clone(), note.to_string()))
                .cloned()
                .unwrap_or_default();
            data.collections.ancestors.insert(
                predicate.clone(),
                self.formula_candidates_for_notes(&ancestors)?,
            );
            data.collections.descendants.insert(
                predicate.clone(),
                self.formula_candidates_for_notes(&descendants)?,
            );
            data.collections.related.insert(
                predicate.clone(),
                self.formula_candidates_for_notes(&related)?,
            );
        }
        if let Some(children) = &data.collections.relational_children {
            data.metrics.insert(
                "relational_child_count".into(),
                FormulaValue::Number(children.len() as f64),
            );
        }

        let fields = self.schema_formulas(file_id)?;
        let mut programs = roots.to_vec();
        let mut read = BTreeSet::new();
        let mut next = 0;
        while next < programs.len() {
            for key in programs[next].referenced_properties() {
                if let Some(program) = fields.get(&key)
                    && read.insert(key)
                {
                    programs.push(program.clone());
                }
            }
            next += 1;
        }
        let nearest_references = programs
            .iter()
            .flat_map(|program| program.relation_references().nearest_properties)
            .collect::<BTreeSet<_>>();
        self.populate_nearest(vault, note, &nearest_references, &mut data, context)?;

        let mut filters = Vec::<(Collection, Vec<FormulaProgram>)>::new();
        for (collection, filter) in programs.iter().flat_map(FormulaProgram::collection_filters) {
            match filters.iter_mut().find(|(known, _)| *known == collection) {
                Some((_, known)) => known.push(filter),
                None => filters.push((collection, vec![filter])),
            }
        }
        for (collection, filters) in filters {
            let own_note = matches!(
                collection,
                Collection::StructuralChildren | Collection::Tasks
            )
            .then_some((file_id, note));
            if let Some(candidates) = data.collections.candidates_mut(&collection) {
                self.resolve_candidates(vault, candidates, own_note, &filters, context)?;
            }
        }
        Ok(data)
    }

    /// Gives the candidates of one collection what its `where` filters read, as each one's
    /// own effective values: derived values, its formula fields, and, when a filter asks,
    /// its metrics and collections. `own_note` is set for blocks of the current note.
    fn resolve_candidates(
        &self,
        vault: &Vault,
        candidates: &mut [FormulaCandidate],
        own_note: Option<(i64, &str)>,
        filters: &[FormulaProgram],
        context: &mut DerivationContext<'_>,
    ) -> Result<()> {
        let keys = filters
            .iter()
            .flat_map(FormulaProgram::referenced_properties)
            .collect::<BTreeSet<_>>();
        let deep = filters.iter().any(FormulaProgram::needs_entity_data);
        // Over the scan limit the cell is null whatever the candidates hold.
        if candidates.len() > crate::formula::MAX_CELL_SCAN || (keys.is_empty() && !deep) {
            return Ok(());
        }
        for candidate in candidates {
            if candidate.blocked.is_none() {
                self.resolve_candidate(vault, candidate, own_note, &keys, deep, filters, context)?;
            }
            // The filter is null from the first candidate it cannot read.
            if candidate.blocked.is_some() {
                break;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_candidate(
        &self,
        vault: &Vault,
        candidate: &mut FormulaCandidate,
        own_note: Option<(i64, &str)>,
        keys: &BTreeSet<String>,
        deep: bool,
        filters: &[FormulaProgram],
        context: &mut DerivationContext<'_>,
    ) -> Result<()> {
        let (file_id, note, block_id) = match own_note {
            Some((file_id, note)) => (file_id, note.to_string(), Some(candidate.entity_id.clone())),
            None => {
                let note = candidate.entity_id.clone();
                let file_id =
                    self.conn
                        .query_row("SELECT id FROM files WHERE path=?1", [&note], |row| {
                            row.get(0)
                        })?;
                (file_id, note, None)
            }
        };
        let block_id = block_id.as_deref();
        let fields = self.schema_formulas(file_id)?;
        let mut needed = keys.clone();
        let registry = context.registry.producing(&mut needed, &fields);
        let mut properties = match block_id {
            Some(block_id) => self.effective_properties(block_id)?,
            None => {
                let mut properties = self.note_properties(file_id)?;
                self.add_virtual_relation_properties(
                    &note,
                    &context.metrics.relations,
                    &mut properties,
                );
                properties
            }
        };
        let no_formula_keys = BTreeSet::new();
        self.add_derived_properties_for_formula_keys(
            vault,
            file_id,
            &note,
            block_id,
            &mut properties,
            Some(&no_formula_keys),
            DerivationContext {
                registry: &registry,
                request: context.request,
                metrics: context.metrics,
                guard: &mut *context.guard,
                exclude_shape_diagnostics: context.exclude_shape_diagnostics,
                known_properties: context.known_properties,
            },
        )?;
        // A rule stopped by a limit or a cycle leaves its key unknown, not empty.
        for property in properties
            .iter()
            .filter(|property| keys.contains(&property.key))
        {
            if let Some(problem) = property.diagnostics.iter().find(|diagnostic| {
                diagnostic
                    .code
                    .strip_prefix("derive_")
                    .is_some_and(crate::formula::stops_rollup)
            }) {
                candidate.failed.insert(
                    property.key.clone(),
                    crate::formula::FormulaDiagnostic {
                        code: problem.code["derive_".len()..].into(),
                        message: problem.message.clone(),
                        severity: FormulaSeverity::Warning,
                    },
                );
            }
        }
        for key in keys.iter().filter(|key| fields.contains_key(*key)) {
            let (value, problem) = self.formula_property_value(
                vault,
                file_id,
                &note,
                block_id,
                key,
                &properties,
                context,
            )?;
            if let Some(problem) = problem {
                candidate.failed.insert(key.clone(), problem);
            }
            if let Some(value) = value {
                merge_formula_property(&mut properties, value);
            }
        }
        candidate.properties = formula_properties(&properties);
        if deep {
            let data = self.formula_data(
                vault,
                file_id,
                &note,
                block_id,
                &properties,
                filters,
                context,
            )?;
            candidate.metrics = data.metrics;
            candidate.collections = data.collections;
        }
        Ok(())
    }

    fn populate_nearest(
        &self,
        vault: &Vault,
        note: &str,
        references: &BTreeSet<(String, String)>,
        data: &mut FormulaData,
        context: &mut DerivationContext<'_>,
    ) -> Result<()> {
        for (predicate, key) in references {
            if !context
                .metrics
                .relations
                .declared_predicates
                .contains(predicate)
            {
                continue;
            }
            let visit = (note.to_string(), key.to_lowercase());
            let candidates = context
                .metrics
                .relations
                .ancestor_depths
                .get(&(predicate.clone(), note.to_string()))
                .cloned()
                .unwrap_or_default();
            let mut result = crate::formula::FormulaNearest::default();
            if !context.guard.stack.insert(visit.clone()) {
                result.cycle = true;
                data.collections
                    .nearest
                    .insert((predicate.clone(), key.clone()), result);
                continue;
            }
            if candidates.len() > 10_000 {
                result.scan_limited = true;
                result.candidate_count = candidates.len();
                context.guard.stack.remove(&visit);
                data.collections
                    .nearest
                    .insert((predicate.clone(), key.clone()), result);
                continue;
            }
            let mut by_depth = BTreeMap::<u8, Vec<String>>::new();
            for (depth, candidate) in candidates {
                by_depth.entry(depth).or_default().push(candidate);
            }
            let mut note_properties = HashMap::<String, Vec<EffectiveProperty>>::new();
            'distances: for paths in by_depth.values_mut() {
                paths.sort();
                let mut found = Vec::<(String, FormulaValue)>::new();
                for path in paths {
                    if !note_properties.contains_key(path) {
                        let file_id: Option<i64> = self
                            .conn
                            .query_row(
                                "SELECT id FROM files WHERE path=?1",
                                [path.as_str()],
                                |row| row.get(0),
                            )
                            .optional()?;
                        let mut properties = match file_id {
                            Some(file_id) => self.note_properties(file_id)?,
                            None => Vec::new(),
                        };
                        if file_id.is_none() {
                            result.skipped_notes.push(path.clone());
                        }
                        if let Some(file_id) = file_id {
                            self.add_virtual_relation_properties(
                                path,
                                &context.metrics.relations,
                                &mut properties,
                            );
                            self.add_relation_diagnostics(
                                path,
                                &context.metrics.relations,
                                &mut properties,
                            );
                            let no_formula_keys = BTreeSet::new();
                            self.add_derived_properties_for_formula_keys(
                                vault,
                                file_id,
                                path,
                                None,
                                &mut properties,
                                Some(&no_formula_keys),
                                DerivationContext {
                                    registry: context.registry,
                                    request: context.request,
                                    metrics: context.metrics,
                                    guard: &mut *context.guard,
                                    exclude_shape_diagnostics: context.exclude_shape_diagnostics,
                                    known_properties: context.known_properties,
                                },
                            )?;
                            let (formula_value, problem) = self.formula_property_value(
                                vault,
                                file_id,
                                path,
                                None,
                                key,
                                &properties,
                                context,
                            )?;
                            if let Some(problem) = problem {
                                result.cycle |= problem.code.ends_with("cycle");
                                result.scan_limited |= problem.code == "scan_limit";
                            }
                            if let Some(formula_value) = formula_value {
                                merge_formula_property(&mut properties, formula_value);
                            }
                        }
                        note_properties.insert(path.clone(), properties);
                    }
                    if let Some(property) = note_properties[path]
                        .iter()
                        .find(|property| property.key.eq_ignore_ascii_case(key))
                    {
                        if property.conflicted {
                            result.conflicted_notes.push(path.clone());
                            continue;
                        }
                        if property.origin != PropertyOrigin::Default
                            && let Some(value) = &property.value
                            && !value.is_null()
                        {
                            found.push((path.clone(), FormulaValue::from_json(value)));
                        }
                    }
                }
                if found.is_empty() {
                    continue;
                }
                let first_value = found[0].1.clone();
                if found.iter().any(|(_, value)| *value != first_value) {
                    result.conflict_notes = found.into_iter().map(|(path, _)| path).collect();
                } else {
                    result.value = Some(first_value);
                }
                break 'distances;
            }
            data.collections
                .nearest
                .insert((predicate.clone(), key.clone()), result);
            context.guard.stack.remove(&visit);
        }
        Ok(())
    }

    /// One formula field of a note or block that is not the row being evaluated.
    #[allow(clippy::too_many_arguments)]
    fn formula_property_value(
        &self,
        vault: &Vault,
        file_id: i64,
        note: &str,
        block_id: Option<&str>,
        key: &str,
        properties: &[EffectiveProperty],
        context: &mut DerivationContext<'_>,
    ) -> Result<CandidateFormula> {
        let fields = self.schema_formulas(file_id)?;
        let Some((key, program)) = fields
            .iter()
            .find(|(field, _)| field.eq_ignore_ascii_case(key))
        else {
            return Ok((None, None));
        };
        let entity = block_id.unwrap_or(note);
        let visit = (entity.to_string(), format!("formula:{key}"));
        if let Some(known) = context.guard.formulas.get(&visit) {
            return Ok(known.clone());
        }
        if context.guard.depth >= crate::formula::MAX_DEPTH {
            return Ok((
                None,
                candidate_problem(
                    "formula_depth",
                    "formula evaluation exceeded depth 16".into(),
                ),
            ));
        }
        if !context.guard.stack.insert(visit.clone()) {
            return Ok((
                None,
                candidate_problem(
                    "formula_cycle",
                    format!("recursive formula at {entity}.{key}"),
                ),
            ));
        }
        context.guard.depth += 1;
        let data = self.formula_data(
            vault,
            file_id,
            note,
            block_id,
            properties,
            std::slice::from_ref(program),
            context,
        )?;
        let mut engine = FormulaEngine::default();
        for (formula_key, formula_program) in &fields {
            engine.insert_program(formula_key.clone(), formula_program.clone());
        }
        let result = engine.evaluate(key, &data)?;
        context.guard.depth -= 1;
        context.guard.stack.remove(&visit);
        let problem = result
            .diagnostics
            .iter()
            .find(|diagnostic| crate::formula::stops_rollup(&diagnostic.code));
        let value = formula_value_as_json(&result.value)
            .filter(|value| !value.is_null())
            .map(|value| EffectiveProperty {
                key: key.clone(),
                value_type: crate::metadata::property_type(&value),
                value: Some(value),
                source: Some("formula".into()),
                source_block_id: None,
                origin: PropertyOrigin::Virtual,
                axis: None,
                inheritance_depth: 0,
                conflicted: false,
                diagnostics: Vec::new(),
            });
        let outcome = (value, problem.cloned());
        // Depth stops are kept too: a null with a reason is safe, and re-walking a dense
        // cycle from every path would not finish.
        context.guard.formulas.insert(visit, outcome.clone());
        Ok(outcome)
    }

    fn add_derived_properties(
        &self,
        vault: &Vault,
        file_id: i64,
        note: &str,
        block_id: Option<&str>,
        properties: &mut Vec<EffectiveProperty>,
        context: DerivationContext<'_>,
    ) -> Result<()> {
        self.add_derived_properties_for_formula_keys(
            vault, file_id, note, block_id, properties, None, context,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn add_derived_properties_for_formula_keys(
        &self,
        vault: &Vault,
        file_id: i64,
        note: &str,
        block_id: Option<&str>,
        properties: &mut Vec<EffectiveProperty>,
        formula_keys: Option<&BTreeSet<String>>,
        context: DerivationContext<'_>,
    ) -> Result<()> {
        let all_formulas = self.schema_formulas(file_id)?;
        let formulas = all_formulas
            .iter()
            .filter(|(key, _)| {
                formula_keys.is_none_or(|keys| {
                    keys.iter()
                        .any(|candidate| candidate.eq_ignore_ascii_case(key))
                })
            })
            .map(|(key, program)| (key.clone(), program.clone()))
            .collect::<BTreeMap<_, _>>();
        if formulas.is_empty() && context.registry.evaluation_order.is_empty() {
            return Ok(());
        }
        let mut engine = FormulaEngine::default();
        for (key, program) in &all_formulas {
            engine.insert_program(key.clone(), program.clone());
        }

        let mut context = context;
        let mut roots = context
            .registry
            .evaluation_order
            .iter()
            .filter_map(|index| FormulaProgram::compile(&context.registry.rules[*index].when).ok())
            .collect::<Vec<_>>();
        roots.extend(formulas.values().cloned());
        let mut data = self.formula_data(
            vault,
            file_id,
            note,
            block_id,
            properties,
            &roots,
            &mut context,
        )?;
        for index in &context.registry.evaluation_order {
            let rule = &context.registry.rules[*index];
            if let Some(known_properties) = context.known_properties {
                let unknown = rule.unknown_property_keys(known_properties);
                if !unknown.is_empty() {
                    let Some((key, value)) = rule.set.first_key_value() else {
                        continue;
                    };
                    let source = format!("rule:{}", rule.id);
                    let diagnostic = crate::metadata::MetadataDiagnostic {
                        code: "derive_unknown_property".into(),
                        message: format!(
                            "Rule '{}' ({} line {}) did not apply: unknown property key(s): {}",
                            rule.id,
                            rule.path,
                            rule.line,
                            unknown.join(", ")
                        ),
                        block_id: block_id.map(str::to_string),
                        span: None,
                        source: Some(source.clone()),
                        severity: Some(crate::metadata::DiagnosticSeverity::Warning),
                    };
                    if let Some(existing) = properties
                        .iter_mut()
                        .find(|property| property.key.eq_ignore_ascii_case(key))
                    {
                        if !existing.diagnostics.iter().any(|current| {
                            current.code == diagnostic.code && current.source == diagnostic.source
                        }) {
                            existing.diagnostics.push(diagnostic);
                        }
                    } else {
                        properties.push(EffectiveProperty {
                            key: key.clone(),
                            value_type: crate::metadata::property_type(value),
                            value: None,
                            source: Some(source),
                            source_block_id: block_id.map(str::to_string),
                            origin: PropertyOrigin::Virtual,
                            axis: None,
                            inheritance_depth: 0,
                            conflicted: false,
                            diagnostics: vec![diagnostic],
                        });
                    }
                    continue;
                }
            }
            let condition_id = format!("__derive_when_{}", rule.id);
            if engine.insert(condition_id.clone(), &rule.when).is_err() {
                continue;
            }
            let condition = engine.evaluate(&condition_id, &data);
            let Ok(mut condition) = condition else {
                continue;
            };
            condition
                .diagnostics
                .retain(|diagnostic| diagnostic.severity != FormulaSeverity::Info);
            match condition.value {
                FormulaValue::Bool(true) => {
                    for (key, value) in &rule.set {
                        let existing = properties
                            .iter_mut()
                            .find(|property| property.key.eq_ignore_ascii_case(key));
                        if let Some(existing) = existing {
                            if matches!(existing.origin, PropertyOrigin::Default) {
                                existing.value_type = crate::metadata::property_type(value);
                                existing.value = Some(value.clone());
                                existing.source = Some(format!("rule:{}", rule.id));
                                existing.origin = PropertyOrigin::Virtual;
                                existing.conflicted = false;
                                existing.diagnostics.clear();
                            } else if !matches!(existing.origin, PropertyOrigin::Virtual)
                                // Only two rules conflict. A relation mirror is projected
                                // from written links, so it wins like an authored value.
                                || !existing
                                    .source
                                    .as_deref()
                                    .is_some_and(|source| source.starts_with("rule:"))
                            {
                                if !existing.conflicted && existing.value.is_some() {
                                    existing.diagnostics.push(
                                        crate::metadata::MetadataDiagnostic {
                                            code: "derived_authored_wins".into(),
                                            message: format!(
                                                "Rule '{}' has a value for '{key}', but the authored value takes precedence.",
                                                rule.id
                                            ),
                                            block_id: existing.source_block_id.clone(),
                                            span: None,
                                            source: Some(format!("rule:{}", rule.id)),
                                            severity: Some(
                                                crate::metadata::DiagnosticSeverity::Info,
                                            ),
                                        },
                                    );
                                }
                            } else if existing.value.as_ref() != Some(value) {
                                existing.value = None;
                                existing.conflicted = true;
                                existing.diagnostics.push(crate::metadata::MetadataDiagnostic {
                                    code: "derived_conflict".into(),
                                    message: format!(
                                        "More than one derivation produces a different value for '{key}'."
                                    ),
                                    block_id: existing.source_block_id.clone(),
                                    span: None,
                                    source: existing.source.clone(),
                                    severity: Some(crate::metadata::DiagnosticSeverity::Error),
                                });
                            }
                        } else {
                            properties.push(EffectiveProperty {
                                key: key.clone(),
                                value_type: crate::metadata::property_type(value),
                                value: Some(value.clone()),
                                source: Some(format!("rule:{}", rule.id)),
                                source_block_id: None,
                                origin: PropertyOrigin::Virtual,
                                axis: None,
                                inheritance_depth: 0,
                                conflicted: false,
                                diagnostics: Vec::new(),
                            });
                        }
                        let derived_value = properties
                            .iter()
                            .find(|property| property.key.eq_ignore_ascii_case(key))
                            .and_then(|property| property.value.as_ref())
                            .map(FormulaValue::from_json)
                            .unwrap_or(FormulaValue::Null);
                        data.properties.insert(key.clone(), derived_value);
                        if properties.iter().any(|property| {
                            property.key.eq_ignore_ascii_case(key)
                                && property
                                    .diagnostics
                                    .iter()
                                    .any(|diagnostic| diagnostic.code == "derived_conflict")
                        }) {
                            let normalized = key.to_lowercase();
                            data.formula_conflicts.insert(normalized.clone());
                            data.formula_blocked.insert(normalized);
                        }
                    }
                }
                FormulaValue::Null if !condition.diagnostics.is_empty() => {
                    for key in rule.set.keys() {
                        if let Some(existing) = properties
                            .iter_mut()
                            .find(|property| property.key.eq_ignore_ascii_case(key))
                        {
                            existing
                                .diagnostics
                                .extend(condition.diagnostics.iter().map(|diagnostic| {
                                    crate::metadata::MetadataDiagnostic {
                                        code: format!("derive_{}", diagnostic.code),
                                        message: format!(
                                            "Rule '{}' could not be evaluated: {}",
                                            rule.id, diagnostic.message
                                        ),
                                        block_id: existing.source_block_id.clone(),
                                        span: None,
                                        source: Some(format!("rule:{}", rule.id)),
                                        severity: Some(
                                            crate::metadata::DiagnosticSeverity::Warning,
                                        ),
                                    }
                                }));
                        } else {
                            properties.push(EffectiveProperty {
                                key: key.clone(),
                                value_type: PropertyType::Text,
                                value: None,
                                source: Some(format!("rule:{}", rule.id)),
                                source_block_id: None,
                                origin: PropertyOrigin::Virtual,
                                axis: None,
                                inheritance_depth: 0,
                                conflicted: false,
                                diagnostics: condition
                                    .diagnostics
                                    .iter()
                                    .map(|diagnostic| crate::metadata::MetadataDiagnostic {
                                        code: format!("derive_{}", diagnostic.code),
                                        message: format!(
                                            "Rule '{}' could not be evaluated: {}",
                                            rule.id, diagnostic.message
                                        ),
                                        block_id: None,
                                        span: None,
                                        source: Some(format!("rule:{}", rule.id)),
                                        severity: Some(
                                            crate::metadata::DiagnosticSeverity::Warning,
                                        ),
                                    })
                                    .collect(),
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        // Resolve formula dependencies before readers so they see a formula/rule conflict.
        let mut dependency_counts = BTreeMap::new();
        let mut formula_readers = BTreeMap::<String, Vec<String>>::new();
        for (key, program) in &formulas {
            let dependencies = program
                .referenced_properties()
                .into_iter()
                .filter(|dependency| formulas.contains_key(dependency))
                .collect::<BTreeSet<_>>();
            dependency_counts.insert(key.clone(), dependencies.len());
            for dependency in dependencies {
                formula_readers
                    .entry(dependency)
                    .or_default()
                    .push(key.clone());
            }
        }
        let mut ready = dependency_counts
            .iter()
            .filter_map(|(key, count)| (*count == 0).then_some(key.clone()))
            .collect::<BTreeSet<_>>();
        let mut formula_order = Vec::with_capacity(formulas.len());
        while let Some(key) = ready.pop_first() {
            if let Some(readers) = formula_readers.get(&key) {
                for reader in readers {
                    let count = dependency_counts
                        .get_mut(reader)
                        .expect("formula dependency");
                    *count -= 1;
                    if *count == 0 {
                        ready.insert(reader.clone());
                    }
                }
            }
            formula_order.push(key);
        }
        formula_order.extend(
            dependency_counts
                .into_iter()
                .filter_map(|(key, count)| (count > 0).then_some(key)),
        );
        for key in formula_order {
            let normalized = key.to_lowercase();
            if let Some(existing) = properties
                .iter_mut()
                .find(|property| property.key.eq_ignore_ascii_case(&key))
            {
                if data.formula_overrides.contains(&normalized) {
                    let diagnostic = crate::metadata::MetadataDiagnostic {
                        code: "derived_authored_wins".into(),
                        message: format!(
                            "Formula field '{key}' was not evaluated because an authored or app value takes precedence."
                        ),
                        block_id: existing.source_block_id.clone(),
                        span: None,
                        source: Some("formula".into()),
                        severity: Some(crate::metadata::DiagnosticSeverity::Info),
                    };
                    if !existing.diagnostics.iter().any(|current| {
                        current.code == diagnostic.code && current.source == diagnostic.source
                    }) {
                        existing.diagnostics.push(diagnostic);
                    }
                    continue;
                }
                if existing.conflicted
                    || existing
                        .value
                        .as_ref()
                        .and_then(Value::as_str)
                        .is_some_and(|value| value == "!unset")
                {
                    continue;
                }
            }
            let result = engine.evaluate(&key, &data)?;
            let Some(value) = formula_value_as_json(&result.value).filter(|value| !value.is_null())
            else {
                continue;
            };
            let formula = EffectiveProperty {
                key: key.clone(),
                value_type: crate::metadata::property_type(&value),
                value: Some(value.clone()),
                source: Some("formula".into()),
                source_block_id: None,
                origin: PropertyOrigin::Virtual,
                axis: None,
                inheritance_depth: 0,
                conflicted: false,
                diagnostics: Vec::new(),
            };
            merge_formula_property(properties, formula);
            let effective = properties
                .iter()
                .find(|property| property.key.eq_ignore_ascii_case(&key))
                .expect("merged formula property");
            if effective.conflicted {
                data.formula_conflicts.insert(normalized.clone());
                data.formula_blocked.insert(normalized.clone());
            }
            data.properties.insert(
                key,
                effective
                    .value
                    .as_ref()
                    .map(FormulaValue::from_json)
                    .unwrap_or(FormulaValue::Null),
            );
        }
        Ok(())
    }

    fn formula_candidates_for_notes(&self, paths: &[String]) -> Result<Vec<FormulaCandidate>> {
        paths
            .iter()
            .map(|path| self.formula_candidate_for_note(path))
            .collect()
    }

    fn formula_candidate_for_note(&self, path: &str) -> Result<FormulaCandidate> {
        let file_id: Option<i64> = self
            .conn
            .query_row("SELECT id FROM files WHERE path=?1", [path], |row| {
                row.get(0)
            })
            .optional()?;
        // A linked note can be evicted or unreadable and so have no index rows.
        let Some(file_id) = file_id else {
            return Ok(FormulaCandidate {
                entity_id: path.to_string(),
                blocked: Some(crate::formula::FormulaDiagnostic {
                    code: "candidate_unavailable".into(),
                    message: format!("'{path}' is linked but not available to read."),
                    severity: FormulaSeverity::Warning,
                }),
                ..FormulaCandidate::default()
            });
        };
        let properties = self.note_properties(file_id)?;
        Ok(FormulaCandidate {
            entity_id: path.to_string(),
            properties: formula_properties(&properties),
            metrics: BTreeMap::new(),
            collections: FormulaCollections::default(),
            task_complete: None,
            blocked: None,
            failed: BTreeMap::new(),
        })
    }

    fn formula_candidate_for_block(&self, block_id: &str) -> Result<FormulaCandidate> {
        let properties = self.effective_properties(block_id)?;
        Ok(FormulaCandidate {
            entity_id: block_id.to_string(),
            properties: formula_properties(&properties),
            metrics: BTreeMap::new(),
            collections: FormulaCollections::default(),
            task_complete: None,
            blocked: None,
            failed: BTreeMap::new(),
        })
    }

    fn formula_candidate_for_task(&self, block_id: &str) -> Result<FormulaCandidate> {
        let mut candidate = self.formula_candidate_for_block(block_id)?;
        let (done, counts): (bool, bool) = self.conn.query_row(
            "SELECT done,counts FROM tasks WHERE block_id=?1",
            [block_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        candidate.task_complete = Some(done && counts);
        Ok(candidate)
    }

    /// The compiled formula fields of one note. One that does not compile is left out;
    /// its own diagnostic reports it.
    fn schema_formulas(&self, file_id: i64) -> Result<BTreeMap<String, FormulaProgram>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT key,formula FROM field_rules WHERE file_id=?1 AND formula IS NOT NULL",
        )?;
        let rows = stmt.query_map([file_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut programs = BTreeMap::new();
        for row in rows {
            let (key, source) = row?;
            if let Ok(program) = FormulaProgram::compile(&source) {
                programs.insert(key, program);
            }
        }
        Ok(programs)
    }

    /// The schema formulas of one note, so a rule's `property("x")` reads a formula field.
    fn schema_formula_engine(&self, file_id: i64) -> Result<FormulaEngine> {
        let mut engine = FormulaEngine::default();
        for (key, program) in self.schema_formulas(file_id)? {
            engine.insert_program(key, program);
        }
        Ok(engine)
    }

    fn evaluate_formulas(
        &self,
        file_id: i64,
        formula_ids: &[String],
        data: &FormulaData,
    ) -> Result<BTreeMap<String, crate::formula::FormulaResult>> {
        let mut engine = FormulaEngine::default();
        let mut compile_errors = HashMap::new();
        let mut diagnosed_formulas = HashSet::new();
        let mut unavailable_formula_names = HashSet::new();
        {
            let mut stmt = self.conn.prepare_cached(
                "SELECT key FROM metadata_diagnostics
                 WHERE file_id=?1 AND code='invalid_formula' AND key IS NOT NULL",
            )?;
            diagnosed_formulas.extend(
                stmt.query_map([file_id], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?,
            );
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT key,formula FROM field_rules WHERE file_id=?1 AND formula IS NOT NULL",
        )?;
        let rows = stmt.query_map([file_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (key, source) = row?;
            if let Err(error) = engine.insert(key.clone(), &source) {
                let message = error.to_string();
                if crate::formula::unknown_metric_name(&error).is_some() {
                    unavailable_formula_names.insert(key);
                } else if !diagnosed_formulas.contains(&key) {
                    compile_errors.insert(key, message);
                }
            }
        }
        drop(stmt);
        let mut results = BTreeMap::new();
        for formula_id in formula_ids {
            let result = if diagnosed_formulas.contains(formula_id)
                || unavailable_formula_names.contains(formula_id)
            {
                crate::formula::FormulaResult {
                    value: FormulaValue::Null,
                    diagnostics: Vec::new(),
                }
            } else if let Some(message) = compile_errors.get(formula_id) {
                crate::formula::FormulaResult {
                    value: FormulaValue::Null,
                    diagnostics: vec![crate::formula::FormulaDiagnostic {
                        code: "invalid_formula".into(),
                        message: message.clone(),
                        severity: FormulaSeverity::Warning,
                    }],
                }
            } else if !engine.contains(formula_id) {
                crate::formula::FormulaResult {
                    value: FormulaValue::Null,
                    diagnostics: vec![crate::formula::FormulaDiagnostic {
                        code: "unknown_formula".into(),
                        message: format!(
                            "No formula named '{formula_id}' is defined for this note."
                        ),
                        severity: FormulaSeverity::Warning,
                    }],
                }
            } else {
                let mut result = engine.evaluate_property(formula_id, data);
                // A limit names the row and formula that hit it (D134).
                for diagnostic in &mut result.diagnostics {
                    if matches!(diagnostic.code.as_str(), "scan_limit" | "formula_depth") {
                        diagnostic.message = format!(
                            "{} (formula '{formula_id}' on '{}')",
                            diagnostic.message, data.entity_id
                        );
                    }
                }
                result
            };
            results.insert(formula_id.clone(), result);
        }
        Ok(results)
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

    /// Effective values for a block. Override conflicts stop inheritance; combining modes
    /// skip conflicted scopes and report their diagnostics.
    pub fn effective_properties(&self, block_id: &str) -> Result<Vec<EffectiveProperty>> {
        self.resolve_block_properties(block_id, false)
    }

    /// `local_only` answers what the block itself holds for combining fields (D103), since
    /// item edits must index that list and not the combined one.
    fn resolve_block_properties(
        &self,
        block_id: &str,
        local_only: bool,
    ) -> Result<Vec<EffectiveProperty>> {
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

        let IndexedPropertyData {
            mut parents,
            mut properties,
            mut schema,
            ..
        } = self.indexed_property_data(file_id)?;
        if local_only {
            parents.clear();
            schema.fields.retain(|_, field| field.merge != "override");
            properties.retain(|property| {
                property.block_id.as_deref() == Some(canonical_id.as_str())
                    && schema
                        .fields
                        .keys()
                        .any(|key| key.eq_ignore_ascii_case(&property.key))
            });
        }
        let mut resolved =
            resolve_index_effective_properties(Some(&canonical_id), &parents, &properties, &schema);
        if local_only {
            resolved.retain(|property| property.origin != PropertyOrigin::Default);
        }
        Ok(resolved)
    }

    fn indexed_property_data(&self, file_id: i64) -> Result<IndexedPropertyData> {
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
        let mut property_json = HashMap::new();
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
            let json_source = (block_id.clone(), key.to_lowercase(), origin.clone());
            let raw_json = json.clone();
            let catalog_unset = origin == "catalog" && json.as_deref() == Some(r#"{"unset":true}"#);
            let origin = match origin.as_str() {
                "frontmatter" => PropertyOrigin::Frontmatter,
                "line" => PropertyOrigin::Line,
                "span" => PropertyOrigin::Span,
                "catalog" => PropertyOrigin::Catalog,
                "virtual" => PropertyOrigin::Virtual,
                _ => continue,
            };
            let value_type = PropertyType::parse(&kind)
                .ok_or_else(|| Error::Catalog(format!("unknown indexed property type '{kind}'")))?;
            let value = if catalog_unset {
                json.as_deref()
                    .and_then(|value| serde_json::from_str(value).ok())
            } else {
                match value_type {
                    PropertyType::Number => number.map(Value::from),
                    PropertyType::Boolean => text
                        .as_deref()
                        .and_then(|value| value.parse::<bool>().ok())
                        .map(Value::Bool),
                    PropertyType::List | PropertyType::Link | PropertyType::Enum => json
                        .as_deref()
                        .and_then(|value| serde_json::from_str(value).ok())
                        .or_else(|| text.map(Value::String)),
                    _ => text.map(Value::String),
                }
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
            property_json.insert(json_source, raw_json);
        }
        drop(stmt);

        let mut schema = ResolvedSchema::default();
        let mut stmt = self.conn.prepare_cached(
            "SELECT key,value_type,object_value,items_json,relation_cardinality,merge_mode,storage,schema_id,default_json,placement,
                    enum_json,minimum,maximum,auto_link,canonicalize_aliases,widget,
                    formula,mirror,disambiguate_json,relation
             FROM field_rules WHERE file_id=?1",
        )?;
        let rows = stmt.query_map([file_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, Option<f64>>(11)?,
                row.get::<_, Option<f64>>(12)?,
                row.get::<_, bool>(13)?,
                row.get::<_, bool>(14)?,
                row.get::<_, Option<String>>(15)?,
                row.get::<_, Option<String>>(16)?,
                row.get::<_, Option<String>>(17)?,
                row.get::<_, String>(18)?,
                row.get::<_, bool>(19)?,
            ))
        })?;
        for row in rows {
            let (
                key,
                kind,
                inferred_type,
                items_json,
                relation_cardinality,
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
                disambiguate_json,
                relation,
            ) = row?;
            let value_type = PropertyType::parse(&kind)
                .ok_or_else(|| Error::Catalog(format!("unknown indexed property type '{kind}'")))?;
            schema.fields.insert(
                key.clone(),
                FieldSchema {
                    value_type: (!inferred_type).then_some(value_type),
                    items: items_json
                        .as_deref()
                        .map(serde_json::from_str)
                        .transpose()
                        .map_err(|error| Error::Catalog(error.to_string()))?,
                    relation_cardinality: parse_relation_cardinality(relation_cardinality)?,
                    enum_values: serde_json::from_str(&enum_json)
                        .map_err(|error| Error::Catalog(error.to_string()))?,
                    enum_declared: enum_json != "[]",
                    const_value: None,
                    minimum,
                    maximum,
                    exclusive_minimum: None,
                    exclusive_maximum: None,
                    min_length: None,
                    max_length: None,
                    pattern: None,
                    format: None,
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
                    disambiguate_by: serde_json::from_str(&disambiguate_json)
                        .map_err(|error| Error::Catalog(error.to_string()))?,
                    relation,
                    formula,
                    prompt: false,
                },
            );
            if let Some(source) = source {
                schema.field_sources.insert(key, source);
            }
        }
        Ok(IndexedPropertyData {
            parents,
            properties,
            schema,
            property_json,
        })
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
                "SELECT id,size,modified,hash FROM files WHERE path=?1",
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
            "SELECT key,value_type,items_json,relation_cardinality,enum_json,minimum,maximum,storage,placement,widget,
                    required,prompt,(formula IS NOT NULL)
             FROM field_rules WHERE file_id=?1 ORDER BY display_order,key COLLATE NOCASE,key",
        )?;
        let fields = stmt
            .query_map([file_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<f64>>(5)?,
                    row.get::<_, Option<f64>>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, Option<String>>(9)?,
                    row.get::<_, bool>(10)?,
                    row.get::<_, bool>(11)?,
                    row.get::<_, bool>(12)?,
                ))
            })?
            .map(|row| {
                let (
                    key,
                    kind,
                    items_json,
                    relation_cardinality,
                    enum_json,
                    minimum,
                    maximum,
                    storage,
                    placement,
                    widget,
                    required,
                    prompt,
                    computed,
                ) = row?;
                Ok(InspectorField {
                    key,
                    value_type: PropertyType::parse(&kind)
                        .ok_or_else(|| Error::Catalog(format!("unknown property type '{kind}'")))?,
                    items: items_json
                        .as_deref()
                        .map(serde_json::from_str)
                        .transpose()
                        .map_err(|error| Error::Catalog(error.to_string()))?,
                    relation_cardinality: parse_relation_cardinality(relation_cardinality)?,
                    enum_values: serde_json::from_str(&enum_json)
                        .map_err(|error| Error::Catalog(error.to_string()))?,
                    minimum,
                    maximum,
                    storage,
                    placement,
                    widget,
                    required,
                    prompt,
                    computed,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT code,message,schema_id,key,span_start,span_end FROM metadata_diagnostics
             WHERE file_id=?1 AND (schema_id IS NOT NULL OR key IS NOT NULL
               OR code IN ('ambiguous_link','alias_collision','unresolved_alias'))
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
        let mut status_stmt = self.conn.prepare_cached(
            "SELECT character,label,counts FROM task_statuses ORDER BY character",
        )?;
        let task_statuses = status_stmt
            .query_map([], |row| {
                let counts = match row.get::<_, String>(2)?.as_str() {
                    "complete" => crate::metadata::TaskStatusCounts::Complete,
                    "excluded" => crate::metadata::TaskStatusCounts::Excluded,
                    _ => crate::metadata::TaskStatusCounts::Open,
                };
                Ok(crate::metadata::TaskStatusDefinition {
                    character: row.get(0)?,
                    label: row.get(1)?,
                    counts,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let local = match &target {
            crate::metadata::PropertyTarget::File => Vec::new(),
            crate::metadata::PropertyTarget::Block(block_id) => {
                self.resolve_block_properties(block_id, true)?
            }
        };

        Ok(crate::metadata::PropertyInspector {
            local,
            revision,
            target,
            breadcrumb,
            fields,
            properties,
            diagnostics,
            task_statuses,
            transitions: Vec::new(),
        })
    }

    pub fn property_inspector_with_context(
        &self,
        vault: &Vault,
        path: &str,
        line: Option<u32>,
        target: Option<crate::metadata::PropertyTarget>,
        today: &str,
    ) -> Result<crate::metadata::PropertyInspector> {
        let mut inspector = self.property_inspector(path, line, target)?;
        let file_id: i64 =
            self.conn
                .query_row("SELECT id FROM files WHERE path=?1", [path], |row| {
                    row.get(0)
                })?;
        let metrics = QueryMetrics {
            backlinks: self.backlink_metrics(vault)?,
            relations: self.relation_metrics(vault)?,
        };
        let derivations = crate::derivations::DerivationRegistry::load(vault.root());
        let known_rule_properties = self.known_rule_properties(vault, &derivations)?;
        let derived_fields = derivations
            .rules
            .iter()
            .flat_map(|rule| rule.set.keys())
            .collect::<HashSet<_>>();
        for field in &mut inspector.fields {
            if derived_fields.contains(&field.key) {
                field.computed = true;
            }
        }
        if matches!(inspector.target, crate::metadata::PropertyTarget::File) {
            self.add_virtual_relation_properties(
                path,
                &metrics.relations,
                &mut inspector.properties,
            );
        }
        self.add_relation_diagnostics(path, &metrics.relations, &mut inspector.properties);
        let request = QueryRequest {
            scope: QueryScope::Notes,
            filters: Vec::new(),
            formula_ids: Vec::new(),
            cursor: None,
            page_size: 1,
            today: today.to_string(),
            note: None,
        };
        let mut guard = EvalGuard::default();
        self.add_derived_properties(
            vault,
            file_id,
            path,
            match &inspector.target {
                crate::metadata::PropertyTarget::File => None,
                crate::metadata::PropertyTarget::Block(block_id) => Some(block_id),
            },
            &mut inspector.properties,
            DerivationContext {
                registry: &derivations,
                request: &request,
                metrics: &metrics,
                guard: &mut guard,
                exclude_shape_diagnostics: false,
                known_properties: known_rule_properties.as_ref(),
            },
        )?;
        let matched_schema_ids = {
            let mut stmt = self.conn.prepare_cached(
                "SELECT schema_id FROM schema_matches WHERE file_id=?1 ORDER BY ordinal",
            )?;
            stmt.query_map([file_id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let transition_declarations = crate::metadata::SchemaRegistry::load(vault.root())
            .map(|registry| registry.transitions_for_matches(&matched_schema_ids))?;
        if !transition_declarations.is_empty() {
            let mut root_properties = self.note_properties(file_id)?;
            self.add_virtual_relation_properties(path, &metrics.relations, &mut root_properties);
            self.add_relation_diagnostics(path, &metrics.relations, &mut root_properties);
            let mut transition_guard = EvalGuard::default();
            self.add_derived_properties(
                vault,
                file_id,
                path,
                None,
                &mut root_properties,
                DerivationContext {
                    registry: &derivations,
                    request: &request,
                    metrics: &metrics,
                    guard: &mut transition_guard,
                    exclude_shape_diagnostics: false,
                    known_properties: known_rule_properties.as_ref(),
                },
            )?;
            let mut transition_context = DerivationContext {
                registry: &derivations,
                request: &request,
                metrics: &metrics,
                guard: &mut transition_guard,
                exclude_shape_diagnostics: false,
                known_properties: known_rule_properties.as_ref(),
            };
            let roots = transition_declarations
                .iter()
                .flat_map(|(_, transition)| {
                    transition
                        .get("edges")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|edge| edge.get("guard").and_then(Value::as_str))
                        .filter_map(|guard| FormulaProgram::compile(guard).ok())
                })
                .collect::<Vec<_>>();
            let transition_data = self.formula_data(
                vault,
                file_id,
                path,
                None,
                &root_properties,
                &roots,
                &mut transition_context,
            )?;
            let mut guard_engine = FormulaEngine::default();
            for (schema_id, transition) in transition_declarations {
                let Some(field) = transition.get("field").and_then(Value::as_str) else {
                    continue;
                };
                let Some(edges) = transition.get("edges").and_then(Value::as_array) else {
                    continue;
                };
                for (ordinal, edge) in edges.iter().enumerate() {
                    let (Some(from), Some(to)) = (edge.get("from"), edge.get("to")) else {
                        continue;
                    };
                    let guard = edge
                        .get("guard")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let (enabled, disabled_reason) = if let Some(guard) = guard.as_deref() {
                        let formula_id = format!("__transition_guard_{ordinal}");
                        match guard_engine.insert(formula_id.clone(), guard) {
                            Err(error) => (false, Some(error.to_string())),
                            Ok(()) => match guard_engine.evaluate(&formula_id, &transition_data) {
                                Ok(result) if result.value == FormulaValue::Bool(true) => {
                                    (true, None)
                                }
                                Ok(result) if result.value == FormulaValue::Bool(false) => {
                                    (false, Some(format!("Condition is not met: {guard}")))
                                }
                                Ok(_) => (
                                    false,
                                    Some(
                                        "Condition cannot be evaluated from the current index."
                                            .into(),
                                    ),
                                ),
                                Err(error) => (false, Some(error.to_string())),
                            },
                        }
                    } else {
                        (true, None)
                    };
                    let require_input = edge
                        .get("require_input")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    inspector
                        .transitions
                        .push(crate::metadata::InspectorTransition {
                            schema_id: schema_id.clone(),
                            field: field.to_string(),
                            from: from.clone(),
                            to: to.clone(),
                            enabled,
                            guard,
                            disabled_reason,
                            require_input,
                        });
                }
            }
        }
        Ok(inspector)
    }

    pub fn effective_properties_with_context(
        &self,
        vault: &Vault,
        block_id: &str,
        today: &str,
    ) -> Result<Vec<EffectiveProperty>> {
        let location = self
            .block_location(block_id)?
            .ok_or_else(|| Error::BlockGone(format!("Block '{block_id}' is not indexed.")))?;
        let file_id: i64 = self.conn.query_row(
            "SELECT id FROM files WHERE path=?1",
            [&location.path],
            |row| row.get(0),
        )?;
        let mut properties = self.effective_properties(block_id)?;
        let metrics = QueryMetrics {
            backlinks: self.backlink_metrics(vault)?,
            relations: self.relation_metrics(vault)?,
        };
        self.add_relation_diagnostics(&location.path, &metrics.relations, &mut properties);
        let request = QueryRequest {
            scope: QueryScope::Blocks,
            filters: Vec::new(),
            formula_ids: Vec::new(),
            cursor: None,
            page_size: 1,
            today: today.to_string(),
            note: None,
        };
        let derivations = crate::derivations::DerivationRegistry::load(vault.root());
        let known_rule_properties = self.known_rule_properties(vault, &derivations)?;
        let mut guard = EvalGuard::default();
        self.add_derived_properties(
            vault,
            file_id,
            &location.path,
            Some(block_id),
            &mut properties,
            DerivationContext {
                registry: &derivations,
                request: &request,
                metrics: &metrics,
                guard: &mut guard,
                exclude_shape_diagnostics: false,
                known_properties: known_rule_properties.as_ref(),
            },
        )?;
        Ok(properties)
    }

    /// Returns the authored value at exactly one patch target, without following
    /// inheritance or exposing SQL to the caller.
    pub(crate) fn field_storage(&self, path: &str, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT r.storage FROM field_rules r JOIN files f ON f.id=r.file_id
                 WHERE f.path=?1 AND lower(r.key)=lower(?2)",
                params![path, key],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub(crate) fn field_placement(&self, path: &str, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT r.placement FROM field_rules r JOIN files f ON f.id=r.file_id
                 WHERE f.path=?1 AND lower(r.key)=lower(?2)",
                params![path, key],
                |row| row.get(0),
            )
            .optional()?
            .flatten())
    }

    pub(crate) fn direct_property_value(
        &self,
        path: &str,
        target: &crate::metadata::PropertyTarget,
        key: &str,
    ) -> Result<Option<Value>> {
        self.direct_property_value_with_storage(path, target, key, None)
    }

    pub(crate) fn direct_property_value_with_storage(
        &self,
        path: &str,
        target: &crate::metadata::PropertyTarget,
        key: &str,
        storage: Option<crate::metadata::PropertyStorage>,
    ) -> Result<Option<Value>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT p.value_type,p.value_text,p.value_num,p.value_json,p.conflict
             FROM properties p JOIN files f ON f.id=p.file_id
             WHERE f.path=?1 AND lower(p.key)=lower(?2)
               AND ((?3 IS NULL AND p.block_id IS NULL) OR p.block_id=?3)
               AND (?4 IS NULL OR
                    (?4=1 AND p.origin='catalog') OR
                    (?4=0 AND p.origin!='catalog'))
             ORDER BY p.property_id",
        )?;
        let block_id = match target {
            crate::metadata::PropertyTarget::File => None,
            crate::metadata::PropertyTarget::Block(block_id) => Some(block_id.as_str()),
        };
        let rows = stmt
            .query_map(
                params![
                    path,
                    key,
                    block_id,
                    storage
                        .map(|storage| i64::from(storage == crate::metadata::PropertyStorage::App))
                ],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<f64>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, bool>(4)?,
                    ))
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if rows.len() > 1 || (storage.is_none() && rows.first().is_some_and(|row| row.4)) {
            return Err(Error::UnsafePatch(format!(
                "property '{key}' has duplicate values in this scope"
            )));
        }
        let Some((value_type, text, number, json, _)) = rows.into_iter().next() else {
            return Ok(None);
        };
        let value_type = PropertyType::parse(&value_type)
            .ok_or_else(|| Error::Formula(format!("unknown property type {value_type}")))?;
        let value = match value_type {
            PropertyType::Number => number.map(Value::from),
            PropertyType::Boolean => text
                .as_deref()
                .and_then(|value| value.parse::<bool>().ok())
                .map(Value::Bool),
            PropertyType::List | PropertyType::Link => json
                .as_deref()
                .and_then(|value| serde_json::from_str(value).ok())
                .or_else(|| text.map(Value::String)),
            _ => text.map(Value::String),
        };
        Ok(value)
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

    pub(crate) fn indexed_note_revision(
        &self,
        path: &str,
    ) -> Result<Option<crate::note::Revision>> {
        Ok(self
            .conn
            .query_row(
                "SELECT size, modified, hash FROM files WHERE path = ?1",
                [path],
                |row| {
                    Ok(crate::note::Revision {
                        size: row.get::<_, i64>(0)? as u64,
                        mtime_ms: row.get::<_, Option<i64>>(1)?.map(|value| value as u64),
                        hash: row.get(2)?,
                    })
                },
            )
            .optional()?)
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

    /// Returns indexed schema, shape, and metadata diagnostics for the workspace Problems panel.
    pub fn workspace_metadata_problems(&self) -> Result<Vec<WorkspaceProblem>> {
        let mut stmt = self.conn.prepare(
            "SELECT f.path,d.code,d.severity,d.message,d.key
             FROM metadata_diagnostics d JOIN files f ON f.id=d.file_id
             ORDER BY f.path,d.diagnostic_id",
        )?;
        let rows = stmt.query_map([], |row| {
            let severity = match row.get::<_, String>(2)?.as_str() {
                "error" => Some(DiagnosticSeverity::Error),
                "warning" => Some(DiagnosticSeverity::Warning),
                "info" => Some(DiagnosticSeverity::Info),
                _ => None,
            };
            Ok(WorkspaceProblem {
                path: row.get(0)?,
                code: row.get(1)?,
                severity,
                message: row.get(3)?,
                key: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Counts notes with runtime derivation warnings. This is computed on request so
    /// failures stay attached to their note without being copied into the durable index.
    pub fn rule_failure_summaries(
        &self,
        vault: &Vault,
        today: &str,
    ) -> Result<Vec<crate::derivations::RuleFailureSummary>> {
        let registry = crate::derivations::DerivationRegistry::load(vault.root());
        if registry.rules.is_empty() {
            return Ok(Vec::new());
        }
        let locations = registry
            .rules
            .iter()
            .map(|rule| (rule.id.clone(), (rule.path.clone(), rule.line)))
            .collect::<BTreeMap<_, _>>();
        let metrics = QueryMetrics {
            backlinks: self.backlink_metrics(vault)?,
            relations: self.relation_metrics(vault)?,
        };
        let known_properties = self.known_rule_properties(vault, &registry)?;
        let mut failures = BTreeMap::<String, BTreeSet<String>>::new();
        let mut cursor = None;
        loop {
            let request = QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: Vec::new(),
                cursor: cursor.clone(),
                page_size: 1000,
                today: today.to_string(),
                note: None,
            };
            let page = self.query_with_context(
                vault,
                &request,
                &metrics,
                &registry,
                known_properties.as_ref(),
            )?;
            for row in page.rows {
                let note_rules = row
                    .properties
                    .iter()
                    .flat_map(|property| &property.diagnostics)
                    .filter(|diagnostic| {
                        diagnostic.severity == Some(crate::metadata::DiagnosticSeverity::Warning)
                    })
                    .filter_map(|diagnostic| diagnostic.source.as_deref())
                    .filter_map(|source| source.strip_prefix("rule:"))
                    .collect::<BTreeSet<_>>();
                for rule_id in note_rules {
                    failures
                        .entry(rule_id.to_string())
                        .or_default()
                        .insert(row.note.clone());
                }
            }
            let Some(next) = page.next_cursor else {
                break;
            };
            if next.is_empty() || cursor.as_deref() == Some(next.as_str()) {
                return Err(Error::InvalidQuery(
                    "derivation summary query did not advance its cursor".into(),
                ));
            }
            cursor = Some(next);
        }
        Ok(failures
            .into_iter()
            .filter_map(|(rule_id, notes)| {
                let (path, line) = locations.get(&rule_id)?;
                Some(crate::derivations::RuleFailureSummary {
                    rule_id,
                    path: path.clone(),
                    line: *line,
                    failed_notes: notes.len().min(u32::MAX as usize) as u32,
                })
            })
            .collect())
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

    /// Notes tagged `tag` or a tag nested under it (`scope` finds `scope/alpha`).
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

    fn alias_completion_label(&self, file_id: i64, title: &str) -> Result<String> {
        let fields = {
            let mut stmt = self.conn.prepare_cached(
                "SELECT disambiguate_json FROM field_rules
                 WHERE file_id=?1 AND value_type='link' ORDER BY display_order",
            )?;
            stmt.query_map([file_id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut keys = Vec::new();
        let mut seen_keys = HashSet::new();
        for json in fields {
            let field_keys = serde_json::from_str::<Vec<String>>(&json)
                .map_err(|error| Error::Catalog(error.to_string()))?;
            for key in field_keys {
                if seen_keys.insert(key.to_lowercase()) {
                    keys.push(key);
                }
            }
        }

        let mut values = Vec::new();
        for key in keys {
            let property = self
                .conn
                .query_row(
                    "SELECT value_type,value_text,value_num,value_json FROM properties
                     WHERE file_id=?1 AND block_id IS NULL AND key=?2 COLLATE NOCASE AND conflict=0
                     ORDER BY property_id DESC LIMIT 1",
                    params![file_id, key],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, Option<String>>(1)?,
                            row.get::<_, Option<f64>>(2)?,
                            row.get::<_, Option<String>>(3)?,
                        ))
                    },
                )
                .optional()?;
            let value = property.and_then(|(value_type, text, number, json)| {
                if value_type == "number" {
                    number
                        .and_then(serde_json::Number::from_f64)
                        .map(Value::Number)
                } else {
                    relation_property_value(&value_type, text, json)
                }
            });
            let value = match value {
                Some(value) => Some(value),
                None => self
                    .conn
                    .query_row(
                        "SELECT default_json FROM field_rules
                         WHERE file_id=?1 AND key=?2 COLLATE NOCASE AND default_json IS NOT NULL",
                        params![file_id, key],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
                    .map(|json| {
                        serde_json::from_str::<Value>(&json)
                            .map_err(|error| Error::Catalog(error.to_string()))
                    })
                    .transpose()?,
            };
            if let Some(value) = value {
                let value = match value {
                    Value::String(value) => value,
                    value => value.to_string(),
                };
                values.push(format!("{key}: {value}"));
            }
        }

        Ok(if values.is_empty() {
            title.to_string()
        } else {
            format!("{title} — {}", values.join(", "))
        })
    }

    /// Notes to offer while typing `[[query`: names and aliases containing the query, those
    /// that start with it first, then shorter names.
    pub fn suggest_links(&self, query: &str, limit: usize) -> Result<Vec<LinkSuggestion>> {
        let q = query.trim().to_lowercase();
        let pattern = format!("%{}%", like_escape(&q));
        let prefix = format!("{}%", like_escape(&q));
        let mut stmt = self.conn.prepare_cached(
            "SELECT suggestions.file_id,suggestions.path,suggestions.title,suggestions.alias,
                    suggestions.alias IS NOT NULL AND (
                      SELECT COUNT(DISTINCT other.file_id) FROM aliases other
                      WHERE other.key=suggestions.alias_key
                    )>1
             FROM (
               SELECT f.id AS file_id,f.path,f.title,NULL AS alias,f.title_key AS key,
                      NULL AS alias_key FROM files f
               WHERE f.title_key LIKE ?1 ESCAPE '\\'
               UNION ALL
               SELECT f.id AS file_id,f.path,f.title,a.alias,a.key,a.key AS alias_key
               FROM aliases a JOIN files f ON f.id = a.file_id
               WHERE a.key LIKE ?1 ESCAPE '\\'
             ) suggestions
             ORDER BY key LIKE ?2 ESCAPE '\\' DESC, length(key), key, path
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![pattern, prefix, limit as i64], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, bool>(4)?,
            ))
        })?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        rows.into_iter()
            .map(|(file_id, path, title, alias, colliding_alias)| {
                Ok(LinkSuggestion {
                    path,
                    title: title.clone(),
                    alias,
                    label: colliding_alias
                        .then(|| self.alias_completion_label(file_id, &title))
                        .transpose()?,
                })
            })
            .collect()
    }

    /// Ranks candidates against a note's declared link-field policy.
    pub fn suggest_links_for_note(
        &self,
        current_note: &str,
        field: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<LinkSuggestion>> {
        self.suggest_links_for_note_filtered(current_note, Some(field), query, limit, &[])
    }

    /// Filters a link field's candidates to its declared range, ranked by the field's
    /// `disambiguate_by` policy when it has one.
    pub fn suggest_links_in_range(
        &self,
        current_note: &str,
        field: &str,
        query: &str,
        limit: usize,
        range: &[String],
    ) -> Result<Vec<LinkSuggestion>> {
        self.suggest_links_for_note_filtered(current_note, Some(field), query, limit, range)
    }

    fn suggest_links_for_note_filtered(
        &self,
        current_note: &str,
        field: Option<&str>,
        query: &str,
        limit: usize,
        range: &[String],
    ) -> Result<Vec<LinkSuggestion>> {
        let file_id: i64 = self
            .conn
            .query_row(
                "SELECT id FROM files WHERE path=?1",
                [current_note],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| Error::NotANote(current_note.to_string()))?;
        let disambiguate: Option<String> = field
            .map(|field| {
                self.conn
                    .query_row(
                        "SELECT disambiguate_json FROM field_rules
                         WHERE file_id=?1 AND key=?2 COLLATE NOCASE AND value_type='link'",
                        params![file_id, field],
                        |row| row.get(0),
                    )
                    .optional()
            })
            .transpose()?
            .flatten();
        let keys = disambiguate
            .as_deref()
            .map(serde_json::from_str::<Vec<String>>)
            .transpose()
            .map_err(|error| Error::Catalog(error.to_string()))?
            .unwrap_or_default();
        if keys.is_empty() && range.is_empty() {
            return self.suggest_links(query, limit);
        }

        let normalized = query.trim().to_lowercase();
        let pattern = format!("%{}%", like_escape(&normalized));
        let prefix = format!("{}%", like_escape(&normalized));
        let mut arguments = vec![
            rusqlite::types::Value::Text(pattern),
            rusqlite::types::Value::Text(prefix),
            rusqlite::types::Value::Text(current_note.to_string()),
        ];
        let mut policy_terms = Vec::with_capacity(keys.len());
        for key in keys {
            let position = arguments.len() + 1;
            arguments.push(rusqlite::types::Value::Text(key));
            policy_terms.push(format!(
                "EXISTS(
                   SELECT 1 FROM properties candidate_value
                   JOIN properties current_value
                     ON current_value.file_id=current.id
                    AND current_value.block_id IS NULL
                    AND current_value.key=candidate_value.key COLLATE NOCASE
                   WHERE candidate_value.file_id=candidate.id
                     AND candidate_value.block_id IS NULL
                     AND candidate_value.key=?{position} COLLATE NOCASE
                     AND candidate_value.conflict=0 AND current_value.conflict=0
                     AND candidate_value.value_type=current_value.value_type
                     AND candidate_value.value_text IS current_value.value_text
                     AND candidate_value.value_num IS current_value.value_num
                     AND candidate_value.value_json IS current_value.value_json)"
            ));
        }
        let policy_match = if policy_terms.is_empty() {
            "1".to_string()
        } else {
            policy_terms.join(" AND ")
        };
        let policy_order = if policy_terms.is_empty() {
            String::new()
        } else {
            format!("CASE WHEN ({policy_match}) THEN 1 ELSE 0 END DESC,")
        };
        let range_filter = if range.is_empty() {
            String::new()
        } else {
            let mut positions = Vec::with_capacity(range.len());
            for schema in range {
                let position = arguments.len() + 1;
                arguments.push(rusqlite::types::Value::Text(schema.clone()));
                positions.push(format!("?{position}"));
            }
            format!(
                "WHERE EXISTS (
                   SELECT 1 FROM schema_matches candidate_schema
                   WHERE candidate_schema.file_id=candidate.id
                     AND candidate_schema.schema_id IN ({})
                 )",
                positions.join(",")
            )
        };
        let limit_position = arguments.len() + 1;
        arguments.push(rusqlite::types::Value::Integer(limit as i64));
        let sql = format!(
            "SELECT suggestions.file_id,suggestions.path,suggestions.title,suggestions.alias,
                    suggestions.alias IS NOT NULL AND (
                      SELECT COUNT(DISTINCT other.file_id) FROM aliases other
                      WHERE other.key=suggestions.alias_key
                    )>1
             FROM (
               SELECT f.id AS file_id,f.path,f.title,NULL AS alias,f.title_key AS key,
                      NULL AS alias_key FROM files f
               WHERE f.title_key LIKE ?1 ESCAPE '\\'
               UNION ALL
               SELECT f.id AS file_id,f.path,f.title,a.alias,a.key,a.key AS alias_key
               FROM aliases a JOIN files f ON f.id=a.file_id
               WHERE a.key LIKE ?1 ESCAPE '\\'
             ) suggestions
             JOIN files candidate ON candidate.path=suggestions.path
             JOIN files current ON current.path=?3
             {range_filter}
             ORDER BY {policy_order}
                      suggestions.key LIKE ?2 ESCAPE '\\' DESC,
                      length(suggestions.key),suggestions.key,suggestions.path
             LIMIT ?{limit_position}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(arguments.iter()), |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, bool>(4)?,
            ))
        })?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        rows.into_iter()
            .map(|(file_id, path, title, alias, colliding_alias)| {
                Ok(LinkSuggestion {
                    path,
                    title: title.clone(),
                    alias,
                    label: colliding_alias
                        .then(|| self.alias_completion_label(file_id, &title))
                        .transpose()?,
                })
            })
            .collect()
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

fn relation_link_targets(value: &Value) -> Vec<String> {
    match value {
        Value::String(raw) => {
            let target = raw.trim();
            let target = target
                .strip_prefix("[[")
                .and_then(|target| target.strip_suffix("]]"))
                .unwrap_or(target);
            let target = target.split('|').next().unwrap_or(target).trim();
            (!target.is_empty())
                .then(|| target.to_string())
                .into_iter()
                .collect()
        }
        Value::Array(values) => values.iter().flat_map(relation_link_targets).collect(),
        _ => Vec::new(),
    }
}

fn push_relation_diagnostic(
    relations: &mut RelationMetrics,
    edge: &RelationEdge,
    code: &str,
    message: String,
) {
    for origin in &edge.origins {
        relations
            .diagnostics
            .entry(origin.note.clone())
            .or_default()
            .push(RelationDiagnostic {
                key: origin.key.clone(),
                block_id: origin.block_id.clone(),
                code: code.to_string(),
                message: message.clone(),
                span: origin.span.clone(),
            });
    }
}

fn relation_reaches(adjacency: &HashMap<String, HashSet<String>>, from: &str, to: &str) -> bool {
    let mut pending = vec![from.to_string()];
    let mut visited = HashSet::new();
    while let Some(current) = pending.pop() {
        if !visited.insert(current.clone()) {
            continue;
        }
        if let Some(next) = adjacency.get(&current) {
            if next.contains(to) {
                return true;
            }
            pending.extend(next.iter().cloned());
        }
    }
    false
}

fn relation_tree_reachable(
    edges: &[crate::views::SavedViewEdge],
    predicate: &str,
    focus: &str,
    direction: &str,
    max_depth: u8,
) -> HashSet<String> {
    let mut reached = HashSet::from([focus.to_string()]);
    let mut pending = std::collections::VecDeque::from([(focus.to_string(), 0_u8)]);
    while let Some((current, depth)) = pending.pop_front() {
        if depth >= max_depth {
            continue;
        }
        for edge in edges.iter().filter(|edge| edge.predicate == predicate) {
            let neighbor = match direction {
                "outgoing" if edge.source == current => Some(edge.target.as_str()),
                "incoming" if edge.target == current => Some(edge.source.as_str()),
                _ => None,
            };
            if let Some(neighbor) = neighbor
                && reached.insert(neighbor.to_string())
            {
                pending.push_back((neighbor.to_string(), depth.saturating_add(1)));
            }
        }
    }
    reached
}

/// Whether a row passes a view's `where`. A filter stopped by the scan limit is an error:
/// dropping the row would show a partial view as if it were complete.
fn view_source_verdict(result: &crate::formula::FormulaResult, note: &str) -> Result<bool> {
    let limit = result.diagnostics.iter().find(|d| d.code == "scan_limit");
    if let (FormulaValue::Null, Some(limit)) = (&result.value, limit) {
        return Err(Error::InvalidQuery(format!(
            "this view's `where` failed on '{note}', so no rows are shown: {}",
            limit.message
        )));
    }
    Ok(result.value == FormulaValue::Bool(true))
}

fn saved_view_field_value(row: &QueryRow, field: &str) -> Option<Value> {
    row.properties
        .iter()
        .find(|property| property.key.eq_ignore_ascii_case(field))
        .and_then(|property| property.value.clone())
        .or_else(|| {
            row.formulas
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(field))
                .and_then(|(_, result)| formula_value_as_json(&result.value))
        })
}

fn saved_view_spec_field_value(
    row: &QueryRow,
    field: &crate::views::SavedViewField,
) -> Option<Value> {
    match field {
        crate::views::SavedViewField::Property(key) => saved_view_field_value(row, key),
        crate::views::SavedViewField::File { file } => match file {
            crate::views::IntrinsicFileField::Name => {
                Some(Value::String(note_name_for_path(&row.note)))
            }
            crate::views::IntrinsicFileField::Path => Some(Value::String(row.note.clone())),
            crate::views::IntrinsicFileField::Modified => {
                row.modified.map(|modified| Value::Number(modified.into()))
            }
        },
    }
}

fn formula_properties(properties: &[EffectiveProperty]) -> BTreeMap<String, FormulaValue> {
    properties
        .iter()
        .map(|property| {
            let value = property.value.as_ref().map(FormulaValue::from_json);
            (property.key.clone(), value.unwrap_or(FormulaValue::Null))
        })
        .collect()
}

/// A formula shares the derived tier with rules, and fills a missing value or schema default.
fn merge_formula_property(properties: &mut Vec<EffectiveProperty>, formula: EffectiveProperty) {
    let formula_value = formula.value.clone();
    let formula_key = formula.key.clone();
    match properties
        .iter_mut()
        .find(|property| property.key.eq_ignore_ascii_case(&formula.key))
    {
        Some(existing) if existing.origin == PropertyOrigin::Default => *existing = formula,
        Some(existing)
            if existing.origin == PropertyOrigin::Virtual
                && existing
                    .source
                    .as_deref()
                    .is_some_and(|source| source.starts_with("rule:")) =>
        {
            if existing
                .value
                .as_ref()
                .is_some_and(|value| Some(value) != formula_value.as_ref())
            {
                existing.value = None;
                existing.conflicted = true;
                existing.diagnostics.push(crate::metadata::MetadataDiagnostic {
                    code: "derived_conflict".into(),
                    message: format!(
                        "More than one derivation produces a different value for '{formula_key}'."
                    ),
                    block_id: existing.source_block_id.clone(),
                    span: None,
                    source: existing.source.clone(),
                    severity: Some(crate::metadata::DiagnosticSeverity::Error),
                });
            } else if existing.value.is_none() && !existing.conflicted {
                existing.value = formula.value;
                existing.value_type = formula.value_type;
                existing.source = Some("formula".into());
            }
        }
        Some(_) => {}
        None => properties.push(formula),
    }
}

fn formula_value_as_json(value: &FormulaValue) -> Option<Value> {
    match value {
        FormulaValue::Null => Some(Value::Null),
        FormulaValue::Bool(value) => Some(Value::Bool(*value)),
        FormulaValue::Number(value) => serde_json::Number::from_f64(*value).map(Value::Number),
        FormulaValue::Text(value) | FormulaValue::Date(value) => Some(Value::String(value.clone())),
        FormulaValue::List(values) => Some(Value::Array(
            values
                .iter()
                .map(|value| formula_value_as_json(value).unwrap_or(Value::Null))
                .collect(),
        )),
    }
}

fn compare_saved_view_rows(
    left: &QueryRow,
    right: &QueryRow,
    sort: &[crate::views::SavedViewSort],
) -> std::cmp::Ordering {
    for selector in sort {
        let target = selector.target();
        let left_value = saved_view_spec_field_value(left, &target);
        let right_value = saved_view_spec_field_value(right, &target);
        let (ordering, missing_modified) = match &selector.field {
            crate::views::SavedViewField::File {
                file: crate::views::IntrinsicFileField::Name,
            } => (
                normalized_file_name(&left.note).cmp(&normalized_file_name(&right.note)),
                false,
            ),
            crate::views::SavedViewField::File {
                file: crate::views::IntrinsicFileField::Path,
            } => (left.note.cmp(&right.note), false),
            crate::views::SavedViewField::File {
                file: crate::views::IntrinsicFileField::Modified,
            } => {
                let ordering = match (left.modified, right.modified) {
                    (None, None) => std::cmp::Ordering::Equal,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (Some(left), Some(right)) => left.cmp(&right),
                };
                (
                    ordering,
                    left.modified.is_none() || right.modified.is_none(),
                )
            }
            crate::views::SavedViewField::Property(_) => (
                compare_saved_view_values(left_value.as_ref(), right_value.as_ref()),
                false,
            ),
        };
        let ordering = match (selector.dir(), missing_modified) {
            (_, true) => ordering,
            (crate::views::SavedViewSortDirection::Asc, false) => ordering,
            (crate::views::SavedViewSortDirection::Desc, false) => ordering.reverse(),
        };
        if !ordering.is_eq() {
            return ordering;
        }
    }
    left.entity_id.cmp(&right.entity_id)
}

fn normalized_file_name(path: &str) -> String {
    note_name_for_path(path)
        .nfc()
        .flat_map(char::to_lowercase)
        .collect()
}

fn note_name_for_path(path: &str) -> String {
    note_title_for_path(path.rsplit('/').next().unwrap_or(path))
}

fn compare_saved_view_values(left: Option<&Value>, right: Option<&Value>) -> std::cmp::Ordering {
    match (left, right) {
        (None, None) | (Some(Value::Null), Some(Value::Null)) => std::cmp::Ordering::Equal,
        (None, Some(_)) | (Some(Value::Null), Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) | (Some(_), Some(Value::Null)) => std::cmp::Ordering::Greater,
        (Some(Value::Bool(left)), Some(Value::Bool(right))) => left.cmp(right),
        (Some(Value::Number(left)), Some(Value::Number(right))) => left
            .as_f64()
            .zip(right.as_f64())
            .and_then(|(left, right)| left.partial_cmp(&right))
            .unwrap_or(std::cmp::Ordering::Equal),
        (Some(Value::String(left)), Some(Value::String(right))) => left.cmp(right),
        (Some(left), Some(right)) => left.to_string().cmp(&right.to_string()),
    }
}

fn note_title_for_path(path: &str) -> String {
    path.strip_suffix(".md")
        .or_else(|| path.strip_suffix(".MD"))
        .unwrap_or(path)
        .to_string()
}

/// JSON equality that treats `3` and `3.0` as the same number: YAML and the UI do not
/// agree on whether a whole number is written as an integer or a float.
fn json_values_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => left
            .as_f64()
            .zip(right.as_f64())
            .is_some_and(|(left, right)| left == right),
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| json_values_equal(left, right))
        }
        _ => left == right,
    }
}

fn validate_query_request(request: &QueryRequest) -> Result<()> {
    if request.page_size == 0 || request.page_size > 1000 {
        return Err(Error::InvalidQuery(
            "query page size must be between 1 and 1,000".into(),
        ));
    }
    if request.filters.len() > 32 || request.formula_ids.len() > 32 {
        return Err(Error::InvalidQuery(
            "query supports at most 32 filters and formulas".into(),
        ));
    }
    if request.filters.iter().any(|filter| {
        filter.property.is_empty()
            || filter.property.len() > 256
            || matches!(
                filter.operator,
                QueryOperator::IsNull | QueryOperator::IsNotNull
            ) != filter.value.is_none()
    }) {
        return Err(Error::InvalidQuery("query filter is invalid".into()));
    }
    Ok(())
}

fn query_filters_match(filters: &[QueryFilter], properties: &[EffectiveProperty]) -> bool {
    filters.iter().all(|filter| {
        let found = properties
            .iter()
            .find(|property| property.key.eq_ignore_ascii_case(&filter.property))
            .and_then(|property| property.value.as_ref());
        match filter.operator {
            QueryOperator::IsNull => found.is_none_or(Value::is_null),
            QueryOperator::IsNotNull => found.is_some_and(|value| !value.is_null()),
            QueryOperator::Contains => {
                let (Some(actual), Some(expected)) = (found, filter.value.as_ref()) else {
                    return false;
                };
                match actual {
                    Value::Array(values) => values
                        .iter()
                        .any(|value| json_values_equal(value, expected)),
                    Value::String(actual) => expected
                        .as_str()
                        .is_some_and(|expected| actual.contains(expected)),
                    _ => false,
                }
            }
            operator => {
                let (Some(actual), Some(expected)) = (found, filter.value.as_ref()) else {
                    return false;
                };
                match operator {
                    QueryOperator::Equal => json_values_equal(actual, expected),
                    QueryOperator::NotEqual => !json_values_equal(actual, expected),
                    QueryOperator::Less
                    | QueryOperator::LessEqual
                    | QueryOperator::Greater
                    | QueryOperator::GreaterEqual => {
                        let ordering = match (actual, expected) {
                            (Value::Number(a), Value::Number(b)) => a
                                .as_f64()
                                .zip(b.as_f64())
                                .and_then(|(a, b)| a.partial_cmp(&b)),
                            (Value::String(a), Value::String(b)) => Some(a.cmp(b)),
                            _ => None,
                        };
                        let Some(ordering) = ordering else {
                            return false;
                        };
                        match operator {
                            QueryOperator::Less => ordering.is_lt(),
                            QueryOperator::LessEqual => !ordering.is_gt(),
                            QueryOperator::Greater => ordering.is_gt(),
                            QueryOperator::GreaterEqual => !ordering.is_lt(),
                            _ => false,
                        }
                    }
                    QueryOperator::Contains | QueryOperator::IsNull | QueryOperator::IsNotNull => {
                        false
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ValidationReport {
    pub diagnostics: Vec<WorkspaceProblem>,
}

/// Validates the vault with the same parser, schema, predicate, and catalog paths used by
/// the app. All index work is transient and the catalog is opened read-only.
pub fn validate_vault(vault: &Vault) -> Result<ValidationReport> {
    fn serialized_code<T: Serialize>(value: T) -> String {
        serde_json::to_value(value)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_else(|| "validation".into())
    }

    fn diagnostic_problem(diagnostic: Diagnostic) -> WorkspaceProblem {
        WorkspaceProblem {
            path: diagnostic.path,
            code: serialized_code(diagnostic.kind),
            message: diagnostic.message,
            severity: Some(DiagnosticSeverity::Warning),
            key: None,
        }
    }

    let catalog = Catalog::open_read_only(vault.root())?;
    let mut index = Index::open_in_memory()?;
    index.sync_with_catalog(vault, &catalog)?;
    let reader = index.reader()?;
    let duplicate_schema_ids = catalog.observe_schema_versions()?;
    let mut diagnostics = vault
        .diagnostics()
        .into_iter()
        .map(diagnostic_problem)
        .chain(reader.diagnostics()?.into_iter().map(diagnostic_problem))
        .collect::<Vec<_>>();
    diagnostics.extend(reader.workspace_metadata_problems()?);

    for diagnostic in SchemaRegistry::load(vault.root())?.diagnostics {
        diagnostics.push(WorkspaceProblem {
            path: ".notes-app/schemas".into(),
            code: diagnostic.code.clone(),
            message: diagnostic.message,
            severity: Some(if diagnostic.code.ends_with("_info") {
                DiagnosticSeverity::Info
            } else {
                DiagnosticSeverity::Warning
            }),
            key: diagnostic.key,
        });
    }
    for schema_id in duplicate_schema_ids {
        diagnostics.push(WorkspaceProblem {
            path: ".notes-app/schemas".into(),
            code: "duplicate_schema_id".into(),
            message: format!("More than one schema file declares '{schema_id}'."),
            severity: Some(DiagnosticSeverity::Error),
            key: Some(schema_id),
        });
    }

    let predicates = crate::predicates::PredicateRegistry::load(vault.root())
        .map_err(|error| Error::Catalog(error.to_string()))?;
    for diagnostic in predicates.diagnostics {
        diagnostics.push(WorkspaceProblem {
            path: ".notes-app/predicates.json".into(),
            code: diagnostic.code.clone(),
            message: diagnostic.message,
            severity: Some(if diagnostic.code.ends_with("_info") {
                DiagnosticSeverity::Info
            } else {
                DiagnosticSeverity::Warning
            }),
            key: diagnostic.predicate,
        });
    }

    for (path, problems) in reader.relation_metrics(vault)?.diagnostics {
        diagnostics.extend(problems.into_iter().map(|diagnostic| WorkspaceProblem {
            path: path.clone(),
            code: diagnostic.code,
            message: diagnostic.message,
            severity: Some(DiagnosticSeverity::Warning),
            key: Some(diagnostic.key),
        }));
    }

    diagnostics.sort_by(|a, b| {
        (
            &a.path,
            &a.code,
            &a.key,
            &a.message,
            a.severity.map(serialized_code),
        )
            .cmp(&(
                &b.path,
                &b.code,
                &b.key,
                &b.message,
                b.severity.map(serialized_code),
            ))
    });
    diagnostics.dedup();
    Ok(ValidationReport { diagnostics })
}
