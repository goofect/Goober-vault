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

/// The schema the index is created from: the contract file itself (REQ-STO-25).
pub(super) const SCHEMA: &str = include_str!("../../../../docs/contracts/schema.sql");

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
