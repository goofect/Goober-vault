//! Live editor sessions and view blocks embedded in notes.

use super::*;

impl VaultSession {
    /// Opens (or restarts) the live parse for an editor session (REQ-EDT-10). `source` is the
    /// session's exact text when it is not the file on disk (a restored draft); otherwise
    /// the note is read.
    pub fn live_open(
        &self,
        key: &str,
        path: &str,
        source: Option<&str>,
        revision: u32,
    ) -> Result<crate::live::LiveParse> {
        let (base_source, source) = match source {
            Some(source) => {
                let base = self
                    .vault()
                    .read_note(path)
                    .ok()
                    .and_then(|file| file.text().map(str::to_string))
                    .unwrap_or_else(|| source.to_string());
                (base, source.to_string())
            }
            None => {
                let note = self.read_note_source(path)?;
                if note.lossy {
                    return Err(Error::InvalidEncoding(path.to_string()));
                }
                (note.text.clone(), note.text)
            }
        };
        let doc = crate::live::LiveDoc::new(&source, revision)?;
        let note_key = self
            .note_identity_id(path)?
            .unwrap_or_else(|| path.to_string());
        let _save = self.shared.save_lock.lock().unwrap();
        self.live.lock().unwrap().remove(key);
        let parse = doc.parse();
        self.live.lock().unwrap().insert(
            key.to_string(),
            LiveSession {
                path: path.to_string(),
                note_key,
                doc,
                base_source,
                collab: None,
                collab_link: None,
            },
        );
        Ok(parse)
    }

    /// Applies the session's coalesced edit batches and reparses (D44). The parse is
    /// tagged with `revision`; a feed that is not newer is refused as stale.
    pub fn live_edit(
        &self,
        key: &str,
        revision: u32,
        batches: &[Vec<crate::source_offset::SourceEdit>],
    ) -> Result<crate::live::LiveParse> {
        let _save = self.shared.save_lock.lock().unwrap();
        let mut docs = self.live.lock().unwrap();
        let session = docs
            .get_mut(key)
            .ok_or_else(|| Error::Live(format!("no live document is open for {key}")))?;
        if let Some(binding) = session.collab.as_mut() {
            let mut next_doc = session.doc.clone();
            next_doc.apply(batches, revision)?;
            binding
                .apply_local_batches(batches)
                .map_err(|error| Error::Live(error.to_string()))?;
            session.doc = next_doc;
            if let Some(link) = session.collab_link.as_mut() {
                // A failed write keeps the updates queued; the next pass retries (D118).
                Self::collab_flush_local(binding, link);
            }
        } else {
            session.doc.apply(batches, revision)?;
        }
        Ok(session.doc.parse())
    }

    /// The live parse as it stands, without new edits.
    pub fn live_parse(&self, key: &str) -> Result<crate::live::LiveParse> {
        let docs = self.live.lock().unwrap();
        docs.get(key)
            .map(|session| session.doc.parse())
            .ok_or_else(|| Error::Live(format!("no live document is open for {key}")))
    }

    /// Resolves a canonical block ID against the exact text held by an open live session.
    /// Saved-index ordinals can be stale by the time a mirror opens or the note changes.
    pub fn live_block_ordinal(
        &self,
        key: &str,
        path: &str,
        block_id: &str,
    ) -> Result<(u32, Option<u32>)> {
        let (revision, source, parse) = self
            .live
            .lock()
            .unwrap()
            .get(key)
            .map(|session| {
                let doc = &session.doc;
                (doc.revision(), doc.source().to_string(), doc.parse())
            })
            .ok_or_else(|| Error::Live(format!("no live document is open for {key}")))?;
        let _published = self.shared.published.read().unwrap();
        self.shared.catalog.refresh()?;
        let canonical = self.shared.catalog.resolve_handle(block_id)?;
        let cached_range = {
            let docs = self.live.lock().unwrap();
            let Some(doc) = docs.get(key).map(|session| &session.doc) else {
                return Err(Error::Live(format!("no live document is open for {key}")));
            };
            if doc.revision() != revision {
                return Ok((revision, None));
            }
            doc.block_identity_range(&canonical)
        };
        if let Some((from, to)) = cached_range {
            let mut matches = parse
                .blocks
                .iter()
                .filter(|block| block.from == from && block.to == to)
                .map(|block| block.ordinal);
            if let Some(ordinal) = matches.next().filter(|_| matches.next().is_none()) {
                return Ok((revision, Some(ordinal)));
            }
        }
        let analysis = crate::markdown::analyze(&source);
        let fingerprints = self.shared.catalog.fingerprints(path, &source, &analysis);
        let identities = self
            .shared
            .catalog
            .identities_or_provisional(&fingerprints, &source)?;
        let mut found = None;
        for (ordinal, identity) in identities.iter().enumerate() {
            let resolves = self.shared.catalog.resolve_identity(identity)? == canonical;
            match (resolves, found) {
                (true, Some(_)) => return Ok((revision, None)),
                (true, None) => found = Some(ordinal as u32),
                (false, _) => {}
            }
        }
        if let Some(ordinal) = found
            && let Some(block) = parse.blocks.iter().find(|block| block.ordinal == ordinal)
        {
            let mut docs = self.live.lock().unwrap();
            let Some(doc) = docs.get_mut(key).map(|session| &mut session.doc) else {
                return Err(Error::Live(format!("no live document is open for {key}")));
            };
            if doc.revision() == revision {
                doc.bind_block_identity(canonical, block.from, block.to);
            }
        }
        Ok((revision, found))
    }

