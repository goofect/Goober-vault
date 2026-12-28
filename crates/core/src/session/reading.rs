//! Rendering notes, reading their source, and identity lookups.

use super::*;
use crate::mapping::{Coverage, Mapped, Mapping, NoteName, coverage};

impl VaultSession {
    pub fn render_note(&self, path: &str) -> Result<RenderedNote> {
        self.vault().render_note(path)
    }

    /// Loads one note's editable source on demand, with the revision it was read from.
    pub fn read_note_source(&self, path: &str) -> Result<NoteSource> {
        let mut source = self.vault().open_note_source(path)?;
        source.note_entity_id = self.note_identity_id(path)?;
        source.vault_read_only = self.shared.read_only;
        Ok(source)
    }

    /// Reads a direct Markdown property from the current note revision. The CLI uses the
    /// returned revision to bind a `--replace` confirmation to the bytes it inspected.
    pub(super) fn direct_property_value(
        &self,
        path: &str,
        target: &crate::metadata::PropertyTarget,
        key: &str,
    ) -> Result<(Revision, Option<Value>, Option<String>)> {
        let file = self.vault().read_note(path)?;
        let revision = file.revision.clone();
        let source = file
            .text()
            .ok_or_else(|| Error::InvalidEncoding(path.to_string()))?;
        self.shared.catalog.refresh()?;
        let analysis = analyze(source);
        let fingerprints = self.shared.catalog.fingerprints(path, source, &analysis);
        let block_ids = self
            .shared
            .catalog
            .identities_or_provisional(&fingerprints, source)?;
        let metadata = crate::metadata::extract_properties(source, &analysis, &block_ids);
        let body_tags = analysis
            .tags
            .iter()
            .map(|tag| tag.name.clone())
            .collect::<Vec<_>>();
        let schemas = crate::metadata::SchemaRegistry::load(&self.shared.root)?;
        let resolved = schemas.resolve_with_tags(path, &metadata.properties, &body_tags);
        let storage = resolved.fields.iter().find_map(|(field_key, field)| {
            field_key
                .eq_ignore_ascii_case(key)
                .then_some(field.storage.clone())
        });
        let target_block = match target {
            crate::metadata::PropertyTarget::File => None,
            crate::metadata::PropertyTarget::Block(block_id) => {
                Some(self.shared.catalog.resolve_handle(block_id)?)
            }
        };
        let mut matches = metadata.properties.into_iter().filter(|property| {
            property.key.eq_ignore_ascii_case(key)
                && match (&target_block, &property.block_id) {
                    (None, None) => true,
                    (Some(target), Some(block_id)) => self
                        .shared
                        .catalog
                        .resolve_identity(block_id)
                        .is_ok_and(|block_id| &block_id == target),
                    _ => false,
                }
        });
        let value = matches.next().map(|property| property.value);
        if matches.next().is_some() {
            return Err(Error::UnsafePatch(format!(
                "property '{key}' is duplicated in the requested scope"
            )));
        }
        Ok((revision, value, storage))
    }

    /// Whether a board drop sets `key` or adds it.
    pub(super) fn has_droppable_property(
        &self,
        path: &str,
        base: &Revision,
        target: &crate::metadata::PropertyTarget,
        key: &str,
    ) -> Result<bool> {
        // Runs first: it refuses a value held both in the file and by the app.
        let indexed = self
            .shared
            .reader
            .lock()
            .unwrap()
            .direct_property_value(path, target, key)?;
        // The index has no value for `key:` alone, which is still there to be set. A stale
        // base is left to the patch, which reports it as a conflict.
        Ok(indexed.is_some()
            || (matches!(self.check_note(path, base)?, NoteState::Unchanged)
                && self.direct_property_value(path, target, key)?.1.is_some()))
    }

    /// A relation as its Markdown writes it now: the index can lag behind an outside edit,
    /// and has no value for `key:` alone. A value only the app holds is not copied in.
    pub(super) fn markdown_relation(
        &self,
        path: &str,
        target: &crate::metadata::PropertyTarget,
        key: &str,
    ) -> Result<Option<Value>> {
        let (_, authored, _) = self.direct_property_value(path, target, key)?;
        if authored.is_none()
            && self
                .shared
                .reader
                .lock()
                .unwrap()
                .direct_property_value_with_storage(
                    path,
                    target,
                    key,
                    Some(crate::metadata::PropertyStorage::App),
                )?
                .is_some()
        {
            return Err(Error::UnsafePatch(format!(
                "relation '{key}' has an app-stored value; it cannot be written to Markdown"
            )));
        }
        Ok(authored)
    }

