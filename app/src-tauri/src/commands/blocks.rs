//! Line endings, portable blocks and block moves.

use crate::*;

#[tauri::command]
pub(crate) async fn note_normalize_line_endings(
    path: String,
    base: Revision,
    state: State<'_, AppState>,
) -> HostResult<SaveOutcome> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.normalize_line_endings(&path, &base)).await??)
}

#[tauri::command]
pub(crate) async fn block_make_portable(
    path: String,
    base: Revision,
    block_id: String,
    state: State<'_, AppState>,
) -> HostResult<PortableEdit> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.make_block_portable(&path, &base, &block_id)).await??)
}

#[tauri::command]
pub(crate) async fn block_extract_plan(
    source: BlockRef,
    schema_id: Option<String>,
    title: String,
    expected_source: Revision,
    carry_over: Vec<String>,
    state: State<'_, AppState>,
) -> HostResult<BlockExtractPlanSummary> {
    let active = state.active_vault()?;
    let generation = active.generation;
    let session = active.session;
    let (plan, summary) = spawn_blocking(move || {
        let plan = session.plan_block_extract(
            &source,
            schema_id.as_deref(),
            &title,
            &expected_source,
            &carry_over,
        )?;
        let summary = plan.summary.clone();
        Ok::<_, notes_core::Error>((plan, summary))
    })
    .await??;
    let current = state.active_vault.read().unwrap();
    if !current
        .as_ref()
        .is_some_and(|active| active.generation == generation)
    {
        return Err(vault_changed());
    }
    *state.extract_plan.lock().unwrap() = Some((generation, plan));
    Ok(summary)
}

#[tauri::command]
pub(crate) async fn block_extract_commit(
    move_id: String,
    state: State<'_, AppState>,
) -> HostResult<BlockMoveReport> {
    let active = state.active_vault()?;
    let generation = active.generation;
    let plan = {
        let mut stored = state.extract_plan.lock().unwrap();
        match stored.as_ref() {
            Some((plan_generation, plan))
                if *plan_generation == generation && plan.summary.move_id == move_id =>
            {
                stored.take().map(|(_, plan)| plan).unwrap()
            }
            _ => {
                return Err(HostError {
                    code: "unknown_plan",
                    message: "No reviewed block extraction matches that plan ID.".into(),
                });
            }
        }
    };
    let session = active.session;
    Ok(spawn_blocking(move || session.commit_block_extract(plan)).await??)
}

#[tauri::command]
pub(crate) async fn block_move_plan(
    source: BlockRef,
    destination: BlockMoveDestination,
    expected_source: Revision,
    expected_destination: Revision,
    state: State<'_, AppState>,
) -> HostResult<BlockMovePlanSummary> {
    let active = state.active_vault()?;
    let generation = active.generation;
    let session = active.session;
    let (plan, summary) = spawn_blocking(move || {
        let plan = session.plan_block_move(
            &source,
            destination,
            &expected_source,
            &expected_destination,
        )?;
        let summary = plan.summary.clone();
        Ok::<_, notes_core::Error>((plan, summary))
    })
    .await??;
    let current = state.active_vault.read().unwrap();
    if !current
        .as_ref()
        .is_some_and(|active| active.generation == generation)
    {
        return Err(vault_changed());
    }
    *state.move_plan.lock().unwrap() = Some((generation, plan));
    Ok(summary)
}

#[tauri::command]
pub(crate) async fn block_move_commit(
    move_id: String,
    state: State<'_, AppState>,
) -> HostResult<BlockMoveReport> {
    let active = state.active_vault()?;
    let generation = active.generation;
    let plan = {
        let mut stored = state.move_plan.lock().unwrap();
        match stored.as_ref() {
            Some((plan_generation, plan))
                if *plan_generation == generation && plan.summary.move_id == move_id =>
            {
                stored.take().map(|(_, plan)| plan).unwrap()
            }
            _ => {
                return Err(HostError {
                    code: "unknown_plan",
                    message: "No reviewed block move matches that plan ID.".into(),
                });
            }
        }
    };
    let session = active.session;
    Ok(spawn_blocking(move || session.commit_block_move(plan)).await??)
}

#[tauri::command]
pub(crate) async fn block_moves_incomplete(
    state: State<'_, AppState>,
) -> HostResult<Vec<IncompleteBlockMove>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.incomplete_block_moves()).await??)
}

#[tauri::command]
pub(crate) async fn block_move_resume(
    move_id: String,
    state: State<'_, AppState>,
) -> HostResult<BlockMoveReport> {
    on_unfinished_move(state.session()?, move_id, |session, id| {
        session.resume_block_move(id)
    })
    .await
}

/// Runs `act` on an unfinished block move; any other ID is `unknown_move`.
pub(crate) async fn on_unfinished_move<T: Send + 'static>(
    session: Arc<VaultSession>,
    move_id: String,
    act: impl FnOnce(&VaultSession, &str) -> notes_core::Result<T> + Send + 'static,
) -> HostResult<T> {
    let unknown = || HostError {
        code: "unknown_move",
        message: "No unfinished block move has that ID.".into(),
    };
    spawn_blocking(move || {
        if !session
            .incomplete_block_moves()?
            .iter()
            .any(|unfinished| unfinished.move_id == move_id)
        {
            return Err(unknown());
        }
        match act(&session, &move_id) {
            Err(error) if error.code() == "not_found" => Err(unknown()),
            result => result.map_err(HostError::from),
        }
    })
    .await?
}

#[tauri::command]
pub(crate) async fn block_move_finish(
    move_id: String,
    confirmed: std::collections::BTreeMap<String, String>,
    state: State<'_, AppState>,
) -> HostResult<BlockMoveFinish> {
    on_unfinished_move(state.session()?, move_id, move |session, id| {
        session.finish_block_move(id, &confirmed)
    })
    .await
}

#[tauri::command]
pub(crate) async fn block_move_dismiss(
    move_id: String,
    state: State<'_, AppState>,
) -> HostResult<()> {
    on_unfinished_move(state.session()?, move_id, |session, id| {
        session.dismiss_block_move(id)
    })
    .await
}
