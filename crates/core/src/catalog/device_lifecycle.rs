//! Catalog: devices, retirement, checkpoints, pruning and migration records.

use super::*;

impl Catalog {
    pub fn devices(&self) -> Vec<CatalogDeviceState> {
        let events = self.events.lock().unwrap().clone();
        let vector_clock = self.vector_clock.lock().unwrap().clone();
        let mut registered = BTreeSet::new();
        let mut retired = BTreeSet::new();
        let mut acknowledgements = BTreeMap::<String, BTreeSet<String>>::new();
        for event in &events {
            match event.kind.as_str() {
                "device.register" => {
                    registered.insert(event.entity.clone());
                }
                "device.retire" => {
                    retired.insert(event.entity.clone());
                }
                "device.ack" => {
                    acknowledgements
                        .entry(event.device_id.clone())
                        .or_default()
                        .insert(event.entity.clone());
                }
                _ => {}
            }
        }
        let local = self.device_id();
        registered
            .into_iter()
            .map(|device_id| CatalogDeviceState {
                last_sequence: vector_clock.get(&device_id).copied().unwrap_or_default(),
                retired: retired.contains(&device_id),
                is_local: device_id == local,
                acknowledged_checkpoints: acknowledgements
                    .remove(&device_id)
                    .unwrap_or_default()
                    .into_iter()
                    .collect(),
                device_id,
            })
            .collect()
    }

    /// The cutoffs from the last read, and from retirements appended since.
    pub(super) fn retirements(&self) -> BTreeMap<String, u64> {
        let mut cutoffs = self.retirements.lock().unwrap().clone();
        for (device, last) in retirement_cutoffs(&self.events.lock().unwrap()) {
            let cutoff = cutoffs.entry(device).or_insert(last);
            *cutoff = (*cutoff).min(last);
        }
        cutoffs
    }

    /// Appends a retirement and checkpoints at once, so that pruning can continue: it needs a
    /// checkpoint that lists every retirement (D138). The checkpoint is made from the state
    /// loaded before the retirement, which a checkpoint covering too much would not survive.
    pub(super) fn append_retirement_locked(&self, device_id: &str, payload: Value) -> Result<()> {
        self.append("device.retire", device_id, payload)?;
        if !self.read_only {
            self.checkpoint_loaded_locked()?;
        }
        Ok(())
    }

    /// A device retirement is an explicit action; callers should invoke it only after
    /// showing the confirmation step to the user.
    pub fn retire_device(&self, device_id: &str, confirmed: bool) -> Result<()> {
        if !confirmed {
            return Err(Error::Catalog("device retirement was not confirmed".into()));
        }
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let local = self.device_id();
        if local == device_id {
            return Err(Error::Catalog("a device cannot retire itself".into()));
        }
        let active = self
            .devices()
            .into_iter()
            .any(|device| device.device_id == device_id && !device.retired);
        if !active {
            return Err(Error::Catalog(format!("device {device_id} is not active")));
        }
        let last_sequence = self
            .vector_clock
            .lock()
            .unwrap()
            .get(device_id)
            .copied()
            .unwrap_or_default();
        self.append_retirement_locked(
            device_id,
            serde_json::json!({"reason":"retired by user","last_sequence":last_sequence}),
        )?;
        self.refresh_locked()?;
        self.prune_acked_events()
    }

    /// Creates a checkpoint immediately. Normal writes checkpoint after 1,000 local
    /// events or 16 MiB since the last checkpoint, whichever comes first.
    pub fn checkpoint_now(&self) -> Result<String> {
        let _operation = self.operation.lock()?;
        self.create_checkpoint_locked()
    }

