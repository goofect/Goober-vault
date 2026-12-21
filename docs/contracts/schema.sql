-- Reference index.sqlite schema: docs/implementation-roadmap.md section 9 (revision 3-standalone),
-- with one tightening that the roadmap text does not yet carry: the CHECK constraints on
-- assertion_qualifiers (edge_id by origin, catalog spans, unset and number exclusivity) and the
-- extra field_rules declaration columns the app needs.
-- Section 9 should be updated to match; until then this file is the stricter contract.
PRAGMA foreign_keys = ON;

-- 1. Files, Blocks, and Unified Scopes
CREATE TABLE files (
  file_id         TEXT PRIMARY KEY,
  path            TEXT NOT NULL UNIQUE,                  -- NFC vault-relative path
  path_fold       TEXT GENERATED ALWAYS AS (lower(path)) STORED, -- non-UNIQUE by default so POSIX case-collisions index + emit diagnostic; enforce UNIQUE on case-insensitive mode
  title           TEXT NOT NULL,
  content_hash    TEXT NOT NULL,
  revision        INTEGER NOT NULL,
  modified        INTEGER,                               -- UTC Unix epoch ms (< 2^53)
  line_ending     TEXT NOT NULL CHECK (line_ending IN ('lf', 'crlf', 'cr', 'mixed'))
);

CREATE INDEX idx_files_path_fold ON files(path_fold);

CREATE TABLE blocks (
  block_id        TEXT PRIMARY KEY,
  file_id         TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  parent_id       TEXT,
  kind            TEXT NOT NULL CHECK (kind IN ('heading', 'paragraph', 'list_item', 'task', 'quote', 'callout', 'table', 'code')),
  heading_level   INTEGER CHECK (heading_level IS NULL OR heading_level BETWEEN 1 AND 6),
  heading_path    TEXT NOT NULL,
  authored_anchor TEXT,
  task_status     TEXT,
  task_counts     TEXT CHECK (task_counts IS NULL OR task_counts IN ('open', 'complete', 'excluded')),
  byte_start      INTEGER NOT NULL CHECK (byte_start >= 0),
  byte_end        INTEGER NOT NULL CHECK (byte_end >= byte_start),
  ordinal         INTEGER NOT NULL,
  UNIQUE (file_id, block_id),
  FOREIGN KEY (file_id, parent_id) REFERENCES blocks(file_id, block_id) ON DELETE CASCADE,
  CHECK (parent_id IS NULL OR parent_id <> block_id)
);

CREATE INDEX idx_blocks_file ON blocks(file_id, ordinal);
CREATE INDEX idx_blocks_parent ON blocks(file_id, parent_id);
CREATE UNIQUE INDEX idx_blocks_anchor ON blocks(file_id, lower(authored_anchor)) WHERE authored_anchor IS NOT NULL;

CREATE TABLE block_aliases (
  alias_id        TEXT PRIMARY KEY,
  canonical_id    TEXT NOT NULL
);

CREATE VIEW block_resolution AS
SELECT ba.alias_id AS query_id, b.block_id AS canonical_id, b.file_id, f.path AS file_path, b.byte_start, b.byte_end
FROM block_aliases ba
JOIN blocks b ON b.block_id = ba.canonical_id
JOIN files f  ON f.file_id  = b.file_id
UNION ALL
SELECT b.block_id AS query_id, b.block_id AS canonical_id, b.file_id, f.path AS file_path, b.byte_start, b.byte_end
FROM blocks b
JOIN files f ON f.file_id = b.file_id;

CREATE TRIGGER trg_blocks_no_file_id_collision
BEFORE INSERT ON blocks
BEGIN
  SELECT RAISE(ABORT, 'block_id collides with existing file_id')
  WHERE EXISTS (SELECT 1 FROM files WHERE file_id = NEW.block_id);
END;

CREATE TRIGGER trg_files_no_block_id_collision
BEFORE INSERT ON files
BEGIN
  SELECT RAISE(ABORT, 'file_id collides with existing block_id')
  WHERE EXISTS (SELECT 1 FROM blocks WHERE block_id = NEW.file_id);
END;

