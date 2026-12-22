//! Vault identity (D67): a random ID in `.notes-app/vault.json`, synced with the vault.
//! Device-local stores (the index, the draft store, the device ID and counters, and the
//! rewrite journal) live in `<app-data>/vaults/<vault_id>/`, so a moved vault keeps them.
//! The paths a vault was seen at are kept in `<app-data>/vaults.json`, as hints only.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::{Error, Result};

/// The identity file, inside `.notes-app/`.
pub const VAULT_FILE: &str = "vault.json";
/// Device-local: one folder per vault, named by its key, under the app-data folder.
pub const VAULTS_DIR: &str = "vaults";
/// Device-local, beside `vaults/`: vault ID to the paths it was last seen at (hints only).
const REGISTRY_FILE: &str = "vaults.json";
/// Older paths kept per ID besides the current one.
const MAX_HINTS: usize = 8;
const MAX_ID_LEN: usize = 64;

/// The person's answer when a second folder on this device carries a known vault ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuplicateChoice {
    /// The folder is a copy: it gets a new ID and its own stores.
    Copy,
    /// The vault moved here: the stores follow it, and the path hint is updated.
    Move,
}

/// The valid vault ID that names this vault's device-local stores.
#[derive(Debug, Clone)]
pub(crate) struct Identity {
    pub key: String,
}

/// A session-only vault ID for a read-only open when `vault.json` has no usable ID.
/// It is random, is never persisted, and is never used to name device-local stores.
pub(crate) fn in_memory_vault_id() -> String {
    new_id()
}

fn identity_path(root: &Path) -> PathBuf {
    root.join(".notes-app").join(VAULT_FILE)
}

/// A linked `.notes-app` would take what is written there outside the vault. The catalog
/// refuses it too, but only after the identity has been written.
fn check_app_folder(root: &Path) -> Result<()> {
    let dir = root.join(".notes-app");
    if std::fs::symlink_metadata(&dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(Error::Catalog(format!(
            "{} must be a real folder",
            dir.display()
        )));
    }
    Ok(())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Backs up an invalid identity file, then creates a fresh vault ID after explicit user
/// approval. A valid ID that appeared after the read-only session opened is never replaced.
/// Returns the new ID and the backup path, if a bad file existed.
pub(crate) fn backup_and_recreate(root: &Path) -> Result<(String, Option<PathBuf>)> {
    check_app_folder(root)?;
    let path = identity_path(root);
    let original = match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(source) => return Err(Error::Io { path, source }),
    };
    if original.as_ref().is_some_and(|bytes| {
        serde_json::from_slice::<serde_json::Value>(bytes)
            .ok()
            .and_then(|value| {
                value
                    .get("vault_id")
                    .and_then(|id| id.as_str())
                    .map(str::to_string)
            })
            .is_some_and(|id| valid_id(&id))
    }) {
        return Err(Error::InvalidVaultIdentity(
            "a valid vault ID now exists; reopen the vault to use it".into(),
        ));
    }

    let backup = if let Some(original) = original {
        let backup = path.with_file_name(format!(
            "{VAULT_FILE}.invalid.{}.bak",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::rename(&path, &backup).map_err(|source| Error::Io {
            path: path.clone(),
            source,
        })?;
        let moved = std::fs::read(&backup).map_err(|source| Error::Io {
            path: backup.clone(),
            source,
        })?;
        if moved != original
            || serde_json::from_slice::<serde_json::Value>(&moved)
                .ok()
                .and_then(|value| {
                    value
                        .get("vault_id")
                        .and_then(|id| id.as_str())
                        .map(str::to_string)
                })
                .is_some_and(|id| valid_id(&id))
        {
            // Restore only if the destination is still empty; never replace a concurrent edit.
            if !path.exists() {
                let _ = std::fs::rename(&backup, &path);
            }
            return Err(Error::InvalidVaultIdentity(
                "the vault identity changed during recovery; reopen the vault and review it".into(),
            ));
        }
        Some(backup)
    } else {
        None
    };

    let id = new_id();
    write_file(&path, &document(&id), false).map_err(|source| Error::Io {
        path: path.clone(),
        source,
    })?;
    Ok((id, backup))
}

fn document(id: &str) -> Vec<u8> {
    let mut text = serde_json::to_vec_pretty(&serde_json::json!({ "vault_id": id }))
        .expect("a string map serializes");
    text.push(b'\n');
    text
}

/// Reads the vault ID from `vault.json`, or `None` when the file is absent.
pub(crate) fn read_vault_id(root: &Path) -> Result<Option<String>> {
    let path = identity_path(root);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(Error::Io { path, source });
        }
    };
    let id = serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|value| {
            value
                .get("vault_id")
                .and_then(|id| id.as_str())
                .map(str::to_string)
        });
    match id {
        Some(id) if valid_id(&id) => Ok(Some(id)),
        _ => Err(Error::InvalidVaultIdentity(format!(
            "{} must hold {{ \"vault_id\": \"<letters, digits, - or _>\" }}",
            path.display()
        ))),
    }
}

/// Whether a writable open must stop and fall back to the D66 read-only session because
/// the synced identity could not be read or created. Other I/O failures keep their usual
/// error path, and duplicate IDs still require the person's answer.
pub(crate) fn should_open_read_only(error: &Error, root: &Path) -> bool {
    match error {
        Error::InvalidVaultIdentity(_) => true,
        Error::Io { path, .. } => path == &identity_path(root),
        _ => false,
    }
}