    /// Returns the indexed catalog identity for a note without minting one. A note that
    /// has not reached the index yet uses its vault-relative path as a temporary session key.
    pub fn note_identity_id(&self, path: &str) -> Result<Option<String>> {
        let _published = self.shared.published.read().unwrap();
        self.shared.catalog.refresh()?;
        Ok(self
            .shared
            .catalog
            .note_identity_for_path(path)
            .map(|identity| identity.id))
    }

    /// The IDs of the schemas the indexed note matches, in matching order (D10).
    pub fn note_schema_ids(&self, path: &str) -> Result<Vec<String>> {
        let _published = self.shared.published.read().unwrap();
        self.shared.reader.lock().unwrap().note_schema_ids(path)
    }

    /// The note ID, which carries the relations the note states, and its IRI. `None` until
    /// the note is indexed. Reads only: nothing is written to the note or the catalog.
    pub fn note_name(&self, path: &str) -> Result<Option<NoteName>> {
        let _published = self.shared.published.read().unwrap();
        let mapping = Mapping::load(&self.shared.root)?;
        let predicates = crate::predicates::PredicateRegistry::load(&self.shared.root)
            .map_err(|error| Error::Catalog(error.to_string()))?;
        let facts = self.shared.reader.lock().unwrap().mapping_facts(false)?;
        let Some(note) = facts.notes.iter().find(|note| note.path == path) else {
            return Ok(None);
        };
        Ok(Mapped::new(&mapping, &predicates, &facts)
            .note_name(&note.id)
            .cloned())
    }

    /// What RDF export has no term for and leaves out, from the index. Reads only (ONT-44).
    pub fn mapping_coverage(&self) -> Result<Coverage> {
        let _published = self.shared.published.read().unwrap();
        let root = &self.shared.root;
        let mapping = Mapping::load(root)?;
        let predicates = crate::predicates::PredicateRegistry::load(root)
            .map_err(|error| Error::Catalog(error.to_string()))?;
        let types = crate::metadata::SchemaRegistry::load(root)?.note_type_ids();
        let mut facts = self.shared.reader.lock().unwrap().mapping_facts(false)?;
        facts.correspondences = crate::correspondences::Correspondences::load(root);
        Ok(coverage(&mapping, &predicates, &facts, &types))
    }

    /// Resolves a pinned layout note ID to its current indexed path without minting or
    /// repairing an identity. Missing paths remain unavailable until the person relinks.
    /// A full note ID finds its note whatever relations it was copied with (REQ-ONT-38).
    pub fn note_identity_path(&self, note_id: &str) -> Result<Option<String>> {
        let note_id = crate::mapping::stored_note_id(note_id);
        let _published = self.shared.published.read().unwrap();
        self.shared.catalog.refresh()?;
        let Some(identity) = self
            .shared
            .catalog
            .note_identity_records()
            .into_iter()
            .find(|identity| identity.id == note_id && !identity.orphaned)
        else {
            return Ok(None);
        };
        let vault = self.vault();
        Ok(vault
            .lookup(&identity.path)
            .is_ok_and(|entry| entry.kind == crate::vault::EntryKind::Note)
            .then_some(identity.path))
    }

    /// Resolves a pinned block ID to the current note path without minting or repairing an identity.
    pub fn block_identity_path(&self, block_id: &str) -> Result<Option<String>> {
        let _published = self.shared.published.read().unwrap();
        self.shared.catalog.refresh()?;
        let canonical_id = self.shared.catalog.resolve_handle(block_id)?;
        let location = self
            .shared
            .reader
            .lock()
            .unwrap()
            .block_location(&canonical_id)?;
        let Some(location) = location else {
            return Ok(None);
        };
        let vault = self.vault();
        Ok(vault
            .lookup(&location.path)
            .is_ok_and(|entry| entry.kind == crate::vault::EntryKind::Note)
            .then_some(location.path))
    }
}
