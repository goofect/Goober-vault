//! Single-writer materialization markers (W7 step 3).
//!
//! `.notes-app/materializations/<note-entity-id>.json` holds a short-lived lease: the
//! device named in it is the only one that writes the converged text to the note's `.md`
//! file until the lease expires. It also records the hash of the bytes last materialized,
//! so a peer can tell a materialization from an external edit, and the hash of an external
//! edit that paused materialization (REQ-EDT-16) until someone resolves it.
//!
//! A lease in a synced folder is advisory: two devices can briefly both think they hold
//! it. That is safe here because a materialization only ever writes the rendering of the
//! converged Yrs text, so two holders write the same bytes, and nothing ever reads the
//! `.md` file back into Yrs, so a write cannot start a loop.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::log::encode_component;

pub const MATERIALIZATIONS_DIR: &str = ".notes-app/materializations";
pub const MARKER_FORMAT_VERSION: u32 = 1;
/// How long a lease lasts without renewal. Each materialization pass renews it.
pub const LEASE_MS: u64 = 30_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Marker {
    pub format_version: u32,
    /// The device allowed to write the `.md` file while the lease lasts.
    #[serde(default)]
    pub holder: Option<String>,
    /// Unix milliseconds. A lease at or before now is free.
    #[serde(default)]
    pub lease_expires_at_ms: u64,
    /// BLAKE3 of the bytes last written by a materialization.
    #[serde(default)]
    pub materialized_hash: Option<String>,
    /// BLAKE3 of an external edit found on disk. Materialization stays paused while the
    /// file still has these bytes.
    #[serde(default)]
    pub paused_disk_hash: Option<String>,
}

impl Marker {
    pub fn held_by_other(&self, device_id: &str, now_ms: u64) -> bool {
        self.holder
            .as_deref()
            .is_some_and(|holder| holder != device_id && self.lease_expires_at_ms > now_ms)
    }

    /// Takes or renews the lease for `device_id`.
    pub fn take(&mut self, device_id: &str, now_ms: u64) {
        self.format_version = MARKER_FORMAT_VERSION;
        self.holder = Some(device_id.to_string());
        self.lease_expires_at_ms = now_ms.saturating_add(LEASE_MS);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkerRead {
    Absent,
    Present(Marker),
    /// Not complete or not a marker this app reads. Treated as "not synced yet": it is
    /// retried, never overwritten.
    Unreadable(String),
}

pub fn marker_path(root: &Path, entity: &str) -> PathBuf {
    root.join(MATERIALIZATIONS_DIR)
        .join(format!("{}.json", encode_component(entity)))
}

pub fn read_marker(root: &Path, entity: &str) -> MarkerRead {
    let bytes = match std::fs::read(marker_path(root, entity)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return MarkerRead::Absent,
        Err(error) => return MarkerRead::Unreadable(format!("could not be read: {error}")),
    };
    match serde_json::from_slice::<Marker>(&bytes) {
        Ok(marker) if marker.format_version == MARKER_FORMAT_VERSION => MarkerRead::Present(marker),
        Ok(marker) => MarkerRead::Unreadable(format!(
            "format version {} is not one this app reads",
            marker.format_version
        )),
        Err(_) => MarkerRead::Unreadable("not complete JSON yet".into()),
    }
}

pub fn write_marker(root: &Path, entity: &str, marker: &Marker) -> io::Result<()> {
    let bytes = serde_json::to_vec(marker).map_err(io::Error::other)?;
    crate::catalog::replace_file(&marker_path(root, entity), &bytes)
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}
