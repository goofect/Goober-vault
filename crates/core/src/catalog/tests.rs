use super::*;

fn open(dir: &tempfile::TempDir) -> Catalog {
    Catalog::open(dir.path(), &dir.path().join("local/device.json")).unwrap()
}

fn fingerprint(body: &str) -> BlockFingerprint {
    BlockFingerprint::new("A.md", &["Heading".into()], "paragraph", body, 0)
}

/// The file of a device's event: the one it wrote, or the name a test will write.
fn event_path(vault: &Path, device: &str, sequence: u64) -> PathBuf {
    let folder = vault.join(CATALOG_DIR).join(device);
    let written = fs::read_dir(&folder).ok().and_then(|entries| {
        entries.flatten().map(|entry| entry.path()).find(|path| {
            path.file_name().is_some_and(|name| {
                name.to_string_lossy()
                    .starts_with(&format!("{sequence:020}-"))
            })
        })
    });
    written.unwrap_or_else(|| folder.join(format!("{sequence:020}.json")))
}

fn test_event(device_id: &str, sequence: u64) -> CatalogEvent {
    CatalogEvent {
        event_id: None,
        format_version: FORMAT_VERSION,
        device_id: device_id.to_string(),
        sequence,
        lamport: sequence,
        kind: "property.set".into(),
        entity: format!("entity-{sequence}"),
        payload: serde_json::json!({
            "properties":[{
                "key":format!("key-{sequence}"),
                "value":sequence,
                "parents":[]
            }]
        }),
    }
}

fn identity_snapshot(entries: &[(&BlockFingerprint, &str)]) -> CatalogEvent {
    CatalogEvent {
        event_id: None,
        format_version: FORMAT_VERSION,
        device_id: "checkpoint".into(),
        sequence: 0,
        lamport: 0,
        kind: "checkpoint.identities".into(),
        entity: "blocks".into(),
        payload: serde_json::json!({
            "identities":entries.iter().map(|(fingerprint, block_id)| {
                serde_json::json!({
                    "fingerprint":serde_json::from_str::<Value>(&fingerprint.key().unwrap()).unwrap(),
                    "block_id":block_id,
                })
            }).collect::<Vec<_>>()
        }),
    }
}

fn identity_transition_event(
    device_id: &str,
    sequence: u64,
    lamport: u64,
    vector_clock: Option<BTreeMap<String, u64>>,
    block_id: &str,
    from: &BlockFingerprint,
    to: &BlockFingerprint,
) -> CatalogEvent {
    let mut payload = serde_json::json!({
        "transitions":[{
            "block_id":block_id,
            "from":serde_json::from_str::<Value>(&from.key().unwrap()).unwrap(),
            "to":serde_json::from_str::<Value>(&to.key().unwrap()).unwrap(),
        }]
    });
    if let Some(vector_clock) = vector_clock {
        payload["vector_clock"] = serde_json::to_value(vector_clock).unwrap();
    }
    CatalogEvent {
        event_id: None,
        format_version: FORMAT_VERSION,
        device_id: device_id.into(),
        sequence,
        lamport,
        kind: "identity.transition".into(),
        entity: "blocks".into(),
        payload,
    }
}

fn identity_mint_event(
    device_id: &str,
    sequence: u64,
    lamport: u64,
    block_id: &str,
    fingerprint: &BlockFingerprint,
) -> CatalogEvent {
    CatalogEvent {
        event_id: None,
        format_version: FORMAT_VERSION,
        device_id: device_id.into(),
        sequence,
        lamport,
        kind: "identity.mint".into(),
        entity: block_id.into(),
        payload: serde_json::json!({
            "fingerprint":serde_json::from_str::<Value>(&fingerprint.key().unwrap()).unwrap()
        }),
    }
}

fn write_test_checkpoint(
    root: &Path,
    owner: &str,
    vector_clock: BTreeMap<String, u64>,
    state: Vec<CatalogEvent>,
) {
    let checkpoint = CatalogCheckpoint {
        covered: Default::default(),
        format_version: FORMAT_VERSION,
        vector_clock,
        lamport: 0,
        retirements: BTreeMap::new(),
        state,
    };
    let hash = checkpoint_hash(&checkpoint.vector_clock).unwrap();
    let path = root
        .join(CATALOG_DIR)
        .join(owner)
        .join(format!("checkpoint-{hash}.json"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_vec(&checkpoint).unwrap()).unwrap();
}

fn write_test_event(root: &Path, event: &CatalogEvent) {
    let path = event_path(root, &event.device_id, event.sequence);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_vec(event).unwrap()).unwrap();
}

fn hashed_event_line(event: &CatalogEvent) -> Vec<u8> {
    let mut value = serde_json::to_value(event).unwrap();
    let hash = blake3::hash(&serde_json::to_vec(&value).unwrap())
        .to_hex()
        .to_string();
    value
        .as_object_mut()
        .unwrap()
        .insert("line_hash".into(), Value::String(hash));
    let mut bytes = serde_json::to_vec(&value).unwrap();
    bytes.push(b'\n');
    bytes
}

fn write_segment(root: &Path, device_id: &str, first: u64, events: &[CatalogEvent]) {
    let dir = root.join(CATALOG_DIR).join(device_id);
    fs::create_dir_all(&dir).unwrap();
    let mut bytes = Vec::new();
    for event in events {
        bytes.extend(hashed_event_line(event));
    }
    fs::write(dir.join(format!("{first:020}.ndjson")), bytes).unwrap();
}

fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let source = entry.path();
        let destination = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&source, &destination);
        } else {
            fs::copy(source, destination).unwrap();
        }
    }
}

#[test]
fn catalog_reader_accepts_per_event_fallback_and_hashed_ndjson_segments_together() {
    let vault = tempfile::tempdir().unwrap();
    let device = "device-segments";
    let dir = vault.path().join(CATALOG_DIR).join(device);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        event_path(vault.path(), device, 1),
        serde_json::to_vec(&test_event(device, 1)).unwrap(),
    )
    .unwrap();
    write_segment(
        vault.path(),
        device,
        2,
        &[test_event(device, 2), test_event(device, 3)],
    );

    let read = read_catalog(vault.path()).unwrap();
    assert_eq!(
        read.events
            .iter()
            .map(|event| event.sequence)
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(read.vector_clock.get(device), Some(&3));
    assert!(read.sync_state.incomplete_devices.is_empty());
}

#[test]
fn catalog_reader_stops_at_a_bad_or_unterminated_segment_line() {
    for terminate_bad_line in [true, false] {
        let vault = tempfile::tempdir().unwrap();
        let device = "device-partial";
        let dir = vault.path().join(CATALOG_DIR).join(device);
        fs::create_dir_all(&dir).unwrap();
        let mut bytes = hashed_event_line(&test_event(device, 1));
        let mut bad = hashed_event_line(&test_event(device, 2));
        if terminate_bad_line {
            let value_end = bad.iter().position(|byte| *byte == b'\n').unwrap();
            let prefix = b"\"line_hash\":\"";
            let hash_start = bad
                .windows(prefix.len())
                .position(|window| window == prefix)
                .unwrap()
                + prefix.len();
            bad[hash_start] = if bad[hash_start] == b'0' { b'1' } else { b'0' };
            bad.truncate(value_end + 1);
            bytes.extend(bad);
        } else {
            bad.pop();
            bytes.extend(bad);
        }
        bytes.extend(hashed_event_line(&test_event(device, 3)));
        fs::write(dir.join("00000000000000000001.ndjson"), bytes).unwrap();

        let read = read_catalog(vault.path()).unwrap();
        assert_eq!(
            read.events
                .iter()
                .map(|event| event.sequence)
                .collect::<Vec<_>>(),
            [1]
        );
        assert_eq!(read.vector_clock.get(device), Some(&1));
        assert_eq!(read.sync_state.incomplete_devices, [device]);
    }
}

#[test]
fn current_writer_keeps_closed_segments_unchanged_and_uses_event_files() {
    let vault = tempfile::tempdir().unwrap();
    let device = "segment-owner";
    let segment = [test_event(device, 1), test_event(device, 2)];
    write_segment(vault.path(), device, 1, &segment);
    let segment_path = vault
        .path()
        .join(CATALOG_DIR)
        .join(device)
        .join("00000000000000000001.ndjson");
    let before = fs::read(&segment_path).unwrap();

    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(vault.path(), &local.path().join("device.json")).unwrap();
    catalog
        .mint_identity(&fingerprint("new local block"))
        .unwrap();

    assert_eq!(fs::read(segment_path).unwrap(), before);
    let local_files = fs::read_dir(vault.path().join(CATALOG_DIR).join(catalog.device_id()))
        .unwrap()
        .map(|item| item.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert!(local_files.iter().any(|name| name.ends_with(".json")));
    assert!(!local_files.iter().any(|name| name.ends_with(".ndjson")));
}

/// Optional provider harness. Point NOTES_CATALOG_SPIKE_ROOT at a disposable folder
/// inside one real provider root; this writes uniquely named fixtures and leaves them
/// there so a second device can observe the sync behavior.
#[test]
fn catalog_sync_provider_spike_harness() {
    let Some(provider_root) = std::env::var_os("NOTES_CATALOG_SPIKE_ROOT") else {
        eprintln!("provider spike skipped: NOTES_CATALOG_SPIKE_ROOT is not set");
        return;
    };
    let provider_root = PathBuf::from(provider_root);
    fs::create_dir_all(&provider_root).unwrap();
    let run_id = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    );
    let vault = provider_root.join(format!("catalog-spike-{run_id}"));
    let device = "spike-device";
    let device_dir = vault.join(CATALOG_DIR).join(device);
    fs::create_dir_all(&device_dir).unwrap();
    let append_started = std::time::Instant::now();
    for sequence in 1..=1_000 {
        let first = ((sequence - 1) / 500) * 500 + 1;
        let path = device_dir.join(format!("{first:020}.ndjson"));
        use std::io::Write as _;
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap()
            .write_all(&hashed_event_line(&test_event(device, sequence)))
            .unwrap();
    }
    let append_ms = append_started.elapsed().as_secs_f64() * 1_000.0;
    let first_segment_bytes = fs::metadata(device_dir.join("00000000000000000001.ndjson"))
        .unwrap()
        .len();
    let second_segment_bytes = fs::metadata(device_dir.join("00000000000000000501.ndjson"))
        .unwrap()
        .len();

    const SEGMENT_BYTE_LIMIT: usize = 1_048_576;
    let size_device = "spike-size-device";
    let size_dir = vault.join(CATALOG_DIR).join(size_device);
    fs::create_dir_all(&size_dir).unwrap();
    let mut segment_first = 1u64;
    let mut segment_events = 0usize;
    let mut segment_bytes = 0usize;
    let mut segment = Vec::new();
    let mut size_segment_count = 0usize;
    let mut largest_size_segment = 0usize;
    for sequence in 1..=100 {
        let mut event = test_event(size_device, sequence);
        event.payload = serde_json::json!({"padding": "x".repeat(12_000)});
        let line = hashed_event_line(&event);
        if segment_events > 0 && segment_bytes + line.len() > SEGMENT_BYTE_LIMIT {
            fs::write(
                size_dir.join(format!("{segment_first:020}.ndjson")),
                &segment,
            )
            .unwrap();
            size_segment_count += 1;
            largest_size_segment = largest_size_segment.max(segment_bytes);
            segment.clear();
            segment_first = sequence;
            segment_events = 0;
        }
        segment.extend(line);
        segment_events += 1;
        segment_bytes = segment.len();
    }
    if !segment.is_empty() {
        fs::write(
            size_dir.join(format!("{segment_first:020}.ndjson")),
            &segment,
        )
        .unwrap();
        size_segment_count += 1;
        largest_size_segment = largest_size_segment.max(segment_bytes);
    }
    assert!(
        size_segment_count >= 2,
        "the byte limit must cause rollover"
    );
    assert!(largest_size_segment <= SEGMENT_BYTE_LIMIT);
    let mut interrupted = hashed_event_line(&test_event(device, 1_001));
    let mut partial = hashed_event_line(&test_event(device, 1_002));
    partial.pop();
    interrupted.extend(partial);
    fs::write(device_dir.join("00000000000000001001.ndjson"), interrupted).unwrap();
    write_segment(&vault, device, 1_003, &[test_event(device, 1_003)]);

    let scan_started = std::time::Instant::now();
    let read = read_catalog(&vault).unwrap();
    let scan_ms = scan_started.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(read.vector_clock.get(device), Some(&1_001));
    assert_eq!(read.vector_clock.get(size_device), Some(&100));
    assert!(read.sync_state.incomplete_devices.contains(&device.into()));
    let provider = std::env::var("NOTES_CATALOG_SPIKE_PROVIDER")
        .unwrap_or_else(|_| "unspecified local provider root".into());
    eprintln!(
        "catalog spike provider={provider} path={} appended=1000 rollover_events=500+500 size_rollover_segments={size_segment_count} largest_size_segment_bytes={largest_size_segment} first_segment_bytes={first_segment_bytes} second_segment_bytes={second_segment_bytes} append_ms={append_ms:.3} read_ms={scan_ms:.3} interrupted_sync=stopped_at_1001",
        vault.display()
    );
    if let Some(probe) = std::env::var_os("NOTES_CATALOG_SPIKE_DATALESS_FILE") {
        match fs::metadata(&probe) {
            Ok(metadata) => {
                let availability = crate::vault::content_availability(&metadata);
                eprintln!(
                    "dataless probe={} metadata_present=true bytes={} platform_flag={availability:?}",
                    PathBuf::from(&probe).display(),
                    metadata.len(),
                );
                if availability == crate::vault::ContentAvailability::Unavailable {
                    let hydration_started = std::time::Instant::now();
                    match crate::note::read_hydrated_file(Path::new(&probe)) {
                        Ok(file) => eprintln!(
                            "dataless hydration=success bytes={} elapsed_ms={:.3}",
                            file.bytes.len(),
                            hydration_started.elapsed().as_secs_f64() * 1_000.0
                        ),
                        Err(error) => eprintln!(
                            "dataless hydration=error result={error:?} elapsed_ms={:.3}",
                            hydration_started.elapsed().as_secs_f64() * 1_000.0
                        ),
                    }
                } else {
                    eprintln!(
                        "dataless hydration not attempted because the platform did not mark the probe unavailable"
                    );
                }
            }
            Err(error) => eprintln!("dataless probe metadata failed: {error}"),
        }
    } else {
        eprintln!(
            "dataless probe not exercised: set NOTES_CATALOG_SPIKE_DATALESS_FILE to an intentionally evicted test file"
        );
    }
}

#[test]
fn block_ids_survive_reopen_and_aliases_resolve_transitively() {
    let dir = tempfile::tempdir().unwrap();
    let id = open(&dir).mint_identity(&fingerprint("hello")).unwrap();
    drop(open(&dir));
    let catalog = open(&dir);
    assert_eq!(catalog.mint_identity(&fingerprint("hello")).unwrap(), id);
    catalog.add_alias("old", "middle").unwrap();
    catalog.add_alias("middle", &id).unwrap();
    assert_eq!(catalog.resolve_identity("old").unwrap(), id);
}

#[test]
fn confirmed_relink_aliases_a_second_id_and_keeps_the_orphan_id() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    let from = fingerprint("old wording");
    let mut to = fingerprint("new wording");
    to.path = "B.md".into();
    let orphan = catalog.mint_identity(&from).unwrap();
    let copied = catalog.mint_identity(&to).unwrap();

    assert_eq!(catalog.confirm_identity_relink(&from, &to).unwrap(), orphan);
    assert_eq!(catalog.identity_for(&from).unwrap(), None);
    assert_eq!(catalog.identity_for(&to).unwrap(), Some(orphan.clone()));
    assert_eq!(catalog.resolve_identity(&copied).unwrap(), orphan);
}

#[test]
fn sequence_gaps_hold_later_events_and_pause_local_writes_until_repaired() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    catalog
        .set_app_property("note-a", "field_number", Value::from(4), &[])
        .unwrap();
    let device = catalog.device_id();
    let first_path = event_path(dir.path(), &device, 1);
    let first = fs::read(&first_path).unwrap();
    fs::remove_file(&first_path).unwrap();

    let state = catalog.refresh().unwrap();
    assert_eq!(state.incomplete_devices, std::slice::from_ref(&device));
    assert_eq!(catalog.app_property("note-a", "field_number").value, None);
    assert!(
        catalog
            .set_app_property("note-a", "field_number", Value::from(5), &[])
            .is_err()
    );

    fs::write(&first_path, first).unwrap();
    assert!(catalog.refresh().unwrap().incomplete_devices.is_empty());
    assert_eq!(
        catalog.app_property("note-a", "field_number").value,
        Some(Value::from(4))
    );
}

#[test]
fn retiring_an_app_property_keeps_a_revisioned_tombstone() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    let first = catalog
        .set_app_property("note-a", "field_number", Value::from(4), &[])
        .unwrap();
    let retired = catalog
        .retire_app_property("note-a", "field_number", &first.heads)
        .unwrap();
    assert_eq!(retired.value, None);
    assert!(!retired.conflicted);
    assert_eq!(retired.heads.len(), 1);
    assert_ne!(retired.heads, first.heads);

    let next = catalog
        .set_app_property("note-a", "field_number", Value::from(5), &retired.heads)
        .unwrap();
    assert_eq!(next.value, Some(Value::from(5)));
    assert!(!next.conflicted);
    drop(catalog);

    let reopened = open(&dir);
    assert_eq!(
        reopened.app_property("note-a", "field_number").value,
        Some(Value::from(5))
    );
}

#[test]
fn app_property_set_accepts_value_unset_and_remove_with_head_checks() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    let value = catalog
        .set_app_property("note-a", "field_status", Value::from("open"), &[])
        .unwrap();
    let value_event = catalog.events().pop().unwrap();
    let value_property = &value_event.payload["properties"][0];
    assert_eq!(value_property["value"], "open");
    assert_eq!(value_property["heads"], serde_json::json!([]));
    assert!(value_property.get("parents").is_none());

    let unset = catalog
        .set_app_property(
            "note-a",
            "field_status",
            serde_json::json!({"unset":true}),
            &value.heads,
        )
        .unwrap();
    assert_eq!(unset.value, Some(serde_json::json!({"unset":true})));
    assert!(unset.present);
    let unset_event = catalog.events().pop().unwrap();
    assert_eq!(unset_event.kind, "property.set");
    let unset_property = &unset_event.payload["properties"][0];
    assert_eq!(unset_property["unset"], true);
    assert_eq!(unset_property["heads"], serde_json::json!(value.heads));
    assert!(unset_property.get("parents").is_none());
    assert!(unset_property.get("value_type").is_none());
    assert!(unset_property.get("value").is_none());

    assert!(
        catalog
            .set_app_property(
                "note-a",
                "field_status",
                serde_json::json!({"unset":true}),
                &value.heads,
            )
            .is_err()
    );
    assert!(
        catalog
            .set_app_property(
                "note-a",
                "field_status",
                serde_json::json!({"remove":true}),
                &value.heads,
            )
            .is_err()
    );

    let removed = catalog
        .set_app_property(
            "note-a",
            "field_status",
            serde_json::json!({"remove":true}),
            &unset.heads,
        )
        .unwrap();
    assert_eq!(removed.value, None);
    assert!(!removed.present);
    assert!(!removed.heads.is_empty());
    let remove_event = catalog.events().pop().unwrap();
    assert_eq!(remove_event.kind, "property.set");
    let remove_property = &remove_event.payload["properties"][0];
    assert_eq!(remove_property["remove"], true);
    assert_eq!(remove_property["heads"], serde_json::json!(unset.heads));
    assert!(remove_property.get("parents").is_none());
    assert!(remove_property.get("value_type").is_none());
    assert!(remove_property.get("value").is_none());

    assert!(value_property.get("value_type").is_some());
}

