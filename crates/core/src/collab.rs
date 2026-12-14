use std::sync::{Arc, Mutex};

use thiserror::Error;
use yrs::types::Delta;
use yrs::updates::decoder::Decode;
use yrs::{
    Any, Doc, GetString, Observable, OffsetKind, Options, Out, ReadTxn, StateVector, Text, TextRef,
    Transact, Update,
};

use crate::live::LiveParse;
use crate::source_offset::{OffsetMapError, SourceEdit, SourceOffsetMap, apply_editor_batches};

/// Errors crossing the Stage 4 session/Yrs document boundary.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CollabError {
    #[error("live session {0} is not open")]
    LiveSessionMissing(String),
    #[error("live session {0} is already collaboration-enabled")]
    AlreadyBound(String),
    #[error("live session {0} has unsaved local edits that cannot be joined safely")]
    LocalSessionDirty(String),
    #[error("collaboration is not enabled for live session {0}")]
    NotBound(String),
    #[error("live revision {got} is not newer than {current}")]
    StaleRevision { current: u32, got: u32 },
    #[error("Yrs update is malformed or incompatible")]
    InvalidUpdate,
    #[error("Yrs text update contains a non-text value")]
    InvalidTextUpdate,
    #[error("Yrs and the Stage 4 session text diverged")]
    TextMismatch,
    #[error(transparent)]
    Offsets(#[from] OffsetMapError),
}

/// A Yrs text document attached to one Stage 4 live session.
///
/// It is constructed only by an explicit collaboration bind, so an ordinary session
/// allocates no collaboration state. The root text uses UTF-16 offsets to match
/// CodeMirror; `SourceOffsetMap` still owns normalization and byte mapping.
pub(crate) struct YrsSessionBinding {
    doc: Doc,
    text: TextRef,
    local_updates: Vec<Vec<u8>>,
    observed_delta: Arc<Mutex<Option<Vec<Delta>>>>,
}

impl YrsSessionBinding {
    pub(crate) fn from_source(source: &str) -> Result<Self, CollabError> {
        let editor_text = SourceOffsetMap::new(source.as_bytes())?
            .editor_text()
            .to_owned();
        let binding = Self::empty();
        if !editor_text.is_empty() {
            let client_id = binding.doc.client_id();
            binding.text.insert(
                &mut binding.doc.transact_mut_with(client_id),
                0,
                &editor_text,
            );
        }
        binding.clear_observed_delta();
        Ok(binding)
    }

    pub(crate) fn from_update(update: &[u8]) -> Result<Self, CollabError> {
        let binding = Self::empty();
        if update.is_empty() {
            return Ok(binding);
        }
        let update = Update::decode_v1(update).map_err(|_| CollabError::InvalidUpdate)?;
        binding
            .doc
            .transact_mut()
            .apply_update(update)
            .map_err(|_| CollabError::InvalidUpdate)?;
        binding.clear_observed_delta();
        Ok(binding)
    }

    pub(crate) fn text(&self) -> String {
        self.text.get_string(&self.doc.transact())
    }

    pub(crate) fn state_update(&self) -> Vec<u8> {
        self.doc
            .transact()
            .encode_state_as_update_v1(&StateVector::default())
    }

    pub(crate) fn has_shared_state(&self) -> bool {
        !self.doc.transact().state_vector().is_empty()
    }

    pub(crate) fn apply_local_batches(
        &mut self,
        batches: &[Vec<SourceEdit>],
    ) -> Result<(), CollabError> {
        let mut current = self.text();
        let expected = apply_editor_batches(&current, batches)?;

        for batch in batches.iter().filter(|batch| !batch.is_empty()) {
            let map = SourceOffsetMap::new(current.as_bytes())?;
            let next = map.apply_editor_edits(batch)?;
            if next == current {
                continue;
            }

            let client_id = self.doc.client_id();
            let mut txn = self.doc.transact_mut_with(client_id);
            let state_before = txn.state_vector();
            for edit in batch.iter().rev() {
                if edit.to > edit.from {
                    self.text
                        .remove_range(&mut txn, edit.from, edit.to - edit.from);
                }
                if !edit.insert.is_empty() {
                    self.text.insert(&mut txn, edit.from, &edit.insert);
                }
            }
            let update = txn.encode_diff_v1(&state_before);
            drop(txn);
            self.clear_observed_delta();

            if self.text() != next {
                return Err(CollabError::TextMismatch);
            }
            self.local_updates.push(update);
            current = next;
        }

        if current != expected {
            return Err(CollabError::TextMismatch);
        }
        Ok(())
    }

