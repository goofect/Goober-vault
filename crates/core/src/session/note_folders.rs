//! The folders a note is also listed in, and the heading sections each one opens
//! (REQ-WRK-60). The note's file is neither moved, copied nor written.

use super::*;
use crate::catalog::{FolderPages, NotePage};
use std::collections::BTreeMap;

/// The most folders one note is listed in, and the most pages one of them opens.
pub const NOTE_FOLDERS_LIMIT: usize = 64;
pub const FOLDER_PAGES_LIMIT: usize = 32;

/// Every note listed in other folders, by the note's path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
pub struct NoteFolders {
    /// Note path, then folder path ("" is the top), then the pages that folder opens. No
    /// pages is the whole note.
    pub notes: BTreeMap<String, BTreeMap<String, Vec<NotePage>>>,
}

/// One heading of a note as its file is now: what can be chosen as a page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct NoteHeading {
    /// The stored block ID, or a temporary handle if it has none (REQ-IDN-24).
    pub block_id: String,
    pub heading_path: String,
    /// 1 to 6.
    pub level: u8,
}

impl VaultSession {
    pub fn note_folders(&self) -> Result<NoteFolders> {
        let catalog = &self.shared.catalog;
        catalog.refresh()?;
        let mut listed = catalog.note_folders();
        let mut notes = BTreeMap::new();
        for identity in catalog.note_identity_records() {
            if identity.orphaned {
                continue;
            }
            let Some(mut folders) = listed.remove(&identity.id) else {
                continue;
            };
            for page in folders.values_mut().flatten() {
                page.block_id = catalog.resolve_identity(&page.block_id)?;
            }
            notes.insert(identity.path, folders);
        }
        Ok(NoteFolders { notes })
    }

    /// The headings of a note, in order.
    pub fn note_headings(&self, path: &str) -> Result<Vec<NoteHeading>> {
        let vault = self.vault();
        let entry = vault.lookup(path)?;
        if entry.kind != EntryKind::Note {
            return Err(Error::NotANote(path.to_owned()));
        }
        let catalog = &self.shared.catalog;
        catalog.refresh()?;
        let file = vault.read_note(&entry.path)?;
        let source = file.text_lossy();
        let analysis = crate::markdown::analyze(&source);
        let fingerprints = catalog.fingerprints(&entry.path, &source, &analysis);
        let ids = catalog.identities_or_provisional(&fingerprints, &source)?;
        analysis
            .blocks
            .iter()
            .zip(ids)
            .filter_map(|(block, id)| {
                Some((block.heading_path.clone()?, block.heading_level?, id))
            })
            .map(|(heading_path, level, id)| {
                Ok(NoteHeading {
                    block_id: catalog.resolve_identity(&id)?,
                    heading_path,
                    level,
                })
            })
            .collect()
    }

    /// Lists a note in a folder, opening the sections under `pages` (the block IDs of its
    /// headings, none for the whole note). `None` takes the note out of the folder.
    pub fn set_note_folder(
        &self,
        path: &str,
        folder: &str,
        pages: Option<&[String]>,
    ) -> Result<NoteFolders> {
        self.writable()?;
        {
            // With the lock a rename holds, so a folder cannot move while it is named.
            let _save = self.shared.save_lock.lock().unwrap();
            let note_path = {
                let vault = self.vault();
                let entry = vault.lookup(path)?;
                if entry.kind != EntryKind::Note {
                    return Err(Error::NotANote(path.to_owned()));
                }
                // A folder that is gone can still be taken off the list.
                if pages.is_some()
                    && !folder.is_empty()
                    && vault.lookup(folder)?.kind != EntryKind::Folder
                {
                    return Err(Error::NotInVault(folder.to_owned()));
                }
                entry.path.clone()
            };
            let catalog = &self.shared.catalog;
            let note = catalog.ensure_note_identity(&note_path)?;
            let listed = catalog.note_folders().remove(&note).unwrap_or_default();
            let pages = match pages {
                Some(pages) => Some(self.chosen_pages(&note_path, folder, &listed, pages)?),
                None => None,
            };
            catalog.set_note_folder(&note, folder, pages.as_deref())?;
        }
        self.note_folders()
    }

    /// The pages to record for these block IDs. A page already listed is kept as it is,
    /// even if its heading is no longer in the note.
    fn chosen_pages(
        &self,
        path: &str,
        folder: &str,
        listed: &FolderPages,
        chosen: &[String],
    ) -> Result<Vec<NotePage>> {
        if !listed.contains_key(folder) && listed.len() >= NOTE_FOLDERS_LIMIT {
            return Err(Error::InvalidQuery(format!(
                "A note can be listed in {NOTE_FOLDERS_LIMIT} folders at most."
            )));
        }
        if chosen.len() > FOLDER_PAGES_LIMIT {
            return Err(Error::InvalidQuery(format!(
                "A folder can open {FOLDER_PAGES_LIMIT} pages of a note at most."
            )));
        }
        let catalog = &self.shared.catalog;
        let mut kept = HashMap::new();
        for page in listed.get(folder).into_iter().flatten() {
            kept.insert(catalog.resolve_identity(&page.block_id)?, page.clone());
        }
        let headings = self.note_headings(path)?;
        let mut pages: Vec<NotePage> = Vec::with_capacity(chosen.len());
        for id in chosen {
            let heading = headings.iter().find(|heading| &heading.block_id == id);
            let page = match (heading, kept.get(id)) {
                (Some(heading), _) => NotePage {
                    // A handle dies with the text, so the heading gets an ID that does not.
                    block_id: catalog.pin_handle(id)?,
                    heading: heading.heading_path.clone(),
                },
                (None, Some(page)) => page.clone(),
                (None, None) => {
                    return Err(Error::StalePlan(
                        "the note's headings changed; choose the pages again".into(),
                    ));
                }
            };
            if !pages.iter().any(|seen| seen.block_id == page.block_id) {
                pages.push(page);
            }
        }
        Ok(pages)
    }
}

#[cfg(test)]
mod tests;
