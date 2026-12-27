//! Reading the catalog: event files, identity replay and retirements.

use super::*;

/// Checkpoints that miss a retirement are left out (D138), unless that hides what a clean
/// one of them holds and the event files cannot give back (D152).
pub(super) fn read_catalog(root: &Path) -> Result<CatalogRead> {
    let (read, hidden) = read_catalog_from(root, false)?;
    if hidden {
        return Ok(read_catalog_from(root, true)?.0);
    }
    Ok(read)
}

pub(super) fn read_catalog_from(root: &Path, use_fallbacks: bool) -> Result<(CatalogRead, bool)> {
    let Some(dir) = checked_vault_dir(root, Path::new(CATALOG_DIR))? else {
        let read = CatalogRead {
            forked: BTreeSet::new(),
            events: Vec::new(),
            tail_events: Vec::new(),
            ignored_events: Vec::new(),
            sync_state: CatalogSyncState {
                incomplete_devices: Vec::new(),
                ambiguous_fingerprints: Vec::new(),
                diagnostics: Some(Vec::new()),
            },
            retirements: BTreeMap::new(),
            rejected_checkpoint_coverage: BTreeMap::new(),
            vector_clock: BTreeMap::new(),
            lamport: 0,
            checkpoints: BTreeMap::new(),
            checkpoint_clocks: BTreeSet::new(),
            tail_stats: HashMap::new(),
        };
        return Ok((read, false));
    };
    let mut sequence_files_by_device = BTreeMap::<String, BTreeMap<u64, Vec<PathBuf>>>::new();
    let mut candidates = BTreeMap::<String, Vec<(String, CatalogCheckpoint)>>::new();
    let mut checkpoint_clocks = BTreeSet::new();
    let mut incomplete = BTreeSet::new();
    let mut diagnostics = Vec::new();
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) => return Err(io_error(&dir, e)),
    };
    for device_entry in entries {
        let device_entry = device_entry.map_err(|e| io_error(&dir, e))?;
        let device_path = device_entry.path();
        if !device_entry
            .file_type()
            .map_err(|e| io_error(&device_path, e))?
            .is_dir()
        {
            continue;
        }
        let device_id = device_entry.file_name().to_string_lossy().into_owned();
        for file in fs::read_dir(&device_path).map_err(|e| io_error(&device_path, e))? {
            let file = file.map_err(|e| io_error(&device_path, e))?;
            let path = file.path();
            if !file.file_type().map_err(|e| io_error(&path, e))?.is_file() {
                continue;
            }
            let name = file.file_name().to_string_lossy().into_owned();
            if let Some(hash) = name
                .strip_prefix("checkpoint-")
                .and_then(|name| name.strip_suffix(".json"))
            {
                let bytes = fs::read(&path).map_err(|e| io_error(&path, e))?;
                let checkpoint: CatalogCheckpoint = match serde_json::from_slice(&bytes) {
                    Ok(checkpoint) => checkpoint,
                    Err(_) => {
                        incomplete.insert(device_id.clone());
                        continue;
                    }
                };
                if checkpoint.format_version != FORMAT_VERSION
                    || checkpoint_hash(&checkpoint.vector_clock)? != hash
                {
                    incomplete.insert(device_id.clone());
                    continue;
                }
                checkpoint_clocks.insert(checkpoint.vector_clock.clone());
                candidates
                    .entry(hash.to_string())
                    .or_default()
                    .push((device_id.clone(), checkpoint));
            } else if let Some(sequence) =
                event_file_sequence(&name).or_else(|| segment_first_sequence(&name))
            {
                sequence_files_by_device
                    .entry(device_id.clone())
                    .or_default()
                    .entry(sequence)
                    .or_default()
                    .push(path);
            }
        }
    }

    // D138: every retirement record in the vault counts before any checkpoint is used.
    let file_records = retirement_events_from_files(&sequence_files_by_device);
    let mut records = file_records.clone();
    records.extend(
        candidates
            .values()
            .flatten()
            .flat_map(|(_, checkpoint)| &checkpoint.state)
            .filter(|event| event.kind == "device.retire")
            .cloned(),
    );
    let retirements = applied_retirements(&records);
    let mut checkpoints = BTreeMap::<String, CatalogCheckpoint>::new();
    // How far rejected checkpoints reach. Their state is never loaded.
    let mut rejected_checkpoint_coverage = BTreeMap::<String, u64>::new();
    let mut fallbacks = Vec::new();
    for (hash, variants) in candidates {
        for (owner, checkpoint) in variants {
            let unlisted = |(device, cutoff): &(&String, &u64)| {
                checkpoint.retirements.get(*device) != Some(*cutoff)
            };
            if let Some((device, cutoff)) = retirements.iter().find(unlisted) {
                // D152: one that covers no such device beyond its cutoff holds nothing
                // the retirement excludes.
                let clean = retirements.iter().filter(unlisted).all(|(device, cutoff)| {
                    checkpoint
                        .vector_clock
                        .get(device)
                        .is_none_or(|seen| seen <= cutoff)
                });
                if clean {
                    fallbacks.push((hash.clone(), checkpoint.clone()));
                    if use_fallbacks {
                        continue;
                    }
                }
                diagnostics.push(format!(
                    "Rejected checkpoint {hash} from {owner}: does not list retirement of {device} through sequence {cutoff}."
                ));
                for (device, sequence) in checkpoint.vector_clock {
                    let covered = rejected_checkpoint_coverage.entry(device).or_default();
                    *covered = (*covered).max(sequence);
                }
            } else if let Some(existing) = checkpoints.get(&hash) {
                let old = serde_json::to_vec(existing)
                    .map_err(|error| Error::Catalog(error.to_string()))?;
                let new = serde_json::to_vec(&checkpoint)
                    .map_err(|error| Error::Catalog(error.to_string()))?;
                if old != new {
                    return Err(Error::Catalog(format!(
                        "conflicting catalog checkpoints for clock {hash}"
                    )));
                }
            } else {
                checkpoints.insert(hash.clone(), checkpoint);
            }
        }
    }

    if use_fallbacks {
        // A variant that lists every retirement wins over one with the same clock that does not.
        for (hash, checkpoint) in &fallbacks {
            checkpoints
                .entry(hash.clone())
                .or_insert_with(|| checkpoint.clone());
        }
    }

    let maximal = maximal_checkpoint_hashes(&checkpoints)
        .iter()
        .filter_map(|hash| checkpoints.get(hash))
        .collect::<Vec<_>>();
    // Incomparable snapshots can disagree about a block's location. D139 keeps their
    // covered event files until a dominating checkpoint exists, so replay from their latest
    // shared checkpoint, or from the event log when the branches have no shared checkpoint.
    let checkpoint_merge = maximal.len() > 1;
    let replay_base = if checkpoint_merge {
        let common = checkpoints
            .values()
            .filter(|candidate| {
                maximal
                    .iter()
                    .all(|latest| clock_dominates(&latest.vector_clock, &candidate.vector_clock))
            })
            .collect::<Vec<_>>();
        common
            .iter()
            .find(|candidate| {
                !common.iter().any(|other| {
                    candidate.vector_clock != other.vector_clock
                        && clock_dominates(&other.vector_clock, &candidate.vector_clock)
                })
            })
            .copied()
    } else {
        None
    };
    let mut checkpoint_vector_clock = BTreeMap::<String, u64>::new();
    let mut base_state = Vec::new();
    let mut checkpoint_lamport = 0u64;
    for checkpoint in &maximal {
        checkpoint_lamport = checkpoint_lamport.max(checkpoint.lamport);
        for (device, sequence) in &checkpoint.vector_clock {
            checkpoint_vector_clock
                .entry(device.clone())
                .and_modify(|current| *current = (*current).max(*sequence))
                .or_insert(*sequence);
        }
        base_state.extend(checkpoint.state.iter().cloned());
    }
    let lamport = checkpoint_lamport;
    let mut vector_clock = checkpoint_vector_clock.clone();
    let mut events = compact_checkpoint_state(&base_state)?;
    let mut tail_events = Vec::new();
    let mut tail_stats = HashMap::<String, (u64, u64)>::new();
    let identity_history_files = checkpoint_merge.then(|| sequence_files_by_device.clone());
    // A repeated event applies once; a second event at one sequence applies too.
    let covered = maximal
        .iter()
        .flat_map(|checkpoint| checkpoint.covered.iter().cloned())
        .collect::<BTreeSet<_>>();
    let mut applied = BTreeSet::new();
    let mut repeated = BTreeSet::new();
    let mut forked = BTreeMap::<String, u64>::new();
    for (device_id, sequence_files) in sequence_files_by_device {
        let base = vector_clock.get(&device_id).copied().unwrap_or_default();
        let mut expected = base.saturating_add(1);
        let mut stopped = false;
        // A gap that a rejected checkpoint accounts for is not an unfinished sync.
        let rejected = rejected_checkpoint_coverage.get(&device_id);
        let explained = |first: u64| rejected.is_some_and(|covered| first - 1 <= *covered);
        for (first_sequence, paths) in sequence_files {
            if stopped {
                break;
            }
            let mut paths = paths;
            paths.sort();
            for path in paths {
                if stopped {
                    break;
                }
                let is_segment = path.extension().is_some_and(|ext| ext == "ndjson");
                if !is_segment {
                    // A second event at a sequence already loaded or checkpointed.
                    let listed = event_id_in_name(&path);
                    let second = first_sequence < expected
                        && listed
                            .as_ref()
                            .is_some_and(|id| !covered.is_empty() && !covered.contains(id));
                    let fork = second
                        || (first_sequence < expected && first_sequence > base && listed.is_some());
                    if first_sequence <= base && !second {
                        continue;
                    }
                    if first_sequence != expected && !fork {
                        if first_sequence < expected || !explained(first_sequence) {
                            incomplete.insert(device_id.clone());
                        }
                        stopped = true;
                        break;
                    }
                    let bytes = fs::read(&path).map_err(|e| io_error(&path, e))?;
                    let event: CatalogEvent = match serde_json::from_slice(&bytes) {
                        Ok(event) => event,
                        Err(_) => {
                            incomplete.insert(device_id.clone());
                            stopped = true;
                            break;
                        }
                    };
                    if event.format_version != FORMAT_VERSION
                        || event.device_id != device_id
                        || event.sequence != first_sequence
                    {
                        incomplete.insert(device_id.clone());
                        stopped = true;
                        break;
                    }
                    if !applied.insert(event.key()) {
                        repeated.insert(event.key());
                        continue;
                    }
                    if fork {
                        forked.insert(device_id.clone(), first_sequence);
                        events.push(event.clone());
                        tail_events.push(event);
                        continue;
                    }
                    record_catalog_tail_event(
                        event,
                        bytes.len() as u64,
                        &device_id,
                        &mut expected,
                        &mut vector_clock,
                        &mut events,
                        &mut tail_events,
                        &mut tail_stats,
                    );
                    continue;
                }

                if first_sequence > expected {
                    if !explained(first_sequence) {
                        incomplete.insert(device_id.clone());
                    }
                    stopped = true;
                    break;
                }
                let bytes = fs::read(&path).map_err(|e| io_error(&path, e))?;
                let mut line_sequence = first_sequence;
                let mut saw_line = false;
                for raw_line in bytes.split_inclusive(|byte| *byte == b'\n') {
                    saw_line = true;
                    if !raw_line.ends_with(b"\n") {
                        // A sync client may have copied only part of the active segment.
                        incomplete.insert(device_id.clone());
                        stopped = true;
                        break;
                    }
                    let line = raw_line[..raw_line.len() - 1]
                        .strip_suffix(b"\r")
                        .unwrap_or(&raw_line[..raw_line.len() - 1]);
                    if line_sequence > base {
                        if line_sequence != expected {
                            incomplete.insert(device_id.clone());
                            stopped = true;
                            break;
                        }
                        let Some(event) = parse_hashed_catalog_event(line) else {
                            incomplete.insert(device_id.clone());
                            stopped = true;
                            break;
                        };
                        if event.format_version != FORMAT_VERSION
                            || event.device_id != device_id
                            || event.sequence != line_sequence
                        {
                            incomplete.insert(device_id.clone());
                            stopped = true;
                            break;
                        }
                        record_catalog_tail_event(
                            event,
                            raw_line.len() as u64,
                            &device_id,
                            &mut expected,
                            &mut vector_clock,
                            &mut events,
                            &mut tail_events,
                            &mut tail_stats,
                        );
                    }
                    line_sequence = line_sequence.saturating_add(1);
                }
                if !saw_line && first_sequence > base {
                    incomplete.insert(device_id.clone());
                    stopped = true;
                }
            }
        }
    }
    diagnostics.extend(
        repeated
            .iter()
            .map(|id| format!("Event {id} is stored twice; it was applied once.")),
    );
    diagnostics.extend(forked.iter().map(|(device, sequence)| {
        format!(
            "Two different events from device {device} have sequence {sequence}; both were applied. Its device state was probably copied."
        )
    }));
    if checkpoint_merge {
        let mut identity_history = Vec::new();
        if let Some(base) = replay_base {
            identity_history.extend(
                base.state
                    .iter()
                    .filter(|event| is_identity_replay_event(event))
                    .cloned(),
            );
        }
        for checkpoint in &maximal {
            identity_history.extend(
                checkpoint
                    .state
                    .iter()
                    .filter(|event| {
                        event.kind != "checkpoint.identities" && is_identity_replay_event(event)
                    })
                    .cloned(),
            );
        }
        let replay_base_clock = replay_base
            .map(|checkpoint| checkpoint.vector_clock.clone())
            .unwrap_or_default();
        let mut replay_through_clock = checkpoint_vector_clock.clone();
        for (device, cutoff) in &retirements {
            if let Some(covered) = replay_through_clock.get_mut(device) {
                *covered = (*covered).min(*cutoff);
            }
        }
        let (replayed, replay_incomplete, replay_diagnostics) = replay_identity_events_from_files(
            identity_history_files
                .as_ref()
                .expect("merge history files"),
            &replay_base_clock,
            &replay_through_clock,
        )?;
        identity_history.extend(replayed);
        identity_history.extend(
            tail_events
                .iter()
                .filter(|event| is_identity_replay_event(event))
                .cloned(),
        );
        incomplete.extend(replay_incomplete);
        diagnostics.extend(replay_diagnostics);
        let mut seen = BTreeSet::new();
        identity_history.retain(|event| seen.insert(event.key()));
        events.retain(|event| {
            !matches!(
                event.kind.as_str(),
                "checkpoint.identities"
                    | "identity.mint"
                    | "identity.transition"
                    | "identity.orphan"
            )
        });
        events.extend(identity_history);
    }
    for (device, covered) in &rejected_checkpoint_coverage {
        let loaded = vector_clock.get(device).copied().unwrap_or_default();
        if loaded < *covered && !incomplete.contains(device) {
            diagnostics.push(format!(
                "Catalog has missing event files for {device} from sequence {} through {covered}: only a rejected checkpoint holds them, so that state was not loaded.",
                loaded + 1
            ));
        }
    }
    // A record beyond a sequence gap still retires its device.
    for record in file_records {
        if !events
            .iter()
            .any(|event| event.device_id == record.device_id && event.sequence == record.sequence)
        {
            events.push(record);
        }
    }
    events.sort_by(|a, b| {
        a.lamport
            .cmp(&b.lamport)
            .then_with(|| a.device_id.cmp(&b.device_id))
            .then_with(|| a.sequence.cmp(&b.sequence))
    });
    let mut ignored_events = Vec::new();
    if !retirements.is_empty() {
        let after_retirement = |event: &CatalogEvent| {
            retirements
                .get(&event.device_id)
                .is_some_and(|cutoff| event.sequence > *cutoff)
        };
        ignored_events = events
            .iter()
            .filter(|event| after_retirement(event))
            .cloned()
            .collect();
        events.retain(|event| !after_retirement(event));
        tail_events.retain(|event| !after_retirement(event));
    }
    let piped = drop_piped_ids(&mut events);
    drop_piped_ids(&mut tail_events);
    if piped > 0 {
        diagnostics.push(format!(
            "{piped} synced records name an ID holding `|` and were not applied."
        ));
    }
    let (_, identity_diagnostics) = identity_transitions_in_causal_order(&events);
    diagnostics.extend(identity_diagnostics);
    // The clock and Lamport time count only applied events, so that no checkpoint made
    // here covers, and lets pruning delete, what a retired device never published.
    for (device, cutoff) in &retirements {
        if let Some(sequence) = vector_clock.get_mut(device) {
            *sequence = (*sequence).min(*cutoff);
        }
    }
    let lamport = events
        .iter()
        .map(|event| event.lamport)
        .fold(lamport, u64::max);
    let ambiguous_fingerprints = ambiguous_identity_keys(&events).into_iter().collect();
    let hidden = fallbacks.iter().any(|(_, checkpoint)| {
        checkpoint
            .vector_clock
            .iter()
            .any(|(device, seen)| vector_clock.get(device).is_none_or(|loaded| loaded < seen))
    });
    let read = CatalogRead {
        forked: forked.into_keys().collect(),
        events,
        tail_events,
        ignored_events,
        sync_state: CatalogSyncState {
            incomplete_devices: incomplete.into_iter().collect(),
            ambiguous_fingerprints,
            diagnostics: Some(diagnostics),
        },
        retirements,
        rejected_checkpoint_coverage,
        vector_clock,
        lamport,
        checkpoints,
        checkpoint_clocks,
        tail_stats,
    };
    Ok((read, hidden))
}