#[test]
fn block_app_property_mints_identity_and_stays_with_it_after_reinsert() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(vault.path(), &local.path().join("device.json")).unwrap();
    let old_source = "# Group A\n\nAlpha.\n";
    fs::write(vault.path().join("item.md"), old_source).unwrap();
    let old_analysis = crate::markdown::analyze(old_source);
    let old_fingerprint =
        crate::metadata::block_fingerprints("item.md", old_source, &old_analysis)[1].clone();
    let provisional = catalog
        .identities_or_provisional(std::slice::from_ref(&old_fingerprint), old_source)
        .unwrap()[0]
        .clone();
    let unresolved = format!("{PROVISIONAL_PREFIX}unresolved");
    assert!(
        catalog
            .set_app_property(&unresolved, "status", Value::from("ready"), &[])
            .is_err()
    );
    assert!(
        catalog
            .set_app_property(
                &provisional,
                "status",
                Value::from("stale"),
                &["device-a:1".into()],
            )
            .is_err()
    );
    assert!(catalog.set_app_properties(&provisional, &[]).is_err());
    assert_eq!(catalog.identity_for(&old_fingerprint).unwrap(), None);
    assert!(
        !catalog
            .events()
            .iter()
            .any(|event| event.kind == "identity.mint")
    );

    catalog
        .set_app_property(&provisional, "status", Value::from("ready"), &[])
        .unwrap();

    let block_id = catalog.identity_for(&old_fingerprint).unwrap().unwrap();
    assert!(!block_id.starts_with(PROVISIONAL_PREFIX));
    let events = catalog.events();
    let mint = events
        .iter()
        .find(|event| event.kind == "identity.mint")
        .unwrap();
    let write = events
        .iter()
        .find(|event| event.kind == "property.set")
        .unwrap();
    assert!(mint.sequence < write.sequence);
    assert_eq!(write.entity, block_id);
    assert_eq!(
        catalog.app_property(&provisional, "status").value,
        Some(Value::from("ready"))
    );
    assert_eq!(
        catalog.app_property(&block_id, "status").value,
        Some(Value::from("ready"))
    );

    fs::write(vault.path().join("item.md"), "# Group A\n\n").unwrap();
    fs::write(vault.path().join("item.md"), "# Group B\n\nAlpha.\n").unwrap();
    let later_source = fs::read_to_string(vault.path().join("item.md")).unwrap();
    let later_analysis = crate::markdown::analyze(&later_source);
    let later_fingerprint =
        crate::metadata::block_fingerprints("item.md", &later_source, &later_analysis)[1].clone();
    let later_id = catalog
        .identities_or_provisional(std::slice::from_ref(&later_fingerprint), &later_source)
        .unwrap()[0]
        .clone();
    assert_ne!(later_id, block_id);
    assert_eq!(catalog.app_property(&later_id, "status").value, None);
}

#[test]
fn provisional_block_app_property_can_be_written_after_catalog_and_index_reopen() {
    let vault_dir = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let index_path = local.path().join("index.sqlite");
    let state_path = Catalog::device_state_path_for(&index_path);
    let source = "# Group A\n\nAlpha.\n";
    fs::write(vault_dir.path().join("item.md"), source).unwrap();
    let legacy_source = "Beta.\n";
    fs::write(vault_dir.path().join("entry.md"), legacy_source).unwrap();
    let vault = crate::vault::Vault::open(vault_dir.path()).unwrap();

    let (mut index, _) = crate::index::Index::open(&index_path).unwrap();
    let catalog = Catalog::open(vault_dir.path(), &state_path).unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();
    drop(catalog);
    drop(index);

    let (mut index, _) = crate::index::Index::open(&index_path).unwrap();
    let catalog = Catalog::open(vault_dir.path(), &state_path).unwrap();
    index.sync_with_catalog(&vault, &catalog).unwrap();
    let blocks = index.reader().unwrap().blocks("item.md").unwrap();
    let paragraph = blocks
        .blocks
        .iter()
        .find(|block| block.kind == "paragraph")
        .unwrap();
    assert!(paragraph.block.block_id.starts_with(PROVISIONAL_PREFIX));

    catalog
        .set_app_property(
            &paragraph.block.block_id,
            "status",
            Value::from("ready"),
            &[],
        )
        .unwrap();

    let analysis = crate::markdown::analyze(source);
    let fingerprint = crate::metadata::block_fingerprints("item.md", source, &analysis)[1].clone();
    let identity = catalog.identity_for(&fingerprint).unwrap().unwrap();
    assert!(!identity.starts_with(PROVISIONAL_PREFIX));
    assert_eq!(
        catalog.app_property(&identity, "status").value,
        Some(Value::from("ready"))
    );

    // A handle from an older index names text alone, so it no longer names anything.
    let legacy_analysis = crate::markdown::analyze(legacy_source);
    let legacy_fingerprint =
        crate::metadata::block_fingerprints("entry.md", legacy_source, &legacy_analysis)[0].clone();
    let legacy = format!("{PROVISIONAL_PREFIX}{}", "0".repeat(64));
    assert!(
        catalog
            .set_app_property(&legacy, "status", Value::from("open"), &[])
            .is_err()
    );
    assert_eq!(catalog.identity_for(&legacy_fingerprint).unwrap(), None);
}

#[test]
fn deleted_block_reinserted_at_same_fingerprint_needs_new_identity() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let state_path = local.path().join("device.json");
    let mut catalog = Catalog::open(vault.path(), &state_path).unwrap();
    let source = "# Group A\n\nAlpha.\n";
    fs::write(vault.path().join("item.md"), source).unwrap();
    let analysis = crate::markdown::analyze(source);
    let fingerprint = crate::metadata::block_fingerprints("item.md", source, &analysis)[1].clone();
    let provisional = catalog
        .identities_or_provisional(std::slice::from_ref(&fingerprint), source)
        .unwrap()[0]
        .clone();
    catalog
        .set_app_property(&provisional, "status", Value::from("ready"), &[])
        .unwrap();
    let old_id = catalog.identity_for(&fingerprint).unwrap().unwrap();
    catalog.checkpoint_limits = (1, u64::MAX);

    let deleted_source = "# Group A\n\n";
    fs::write(vault.path().join("item.md"), deleted_source).unwrap();
    let deleted_analysis = crate::markdown::analyze(deleted_source);
    catalog
        .identities_or_provisional_groups(
            &[Some(crate::metadata::block_fingerprints(
                "item.md",
                deleted_source,
                &deleted_analysis,
            ))],
            &[Some(deleted_source.into())],
        )
        .unwrap();
    catalog.unbind_identity(&old_id, &fingerprint).unwrap();
    assert_eq!(catalog.identity_for(&fingerprint).unwrap(), None);
    assert!(
        catalog.identity_ids().contains(&old_id),
        "full index reconciliation still needs orphaned IDs to rebuild reviews"
    );
    assert!(
        catalog
            .set_app_property(&provisional, "status", Value::from("later"), &[])
            .is_err()
    );
    assert_eq!(catalog.identity_for(&fingerprint).unwrap(), None);
    drop(catalog);

    let catalog = Catalog::open(vault.path(), &state_path).unwrap();
    fs::write(vault.path().join("item.md"), source).unwrap();
    let later_id = catalog
        .identities_or_provisional_groups(
            &[Some(vec![fingerprint.clone()])],
            &[Some(source.into())],
        )
        .unwrap()[0]
        .as_ref()
        .unwrap()[0]
        .clone();
    assert!(later_id.starts_with(PROVISIONAL_PREFIX));
    assert_ne!(later_id, old_id);
    assert_eq!(
        catalog.app_property(&old_id, "status").value,
        Some(Value::from("ready"))
    );
    assert_eq!(catalog.app_property(&later_id, "status").value, None);
    assert_eq!(
        catalog
            .confirm_identity_relink(&fingerprint, &fingerprint)
            .unwrap(),
        old_id
    );
    assert_eq!(catalog.identity_for(&fingerprint).unwrap(), Some(old_id));
}

#[test]
fn racing_block_app_property_writes_mint_once_and_conflict_on_the_second_write() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let source = "Alpha\n";
    fs::write(vault.path().join("item.md"), source).unwrap();
    let catalog = std::sync::Arc::new(
        Catalog::open(vault.path(), &local.path().join("device.json")).unwrap(),
    );
    let analysis = crate::markdown::analyze(source);
    let fingerprint = crate::metadata::block_fingerprints("item.md", source, &analysis)[0].clone();
    let provisional = catalog
        .identities_or_provisional(std::slice::from_ref(&fingerprint), source)
        .unwrap()[0]
        .clone();
    let start = std::sync::Arc::new(std::sync::Barrier::new(3));
    let writes = [Value::from("ready"), Value::from("open")].map(|value| {
        let catalog = catalog.clone();
        let start = start.clone();
        let provisional = provisional.clone();
        std::thread::spawn(move || {
            start.wait();
            catalog.set_app_property(&provisional, "status", value, &[])
        })
    });
    start.wait();
    let results = writes.map(|write| write.join().unwrap());
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(results.iter().filter(|result| result.is_err()).count(), 1);
    assert_eq!(
        catalog
            .events()
            .iter()
            .filter(|event| event.kind == "identity.mint")
            .count(),
        1
    );
    assert_eq!(
        catalog
            .events()
            .iter()
            .filter(|event| event.kind == "property.set")
            .count(),
        1
    );
    let id = catalog.identity_for(&fingerprint).unwrap().unwrap();
    assert!(!id.starts_with(PROVISIONAL_PREFIX));
    assert!(matches!(
        catalog.app_property(&id, "status").value,
        Some(Value::String(value)) if value == "ready" || value == "open"
    ));
}

#[test]
fn property_reader_accepts_legacy_parents_events() {
    let event = |sequence, parents| CatalogEvent {
        event_id: None,
        format_version: FORMAT_VERSION,
        device_id: "device-a".into(),
        sequence,
        lamport: sequence,
        kind: "property.set".into(),
        entity: "item".into(),
        payload: serde_json::json!({
            "properties":[{"key":"status","value":"ready","parents":parents}]
        }),
    };
    let events = vec![
        event(1, serde_json::json!([])),
        event(2, serde_json::json!(["device-a:1"])),
    ];

    let heads = property_heads_from_events(&events, "item", "status");
    assert_eq!(heads.len(), 1);
    assert_eq!(heads[0].sequence, 2);
    assert_eq!(
        property_payload_for(&heads[0], "status").unwrap()["value"],
        "ready"
    );
}

#[test]
fn restoring_an_unset_app_property_keeps_the_unset_action() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    let unset = catalog
        .set_app_property(
            "note-a",
            "field_status",
            serde_json::json!({"unset":true}),
            &[],
        )
        .unwrap();
    let written = catalog
        .set_app_property("note-a", "field_status", Value::from("ready"), &unset.heads)
        .unwrap();

    let restored = catalog
        .restore_app_properties(
            "note-a",
            &[AppPropertyRestore {
                key: "field_status".into(),
                value: serde_json::json!({"unset":true}),
                retire: false,
                expected_heads: written.heads,
            }],
        )
        .unwrap();
    assert_eq!(restored[0].value, Some(serde_json::json!({"unset":true})));
    let event = catalog.events().pop().unwrap();
    assert_eq!(event.kind, "property.set");
    let property = &event.payload["properties"][0];
    assert_eq!(property["unset"], true);
    assert!(property.get("value").is_none());
    assert!(property.get("remove").is_none());

    let first_write = catalog
        .set_app_property(
            "note-b",
            "field_status",
            serde_json::json!({"unset":true}),
            &[],
        )
        .unwrap();
    let undone = catalog
        .restore_app_properties(
            "note-b",
            &[AppPropertyRestore {
                key: "field_status".into(),
                value: Value::Null,
                retire: true,
                expected_heads: first_write.heads,
            }],
        )
        .unwrap();
    assert!(!undone[0].present);
    let event = catalog.events().pop().unwrap();
    let property = &event.payload["properties"][0];
    assert_eq!(property["remove"], true);
    assert!(property.get("unset").is_none());
    assert!(property.get("value").is_none());
}

#[test]
fn app_property_unicode_round_trips_and_empty_batches_write_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    assert!(catalog.set_app_properties("note-a", &[]).is_err());
    assert!(catalog.restore_app_properties("note-a", &[]).is_err());
    assert!(catalog.events().is_empty());

    let state = catalog
        .set_app_property("note-a", "field_title", Value::from("café 🛰️"), &[])
        .unwrap();
    assert_eq!(state.value, Some(Value::from("café 🛰️")));
    drop(catalog);

    let reopened = open(&dir);
    assert_eq!(
        reopened.app_property("note-a", "field_title").value,
        Some(Value::from("café 🛰️"))
    );
}

#[test]
fn racing_unset_and_remove_preserve_the_successful_revision_heads() {
    let vault = tempfile::tempdir().unwrap();
    let local_a = tempfile::tempdir().unwrap();
    let local_b = tempfile::tempdir().unwrap();
    let a = std::sync::Arc::new(
        Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap(),
    );
    let b = std::sync::Arc::new(
        Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap(),
    );
    let first = a
        .set_app_property("note-a", "field_status", Value::from("root"), &[])
        .unwrap();
    b.refresh().unwrap();
    let start = std::sync::Arc::new(std::sync::Barrier::new(3));

    let unset_thread = {
        let a = a.clone();
        let start = start.clone();
        let heads = first.heads.clone();
        std::thread::spawn(move || {
            start.wait();
            a.set_app_property(
                "note-a",
                "field_status",
                serde_json::json!({"unset":true}),
                &heads,
            )
        })
    };
    let remove_thread = {
        let b = b.clone();
        let start = start.clone();
        let heads = first.heads.clone();
        std::thread::spawn(move || {
            start.wait();
            b.set_app_property(
                "note-a",
                "field_status",
                serde_json::json!({"remove":true}),
                &heads,
            )
        })
    };
    start.wait();
    let unset = unset_thread.join().unwrap();
    let remove = remove_thread.join().unwrap();
    for result in [&unset, &remove] {
        if let Err(error) = result {
            assert!(
                error.to_string().contains("revision conflict"),
                "unexpected racing write error: {error}"
            );
        }
    }
    let successes = usize::from(unset.is_ok()) + usize::from(remove.is_ok());
    assert!(successes >= 1);

    let local_reader = tempfile::tempdir().unwrap();
    let reader = Catalog::open(vault.path(), &local_reader.path().join("device.json")).unwrap();
    let current = reader.app_property("note-a", "field_status");
    assert_eq!(current.heads.len(), successes);
    assert_eq!(current.conflicted, successes == 2);
    if successes == 1 {
        assert_eq!(
            current.value,
            if unset.is_ok() {
                Some(serde_json::json!({"unset":true}))
            } else {
                None
            }
        );
    }
}

#[test]
fn restoring_app_properties_checks_every_head_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    let kept = catalog
        .set_app_property("note-a", "field_status", Value::from("open"), &[])
        .unwrap();
    let written = catalog
        .set_app_properties(
            "note-a",
            &[
                AppPropertyWrite {
                    key: "field_status".into(),
                    value: Value::from("done"),
                    expected_heads: kept.heads.clone(),
                },
                AppPropertyWrite {
                    key: "field_number".into(),
                    value: Value::Null,
                    expected_heads: Vec::new(),
                },
            ],
        )
        .unwrap();
    let undo = |status_heads: &[String], number_heads: &[String]| {
        vec![
            AppPropertyRestore {
                key: "field_status".into(),
                value: Value::from("open"),
                retire: false,
                expected_heads: status_heads.to_vec(),
            },
            AppPropertyRestore {
                key: "field_number".into(),
                value: Value::Null,
                retire: true,
                expected_heads: number_heads.to_vec(),
            },
        ]
    };

    // A stale head on one key rejects the whole restore and writes nothing.
    let before = catalog.events.lock().unwrap().len();
    assert!(
        catalog
            .restore_app_properties("note-a", &undo(&written[0].heads, &kept.heads))
            .is_err()
    );
    assert_eq!(catalog.events.lock().unwrap().len(), before);
    assert_eq!(
        catalog.app_property("note-a", "field_status").value,
        Some(Value::from("done"))
    );

    // An explicit empty value is removed back to absent, not written as null.
    let restored = catalog
        .restore_app_properties("note-a", &undo(&written[0].heads, &written[1].heads))
        .unwrap();
    assert_eq!(restored[0].value, Some(Value::from("open")));
    assert_eq!(restored[1].value, None);
    assert!(!restored[1].heads.is_empty());
    let remove_event = catalog.events().pop().unwrap();
    assert_eq!(remove_event.kind, "property.set");
    let remove_property = remove_event.payload["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|property| property["key"] == "field_number")
        .unwrap();
    assert_eq!(remove_property["remove"], true);

    // Redo sets the value again on top of the remove head.
    let redone = catalog
        .restore_app_properties(
            "note-a",
            &[AppPropertyRestore {
                key: "field_number".into(),
                value: Value::Null,
                retire: false,
                expected_heads: restored[1].heads.clone(),
            }],
        )
        .unwrap();
    assert_eq!(redone[0].value, Some(Value::Null));

    // A key that should be absent and already is needs no event.
    let before = catalog.events.lock().unwrap().len();
    let untouched = catalog
        .restore_app_properties(
            "note-a",
            &[AppPropertyRestore {
                key: "field_other".into(),
                value: Value::Null,
                retire: true,
                expected_heads: Vec::new(),
            }],
        )
        .unwrap();
    assert_eq!(untouched[0].value, None);
    assert_eq!(catalog.events.lock().unwrap().len(), before);
}

#[test]
fn buffered_identity_chunks_are_persisted_in_one_event() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    let first = fingerprint("first");
    let second = fingerprint("second");
    let first_id = catalog
        .mint_identities_buffered(std::slice::from_ref(&first))
        .unwrap()[0]
        .clone();
    let second_id = catalog
        .mint_identities_buffered(std::slice::from_ref(&second))
        .unwrap()[0]
        .clone();
    assert_eq!(
        catalog
            .events()
            .iter()
            .filter(|event| event.kind == "identity.mint")
            .count(),
        0
    );
    catalog.flush_identity_mints().unwrap();
    let mint_events = catalog
        .events()
        .into_iter()
        .filter(|event| event.kind == "identity.mint")
        .collect::<Vec<_>>();
    assert_eq!(mint_events.len(), 1);
    assert_eq!(
        mint_events[0].payload["identities"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    drop(catalog);
    let reopened = open(&dir);
    assert_eq!(reopened.identity_for(&first).unwrap(), Some(first_id));
    assert_eq!(reopened.identity_for(&second).unwrap(), Some(second_id));
}

#[test]
fn app_property_revision_is_scoped_and_conflicts_are_retained() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    let first = catalog
        .set_app_property("note-a", "field_number", Value::from(3), &[])
        .unwrap();
    assert!(!first.conflicted);
    assert!(
        catalog
            .set_app_property("note-a", "field_number", Value::from(4), &[])
            .is_err()
    );
    catalog
        .set_app_property("note-b", "field_number", Value::from(4), &[])
        .unwrap();
    assert_eq!(
        catalog.app_property("note-a", "field_number").heads.len(),
        1
    );
}

#[test]
fn resolving_app_property_preserves_absence_and_explicit_null() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    for (key, resolution, expected_present, expected_value) in [
        ("absent", None, false, None),
        ("null", Some(Value::Null), true, Some(Value::Null)),
    ] {
        for value in [Value::from("Alpha"), Value::from("Bravo")] {
            let _operation = catalog.operation.lock().unwrap();
            catalog
                .append(
                    "property.set",
                    "note-a",
                    serde_json::json!({
                        "properties": [{ "key": key, "value": value, "parents": [] }]
                    }),
                )
                .unwrap();
        }
        let conflicted = catalog.app_property("note-a", key);
        assert!(conflicted.conflicted);
        let resolved = catalog
            .resolve_app_property("note-a", key, resolution, &conflicted.heads)
            .unwrap();
        let event = catalog.events().pop().unwrap();
        assert_eq!(event.kind, "property.resolve");
        assert_eq!(event.payload["heads"], serde_json::json!(conflicted.heads));
        assert!(event.payload.get("parents").is_none());
        assert!(!resolved.conflicted);
        assert_eq!(resolved.present, expected_present);
        assert_eq!(resolved.value, expected_value);
    }
}

#[test]
fn app_property_batch_is_one_event_and_survives_checkpoint_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    let states = catalog
        .set_app_properties(
            "item",
            &[
                AppPropertyWrite {
                    key: "owner".into(),
                    value: Value::String("Alpha".into()),
                    expected_heads: vec![],
                },
                AppPropertyWrite {
                    key: "group".into(),
                    value: Value::String("Bravo".into()),
                    expected_heads: vec![],
                },
            ],
        )
        .unwrap();

    assert_eq!(states.len(), 2);
    assert!(states.iter().all(|state| !state.conflicted));
    let property_events = catalog
        .events()
        .into_iter()
        .filter(|event| event.kind == "property.set")
        .collect::<Vec<_>>();
    assert_eq!(property_events.len(), 1);
    assert_eq!(
        property_events[0].payload["properties"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let entries = catalog.all_app_properties();
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.key.as_str())
            .collect::<Vec<_>>(),
        ["group", "owner"]
    );
    assert_eq!(
        catalog.app_property("item", "owner").heads,
        catalog.app_property("item", "group").heads,
        "all keys in one atomic write share its event revision"
    );

    catalog.checkpoint_now().unwrap();
    drop(catalog);
    let reopened = open(&dir);
    assert_eq!(
        reopened.app_property("item", "owner").value,
        Some(Value::String("Alpha".into()))
    );
    assert_eq!(
        reopened.app_property("item", "group").value,
        Some(Value::String("Bravo".into()))
    );
}

