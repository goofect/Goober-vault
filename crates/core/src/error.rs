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
    #[error("could not read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("the index must live outside the vault: {0}")]
    IndexInsideVault(PathBuf),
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
    #[error("catalog error: {0}")]
    Catalog(String),
    #[error("transfer error: {0}")]
    Transfer(String),
    #[error("property patch rejected: {0}")]
    UnsafePatch(String),
    #[error("formula error: {0}")]
    Formula(String),
}

impl Error {
    /// A short, stable code for the Host API, so the UI can tell errors apart without parsing text.
    pub fn code(&self) -> &'static str {
        match self {
            Error::NotAFolder(_) => "not_a_folder",
            Error::NotInVault(_) => "not_in_vault",
            Error::NotANote(_) => "not_a_note",
            Error::InvalidEncoding(_) => "invalid_encoding",
            Error::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound => {
                "not_found"
            }
            Error::Io { .. } => "io",
            Error::IndexInsideVault(_) => "index_inside_vault",
            Error::Index(e) if Self::is_busy(e) => "index_busy",
            Error::Index(_) => "index",
            Error::Watch(_) => "watch",
            Error::InvalidPath(_) => "invalid_path",
            Error::AlreadyExists(_) => "already_exists",
            Error::NothingToUndo => "nothing_to_undo",
            Error::Catalog(_) => "catalog",
            Error::Transfer(_) => "transfer",
            Error::UnsafePatch(_) => "unsafe_patch",
            Error::Formula(_) => "formula",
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
}
