use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use notes_core::views::{SavedViewRequest, SavedViewSpec};
use notes_core::{TraverseDirection, VaultSession, analyze};
use serde_json::json;

const MAX_NOTE_BYTES: u64 = 1_048_576;

#[derive(Debug, Clone)]
pub enum HostQuerySpec {
    SavedView(String),
    Inline(Box<SavedViewSpec>),
}

/// A bounded walk along one predicate (`graph.traverse`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostTraverseSpec {
    pub start: String,
    pub predicate: String,
    pub incoming: bool,
    pub max_depth: Option<u8>,
    pub limit: u32,
    pub include_inferred: bool,
}

#[derive(Clone)]
pub struct HostRequestContext(Arc<HostRequestCancellation>);

struct HostRequestCancellation {
    cancelled: AtomicBool,
    lock: Mutex<()>,
    wake: Condvar,
}

impl HostRequestContext {
    pub(crate) fn new() -> Self {
        Self(Arc::new(HostRequestCancellation {
            cancelled: AtomicBool::new(false),
            lock: Mutex::new(()),
            wake: Condvar::new(),
        }))
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    pub fn wait_cancelled(&self) {
        let mut guard = self
            .0
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while !self.is_cancelled() {
            guard = self
                .0
                .wake
                .wait(guard)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    pub(crate) fn cancel(&self) {
        let _guard = self
            .0
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.0.cancelled.store(true, Ordering::SeqCst);
        self.0.wake.notify_all();
    }
}

pub trait HostRequestHandler: Send + Sync + 'static {
    fn note_read(
        &self,
        note: &str,
        context: &HostRequestContext,
        response: &mut dyn Write,
    ) -> Result<(), String>;
    fn query_run(
        &self,
        spec: HostQuerySpec,
        limit: u32,
        context: &HostRequestContext,
        response: &mut dyn Write,
    ) -> Result<(), String>;
    /// `ontology.get_schemes`: the declared concept schemes.
    fn ontology_get_schemes(
        &self,
        _context: &HostRequestContext,
        _response: &mut dyn Write,
    ) -> Result<(), String> {
        Err("ontology.get_schemes is not available.".into())
    }
    /// `ontology.get_predicates`: the predicates declared in `predicates.json`.
    fn ontology_get_predicates(
        &self,
        _context: &HostRequestContext,
        _response: &mut dyn Write,
    ) -> Result<(), String> {
        Err("ontology.get_predicates is not available.".into())
    }
    /// `graph.traverse`: a bounded walk along one predicate.
    fn graph_traverse(
        &self,
        _spec: HostTraverseSpec,
        _context: &HostRequestContext,
        _response: &mut dyn Write,
    ) -> Result<(), String> {
        Err("graph.traverse is not available.".into())
    }
}

pub struct SessionHost {
    session: Arc<VaultSession>,
    today: String,
}

impl SessionHost {
    pub fn new(session: Arc<VaultSession>, today: impl Into<String>) -> Self {
        Self {
            session,
            today: today.into(),
        }
    }
}

impl HostRequestHandler for SessionHost {
    fn note_read(
        &self,
        note: &str,
        context: &HostRequestContext,
        response: &mut dyn Write,
    ) -> Result<(), String> {
        if context.is_cancelled() {
            return Err("The host request was cancelled.".into());
        }
        let path = self
            .session
            .note_identity_path(note)
            .map_err(|error| error.to_string())?
            .unwrap_or_else(|| note.to_owned());
        if context.is_cancelled() {
            return Err("The host request was cancelled.".into());
        }
        let vault = self.session.vault();
        let note_file = vault
            .read_note_with_max_size(&path, Some(MAX_NOTE_BYTES - 1))
            .map_err(|error| error.to_string())?;
        if context.is_cancelled() {
            return Err("The host request was cancelled.".into());
        }
        let revision = note_file.revision;
        let text =
            String::from_utf8(note_file.bytes).map_err(|_| "The note is not valid UTF-8.")?;

        let indexed = self
            .session
            .blocks(&path)
            .map_err(|error| error.to_string())?;
        if context.is_cancelled() {
            return Err("The host request was cancelled.".into());
        }
        if indexed.revision != revision {
            return Err("The note changed while its block spans were being read.".into());
        }
        let analysis = analyze(&text);
        if analysis.blocks.len() != indexed.blocks.len() {
            return Err("The note index does not match the note source.".into());
        }
        let blocks = analysis
            .blocks
            .iter()
            .zip(indexed.blocks)
            .map(|(span, block)| {
                json!({
                    "block_id": block.block.block_id,
                    "start": span.byte_start,
                    "end": span.byte_end,
                })
            })
            .collect::<Vec<_>>();
        serde_json::to_writer(
            response,
            &json!({
                "revision": revision,
                "markdown": text,
                "blocks": blocks,
            }),
        )
        .map_err(|error| error.to_string())
    }

    fn query_run(
        &self,
        spec: HostQuerySpec,
        limit: u32,
        context: &HostRequestContext,
        response: &mut dyn Write,
    ) -> Result<(), String> {
        if !(1..=1000).contains(&limit) {
            return Err("The query limit must be between 1 and 1,000.".into());
        }
        if context.is_cancelled() {
            return Err("The host request was cancelled.".into());
        }
        let (id, view) = match spec {
            HostQuerySpec::SavedView(id) => (id, None),
            HostQuerySpec::Inline(view) => (view.id.clone(), Some(*view)),
        };
        let cancellation = context.clone();
        let result = self
            .session
            .run_saved_view_cancellable(
                &SavedViewRequest {
                    id,
                    focused_note: None,
                    cursor: None,
                    page_size: limit,
                    today: self.today.clone(),
                    view,
                    overrides: None,
                },
                move || cancellation.is_cancelled(),
            )
            .map_err(|error| error.to_string())?;
        response
            .write_all(b"{\"rows\":[")
            .map_err(|error| error.to_string())?;
        for (index, row) in result.page.rows.into_iter().enumerate() {
            if index > 0 {
                response
                    .write_all(b",")
                    .map_err(|error| error.to_string())?;
            }
            serde_json::to_writer(&mut *response, &row).map_err(|error| error.to_string())?;
        }
        response.write_all(b"]}").map_err(|error| error.to_string())
    }

    fn ontology_get_schemes(
        &self,
        context: &HostRequestContext,
        response: &mut dyn Write,
    ) -> Result<(), String> {
        if context.is_cancelled() {
            return Err("The host request was cancelled.".into());
        }
        let schemes = self
            .session
            .ontology_schemes()
            .map_err(|error| error.to_string())?;
        serde_json::to_writer(response, &json!({ "schemes": schemes }))
            .map_err(|error| error.to_string())
    }

    fn ontology_get_predicates(
        &self,
        context: &HostRequestContext,
        response: &mut dyn Write,
    ) -> Result<(), String> {
        if context.is_cancelled() {
            return Err("The host request was cancelled.".into());
        }
        let predicates = self
            .session
            .ontology_predicates()
            .map_err(|error| error.to_string())?;
        serde_json::to_writer(response, &json!({ "predicates": predicates }))
            .map_err(|error| error.to_string())
    }

    fn graph_traverse(
        &self,
        spec: HostTraverseSpec,
        context: &HostRequestContext,
        response: &mut dyn Write,
    ) -> Result<(), String> {
        if context.is_cancelled() {
            return Err("The host request was cancelled.".into());
        }
        let start = self
            .session
            .note_identity_path(&spec.start)
            .map_err(|error| error.to_string())?
            .unwrap_or(spec.start);
        let direction = if spec.incoming {
            TraverseDirection::Incoming
        } else {
            TraverseDirection::Outgoing
        };
        let walk = self
            .session
            .traverse(
                &start,
                &spec.predicate,
                direction,
                spec.max_depth,
                spec.limit as usize,
                spec.include_inferred,
            )
            .map_err(|error| error.to_string())?;
        serde_json::to_writer(response, &walk).map_err(|error| error.to_string())
    }
}