pub(super) fn parse_hashed_catalog_event(line: &[u8]) -> Option<CatalogEvent> {
    let mut value: Value = serde_json::from_slice(line).ok()?;
    let object = value.as_object_mut()?;
    let expected_hash = object.remove("line_hash")?.as_str()?.to_string();
    let canonical = serde_json::to_vec(&value).ok()?;
    if blake3::hash(&canonical).to_hex().as_str() != expected_hash {
        return None;
    }
    serde_json::from_value(value).ok()
}

pub(super) fn is_identity_replay_event(event: &CatalogEvent) -> bool {
    matches!(
        event.kind.as_str(),
        "identity.mint"
            | "identity.transition"
            | "identity.orphan"
            | "checkpoint.identities"
            | "alias.add"
    ) || (event.kind == "device.register" && event.payload.get("identity_reconciliation").is_some())
}

pub(super) fn replay_identity_events_from_files(
    files: &BTreeMap<String, BTreeMap<u64, Vec<PathBuf>>>,
    after: &BTreeMap<String, u64>,
    through: &BTreeMap<String, u64>,
) -> Result<(Vec<CatalogEvent>, BTreeSet<String>, Vec<String>)> {
    let mut events = Vec::new();
    let mut incomplete = BTreeSet::new();
    let mut diagnostics = Vec::new();
    for (device, covered) in through {
        let after = after.get(device).copied().unwrap_or_default();
        if *covered <= after {
            continue;
        }
        let Some(sequence_files) = files.get(device) else {
            incomplete.insert(device.clone());
            diagnostics.push(format!(
                "Cannot replay incomparable checkpoint history for {device} through sequence {covered}: loaded only through {after}."
            ));
            continue;
        };
        let mut expected = after.saturating_add(1);
        let mut stopped = false;
        for (first_sequence, paths) in sequence_files {
            if stopped || first_sequence > covered {
                break;
            }
            let mut paths = paths.clone();
            paths.sort();
            for path in paths {
                if stopped {
                    break;
                }
                let is_segment = path
                    .extension()
                    .is_some_and(|extension| extension == "ndjson");
                if !is_segment {
                    if first_sequence <= &after {
                        continue;
                    }
                    let fork = first_sequence.checked_add(1) == Some(expected)
                        && event_id_in_name(&path).is_some();
                    if first_sequence != &expected && !fork {
                        stopped = true;
                        break;
                    }
                    let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
                    let event: CatalogEvent = match serde_json::from_slice(&bytes) {
                        Ok(event) => event,
                        Err(_) => {
                            stopped = true;
                            break;
                        }
                    };
                    if event.format_version != FORMAT_VERSION
                        || event.device_id != *device
                        || event.sequence != *first_sequence
                    {
                        stopped = true;
                        break;
                    }
                    if is_identity_replay_event(&event) {
                        events.push(event);
                    }
                    if !fork {
                        expected = expected.saturating_add(1);
                    }
                    continue;
                }

                let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
                let mut line_sequence = *first_sequence;
                for raw_line in bytes.split_inclusive(|byte| *byte == b'\n') {
                    if line_sequence <= after {
                        line_sequence = line_sequence.saturating_add(1);
                        continue;
                    }
                    if line_sequence > *covered {
                        break;
                    }
                    if !raw_line.ends_with(b"\n") || line_sequence != expected {
                        stopped = true;
                        break;
                    }
                    let line = raw_line[..raw_line.len() - 1]
                        .strip_suffix(b"\r")
                        .unwrap_or(&raw_line[..raw_line.len() - 1]);
                    let Some(event) = parse_hashed_catalog_event(line) else {
                        stopped = true;
                        break;
                    };
                    if event.format_version != FORMAT_VERSION
                        || event.device_id != *device
                        || event.sequence != line_sequence
                    {
                        stopped = true;
                        break;
                    }
                    if is_identity_replay_event(&event) {
                        events.push(event);
                    }
                    expected = expected.saturating_add(1);
                    line_sequence = line_sequence.saturating_add(1);
                }
            }
        }
        if stopped || expected <= *covered {
            incomplete.insert(device.clone());
            diagnostics.push(format!(
                "Cannot replay incomparable checkpoint history for {device} through sequence {covered}: loaded only through {}.",
                expected.saturating_sub(1)
            ));
        }
    }
    Ok((events, incomplete, diagnostics))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn record_catalog_tail_event(
    event: CatalogEvent,
    encoded_size: u64,
    device_id: &str,
    expected: &mut u64,
    vector_clock: &mut BTreeMap<String, u64>,
    events: &mut Vec<CatalogEvent>,
    tail_events: &mut Vec<CatalogEvent>,
    tail_stats: &mut HashMap<String, (u64, u64)>,
) {
    let stats = tail_stats.entry(device_id.to_string()).or_default();
    stats.0 += 1;
    stats.1 += encoded_size;
    tail_events.push(event.clone());
    events.push(event.clone());
    vector_clock.insert(device_id.to_string(), event.sequence);
    *expected = expected.saturating_add(1);
}

/// The last sequence of a retired device that the retiring device had seen. Anything the
/// retired device wrote beyond it was never published to the others.
pub(super) fn retirement_cutoffs(events: &[CatalogEvent]) -> BTreeMap<String, u64> {
    let mut cutoffs = BTreeMap::<String, u64>::new();
    for event in events.iter().filter(|event| event.kind == "device.retire") {
        if let Some(last) = event.payload.get("last_sequence").and_then(Value::as_u64) {
            cutoffs
                .entry(event.entity.clone())
                .and_modify(|cutoff| *cutoff = (*cutoff).min(last))
                .or_insert(last);
        }
    }
    cutoffs
}

/// The cutoffs that hold. A record written by a device after it was retired was never
/// published and does not count, unless the two devices retired each other: D119 does not
/// order those, so both keep counting.
pub(super) fn applied_retirements(records: &[CatalogEvent]) -> BTreeMap<String, u64> {
    let all = retirement_cutoffs(records);
    let counted = records
        .iter()
        .filter(|record| {
            all.get(&record.device_id)
                .is_none_or(|cutoff| record.sequence <= *cutoff)
                || records.iter().any(|other| {
                    other.device_id == record.entity && other.entity == record.device_id
                })
        })
        .cloned()
        .collect::<Vec<_>>();
    retirement_cutoffs(&counted)
}

pub(super) fn retirement_events_from_files(
    files: &BTreeMap<String, BTreeMap<u64, Vec<PathBuf>>>,
) -> Vec<CatalogEvent> {
    let mut retirements = Vec::new();
    // A gap stops causal replay, but it must not hide a later retirement record.
    for (device_id, sequence_files) in files {
        for (&first_sequence, paths) in sequence_files {
            let mut paths = paths.clone();
            paths.sort();
            for path in paths {
                let is_segment = path.extension().is_some_and(|ext| ext == "ndjson");
                if !is_segment {
                    let Ok(bytes) = fs::read(&path) else {
                        continue;
                    };
                    let Ok(event) = serde_json::from_slice::<CatalogEvent>(&bytes) else {
                        continue;
                    };
                    if event.format_version != FORMAT_VERSION
                        || event.device_id != *device_id
                        || event.sequence != first_sequence
                    {
                        continue;
                    }
                    if event.kind == "device.retire" {
                        retirements.push(event);
                    }
                    continue;
                }

                let Ok(bytes) = fs::read(&path) else {
                    continue;
                };
                let mut sequence = first_sequence;
                for raw_line in bytes.split_inclusive(|byte| *byte == b'\n') {
                    if !raw_line.ends_with(b"\n") {
                        break;
                    }
                    let line_sequence = sequence;
                    sequence = sequence.saturating_add(1);
                    let line = raw_line[..raw_line.len() - 1]
                        .strip_suffix(b"\r")
                        .unwrap_or(&raw_line[..raw_line.len() - 1]);
                    let Some(event) = parse_hashed_catalog_event(line) else {
                        continue;
                    };
                    if event.format_version != FORMAT_VERSION
                        || event.device_id != *device_id
                        || event.sequence != line_sequence
                    {
                        continue;
                    }
                    if event.kind == "device.retire" {
                        retirements.push(event);
                    }
                }
            }
        }
    }
    retirements
}

/// Whether a payload names a note or block by an ID holding `|`. A property's value may.
fn payload_holds_piped_id(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(key, value)| match key.as_str() {
            "block_id" | "note_id" | "canonical_id" => {
                value.as_str().is_some_and(|id| id.contains('|'))
            }
            "value" => false,
            _ => payload_holds_piped_id(value),
        }),
        Value::Array(items) => items.iter().any(payload_holds_piped_id),
        _ => false,
    }
}

