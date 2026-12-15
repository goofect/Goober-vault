//! Catalog: opening, read-only mode and device identity.

use super::*;

impl Catalog {
    pub(super) fn from_read(
        vault_root: &Path,
        state_path: &Path,
        state: DeviceState,
        read: CatalogRead,
        operation: CatalogOperationLock,
    ) -> Self {
        let identities = identity_map_from_events(&read.events);
        let ambiguous_identities = ambiguous_identity_keys(&read.events);
        let lamport = read.lamport;
        Self {
            vault_root: vault_root.to_path_buf(),
            state_path: state_path.to_path_buf(),
            state: Mutex::new(state),
            events: Mutex::new(read.events),
            identities: Mutex::new(identities),
            ambiguous_identities: Mutex::new(ambiguous_identities),
            pending_identities: Mutex::new(Vec::new()),
            sync_state: Mutex::new(read.sync_state),
            retirements: Mutex::new(read.retirements),
            vector_clock: Mutex::new(read.vector_clock),
            lamport: Mutex::new(lamport),
            checkpoints: Mutex::new(read.checkpoints),
            checkpoint_clocks: Mutex::new(read.checkpoint_clocks),
            tail_stats: Mutex::new(read.tail_stats),
            operation,
            checkpoint_limits: (CHECKPOINT_EVENTS, CHECKPOINT_BYTES),
            read_only: false,
            event_layout: Mutex::new(EventLayout::PerEvent),
            active_segment: Mutex::new(None),
            #[cfg(test)]
            fail_next_append: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Reads the synced catalog for a vault opened read-only (D66). No device ID is
    /// minted or stored: events the index needs while reading (block IDs) live in memory
    /// under a placeholder that is never written, and every catalog write is off.
    pub fn open_read_only(vault_root: &Path) -> Result<Self> {
        let read = read_catalog(vault_root)?;
        let state = DeviceState {
            device_id: format!("read-only-{}", uuid::Uuid::new_v4().simple()),
            last_sequence: 0,
            local_counter: 0,
        };
        let mut catalog = Self::from_read(
            vault_root,
            Path::new(""),
            state,
            read,
            CatalogOperationLock {
                state_path: None,
                local: Arc::new(CatalogLocalLock {
                    gate: Mutex::new(()),
                    file: Mutex::new(None),
                }),
                #[cfg(test)]
                blocked_test_event: Arc::new(Mutex::new(None)),
            },
        );
        catalog.read_only = true;
        Ok(catalog)
    }

    /// True for a catalog opened for a read-only vault.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Chooses how this device writes its own events from now on (D40). Events already
    /// written stay where they are; the reader takes both layouts in one sequence.
    pub fn set_event_layout(&self, layout: EventLayout) {
        *self.event_layout.lock().unwrap() = layout;
    }

    pub fn event_layout(&self) -> EventLayout {
        *self.event_layout.lock().unwrap()
    }

    #[cfg(test)]
    pub(crate) fn fail_next_append_for_test(&self) {
        self.fail_next_append
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Opens the synced catalog and local device state. `state_path` belongs beside the
    /// per-user index, outside the vault.
    pub fn open(vault_root: &Path, state_path: &Path) -> Result<Self> {
        checked_vault_dir(vault_root, Path::new(CATALOG_DIR))?;
        let operation = operation_lock(state_path);
        let _writer = operation.lock()?;
        let stored: Option<DeviceState> = match fs::read(state_path) {
            Ok(bytes) => Some(serde_json::from_slice(&bytes).map_err(|e| {
                Error::Catalog(format!(
                    "invalid local device state {}: {e}",
                    state_path.display()
                ))
            })?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(io_error(state_path, e)),
        };
        // An append this device never finished must not pause it (D40).
        if let Some(stored) = &stored {
            repair_local_segment(vault_root, &stored.device_id)?;
        }
        let read = read_catalog(vault_root)?;

        let mut state = stored.unwrap_or_else(|| DeviceState {
            device_id: uuid::Uuid::new_v4().to_string(),
            last_sequence: 0,
            local_counter: 0,
        });
        let local_sequence = read
            .vector_clock
            .get(&state.device_id)
            .copied()
            .unwrap_or_default();
        let local_unpublished: Vec<_> = read
            .tail_events
            .iter()
            .filter(|event| {
                event.device_id == state.device_id && event.sequence > state.last_sequence
            })
            .collect();
        let retired = read
            .events
            .iter()
            .any(|event| event.kind == "device.retire" && event.entity == state.device_id);
        let restored_registration = read.events.iter().find(|event| {
            event.kind == "device.register"
                && event.payload.get("restored_from").and_then(Value::as_str)
                    == Some(state.device_id.as_str())
        });
        if (retired || local_sequence > state.last_sequence)
            && let Some(registration) = restored_registration
        {
            let old_device = state.device_id.clone();
            let new_device = registration.device_id.clone();
            state = DeviceState {
                last_sequence: read
                    .vector_clock
                    .get(&new_device)
                    .copied()
                    .unwrap_or_default(),
                local_counter: last_local_counter(&read.events, &new_device),
                device_id: new_device,
            };
            write_device_state(
                state_path,
                &serde_json::to_vec(&state).map_err(|error| Error::Catalog(error.to_string()))?,
                &operation,
            )
            .map_err(|error| io_error(state_path, error))?;
            let catalog = Self::from_read(vault_root, state_path, state, read, operation.clone());
            if !retired {
                catalog.append_retirement_locked(
                    &old_device,
                    serde_json::json!({
                        "reason":"device state restored from backup",
                        "last_sequence": local_sequence
                    }),
                )?;
            }
            return Ok(catalog);
        }
        if read.has_rejected_gap(&state.device_id) && !retired && restored_registration.is_none() {
            state = new_device_state(state_path, &operation)?;
            return Ok(Self::from_read(
                vault_root,
                state_path,
                state,
                read,
                operation.clone(),
            ));
        }
        if retired || local_sequence > state.last_sequence {
            // A single event can be ahead when a process stopped after the immutable event
            // reached disk but before its local counter file was replaced. Repair that
            // narrow crash window; multiple unpublished events indicate a restored backup.
            if !retired
                && state.last_sequence.checked_add(1) == Some(local_sequence)
                && local_unpublished.len() == 1
            {
                state.last_sequence = local_sequence;
                state.local_counter = state
                    .local_counter
                    .max(last_local_counter(&read.events, &state.device_id));
                let bytes =
                    serde_json::to_vec(&state).map_err(|e| Error::Catalog(e.to_string()))?;
                write_device_state(state_path, &bytes, &operation)
                    .map_err(|e| io_error(state_path, e))?;
            } else {
                let old_device = state.device_id.clone();
                let mut unpublished: Vec<CatalogEvent> =
                    local_unpublished.into_iter().cloned().collect();
                // A retired device's later events were never accepted: keep them for the
                // person to look at instead of publishing them under a new identity.
                unpublished.extend(
                    read.ignored_events
                        .iter()
                        .filter(|event| event.device_id == old_device)
                        .cloned(),
                );
                write_restore_report(state_path, &unpublished)?;
                let identity_reconciliation =
                    anchored_identity_reconciliation(vault_root, &unpublished, &read.events)?;
                state = DeviceState {
                    device_id: uuid::Uuid::new_v4().to_string(),
                    last_sequence: 0,
                    local_counter: 0,
                };
                let bytes = serde_json::to_vec(&state)
                    .map_err(|error| Error::Catalog(error.to_string()))?;
                write_device_state(state_path, &bytes, &operation)
                    .map_err(|error| io_error(state_path, error))?;
                let catalog =
                    Self::from_read(vault_root, state_path, state, read, operation.clone());
                let mut registration = serde_json::json!({"restored_from": old_device});
                if let Some(reconciliation) = identity_reconciliation {
                    registration["identity_reconciliation"] = reconciliation;
                }
                catalog.append("device.register", &catalog.device_id(), registration)?;
                catalog.append_retirement_locked(
                    &old_device,
                    serde_json::json!({
                        "reason":"device state restored from backup",
                        "last_sequence": local_sequence
                    }),
                )?;
                let events = catalog.events.lock().unwrap().clone();
                *catalog.identities.lock().unwrap() = identity_map_from_events(&events);
                *catalog.ambiguous_identities.lock().unwrap() = ambiguous_identity_keys(&events);
                return Ok(catalog);
            }
        }
        let catalog = Self::from_read(vault_root, state_path, state, read, operation.clone());
        catalog.persist_state(&operation)?;
        Ok(catalog)
    }

    pub(super) fn persist_state(&self, operation: &CatalogOperationLock) -> Result<()> {
        if self.read_only {
            return Ok(());
        }
        let state = self.state.lock().unwrap().clone();
        let bytes = serde_json::to_vec(&state).map_err(|e| Error::Catalog(e.to_string()))?;
        write_device_state(&self.state_path, &bytes, operation)
            .map_err(|e| io_error(&self.state_path, e))
    }

    pub fn device_id(&self) -> String {
        self.state.lock().unwrap().device_id.clone()
    }
}
