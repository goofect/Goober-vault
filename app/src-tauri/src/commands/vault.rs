//! Opening a vault, its snapshot, tree, diagnostics and note identities.

use crate::*;

/// Remembers a local folder for the index and drafts in `sync.json` (D66), after
/// checking it can be used, and is not inside `vault`, the folder being opened. When
/// `sync.json` cannot be written (the app-data folder is the one that failed), the folder
/// is still used for the rest of this session.
#[tauri::command]
pub(crate) async fn index_location_set(
    path: String,
    vault: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<()> {
    let app_data = app.path().app_local_data_dir()?;
    let usable = spawn_blocking(move || {
        // Checked before anything is created or probed there: nothing is written into
        // the vault. The picker returns an existing folder; a missing one is checked by
        // its nearest existing ancestor.
        let chosen = Path::new(&path);
        let vault_root = vault.and_then(|vault| Path::new(&vault).canonicalize().ok());
        let existing = chosen.ancestors().find_map(|dir| dir.canonicalize().ok());
        if let (Some(root), Some(existing)) = (vault_root, existing)
            && existing.starts_with(&root)
        {
            return Err(index_location_needed(&notes_core::Error::IndexInsideVault(
                chosen.to_path_buf(),
            )));
        }
        let usable = notes_core::storage::usable_index_dir(chosen)
            .map_err(|error| index_location_needed(&error))?;
        let remembered = notes_core::storage::remember_index_location(&app_data, &usable);
        Ok::<_, HostError>((usable, remembered.is_ok()))
    })
    .await??;
    let (usable, remembered) = usable;
    *state.chosen_data_dir.lock().unwrap() = (!remembered).then_some(usable);
    Ok(())
}

/// Rescans the open vault's files. In a read-only vault this is the Refresh action, a
/// full in-memory rescan (D69).
#[tauri::command]
pub(crate) fn vault_refresh(state: State<'_, AppState>) -> HostResult<()> {
    state.session()?.reconcile();
    Ok(())
}

/// Explicitly backs up and recreates an unusable synced vault identity (D77).
#[tauri::command]
pub(crate) fn vault_identity_recreate(
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<Option<String>> {
    let active = state.active_vault()?;
    if active.generation != generation {
        return Err(vault_changed());
    }
    active
        .session
        .backup_and_recreate_vault_identity()
        .map_err(HostError::from)
}

#[tauri::command]
pub(crate) async fn vault_open(
    path: String,
    duplicate: Option<String>,
    read_only: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<OpenedVault> {
    let app_data = app.path().app_local_data_dir()?;
    let duplicate = match duplicate.as_deref() {
        None => None,
        Some("copy") => Some(DuplicateChoice::Copy),
        Some("move") => Some(DuplicateChoice::Move),
        Some(_) => {
            return Err(HostError {
                code: "invalid_argument",
                message: "duplicate must be \"copy\" or \"move\".".into(),
            });
        }
    };
    let read_only = read_only.unwrap_or(false);
    let chosen_data_dir = state.chosen_data_dir.lock().unwrap().clone();
    let subscribers = state.subscribers.clone();
    let generation = state.generations.fetch_add(1, Ordering::SeqCst) + 1;
    let mut active = spawn_blocking(move || {
        let storage = if read_only {
            // The person declined to choose a folder: open with nothing written (D66).
            SessionStorage {
                data_dir: app_data.clone(),
                settings_dir: Some(app_data.clone()),
                read_only: true,
                ..SessionStorage::default()
            }
        } else {
            SessionStorage {
                data_dir: data_dir(&app_data, chosen_data_dir)?,
                settings_dir: Some(app_data.clone()),
                duplicate,
                read_only: false,
            }
        };
        let session = VaultSession::open_with(path, &storage, move |events| {
            send(&subscribers, generation, events)
        })
        .map_err(|error| match error {
            // The chosen folder cannot hold this vault's stores: ask for another (D66).
            notes_core::Error::IndexInsideVault(_)
            | notes_core::Error::IndexInSyncRoot(..)
            | notes_core::Error::IndexOnNetworkDrive(_) => {
                index_location_needed(&error)
            }
            error => HostError::from(error),
        })?;
        session.watch()?;
        let vault_identity = session.vault_key().to_string();
        let draft_path = session.store_dir().map(|dir| dir.join(DRAFTS_FILE));
        let drafts = match &draft_path {
            Some(path) => Some(Arc::new(DraftStore::open(path)?)),
            None => None,
        };
        let workspace_state = Arc::new(workspace_state::WorkspaceStateStore::for_store_dir(
            session.store_dir(),
        ));
        Ok::<_, HostError>(ActiveVault {
            session: Arc::new(session),
            drafts,
            draft_path,
            vault_identity,
            workspace_state,
            extension_log: Default::default(),
            layout_theme: Arc::default(),
            generation: 0,
        })
    })
    .await??;

    active.generation = generation;
    let session = active.session.clone();
    let info = session.info();
    let vault_key = session.vault_key().to_string();
    let index_rebuilt = session.opened.rebuilt.clone();
    {
        let mut current = state.active_vault.write().unwrap();
        // Two opens raced and a later one already won: this one is dropped.
        if current.as_ref().is_some_and(|a| a.generation > generation) {
            return Err(vault_changed());
        }
        state.images.lock().unwrap().begin_vault(generation);
        *state.move_plan.lock().unwrap() = None;
        *current = Some(active);
    }
    restore_window(&app, generation).await;
    state.emit(
        generation,
        VaultEvent::Opened {
            info: info.clone(),
            index_rebuilt,
        },
    );
    state.emit(
        generation,
        VaultEvent::CatalogSyncUpdated {
            state: session.catalog_sync_state(),
        },
    );
    // A rename finished while opening is reported like one finished in the session (D141).
    for (from, to) in session.recovered.iter().flat_map(|report| &report.moved) {
        state.emit(
            generation,
            VaultEvent::FileRenamed {
                from: from.clone(),
                to: to.clone(),
                in_app: true,
            },
        );
    }
    let recovered_moves = session
        .recovered_block_moves
        .iter()
        .filter_map(|report| session.block_move_report(&report.move_id))
        .collect::<Vec<_>>();
    for report in recovered_moves {
        state.emit(
            generation,
            VaultEvent::BlockMoveUpdated {
                report: Box::new(report),
            },
        );
    }
    let schema_session = session.clone();
    let schema_status = spawn_blocking(move || schema_session.schema_status()).await??;
    state.emit(
        generation,
        VaultEvent::SchemaStatusUpdated {
            statuses: schema_status,
        },
    );
    Ok(OpenedVault {
        info,
        vault_key,
        generation,
        read_only,
    })
}

/// The tree, totals and diagnostics, all from the same vault session.
#[tauri::command]
pub(crate) async fn vault_snapshot(state: State<'_, AppState>) -> HostResult<VaultSnapshot> {
    let active = state.active_vault()?;
    let session = active.session;
    Ok(spawn_blocking(move || VaultSnapshot {
        generation: active.generation,
        info: session.info(),
        entries: session.entries(),
        diagnostics: session.diagnostics(),
    })
    .await?)
}

/// Resolves an embed and renders it if it is a note, in one vault session, so a folder
/// switch between the two steps cannot mix vaults.
#[tauri::command]
pub(crate) async fn embed_load(
    target: String,
    current_path: String,
    state: State<'_, AppState>,
) -> HostResult<Option<EmbedLoad>> {
    let session = state.session()?;
    Ok(
        spawn_blocking(move || -> notes_core::Result<Option<EmbedLoad>> {
            let target = if target.starts_with('#') {
                format!("{current_path}{target}")
            } else {
                target
            };
            let fragment = target
                .split('|')
                .next()
                .and_then(|target| target.split_once('#').map(|(_, fragment)| fragment));
            let Some(mut target) = session.resolve_link(&target)? else {
                return Ok(None);
            };
            let slice = if session.note_kind(&target.path) == Some(EntryKind::Note) {
                fragment
                    .map(|fragment| session.embed_slice(&target.path, fragment))
                    .transpose()?
                    .flatten()
            } else {
                None
            };
            if let Some(line) = slice.as_ref().and_then(|slice| slice.line) {
                target.line = Some(line);
                target.fragment_missing = false;
            }
            let note = if session.note_kind(&target.path) == Some(EntryKind::Note) {
                Some(session.render_note(&target.path)?)
            } else {
                None
            };
            Ok(Some(EmbedLoad {
                target,
                note,
                slice,
            }))
        })
        .await??,
    )
}

#[tauri::command]
pub(crate) async fn tree_list(state: State<'_, AppState>) -> HostResult<Vec<TreeEntry>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.entries()).await?)
}

#[tauri::command]
pub(crate) async fn vault_info(state: State<'_, AppState>) -> HostResult<VaultInfo> {
    Ok(state.session()?.info())
}

#[tauri::command]
pub(crate) async fn vault_diagnostics(state: State<'_, AppState>) -> HostResult<Vec<Diagnostic>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.diagnostics()).await?)
}

#[tauri::command]
pub(crate) async fn workspace_problems(
    today: String,
    state: State<'_, AppState>,
) -> HostResult<Vec<notes_core::metadata::WorkspaceProblem>> {
    let active = state.active_vault()?;
    let session = active.session.clone();
    let theme_of = active.clone();
    let extensions = extensions::Extensions::new(active.session, active.extension_log);
    let refused_css = state.free_form.refused();
    Ok(spawn_blocking(move || {
        let mut problems = session.workspace_problems(&today)?;
        problems.extend(extensions.problems());
        let theme = crate::free_form_css::chosen_theme(&theme_of);
        problems.extend(crate::free_form_css::problems(
            &session,
            theme.as_deref(),
            &refused_css,
        ));
        Ok::<_, notes_core::Error>(problems)
    })
    .await??)
}

#[tauri::command]
pub(crate) async fn workspace_conflicts(
    state: State<'_, AppState>,
) -> HostResult<Vec<notes_core::metadata::WorkspaceConflict>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.workspace_conflicts()).await??)
}