    pub fn live_close(&self, key: &str) {
        let _save = self.shared.save_lock.lock().unwrap();
        let closed = self.live.lock().unwrap().remove(key);
        if let Some(mut link) = closed.and_then(|session| {
            let mut binding = session.collab?;
            let mut link = session.collab_link?;
            Self::collab_flush_local(&mut binding, &mut link);
            Some(link)
        }) {
            let device = link.writer.device_id().to_string();
            link.backoff.reset();
            self.collab_release(&link.entity, &device);
        }
    }

    /// The body of the fenced `view` block a request names in its core-parsed live
    /// revision (D132). `None` when no such block exists.
    pub(super) fn view_block_body(
        &self,
        target: &crate::view_block::ViewBlockTarget,
    ) -> std::result::Result<Option<String>, crate::view_block::ViewBlockError> {
        use crate::view_block::{VIEW_FENCE_INFO, ViewBlockTarget};
        match target {
            ViewBlockTarget::Live {
                note_id,
                rev,
                block_ordinal,
            } => {
                let docs = self.live.lock().unwrap();
                let doc = docs.get(note_id).ok_or_else(|| {
                    Error::Live(format!("no live document is open for {note_id}"))
                })?;
                let current = doc.doc.revision();
                if current != *rev {
                    return Err(crate::view_block::ViewBlockError::RevisionConflict {
                        requested: *rev,
                        current,
                    });
                }
                Ok(
                    crate::markdown::fenced_code_blocks(doc.doc.source(), VIEW_FENCE_INFO)
                        .into_iter()
                        .nth(*block_ordinal as usize)
                        .map(|block| block.body),
                )
            }
        }
    }

    /// Resolves a block body to the spec it draws: an inline spec completed with the
    /// in-memory defaults, or a saved view by ID (D99).
    pub(super) fn view_block_spec(
        &self,
        body: &str,
    ) -> Result<
        std::result::Result<
            crate::view_block::ResolvedViewBlock,
            crate::view_block::ViewBlockDiagnostic,
        >,
    > {
        use crate::view_block::{
            ResolvedViewBlock, ViewBlockBody, ViewBlockDiagnostic, ViewBlockSeverity,
        };
        Ok(match crate::view_block::parse_view_block(body) {
            Err(diagnostic) => Err(diagnostic),
            Ok(ViewBlockBody::Inline {
                spec,
                caption,
                diagnostics,
            }) => {
                let mut view = *spec;
                view.resolve_tree_defaults(
                    &crate::predicates::PredicateRegistry::load(&self.shared.root)
                        .unwrap_or_default(),
                );
                Ok(ResolvedViewBlock {
                    view,
                    inline: true,
                    caption,
                    diagnostics,
                })
            }
            Ok(ViewBlockBody::Saved(id)) => match self.saved_views()?.get(&id) {
                Some(view) => Ok(ResolvedViewBlock {
                    view: view.clone(),
                    inline: false,
                    caption: Some(view.name.clone()),
                    diagnostics: Vec::new(),
                }),
                None => Err(ViewBlockDiagnostic {
                    severity: ViewBlockSeverity::Warning,
                    code: "view_block_unknown_view".into(),
                    message: format!(
                        "No saved view called \u{201c}{id}\u{201d}, or its file is invalid."
                    ),
                }),
            },
        })
    }

