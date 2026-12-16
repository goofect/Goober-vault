//! Domain layer: the library's typed errors, each with a stable code for the Host API.

use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("library database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Core(#[from] notes_core::Error),
    #[error("this is not a supported reference work: {0}")]
    UnsupportedSource(String),
    #[error("the work could not be read: {0}")]
    Malformed(String),
    #[error("the work is larger than the library accepts: {0}")]
    LimitExceeded(String),
    #[error("no work with ID {0} is in the library")]
    UnknownWork(String),
    #[error("no article {article} is in {work}")]
    UnknownArticle { work: String, article: String },
    #[error("the source of {0} cannot be read right now")]
    WorkUnavailable(String),
    #[error("this work is already in the library as {0}")]
    AlreadyAdded(String),
    #[error("the library cannot live inside a vault: {0}")]
    InsideVault(PathBuf),
    #[error("{0}")]
    InvalidRequest(String),
}

impl Error {
    /// The stable code the Host API returns with the message.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io { .. } => "io",
            Self::Sqlite(error) if is_busy(error) => "library_busy",
            Self::Sqlite(_) => "library_database",
            Self::Core(error) => error.code(),
            Self::UnsupportedSource(_) => "unsupported_source",
            Self::Malformed(_) => "malformed_source",
            Self::LimitExceeded(_) => "source_limit_exceeded",
            Self::UnknownWork(_) => "unknown_work",
            Self::UnknownArticle { .. } => "unknown_article",
            Self::WorkUnavailable(_) => "work_unavailable",
            Self::AlreadyAdded(_) => "work_already_added",
            Self::InsideVault(_) => "library_inside_vault",
            Self::InvalidRequest(_) => "invalid_request",
        }
    }

    pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Error {
        let path = path.into();
        move |source| Error::Io { path, source }
    }
}

fn is_busy(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}