#[tauri::command]
pub(crate) async fn note_identity_reviews(
    state: State<'_, AppState>,
) -> HostResult<Vec<NoteIdentityReview>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.note_identity_reviews()).await??)
}

#[tauri::command]
pub(crate) async fn note_identity_id(
    path: String,
    state: State<'_, AppState>,
) -> HostResult<Option<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.note_identity_id(&path)).await??)
}

#[tauri::command]
pub(crate) async fn note_schema_ids(
    path: String,
    state: State<'_, AppState>,
) -> HostResult<Vec<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.note_schema_ids(&path)).await??)
}

/// The note ID and URI, which carry the relations the note states (REQ-ONT-38).
#[tauri::command]
pub(crate) async fn note_name(
    path: String,
    state: State<'_, AppState>,
) -> HostResult<Option<NoteName>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.note_name(&path)).await??)
}

#[tauri::command]
pub(crate) async fn note_identity_path(
    note_id: String,
    state: State<'_, AppState>,
) -> HostResult<Option<String>> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.note_identity_path(&note_id)).await??)
}

#[tauri::command]
pub(crate) async fn note_identity_relink(
    from_path: String,
    to_path: String,
    state: State<'_, AppState>,
) -> HostResult<String> {
    let session = state.session()?;
    Ok(spawn_blocking(move || session.relink_note_identity(&from_path, &to_path)).await??)
}
