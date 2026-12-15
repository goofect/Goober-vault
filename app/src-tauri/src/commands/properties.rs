//! Effective properties, the inspector, app values and property patches.

use crate::*;

#[tauri::command]
pub(crate) async fn property_effective(
    block_id: String,
    today: String,
    state: State<'_, AppState>,
) -> HostResult<Vec<EffectiveProperty>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.effective_properties(&block_id, &today)).await??)
}

#[tauri::command]
pub(crate) async fn property_inspector(
    path: String,
    line: Option<u32>,
    target: Option<PropertyTarget>,
    today: String,
    state: State<'_, AppState>,
) -> HostResult<PropertyInspector> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.property_inspector(&path, line, target, &today)).await??)
}

#[tauri::command]
pub(crate) async fn rule_failure_summaries(
    today: String,
    state: State<'_, AppState>,
) -> HostResult<Vec<notes_core::derivations::RuleFailureSummary>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.rule_failure_summaries(&today)).await??)
}

#[tauri::command]
pub(crate) async fn property_app(
    entity: String,
    key: String,
    state: State<'_, AppState>,
) -> HostResult<AppPropertyState> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.app_property(&entity, &key)).await??)
}

#[tauri::command]
pub(crate) async fn property_app_set(
    entity: String,
    key: String,
    value: Value,
    expected_heads: Vec<String>,
    state: State<'_, AppState>,
) -> HostResult<AppPropertyState> {
    let session = state.session()?;
    Ok(
        spawn_blocking(move || session.set_app_property(&entity, &key, value, &expected_heads))
            .await??,
    )
}

#[tauri::command]
pub(crate) async fn property_app_set_batch(
    entity: String,
    writes: Vec<AppPropertyWrite>,
    state: State<'_, AppState>,
) -> HostResult<Vec<AppPropertyState>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.set_app_properties(&entity, &writes)).await??)
}

/// Undo or redo of app-only values on an open note (D22).
#[tauri::command]
pub(crate) async fn property_app_restore(
    entity: String,
    restores: Vec<AppPropertyRestore>,
    state: State<'_, AppState>,
) -> HostResult<Vec<AppPropertyState>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.restore_app_properties(&entity, &restores)).await??)
}

#[tauri::command]
pub(crate) async fn property_app_resolve(
    entity: String,
    key: String,
    present: bool,
    value: Value,
    competing_heads: Vec<String>,
    state: State<'_, AppState>,
) -> HostResult<AppPropertyState> {
    let session = state.session()?;
    Ok(spawn_blocking(move || {
        session.resolve_app_property(&entity, &key, present, value, &competing_heads)
    })
    .await??)
}

#[tauri::command]
pub(crate) async fn property_patch(
    path: String,
    base: Revision,
    target: PropertyTarget,
    key: String,
    patch: PropertyPatch,
    state: State<'_, AppState>,
) -> HostResult<SaveOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.patch_property(&path, &base, target, &key, patch)).await??)
}

#[tauri::command]
pub(crate) async fn property_patch_preview(
    path: String,
    base: Revision,
    source: String,
    target: PropertyTarget,
    key: String,
    patch: PropertyPatch,
    state: State<'_, AppState>,
) -> HostResult<Option<Vec<SourceEdit>>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || {
        session.preview_property_patch(&path, &base, &source, target, &key, patch)
    })
    .await??)
}

#[tauri::command]
pub(crate) async fn property_promote(
    path: String,
    base: Revision,
    target: PropertyTarget,
    key: String,
    expected_heads: Vec<String>,
    state: State<'_, AppState>,
) -> HostResult<SaveOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || {
        session.promote_property(&path, &base, target, &key, &expected_heads)
    })
    .await??)
}

#[tauri::command]
pub(crate) async fn property_demote(
    path: String,
    base: Revision,
    target: PropertyTarget,
    key: String,
    expected_heads: Vec<String>,
    state: State<'_, AppState>,
) -> HostResult<SaveOutcome> {
    let session = state.session()?;
    Ok(
        spawn_blocking(move || {
            session.demote_property(&path, &base, target, &key, &expected_heads)
        })
        .await??,
    )
}

#[tauri::command]
pub(crate) async fn property_move(
    request: PropertyMoveRequest,
    state: State<'_, AppState>,
) -> HostResult<PropertyMoveOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.move_property_value(request)).await??)
}

#[tauri::command]
pub(crate) async fn task_toggle(
    path: String,
    base: Revision,
    block_id: String,
    state: State<'_, AppState>,
) -> HostResult<SaveOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.toggle_task(&path, &base, &block_id)).await??)
}

#[tauri::command]
pub(crate) async fn property_notes(
    key: String,
    value: Option<String>,
    state: State<'_, AppState>,
) -> HostResult<Vec<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.notes_with_property(&key, value.as_deref())).await??)
}

#[tauri::command]
pub(crate) async fn property_keys(state: State<'_, AppState>) -> HostResult<Vec<PropertyKey>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.property_keys()).await??)
}

#[tauri::command]
pub(crate) async fn property_values(
    key: String,
    limit: usize,
    state: State<'_, AppState>,
) -> HostResult<Vec<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.property_values(&key, limit.min(500))).await??)
}