CREATE TRIGGER trg_blocks_no_cycle_insert
BEFORE INSERT ON blocks
WHEN NEW.parent_id IS NOT NULL
BEGIN
  SELECT RAISE(ABORT, 'cycle detected in blocks.parent_id')
  WHERE EXISTS (
    WITH RECURSIVE anc(id) AS (
      SELECT NEW.parent_id
      UNION
      SELECT b.parent_id FROM blocks b JOIN anc ON b.block_id = anc.id WHERE b.parent_id IS NOT NULL
    )
    SELECT 1 FROM anc WHERE id = NEW.block_id
  );
END;

CREATE TRIGGER trg_blocks_no_cycle_update
BEFORE UPDATE OF parent_id ON blocks
WHEN NEW.parent_id IS NOT NULL
BEGIN
  SELECT RAISE(ABORT, 'cycle detected in blocks.parent_id')
  WHERE EXISTS (
    WITH RECURSIVE anc(id) AS (
      SELECT NEW.parent_id
      UNION
      SELECT b.parent_id FROM blocks b JOIN anc ON b.block_id = anc.id WHERE b.parent_id IS NOT NULL
    )
    SELECT 1 FROM anc WHERE id = NEW.block_id
  );
END;

CREATE TABLE scopes (
  scope_id        TEXT PRIMARY KEY,
  file_id         TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  scope_kind      TEXT NOT NULL CHECK (scope_kind IN ('file', 'block')),
  UNIQUE (file_id, scope_id)
);

CREATE TRIGGER trg_files_scope_ins AFTER INSERT ON files
BEGIN
  INSERT INTO scopes (scope_id, file_id, scope_kind) VALUES (NEW.file_id, NEW.file_id, 'file');
END;

CREATE TRIGGER trg_blocks_scope_ins AFTER INSERT ON blocks
BEGIN
  INSERT INTO scopes (scope_id, file_id, scope_kind) VALUES (NEW.block_id, NEW.file_id, 'block');
END;

CREATE TRIGGER trg_blocks_scope_del AFTER DELETE ON blocks
BEGIN
  DELETE FROM scopes WHERE scope_id = OLD.block_id;
END;

-- 2. Properties & Conflict-Honest Effective Property Oracles
CREATE TABLE properties (
  prop_id         INTEGER PRIMARY KEY AUTOINCREMENT,
  file_id         TEXT NOT NULL,
  scope_id        TEXT NOT NULL,
  key             TEXT NOT NULL,
  value_text      TEXT,
  value_num       REAL,
  value_int       INTEGER,
  value_type      TEXT NOT NULL CHECK (value_type IN ('text', 'number', 'boolean', 'date', 'datetime', 'link', 'enum', 'list', 'unset')),
  origin          TEXT NOT NULL CHECK (origin IN ('frontmatter', 'line', 'span', 'catalog')),
  byte_start      INTEGER,
  byte_end        INTEGER,
  catalog_heads   TEXT,
  FOREIGN KEY (file_id, scope_id) REFERENCES scopes(file_id, scope_id) ON DELETE CASCADE,
  CHECK (origin <> 'catalog' OR (byte_start IS NULL AND byte_end IS NULL)),
  CHECK (value_type <> 'unset' OR (value_text IS NULL AND value_num IS NULL AND value_int IS NULL)),
  CHECK (value_type <> 'number' OR NOT (value_num IS NOT NULL AND value_int IS NOT NULL))
);

CREATE INDEX idx_properties_scope_key ON properties(file_id, scope_id, key);
CREATE INDEX idx_properties_key_val ON properties(key, value_text);