#[test]
fn stale_head_on_one_app_batch_key_rejects_the_whole_event() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    let owner = catalog
        .set_app_property("item", "owner", Value::String("Alpha".into()), &[])
        .unwrap();
    let group = catalog
        .set_app_property("item", "group", Value::String("Alpha".into()), &[])
        .unwrap();
    let current_event_count = catalog.events().len();
    catalog
        .set_app_property("item", "group", Value::String("Bravo".into()), &group.heads)
        .unwrap();
    let event_count_after_race = catalog.events().len();

    let result = catalog.set_app_properties(
        "item",
        &[
            AppPropertyWrite {
                key: "owner".into(),
                value: Value::String("Bravo".into()),
                expected_heads: owner.heads,
            },
            AppPropertyWrite {
                key: "group".into(),
                value: Value::String("Alpha".into()),
                expected_heads: group.heads,
            },
        ],
    );

    assert!(result.is_err());
    assert_eq!(
        catalog.app_property("item", "owner").value,
        Some(Value::String("Alpha".into()))
    );
    assert_eq!(
        catalog.app_property("item", "group").value,
        Some(Value::String("Bravo".into()))
    );
    assert_eq!(catalog.events().len(), event_count_after_race);
    assert!(event_count_after_race > current_event_count);
}

#[test]
fn batched_note_identities_and_hashes_survive_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    let paths = vec!["Alpha.md".into(), "entry.md".into(), "item.md".into()];
    let identities = catalog.ensure_note_identities(&paths).unwrap();
    assert_eq!(identities.len(), paths.len());
    assert_eq!(
        identities.values().collect::<HashSet<_>>().len(),
        paths.len()
    );
    assert_eq!(catalog.ensure_note_identities(&paths).unwrap(), identities);
    assert_eq!(
        catalog
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.kind == "note.identity.mint_batch")
            .count(),
        1
    );

    let hashes = paths
        .iter()
        .map(|path| (path.clone(), format!("hash-{path}")))
        .collect::<Vec<_>>();
    catalog.update_note_identity_hashes(&hashes).unwrap();
    catalog.update_note_identity_hashes(&hashes).unwrap();
    assert_eq!(
        catalog
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.kind == "note.identity.hash_batch")
            .count(),
        1
    );
    drop(catalog);

    let reopened = open(&dir);
    let records = reopened
        .note_identity_records()
        .into_iter()
        .map(|identity| (identity.path.clone(), identity))
        .collect::<HashMap<_, _>>();
    for (path, id) in identities {
        let identity = records.get(&path).unwrap();
        assert_eq!(identity.id, id);
        assert_eq!(
            identity.content_hash.as_deref(),
            Some(format!("hash-{path}").as_str())
        );
    }
}

#[test]
fn a_note_identity_is_not_orphaned_while_its_file_still_exists() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
    let catalog = open(&dir);
    let id = catalog.ensure_note_identity("item.md").unwrap();

    assert!(catalog.ensure_note_identities(&[]).unwrap().is_empty());
    let identity = catalog.note_identity_for_path("item.md").unwrap();
    assert_eq!(identity.id, id);
    assert!(!identity.orphaned);
}

#[cfg(unix)]
#[test]
fn an_unreadable_note_is_not_treated_as_missing_for_identity() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("item.md");
    fs::write(&path, "Entry.\n").unwrap();
    let catalog = open(&dir);
    let id = catalog.ensure_note_identity("item.md").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o0)).unwrap();

    assert!(catalog.ensure_note_identities(&[]).unwrap().is_empty());
    let identity = catalog.note_identity_for_path("item.md").unwrap();
    assert_eq!(identity.id, id);
    assert!(!identity.orphaned);
}

#[test]
fn concurrent_note_identity_batches_share_the_same_identity() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("item.md"), "Entry.\n").unwrap();
    let first = open(&dir);
    let second = open(&dir);
    let path = "item.md".to_string();

    let (first_ids, second_ids) = std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            first
                .ensure_note_identities(std::slice::from_ref(&path))
                .unwrap()
        });
        let second = scope.spawn(|| {
            second
                .ensure_note_identities(std::slice::from_ref(&path))
                .unwrap()
        });
        (first.join().unwrap(), second.join().unwrap())
    });

    assert_eq!(first_ids["item.md"], second_ids["item.md"]);
    assert_eq!(
        first
            .note_identity_records()
            .iter()
            .filter(|identity| !identity.orphaned && identity.path == "item.md")
            .count(),
        1
    );
}

#[test]
fn checkpoints_compact_state_and_wait_for_each_active_device_before_pruning() {
    let vault = tempfile::tempdir().unwrap();
    let local_a = tempfile::tempdir().unwrap();
    let local_b = tempfile::tempdir().unwrap();
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    a.set_app_property("note-a", "field_number", Value::from(4), &[])
        .unwrap();
    b.set_app_property("note-b", "field_number", Value::from(5), &[])
        .unwrap();
    let a_device = a.device_id();
    let b_device = b.device_id();

    let checkpoint = a.checkpoint_now().unwrap();
    let checkpoint_path = vault
        .path()
        .join(CATALOG_DIR)
        .join(&a_device)
        .join(format!("checkpoint-{checkpoint}.json"));
    assert!(checkpoint_path.is_file());
    assert!(event_path(vault.path(), &a_device, 1).is_file());
    assert!(event_path(vault.path(), &a_device, 2).is_file());
    assert!(event_path(vault.path(), &b_device, 1).is_file());
    assert!(event_path(vault.path(), &b_device, 2).is_file());

    b.refresh().unwrap();
    assert!(!event_path(vault.path(), &a_device, 1).exists());
    assert!(!event_path(vault.path(), &a_device, 2).exists());
    assert!(!event_path(vault.path(), &b_device, 1).exists());
    assert!(!event_path(vault.path(), &b_device, 2).exists());

    let reopened = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    reopened.refresh().unwrap();
    assert_eq!(
        reopened.app_property("note-a", "field_number").value,
        Some(Value::from(4))
    );
    assert_eq!(
        reopened.app_property("note-b", "field_number").value,
        Some(Value::from(5))
    );
}

#[test]
fn a_checkpoint_keeps_the_ancestry_of_retained_property_heads() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    let write = |key: &str, value: u64, expected_heads: &[String]| AppPropertyWrite {
        key: key.into(),
        value: value.into(),
        expected_heads: expected_heads.to_vec(),
    };
    let first = catalog
        .set_app_properties("note", &[write("k1", 1, &[]), write("k2", 1, &[])])
        .unwrap();
    let second = catalog
        .set_app_property("note", "k2", 2.into(), &first[1].heads)
        .unwrap();
    let third = catalog
        .set_app_property("note", "k2", 3.into(), &second.heads)
        .unwrap();

    // Twice: the second pass compacts an already compacted state.
    for _ in 0..2 {
        catalog.checkpoint_now().unwrap();
        catalog.refresh().unwrap();
        assert_eq!(catalog.app_property("note", "k2"), third);
        assert_eq!(catalog.app_property("note", "k1"), first[0]);
    }
}

#[test]
fn an_interrupted_write_leaves_no_partial_file_behind() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = open(&dir);
    catalog
        .set_app_property("note", "one", 1.into(), &[])
        .unwrap();
    let interrupted = |write: &dyn Fn(&Catalog) -> Result<()>| {
        TRUNCATE_NEXT_WRITE.set(true);
        assert!(write(&catalog).is_err());
        catalog.refresh().unwrap();
        assert!(catalog.sync_state().incomplete_devices.is_empty());
        write(&catalog).unwrap();
    };
    interrupted(&|c| c.set_app_property("note", "two", 2.into(), &[]).map(drop));
    interrupted(&|c| c.checkpoint_now().map(drop));
    interrupted(&|c| c.store_schema_version("item", b"{}", &[]).map(drop));
}

#[test]
fn retired_devices_cannot_resume_with_their_old_identity() {
    let vault = tempfile::tempdir().unwrap();
    let local_a = tempfile::tempdir().unwrap();
    let local_b = tempfile::tempdir().unwrap();
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    a.set_app_property("note-a", "field_number", Value::from(4), &[])
        .unwrap();
    b.set_app_property("note-b", "field_number", Value::from(5), &[])
        .unwrap();
    let old_id = b.device_id();
    assert!(a.retire_device(&old_id, false).is_err());
    a.refresh().unwrap();
    assert!(
        a.devices()
            .iter()
            .any(|device| device.device_id == old_id && !device.retired),
        "an unconfirmed call recorded a retirement"
    );
    a.retire_device(&old_id, true).unwrap();
    drop(b);

    let returned = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    assert_ne!(returned.device_id(), old_id);
    assert!(
        returned
            .devices()
            .iter()
            .any(|device| { device.device_id == old_id && device.retired })
    );
}

#[test]
fn incomparable_checkpoints_merge_their_resolved_state() {
    let vault_a = tempfile::tempdir().unwrap();
    let vault_b = tempfile::tempdir().unwrap();
    let local_a = tempfile::tempdir().unwrap();
    let local_b = tempfile::tempdir().unwrap();
    let a = Catalog::open(vault_a.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault_b.path(), &local_b.path().join("device.json")).unwrap();
    a.set_app_property("note-a", "field_number", Value::from(4), &[])
        .unwrap();
    b.set_app_property("note-b", "field_number", Value::from(5), &[])
        .unwrap();
    a.checkpoint_now().unwrap();
    b.checkpoint_now().unwrap();

    let merged_vault = tempfile::tempdir().unwrap();
    let catalog_dir = merged_vault.path().join(CATALOG_DIR);
    for source in [vault_a.path(), vault_b.path()] {
        let source_catalog = source.join(CATALOG_DIR);
        for device in fs::read_dir(&source_catalog).unwrap() {
            let device = device.unwrap();
            copy_tree(&device.path(), &catalog_dir.join(device.file_name()));
        }
    }

    let merged = Catalog::open(merged_vault.path(), &local_a.path().join("device.json")).unwrap();
    merged.refresh().unwrap();
    assert_eq!(
        merged.app_property("note-a", "field_number").value,
        Some(Value::from(4))
    );
    assert_eq!(
        merged.app_property("note-b", "field_number").value,
        Some(Value::from(5))
    );
}

#[test]
fn incomparable_checkpoints_replay_block_moves_in_both_load_orders() {
    let initial = BlockFingerprint::new("item.md", &[], "paragraph", "base", 0);
    let moved_a = BlockFingerprint::new("item.md", &[], "paragraph", "Alpha", 0);
    let moved_b = BlockFingerprint::new("item.md", &[], "paragraph", "Beta", 0);
    let populate = |root: &Path, reverse: bool, shared_checkpoint: bool| {
        let mut checkpoints = vec![
            (
                "device-a",
                BTreeMap::from([("device-a".into(), 2)]),
                identity_snapshot(&[(&moved_a, "block-1")]),
            ),
            (
                "device-b",
                BTreeMap::from([("device-a".into(), 1), ("device-b".into(), 1)]),
                identity_snapshot(&[(&moved_b, "block-1")]),
            ),
        ];
        if shared_checkpoint {
            checkpoints.push((
                "device-a",
                BTreeMap::from([("device-a".into(), 1)]),
                identity_snapshot(&[(&initial, "block-1")]),
            ));
        }
        if reverse {
            checkpoints.reverse();
        }
        for (owner, vector_clock, state) in checkpoints {
            write_test_checkpoint(root, owner, vector_clock, vec![state]);
        }
        write_test_event(
            root,
            &identity_mint_event("device-a", 1, 1, "block-1", &initial),
        );
        // These concurrent moves share the initial location. Lamport order says B then A;
        // D139 orders them by device ID, so B is the final location.
        write_test_event(
            root,
            &identity_transition_event(
                "device-a",
                2,
                90,
                Some(BTreeMap::from([("device-a".into(), 2)])),
                "block-1",
                &initial,
                &moved_a,
            ),
        );
        write_test_event(
            root,
            &identity_transition_event(
                "device-b",
                1,
                10,
                Some(BTreeMap::from([
                    ("device-a".into(), 1),
                    ("device-b".into(), 1),
                ])),
                "block-1",
                &initial,
                &moved_b,
            ),
        );
    };
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let shared = tempfile::tempdir().unwrap();
    populate(first.path(), false, false);
    populate(second.path(), true, false);
    populate(shared.path(), true, true);

    let first_locations = identity_map_from_events(&read_catalog(first.path()).unwrap().events);
    let second_locations = identity_map_from_events(&read_catalog(second.path()).unwrap().events);
    let shared_locations = identity_map_from_events(&read_catalog(shared.path()).unwrap().events);
    assert_eq!(first_locations, second_locations);
    assert_eq!(first_locations, shared_locations);
    assert_eq!(first_locations.get(&moved_a.key().unwrap()), None);
    assert_eq!(
        first_locations
            .get(&moved_b.key().unwrap())
            .map(String::as_str),
        Some("block-1")
    );
}

#[test]
fn clockless_identity_transitions_are_concurrent_with_clocked_transitions() {
    let initial = BlockFingerprint::new("item.md", &[], "paragraph", "base", 0);
    let moved_a = BlockFingerprint::new("item.md", &[], "paragraph", "Alpha", 0);
    let moved_a_again = BlockFingerprint::new("item.md", &[], "paragraph", "Gamma", 0);
    let moved_b = BlockFingerprint::new("item.md", &[], "paragraph", "Beta", 0);
    let events = vec![
        identity_snapshot(&[(&initial, "block-1")]),
        identity_transition_event(
            "device-b",
            1,
            1,
            Some(BTreeMap::from([("device-b".into(), 1)])),
            "block-1",
            &initial,
            &moved_b,
        ),
        identity_transition_event("device-a", 2, 3, None, "block-1", &moved_a, &moved_a_again),
        identity_transition_event("device-a", 1, 2, None, "block-1", &initial, &moved_a),
    ];
    let locations = identity_map_from_events(&events);
    assert_eq!(locations.get(&moved_a.key().unwrap()), None);
    assert_eq!(locations.get(&moved_a_again.key().unwrap()), None);
    assert_eq!(
        locations.get(&moved_b.key().unwrap()).map(String::as_str),
        Some("block-1")
    );
}

#[test]
fn app_written_identity_transitions_record_the_vector_clock() {
    let vault = tempfile::tempdir().unwrap();
    write_test_event(vault.path(), &test_event("device-b", 1));
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(vault.path(), &local.path().join("device.json")).unwrap();
    let local_device = catalog.device_id();
    let from = BlockFingerprint::new("item.md", &[], "paragraph", "base", 0);
    let to = BlockFingerprint::new("item.md", &[], "paragraph", "Alpha", 0);
    catalog.transition_identity("block-1", &from, &to).unwrap();

    let transition = catalog
        .events
        .lock()
        .unwrap()
        .iter()
        .find(|event| event.kind == "identity.transition")
        .cloned()
        .unwrap();
    let expected = BTreeMap::from([
        (local_device, transition.sequence),
        ("device-b".to_string(), 1),
    ]);
    assert_eq!(
        transition.payload.get("vector_clock"),
        Some(&serde_json::to_value(expected).unwrap())
    );
}

#[test]
fn cyclic_identity_transition_clocks_are_ignored_with_a_sync_diagnostic() {
    let initial = BlockFingerprint::new("item.md", &[], "paragraph", "base", 0);
    let moved_a = BlockFingerprint::new("item.md", &[], "paragraph", "Alpha", 0);
    let moved_b = BlockFingerprint::new("item.md", &[], "paragraph", "Beta", 0);
    let moved_c = BlockFingerprint::new("item.md", &[], "paragraph", "Gamma", 0);
    let vault = tempfile::tempdir().unwrap();
    write_test_checkpoint(
        vault.path(),
        "device-a",
        BTreeMap::new(),
        vec![identity_snapshot(&[(&initial, "block-1")])],
    );
    for event in [
        identity_transition_event(
            "device-a",
            1,
            10,
            Some(BTreeMap::from([
                ("device-a".into(), 2),
                ("device-b".into(), 1),
            ])),
            "block-1",
            &initial,
            &moved_a,
        ),
        identity_transition_event(
            "device-a",
            2,
            20,
            Some(BTreeMap::from([("device-a".into(), 1)])),
            "block-1",
            &moved_a,
            &moved_b,
        ),
        identity_transition_event(
            "device-b",
            1,
            1,
            Some(BTreeMap::from([
                ("device-a".into(), 1),
                ("device-b".into(), 1),
            ])),
            "block-1",
            &moved_b,
            &moved_c,
        ),
    ] {
        write_test_event(vault.path(), &event);
    }

    let read = read_catalog(vault.path()).unwrap();
    let locations = identity_map_from_events(&read.events);
    assert_eq!(
        locations.get(&initial.key().unwrap()).map(String::as_str),
        Some("block-1")
    );
    assert_eq!(locations.get(&moved_a.key().unwrap()), None);
    assert_eq!(locations.get(&moved_b.key().unwrap()), None);
    assert_eq!(locations.get(&moved_c.key().unwrap()), None);
    assert_eq!(
        compact_checkpoint_state(&read.events)
            .unwrap()
            .iter()
            .filter(|event| event.kind == "identity.transition")
            .count(),
        3
    );
    let diagnostics = read.sync_state.diagnostics.unwrap_or_default();
    assert!(diagnostics.iter().any(|message| {
        message.contains("cycle") && message.contains("device-a") && message.contains("device-b")
    }));
}

#[test]
fn empty_identity_transition_input_has_no_order_or_diagnostic() {
    let (ordered, diagnostics) = identity_transitions_in_causal_order(&[]);

    assert!(ordered.is_empty());
    assert!(diagnostics.is_empty());
}

#[test]
fn identity_transition_merge_honors_causality_and_unicode_device_ties() {
    let event = |device_id: &str, vector_clock: BTreeMap<String, u64>| CatalogEvent {
        event_id: None,
        format_version: FORMAT_VERSION,
        device_id: device_id.into(),
        sequence: 1,
        lamport: 1,
        kind: "identity.transition".into(),
        entity: "blocks".into(),
        payload: serde_json::json!({
            "vector_clock": vector_clock,
            "transitions": []
        }),
    };
    let events = vec![
        event("device-β", BTreeMap::from([("device-β".into(), 1)])),
        event(
            "device-a",
            BTreeMap::from([("device-a".into(), 1), ("device-b".into(), 1)]),
        ),
        event("device-α", BTreeMap::from([("device-α".into(), 1)])),
        event("device-b", BTreeMap::from([("device-b".into(), 1)])),
    ];

    let (ordered, diagnostics) = identity_transitions_in_causal_order(&events);
    let actual = ordered
        .iter()
        .map(|event| (event.device_id.as_str(), event.sequence))
        .collect::<Vec<_>>();

    assert_eq!(
        actual,
        vec![
            ("device-b", 1),
            ("device-a", 1),
            ("device-α", 1),
            ("device-β", 1),
        ]
    );
    assert!(diagnostics.is_empty());
}

#[test]
fn identity_transition_cycle_does_not_discard_later_noncyclic_events() {
    let event =
        |device_id: &str, sequence: u64, vector_clock: BTreeMap<String, u64>| CatalogEvent {
            event_id: None,
            format_version: FORMAT_VERSION,
            device_id: device_id.into(),
            sequence,
            lamport: sequence,
            kind: "identity.transition".into(),
            entity: "blocks".into(),
            payload: serde_json::json!({
                "vector_clock": vector_clock,
                "transitions": []
            }),
        };
    let events = vec![
        event(
            "device-a",
            1,
            BTreeMap::from([("device-a".into(), 2), ("device-b".into(), 1)]),
        ),
        event("device-a", 2, BTreeMap::from([("device-a".into(), 1)])),
        event("device-a", 3, BTreeMap::from([("device-a".into(), 3)])),
        event(
            "device-b",
            1,
            BTreeMap::from([("device-a".into(), 1), ("device-b".into(), 1)]),
        ),
        event(
            "device-c",
            1,
            BTreeMap::from([
                ("device-a".into(), 2),
                ("device-b".into(), 1),
                ("device-c".into(), 1),
            ]),
        ),
    ];

    let (ordered, diagnostics) = identity_transitions_in_causal_order(&events);
    let actual = ordered
        .iter()
        .map(|event| (event.device_id.as_str(), event.sequence))
        .collect::<Vec<_>>();

    assert_eq!(actual, vec![("device-a", 3), ("device-c", 1)]);
    assert_eq!(diagnostics.len(), 1);
    assert!(diagnostics[0].contains("device-a"));
    assert!(diagnostics[0].contains("device-b"));
}

