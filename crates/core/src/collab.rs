//! Real-time collaboration (W7).
//!
//! An open note that the vault's `collab.json` shares gets a Yrs text document beside its
//! live session (`7.2`). The text is the editor's LF-normalized text with UTF-16 offsets,
//! the same coordinates CodeMirror uses; `style` renders it back to the note's exact bytes.
//! Local editor changes become Yrs updates appended to this device's log
//! (`log`); other devices' logs are read back and applied as remote edits that the editor
//! takes with `addToHistory: false`. One device at a time, the holder of a short lease
//! (`lease`), writes the converged text to the `.md` file. Failed passes back off (D118).

mod backoff;
mod config;
mod lease;
mod log;
mod style;

pub use backoff::{BACKOFF_BASE_MS, BACKOFF_CAP_MS, BACKOFF_FACTOR, BACKOFF_JITTER, Backoff};
pub use config::{COLLAB_CONFIG_PATH, CollabConfig};
pub use lease::{
    LEASE_MS, MATERIALIZATIONS_DIR, Marker, MarkerRead, marker_path, now_ms, read_marker,
    write_marker,
};
pub use log::{
    EntryKind, Incomplete, LogEntry, LogRead, LogWriter, YRS_DIR, decode_component,
    encode_component, entity_dir, read_log,
};
pub use style::{Eol, TextStyle};

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use thiserror::Error;
use ts_rs::TS;
use yrs::types::Delta;
use yrs::undo::Options as UndoOptions;
use yrs::updates::decoder::Decode;
use yrs::{
    Any, ClientID, Doc, GetString, Observable, OffsetKind, Options, Origin, Out, ReadTxn,
    StateVector, Text, TextRef, Transact, UndoManager, Update,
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
    /// Tracks only this client's transactions (`LOCAL_ORIGIN` and its own undo steps),
    /// so undo never reverts a peer's work (D108).
    undo: UndoManager,
}

/// The origin of transactions made from this device's editor.
const LOCAL_ORIGIN: &str = "notes-app/local";

/// A client ID that depends only on the starting text, so two devices that seed the same
/// note from the same bytes produce identical Yrs items and merging them is a no-op. Two
/// different starting texts get different IDs, and `seed_conflict` reports them.
fn seed_client_id(editor_text: &str) -> ClientID {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"notes-app/yrs-seed\0");
    hasher.update(editor_text.as_bytes());
    let bytes = hasher.finalize();
    let bytes = bytes.as_bytes();
    // Yjs clients are 32-bit; keep the ID in that range and never 0.
    let id = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]).max(1);
    ClientID::new(u64::from(id))
}

/// The Yrs update that starts a shared document with `editor_text`.
pub(crate) fn seed_update(editor_text: &str) -> Vec<u8> {
    if editor_text.is_empty() {
        return Vec::new();
    }
    let doc = Doc::with_options(Options {
        client_id: seed_client_id(editor_text),
        offset_kind: OffsetKind::Utf16,
        ..Options::default()
    });
    let text = doc.get_or_insert_text("text");
    text.insert(&mut doc.transact_mut(), 0, editor_text);
    doc.transact()
        .encode_state_as_update_v1(&StateVector::default())
}

