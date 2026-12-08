//! Vault identity (D67): a random ID in `.notes-app/vault.json`, synced with the vault.
//! Device-local stores (the index, the draft store, the device ID and counters, and the
//! rewrite journal) live in `<app-data>/vaults/<vault_id>/`, so a moved vault keeps them.
//! The paths a vault was seen at are kept in `<app-data>/vaults.json`, as hints only.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::vault::{Diagnostic, DiagnosticKind};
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

/// The key that names this vault's device-local stores.
#[derive(Debug, Clone)]
pub(crate) struct Identity {
    /// The vault ID, or the path key when the vault has no usable ID.
    pub key: String,
    /// Set when `vault.json` could not be read or written.
    pub diagnostic: Option<Diagnostic>,
    has_id: bool,
}

/// The key used before vault IDs: a hash of the vault's path on this device.
pub(crate) fn path_key(root: &Path) -> String {
    let hash = blake3::hash(root.to_string_lossy().as_bytes()).to_hex();
    hash[..16].to_string()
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

fn document(id: &str) -> Vec<u8> {
    let mut text = serde_json::to_vec_pretty(&serde_json::json!({ "vault_id": id }))
        .expect("a string map serializes");
    text.push(b'\n');
    text
}

/// Reads the vault ID from `vault.json`, or `None` when the file is absent.
pub(crate) fn read_vault_id(root: &Path) -> std::result::Result<Option<String>, String> {
    let path = identity_path(root);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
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
        _ => Err(format!(
            "{} must hold {{ \"vault_id\": \"<letters, digits, - or _>\" }}",
            path.display()
        )),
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

fn fallback(root: &Path, message: String) -> Identity {
    Identity {
        key: path_key(root),
        diagnostic: Some(Diagnostic {
            path: format!(".notes-app/{VAULT_FILE}"),
            kind: DiagnosticKind::InvalidVaultIdentity,
            message: format!(
                "{message}. Until it is fixed, this device keeps the vault's index and drafts by its path, so they do not follow the vault if it moves."
            ),
        }),
        has_id: false,
    }
}

/// Reads the vault ID, minting one on first open. A file that cannot be read or written
/// falls back to the path key with a diagnostic; an existing file is never replaced.
pub(crate) fn read_or_mint(root: &Path) -> Identity {
    let with_id = |key: String| Identity {
        key,
        diagnostic: None,
        has_id: true,
    };
    match read_vault_id(root) {
        Ok(Some(id)) => return with_id(id),
        Ok(None) => {}
        Err(message) => return fallback(root, message),
    }
    let id = new_id();
    match write_file(&identity_path(root), &document(&id), false) {
        Ok(()) => with_id(id),
        // Another writer (or a sync) put one there first: use it.
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            match read_vault_id(root) {
                Ok(Some(id)) => with_id(id),
                Ok(None) => fallback(root, "The vault identity disappeared while opening".into()),
                Err(message) => fallback(root, message),
            }
        }
        Err(error) => fallback(
            root,
            format!(
                "Could not create {}: {error}",
                identity_path(root).display()
            ),
        ),
    }
}

/// The folder holding one vault's device-local stores (D67).
pub(crate) fn store_dir(data_dir: &Path, key: &str) -> PathBuf {
    data_dir.join(VAULTS_DIR).join(key)
}

/// Vault ID to the paths this device last opened it from, most recent first.
type Registry = BTreeMap<String, Vec<PathBuf>>;

fn load_registry(data_dir: &Path) -> Registry {
    let mut registry: Registry = std::fs::read(data_dir.join(REGISTRY_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    // A hint left by the interim per-vault layout, read once so it is not lost.
    if let Ok(entries) = std::fs::read_dir(data_dir.join(VAULTS_DIR)) {
        for entry in entries.flatten() {
            let Ok(key) = entry.file_name().into_string() else {
                continue;
            };
            let hint = std::fs::read(entry.path().join("location.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                .and_then(|value| value.get("path")?.as_str().map(PathBuf::from));
            if let Some(hint) = hint {
                let paths = registry.entry(key).or_default();
                if !paths.contains(&hint) {
                    paths.push(hint);
                }
            }
        }
    }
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
    if let Ok(entries) = std::fs::read_dir(data_dir.join(VAULTS_DIR)) {
        for entry in entries.flatten() {
            let _ = std::fs::remove_file(entry.path().join("location.json"));
        }
    }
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
    if !identity.has_id {
        return Ok(identity);
    }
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

/// Names a store had in older layouts, beside the index as `<key>.<suffix>`, and its name
/// in the vault's own folder.
const OLD_STORE_NAMES: &[(&str, &str)] = &[
    ("sqlite", "index.sqlite"),
    ("sqlite-wal", "index.sqlite-wal"),
    ("sqlite-shm", "index.sqlite-shm"),
    ("drafts.sqlite", "drafts.sqlite"),
    ("drafts.sqlite-wal", "drafts.sqlite-wal"),
    ("drafts.sqlite-shm", "drafts.sqlite-shm"),
    ("device.json", "device.json"),
    ("ops", "journal"),
];

/// Moves a vault's stores from an older layout (files named `<key>.<suffix>` in one
/// folder, keyed by a hash of the vault's path or by its ID) into its own folder, so
/// drafts, the device ID and pending journals are not lost. Nothing is moved when the
/// vault's folder already holds any of them.
pub(crate) fn adopt_old_stores(
    data_dir: &Path,
    old_dirs: &[PathBuf],
    root: &Path,
    key: &str,
) -> Result<()> {
    let target = store_dir(data_dir, key);
    if OLD_STORE_NAMES
        .iter()
        .any(|(_, name)| std::fs::symlink_metadata(target.join(name)).is_ok())
    {
        return Ok(());
    }
    let keys = [key.to_string(), path_key(root)];
    for dir in std::iter::once(data_dir).chain(old_dirs.iter().map(PathBuf::as_path)) {
        for old_key in &keys {
            let found = OLD_STORE_NAMES
                .iter()
                .map(|(suffix, name)| (dir.join(format!("{old_key}.{suffix}")), *name))
                .filter(|(from, _)| std::fs::symlink_metadata(from).is_ok())
                .collect::<Vec<_>>();
            if found.is_empty() {
                continue;
            }
            std::fs::create_dir_all(&target).map_err(|source| Error::Io {
                path: target.clone(),
                source,
            })?;
            for (from, name) in found {
                std::fs::rename(&from, target.join(name))
                    .map_err(|source| Error::Io { path: from, source })?;
            }
            return Ok(());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_open_mints_an_id_and_later_opens_read_it() {
        let vault = tempfile::tempdir().unwrap();
        let first = read_or_mint(vault.path());
        assert!(first.diagnostic.is_none());
        assert_eq!(first.key.len(), 32);
        let again = read_or_mint(vault.path());
        assert_eq!(again.key, first.key);
        let text = std::fs::read_to_string(vault.path().join(".notes-app/vault.json")).unwrap();
        assert!(text.contains(&first.key));
        let leftovers = std::fs::read_dir(vault.path().join(".notes-app"))
            .unwrap()
            .count();
        assert_eq!(leftovers, 1, "no temporary file is left behind");
    }

    #[test]
    fn a_broken_identity_file_is_kept_and_the_path_key_is_used() {
        let vault = tempfile::tempdir().unwrap();
        let file = vault.path().join(".notes-app/vault.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{ "vault_id": "../escape" }"#).unwrap();
        let identity = read_or_mint(vault.path());
        assert_eq!(identity.key, path_key(vault.path()));
        assert_eq!(
            identity.diagnostic.unwrap().kind,
            DiagnosticKind::InvalidVaultIdentity
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            r#"{ "vault_id": "../escape" }"#
        );
    }

    #[test]
    fn a_second_folder_with_the_same_id_asks_copy_or_move() {
        let index = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let first = parent.path().join("Alpha");
        let second = parent.path().join("Alpha copy");
        std::fs::create_dir_all(&first).unwrap();
        let first = first.canonicalize().unwrap();
        let id = resolve(index.path(), &first, read_or_mint(&first), None)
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

        let asked = resolve(index.path(), &second, read_or_mint(&second), None).unwrap_err();
        assert_eq!(asked.code(), "duplicate_vault_id");

        let copy = resolve(
            index.path(),
            &second,
            read_or_mint(&second),
            Some(DuplicateChoice::Copy),
        )
        .unwrap();
        assert_ne!(copy.key, id);
        assert_eq!(read_vault_id(&second).unwrap(), Some(copy.key.clone()));
        assert_eq!(read_vault_id(&first).unwrap(), Some(id.clone()));
        // Both now open without a question.
        resolve(index.path(), &first, read_or_mint(&first), None).unwrap();
        resolve(index.path(), &second, read_or_mint(&second), None).unwrap();
    }

    #[test]
    fn answering_moved_keeps_one_id_and_records_the_new_path_in_vaults_json() {
        let data = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let parent = parent.path().canonicalize().unwrap();
        let first = parent.join("Alpha");
        std::fs::create_dir_all(&first).unwrap();
        let id = resolve(data.path(), &first, read_or_mint(&first), None)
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
            read_or_mint(&second),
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
        let id = resolve(index.path(), &before, read_or_mint(&before), None)
            .unwrap()
            .key;
        let after = parent.path().canonicalize().unwrap().join("Beta");
        std::fs::rename(&before, &after).unwrap();
        let moved = resolve(index.path(), &after, read_or_mint(&after), None).unwrap();
        assert_eq!(moved.key, id);
    }

    #[test]
    fn stores_from_older_layouts_move_into_the_vault_folder_once() {
        let data = tempfile::tempdir().unwrap();
        let legacy_dir = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let root = vault.path().canonicalize().unwrap();
        let old = path_key(&root);
        for name in [
            "drafts.sqlite",
            "drafts.sqlite-wal",
            "device.json",
            "sqlite",
        ] {
            std::fs::write(legacy_dir.path().join(format!("{old}.{name}")), name).unwrap();
        }
        std::fs::create_dir(legacy_dir.path().join(format!("{old}.ops"))).unwrap();
        std::fs::write(legacy_dir.path().join("other.sqlite"), "").unwrap();

        adopt_old_stores(data.path(), &[legacy_dir.path().into()], &root, "id1").unwrap();
        let target = store_dir(data.path(), "id1");
        assert_eq!(
            std::fs::read_to_string(target.join("drafts.sqlite")).unwrap(),
            "drafts.sqlite"
        );
        assert_eq!(
            std::fs::read_to_string(target.join("index.sqlite")).unwrap(),
            "sqlite"
        );
        assert!(target.join("device.json").is_file());
        assert!(target.join("drafts.sqlite-wal").is_file());
        assert!(target.join("journal").is_dir());
        assert!(legacy_dir.path().join("other.sqlite").is_file());
        assert_eq!(std::fs::read_dir(legacy_dir.path()).unwrap().count(), 1);

        // Stores already in the vault's folder are never replaced.
        std::fs::write(legacy_dir.path().join(format!("{old}.device.json")), "late").unwrap();
        adopt_old_stores(data.path(), &[legacy_dir.path().into()], &root, "id1").unwrap();
        assert_eq!(
            std::fs::read_to_string(target.join("device.json")).unwrap(),
            "device.json"
        );
    }
}
