//! What is replayed from the catalog and kept until it changes, so that one operation does
//! not read every file and walk every event again.

use super::*;
use std::time::SystemTime;

/// Every catalog file with its size and time. Unchanged means there is nothing new to read.
pub(super) type Listing = BTreeMap<PathBuf, (u64, Option<SystemTime>)>;

/// Views of the events in memory, each built once and dropped when the events change.
#[derive(Default)]
pub(super) struct Replayed {
    aliases: Option<Arc<HashMap<String, String>>>,
    notes: Option<Arc<BTreeMap<String, NoteIdentity>>>,
}

pub(super) fn file_stamp(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let metadata = fs::symlink_metadata(path).ok()?;
    Some((metadata.len(), metadata.modified().ok()))
}

/// The catalog's files as they are, or nothing if they cannot all be listed.
pub(super) fn list_catalog(root: &Path) -> Option<Listing> {
    let mut found = Listing::new();
    let Some(dir) = checked_vault_dir(root, Path::new(CATALOG_DIR)).ok()? else {
        return Some(found);
    };
    for device in fs::read_dir(dir).ok()? {
        let device = device.ok()?.path();
        if !fs::symlink_metadata(&device).ok()?.is_dir() {
            continue;
        }
        for file in fs::read_dir(device).ok()? {
            let file = file.ok()?.path();
            let stamp = file_stamp(&file)?;
            found.insert(file, stamp);
        }
    }
    Some(found)
}

impl Catalog {
    /// Every alias, joined IDs included. Never call with the events locked.
    pub(super) fn aliases_now(&self) -> Arc<HashMap<String, String>> {
        let mut replayed = self.replayed.lock().unwrap();
        replayed
            .aliases
            .get_or_insert_with(|| Arc::new(alias_map_from_events(&self.events.lock().unwrap())))
            .clone()
    }

    /// Every note identity. Never call with the events locked.
    pub(super) fn notes_now(&self) -> Arc<BTreeMap<String, NoteIdentity>> {
        let mut replayed = self.replayed.lock().unwrap();
        replayed
            .notes
            .get_or_insert_with(|| {
                Arc::new(note_identity_records_from_events(
                    &self.events.lock().unwrap(),
                ))
            })
            .clone()
    }

    /// Drops what was replayed. Called with the events unlocked, after they changed.
    pub(super) fn events_changed(&self) {
        *self.replayed.lock().unwrap() = Replayed::default();
    }

    /// Notes a file this device just wrote, so that writing it is no reason to read again.
    pub(super) fn wrote(&self, path: &Path) {
        let mut listed = self.listed.lock().unwrap();
        if let Some(listed) = listed.as_mut() {
            match file_stamp(path) {
                Some(stamp) => {
                    listed.insert(path.to_path_buf(), stamp);
                }
                None => {
                    listed.remove(path);
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn reads(&self) -> usize {
        self.reads.load(std::sync::atomic::Ordering::SeqCst)
    }
}
