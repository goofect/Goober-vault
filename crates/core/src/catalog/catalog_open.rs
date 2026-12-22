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
        let unbound = read_unbound(state_path);
        let candidates = bound_identity_candidates(&read.events, &unbound);
        let identities = single_bindings(&candidates);
        let ambiguous_identities = contested_keys(&candidates);
        let lamport = read.lamport;
        Self {
            vault_root: vault_root.to_path_buf(),
            state_path: state_path.to_path_buf(),
            state: Mutex::new(state),
            events: Mutex::new(read.events),
            identities: Mutex::new(identities),
            ambiguous_identities: Mutex::new(ambiguous_identities),
            unbound: Mutex::new(unbound),
            state_notice: None,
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
            listed: Mutex::new(None),
            replayed: Mutex::default(),
            rebind: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            reads: std::sync::atomic::AtomicUsize::new(0),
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
        let mut torn = false;
        let mut catalog = Self::open_state(vault_root, state_path, &mut torn)?;
        catalog.state_notice = torn.then(|| {
            "This device's state file was unreadable. It was kept beside a new one, and the device took a new ID."
                .to_string()
        });
        Ok(catalog)
    }

    fn open_state(vault_root: &Path, state_path: &Path, torn: &mut bool) -> Result<Self> {
        checked_vault_dir(vault_root, Path::new(CATALOG_DIR))?;
        let operation = operation_lock(state_path);
        let _writer = operation.lock()?;
        let mut stored: Option<DeviceState> = match fs::read(state_path) {
            Ok(bytes) => serde_json::from_slice(&bytes).ok(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(io_error(state_path, e)),
        };
        // A torn or copied state must not be written under again (REQ-IDN-23).
        *torn = stored.is_none() && state_path.exists();
        if *torn {
            set_aside_device_state(state_path).map_err(|e| io_error(state_path, e))?;
        }
        if stored.is_none() || state_was_copied(state_path) {
            stored = Some(new_device_state(state_path, &operation)?);
        }
        write_copy_marker(state_path).map_err(|e| io_error(state_path, e))?;
        // An append this device never finished must not pause it (D40).
        if let Some(stored) = &stored {
            repair_local_segment(vault_root, &stored.device_id)?;
        }
        let read = read_catalog(vault_root)?;

        let mut state = stored.unwrap_or_else(|| DeviceState {
            device_id: uuid::Uuid::new_v4().to_string(),
            last_sequence: 0,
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
            let new_device = registration.device_id.clone();
            state = DeviceState {
                last_sequence: read
                    .vector_clock
                    .get(&new_device)
                    .copied()
                    .unwrap_or_default(),
                device_id: new_device,
            };
            write_device_state(
                state_path,
                &serde_json::to_vec(&state).map_err(|error| Error::Catalog(error.to_string()))?,
                &operation,
            )
            .map_err(|error| io_error(state_path, error))?;
            return Ok(Self::from_read(
                vault_root,
                state_path,
                state,
                read,
                operation.clone(),
            ));
        }
        // Two writers under this ID, or a gap only a rejected checkpoint fills.
        if (read.forked.contains(&state.device_id) || read.has_rejected_gap(&state.device_id))
            && !retired
            && restored_registration.is_none()
        {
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
                // The old device stays until the person retires it (REQ-RET-10).
                let events = catalog.events.lock().unwrap().clone();
                catalog.publish_identities(&events);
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