#[test]
fn identity_transitions_in_causal_order_scales_to_two_long_device_sequences() {
    let event = |device_id: &str, sequence: u64| CatalogEvent {
        event_id: None,
        format_version: FORMAT_VERSION,
        device_id: device_id.into(),
        sequence,
        lamport: sequence,
        kind: "identity.transition".into(),
        entity: "blocks".into(),
        payload: serde_json::json!({
            "vector_clock": {device_id: sequence},
            "transitions": []
        }),
    };
    let mut events = (1..=2_500)
        .map(|sequence| event("device-a", sequence))
        .collect::<Vec<_>>();
    events.extend((1..=2_500).map(|sequence| event("device-b", sequence)));

    let (ordered, diagnostics) = identity_transitions_in_causal_order(&events);
    let actual = ordered
        .iter()
        .map(|event| (event.device_id.as_str(), event.sequence))
        .collect::<Vec<_>>();
    let expected = (1..=2_500)
        .map(|sequence| ("device-a", sequence))
        .chain((1..=2_500).map(|sequence| ("device-b", sequence)))
        .collect::<Vec<_>>();

    assert_eq!(actual, expected);
    assert!(diagnostics.is_empty());
}
#[test]
fn competing_fingerprint_ids_are_not_silently_merged() {
    let vault = tempfile::tempdir().unwrap();
    let local_a = tempfile::tempdir().unwrap();
    let local_b = tempfile::tempdir().unwrap();
    let fingerprint = fingerprint("same block on two devices");
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    let first = a
        .mint_identities_buffered(std::slice::from_ref(&fingerprint))
        .unwrap()[0]
        .clone();
    let second = b
        .mint_identities_buffered(std::slice::from_ref(&fingerprint))
        .unwrap()[0]
        .clone();
    assert_ne!(first, second);
    a.flush_identity_mints().unwrap();
    b.flush_identity_mints().unwrap();

    a.refresh().unwrap();
    assert_eq!(a.identity_for(&fingerprint).unwrap(), None);
    assert_eq!(a.sync_state().ambiguous_fingerprints.len(), 1);
    assert!(a.mint_identity(&fingerprint).is_err());
}

#[test]
fn fingerprint_normalizes_line_endings_and_unicode() {
    assert_eq!(
        fingerprint("cafe\u{301}\r\nline"),
        fingerprint("café\nline")
    );
}

#[test]
fn fingerprint_key_is_canonical_and_provisional_ids_are_stable() {
    let value = fingerprint("plain ASCII block");
    let previous_key = serde_json::to_value(&value).unwrap().to_string();
    assert_eq!(value.key().unwrap(), previous_key);

    let expected = Catalog::provisional_id(&value, "plain ASCII block").unwrap();
    let vault = tempfile::tempdir().unwrap();
    let catalog = open(&vault);
    assert_eq!(
        catalog
            .identities_or_provisional(std::slice::from_ref(&value), "plain ASCII block")
            .unwrap(),
        [expected]
    );
    let minted = catalog.mint_identity(&value).unwrap();
    assert_eq!(
        catalog
            .identities_or_provisional(&[value], "plain ASCII block")
            .unwrap(),
        [minted]
    );
}

fn checkpoint_files(vault: &Path, device: &str) -> usize {
    fs::read_dir(vault.join(CATALOG_DIR).join(device))
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("checkpoint-")
        })
        .count()
}

fn conflict_reports(local_data: &Path) -> Vec<Vec<CatalogEvent>> {
    let Ok(entries) = fs::read_dir(local_data) else {
        return Vec::new();
    };
    entries
        .filter_map(std::result::Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("restore-"))
        .map(|entry| serde_json::from_slice(&fs::read(entry.path()).unwrap()).unwrap())
        .collect()
}

#[test]
fn a_device_checkpoints_after_a_thousand_events_or_sixteen_mebibytes() {
    let limits = (CHECKPOINT_EVENTS, CHECKPOINT_BYTES);
    assert_eq!(limits, (1_000, 16 * 1024 * 1024));
    assert!(!checkpoint_due((999, 0), limits));
    assert!(checkpoint_due((1_000, 0), limits));
    assert!(!checkpoint_due((1, CHECKPOINT_BYTES - 1), limits));
    assert!(checkpoint_due((1, CHECKPOINT_BYTES), limits));

    // The same rule is what an append checks: a small limit shows it takes effect.
    let dir = tempfile::tempdir().unwrap();
    let mut by_events = open(&dir);
    by_events.checkpoint_limits = (4, u64::MAX);
    let device = by_events.device_id();
    for key in ["a", "b"] {
        by_events
            .set_app_property("note", key, 1.into(), &[])
            .unwrap();
    }
    assert_eq!(checkpoint_files(dir.path(), &device), 0);
    by_events
        .set_app_property("note", "c", 1.into(), &[])
        .unwrap();
    assert_eq!(checkpoint_files(dir.path(), &device), 1);

    let dir = tempfile::tempdir().unwrap();
    let mut by_bytes = open(&dir);
    by_bytes.checkpoint_limits = (u64::MAX, 2_000);
    let device = by_bytes.device_id();
    by_bytes
        .set_app_property("note", "small", 1.into(), &[])
        .unwrap();
    assert_eq!(checkpoint_files(dir.path(), &device), 0);
    by_bytes
        .set_app_property("note", "large", "x".repeat(3_000).into(), &[])
        .unwrap();
    assert_eq!(checkpoint_files(dir.path(), &device), 1);
}

#[test]
fn a_device_state_restored_from_a_backup_starts_a_new_device_and_asks_before_retiring() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let state_path = local.path().join("device.json");
    let original = Catalog::open(vault.path(), &state_path).unwrap();
    original
        .set_app_property("note", "one", 1.into(), &[])
        .unwrap();
    let backup = fs::read(&state_path).unwrap();
    original
        .set_app_property("note", "two", 2.into(), &[])
        .unwrap();
    original
        .set_app_property("note", "three", 3.into(), &[])
        .unwrap();
    let old = original.device_id();
    drop(original);

    // The device's counters come back from a backup that predates two events.
    fs::write(&state_path, backup).unwrap();
    let restored = Catalog::open(vault.path(), &state_path).unwrap();
    let new = restored.device_id();
    assert_ne!(new, old);
    // the original machine may still be in use, so only the person retires it
    let devices = restored.devices();
    assert!(devices.iter().all(|d| !d.retired));
    assert!(devices.iter().any(|d| d.device_id == new));
    assert_eq!(
        restored.app_property("note", "three").value,
        Some(Value::from(3)),
        "events that were already published stay applied"
    );
    let reports = conflict_reports(local.path());
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].len(), 2, "the events the backup did not know");

    restored.retire_device(&old, true).unwrap();
    assert!(
        restored
            .devices()
            .iter()
            .any(|d| d.device_id == old && d.retired)
    );

    // Sequence numbers under the old ID are never reused.
    restored
        .set_app_property("note", "four", 4.into(), &[])
        .unwrap();
    assert!(!event_path(vault.path(), &old, 5).exists());
    assert!(
        event_path(vault.path(), &new, 3).exists() || event_path(vault.path(), &new, 4).exists()
    );
}

#[test]
fn a_checkpoint_never_covers_what_a_retired_device_wrote_after_retirement() {
    let vault = tempfile::tempdir().unwrap();
    let local_a = tempfile::tempdir().unwrap();
    let local_b = tempfile::tempdir().unwrap();
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    let b_id = b.device_id();
    b.set_app_property("note", "one", 1.into(), &[]).unwrap();
    a.refresh().unwrap();
    a.retire_device(&b_id, true).unwrap();
    b.set_app_property("note", "two", 2.into(), &[]).unwrap();
    drop(b);

    // A is the only active device, so its own checkpoint is pruned at once.
    a.checkpoint_now().unwrap();
    assert!(!event_path(vault.path(), &b_id, 1).exists());
    assert!(event_path(vault.path(), &b_id, 3).exists());
    a.refresh().unwrap();
    assert!(a.sync_state().incomplete_devices.is_empty());

    let returned = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    let reports = conflict_reports(local_b.path());
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].len(), 1);
    assert_eq!(reports[0][0].payload["properties"][0]["key"], "two");
    assert_eq!(returned.app_property("note", "two").value, None);
}

/// A device that has not seen the retirement yet checkpoints the retired device's later
/// events; the retiring device must neither cover nor delete them when it loads that.
#[test]
fn another_devices_checkpoint_does_not_make_post_retirement_events_prunable() {
    let vault = tempfile::tempdir().unwrap();
    let stale = tempfile::tempdir().unwrap();
    let locals = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let [local_a, local_b, local_c] = &locals;
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    let c = Catalog::open(vault.path(), &local_c.path().join("device.json")).unwrap();
    let b_id = b.device_id();
    b.set_app_property("note", "one", 1.into(), &[]).unwrap();
    c.set_app_property("note", "c", 1.into(), &[]).unwrap();
    a.refresh().unwrap();
    // C's copy of the vault does not receive the retirement.
    copy_tree(vault.path(), stale.path());
    a.retire_device(&b_id, true).unwrap();
    b.set_app_property("note", "two", 2.into(), &[]).unwrap();
    drop((b, c));

    let b_dir = Path::new(CATALOG_DIR).join(&b_id);
    copy_tree(&vault.path().join(&b_dir), &stale.path().join(&b_dir));
    let c = Catalog::open(stale.path(), &local_c.path().join("device.json")).unwrap();
    let hash = c.checkpoint_now().unwrap();
    let c_dir = Path::new(CATALOG_DIR).join(c.device_id());
    copy_tree(&stale.path().join(&c_dir), &vault.path().join(&c_dir));

    a.refresh().unwrap();
    assert!(a.acknowledge_checkpoint(&hash).is_err());
    a.checkpoint_now().unwrap();
    assert!(event_path(vault.path(), &b_id, 3).exists());
}

#[test]
fn stale_checkpoint_without_known_retirement_is_rejected_and_replayed() {
    let vault = tempfile::tempdir().unwrap();
    let stale = tempfile::tempdir().unwrap();
    let locals = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let [local_a, local_b, local_c] = &locals;
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    let first = b
        .set_app_property("item", "status", Value::from(1), &[])
        .unwrap();
    let b_id = b.device_id();
    copy_tree(vault.path(), stale.path());

    a.retire_device(&b_id, true).unwrap();
    b.set_app_property("item", "status", Value::from(2), &first.heads)
        .unwrap();

    let b_dir = Path::new(CATALOG_DIR).join(&b_id);
    copy_tree(&vault.path().join(&b_dir), &stale.path().join(&b_dir));
    let c = Catalog::open(stale.path(), &local_c.path().join("device.json")).unwrap();
    let c_id = c.device_id();
    c.refresh().unwrap();
    let stale_hash = c.checkpoint_now().unwrap();
    let c_dir = Path::new(CATALOG_DIR).join(&c_id);
    copy_tree(&stale.path().join(&c_dir), &vault.path().join(&c_dir));

    a.refresh().unwrap();
    assert!(!a.checkpoints.lock().unwrap().contains_key(&stale_hash));
    assert_eq!(
        a.app_property("item", "status").value,
        Some(Value::from(1)),
        "the value before the retirement survives the stale checkpoint"
    );
    let sync_state = a.sync_state();
    assert!(!sync_state.incomplete_devices.contains(&c_id));
    assert!(
        sync_state
            .diagnostics
            .as_deref()
            .unwrap_or_default()
            .iter()
            .any(|message| { message.contains("retirement") && message.contains(&b_id) })
    );
    let hash = a.checkpoint_now().unwrap();
    let checkpoint: Value = serde_json::from_slice(
        &fs::read(
            vault
                .path()
                .join(CATALOG_DIR)
                .join(a.device_id())
                .join(format!("checkpoint-{hash}.json")),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(checkpoint["retirements"][b_id.as_str()], 2);
    a.refresh().unwrap();
    assert_eq!(
        a.app_property("item", "status").value,
        Some(Value::from(1)),
        "the checkpoint that lists the retirement can be loaded"
    );
}

#[test]
fn loader_keeps_newest_checkpoint_that_lists_every_known_retirement() {
    let vault = tempfile::tempdir().unwrap();
    let stale = tempfile::tempdir().unwrap();
    let locals = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let [local_a, local_b, local_c] = &locals;
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    let c = Catalog::open(vault.path(), &local_c.path().join("device.json")).unwrap();
    let b_id = b.device_id();
    let c_id = c.device_id();
    b.set_app_property("item", "status", Value::from(1), &[])
        .unwrap();
    c.set_app_property("entry", "status", Value::from(1), &[])
        .unwrap();

    a.retire_device(&b_id, true).unwrap();
    let first_hash = a.checkpoint_now().unwrap();
    copy_tree(vault.path(), stale.path());
    drop(c);

    let c_stale = Catalog::open(stale.path(), &local_c.path().join("device.json")).unwrap();
    let stale_hash = c_stale.checkpoint_now().unwrap();
    a.retire_device(&c_id, true).unwrap();
    let current_hash = a.checkpoint_now().unwrap();

    let stale_checkpoint = stale
        .path()
        .join(CATALOG_DIR)
        .join(&c_id)
        .join(format!("checkpoint-{stale_hash}.json"));
    let current_checkpoint = vault
        .path()
        .join(CATALOG_DIR)
        .join(&c_id)
        .join(format!("checkpoint-{stale_hash}.json"));
    fs::copy(stale_checkpoint, current_checkpoint).unwrap();

    a.refresh().unwrap();
    let checkpoints = a.checkpoints.lock().unwrap();
    assert!(checkpoints.contains_key(&current_hash));
    assert!(!checkpoints.contains_key(&stale_hash));
    assert!(!checkpoints.contains_key(&first_hash));
    let current = checkpoints.get(&current_hash).unwrap();
    assert_eq!(current.retirements.get(&b_id), Some(&2));
    assert_eq!(current.retirements.get(&c_id), Some(&2));
    drop(checkpoints);
    assert_eq!(a.app_property("item", "status").value, Some(Value::from(1)));
    assert!(!a.sync_state().incomplete_devices.contains(&c_id));
}

#[test]
fn checkpoint_does_not_apply_a_retirement_written_after_its_author_was_retired() {
    let vault = tempfile::tempdir().unwrap();
    let stale = tempfile::tempdir().unwrap();
    let locals = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let [local_a, local_b, local_c] = &locals;
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    let c = Catalog::open(vault.path(), &local_c.path().join("device.json")).unwrap();
    let b_id = b.device_id();
    let c_id = c.device_id();
    b.set_app_property("item", "before", Value::from(1), &[])
        .unwrap();
    c.set_app_property("item", "c_before", Value::from(1), &[])
        .unwrap();
    copy_tree(vault.path(), stale.path());

    a.retire_device(&b_id, true).unwrap();
    let a_retirement = a
        .events()
        .into_iter()
        .find(|event| event.kind == "device.retire" && event.entity == b_id)
        .unwrap();
    assert_eq!(a_retirement.sequence, 2);
    drop((b, c));

    let b_stale = Catalog::open(stale.path(), &local_b.path().join("device.json")).unwrap();
    let c_stale = Catalog::open(stale.path(), &local_c.path().join("device.json")).unwrap();
    b_stale.retire_device(&c_id, true).unwrap();
    let b_retirement = b_stale
        .events()
        .into_iter()
        .find(|event| event.kind == "device.retire" && event.entity == c_id)
        .unwrap();
    assert_eq!(b_retirement.sequence, 3);

    let checkpoint = c_stale.checkpoint_now().unwrap();
    let checkpoint_value: Value = serde_json::from_slice(
        &fs::read(
            stale
                .path()
                .join(CATALOG_DIR)
                .join(&c_id)
                .join(format!("checkpoint-{checkpoint}.json")),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(checkpoint_value["retirements"][c_id.as_str()], 2);
    assert!(
        checkpoint_value["vector_clock"]
            .get(a.device_id())
            .is_none()
    );
    c_stale
        .set_app_property("item", "later", Value::from(3), &[])
        .unwrap();
    let c_later = c_stale
        .events()
        .into_iter()
        .find(|event| {
            event.device_id == c_id
                && event.kind == "property.set"
                && event.payload["properties"][0]["key"] == "later"
        })
        .unwrap();
    assert!(c_later.sequence > 2);

    for device_id in [&b_id, &c_id] {
        let device_dir = Path::new(CATALOG_DIR).join(device_id);
        copy_tree(
            &stale.path().join(&device_dir),
            &vault.path().join(device_dir),
        );
    }

    a.refresh().unwrap();
    assert_eq!(
        a.app_property("item", "later").value,
        Some(Value::from(3)),
        "C's event survives B's post-cutoff retirement from the stale checkpoint"
    );
    let sync_state = a.sync_state();
    assert!(!sync_state.incomplete_devices.contains(&c_id));
    assert!(
        sync_state
            .diagnostics
            .as_deref()
            .unwrap_or_default()
            .iter()
            .any(|message| { message.contains("retirement") && message.contains(&b_id) })
    );
}

/// Two devices retire each other at sequence 2, and each has a later event.
fn write_mutual_retirements(vault: &Path) -> [&'static str; 2] {
    let a_id = "device-a";
    let b_id = "device-b";
    let mut a_retirement = test_event(a_id, 3);
    a_retirement.kind = "device.retire".into();
    a_retirement.entity = b_id.into();
    a_retirement.payload = serde_json::json!({"last_sequence": 2});
    let mut b_retirement = test_event(b_id, 3);
    b_retirement.kind = "device.retire".into();
    b_retirement.entity = a_id.into();
    b_retirement.payload = serde_json::json!({"last_sequence": 2});

    for (device_id, events) in [
        (
            a_id,
            vec![
                CatalogEvent {
                    event_id: None,
                    format_version: FORMAT_VERSION,
                    device_id: a_id.into(),
                    sequence: 1,
                    lamport: 1,
                    kind: "device.register".into(),
                    entity: a_id.into(),
                    payload: Value::Null,
                },
                test_event(a_id, 2),
                a_retirement,
                test_event(a_id, 4),
            ],
        ),
        (
            b_id,
            vec![
                CatalogEvent {
                    event_id: None,
                    format_version: FORMAT_VERSION,
                    device_id: b_id.into(),
                    sequence: 1,
                    lamport: 1,
                    kind: "device.register".into(),
                    entity: b_id.into(),
                    payload: Value::Null,
                },
                test_event(b_id, 2),
                b_retirement,
                test_event(b_id, 4),
            ],
        ),
    ] {
        for event in events {
            let path = event_path(vault, device_id, event.sequence);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, serde_json::to_vec(&event).unwrap()).unwrap();
        }
    }
    [a_id, b_id]
}

#[test]
#[ignore = "D119 and D138 do not define which causally unordered mutual retirement wins; clarify before defining its cutoff behavior."]
fn concurrent_mutual_retirements_preserve_events_until_the_rule_is_defined() {
    let vault = tempfile::tempdir().unwrap();
    let [a_id, b_id] = write_mutual_retirements(vault.path());

    let read = read_catalog(vault.path()).unwrap();
    assert!(read.events.iter().any(|event| {
        event.device_id == a_id && event.sequence == 2 && event.kind == "property.set"
    }));
    assert!(read.events.iter().any(|event| {
        event.device_id == b_id && event.sequence == 2 && event.kind == "property.set"
    }));
}

#[test]
fn concurrent_mutual_retirements_cut_off_both_devices() {
    let vault = tempfile::tempdir().unwrap();
    write_mutual_retirements(vault.path());

    let read = read_catalog(vault.path()).unwrap();
    assert!(read.events.iter().all(|event| event.sequence <= 2));
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(vault.path(), &local.path().join("device.json")).unwrap();
    let hash = catalog.checkpoint_now().unwrap();
    assert!(
        read_catalog(vault.path())
            .unwrap()
            .checkpoints
            .contains_key(&hash)
    );
}

#[test]
fn rejected_checkpoint_is_not_a_recovery_source_when_event_files_are_missing() {
    let vault = tempfile::tempdir().unwrap();
    let locals = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let [local_a, local_b, local_c] = &locals;
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    let c = Catalog::open(vault.path(), &local_c.path().join("device.json")).unwrap();
    let b_id = b.device_id();
    b.set_app_property("item", "status", Value::from(1), &[])
        .unwrap();

    let old_checkpoint = a.checkpoint_now().unwrap();
    b.acknowledge_checkpoint(&old_checkpoint).unwrap();
    c.acknowledge_checkpoint(&old_checkpoint).unwrap();
    assert!(
        !event_path(vault.path(), &b_id, 2).exists(),
        "the acknowledged checkpoint prunes B's value event"
    );

    // Only the record arrives, cutting B off before its value: the old checkpoint
    // covers what was never published.
    {
        let _operation = a.operation.lock().unwrap();
        a.append(
            "device.retire",
            &b_id,
            serde_json::json!({"last_sequence":1}),
        )
        .unwrap();
    }
    let read = read_catalog(vault.path()).unwrap();
    let sync_state = read.sync_state;
    assert!(!sync_state.incomplete_devices.contains(&b_id));
    let sync_json = serde_json::to_value(&sync_state).unwrap();
    assert!(
        sync_json["diagnostics"]
            .as_array()
            .is_some_and(|diagnostics| {
                diagnostics.iter().any(|diagnostic| {
                    diagnostic.as_str().is_some_and(|message| {
                        message.contains("retirement") && message.contains(&b_id)
                    })
                })
            })
    );
    assert!(
        !read.checkpoints.contains_key(&old_checkpoint),
        "the checkpoint missing the known retirement is rejected"
    );
    assert!(
        property_heads_from_events(&read.events, "item", "status").is_empty(),
        "a rejected checkpoint contributes none of its compacted state"
    );
}

#[test]
fn rejected_checkpoint_gaps_allow_local_writes_without_loading_snapshot_content() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let [a_id, b_id, c_id] = ["device-a", "device-b", "device-c"];
    let event =
        |device_id: &str, sequence: u64, kind: &str, entity: &str, payload: Value| CatalogEvent {
            event_id: None,
            format_version: FORMAT_VERSION,
            device_id: device_id.into(),
            sequence,
            lamport: sequence,
            kind: kind.into(),
            entity: entity.into(),
            payload,
        };
    let rejected_value = event(
        a_id,
        1,
        "property.set",
        "item",
        serde_json::json!({"properties":[{"key":"status","value":"Alpha","parents":[]}]}),
    );
    let rejected_retirement = event(
        b_id,
        2,
        "device.retire",
        c_id,
        serde_json::json!({"last_sequence":0}),
    );
    let checkpoint = CatalogCheckpoint {
        covered: Default::default(),
        format_version: FORMAT_VERSION,
        vector_clock: BTreeMap::from([(a_id.into(), 1), (b_id.into(), 2), (c_id.into(), 1)]),
        lamport: 2,
        retirements: BTreeMap::new(),
        state: vec![rejected_value, rejected_retirement.clone()],
    };
    let hash = checkpoint_hash(&checkpoint.vector_clock).unwrap();
    let checkpoint_path = vault
        .path()
        .join(CATALOG_DIR)
        .join(a_id)
        .join(format!("checkpoint-{hash}.json"));
    fs::create_dir_all(checkpoint_path.parent().unwrap()).unwrap();
    fs::write(&checkpoint_path, serde_json::to_vec(&checkpoint).unwrap()).unwrap();

    let known_retirement = event(
        b_id,
        1,
        "device.retire",
        c_id,
        serde_json::json!({"last_sequence":0}),
    );
    let known_retirement_path = event_path(vault.path(), b_id, 1);
    fs::create_dir_all(known_retirement_path.parent().unwrap()).unwrap();
    fs::write(
        &known_retirement_path,
        serde_json::to_vec(&known_retirement).unwrap(),
    )
    .unwrap();

    let read = read_catalog(vault.path()).unwrap();
    assert!(!read.checkpoints.contains_key(&hash));
    assert!(property_heads_from_events(&read.events, "item", "status").is_empty());
    assert!(!read.events.iter().any(|event| {
        event.device_id == rejected_retirement.device_id
            && event.sequence == rejected_retirement.sequence
    }));
    assert!(
        !read
            .sync_state
            .incomplete_devices
            .contains(&a_id.to_string())
    );
    let diagnostics = read.sync_state.diagnostics.as_deref().unwrap_or_default();
    assert!(
        diagnostics
            .iter()
            .any(|message| { message.contains("retirement") && message.contains(c_id) })
    );
    assert!(diagnostics.iter().any(|message| {
        message.contains("missing event file")
            && message.contains(a_id)
            && message.contains("sequence 1")
            && message.contains("not loaded")
    }));

    let state_path = local.path().join("device.json");
    fs::write(
        &state_path,
        serde_json::to_vec(&DeviceState {
            device_id: a_id.into(),
            last_sequence: 1,
        })
        .unwrap(),
    )
    .unwrap();
    let catalog = Catalog::open(vault.path(), &state_path).unwrap();
    assert_ne!(catalog.device_id(), a_id);
    let write = catalog.set_app_property("item", "next", Value::from(2), &[]);
    drop(catalog);
    let reopened = Catalog::open(vault.path(), &state_path).unwrap();
    let reopened_value = reopened.app_property("item", "next").value;
    assert_eq!(
        (write.is_ok(), reopened_value),
        (true, Some(Value::from(2))),
        "a rejected checkpoint gap must not block writes or load its snapshot content"
    );
}

/// Alpha writes a value, checkpoints and is acknowledged, so the value's event is pruned.
fn pruned_value(vault: &Path, state_path: &Path) -> Catalog {
    let catalog = Catalog::open(vault, state_path).unwrap();
    catalog
        .set_app_property("item", "status", Value::from(1), &[])
        .unwrap();
    catalog.checkpoint_now().unwrap();
    assert!(!event_path(vault, &catalog.device_id(), 2).exists());
    catalog
}

#[test]
fn retiring_a_device_keeps_values_already_pruned_into_a_checkpoint() {
    let vault = tempfile::tempdir().unwrap();
    let locals = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let [local_a, local_b, local_c] = &locals;
    let a = pruned_value(vault.path(), &local_a.path().join("device.json"));
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    b.set_app_property("entry", "status", Value::from(1), &[])
        .unwrap();

    a.retire_device(&b.device_id(), true).unwrap();

    let reader = Catalog::open(vault.path(), &local_c.path().join("device.json")).unwrap();
    for catalog in [&a, &reader] {
        assert_eq!(
            catalog.app_property("item", "status").value,
            Some(Value::from(1))
        );
    }
}

#[test]
fn a_restored_device_keeps_values_already_pruned_into_a_checkpoint() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let state_path = local.path().join("device.json");
    let a = pruned_value(vault.path(), &state_path);
    let mut state: DeviceState = serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
    state.last_sequence = 1;
    fs::write(&state_path, serde_json::to_vec(&state).unwrap()).unwrap();
    drop(a);

    let restored = Catalog::open(vault.path(), &state_path).unwrap();
    assert_ne!(restored.device_id(), state.device_id);
    restored.refresh().unwrap();
    assert_eq!(
        restored.app_property("item", "status").value,
        Some(Value::from(1))
    );
}

fn write_device_event(vault: &Path, event: CatalogEvent) {
    let path = event_path(vault, &event.device_id, event.sequence);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_vec(&event).unwrap()).unwrap();
}

