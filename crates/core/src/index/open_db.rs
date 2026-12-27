//! Opening index connections, full-text query text, titles and diagnostic kinds as stored.

use super::*;

impl OpenFailure {
    pub(super) fn from_sql(error: rusqlite::Error) -> Self {
        if is_corrupt_sqlite_error(&error) {
            Self::Rebuild(error.to_string())
        } else {
            Self::Fatal(error)
        }
    }

    pub(super) fn into_sql(self) -> rusqlite::Error {
        match self {
            Self::Rebuild(reason) => rusqlite::Error::InvalidParameterName(reason),
            Self::Fatal(error) => error,
        }
    }
}

pub(super) fn memory_flags() -> OpenFlags {
    OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
}

pub(super) fn try_open(path: &Path) -> std::result::Result<Connection, OpenFailure> {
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
pub(super) fn fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split_whitespace()
        .filter(|t| t.chars().any(char::is_alphanumeric))
        .map(|t| format!("\"{}\"*", t.replace('"', "\"\"")))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

pub(super) fn note_title(entry: &TreeEntry) -> String {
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
            DiagnosticKind::NoteEmptied => "note_emptied",
            DiagnosticKind::FileUnavailable => "file_unavailable",
            DiagnosticKind::Downloading => "downloading",
            DiagnosticKind::HydrationTimeout => "hydration_timeout",
            DiagnosticKind::ConflictCopy => "conflict_copy",
            DiagnosticKind::MetadataConflict => "metadata_conflict",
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
            DiagnosticKind::InvalidConceptDeclaration => "invalid_concept_declaration",
            DiagnosticKind::InvalidInferenceRule => "invalid_inference_rule",
            DiagnosticKind::InvalidMappingDeclaration => "invalid_mapping_declaration",
        }
    }

    pub(super) fn parse(s: &str) -> Option<DiagnosticKind> {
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
            DiagnosticKind::NoteEmptied,
            DiagnosticKind::FileUnavailable,
            DiagnosticKind::Downloading,
            DiagnosticKind::HydrationTimeout,
            DiagnosticKind::ConflictCopy,
            DiagnosticKind::MetadataConflict,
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
            DiagnosticKind::InvalidConceptDeclaration,
            DiagnosticKind::InvalidInferenceRule,
            DiagnosticKind::InvalidMappingDeclaration,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }
}
