use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not a folder: {0}")]
    NotAFolder(PathBuf),
    #[error("not in this vault: {0}")]
    NotInVault(String),
    #[error("not a note: {0}")]
    NotANote(String),
    #[error("cannot save a note that is not valid UTF-8: {0}")]
    InvalidEncoding(String),
    /// The file's permissions do not let this user change it (REQ-STO-29).
    #[error(
        "{0} is read-only: its file permissions do not allow changing it, so nothing was written"
    )]
    ReadOnlyFile(String),
    #[error("could not read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("file contents are unavailable: {0}")]
    FileUnavailable(String),
    #[error("the index must live outside the vault: {0}")]
    IndexInsideVault(PathBuf),
    #[error("the index and draft store cannot live in the synced folder {1}: {0}")]
    IndexInSyncRoot(PathBuf, PathBuf),
    #[error("the index and draft store cannot live on a network drive: {0}")]
    IndexOnNetworkDrive(PathBuf),
    #[error("invalid vault identity: {0}")]
    InvalidVaultIdentity(String),
    #[error(
        "this folder has the same vault identity ({vault_id}) as {other}; say whether it is a copy or the same vault moved here"
    )]
    DuplicateVaultId { vault_id: String, other: PathBuf },
    #[error("this vault is open read-only: no local folder can hold its index and drafts")]
    ReadOnly,
    #[error("SQLite {0} is too old; this app requires SQLite 3.54.1 or later")]
    UnsupportedSqliteVersion(String),
    #[error("index error: {0}")]
    Index(#[from] rusqlite::Error),
    #[error("could not watch the folder: {0}")]
    Watch(#[from] notify::Error),
    #[error("not a valid name: {0}")]
    InvalidPath(String),
    #[error("already exists: {0}")]
    AlreadyExists(String),
    #[error("there is no rename to undo")]
    NothingToUndo,
    #[error("a property value can only move within one note")]
    CrossNoteMove,
    #[error("catalog error: {0}")]
    Catalog(String),
    #[error("transfer error: {0}")]
    Transfer(String),
    #[error("property patch rejected: {0}")]
    UnsafePatch(String),
    #[error("formula error: {0}")]
    Formula(String),
    #[error("invalid query: {0}")]
    InvalidQuery(String),
    /// A key or value that the index schema cannot store exactly (see `index_keys`).
    #[error("cannot index value: {0}")]
    InvalidIndexValue(String),
    /// A revision or the referrer set changed after a block move was planned. Nothing was written.
    #[error("{0}")]
    StalePlan(String),
    /// The selected block is not in the revision any more.
    #[error("{0}")]
    BlockGone(String),
    /// The selected block identity matches more than one block in the note.
    #[error("{0}")]
    BlockAmbiguous(String),
    /// The block's kind has no safe place for an authored anchor.
    #[error("{0}")]
    BlockNotPortable(String),
    /// An authored anchor is duplicated, so it cannot identify one block.
    #[error("{0}")]
    DuplicateAnchor(String),
    /// More than one working schema file declares this schema ID.
    #[error("{0}")]
    DuplicateSchemaId(String),
    /// No working file or catalog version exists for this schema ID.
    #[error("{0}")]
    SchemaNotFound(String),
    /// A live-parse feed for a revision that is not newer than the live document's.
    #[error("{0}")]
    LiveStale(String),
    /// No live document is open under this key, or its edits could not be applied.
    #[error("{0}")]
    Live(String),
    /// A context slice's `max_chars` cannot hold even the start note's header and the
    /// reserved left-out marker (D127). `needed` is the character count that would fit.
    #[error("context_limit_too_small: need {needed} characters")]
    ContextLimitTooSmall { needed: usize },
    /// An attachment is bigger than the app will save from a paste or drop.
    #[error("that file is {size} bytes; attachments over {limit} bytes are not saved")]
    AttachmentTooLarge { size: usize, limit: usize },
    /// A collaboration request on a shared note could not be carried out (W7).
    #[error("{0}")]
    Collab(String),
    /// The `.md` file is not the version a compare was resolved against (REQ-EDT-16).
    #[error("{0}")]
    CollabStaleDisk(String),
}

impl Error {
    /// A short, stable code for the Host API, so the UI can tell errors apart without parsing text.
    pub fn code(&self) -> &'static str {
        match self {
            Error::NotAFolder(_) => "not_a_folder",
            Error::NotInVault(_) => "not_in_vault",
            Error::NotANote(_) => "not_a_note",
            Error::InvalidEncoding(_) => "invalid_encoding",
            Error::ReadOnlyFile(_) => "read_only_file",
            Error::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound => {
                "not_found"
            }
            Error::Io { .. } => "io",
            Error::FileUnavailable(_) => "file_unavailable",
            Error::IndexInsideVault(_) => "index_inside_vault",
            Error::IndexInSyncRoot(..) => "index_in_sync_root",
            Error::IndexOnNetworkDrive(_) => "index_on_network_drive",
            Error::InvalidVaultIdentity(_) => "invalid_vault_identity",
            Error::DuplicateVaultId { .. } => "duplicate_vault_id",
            Error::ReadOnly => "read_only",
            Error::UnsupportedSqliteVersion(_) => "unsupported_sqlite",
            Error::Index(e) if Self::is_busy(e) => "index_busy",
            Error::Index(_) => "index",
            Error::Watch(_) => "watch",
            Error::InvalidPath(_) => "invalid_path",
            Error::AlreadyExists(_) => "already_exists",
            Error::NothingToUndo => "nothing_to_undo",
            Error::CrossNoteMove => "cross_note_move",
            Error::Catalog(_) => "catalog",
            Error::Transfer(_) => "transfer",
            Error::UnsafePatch(_) => "unsafe_patch",
            Error::Formula(_) => "formula",
            Error::InvalidQuery(_) => "invalid_query",
            Error::InvalidIndexValue(_) => "invalid_index_value",
            Error::StalePlan(_) => "stale_plan",
            Error::BlockGone(_) => "block_gone",
            Error::BlockAmbiguous(_) => "block_ambiguous",
            Error::BlockNotPortable(_) => "block_not_portable",
            Error::DuplicateAnchor(_) => "duplicate_anchor",
            Error::DuplicateSchemaId(_) => "duplicate_schema_id",
            Error::SchemaNotFound(_) => "schema_not_found",
            Error::LiveStale(_) => "live_stale",
            Error::Live(_) => "live",
            Error::ContextLimitTooSmall { .. } => "context_limit_too_small",
            Error::AttachmentTooLarge { .. } => "attachment_too_large",
            Error::Collab(_) => "collab",
            Error::CollabStaleDisk(_) => "stale_disk",
        }
    }
}

impl Error {
    /// A lock timeout: retrying later can succeed.
    pub fn is_busy(e: &rusqlite::Error) -> bool {
        matches!(
            e.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        )
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_io_paths_have_a_stable_not_found_code() {
        let error = Error::Io {
            path: PathBuf::from("note.md"),
            source: std::io::Error::from(std::io::ErrorKind::NotFound),
        };
        assert_eq!(error.code(), "not_found");
    }

    #[test]
    fn invalid_typed_queries_have_a_stable_code() {
        assert_eq!(
            Error::InvalidQuery("bad filter".into()).code(),
            "invalid_query"
        );
    }

    #[test]
    fn block_operation_refusals_have_distinct_codes() {
        let codes = [
            Error::StalePlan(String::new()).code(),
            Error::BlockGone(String::new()).code(),
            Error::BlockAmbiguous(String::new()).code(),
            Error::BlockNotPortable(String::new()).code(),
            Error::DuplicateAnchor(String::new()).code(),
        ];
        assert_eq!(
            codes,
            [
                "stale_plan",
                "block_gone",
                "block_ambiguous",
                "block_not_portable",
                "duplicate_anchor"
            ]
        );
    }
}
