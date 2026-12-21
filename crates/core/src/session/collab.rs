//! Real-time collaboration on an open live session (W7).

use super::*;

impl VaultSession {
    /// Shares an open live session when the vault's `collab.json` covers its note (W7).
    ///
    /// The first device to share a note writes a seed entry: the note's saved text and its
    /// byte layout. Every later device joins from the logs; its editor gets the edits that
    /// bring it to the shared text at `revision`, applied without history. A note that is
    /// not covered stays a local session (`Off`). One whose logs are not complete yet is not
    /// joined until they are (`Waiting`), so a half-synced log is never taken for the text.
    pub fn collab_open(&self, key: &str, revision: u32) -> Result<crate::collab::CollabSync> {
        use crate::collab::{CollabState, EntryKind, TextStyle};
        let (path, base_source, dirty) = {
            let docs = self.live.lock().unwrap();
            let session = docs
                .get(key)
                .ok_or_else(|| Error::Live(format!("no live document is open for {key}")))?;
            if session.collab_link.is_some() {
                return Ok(self.collab_state_of(session, Vec::new(), None));
            }
            (
                session.path.clone(),
                session.base_source.clone(),
                session.doc.source() != session.base_source,
            )
        };
        let (config, _) = crate::collab::CollabConfig::load(&self.shared.root);
        if !config.covers(&path) {
            return Ok(Self::collab_reply(CollabState::Off));
        }
        if self.shared.read_only {
            return Ok(Self::collab_reply(CollabState::Unsupported {
                reason: "the vault is open read-only".into(),
            }));
        }
        let Some(own_style) = TextStyle::of(&base_source) else {
            return Ok(Self::collab_reply(CollabState::Unsupported {
                reason: "the note mixes line endings, and sharing it would normalize them (D41)"
                    .into(),
            }));
        };
        if dirty {
            return Ok(Self::collab_reply(CollabState::Unsupported {
                reason: "the note has local text that is not saved yet".into(),
            }));
        }
        let entity = {
            let id = match self.note_identity_id(&path)? {
                Some(id) => id,
                None => self.shared.catalog.ensure_note_identity(&path)?,
            };
            self.shared.catalog.resolve_note_entity(&id)
        };
        let device = self.shared.catalog.device_id();
        let root = self.shared.root.clone();
        let io = |error: std::io::Error| Error::Collab(format!("collaboration log: {error}"));

        let _save = self.shared.save_lock.lock().unwrap();
        let read = crate::collab::read_log(&root, &entity, &BTreeMap::new()).map_err(io)?;
        if let Some(stop) = read.incomplete.first() {
            let mut backoff = crate::collab::Backoff::default();
            return Ok(Self::collab_reply(CollabState::Waiting {
                retry_in_ms: backoff.next_delay().as_millis() as u64,
                reason: format!("sync incomplete: {}", stop.reason),
            }));
        }
        let mut writer = crate::collab::LogWriter::open(&root, &entity, &device).map_err(io)?;
        let mut applied = BTreeMap::new();
        let seeds: Vec<&crate::collab::LogEntry> = read
            .entries
            .iter()
            .filter(|entry| entry.kind == EntryKind::Seed)
            .collect();
        if let Some(other) = seeds.iter().find(|seed| seed.update != seeds[0].update) {
            return Ok(Self::collab_reply(CollabState::Unsupported {
                reason: format!(
                    "two devices started sharing this note from different text (device {})",
                    other.device_id
                ),
            }));
        }
        let (binding, style, seed) = if read.entries.is_empty() {
            let editor_text = crate::source_offset::SourceOffsetMap::new(base_source.as_bytes())
                .map_err(|error| Error::Collab(error.to_string()))?
                .editor_text()
                .to_owned();
            let seed = crate::collab::seed_update(&editor_text);
            let sequence = writer
                .append(EntryKind::Seed, Some(own_style), &seed)
                .map_err(io)?;
            applied.insert(device.clone(), sequence);
            let binding = crate::collab::YrsSessionBinding::from_update(&seed)
                .map_err(|error| Error::Collab(error.to_string()))?;
            (binding, own_style, Some(seed))
        } else {
            let updates: Vec<&[u8]> = read.entries.iter().map(|e| e.update.as_slice()).collect();
            let binding = crate::collab::YrsSessionBinding::from_updates(&updates)
                .map_err(|error| Error::Collab(error.to_string()))?;
            for entry in &read.entries {
                applied.insert(entry.device_id.clone(), entry.sequence);
            }
            let style = seeds
                .first()
                .and_then(|seed| seed.style)
                .unwrap_or(own_style);
            (
                binding,
                style,
                seeds.first().map(|seed| seed.update.clone()),
            )
        };

        let mut docs = self.live.lock().unwrap();
        let session = docs
            .get_mut(key)
            .ok_or_else(|| Error::Live(format!("no live document is open for {key}")))?;
        let before = crate::source_offset::SourceOffsetMap::new(session.doc.source().as_bytes())
            .map_err(|error| Error::Collab(error.to_string()))?
            .editor_text()
            .to_owned();
        let edits = crate::collab::diff_editor_text(&before, &binding.text())
            .map_err(|error| Error::Collab(error.to_string()))?;
        let mut parse = None;
        if !edits.is_empty() {
            session
                .doc
                .apply(std::slice::from_ref(&edits), revision)
                .map_err(|error| Error::Collab(error.to_string()))?;
            parse = Some(session.doc.parse());
        }
        session.collab = Some(binding);
        session.collab_link = Some(crate::collab::CollabLink {
            entity,
            style,
            seed,
            applied,
            writer,
            backoff: crate::collab::Backoff::default(),
            state: CollabState::Synced,
        });
        let batches = if edits.is_empty() {
            Vec::new()
        } else {
            vec![edits]
        };
        Ok(self.collab_state_of(session, batches, parse))
    }