#[test]
fn a_retirement_record_without_its_checkpoint_keeps_pruned_values() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let a = pruned_value(vault.path(), &local.path().join("device.json"));
    let old_id = a.device_id();
    let record = CatalogEvent {
        kind: "device.retire".into(),
        entity: "device-retired".into(),
        payload: serde_json::json!({"last_sequence":0}),
        ..test_event("device-other", 1)
    };
    write_device_event(vault.path(), record);

    a.refresh().unwrap();

    assert_eq!(a.device_id(), old_id);
    assert_eq!(a.app_property("item", "status").value, Some(Value::from(1)));
}

#[test]
fn a_write_after_a_rejected_checkpoint_gap_stays_visible_in_an_open_session() {
    let vault = tempfile::tempdir().unwrap();
    let locals = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let [local_a, local_b] = &locals;
    // The checkpoint covers this event, which the retirement below excludes.
    write_device_event(vault.path(), test_event("device-retired", 1));
    let a = pruned_value(vault.path(), &local_a.path().join("device.json"));
    let old_id = a.device_id();
    // Another device's retirement record arrives before any checkpoint that lists it.
    let record = CatalogEvent {
        kind: "device.retire".into(),
        entity: "device-retired".into(),
        payload: serde_json::json!({"last_sequence":0}),
        ..test_event("device-other", 1)
    };
    write_device_event(vault.path(), record);

    a.set_app_property("item", "next", Value::from(2), &[])
        .unwrap();

    assert_ne!(a.device_id(), old_id);
    let reader = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    assert_eq!(
        reader.app_property("item", "next").value,
        Some(Value::from(2))
    );
}

#[test]
fn concurrent_retirements_keep_values_already_pruned_into_a_checkpoint() {
    let vault = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let locals = [(); 5].map(|()| tempfile::tempdir().unwrap());
    let [local_a, local_b, local_c, local_d, local_reader] = &locals;
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let [b, c, d] = [local_b, local_c, local_d]
        .map(|local| Catalog::open(vault.path(), &local.path().join("device.json")).unwrap());
    a.set_app_property("item", "status", Value::from(1), &[])
        .unwrap();
    for catalog in [&b, &c, &d] {
        catalog
            .set_app_property("entry", &catalog.device_id(), Value::from(1), &[])
            .unwrap();
    }
    let hash = a.checkpoint_now().unwrap();
    for catalog in [&b, &c, &d] {
        catalog.acknowledge_checkpoint(&hash).unwrap();
    }
    a.refresh().unwrap();
    copy_tree(vault.path(), other.path());
    let b_elsewhere = Catalog::open(other.path(), &local_b.path().join("device.json")).unwrap();

    a.retire_device(&c.device_id(), true).unwrap();
    b_elsewhere.retire_device(&d.device_id(), true).unwrap();
    let b_dir = Path::new(CATALOG_DIR).join(b.device_id());
    copy_tree(&other.path().join(&b_dir), &vault.path().join(&b_dir));

    let reader = Catalog::open(vault.path(), &local_reader.path().join("device.json")).unwrap();
    assert_eq!(
        reader.app_property("item", "status").value,
        Some(Value::from(1))
    );
}

#[test]
fn d151_event_appends_wait_for_the_counter_lock_and_state_remains_readable() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let state_path = local.path().join("device.json");
    let catalog = Arc::new(Catalog::open(vault.path(), &state_path).unwrap());
    let held = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&state_path)
        .unwrap();
    let held = crate::lock::lock(held).unwrap();
    assert!(!fs::read(&state_path).unwrap().is_empty());
    let (writer_event_tx, writer_event_rx) = std::sync::mpsc::channel();
    *catalog.operation.blocked_test_event.lock().unwrap() = Some(writer_event_tx.clone());
    let writer = {
        let catalog = catalog.clone();
        std::thread::spawn(move || {
            let result = catalog
                .set_app_property("item", "status", Value::from(1), &[])
                .map(|_| ())
                .map_err(|error| error.to_string());
            let _ = writer_event_tx.send(CatalogOperationTestEvent::Finished(result));
        })
    };
    let first = writer_event_rx.recv().unwrap();
    let blocked = matches!(first, CatalogOperationTestEvent::LockBlocked);
    if blocked {
        drop(held);
        assert!(matches!(
            writer_event_rx.recv().unwrap(),
            CatalogOperationTestEvent::Finished(Ok(()))
        ));
    } else {
        drop(held);
        assert!(matches!(first, CatalogOperationTestEvent::Finished(Ok(()))));
    }
    writer.join().unwrap();
    assert!(blocked, "catalog writes must lock device.json itself");
    assert!(!local.path().join("device.json.lock").exists());

    let held = crate::lock::lock(
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(&state_path)
            .unwrap(),
    )
    .unwrap();
    let (second_tx, second_rx) = std::sync::mpsc::channel();
    *catalog.operation.blocked_test_event.lock().unwrap() = Some(second_tx.clone());
    let second_writer = {
        let catalog = catalog.clone();
        std::thread::spawn(move || {
            let result = catalog
                .set_app_property("item", "other", Value::from(2), &[])
                .map(|_| ())
                .map_err(|error| error.to_string());
            let _ = second_tx.send(CatalogOperationTestEvent::Finished(result));
        })
    };
    let first = second_rx.recv().unwrap();
    let second_blocked = matches!(first, CatalogOperationTestEvent::LockBlocked);
    if second_blocked {
        drop(held);
        assert!(matches!(
            second_rx.recv().unwrap(),
            CatalogOperationTestEvent::Finished(Ok(()))
        ));
    } else {
        drop(held);
        assert!(matches!(first, CatalogOperationTestEvent::Finished(Ok(()))));
    }
    second_writer.join().unwrap();
    assert!(
        second_blocked,
        "the counter lock must remain held through state replacement"
    );
}

#[test]
fn d151_device_state_replacement_publishes_a_new_complete_file() {
    let local = tempfile::tempdir().unwrap();
    let state_path = local.path().join("device.json");
    let alias_path = local.path().join("device-alias.json");
    let original = br#"{"device_id":"device-a","last_sequence":6,"local_counter":10}"#;
    let replacement = br#"{"device_id":"device-a","last_sequence":7,"local_counter":11}"#;
    fs::write(&state_path, original).unwrap();
    fs::hard_link(&state_path, &alias_path).unwrap();
    let operation = operation_lock(&state_path);
    let guard = operation.lock().unwrap();

    write_device_state(&state_path, replacement, &operation).unwrap();

    assert_eq!(fs::read(&alias_path).unwrap(), original);
    assert_eq!(fs::read(&state_path).unwrap(), replacement);
    serde_json::from_slice::<DeviceState>(&fs::read(&state_path).unwrap()).unwrap();
    assert!(matches!(
        crate::lock::try_lock(fs::File::open(&state_path).unwrap()),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    drop(guard);
    assert!(crate::lock::try_lock(fs::File::open(&state_path).unwrap()).is_ok());
}

#[test]
fn buffered_identity_mints_follow_appends_made_through_another_handle() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let state_path = local.path().join("device.json");
    let first = Catalog::open(vault.path(), &state_path).unwrap();
    let second = Catalog::open(vault.path(), &state_path).unwrap();
    first
        .mint_identities_buffered(&[BlockFingerprint::new(
            "Alpha.md",
            &[],
            "paragraph",
            "Alpha",
            0,
        )])
        .unwrap();
    second
        .set_app_property("item", "status", Value::from(1), &[])
        .unwrap();

    first.flush_identity_mints().unwrap();
}

#[test]
fn crlf_retirement_rejects_a_stale_checkpoint_and_preserves_unicode_value() {
    let vault = tempfile::tempdir().unwrap();
    let [a_id, b_id, c_id] = ["device-a", "device-b", "device-c"];
    let event =
        |device_id: &str, sequence: u64, kind: &str, entity: &str, payload: Value| CatalogEvent {
            event_id: None,
            format_version: FORMAT_VERSION,
            device_id: device_id.to_string(),
            sequence,
            lamport: sequence,
            kind: kind.to_string(),
            entity: entity.to_string(),
            payload,
        };
    let a_register = event(a_id, 1, "device.register", a_id, Value::Null);
    let retirement = event(
        a_id,
        2,
        "device.retire",
        b_id,
        serde_json::json!({"last_sequence":2}),
    );
    let b_register = event(b_id, 1, "device.register", b_id, Value::Null);
    let old_value = event(
        b_id,
        2,
        "property.set",
        "item",
        serde_json::json!({"properties":[{"key":"状態","value":"Alpha 🦊","parents":[]}]}),
    );
    let unpublished_value = event(
        b_id,
        3,
        "property.set",
        "item",
        serde_json::json!({"properties":[{"key":"状態","value":"stale 🛰","parents":["device-b:2"]}]}),
    );
    let c_register = event(c_id, 1, "device.register", c_id, Value::Null);
    let vector_clock = BTreeMap::from([
        (a_id.to_string(), a_register.sequence),
        (b_id.to_string(), unpublished_value.sequence),
        (c_id.to_string(), c_register.sequence),
    ]);
    let checkpoint = CatalogCheckpoint {
        covered: Default::default(),
        format_version: FORMAT_VERSION,
        vector_clock: vector_clock.clone(),
        lamport: unpublished_value.lamport,
        retirements: BTreeMap::new(),
        state: compact_checkpoint_state(&[
            a_register.clone(),
            b_register.clone(),
            old_value.clone(),
            unpublished_value.clone(),
            c_register.clone(),
        ])
        .unwrap(),
    };
    let hash = checkpoint_hash(&vector_clock).unwrap();
    let checkpoint_dir = vault.path().join(CATALOG_DIR).join(c_id);
    fs::create_dir_all(&checkpoint_dir).unwrap();
    fs::write(
        checkpoint_dir.join(format!("checkpoint-{hash}.json")),
        serde_json::to_vec(&checkpoint).unwrap(),
    )
    .unwrap();
    for record in [
        &a_register,
        &b_register,
        &old_value,
        &unpublished_value,
        &c_register,
    ] {
        let path = event_path(vault.path(), &record.device_id, record.sequence);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, serde_json::to_vec(record).unwrap()).unwrap();
    }
    let mut retirement_line = hashed_event_line(&retirement);
    retirement_line.pop();
    retirement_line.extend_from_slice(b"\r\n");
    let retirement_path = vault
        .path()
        .join(CATALOG_DIR)
        .join(a_id)
        .join("00000000000000000002.ndjson");
    fs::create_dir_all(retirement_path.parent().unwrap()).unwrap();
    fs::write(retirement_path, retirement_line).unwrap();

    let read = read_catalog(vault.path()).unwrap();
    assert!(!read.checkpoints.contains_key(&hash));
    let heads = property_heads_from_events(&read.events, "item", "状態");
    assert_eq!(heads.len(), 1);
    assert_eq!(
        property_payload_for(&heads[0], "状態").unwrap()["value"],
        "Alpha 🦊"
    );
    assert!(
        read.ignored_events.iter().any(|event| {
            event.device_id == b_id && event.sequence == unpublished_value.sequence
        })
    );
    assert!(
        !read
            .sync_state
            .incomplete_devices
            .contains(&c_id.to_string())
    );
    assert!(
        read.sync_state
            .diagnostics
            .as_deref()
            .unwrap_or_default()
            .iter()
            .any(|message| message.contains("retirement") && message.contains(b_id))
    );
}

#[test]
fn checkpoint_without_retirement_metadata_is_rejected_without_blocking_writes() {
    let vault = tempfile::tempdir().unwrap();
    let locals = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let [local_a, local_b, local_c] = &locals;
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    let c = Catalog::open(vault.path(), &local_c.path().join("device.json")).unwrap();
    let b_id = b.device_id();
    b.set_app_property("entry", "status", Value::from(1), &[])
        .unwrap();
    c.set_app_property("item", "status", Value::from(1), &[])
        .unwrap();
    let c_id = c.device_id();
    let hash = c.checkpoint_now().unwrap();
    a.retire_device(&b_id, true).unwrap();
    let path = vault
        .path()
        .join(CATALOG_DIR)
        .join(&c_id)
        .join(format!("checkpoint-{hash}.json"));
    let mut checkpoint: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    checkpoint.as_object_mut().unwrap().remove("retirements");
    fs::write(path, serde_json::to_vec(&checkpoint).unwrap()).unwrap();

    let read = read_catalog(vault.path()).unwrap();
    assert!(!read.checkpoints.contains_key(&hash));
    assert!(!read.sync_state.incomplete_devices.contains(&c_id));
    assert!(read.events.iter().any(|event| {
        event.kind == "property.set"
            && event.entity == "item"
            && event.payload["properties"][0]["key"] == "status"
            && event.payload["properties"][0]["value"] == 1
    }));
    assert!(
        read.sync_state
            .diagnostics
            .as_deref()
            .unwrap_or_default()
            .iter()
            .any(|message| message.contains("retirement") && message.contains(&b_id))
    );

    c.set_app_property("item", "next", Value::from(2), &[])
        .unwrap();
}

#[test]
fn rejected_incomparable_checkpoint_is_not_recovered_with_an_accepted_checkpoint() {
    let vault = tempfile::tempdir().unwrap();
    let [a_id, b_id, c_id, d_id] = ["device-a", "device-b", "device-c", "device-d"];
    let event =
        |device_id: &str, sequence: u64, kind: &str, entity: &str, payload: Value| CatalogEvent {
            event_id: None,
            format_version: FORMAT_VERSION,
            device_id: device_id.to_string(),
            sequence,
            lamport: sequence,
            kind: kind.to_string(),
            entity: entity.to_string(),
            payload,
        };
    let a_register = event(a_id, 1, "device.register", a_id, Value::Null);
    let retirement = event(
        a_id,
        2,
        "device.retire",
        d_id,
        serde_json::json!({"last_sequence":0}),
    );
    let accepted_value = event(
        c_id,
        1,
        "property.set",
        "entry",
        serde_json::json!({"properties":[{"key":"accepted","value":1,"parents":[]}]}),
    );
    let rejected_value = event(
        b_id,
        2,
        "property.set",
        "entry",
        serde_json::json!({"properties":[{"key":"rejected","value":2,"parents":[]}]}),
    );
    let accepted_clock = BTreeMap::from([(a_id.to_string(), 2), (c_id.to_string(), 1)]);
    let rejected_clock = BTreeMap::from([
        (a_id.to_string(), 1),
        (b_id.to_string(), 2),
        (d_id.to_string(), 1),
    ]);
    let accepted_hash = checkpoint_hash(&accepted_clock).unwrap();
    let rejected_hash = checkpoint_hash(&rejected_clock).unwrap();
    let accepted_checkpoint = CatalogCheckpoint {
        covered: Default::default(),
        format_version: FORMAT_VERSION,
        vector_clock: accepted_clock,
        lamport: 2,
        retirements: BTreeMap::from([(d_id.to_string(), 0)]),
        state: compact_checkpoint_state(&[a_register.clone(), retirement.clone(), accepted_value])
            .unwrap(),
    };
    let rejected_checkpoint = CatalogCheckpoint {
        covered: Default::default(),
        format_version: FORMAT_VERSION,
        vector_clock: rejected_clock,
        lamport: 2,
        retirements: BTreeMap::new(),
        state: compact_checkpoint_state(&[rejected_value]).unwrap(),
    };
    for (owner, hash, checkpoint) in [
        (c_id, accepted_hash, accepted_checkpoint),
        (b_id, rejected_hash, rejected_checkpoint),
    ] {
        let directory = vault.path().join(CATALOG_DIR).join(owner);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join(format!("checkpoint-{hash}.json")),
            serde_json::to_vec(&checkpoint).unwrap(),
        )
        .unwrap();
    }
    write_segment(vault.path(), a_id, 1, &[a_register, retirement]);

    let read = read_catalog(vault.path()).unwrap();
    let accepted_heads = property_heads_from_events(&read.events, "entry", "accepted");
    let rejected_heads = property_heads_from_events(&read.events, "entry", "rejected");
    assert_eq!(
        property_payload_for(&accepted_heads[0], "accepted").unwrap()["value"],
        1
    );
    assert!(rejected_heads.is_empty());
    assert!(
        read.sync_state
            .diagnostics
            .as_deref()
            .unwrap_or_default()
            .iter()
            .any(|message| message.contains("retirement") && message.contains(d_id))
    );
}

