//! Append-only Yrs update logs (W7 step 2).
//!
//! Each co-edited note has one folder per device under
//! `.notes-app/yrs/<note-entity-id>/<device-id>/`. Only the owning device writes its
//! folder, so a sync provider never has two writers for one file. Segment files (D40) are
//! still proposed, so each update is one immutable file, `<sequence>.json`, as the catalog
//! does (4.2):
//!
//! ```json
//! {"format_version":1,"device_id":"…","sequence":3,"kind":"update",
//!  "update":"<hex of the Yrs v1 update>","update_hash":"<BLAKE3 of the update bytes>"}
//! ```
//!
//! A `seed` entry carries the shared starting text and the byte layout every peer renders
//! with (`style`). Readers apply only the contiguous sequence prefix of each device. A
//! missing number, a file that is not valid JSON, a wrong hash or a format they do not know
//! stops that device there as "sync incomplete": it is retried with backoff (D118), never
//! repaired or skipped.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::style::TextStyle;

pub const YRS_DIR: &str = ".notes-app/yrs";
pub const LOG_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Seed,
    Update,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryFile {
    format_version: u32,
    device_id: String,
    sequence: u64,
    kind: EntryKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    style: Option<TextStyle>,
    update: String,
    update_hash: String,
}

/// One verified update from a device's log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub device_id: String,
    pub sequence: u64,
    pub kind: EntryKind,
    pub style: Option<TextStyle>,
    pub update: Vec<u8>,
}

/// Where a device's log stops before its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incomplete {
    pub device_id: String,
    pub sequence: u64,
    pub reason: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LogRead {
    /// New entries, by device, each device in sequence order.
    pub entries: Vec<LogEntry>,
    pub incomplete: Vec<Incomplete>,
}

/// A file-name-safe, reversible form of an ID: ASCII letters, digits and `-` stay, every
/// other byte becomes `_` and two hex digits. Every device derives the same folder name.
pub fn encode_component(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'-' {
            out.push(byte as char);
        } else {
            out.push_str(&format!("_{byte:02x}"));
        }
    }
    out
}

pub fn decode_component(name: &str) -> Option<String> {
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'_' {
            let hex = name.get(at + 1..at + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn entity_dir(root: &Path, entity: &str) -> PathBuf {
    root.join(YRS_DIR).join(encode_component(entity))
}

fn entry_name(sequence: u64) -> String {
    format!("{sequence:012}.json")
}

fn entry_sequence(name: &str) -> Option<u64> {
    let digits = name.strip_suffix(".json")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

fn update_hash(update: &[u8]) -> String {
    blake3::hash(update).to_hex().to_string()
}

/// The sequence numbers present in one device folder (hidden temporary files ignored).
fn sequences(dir: &Path) -> io::Result<BTreeSet<u64>> {
    let mut found = BTreeSet::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(found),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        if let Some(sequence) = entry.file_name().to_str().and_then(entry_sequence) {
            found.insert(sequence);
        }
    }
    Ok(found)
}

fn parse_entry(bytes: &[u8], device_id: &str, sequence: u64) -> Result<LogEntry, String> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| "not complete JSON yet".to_string())?;
    let version = value
        .get("format_version")
        .and_then(serde_json::Value::as_u64)
        .ok_or("no format_version")?;
    if version != u64::from(LOG_FORMAT_VERSION) {
        return Err(format!(
            "format version {version} is not one this app reads"
        ));
    }
    let file: EntryFile =
        serde_json::from_value(value).map_err(|error| format!("unexpected shape: {error}"))?;
    if file.device_id != device_id || file.sequence != sequence {
        return Err("device or sequence does not match its file name".into());
    }
    let update = unhex(&file.update).ok_or("update is not hex")?;
    if update_hash(&update) != file.update_hash {
        return Err("update hash does not match".into());
    }
    if file.kind == EntryKind::Seed && file.style.is_none() {
        return Err("seed without a style".into());
    }
    Ok(LogEntry {
        device_id: file.device_id,
        sequence,
        kind: file.kind,
        style: file.style,
        update,
    })
}

/// Reads every device's entries after the sequence already applied (`after`, 0 when
/// absent), stopping each device at its first gap or unreadable entry.
pub fn read_log(root: &Path, entity: &str, after: &BTreeMap<String, u64>) -> io::Result<LogRead> {
    let dir = entity_dir(root, entity);
    let mut read = LogRead::default();
    let devices = match std::fs::read_dir(&dir) {
        Ok(devices) => devices,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(read),
        Err(error) => return Err(error),
    };
    let mut folders = BTreeMap::new();
    for device in devices {
        let device = device?;
        let name = device.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with('.') || !device.file_type()?.is_dir() {
            continue;
        }
        if let Some(device_id) = decode_component(name) {
            folders.insert(device_id, device.path());
        }
    }
    for (device_id, folder) in folders {
        let present = sequences(&folder)?;
        let mut next = after.get(&device_id).copied().unwrap_or(0) + 1;
        let mut stopped = false;
        while present.contains(&next) {
            let path = folder.join(entry_name(next));
            let parsed = std::fs::read(&path)
                .map_err(|error| format!("could not be read: {error}"))
                .and_then(|bytes| parse_entry(&bytes, &device_id, next));
            match parsed {
                Ok(entry) => read.entries.push(entry),
                Err(reason) => {
                    read.incomplete.push(Incomplete {
                        device_id: device_id.clone(),
                        sequence: next,
                        reason,
                    });
                    stopped = true;
                    break;
                }
            }
            next += 1;
        }
        if !stopped && present.range(next..).next().is_some() {
            read.incomplete.push(Incomplete {
                device_id: device_id.clone(),
                sequence: next,
                reason: "an earlier update has not arrived yet".into(),
            });
        }
    }
    Ok(read)
}

/// The writer for this device's folder of one note.
#[derive(Debug)]
pub struct LogWriter {
    dir: PathBuf,
    device_id: String,
    next: u64,
}

impl LogWriter {
    pub fn open(root: &Path, entity: &str, device_id: &str) -> io::Result<LogWriter> {
        let dir = entity_dir(root, entity).join(encode_component(device_id));
        let next = sequences(&dir)?.last().copied().unwrap_or(0) + 1;
        Ok(LogWriter {
            dir,
            device_id: device_id.to_string(),
            next,
        })
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    /// The sequence the next append takes.
    pub fn next_sequence(&self) -> u64 {
        self.next
    }

    /// Writes one immutable entry, complete or not at all, and never over an existing one.
    pub fn append(
        &mut self,
        kind: EntryKind,
        style: Option<TextStyle>,
        update: &[u8],
    ) -> io::Result<u64> {
        std::fs::create_dir_all(&self.dir)?;
        let sequence = self.next;
        let file = EntryFile {
            format_version: LOG_FORMAT_VERSION,
            device_id: self.device_id.clone(),
            sequence,
            kind,
            style,
            update: hex(update),
            update_hash: update_hash(update),
        };
        let bytes = serde_json::to_vec(&file).map_err(io::Error::other)?;
        match crate::catalog::write_new_atomic(&self.dir.join(entry_name(sequence)), &bytes) {
            Ok(()) => {
                self.next += 1;
                Ok(sequence)
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                // Another writer for this device folder (a second window): never replace
                // its entry. Move past what exists and report, so the caller retries.
                self.next = sequences(&self.dir)?.last().copied().unwrap_or(0) + 1;
                Err(error)
            }
            Err(error) => Err(error),
        }
    }
}