    /// Runs a fenced `view` block (REQ-VUE-11). The body comes from the session's live
    /// document or the saved file, so the renderer never supplies a spec or formula text.
    /// The note holding the block is the reference note. A session sort applies to this
    /// run only. Nothing is written.
    pub fn run_view_block(
        &self,
        request: &crate::view_block::ViewBlockRequest,
    ) -> crate::view_block::ViewBlockRunOutcome {
        use crate::view_block::{ViewBlockDiagnostic, ViewBlockResult, ViewBlockSeverity};

        let Some(body) = self.view_block_body(&request.target)? else {
            return Ok(ViewBlockResult::Problem {
                body: None,
                diagnostic: ViewBlockDiagnostic {
                    severity: ViewBlockSeverity::Warning,
                    code: "view_block_missing".into(),
                    message: "This view block is not in the note's current parse.".into(),
                },
            });
        };
        let crate::view_block::ResolvedViewBlock {
            mut view,
            inline,
            caption,
            diagnostics,
        } = match self.view_block_spec(&body)? {
            Ok(resolved) => resolved,
            Err(diagnostic) => {
                return Ok(ViewBlockResult::Problem {
                    body: Some(body),
                    diagnostic,
                });
            }
        };
        let mut overrides = None;
        if let Some(sort) = request.sort.clone().filter(|sort| !sort.is_empty()) {
            view.sort = sort;
            overrides = Some(crate::views::SavedViewOverrides {
                fields: view.fields.clone(),
                sort: view.sort.clone(),
            });
        }
        let run = crate::views::SavedViewRequest {
            id: view.id.clone(),
            focused_note: Some(request.path.clone()),
            cursor: request.cursor.clone(),
            page_size: request.page_size,
            today: request.today.clone(),
            view: inline.then(|| view.clone()),
            overrides,
        };
        match self.run_saved_view(&run) {
            Ok(result) => Ok(ViewBlockResult::Ready {
                body,
                caption,
                inline,
                view: Box::new(view),
                result: Box::new(result),
                diagnostics,
            }),
            Err(Error::InvalidQuery(message)) => Ok(ViewBlockResult::Problem {
                body: Some(body),
                diagnostic: ViewBlockDiagnostic {
                    severity: ViewBlockSeverity::Warning,
                    code: "view_block_query".into(),
                    message,
                },
            }),
            Err(error) => Err(error.into()),
        }
    }

    /// Save as view on an inline view block (D99): writes `.notes-app/views/<id>.json`
    /// with a generated ID, the columns as drawn now as an explicit `fields` list (D96),
    /// and the session sort when there is one. The block is left as it is, and no existing
    /// view file is replaced.
    pub fn save_view_block(
        &self,
        request: &crate::view_block::ViewBlockSaveRequest,
    ) -> crate::view_block::ViewBlockSaveOutcome {
        let body = self.view_block_body(&request.target)?.ok_or_else(|| {
            Error::InvalidQuery("this view block is not in the note's current parse".into())
        })?;
        self.writable()?;
        let crate::view_block::ResolvedViewBlock {
            mut view,
            inline,
            caption,
            ..
        } = self
            .view_block_spec(&body)?
            .map_err(|diagnostic| Error::InvalidQuery(diagnostic.message))?;
        if !inline {
            return Err(
                Error::InvalidQuery("this view block already draws a saved view".into()).into(),
            );
        }
        if let Some(sort) = request.sort.clone().filter(|sort| !sort.is_empty()) {
            view.sort = sort;
        }
        let drawn = self.run_saved_view(&crate::views::SavedViewRequest {
            id: view.id.clone(),
            focused_note: Some(request.path.clone()),
            cursor: None,
            page_size: 1,
            today: request.today.clone(),
            view: Some(view.clone()),
            overrides: None,
        })?;
        let caption = request
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .or(caption);
        view.fields = drawn.fields;
        view.name = caption.clone().unwrap_or_else(|| "View".into());
        for id in crate::view_block::generated_view_ids(caption.as_deref()) {
            view.id = id;
            match self.save_saved_view(crate::views::SavedViewSaveRequest {
                view: view.clone(),
                expected_hash: None,
            }) {
                Err(Error::StalePlan(_)) => continue,
                result => return result.map_err(Into::into),
            }
        }
        Err(Error::StalePlan(
            "every generated ID for this view is taken; give the block a different name".into(),
        )
        .into())
    }
}