#[test]
fn accepted_checkpoint_ignores_a_conflicting_rejected_same_clock_variant() {
    let vault = tempfile::tempdir().unwrap();
    let [a_id, b_id, c_id, d_id] = ["device-a", "device-b", "device-c", "device-d"];
    let retirement = CatalogEvent {
        event_id: None,
        format_version: FORMAT_VERSION,
        device_id: a_id.into(),
        sequence: 1,
        lamport: 1,
        kind: "device.retire".into(),
        entity: d_id.into(),
        payload: serde_json::json!({"last_sequence":0}),
    };
    let value = |value| CatalogEvent {
        event_id: None,
        format_version: FORMAT_VERSION,
        device_id: b_id.into(),
        sequence: 1,
        lamport: 1,
        kind: "property.set".into(),
        entity: "entry".into(),
        payload: serde_json::json!({"properties":[{"key":"status","value":value,"parents":[]}]}),
    };
    let clock = BTreeMap::from([(a_id.to_string(), 1), (b_id.to_string(), 1)]);
    let hash = checkpoint_hash(&clock).unwrap();
    for (owner, checkpoint_retirements, property_value) in [
        (b_id, BTreeMap::from([(d_id.to_string(), 0)]), 1),
        (c_id, BTreeMap::new(), 2),
    ] {
        let checkpoint = CatalogCheckpoint {
            covered: Default::default(),
            format_version: FORMAT_VERSION,
            vector_clock: clock.clone(),
            lamport: 1,
            retirements: checkpoint_retirements,
            state: compact_checkpoint_state(&[value(property_value)]).unwrap(),
        };
        let directory = vault.path().join(CATALOG_DIR).join(owner);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join(format!("checkpoint-{hash}.json")),
            serde_json::to_vec(&checkpoint).unwrap(),
        )
        .unwrap();
    }
    write_segment(vault.path(), a_id, 1, &[retirement]);

    let read = read_catalog(vault.path()).unwrap();
    assert!(read.checkpoints.contains_key(&hash));
    let accepted = property_heads_from_events(&read.events, "entry", "status");
    assert_eq!(accepted.len(), 1);
    assert_eq!(
        property_payload_for(&accepted[0], "status").unwrap()["value"],
        1
    );
}

#[test]
fn incomparable_checkpoints_keep_covered_events_until_a_common_checkpoint_exists() {
    let vault = tempfile::tempdir().unwrap();
    let [a_id, b_id] = ["device-a", "device-b"];
    let event =
        |device_id: &str, sequence: u64, kind: &str, entity: &str, payload: Value| CatalogEvent {
            event_id: None,
            format_version: FORMAT_VERSION,
            device_id: device_id.to_string(),
            sequence,
            lamport: sequence,
            kind: kind.to_string(),
            entity: entity.to_string(),
            payload,
        };
    let a_register = event(a_id, 1, "device.register", a_id, Value::Null);
    let a_value = event(
        a_id,
        2,
        "property.set",
        "item-a",
        serde_json::json!({"properties":[{"key":"status","value":1,"parents":[]}]}),
    );
    let b_register = event(b_id, 1, "device.register", b_id, Value::Null);
    let b_value = event(
        b_id,
        2,
        "property.set",
        "item-b",
        serde_json::json!({"properties":[{"key":"status","value":2,"parents":[]}]}),
    );
    let a_clock = BTreeMap::from([(a_id.to_string(), 2)]);
    let b_clock = BTreeMap::from([(b_id.to_string(), 2)]);
    let a_hash = checkpoint_hash(&a_clock).unwrap();
    let b_hash = checkpoint_hash(&b_clock).unwrap();
    for (owner, clock, hash, state) in [
        (
            a_id,
            a_clock,
            a_hash.clone(),
            compact_checkpoint_state(&[a_register.clone(), a_value.clone()]).unwrap(),
        ),
        (
            b_id,
            b_clock,
            b_hash.clone(),
            compact_checkpoint_state(&[b_register.clone(), b_value.clone()]).unwrap(),
        ),
    ] {
        let checkpoint = CatalogCheckpoint {
            covered: Default::default(),
            format_version: FORMAT_VERSION,
            vector_clock: clock,
            lamport: 2,
            retirements: BTreeMap::new(),
            state,
        };
        let directory = vault.path().join(CATALOG_DIR).join(owner);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join(format!("checkpoint-{hash}.json")),
            serde_json::to_vec(&checkpoint).unwrap(),
        )
        .unwrap();
    }
    for record in [
        &a_register,
        &a_value,
        &b_register,
        &b_value,
        &event(
            a_id,
            3,
            "device.ack",
            &a_hash,
            serde_json::json!({"checkpoint":a_hash}),
        ),
        &event(
            a_id,
            4,
            "device.ack",
            &b_hash,
            serde_json::json!({"checkpoint":b_hash}),
        ),
        &event(
            b_id,
            3,
            "device.ack",
            &a_hash,
            serde_json::json!({"checkpoint":a_hash}),
        ),
        &event(
            b_id,
            4,
            "device.ack",
            &b_hash,
            serde_json::json!({"checkpoint":b_hash}),
        ),
    ] {
        fs::create_dir_all(
            event_path(vault.path(), &record.device_id, record.sequence)
                .parent()
                .unwrap(),
        )
        .unwrap();
        fs::write(
            event_path(vault.path(), &record.device_id, record.sequence),
            serde_json::to_vec(record).unwrap(),
        )
        .unwrap();
    }
    let local = tempfile::tempdir().unwrap();
    let state_path = local.path().join("device.json");
    fs::write(
        &state_path,
        serde_json::to_vec(&DeviceState {
            device_id: a_id.into(),
            last_sequence: 4,
        })
        .unwrap(),
    )
    .unwrap();
    let catalog = Catalog::open(vault.path(), &state_path).unwrap();

    catalog.prune_acked_events().unwrap();

    for device in [a_id, b_id] {
        assert!(event_path(vault.path(), device, 1).exists());
        assert!(event_path(vault.path(), device, 2).exists());
    }
}

#[test]
fn pruning_keeps_events_covered_by_an_incomparable_rejected_checkpoint() {
    let vault = tempfile::tempdir().unwrap();
    let [a_id, b_id, c_id] = ["device-a", "device-b", "device-c"];
    let event =
        |device_id: &str, sequence: u64, kind: &str, entity: &str, payload: Value| CatalogEvent {
            event_id: None,
            format_version: FORMAT_VERSION,
            device_id: device_id.to_string(),
            sequence,
            lamport: sequence,
            kind: kind.to_string(),
            entity: entity.to_string(),
            payload,
        };
    let a_register = event(a_id, 1, "device.register", a_id, Value::Null);
    let retirement = event(
        a_id,
        2,
        "device.retire",
        b_id,
        serde_json::json!({"last_sequence":0}),
    );
    let b_register = event(b_id, 1, "device.register", b_id, Value::Null);
    let c_register = event(c_id, 1, "device.register", c_id, Value::Null);
    let c_value = event(
        c_id,
        2,
        "property.set",
        "item",
        serde_json::json!({"properties":[{"key":"status","value":1,"parents":[]}]}),
    );
    let accepted_clock = BTreeMap::from([
        (a_id.to_string(), 2),
        (b_id.to_string(), 1),
        (c_id.to_string(), 2),
    ]);
    let accepted_hash = checkpoint_hash(&accepted_clock).unwrap();
    let stale_clock = BTreeMap::from([
        (a_id.to_string(), 1),
        (b_id.to_string(), 1),
        (c_id.to_string(), 3),
    ]);
    let stale_hash = checkpoint_hash(&stale_clock).unwrap();
    let a_ack = event(
        a_id,
        3,
        "device.ack",
        &accepted_hash,
        serde_json::json!({"checkpoint":accepted_hash}),
    );
    let c_ack = event(
        c_id,
        3,
        "device.ack",
        &accepted_hash,
        serde_json::json!({"checkpoint":accepted_hash}),
    );
    let accepted = CatalogCheckpoint {
        covered: Default::default(),
        format_version: FORMAT_VERSION,
        vector_clock: accepted_clock,
        lamport: 2,
        retirements: BTreeMap::from([(b_id.to_string(), 0)]),
        state: compact_checkpoint_state(&[
            a_register.clone(),
            retirement.clone(),
            b_register.clone(),
            c_register.clone(),
            c_value.clone(),
        ])
        .unwrap(),
    };
    let stale = CatalogCheckpoint {
        covered: Default::default(),
        format_version: FORMAT_VERSION,
        vector_clock: stale_clock,
        lamport: 3,
        retirements: BTreeMap::new(),
        state: compact_checkpoint_state(&[
            a_register.clone(),
            b_register.clone(),
            c_register.clone(),
            c_value.clone(),
            c_ack.clone(),
        ])
        .unwrap(),
    };
    for (owner, hash, checkpoint) in [
        (a_id, accepted_hash.as_str(), accepted),
        (b_id, stale_hash.as_str(), stale),
    ] {
        let directory = vault.path().join(CATALOG_DIR).join(owner);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join(format!("checkpoint-{hash}.json")),
            serde_json::to_vec(&checkpoint).unwrap(),
        )
        .unwrap();
    }
    for record in [
        &a_register,
        &retirement,
        &a_ack,
        &b_register,
        &c_register,
        &c_value,
        &c_ack,
    ] {
        let path = event_path(vault.path(), &record.device_id, record.sequence);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, serde_json::to_vec(record).unwrap()).unwrap();
    }
    let read = read_catalog(vault.path()).unwrap();
    assert!(read.checkpoints.contains_key(&accepted_hash));
    assert!(!read.checkpoints.contains_key(&stale_hash));
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::from_read(
        vault.path(),
        &local.path().join("device.json"),
        DeviceState {
            device_id: a_id.into(),
            last_sequence: 3,
        },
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

    catalog.prune_acked_events().unwrap();

    for (device, sequence) in [(a_id, 1), (a_id, 2), (b_id, 1), (c_id, 1), (c_id, 2)] {
        assert!(
            event_path(vault.path(), device, sequence).exists(),
            "event {device}:{sequence} is retained while the rejected checkpoint is incomparable"
        );
    }
}

#[test]
fn stale_checkpoint_is_rejected_when_retirement_follows_a_missing_event() {
    let vault = tempfile::tempdir().unwrap();
    let stale = tempfile::tempdir().unwrap();
    let locals = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let [local_a, local_b, local_c] = &locals;
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    let first = b
        .set_app_property("item", "status", Value::from(1), &[])
        .unwrap();
    let b_id = b.device_id();
    copy_tree(vault.path(), stale.path());

    a.set_app_property("owner", "status", Value::from(1), &[])
        .unwrap();
    // The record alone: a checkpoint listing it would carry it past the gap.
    {
        let _operation = a.operation.lock().unwrap();
        a.append(
            "device.retire",
            &b_id,
            serde_json::json!({"last_sequence":2}),
        )
        .unwrap();
    }
    let retirement = a
        .events()
        .into_iter()
        .find(|event| event.kind == "device.retire")
        .unwrap();
    assert!(retirement.sequence > 2);
    b.set_app_property("item", "status", Value::from(2), &first.heads)
        .unwrap();

    let b_dir = Path::new(CATALOG_DIR).join(&b_id);
    copy_tree(&vault.path().join(&b_dir), &stale.path().join(&b_dir));
    let c = Catalog::open(stale.path(), &local_c.path().join("device.json")).unwrap();
    let c_id = c.device_id();
    c.refresh().unwrap();
    let hash = c.checkpoint_now().unwrap();
    let c_dir = Path::new(CATALOG_DIR).join(&c_id);
    copy_tree(&stale.path().join(&c_dir), &vault.path().join(&c_dir));

    let missing_sequence = retirement.sequence - 1;
    fs::remove_file(event_path(vault.path(), &a.device_id(), missing_sequence)).unwrap();
    fs::remove_file(event_path(
        vault.path(),
        &a.device_id(),
        retirement.sequence,
    ))
    .unwrap();
    let mut retirement_line = hashed_event_line(&retirement);
    retirement_line.pop();
    retirement_line.extend_from_slice(b"\r\n");
    fs::write(
        vault
            .path()
            .join(CATALOG_DIR)
            .join(a.device_id())
            .join(format!("{:020}.ndjson", retirement.sequence)),
        retirement_line,
    )
    .unwrap();
    let local_reader = tempfile::tempdir().unwrap();
    let reader = Catalog::open(vault.path(), &local_reader.path().join("device.json")).unwrap();
    assert_eq!(
        reader.app_property("item", "status").value,
        Some(Value::from(1)),
        "a retirement record after a sequence gap still cuts off the stale value"
    );
    assert!(
        !reader.checkpoints.lock().unwrap().contains_key(&hash),
        "a checkpoint missing a retirement found beyond a sequence gap is rejected"
    );
    let hash = reader.checkpoint_now().unwrap();
    let checkpoint: Value = serde_json::from_slice(
        &fs::read(
            vault
                .path()
                .join(CATALOG_DIR)
                .join(reader.device_id())
                .join(format!("checkpoint-{hash}.json")),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(checkpoint["retirements"][b_id.as_str()], 2);
}

#[test]
fn same_clock_checkpoint_with_retirement_rejects_stale_variant() {
    let vault = tempfile::tempdir().unwrap();
    let [a_id, b_id, c_id] = ["device-a", "device-b", "device-c"];
    let mut vector_clock = BTreeMap::new();
    vector_clock.insert(a_id.to_string(), 1);
    vector_clock.insert(b_id.to_string(), 2);
    vector_clock.insert(c_id.to_string(), 1);
    let event =
        |device_id: &str, sequence: u64, kind: &str, entity: &str, payload: Value| CatalogEvent {
            event_id: None,
            format_version: FORMAT_VERSION,
            device_id: device_id.to_string(),
            sequence,
            lamport: sequence,
            kind: kind.to_string(),
            entity: entity.to_string(),
            payload,
        };
    let a_register = event(a_id, 1, "device.register", a_id, Value::Null);
    let b_register = event(b_id, 1, "device.register", b_id, Value::Null);
    let old_value = event(
        b_id,
        2,
        "property.set",
        "item",
        serde_json::json!({"properties":[{"key":"status","value":1,"parents":[]}]}),
    );
    let c_register = event(c_id, 1, "device.register", c_id, Value::Null);
    let retirement = event(
        a_id,
        3,
        "device.retire",
        b_id,
        serde_json::json!({"last_sequence":2}),
    );
    for record in [&a_register, &b_register, &old_value, &c_register] {
        fs::create_dir_all(vault.path().join(CATALOG_DIR).join(&record.device_id)).unwrap();
        fs::write(
            event_path(vault.path(), &record.device_id, record.sequence),
            serde_json::to_vec(record).unwrap(),
        )
        .unwrap();
    }
    write_segment(vault.path(), a_id, 3, std::slice::from_ref(&retirement));

    let old_state = compact_checkpoint_state(&[
        a_register.clone(),
        b_register.clone(),
        old_value.clone(),
        c_register.clone(),
    ])
    .unwrap();
    let retirement_state =
        compact_checkpoint_state(&[a_register, b_register, old_value, c_register, retirement])
            .unwrap();
    let stale_checkpoint = CatalogCheckpoint {
        covered: Default::default(),
        format_version: FORMAT_VERSION,
        vector_clock: vector_clock.clone(),
        lamport: 2,
        retirements: BTreeMap::new(),
        state: old_state,
    };
    let aware_checkpoint = CatalogCheckpoint {
        covered: Default::default(),
        format_version: FORMAT_VERSION,
        vector_clock: vector_clock.clone(),
        lamport: 3,
        retirements: BTreeMap::from([(b_id.to_string(), 2)]),
        state: retirement_state,
    };
    let hash = checkpoint_hash(&vector_clock).unwrap();
    for (device_id, checkpoint) in [(c_id, stale_checkpoint), (a_id, aware_checkpoint)] {
        let directory = vault.path().join(CATALOG_DIR).join(device_id);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join(format!("checkpoint-{hash}.json")),
            serde_json::to_vec(&checkpoint).unwrap(),
        )
        .unwrap();
    }

    let read = read_catalog(vault.path()).unwrap();
    let heads = property_heads_from_events(&read.events, "item", "status");
    assert_eq!(heads.len(), 1);
    assert_eq!(
        property_payload_for(&heads[0], "status").unwrap()["value"],
        1
    );
    assert_eq!(read.checkpoints[&hash].retirements.get(b_id), Some(&2));
    assert!(
        !read
            .sync_state
            .incomplete_devices
            .contains(&c_id.to_string())
    );
    assert!(
        read.sync_state
            .diagnostics
            .as_deref()
            .unwrap_or_default()
            .iter()
            .any(|message| { message.contains("retirement") && message.contains(b_id) })
    );
}

#[test]
fn retirement_record_covered_by_checkpoint_clock_rejects_stale_checkpoint() {
    let vault = tempfile::tempdir().unwrap();
    let [a_id, b_id, c_id] = ["device-a", "device-b", "device-c"];
    let event =
        |device_id: &str, sequence: u64, kind: &str, entity: &str, payload: Value| CatalogEvent {
            event_id: None,
            format_version: FORMAT_VERSION,
            device_id: device_id.to_string(),
            sequence,
            lamport: sequence,
            kind: kind.to_string(),
            entity: entity.to_string(),
            payload,
        };
    let a_register = event(a_id, 1, "device.register", a_id, Value::Null);
    let a_ack = event(a_id, 2, "device.ack", "checkpoint", Value::Null);
    let retirement = event(
        a_id,
        3,
        "device.retire",
        b_id,
        serde_json::json!({"last_sequence":2}),
    );
    let b_register = event(b_id, 1, "device.register", b_id, Value::Null);
    let old_value = event(
        b_id,
        2,
        "property.set",
        "item",
        serde_json::json!({"properties":[{"key":"status","value":1,"parents":[]}]}),
    );
    let post_retirement_value = event(
        b_id,
        3,
        "property.set",
        "item",
        serde_json::json!({"properties":[{"key":"status","value":2,"parents":["device-b:2"]}]}),
    );
    let c_register = event(c_id, 1, "device.register", c_id, Value::Null);
    let records = [
        &a_register,
        &a_ack,
        &retirement,
        &b_register,
        &old_value,
        &post_retirement_value,
        &c_register,
    ];
    for record in records {
        let path = event_path(vault.path(), &record.device_id, record.sequence);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, serde_json::to_vec(record).unwrap()).unwrap();
    }

    let vector_clock = BTreeMap::from([
        (a_id.to_string(), retirement.sequence),
        (b_id.to_string(), post_retirement_value.sequence),
        (c_id.to_string(), c_register.sequence),
    ]);
    let checkpoint = CatalogCheckpoint {
        covered: Default::default(),
        format_version: FORMAT_VERSION,
        vector_clock: vector_clock.clone(),
        lamport: post_retirement_value.lamport,
        retirements: BTreeMap::new(),
        state: compact_checkpoint_state(&[
            a_register,
            a_ack,
            b_register,
            old_value,
            post_retirement_value,
            c_register,
        ])
        .unwrap(),
    };
    let hash = checkpoint_hash(&vector_clock).unwrap();
    let directory = vault.path().join(CATALOG_DIR).join(c_id);
    fs::create_dir_all(&directory).unwrap();
    fs::write(
        directory.join(format!("checkpoint-{hash}.json")),
        serde_json::to_vec(&checkpoint).unwrap(),
    )
    .unwrap();

    let read = read_catalog(vault.path()).unwrap();
    let heads = property_heads_from_events(&read.events, "item", "status");
    assert_eq!(heads.len(), 1);
    assert_eq!(
        property_payload_for(&heads[0], "status").unwrap()["value"],
        1,
        "the retirement file cuts off the later value even when its sequence is covered"
    );
    assert!(!read.checkpoints.contains_key(&hash));
    assert!(
        !read
            .sync_state
            .incomplete_devices
            .contains(&c_id.to_string())
    );
    assert!(
        read.sync_state
            .diagnostics
            .as_deref()
            .unwrap_or_default()
            .iter()
            .any(|message| { message.contains("retirement") && message.contains(b_id) })
    );
}