/// Whether an event names a note or block by an ID holding `|` (REQ-IDN-06). The entity
/// of some events is a path, which may hold one.
pub(super) fn holds_piped_id(event: &CatalogEvent) -> bool {
    let entity_is_id = matches!(
        event.kind.as_str(),
        "property.set"
            | "property.resolve"
            | "property.retire"
            | "alias.add"
            | "identity.orphan"
            | "identity.link"
            | "identity.unlink"
            | "note.identity.orphan"
            | "note.look"
            | "note.folder"
            | "revision.record"
    );
    (entity_is_id && event.entity.contains('|')) || payload_holds_piped_id(&event.payload)
}

/// Leaves out what names an ID holding `|`, and returns how many records that was.
fn drop_piped_ids(events: &mut Vec<CatalogEvent>) -> usize {
    let mut dropped = 0;
    events.retain_mut(|event| {
        // A checkpoint gathers many identities in one record: drop only the bad ones.
        if event.kind == "checkpoint.identities"
            && let Some(items) = event
                .payload
                .get_mut("identities")
                .and_then(Value::as_array_mut)
        {
            let before = items.len();
            items.retain(|item| !payload_holds_piped_id(item));
            dropped += before - items.len();
            return true;
        }
        let keep = !holds_piped_id(event);
        dropped += usize::from(!keep);
        keep
    });
    dropped
}
