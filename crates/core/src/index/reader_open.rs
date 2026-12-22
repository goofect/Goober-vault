//! Read-only index connections and saved-view cancellation.

use super::*;

impl Deref for OwnedConnection {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Deref for BorrowedConnection<'_> {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        self.0
    }
}

pub(super) fn check_saved_view_cancelled(cancelled: &dyn Fn() -> bool) -> Result<()> {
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
            "SELECT file_id, path, content_hash FROM files LIMIT 0",
            "SELECT block_id, file_id, ordinal, kind FROM blocks LIMIT 0",
            "SELECT prop_id, file_id, key, value_type FROM properties LIMIT 0",
            "SELECT rowid, file_id, title, body, tags FROM note_fts LIMIT 0",
        ] {
            conn.prepare(query)?;
        }
        Ok(IndexReader {
            conn: OwnedConnection(conn),
        })
    }

    pub(super) fn borrowed<'a>(conn: &'a Connection) -> IndexReader<BorrowedConnection<'a>> {
        IndexReader {
            conn: BorrowedConnection(conn),
        }
    }
}