CREATE TABLE field_rules (
  file_id         TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  key             TEXT NOT NULL,
  merge_mode      TEXT NOT NULL DEFAULT 'override'
                  CHECK (merge_mode IN ('override', 'union', 'intersect', 'min', 'max')),
  -- Declaration columns the app needs beyond section 9 (the owner's decision, 2026-12-20:
  -- extend field_rules rather than add a second table). Resolved from schemas per file.
  value_type           TEXT NOT NULL DEFAULT 'text',
  items_json           TEXT CHECK (items_json IS NULL OR json_valid(items_json)),
  object_value         INTEGER NOT NULL DEFAULT 0 CHECK (object_value IN (0, 1)),
  relation_cardinality TEXT CHECK (relation_cardinality IS NULL OR relation_cardinality IN ('one', 'many')),
  storage              TEXT NOT NULL DEFAULT 'markdown' CHECK (storage IN ('markdown', 'app')),
  schema_id            TEXT,
  default_json         TEXT CHECK (default_json IS NULL OR json_valid(default_json)),
  placement            TEXT,
  enum_json            TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(enum_json)),
  minimum              REAL,
  maximum              REAL,
  auto_link            INTEGER NOT NULL DEFAULT 0 CHECK (auto_link IN (0, 1)),
  canonicalize_aliases INTEGER NOT NULL DEFAULT 0 CHECK (canonicalize_aliases IN (0, 1)),
  widget               TEXT,
  formula              TEXT,
  mirror               TEXT,
  disambiguate_json    TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(disambiguate_json)),
  relation             INTEGER NOT NULL DEFAULT 0 CHECK (relation IN (0, 1)),
  display_order        INTEGER NOT NULL DEFAULT 0,
  required             INTEGER NOT NULL DEFAULT 0 CHECK (required IN (0, 1)),
  prompt               INTEGER NOT NULL DEFAULT 0 CHECK (prompt IN (0, 1)),
  PRIMARY KEY (file_id, key)
) WITHOUT ROWID;

CREATE VIEW scope_ancestry AS
WITH RECURSIVE chain(file_id, start_scope_id, ancestor_scope_id, depth, visited) AS (
  SELECT file_id, file_id, file_id, 0, '|' || file_id || '|' FROM files
  UNION ALL
  SELECT file_id, block_id, block_id, 0, '|' || block_id || '|' FROM blocks
  UNION ALL
  SELECT
    c.file_id,
    c.start_scope_id,
    COALESCE(b.parent_id, b.file_id),
    c.depth + 1,
    c.visited || COALESCE(b.parent_id, b.file_id) || '|'
  FROM chain c
  JOIN blocks b ON b.file_id = c.file_id AND b.block_id = c.ancestor_scope_id
  WHERE c.ancestor_scope_id <> c.file_id
    AND instr(c.visited, '|' || COALESCE(b.parent_id, b.file_id) || '|') = 0
    AND c.depth < 128
)
SELECT file_id, start_scope_id, ancestor_scope_id, depth FROM chain;

CREATE VIEW scope_key_status AS
SELECT
  file_id,
  scope_id,
  key,
  COUNT(*) AS entry_count,
  SUM(CASE WHEN origin = 'catalog' THEN 1 ELSE 0 END) AS catalog_count,
  SUM(CASE WHEN origin <> 'catalog' THEN 1 ELSE 0 END) AS markdown_count,
  CASE
    WHEN COUNT(*) > 1 AND SUM(CASE WHEN origin = 'catalog' THEN 1 ELSE 0 END) > 0
         AND SUM(CASE WHEN origin <> 'catalog' THEN 1 ELSE 0 END) > 0 THEN 'storage_conflict'
    WHEN COUNT(*) > 1 THEN 'duplicate_conflict'
    WHEN MAX(value_type) = 'unset' THEN 'unset'
    WHEN MAX(value_type) = 'list' AND (MAX(value_text) IS NULL OR json_valid(MAX(value_text)) = 0 OR json_type(MAX(value_text)) <> 'array') THEN 'malformed_value'
    ELSE 'valid'
  END AS status
FROM properties
GROUP BY file_id, scope_id, key;

CREATE VIEW effective_properties_override AS
WITH ranked AS (
  SELECT
    sa.file_id,
    sa.start_scope_id AS scope_id,
    sks.key,
    sa.ancestor_scope_id AS source_scope_id,
    sa.depth,
    sks.status,
    ROW_NUMBER() OVER (
      PARTITION BY sa.file_id, sa.start_scope_id, sks.key
      ORDER BY sa.depth ASC
    ) AS rn
  FROM scope_ancestry sa
  JOIN scope_key_status sks
    ON sks.file_id = sa.file_id AND sks.scope_id = sa.ancestor_scope_id
  LEFT JOIN field_rules fr
    ON fr.file_id = sa.file_id AND fr.key = sks.key
  WHERE COALESCE(fr.merge_mode, 'override') = 'override'
)
SELECT
  r.file_id, r.scope_id, r.key,
  CASE WHEN r.status = 'valid' THEN p.value_text ELSE NULL END AS value_text,
  CASE WHEN r.status = 'valid' THEN p.value_num  ELSE NULL END AS value_num,
  CASE WHEN r.status = 'valid' THEN p.value_int  ELSE NULL END AS value_int,
  CASE WHEN r.status = 'valid' THEN p.value_type ELSE NULL END AS value_type,
  CASE WHEN r.status = 'valid' THEN p.origin     ELSE NULL END AS origin,
  r.source_scope_id, r.depth, 'structural' AS axis, r.status
