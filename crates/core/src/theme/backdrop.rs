//! The pictures and videos a theme can put behind the window (REQ-WRK-66). They are files of
//! the person's own in `.notes-app/backgrounds/`; a theme names one with `--backdrop-media`.

use super::*;
use crate::{Error, Result};
use std::io::Write as _;

/// The folder, from the vault's root.
pub(crate) const FOLDER: &str = ".notes-app/backgrounds";
/// A backdrop is read whole into memory, so a larger one is neither copied in nor read.
pub const BACKDROP_LIMIT_BYTES: u64 = 100 * 1024 * 1024;
/// What can be drawn behind the window: videos, then pictures (which may move).
pub const BACKDROP_EXTENSIONS: [&str; 7] = ["mp4", "webm", "gif", "webp", "png", "jpg", "jpeg"];

/// A bare file name of a kind that can be drawn.
fn valid_name(name: &str) -> bool {
    name.len() <= 200
        && !name.starts_with('.')
        && !name
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\')
        && name.rsplit_once('.').is_some_and(|(stem, extension)| {
            !stem.is_empty()
                && BACKDROP_EXTENSIONS
                    .iter()
                    .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

/// How much of the background may show through a space, in percent.
const MAX_SHOW: f64 = 70.0;

/// The CSS of a theme's background setting. None when `name` is not one.
pub(super) fn setting(
    name: &str,
    value: &Value,
) -> std::result::Result<Option<String>, ThemeError> {
    match name {
        "--backdrop-media" => value
            .as_str()
            .filter(|file| valid_name(file))
            .map(|file| Some(file.to_string()))
            .ok_or_else(|| {
                ThemeError::invalid(format!(
                    "`--backdrop-media` must be the name of a file that ends in {}.",
                    BACKDROP_EXTENSIONS.join(", ")
                ))
            }),
        "--backdrop-show" => {
            flat_amount(name, value, "%", 0.0, MAX_SHOW).map(|show| Some(format!("{show}%")))
        }
        _ => Ok(None),
    }
}

fn refused(message: impl Into<String>) -> Error {
    Error::InvalidQuery(message.into())
}

/// Copies `source` into the vault under its own name, or a free variant of it. Never
/// replaces a file. Returns the name a theme is to use.
pub(crate) fn import(root: &Path, source: &Path) -> Result<String> {
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| valid_name(name))
        .ok_or_else(|| {
            refused(format!(
                "A background is a file that ends in {}.",
                BACKDROP_EXTENSIONS.join(", ")
            ))
        })?;
    let bytes = read_json_bytes(source, BACKDROP_LIMIT_BYTES)
        .map_err(|_| too_large_or_unread(source))?
        .ok_or_else(|| refused("That file is gone."))?;
    let folder = crate::catalog::ensure_vault_dir(root, Path::new(FOLDER))?;
    let (stem, extension) = name
        .rsplit_once('.')
        .expect("a valid name has an extension");
    for number in 1..1000 {
        let free = if number == 1 {
            name.to_string()
        } else {
            format!("{stem} {number}.{extension}")
        };
        let path = folder.join(&free);
        // The same file chosen again is used again rather than copied again.
        if matches!(read_json_bytes(&path, BACKDROP_LIMIT_BYTES), Ok(Some(there)) if there == bytes)
        {
            return Ok(free);
        }
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(source) = file.write_all(&bytes).and_then(|()| file.sync_all()) {
                    // Only the file this call made.
                    let _ = fs::remove_file(&path);
                    return Err(Error::Io { path, source });
                }
                return Ok(free);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(source) => return Err(Error::Io { path, source }),
        }
    }
    Err(refused("Too many backgrounds have that name."))
}

fn too_large_or_unread(path: &Path) -> Error {
    if fs::metadata(path).is_ok_and(|metadata| metadata.len() > BACKDROP_LIMIT_BYTES) {
        refused(format!(
            "A background can be at most {} MB.",
            BACKDROP_LIMIT_BYTES / (1024 * 1024)
        ))
    } else {
        // Not copied while a cloud provider has only its placeholder (INV-CLOUD).
        refused("That file cannot be read now. If it is kept in a cloud folder, download it first.")
    }
}

/// The bytes of a background a theme names. A link, a placeholder or a missing file is
/// refused.
pub(crate) fn read(root: &Path, name: &str) -> Result<Vec<u8>> {
    if !valid_name(name) {
        return Err(Error::InvalidPath(name.to_string()));
    }
    let folder = root.join(FOLDER);
    for directory in [root.join(".notes-app"), folder.clone()] {
        if fs::symlink_metadata(&directory).is_ok_and(|metadata| !metadata.file_type().is_dir()) {
            return Err(refused("The background folder must be a real folder."));
        }
    }
    read_json_bytes(&folder.join(name), BACKDROP_LIMIT_BYTES)
        .map_err(|_| too_large_or_unread(&folder.join(name)))?
        .ok_or_else(|| {
            refused(format!(
                "The background {name} is not in the backgrounds folder."
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_background_is_copied_in_once_and_never_replaces_another() {
        let vault = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let source = outside.path().join("Alpha.mp4");
        fs::write(&source, b"one").unwrap();
        assert_eq!(import(vault.path(), &source).unwrap(), "Alpha.mp4");
        assert_eq!(import(vault.path(), &source).unwrap(), "Alpha.mp4");
        fs::write(&source, b"two").unwrap();
        assert_eq!(import(vault.path(), &source).unwrap(), "Alpha 2.mp4");
        assert_eq!(read(vault.path(), "Alpha.mp4").unwrap(), b"one");
        assert_eq!(read(vault.path(), "Alpha 2.mp4").unwrap(), b"two");
    }

    #[test]
    fn only_a_picture_or_a_video_in_the_backgrounds_folder_is_read() {
        let vault = tempfile::tempdir().unwrap();
        for name in ["../note.mp4", "a/b.png", ".hidden.gif", "note.md", "gif"] {
            assert!(read(vault.path(), name).is_err(), "{name}");
        }
        assert!(read(vault.path(), "gone.png").is_err());
        assert!(import(vault.path(), &vault.path().join("note.md")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_not_followed_out_of_the_vault() {
        let vault = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("a.png"), b"x").unwrap();
        fs::create_dir_all(vault.path().join(FOLDER)).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("a.png"),
            vault.path().join(FOLDER).join("a.png"),
        )
        .unwrap();
        assert!(read(vault.path(), "a.png").is_err());
    }
}
