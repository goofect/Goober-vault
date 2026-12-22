//! Catalog: refreshing from disk and appending events.

use super::*;

impl Catalog {
    /// Reloads synced event files. Each device contributes only its contiguous prefix.
    pub fn refresh(&self) -> Result<CatalogSyncState> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()
    }

    pub(super) fn refresh_locked(&self) -> Result<CatalogSyncState> {
        self.flush_identity_mints_locked()?;
        if self.read_only {
            // Re-reading would drop this session's in-memory events.
            return Ok(self.sync_state.lock().unwrap().clone());
        }
        match fs::read(&self.state_path) {
            Ok(bytes) => {
                let state: DeviceState = serde_json::from_slice(&bytes).map_err(|e| {
                    Error::Catalog(format!(
                        "invalid local device state {}: {e}",
                        self.state_path.display()
                    ))
                })?;
                *self.state.lock().unwrap() = state;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error(&self.state_path, error)),
        }
        // Listed before reading, so a file that arrives meanwhile is seen next time.
        let listing = list_catalog(&self.vault_root);
        if listing.is_some() && *self.listed.lock().unwrap() == listing {
            let unbound = read_unbound(&self.state_path);
            let moved = unbound != *self.unbound.lock().unwrap();
            if self.rebind.swap(false, std::sync::atomic::Ordering::SeqCst) || moved {
                let events = self.events.lock().unwrap().clone();
                *self.unbound.lock().unwrap() = unbound;
                self.publish_identities(&events);
                self.sync_state.lock().unwrap().ambiguous_fingerprints =
                    ambiguous_identity_keys(&events).into_iter().collect();
            }
            return Ok(self.sync_state.lock().unwrap().clone());
        }
        #[cfg(test)]
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let read = read_catalog(&self.vault_root)?;
        let local = self.device_id();
        if !read.retirements.contains_key(&local)
            && (read.forked.contains(&local) || read.has_rejected_gap(&local))
        {
            *self.state.lock().unwrap() = new_device_state(&self.state_path, &self.operation)?;
        }
        let maximal = maximal_checkpoint_hashes(&read.checkpoints);
        let sync_complete = read.sync_state.incomplete_devices.is_empty();
        let sync_state = read.sync_state.clone();
        *self.lamport.lock().unwrap() = read.lamport;
        if !self.read_only {
            *self.unbound.lock().unwrap() = read_unbound(&self.state_path);
        }
        self.publish_identities(&read.events);
        *self.events.lock().unwrap() = read.events;
        self.events_changed();
        *self.sync_state.lock().unwrap() = read.sync_state;
        *self.vector_clock.lock().unwrap() = read.vector_clock;
        *self.checkpoints.lock().unwrap() = read.checkpoints;
        *self.retirements.lock().unwrap() = read.retirements;
        *self.checkpoint_clocks.lock().unwrap() = read.checkpoint_clocks;
        *self.tail_stats.lock().unwrap() = read.tail_stats;
        // A file still on its way can finish arriving without changing its size or time.
        *self.listed.lock().unwrap() = listing.filter(|_| sync_complete);

        let device_id = self.device_id();
        // A retired device's acknowledgement would be one more event it never publishes.
        let retired = self.retirements().contains_key(&device_id);
        for hash in maximal.into_iter().filter(|_| !retired && sync_complete) {
            let acked = has_checkpoint_ack(&self.events.lock().unwrap(), &device_id, &hash);
            if !acked {
                self.append("device.ack", &hash, serde_json::json!({"checkpoint":hash}))?;
            }
        }
        self.prune_acked_events()?;
        Ok(sync_state)
    }

    pub(super) fn append(&self, kind: &str, entity: &str, payload: Value) -> Result<CatalogEvent> {
        if kind != "device.register" {
            let device_id = self.device_id();
            let registered = self
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|event| event.device_id == device_id && event.kind == "device.register");
            if !registered {
                self.append_raw("device.register", &device_id, serde_json::json!({}))?;
            }
        }
        let event = self.append_raw(kind, entity, payload)?;
        // A retirement gets its own checkpoint, which must not reload the vault first.
        if !matches!(kind, "device.register" | "device.ack" | "device.retire") {
            self.maybe_checkpoint_locked()?;
        }
        Ok(event)
    }

    pub(super) fn append_raw(
        &self,
        kind: &str,
        entity: &str,
        payload: Value,
    ) -> Result<CatalogEvent> {
        let mut payload = payload;
        #[cfg(test)]
        if self
            .fail_next_append
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(Error::Catalog("injected catalog append failure".into()));
        }
        let mut state = self.state.lock().unwrap();
        let previous_sequence = state.last_sequence;
        if !self.read_only {
            match fs::read(&self.state_path) {
                Ok(bytes) => {
                    let persisted: DeviceState =
                        serde_json::from_slice(&bytes).map_err(|error| {
                            Error::Catalog(format!(
                                "invalid local device state {}: {error}",
                                self.state_path.display()
                            ))
                        })?;
                    if persisted.device_id == state.device_id {
                        state.last_sequence = state.last_sequence.max(persisted.last_sequence);
                    } else {
                        // Another process moved this install to a new device ID.
                        *state = persisted;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(io_error(&self.state_path, error)),
            }
        }
        if state.last_sequence > previous_sequence {
            let latest = read_catalog(&self.vault_root)?;
            let mut lamport = self.lamport.lock().unwrap();
            *lamport = (*lamport).max(latest.lamport);
        }
        if self
            .sync_state
            .lock()
            .unwrap()
            .incomplete_devices
            .contains(&state.device_id)
        {
            return Err(Error::Catalog(
                "local device catalog has a sequence gap; event creation is paused".into(),
            ));
        }
        let sequence = state
            .last_sequence
            .checked_add(1)
            .ok_or_else(|| Error::Catalog("device sequence exhausted".into()))?;
        let lamport = self
            .lamport
            .lock()
            .unwrap()
            .checked_add(1)
            .ok_or_else(|| Error::Catalog("catalog Lamport clock exhausted".into()))?;
        if matches!(kind, "identity.transition" | "identity.orphan") {
            let mut vector_clock = self.vector_clock.lock().unwrap().clone();
            vector_clock.insert(state.device_id.clone(), sequence);
            payload["vector_clock"] =
                serde_json::to_value(vector_clock).map_err(|e| Error::Catalog(e.to_string()))?;
        }
        let event = CatalogEvent {
            event_id: Some(uuid::Uuid::new_v4().to_string()),
            format_version: FORMAT_VERSION,
            device_id: state.device_id.clone(),
            sequence,
            lamport,
            kind: kind.to_string(),
            entity: entity.to_string(),
            payload,
        };
        if holds_piped_id(&event) {
            return Err(Error::Catalog("an ID must not hold `|`".into()));
        }
        let layout = *self.event_layout.lock().unwrap();
        let bytes = match layout {
            EventLayout::PerEvent => {
                serde_json::to_vec(&event).map_err(|e| Error::Catalog(e.to_string()))?
            }
            EventLayout::Segments => hashed_line(&event)?,
        };
        // The reader counts a segment line with its newline, so this matches a re-read.
        let event_size = bytes.len() as u64;
        if !self.read_only {
            let dir = ensure_vault_dir(
                &self.vault_root,
                &Path::new(CATALOG_DIR).join(&state.device_id),
            )?;
            match layout {
                EventLayout::PerEvent => {
                    let event_id = event.key();
                    let path = dir.join(format!("{sequence:020}-{event_id}.json"));
                    write_new_atomic(&path, &bytes).map_err(|e| io_error(&path, e))?;
                    self.wrote(&path);
                }
                EventLayout::Segments => {
                    let mut active = self.active_segment.lock().unwrap();
                    append_line(&dir, &mut active, sequence, &bytes)
                        .map_err(|e| io_error(&dir, e))?;
                    if let Some(segment) = active.as_ref() {
                        self.wrote(segment.path());
                    }
                }
            }
        }
        state.last_sequence = sequence;
        if !self.read_only {
            let state_bytes =
                serde_json::to_vec(&*state).map_err(|e| Error::Catalog(e.to_string()))?;
            write_device_state(&self.state_path, &state_bytes, &self.operation)
                .map_err(|e| io_error(&self.state_path, e))?;
        }
        drop(state);
        self.events.lock().unwrap().push(event.clone());
        self.events_changed();
        if is_identity_replay_event(&event)
            || matches!(event.kind.as_str(), LINK_EVENT | UNLINK_EVENT)
        {
            self.rebind.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        // Device records change what a read would keep, so the next refresh reads.
        if event.kind.starts_with("device.") {
            *self.listed.lock().unwrap() = None;
        }
        *self.lamport.lock().unwrap() = event.lamport;
        self.vector_clock
            .lock()
            .unwrap()
            .insert(event.device_id.clone(), event.sequence);
        let mut tail_stats = self.tail_stats.lock().unwrap();
        let stats = tail_stats.entry(event.device_id.clone()).or_default();
        stats.0 += 1;
        stats.1 += event_size;
        Ok(event)
    }
}