    /// One sync pass: writes any local updates still queued, then applies every complete
    /// update other devices have added since the last pass (W7 step 2). The editor applies
    /// the returned batches without history; the live document moves to `revision` when
    /// there are any. A device whose log stops early is retried after the backoff delay.
    pub fn collab_pull(&self, key: &str, revision: u32) -> Result<crate::collab::CollabSync> {
        use crate::collab::{CollabState, EntryKind};
        let root = self.shared.root.clone();
        let _save = self.shared.save_lock.lock().unwrap();
        let mut docs = self.live.lock().unwrap();
        let session = docs
            .get_mut(key)
            .ok_or_else(|| Error::Live(format!("no live document is open for {key}")))?;
        let (Some(binding), Some(link)) = (session.collab.as_mut(), session.collab_link.as_mut())
        else {
            return Ok(Self::collab_reply(CollabState::Off));
        };
        if matches!(link.state, CollabState::Unsupported { .. }) {
            return Ok(self.collab_state_of(session, Vec::new(), None));
        }
        let mut stopped = Self::collab_flush_local(binding, link);
        let read = match crate::collab::read_log(&root, &link.entity, &link.applied) {
            Ok(read) => read,
            Err(error) => {
                link.wait(format!("the collaboration log could not be read: {error}"));
                return Ok(self.collab_state_of(session, Vec::new(), None));
            }
        };
        let own = link.writer.device_id().to_string();
        let mut batches = Vec::new();
        let mut blocked = std::collections::BTreeSet::new();
        for entry in read.entries {
            if blocked.contains(&entry.device_id) {
                continue;
            }
            if entry.kind == EntryKind::Seed {
                match &link.seed {
                    Some(seed) if *seed != entry.update => {
                        // Never merge a second starting text into the first.
                        link.state = CollabState::Unsupported {
                            reason: format!(
                                "device {} started sharing this note from different text",
                                entry.device_id
                            ),
                        };
                        blocked.insert(entry.device_id.clone());
                        continue;
                    }
                    Some(_) => {}
                    None => link.seed = Some(entry.update.clone()),
                }
            }
            match binding.apply_remote_update(&entry.update) {
                Ok(edits) => {
                    if !edits.is_empty() {
                        batches.push(edits);
                    }
                    link.applied.insert(entry.device_id.clone(), entry.sequence);
                    if entry.device_id != own {
                        link.backoff.reset();
                    }
                }
                Err(error) => {
                    stopped.get_or_insert_with(|| {
                        format!(
                            "update {} from device {} could not be applied: {error}",
                            entry.sequence, entry.device_id
                        )
                    });
                    blocked.insert(entry.device_id.clone());
                }
            }
        }
        if let Some(stop) = read.incomplete.first() {
            stopped.get_or_insert_with(|| format!("sync incomplete: {}", stop.reason));
        }
        let mut parse = None;
        if !batches.is_empty() {
            session
                .doc
                .apply(&batches, revision)
                .map_err(|error| Error::Collab(error.to_string()))?;
            parse = Some(session.doc.parse());
        }
        let link = session.collab_link.as_mut().expect("checked above");
        if !matches!(
            link.state,
            CollabState::Unsupported { .. } | CollabState::Paused { .. }
        ) {
            match stopped {
                Some(reason) => {
                    link.wait(reason);
                }
                None => link.state = CollabState::Synced,
            }
        }
        Ok(self.collab_state_of(session, batches, parse))
    }

