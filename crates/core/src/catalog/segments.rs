//! Catalog: per-device NDJSON segment files (D40, D51).
//!
//! A device appends one hashed JSON line per event to `<first-sequence>.ndjson` and starts
//! a new segment after 500 events or before a line would take it past 1 MiB. The reader
//! accepts segments and one-file-per-event side by side, so a device can switch layouts
//! between sessions without losing its place.
//!
//! Appending to a file is what sync providers handle worst, and no provider has a result
//! in `docs/spec/storage-and-sync.md` yet. So segments are written only where no sync
//! provider manages the vault; everywhere else the device keeps one immutable file per
//! event (D51: a provider with no result is unsupported for segments).

use super::*;

/// A segment takes at most this many events.
pub(super) const SEGMENT_EVENT_LIMIT: u64 = 500;
/// A line that would take a segment past this size starts a new one. A single line
/// larger than the limit still gets a segment of its own.
pub(super) const SEGMENT_BYTE_LIMIT: u64 = 1_048_576;

/// How this device writes its own catalog events. Readers accept both at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EventLayout {
    /// One immutable `<sequence>.json` file per event: the layout for sync providers.
    #[default]
    PerEvent,
    /// Hashed lines appended to `<first-sequence>.ndjson` segments.
    Segments,
}

impl EventLayout {
    /// Segments when nothing marks the vault as sync-managed: no known or declared sync
    /// root, provider marker, placeholder attribute, or network or FUSE filesystem. Any
    /// of those means one file per event. Detection is best-effort, so a folder synced
    /// by a tool the app does not know can be declared in `sync.json` (`sync_roots`).
    pub fn for_vault(vault_root: &Path, declared_sync_roots: &[PathBuf]) -> Self {
        if crate::storage::sync_root_for(vault_root, declared_sync_roots).is_some() {
            EventLayout::PerEvent
        } else {
            EventLayout::Segments
        }
    }
}

/// The segment this process last appended to, so an append does not list the folder.
/// It is trusted only while the file still has the length this process left it at.
pub(super) struct ActiveSegment {
    path: PathBuf,
    last: u64,
    events: u64,
    bytes: u64,
    hasher: blake3::Hasher,
}

impl ActiveSegment {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

/// One event as a segment line: the event's JSON with `line_hash`, the BLAKE3 of the
/// other fields, added last, then a newline.
pub(super) fn hashed_line(event: &CatalogEvent) -> Result<Vec<u8>> {
    let mut value = serde_json::to_value(event).map_err(|e| Error::Catalog(e.to_string()))?;
    let canonical = serde_json::to_vec(&value).map_err(|e| Error::Catalog(e.to_string()))?;
    let hash = blake3::hash(&canonical).to_hex().to_string();
    value
        .as_object_mut()
        .ok_or_else(|| Error::Catalog("a catalog event is not a JSON object".into()))?
        .insert("line_hash".into(), Value::String(hash));
    let mut line = serde_json::to_vec(&value).map_err(|e| Error::Catalog(e.to_string()))?;
    line.push(b'\n');
    Ok(line)
}

/// The sequence in the name of a one-event file: `<sequence>-<event-id>.json`, or
/// `<sequence>.json` as older versions wrote it.
pub(super) fn event_file_sequence(name: &str) -> Option<u64> {
    let stem = name.strip_suffix(".json")?;
    let sequence = stem.split_once('-').map_or(stem, |(sequence, _)| sequence);
    sequence
        .parse::<u64>()
        .ok()
        .filter(|sequence| *sequence > 0)
}

/// The event ID in the name of a one-event file, when it has one.
pub(super) fn event_id_in_name(path: &Path) -> Option<String> {
    let stem = path.file_name()?.to_str()?.strip_suffix(".json")?;
    let (_, id) = stem.split_once('-')?;
    // A copy a sync tool made may carry words after the ID.
    Some(id.get(..36).unwrap_or(id).to_string())
}

pub(super) fn segment_first_sequence(name: &str) -> Option<u64> {
    name.strip_suffix(".ndjson")?
        .parse::<u64>()
        .ok()
        .filter(|first| *first > 0)
}

/// Every segment in a device folder, by first sequence.
fn segments_in(dir: &Path) -> io::Result<BTreeMap<u64, PathBuf>> {
    let mut segments = BTreeMap::new();
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(segments),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        if let Some(first) = segment_first_sequence(&entry.file_name().to_string_lossy()) {
            segments.insert(first, entry.path());
        }
    }
    Ok(segments)
}

