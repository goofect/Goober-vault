//! Catalog folders and files: atomic writes, device state and the counter lock.

use super::*;

pub(super) fn io_error(path: &Path, source: io::Error) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

pub(super) fn checked_vault_dir(root: &Path, relative: &Path) -> Result<Option<PathBuf>> {
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(Error::Catalog(
                "catalog path must stay inside the vault".into(),
            ));
        };
        current.push(name);
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(io_error(&current, error)),
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(Error::Catalog(format!(
                "{} must be a real folder",
                current.display()
            )));
        }
    }
    Ok(Some(current))
}

pub(super) fn ensure_vault_dir(root: &Path, relative: &Path) -> Result<PathBuf> {
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(Error::Catalog(
                "catalog path must stay inside the vault".into(),
            ));
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(Error::Catalog(format!(
                    "{} must be a real folder",
                    current.display()
                )));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&current).map_err(|e| io_error(&current, e))?;
            }
            Err(error) => return Err(io_error(&current, error)),
        }
    }
    Ok(current)
}

#[cfg(test)]
thread_local! {
    /// Stops the next catalog write halfway, as a crash or a full disk would.
    pub(super) static TRUNCATE_NEXT_WRITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) fn write_synced(file: &mut fs::File, bytes: &[u8]) -> io::Result<()> {
    #[cfg(test)]
    if TRUNCATE_NEXT_WRITE.replace(false) {
        file.write_all(&bytes[..bytes.len() / 2])?;
        return Err(io::Error::other("injected partial write"));
    }
    file.write_all(bytes)?;
    file.sync_all()
}

/// Creates `path` complete or not at all, and never replaces an existing file.
pub(crate) fn write_new_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    crate::write_token::issue_bytes(path, bytes);
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("path has no parent directory"))?;
    let tmp = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        uuid::Uuid::new_v4()
    ));
    let result = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        write_synced(&mut file, bytes)?;
        // A hard link publishes the complete file atomically and refuses to replace a
        // simultaneous creator.
        match fs::hard_link(&tmp, path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Err(error),
            // A filesystem without hard links: check, then rename.
            Err(_) if path.exists() => return Err(io::ErrorKind::AlreadyExists.into()),
            Err(_) => fs::rename(&tmp, path)?,
        }
        #[cfg(unix)]
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    // Already gone if it was renamed into place.
    let _ = fs::remove_file(&tmp);
    result
}

pub(crate) fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    crate::write_token::issue_bytes(path, bytes);
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("path has no parent directory"))?;
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        uuid::Uuid::new_v4()
    ));
    let result = (|| {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        #[cfg(unix)]
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

/// Creates a complete initial device state without exposing a partial file.
pub(super) fn ensure_device_state(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("device state path has no parent directory"))?;
    fs::create_dir_all(parent)?;
    match fs::metadata(path) {
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }

    let state = DeviceState {
        device_id: uuid::Uuid::new_v4().to_string(),
        last_sequence: 0,
    };
    let bytes = serde_json::to_vec(&state).map_err(io::Error::other)?;
    let tmp = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        uuid::Uuid::new_v4()
    ));
    let result = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        match fs::hard_link(&tmp, path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(()),
            Err(error) => return Err(error),
        }
        #[cfg(unix)]
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    let _ = fs::remove_file(&tmp);
    result
}

pub(super) fn counter_path_matches(path: &Path, locked: &fs::File) -> io::Result<bool> {
    let path_file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    crate::lock::same_file(&path_file, locked)
}

pub(super) fn acquire_counter_lock(path: &Path) -> io::Result<crate::lock::LockedFile> {
    loop {
        ensure_device_state(path)?;
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        let locked = crate::lock::lock(file)?;
        if counter_path_matches(path, locked.file())? {
            return Ok(locked);
        }
    }
}

/// Replaces device state atomically and keeps the replacement counter lock through the
/// rest of the catalog operation.
pub(super) fn write_device_state(
    path: &Path,
    bytes: &[u8],
    operation: &CatalogOperationLock,
) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("device state path has no parent directory"))?;
    let mut current_lock = operation.local.file.lock().unwrap();
    let Some(locked_file) = current_lock.as_ref() else {
        return Err(io::Error::other(
            "device state writes require the counter lock",
        ));
    };
    if !counter_path_matches(path, locked_file.file())? {
        *current_lock = Some(acquire_counter_lock(path)?);
    }

    loop {
        let tmp = parent.join(format!(
            ".{}.{}.tmp",
            path.file_name().unwrap_or_default().to_string_lossy(),
            uuid::Uuid::new_v4()
        ));
        let result = (|| {
            let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            match fs::metadata(path) {
                Ok(old) => fs::set_permissions(&tmp, old.permissions())?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            file.write_all(bytes)?;
            file.sync_all()?;
            let replacement_lock = crate::lock::lock(file)?;
            let locked_file = current_lock
                .as_ref()
                .ok_or_else(|| io::Error::other("device state counter lock was lost"))?;
            if !counter_path_matches(path, locked_file.file())? {
                return Ok(Some(replacement_lock));
            }
            fs::rename(&tmp, path)?;
            *current_lock = Some(replacement_lock);
            #[cfg(unix)]
            fs::File::open(parent)?.sync_all()?;
            Ok(None)
        })();
        match result {
            Ok(None) => return Ok(()),
            Ok(Some(replacement_lock)) => {
                drop(replacement_lock);
                let _ = fs::remove_file(&tmp);
                *current_lock = Some(acquire_counter_lock(path)?);
            }
            Err(error) => {
                let _ = fs::remove_file(&tmp);
                return Err(error);
            }
        }
    }
}

/// Records, beside the device state, which file the marker itself is.
const DEVICE_MARKER: &str = "device.marker";

pub(super) fn write_copy_marker(state_path: &Path) -> io::Result<()> {
    let path = state_path.with_file_name(DEVICE_MARKER);
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    let number = crate::lock::file_number(&file)?;
    write_synced(&mut file, number.to_string().as_bytes())
}

/// Whether the device's folder was copied from another. A missing or unreadable marker
/// says nothing.
pub(super) fn state_was_copied(state_path: &Path) -> bool {
    let path = state_path.with_file_name(DEVICE_MARKER);
    let (Ok(text), Ok(file)) = (fs::read_to_string(&path), fs::File::open(&path)) else {
        return false;
    };
    let (Ok(recorded), Ok(number)) = (text.parse::<u64>(), crate::lock::file_number(&file)) else {
        return false;
    };
    recorded != number
}

/// Keeps an unreadable device state for the person to look at.
pub(super) fn set_aside_device_state(state_path: &Path) -> io::Result<()> {
    let mut name = state_path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".torn-{}", uuid::Uuid::new_v4()));
    fs::copy(state_path, state_path.with_file_name(name)).map(drop)
}
