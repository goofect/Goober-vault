//! Creating, importing, exporting, backing up, renaming, trashing and restoring files.

use crate::picked::Picked;
use crate::*;
use tauri::ipc::{InvokeBody, Request};

#[tauri::command]
pub(crate) async fn note_create(
    path: String,
    text: String,
    state: State<'_, AppState>,
) -> HostResult<String> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.create_note(&path, &text)).await??)
}

/// Saves a pasted or dropped file next to a note and returns the path created. The request body
/// is the file's bytes; the note path and file name arrive URL-encoded in headers.
#[tauri::command]
pub(crate) async fn attachment_save(
    request: Request<'_>,
    state: State<'_, AppState>,
) -> HostResult<String> {
    let session = state.session()?;
    let note_path = decoded_header(request.headers().get("x-note-path"))?;
    let name = decoded_header(request.headers().get("x-file-name"))?;
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err(bad_attachment("the file's bytes are missing"));
    };
    // Refused before the bytes are copied again; the core checks the same limit.
    if bytes.len() > VaultSession::ATTACHMENT_LIMIT_BYTES {
        return Err(notes_core::Error::AttachmentTooLarge {
            size: bytes.len(),
            limit: VaultSession::ATTACHMENT_LIMIT_BYTES,
        }
        .into());
    }
    let bytes = bytes.clone();
    Ok(spawn_blocking(move || session.save_attachment(&note_path, &name, &bytes)).await??)
}

fn bad_attachment(message: &str) -> HostError {
    HostError {
        code: "invalid_request",
        message: message.into(),
    }
}

/// A header value written with `encodeURIComponent`.
fn decoded_header(value: Option<&tauri::http::HeaderValue>) -> HostResult<String> {
    let text = value
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| bad_attachment("the note path or file name is missing"))?;
    Ok(percent_encoding::percent_decode_str(text)
        .decode_utf8()
        .map_err(|_| bad_attachment("the note path or file name is not UTF-8"))?
        .into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::http::HeaderValue;

    #[test]
    fn headers_are_url_decoded_and_must_be_present() {
        let value = HeaderValue::from_static("Gr%C3%BCn%2FPasted%20image.png");
        assert_eq!(
            decoded_header(Some(&value)).ok().as_deref(),
            Some("Grün/Pasted image.png")
        );
        assert!(decoded_header(None).is_err());
        assert!(decoded_header(Some(&HeaderValue::from_static("%FF"))).is_err());
    }
}

/// Copies a source vault without modifying it. The destination may already exist; name
/// collisions are suffixed and every copied file is checked against BLAKE3.
#[tauri::command]
pub(crate) async fn vault_import(
    source: String,
    destination: String,
    picked: State<'_, Picked>,
) -> HostResult<ImportReport> {
    picked.require(&source)?;
    picked.require(&destination)?;
    Ok(spawn_blocking(move || {
        notes_core::transfer::import_vault(Path::new(&source), Path::new(&destination))
    })
    .await??)
}

#[tauri::command]
pub(crate) async fn vault_export_obsidian(
    destination: String,
    state: State<'_, AppState>,
    picked: State<'_, Picked>,
) -> HostResult<ImportReport> {
    picked.require(&destination)?;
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
    picked: State<'_, Picked>,
) -> HostResult<BackupReport> {
    picked.require_inside(&destination)?;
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
    picked: State<'_, Picked>,
) -> HostResult<DraftRestoreOutcome> {
    picked.require(&backup)?;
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

#[tauri::command]
pub(crate) async fn trash_list(state: State<'_, AppState>) -> HostResult<Vec<TrashEntry>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.trash_list()).await??)
}

/// Brings back what `.trash` holds under `name` and returns the path it now has.
#[tauri::command]
pub(crate) async fn trash_restore(name: String, state: State<'_, AppState>) -> HostResult<String> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.restore(&name)).await??)
}
