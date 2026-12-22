//! Block identity reviews and catalog devices.

use crate::*;

#[tauri::command]
pub(crate) async fn block_identity_reviews(
    state: State<'_, AppState>,
) -> HostResult<Vec<notes_core::index::IdentityReview>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.identity_reviews()).await?)
}

#[tauri::command]
pub(crate) async fn block_identity_relink(
    block_id: String,
    candidate_id: String,
    state: State<'_, AppState>,
) -> HostResult<String> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.confirm_identity_relink(&block_id, &candidate_id)).await??)
}

#[tauri::command]
pub(crate) async fn block_identity_dismiss(
    block_id: String,
    state: State<'_, AppState>,
) -> HostResult<()> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.dismiss_identity_review(&block_id)).await??)
}

#[tauri::command]
pub(crate) async fn identity_links(
    state: State<'_, AppState>,
) -> HostResult<Vec<notes_core::catalog::IdentityLink>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.identity_links()).await?)
}

#[tauri::command]
pub(crate) async fn identity_set_link(
    a: String,
    b: String,
    linked: bool,
    state: State<'_, AppState>,
) -> HostResult<()> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.set_identity_link(&a, &b, linked)).await??)
}

#[tauri::command]
pub(crate) async fn catalog_sync_status(
    state: State<'_, AppState>,
) -> HostResult<CatalogSyncState> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.catalog_sync_state()).await?)
}

#[tauri::command]
pub(crate) async fn catalog_devices(
    state: State<'_, AppState>,
) -> HostResult<Vec<CatalogDeviceState>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.catalog_devices()).await??)
}

#[tauri::command]
pub(crate) async fn catalog_device_retire(
    device_id: String,
    confirmed: bool,
    state: State<'_, AppState>,
) -> HostResult<Vec<CatalogDeviceState>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.retire_catalog_device(&device_id, confirmed)).await??)
}
