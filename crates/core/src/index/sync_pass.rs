//! The index writer: opening, rebuilding and syncing the index against the vault, and committing a pass.

use super::*;

impl Index {
    /// Opens the index at `path`, creating it, or rebuilding it if it is unusable.
    /// Returns the reason when it had to start over.
    pub fn open(path: &Path) -> Result<(Index, Option<String>)> {
        ensure_supported_sqlite_version()?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|source| crate::Error::Io {
                path: dir.to_path_buf(),
                source,
            })?;
        }
        // Opening can switch the journal mode or rebuild the schema; serialize that work
        // with syncs so concurrent first CLI opens cannot race SQLite initialization.
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let mut lock_name = path.file_name().unwrap_or_default().to_os_string();
        lock_name.push(".sync.lock");
        let lock_path = parent.join(lock_name);
        let open_lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|source| crate::Error::Io {
                path: lock_path.clone(),
                source,
            })?;
        open_lock.lock().map_err(|source| crate::Error::Io {
            path: lock_path,
            source,
        })?;
        let existed = path.exists();
        match try_open(path) {
            Ok(conn) => Ok((
                Index {
                    conn,
                    path: path.to_path_buf(),
                    memory: false,
                    vocab_dir: None,
                },
                None,
            )),
            Err(OpenFailure::Fatal(error)) => Err(error.into()),
            Err(OpenFailure::Rebuild(reason)) => {
                let conn = rebuild_db(path).map_err(OpenFailure::into_sql)?;
                let why = if existed { Some(reason) } else { None };
                Ok((
                    Index {
                        conn,
                        path: path.to_path_buf(),
                        memory: false,
                        vocab_dir: None,
                    },
                    why,
                ))
            }
        }
    }

    /// An index held only in memory, for a vault opened read-only because no local folder
    /// can hold one (D66). It is built on each open and never touches the disk.
    /// Names the folder of device-local vocabulary packs. A missing folder is no packs.
    pub fn set_vocab_dir(&mut self, dir: Option<PathBuf>) {
        self.vocab_dir = dir;
    }

    pub fn open_in_memory() -> Result<Index> {
        ensure_supported_sqlite_version()?;
        let uri = format!(
            "file:notes-index-{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4().simple()
        );
        let conn = Connection::open_with_flags(&uri, memory_flags())?;
        conn.set_prepared_statement_cache_capacity(STATEMENT_CACHE_CAPACITY);
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(SCHEMA)?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(Index {
            conn,
            path: PathBuf::from(uri),
            memory: true,
            vocab_dir: None,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Starts a write transaction that holds SQLite's per-index writer lock until the
    /// returned transaction is dropped. Note-file writes use it to coordinate sessions.
    pub(crate) fn begin_writer_lock(&mut self) -> Result<Transaction<'_>> {
        Ok(self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?)
    }

    /// A read-only connection for queries. Any number may exist beside the one writer.
    pub fn reader(&self) -> Result<IndexReader> {
        if self.memory {
            let conn = Connection::open_with_flags(&self.path, memory_flags())?;
            conn.busy_timeout(BUSY_TIMEOUT)?;
            conn.pragma_update(None, "foreign_keys", "ON")?;
            conn.pragma_update(None, "query_only", "ON")?;
            return Ok(IndexReader {
                conn: OwnedConnection(conn),
            });
        }
        IndexReader::open(&self.path)
    }

    /// Truncates the WAL after an idle writer batch. A busy reader can defer the work;
    /// the next idle interval will retry it.
    pub(crate) fn checkpoint_wal_if_idle(&self) -> Result<bool> {
        let (busy, _log_frames, _checkpointed_frames): (i64, i64, i64) =
            self.conn
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?;
        Ok(busy == 0)
    }

    /// Clears the index and builds it again from the vault, in one transaction: readers
    /// see the old index until the new one is complete.
    pub fn rebuild(&mut self, vault: &Vault) -> Result<SyncReport> {
        self.prepare_rebuild(vault)?.commit()
    }

    pub fn rebuild_with_catalog(&mut self, vault: &Vault, catalog: &Catalog) -> Result<SyncReport> {
        self.prepare_rebuild_with_catalog(vault, catalog)?.commit()
    }

    /// A rebuild, ready to commit.
    pub fn prepare_rebuild(&mut self, vault: &Vault) -> Result<PendingSync<'_>> {
        let mut pending = self.prepare(vault, SyncScope::Full, true, None, false)?;
        pending.report.rebuilt = Some("rebuild requested".into());
        Ok(pending)
    }

    pub fn prepare_rebuild_with_catalog<'a>(
        &'a mut self,
        vault: &Vault,
        catalog: &'a Catalog,
    ) -> Result<PendingSync<'a>> {
        let mut pending = self.prepare(vault, SyncScope::Full, true, Some(catalog), false)?;
        pending.report.rebuilt = Some("rebuild requested".into());
        Ok(pending)
    }

    /// Brings the index in line with the vault, hashing every note (`SyncScope::Full`).
    pub fn sync(&mut self, vault: &Vault) -> Result<SyncReport> {
        self.sync_scoped(vault, SyncScope::Full)
    }

    pub fn sync_with_catalog(&mut self, vault: &Vault, catalog: &Catalog) -> Result<SyncReport> {
        // Used when a vault opens: what changed then changed while the app was closed.
        self.prepare(vault, SyncScope::Full, false, Some(catalog), true)?
            .commit()
    }

    /// Brings the index in line with the vault. Notes are streamed through BLAKE3 as the
    /// scope says; bodies are loaded and parsed only when the hash changes, in bounded
    /// batches.
    pub fn sync_scoped(&mut self, vault: &Vault, scope: SyncScope<'_>) -> Result<SyncReport> {
        self.prepare(vault, scope, false, None, false)?.commit()
    }

    /// A sync, written but not committed: readers keep seeing the index as it was until
    /// `commit`, so the caller can publish it together with the matching vault snapshot.
    /// Dropping it rolls everything back.
    pub fn prepare_sync_with_catalog<'a>(
        &'a mut self,
        vault: &Vault,
        scope: SyncScope<'_>,
        catalog: &'a Catalog,
    ) -> Result<PendingSync<'a>> {
        self.prepare(vault, scope, false, Some(catalog), false)
    }

    pub(super) fn prepare<'a>(
        &'a mut self,
        vault: &Vault,
        scope: SyncScope<'_>,
        clear: bool,
        catalog: Option<&'a Catalog>,
        opening: bool,
    ) -> Result<PendingSync<'a>> {
        let sync_lock = if self.memory {
            None
        } else {
            let parent = self.path.parent().unwrap_or_else(|| Path::new("."));
            fs::create_dir_all(parent).map_err(|source| Error::Io {
                path: parent.to_path_buf(),
                source,
            })?;
            let mut lock_name = self.path.file_name().unwrap_or_default().to_os_string();
            lock_name.push(".sync.lock");
            let lock_path = parent.join(lock_name);
            let file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&lock_path)
                .map_err(|source| Error::Io {
                    path: lock_path.clone(),
                    source,
                })?;
            file.lock().map_err(|source| Error::Io {
                path: lock_path,
                source,
            })?;
            Some(file)
        };
        if let Some(catalog) = catalog {
            catalog.refresh()?;
            catalog.observe_schema_versions()?;
        }
        let schemas = SchemaRegistry::load(vault.root())?;
        let predicates = crate::predicates::PredicateRegistry::load(vault.root())
            .map_err(|error| Error::Catalog(error.to_string()))?;
        for diagnostic in predicates
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "inheritance_axis_deferred_info")
        {
            vault.record_diagnostic(
                ".notes-app/predicates.json",
                DiagnosticKind::DeferredInheritanceAxis,
                diagnostic.message.clone(),
            );
        }
        let inference = crate::inference_rules::InferenceRules::load(vault.root());
        for message in predicates
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "predicate_invalid_inference_rule")
            .map(|diagnostic| diagnostic.message.clone())
            .map(|message| (".notes-app/predicates.json", message))
            .chain(
                inference
                    .diagnostics
                    .iter()
                    .map(|d| (d.path.as_str(), d.message.clone())),
            )
        {
            vault.record_diagnostic(message.0, DiagnosticKind::InvalidInferenceRule, message.1);
        }
        let mapping = crate::mapping::Mapping::load(vault.root())
            .map_err(|error| Error::Catalog(error.to_string()))?;
        for message in &mapping.diagnostics {
            vault.record_diagnostic(
                crate::mapping::MAPPING_PATH,
                DiagnosticKind::InvalidMappingDeclaration,
                message.clone(),
            );
        }
        let mut concepts = crate::concepts::ConceptRegistry::load(vault.root());
        if let Some(dir) = &self.vocab_dir {
            concepts.add_packs(dir);
        }
        for diagnostic in &concepts.diagnostics {
            vault.record_diagnostic(
                &diagnostic.path,
                DiagnosticKind::InvalidConceptDeclaration,
                diagnostic.message.clone(),
            );
        }
        let task_statuses = crate::metadata::TaskStatusMap::load(vault.root());
        for message in task_statuses.diagnostics() {
            vault.record_diagnostic(
                ".notes-app/tasks.json",
                DiagnosticKind::InvalidTaskStatuses,
                message.clone(),
            );
        }
        if let Some(catalog) = catalog {
            release_displaced_notes(&self.conn, vault, catalog, opening)?;
        }
        let note_paths_by_id = if let Some(catalog) = catalog {
            let note_paths = vault
                .notes()
                .map(|note| note.path.clone())
                .collect::<Vec<_>>();
            catalog
                .ensure_note_identities(&note_paths)?
                .into_iter()
                .map(|(path, id)| (id, path))
                .collect()
        } else {
            HashMap::new()
        };
        let catalog_file_ids: HashMap<String, String> = note_paths_by_id
            .iter()
            .map(|(id, path)| (path.clone(), id.clone()))
            .collect();
        let app_property_entries = if let Some(catalog) = catalog {
            catalog
                .all_app_properties()
                .into_iter()
                .map(|mut entry| {
                    entry.entity = catalog.resolve_identity(&entry.entity)?;
                    if let Some(path) = note_paths_by_id.get(&entry.entity) {
                        entry.entity = path.clone();
                    }
                    Ok(entry)
                })
                .collect::<Result<Vec<_>>>()?
        } else {
            Vec::new()
        };
        let mut app_properties = HashMap::<String, Vec<AppPropertyEntry>>::new();
        for entry in app_property_entries.iter().cloned() {
            app_properties
                .entry(entry.entity.clone())
                .or_default()
                .push(entry);
        }
        let app_property_hash = blake3::hash(
            &serde_json::to_vec(&app_property_entries)
                .map_err(|error| Error::Catalog(error.to_string()))?,
        )
        .to_hex()
        .to_string();
        let identity_hash = match catalog {
            Some(catalog) => catalog.identity_state_hash()?,
            None => "legacy-identities".into(),
        };
        let previous_schema_hash: Option<String> = if clear {
            None
        } else {
            self.conn
                .query_row(
                    "SELECT value FROM metadata_state WHERE key='schema_hash'",
                    [],
                    |r| r.get(0),
                )
                .optional()?
        };
        let schemas_changed =
            clear || previous_schema_hash.as_deref() != Some(schemas.content_hash.as_str());
        let previous_predicate_hash: Option<String> = if clear {
            None
        } else {
            self.conn
                .query_row(
                    "SELECT value FROM metadata_state WHERE key='predicate_hash'",
                    [],
                    |r| r.get(0),
                )
                .optional()?
        };
        let predicates_changed =
            clear || previous_predicate_hash.as_deref() != Some(predicates.content_hash.as_str());
        let previous_inference_hash: Option<String> = if clear {
            None
        } else {
            self.conn
                .query_row(
                    "SELECT value FROM metadata_state WHERE key='inference_hash'",
                    [],
                    |r| r.get(0),
                )
                .optional()?
        };
        let inference_changed =
            clear || previous_inference_hash.as_deref() != Some(inference.content_hash.as_str());
        let previous_app_property_hash: Option<String> = if clear {
            None
        } else {
            self.conn
                .query_row(
                    "SELECT value FROM metadata_state WHERE key='app_property_hash'",
                    [],
                    |r| r.get(0),
                )
                .optional()?
        };
        let app_properties_changed =
            clear || previous_app_property_hash.as_deref() != Some(app_property_hash.as_str());
        let previous_identity_hash: Option<String> = if clear {
            None
        } else {
            self.conn
                .query_row(
                    "SELECT value FROM metadata_state WHERE key='identity_hash'",
                    [],
                    |r| r.get(0),
                )
                .optional()?
        };
        let identities_changed =
            clear || previous_identity_hash.as_deref() != Some(identity_hash.as_str());
        let previous_task_status_hash: Option<String> = if clear {
            None
        } else {
            self.conn
                .query_row(
                    "SELECT value FROM metadata_state WHERE key='task_status_hash'",
                    [],
                    |r| r.get(0),
                )
                .optional()?
        };
        let task_statuses_changed =
            clear || previous_task_status_hash.as_deref() != Some(task_statuses.content_hash());
        let derived_metadata_changed = clear
            || schemas_changed
            || predicates_changed
            || app_properties_changed
            || identities_changed
            || task_statuses_changed;
        let started = Instant::now();
        let mut report = SyncReport::default();

        let mut known: HashMap<String, Row> = HashMap::new();
        let mut stmt = self
            .conn
            .prepare("SELECT file_id, path, content_hash, size, modified FROM files")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(1)?,
                Row {
                    id: r.get(0)?,
                    hash: r.get(2)?,
                    size: r.get(3)?,
                    mtime_ms: r.get(4)?,
                },
            ))
        })?;
        for row in rows {
            let (path, row) = row?;
            known.insert(path, row);
        }
        drop(stmt);
        // The catalog decides a note's ID (INV-IDX-01). A row holding another ID for a note
        // that is here is replaced, never updated: its ID may now name a different note.
        let wanted: HashSet<&str> = catalog_file_ids.values().map(String::as_str).collect();
        let mismatched: Vec<String> = known
            .iter()
            .filter(|(path, row)| {
                catalog_file_ids
                    .get(*path)
                    .is_some_and(|id| *id != row.id)
                    && vault.lookup(path).is_ok()
                    // An unreadable note keeps its rows unless another note needs the ID.
                    && (wanted.contains(row.id.as_str()) || vault.note_revision(path).is_ok())
            })
            .map(|(path, _)| path.clone())
            .collect();
        let stale: Vec<(String, Row)> = mismatched
            .iter()
            .filter_map(|path| known.remove_entry(path))
            .collect();

        let mut pending: Vec<(&TreeEntry, Option<Row>)> = Vec::new();
        let mut unchanged = Vec::new();
        let vault_note_count = vault.notes().count();
        for e in vault.notes() {
            match known.remove(&e.path) {
                Some(r)
                    if !derived_metadata_changed
                        && matches!(scope, SyncScope::Changed(hints) if !hints.contains(&e.path))
                        && vault.meta(e.id).is_some_and(|m| {
                            m.size as i64 == r.size
                                && m.mtime_ms.is_some()
                                && m.mtime_ms.map(|t| t as i64) == r.mtime_ms
                        }) =>
                {
                    report.unchanged += 1;
                }
                Some(r) => {
                    report.hashed += 1;
                    match vault.note_revision(&e.path) {
                        Ok(revision) if revision.hash == r.hash && !derived_metadata_changed => {
                            unchanged.push((r, revision));
                        }
                        Ok(_) => pending.push((e, Some(r))),
                        Err(Error::FileUnavailable(_)) => {
                            // The old rows and identities stay in place until hydration succeeds.
                        }
                        Err(_) => {
                            // A read failure does not confirm deletion. Keep the old indexed
                            // note and identity until metadata can distinguish absence.
                            let _ = r;
                        }
                    }
                }
                None => {
                    report.hashed += 1;
                    pending.push((e, None));
                }
            }
        }
        // Whatever is left in `known` is gone from the vault, unless the walk could not
        // inspect that path. Keep those old rows until a later successful reconciliation
        // can distinguish a deletion from an unreadable folder or file.
        let unavailable: Vec<String> = vault
            .diagnostics()
            .into_iter()
            .filter(|d| {
                matches!(
                    d.kind,
                    DiagnosticKind::UnreadableFolder
                        | DiagnosticKind::UnreadableFile
                        | DiagnosticKind::FileUnavailable
                        | DiagnosticKind::HydrationTimeout
                )
            })
            .map(|d| d.path)
            .collect();
        let mut gone: Vec<(String, Row)> = known
            .into_iter()
            .filter(|(path, _)| {
                vault.confirms_note_gone(path)
                    && !unavailable.iter().any(|unreadable| {
                        path == unreadable
                            || (!unreadable.is_empty()
                                && path.starts_with(&format!("{unreadable}/")))
                    })
            })
            .collect();
        gone.sort_by(|a, b| a.0.cmp(&b.0));
        // Files this device had indexed and watched disappear, and those it saw change.
        let vanished = gone
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        let mut rewritten = vanished.iter().cloned().collect::<HashSet<_>>();
        let bulk_rebuild_note_caches = !pending.is_empty() && pending.len() == vault_note_count;
        let relation_dirty_paths = pending
            .iter()
            .map(|(entry, _)| entry.path.clone())
            .chain(gone.iter().map(|(path, _)| path.clone()))
            .collect::<HashSet<_>>();
        let relation_full_rebuild = clear
            || schemas_changed
            || predicates_changed
            || app_properties_changed
            || identities_changed
            || task_statuses_changed
            || !gone.is_empty()
            || pending.iter().any(|(_, row)| row.is_none());

        let mut identity_paths = pending
            .iter()
            .filter_map(|(entry, row)| row.as_ref().map(|_| entry.path.clone()))
            .collect::<HashSet<_>>();
        identity_paths.extend(gone.iter().map(|(path, _)| path.clone()));
        identity_paths.extend(mismatched.iter().cloned());
        let mut previous_identities = if let Some(catalog) = catalog {
            previous_block_identities(&self.conn, &identity_paths, clear, catalog)?
        } else {
            Vec::new()
        };
        // Only a block this index held can be seen to vanish (REQ-IDN-18).
        let held = previous_identities
            .iter()
            .map(|identity| identity.block_id.clone())
            .collect::<HashSet<_>>();
        if matches!(scope, SyncScope::Full)
            && let Some(catalog) = catalog
        {
            // A disappeared block no longer has an index row after its first review pass.
            // On open and full reconciliation, recover its last catalog fingerprint so
            // the review can be derived again from the current files.
            let fingerprints = catalog.identity_fingerprints_by_id(&catalog.identity_ids())?;
            for (block_id, fingerprints) in fingerprints {
                if held.contains(&block_id) {
                    continue;
                }
                if let Some(fingerprint) = fingerprints.into_iter().next() {
                    previous_identities.push(PreviousBlockIdentity {
                        block_id,
                        path: fingerprint.path.clone(),
                        anchor: None,
                        fingerprint,
                    });
                }
            }
        }
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM task_statuses", [])?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO task_statuses(character,label,counts) VALUES(?1,?2,?3)",
            )?;
            for definition in task_statuses.definitions() {
                let counts = match definition.counts {
                    crate::metadata::TaskStatusCounts::Open => "open",
                    crate::metadata::TaskStatusCounts::Complete => "complete",
                    crate::metadata::TaskStatusCounts::Excluded => "excluded",
                };
                insert.execute(params![definition.character, definition.label, counts])?;
            }
        }
        if bulk_rebuild_note_caches {
            tx.execute_batch(
                "DROP INDEX IF EXISTS cache_block_ancestry_by_ancestor;
                 DROP INDEX IF EXISTS cache_effective_properties_by_key;",
            )?;
        }
        // A rebuild re-reads every available note, but leaves unavailable or unreadable rows
        // in place. A path is removed only after the metadata walk confirms it is gone.
        // Block identity is globally unique. A move can assign the source's durable ID to
        // a destination note that sorts earlier in `pending`; release all rows being
        // replaced before inserting either side so row order cannot cause a transient
        // UNIQUE violation inside this transaction.
        // What the changed notes held, read before their rows are replaced.
        let mut before_change = HashMap::new();
        if catalog.is_some() {
            for row in pending.iter().filter_map(|(_, row)| row.as_ref()) {
                if let Some(blocks) = indexed_blocks(&tx, &row.id)? {
                    before_change.insert(row.id.clone(), blocks);
                }
            }
        }
        for (_, row) in &pending {
            if let Some(row) = row {
                delete_query_caches_for_file(&tx, &row.id)?;
                tx.execute("DELETE FROM blocks WHERE file_id=?1", [&row.id])?;
            }
        }
        for (_, row) in &gone {
            delete_query_caches_for_file(&tx, &row.id)?;
            tx.execute("DELETE FROM blocks WHERE file_id=?1", [&row.id])?;
        }
        // Before any insert, so a replaced row cannot collide with the note taking its ID.
        for (_, row) in &stale {
            delete_query_caches_for_file(&tx, &row.id)?;
            delete_note_row(&tx, &row.id)?;
        }
        for (row, revision) in unchanged {
            tx.execute(
                "UPDATE files SET size=?2, modified=?3 WHERE file_id=?1",
                params![
                    row.id,
                    revision.size as i64,
                    revision.mtime_ms.map(|m| m as i64)
                ],
            )?;
            report.unchanged += 1;
        }
        // Every read goes through the bounded content-read queue, which refuses a job
        // when full. Keep the indexer's outstanding reads well under that bound so large
        // machines do not report readable notes as unavailable, and saves still fit.
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(crate::note::INDEX_READ_THREADS_MAX);
        let mut note_identity_hash_updates = Vec::new();
        let records = catalog.map(Catalog::recorded_bindings).unwrap_or_default();
        let mut seen_notes = Vec::new();
        for chunk in pending.chunks(CHUNK) {
            let per = chunk.len().div_ceil(threads).max(1);
            let read: Vec<_> = std::thread::scope(|s| {
                let handles: Vec<_> = chunk
                    .chunks(per)
                    .map(|part| {
                        s.spawn(move || {
                            part.iter()
                                .map(|(e, _)| {
                                    vault.read_note_lossy(&e.path).map(|(file, lossy)| {
                                        let analysis = analyze(&file.text_lossy());
                                        (file, analysis, lossy)
                                    })
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();
                join_readers(vault.root(), handles)
            })?;

            let (fingerprint_groups, texts): (Vec<_>, Vec<_>) = chunk
                .iter()
                .zip(&read)
                .map(|((entry, row), result)| {
                    let (file, analysis, _) = result.as_ref().ok()?;
                    if !derived_metadata_changed
                        && row.as_ref().is_some_and(|r| r.hash == file.revision.hash)
                    {
                        return None;
                    }
                    let text = file.text_lossy();
                    let fingerprints = crate::fingerprint::block_fingerprints_in(
                        vault.root(),
                        &entry.path,
                        &text,
                        analysis,
                    );
                    Some((fingerprints, text))
                })
                .map(|group| group.unzip())
                .unzip();
            // A text recorded before gets its IDs back. Only a change of the file does
            // this, so two devices never push IDs back and forth.
            if let Some(catalog) = catalog {
                for (index, result) in read.iter().enumerate() {
                    let ((entry, row), Ok((file, _, _))) = (&chunk[index], result) else {
                        continue;
                    };
                    let changed = row
                        .as_ref()
                        .is_none_or(|row| row.hash != file.revision.hash);
                    if let (Some(fingerprints), Some(note_id)) = (
                        fingerprint_groups[index].as_deref(),
                        catalog_file_ids.get(&entry.path),
                    ) && changed
                    {
                        catalog.restore_recorded(
                            &records,
                            note_id,
                            &file.revision.hash,
                            fingerprints,
                        )?;
                        // A text never seen before is matched against what was here.
                        let text = file.revision.hash.clone();
                        if !records.contains_key(&(note_id.clone(), text))
                            && let Some(row) = row
                            && let Some((pieces, before)) = before_change.get(&row.id)
                            && let Ok((_, analysis, false)) = result.as_ref()
                            && let Some(source) = texts[index].as_deref()
                        {
                            let pairs = crate::matching::match_blocks(
                                pieces,
                                &crate::matching::outline(source, analysis),
                            );
                            let before = at_path(before, fingerprints);
                            catalog.carry_matched(&before, &pairs, fingerprints, false)?;
                        }
                    }
                }
            }
            let mut identities_by_note: Vec<Option<Vec<String>>> = if let Some(catalog) = catalog {
                // Unminted blocks use derived IDs; the sole write exception below repairs a
                // proven portable-anchor save that stopped before its catalog event.
                catalog.identities_or_provisional_groups(&fingerprint_groups, &texts)?
            } else {
                fingerprint_groups
                    .iter()
                    .map(|group| {
                        group
                            .as_ref()
                            .map(|fps| legacy_identity_ids(fps))
                            .transpose()
                    })
                    .collect::<Result<Vec<_>>>()?
            };

            if let Some(catalog) = catalog {
                for (index, result) in read.iter().enumerate() {
                    let (Some((_, analysis, false)), Some(fingerprints), Some(block_ids)) = (
                        result.as_ref().ok(),
                        fingerprint_groups[index].as_deref(),
                        identities_by_note[index].as_mut(),
                    ) else {
                        continue;
                    };
                    crate::metadata::recover_portable_identities(
                        catalog,
                        analysis,
                        fingerprints,
                        block_ids,
                    )?;
                }
                for (index, ((entry, _), result)) in chunk.iter().zip(&read).enumerate() {
                    let (
                        Ok((file, analysis, false)),
                        Some(fingerprints),
                        Some(block_ids),
                        Some(text),
                    ) = (
                        result,
                        fingerprint_groups[index].as_deref(),
                        identities_by_note[index].as_deref(),
                        texts[index].as_deref(),
                    )
                    else {
                        continue;
                    };
                    let blocks = recorded_blocks(analysis, fingerprints, block_ids, text);
                    if let Some(note_id) = catalog_file_ids.get(&entry.path)
                        && !blocks.is_empty()
                    {
                        seen_notes.push(SeenNote {
                            note_id: note_id.clone(),
                            path: entry.path.clone(),
                            text: file.revision.hash.clone(),
                            blocks,
                        });
                    }
                }
            }
            for (index, ((entry, row), result)) in chunk.iter().zip(read).enumerate() {
                let (file, analysis, lossy) = match result {
                    Ok(result) => result,
                    Err(Error::FileUnavailable(message)) => {
                        // Returning drops the transaction, including any pre-delete done for
                        // a possible identity move, so neither rows nor IDs are lost.
                        if row.is_some() {
                            return Err(Error::FileUnavailable(message));
                        }
                        // A new placeholder has no prior rows to preserve. Leave it out of
                        // the index until a later read can hydrate its contents.
                        continue;
                    }
                    Err(error) => {
                        // Keep an existing note intact if the file became unavailable or
                        // unreadable after hashing. Dropping this transaction restores its
                        // blocks and identity before returning the diagnostic.
                        if row.is_some() {
                            return Err(error);
                        }
                        continue;
                    }
                };
                if file.revision.size == 0
                    && row
                        .as_ref()
                        .is_some_and(|row| row.hash != file.revision.hash)
                {
                    report.emptied.push(entry.path.clone());
                }
                if catalog.is_some() {
                    note_identity_hash_updates
                        .push((entry.path.clone(), file.revision.hash.clone()));
                }
                match row {
                    Some(r) if r.hash == file.revision.hash && !derived_metadata_changed => {
                        tx.execute(
                            "UPDATE files SET size=?2, modified=?3 WHERE file_id=?1",
                            params![
                                r.id,
                                file.revision.size as i64,
                                file.revision.mtime_ms.map(|m| m as i64)
                            ],
                        )?;
                        report.unchanged += 1;
                    }
                    Some(r) if r.hash == file.revision.hash => {
                        let block_ids = identities_by_note[index].as_deref().unwrap_or(&[]);
                        write_note(
                            &tx,
                            Some(&r.id),
                            entry,
                            &file,
                            &analysis,
                            NoteWriteOptions {
                                block_ids,
                                app_properties: &app_properties,
                                schemas: &schemas,
                                task_statuses: &task_statuses,
                                lossy,
                                fingerprints: fingerprint_groups[index].as_deref().unwrap_or(&[]),
                                catalog_file_ids: &catalog_file_ids,
                            },
                        )?;
                        report.unchanged += 1;
                    }
                    Some(r) => {
                        rewritten.insert(entry.path.clone());
                        let block_ids = identities_by_note[index].as_deref().unwrap_or(&[]);
                        write_note(
                            &tx,
                            Some(&r.id),
                            entry,
                            &file,
                            &analysis,
                            NoteWriteOptions {
                                block_ids,
                                app_properties: &app_properties,
                                schemas: &schemas,
                                task_statuses: &task_statuses,
                                lossy,
                                fingerprints: fingerprint_groups[index].as_deref().unwrap_or(&[]),
                                catalog_file_ids: &catalog_file_ids,
                            },
                        )?;
                        report
                            .changed
                            .push((entry.path.clone(), file.revision.clone()));
                    }
                    None => {
                        if stale.iter().any(|(path, row)| {
                            *path == entry.path && row.hash != file.revision.hash
                        }) {
                            rewritten.insert(entry.path.clone());
                        }
                        let block_ids = identities_by_note[index].as_deref().unwrap_or(&[]);
                        // The catalog keeps one id per note across renames, so a path whose
                        // id still names a vanished row is that row moved.
                        let renamed_from = catalog_file_ids
                            .get(&entry.path)
                            .and_then(|id| gone.iter().position(|(_, g)| &g.id == id))
                            .or_else(|| gone.iter().position(|(_, g)| g.hash == file.revision.hash))
                            .or(renamed_file_by_identity(&tx, &gone, block_ids)?);
                        if let Some(i) = renamed_from {
                            let (from, old) = gone.remove(i);
                            // A rename made outside the app has a new ID in the catalog.
                            let keeps_id = catalog_file_ids
                                .get(&entry.path)
                                .is_none_or(|id| *id == old.id);
                            if !keeps_id {
                                delete_note_row(&tx, &old.id)?;
                            }
                            write_note(
                                &tx,
                                keeps_id.then_some(old.id.as_str()),
                                entry,
                                &file,
                                &analysis,
                                NoteWriteOptions {
                                    block_ids,
                                    app_properties: &app_properties,
                                    schemas: &schemas,
                                    task_statuses: &task_statuses,
                                    lossy,
                                    fingerprints: fingerprint_groups[index]
                                        .as_deref()
                                        .unwrap_or(&[]),
                                    catalog_file_ids: &catalog_file_ids,
                                },
                            )?;
                            report.renamed.push((from, entry.path.clone()));
                        } else {
                            let block_ids = identities_by_note[index].as_deref().unwrap_or(&[]);
                            write_note(
                                &tx,
                                None,
                                entry,
                                &file,
                                &analysis,
                                NoteWriteOptions {
                                    block_ids,
                                    app_properties: &app_properties,
                                    schemas: &schemas,
                                    task_statuses: &task_statuses,
                                    lossy,
                                    fingerprints: fingerprint_groups[index]
                                        .as_deref()
                                        .unwrap_or(&[]),
                                    catalog_file_ids: &catalog_file_ids,
                                },
                            )?;
                            if stale.iter().any(|(path, _)| *path == entry.path) {
                                report
                                    .changed
                                    .push((entry.path.clone(), file.revision.clone()));
                            } else {
                                report.added.push(entry.path.clone());
                            }
                        }
                    }
                }
            }
        }
        if let Some(catalog) = catalog {
            catalog.update_note_identity_hashes(&note_identity_hash_updates)?;
        }
        for (path, row) in gone {
            delete_note_row(&tx, &row.id)?;
            report.removed.push(path);
        }
        let mut unbound_identities = Vec::new();
        if catalog.is_some() {
            let mut seen = HashSet::new();
            let mut orphaned = Vec::new();
            for previous in &previous_identities {
                if previous
                    .block_id
                    .starts_with(crate::catalog::PROVISIONAL_PREFIX)
                    || previous.block_id.starts_with("legacy:")
                    || !seen.insert(previous.block_id.clone())
                {
                    continue;
                }
                let still_present: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM blocks WHERE block_id=?1)",
                    [&previous.block_id],
                    |row| row.get(0),
                )?;
                if still_present {
                    continue;
                }
                orphaned.push(previous.clone());
            }
            let evidence = if orphaned.is_empty() {
                Vec::new()
            } else {
                current_identity_evidence(vault, &tx, &orphaned)?
            };
            // A block whose note did not change was not deleted: the records have moved
            // ahead of the file, and its binding must wait for it.
            unbound_identities.extend(
                orphaned
                    .iter()
                    .filter(|previous| {
                        held.contains(&previous.block_id) && rewritten.contains(&previous.path)
                    })
                    .map(|previous| (previous.block_id.clone(), previous.fingerprint.clone())),
            );
            for previous in orphaned {
                let excerpt =
                    catalog.and_then(|catalog| catalog.recorded_excerpt(&previous.block_id));
                let (candidates, probable_move) =
                    identity_candidates(&evidence, &previous, excerpt.as_deref());
                report.identity_reviews.push(IdentityReview {
                    block_id: previous.block_id.clone(),
                    from_path: previous.path.clone(),
                    anchor: previous.anchor.clone(),
                    fingerprint: previous.fingerprint.clone(),
                    excerpt,
                    candidates,
                    probable_move,
                });
            }
        }
        if let Some(catalog) = catalog {
            tx.execute("DELETE FROM block_aliases", [])?;
            let mut stmt = tx
                .prepare_cached("INSERT INTO block_aliases(alias_id,canonical_id) VALUES(?1,?2)")?;
            for (alias, canonical) in catalog.aliases()? {
                stmt.execute(params![alias, canonical])?;
            }
        }
        if bulk_rebuild_note_caches {
            rebuild_note_query_cache_indexes(&tx)?;
        }
        refresh_link_targets(
            &tx,
            vault,
            (!relation_full_rebuild).then_some(&relation_dirty_paths),
        )?;
        // Before the relation caches: a link-valued qualifier may name a concept.
        let concepts_changed = super::overlay::refresh_concepts(&tx, &concepts)?;
        refresh_relation_caches(
            &tx,
            vault,
            &predicates,
            if relation_full_rebuild {
                None
            } else {
                Some(&relation_dirty_paths)
            },
        )?;
        if relation_full_rebuild
            || !relation_dirty_paths.is_empty()
            || inference_changed
            || concepts_changed
        {
            // Qualifiers first: inference copies the declared keys onto the rows it derives.
            super::qualifiers::refresh_qualifiers(&tx, vault)?;
            super::qualifier_rules::refresh_qualifier_rules(&tx, &predicates)?;
            if !super::inferred::refresh_inferred_edges(&tx, &predicates, &inference)? {
                vault.record_diagnostic(
                    ".notes-app/predicates.json",
                    DiagnosticKind::InvalidInferenceRule,
                    format!(
                        "The declared rules would infer more than {} edges, so none were stored.",
                        super::inferred::MAX_INFERRED_ROWS
                    ),
                );
            }
        }
        refresh_link_diagnostics(&tx, vault)?;
        refresh_shape_condition_diagnostics(&tx, vault, &schemas)?;
        tx.execute("INSERT INTO metadata_state(key,value) VALUES('schema_hash',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[schemas.content_hash])?;
        tx.execute("INSERT INTO metadata_state(key,value) VALUES('predicate_hash',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[predicates.content_hash])?;
        tx.execute("INSERT INTO metadata_state(key,value) VALUES('inference_hash',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[inference.content_hash])?;
        tx.execute("INSERT INTO metadata_state(key,value) VALUES('app_property_hash',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[app_property_hash])?;
        tx.execute("INSERT INTO metadata_state(key,value) VALUES('identity_hash',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[identity_hash])?;
        tx.execute("INSERT INTO metadata_state(key,value) VALUES('task_status_hash',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[task_statuses.content_hash()])?;
        Ok(PendingSync {
            tx,
            report,
            started,
            _sync_lock: sync_lock,
            catalog,
            unbound_identities,
            vanished_notes: vanished,
            seen_notes,
        })
    }
}

impl PendingSync<'_> {
    /// Makes the new index visible to readers.
    pub fn commit(self) -> Result<SyncReport> {
        let PendingSync {
            tx,
            report,
            started,
            _sync_lock,
            catalog,
            unbound_identities,
            vanished_notes,
            seen_notes,
        } = self;
        if let Some(catalog) = catalog {
            catalog.unbind_identities(&unbound_identities)?;
            catalog.release_note_paths(&vanished_notes)?;
            catalog.record_revisions(&seen_notes, Made::Observed)?;
        }
        tx.commit()?;
        let mut report = report;
        report.ms = started.elapsed().as_secs_f64() * 1000.0;
        Ok(report)
    }
}

/// The note's blocks as the index holds them, if any of them had a stored ID.
fn indexed_blocks(
    tx: &Transaction<'_>,
    file_id: &str,
) -> Result<Option<(Vec<crate::matching::Piece>, Vec<Before>)>> {
    let mut stmt = tx.prepare_cached(
        "SELECT block_id, match_own, authored_anchor, match_span, identity_key
         FROM blocks WHERE file_id=?1 ORDER BY ordinal",
    )?;
    let mut rows = stmt.query([file_id])?;
    let (mut pieces, mut before) = (Vec::new(), Vec::new());
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        pieces.push(crate::matching::Piece {
            own: row.get(1)?,
            anchor: row.get(2)?,
            span: row.get::<_, i64>(3)? as usize,
        });
        let key: Option<String> = row.get(4)?;
        before.push(
            key.filter(|_| {
                !id.starts_with(crate::catalog::PROVISIONAL_PREFIX) && !id.starts_with("legacy:")
            })
            .and_then(|key| serde_json::from_str(&key).ok())
            .map(|fingerprint| (id, fingerprint)),
        );
    }
    Ok(before
        .iter()
        .any(Option::is_some)
        .then_some((pieces, before)))
}

/// The old fingerprints under the path the note has now.
fn at_path(before: &[Before], fingerprints: &[crate::catalog::BlockFingerprint]) -> Vec<Before> {
    let mut before = before.to_vec();
    if let Some(now) = fingerprints.first() {
        for (_, was) in before.iter_mut().flatten() {
            was.path.clone_from(&now.path);
        }
    }
    before
}

/// Removes a note's row, its search text and, by cascade, everything scoped to it.
fn delete_note_row(tx: &Transaction<'_>, file_id: &str) -> rusqlite::Result<()> {
    let fts_rowid: i64 = tx.query_row(
        "SELECT fts_rowid FROM files WHERE file_id=?1",
        [file_id],
        |row| row.get(0),
    )?;
    tx.execute("DELETE FROM note_fts WHERE rowid=?1", [fts_rowid])?;
    tx.execute("DELETE FROM files WHERE file_id=?1", [file_id])?;
    Ok(())
}

/// The reader threads' results, in chunk order. A thread that panicked returns nothing, and
/// the shorter list would put later results on earlier notes, so the pass fails instead.
fn join_readers<T>(
    root: &std::path::Path,
    handles: Vec<std::thread::ScopedJoinHandle<'_, Vec<T>>>,
) -> Result<Vec<T>> {
    let mut read = Vec::new();
    for handle in handles {
        read.extend(handle.join().map_err(|_| crate::Error::Io {
            path: root.to_path_buf(),
            source: std::io::Error::other("an indexing thread failed"),
        })?);
    }
    Ok(read)
}

#[cfg(test)]
mod reader_tests {
    #[test]
    fn a_reader_thread_that_panics_fails_the_pass() {
        std::thread::scope(|s| {
            let handles = vec![
                s.spawn(|| vec![1]),
                s.spawn(|| panic!("reader failed")),
                s.spawn(|| vec![3]),
            ];
            assert!(super::join_readers(std::path::Path::new("vault"), handles).is_err());
        });
    }
}
