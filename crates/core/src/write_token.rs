//! Short lived fingerprints for files written by this process. Watcher events are ignored
//! only while the on-disk bytes still match the issued token.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const TOKEN_TTL: Duration = Duration::from_secs(3);

#[derive(Clone)]
struct Token {
    hash: Option<String>,
    expires_at: Instant,
}

static TOKENS: OnceLock<Mutex<HashMap<PathBuf, Token>>> = OnceLock::new();

fn tokens() -> &'static Mutex<HashMap<PathBuf, Token>> {
    TOKENS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn issue_bytes(path: &Path, bytes: &[u8]) {
    tokens().lock().unwrap().insert(
        path.to_path_buf(),
        Token {
            hash: Some(blake3::hash(bytes).to_hex().to_string()),
            expires_at: Instant::now() + TOKEN_TTL,
        },
    );
}

/// Like [`issue_bytes`], for a file whose final BLAKE3 hash is already known, such as a
/// catalog segment after an append.
pub(crate) fn issue_hash(path: &Path, hash: String) {
    tokens().lock().unwrap().insert(
        path.to_path_buf(),
        Token {
            hash: Some(hash),
            expires_at: Instant::now() + TOKEN_TTL,
        },
    );
}

pub(crate) fn issue_absent(path: &Path) {
    tokens().lock().unwrap().insert(
        path.to_path_buf(),
        Token {
            hash: None,
            expires_at: Instant::now() + TOKEN_TTL,
        },
    );
}

fn file_hash(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

pub(crate) fn is_own_write(path: &Path) -> bool {
    let now = Instant::now();
    let token = {
        let mut tokens = tokens().lock().unwrap();
        tokens.retain(|_, token| token.expires_at > now);
        tokens.get(path).cloned()
    };
    let Some(token) = token else {
        return false;
    };
    let matches = match token.hash {
        Some(expected) => file_hash(path).is_ok_and(|actual| actual == expected),
        None => !path.exists(),
    };
    if !matches {
        tokens().lock().unwrap().remove(path);
    }
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_matches_only_the_issued_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        std::fs::write(&path, "app edit").unwrap();
        issue_bytes(&path, b"app edit");
        assert!(is_own_write(&path));

        std::fs::write(&path, "external edit").unwrap();
        assert!(!is_own_write(&path));
    }

    #[test]
    fn deletion_token_matches_only_an_absent_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        issue_absent(&path);
        assert!(is_own_write(&path));

        std::fs::write(&path, "external create").unwrap();
        assert!(!is_own_write(&path));
    }
}
