//! Checks of where the app keeps its files, and of notes that lost their text.

use super::*;

/// Notes flagged as emptied, so the flag is still there after a restart.
pub(super) const EMPTIED_NOTES_FILE: &str = "emptied-notes.json";

/// Losing this file only loses a warning, so an unreadable one reads as empty.
pub(super) fn load_emptied(store_dir: &Path) -> BTreeSet<String> {
    fs::read(store_dir.join(EMPTIED_NOTES_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// The index folder for a vault: created, never inside the vault, and never on a network
/// drive, because SQLite WAL needs shared memory on one host (D65).
pub(super) fn checked_index_dir(index_dir: &Path, vault_root: &Path) -> Result<PathBuf> {
    // Refused before anything is created: no folder appears inside the vault.
    if index_dir
        .ancestors()
        .find_map(|dir| dir.canonicalize().ok())
        .is_some_and(|existing| existing.starts_with(vault_root))
    {
        return Err(Error::IndexInsideVault(index_dir.to_path_buf()));
    }
    crate::storage::refuse_network_before_creating(index_dir)?;
    std::fs::create_dir_all(index_dir).map_err(|source| Error::Io {
        path: index_dir.to_path_buf(),
        source,
    })?;
    let dir = index_dir.canonicalize().map_err(|source| Error::Io {
        path: index_dir.to_path_buf(),
        source,
    })?;
    if dir.starts_with(vault_root) {
        return Err(Error::IndexInsideVault(dir));
    }
    if crate::storage::filesystem_kind(&dir) == crate::storage::FilesystemKind::Network {
        return Err(Error::IndexOnNetworkDrive(dir));
    }
    Ok(dir)
}

/// Warnings about the index folder and `sync.json`, from the settings as loaded.
pub(super) fn settings_diagnostics(
    index_dir: &Path,
    settings_dir: &Path,
    settings: &crate::storage::SyncSettings,
) -> Vec<Diagnostic> {
    let mut out = index_sync_root_diagnostic(
        index_dir,
        crate::storage::sync_root_for(index_dir, &settings.sync_roots),
    )
    .into_iter()
    .collect::<Vec<_>>();
    if !settings.problems.is_empty() {
        out.push(Diagnostic {
            path: settings_dir
                .join(crate::storage::SYNC_SETTINGS_FILE)
                .display()
                .to_string(),
            kind: crate::vault::DiagnosticKind::InvalidSyncSettings,
            message: format!(
                "sync.json is ignored and the defaults apply until it is fixed: {}",
                settings.problems.join(" ")
            ),
        });
    }
    out
}

/// Cloud roots that hold the vault, for the layered-sync check.
pub(super) fn detected_cloud_sync_roots(vault_root: &Path) -> Vec<PathBuf> {
    crate::storage::cloud_root_for(vault_root)
        .into_iter()
        .collect()
}

pub(super) fn layered_sync_diagnostic(
    vault_root: &Path,
    cloud_roots: &[PathBuf],
) -> Option<Diagnostic> {
    let root = vault_root.canonicalize().ok()?;
    let cloud_root = cloud_roots
        .iter()
        .filter_map(|cloud| cloud.canonicalize().ok())
        .find(|cloud| root.starts_with(cloud))?;
    let marker = root
        .ancestors()
        .take_while(|ancestor| ancestor.starts_with(&cloud_root))
        .find(|ancestor| ancestor.join(".stfolder").is_dir())?;
    Some(Diagnostic {
        path: marker
            .strip_prefix(&root)
            .ok()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| marker.display().to_string()),
        kind: crate::vault::DiagnosticKind::LayeredSync,
        message: format!(
            "This vault is under cloud sync root {} and also under Syncthing marker {}. Eviction can be propagated as a deletion by the other sync engine.",
            cloud_root.display(),
            marker.display()
        ),
    })
}

pub(super) fn index_sync_root_diagnostic(
    index_dir: &Path,
    hit: Option<crate::storage::SyncRootHit>,
) -> Option<Diagnostic> {
    let hit = hit?;
    Some(Diagnostic {
        path: index_dir.display().to_string(),
        kind: crate::vault::DiagnosticKind::IndexInSyncRoot,
        message: format!(
            "The SQLite index and draft store are inside {}, detected as sync-managed ({}). Move them outside synced folders to avoid database and WAL sync conflicts.",
            hit.root.display(),
            hit.reason
        ),
    })
}

impl Shared {
    /// Flags notes a pass found emptied by someone else, and drops the flag once a note
    /// has text again or is gone (REQ-STO-15).
    pub(super) fn flag_emptied(&self, report: &SyncReport, vault: &Vault) {
        let mut emptied = self.emptied.lock().unwrap();
        let before = emptied.clone();
        emptied.retain(|path| {
            vault
                .read_note(path)
                .is_ok_and(|file| file.revision.size == 0)
        });
        let pending = self.pending_saves.lock().unwrap();
        for path in &report.emptied {
            let own_save = report.changed.iter().any(|(changed, revision)| {
                changed == path && pending.get(path) == Some(&revision.hash)
            });
            if !own_save {
                emptied.insert(path.clone());
            }
        }
        if *emptied != before
            && let Some(store_dir) = &self.storage.store_dir
            && let Ok(bytes) = serde_json::to_vec(&*emptied)
        {
            let _ = fs::write(store_dir.join(EMPTIED_NOTES_FILE), bytes);
        }
    }
}
