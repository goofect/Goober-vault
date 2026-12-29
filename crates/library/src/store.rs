//! Store layer: one work's derived index, `library/<work-id>/index.sqlite`.
//!
//! The index is rebuildable from the source at any time. One writer (the indexer) owns
//! a write connection; searches open read-only connections, which WAL lets run while
//! the writer works, so a work is searchable between passes.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use crate::error::{Error, Result};
use crate::normalize::fold;
use crate::source::{ImportedArticle, OutgoingLink};

/// Bumped when the schema or what a pass stores changes; an index with another version
/// is deleted and rebuilt.
pub const INDEX_VERSION: u32 = 2;
/// The passes, in order (spec section 6).
pub const PASS_TITLES: u8 = 1;
pub const PASS_LEADS: u8 = 2;
pub const PASS_TEXT: u8 = 3;
pub const PASS_LINKS: u8 = 4;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS index_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS entries(key TEXT PRIMARY KEY, hash TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS articles(
  id INTEGER PRIMARY KEY,
  entry_key TEXT NOT NULL REFERENCES entries(key) ON DELETE CASCADE,
  article_id TEXT NOT NULL UNIQUE,
  norm_article_id TEXT NOT NULL,
  title TEXT NOT NULL,
  norm_title TEXT NOT NULL,
  lead TEXT NOT NULL DEFAULT '',
  categories_json TEXT NOT NULL DEFAULT '[]',
  source_ref TEXT NOT NULL,
  license TEXT,
  source_url TEXT,
  pass INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS articles_norm_title ON articles(norm_title);
CREATE INDEX IF NOT EXISTS articles_norm_id ON articles(norm_article_id);
CREATE INDEX IF NOT EXISTS articles_entry ON articles(entry_key);
CREATE INDEX IF NOT EXISTS articles_pass ON articles(pass, id);
CREATE TABLE IF NOT EXISTS aliases(
  article_id INTEGER NOT NULL REFERENCES articles(id) ON DELETE CASCADE,
  alias TEXT NOT NULL,
  norm_alias TEXT NOT NULL,
  redirect INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS aliases_norm ON aliases(norm_alias);
CREATE INDEX IF NOT EXISTS aliases_article ON aliases(article_id);
CREATE TABLE IF NOT EXISTS redirects(
  entry_key TEXT NOT NULL REFERENCES entries(key) ON DELETE CASCADE,
  source_id TEXT NOT NULL,
  norm_source TEXT NOT NULL,
  alias TEXT NOT NULL,
  target TEXT NOT NULL,
  norm_target TEXT NOT NULL,
  dst_id INTEGER
);
CREATE INDEX IF NOT EXISTS redirects_source ON redirects(source_id);
CREATE INDEX IF NOT EXISTS redirects_norm_source ON redirects(norm_source);
CREATE TABLE IF NOT EXISTS article_targets(
  src_id INTEGER NOT NULL REFERENCES articles(id) ON DELETE CASCADE,
  by_title INTEGER NOT NULL,
  norm_target TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS article_targets_src ON article_targets(src_id);
CREATE TABLE IF NOT EXISTS article_links(
  src_id INTEGER NOT NULL REFERENCES articles(id) ON DELETE CASCADE,
  dst_id INTEGER NOT NULL REFERENCES articles(id) ON DELETE CASCADE,
  PRIMARY KEY(src_id, dst_id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS article_links_dst ON article_links(dst_id);
CREATE TABLE IF NOT EXISTS categories(
  article_id INTEGER NOT NULL REFERENCES articles(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  norm_name TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS categories_norm ON categories(norm_name);
CREATE INDEX IF NOT EXISTS categories_article ON categories(article_id);
CREATE VIRTUAL TABLE IF NOT EXISTS article_fts USING fts5(
  title, aliases, lead, body, tokenize = 'unicode61 remove_diacritics 2'
);
"#;

pub(crate) fn configure(connection: &Connection, writer: bool) -> Result<()> {
    connection.busy_timeout(Duration::from_secs(5))?;
    if writer {
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        connection.pragma_update(None, "journal_size_limit", 64 * 1024 * 1024)?;
    }
    connection.pragma_update(None, "foreign_keys", "ON")?;
    Ok(())
}

/// One article row as the readers see it.
#[derive(Debug, Clone, PartialEq)]
pub struct ArticleRow {
    pub rowid: i64,
    pub article_id: String,
    pub title: String,
    pub lead: String,
    pub entry_key: String,
    pub categories: Vec<String>,
    pub license: Option<String>,
    pub source_url: Option<String>,
}

const ARTICLE_COLUMNS: &str =
    "id, article_id, title, lead, entry_key, categories_json, license, source_url";

fn article_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ArticleRow> {
    let categories: String = row.get(5)?;
    Ok(ArticleRow {
        rowid: row.get(0)?,
        article_id: row.get(1)?,
        title: row.get(2)?,
        lead: row.get(3)?,
        entry_key: row.get(4)?,
        categories: serde_json::from_str(&categories).unwrap_or_default(),
        license: row.get(6)?,
        source_url: row.get(7)?,
    })
}

pub struct WorkIndex {
    connection: Connection,
}

impl WorkIndex {
    /// Opens the writer, creating the index. An index from another version is removed
    /// and created again.
    pub fn open_writer(path: &Path) -> Result<Self> {
        notes_core::index::ensure_supported_sqlite_version()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(Error::io(parent))?;
        }
        if path.exists() {
            let stale = match Self::open_reader(path) {
                Ok(Some(reader)) => {
                    reader.meta("index_version")?.as_deref() != Some(&INDEX_VERSION.to_string())
                }
                _ => true,
            };
            if stale {
                remove_database(path)?;
            }
        }
        let connection = Connection::open(path)?;
        configure(&connection, true)?;
        connection.execute_batch(SCHEMA)?;
        let index = Self { connection };
        if index.meta("index_version")?.is_none() {
            index.set_meta("index_version", &INDEX_VERSION.to_string())?;
        }
        Ok(index)
    }

    /// Opens a read-only connection, or `None` when the index does not exist yet.
    pub fn open_reader(path: &Path) -> Result<Option<Self>> {
        if !path.exists() {
            return Ok(None);
        }
        notes_core::index::ensure_supported_sqlite_version()?;
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        configure(&connection, false)?;
        let has_schema: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'articles')",
            [],
            |row| row.get(0),
        )?;
        Ok(has_schema.then_some(Self { connection }))
    }

    pub(crate) fn connection(&self) -> &Connection {
        &self.connection
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .connection
            .query_row(
                "SELECT value FROM index_meta WHERE key = ?1",
                [key],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.connection.execute(
            "INSERT INTO index_meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    pub fn begin(&self) -> Result<rusqlite::Transaction<'_>> {
        Ok(self.connection.unchecked_transaction()?)
    }

    pub fn stored_entries(&self) -> Result<HashMap<String, String>> {
        let mut statement = self.connection.prepare("SELECT key, hash FROM entries")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Deletes an entry and everything derived from it.
    pub fn remove_entry(&self, key: &str) -> Result<()> {
        self.connection.execute(
            "DELETE FROM article_fts WHERE rowid IN (SELECT id FROM articles WHERE entry_key = ?1)",
            [key],
        )?;
        self.connection
            .execute("DELETE FROM entries WHERE key = ?1", [key])?;
        Ok(())
    }

    pub fn insert_entry(&self, key: &str, hash: &str) -> Result<()> {
        self.connection.execute(
            "INSERT INTO entries(key, hash) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET hash = excluded.hash",
            [key, hash],
        )?;
        Ok(())
    }

    /// Pass 1: the article's title and aliases. Returns `false` when its ID collides with
    /// another entry's article even with the entry path as ID.
    pub fn insert_article(&self, entry_key: &str, article: &ImportedArticle) -> Result<bool> {
        let mut inserted = None;
        for article_id in [article.article_id.as_str(), entry_key] {
            let result = self.connection.execute(
                "INSERT INTO articles(entry_key, article_id, norm_article_id, title, norm_title,
                   source_ref, license, source_url, pass)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?1, ?6, ?7, ?8)",
                params![
                    entry_key,
                    article_id,
                    fold(article_id),
                    article.title,
                    fold(&article.title),
                    article.license,
                    article.source_url,
                    PASS_TITLES,
                ],
            );
            match result {
                Ok(_) => {
                    inserted = Some(self.connection.last_insert_rowid());
                    break;
                }
                Err(rusqlite::Error::SqliteFailure(error, _))
                    if error.code == rusqlite::ErrorCode::ConstraintViolation => {}
                Err(error) => return Err(error.into()),
            }
        }
        let Some(rowid) = inserted else {
            return Ok(false);
        };
        let mut statement = self.connection.prepare_cached(
            "INSERT INTO aliases(article_id, alias, norm_alias, redirect) VALUES (?1, ?2, ?3, 0)",
        )?;
        let title = fold(&article.title);
        let mut seen = std::collections::HashSet::new();
        for alias in &article.aliases {
            let norm = fold(alias);
            if !norm.is_empty() && norm != title && seen.insert(norm.clone()) {
                statement.execute(params![rowid, alias, norm])?;
            }
        }
        Ok(true)
    }

    pub fn insert_redirect(
        &self,
        entry_key: &str,
        source_id: &str,
        alias: &str,
        target: &str,
    ) -> Result<()> {
        self.connection.execute(
            "INSERT INTO redirects(entry_key, source_id, norm_source, alias, target, norm_target)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                entry_key,
                source_id,
                fold(source_id),
                alias,
                target,
                fold(target)
            ],
        )?;
        Ok(())
    }

    /// Turns every redirect whose target exists into an alias of that one article: the
    /// exact ID first, then the first that matches folded.
    pub fn apply_redirects(&self) -> Result<()> {
        self.connection.execute_batch(
            "DELETE FROM aliases WHERE redirect = 1;
             UPDATE redirects SET dst_id = coalesce(
               (SELECT id FROM articles WHERE article_id = redirects.target),
               (SELECT id FROM articles WHERE norm_article_id = redirects.norm_target
                ORDER BY id LIMIT 1));",
        )?;
        let mut statement = self
            .connection
            .prepare("SELECT alias, dst_id FROM redirects WHERE dst_id IS NOT NULL")?;
        let rows: Vec<(String, i64)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut insert = self.connection.prepare_cached(
            "INSERT INTO aliases(article_id, alias, norm_alias, redirect) VALUES (?1, ?2, ?3, 1)",
        )?;
        for (alias, rowid) in rows {
            insert.execute(params![rowid, alias, fold(&alias)])?;
        }
        Ok(())
    }

    /// The article a redirect with this name leads to.
    fn redirected(&self, column: &str, value: &str) -> Result<Option<ArticleRow>> {
        Ok(self
            .connection
            .query_row(
                &format!(
                    "SELECT {ARTICLE_COLUMNS} FROM articles WHERE id =
                     (SELECT dst_id FROM redirects WHERE {column} = ?1 AND dst_id IS NOT NULL
                      LIMIT 1)"
                ),
                [value],
                article_row,
            )
            .optional()?)
    }

    /// Articles waiting for `pass`, oldest first: `(rowid, entry_key)`.
    pub fn waiting(&self, pass: u8, limit: usize) -> Result<Vec<(i64, String)>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT id, entry_key FROM articles WHERE pass < ?1 ORDER BY id LIMIT ?2",
        )?;
        let rows = statement.query_map(params![pass, limit as i64], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn count_waiting(&self, pass: u8) -> Result<u64> {
        Ok(self.connection.query_row(
            "SELECT count(*) FROM articles WHERE pass < ?1",
            [pass],
            |row| row.get::<_, i64>(0),
        )? as u64)
    }

    /// Pass 2: the lead, and the search row with title, aliases and lead.
    pub fn store_lead(&self, rowid: i64, article: &ImportedArticle) -> Result<()> {
        let (title, aliases): (String, String) = self.connection.query_row(
            "SELECT a.title, coalesce((SELECT group_concat(alias, ' ; ') FROM aliases WHERE article_id = a.id), '')
             FROM articles a WHERE a.id = ?1",
            [rowid],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        self.connection
            .execute("DELETE FROM article_fts WHERE rowid = ?1", [rowid])?;
        self.connection.execute(
            "INSERT INTO article_fts(rowid, title, aliases, lead, body) VALUES (?1, ?2, ?3, ?4, '')",
            params![rowid, title, aliases, article.lead],
        )?;
        self.connection.execute(
            "UPDATE articles SET lead = ?2, pass = ?3 WHERE id = ?1",
            params![rowid, article.lead, PASS_LEADS],
        )?;
        Ok(())
    }

    /// Pass 3: the full text, unless the work is indexed in the lighter mode.
    pub fn store_text(&self, rowid: i64, body: Option<&str>) -> Result<()> {
        if let Some(body) = body {
            self.connection.execute(
                "UPDATE article_fts SET body = ?2 WHERE rowid = ?1",
                params![rowid, body],
            )?;
        }
        self.connection.execute(
            "UPDATE articles SET pass = ?2 WHERE id = ?1",
            params![rowid, PASS_TEXT],
        )?;
        Ok(())
    }

    /// Pass 4: categories and the article's outgoing link targets.
    pub fn store_links(&self, rowid: i64, article: &ImportedArticle) -> Result<()> {
        self.connection
            .execute("DELETE FROM categories WHERE article_id = ?1", [rowid])?;
        self.connection
            .execute("DELETE FROM article_targets WHERE src_id = ?1", [rowid])?;
        let mut categories = article.categories.clone();
        categories.dedup();
        {
            let mut insert = self.connection.prepare_cached(
                "INSERT INTO categories(article_id, name, norm_name) VALUES (?1, ?2, ?3)",
            )?;
            for category in &categories {
                insert.execute(params![rowid, category, fold(category)])?;
            }
            let mut target = self.connection.prepare_cached(
                "INSERT INTO article_targets(src_id, by_title, norm_target) VALUES (?1, ?2, ?3)",
            )?;
            for link in article.outgoing_links.iter().take(2000) {
                let (by_title, value) = match link {
                    OutgoingLink::Article(id) => (0, id),
                    OutgoingLink::Title(title) => (1, title),
                };
                target.execute(params![rowid, by_title, fold(value)])?;
            }
        }
        self.connection.execute(
            "UPDATE articles SET categories_json = ?2, pass = ?3 WHERE id = ?1",
            params![
                rowid,
                serde_json::to_string(&categories).unwrap_or_else(|_| "[]".into()),
                PASS_LINKS
            ],
        )?;
        Ok(())
    }

    /// Resolves every stored link target to an article, after pass 4.
    pub fn rebuild_links(&self) -> Result<()> {
        self.connection.execute_batch(
            "DELETE FROM article_links;
             INSERT OR IGNORE INTO article_links(src_id, dst_id)
               SELECT t.src_id, a.id FROM article_targets t
               JOIN articles a ON t.by_title = 0 AND a.norm_article_id = t.norm_target
               WHERE a.id != t.src_id;
             INSERT OR IGNORE INTO article_links(src_id, dst_id)
               SELECT t.src_id, r.dst_id FROM article_targets t
               JOIN redirects r ON r.rowid = (SELECT rowid FROM redirects
                 WHERE norm_source = t.norm_target AND dst_id IS NOT NULL LIMIT 1)
               WHERE t.by_title = 0 AND r.dst_id != t.src_id;
             INSERT OR IGNORE INTO article_links(src_id, dst_id)
               SELECT t.src_id, a.id FROM article_targets t
               JOIN articles a ON t.by_title = 1 AND a.norm_title = t.norm_target
               WHERE a.id != t.src_id;
             INSERT OR IGNORE INTO article_links(src_id, dst_id)
               SELECT t.src_id, al.article_id FROM article_targets t
               JOIN aliases al ON t.by_title = 1 AND al.norm_alias = t.norm_target
               WHERE al.article_id != t.src_id;",
        )?;
        Ok(())
    }

    pub fn article_count(&self) -> Result<u64> {
        Ok(self
            .connection
            .query_row("SELECT count(*) FROM articles", [], |row| {
                row.get::<_, i64>(0)
            })? as u64)
    }

    // ------------------------------------------------------------------ readers

    pub fn article_by_rowid(&self, rowid: i64) -> Result<Option<ArticleRow>> {
        Ok(self
            .connection
            .query_row(
                &format!("SELECT {ARTICLE_COLUMNS} FROM articles WHERE id = ?1"),
                [rowid],
                article_row,
            )
            .optional()?)
    }

    /// Finds an article by ID: exact, then as a redirect's name, then both folded, then by
    /// the last segment as a title or alias (spec section 8, "falling back to title").
    pub fn find_article(&self, article_id: &str) -> Result<Option<ArticleRow>> {
        let exact = self
            .connection
            .query_row(
                &format!("SELECT {ARTICLE_COLUMNS} FROM articles WHERE article_id = ?1"),
                [article_id],
                article_row,
            )
            .optional()?;
        if exact.is_some() {
            return Ok(exact);
        }
        if let Some(row) = self.redirected("source_id", article_id)? {
            return Ok(Some(row));
        }
        let folded = self
            .connection
            .query_row(
                &format!(
                    "SELECT {ARTICLE_COLUMNS} FROM articles WHERE norm_article_id = ?1 ORDER BY id LIMIT 1"
                ),
                [fold(article_id)],
                article_row,
            )
            .optional()?;
        if folded.is_some() {
            return Ok(folded);
        }
        if let Some(row) = self.redirected("norm_source", &fold(article_id))? {
            return Ok(Some(row));
        }
        let title = article_id.rsplit('/').next().unwrap_or(article_id);
        Ok(self.titled(&fold(title), 1)?.into_iter().next())
    }

    /// Articles whose folded title, or failing that an alias, equals `norm`.
    pub fn titled(&self, norm: &str, limit: usize) -> Result<Vec<ArticleRow>> {
        let mut statement = self.connection.prepare_cached(&format!(
            "SELECT {ARTICLE_COLUMNS} FROM articles WHERE norm_title = ?1 ORDER BY id LIMIT ?2"
        ))?;
        let mut rows: Vec<ArticleRow> = statement
            .query_map(params![norm, limit as i64], article_row)?
            .collect::<rusqlite::Result<_>>()?;
        if rows.is_empty() {
            rows = self.aliased(norm, limit)?;
        }
        Ok(rows)
    }

    pub fn aliased(&self, norm: &str, limit: usize) -> Result<Vec<ArticleRow>> {
        let mut statement = self.connection.prepare_cached(&format!(
            "SELECT DISTINCT {} FROM aliases al JOIN articles a ON a.id = al.article_id
             WHERE al.norm_alias = ?1 ORDER BY a.id LIMIT ?2",
            ARTICLE_COLUMNS
                .split(", ")
                .map(|column| format!("a.{column}"))
                .collect::<Vec<_>>()
                .join(", ")
        ))?;
        Ok(statement
            .query_map(params![norm, limit as i64], article_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn aliases_of(&self, rowid: i64) -> Result<Vec<String>> {
        let mut statement = self
            .connection
            .prepare_cached("SELECT alias FROM aliases WHERE article_id = ?1 ORDER BY rowid")?;
        Ok(statement
            .query_map([rowid], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Articles linked from `rowid`.
    pub fn neighbors(&self, rowid: i64, limit: usize) -> Result<Vec<i64>> {
        let mut statement = self
            .connection
            .prepare_cached("SELECT dst_id FROM article_links WHERE src_id = ?1 LIMIT ?2")?;
        Ok(statement
            .query_map(params![rowid, limit as i64], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn in_category(&self, rowid: i64, norm_category: &str) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM categories WHERE article_id = ?1 AND norm_name = ?2)",
            params![rowid, norm_category],
            |row| row.get(0),
        )?)
    }
}

/// Deletes a SQLite file with its WAL and shared-memory files.
pub(crate) fn remove_database(path: &Path) -> Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let file = std::path::PathBuf::from(format!("{}{suffix}", path.display()));
        match std::fs::remove_file(&file) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(Error::Io {
                    path: file,
                    source: error,
                });
            }
        }
    }
    Ok(())
}