    /// Writes the converged text to the note's `.md` file when this device holds (or can
    /// take) the materialization lease (W7 step 3). The write goes through the ordinary
    /// revision-checked save, so it carries a write token and the watcher ignores it. When
    /// the file holds bytes that no materialization wrote, writing pauses and the state
    /// names them for the three-way compare (REQ-EDT-16). Another device's live lease means it
    /// writes; this device only checks the file.
    pub fn collab_materialize(&self, key: &str) -> Result<crate::collab::CollabSync> {
        use crate::collab::{CollabState, MarkerRead};
        let root = self.shared.root.clone();
        let (path, entity, rendered, base_hash, device) = {
            let docs = self.live.lock().unwrap();
            let session = docs
                .get(key)
                .ok_or_else(|| Error::Live(format!("no live document is open for {key}")))?;
            let (Some(binding), Some(link)) =
                (session.collab.as_ref(), session.collab_link.as_ref())
            else {
                return Ok(Self::collab_reply(CollabState::Off));
            };
            if matches!(link.state, CollabState::Unsupported { .. }) {
                return Ok(self.collab_state_of(session, Vec::new(), None));
            }
            (
                session.path.clone(),
                link.entity.clone(),
                link.style.render(&binding.text()),
                blake3::hash(session.base_source.as_bytes())
                    .to_hex()
                    .to_string(),
                link.writer.device_id().to_string(),
            )
        };
        let rendered_hash = blake3::hash(rendered.as_bytes()).to_hex().to_string();
        let disk = match self.vault().read_note(&path) {
            Ok(file) => file,
            Err(error) => {
                return self.collab_set_state(key, |link| {
                    link.wait(format!("the note could not be read: {error}"))
                });
            }
        };
        let disk_hash = disk.revision.hash.clone();
        let mut marker = match crate::collab::read_marker(&root, &entity) {
            MarkerRead::Present(marker) => marker,
            MarkerRead::Absent => crate::collab::Marker::default(),
            MarkerRead::Unreadable(reason) => {
                return self.collab_set_state(key, |link| {
                    link.wait(format!(
                        "the materialization marker is not synced: {reason}"
                    ))
                });
            }
        };
        let now = crate::collab::now_ms();
        if marker.paused_disk_hash.as_deref() == Some(disk_hash.as_str()) {
            return self.collab_set_state(key, |link| {
                link.state = CollabState::Paused {
                    disk_hash: disk_hash.clone(),
                };
                link.state.clone()
            });
        }
        let other_holds = marker.held_by_other(&device, now);
        let known = disk_hash == rendered_hash
            || marker.materialized_hash.as_deref() == Some(disk_hash.as_str())
            || disk_hash == base_hash;
        if !known {
            if other_holds {
                // The holder's marker may not have synced yet: check again later (D118).
                return self.collab_set_state(key, |link| {
                    link.wait("the file changed and the device writing it has not confirmed it yet")
                });
            }
            marker.take(&device, now);
            marker.paused_disk_hash = Some(disk_hash.clone());
            if let Err(error) = crate::collab::write_marker(&root, &entity, &marker) {
                return self.collab_set_state(key, |link| {
                    link.wait(format!(
                        "the materialization marker could not be written: {error}"
                    ))
                });
            }
            return self.collab_set_state(key, |link| {
                link.state = CollabState::Paused {
                    disk_hash: disk_hash.clone(),
                };
                link.state.clone()
            });
        }
        if let Some(text) = disk.text() {
            // A materialization by any device is the session's new saved base.
            self.mark_live_saved(&path, text);
        }
        if other_holds || disk_hash == rendered_hash {
            if disk_hash == rendered_hash
                && !other_holds
                && marker.materialized_hash.as_deref() != Some(rendered_hash.as_str())
            {
                marker.take(&device, now);
                marker.materialized_hash = Some(rendered_hash.clone());
                marker.paused_disk_hash = None;
                let _ = crate::collab::write_marker(&root, &entity, &marker);
            }
            return self.collab_set_state(key, |link| {
                if matches!(link.state, CollabState::Paused { .. }) {
                    link.state = CollabState::Synced;
                }
                link.state.clone()
            });
        }
        marker.take(&device, now);
        marker.paused_disk_hash = None;
        if let Err(error) = crate::collab::write_marker(&root, &entity, &marker) {
            return self.collab_set_state(key, |link| {
                link.wait(format!(
                    "the materialization lease could not be taken: {error}"
                ))
            });
        }
        match self.save_note(&path, &rendered, &disk.revision) {
            Ok(SaveOutcome::Saved { .. }) => {
                marker.materialized_hash = Some(rendered_hash);
                let written = crate::collab::write_marker(&root, &entity, &marker);
                self.collab_set_state(key, |link| match written {
                    Ok(()) => {
                        link.backoff.reset();
                        if matches!(link.state, CollabState::Paused { .. }) {
                            link.state = CollabState::Synced;
                        }
                        link.state.clone()
                    }
                    Err(error) => link.wait(format!(
                        "the materialization marker could not be written: {error}"
                    )),
                })
            }
            Ok(SaveOutcome::Conflict { .. }) => self.collab_set_state(key, |link| {
                link.wait("the file changed while it was being written")
            }),
            Err(error) => self.collab_set_state(key, |link| {
                link.wait(format!("the note could not be written: {error}"))
            }),
        }
    }

