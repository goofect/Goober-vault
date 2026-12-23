//! The `.notes-app/layouts` folder: finding it and creating it without following a link.

use std::fs;
use std::path::{Path, PathBuf};

use super::LayoutDiagnostic;

pub(crate) fn layout_directory(root: &Path) -> Result<Option<PathBuf>, LayoutDiagnostic> {
    let app_data = root.join(".notes-app");
    let layouts = app_data.join("layouts");
    for (path, relative) in [(&app_data, ".notes-app"), (&layouts, ".notes-app/layouts")] {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(LayoutDiagnostic {
                    path: relative.into(),
                    code: "layout_directory_unsafe".into(),
                    message: "Layout folders must be real directories.".into(),
                });
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(LayoutDiagnostic {
                    path: relative.into(),
                    code: "layout_directory_unreadable".into(),
                    message: format!("Could not inspect layout folder: {error}"),
                });
            }
        }
    }
    Ok(Some(layouts))
}

/// `.notes-app`, or the folder `child` inside it, created when missing and refused when
/// either is not a real directory.
pub(crate) fn ensure_app_directory(root: &Path, child: Option<&str>) -> crate::Result<PathBuf> {
    let mut directory = root.to_path_buf();
    for name in std::iter::once(".notes-app").chain(child) {
        directory.push(name);
        match fs::create_dir(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(source) => {
                return Err(crate::Error::Io {
                    path: directory,
                    source,
                });
            }
        }
        let metadata = fs::symlink_metadata(&directory).map_err(|source| crate::Error::Io {
            path: directory.clone(),
            source,
        })?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(crate::Error::UnsafePatch(format!(
                "{} must be a real directory",
                directory.display()
            )));
        }
    }
    Ok(directory)
}

pub(crate) fn ensure_layout_directory(root: &Path) -> crate::Result<PathBuf> {
    let app_data = root.join(".notes-app");
    let layouts = app_data.join("layouts");
    for path in [&app_data, &layouts] {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match fs::create_dir(path) {
                    Ok(()) => fs::symlink_metadata(path),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                        fs::symlink_metadata(path)
                    }
                    Err(source) => {
                        return Err(crate::Error::Io {
                            path: path.clone(),
                            source,
                        });
                    }
                }
                .map_err(|source| crate::Error::Io {
                    path: path.clone(),
                    source,
                })?
            }
            Err(source) => {
                return Err(crate::Error::Io {
                    path: path.clone(),
                    source,
                });
            }
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(crate::Error::UnsafePatch(format!(
                "layout directory {} must be a real directory",
                path.display()
            )));
        }
    }
    let canonical_root = root.canonicalize().map_err(|source| crate::Error::Io {
        path: root.to_path_buf(),
        source,
    })?;
    let canonical_layouts = layouts.canonicalize().map_err(|source| crate::Error::Io {
        path: layouts.clone(),
        source,
    })?;
    if !canonical_layouts.starts_with(canonical_root) {
        return Err(crate::Error::UnsafePatch(
            "layout directory must stay inside the vault".into(),
        ));
    }
    Ok(canonical_layouts)
}

pub(super) fn layout_path_diagnostic(
    root: &Path,
    path: &Path,
    code: &str,
    message: &str,
) -> LayoutDiagnostic {
    LayoutDiagnostic {
        path: path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/"),
        code: code.into(),
        message: message.into(),
    }
}
