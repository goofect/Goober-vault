//! Read-only checks against this device's unsaved-draft store. Kept apart from the
//! session so lower layers (migrations, the CLI) can ask about drafts without opening one.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::{Error, Result};

/// Checks this device's saved draft for one vault-relative note path without creating or
/// changing the draft database. A vault with no identity cannot have a persisted draft.
pub fn note_has_unsaved_draft(
    root: impl AsRef<Path>,
    data_dir: impl AsRef<Path>,
    note_path: &str,
) -> Result<bool> {
    let root_path = root.as_ref();
    let root = root_path.canonicalize().map_err(|source| Error::Io {
        path: root_path.to_path_buf(),
        source,
    })?;
    let Some(vault_id) = crate::identity::read_vault_id(&root)? else {
        return Ok(false);
    };
    let drafts_path =
        crate::identity::store_dir(data_dir.as_ref(), &vault_id).join("drafts.sqlite");
    if !drafts_path.try_exists().map_err(|source| Error::Io {
        path: drafts_path.clone(),
        source,
    })? {
        return Ok(false);
    }
    let canonical_drafts_path = drafts_path.canonicalize().map_err(|source| Error::Io {
        path: drafts_path.clone(),
        source,
    })?;
    if canonical_drafts_path.starts_with(&root) {
        return Err(Error::IndexInsideVault(canonical_drafts_path));
    }
    crate::index::ensure_supported_sqlite_version()?;
    let connection =
        Connection::open_with_flags(canonical_drafts_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|error| Error::Catalog(format!("could not read draft store: {error}")))?;
    connection
        .busy_timeout(Duration::from_secs(2))
        .map_err(|error| Error::Catalog(format!("could not read draft store: {error}")))?;
    connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM drafts WHERE path = ?1)",
            [note_path],
            |row| row.get(0),
        )
        .map_err(|error| Error::Catalog(format!("could not read draft store: {error}")))
}