FROM ranked r
LEFT JOIN properties p
  ON r.status = 'valid' AND p.file_id = r.file_id AND p.scope_id = r.source_scope_id AND p.key = r.key
WHERE r.rn = 1 AND r.status <> 'unset';

CREATE VIEW merge_walk AS
WITH raw AS (
  SELECT
    sa.file_id,
    sa.start_scope_id AS scope_id,
    sks.key,
    sa.ancestor_scope_id AS source_scope_id,
    sa.depth,
    sks.status,
    fr.merge_mode,
    MIN(CASE WHEN sks.status = 'unset' THEN sa.depth END)
      OVER (PARTITION BY sa.file_id, sa.start_scope_id, sks.key) AS unset_depth
  FROM scope_ancestry sa
  JOIN scope_key_status sks
    ON sks.file_id = sa.file_id AND sks.scope_id = sa.ancestor_scope_id
  JOIN field_rules fr
    ON fr.file_id = sa.file_id AND fr.key = sks.key AND fr.merge_mode <> 'override'
)
SELECT
  w.*,
  p.prop_id, p.value_text, p.value_num, p.value_int, p.value_type, p.origin
FROM raw w
LEFT JOIN properties p
  ON w.status = 'valid' AND p.file_id = w.file_id AND p.scope_id = w.source_scope_id AND p.key = w.key
WHERE w.unset_depth IS NULL OR w.depth < w.unset_depth;

CREATE VIEW combining_scope_diagnostics AS
SELECT
  file_id, scope_id, key, merge_mode,
  MIN(depth) AS nearest_depth,
  MAX(CASE WHEN status = 'storage_conflict' THEN 1 ELSE 0 END) AS has_storage_conflict,
  MAX(CASE WHEN status = 'duplicate_conflict' THEN 1 ELSE 0 END) AS has_duplicate_conflict,
  MAX(CASE WHEN status = 'malformed_value' THEN 1 ELSE 0 END) AS has_malformed_value,
  SUM(CASE WHEN merge_mode IN ('union','intersect') AND status = 'valid' AND value_type = 'list' THEN 1 ELSE 0 END) AS list_valid_cnt,
  SUM(CASE WHEN merge_mode IN ('union','intersect') AND status = 'valid' AND value_type <> 'list' THEN 1 ELSE 0 END) AS list_badtype_cnt,
  SUM(CASE WHEN merge_mode IN ('min','max') AND status = 'valid' AND value_type = 'number' AND (value_num IS NOT NULL OR value_int IS NOT NULL) THEN 1 ELSE 0 END) AS num_cnt,
  SUM(CASE WHEN merge_mode IN ('min','max') AND status = 'valid' AND value_type IN ('date','datetime') AND (value_num IS NOT NULL OR value_int IS NOT NULL) THEN 1 ELSE 0 END) AS temporal_cnt,
  SUM(CASE WHEN merge_mode IN ('min','max') AND status = 'valid' AND (value_type NOT IN ('number','date','datetime') OR (value_num IS NULL AND value_int IS NULL)) THEN 1 ELSE 0 END) AS extreme_badtype_cnt
FROM merge_walk
GROUP BY file_id, scope_id, key, merge_mode;

