//! Catalog: the folders a note is also listed in, and the pages each one opens
//! (REQ-WRK-60). The note's file stays where it is. The record names the note's ID, so it
//! follows renames, and pages are named as the note names them.

use super::*;
use std::collections::BTreeMap;

/// One note in one folder, or that it is not there. The newest event of the pair counts, so
/// two devices that each add a folder keep both.
pub(super) const FOLDER_EVENT: &str = "note.folder";

/// The pages each folder opens, by the folder's path. "" is the top, and no page names is
/// the whole note.
pub(crate) type FolderPages = BTreeMap<String, Vec<String>>;

pub(super) fn note_folders_from_events(events: &[CatalogEvent]) -> HashMap<String, FolderPages> {
    let mut notes = HashMap::<String, FolderPages>::new();
    for event in events.iter().filter(|event| event.kind == FOLDER_EVENT) {
        let Some(folder) = event.payload.get("folder").and_then(Value::as_str) else {
            continue;
        };
        let pages = event
            .payload
            .get("pages")
            .and_then(|pages| Vec::<String>::deserialize(pages).ok());
        match pages {
            Some(pages) => {
                notes
                    .entry(event.entity.clone())
                    .or_default()
                    .insert(folder.to_owned(), pages);
            }
            None => {
                if let Some(folders) = notes.get_mut(&event.entity) {
                    folders.remove(folder);
                }
            }
        }
    }
    notes.retain(|_, folders| !folders.is_empty());
    notes
}

/// Keeps the newest event of each note and folder.
pub(super) fn drop_old_folders(state: &mut Vec<CatalogEvent>) {
    let pair = |event: &CatalogEvent| {
        (
            event.entity.clone(),
            event
                .payload
                .get("folder")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        )
    };
    let mut newest = HashMap::<(String, String), (u64, String)>::new();
    for event in state.iter().filter(|event| event.kind == FOLDER_EVENT) {
        let place = (event.lamport, event.key());
        let kept = newest.entry(pair(event)).or_insert_with(|| place.clone());
        if place > *kept {
            *kept = place;
        }
    }
    state.retain(|event| {
        event.kind != FOLDER_EVENT
            || newest
                .get(&pair(event))
                .is_some_and(|(_, key)| *key == event.key())
    });
}

impl Catalog {
    /// The other folders of every note that has any, by note ID.
    pub(crate) fn note_folders(&self) -> HashMap<String, FolderPages> {
        note_folders_from_events(&self.events.lock().unwrap())
    }

    /// Lists a note in a folder with these pages, or with `None` takes it out. Nothing is
    /// recorded when nothing changes.
    pub(crate) fn set_note_folder(
        &self,
        note_id: &str,
        folder: &str,
        pages: Option<&[String]>,
    ) -> Result<()> {
        let _operation = self.operation.lock()?;
        self.refresh_locked()?;
        let folders = self.note_folders();
        let now = folders.get(note_id).and_then(|folders| folders.get(folder));
        if now.map(Vec::as_slice) == pages {
            return Ok(());
        }
        self.append(
            FOLDER_EVENT,
            note_id,
            serde_json::json!({"note_id":note_id,"folder":folder,"pages":pages}),
        )?;
        Ok(())
    }

    /// Follows a page of a note that was renamed.
    pub(crate) fn rename_folder_page(&self, note_id: &str, from: &str, to: &str) -> Result<()> {
        let folders = self.note_folders().remove(note_id).unwrap_or_default();
        for (folder, mut pages) in folders {
            let mut renamed = false;
            for page in &mut pages {
                if crate::markdown::same_page_name(page, from) {
                    *page = to.to_owned();
                    renamed = true;
                }
            }
            if renamed {
                self.set_note_folder(note_id, &folder, Some(&pages))?;
            }
        }
        Ok(())
    }

    /// Follows a folder that was renamed or moved: whatever was listed in `from` is listed
    /// in `to`.
    pub(crate) fn move_note_folder(&self, from: &str, to: &str) -> Result<()> {
        let listed = self
            .note_folders()
            .into_iter()
            .filter_map(|(note, mut folders)| folders.remove(from).map(|pages| (note, pages)))
            .collect::<Vec<_>>();
        for (note, pages) in listed {
            // The new place first: stopped between the two, the note is listed twice
            // rather than not at all.
            self.set_note_folder(&note, to, Some(&pages))?;
            self.set_note_folder(&note, from, None)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(lamport: u64, device: &str, note: &str, folder: &str, here: bool) -> CatalogEvent {
        CatalogEvent {
            event_id: None,
            format_version: FORMAT_VERSION,
            device_id: device.into(),
            sequence: lamport,
            lamport,
            kind: FOLDER_EVENT.into(),
            entity: note.into(),
            payload: serde_json::json!({
                "note_id": note,
                "folder": folder,
                "pages": here.then(Vec::<String>::new),
            }),
        }
    }

    #[test]
    fn a_checkpoint_keeps_the_newest_record_of_each_note_and_folder() {
        let events = [
            listed(1, "a", "one", "alpha", true),
            listed(2, "b", "one", "beta", true),
            listed(3, "a", "two", "alpha", true),
            listed(4, "a", "one", "alpha", true),
            listed(5, "b", "two", "alpha", false),
        ];
        let kept = compact_checkpoint_state(&events).unwrap();
        assert_eq!(
            kept.iter().map(|event| event.lamport).collect::<Vec<_>>(),
            [2, 4, 5]
        );
        assert_eq!(
            note_folders_from_events(&kept),
            note_folders_from_events(&events)
        );
        assert_eq!(
            note_folders_from_events(&kept),
            HashMap::from([(
                "one".to_owned(),
                FolderPages::from([("alpha".into(), vec![]), ("beta".into(), vec![])]),
            )])
        );
    }
}