    /// Finishes a three-way compare on a paused shared note (REQ-EDT-16): `text` is the editor
    /// text the person confirmed, checked against the file they compared with
    /// (`disk_hash`). The text becomes one local Yrs transaction, and the note is written
    /// with it at once, which ends the pause for every device.
    pub fn collab_resolve(
        &self,
        key: &str,
        revision: u32,
        text: &str,
        disk_hash: &str,
    ) -> Result<crate::collab::CollabSync> {
        use crate::collab::CollabState;
        let root = self.shared.root.clone();
        let path = {
            let docs = self.live.lock().unwrap();
            docs.get(key)
                .filter(|session| session.collab_link.is_some())
                .map(|session| session.path.clone())
                .ok_or_else(|| Error::Collab(format!("{key} is not a shared session")))?
        };
        let disk = self.vault().read_note(&path)?;
        if disk.revision.hash != disk_hash {
            return Err(Error::CollabStaleDisk(format!(
                "{path} changed again since the compare opened"
            )));
        }
        let (entity, rendered, batches, parse, device) = {
            let _save = self.shared.save_lock.lock().unwrap();
            let mut docs = self.live.lock().unwrap();
            let session = docs
                .get_mut(key)
                .ok_or_else(|| Error::Live(format!("no live document is open for {key}")))?;
            let binding = session
                .collab
                .as_mut()
                .expect("shared session has a binding");
            let edits = binding
                .replace_text(text)
                .map_err(|error| Error::Collab(error.to_string()))?;
            binding.split_undo_step();
            let link = session.collab_link.as_mut().expect("checked above");
            Self::collab_flush_local(binding, link);
            let rendered = link.style.render(&binding.text());
            let entity = link.entity.clone();
            let device = link.writer.device_id().to_string();
            let mut parse = None;
            let mut batches = Vec::new();
            if !edits.is_empty() {
                session
                    .doc
                    .apply(std::slice::from_ref(&edits), revision)
                    .map_err(|error| Error::Collab(error.to_string()))?;
                parse = Some(session.doc.parse());
                batches.push(edits);
            }
            (entity, rendered, batches, parse, device)
        };
        let mut marker = match crate::collab::read_marker(&root, &entity) {
            crate::collab::MarkerRead::Present(marker) => marker,
            _ => crate::collab::Marker::default(),
        };
        match self.save_note(&path, &rendered, &disk.revision)? {
            SaveOutcome::Saved { revision: saved } => {
                marker.take(&device, crate::collab::now_ms());
                marker.paused_disk_hash = None;
                marker.materialized_hash = Some(saved.hash);
                crate::collab::write_marker(&root, &entity, &marker).map_err(|error| {
                    Error::Collab(format!(
                        "the materialization marker could not be written: {error}"
                    ))
                })?;
            }
            SaveOutcome::Conflict { .. } => {
                return Err(Error::CollabStaleDisk(format!(
                    "{path} changed again while it was being written"
                )));
            }
        }
        let docs = self.live.lock().unwrap();
        let session = docs
            .get(key)
            .ok_or_else(|| Error::Live(format!("no live document is open for {key}")))?;
        let mut reply = self.collab_state_of(session, batches, parse);
        drop(docs);
        reply.state = self
            .collab_set_state(key, |link| {
                link.backoff.reset();
                link.state = CollabState::Synced;
                link.state.clone()
            })?
            .state;
        Ok(reply)
    }