CREATE VIEW effective_list_properties AS
WITH c AS (
  SELECT * FROM merge_walk
  WHERE merge_mode IN ('union', 'intersect')
    AND status = 'valid'
    AND value_type = 'list'
    AND value_text IS NOT NULL
    AND json_valid(value_text) = 1
    AND json_type(value_text) = 'array'
), n AS (
  SELECT file_id, scope_id, key, merge_mode, COUNT(*) AS scopes, MIN(depth) AS depth
  FROM c
  GROUP BY file_id, scope_id, key, merge_mode
), typed_items AS (
  SELECT
    c.file_id, c.scope_id, c.key, c.prop_id,
    je.type AS jtype,
    CASE
      WHEN je.type IN ('object', 'array') THEN json(je.value)
      WHEN je.type = 'text' THEN json_quote(je.value)
      WHEN je.type = 'true' THEN 'true'
      WHEN je.type = 'false' THEN 'false'
      WHEN je.type = 'null' THEN 'null'
      WHEN je.type = 'integer' THEN CAST(je.value AS TEXT)
      WHEN je.type = 'real' THEN CASE WHEN instr(CAST(je.value AS TEXT), '.') = 0 AND instr(CAST(je.value AS TEXT), 'e') = 0 THEN CAST(je.value AS TEXT) || '.0' ELSE CAST(je.value AS TEXT) END
      ELSE json_quote(je.value)
    END AS item_json
  FROM c, json_each(c.value_text) AS je
), counted AS (
  SELECT file_id, scope_id, key, jtype, item_json, COUNT(DISTINCT prop_id) AS in_scopes
  FROM typed_items
  GROUP BY file_id, scope_id, key, jtype, item_json
), single_src AS (
  SELECT file_id, scope_id, key, MIN(source_scope_id) AS source_scope_id, MIN(origin) AS origin
  FROM c GROUP BY file_id, scope_id, key
), assembled AS (
  SELECT
    n.file_id, n.scope_id, n.key, n.merge_mode, n.scopes, n.depth,
    COALESCE((
      SELECT '[' || group_concat(k.item_json, ',') || ']'
      FROM (
        SELECT item_json, jtype FROM counted k
        WHERE k.file_id = n.file_id AND k.scope_id = n.scope_id AND k.key = n.key
          AND (n.merge_mode = 'union' OR k.in_scopes = n.scopes)
        ORDER BY jtype, item_json
      ) k
    ), '[]') AS value_text,
    CASE WHEN n.scopes = 1 THEN ss.source_scope_id ELSE NULL END AS source_scope_id,
    CASE WHEN n.scopes = 1 THEN ss.origin ELSE NULL END AS origin
  FROM n
  JOIN single_src ss ON ss.file_id = n.file_id AND ss.scope_id = n.scope_id AND ss.key = n.key
)
SELECT
  d.file_id, d.scope_id, d.key, d.merge_mode,
  CASE
    WHEN d.has_storage_conflict = 1 OR d.has_duplicate_conflict = 1 OR d.has_malformed_value = 1 OR d.list_valid_cnt = 0 OR d.list_badtype_cnt > 0 THEN NULL
    ELSE a.value_text
  END AS value_text,
  CASE
    WHEN d.has_storage_conflict = 1 OR d.has_duplicate_conflict = 1 OR d.has_malformed_value = 1 OR d.list_valid_cnt = 0 OR d.list_badtype_cnt > 0 THEN NULL
    ELSE a.source_scope_id
  END AS source_scope_id,
  CASE
    WHEN d.has_storage_conflict = 1 OR d.has_duplicate_conflict = 1 OR d.has_malformed_value = 1 OR d.list_valid_cnt = 0 OR d.list_badtype_cnt > 0 THEN NULL
    ELSE a.origin
  END AS origin,
  COALESCE(a.depth, d.nearest_depth) AS depth,
  CASE
    WHEN d.has_storage_conflict = 1 THEN 'storage_conflict'
    WHEN d.has_duplicate_conflict = 1 THEN 'duplicate_conflict'
    WHEN d.has_malformed_value = 1 THEN 'malformed_value'
    WHEN d.list_badtype_cnt > 0 THEN 'invalid_type'
    ELSE 'valid'
  END AS status
FROM combining_scope_diagnostics d
LEFT JOIN assembled a
  ON a.file_id = d.file_id AND a.scope_id = d.scope_id AND a.key = d.key
WHERE d.merge_mode IN ('union', 'intersect');

