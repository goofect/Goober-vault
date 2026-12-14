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
mod tests;
