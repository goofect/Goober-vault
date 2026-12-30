//! Opening and creating notes through their parent folder, never through a link.

#[cfg(unix)]
use std::fs::OpenOptions;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use crate::vault::is_note;
use crate::{Error, Result};

use super::io_error;

#[cfg(windows)]
mod note_directory_windows;

pub(super) fn validated_note_path(root: &Path, note: &str) -> Result<(PathBuf, bool)> {
    let relative = Path::new(note);
    let portable_path = note.split('/').all(|component| {
        !component.is_empty()
            && component != "."
            && component != ".."
            && !component.ends_with(['.', ' '])
            && !component
                .chars()
                .any(|character| character.is_control() || "<>:\"|?*\\".contains(character))
            && !matches!(
                component
                    .split('.')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_uppercase()
                    .as_str(),
                "CON"
                    | "PRN"
                    | "AUX"
                    | "NUL"
                    | "COM1"
                    | "COM2"
                    | "COM3"
                    | "COM4"
                    | "COM5"
                    | "COM6"
                    | "COM7"
                    | "COM8"
                    | "COM9"
                    | "LPT1"
                    | "LPT2"
                    | "LPT3"
                    | "LPT4"
                    | "LPT5"
                    | "LPT6"
                    | "LPT7"
                    | "LPT8"
                    | "LPT9"
                    | "CONIN$"
                    | "CONOUT$"
            )
    });
    if !is_note(relative)
        || !portable_path
        || !relative
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
    {
        return Err(Error::InvalidPath(note.to_string()));
    }
    let root = root.canonicalize().map_err(|error| io_error(root, error))?;
    let mut parent = root.clone();
    let mut missing_parent = false;
    for component in relative.parent().into_iter().flat_map(Path::components) {
        let std::path::Component::Normal(name) = component else {
            return Err(Error::InvalidPath(note.to_string()));
        };
        parent.push(name);
        if missing_parent {
            continue;
        }
        match fs::symlink_metadata(&parent) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(Error::InvalidPath(note.to_string()));
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(Error::NotAFolder(parent));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => missing_parent = true,
            Err(error) => return Err(io_error(&parent, error)),
        }
    }
    if !missing_parent {
        let canonical_parent = parent
            .canonicalize()
            .map_err(|error| io_error(&parent, error))?;
        if !canonical_parent.starts_with(&root) {
            return Err(Error::InvalidPath(note.to_string()));
        }
    }
    Ok((root.join(relative), missing_parent))
}

pub(super) fn validate_new_note_path(root: &Path, note: &str) -> Result<()> {
    let (path, _) = validated_note_path(root, note)?;
    match fs::symlink_metadata(&path) {
        Ok(_) => Err(Error::AlreadyExists(note.to_string())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(&path, error)),
    }
}

pub(super) fn create_parent_directories(root: &Path, note: &str) -> Result<Vec<PathBuf>> {
    validate_new_note_path(root, note)?;
    let root = root.canonicalize().map_err(|error| io_error(root, error))?;
    let mut parent = root.clone();
    let mut created = Vec::new();
    let result = (|| -> Result<()> {
        for component in Path::new(note)
            .parent()
            .into_iter()
            .flat_map(Path::components)
        {
            let std::path::Component::Normal(name) = component else {
                return Err(Error::InvalidPath(note.to_string()));
            };
            parent.push(name);
            match fs::symlink_metadata(&parent) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err(Error::InvalidPath(note.to_string()));
                }
                Ok(metadata) if !metadata.is_dir() => {
                    return Err(Error::NotAFolder(parent.clone()));
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    match fs::create_dir(&parent) {
                        Ok(()) => created.push(parent.clone()),
                        Err(create_error)
                            if create_error.kind() == io::ErrorKind::AlreadyExists =>
                        {
                            let metadata = fs::symlink_metadata(&parent)
                                .map_err(|error| io_error(&parent, error))?;
                            if metadata.file_type().is_symlink() {
                                return Err(Error::InvalidPath(note.to_string()));
                            }
                            if !metadata.is_dir() {
                                return Err(Error::NotAFolder(parent.clone()));
                            }
                        }
                        Err(error) => return Err(io_error(&parent, error)),
                    }
                }
                Err(error) => return Err(io_error(&parent, error)),
            }
        }
        let canonical_parent = parent
            .canonicalize()
            .map_err(|error| io_error(&parent, error))?;
        if !canonical_parent.starts_with(&root) {
            return Err(Error::InvalidPath(note.to_string()));
        }
        Ok(())
    })();
    if let Err(error) = result {
        for path in created.iter().rev() {
            let _ = fs::remove_dir(path);
        }
        return Err(error);
    }
    Ok(created)
}

pub(super) fn open_note_parent(root: &Path, note: &str) -> Result<File> {
    let (_, missing_parent) = validated_note_path(root, note)?;
    if missing_parent {
        return Err(Error::InvalidPath(note.to_string()));
    }
    let canonical_root = root.canonicalize().map_err(|error| io_error(root, error))?;
    let mut directory = open_note_root_directory(&canonical_root)
        .map_err(|error| note_parent_error(root, note, error))?;
    for component in Path::new(note)
        .parent()
        .into_iter()
        .flat_map(Path::components)
    {
        let std::path::Component::Normal(name) = component else {
            return Err(Error::InvalidPath(note.to_string()));
        };
        directory = open_note_directory_at(&directory, name)
            .map_err(|error| note_parent_error(root, note, error))?;
    }
    Ok(directory)
}

