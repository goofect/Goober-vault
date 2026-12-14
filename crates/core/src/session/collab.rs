//! Real-time collaboration on an open live session (W7).

use super::*;

impl VaultSession {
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