/// Writes `bytes` to `path` through a temporary file. With `replace` false an existing
/// file is never replaced, even one that appears meanwhile.
fn write_file(path: &Path, bytes: &[u8], replace: bool) -> std::io::Result<()> {
    let dir = path.parent().expect("identity path has a parent");
    std::fs::create_dir_all(dir)?;
    let temporary = dir.join(format!(".{}.{}.tmp", VAULT_FILE, uuid::Uuid::new_v4()));
    let written = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        if replace {
            return std::fs::rename(&temporary, path);
        }
        match std::fs::hard_link(&temporary, path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Err(error),
            // A filesystem without hard links: check, then rename.
            Err(_) if path.exists() => Err(std::io::ErrorKind::AlreadyExists.into()),
            Err(_) => std::fs::rename(&temporary, path),
        }
    })();
    let _ = std::fs::remove_file(&temporary);
    written
}

/// Reads the vault ID, minting one on first writable open. Invalid or unwritable
/// identities refuse the writable open; existing files are never replaced.
pub(crate) fn read_or_mint(root: &Path) -> Result<Identity> {
    check_app_folder(root)?;
    if let Some(id) = read_vault_id(root)? {
        return Ok(Identity { key: id });
    }
    let id = new_id();
    match write_file(&identity_path(root), &document(&id), false) {
        Ok(()) => Ok(Identity { key: id }),
        // Another writer (or a sync) put one there first: use it. If the path is blocked
        // by something that is not a vault identity (for example `.notes-app` is a file),
        // preserve the original I/O failure instead of reporting a disappearing ID.
        Err(source) if source.kind() == std::io::ErrorKind::AlreadyExists => {
            match read_vault_id(root)? {
                Some(id) => Ok(Identity { key: id }),
                None => Err(Error::Io {
                    path: identity_path(root),
                    source,
                }),
            }
        }
        Err(source) => Err(Error::Io {
            path: identity_path(root),
            source,
        }),
    }
}

/// The folder holding one vault's device-local stores (D67).
pub(crate) fn store_dir(data_dir: &Path, key: &str) -> PathBuf {
    data_dir.join(VAULTS_DIR).join(key)
}

/// The per-user app-data folder that holds `index_path`, when it sits where a session puts
/// it: `<data_dir>/vaults/<vault key>/<file>`. One-shot commands that are given only an
/// index path use it to find device-local folders such as `vocab/`.
pub fn data_dir_for_store_file(index_path: &Path) -> Option<PathBuf> {
    let store = index_path.parent()?;
    let vaults = store.parent()?;
    if vaults.file_name()? != VAULTS_DIR {
        return None;
    }
    vaults.parent().map(Path::to_path_buf)
}

/// Vault ID to the paths this device last opened it from, most recent first.
type Registry = BTreeMap<String, Vec<PathBuf>>;

fn load_registry(data_dir: &Path) -> Registry {
    let registry: Registry = std::fs::read(data_dir.join(REGISTRY_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    registry
}

fn save_registry(data_dir: &Path, registry: &Registry) -> Result<()> {
    let path = data_dir.join(REGISTRY_FILE);
    let temporary = data_dir.join(format!(".{REGISTRY_FILE}.{}.tmp", uuid::Uuid::new_v4()));
    let bytes = serde_json::to_vec_pretty(registry).expect("a path map serializes");
    std::fs::write(&temporary, bytes)
        .and_then(|()| std::fs::rename(&temporary, &path))
        .map_err(|source| {
            let _ = std::fs::remove_file(&temporary);
            Error::Io { path, source }
        })?;
    Ok(())
}

/// True when `path` is another existing folder that holds the vault with this ID.
fn holds_vault(path: &Path, root: &Path, key: &str) -> bool {
    path != root
        && path.canonicalize().is_ok_and(|path| path != root)
        && read_vault_id(path).ok().flatten().as_deref() == Some(key)
}

/// Checks the identity against the paths this device has seen it at (`vaults.json`).
/// A second existing folder with a known ID needs the person's answer
/// (`Error::DuplicateVaultId` until given); a vault whose old folder is gone simply
/// moved. Returns the key to use.
pub(crate) fn resolve(
    data_dir: &Path,
    root: &Path,
    identity: Identity,
    choice: Option<DuplicateChoice>,
) -> Result<Identity> {
    let mut identity = identity;
    let mut registry = load_registry(data_dir);
    let before = registry.clone();
    let known = registry.remove(&identity.key).unwrap_or_default();
    let others = known
        .iter()
        .filter(|path| holds_vault(path, root, &identity.key))
        .cloned()
        .collect::<Vec<_>>();
    let mut paths = vec![root.to_path_buf()];
    match (others.first(), choice) {
        (None, _) => {}
        (Some(other), None) => {
            return Err(Error::DuplicateVaultId {
                vault_id: identity.key,
                other: other.clone(),
            });
        }
        // The same vault, now here: the other folders are stale hints.
        (Some(_), Some(DuplicateChoice::Move)) => {}
        (Some(_), Some(DuplicateChoice::Copy)) => {
            let id = new_id();
            write_file(&identity_path(root), &document(&id), true).map_err(|source| Error::Io {
                path: identity_path(root),
                source,
            })?;
            // The original keeps its ID and its paths.
            registry.insert(identity.key.clone(), others.clone());
            identity.key = id;
        }
    }
    if choice != Some(DuplicateChoice::Copy) {
        paths.extend(others);
        paths.truncate(1 + MAX_HINTS);
        if choice == Some(DuplicateChoice::Move) {
            paths.truncate(1);
        }
    }
    registry.insert(identity.key.clone(), paths);
    if registry != before {
        save_registry(data_dir, &registry)?;
    }
    Ok(identity)
}

#[cfg(test)]
mod tests;