pub(super) fn note_parent_error(root: &Path, note: &str, error: io::Error) -> Error {
    #[cfg(unix)]
    if matches!(
        error.raw_os_error(),
        Some(libc::ELOOP) | Some(libc::ENOTDIR)
    ) {
        return Error::InvalidPath(note.to_string());
    }
    #[cfg(windows)]
    if error.kind() == io::ErrorKind::InvalidInput {
        return Error::InvalidPath(note.to_string());
    }
    io_error(&root.join(note), error)
}

#[cfg(unix)]
pub(super) fn open_note_root_directory(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    let mut options = OpenOptions::new();
    options
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NOFOLLOW);
    options.open(path)
}

#[cfg(unix)]
pub(super) fn open_note_directory_at(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a null byte"))?;
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_RDONLY,
        )
    };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    let directory = unsafe { File::from_raw_fd(fd) };
    if !directory.metadata()?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "note parent is not a directory",
        ));
    }
    Ok(directory)
}

#[cfg(windows)]
pub(super) fn open_note_root_directory(path: &Path) -> io::Result<File> {
    note_directory_windows::open_root(path)
}

#[cfg(windows)]
pub(super) fn open_note_directory_at(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    note_directory_windows::open_directory_at(parent, name)
}

#[cfg(unix)]
pub(super) fn open_note_file_at(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a null byte"))?;
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_RDONLY,
        )
    };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(windows)]
pub(super) fn open_note_file_at(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    note_directory_windows::open_file_for_read_at(parent, name)
}

#[cfg(unix)]
pub(super) fn create_note_temporary(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a null byte"))?;
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_CLOEXEC | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_WRONLY,
            0o666,
        )
    };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(windows)]
pub(super) fn create_note_temporary(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    note_directory_windows::create_temporary(parent, name)
}

pub(super) fn link_note_if_absent(
    parent: &File,
    root: &Path,
    note: &str,
    temporary_name: &std::ffi::OsStr,
    temporary_file: &File,
) -> Result<bool> {
    let path = root.join(note);
    #[cfg(unix)]
    let _ = temporary_file;
    #[cfg(windows)]
    let _ = temporary_name; // Windows moves the open file; it needs no name.
    #[cfg(unix)]
    let result = link_note_at_unix(parent, note, temporary_name);
    #[cfg(windows)]
    let result = note_directory_windows::move_temporary_into_place(parent, note, temporary_file);
    match result {
        Ok(()) => {
            let current_parent = match open_note_parent(root, note) {
                Ok(parent) => parent,
                Err(error) => {
                    remove_note_destination(parent, note, temporary_file)
                        .map_err(|cleanup| io_error(&path, cleanup))?;
                    return Err(error);
                }
            };
            match note_parents_match(parent, &current_parent) {
                Ok(true) => Ok(true),
                Ok(false) => {
                    remove_note_destination(parent, note, temporary_file)
                        .map_err(|cleanup| io_error(&path, cleanup))?;
                    Err(Error::InvalidPath(note.to_string()))
                }
                Err(error) => {
                    remove_note_destination(parent, note, temporary_file)
                        .map_err(|cleanup| io_error(&path, cleanup))?;
                    Err(io_error(&path, error))
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(io_error(&path, error)),
    }
}

#[cfg(unix)]
pub(super) fn link_note_at_unix(
    parent: &File,
    note: &str,
    temporary_name: &std::ffi::OsStr,
) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;

    let destination_name = Path::new(note)
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "note has no file name"))?;
    let temporary_name = CString::new(temporary_name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a null byte"))?;
    let destination_name = CString::new(destination_name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a null byte"))?;
    let result = unsafe {
        libc::linkat(
            parent.as_raw_fd(),
            temporary_name.as_ptr(),
            parent.as_raw_fd(),
            destination_name.as_ptr(),
            0,
        )
    };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(unix)]
pub(super) fn note_parents_match(left: &File, right: &File) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;

    let left = left.metadata()?;
    let right = right.metadata()?;
    Ok(left.dev() == right.dev() && left.ino() == right.ino())
}

#[cfg(windows)]
pub(super) fn note_parents_match(left: &File, right: &File) -> io::Result<bool> {
    note_directory_windows::same_directory(left, right)
}

#[cfg(unix)]
pub(super) fn remove_note_destination(parent: &File, note: &str, _file: &File) -> io::Result<()> {
    let name = Path::new(note)
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "note has no file name"))?;
    unlink_note_name(parent, name)
}

#[cfg(windows)]
pub(super) fn remove_note_destination(_parent: &File, _note: &str, file: &File) -> io::Result<()> {
    note_directory_windows::remove_temporary(file)
}

#[cfg(unix)]
pub(super) fn remove_note_temporary(
    parent: &File,
    name: &std::ffi::OsStr,
    _file: &File,
) -> io::Result<()> {
    unlink_note_name(parent, name)
}

#[cfg(unix)]
pub(super) fn unlink_note_name(parent: &File, name: &std::ffi::OsStr) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;

    let name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a null byte"))?;
    let result = unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), 0) };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(windows)]
pub(super) fn remove_note_temporary(
    _parent: &File,
    _name: &std::ffi::OsStr,
    file: &File,
) -> io::Result<()> {
    note_directory_windows::remove_temporary(file)
}