    /// Undoes (or redoes) this device's last text step on a shared note with Yrs's
    /// `UndoManager`, leaving other devices' edits in place (W7 step 5, D108). The edits
    /// come back like remote ones (no history) and are written to this device's log.
    pub fn collab_undo(
        &self,
        key: &str,
        revision: u32,
        redo: bool,
    ) -> Result<crate::collab::CollabSync> {
        let _save = self.shared.save_lock.lock().unwrap();
        let mut docs = self.live.lock().unwrap();
        let session = docs
            .get_mut(key)
            .ok_or_else(|| Error::Live(format!("no live document is open for {key}")))?;
        let (Some(binding), Some(link)) = (session.collab.as_mut(), session.collab_link.as_mut())
        else {
            return Err(Error::Collab(format!("{key} is not a shared session")));
        };
        let edits = binding
            .undo_step(redo)
            .map_err(|error| Error::Collab(error.to_string()))?;
        Self::collab_flush_local(binding, link);
        let mut batches = Vec::new();
        let mut parse = None;
        if let Some(edits) = edits.filter(|edits| !edits.is_empty()) {
            session
                .doc
                .apply(std::slice::from_ref(&edits), revision)
                .map_err(|error| Error::Collab(error.to_string()))?;
            parse = Some(session.doc.parse());
            batches.push(edits);
        }
        Ok(self.collab_state_of(session, batches, parse))
    }

    /// Starts a new undo step on a shared note, so the next edit is undone on its own
    /// (an app-value step or a cursor jump came between, D108).
    pub fn collab_split_undo(&self, key: &str) -> Result<()> {
        let mut docs = self.live.lock().unwrap();
        if let Some(binding) = docs
            .get_mut(key)
            .and_then(|session| session.collab.as_mut())
        {
            binding.split_undo_step();
        }
        Ok(())
    }

