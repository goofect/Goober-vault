//! Creating, renaming, trashing, restoring and reconciling files.

use super::*;

/// How often a rename waits again for saves that landed while it waited for the index.
const RENAME_INDEX_ATTEMPTS: u32 = 8;

impl VaultSession {
    /// Creates a note (adding `.md` if the path has none). Never replaces a file.
    pub fn create_note(&self, path: &str, text: &str) -> Result<String> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let created = ops::create_note(&self.shared.root, path, text)?;
        crate::write_token::issue_bytes(&self.shared.root.join(&created), text.as_bytes());
        self.enqueue(Job::Saved);
        Ok(created)
    }

    /// The most bytes a pasted or dropped attachment may have (25 MiB).
    pub const ATTACHMENT_LIMIT_BYTES: usize = 25 * 1024 * 1024;

    /// Saves a pasted or dropped file next to `note_path`, under `name` or a free variant of
    /// it (" 2", " 3"…), with `-` for the characters a link cannot hold. Never replaces a file. `name` is a bare file name: a path separator is
    /// refused. Returns the path created, relative to the vault.
    pub fn save_attachment(&self, note_path: &str, name: &str, bytes: &[u8]) -> Result<String> {
        self.writable()?;
        if name.contains(['/', '\\']) || name == ".." {
            return Err(Error::InvalidPath(name.to_string()));
        }
        if bytes.len() > Self::ATTACHMENT_LIMIT_BYTES {
            return Err(Error::AttachmentTooLarge {
                size: bytes.len(),
                limit: Self::ATTACHMENT_LIMIT_BYTES,
            });
        }
        let note = {
            let vault = self.vault();
            let entry = vault.lookup(note_path)?;
            if entry.kind != EntryKind::Note {
                return Err(Error::NotANote(note_path.to_string()));
            }
            entry.path.clone()
        };
        // In `![[name]]`, `#` and `^` start a fragment, `|` a label, and `]]` ends the link.
        let name = name.replace(['#', '^', '|', '[', ']'], "-");
        let target = match note.rsplit_once('/') {
            Some((folder, _)) => format!("{folder}/{name}"),
            None => name,
        };
        let created = {
            let _save = self.shared.save_lock.lock().unwrap();
            // A wikilink names one file in the whole vault, so the name must be new to all of it.
            let vault = self.vault();
            let claimed = |name: &str| vault.resolve_link(name).is_some();
            let created = ops::create_unclaimed_file(&self.shared.root, &target, claimed, bytes)?;
            self.enqueue(Job::Saved);
            created
        };
        // The editor draws the image as soon as its link is inserted, so wait for the index
        // to list it. The file is saved either way, so a failed wait is not a failed save.
        let _ = self.wait_for_index_barrier();
        Ok(created)
    }

    pub fn create_folder(&self, path: &str) -> Result<()> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        ops::create_folder(&self.shared.root, path)?;
        self.enqueue(Job::Saved);
        Ok(())
    }

    /// Renames or moves a note, attachment or folder, rewriting links to it. Notes edited
    /// meanwhile are left alone and listed as skipped.
    pub fn rename(&self, from: &str, to: &str) -> Result<RenameReport> {
        self.writable()?;
        let _save = self.lock_saves_with_current_index()?;
        let vault = self.vault();
        let mut snapshots = note_identity_snapshots(&self.shared.catalog, &vault, Some(from));
        let report = {
            let reader = self.shared.reader.lock().unwrap();
            let mut report = ops::rename(&vault, &reader, &self.shared.journal_dir, from, to)?;
            for path in vault.cloud_only_notes() {
                if reader.indexed_hash(path)?.is_none() {
                    report.unchecked += 1;
                }
            }
            report
        };
        for (path, before) in ops::pending_rewrites(&self.shared.journal_dir) {
            let snapshot =
                crate::metadata::snapshot_block_identities(&self.shared.catalog, &path, &before);
            snapshots.entry(path).or_insert(snapshot);
        }
        let identity_result = preserve_moved_note_ids(
            &self.shared.root,
            &self.shared.catalog,
            snapshots,
            &report.moved,
            &report.rewritten,
        );
        // A journal kept here is completed at the next open.
        if identity_result.is_ok() {
            ops::finish(&self.shared.journal_dir);
        }
        self.after_move(&report);
        identity_result?;
        Ok(report)
    }

    /// Takes the save lock with every earlier save indexed. A rename finds the links to
    /// rewrite in the index, so a save it has not read would keep the old name.
    fn lock_saves_with_current_index(&self) -> Result<std::sync::MutexGuard<'_, ()>> {
        for _ in 0..RENAME_INDEX_ATTEMPTS {
            // The barrier takes the save lock itself and the index writer may need it, so
            // the lock cannot be held while waiting.
            self.wait_for_index_barrier()?;
            let save = self.shared.save_lock.lock().unwrap();
            if !self.has_unindexed_save()? {
                return Ok(save);
            }
        }
        Err(Error::StalePlan(
            "notes are still being saved; try the rename again".into(),
        ))
    }

    /// Whether a note this app saved is on disk in a version the index has not read.
    fn has_unindexed_save(&self) -> Result<bool> {
        let pending = self.shared.pending_saves.lock().unwrap().clone();
        let reader = self.shared.reader.lock().unwrap();
        for (path, hash) in pending {
            let behind = reader
                .indexed_hash(&path)?
                .is_some_and(|indexed| indexed != hash);
            // An entry whose file has changed again since is not waiting on this app.
            if behind
                && crate::vault::is_note(std::path::Path::new(&path))
                && crate::platform::read_local(&self.shared.root.join(&path))
                    .is_ok_and(|bytes| blake3::hash(&bytes).to_hex().as_str() == hash)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Undoes the last rename this vault had, if nothing has taken its old place.
    pub fn undo_rename(&self) -> Result<RenameReport> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let vault = self.vault();
        let snapshots = note_identity_snapshots(&self.shared.catalog, &vault, None);
        let report = ops::undo_last_rename(&self.shared.root, &self.shared.journal_dir)?;
        let identity_result = preserve_moved_note_ids(
            &self.shared.root,
            &self.shared.catalog,
            snapshots,
            &report.moved,
            &report.rewritten,
        );
        if identity_result.is_ok() {
            ops::finish(&self.shared.journal_dir);
        }
        self.after_move(&report);
        identity_result?;
        Ok(report)
    }

    /// Moves a note, attachment or folder to the vault's `.trash` folder. Catalog
    /// identities move with it, so a new file at the old path starts without its values.
    pub fn trash(&self, path: &str) -> Result<String> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let vault = self.vault();
        let snapshots = note_identity_snapshots(&self.shared.catalog, &vault, Some(path));
        self.shared.catalog.refresh()?;
        let claimed = self
            .shared
            .catalog
            .note_identity_records()
            .into_iter()
            .filter(|identity| !identity.orphaned)
            .collect::<Vec<_>>();
        let to = ops::trash(&vault, path, |name| {
            let below = format!("{name}/");
            claimed
                .iter()
                .any(|identity| identity.path == name || identity.path.starts_with(&below))
        })?;
        let below = format!("{path}/");
        let moved = vault
            .notes()
            .filter_map(|note| {
                if note.path == path {
                    return Some((note.path.clone(), to.clone()));
                }
                let rest = note.path.strip_prefix(&below)?;
                Some((note.path.clone(), format!("{to}/{rest}")))
            })
            .collect::<Vec<_>>();
        let identity_result = preserve_moved_note_ids(
            &self.shared.root,
            &self.shared.catalog,
            snapshots,
            &moved,
            &[],
        );
        crate::write_token::issue_absent(&self.shared.root.join(path));
        if let Ok(bytes) = crate::platform::read_local(&self.shared.root.join(&to)) {
            crate::write_token::issue_bytes(&self.shared.root.join(&to), &bytes);
        }
        self.enqueue(Job::Saved);
        identity_result?;
        Ok(to)
    }

    /// What is in the vault's `.trash` folder, the last deleted first.
    pub fn trash_list(&self) -> Result<Vec<ops::TrashEntry>> {
        ops::trash_list(&self.shared.root)
    }

    /// Moves something from the vault's `.trash` folder back to where it was, or beside what
    /// is there now. Catalog identities come back with it. Returns its path.
    pub fn restore(&self, name: &str) -> Result<String> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let notes = ops::trashed_notes(&self.shared.root, name)?;
        let snapshots = notes
            .iter()
            .filter_map(|path| {
                let source = read_local_text(&self.shared.root.join(path))?;
                let catalog = &self.shared.catalog;
                let snapshot = crate::metadata::snapshot_block_identities(catalog, path, &source);
                Some((path.clone(), snapshot))
            })
            .collect();
        self.shared.catalog.refresh()?;
        // Two identities cannot share a path. Without one of its own, what comes back may take
        // up the one that is waiting there.
        let (own, others) = self
            .shared
            .catalog
            .note_identity_records()
            .into_iter()
            .filter(|identity| !identity.orphaned)
            .partition::<Vec<_>, _>(|identity| notes.contains(&identity.path));
        let to = ops::restore(&self.shared.root, name, |path| {
            let below = format!("{path}/");
            !own.is_empty()
                && others
                    .iter()
                    .any(|identity| identity.path == path || identity.path.starts_with(&below))
        })?;
        let trashed = format!(".trash/{name}");
        let moved = notes
            .into_iter()
            .map(|path| {
                let to = format!("{to}{}", &path[trashed.len()..]);
                (path, to)
            })
            .collect::<Vec<_>>();
        let identity_result = preserve_moved_note_ids(
            &self.shared.root,
            &self.shared.catalog,
            snapshots,
            &moved,
            &[],
        );
        for (_, path) in &moved {
            let path = self.shared.root.join(path);
            if let Ok(bytes) = crate::platform::read_local(&path) {
                crate::write_token::issue_bytes(&path, &bytes);
            }
        }
        self.enqueue(Job::Saved);
        identity_result?;
        Ok(to)
    }

    pub(super) fn after_move(&self, report: &RenameReport) {
        for (from, to) in &report.moved {
            crate::write_token::issue_absent(&self.shared.root.join(from));
            if let Ok(bytes) = crate::platform::read_local(&self.shared.root.join(to)) {
                crate::write_token::issue_bytes(&self.shared.root.join(to), &bytes);
            }
        }
        for path in &report.rewritten {
            if let Ok(bytes) = crate::platform::read_local(&self.shared.root.join(path)) {
                crate::write_token::issue_bytes(&self.shared.root.join(path), &bytes);
            }
        }
        self.shared
            .touched
            .lock()
            .unwrap()
            .extend(report.rewritten.iter().cloned());
        self.shared.moved_rewrites.lock().unwrap().extend(
            report
                .moved
                .iter()
                .filter(|(_, to)| report.rewritten.contains(to))
                .map(|(_, to)| to.clone()),
        );
        self.shared
            .pending_renames
            .lock()
            .unwrap()
            .extend(report.moved.iter().cloned());
        self.enqueue(Job::Saved);
    }

    /// Asks the writer for a full reconciliation pass. In a read-only vault this is the
    /// Refresh action: a full in-memory rescan (D69).
    pub fn reconcile(&self) {
        self.enqueue(Job::Reconcile);
    }

    /// Asks the writer to clear the index and build it again from the files.
    pub fn rebuild_index(&self) {
        self.enqueue(Job::Rebuild);
    }

    pub fn note_kind(&self, path: &str) -> Option<EntryKind> {
        self.vault().lookup(path).ok().map(|e| e.kind)
    }
}

#[cfg(test)]
mod tests;
