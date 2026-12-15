//! App property values as events: payloads, parents and heads; restore reports.

use super::*;

pub(super) fn property_payload_for<'a>(event: &'a CatalogEvent, key: &str) -> Option<&'a Value> {
    if event.kind == "property.set" {
        event
            .payload
            .get("properties")?
            .as_array()?
            .iter()
            .find(|property| property.get("key").and_then(Value::as_str) == Some(key))
    } else if event.payload.get("key").and_then(Value::as_str) == Some(key) {
        Some(&event.payload)
    } else {
        None
    }
}

pub(super) fn property_value(property: &Value) -> Option<Value> {
    if property.get("remove") == Some(&Value::Bool(true)) {
        None
    } else if property.get("unset") == Some(&Value::Bool(true)) {
        Some(serde_json::json!({"unset":true}))
    } else {
        property.get("value").cloned()
    }
}

pub(super) fn property_set_entry(key: &str, value: &Value, heads: &[String]) -> Value {
    let mut property = serde_json::json!({"key":key,"heads":heads});
    if value
        .as_object()
        .is_some_and(|object| object.len() == 1 && object.get("unset") == Some(&Value::Bool(true)))
    {
        property["unset"] = Value::Bool(true);
    } else if value
        .as_object()
        .is_some_and(|object| object.len() == 1 && object.get("remove") == Some(&Value::Bool(true)))
    {
        property["remove"] = Value::Bool(true);
    } else {
        property["value"] = value.clone();
        property["value_type"] =
            serde_json::to_value(crate::value_type::property_type(value)).unwrap();
    }
    property
}

pub(super) fn property_payload_for_mut<'a>(
    event: &'a mut CatalogEvent,
    key: &str,
) -> Option<&'a mut Value> {
    if event.kind == "property.set" {
        event
            .payload
            .get_mut("properties")?
            .as_array_mut()?
            .iter_mut()
            .find(|property| property.get("key").and_then(Value::as_str) == Some(key))
    } else if event.payload.get("key").and_then(Value::as_str) == Some(key) {
        Some(&mut event.payload)
    } else {
        None
    }
}

/// The event IDs one property write superseded, including legacy and compacted ancestry.
pub(super) fn property_parents(property: &Value) -> impl Iterator<Item = &str> {
    property
        .get("heads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .chain(
            property
                .get("parents")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        )
        .chain(
            property
                .get("resolves")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        )
}

pub(super) fn property_keys_in_event(event: &CatalogEvent) -> Vec<&str> {
    if event.kind == "property.set" {
        event
            .payload
            .get("properties")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|property| property.get("key").and_then(Value::as_str))
            .collect()
    } else {
        event
            .payload
            .get("key")
            .and_then(Value::as_str)
            .into_iter()
            .collect()
    }
}

pub(super) fn property_heads_from_events(
    events: &[CatalogEvent],
    entity: &str,
    key: &str,
) -> Vec<CatalogEvent> {
    let mut by_id = BTreeMap::<String, CatalogEvent>::new();
    let mut superseded = BTreeSet::<String>::new();
    for event in events {
        if event.entity != entity
            || !matches!(
                event.kind.as_str(),
                "property.set" | "property.resolve" | "property.retire"
            )
        {
            continue;
        }
        let Some(property) = property_payload_for(event, key) else {
            continue;
        };
        let id = format!("{}:{}", event.device_id, event.sequence);
        superseded.extend(property_parents(property).map(str::to_string));
        by_id.insert(id, event.clone());
    }
    by_id
        .into_iter()
        .filter_map(|(id, event)| (!superseded.contains(&id)).then_some(event))
        .collect()
}

pub(super) fn has_checkpoint_ack(
    events: &[CatalogEvent],
    device_id: &str,
    checkpoint_hash: &str,
) -> bool {
    events.iter().any(|event| {
        event.kind == "device.ack"
            && event.device_id == device_id
            && event.entity == checkpoint_hash
    })
}

pub(super) fn last_local_counter(events: &[CatalogEvent], device_id: &str) -> u64 {
    events
        .iter()
        .filter(|e| {
            (e.device_id == device_id
                && matches!(
                    e.kind.as_str(),
                    "identity.mint" | "note.identity.mint" | "note.identity.mint_batch"
                ))
                || e.kind == "checkpoint.identities"
        })
        .flat_map(|e| {
            let mut counters = Vec::new();
            if let Some(counter) = e.payload.get("counter").and_then(Value::as_u64) {
                counters.push(counter);
            }
            if let Some(counter_end) = e.payload.get("counter_end").and_then(Value::as_u64) {
                counters.push(counter_end);
            }
            if let Some(items) = e.payload.get("identities").and_then(Value::as_array) {
                counters.extend(items.iter().filter_map(|v| {
                    let block_id = v.get("block_id").and_then(Value::as_str)?;
                    let prefix = format!("{device_id}:");
                    block_id.strip_prefix(&prefix)?.parse::<u64>().ok()
                }));
            }
            counters
        })
        .max()
        .unwrap_or(0)
}

pub(super) fn write_restore_report(state_path: &Path, events: &[CatalogEvent]) -> Result<()> {
    if events.is_empty() {
        return Ok(());
    }
    let parent = state_path
        .parent()
        .ok_or_else(|| Error::Catalog("local device state path has no parent directory".into()))?;
    let bytes =
        serde_json::to_vec_pretty(events).map_err(|error| Error::Catalog(error.to_string()))?;
    let digest = blake3::hash(&bytes).to_hex();
    let path = parent.join(format!("restore-{digest}.json"));
    match write_new_atomic(&path, &bytes) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(&path).map_err(|e| io_error(&path, e))?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(Error::Catalog(format!(
                    "local conflict report {} is not a regular file",
                    path.display()
                )));
            }
            let existing = fs::read(&path).map_err(|e| io_error(&path, e))?;
            if existing == bytes {
                Ok(())
            } else {
                Err(Error::Catalog(format!(
                    "local conflict report {} has different contents",
                    path.display()
                )))
            }
        }
        Err(error) => Err(io_error(&path, error)),
    }
}
