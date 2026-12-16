//! Schema status and adoption.

use crate::*;

#[tauri::command]
pub(crate) async fn schema_status(state: State<'_, AppState>) -> HostResult<Vec<SchemaStatus>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.schema_status()).await??)
}

#[tauri::command]
pub(crate) async fn schema_adopt_active(
    schema_id: String,
    expected_active_hash: Option<String>,
    expected_working_hash: Option<String>,
    state: State<'_, AppState>,
) -> HostResult<SchemaOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || {
        session.schema_adopt_active(
            &schema_id,
            expected_active_hash.as_deref(),
            expected_working_hash.as_deref(),
        )
    })
    .await??)
}

#[tauri::command]
pub(crate) async fn schema_keep_working(
    schema_id: String,
    expected_working_hash: Option<String>,
    competing_heads: Vec<String>,
    state: State<'_, AppState>,
) -> HostResult<SchemaOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || {
        session.schema_keep_working(
            &schema_id,
            expected_working_hash.as_deref(),
            &competing_heads,
        )
    })
    .await??)
}