    /// Releases this device's materialization lease when the last shared view of a note
    /// closes, so a peer can take over at once. A paused note keeps its marker.
    pub(super) fn collab_release(&self, entity: &str, device: &str) {
        let root = &self.shared.root;
        if let crate::collab::MarkerRead::Present(mut marker) =
            crate::collab::read_marker(root, entity)
            && marker.holder.as_deref() == Some(device)
            && marker.paused_disk_hash.is_none()
        {
            marker.holder = None;
            marker.lease_expires_at_ms = 0;
            let _ = crate::collab::write_marker(root, entity, &marker);
        }
    }

    /// Writes the queued local updates to this device's log, in order. Returns why it
    /// stopped, with the rest still queued, if a write failed.
    pub(super) fn collab_flush_local(
        binding: &mut crate::collab::YrsSessionBinding,
        link: &mut crate::collab::CollabLink,
    ) -> Option<String> {
        let mut updates = binding.take_local_updates().into_iter();
        while let Some(update) = updates.next() {
            match link
                .writer
                .append(crate::collab::EntryKind::Update, None, &update)
            {
                Ok(sequence) => {
                    let own = link.writer.device_id().to_string();
                    link.applied.insert(own, sequence);
                }
                Err(error) => {
                    let mut rest = vec![update];
                    rest.extend(updates);
                    binding.requeue_local_updates(rest);
                    let reason = format!("a local update could not be written: {error}");
                    link.wait(reason.clone());
                    return Some(reason);
                }
            }
        }
        None
    }

    fn collab_set_state(
        &self,
        key: &str,
        change: impl FnOnce(&mut crate::collab::CollabLink) -> crate::collab::CollabState,
    ) -> Result<crate::collab::CollabSync> {
        let mut docs = self.live.lock().unwrap();
        let session = docs
            .get_mut(key)
            .ok_or_else(|| Error::Live(format!("no live document is open for {key}")))?;
        if let Some(link) = session.collab_link.as_mut() {
            change(link);
        }
        Ok(self.collab_state_of(session, Vec::new(), None))
    }

    fn collab_state_of(
        &self,
        session: &LiveSession,
        batches: Vec<Vec<crate::source_offset::SourceEdit>>,
        parse: Option<crate::live::LiveParse>,
    ) -> crate::collab::CollabSync {
        let (can_undo, can_redo) = session
            .collab
            .as_ref()
            .map(crate::collab::YrsSessionBinding::can_undo)
            .unwrap_or((false, false));
        crate::collab::CollabSync {
            batches,
            parse,
            state: session
                .collab_link
                .as_ref()
                .map(|link| link.state.clone())
                .unwrap_or(crate::collab::CollabState::Off),
            can_undo,
            can_redo,
        }
    }

    /// The live editor text, the shared Yrs text, the note entity and this device's ID.
    #[cfg(test)]
    pub(crate) fn collab_inspect(
        &self,
        key: &str,
    ) -> (String, Option<String>, Option<String>, String) {
        let docs = self.live.lock().unwrap();
        let session = &docs[key];
        let editor = crate::source_offset::SourceOffsetMap::new(session.doc.source().as_bytes())
            .unwrap()
            .editor_text()
            .to_string();
        (
            editor,
            session.collab.as_ref().map(|binding| binding.text()),
            session.collab_link.as_ref().map(|link| link.entity.clone()),
            self.shared.catalog.device_id(),
        )
    }

    fn collab_reply(state: crate::collab::CollabState) -> crate::collab::CollabSync {
        crate::collab::CollabSync {
            batches: Vec::new(),
            parse: None,
            state,
            can_undo: false,
            can_redo: false,
        }
    }