    pub(crate) fn apply_remote_update(
        &mut self,
        update: &[u8],
    ) -> Result<Vec<SourceEdit>, CollabError> {
        let update = Update::decode_v1(update).map_err(|_| CollabError::InvalidUpdate)?;
        // shortcut: snapshot the whole document per remote update; upgrade if W7 latency profiling shows it is costly.
        let prior_state = self.state_update();
        match self.apply_decoded_remote_update(update) {
            Ok(edits) => Ok(edits),
            Err(error) => {
                // Yrs commits before the observed delta can be checked as Markdown text.
                let mut restored = Self::from_update(&prior_state)
                    .expect("Yrs must decode the state update it just encoded");
                restored.local_updates = std::mem::take(&mut self.local_updates);
                *self = restored;
                Err(error)
            }
        }
    }

    fn apply_decoded_remote_update(
        &mut self,
        update: Update,
    ) -> Result<Vec<SourceEdit>, CollabError> {
        let before = self.text();
        self.doc
            .transact_mut()
            .apply_update(update)
            .map_err(|_| CollabError::InvalidUpdate)?;
        let delta = self
            .observed_delta
            .lock()
            .unwrap()
            .take()
            .unwrap_or_default();
        let edits = edits_from_delta(delta)?;
        let after = self.text();
        let projected = SourceOffsetMap::new(before.as_bytes())?.apply_editor_edits(&edits)?;
        if projected != after {
            return Err(CollabError::TextMismatch);
        }
        Ok(edits)
    }

    pub(crate) fn take_local_updates(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.local_updates)
    }

    fn empty() -> Self {
        let doc = Doc::with_options(Options {
            offset_kind: OffsetKind::Utf16,
            ..Options::default()
        });
        let text = doc.get_or_insert_text("text");
        let observed_delta = Arc::new(Mutex::new(None));
        let delta_sink = Arc::clone(&observed_delta);
        text.observe("stage4-session", move |txn, event| {
            *delta_sink.lock().unwrap() = Some(event.delta(txn).to_vec());
        });
        Self {
            doc,
            text,
            local_updates: Vec::new(),
            observed_delta,
        }
    }

    fn clear_observed_delta(&self) {
        self.observed_delta.lock().unwrap().take();
    }
}

/// The initial shared state and any text edit needed to join it to the open session.
#[derive(Debug, Clone, PartialEq)]
pub struct CollabBindResult {
    /// Present only when this peer created the initial Yrs state.
    pub initial_update: Option<Vec<u8>>,
    /// A remote-origin edit the editor must apply with history disabled.
    pub edits: Vec<SourceEdit>,
    pub parse: LiveParse,
}

/// A remote Yrs update translated into a Stage 4 session edit.
#[derive(Debug, Clone, PartialEq)]
pub struct CollabRemoteUpdate {
    /// Apply this transaction to CodeMirror with `addToHistory: false` and remote origin.
    pub edits: Vec<SourceEdit>,
    pub parse: LiveParse,
}

