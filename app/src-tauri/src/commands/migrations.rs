//! Declared migrations (REQ-EXT-09): list, plan (the dry run), and apply a reviewed plan.

use crate::*;
use notes_core::migrate::{MigrationReport, MigrationSummary};

#[tauri::command]
pub(crate) async fn migrations_list(
    state: State<'_, AppState>,
) -> HostResult<Vec<MigrationSummary>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.migrations()).await??)
}

#[tauri::command]
pub(crate) async fn migration_plan(
    id: String,
    state: State<'_, AppState>,
) -> HostResult<MigrationReport> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.plan_migration(&id)).await??)
}

/// Writes only when a fresh plan equals `reviewed`; otherwise `stale_plan`.
#[tauri::command]
pub(crate) async fn migration_apply(
    reviewed: MigrationReport,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<MigrationReport> {
    let active = state.active_vault()?;
    require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(spawn_blocking(move || session.apply_migration(&reviewed)).await??)
}