#[test]
fn conflicting_checkpoints_missing_a_retirement_are_ignored_and_events_replayed() {
    let vault = tempfile::tempdir().unwrap();
    let [a_id, b_id, c_id] = ["device-a", "device-b", "device-c"];
    let event =
        |device_id: &str, sequence: u64, kind: &str, entity: &str, payload: Value| CatalogEvent {
            event_id: None,
            format_version: FORMAT_VERSION,
            device_id: device_id.to_string(),
            sequence,
            lamport: sequence,
            kind: kind.to_string(),
            entity: entity.to_string(),
            payload,
        };
    let a_register = event(a_id, 1, "device.register", a_id, Value::Null);
    let retirement = event(
        a_id,
        2,
        "device.retire",
        b_id,
        serde_json::json!({"last_sequence":2}),
    );
    let b_register = event(b_id, 1, "device.register", b_id, Value::Null);
    let old_value = event(
        b_id,
        2,
        "property.set",
        "item",
        serde_json::json!({"properties":[{"key":"status","value":1,"parents":[]}]}),
    );
    let post_retirement_value = event(
        b_id,
        3,
        "property.set",
        "item",
        serde_json::json!({"properties":[{"key":"status","value":2,"parents":["device-b:2"]}]}),
    );
    let c_register = event(c_id, 1, "device.register", c_id, Value::Null);
    for record in [
        &a_register,
        &retirement,
        &b_register,
        &old_value,
        &post_retirement_value,
        &c_register,
    ] {
        let path = event_path(vault.path(), &record.device_id, record.sequence);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, serde_json::to_vec(record).unwrap()).unwrap();
    }

    let vector_clock = BTreeMap::from([
        (a_id.to_string(), a_register.sequence),
        (b_id.to_string(), b_register.sequence),
        (c_id.to_string(), c_register.sequence),
    ]);
    let stale_state = compact_checkpoint_state(&[
        a_register.clone(),
        b_register.clone(),
        old_value.clone(),
        c_register.clone(),
    ])
    .unwrap();
    let differing_stale_state =
        compact_checkpoint_state(&[a_register, b_register, post_retirement_value, c_register])
            .unwrap();
    let stale = CatalogCheckpoint {
        covered: Default::default(),
        format_version: FORMAT_VERSION,
        vector_clock: vector_clock.clone(),
        lamport: 2,
        retirements: BTreeMap::new(),
        state: stale_state,
    };
    let differing_stale = CatalogCheckpoint {
        covered: Default::default(),
        format_version: FORMAT_VERSION,
        vector_clock: vector_clock.clone(),
        lamport: 3,
        retirements: BTreeMap::new(),
        state: differing_stale_state,
    };
    let hash = checkpoint_hash(&vector_clock).unwrap();
    for (device_id, checkpoint) in [(a_id, stale), (c_id, differing_stale)] {
        let directory = vault.path().join(CATALOG_DIR).join(device_id);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join(format!("checkpoint-{hash}.json")),
            serde_json::to_vec(&checkpoint).unwrap(),
        )
        .unwrap();
    }

    let read = read_catalog(vault.path()).unwrap();
    let heads = property_heads_from_events(&read.events, "item", "status");
    assert_eq!(heads.len(), 1);
    assert_eq!(
        property_payload_for(&heads[0], "status").unwrap()["value"],
        1,
        "the older value is replayed after both stale checkpoints are rejected"
    );
    assert!(!read.checkpoints.contains_key(&hash));
    assert!(
        !read
            .sync_state
            .incomplete_devices
            .contains(&a_id.to_string())
    );
    assert!(
        !read
            .sync_state
            .incomplete_devices
            .contains(&c_id.to_string())
    );
    for owner in [a_id, c_id] {
        assert!(
            read.sync_state
                .diagnostics
                .as_deref()
                .unwrap_or_default()
                .iter()
                .any(|message| { message.contains("retirement") && message.contains(owner) })
        );
    }
}

#[test]
fn racing_checkpoint_and_retirement_keep_the_retirement_cutoff() {
    let vault = tempfile::tempdir().unwrap();
    let local_a = tempfile::tempdir().unwrap();
    let local_b = tempfile::tempdir().unwrap();
    let a = std::sync::Arc::new(
        Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap(),
    );
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    b.set_app_property("item", "status", Value::from(1), &[])
        .unwrap();
    let b_id = b.device_id();
    let start = std::sync::Arc::new(std::sync::Barrier::new(3));

    let checkpoint_thread = {
        let a = a.clone();
        let start = start.clone();
        std::thread::spawn(move || {
            start.wait();
            a.checkpoint_now()
        })
    };
    let retirement_thread = {
        let a = a.clone();
        let start = start.clone();
        let b_id = b_id.clone();
        std::thread::spawn(move || {
            start.wait();
            a.retire_device(&b_id, true)
        })
    };
    start.wait();
    checkpoint_thread.join().unwrap().unwrap();
    retirement_thread.join().unwrap().unwrap();

    let read = read_catalog(vault.path()).unwrap();
    let cutoffs = retirement_cutoffs(&read.events);
    assert_eq!(cutoffs.get(&b_id), Some(&2));
    assert!(
        read.checkpoints
            .values()
            .all(|checkpoint| { checkpoint.retirements == cutoffs })
    );
    let local_reader = tempfile::tempdir().unwrap();
    assert_eq!(
        Catalog::open(vault.path(), &local_reader.path().join("device.json"),)
            .unwrap()
            .app_property("item", "status")
            .value,
        Some(Value::from(1))
    );
}

#[test]
fn a_retired_device_that_returns_reports_what_it_never_published() {
    let vault = tempfile::tempdir().unwrap();
    let local_a = tempfile::tempdir().unwrap();
    let local_b = tempfile::tempdir().unwrap();
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    let b_id = b.device_id();
    let first = b.set_app_property("note", "one", 1.into(), &[]).unwrap();
    a.refresh().unwrap();
    a.retire_device(&b_id, true).unwrap();

    // B was offline when it was retired and kept writing.
    b.set_app_property("note", "two", 2.into(), &[]).unwrap();
    a.refresh().unwrap();
    assert_eq!(a.app_property("note", "one").value, first.value);
    assert_eq!(
        a.app_property("note", "two").value,
        None,
        "events after the retirement are never applied"
    );
    assert!(a.sync_state().incomplete_devices.is_empty());

    drop(b);
    let returned = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    assert_ne!(returned.device_id(), b_id);
    assert_eq!(returned.app_property("note", "two").value, None);
    let reports = conflict_reports(local_b.path());
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].len(), 1);
    assert_eq!(reports[0][0].device_id, b_id);
    assert_eq!(reports[0][0].payload["properties"][0]["key"], "two");
}

fn retired_device_anchor_case(reindexed_elsewhere: bool, renamed: bool) {
    let old_vault = tempfile::tempdir().unwrap();
    let remote_vault = tempfile::tempdir().unwrap();
    let local_old = tempfile::tempdir().unwrap();
    let local_remote = tempfile::tempdir().unwrap();

    let source = "Alpha entry.\n";
    let analysis = crate::markdown::analyze(source);
    let fingerprint = crate::metadata::block_fingerprints("Alpha.md", source, &analysis)[0].clone();
    let anchor = crate::metadata::portable_anchor(&fingerprint, 0).unwrap();
    let anchor_path = if renamed { "Charlie.md" } else { "Alpha.md" };
    fs::write(
        old_vault.path().join(anchor_path),
        format!("Alpha entry. ^{anchor}\n"),
    )
    .unwrap();
    fs::write(old_vault.path().join("Bravo.md"), "Bravo entry.\n").unwrap();

    let old_state_path = local_old.path().join("device.json");
    let old = Catalog::open(old_vault.path(), &old_state_path).unwrap();
    let old_id = old.device_id();
    old.set_app_property("Alpha", "status", Value::from("Alpha"), &[])
        .unwrap();

    copy_tree(
        &old_vault.path().join(CATALOG_DIR),
        &remote_vault.path().join(CATALOG_DIR),
    );
    fs::copy(
        old_vault.path().join(anchor_path),
        remote_vault.path().join(anchor_path),
    )
    .unwrap();
    fs::copy(
        old_vault.path().join("Bravo.md"),
        remote_vault.path().join("Bravo.md"),
    )
    .unwrap();

    let remote = Catalog::open(
        remote_vault.path(),
        &local_remote.path().join("device.json"),
    )
    .unwrap();
    let existing_id = if reindexed_elsewhere {
        Some(remote.mint_identity(&fingerprint).unwrap())
    } else {
        None
    };
    remote.retire_device(&old_id, true).unwrap();

    // The retired device wrote these events while offline. The remote view has only
    // its registration, retirement record, and (optionally) a competing identity.
    let old_identity = old.mint_identity(&fingerprint).unwrap();
    let earlier = "earlier-id";
    old.add_alias(earlier, &old_identity).unwrap();
    let unanchored_source = "Bravo entry.\n";
    let unanchored_analysis = crate::markdown::analyze(unanchored_source);
    let unanchored_fingerprint =
        crate::metadata::block_fingerprints("Bravo.md", unanchored_source, &unanchored_analysis)[0]
            .clone();
    let unanchored_identity = old.mint_identity(&unanchored_fingerprint).unwrap();
    let stale_state = fs::read(&old_state_path).unwrap();

    copy_tree(
        &remote_vault.path().join(CATALOG_DIR),
        &old_vault.path().join(CATALOG_DIR),
    );
    drop(remote);
    drop(old);

    let returned = Catalog::open(old_vault.path(), &old_state_path).unwrap();
    let expected = existing_id.as_deref().unwrap_or(&old_identity);
    assert_eq!(
        returned.identity_for(&fingerprint).unwrap().as_deref(),
        Some(expected)
    );
    assert_eq!(returned.resolve_identity(earlier).unwrap(), expected);
    assert_ne!(
        returned.mint_identity(&unanchored_fingerprint).unwrap(),
        unanchored_identity,
        "unanchored unpublished identities remain only in the local report"
    );
    let restored_id = returned.device_id();
    drop(returned);

    // A crash after the reconciliation registration reached the synced catalog but
    // before local device state was replaced must reuse that registration on retry.
    fs::write(&old_state_path, stale_state).unwrap();
    let retried = Catalog::open(old_vault.path(), &old_state_path).unwrap();
    assert_eq!(retried.device_id(), restored_id);
    assert_eq!(
        retried
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| {
                event.kind == "device.register"
                    && event.payload.get("restored_from").and_then(Value::as_str)
                        == Some(old_id.as_str())
            })
            .count(),
        1
    );

    let reports = conflict_reports(local_old.path());
    assert_eq!(reports.len(), 1);
    assert!(reports[0].iter().any(|event| event.kind == "identity.mint"));
    assert!(reports[0].iter().any(|event| event.kind == "alias.add"));
    assert!(
        !old_vault
            .path()
            .join(CATALOG_DIR)
            .join("conflicts")
            .exists()
    );
}

#[test]
fn retired_device_reemits_anchored_identity_and_alias_history_to_local_report() {
    retired_device_anchor_case(false, false);
}

#[test]
fn retired_device_aliases_reemitted_identity_to_an_existing_identity() {
    retired_device_anchor_case(true, false);
}

#[test]
fn retired_device_reconciles_anchored_history_after_a_note_rename() {
    retired_device_anchor_case(false, true);
}

#[test]
fn retiring_a_silent_device_lets_covered_events_be_pruned() {
    let vault = tempfile::tempdir().unwrap();
    let local_a = tempfile::tempdir().unwrap();
    let local_b = tempfile::tempdir().unwrap();
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    a.set_app_property("note", "a", 1.into(), &[]).unwrap();
    b.set_app_property("note", "b", 1.into(), &[]).unwrap();
    let (a_id, b_id) = (a.device_id(), b.device_id());

    a.checkpoint_now().unwrap();
    assert!(
        event_path(vault.path(), &a_id, 1).is_file(),
        "B has not acknowledged the checkpoint, so nothing is pruned"
    );
    a.retire_device(&b_id, true).unwrap();
    assert!(!event_path(vault.path(), &a_id, 1).exists());
    assert!(!event_path(vault.path(), &b_id, 1).exists());
}

#[test]
fn a_schema_edit_made_after_syncing_descends_from_the_version_it_saw() {
    let vault = tempfile::tempdir().unwrap();
    let local_a = tempfile::tempdir().unwrap();
    let local_b = tempfile::tempdir().unwrap();
    let a = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    let b = Catalog::open(vault.path(), &local_b.path().join("device.json")).unwrap();
    let first = a
        .store_schema_version("fixture_schema", b"{\"v\":1}", &[])
        .unwrap();
    // B never wrote a version before, yet its edit continues A's line.
    let second = b
        .store_schema_version("fixture_schema", b"{\"v\":2}", &[])
        .unwrap();
    assert_eq!(
        b.schema_heads("fixture_schema"),
        std::slice::from_ref(&second)
    );
    assert_eq!(b.active_schema_hash("fixture_schema"), Some(second.clone()));
    assert!(
        b.events()
            .iter()
            .any(|e| e.kind == "schema.version"
                && e.payload["parents"] == serde_json::json!([first]))
    );

    // Two edits that both start from the second version are concurrent heads.
    let third = a
        .store_schema_version(
            "fixture_schema",
            b"{\"v\":3}",
            std::slice::from_ref(&second),
        )
        .unwrap();
    let fourth = b
        .store_schema_version(
            "fixture_schema",
            b"{\"v\":4}",
            std::slice::from_ref(&second),
        )
        .unwrap();
    let mut heads = b.schema_heads("fixture_schema");
    heads.sort();
    let mut expected = vec![third.clone(), fourth.clone()];
    expected.sort();
    assert_eq!(heads, expected);
    assert_eq!(
        b.active_schema_hash("fixture_schema"),
        expected.first().cloned()
    );
}

#[test]
fn keeping_one_branch_resolves_every_head_even_though_its_hash_is_known() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let a = Catalog::open(vault.path(), &local.path().join("device.json")).unwrap();
    let base = a
        .store_schema_version("fixture_schema", b"{\"v\":0}", &[])
        .unwrap();
    let left = a
        .store_schema_version("fixture_schema", b"{\"v\":1}", std::slice::from_ref(&base))
        .unwrap();
    let right = a
        .store_schema_version("fixture_schema", b"{\"v\":2}", std::slice::from_ref(&base))
        .unwrap();
    let mut heads = a.schema_heads("fixture_schema");
    heads.sort();
    let mut both = vec![left.clone(), right.clone()];
    both.sort();
    assert_eq!(heads, both);

    // A stale citation writes nothing.
    let stale = a
        .resolve_schema_version("fixture_schema", b"{\"v\":1}", std::slice::from_ref(&left))
        .unwrap();
    assert_eq!(
        stale,
        SchemaResolution::StaleHeads {
            heads: both.clone()
        }
    );
    assert_eq!(a.schema_heads("fixture_schema").len(), 2);

    // Keeping the left branch: its hash is already known, yet it must become the head.
    let resolved = a
        .resolve_schema_version("fixture_schema", b"{\"v\":1}", &both)
        .unwrap();
    assert_eq!(resolved, SchemaResolution::Resolved { hash: left.clone() });
    assert_eq!(a.schema_heads("fixture_schema"), vec![left.clone()]);
    assert_eq!(a.active_schema_hash("fixture_schema"), Some(left.clone()));

    // The next hand edit descends from the resolved head, not from the dropped branch.
    let next = a
        .store_schema_version("fixture_schema", b"{\"v\":3}", &[])
        .unwrap();
    assert_eq!(a.schema_heads("fixture_schema"), vec![next]);
}

#[test]
fn restoring_older_schema_content_can_be_recorded_as_the_new_head() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let a = Catalog::open(vault.path(), &local.path().join("device.json")).unwrap();
    let first = a
        .store_schema_version("fixture_schema", b"{\"v\":1}", &[])
        .unwrap();
    let second = a
        .store_schema_version("fixture_schema", b"{\"v\":2}", &[])
        .unwrap();
    // Observing the restored file does not guess: known content adds no version.
    assert_eq!(
        a.store_schema_version("fixture_schema", b"{\"v\":1}", &[])
            .unwrap(),
        first
    );
    assert_eq!(a.schema_heads("fixture_schema"), vec![second.clone()]);
    // Keeping it explicitly does.
    a.resolve_schema_version(
        "fixture_schema",
        b"{\"v\":1}",
        std::slice::from_ref(&second),
    )
    .unwrap();
    assert_eq!(a.schema_heads("fixture_schema"), vec![first.clone()]);
    assert_eq!(a.active_schema_hash("fixture_schema"), Some(first));
}

#[test]
fn two_schema_files_with_one_id_are_reported_and_not_recorded() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let dir = vault.path().join(".notes-app/schemas");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a.schema.json"), br#"{"$id":"shared","v":1}"#).unwrap();
    fs::write(dir.join("b.schema.json"), br#"{"$id":"shared","v":2}"#).unwrap();
    fs::write(dir.join("c.schema.json"), br#"{"$id":"solo"}"#).unwrap();
    let catalog = Catalog::open(vault.path(), &local.path().join("device.json")).unwrap();
    assert_eq!(catalog.observe_schema_versions().unwrap(), ["shared"]);
    assert!(catalog.schema_heads("shared").is_empty());
    assert_eq!(catalog.schema_heads("solo").len(), 1);
}

#[cfg(unix)]
#[test]
fn catalog_refuses_symlinked_app_data_directories() {
    use std::os::unix::fs::symlink;

    let vault = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), vault.path().join(".notes-app")).unwrap();
    assert!(Catalog::open(vault.path(), &outside.path().join("device.json")).is_err());
    assert!(fs::read_dir(outside.path()).unwrap().next().is_none());
}

// Segment writer (D40).

fn segmented(vault: &Path, local: &Path) -> Catalog {
    let mut catalog = Catalog::open(vault, &local.join("device.json")).unwrap();
    catalog.checkpoint_limits = (u64::MAX, u64::MAX);
    catalog.set_event_layout(EventLayout::Segments);
    catalog
}

fn append_events(catalog: &Catalog, count: u64, padding: usize) {
    let _operation = catalog.operation.lock().unwrap();
    for index in 0..count {
        catalog
            .append(
                "property.set",
                &format!("entity-{index}"),
                serde_json::json!({
                    "properties":[{"key":"key","value":index,"parents":[]}],
                    "padding":"x".repeat(padding)
                }),
            )
            .unwrap();
    }
}

fn event_files(vault: &Path, device: &str) -> Vec<String> {
    let mut names = fs::read_dir(vault.join(CATALOG_DIR).join(device))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| !name.starts_with("checkpoint-"))
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn segment_path(vault: &Path, device: &str, first: u64) -> PathBuf {
    vault
        .join(CATALOG_DIR)
        .join(device)
        .join(format!("{first:020}.ndjson"))
}

#[test]
fn segment_writer_appends_hashed_lines_and_rolls_over_every_500_events() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = segmented(vault.path(), local.path());
    // The first append also registers the device: 1,201 events in all.
    append_events(&catalog, 1_200, 0);
    let device = catalog.device_id();

    assert_eq!(
        event_files(vault.path(), &device),
        [
            "00000000000000000001.ndjson",
            "00000000000000000501.ndjson",
            "00000000000000001001.ndjson"
        ]
    );
    let first = fs::read(segment_path(vault.path(), &device, 1)).unwrap();
    assert_eq!(first.iter().filter(|byte| **byte == b'\n').count(), 500);
    let read = read_catalog(vault.path()).unwrap();
    assert_eq!(read.vector_clock.get(&device), Some(&1_201));
    assert!(read.sync_state.incomplete_devices.is_empty());
    assert_eq!(
        read.tail_stats.get(&device).copied(),
        catalog.tail_stats.lock().unwrap().get(&device).copied()
    );

    // A new session continues the active segment instead of starting another.
    drop(catalog);
    let reopened = segmented(vault.path(), local.path());
    assert_eq!(reopened.events().len(), 1_201);
    append_events(&reopened, 1, 0);
    assert_eq!(event_files(vault.path(), &device).len(), 3);
    let last = fs::read(segment_path(vault.path(), &device, 1_001)).unwrap();
    assert_eq!(last.iter().filter(|byte| **byte == b'\n').count(), 202);
}