fn edits_from_delta(delta: Vec<Delta>) -> Result<Vec<SourceEdit>, CollabError> {
    let mut edits = Vec::new();
    let mut offset = 0u32;
    let mut active: Option<SourceEdit> = None;

    for operation in delta {
        match operation {
            Delta::Retain(length, _) => {
                if let Some(edit) = active.take() {
                    edits.push(edit);
                }
                offset = offset
                    .checked_add(length)
                    .ok_or(CollabError::InvalidTextUpdate)?;
            }
            Delta::Deleted(length) => {
                let edit = active.get_or_insert_with(|| SourceEdit {
                    from: offset,
                    to: offset,
                    insert: String::new(),
                });
                edit.to = edit
                    .to
                    .checked_add(length)
                    .ok_or(CollabError::InvalidTextUpdate)?;
                offset = offset
                    .checked_add(length)
                    .ok_or(CollabError::InvalidTextUpdate)?;
            }
            Delta::Inserted(value, _) => {
                let Out::Any(Any::String(value)) = value else {
                    return Err(CollabError::InvalidTextUpdate);
                };
                active
                    .get_or_insert_with(|| SourceEdit {
                        from: offset,
                        to: offset,
                        insert: String::new(),
                    })
                    .insert
                    .push_str(&value);
            }
        }
    }
    if let Some(edit) = active {
        edits.push(edit);
    }
    Ok(edits)
}

