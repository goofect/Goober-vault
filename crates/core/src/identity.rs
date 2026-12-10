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
mod tests {
    use super::*;

    #[test]
    fn first_open_mints_an_id_and_later_opens_read_it() {
        let vault = tempfile::tempdir().unwrap();
        let first = read_or_mint(vault.path()).unwrap();
        assert_eq!(first.key.len(), 32);
        let again = read_or_mint(vault.path()).unwrap();
        assert_eq!(again.key, first.key);
        let text = std::fs::read_to_string(vault.path().join(".notes-app/vault.json")).unwrap();
        assert!(text.contains(&first.key));
        let leftovers = std::fs::read_dir(vault.path().join(".notes-app"))
            .unwrap()
            .count();
        assert_eq!(leftovers, 1, "no temporary file is left behind");
    }

    #[test]
    fn a_broken_identity_file_is_preserved_and_writable_identity_is_refused() {
        let vault = tempfile::tempdir().unwrap();
        let file = vault.path().join(".notes-app/vault.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{ "vault_id": "../escape" }"#).unwrap();
        let error = read_or_mint(vault.path()).unwrap_err();
        assert_eq!(error.code(), "invalid_vault_identity");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            r#"{ "vault_id": "../escape" }"#
        );
    }

    #[test]
    fn in_memory_vault_ids_are_fresh_and_valid() {
        let first = in_memory_vault_id();
        let second = in_memory_vault_id();
        assert!(valid_id(&first));
        assert_ne!(first, second);
    }

    #[test]
    fn backup_and_recreate_preserves_the_invalid_file_before_writing_a_new_id() {
        let vault = tempfile::tempdir().unwrap();
        let file = identity_path(vault.path());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let contents = b"{ invalid identity";
        std::fs::write(&file, contents).unwrap();

        let (id, backup) = backup_and_recreate(vault.path()).unwrap();
        let backup = backup.expect("invalid identity gets a backup");
        assert_eq!(std::fs::read(backup).unwrap(), contents);
        assert_eq!(read_vault_id(vault.path()).unwrap(), Some(id));
    }

    #[test]
    fn backup_and_recreate_refuses_to_replace_a_valid_identity() {
        let vault = tempfile::tempdir().unwrap();
        let current = read_or_mint(vault.path()).unwrap().key;
        let before = std::fs::read(identity_path(vault.path())).unwrap();
        assert!(backup_and_recreate(vault.path()).is_err());
        assert_eq!(read_vault_id(vault.path()).unwrap(), Some(current));
        assert_eq!(std::fs::read(identity_path(vault.path())).unwrap(), before);
    }

    #[test]
    fn an_unwritable_identity_path_does_not_mint_a_local_store_key() {
        let vault = tempfile::tempdir().unwrap();
        std::fs::write(vault.path().join(".notes-app"), "item").unwrap();
        let error = read_or_mint(vault.path()).unwrap_err();
        assert_eq!(error.code(), "io");
        assert!(!vault.path().join("vaults").exists());
    }

    #[test]
    fn a_second_folder_with_the_same_id_asks_copy_or_move() {
        let index = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let first = parent.path().join("Alpha");
        let second = parent.path().join("Alpha copy");
        std::fs::create_dir_all(&first).unwrap();
        let first = first.canonicalize().unwrap();
        let id = resolve(index.path(), &first, read_or_mint(&first).unwrap(), None)
            .unwrap()
            .key;
        // A plain folder copy carries vault.json along.
        std::fs::create_dir_all(second.join(".notes-app")).unwrap();
        std::fs::copy(
            first.join(".notes-app/vault.json"),
            second.join(".notes-app/vault.json"),
        )
        .unwrap();
        let second = second.canonicalize().unwrap();

        let asked =
            resolve(index.path(), &second, read_or_mint(&second).unwrap(), None).unwrap_err();
        assert_eq!(asked.code(), "duplicate_vault_id");

        let copy = resolve(
            index.path(),
            &second,
            read_or_mint(&second).unwrap(),
            Some(DuplicateChoice::Copy),
        )
        .unwrap();
        assert_ne!(copy.key, id);
        assert_eq!(read_vault_id(&second).unwrap(), Some(copy.key.clone()));
        assert_eq!(read_vault_id(&first).unwrap(), Some(id.clone()));
        // Both now open without a question.
        resolve(index.path(), &first, read_or_mint(&first).unwrap(), None).unwrap();
        resolve(index.path(), &second, read_or_mint(&second).unwrap(), None).unwrap();
    }

    #[test]
    fn answering_moved_keeps_one_id_and_records_the_new_path_in_vaults_json() {
        let data = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let parent = parent.path().canonicalize().unwrap();
        let first = parent.join("Alpha");
        std::fs::create_dir_all(&first).unwrap();
        let id = resolve(data.path(), &first, read_or_mint(&first).unwrap(), None)
            .unwrap()
            .key;
        let second = parent.join("Alpha again");
        std::fs::create_dir_all(second.join(".notes-app")).unwrap();
        std::fs::copy(
            first.join(".notes-app/vault.json"),
            second.join(".notes-app/vault.json"),
        )
        .unwrap();
        let moved = resolve(
            data.path(),
            &second,
            read_or_mint(&second).unwrap(),
            Some(DuplicateChoice::Move),
        )
        .unwrap();
        assert_eq!(moved.key, id);
        let registry: Registry =
            serde_json::from_slice(&std::fs::read(data.path().join("vaults.json")).unwrap())
                .unwrap();
        assert_eq!(registry[&id], std::slice::from_ref(&second));
    }

    #[test]
    fn a_moved_vault_keeps_its_id_without_asking() {
        let index = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let before = parent.path().join("Alpha");
        std::fs::create_dir_all(&before).unwrap();
        let before = before.canonicalize().unwrap();
        let id = resolve(index.path(), &before, read_or_mint(&before).unwrap(), None)
            .unwrap()
            .key;
        let after = parent.path().canonicalize().unwrap().join("Beta");
        std::fs::rename(&before, &after).unwrap();
        let moved = resolve(index.path(), &after, read_or_mint(&after).unwrap(), None).unwrap();
        assert_eq!(moved.key, id);
    }
}