#[test]
fn segment_writer_rolls_over_before_a_line_would_pass_one_mebibyte() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = segmented(vault.path(), local.path());
    append_events(&catalog, 100, 12_000);
    let device = catalog.device_id();

    let files = event_files(vault.path(), &device);
    assert!(files.len() >= 2, "{files:?}");
    for name in &files {
        let size = fs::metadata(vault.path().join(CATALOG_DIR).join(&device).join(name))
            .unwrap()
            .len();
        assert!(size <= SEGMENT_BYTE_LIMIT, "{name} is {size} bytes");
    }
    let read = read_catalog(vault.path()).unwrap();
    assert_eq!(read.vector_clock.get(&device), Some(&101));
    assert!(read.sync_state.incomplete_devices.is_empty());
}

#[test]
fn a_segment_append_that_stops_partway_is_taken_back() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = segmented(vault.path(), local.path());
    catalog
        .set_app_property("note", "one", 1.into(), &[])
        .unwrap();
    let device = catalog.device_id();
    let path = segment_path(vault.path(), &device, 1);
    let before = fs::read(&path).unwrap();

    TRUNCATE_NEXT_WRITE.set(true);
    assert!(
        catalog
            .set_app_property("note", "two", 2.into(), &[])
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    catalog.refresh().unwrap();
    assert!(catalog.sync_state().incomplete_devices.is_empty());
    catalog
        .set_app_property("note", "two", 2.into(), &[])
        .unwrap();
    assert_eq!(event_files(vault.path(), &device).len(), 1);
    assert_eq!(
        catalog.app_property("note", "two").value,
        Some(Value::from(2))
    );
}

#[test]
fn opening_drops_an_unterminated_line_a_crash_left_in_the_local_segment() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = segmented(vault.path(), local.path());
    catalog
        .set_app_property("note", "one", 1.into(), &[])
        .unwrap();
    let device = catalog.device_id();
    drop(catalog);
    let path = segment_path(vault.path(), &device, 1);
    let complete = fs::read(&path).unwrap();
    let mut torn = complete.clone();
    torn.extend_from_slice(br#"{"format_version":1,"device_id":"#);
    fs::write(&path, &torn).unwrap();

    let reopened = segmented(vault.path(), local.path());
    assert_eq!(fs::read(&path).unwrap(), complete);
    assert!(reopened.sync_state().incomplete_devices.is_empty());
    reopened
        .set_app_property("note", "two", 2.into(), &[])
        .unwrap();
    let read = read_catalog(vault.path()).unwrap();
    assert!(read.sync_state.incomplete_devices.is_empty());
    assert_eq!(read.vector_clock.get(&device), Some(&3));
}

#[test]
fn opening_removes_a_local_segment_holding_only_a_torn_line() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = segmented(vault.path(), local.path());
    append_events(&catalog, 499, 0);
    let device = catalog.device_id();
    drop(catalog);
    // The 501st event would have started the second segment.
    let torn = segment_path(vault.path(), &device, 501);
    fs::write(&torn, br#"{"format_version":1"#).unwrap();

    let reopened = segmented(vault.path(), local.path());
    assert!(!torn.exists());
    assert!(reopened.sync_state().incomplete_devices.is_empty());
    append_events(&reopened, 1, 0);
    assert!(torn.is_file());
    assert_eq!(
        read_catalog(vault.path())
            .unwrap()
            .vector_clock
            .get(&device),
        Some(&501)
    );
}

#[test]
fn opening_adopts_a_whole_segment_line_whose_state_write_was_lost() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = segmented(vault.path(), local.path());
    append_events(&catalog, 2, 0);
    let device = catalog.device_id();
    drop(catalog);
    // The line reached disk; the process stopped before the device state was replaced.
    let mut lost = test_event(&device, 4);
    lost.lamport = 4;
    let path = segment_path(vault.path(), &device, 1);
    let mut bytes = fs::read(&path).unwrap();
    bytes.extend(hashed_event_line(&lost));
    fs::write(&path, bytes).unwrap();

    let reopened = segmented(vault.path(), local.path());
    append_events(&reopened, 1, 0);
    let read = read_catalog(vault.path()).unwrap();
    assert!(read.sync_state.incomplete_devices.is_empty());
    assert_eq!(read.vector_clock.get(&device), Some(&5));
    assert_eq!(event_files(vault.path(), &device).len(), 1);
}

#[test]
fn switching_layouts_keeps_one_contiguous_sequence() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = segmented(vault.path(), local.path());
    append_events(&catalog, 2, 0);
    catalog.set_event_layout(EventLayout::PerEvent);
    append_events(&catalog, 1, 0);
    catalog.set_event_layout(EventLayout::Segments);
    append_events(&catalog, 2, 0);
    let device = catalog.device_id();

    // a one-event file is named by its sequence and then its random ID
    let mut names = event_files(vault.path(), &device);
    assert!(event_id_in_name(Path::new(&names[1])).is_some());
    names[1] = format!("{}.json", &names[1][..20]);
    assert_eq!(
        names,
        [
            "00000000000000000001.ndjson",
            "00000000000000000004.json",
            "00000000000000000005.ndjson"
        ]
    );
    let read = read_catalog(vault.path()).unwrap();
    assert_eq!(read.vector_clock.get(&device), Some(&6));
    assert!(read.sync_state.incomplete_devices.is_empty());
}

#[test]
fn pruning_removes_closed_segments_a_checkpoint_covers_and_keeps_active_ones() {
    let vault = tempfile::tempdir().unwrap();
    let local_a = tempfile::tempdir().unwrap();
    let local_b = tempfile::tempdir().unwrap();
    let a = segmented(vault.path(), local_a.path());
    let b = segmented(vault.path(), local_b.path());
    append_events(&a, 1_000, 0);
    b.set_app_property("note-b", "field_number", Value::from(5), &[])
        .unwrap();
    a.set_app_property("note-a", "field_number", Value::from(4), &[])
        .unwrap();
    let a_device = a.device_id();
    let b_device = b.device_id();

    a.checkpoint_now().unwrap();
    b.refresh().unwrap();
    // Both of A's closed segments were covered; each device's latest segment stays,
    // because that device may still append to it.
    assert!(!segment_path(vault.path(), &a_device, 1).exists());
    assert!(!segment_path(vault.path(), &a_device, 501).exists());
    assert!(segment_path(vault.path(), &a_device, 1_001).is_file());
    assert!(segment_path(vault.path(), &b_device, 1).is_file());

    let heads = a.app_property("note-a", "field_number").heads;
    a.set_app_property("note-a", "field_number", Value::from(6), &heads)
        .unwrap();
    let reopened = Catalog::open(vault.path(), &local_a.path().join("device.json")).unwrap();
    reopened.refresh().unwrap();
    assert!(reopened.sync_state().incomplete_devices.is_empty());
    assert_eq!(
        reopened.app_property("note-a", "field_number").value,
        Some(Value::from(6))
    );
    assert_eq!(
        reopened.app_property("note-b", "field_number").value,
        Some(Value::from(5))
    );
}

#[test]
fn a_vault_inside_a_declared_sync_root_keeps_one_file_per_event() {
    let vault = tempfile::tempdir().unwrap();
    assert_eq!(
        EventLayout::for_vault(vault.path(), &[vault.path().to_path_buf()]),
        EventLayout::PerEvent
    );
    if crate::storage::sync_root_for(vault.path(), &[]).is_none() {
        assert_eq!(
            EventLayout::for_vault(vault.path(), &[]),
            EventLayout::Segments
        );
    }
}

#[test]
fn an_old_orphan_record_removes_no_binding_and_only_decides_between_two() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(vault.path(), &local.path().join("device.json")).unwrap();
    let source = "entry\n";
    let fingerprint =
        crate::metadata::block_fingerprints("A.md", source, &crate::markdown::analyze(source))[0]
            .clone();
    let old = catalog.mint_identity(&fingerprint).unwrap();
    let value: Value = serde_json::from_str(&fingerprint.key().unwrap()).unwrap();
    let append = |kind: &str, entity: &str, payload: Value| {
        let _writer = catalog.operation.lock().unwrap();
        catalog.append(kind, entity, payload).unwrap();
    };
    append(
        "identity.orphan",
        &old,
        serde_json::json!({ "fingerprint": value }),
    );
    catalog.refresh().unwrap();
    assert_eq!(
        catalog.identity_for(&fingerprint).unwrap(),
        Some(old.clone())
    );

    // With a second ID on the same text, the record still says which one is stale.
    append(
        "identity.mint",
        "blocks",
        serde_json::json!({"identities":[{"block_id":"other:1","fingerprint":value}]}),
    );
    catalog.refresh().unwrap();
    assert_eq!(
        catalog.identity_for(&fingerprint).unwrap(),
        Some("other:1".to_string())
    );
}

#[test]
fn a_new_id_is_random_and_names_no_device() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let state = local.path().join("device.json");
    let catalog = Catalog::open(vault.path(), &state).unwrap();
    let source = "entry\n";
    let fingerprint =
        crate::metadata::block_fingerprints("A.md", source, &crate::markdown::analyze(source))[0]
            .clone();
    let block = catalog.mint_identity(&fingerprint).unwrap();
    let note = catalog.ensure_note_identity("A.md").unwrap();
    let batch = catalog.ensure_note_identities(&["B.md".into()]).unwrap();
    for id in [&block, &note, &batch["B.md"]] {
        assert_eq!(
            uuid::Uuid::parse_str(id).map(|id| id.get_version_num()),
            Ok(4),
            "{id}"
        );
    }
}

/// Two writers that share one device ID, as after a copied state file, each append the
/// same sequence. Returns the vault holding both files, the device and the two entities.
fn forked_vault() -> (tempfile::TempDir, String) {
    let one = tempfile::tempdir().unwrap();
    let two = tempfile::tempdir().unwrap();
    let first = open(&one);
    first
        .set_app_property("base", "mark", "base".into(), &[])
        .unwrap();
    let device = first.device_id();
    drop(first);
    let events = |dir: &tempfile::TempDir| dir.path().join(CATALOG_DIR).join(&device);
    fs::create_dir_all(events(&two)).unwrap();
    fs::create_dir_all(two.path().join("local")).unwrap();
    for file in fs::read_dir(events(&one)).unwrap().map(|e| e.unwrap()) {
        fs::copy(file.path(), events(&two).join(file.file_name())).unwrap();
    }
    fs::copy(
        one.path().join("local/device.json"),
        two.path().join("local/device.json"),
    )
    .unwrap();
    for (dir, entity) in [(&one, "left"), (&two, "right")] {
        open(dir)
            .set_app_property(entity, "mark", entity.into(), &[])
            .unwrap();
    }
    for file in fs::read_dir(events(&two)).unwrap().map(|e| e.unwrap()) {
        let to = events(&one).join(file.file_name());
        if !to.exists() {
            fs::copy(file.path(), to).unwrap();
        }
    }
    (one, device)
}

#[test]
fn two_events_with_one_sequence_both_apply_and_are_reported() {
    let (vault, device) = forked_vault();
    let local = tempfile::tempdir().unwrap();
    let reader = Catalog::open(vault.path(), &local.path().join("device.json")).unwrap();
    for entity in ["left", "right"] {
        assert_eq!(
            reader.app_property(entity, "mark").value,
            Some(entity.into())
        );
    }
    let state = reader.sync_state();
    assert!(state.incomplete_devices.is_empty(), "{state:?}");
    assert!(
        state
            .diagnostics
            .unwrap()
            .iter()
            .any(|diagnostic| diagnostic.contains(&device) && diagnostic.contains("sequence")),
    );
}

#[test]
fn a_duplicated_event_file_applies_once() {
    let vault = tempfile::tempdir().unwrap();
    let catalog = open(&vault);
    catalog
        .set_app_property("item", "mark", "one".into(), &[])
        .unwrap();
    let folder = vault.path().join(CATALOG_DIR).join(catalog.device_id());
    for file in fs::read_dir(&folder).unwrap().map(|e| e.unwrap()) {
        let name = file.file_name().to_string_lossy().into_owned();
        let copy = name.replace(".json", "-copy.json");
        fs::copy(file.path(), folder.join(copy)).unwrap();
    }
    drop(catalog);
    let catalog = open(&vault);
    assert_eq!(catalog.app_property("item", "mark").heads.len(), 1);
    assert!(catalog.sync_state().incomplete_devices.is_empty());
    let diagnostics = catalog.sync_state().diagnostics.unwrap();
    assert!(
        diagnostics.iter().all(|line| line.contains("stored twice")) && !diagnostics.is_empty(),
        "{diagnostics:?}"
    );
}

#[test]
fn a_fork_no_checkpoint_covers_is_still_read_and_kept() {
    let (vault, device) = forked_vault();
    let folder = vault.path().join(CATALOG_DIR).join(&device);
    let late: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|path| fs::read_to_string(path).unwrap().contains("\"right\""))
        .collect();
    assert_eq!(late.len(), 1);
    let held = tempfile::tempdir().unwrap();
    let held_file = held.path().join("late.json");
    fs::rename(&late[0], &held_file).unwrap();

    // a checkpoint covers the sequence before the second file of it arrives
    let local = tempfile::tempdir().unwrap();
    let state = local.path().join("device.json");
    let mut reader = Catalog::open(vault.path(), &state).unwrap();
    reader.checkpoint_limits = (1, u64::MAX);
    reader
        .set_app_property("other", "mark", "x".into(), &[])
        .unwrap();
    drop(reader);
    fs::rename(&held_file, &late[0]).unwrap();

    let reader = Catalog::open(vault.path(), &state).unwrap();
    for entity in ["left", "right"] {
        assert_eq!(
            reader.app_property(entity, "mark").value,
            Some(entity.into())
        );
    }
    assert!(late[0].exists(), "an uncovered event is not pruned");
}

#[test]
fn a_torn_device_state_is_set_aside_and_loses_no_event() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let state = local.path().join("device.json");
    let catalog = Catalog::open(vault.path(), &state).unwrap();
    catalog
        .set_app_property("item", "mark", "kept".into(), &[])
        .unwrap();
    let old = catalog.device_id();
    drop(catalog);
    fs::write(&state, b"{\"device_id\":\"").unwrap();

    let catalog = Catalog::open(vault.path(), &state).unwrap();
    assert_ne!(catalog.device_id(), old);
    assert_eq!(
        catalog.app_property("item", "mark").value,
        Some("kept".into())
    );
    assert!(
        fs::read_dir(local.path())
            .unwrap()
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().contains(".torn-")),
        "the torn file is kept beside the new one"
    );
    let diagnostics = catalog.sync_state().diagnostics.unwrap();
    assert!(
        diagnostics.iter().any(|line| line.contains("state file")),
        "{diagnostics:?}"
    );
}

#[test]
fn a_copied_device_folder_takes_a_new_id() {
    let vault = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let copy = tempfile::tempdir().unwrap();
    let state = local.path().join("device.json");
    let catalog = Catalog::open(vault.path(), &state).unwrap();
    catalog
        .set_app_property("item", "mark", "kept".into(), &[])
        .unwrap();
    let original = catalog.device_id();
    drop(catalog);
    for file in fs::read_dir(local.path()).unwrap().flatten() {
        fs::copy(file.path(), copy.path().join(file.file_name())).unwrap();
    }

    let copied = Catalog::open(vault.path(), &copy.path().join("device.json")).unwrap();
    assert_ne!(copied.device_id(), original);
    assert!(copied.devices().iter().all(|device| !device.retired));
    let copied_id = copied.device_id();
    drop(copied);
    let again = Catalog::open(vault.path(), &copy.path().join("device.json")).unwrap();
    assert_eq!(again.device_id(), copied_id);
    drop(again);
    let kept = Catalog::open(vault.path(), &state).unwrap();
    assert_eq!(kept.device_id(), original);
}

#[test]
fn a_device_that_finds_its_own_events_forked_takes_a_new_id() {
    let (vault, device) = forked_vault();
    let local = tempfile::tempdir().unwrap();
    let state = local.path().join("device.json");
    fs::write(
        &state,
        serde_json::to_vec(&serde_json::json!({"device_id":device,"last_sequence":99})).unwrap(),
    )
    .unwrap();
    let catalog = Catalog::open(vault.path(), &state).unwrap();
    assert_ne!(catalog.device_id(), device);
    assert!(catalog.devices().iter().all(|device| !device.retired));
}

#[test]
fn an_id_holding_a_pipe_is_refused_from_a_write_and_from_sync() {
    let vault = tempfile::tempdir().unwrap();
    let catalog = open(&vault);
    assert!(
        catalog
            .set_app_property("a|b", "mark", "x".into(), &[])
            .is_err()
    );
    assert!(catalog.add_alias("a|b", "canonical").is_err());
    assert!(catalog.add_alias("alias", "a|b").is_err());

    // the same from another device's files; a path may hold a pipe
    let fingerprint = fingerprint("entry");
    let value: Value = serde_json::from_str(&fingerprint.key().unwrap()).unwrap();
    write_device_event(
        vault.path(),
        CatalogEvent {
            kind: "identity.mint".into(),
            entity: "blocks".into(),
            payload: serde_json::json!({"identities":[{"block_id":"x|y","fingerprint":value}]}),
            ..test_event("other", 1)
        },
    );
    write_device_event(
        vault.path(),
        CatalogEvent {
            kind: "note.identity.mint".into(),
            entity: "A|B.md".into(),
            payload: serde_json::json!({"note_id":"note-1"}),
            ..test_event("other", 2)
        },
    );
    catalog.refresh().unwrap();
    assert_eq!(catalog.identity_for(&fingerprint).unwrap(), None);
    assert_eq!(
        catalog.note_identity_for_path("A|B.md").unwrap().id,
        "note-1"
    );
    let state = catalog.sync_state();
    assert!(state.incomplete_devices.is_empty(), "{state:?}");
    assert!(
        state
            .diagnostics
            .unwrap()
            .iter()
            .any(|line| line.contains('|'))
    );
}

#[test]
fn the_catalog_is_read_again_only_when_its_files_change() {
    let vault = tempfile::tempdir().unwrap();
    let one = tempfile::tempdir().unwrap();
    let two = tempfile::tempdir().unwrap();
    let here = Catalog::open(vault.path(), &one.path().join("device.json")).unwrap();
    for layout in [EventLayout::PerEvent, EventLayout::Segments] {
        here.set_event_layout(layout);
        here.ensure_note_identity("a.md").unwrap();
        here.refresh().unwrap();
        let read = here.reads();
        let id = here.ensure_note_identity("a.md").unwrap();
        here.ensure_note_identity(&format!("{layout:?}.md"))
            .unwrap();
        here.set_app_property(&id, "mark", "x".into(), &[]).ok();
        here.refresh().unwrap();
        assert_eq!(here.reads(), read, "its own writes need no reread");

        let there = Catalog::open(vault.path(), &two.path().join("device.json")).unwrap();
        there.set_event_layout(layout);
        let other = there
            .ensure_note_identity(&format!("there-{layout:?}.md"))
            .unwrap();
        here.refresh().unwrap();
        assert_eq!(here.reads(), read + 1);
        assert_eq!(
            here.note_identity_for_path(&format!("there-{layout:?}.md"))
                .unwrap()
                .id,
            other
        );
    }
}

#[test]
fn ids_minted_as_device_and_counter_are_read_beside_new_ones() {
    let dir = tempfile::tempdir().unwrap();
    let earlier = fingerprint("alpha");
    let catalog = open(&dir);
    {
        let _writer = catalog.operation.lock().unwrap();
        catalog
            .append(
                "identity.mint",
                "blocks",
                serde_json::json!({"identities":[{"block_id":"desk:12","fingerprint":earlier}]}),
            )
            .unwrap();
    }
    drop(catalog);

    // A rebuilt index asks for a block by path, heading, text and rank.
    let catalog = open(&dir);
    assert_eq!(catalog.mint_identity(&earlier).unwrap(), "desk:12");
    let new = catalog.mint_identity(&fingerprint("bravo")).unwrap();
    assert_eq!(uuid::Uuid::parse_str(&new).unwrap().get_version_num(), 4);
    catalog
        .set_app_property("desk:12", "status", Value::from("ready"), &[])
        .unwrap();
    drop(catalog);

    let catalog = open(&dir);
    assert_eq!(
        catalog.identity_for(&earlier).unwrap().as_deref(),
        Some("desk:12")
    );
    assert_eq!(
        catalog.identity_for(&fingerprint("bravo")).unwrap(),
        Some(new)
    );
    assert_eq!(
        catalog.app_property("desk:12", "status").value,
        Some(Value::from("ready"))
    );
}

#[test]
fn two_writers_can_make_the_same_app_folder_at_once() {
    let folder = Path::new(".notes-app/schemas/.versions");
    for _ in 0..200 {
        let root = tempfile::tempdir().unwrap();
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    start.wait();
                    ensure_vault_dir(root.path(), folder).unwrap();
                });
            }
        });
        assert!(root.path().join(folder).is_dir());
    }
}
