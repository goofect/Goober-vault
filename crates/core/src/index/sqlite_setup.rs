//! SQLite version rule (INV-IDX-02), storage-location checks and the index schema.

use super::*;

pub(super) fn parse_relation_cardinality(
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

pub(super) fn sqlite_version_is_supported(version: i32) -> bool {
    // INV-IDX-02: at least 3.54.1 (target 3.55.0). 3.54.0, every 3.52 release and anything
    // older are refused. SQLite encodes its version as major * 1_000_000 + minor * 1_000 + patch.
    version >= 3_054_001
}

pub(super) fn check_sqlite_version(version: i32, label: &str) -> Result<()> {
    if sqlite_version_is_supported(version) {
        Ok(())
    } else {
        Err(Error::UnsupportedSqliteVersion(label.to_owned()))
    }
}

pub fn ensure_supported_sqlite_version() -> Result<()> {
    check_sqlite_version(rusqlite::version_number(), rusqlite::version())
}

pub(super) fn resolve_storage_path(path: &Path) -> (PathBuf, PathBuf, bool) {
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

pub(super) const SCHEMA: &str = "
CREATE TABLE files(
  fts_rowid INTEGER PRIMARY KEY,   -- internal: the row id of this note in note_fts, never an identity
  file_id TEXT NOT NULL UNIQUE,    -- the note's identity: its catalog note id, or a session-only id; kept across renames
  path TEXT NOT NULL UNIQUE,       -- its current location
  path_fold TEXT GENERATED ALWAYS AS (lower(path)) STORED, -- non-UNIQUE: POSIX case collisions index and get a diagnostic from the walk
  revision INTEGER NOT NULL,       -- counts the content changes this index has seen
  line_ending TEXT NOT NULL CHECK(line_ending IN ('lf','crlf','cr','mixed')),
  size INTEGER NOT NULL,
  modified INTEGER,
  content_hash TEXT NOT NULL,      -- BLAKE3 of the bytes indexed
  title TEXT NOT NULL,
  title_key TEXT NOT NULL,         -- title in lower case, for lookups
  lossy INTEGER NOT NULL DEFAULT 0,
  frontmatter_raw TEXT,            -- exact YAML text: the authority
  frontmatter_json TEXT            -- the same data as a JSON tree, NULL if the YAML is invalid
);
CREATE INDEX idx_files_path_fold ON files(path_fold);
CREATE TABLE blocks(
  block_id TEXT PRIMARY KEY,      -- durable identity minted in the vault catalog
  file_id TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  parent_id TEXT,
  ordinal INTEGER NOT NULL,        -- location
  kind TEXT NOT NULL CHECK(kind IN ('heading','paragraph','list_item','list','task','quote','callout','table','code','html','rule','math','footnote')),
  task_status TEXT,
  task_counts TEXT CHECK(task_counts IS NULL OR task_counts IN ('open','complete','excluded')),
  heading_level INTEGER CHECK(heading_level IS NULL OR heading_level BETWEEN 1 AND 6),
  line_start INTEGER NOT NULL,     -- location (1-based, inclusive)
  line_end INTEGER NOT NULL,
  byte_start INTEGER NOT NULL CHECK(byte_start>=0),  -- location: exact source range, end exclusive,
  byte_end INTEGER NOT NULL CHECK(byte_end>=byte_start), --   valid for the text in files.content_hash only
  authored_anchor TEXT,                     -- identity: an authored ^id, or NULL
  anchor_status TEXT,              -- 'primary' | 'duplicate' | NULL
  heading_path TEXT,               -- generated location for headings, e.g. 'Intro#Details'
  match_own TEXT NOT NULL DEFAULT '',   -- matching: type and own text, to carry IDs across the next change
  match_span INTEGER NOT NULL DEFAULT 1, -- matching: blocks in this block's section or item, itself included
  identity_key TEXT,               -- matching: the block's fingerprint in this revision
  UNIQUE(file_id, ordinal),
  UNIQUE(file_id, block_id),
  FOREIGN KEY(file_id, parent_id) REFERENCES blocks(file_id, block_id)
    ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
  CHECK(parent_id IS NULL OR parent_id<>block_id)
);
CREATE TRIGGER trg_blocks_no_file_id_collision BEFORE INSERT ON blocks
BEGIN
  SELECT RAISE(ABORT,'block_id collides with existing file_id')
  WHERE EXISTS(SELECT 1 FROM files WHERE file_id=NEW.block_id);
END;
CREATE TRIGGER trg_files_no_block_id_collision BEFORE INSERT ON files
BEGIN
  SELECT RAISE(ABORT,'file_id collides with existing block_id')
  WHERE EXISTS(SELECT 1 FROM blocks WHERE block_id=NEW.file_id);
END;
CREATE TRIGGER trg_blocks_no_cycle_insert BEFORE INSERT ON blocks
WHEN NEW.parent_id IS NOT NULL
BEGIN
  SELECT RAISE(ABORT,'cycle detected in blocks.parent_id')
  WHERE EXISTS(
    WITH RECURSIVE anc(id) AS (
      SELECT NEW.parent_id
      UNION
      SELECT b.parent_id FROM blocks b JOIN anc ON b.block_id=anc.id WHERE b.parent_id IS NOT NULL
    ) SELECT 1 FROM anc WHERE id=NEW.block_id);
END;
CREATE TRIGGER trg_blocks_no_cycle_update BEFORE UPDATE OF parent_id ON blocks
WHEN NEW.parent_id IS NOT NULL
BEGIN
  SELECT RAISE(ABORT,'cycle detected in blocks.parent_id')
  WHERE EXISTS(
    WITH RECURSIVE anc(id) AS (
      SELECT NEW.parent_id
      UNION
      SELECT b.parent_id FROM blocks b JOIN anc ON b.block_id=anc.id WHERE b.parent_id IS NOT NULL
    ) SELECT 1 FROM anc WHERE id=NEW.block_id);
END;
CREATE INDEX blocks_by_anchor ON blocks(file_id, authored_anchor COLLATE NOCASE) WHERE authored_anchor IS NOT NULL;
CREATE INDEX blocks_by_parent ON blocks(parent_id);
CREATE TABLE scopes(
  scope_id TEXT PRIMARY KEY,       -- a file's scope is its file_id; a block's is its block_id
  file_id TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  scope_kind TEXT NOT NULL CHECK(scope_kind IN ('file','block')),
  UNIQUE(file_id, scope_id)
);
CREATE TRIGGER trg_files_scope_ins AFTER INSERT ON files
BEGIN
  INSERT INTO scopes(scope_id,file_id,scope_kind) VALUES(NEW.file_id,NEW.file_id,'file');
END;
CREATE TRIGGER trg_blocks_scope_ins AFTER INSERT ON blocks
BEGIN
  INSERT INTO scopes(scope_id,file_id,scope_kind) VALUES(NEW.block_id,NEW.file_id,'block');
END;
CREATE TRIGGER trg_blocks_scope_del AFTER DELETE ON blocks
BEGIN
  DELETE FROM scopes WHERE scope_id=OLD.block_id;
END;
CREATE TABLE block_aliases(alias_id TEXT PRIMARY KEY, canonical_id TEXT NOT NULL);
CREATE VIEW block_resolution AS
  SELECT block_id AS ref_id, block_id, file_id FROM blocks
  UNION ALL SELECT a.alias_id, b.block_id, b.file_id FROM block_aliases a JOIN blocks b ON b.block_id=a.canonical_id;
CREATE TABLE links(
  link_id INTEGER PRIMARY KEY AUTOINCREMENT,
  source_file_id TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  source_block_id TEXT REFERENCES blocks(block_id) ON DELETE CASCADE,
  target_raw TEXT NOT NULL,
  target_file_id TEXT REFERENCES files(file_id) ON DELETE SET NULL, -- the note the target names now, NULL for none
  target_anchor TEXT,              -- the part after '#', as written
  is_embed INTEGER NOT NULL DEFAULT 0 CHECK(is_embed IN (0,1)),
  kind TEXT NOT NULL,
  line INTEGER NOT NULL,
  wiki INTEGER NOT NULL CHECK(wiki IN (0,1)),
  byte_start INTEGER,
  byte_end INTEGER,
  CHECK((byte_start IS NULL)=(byte_end IS NULL))
);
CREATE INDEX idx_links_source ON links(source_file_id);
CREATE INDEX idx_links_target ON links(target_file_id);
CREATE INDEX links_by_target_raw ON links(target_raw);
CREATE TABLE properties(
  prop_id INTEGER PRIMARY KEY,
  file_id TEXT NOT NULL,
  scope_id TEXT NOT NULL,          -- the note's file_id, or a block_id in that note
  key TEXT NOT NULL,
  origin TEXT NOT NULL CHECK(origin IN ('frontmatter','line','span','catalog')),
  value_type TEXT NOT NULL CHECK(value_type IN ('text','number','boolean','date','datetime','link','enum','list','unset')),
  value_text TEXT,
  value_num REAL,
  value_int INTEGER,               -- integers beyond 2^53, never beside value_num
  catalog_heads TEXT,              -- catalog head ids behind a catalog-origin value
  value_json TEXT CHECK(value_json IS NULL OR json_valid(value_json)),
  byte_start INTEGER,
  byte_end INTEGER,
  conflict INTEGER NOT NULL DEFAULT 0 CHECK(conflict IN (0,1)),
  conflict_kind TEXT CHECK(conflict_kind IS NULL OR conflict_kind IN ('duplicate','storage','catalog_heads')),
  CHECK((conflict=1)=(conflict_kind IS NOT NULL)),
  CHECK((byte_start IS NULL)=(byte_end IS NULL)),
  CHECK(origin<>'catalog' OR byte_start IS NULL),
  CHECK(value_type<>'unset' OR (value_text IS NULL AND value_num IS NULL AND value_int IS NULL)),
  CHECK(value_type<>'number' OR NOT (value_num IS NOT NULL AND value_int IS NOT NULL)),
  FOREIGN KEY(file_id, scope_id) REFERENCES scopes(file_id, scope_id) ON DELETE CASCADE
);
CREATE INDEX idx_properties_scope_key ON properties(file_id,scope_id,key);
CREATE INDEX properties_by_scope ON properties(scope_id,key);
CREATE INDEX properties_by_file_id ON properties(file_id,prop_id);
CREATE TABLE field_rules(
  file_id TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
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
  file_id TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  schema_id TEXT NOT NULL,
  ordinal INTEGER NOT NULL,
  PRIMARY KEY(file_id,schema_id)
) WITHOUT ROWID;
CREATE INDEX schema_matches_by_id ON schema_matches(schema_id,file_id);
CREATE TABLE schema_bindings(
  file_id TEXT PRIMARY KEY REFERENCES files(file_id) ON DELETE CASCADE,
  children_predicate TEXT
) WITHOUT ROWID;
CREATE TABLE diagnostics(
  diag_id INTEGER PRIMARY KEY AUTOINCREMENT,
  file_id TEXT REFERENCES files(file_id) ON DELETE CASCADE,
  scope_id TEXT,
  severity TEXT NOT NULL CHECK(severity IN ('error','warning','info')),
  code TEXT NOT NULL,
  message TEXT NOT NULL,
  source_tag TEXT NOT NULL CHECK(source_tag IN ('file','metadata')),
  property_id INTEGER,             -- live-only: property row behind a diagnostic
  schema_id TEXT,                  -- live-only: schema behind a metadata diagnostic
  key TEXT,                        -- live-only: property key behind a diagnostic
  byte_start INTEGER,
  byte_end INTEGER,
  CHECK((byte_start IS NULL)=(byte_end IS NULL))
);
CREATE INDEX diagnostics_by_file ON diagnostics(file_id,source_tag);
CREATE INDEX diagnostics_by_code ON diagnostics(code);
CREATE TABLE metadata_state(key TEXT PRIMARY KEY,value TEXT NOT NULL) WITHOUT ROWID;
CREATE VIEW block_ancestry AS
  WITH RECURSIVE walk(block_id,ancestor_id,depth) AS (
    SELECT block_id,block_id,0 FROM blocks
    UNION ALL
    SELECT w.block_id,b.parent_id,w.depth+1 FROM walk w JOIN blocks b ON b.block_id=w.ancestor_id
      WHERE b.parent_id IS NOT NULL AND w.depth<128
  ) SELECT block_id,ancestor_id,depth FROM walk;
CREATE VIEW property_candidates AS
  WITH candidates AS (
    SELECT b.file_id,a.block_id AS scope_id,p.scope_id AS source_scope_id,p.key,p.prop_id,a.depth
      FROM block_ancestry a JOIN blocks b ON b.block_id=a.block_id
      JOIN properties p ON p.scope_id=a.ancestor_id
    UNION ALL
    SELECT b.file_id,b.block_id,p.scope_id AS source_scope_id,p.key,p.prop_id,
           1+(SELECT MAX(x.depth) FROM block_ancestry x WHERE x.block_id=b.block_id)
      FROM blocks b JOIN properties p ON p.file_id=b.file_id AND p.scope_id=b.file_id
  )
  SELECT file_id,scope_id,source_scope_id,
         FIRST_VALUE(key) OVER(
           PARTITION BY file_id,scope_id,key COLLATE NOCASE ORDER BY prop_id
         ) AS key,
         prop_id,depth
    FROM candidates;
CREATE VIEW scope_property_states AS
  WITH grouped AS (
    SELECT c.file_id,c.scope_id,c.key,c.source_scope_id,c.depth,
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
           COALESCE(MIN(CASE WHEN p.origin='catalog' THEN p.prop_id END),MIN(p.prop_id)) AS prop_id
      FROM property_candidates c
      JOIN properties p ON p.prop_id=c.prop_id
      LEFT JOIN field_rules fr ON fr.file_id=c.file_id AND fr.key=c.key COLLATE NOCASE
     GROUP BY c.file_id,c.scope_id,c.key COLLATE NOCASE,c.source_scope_id,c.depth,
              COALESCE(fr.merge_mode,'override'),COALESCE(fr.storage,'markdown'),
              fr.value_type,fr.object_value
  )
  SELECT g.file_id,g.scope_id,g.key,g.source_scope_id,g.depth,g.merge_mode,g.storage,
         g.declared_type,g.entry_count,g.property_conflict,g.storage_conflict,g.unset_value,
         p.prop_id,p.value_type,p.value_text,p.value_num,p.value_int,
         p.value_json,p.origin,
         p.value_type IN ('text','enum') AND COALESCE(p.value_text,'')=''
           AND p.value_num IS NULL AND p.value_int IS NULL
           AND COALESCE(p.value_json,'null')='null' AS empty_value,
         CASE WHEN g.storage_conflict=1 THEN 'storage_conflict'
              WHEN g.property_conflict=1 OR g.entry_count>1 THEN 'duplicate_conflict'
              WHEN g.unset_value=1 THEN 'unset'
              ELSE 'valid' END AS status,
         CASE WHEN g.merge_mode IN ('union','intersect')
                    THEN p.value_type='list' AND json_type(p.value_json)='array'
              WHEN g.merge_mode IN ('min','max')
                    THEN (COALESCE(g.declared_type,p.value_type)='number'
                          AND p.value_type='number' AND (p.value_num IS NOT NULL OR p.value_int IS NOT NULL))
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
    FROM grouped g JOIN properties p ON p.prop_id=g.prop_id;
CREATE VIEW effective_properties_override AS
  WITH ranked AS (
    SELECT s.*,ROW_NUMBER() OVER(
      PARTITION BY scope_id,key ORDER BY depth
    ) AS rn
      FROM scope_property_states s
     WHERE merge_mode='override'
  )
  SELECT scope_id,key,COALESCE(declared_type,value_type) AS value_type,
         CASE WHEN status='valid' THEN value_text END AS value_text,
         CASE WHEN status='valid' THEN value_num END AS value_num,
         CASE WHEN status='valid' THEN value_int END AS value_int,
         CASE WHEN status='valid' THEN value_json END AS value_json,
         source_scope_id,origin,depth,
         CASE WHEN status IN ('storage_conflict','duplicate_conflict') THEN 1 ELSE 0 END AS has_conflict,
         status
    FROM ranked WHERE rn=1;
CREATE VIEW merge_contributors AS
  WITH bounded AS (
    SELECT s.*,
           MIN(CASE WHEN status='unset' THEN depth END) OVER(
             PARTITION BY scope_id,key
           ) AS unset_depth
      FROM scope_property_states s
     WHERE merge_mode<>'override'
  )
  SELECT scope_id,key,merge_mode,declared_type,prop_id,value_type,value_text,value_num,
         value_int,value_json,source_scope_id,origin,depth
    FROM bounded
   WHERE status='valid' AND type_fits=1 AND (unset_depth IS NULL OR depth<unset_depth);
-- A combining merge with no value: a scope it reaches holds the wrong type (REQ-PRP-07), or
-- `min`/`max` reach both numbers and dates (REQ-PRP-10). The row points at the nearest scope
-- with a wrong type, or else the nearest scope. A conflicted scope is not reached (REQ-PRP-09),
-- and an empty value is no value, not a wrong one.
CREATE VIEW merge_type_problems AS
  WITH bounded AS (
    SELECT s.*,
           MIN(CASE WHEN status='unset' THEN depth END) OVER(
             PARTITION BY scope_id,key
           ) AS unset_depth
      FROM scope_property_states s
     WHERE merge_mode<>'override'
  ), reached AS (
    SELECT *,
           CASE WHEN merge_mode IN ('min','max') AND type_fits IS 1
                THEN COALESCE(declared_type,value_type)='number' END AS is_number
      FROM bounded
     WHERE status='valid' AND (unset_depth IS NULL OR depth<unset_depth)
  ), judged AS (
    SELECT *,
           MIN(is_number) OVER(PARTITION BY scope_id,key)
             IS NOT MAX(is_number) OVER(PARTITION BY scope_id,key) AS mixed
      FROM reached
  ), offending AS (
    SELECT *,
           ROW_NUMBER() OVER(
             PARTITION BY scope_id,key
             -- A wrong value first, then a fitting one; an empty one holds no value to point at.
             ORDER BY CASE WHEN type_fits IS 1 THEN 1 WHEN empty_value THEN 2 ELSE 0 END,depth
           ) AS rn
      FROM judged
     WHERE (type_fits IS NOT 1 AND NOT empty_value) OR mixed
  )
  SELECT scope_id,key,COALESCE(declared_type,value_type) AS value_type,source_scope_id,origin,
         depth,
         CASE WHEN mixed THEN 'type_conflict' ELSE 'invalid_type' END AS status
    FROM offending WHERE rn=1;
CREATE VIEW effective_list_properties AS
  WITH contributors AS (
    SELECT * FROM merge_contributors WHERE merge_mode IN ('union','intersect')
  ), scopes AS (
    SELECT scope_id,key,merge_mode,COUNT(*) AS scope_count,MIN(depth) AS depth
      FROM contributors GROUP BY scope_id,key,merge_mode
  ), sources AS (
    SELECT *,ROW_NUMBER() OVER(PARTITION BY scope_id,key,merge_mode ORDER BY depth,prop_id) AS rn
      FROM contributors
  ), items AS (
    SELECT DISTINCT c.scope_id,c.key,c.merge_mode,c.depth,j.type AS item_type,j.value AS item_value
      FROM contributors c JOIN json_each(c.value_json) j
  ), counted AS (
    SELECT scope_id,key,merge_mode,item_type,item_value,COUNT(DISTINCT depth) AS scope_count
      FROM items GROUP BY scope_id,key,merge_mode,item_type,item_value
  )
  SELECT s.scope_id,s.key,COALESCE(src.declared_type,'list') AS value_type,
         NULL AS value_text,NULL AS value_num,NULL AS value_int,
         COALESCE((
           SELECT json_group_array(
                    CASE WHEN i.item_type IN ('array','object') THEN json(i.item_value)
                         WHEN i.item_type='true' THEN json('true')
                         WHEN i.item_type='false' THEN json('false')
                         ELSE i.item_value END
                  )
             FROM counted i
            WHERE i.scope_id=s.scope_id AND i.key=s.key AND i.merge_mode=s.merge_mode
              AND (s.merge_mode='union' OR i.scope_count=s.scope_count)
         ),'[]') AS value_json,
         src.source_scope_id,src.origin,s.depth,0 AS has_conflict,
         'valid' AS status
    FROM scopes s JOIN sources src
      ON src.scope_id=s.scope_id AND src.key=s.key AND src.merge_mode=s.merge_mode AND src.rn=1
   WHERE NOT EXISTS(
     SELECT 1 FROM merge_type_problems t WHERE t.scope_id=s.scope_id AND t.key=s.key
   );
CREATE VIEW effective_extreme_properties AS
  WITH ranked AS (
    SELECT c.*,
           MIN(c.depth) OVER (PARTITION BY scope_id,key,merge_mode) AS nearest_depth,
           ROW_NUMBER() OVER(
      PARTITION BY scope_id,key,merge_mode
      ORDER BY CASE WHEN merge_mode='min' THEN COALESCE(value_int,value_num) END ASC,
               CASE WHEN merge_mode='max' THEN COALESCE(value_int,value_num) END DESC,
               depth,prop_id
    ) AS rn
      FROM merge_contributors c WHERE merge_mode IN ('min','max')
  )
  SELECT scope_id,key,COALESCE(declared_type,value_type) AS value_type,value_text,value_num,value_int,
         value_json,source_scope_id,origin,nearest_depth AS depth,0 AS has_conflict,
         'valid' AS status
    FROM ranked r WHERE rn=1 AND NOT EXISTS(
      SELECT 1 FROM merge_type_problems t WHERE t.scope_id=r.scope_id AND t.key=r.key
    );
CREATE VIEW effective_merge_empty_properties AS
  WITH bounded AS (
    SELECT s.*,
           MIN(CASE WHEN status='unset' THEN depth END) OVER(
             PARTITION BY scope_id,key
           ) AS unset_depth,
           ROW_NUMBER() OVER(
             PARTITION BY scope_id,key
             ORDER BY CASE WHEN status IN ('storage_conflict','duplicate_conflict') THEN 0 ELSE 1 END,
                      depth
           ) AS rn
      FROM scope_property_states s
     WHERE merge_mode<>'override'
  )
  SELECT b.scope_id,b.key,COALESCE(b.declared_type,b.value_type) AS value_type,
         NULL AS value_text,NULL AS value_num,NULL AS value_int,NULL AS value_json,
         b.source_scope_id,b.origin,b.depth,
         CASE WHEN b.status IN ('storage_conflict','duplicate_conflict') THEN 1 ELSE 0 END AS has_conflict,
         b.status
    FROM bounded b
   WHERE b.rn=1 AND b.unset_depth IS NULL
     AND NOT EXISTS(
       SELECT 1 FROM merge_contributors c WHERE c.scope_id=b.scope_id AND c.key=b.key
     )
     AND NOT EXISTS(
       SELECT 1 FROM merge_type_problems t WHERE t.scope_id=b.scope_id AND t.key=b.key
     );
CREATE VIEW effective_unset_properties AS
  WITH ranked AS (
    SELECT s.*,ROW_NUMBER() OVER(PARTITION BY scope_id,key ORDER BY depth) AS rn
      FROM scope_property_states s
     WHERE merge_mode<>'override' AND status='unset'
  )
  SELECT r.scope_id,r.key,COALESCE(r.declared_type,r.value_type) AS value_type,
         NULL AS value_text,NULL AS value_num,NULL AS value_int,NULL AS value_json,
         r.source_scope_id,r.origin,r.depth,0 AS has_conflict,
         'unset' AS status
    FROM ranked r
   WHERE r.rn=1 AND NOT EXISTS(
     SELECT 1 FROM merge_contributors c WHERE c.scope_id=r.scope_id AND c.key=r.key
   ) AND NOT EXISTS(
     SELECT 1 FROM merge_type_problems t WHERE t.scope_id=r.scope_id AND t.key=r.key
   );
CREATE VIEW effective_properties AS
  WITH resolved AS (
    SELECT scope_id,key,value_type,value_text,value_num,value_int,value_json,source_scope_id,origin,
           depth,has_conflict,status FROM effective_properties_override
    UNION ALL
    SELECT scope_id,key,value_type,value_text,value_num,value_int,value_json,source_scope_id,origin,
           depth,has_conflict,status FROM effective_list_properties
    UNION ALL
    SELECT scope_id,key,value_type,value_text,value_num,value_int,value_json,source_scope_id,origin,
           depth,has_conflict,status FROM effective_extreme_properties
    UNION ALL
    SELECT scope_id,key,value_type,value_text,value_num,value_int,value_json,source_scope_id,origin,
           depth,has_conflict,status FROM effective_merge_empty_properties
    UNION ALL
    SELECT scope_id,key,value_type,value_text,value_num,value_int,value_json,source_scope_id,origin,
           depth,has_conflict,status FROM effective_unset_properties
    UNION ALL
    SELECT scope_id,key,value_type,NULL,NULL,NULL,NULL,source_scope_id,origin,
           depth,1,status FROM merge_type_problems
  ), depth_limited AS (
    SELECT DISTINCT a.block_id AS scope_id
      FROM block_ancestry a JOIN blocks ancestor ON ancestor.block_id=a.ancestor_id
     WHERE a.depth=128
  )
  SELECT r.scope_id,r.key,r.value_type,
         CASE WHEN d.scope_id IS NULL THEN r.value_text END AS value_text,
         CASE WHEN d.scope_id IS NULL THEN r.value_num END AS value_num,
         CASE WHEN d.scope_id IS NULL THEN r.value_int END AS value_int,
         CASE WHEN d.scope_id IS NULL THEN r.value_json END AS value_json,
         r.source_scope_id,r.origin,r.depth,r.has_conflict,
         d.scope_id IS NOT NULL AS limit_exceeded,r.status
    FROM resolved r LEFT JOIN depth_limited d ON d.scope_id=r.scope_id;
CREATE TABLE cache_block_ancestry(
  block_id TEXT NOT NULL,
  ancestor_id TEXT NOT NULL,
  depth INTEGER NOT NULL,
  PRIMARY KEY(block_id,ancestor_id)
) WITHOUT ROWID;
CREATE INDEX cache_block_ancestry_by_ancestor
  ON cache_block_ancestry(ancestor_id,block_id);
CREATE TABLE cache_effective_properties(
  scope_id TEXT NOT NULL,
  key TEXT NOT NULL,
  value_type TEXT NOT NULL,
  value_text TEXT,
  value_num REAL,
  value_int INTEGER,               -- integers beyond 2^53, never beside value_num
  value_json TEXT,
  source_scope_id TEXT,
  origin TEXT NOT NULL,
  depth INTEGER NOT NULL,
  has_conflict INTEGER NOT NULL,
  limit_exceeded INTEGER NOT NULL,
  CHECK(value_num IS NULL OR value_int IS NULL),
  PRIMARY KEY(scope_id,key)
) WITHOUT ROWID;
CREATE INDEX cache_effective_properties_by_key
  ON cache_effective_properties(key,scope_id);
CREATE TABLE predicate_rules(
  name TEXT PRIMARY KEY,
  inverse TEXT,
  symmetric INTEGER NOT NULL CHECK(symmetric IN (0,1)),
  transitive INTEGER NOT NULL CHECK(transitive IN (0,1)),
  max_depth INTEGER NOT NULL CHECK(max_depth BETWEEN 1 AND 32)
) WITHOUT ROWID;
CREATE TABLE relation_edges(
  edge_id         INTEGER PRIMARY KEY AUTOINCREMENT,
  assertion_key   TEXT NOT NULL, -- stable anchor/content/occurrence key (NEVER bare sibling ordinal!)
  predicate       TEXT NOT NULL,
  source_file_id  TEXT NOT NULL,
  source_scope_id TEXT NOT NULL,
  target_raw      TEXT NOT NULL,
  target_file_id  TEXT REFERENCES files(file_id) ON DELETE SET NULL,
  origin          TEXT NOT NULL CHECK (origin IN ('authored', 'promoted', 'both')),
  byte_start      INTEGER,
  byte_end        INTEGER,
  FOREIGN KEY (source_file_id, source_scope_id) REFERENCES scopes(file_id, scope_id) ON DELETE CASCADE
);
CREATE INDEX idx_rel_edges_pred_src ON relation_edges(predicate, source_file_id);
CREATE INDEX idx_rel_edges_pred_tgt ON relation_edges(predicate, target_file_id);
CREATE INDEX idx_rel_edges_assertion ON relation_edges(assertion_key);
-- Link graph counts per note, from the stored link targets and relation edges. Self links and
-- self edges do not count.
CREATE VIEW note_link_metrics AS
  SELECT f.file_id,
    (SELECT COUNT(DISTINCT l.source_file_id) FROM links l
      WHERE l.target_file_id=f.file_id AND l.source_file_id<>f.file_id) AS backlink_count,
    (SELECT COUNT(DISTINCT (re.predicate || char(0) || re.source_file_id)) FROM relation_edges re
      WHERE re.target_file_id=f.file_id AND re.source_file_id<>f.file_id) AS in_degree_distinct,
    (SELECT COUNT(*) FROM relation_edges re
      WHERE re.target_file_id=f.file_id AND re.source_file_id<>f.file_id) AS in_edge_count
  FROM files f;
-- An edge that is both authored and promoted is one row with origin 'both'. Its row span is the
-- authored one; the promoted link's span lives here (not part of the contract table).
CREATE TABLE relation_edge_promotions(
  edge_id INTEGER PRIMARY KEY REFERENCES relation_edges(edge_id) ON DELETE CASCADE,
  byte_start INTEGER NOT NULL,
  byte_end INTEGER NOT NULL
);
-- A target that resolves to a note the index cannot read (cloud-evicted, unreadable) has no
-- files row, so the edge's target_file_id is NULL. The path is kept here so the edge reads as an
-- unavailable target, not an unresolved one (INV: evicted is not deleted). Not a contract table.
CREATE TABLE relation_edge_unavailable_targets(
  edge_id INTEGER PRIMARY KEY REFERENCES relation_edges(edge_id) ON DELETE CASCADE,
  target_path TEXT NOT NULL
);
-- One row per origin an edge has, with note paths: a 'both' edge shows once as authored and
-- once as promoted. `block_id` is the block scope the edge sits in, NULL for a note-level edge.
-- A node is a note's file_id. A note the index has never read has none, so its path stands in.
CREATE VIEW relation_edge_facets AS
  SELECT e.edge_id,e.predicate,e.predicate AS origin_key,s.path AS source_path,COALESCE(t.path,u.target_path) AS target_path,
         e.target_raw AS target_text,e.origin,
         CASE WHEN e.source_scope_id=e.source_file_id THEN NULL ELSE e.source_scope_id END AS block_id,
         e.byte_start,e.byte_end,
         e.source_file_id AS source_node,COALESCE(e.target_file_id,u.target_path) AS target_node
    FROM relation_edges e JOIN files s ON s.file_id=e.source_file_id
    LEFT JOIN files t ON t.file_id=e.target_file_id
    LEFT JOIN relation_edge_unavailable_targets u ON u.edge_id=e.edge_id
   WHERE e.origin IN ('authored','promoted')
  UNION ALL
  SELECT e.edge_id,e.predicate,e.predicate,s.path,COALESCE(t.path,u.target_path),e.target_raw,'authored',
         CASE WHEN e.source_scope_id=e.source_file_id THEN NULL ELSE e.source_scope_id END,
         e.byte_start,e.byte_end,
         e.source_file_id AS source_node,COALESCE(e.target_file_id,u.target_path) AS target_node
    FROM relation_edges e JOIN files s ON s.file_id=e.source_file_id
    LEFT JOIN files t ON t.file_id=e.target_file_id
    LEFT JOIN relation_edge_unavailable_targets u ON u.edge_id=e.edge_id
   WHERE e.origin='both'
  UNION ALL
  SELECT e.edge_id,e.predicate,e.predicate,s.path,COALESCE(t.path,u.target_path),e.target_raw,'promoted',
         CASE WHEN e.source_scope_id=e.source_file_id THEN NULL ELSE e.source_scope_id END,
         p.byte_start,p.byte_end,
         e.source_file_id,COALESCE(e.target_file_id,u.target_path)
    FROM relation_edges e JOIN relation_edge_promotions p ON p.edge_id=e.edge_id
    JOIN files s ON s.file_id=e.source_file_id
    LEFT JOIN files t ON t.file_id=e.target_file_id
    LEFT JOIN relation_edge_unavailable_targets u ON u.edge_id=e.edge_id;
CREATE VIEW promoted_edges AS
  SELECT predicate,origin_key,source_path,target_path,target_text,origin,block_id,byte_start,byte_end,
         source_node,target_node
    FROM relation_edge_facets WHERE origin='promoted';
-- The stored edges plus their virtual inverse and symmetric rows, which the closure walks. The
-- contract's `relation_edges` holds stored rows only.
CREATE VIEW relation_edges_expanded AS
  SELECT predicate,origin_key,source_path,target_path,target_text,origin,block_id,byte_start,byte_end,
         source_node,target_node
    FROM relation_edge_facets
  UNION ALL
  SELECT r.inverse,e.origin_key,e.target_path,e.source_path,e.source_path,e.origin,e.block_id,e.byte_start,e.byte_end,
         e.target_node,e.source_node
    FROM relation_edge_facets e JOIN predicate_rules r ON r.name=e.predicate
   WHERE r.inverse IS NOT NULL AND e.target_path IS NOT NULL
  UNION ALL
  SELECT e.predicate,e.origin_key,e.target_path,e.source_path,e.source_path,e.origin,e.block_id,e.byte_start,e.byte_end,
         e.target_node,e.source_node
    FROM relation_edge_facets e JOIN predicate_rules r ON r.name=e.predicate
   WHERE r.symmetric=1 AND e.target_path IS NOT NULL;
CREATE VIEW relation_closure AS
  WITH RECURSIVE walk(predicate,source_path,target_path,source_node,target_node,depth,max_depth) AS (
    SELECT e.predicate,e.source_path,e.target_path,e.source_node,e.target_node,1,
           CASE WHEN r.transitive=1 THEN COALESCE(r.max_depth,12) ELSE 1 END
      FROM relation_edges_expanded e LEFT JOIN predicate_rules r ON r.name=e.predicate
     WHERE e.target_path IS NOT NULL
    UNION
    SELECT w.predicate,w.source_path,e.target_path,w.source_node,e.target_node,w.depth+1,w.max_depth
      FROM walk w JOIN relation_edges_expanded e
        ON e.predicate=w.predicate AND e.source_path=w.target_path
     WHERE w.depth<w.max_depth AND e.target_path IS NOT NULL
  )
  SELECT predicate,source_path,target_path,MIN(depth) AS depth,
         MIN(source_node) AS source_node,MIN(target_node) AS target_node
    FROM walk WHERE source_path<>target_path
   GROUP BY predicate,source_path,target_path;
CREATE TABLE cache_relation_edges(
  cache_id INTEGER PRIMARY KEY,
  predicate TEXT NOT NULL,
  origin_key TEXT NOT NULL,
  source_node TEXT NOT NULL,       -- a note's file_id, or its path if the index never read it
  target_node TEXT,
  target_text TEXT NOT NULL,
  origin TEXT NOT NULL CHECK(origin IN ('authored','promoted')),
  block_id TEXT,
  byte_start INTEGER,
  byte_end INTEGER
);
CREATE INDEX cache_relation_edges_by_target
  ON cache_relation_edges(predicate,target_node,source_node);
CREATE INDEX cache_relation_edges_by_source
  ON cache_relation_edges(predicate,source_node,target_node);
CREATE TABLE cache_relation_closure(
  predicate TEXT NOT NULL,
  source_node TEXT NOT NULL,
  target_node TEXT NOT NULL,
  depth INTEGER NOT NULL,
  PRIMARY KEY(predicate,source_node,target_node)
) WITHOUT ROWID;
CREATE INDEX cache_relation_closure_by_target
  ON cache_relation_closure(predicate,target_node,source_node);
CREATE TABLE cache_promoted_edges(
  cache_id INTEGER PRIMARY KEY,
  predicate TEXT NOT NULL,
  origin_key TEXT NOT NULL,
  source_node TEXT NOT NULL,
  target_node TEXT,
  target_text TEXT NOT NULL,
  origin TEXT NOT NULL CHECK(origin='promoted'),
  block_id TEXT,
  byte_start INTEGER,
  byte_end INTEGER
);
CREATE INDEX cache_promoted_edges_by_target
  ON cache_promoted_edges(predicate,target_node,source_node);
-- The relation caches with each note's current path.
CREATE VIEW cached_relation_edges AS
  SELECT c.cache_id,c.predicate,c.origin_key,COALESCE(s.path,c.source_node) AS source_path,
         COALESCE(t.path,c.target_node) AS target_path,c.target_text,c.origin,c.block_id,
         c.byte_start,c.byte_end
    FROM cache_relation_edges c LEFT JOIN files s ON s.file_id=c.source_node
    LEFT JOIN files t ON t.file_id=c.target_node;
CREATE VIEW cached_promoted_edges AS
  SELECT c.cache_id,c.predicate,c.origin_key,COALESCE(s.path,c.source_node) AS source_path,
         COALESCE(t.path,c.target_node) AS target_path,c.target_text,c.origin,c.block_id,
         c.byte_start,c.byte_end
    FROM cache_promoted_edges c LEFT JOIN files s ON s.file_id=c.source_node
    LEFT JOIN files t ON t.file_id=c.target_node;
CREATE VIEW cached_relation_closure AS
  SELECT c.predicate,COALESCE(s.path,c.source_node) AS source_path,
         COALESCE(t.path,c.target_node) AS target_path,c.depth
    FROM cache_relation_closure c LEFT JOIN files s ON s.file_id=c.source_node
    LEFT JOIN files t ON t.file_id=c.target_node;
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
  file_id TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  tag TEXT NOT NULL,               -- as written, without '#'
  key TEXT NOT NULL,               -- lower case: tags compare case-insensitively
  line INTEGER                     -- body line; NULL for a front matter tag
);
CREATE INDEX tags_by_key ON tags(key);
CREATE TABLE aliases(
  file_id TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  alias TEXT NOT NULL,             -- from front matter `aliases`
  key TEXT NOT NULL
);
CREATE INDEX aliases_by_key ON aliases(key);
CREATE TABLE task_statuses(
  character TEXT PRIMARY KEY NOT NULL,
  label TEXT NOT NULL,
  counts TEXT NOT NULL CHECK(counts IN ('open','complete','excluded'))
) WITHOUT ROWID;
CREATE VIRTUAL TABLE note_fts USING fts5(
  file_id UNINDEXED, title, body, tags,
  content='', contentless_delete=1, contentless_unindexed=1,
  tokenize='unicode61 remove_diacritics 2'
);
CREATE TABLE entities (
  entity_id       TEXT PRIMARY KEY,
  entity_kind     TEXT NOT NULL CHECK (entity_kind IN ('note','block','concept','external','reference')),
  scheme_id       TEXT,
  file_id         TEXT REFERENCES files(file_id) ON DELETE CASCADE,
  canonical_uri   TEXT,
  status          TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','deprecated','split','merged'))
);

CREATE TABLE entity_redirects (
  old_entity_id   TEXT NOT NULL REFERENCES entities(entity_id) ON DELETE CASCADE,
  new_entity_id   TEXT NOT NULL REFERENCES entities(entity_id) ON DELETE CASCADE,
  kind            TEXT NOT NULL CHECK (kind IN ('merged_into','split_into','replaced_by')),
  effective_year  INTEGER,
  PRIMARY KEY (old_entity_id, new_entity_id, kind),
  CHECK (old_entity_id <> new_entity_id)
) WITHOUT ROWID;

CREATE TRIGGER trg_redirects_no_cycle_ins
BEFORE INSERT ON entity_redirects
BEGIN
  SELECT RAISE(ABORT, 'cycle detected in entity_redirects')
  WHERE EXISTS (
    WITH RECURSIVE reach(id) AS (
      SELECT NEW.new_entity_id
      UNION
      SELECT er.new_entity_id FROM entity_redirects er JOIN reach ON er.old_entity_id = reach.id
    )
    SELECT 1 FROM reach WHERE id = NEW.old_entity_id
  );
END;

CREATE TRIGGER trg_redirects_no_cycle_upd
BEFORE UPDATE OF old_entity_id, new_entity_id ON entity_redirects
BEGIN
  SELECT RAISE(ABORT, 'cycle detected in entity_redirects')
  WHERE EXISTS (
    WITH RECURSIVE reach(id) AS (
      SELECT NEW.new_entity_id
      UNION
      SELECT er.new_entity_id FROM entity_redirects er JOIN reach ON er.old_entity_id = reach.id
    )
    SELECT 1 FROM reach WHERE id = NEW.old_entity_id
  );
END;

CREATE TABLE schemes (
  scheme_id       TEXT PRIMARY KEY,
  title           TEXT NOT NULL,
  base_uri        TEXT,
  pack_id         TEXT,
  origin          TEXT NOT NULL CHECK (origin IN ('vault','pack'))
);

CREATE TABLE concept_labels (
  label_id        INTEGER PRIMARY KEY AUTOINCREMENT,
  entity_id       TEXT NOT NULL REFERENCES entities(entity_id) ON DELETE CASCADE,
  label           TEXT NOT NULL,
  lang            TEXT NOT NULL DEFAULT '',
  kind            TEXT NOT NULL CHECK (kind IN ('pref','alt','notation','symbol','hidden')),
  scope_note      TEXT,
  origin          TEXT NOT NULL CHECK (origin IN ('frontmatter','scheme','pack','catalog'))
);

CREATE INDEX idx_concept_labels_lookup ON concept_labels(label, lang, kind);
CREATE INDEX idx_concept_labels_entity ON concept_labels(entity_id);

CREATE TABLE cache_inferred_edges (
  inf_id               INTEGER PRIMARY KEY AUTOINCREMENT,
  predicate            TEXT NOT NULL,
  source_entity_id     TEXT NOT NULL REFERENCES entities(entity_id) ON DELETE CASCADE,
  target_entity_id     TEXT NOT NULL REFERENCES entities(entity_id) ON DELETE CASCADE,
  depth                INTEGER NOT NULL CHECK (depth >= 1),
  rule_kind            TEXT NOT NULL CHECK (rule_kind IN ('inverse','symmetric','sub_property','transitive','derived_rule')),
  rule_id              TEXT NOT NULL DEFAULT '',
  propagated_qual_json TEXT CHECK (propagated_qual_json IS NULL OR json_valid(propagated_qual_json) = 1),
  derivation_json      TEXT NOT NULL CHECK (json_valid(derivation_json) = 1),
  UNIQUE (predicate, source_entity_id, target_entity_id, rule_kind, rule_id)
);

CREATE INDEX idx_inf_pred_src ON cache_inferred_edges(predicate, source_entity_id);
CREATE INDEX idx_inf_pred_tgt ON cache_inferred_edges(predicate, target_entity_id);

CREATE TABLE assertion_qualifiers (
  qual_id          INTEGER PRIMARY KEY AUTOINCREMENT,
  assertion_key    TEXT NOT NULL,
  edge_id          INTEGER REFERENCES relation_edges(edge_id) ON DELETE CASCADE,
  key              TEXT NOT NULL,
  value_text       TEXT,
  value_num        REAL,
  value_int        INTEGER,
  value_type       TEXT NOT NULL CHECK (value_type IN ('text','number','boolean','date','datetime','link','enum','list','unset')),
  target_entity_id TEXT REFERENCES entities(entity_id) ON DELETE SET NULL,
  origin           TEXT NOT NULL CHECK (origin IN ('span','child_block','catalog','pack')),
  byte_start       INTEGER,
  byte_end         INTEGER,
  -- Markdown-sourced qualifiers belong to one parsed edge and go with it when the edge is
  -- re-parsed. Catalog and pack qualifiers join on assertion_key alone, so they never hold an
  -- edge_id that a rebuild would cascade away.
  CHECK ((origin IN ('span','child_block') AND edge_id IS NOT NULL)
      OR (origin IN ('catalog','pack') AND edge_id IS NULL)),
  CHECK (origin NOT IN ('catalog','pack') OR (byte_start IS NULL AND byte_end IS NULL)),
  CHECK (value_type <> 'unset' OR (value_text IS NULL AND value_num IS NULL AND value_int IS NULL)),
  CHECK (value_type <> 'number' OR NOT (value_num IS NOT NULL AND value_int IS NOT NULL))
);

CREATE INDEX idx_qual_assertion ON assertion_qualifiers(assertion_key, key);
CREATE TABLE scope_schema_matches (
  scope_id        TEXT NOT NULL,
  file_id         TEXT NOT NULL,
  schema_id       TEXT NOT NULL,
  priority        INTEGER NOT NULL,
  PRIMARY KEY (scope_id, schema_id),
  FOREIGN KEY (file_id, scope_id) REFERENCES scopes(file_id, scope_id) ON DELETE CASCADE
);
";

pub(super) fn schema_objects(conn: &Connection) -> rusqlite::Result<BTreeSet<(String, String)>> {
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

pub(super) fn is_corrupt_sqlite_error(error: &rusqlite::Error) -> bool {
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
        Ok(tables) => {
            tables.is_empty() || (tables.contains("files") && tables.contains("note_fts"))
        }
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
