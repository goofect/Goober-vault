//! Typed queries, subscriptions, saved views, layouts and the keymap.

use super::*;

/// The ID a panel's own query runs under. A panel without an `id` takes one from where it
/// sits, such as `main:/root:table`, which is no view ID: those run under a digest of it.
fn panel_view_id(panel_id: &str) -> String {
    if crate::views::safe_view_id(panel_id) {
        panel_id.to_string()
    } else {
        format!(
            "panel-{}",
            &blake3::hash(panel_id.as_bytes()).to_hex()[..16]
        )
    }
}

impl VaultSession {
    /// Runs a typed query against one published index and vault snapshot.
    pub fn query(&self, request: &QueryRequest) -> Result<crate::query::QueryPage> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.shared.vault.read().unwrap().clone();
        let page = self.shared.reader.lock().unwrap().query(&vault, request)?;
        Ok(if self.shared.index_building.load(Ordering::SeqCst) {
            mark_query_page_refreshing(page)
        } else {
            page
        })
    }

    /// Registers a live query and returns its first page. Holding the publication read
    /// lock through registration ensures the next index pass either precedes this result
    /// or publishes a delta after it; no update can be lost in between. A note-scoped
    /// block subscription reads every page so styling covers the whole note.
    pub fn query_subscribe(&self, request: QueryRequest) -> Result<QuerySubscription> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.shared.vault.read().unwrap().clone();
        let reader = self.shared.reader.lock().unwrap();
        let initial = if request.scope == crate::query::QueryScope::Blocks && request.note.is_some()
        {
            reader.query_all_pages(&vault, &request)?
        } else {
            reader.query(&vault, &request)?
        };
        drop(reader);
        let initial = if self.shared.index_building.load(Ordering::SeqCst) {
            mark_query_page_refreshing(initial)
        } else {
            initial
        };
        let subscription_id = uuid::Uuid::new_v4().to_string();
        self.shared.query_subscriptions.insert(
            subscription_id.clone(),
            request,
            query_rows(initial.rows.clone()),
        );
        Ok(QuerySubscription {
            subscription_id,
            initial,
        })
    }

    pub fn query_unsubscribe(&self, subscription_id: &str) -> bool {
        self.shared.query_subscriptions.remove(subscription_id)
    }

    pub fn saved_views(&self) -> Result<crate::views::SavedViewRegistry> {
        let _directory = saved_view_directory(&self.shared.root, false)?;
        Ok(crate::views::SavedViewRegistry::load(&self.shared.root))
    }

    /// Reads declared workspace layouts from the vault. This is also available in
    /// a read-only session; the registry reports invalid entries without writing.
    pub fn layouts(&self) -> crate::layouts::LayoutRegistry {
        crate::layouts::LayoutRegistry::load(&self.shared.root)
    }

    /// Reads the synced keymap overlay in writable and read-only sessions.
    pub fn keymap(&self) -> crate::keymap::KeymapFile {
        crate::keymap::KeymapFile::load(&self.shared.root)
    }

    /// Saves one declared layout without merging a concurrent or external edit.
    pub fn save_layout(
        &self,
        request: crate::layouts::LayoutSaveRequest,
    ) -> Result<crate::layouts::LayoutDocument> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let (document, bytes) = crate::layouts::encode_layout_for_save(&request.id, &request.raw)
            .map_err(Error::InvalidQuery)?;
        let directory = match request.expected_hash.as_deref() {
            None => crate::layouts::ensure_layout_directory(&self.shared.root)?,
            Some(_) => crate::layouts::layout_directory(&self.shared.root)
                .map_err(|diagnostic| Error::UnsafePatch(diagnostic.message))?
                .ok_or_else(|| {
                    Error::StalePlan(format!(
                        "layout '{}' was removed since it was read",
                        request.id
                    ))
                })?,
        };
        let path = directory.join(format!("{}.json", request.id));

        match request.expected_hash.as_deref() {
            None => {
                match fs::symlink_metadata(&path) {
                    Ok(_) => {
                        return Err(Error::StalePlan(format!(
                            "layout '{}' already exists",
                            request.id
                        )));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(source) => return Err(Error::Io { path, source }),
                }
                write_new_layout(&path, &directory, &request.id, &bytes)?;
            }
            Some(expected_hash) => {
                self.replace_layout_bytes(&request.id, &path, expected_hash, &bytes)?;
            }
        }

        let saved = crate::layouts::read_layout(&self.shared.root, &request.id)
            .map_err(Error::InvalidQuery)?;
        debug_assert_eq!(saved.hash, document.hash);
        Ok(saved)
    }

    /// Replaces an existing layout file when it still has `expected_hash`. The caller holds the
    /// save lock and has validated `bytes` with the layout reader.
    fn replace_layout_bytes(
        &self,
        id: &str,
        path: &Path,
        expected_hash: &str,
        bytes: &[u8],
    ) -> Result<()> {
        let current = match crate::layouts::read_layout(&self.shared.root, id) {
            Ok(current) => current,
            Err(message) if message == "layout file is missing" => {
                return Err(Error::StalePlan(format!(
                    "layout '{id}' was removed since it was read"
                )));
            }
            Err(message) => return Err(Error::UnsafePatch(message)),
        };
        if current.hash != expected_hash {
            return Err(Error::StalePlan(format!(
                "layout '{id}' changed since it was read"
            )));
        }
        if current.read_only {
            return Err(Error::UnsafePatch(format!(
                "layout '{id}' has a newer format and cannot be rewritten"
            )));
        }
        if crate::note::write_atomic(path, bytes, expected_hash)
            .map_err(|source| crate::note::write_error(path, source))?
            .is_some()
        {
            return Err(Error::StalePlan(format!(
                "layout '{id}' changed while it was being saved"
            )));
        }
        Ok(())
    }

    fn existing_layout_path(&self, id: &str) -> Result<PathBuf> {
        let directory = crate::layouts::layout_directory(&self.shared.root)
            .map_err(|diagnostic| Error::UnsafePatch(diagnostic.message))?
            .ok_or_else(|| {
                Error::StalePlan(format!("layout '{id}' was removed since it was read"))
            })?;
        Ok(directory.join(format!("{id}.json")))
    }

    /// Reads a layout file's exact text and revision, in writable and read-only sessions.
    pub fn read_layout_text(&self, id: &str) -> Result<crate::layouts::LayoutTextRead> {
        let bytes = crate::layouts::read_layout_bytes(&self.shared.root, id)
            .map_err(Error::InvalidQuery)?;
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let text = String::from_utf8(bytes)
            .map_err(|_| Error::InvalidQuery("layout file is not valid UTF-8".into()))?;
        Ok(crate::layouts::LayoutTextRead { text, hash })
    }

    /// The layout maker's write: applies one core edit to the file as it is now, keeps unknown
    /// members and key order, and writes nothing when the edit changes nothing. If the file
    /// changed after the maker read it, the single change is applied again only when the part it
    /// edits is unchanged (docs/free-form-css.md section 8).
    pub fn apply_layout_maker_edit(
        &self,
        request: crate::layouts::LayoutMakerEditRequest,
    ) -> Result<crate::layouts::LayoutMakerEditResult> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let current = crate::layouts::read_layout_bytes(&self.shared.root, &request.id).map_err(
            |message| {
                if message == "layout file is missing" {
                    Error::StalePlan(format!(
                        "layout '{}' was removed since it was read",
                        request.id
                    ))
                } else {
                    Error::UnsafePatch(message)
                }
            },
        )?;
        let current_hash = blake3::hash(&current).to_hex().to_string();
        let base = if current_hash == request.expected_hash {
            current.clone()
        } else if blake3::hash(request.base_json.as_bytes()).to_hex().as_str()
            == request.expected_hash
        {
            request.base_json.clone().into_bytes()
        } else {
            return Err(Error::StalePlan(format!(
                "layout '{}' changed since it was read",
                request.id
            )));
        };
        let previous_text = String::from_utf8(current.clone())
            .map_err(|_| Error::InvalidQuery("layout file is not valid UTF-8".into()))?;
        let (edited, reapplied) =
            crate::layouts::apply_layout_maker_edit(&base, &current, &request.id, request.edit)
                .map_err(|error| match error {
                    crate::layouts::LayoutMakerError::Conflict(message) => {
                        Error::StalePlan(message)
                    }
                    crate::layouts::LayoutMakerError::Unreadable(message)
                    | crate::layouts::LayoutMakerError::Rejected(message) => {
                        Error::InvalidQuery(message)
                    }
                })?;
        let changed = edited != current;
        if changed {
            let path = self.existing_layout_path(&request.id)?;
            self.replace_layout_bytes(&request.id, &path, &current_hash, &edited)?;
        }
        let document = crate::layouts::read_layout(&self.shared.root, &request.id)
            .map_err(Error::InvalidQuery)?;
        let text = String::from_utf8(edited)
            .map_err(|_| Error::InvalidQuery("layout file is not valid UTF-8".into()))?;
        Ok(crate::layouts::LayoutMakerEditResult {
            document,
            text,
            previous_text,
            changed,
            reapplied: reapplied && changed,
        })
    }

    /// Writes exact earlier or later text of a layout back (undo and redo), only while the file
    /// still has the revision the maker last wrote, and only when the reader accepts it.
    pub fn restore_layout_text(
        &self,
        request: crate::layouts::LayoutRestoreTextRequest,
    ) -> Result<crate::layouts::LayoutDocument> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        crate::layouts::validate_layout_text(request.text.as_bytes(), &request.id)
            .map_err(Error::InvalidQuery)?;
        let path = self.existing_layout_path(&request.id)?;
        self.replace_layout_bytes(
            &request.id,
            &path,
            &request.expected_hash,
            request.text.as_bytes(),
        )?;
        crate::layouts::read_layout(&self.shared.root, &request.id).map_err(Error::InvalidQuery)
    }

    /// New and duplicate layout: a copy of an existing layout under a new ID, created only if the
    /// ID is free. The copy gets its own theme and space looks, so changing it leaves the first
    /// design as it was (REQ-WRK-46).
    pub fn copy_layout_file(
        &self,
        request: crate::layouts::LayoutCopyRequest,
    ) -> Result<crate::layouts::LayoutDocument> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let source = crate::layouts::read_layout_bytes(&self.shared.root, &request.source_id)
            .map_err(Error::InvalidQuery)?;
        let original = crate::layouts::parse_layout(&source, &request.source_id)
            .map_err(Error::InvalidQuery)?;
        let copy = |theme: Option<&str>, looks: &std::collections::BTreeMap<String, String>| {
            crate::layouts::copy_layout(
                &source,
                &request.source_id,
                &request.new_id,
                request.name.as_deref(),
                theme,
                looks,
            )
            .map_err(Error::InvalidQuery)
        };
        // Refused before anything else is written.
        copy(None, &Default::default())?;
        let directory = crate::layouts::ensure_layout_directory(&self.shared.root)?;
        let path = directory.join(format!("{}.json", request.new_id));
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                return Err(Error::StalePlan(format!(
                    "layout '{}' already exists",
                    request.new_id
                )));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => return Err(Error::Io { path, source }),
        }
        let name = request
            .name
            .as_deref()
            .filter(|name| (1..=128).contains(&name.trim().len()))
            .unwrap_or(&request.new_id);
        let theme = match original.spec.theme.as_deref() {
            Some(theme) => self.copy_design_theme(theme, name)?,
            None => None,
        };
        let names = crate::layouts::layout_looks(&source).map_err(Error::InvalidQuery)?;
        let looks = self.copy_space_looks(&names)?;
        let bytes = copy(theme.as_deref(), &looks)?;
        write_new_layout(&path, &directory, &request.new_id, &bytes)?;
        crate::layouts::read_layout(&self.shared.root, &request.new_id).map_err(Error::InvalidQuery)
    }

    /// Deleting a layout moves its file to `.notes-app/layouts/.deleted/`; nothing is removed.
    pub fn delete_layout_file(
        &self,
        request: crate::layouts::LayoutDeleteRequest,
    ) -> Result<crate::layouts::LayoutDeleteResult> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let bytes = crate::layouts::read_layout_bytes(&self.shared.root, &request.id)
            .map_err(Error::InvalidQuery)?;
        if blake3::hash(&bytes).to_hex().as_str() != request.expected_hash {
            return Err(Error::StalePlan(format!(
                "layout '{}' changed since it was read",
                request.id
            )));
        }
        let path = self.existing_layout_path(&request.id)?;
        let deleted = path
            .parent()
            .ok_or_else(|| Error::UnsafePatch("layout file has no folder".into()))?
            .join(".deleted");
        match fs::symlink_metadata(&deleted) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(Error::UnsafePatch(
                    "the deleted-layouts folder must be a real directory".into(),
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&deleted).map_err(|source| Error::Io {
                    path: deleted.clone(),
                    source,
                })?;
            }
            Err(source) => {
                return Err(Error::Io {
                    path: deleted,
                    source,
                });
            }
        }
        let mut name = format!("{}.json", request.id);
        let mut counter = 1;
        while fs::symlink_metadata(deleted.join(&name)).is_ok() {
            counter += 1;
            name = format!("{}.{counter}.json", request.id);
        }
        let target = deleted.join(&name);
        fs::rename(&path, &target).map_err(|source| Error::Io {
            path: target.clone(),
            source,
        })?;
        Ok(crate::layouts::LayoutDeleteResult { deleted_as: name })
    }

    /// Moves a deleted layout back, only if no layout has taken its ID since.
    pub fn undelete_layout_file(
        &self,
        request: crate::layouts::LayoutUndeleteRequest,
    ) -> Result<crate::layouts::LayoutDocument> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let simple = |name: &str| {
            !name.is_empty()
                && !name.starts_with('.')
                && name.ends_with(".json")
                && !name.contains(['/', '\\'])
        };
        if !crate::layouts::safe_layout_id(&request.id) || !simple(&request.deleted_as) {
            return Err(Error::InvalidQuery(
                "the deleted layout name must be a simple file name".into(),
            ));
        }
        let directory = crate::layouts::ensure_layout_directory(&self.shared.root)?;
        let source = directory.join(".deleted").join(&request.deleted_as);
        let target = directory.join(format!("{}.json", request.id));
        match fs::symlink_metadata(&source) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {}
            _ => {
                return Err(Error::StalePlan(format!(
                    "the deleted copy of layout '{}' is no longer there",
                    request.id
                )));
            }
        }
        if fs::symlink_metadata(&target).is_ok() {
            return Err(Error::StalePlan(format!(
                "layout '{}' already exists",
                request.id
            )));
        }
        fs::rename(&source, &target).map_err(|source| Error::Io {
            path: target.clone(),
            source,
        })?;
        crate::layouts::read_layout(&self.shared.root, &request.id).map_err(Error::InvalidQuery)
    }

    /// Parses a layout editor's JSON text without losing duplicate-key errors, then saves
    /// through the same revision-checked writer as structured layout changes.
    pub fn save_layout_text(
        &self,
        request: crate::layouts::LayoutSaveTextRequest,
    ) -> Result<crate::layouts::LayoutDocument> {
        let parsed = crate::layouts::parse_layout(request.raw_json.as_bytes(), &request.id)
            .map_err(Error::InvalidQuery)?;
        self.save_layout(crate::layouts::LayoutSaveRequest {
            id: request.id,
            raw: parsed.raw,
            expected_hash: request.expected_hash,
        })
    }

    pub fn read_saved_view(&self, id: &str) -> Result<crate::views::SavedViewDocument> {
        let path = crate::views::SavedViewSpec::path_in(&self.shared.root, id)
            .map_err(Error::InvalidQuery)?;
        let registry = self.saved_views()?;
        let view = registry.get(id).cloned().ok_or_else(|| {
            Error::InvalidQuery(format!("saved view '{id}' is missing or invalid"))
        })?;
        let bytes = saved_view_file(&path)?;
        Ok(crate::views::SavedViewDocument {
            view,
            hash: saved_view_hash(&bytes),
        })
    }

    pub fn validate_saved_view(
        &self,
        view: &crate::views::SavedViewSpec,
    ) -> crate::views::SavedViewValidation {
        match view.validate() {
            Ok(()) => crate::views::SavedViewValidation {
                valid: true,
                errors: Vec::new(),
            },
            Err(message) => crate::views::SavedViewValidation {
                valid: false,
                errors: vec![message],
            },
        }
    }

    /// Saves a view under the first free ID made from `name`, or from `fallback` when the name
    /// has nothing to make one from. Nothing is overwritten.
    pub(super) fn save_new_view(
        &self,
        mut view: crate::views::SavedViewSpec,
        name: Option<&str>,
        fallback: &str,
    ) -> Result<crate::views::SavedViewDocument> {
        for id in crate::view_block::generated_view_ids(name, fallback) {
            view.id = id;
            match self.save_saved_view(crate::views::SavedViewSaveRequest {
                view: view.clone(),
                expected_hash: None,
            }) {
                Err(Error::StalePlan(_)) => continue,
                result => return result,
            }
        }
        Err(Error::StalePlan(
            "every generated ID for this view is taken; give it a different name".into(),
        ))
    }

    /// Saves a view only after validating the typed spec and checking the hash the caller
    /// read. Creation uses a no-replace hard link; updates use the same final hash check as
    /// note writes and atomically replace the old file.
    pub fn save_saved_view(
        &self,
        request: crate::views::SavedViewSaveRequest,
    ) -> Result<crate::views::SavedViewDocument> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let crate::views::SavedViewSaveRequest {
            mut view,
            expected_hash,
        } = request;
        view.resolve_tree_defaults(
            &crate::predicates::PredicateRegistry::load(&self.shared.root).unwrap_or_default(),
        );
        view.validate().map_err(Error::InvalidQuery)?;
        let directory = saved_view_directory(&self.shared.root, true)?;
        let path = crate::views::SavedViewSpec::path_in(&self.shared.root, &view.id)
            .map_err(Error::InvalidQuery)?;
        let bytes = serde_json::to_vec_pretty(&view)
            .map_err(|error| Error::InvalidQuery(error.to_string()))?;
        let mut bytes = bytes;
        bytes.push(b'\n');

        match expected_hash.as_deref() {
            None => {
                if fs::symlink_metadata(&path).is_ok() {
                    return Err(Error::StalePlan(format!(
                        "saved view '{}' already exists",
                        view.id
                    )));
                }
                let temporary = directory.join(format!(
                    ".{}.{}.{}.tmp",
                    view.id,
                    std::process::id(),
                    uuid::Uuid::new_v4()
                ));
                let result = (|| -> Result<()> {
                    let mut file = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&temporary)
                        .map_err(|source| Error::Io {
                            path: temporary.clone(),
                            source,
                        })?;
                    file.write_all(&bytes).map_err(|source| Error::Io {
                        path: temporary.clone(),
                        source,
                    })?;
                    file.sync_all().map_err(|source| Error::Io {
                        path: temporary.clone(),
                        source,
                    })?;
                    fs::hard_link(&temporary, &path).map_err(|source| {
                        if source.kind() == std::io::ErrorKind::AlreadyExists {
                            Error::StalePlan(format!(
                                "saved view '{}' was created by another writer",
                                view.id
                            ))
                        } else {
                            Error::Io {
                                path: path.clone(),
                                source,
                            }
                        }
                    })?;
                    #[cfg(unix)]
                    fs::File::open(&directory)
                        .and_then(|directory| directory.sync_all())
                        .map_err(|source| Error::Io {
                            path: directory.clone(),
                            source,
                        })?;
                    Ok(())
                })();
                let _ = fs::remove_file(&temporary);
                result?;
            }
            Some(expected_hash) => {
                let old_bytes = saved_view_file(&path)?;
                if saved_view_hash(&old_bytes) != expected_hash {
                    return Err(Error::StalePlan(format!(
                        "saved view '{}' changed since it was read",
                        view.id
                    )));
                }
                if crate::note::write_atomic(&path, &bytes, expected_hash)
                    .map_err(|source| crate::note::write_error(&path, source))?
                    .is_some()
                {
                    return Err(Error::StalePlan(format!(
                        "saved view '{}' changed while it was being saved",
                        view.id
                    )));
                }
            }
        }

        Ok(crate::views::SavedViewDocument {
            view,
            hash: saved_view_hash(&bytes),
        })
    }

    pub fn run_saved_view(
        &self,
        request: &crate::views::SavedViewRequest,
    ) -> Result<crate::views::SavedViewResult> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.shared.vault.read().unwrap().clone();
        self.shared
            .reader
            .lock()
            .unwrap()
            .run_saved_view(&vault, request)
    }

    /// Compiles a declared context slice (D127) from one published index and vault snapshot.
    /// This is the call `notes context` makes, so the app and the CLI print the same bytes.
    /// It reads only and never writes.
    pub fn compile_context(
        &self,
        request: &crate::context::ContextRequest,
    ) -> Result<crate::context::ContextPacket> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.shared.vault.read().unwrap().clone();
        let reader = self.shared.reader.lock().unwrap();
        crate::context::compile(&vault, &reader, request)
    }

    pub fn run_saved_view_cancellable<F>(
        &self,
        request: &crate::views::SavedViewRequest,
        cancelled: F,
    ) -> Result<crate::views::SavedViewResult>
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        let cancelled = Arc::new(cancelled);
        let _published = loop {
            if cancelled() {
                return Err(Error::InvalidQuery("saved view query was cancelled".into()));
            }
            match self.shared.published.try_read() {
                Ok(guard) => break guard,
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(std::sync::TryLockError::Poisoned(error)) => break error.into_inner(),
            }
        };
        let vault = loop {
            if cancelled() {
                return Err(Error::InvalidQuery("saved view query was cancelled".into()));
            }
            match self.shared.vault.try_read() {
                Ok(guard) => break guard.clone(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(std::sync::TryLockError::Poisoned(error)) => break error.into_inner().clone(),
            }
        };
        let reader = loop {
            if cancelled() {
                return Err(Error::InvalidQuery("saved view query was cancelled".into()));
            }
            match self.shared.reader.try_lock() {
                Ok(guard) => break guard,
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(std::sync::TryLockError::Poisoned(error)) => break error.into_inner(),
            }
        };
        if cancelled() {
            return Err(Error::InvalidQuery("saved view query was cancelled".into()));
        }

        run_query_with_cancellation(&reader, Arc::clone(&cancelled), || {
            reader.run_saved_view_cancellable(&vault, request, &|| cancelled())
        })
    }

    pub(super) fn layout_panel_view_spec(
        &self,
        layout_id: &str,
        panel_id: &str,
    ) -> Result<crate::views::SavedViewSpec> {
        fn find_panels<'a>(
            node: &'a crate::layouts::LayoutNode,
            panel_id: &str,
            found: &mut Vec<&'a crate::layouts::LayoutPanelEntry>,
        ) {
            match node {
                crate::layouts::LayoutNode::Split { children, .. } => {
                    for child in children {
                        find_panels(&child.node, panel_id, found);
                    }
                }
                crate::layouts::LayoutNode::Tabs { panels, .. } => {
                    found.extend(panels.iter().filter(|panel| {
                        !matches!(panel, crate::layouts::LayoutPanelEntry::Placeholder { .. })
                            && panel.id() == Some(panel_id)
                    }));
                }
                crate::layouts::LayoutNode::Placeholder { .. } => {}
            }
        }

        let layout =
            crate::layouts::read_layout(&self.shared.root, layout_id).map_err(|message| {
                Error::InvalidQuery(format!("layout '{layout_id}' could not be read: {message}"))
            })?;
        let mut found = Vec::new();
        find_panels(&layout.spec.root, panel_id, &mut found);
        for dock in &layout.spec.docks {
            find_panels(&dock.root, panel_id, &mut found);
        }
        for piece in &layout.spec.floating {
            find_panels(&piece.root, panel_id, &mut found);
        }
        let panel = match found.as_slice() {
            [panel] => *panel,
            [] => {
                return Err(Error::InvalidQuery(format!(
                    "panel '{panel_id}' is missing from layout '{layout_id}'"
                )));
            }
            _ => {
                return Err(Error::InvalidQuery(format!(
                    "panel '{panel_id}' appears more than once in layout '{layout_id}'"
                )));
            }
        };

        let kind = match panel.kind() {
            "list" => crate::views::SavedViewKind::List,
            "table" => crate::views::SavedViewKind::Table,
            "board" => crate::views::SavedViewKind::Board,
            "tree" => crate::views::SavedViewKind::Tree,
            "graph" => crate::views::SavedViewKind::Graph,
            _ => {
                return Err(Error::InvalidQuery(format!(
                    "panel '{panel_id}' in layout '{layout_id}' is not a view panel"
                )));
            }
        };
        let id = panel.id().ok_or_else(|| {
            Error::InvalidQuery(format!(
                "panel '{panel_id}' in layout '{layout_id}' has no ID"
            ))
        })?;
        let name = panel.name().ok_or_else(|| {
            Error::InvalidQuery(format!(
                "panel '{panel_id}' in layout '{layout_id}' has no name"
            ))
        })?;
        let source = panel.source().ok_or_else(|| {
            Error::InvalidQuery(format!(
                "panel '{panel_id}' in layout '{layout_id}' has an invalid source"
            ))
        })?;
        let source_object = source.as_object().ok_or_else(|| {
            Error::InvalidQuery(format!(
                "panel '{panel_id}' in layout '{layout_id}' has an invalid source"
            ))
        })?;
        let mut source_entries = source_object.iter();
        let Some((source_kind, source_value)) = source_entries.next() else {
            return Err(Error::InvalidQuery(format!(
                "panel '{panel_id}' in layout '{layout_id}' has an invalid source"
            )));
        };
        if source_entries.next().is_some() {
            return Err(Error::InvalidQuery(format!(
                "panel '{panel_id}' in layout '{layout_id}' has an invalid source"
            )));
        }
        let view = if source_kind == "view" {
            let view_id = source_value.as_str().ok_or_else(|| {
                Error::InvalidQuery(format!(
                    "panel '{panel_id}' in layout '{layout_id}' has an invalid saved view ID"
                ))
            })?;
            crate::views::SavedViewRegistry::load(&self.shared.root)
                .get(view_id)
                .cloned()
                .ok_or_else(|| {
                    Error::InvalidQuery(format!(
                        "saved view '{view_id}' referenced by panel '{panel_id}' in layout '{layout_id}' is missing or invalid"
                    ))
                })?
        } else if kind == crate::views::SavedViewKind::Board {
            // A layout panel declares no grouping field, so only a saved view can draw a board.
            return Err(Error::InvalidQuery(format!(
                "panel '{panel_id}' in layout '{layout_id}' is a board, which needs a saved view that says what to group by"
            )));
        } else {
            let source = if source_kind == "focus" && source_value == &Value::Bool(true) {
                crate::views::SavedViewSource::Name("focus".into())
            } else {
                let source_value = source_value.as_str().ok_or_else(|| {
                    Error::InvalidQuery(format!(
                        "panel '{panel_id}' in layout '{layout_id}' has an invalid source"
                    ))
                })?;
                let mut selector = crate::views::SavedViewSelector {
                    scope: Some(crate::query::QueryScope::Notes),
                    schema: None,
                    folder: None,
                    tag: None,
                    links_to: None,
                    links_from: None,
                    expression: None,
                };
                match source_kind.as_str() {
                    "folder" => selector.folder = Some(source_value.into()),
                    "tag" => selector.tag = Some(source_value.into()),
                    "schema" => selector.schema = Some(source_value.into()),
                    "expression" => selector.expression = Some(source_value.into()),
                    _ => {
                        return Err(Error::InvalidQuery(format!(
                            "panel '{panel_id}' in layout '{layout_id}' has an unsupported source"
                        )));
                    }
                }
                crate::views::SavedViewSource::Selector(selector)
            };
            let tree = match panel {
                crate::layouts::LayoutPanelEntry::Tree { tree, .. } => tree.clone(),
                _ => None,
            };
            crate::views::SavedViewSpec {
                id: panel_view_id(id),
                name: name.into(),
                kind,
                source,
                fields: Vec::new(),
                sort: Vec::new(),
                group_by: None,
                column_field: None,
                tree,
                edge_predicates: Vec::new(),
                rules: Vec::new(),
                on_drop: None,
                on_connect: None,
                lens: None,
                canvas: crate::graph::GraphCanvas::default(),
            }
        };
        Ok(view)
    }

    /// Resolves a declared layout panel from disk and runs it with only the device-local
    /// column and sort overrides supplied by the renderer.
    pub fn run_layout_panel_view(
        &self,
        request: &crate::views::LayoutPanelViewRequest,
    ) -> Result<crate::views::SavedViewResult> {
        let view = self.layout_panel_view_spec(&request.layout_id, &request.panel_id)?;
        let request_view = crate::views::SavedViewRequest {
            id: view.id.clone(),
            focused_note: request.focused_note.clone(),
            cursor: request.cursor.clone(),
            page_size: request.page_size,
            today: request.today.clone(),
            view: Some(view),
            overrides: request.overrides.clone(),
        };
        let _published = self.shared.published.read().unwrap();
        let vault = self.shared.vault.read().unwrap().clone();
        let mut result = self.shared.reader.lock().unwrap().run_saved_view_filtered(
            &vault,
            &request_view,
            request.filter.as_deref(),
            &|| false,
        )?;
        // The panel asked by its own ID and checks the answer by it.
        if result.view_id == panel_view_id(&request.panel_id) {
            result.view_id = request.panel_id.clone();
        }
        Ok(result)
    }

    /// Saves a declared panel using its source from the layout file, without receiving its
    /// expression text from the renderer.
    pub fn save_layout_panel_view(
        &self,
        request: crate::views::LayoutPanelViewSaveRequest,
    ) -> Result<crate::views::SavedViewDocument> {
        let mut view = self.layout_panel_view_spec(&request.layout_id, &request.panel_id)?;
        if let Some(kind) = request.kind
            && kind != view.kind
        {
            // Only these two draw the same rows from the same fields.
            use crate::views::SavedViewKind::{List, Table};
            let flat = |kind| matches!(kind, List | Table);
            if !flat(view.kind) || !flat(kind) {
                return Err(Error::InvalidQuery(
                    "only a list or a table can be saved as the other".into(),
                ));
            }
            view.kind = kind;
        }
        view.id = request.id;
        view.name = request.name;
        view.fields = request.fields;
        view.sort = request.sort;
        self.save_saved_view(crate::views::SavedViewSaveRequest {
            view,
            expected_hash: None,
        })
    }

    pub fn saved_view_write_back(
        &self,
        request: crate::views::SavedViewWriteBack,
    ) -> Result<crate::views::SavedViewWriteBackOutcome> {
        self.writable()?;
        let registry = self.saved_views()?;
        match request {
            crate::views::SavedViewWriteBack::Drop {
                view_id,
                note_path,
                base,
                target,
                value,
            } => {
                let view = registry.get(&view_id).ok_or_else(|| {
                    Error::InvalidQuery(format!("saved view '{view_id}' is missing or invalid"))
                })?;
                let key = view
                    .on_drop
                    .as_ref()
                    .map(|action| action.set.as_str())
                    .ok_or_else(|| Error::InvalidQuery("view has no on_drop action".into()))?;
                let exists = self.has_droppable_property(&note_path, &base, &target, key)?;
                Ok(
                    match self.patch_property(
                        &note_path,
                        &base,
                        target,
                        key,
                        if exists {
                            PropertyPatch::Set(value)
                        } else {
                            PropertyPatch::Add(value)
                        },
                    )? {
                        SaveOutcome::Saved { revision } => {
                            crate::views::SavedViewWriteBackOutcome::Saved { revision }
                        }
                        SaveOutcome::Conflict { disk } => {
                            crate::views::SavedViewWriteBackOutcome::Conflict {
                                disk: Some(disk),
                                reason: None,
                            }
                        }
                    },
                )
            }
            crate::views::SavedViewWriteBack::Connect {
                view_id,
                source_path,
                target_path,
                base,
                target,
                predicate,
                replace_of,
                replace_app_revision,
                confirmed_domain_range,
            } => {
                let view = registry.get(&view_id).ok_or_else(|| {
                    Error::InvalidQuery(format!("saved view '{view_id}' is missing or invalid"))
                })?;
                if !view
                    .connect_predicates()
                    .iter()
                    .any(|item| item == &predicate)
                {
                    return Err(Error::InvalidQuery(
                        "relation was not offered by this view's on_connect action".into(),
                    ));
                }
                let vault = self.vault();
                match self.check_note(&source_path, &base)? {
                    NoteState::Unchanged => {}
                    NoteState::Changed { disk } => {
                        return Ok(crate::views::SavedViewWriteBackOutcome::Conflict {
                            disk: Some(disk),
                            reason: None,
                        });
                    }
                    NoteState::Missing => return Err(Error::NotANote(source_path)),
                }
                let target_entry = vault.lookup(&target_path)?;
                if target_entry.kind != EntryKind::Note {
                    return Err(Error::NotANote(target_path));
                }
                let target_name = target_path
                    .strip_suffix(".md")
                    .or_else(|| target_path.strip_suffix(".MD"))
                    .unwrap_or(&target_path);
                let link = Value::String(format!("[[{target_name}]]"));
                let (storage, indexed) = {
                    let reader = self.shared.reader.lock().unwrap();
                    (
                        reader.field_storage(&source_path, &predicate)?,
                        // Refuses a value held both in the file and by the app.
                        reader.direct_property_value(&source_path, &target, &predicate)?,
                    )
                };
                let authored = if storage.as_deref() == Some("app") {
                    None
                } else {
                    self.markdown_relation(&source_path, &target, &predicate)?
                };
                let written = authored.is_some();
                let registry = crate::predicates::PredicateRegistry::load(&self.shared.root)
                    .map_err(|error| Error::Catalog(error.to_string()))?;
                let definition = registry.definitions.get(&predicate).ok_or_else(|| {
                    Error::InvalidQuery(format!(
                        "on_connect relation '{predicate}' is not declared"
                    ))
                })?;
                if let Some(diagnostic) = registry.diagnostics.iter().find(|diagnostic| {
                    diagnostic.code == "predicate_invalid_list"
                        && diagnostic.predicate.as_deref() == Some(predicate.as_str())
                }) {
                    return Err(Error::InvalidQuery(diagnostic.message.clone()));
                }
                let mut failed_sides = Vec::new();
                if !definition.domain.is_empty() || !definition.range.is_empty() {
                    let _published = self.shared.published.read().unwrap();
                    let reader = self.shared.reader.lock().unwrap();
                    if !definition.domain.is_empty() {
                        let source_schemas = reader.note_schema_ids(&source_path)?;
                        if !definition
                            .domain
                            .iter()
                            .any(|schema| source_schemas.contains(schema))
                        {
                            failed_sides.push(crate::views::SavedViewConnectFailureSide::Domain);
                        }
                    }
                    if !definition.range.is_empty() {
                        let target_schemas = reader.note_schema_ids(&target_path)?;
                        if !definition
                            .range
                            .iter()
                            .any(|schema| target_schemas.contains(schema))
                        {
                            failed_sides.push(crate::views::SavedViewConnectFailureSide::Range);
                        }
                    }
                }
                if !failed_sides.is_empty()
                    && confirmed_domain_range.as_ref() != Some(&failed_sides)
                {
                    return Ok(
                        crate::views::SavedViewWriteBackOutcome::DomainRangeConfirmationRequired {
                            failed_sides,
                        },
                    );
                }
                let many =
                    definition.cardinality != Some(crate::predicates::PredicateCardinality::One);
                let app_state = if storage.as_deref() == Some("app") {
                    let entity = property_entity(&self.shared.catalog, &source_path, &target)?;
                    let state = self.app_property(&entity, &predicate)?;
                    if state.conflicted {
                        return Err(Error::Catalog(format!(
                            "app-stored relation '{predicate}' has competing values; resolve them before connecting"
                        )));
                    }
                    Some((entity, state))
                } else {
                    None
                };
                let existing = match app_state.as_ref() {
                    Some((_, state)) => state.value.clone().or(indexed),
                    None => authored,
                };
                let existing = existing.filter(|value| !value.is_null());
                if many && (replace_of.is_some() || replace_app_revision.is_some()) {
                    return Err(Error::InvalidQuery(
                        "replace_of is only valid for a cardinality-one relation".into(),
                    ));
                }
                if let Some(replace_of) = replace_of.as_ref() {
                    if existing.as_ref() != Some(replace_of) {
                        return Ok(crate::views::SavedViewWriteBackOutcome::Conflict {
                            disk: None,
                            reason: Some(
                                "The relation changed after confirmation was requested.".into(),
                            ),
                        });
                    }
                    if let Some((_, state)) = app_state.as_ref() {
                        if replace_app_revision.as_ref() != Some(&state.heads) {
                            return Ok(crate::views::SavedViewWriteBackOutcome::Conflict {
                                disk: None,
                                reason: Some("The app-stored relation changed after confirmation was requested.".into()),
                            });
                        }
                    } else if replace_app_revision.is_some() {
                        return Err(Error::InvalidQuery(
                            "replace_app_revision is only valid for app-stored relations".into(),
                        ));
                    }
                } else if replace_app_revision.is_some() {
                    return Err(Error::InvalidQuery(
                        "replace_app_revision requires replace_of".into(),
                    ));
                }
                let value = if many {
                    let mut values = match existing.as_ref() {
                        None | Some(Value::Null) => Vec::new(),
                        Some(Value::Array(values)) => values.clone(),
                        Some(Value::String(value)) => vec![Value::String(value.clone())],
                        Some(_) => {
                            return Err(Error::UnsafePatch(format!(
                                "relation '{predicate}' is not stored as a link list"
                            )));
                        }
                    };
                    if !values.contains(&link) {
                        values.push(link);
                    }
                    Value::Array(values)
                } else {
                    if existing.as_ref().is_some_and(|existing| existing != &link)
                        && replace_of.is_none()
                    {
                        let app_revision = app_state.as_ref().map(|(_, state)| state.heads.clone());
                        return Ok(
                            crate::views::SavedViewWriteBackOutcome::ConfirmationRequired {
                                existing: existing.clone().expect("checked above"),
                                app_revision,
                            },
                        );
                    }
                    link
                };
                if let Some((entity, state)) = app_state {
                    if state.value.as_ref() == Some(&value) {
                        return Ok(crate::views::SavedViewWriteBackOutcome::Saved {
                            revision: base,
                        });
                    }
                    let expected_heads = replace_app_revision
                        .as_deref()
                        .filter(|_| replace_of.is_some())
                        .unwrap_or(&state.heads);
                    match self.set_app_property(&entity, &predicate, value, expected_heads) {
                        Ok(_) => {}
                        Err(Error::Catalog(message))
                            if message == "app-property revision conflict" =>
                        {
                            return Ok(crate::views::SavedViewWriteBackOutcome::Conflict {
                                disk: None,
                                reason: Some(
                                    "The app-stored relation changed before it could be saved."
                                        .into(),
                                ),
                            });
                        }
                        Err(error) => return Err(error),
                    }
                    return Ok(crate::views::SavedViewWriteBackOutcome::Saved { revision: base });
                }
                Ok(
                    match self.patch_property(
                        &source_path,
                        &base,
                        target,
                        &predicate,
                        if written {
                            PropertyPatch::Set(value)
                        } else {
                            PropertyPatch::Add(value)
                        },
                    )? {
                        SaveOutcome::Saved { revision } => {
                            crate::views::SavedViewWriteBackOutcome::Saved { revision }
                        }
                        SaveOutcome::Conflict { disk } => {
                            crate::views::SavedViewWriteBackOutcome::Conflict {
                                disk: Some(disk),
                                reason: None,
                            }
                        }
                    },
                )
            }
        }
    }
}
