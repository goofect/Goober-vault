//! Search, link resolution, backlinks, tags, anchors and embeds.

use super::*;

impl VaultSession {
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Hit>> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        let reader = self.shared.reader.lock().unwrap();
        search(&vault, &reader, query, limit)
    }

    /// Resolves a note or attachment target. Note fragments are looked up in the index;
    /// attachments resolve to their vault-relative path without a fragment line.
    pub fn resolve_link(&self, target: &str) -> Result<Option<LinkTarget>> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        let Some(entry) = vault.resolve_link(target) else {
            return Ok(None);
        };
        let (line, fragment_missing) = if entry.kind == EntryKind::Attachment {
            (None, false)
        } else {
            let fragment = target
                .split('|')
                .next()
                .unwrap_or("")
                .split_once('#')
                .map(|(_, f)| f.trim());
            match fragment.filter(|f| !f.is_empty()) {
                None => (None, false),
                Some(f) => {
                    let line = self
                        .shared
                        .reader
                        .lock()
                        .unwrap()
                        .fragment_line(&entry.path, f)?;
                    (line, line.is_none())
                }
            }
        };
        Ok(Some(LinkTarget {
            path: entry.path.clone(),
            line,
            fragment_missing,
        }))
    }

    /// Lists indexed links that currently resolve to the note at `path`.
    pub fn backlinks(&self, path: &str) -> Result<Vec<Backlink>> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        self.shared.reader.lock().unwrap().backlinks(&vault, path)
    }

    /// Lists the notes that cite a library work (REQ-LIB-09).
    pub fn citing_notes(&self, work_id: &str) -> Result<Vec<CitingNote>> {
        let _published = self.shared.published.read().unwrap();
        self.shared.reader.lock().unwrap().citing_notes(work_id)
    }

    /// Lists the notes the note at `path` links to, including ones that don't exist yet.
    pub fn outgoing_links(&self, path: &str) -> Result<Vec<OutgoingLink>> {
        let _published = self.shared.published.read().unwrap();
        let vault = self.vault();
        self.shared.reader.lock().unwrap().outgoing(&vault, path)
    }

    pub fn tags(&self) -> Result<Vec<TagCount>> {
        self.shared.reader.lock().unwrap().tags()
    }

    pub fn notes_with_tag(&self, tag: &str) -> Result<Vec<String>> {
        self.shared.reader.lock().unwrap().notes_with_tag(tag)
    }

    pub fn suggest_links(&self, query: &str, limit: usize) -> Result<Vec<LinkSuggestion>> {
        self.shared
            .reader
            .lock()
            .unwrap()
            .suggest_links(query, limit)
    }

    pub fn suggest_links_for_note(
        &self,
        current_note: &str,
        field: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<LinkSuggestion>> {
        self.shared
            .reader
            .lock()
            .unwrap()
            .suggest_links_for_note(current_note, field, query, limit)
    }

    /// Whether `[[` in this link field may name a declared concept: a field that picks among
    /// notes, by a relation's range or by `disambiguate_by`, takes notes only (REQ-ONT-20).
    pub fn field_takes_concepts(&self, current_note: &str, field: &str) -> Result<bool> {
        let _published = self.shared.published.read().unwrap();
        let predicates = crate::predicates::PredicateRegistry::load(&self.shared.root)
            .map_err(|error| crate::Error::Catalog(error.to_string()))?;
        if predicates
            .definitions
            .get(field)
            .is_some_and(|predicate| !predicate.range.is_empty())
        {
            return Ok(false);
        }
        let reader = self.shared.reader.lock().unwrap();
        Ok(!reader.field_disambiguates(current_note, field)?)
    }

    pub fn suggest_links_for_property(
        &self,
        current_note: &str,
        field: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<LinkSuggestion>> {
        let _published = self.shared.published.read().unwrap();
        let predicates = crate::predicates::PredicateRegistry::load(&self.shared.root)
            .map_err(|error| crate::Error::Catalog(error.to_string()))?;
        let range = predicates
            .definitions
            .get(field)
            .map(|predicate| predicate.range.clone())
            .unwrap_or_default();
        let reader = self.shared.reader.lock().unwrap();
        reader.suggest_links_in_range(current_note, field, query, limit, &range)
    }

    /// The ontology overlay of one note: labels, redirects, inferred edges with traces and
    /// qualifiers. `None` for a path that is not an indexed note.
    pub fn note_overlay(&self, path: &str) -> Result<Option<crate::index::NoteOverlay>> {
        let _published = self.shared.published.read().unwrap();
        self.shared.reader.lock().unwrap().note_overlay(path)
    }

    /// Declared reference concepts whose label matches `query`.
    pub fn concept_search(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<crate::index::OverlayConcept>> {
        let _published = self.shared.published.read().unwrap();
        self.shared
            .reader
            .lock()
            .unwrap()
            .concept_search(query, limit)
    }

    /// Inferred edges of one predicate between notes, for relation views, and whether more
    /// exist than `limit`.
    pub fn inferred_edges(
        &self,
        predicate: &str,
        limit: usize,
    ) -> Result<crate::index::InferredEdges> {
        let _published = self.shared.published.read().unwrap();
        self.shared
            .reader
            .lock()
            .unwrap()
            .inferred_edges(predicate, limit)
    }

    /// The declared concept schemes with their concept counts.
    pub fn ontology_schemes(&self) -> Result<Vec<crate::index::OntologyScheme>> {
        let _published = self.shared.published.read().unwrap();
        self.shared.reader.lock().unwrap().ontology_schemes()
    }

    /// The predicates declared in `.notes-app/predicates.json`, by name.
    pub fn ontology_predicates(
        &self,
    ) -> Result<std::collections::BTreeMap<String, crate::predicates::PredicateDefinition>> {
        let _published = self.shared.published.read().unwrap();
        let registry = crate::predicates::PredicateRegistry::load(&self.shared.root)
            .map_err(|error| crate::Error::Catalog(error.to_string()))?;
        Ok(registry.definitions)
    }

    /// A bounded walk along one predicate from the note at `start`. `max_depth` defaults to
    /// the predicate's declared `max_depth` (12 when it declares none) and never exceeds 32.
    pub fn traverse(
        &self,
        start: &str,
        predicate: &str,
        direction: crate::index::TraverseDirection,
        max_depth: Option<u8>,
        limit: usize,
        include_inferred: bool,
    ) -> Result<crate::index::Traversal> {
        let _published = self.shared.published.read().unwrap();
        let registry = crate::predicates::PredicateRegistry::load(&self.shared.root)
            .map_err(|error| crate::Error::Catalog(error.to_string()))?;
        let declared = registry
            .definitions
            .get(predicate)
            .and_then(|definition| definition.max_depth)
            .unwrap_or(crate::index::DEFAULT_TRAVERSE_DEPTH);
        let depth = max_depth
            .unwrap_or(declared)
            .clamp(1, crate::index::MAX_TRAVERSE_DEPTH);
        self.shared.reader.lock().unwrap().traverse(
            start,
            predicate,
            direction,
            depth,
            limit,
            include_inferred,
        )
    }

    /// Badges for the notes among `paths` that have a status, a redirect or extra labels.
    pub fn note_badges(&self, paths: &[String]) -> Result<Vec<crate::index::NoteBadge>> {
        let _published = self.shared.published.read().unwrap();
        self.shared.reader.lock().unwrap().note_badges(paths)
    }

    pub fn anchors(&self, path: &str) -> Result<NoteAnchors> {
        self.shared.reader.lock().unwrap().anchors(path)
    }

    pub fn blocks(&self, path: &str) -> Result<crate::index::NoteBlocks> {
        self.shared.reader.lock().unwrap().blocks(path)
    }

    /// Resolve a fragment to the identity and portable location hint the editor needs
    /// to bind an embed to the current LiveDoc. Block identities follow catalog aliases;
    /// source offsets are deliberately not returned from the saved index.
    pub fn embed_slice(
        &self,
        path: &str,
        fragment: &str,
    ) -> Result<Option<crate::index::EmbedSlice>> {
        let _published = self.shared.published.read().unwrap();
        let blocks = self.shared.reader.lock().unwrap().blocks(path)?.blocks;
        if let Some(id) = fragment.strip_prefix('^') {
            let anchored = blocks
                .iter()
                .filter(|block| {
                    block
                        .authored_anchor
                        .as_deref()
                        .is_some_and(|a| a.eq_ignore_ascii_case(id))
                })
                .collect::<Vec<_>>();
            if let Some(block) = anchored.first() {
                return Ok(Some(crate::index::EmbedSlice {
                    block_id: Some(block.block.block_id.clone()),
                    ordinal: None,
                    anchor: block.authored_anchor.clone(),
                    heading_path: None,
                    line: Some(block.line),
                    ambiguous: false,
                }));
            }

            self.shared.catalog.refresh()?;
            let canonical = self.shared.catalog.resolve_handle(id)?;
            let matches = blocks
                .iter()
                .filter(|block| {
                    // The index may still list the handle that has just been minted.
                    block.block.block_id == id
                        || self
                            .shared
                            .catalog
                            .resolve_identity(&block.block.block_id)
                            .ok()
                            .as_deref()
                            == Some(canonical.as_str())
                })
                .collect::<Vec<_>>();
            let [block] = matches.as_slice() else {
                return Ok((!matches.is_empty()).then_some(crate::index::EmbedSlice {
                    block_id: None,
                    ordinal: None,
                    anchor: None,
                    heading_path: None,
                    line: None,
                    ambiguous: true,
                }));
            };
            let ordinal = if block.authored_anchor.is_none() {
                self.shared
                    .reader
                    .lock()
                    .unwrap()
                    .block_location(&block.block.block_id)?
                    .map(|location| location.ordinal)
            } else {
                None
            };
            return Ok(Some(crate::index::EmbedSlice {
                block_id: Some(block.block.block_id.clone()),
                ordinal,
                anchor: block.authored_anchor.clone(),
                heading_path: None,
                line: Some(block.line),
                ambiguous: false,
            }));
        }

        let heading = fragment.trim();
        let matched = blocks.iter().find(|block| {
            block.kind == "heading"
                && block.heading_path.as_deref().is_some_and(|path| {
                    path.eq_ignore_ascii_case(heading)
                        || path
                            .rsplit('#')
                            .next()
                            .is_some_and(|last| last.eq_ignore_ascii_case(heading))
                })
        });
        let Some(block) = matched else {
            return Ok(None);
        };
        Ok(Some(crate::index::EmbedSlice {
            block_id: Some(block.block.block_id.clone()),
            ordinal: None,
            anchor: None,
            heading_path: block.heading_path.clone(),
            line: Some(block.line),
            ambiguous: false,
        }))
    }
}