impl YrsSessionBinding {
    pub(crate) fn from_source(source: &str) -> Result<Self, CollabError> {
        let editor_text = SourceOffsetMap::new(source.as_bytes())?
            .editor_text()
            .to_owned();
        Self::from_update(&seed_update(&editor_text))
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

    /// A document from several log entries, applied in one transaction, so entries whose
    /// dependencies come later in the list still integrate.
    pub(crate) fn from_updates(updates: &[&[u8]]) -> Result<Self, CollabError> {
        let binding = Self::empty();
        {
            let mut txn = binding.doc.transact_mut();
            for update in updates.iter().filter(|update| !update.is_empty()) {
                let update = Update::decode_v1(update).map_err(|_| CollabError::InvalidUpdate)?;
                txn.apply_update(update)
                    .map_err(|_| CollabError::InvalidUpdate)?;
            }
        }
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

            let mut txn = self.doc.transact_mut_with(LOCAL_ORIGIN);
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
                // The restored document is a new Yrs client: the old undo stack refers to
                // the old one, so undo starts over rather than act on a stale document.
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

    /// Puts updates that could not be written back at the front of the queue, in order.
    pub(crate) fn requeue_local_updates(&mut self, mut updates: Vec<Vec<u8>>) {
        updates.append(&mut self.local_updates);
        self.local_updates = updates;
    }

    fn empty() -> Self {
        let doc = Doc::with_options(Options {
            offset_kind: OffsetKind::Utf16,
            ..Options::default()
        });
        let text = doc.get_or_insert_text("text");
        let mut undo = UndoManager::with_options(UndoOptions::default());
        undo.expand_scope(&doc, &text);
        undo.include_origin(Origin::from(LOCAL_ORIGIN));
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
            undo,
        }
    }

    /// Undoes (or redoes) this client's last text step with Yrs's `UndoManager` (D108).
    /// Peers' edits stay. Returns the editor edits (remote-origin, no history) and queues
    /// the resulting update for this device's log; `None` when there is nothing to undo.
    pub(crate) fn undo_step(&mut self, redo: bool) -> Result<Option<Vec<SourceEdit>>, CollabError> {
        let before = self.text();
        let state_before = self.doc.transact().state_vector();
        self.clear_observed_delta();
        let changed = if redo {
            self.undo.redo_blocking()
        } else {
            self.undo.undo_blocking()
        };
        if !changed {
            return Ok(None);
        }
        let delta = self
            .observed_delta
            .lock()
            .unwrap()
            .take()
            .unwrap_or_default();
        let edits = edits_from_delta(delta)?;
        let projected = SourceOffsetMap::new(before.as_bytes())?.apply_editor_edits(&edits)?;
        if projected != self.text() {
            return Err(CollabError::TextMismatch);
        }
        let update = self.doc.transact().encode_diff_v1(&state_before);
        self.local_updates.push(update);
        // The next typed edit starts a new undo step instead of joining the undone one.
        self.undo.reset();
        Ok(Some(edits))
    }

    /// Starts a new undo step: the next local edit does not merge into the previous one.
    pub(crate) fn split_undo_step(&mut self) {
        self.undo.reset();
    }

    pub(crate) fn can_undo(&self) -> (bool, bool) {
        (self.undo.can_undo(), self.undo.can_redo())
    }

    /// Applies text the person chose (a resolved compare) as one local transaction, and
    /// returns the editor edit.
    pub(crate) fn replace_text(&mut self, next: &str) -> Result<Vec<SourceEdit>, CollabError> {
        let current = self.text();
        let edits = diff_editor_text(&current, next)?;
        if !edits.is_empty() {
            self.apply_local_batches(std::slice::from_ref(&edits))?;
        }
        Ok(edits)
    }

    fn clear_observed_delta(&self) {
        self.observed_delta.lock().unwrap().take();
    }
}

/// The file-backed side of a shared session: which note, how it renders, how far each
/// device's log has been applied, and this device's log writer.
pub(crate) struct CollabLink {
    pub(crate) entity: String,
    pub(crate) style: TextStyle,
    /// The first seed entry seen. A second, different seed means two devices started
    /// sharing the note from different text; it is never merged.
    pub(crate) seed: Option<Vec<u8>>,
    pub(crate) applied: BTreeMap<String, u64>,
    pub(crate) writer: LogWriter,
    pub(crate) backoff: Backoff,
    pub(crate) state: CollabState,
}

impl CollabLink {
    /// Records a failed pass and returns the waiting state with the next delay (D118).
    pub(crate) fn wait(&mut self, reason: impl Into<String>) -> CollabState {
        let delay = self.backoff.next_delay();
        self.state = CollabState::Waiting {
            retry_in_ms: delay.as_millis() as u64,
            reason: reason.into(),
        };
        self.state.clone()
    }
}

/// Where a note's collaboration stands, as the status bar shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CollabState {
    /// The vault's `collab.json` does not share this note: it is edited locally.
    Off,
    /// Every complete update is applied and nothing is waiting.
    Synced,
    /// A pass could not finish (an update not fully synced, a lease not yet visible, a
    /// failed write). The renderer retries after `retry_in_ms` (D118) or on "Retry sync".
    Waiting {
        #[ts(type = "number")]
        retry_in_ms: u64,
        reason: String,
    },
    /// The `.md` file changed outside collaboration. Writing it back is paused until the
    /// person resolves the three-way compare (REQ-EDT-16).
    Paused { disk_hash: String },
    /// The note cannot be shared; it stays a local session.
    Unsupported { reason: String },
}

/// The result of a collaboration request on one session.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct CollabSync {
    /// Edits for the editor, one batch per transaction, in order. Each batch is in the
    /// coordinates of the document after the batch before it. The editor applies them with
    /// `addToHistory: false` and a remote-origin annotation, so they never echo back.
    pub batches: Vec<Vec<SourceEdit>>,
    /// The live parse after the batches, at the revision the request named, when the
    /// request changed the text.
    pub parse: Option<LiveParse>,
    pub state: CollabState,
    pub can_undo: bool,
    pub can_redo: bool,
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
mod tests;
