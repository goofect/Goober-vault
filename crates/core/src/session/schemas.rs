//! Schema status and constructors.

use super::*;

impl VaultSession {
    pub fn schema_status(&self) -> Result<Vec<crate::metadata::SchemaStatus>> {
        crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)
    }

    pub fn constructor_selection(
        &self,
        schema_hints: &[String],
    ) -> Result<crate::constructors::ConstructorSelection> {
        let registry = crate::metadata::SchemaRegistry::load(&self.shared.root)?;
        Ok(registry.constructor_selection(schema_hints))
    }

    pub fn constructor_schema_hints(
        &self,
        source_path: &str,
        editor_position: u32,
    ) -> Result<Vec<String>> {
        let source = self.vault().read_note_source(source_path)?;
        let offsets = crate::source_offset::SourceOffsetMap::new(source.text.as_bytes())
            .map_err(|error| Error::UnsafePatch(error.to_string()))?;
        let byte_offset = offsets
            .source_byte_from_editor_utf16(editor_position as usize)
            .map_err(|error| Error::UnsafePatch(error.to_string()))?;
        let byte_offset = u32::try_from(byte_offset)
            .map_err(|_| Error::UnsafePatch("link position is outside the indexed range".into()))?;
        let reader = self.shared.reader.lock().unwrap();
        if reader.indexed_hash(source_path)?.as_deref() != Some(source.revision.hash.as_str()) {
            return Ok(Vec::new());
        }
        let unresolved = reader
            .unresolved_relation_predicates_at(source_path, byte_offset)?
            .into_iter()
            .collect::<HashSet<_>>();
        drop(reader);
        let predicates = crate::predicates::PredicateRegistry::load(&self.shared.root)
            .map_err(|error| Error::Catalog(error.to_string()))?;
        let mut seen = HashSet::new();
        let mut hints = Vec::new();
        for (name, definition) in predicates.definitions {
            if unresolved.contains(&name) {
                for schema_id in definition.range {
                    if seen.insert(schema_id.clone()) {
                        hints.push(schema_id);
                    }
                }
            }
        }
        Ok(hints)
    }

    pub fn create_constructor_note(&self, schema_id: &str, title: &str) -> Result<String> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let registry = crate::metadata::SchemaRegistry::load(&self.shared.root)?;
        let definition = registry
            .constructor_definition(schema_id)
            .ok_or_else(|| Error::SchemaNotFound(schema_id.to_string()))?;
        let (path, text) = definition.render_note(title)?;
        let mut candidate = path.clone();
        let mut suffix = 2u32;
        loop {
            match crate::block_ops::create_note_if_absent(&self.shared.root, &candidate, &text) {
                Ok(true) => break,
                Ok(false) | Err(Error::AlreadyExists(_)) => {
                    candidate = constructor_path_with_suffix(&path, suffix);
                    suffix = suffix.checked_add(1).ok_or_else(|| {
                        Error::InvalidPath("too many notes use this constructor path".into())
                    })?;
                }
                Err(error) => return Err(error),
            }
        }
        crate::write_token::issue_bytes(&self.shared.root.join(&candidate), text.as_bytes());
        self.enqueue(Job::Saved);
        Ok(candidate)
    }

    pub fn schema_adopt_active(
        &self,
        schema_id: &str,
        expected_active_hash: Option<&str>,
        expected_working_hash: Option<&str>,
    ) -> Result<crate::metadata::SchemaOutcome> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let status = schema_status_for_id(
            &crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)?,
            schema_id,
        )?;
        refuse_duplicate_schema(&status)?;
        if status.active_hash.as_deref() != expected_active_hash
            || status.working_hash.as_deref() != expected_working_hash
        {
            return Ok(crate::metadata::SchemaOutcome::Stale { status });
        }
        let Some(active_hash) = status.active_hash.as_deref() else {
            return Ok(crate::metadata::SchemaOutcome::Stale { status });
        };
        if !self.shared.catalog.adopt_schema_active_file(
            schema_id,
            active_hash,
            &status.path,
            status.working_hash.as_deref(),
        )? {
            let current =
                crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)?;
            return Ok(crate::metadata::SchemaOutcome::Stale {
                status: schema_status_for_id(&current, schema_id)?,
            });
        }
        self.enqueue(Job::Reconcile);
        let current = crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)?;
        Ok(crate::metadata::SchemaOutcome::Done {
            status: schema_status_for_id(&current, schema_id)?,
        })
    }

    pub fn schema_keep_working(
        &self,
        schema_id: &str,
        expected_working_hash: Option<&str>,
        competing_heads: &[String],
    ) -> Result<crate::metadata::SchemaOutcome> {
        self.writable()?;
        let _save = self.shared.save_lock.lock().unwrap();
        let status = schema_status_for_id(
            &crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)?,
            schema_id,
        )?;
        refuse_duplicate_schema(&status)?;
        let mut expected_heads = competing_heads.to_vec();
        expected_heads.sort();
        expected_heads.dedup();
        if status.working_hash.as_deref() != expected_working_hash || status.heads != expected_heads
        {
            return Ok(crate::metadata::SchemaOutcome::Stale { status });
        }
        let Some(working) = self
            .shared
            .catalog
            .working_schema_files()?
            .into_iter()
            .find(|file| file.schema_id == schema_id && file.path == status.path)
        else {
            return Ok(crate::metadata::SchemaOutcome::Stale { status });
        };
        if Some(working.hash.as_str()) != expected_working_hash {
            let current =
                crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)?;
            return Ok(crate::metadata::SchemaOutcome::Stale {
                status: schema_status_for_id(&current, schema_id)?,
            });
        }
        match self.shared.catalog.resolve_schema_version(
            schema_id,
            &working.bytes,
            competing_heads,
        )? {
            crate::catalog::SchemaResolution::Resolved { .. } => {
                self.enqueue(Job::Reconcile);
                let current =
                    crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)?;
                Ok(crate::metadata::SchemaOutcome::Done {
                    status: schema_status_for_id(&current, schema_id)?,
                })
            }
            crate::catalog::SchemaResolution::StaleHeads { .. } => {
                let current =
                    crate::metadata::schema_statuses(&self.shared.root, &self.shared.catalog)?;
                Ok(crate::metadata::SchemaOutcome::Stale {
                    status: schema_status_for_id(&current, schema_id)?,
                })
            }
        }
    }
}