CREATE VIEW effective_extreme_properties AS
WITH ranked AS (
  SELECT
    c.file_id, c.scope_id, c.key, c.merge_mode,
    c.value_text, c.value_num, c.value_int, c.value_type, c.source_scope_id, c.origin,
    c.depth AS win_depth,
    ROW_NUMBER() OVER (
      PARTITION BY c.file_id, c.scope_id, c.key
      ORDER BY
        CASE WHEN c.merge_mode = 'min' THEN COALESCE(c.value_int, c.value_num) END ASC,
        CASE WHEN c.merge_mode = 'max' THEN COALESCE(c.value_int, c.value_num) END DESC,
        c.depth ASC, c.source_scope_id ASC, c.origin ASC, COALESCE(c.value_text, '') ASC
    ) AS rn
  FROM merge_walk c
  WHERE c.merge_mode IN ('min', 'max')
    AND c.status = 'valid'
    AND c.value_type IN ('number', 'date', 'datetime')
    AND (c.value_num IS NOT NULL OR c.value_int IS NOT NULL)
)
SELECT
  d.file_id, d.scope_id, d.key, d.merge_mode,
  CASE WHEN d.has_storage_conflict = 0 AND d.has_duplicate_conflict = 0 AND d.has_malformed_value = 0 AND NOT (d.num_cnt > 0 AND d.temporal_cnt > 0) AND (d.num_cnt + d.temporal_cnt) > 0 AND d.extreme_badtype_cnt = 0 THEN r.value_text ELSE NULL END AS value_text,
  CASE WHEN d.has_storage_conflict = 0 AND d.has_duplicate_conflict = 0 AND d.has_malformed_value = 0 AND NOT (d.num_cnt > 0 AND d.temporal_cnt > 0) AND (d.num_cnt + d.temporal_cnt) > 0 AND d.extreme_badtype_cnt = 0 THEN r.value_num ELSE NULL END AS value_num,
  CASE WHEN d.has_storage_conflict = 0 AND d.has_duplicate_conflict = 0 AND d.has_malformed_value = 0 AND NOT (d.num_cnt > 0 AND d.temporal_cnt > 0) AND (d.num_cnt + d.temporal_cnt) > 0 AND d.extreme_badtype_cnt = 0 THEN r.value_int ELSE NULL END AS value_int,
  CASE WHEN d.has_storage_conflict = 0 AND d.has_duplicate_conflict = 0 AND d.has_malformed_value = 0 AND NOT (d.num_cnt > 0 AND d.temporal_cnt > 0) AND (d.num_cnt + d.temporal_cnt) > 0 AND d.extreme_badtype_cnt = 0 THEN r.value_type ELSE NULL END AS value_type,
  CASE WHEN d.has_storage_conflict = 0 AND d.has_duplicate_conflict = 0 AND d.has_malformed_value = 0 AND NOT (d.num_cnt > 0 AND d.temporal_cnt > 0) AND (d.num_cnt + d.temporal_cnt) > 0 AND d.extreme_badtype_cnt = 0 THEN r.origin ELSE NULL END AS origin,
  CASE WHEN d.has_storage_conflict = 0 AND d.has_duplicate_conflict = 0 AND d.has_malformed_value = 0 AND NOT (d.num_cnt > 0 AND d.temporal_cnt > 0) AND (d.num_cnt + d.temporal_cnt) > 0 AND d.extreme_badtype_cnt = 0 THEN r.source_scope_id ELSE NULL END AS source_scope_id,
  COALESCE(r.win_depth, d.nearest_depth) AS depth,
  CASE
    WHEN d.has_storage_conflict = 1 THEN 'storage_conflict'
    WHEN d.has_duplicate_conflict = 1 THEN 'duplicate_conflict'
    WHEN d.has_malformed_value = 1 THEN 'malformed_value'
    WHEN d.num_cnt > 0 AND d.temporal_cnt > 0 THEN 'type_conflict'
    WHEN d.extreme_badtype_cnt > 0 THEN 'invalid_type'
    ELSE 'valid'
  END AS status
FROM combining_scope_diagnostics d
LEFT JOIN ranked r
  ON r.file_id = d.file_id AND r.scope_id = d.scope_id AND r.key = d.key AND r.rn = 1
WHERE d.merge_mode IN ('min', 'max');

CREATE VIEW effective_properties AS
SELECT file_id, scope_id, key, value_text, value_num, value_int, value_type, origin, source_scope_id, depth, axis, status
FROM effective_properties_override
UNION ALL
SELECT file_id, scope_id, key, value_text, NULL, NULL, 'list', origin, source_scope_id, depth, 'structural', status
FROM effective_list_properties
UNION ALL
SELECT file_id, scope_id, key, value_text, value_num, value_int, value_type, origin, source_scope_id, depth, 'structural', status
FROM effective_extreme_properties;