pub(crate) fn diff_editor_text(before: &str, after: &str) -> Result<Vec<SourceEdit>, CollabError> {
    if before == after {
        return Ok(Vec::new());
    }

    let mut prefix = 0;
    for ((before_at, before_char), (after_at, after_char)) in
        before.char_indices().zip(after.char_indices())
    {
        if before_at != after_at || before_char != after_char {
            break;
        }
        prefix = before_at + before_char.len_utf8();
    }
    let mut suffix = 0;
    for (before_char, after_char) in before[prefix..]
        .chars()
        .rev()
        .zip(after[prefix..].chars().rev())
    {
        if before_char != after_char {
            break;
        }
        suffix += before_char.len_utf8();
    }

    let before_end = before.len() - suffix;
    let after_end = after.len() - suffix;
    let map = SourceOffsetMap::new(before.as_bytes())?;
    Ok(vec![SourceEdit {
        from: u32::try_from(map.editor_utf16_from_source_byte(prefix)?)
            .map_err(|_| CollabError::InvalidTextUpdate)?,
        to: u32::try_from(map.editor_utf16_from_source_byte(before_end)?)
            .map_err(|_| CollabError::InvalidTextUpdate)?,
        insert: after[prefix..after_end].to_owned(),
    }])
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::{Arc, Barrier};

    use tempfile::TempDir;
    use yrs::{ArrayPrelim, Doc, OffsetKind, Options, ReadTxn, StateVector, Text, Transact};

    use crate::{VaultSession, source_offset::SourceEdit};

    const KEY: &str = "vault:Alpha.md";
    const INITIAL: &str = "\u{feff}a😀\r\nb";

    fn open_live(source: &str) -> (TempDir, TempDir, VaultSession) {
        let vault = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        fs::write(vault.path().join("Alpha.md"), source).unwrap();
        let session = VaultSession::open(vault.path(), data.path(), |_| {}).unwrap();
        session.live_open(KEY, "Alpha.md", None, 1).unwrap();
        (vault, data, session)
    }

    fn apply(text: &str, edits: &[SourceEdit]) -> String {
        crate::source_offset::SourceOffsetMap::new(text.as_bytes())
            .unwrap()
            .apply_editor_edits(edits)
            .unwrap()
    }

    #[test]
    fn yrs_binding_tracks_stage_four_edits_and_applies_remote_changes_without_echo() {
        let (owner_vault, _owner_data, owner) = open_live(INITIAL);
        let (peer_vault, _peer_data, peer) = open_live(INITIAL);

        let seeded = owner.collab_bind(KEY, None, 1).unwrap();
        assert!(seeded.edits.is_empty());
        let snapshot = seeded.initial_update.unwrap();
        let joined = peer.collab_bind(KEY, Some(&snapshot), 1).unwrap();
        assert!(joined.edits.is_empty());

        let owner_text = "a😀\nZb";
        let local = SourceEdit {
            from: 4,
            to: 4,
            insert: "Z".into(),
        };
        owner.live_edit(KEY, 2, &[vec![local]]).unwrap();
        let updates = owner.collab_take_local_updates(KEY).unwrap();
        assert_eq!(updates.len(), 1);

        let received = peer
            .collab_apply_remote_update(KEY, &updates[0], 2)
            .unwrap();
        assert_eq!(apply("a😀\nb", &received.edits), owner_text);
        assert_eq!(apply(INITIAL, &received.edits), "\u{feff}a😀\r\nZb");
        assert_eq!(received.parse.revision, 2);
        assert!(peer.collab_take_local_updates(KEY).unwrap().is_empty());

        let append = SourceEdit {
            from: 6,
            to: 6,
            insert: "!".into(),
        };
        peer.live_edit(KEY, 3, &[vec![append]]).unwrap();
        let peer_updates = peer.collab_take_local_updates(KEY).unwrap();
        assert_eq!(peer_updates.len(), 1);
        let received = owner
            .collab_apply_remote_update(KEY, &peer_updates[0], 3)
            .unwrap();
        assert_eq!(apply(owner_text, &received.edits), "a😀\nZb!");
        assert_eq!(received.parse.revision, 3);

        // Session edits remain drafts; binding or exchanging Yrs updates never writes Markdown.
        assert_eq!(
            fs::read(owner_vault.path().join("Alpha.md")).unwrap(),
            INITIAL.as_bytes()
        );
        assert_eq!(
            fs::read(peer_vault.path().join("Alpha.md")).unwrap(),
            INITIAL.as_bytes()
        );
    }

    #[test]
    fn yrs_binding_refuses_malformed_updates_and_does_not_activate_by_default() {
        let (_vault, _data, session) = open_live(INITIAL);
        assert!(session.collab_take_local_updates(KEY).is_err());
        let bound = session.collab_bind(KEY, None, 1).unwrap();
        assert!(bound.initial_update.is_some());
        assert!(session.collab_apply_remote_update(KEY, &[0xff], 2).is_err());
        assert!(session.collab_take_local_updates(KEY).unwrap().is_empty());
    }

    #[test]
    fn joining_a_newer_snapshot_returns_a_remote_session_edit() {
        let (_owner_vault, _owner_data, owner) = open_live("new😀\r\n");
        let (_peer_vault, _peer_data, peer) = open_live("old\r\n");
        let snapshot = owner
            .collab_bind(KEY, None, 1)
            .unwrap()
            .initial_update
            .unwrap();

        let joined = peer.collab_bind(KEY, Some(&snapshot), 2).unwrap();

        assert_eq!(apply("old\n", &joined.edits), "new😀\n");
        assert_eq!(joined.parse.revision, 2);
        assert!(peer.collab_take_local_updates(KEY).unwrap().is_empty());
    }

    #[test]
    fn concurrent_peer_edits_converge_when_each_receives_the_other_update() {
        let (_owner_vault, _owner_data, owner) = open_live("abcd");
        let (_peer_vault, _peer_data, peer) = open_live("abcd");
        let snapshot = owner
            .collab_bind(KEY, None, 1)
            .unwrap()
            .initial_update
            .unwrap();
        peer.collab_bind(KEY, Some(&snapshot), 1).unwrap();

        owner
            .live_edit(
                KEY,
                2,
                &[vec![SourceEdit {
                    from: 1,
                    to: 1,
                    insert: "X".into(),
                }]],
            )
            .unwrap();
        peer.live_edit(
            KEY,
            2,
            &[vec![SourceEdit {
                from: 3,
                to: 3,
                insert: "Y".into(),
            }]],
        )
        .unwrap();

        let owner_update = owner.collab_take_local_updates(KEY).unwrap().remove(0);
        let peer_update = peer.collab_take_local_updates(KEY).unwrap().remove(0);
        let owner_remote = owner
            .collab_apply_remote_update(KEY, &peer_update, 3)
            .unwrap();
        let peer_remote = peer
            .collab_apply_remote_update(KEY, &owner_update, 3)
            .unwrap();
        let merged = "aXbcYd";
        assert_eq!(apply("aXbcd", &owner_remote.edits), merged);
        assert_eq!(apply("abcYd", &peer_remote.edits), merged);

        owner
            .live_edit(
                KEY,
                4,
                &[vec![SourceEdit {
                    from: 6,
                    to: 6,
                    insert: "!".into(),
                }]],
            )
            .unwrap();
        let followup = owner.collab_take_local_updates(KEY).unwrap().remove(0);
        let peer_followup = peer.collab_apply_remote_update(KEY, &followup, 4).unwrap();
        assert_eq!(apply(merged, &peer_followup.edits), "aXbcYd!");
    }

    #[test]
    fn empty_snapshot_cannot_replace_an_unrelated_nonempty_session() {
        let (_vault, _data, session) = open_live("entry\n");
        let (_empty_vault, _empty_data, empty) = open_live("");
        let empty_snapshot = empty
            .collab_bind(KEY, None, 1)
            .unwrap()
            .initial_update
            .unwrap();

        assert!(session.collab_bind(KEY, Some(&empty_snapshot), 2).is_err());
        assert!(session.collab_take_local_updates(KEY).is_err());
    }

    #[test]
    fn joining_a_shared_snapshot_refuses_a_dirty_local_session() {
        let (_vault, _data, session) = open_live("entry\n");
        let (_owner_vault, _owner_data, owner) = open_live("entry\n");
        let snapshot = owner
            .collab_bind(KEY, None, 1)
            .unwrap()
            .initial_update
            .unwrap();
        session
            .live_edit(
                KEY,
                2,
                &[vec![SourceEdit {
                    from: 5,
                    to: 5,
                    insert: " local".into(),
                }]],
            )
            .unwrap();

        assert!(session.collab_bind(KEY, Some(&snapshot), 3).is_err());
        assert!(session.collab_take_local_updates(KEY).is_err());
        assert_eq!(session.live_parse(KEY).unwrap().revision, 2);
    }

    #[test]
    fn remote_updates_without_text_changes_advance_revision_and_reject_replays() {
        let (_owner_vault, _owner_data, owner) = open_live("entry\n");
        let (_peer_vault, _peer_data, peer) = open_live("entry\n");
        let snapshot = owner
            .collab_bind(KEY, None, 1)
            .unwrap()
            .initial_update
            .unwrap();
        peer.collab_bind(KEY, Some(&snapshot), 1).unwrap();

        let accepted = peer.collab_apply_remote_update(KEY, &snapshot, 2).unwrap();
        assert!(accepted.edits.is_empty());
        assert_eq!(accepted.parse.revision, 2);
        assert!(matches!(
            peer.collab_apply_remote_update(KEY, &snapshot, 2),
            Err(crate::collab::CollabError::StaleRevision { current: 2, got: 2 })
        ));
    }

    #[test]
    fn rejecting_a_non_text_remote_update_does_not_commit_yrs_state() {
        let (_vault, _data, session) = open_live("a");
        session.collab_bind(KEY, None, 1).unwrap();
        session
            .live_edit(
                KEY,
                2,
                &[vec![SourceEdit {
                    from: 1,
                    to: 1,
                    insert: "L".into(),
                }]],
            )
            .unwrap();

        let remote = Doc::with_options(Options {
            offset_kind: OffsetKind::Utf16,
            ..Options::default()
        });
        let text = remote.get_or_insert_text("text");
        text.insert_embed(&mut remote.transact_mut(), 0, ArrayPrelim::default());
        let invalid_update = remote
            .transact()
            .encode_state_as_update_v1(&StateVector::default());

        assert!(matches!(
            session.collab_apply_remote_update(KEY, &invalid_update, 3),
            Err(crate::collab::CollabError::InvalidTextUpdate)
        ));
        assert_eq!(session.live_parse(KEY).unwrap().revision, 2);
        assert_eq!(session.collab_take_local_updates(KEY).unwrap().len(), 1);
        assert!(matches!(
            session.collab_apply_remote_update(KEY, &invalid_update, 3),
            Err(crate::collab::CollabError::InvalidTextUpdate)
        ));

        let next = session
            .live_edit(
                KEY,
                3,
                &[vec![SourceEdit {
                    from: 2,
                    to: 2,
                    insert: "!".into(),
                }]],
            )
            .unwrap();
        assert_eq!(next.revision, 3);
        assert_eq!(session.collab_take_local_updates(KEY).unwrap().len(), 1);
    }

    #[test]
    fn empty_sessions_converge_after_the_first_local_edit() {
        let (_owner_vault, _owner_data, owner) = open_live("");
        let (_peer_vault, _peer_data, peer) = open_live("");
        let snapshot = owner
            .collab_bind(KEY, None, 1)
            .unwrap()
            .initial_update
            .unwrap();
        peer.collab_bind(KEY, Some(&snapshot), 1).unwrap();

        owner
            .live_edit(
                KEY,
                2,
                &[vec![SourceEdit {
                    from: 0,
                    to: 0,
                    insert: "😀".into(),
                }]],
            )
            .unwrap();
        let update = owner.collab_take_local_updates(KEY).unwrap().remove(0);
        let received = peer.collab_apply_remote_update(KEY, &update, 2).unwrap();

        assert_eq!(apply("", &received.edits), "😀");
        assert_eq!(received.parse.revision, 2);
        assert!(peer.collab_take_local_updates(KEY).unwrap().is_empty());
    }

    #[test]
    fn unavailable_notes_do_not_create_collaboration_sessions() {
        let vault = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        fs::write(vault.path().join("unreadable.md"), [0xff]).unwrap();
        let session = VaultSession::open(vault.path(), data.path(), |_| {}).unwrap();

        assert!(session.live_open(KEY, "missing.md", None, 1).is_err());
        assert!(session.live_open(KEY, "unreadable.md", None, 1).is_err());
        assert!(matches!(
            session.collab_bind(KEY, None, 1),
            Err(crate::collab::CollabError::LiveSessionMissing(key)) if key == KEY
        ));
    }

    #[test]
    fn racing_local_and_remote_edits_accepts_only_one_action_at_a_revision() {
        let (_owner_vault, _owner_data, owner) = open_live("abc");
        let (_vault, _data, session) = open_live("abc");
        let snapshot = owner
            .collab_bind(KEY, None, 1)
            .unwrap()
            .initial_update
            .unwrap();
        session.collab_bind(KEY, Some(&snapshot), 1).unwrap();
        owner
            .live_edit(
                KEY,
                2,
                &[vec![SourceEdit {
                    from: 2,
                    to: 2,
                    insert: "R".into(),
                }]],
            )
            .unwrap();
        let remote_update = owner.collab_take_local_updates(KEY).unwrap().remove(0);

        let session = Arc::new(session);
        let barrier = Arc::new(Barrier::new(3));
        let local_session = Arc::clone(&session);
        let local_barrier = Arc::clone(&barrier);
        let local = std::thread::spawn(move || {
            local_barrier.wait();
            local_session.live_edit(
                KEY,
                2,
                &[vec![SourceEdit {
                    from: 1,
                    to: 1,
                    insert: "L".into(),
                }]],
            )
        });
        let remote_session = Arc::clone(&session);
        let remote_barrier = Arc::clone(&barrier);
        let remote = std::thread::spawn(move || {
            remote_barrier.wait();
            remote_session.collab_apply_remote_update(KEY, &remote_update, 2)
        });
        barrier.wait();
        let local = local.join().unwrap();
        let remote = remote.join().unwrap();

        assert_ne!(local.is_ok(), remote.is_ok());
        if let Err(error) = &remote {
            assert!(matches!(
                error,
                crate::collab::CollabError::StaleRevision { current: 2, got: 2 }
            ));
        }
        assert_eq!(session.live_parse(KEY).unwrap().revision, 2);
        assert_eq!(
            session.collab_take_local_updates(KEY).unwrap().len(),
            usize::from(local.is_ok())
        );

        let next = session
            .live_edit(
                KEY,
                3,
                &[vec![SourceEdit {
                    from: 4,
                    to: 4,
                    insert: "!".into(),
                }]],
            )
            .unwrap();
        assert_eq!(next.revision, 3);
        assert_eq!(session.collab_take_local_updates(KEY).unwrap().len(), 1);
    }
}