/// Cuts an unterminated last line from one of this device's own segments, and removes
/// the segment if nothing is left. Only an append that stopped partway (a crash or a full
/// disk) leaves such a line, and no reader ever accepts it: left in place it would mark
/// the device incomplete and pause its writes. Returns the bytes that remain.
fn drop_unterminated_tail(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = fs::read(path)?;
    if bytes.is_empty() || bytes.ends_with(b"\n") {
        return Ok(bytes);
    }
    let keep = bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |index| index + 1);
    bytes.truncate(keep);
    crate::write_token::issue_bytes(path, &bytes);
    if keep == 0 {
        fs::remove_file(path)?;
    } else {
        let file = OpenOptions::new().write(true).open(path)?;
        file.set_len(keep as u64)?;
        file.sync_all()?;
    }
    Ok(bytes)
}

/// Repairs the local device's latest segment before the catalog is read (see
/// [`drop_unterminated_tail`]). Other devices' segments are never changed.
pub(super) fn repair_local_segment(vault_root: &Path, device_id: &str) -> Result<()> {
    let Some(dir) = checked_vault_dir(vault_root, &Path::new(CATALOG_DIR).join(device_id))? else {
        return Ok(());
    };
    let segments = segments_in(&dir).map_err(|e| io_error(&dir, e))?;
    if let Some((_, path)) = segments.last_key_value() {
        drop_unterminated_tail(path).map_err(|e| io_error(path, e))?;
    }
    Ok(())
}

/// The latest segment, when it ends exactly at `previous` and has room for more.
fn find_active(dir: &Path, previous: u64) -> io::Result<Option<ActiveSegment>> {
    let segments = segments_in(dir)?;
    let Some((first, path)) = segments.range(..=previous).next_back() else {
        return Ok(None);
    };
    // A later segment or per-event file means this one is closed; `last` shows it.
    let bytes = drop_unterminated_tail(path)?;
    let events = bytes.iter().filter(|byte| **byte == b'\n').count() as u64;
    if events == 0 || first + events - 1 != previous {
        return Ok(None);
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(&bytes);
    Ok(Some(ActiveSegment {
        path: path.clone(),
        last: previous,
        events,
        bytes: bytes.len() as u64,
        hasher,
    }))
}

fn has_room(segment: &ActiveSegment, line: &[u8]) -> bool {
    segment.events < SEGMENT_EVENT_LIMIT
        && segment.bytes.saturating_add(line.len() as u64) <= SEGMENT_BYTE_LIMIT
}

/// Writes one event line for `sequence` to the device folder `dir`: appended to the
/// active segment, or as the first line of a new one. The line is synced before this
/// returns, and a failed append leaves the segment as it was.
pub(super) fn append_line(
    dir: &Path,
    cached: &mut Option<ActiveSegment>,
    sequence: u64,
    line: &[u8],
) -> io::Result<()> {
    let previous = sequence.saturating_sub(1);
    let cached_segment = cached.take().filter(|segment| {
        segment.last == previous
            && fs::metadata(&segment.path).is_ok_and(|metadata| metadata.len() == segment.bytes)
    });
    let active = match cached_segment {
        Some(segment) => Some(segment),
        None => find_active(dir, previous)?,
    }
    .filter(|segment| has_room(segment, line));

    let Some(mut segment) = active else {
        // A new segment appears complete or not at all, like a per-event file.
        let path = dir.join(format!("{sequence:020}.ndjson"));
        write_new_atomic(&path, line)?;
        let mut hasher = blake3::Hasher::new();
        hasher.update(line);
        *cached = Some(ActiveSegment {
            path,
            last: sequence,
            events: 1,
            bytes: line.len() as u64,
            hasher,
        });
        return Ok(());
    };

    let mut hasher = segment.hasher.clone();
    hasher.update(line);
    crate::write_token::issue_hash(&segment.path, hasher.finalize().to_hex().to_string());
    let mut file = OpenOptions::new().append(true).open(&segment.path)?;
    if let Err(error) = write_synced(&mut file, line) {
        // A partial line would stop every reader at this device; take it back.
        let _ = file.set_len(segment.bytes);
        let _ = file.sync_all();
        return Err(error);
    }
    segment.last = sequence;
    segment.events += 1;
    segment.bytes += line.len() as u64;
    segment.hasher = hasher;
    *cached = Some(segment);
    Ok(())
}

/// The last sequence a segment holds, counting its complete lines.
pub(super) fn segment_last_sequence(path: &Path) -> io::Result<Option<u64>> {
    let Some(first) = path
        .file_name()
        .and_then(|name| segment_first_sequence(&name.to_string_lossy()))
    else {
        return Ok(None);
    };
    let bytes = fs::read(path)?;
    let lines = bytes.iter().filter(|byte| **byte == b'\n').count() as u64;
    Ok((lines > 0).then(|| first + lines - 1))
}