    /// Attaches a Yrs text document to an open Stage 4 session. With no snapshot, this
    /// peer seeds the shared document from the current session; with a snapshot, it joins
    /// that shared document and returns any remote edit needed to catch up its editor.
    pub fn collab_bind(
        &self,
        key: &str,
        initial_update: Option<&[u8]>,
        revision: u32,
    ) -> std::result::Result<crate::collab::CollabBindResult, crate::collab::CollabError> {
        let _save = self.shared.save_lock.lock().unwrap();
        let mut sessions = self.live.lock().unwrap();
        let session = sessions
            .get_mut(key)
            .ok_or_else(|| crate::collab::CollabError::LiveSessionMissing(key.to_string()))?;
        if session.collab.is_some() {
            return Err(crate::collab::CollabError::AlreadyBound(key.to_string()));
        }

        let before = crate::source_offset::SourceOffsetMap::new(session.doc.source().as_bytes())?
            .editor_text()
            .to_owned();
        if initial_update.is_some() && session.doc.source() != session.base_source {
            return Err(crate::collab::CollabError::LocalSessionDirty(
                key.to_string(),
            ));
        }
        let binding = match initial_update {
            Some(update) => crate::collab::YrsSessionBinding::from_update(update)?,
            None => crate::collab::YrsSessionBinding::from_source(session.doc.source())?,
        };
        if initial_update.is_some()
            && !before.is_empty()
            && binding.text().is_empty()
            && !binding.has_shared_state()
        {
            return Err(crate::collab::CollabError::InvalidUpdate);
        }
        let edits = crate::collab::diff_editor_text(&before, &binding.text())?;
        let mut next_doc = session.doc.clone();
        if !edits.is_empty() {
            if revision <= next_doc.revision() {
                return Err(crate::collab::CollabError::StaleRevision {
                    current: next_doc.revision(),
                    got: revision,
                });
            }
            next_doc
                .apply(std::slice::from_ref(&edits), revision)
                .map_err(|_| crate::collab::CollabError::TextMismatch)?;
        }
        let initial_update = initial_update.is_none().then(|| binding.state_update());
        session.doc = next_doc;
        let parse = session.doc.parse();
        session.collab = Some(binding);
        Ok(crate::collab::CollabBindResult {
            initial_update,
            edits,
            parse,
        })
    }

    /// Drains local Yrs updates produced by live session ChangeSets. The W7 log writer
    /// persists these in a later slice; remote updates are never placed in this queue.
    pub fn collab_take_local_updates(
        &self,
        key: &str,
    ) -> std::result::Result<Vec<Vec<u8>>, crate::collab::CollabError> {
        let _save = self.shared.save_lock.lock().unwrap();
        let mut sessions = self.live.lock().unwrap();
        let session = sessions
            .get_mut(key)
            .ok_or_else(|| crate::collab::CollabError::LiveSessionMissing(key.to_string()))?;
        session
            .collab
            .as_mut()
            .map(crate::collab::YrsSessionBinding::take_local_updates)
            .ok_or_else(|| crate::collab::CollabError::NotBound(key.to_string()))
    }

    /// Applies one remote Yrs update to the bound LiveDoc and returns the CodeMirror
    /// edit. The caller applies it with history disabled; this path does not enqueue it
    /// as a local update, so it cannot echo to peers.
    pub fn collab_apply_remote_update(
        &self,
        key: &str,
        update: &[u8],
        revision: u32,
    ) -> std::result::Result<crate::collab::CollabRemoteUpdate, crate::collab::CollabError> {
        let _save = self.shared.save_lock.lock().unwrap();
        let mut sessions = self.live.lock().unwrap();
        let session = sessions
            .get_mut(key)
            .ok_or_else(|| crate::collab::CollabError::LiveSessionMissing(key.to_string()))?;
        let binding = session
            .collab
            .as_mut()
            .ok_or_else(|| crate::collab::CollabError::NotBound(key.to_string()))?;
        if revision <= session.doc.revision() {
            return Err(crate::collab::CollabError::StaleRevision {
                current: session.doc.revision(),
                got: revision,
            });
        }
        let edits = binding.apply_remote_update(update)?;
        let mut next_doc = session.doc.clone();
        next_doc
            .apply(std::slice::from_ref(&edits), revision)
            .map_err(|_| crate::collab::CollabError::TextMismatch)?;
        session.doc = next_doc;
        Ok(crate::collab::CollabRemoteUpdate {
            edits,
            parse: session.doc.parse(),
        })
    }
}