CREATE VIEW file_effective_properties AS
SELECT file_id, key, value_text, value_num, value_int, value_type, origin, status
FROM effective_properties
WHERE scope_id = file_id AND status = 'valid';

-- 3. Links, Relations, and Symmetric Metrics
CREATE TABLE links (
  link_id         INTEGER PRIMARY KEY AUTOINCREMENT,
  source_file_id  TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
  source_block_id TEXT REFERENCES blocks(block_id) ON DELETE CASCADE,
  target_raw      TEXT NOT NULL,
  target_file_id  TEXT REFERENCES files(file_id) ON DELETE SET NULL,
  target_anchor   TEXT,
  is_embed        INTEGER NOT NULL DEFAULT 0 CHECK (is_embed IN (0, 1)),
  byte_start      INTEGER NOT NULL,
  byte_end        INTEGER NOT NULL
);

CREATE INDEX idx_links_target ON links(target_file_id);
CREATE INDEX idx_links_source ON links(source_file_id);

CREATE TABLE relation_edges (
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

CREATE VIEW note_link_metrics AS
SELECT
  f.file_id,
  (SELECT COUNT(DISTINCT l.source_file_id) FROM links l WHERE l.target_file_id = f.file_id AND l.source_file_id <> f.file_id) AS backlink_count,
  (SELECT COUNT(DISTINCT (re.predicate || char(0) || re.source_file_id)) FROM relation_edges re WHERE re.target_file_id = f.file_id AND re.source_file_id <> f.file_id AND re.origin IN ('authored', 'promoted', 'both')) AS in_degree_distinct,
  (SELECT COUNT(*) FROM relation_edges re WHERE re.target_file_id = f.file_id AND re.source_file_id <> f.file_id AND re.origin IN ('authored', 'promoted', 'both')) AS in_edge_count
FROM files f;

-- 4. Integrated Ontology Overlay Tables & Diagnostics / FTS5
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

CREATE TABLE cache_inferred_edges (
  inf_id               INTEGER PRIMARY KEY AUTOINCREMENT,
  predicate            TEXT NOT NULL,
  source_entity_id     TEXT NOT NULL REFERENCES entities(entity_id) ON DELETE CASCADE,
  target_entity_id     TEXT NOT NULL REFERENCES entities(entity_id) ON DELETE CASCADE,
  depth                INTEGER NOT NULL CHECK (depth >= 1),
  rule_kind            TEXT NOT NULL CHECK (rule_kind IN ('inverse','symmetric','sub_property','chain','transitive','derived_rule')),
  rule_id              TEXT NOT NULL DEFAULT '',
  propagated_qual_json TEXT CHECK (propagated_qual_json IS NULL OR json_valid(propagated_qual_json) = 1),
  derivation_json      TEXT NOT NULL CHECK (json_valid(derivation_json) = 1),
  UNIQUE (predicate, source_entity_id, target_entity_id, rule_kind, rule_id)
);

CREATE INDEX idx_inf_pred_src ON cache_inferred_edges(predicate, source_entity_id);
CREATE INDEX idx_inf_pred_tgt ON cache_inferred_edges(predicate, target_entity_id);

CREATE TABLE scope_schema_matches (
  scope_id        TEXT NOT NULL,
  file_id         TEXT NOT NULL,
  schema_id       TEXT NOT NULL,
  priority        INTEGER NOT NULL,
  PRIMARY KEY (scope_id, schema_id),
  FOREIGN KEY (file_id, scope_id) REFERENCES scopes(file_id, scope_id) ON DELETE CASCADE
);

CREATE TABLE diagnostics (
  diag_id         INTEGER PRIMARY KEY AUTOINCREMENT,
  file_id         TEXT REFERENCES files(file_id) ON DELETE CASCADE,
  scope_id        TEXT,
  severity        TEXT NOT NULL CHECK (severity IN ('error', 'warning', 'info')),
  code            TEXT NOT NULL,
  message         TEXT NOT NULL,
  source_tag      TEXT NOT NULL,
  property_id     INTEGER,
  schema_id       TEXT,
  key             TEXT,
  byte_start      INTEGER,
  byte_end        INTEGER
);

CREATE VIRTUAL TABLE note_fts USING fts5(
  file_id UNINDEXED,
  title,
  body,
  tags
);
