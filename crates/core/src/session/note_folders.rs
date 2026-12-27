//! The folders a note is also listed in, and the pages each one opens (REQ-WRK-61). The
//! note's file is neither moved, copied nor written.

use super::*;
use crate::catalog::FolderPages;
use crate::markdown::{same_page_name, valid_page_name};
use std::collections::BTreeMap;

/// The most folders one note is listed in, and the most pages one of them opens.
pub const NOTE_FOLDERS_LIMIT: usize = 64;
pub const FOLDER_PAGES_LIMIT: usize = 64;

/// Every note listed in other folders, by the note's path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
pub struct NoteFolders {
    /// Note path, then folder path ("" is the top), then the names of the pages that folder
    /// opens. No names is the whole note.
    pub notes: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

impl VaultSession {
    pub fn note_folders(&self) -> Result<NoteFolders> {
        let catalog = &self.shared.catalog;
        catalog.refresh()?;
        let mut listed = catalog.note_folders();
        let notes = catalog
            .note_identity_records()
            .into_iter()
            .filter(|identity| !identity.orphaned)
            .filter_map(|identity| {
                let folders = listed.remove(&identity.id)?;
                Some((identity.path, folders))
            })
            .collect();
        Ok(NoteFolders { notes })
    }

    /// The names of a note's pages, in order, as its file is now.
    pub fn note_pages(&self, path: &str) -> Result<Vec<String>> {
        let vault = self.vault();
        let entry = vault.lookup(path)?;
        if entry.kind != EntryKind::Note {
            return Err(Error::NotANote(path.to_owned()));
        }
        let file = vault.read_note(&entry.path)?;
        Ok(crate::markdown::analyze(&file.text_lossy())
            .page_breaks
            .into_iter()
            .map(|page| page.name)
            .collect())
    }

    /// Lists a note in a folder, opening `pages` (names of its pages, none for the whole
    /// note). `None` takes the note out of the folder.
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

    /// Makes every folder that opened the page `from` of a note open `to` instead. Called
    /// after the app renames a page.
    pub fn rename_note_page(&self, path: &str, from: &str, to: &str) -> Result<NoteFolders> {
        self.writable()?;
        if !valid_page_name(to) {
            return Err(Error::InvalidQuery(format!("\"{to}\" is not a page name")));
        }
        {
            let _save = self.shared.save_lock.lock().unwrap();
            let catalog = &self.shared.catalog;
            catalog.refresh()?;
            if let Some(note) = catalog.note_identity_for_path(path) {
                catalog.rename_folder_page(&note.id, from, to)?;
            }
        }
        self.note_folders()
    }

    /// The pages to record. A page already listed for the folder is kept even if the note
    /// no longer has it.
    fn chosen_pages(
        &self,
        path: &str,
        folder: &str,
        listed: &FolderPages,
        chosen: &[String],
    ) -> Result<Vec<String>> {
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
        let kept = listed.get(folder).map(Vec::as_slice).unwrap_or_default();
        let there = self.note_pages(path)?;
        let mut pages: Vec<String> = Vec::with_capacity(chosen.len());
        for name in chosen {
            let found = there
                .iter()
                .chain(kept)
                .find(|page| same_page_name(page, name));
            let Some(found) = found else {
                return Err(Error::StalePlan(
                    "the note's pages changed; choose them again".into(),
                ));
            };
            if !pages.contains(found) {
                pages.push(found.clone());
            }
        }
        Ok(pages)
    }
}

#[cfg(test)]
mod tests;
