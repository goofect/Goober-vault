//! Writing the app's own files whole, and short lived fingerprints for files written by this
//! process. Watcher events are ignored only while the on-disk bytes still match the issued
//! token.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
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
thread_local! {
    /// Stops the next catalog write halfway, as a crash or a full disk would.
    pub(crate) static TRUNCATE_NEXT_WRITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Refuses hard links, as FAT and exFAT disks and some network shares do.
    pub(crate) static NO_HARD_LINKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn write_synced(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    #[cfg(test)]
    if TRUNCATE_NEXT_WRITE.replace(false) {
        file.write_all(&bytes[..bytes.len() / 2])?;
        return Err(io::Error::other("injected partial write"));
    }
    file.write_all(bytes)?;
    file.sync_all()
}

fn hard_link(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(test)]
    if NO_HARD_LINKS.get() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    fs::hard_link(from, to)
}

/// The name of the file that is written before it takes `name`'s place. A file name
/// may already be as long as the system allows, so only the start of it is kept.
pub(crate) fn temp_name(name: &str, unique: u128) -> String {
    let mut end = name.len().min(100);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!(".{}.{}.{unique}.tmp", &name[..end], std::process::id())
}

/// Renames without replacing: a file that appeared at `to` after the earlier check is kept.
pub(crate) fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes());
        let (a, b) = (c(from)?, c(to)?);
        // SAFETY: both are NUL-terminated strings that outlive the call.
        #[cfg(target_os = "macos")]
        let code = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_EXCL) };
        #[cfg(target_os = "linux")]
        // SAFETY: as above.
        let code = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                a.as_ptr(),
                libc::AT_FDCWD,
                b.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if code == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if !matches!(
            error.raw_os_error(),
            Some(libc::ENOTSUP | libc::EINVAL | libc::ENOSYS)
        ) {
            return Err(error);
        }
    }
    // shortcut: check then rename where the filesystem or platform has no atomic form.
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

/// Writes a complete file beside `path`, then lets `put` move it into place.
fn write_beside(
    path: &Path,
    bytes: &[u8],
    put: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    issue_bytes(path, bytes);
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("path has no parent directory"))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = parent.join(temp_name(&name, uuid::Uuid::new_v4().as_u128()));
    let result = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        write_synced(&mut file, bytes)?;
        put(&tmp)?;
        #[cfg(unix)]
        File::open(parent)?.sync_all()?;
        Ok(())
    })();
    // Already gone if it was renamed into place.
    let _ = fs::remove_file(&tmp);
    result
}

/// Creates `path` complete or not at all, and never replaces an existing file.
pub(crate) fn write_new_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // A hard link publishes the complete file atomically and refuses to replace a
    // simultaneous creator.
    write_beside(path, bytes, |tmp| match hard_link(tmp, path) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
            // A filesystem without hard links.
            rename_no_replace(tmp, path)
        }
        result => result,
    })
}

/// Replaces `path`, or creates it and its folder: always the whole file, old or new.
pub(crate) fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    write_beside(path, bytes, |tmp| fs::rename(tmp, path))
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

    #[test]
    fn a_file_with_a_very_long_name_can_be_created_and_replaced() {
        let dir = tempfile::tempdir().unwrap();
        // 245 bytes: a legal file name that leaves no room to spell it twice.
        let path = dir.path().join(format!("{}.json", "é".repeat(120)));
        write_new_atomic(&path, b"first").unwrap();
        replace_file(&path, b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
    }
}
