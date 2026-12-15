//! Creating, importing, exporting, backing up, renaming and trashing files.

use crate::*;

#[tauri::command]
pub(crate) async fn note_create(
    path: String,
    text: String,
    state: State<'_, AppState>,
) -> HostResult<String> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.create_note(&path, &text)).await??)
}

/// Copies a source vault without modifying it. The destination may already exist; name
/// collisions are suffixed and every copied file is checked against BLAKE3.
#[tauri::command]
pub(crate) async fn vault_import(source: String, destination: String) -> HostResult<ImportReport> {
    Ok(spawn_blocking(move || {
        notes_core::transfer::import_vault(Path::new(&source), Path::new(&destination))
    })
    .await??)
}

#[tauri::command]
pub(crate) async fn vault_export_obsidian(
    destination: String,
    state: State<'_, AppState>,
) -> HostResult<ImportReport> {
    let session = state.session()?;
    // A read-only vault writes nothing of any kind, exports included (D66).
    if session.read_only() {
        return Err(read_only());
    }
    let root = session.vault().root().to_path_buf();
    Ok(spawn_blocking(move || {
        notes_core::transfer::export_obsidian(&root, Path::new(&destination))
    })
    .await??)
}

#[tauri::command]
pub(crate) async fn vault_backup_workspace(
    destination: String,
    options: BackupOptions,
    state: State<'_, AppState>,
) -> HostResult<BackupReport> {
    let active = state.active_vault()?;
    // A read-only vault writes nothing of any kind, backups included (D66).
    if active.session.read_only() {
        return Err(read_only());
    }
    let root = active.session.vault().root().to_path_buf();
    Ok(spawn_blocking(move || {
        notes_core::transfer::backup_workspace_with_drafts(
            &root,
            Path::new(&destination),
            options,
            active
                .draft_path
                .as_deref()
                .map(|path| notes_core::transfer::DraftSource {
                    path,
                    vault_identity: &active.vault_identity,
                }),
        )
    })
    .await??)
}

/// Restores unsaved drafts from a workspace backup into the open vault, only when the
/// snapshot names this vault and only after the person confirms (D61). Drafts already here
/// are kept; the snapshot only fills in missing ones.
#[tauri::command]
pub(crate) async fn vault_restore_drafts(
    backup: String,
    confirmed: bool,
    state: State<'_, AppState>,
) -> HostResult<DraftRestoreOutcome> {
    let active = state.active_vault()?;
    if active.drafts.is_none() {
        return Err(read_only());
    }
    spawn_blocking(move || {
        let found = notes_core::transfer::find_draft_backup(Path::new(&backup))?;
        if found.vault_identity != active.vault_identity {
            return Err(HostError {
                code: "draft_backup_other_vault",
                message: "These unsaved drafts were backed up from a different vault and are not restored here.".into(),
            });
        }
        let drafts = drafts::read_snapshot(&found.path)?;
        if !confirmed {
            return Ok(DraftRestoreOutcome::ConfirmationRequired {
                drafts: u32::try_from(drafts.len()).unwrap_or(u32::MAX),
            });
        }
        let store = active.drafts.as_ref().ok_or_else(read_only)?;
        let (restored, kept) = store.merge(&drafts)?;
        Ok(DraftRestoreOutcome::Restored { restored, kept })
    })
    .await?
}

#[tauri::command]
pub(crate) async fn folder_create(path: String, state: State<'_, AppState>) -> HostResult<()> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.create_folder(&path)).await??)
}

#[tauri::command]
pub(crate) async fn path_rename(
    from: String,
    to: String,
    state: State<'_, AppState>,
) -> HostResult<RenameReport> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.rename(&from, &to)).await??)
}

#[tauri::command]
pub(crate) async fn rename_undo(state: State<'_, AppState>) -> HostResult<RenameReport> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.undo_rename()).await??)
}

#[tauri::command]
pub(crate) async fn path_trash(path: String, state: State<'_, AppState>) -> HostResult<String> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.trash(&path)).await??)
}