    pub fn acknowledge_checkpoint(&self, checkpoint_hash: &str) -> Result<()> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        if !self
            .checkpoints
            .lock()
            .unwrap()
            .contains_key(checkpoint_hash)
        {
            return Err(Error::Catalog(format!(
                "unknown catalog checkpoint {checkpoint_hash}"
            )));
        }
        let device_id = self.device_id();
        if !has_checkpoint_ack(&self.events.lock().unwrap(), &device_id, checkpoint_hash) {
            self.append(
                "device.ack",
                checkpoint_hash,
                serde_json::json!({"checkpoint":checkpoint_hash}),
            )?;
        }
        self.prune_acked_events()
    }

    pub(super) fn maybe_checkpoint_locked(&self) -> Result<()> {
        if self.read_only {
            return Ok(());
        }
        let device_id = self.device_id();
        let stats = self
            .tail_stats
            .lock()
            .unwrap()
            .get(&device_id)
            .copied()
            .unwrap_or_default();
        if checkpoint_due(stats, self.checkpoint_limits) {
            self.create_checkpoint_locked()?;
        }
        Ok(())
    }

    pub(super) fn create_checkpoint_locked(&self) -> Result<String> {
        self.refresh_locked()?;
        self.checkpoint_loaded_locked()
    }

    /// Checkpoints what is in memory, without reading the vault again.
    pub(super) fn checkpoint_loaded_locked(&self) -> Result<String> {
        let device_id = self.device_id();
        let registered = self
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|event| event.kind == "device.register" && event.entity == device_id);
        if !registered {
            self.append_raw("device.register", &device_id, serde_json::json!({}))?;
        }
        let vector_clock = self.vector_clock.lock().unwrap().clone();
        let hash = checkpoint_hash(&vector_clock)?;
        let events = self.events.lock().unwrap().clone();
        let retirements = self.retirements();
        let applied_events = events
            .into_iter()
            .filter(|event| {
                !retirements
                    .get(&event.device_id)
                    .is_some_and(|cutoff| event.sequence > *cutoff)
            })
            .collect::<Vec<_>>();
        // What this checkpoint holds: what earlier ones held, and every event loaded.
        let mut covered = self
            .checkpoints
            .lock()
            .unwrap()
            .values()
            .flat_map(|checkpoint| checkpoint.covered.iter().cloned())
            .collect::<BTreeSet<_>>();
        covered.extend(
            applied_events
                .iter()
                .filter_map(|event| event.event_id.clone()),
        );
        let state = compact_checkpoint_state(&applied_events)?;
        let checkpoint = CatalogCheckpoint {
            covered,
            format_version: FORMAT_VERSION,
            vector_clock: vector_clock.clone(),
            lamport: *self.lamport.lock().unwrap(),
            retirements,
            state,
        };
        let directory =
            ensure_vault_dir(&self.vault_root, &Path::new(CATALOG_DIR).join(&device_id))?;
        let path = directory.join(format!("checkpoint-{hash}.json"));
        let bytes = serde_json::to_vec(&checkpoint).map_err(|e| Error::Catalog(e.to_string()))?;
        match write_new_atomic(&path, &bytes) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let existing = fs::read(&path).map_err(|e| io_error(&path, e))?;
                if existing != bytes {
                    return Err(Error::Catalog(format!(
                        "checkpoint hash collision at {}",
                        path.display()
                    )));
                }
            }
            Err(error) => return Err(io_error(&path, error)),
        }
        self.checkpoints
            .lock()
            .unwrap()
            .insert(hash.clone(), checkpoint);
        self.checkpoint_clocks
            .lock()
            .unwrap()
            .insert(vector_clock.clone());
        {
            let mut stats = self.tail_stats.lock().unwrap();
            for device in vector_clock.keys() {
                stats.insert(device.clone(), (0, 0));
            }
        }
        if !has_checkpoint_ack(&self.events.lock().unwrap(), &device_id, &hash) {
            self.append_raw("device.ack", &hash, serde_json::json!({"checkpoint":hash}))?;
        }
        self.prune_acked_events()?;
        Ok(hash)
    }

    pub(super) fn prune_acked_events(&self) -> Result<()> {
        let events = self.events.lock().unwrap().clone();
        let mut registered = BTreeSet::new();
        let mut retired = BTreeSet::new();
        for event in &events {
            match event.kind.as_str() {
                "device.register" => {
                    registered.insert(event.entity.clone());
                }
                "device.retire" => {
                    retired.insert(event.entity.clone());
                }
                _ => {}
            }
        }
        registered.retain(|device| !retired.contains(device));
        if registered.is_empty() {
            return Ok(());
        }
        // Another device may have checkpointed before it saw a retirement.
        let cutoffs = self.retirements();
        let checkpoints = self.checkpoints.lock().unwrap().clone();
        let checkpoint_clocks = self.checkpoint_clocks.lock().unwrap().clone();
        for (hash, checkpoint) in &checkpoints {
            if checkpoint_clocks
                .iter()
                .any(|clock| !clock_dominates(&checkpoint.vector_clock, clock))
            {
                continue;
            }
            if checkpoint.retirements != cutoffs {
                continue;
            }
            let acknowledged_by_all = registered
                .iter()
                .all(|device| has_checkpoint_ack(&events, device, hash));
            if !acknowledged_by_all {
                continue;
            }
            for (device_id, covered) in &checkpoint.vector_clock {
                let Some(device_dir) =
                    checked_vault_dir(&self.vault_root, &Path::new(CATALOG_DIR).join(device_id))?
                else {
                    continue;
                };
                let entries = fs::read_dir(&device_dir).map_err(|e| io_error(&device_dir, e))?;
                // (first sequence, is a segment, path) for every event file.
                let mut files = Vec::new();
                for entry in entries {
                    let entry = entry.map_err(|e| io_error(&device_dir, e))?;
                    if !entry
                        .file_type()
                        .map_err(|e| io_error(&entry.path(), e))?
                        .is_file()
                    {
                        continue;
                    }
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if let Some(sequence) = event_file_sequence(&name) {
                        files.push((sequence, false, entry.path()));
                    } else if let Some(first) = segment_first_sequence(&name) {
                        files.push((first, true, entry.path()));
                    }
                }
                let limit = (*covered).min(*cutoffs.get(device_id).unwrap_or(&u64::MAX));
                let latest = files.iter().map(|(first, ..)| *first).max();
                let retired_device = cutoffs.contains_key(device_id);
                let mut removed = false;
                for (first, segment, path) in files {
                    let last = if segment {
                        // A device may still append to its latest segment, so only a closed
                        // one goes, unless the device is retired (D40).
                        if Some(first) == latest && !retired_device {
                            continue;
                        }
                        match segment_last_sequence(&path).map_err(|e| io_error(&path, e))? {
                            Some(last) => last,
                            None => continue,
                        }
                    } else {
                        first
                    };
                    // A file at a covered sequence may still be a second event the
                    // checkpoint never read.
                    let covered = segment
                        || checkpoint.covered.is_empty()
                        || event_id_in_name(&path)
                            .is_none_or(|id| checkpoint.covered.contains(&id));
                    if last <= limit && covered {
                        crate::write_token::issue_absent(&path);
                        fs::remove_file(&path).map_err(|e| io_error(&path, e))?;
                        removed = true;
                    }
                }
                #[cfg(unix)]
                if removed {
                    fs::File::open(&device_dir)
                        .and_then(|dir| dir.sync_all())
                        .map_err(|e| io_error(&device_dir, e))?;
                }
                #[cfg(not(unix))]
                let _ = removed;
            }
        }
        Ok(())
    }

    pub fn events(&self) -> Vec<CatalogEvent> {
        self.events.lock().unwrap().clone()
    }

    /// Returns the durable result recorded for a migration ID, if one has run.
    pub fn migration_application(&self, migration_id: &str) -> Option<(String, Value)> {
        self.events()
            .into_iter()
            .find(|event| event.kind == "migration.apply" && event.entity == migration_id)
            .map(|event| {
                (
                    event
                        .payload
                        .get("spec_hash")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    event.payload.get("outcome").cloned().unwrap_or(Value::Null),
                )
            })
    }

    /// Records a migration result once. The spec hash check and append share the device
    /// counter lock, so two CLI processes cannot publish different results for one ID.
    pub fn record_migration_application(
        &self,
        migration_id: &str,
        spec_hash: &str,
        outcome: Value,
    ) -> Result<bool> {
        if self.read_only {
            return Err(Error::ReadOnly);
        }
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        if let Some(event) = self
            .events
            .lock()
            .unwrap()
            .iter()
            .find(|event| event.kind == "migration.apply" && event.entity == migration_id)
        {
            if event.payload.get("spec_hash").and_then(Value::as_str) == Some(spec_hash) {
                return Ok(false);
            }
            return Err(Error::Catalog(format!(
                "migration '{migration_id}' was already recorded with a different spec"
            )));
        }
        self.append(
            "migration.apply",
            migration_id,
            serde_json::json!({
                "migration_id": migration_id,
                "spec_hash": spec_hash,
                "outcome": outcome,
            }),
        )?;
        Ok(true)
    }
}
