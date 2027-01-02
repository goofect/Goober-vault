//! IndexReader: block referrers, typed queries and saved views.

use super::*;

impl<C> IndexReader<C>
where
    C: Deref<Target = Connection>,
{
    /// Returns indexed notes with links to an authored block anchor. The rows carry the
    /// indexed file revision so callers can reject a watcher/index lag before writing.
    pub(crate) fn block_referrers(
        &self,
        vault: &Vault,
        source_note: &str,
        anchor: &str,
    ) -> Result<Vec<IndexedBlockReferrer>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT f.path, f.size, f.modified, f.content_hash, l.target_raw, l.kind
             FROM links l JOIN files f ON f.file_id = l.source_file_id
             WHERE l.target_raw LIKE ?1 COLLATE NOCASE OR instr(l.target_raw, '%') > 0",
        )?;
        // Authored anchors are restricted to ASCII letters, digits, and hyphens, so they
        // need no LIKE escaping. Include percent-encoded targets too: link_name decodes
        // Markdown URLs before the exact parser-aware check below.
        let pattern = format!("%#^{anchor}%");
        let rows = stmt.query_map([pattern], |row| {
            let kind = match row.get::<_, String>(5)?.as_str() {
                "embed" => LinkKind::Embed,
                "markdown" => LinkKind::Markdown,
                _ => LinkKind::Wikilink,
            };
            Ok((
                row.get::<_, String>(0)?,
                Revision {
                    size: row.get::<_, i64>(1)? as u64,
                    mtime_ms: row.get::<_, Option<i64>>(2)?.map(|value| value as u64),
                    hash: row.get(3)?,
                },
                row.get::<_, String>(4)?,
                kind,
            ))
        })?;
        let mut referrers = std::collections::BTreeMap::new();
        for row in rows {
            let (note, revision, target, kind) = row?;
            if link_targets_block_anchor(vault, &note, &target, kind, source_note, anchor) {
                referrers.entry(note).or_insert(revision);
            }
        }
        Ok(referrers
            .into_iter()
            .map(|(note, revision)| IndexedBlockReferrer { note, revision })
            .collect())
    }

    /// The content hash the index holds for a note, or `None` when it is not indexed.
    pub(crate) fn indexed_hash(&self, path: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT content_hash FROM files WHERE path=?1",
                [path],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Returns the predicates for unresolved source edges covering a source byte offset.
    pub(crate) fn unresolved_relation_predicates_at(
        &self,
        path: &str,
        byte_offset: u32,
    ) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT DISTINCT predicate FROM relation_edge_facets
             WHERE source_path=?1 AND target_path IS NULL
               AND byte_start <= ?2 AND byte_end > ?2
             ORDER BY predicate",
        )?;
        Ok(statement
            .query_map((path, byte_offset), |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The IDs of the schemas a note matches, in matching order (D10).
    pub fn note_schema_ids(&self, path: &str) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT m.schema_id FROM schema_matches m JOIN files f ON f.file_id=m.file_id
             WHERE f.path=?1 ORDER BY m.ordinal",
        )?;
        let ids = statement
            .query_map([path], |record| record.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(ids)
    }

    /// How many indexed notes each schema describes.
    pub(crate) fn schema_usage(&self) -> Result<std::collections::HashMap<String, u32>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT schema_id, COUNT(DISTINCT file_id) FROM schema_matches GROUP BY schema_id",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many indexed notes one `match` entry of a schema takes. `property` is the property it
    /// reads, if it reads one: a note without it cannot match.
    pub fn notes_matching(&self, selector: &Value, property: Option<&str>) -> Result<u32> {
        let mut statement = self.conn.prepare_cached(
            "SELECT file_id,path FROM files WHERE ?1 IS NULL OR file_id IN
               (SELECT file_id FROM properties WHERE scope_id=file_id AND key=?1 COLLATE NOCASE)",
        )?;
        let mut rows = statement.query([property])?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            let (file_id, path) = (row.get::<_, String>(0)?, row.get::<_, String>(1)?);
            let properties = match property {
                Some(_) => self.note_metadata(&file_id)?.properties,
                None => Vec::new(),
            };
            count += u32::from(crate::metadata::note_matches(selector, &path, &properties));
        }
        Ok(count)
    }

    /// Lists every indexed block in source order with the revision the IDs and locations
    /// belong to. Internal IDs are exposed as opaque strings; byte ranges are not.
    pub fn blocks(&self, path: &str) -> Result<NoteBlocks> {
        let revision = self
            .conn
            .query_row(
                "SELECT size,modified,content_hash FROM files WHERE path=?1",
                [path],
                |row| {
                    Ok(Revision {
                        size: row.get::<_, i64>(0)? as u64,
                        mtime_ms: row.get::<_, Option<i64>>(1)?.map(|value| value as u64),
                        hash: row.get(2)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| Error::NotANote(path.to_string()))?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT b.block_id,b.kind,b.line_start,b.authored_anchor,b.heading_path,b.anchor_status
             FROM blocks b JOIN files f ON f.file_id=b.file_id
             WHERE f.path=?1 ORDER BY b.ordinal",
        )?;
        let rows = stmt.query_map([path], |row| {
            let kind = row.get::<_, String>(1)?;
            let authored_anchor = row.get::<_, Option<String>>(3)?;
            let anchor_status = row.get::<_, Option<String>>(5)?;
            let can_make_portable = matches!(
                kind.as_str(),
                "paragraph" | "list_item" | "task" | "quote" | "callout" | "table" | "code"
            ) && anchor_status.as_deref() != Some("duplicate");
            Ok(IndexedBlock {
                block: BlockRef {
                    note: path.to_string(),
                    block_id: row.get(0)?,
                },
                kind,
                line: row.get(2)?,
                authored_anchor,
                heading_path: row.get(4)?,
                can_make_portable,
                can_move: can_make_portable,
            })
        })?;
        Ok(NoteBlocks {
            revision,
            blocks: rows.collect::<rusqlite::Result<_>>()?,
        })
    }

    /// Runs a typed, paged query over the published index. The caller supplies property
    /// filters and formula IDs only; formulas are loaded from the matched schema rows.
    pub fn query(&self, vault: &Vault, request: &QueryRequest) -> Result<QueryPage> {
        validate_query_request(request)?;
        let backlinks = self.backlink_metrics(vault)?;
        let metrics = QueryMetrics {
            backlinks,
            relations: self.relation_metrics(vault)?,
        };
        let derivations = crate::derivations::DerivationRegistry::load(vault.root());
        let known_properties = self.known_rule_properties(vault, &derivations)?;
        self.query_with_context(
            vault,
            request,
            &metrics,
            &derivations,
            known_properties.as_ref(),
        )
    }

    pub(crate) fn context_reachable(
        &self,
        vault: &Vault,
        predicate: &str,
        starts: &[String],
        direction: &str,
        depth: u8,
        lens: Option<&crate::views::ViewLens>,
    ) -> Result<Vec<(u8, String)>> {
        if !matches!(direction, "incoming" | "outgoing") {
            return Err(Error::InvalidQuery("invalid context direction".into()));
        }
        // A context packet keeps stored edges only unless its lens asks for inferred ones, so
        // a context written before lenses existed compiles byte for byte as it did.
        let qualifier_filters = lens
            .and_then(|lens| lens.qualifier_filter.as_deref())
            .unwrap_or_default();
        let qualified = if qualifier_filters.is_empty() {
            None
        } else {
            Some(self.stored_edges_with_qualifiers(qualifier_filters)?)
        };
        let inferred = if lens.and_then(|lens| lens.include_inferred) == Some(true) {
            self.inferred_view_edges(lens)?
        } else {
            Vec::new()
        };
        let edges = self
            .relation_metrics(vault)?
            .edges
            .into_iter()
            .filter(|edge| {
                qualified.as_ref().is_none_or(|allowed| {
                    allowed.contains(&(
                        edge.predicate.clone(),
                        edge.source.clone(),
                        edge.target.clone(),
                    ))
                })
            })
            .chain(inferred)
            .filter(|edge| edge.predicate == predicate);
        let mut adjacency = HashMap::<String, Vec<String>>::new();
        for edge in edges {
            let (from, to) = match direction {
                "outgoing" => (edge.source, edge.target),
                "incoming" => (edge.target, edge.source),
                _ => return Err(Error::InvalidQuery("invalid context direction".into())),
            };
            adjacency.entry(from).or_default().push(to);
        }
        for neighbors in adjacency.values_mut() {
            neighbors.sort();
            neighbors.dedup();
        }

        let mut distances = HashMap::<String, u8>::new();
        let mut pending = std::collections::VecDeque::new();
        let mut roots = starts.to_vec();
        roots.sort();
        roots.dedup();
        for root in roots {
            distances.insert(root.clone(), 0);
            pending.push_back(root);
        }
        while let Some(current) = pending.pop_front() {
            let current_depth = distances[&current];
            if current_depth >= depth {
                continue;
            }
            for neighbor in adjacency.get(&current).into_iter().flatten() {
                if !distances.contains_key(neighbor) {
                    let next_depth = current_depth + 1;
                    distances.insert(neighbor.clone(), next_depth);
                    pending.push_back(neighbor.clone());
                }
            }
        }
        let mut reached = distances
            .into_iter()
            .filter(|(_, distance)| *distance > 0)
            .map(|(path, distance)| (distance, path))
            .collect::<Vec<_>>();
        reached.sort();
        Ok(reached)
    }

    pub(crate) fn visit_context_rows(
        &self,
        vault: &Vault,
        paths: &[String],
        formula_ids: &[String],
        today: &str,
        mut visit: impl FnMut(usize, QueryRow) -> Result<bool>,
    ) -> Result<()> {
        let metrics = QueryMetrics {
            backlinks: self.backlink_metrics(vault)?,
            relations: self.relation_metrics(vault)?,
        };
        let derivations = crate::derivations::DerivationRegistry::load(vault.root());
        let known_properties = self.known_rule_properties(vault, &derivations)?;
        for (position, path) in paths.iter().enumerate() {
            let request = QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: formula_ids.to_vec(),
                cursor: None,
                page_size: 1,
                today: today.to_string(),
                note: Some(path.clone()),
            };
            validate_query_request(&request)?;
            let page = self.query_with_context(
                vault,
                &request,
                &metrics,
                &derivations,
                known_properties.as_ref(),
            )?;
            let mut row = page.rows.into_iter().next().ok_or_else(|| {
                Error::InvalidQuery(format!("context note '{path}' is not indexed"))
            })?;
            row.formulas.retain(|key, result| {
                !result
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "unknown_formula")
                    || !row
                        .properties
                        .iter()
                        .any(|property| property.key.eq_ignore_ascii_case(key))
            });
            if !visit(position, row)? {
                break;
            }
        }
        Ok(())
    }

    /// Reads all pages for a note-scoped block subscription. Ordinary queries remain
    /// capped at 1,000 rows per page; W3 note styling needs every block in its note.
    pub(crate) fn query_all_pages(
        &self,
        vault: &Vault,
        request: &QueryRequest,
    ) -> Result<QueryPage> {
        if request.scope != QueryScope::Blocks || request.note.is_none() {
            return Err(Error::InvalidQuery(
                "all-page queries require one note's blocks".into(),
            ));
        }
        validate_query_request(request)?;
        let metrics = QueryMetrics {
            backlinks: self.backlink_metrics(vault)?,
            relations: self.relation_metrics(vault)?,
        };
        let derivations = crate::derivations::DerivationRegistry::load(vault.root());
        let known_properties = self.known_rule_properties(vault, &derivations)?;
        let mut page_request = request.clone();
        let mut cursor = request.cursor.clone();
        let mut rows = Vec::new();
        loop {
            page_request.cursor = cursor.clone();
            let page = self.query_with_context(
                vault,
                &page_request,
                &metrics,
                &derivations,
                known_properties.as_ref(),
            )?;
            let Some(next) = page.next_cursor else {
                rows.extend(page.rows);
                break;
            };
            if cursor.as_deref() == Some(next.as_str()) {
                return Err(Error::InvalidQuery(
                    "query cursor did not advance while reading all pages".into(),
                ));
            }
            rows.extend(page.rows);
            cursor = Some(next);
        }
        Ok(QueryPage {
            rows,
            next_cursor: None,
        })
    }

    pub(crate) fn known_rule_properties(
        &self,
        vault: &Vault,
        derivations: &crate::derivations::DerivationRegistry,
    ) -> Result<Option<BTreeSet<String>>> {
        // If the schema directory cannot be read, do not guess that a property is
        // unknown. Query results remain available without a misleading warning.
        let Ok(schemas) = SchemaRegistry::load(vault.root()) else {
            return Ok(None);
        };
        let mut known = schemas.declared_property_names();
        known.extend(["tags", "aliases"].into_iter().map(str::to_string));
        known.extend(
            crate::predicates::PredicateRegistry::load(vault.root())
                .unwrap_or_default()
                .definitions
                .into_values()
                .filter_map(|definition| definition.inverse),
        );
        known.extend(
            derivations
                .rules
                .iter()
                .flat_map(|rule| rule.set.keys().cloned()),
        );
        let mut statement = self.conn.prepare_cached(
            "SELECT key FROM properties
                 GROUP BY key
                 HAVING SUM(CASE WHEN (origin<>'catalog' AND value_text='!unset')
                                      OR (origin='catalog' AND value_json='{\"unset\":true}')
                                 THEN 0 ELSE 1 END) > 0
                 UNION SELECT key FROM field_rules",
        )?;
        let indexed = statement.query_map([], |row| row.get::<_, String>(0))?;
        for key in indexed {
            known.insert(key?);
        }
        Ok(Some(known))
    }

    pub(crate) fn interrupt_handle(&self) -> rusqlite::InterruptHandle {
        self.conn.get_interrupt_handle()
    }

    #[cfg(test)]
    pub(crate) fn install_test_progress_handler(
        &self,
        started: std::sync::mpsc::SyncSender<()>,
    ) -> TestQueryProgressHook {
        let mut state = Box::new(TestQueryProgressState { started, calls: 0 });
        let database = unsafe { self.conn.handle() };
        unsafe {
            rusqlite::ffi::sqlite3_progress_handler(
                database,
                1,
                Some(test_query_progress),
                (&mut *state as *mut TestQueryProgressState).cast(),
            );
        }
        TestQueryProgressHook {
            database,
            _state: state,
        }
    }

    #[cfg(test)]
    pub(crate) fn run_long_recursive_query_for_test(&self) -> Result<i64> {
        self.conn
            .query_row(
                "WITH RECURSIVE sequence(value) AS (
                    VALUES(0)
                    UNION ALL
                    SELECT value + 1 FROM sequence WHERE value < 1000000000000
                )
                SELECT max(value) FROM sequence",
                [],
                |row| row.get(0),
            )
            .map_err(Error::from)
    }

    /// Loads and runs a saved view using typed query inputs. View expressions are compiled
    /// by the core; the caller supplies only a saved view ID and paging context.
    pub fn run_saved_view(
        &self,
        vault: &Vault,
        request: &crate::views::SavedViewRequest,
    ) -> Result<crate::views::SavedViewResult> {
        self.run_saved_view_cancellable(vault, request, &|| false)
    }

    /// The choices a schema declares for `key`, in their declared order. A failed read only
    /// leaves the columns in value order.
    fn declared_choices(&self, key: &str) -> Vec<Value> {
        self.conn
            .prepare_cached(
                "SELECT enum_json FROM field_rules WHERE key=?1 AND enum_json<>'[]' ORDER BY enum_json LIMIT 1",
            )
            .and_then(|mut statement| statement.query_row([key], |row| row.get::<_, String>(0)))
            .ok()
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }

    pub(crate) fn run_saved_view_cancellable(
        &self,
        vault: &Vault,
        request: &crate::views::SavedViewRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<crate::views::SavedViewResult> {
        self.run_saved_view_filtered(vault, request, None, cancelled)
    }

    /// As `run_saved_view`, keeping only the rows of a list or table that hold `filter`.
    pub(crate) fn run_saved_view_filtered(
        &self,
        vault: &Vault,
        request: &crate::views::SavedViewRequest,
        filter: Option<&str>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<crate::views::SavedViewResult> {
        check_saved_view_cancelled(cancelled)?;
        if request.page_size == 0 || request.page_size > 1000 {
            return Err(Error::InvalidQuery(
                "saved view page size must be between 1 and 1,000".into(),
            ));
        }
        if filter.is_some_and(|text| text.chars().count() > MAX_VIEW_FILTER_CHARS) {
            return Err(Error::InvalidQuery(format!(
                "a view filter holds at most {MAX_VIEW_FILTER_CHARS} characters"
            )));
        }
        let registry = crate::views::SavedViewRegistry::load(vault.root());
        let mut view = match &request.view {
            Some(view) if view.id == request.id => view.clone(),
            Some(_) => {
                return Err(Error::InvalidQuery(
                    "in-memory view ID does not match the request".into(),
                ));
            }
            None => registry.get(&request.id).cloned().ok_or_else(|| {
                Error::InvalidQuery(format!("saved view '{}' is missing or invalid", request.id))
            })?,
        };
        view.resolve_tree_defaults(
            &crate::predicates::PredicateRegistry::load(vault.root()).unwrap_or_default(),
        );
        if view.tree.is_none()
            && matches!(&view.source, crate::views::SavedViewSource::Name(name) if name == "focus")
            && request.focused_note.is_none()
        {
            return Err(Error::InvalidQuery("this view needs a focused note".into()));
        }

        // "Reset columns" returns to the view's own fields, not to the override.
        let declared_fields = view.fields.clone();
        if let Some(overrides) = &request.overrides {
            view.fields.clone_from(&overrides.fields);
            view.sort.clone_from(&overrides.sort);
        }

        check_saved_view_cancelled(cancelled)?;
        let backlinks = self.backlink_metrics(vault)?;
        check_saved_view_cancelled(cancelled)?;
        let metrics = QueryMetrics {
            backlinks,
            relations: self.relation_metrics(vault)?,
        };
        check_saved_view_cancelled(cancelled)?;
        let derivations = crate::derivations::DerivationRegistry::load(vault.root());
        let known_properties = self.known_rule_properties(vault, &derivations)?;
        check_saved_view_cancelled(cancelled)?;
        view.validate().map_err(Error::InvalidQuery)?;
        let mut formula_ids = view
            .fields
            .iter()
            .filter_map(|field| match field {
                crate::views::SavedViewField::Property(key) => Some(key.clone()),
                crate::views::SavedViewField::File { .. } => None,
            })
            .collect::<Vec<_>>();
        formula_ids.extend(view.sort.iter().filter_map(|sort| match &sort.field {
            crate::views::SavedViewField::Property(field) => Some(field.clone()),
            crate::views::SavedViewField::File { .. } => None,
        }));
        if let Some(group) = view.group_by.as_ref().or(view.column_field.as_ref()) {
            formula_ids.push(group.clone());
        }
        formula_ids.sort();
        formula_ids.dedup();

        let source_expression = match &view.source {
            crate::views::SavedViewSource::Selector(selector) => selector
                .expression
                .as_deref()
                .map(crate::formula::FormulaProgram::compile)
                .transpose()
                .map_err(|error| Error::InvalidQuery(error.to_string()))?,
            _ => None,
        };
        let tag_paths = match &view.source {
            crate::views::SavedViewSource::Selector(selector) => {
                selector.tag.as_deref().map(|tag| {
                    self.notes_with_tag(tag)
                        .map(|paths| paths.into_iter().collect::<HashSet<_>>())
                })
            }
            _ => None,
        }
        .transpose()?;
        let link_paths = match &view.source {
            crate::views::SavedViewSource::Selector(selector) if selector.links_to.is_some() => {
                let focus = request.focused_note.as_deref().ok_or_else(|| {
                    Error::InvalidQuery("this link source needs a reference note".into())
                })?;
                Some(
                    self.backlinks(vault, focus)?
                        .into_iter()
                        .map(|backlink| backlink.source_path)
                        .collect::<HashSet<_>>(),
                )
            }
            crate::views::SavedViewSource::Selector(selector) if selector.links_from.is_some() => {
                let focus = request.focused_note.as_deref().ok_or_else(|| {
                    Error::InvalidQuery("this link source needs a reference note".into())
                })?;
                Some(
                    self.links()?
                        .into_iter()
                        .filter(|(source, _, _, _)| source == focus)
                        .filter_map(|(_, target, kind, _)| {
                            vault
                                .resolve_link(&link_name(&target, kind))
                                .filter(|entry| entry.kind == EntryKind::Note)
                                .map(|entry| entry.path.clone())
                        })
                        .collect::<HashSet<_>>(),
                )
            }
            _ => None,
        };
        check_saved_view_cancelled(cancelled)?;
        let schema_id = match &view.source {
            crate::views::SavedViewSource::Selector(selector) => selector.schema.as_deref(),
            _ => None,
        };
        let folder_glob = match &view.source {
            crate::views::SavedViewSource::Selector(selector) => selector.folder.as_deref(),
            _ => None,
        };
        let mut cursor = None;
        let mut matches = Vec::<QueryRow>::new();
        let mut unchecked = std::collections::BTreeSet::new();
        loop {
            check_saved_view_cancelled(cancelled)?;
            let page_request = QueryRequest {
                scope: view.source_scope(),
                filters: Vec::new(),
                formula_ids: formula_ids.clone(),
                cursor: cursor.clone(),
                page_size: 1000,
                today: request.today.clone(),
                note: None,
            };
            let page = self.query_with_context(
                vault,
                &page_request,
                &metrics,
                &derivations,
                known_properties.as_ref(),
            )?;
            let next = page.next_cursor.clone();
            for mut row in page.rows {
                check_saved_view_cancelled(cancelled)?;
                if !self.saved_view_source_matches(
                    vault,
                    &view,
                    request,
                    &row,
                    &metrics,
                    &derivations,
                    &page_request,
                    source_expression.as_ref(),
                    tag_paths.as_ref(),
                    link_paths.as_ref(),
                    schema_id,
                    folder_glob,
                    &mut unchecked,
                )? {
                    continue;
                }
                row.formulas.retain(|key, result| {
                    !result
                        .diagnostics
                        .iter()
                        .any(|diagnostic| diagnostic.code == "unknown_formula")
                        || !row
                            .properties
                            .iter()
                            .any(|property| property.key.eq_ignore_ascii_case(key))
                });
                matches.push(row);
            }
            let Some(next) = next else { break };
            if next.is_empty() || cursor.as_deref() == Some(next.as_str()) {
                return Err(Error::InvalidQuery(
                    "saved view query did not advance its cursor".into(),
                ));
            }
            cursor = Some(next);
        }

        check_saved_view_cancelled(cancelled)?;
        if let Some(tree) = &view.tree {
            let focus = request
                .focused_note
                .as_deref()
                .ok_or_else(|| Error::InvalidQuery("tree views need a focused note".into()))?;
            // A note outside the relation or the view's source roots no tree. Every row is
            // kept then, so that a view block can show each branch.
            let takes_part = metrics.relations.edges.iter().any(|edge| {
                edge.predicate == tree.predicate && (edge.source == focus || edge.target == focus)
            });
            if takes_part && matches.iter().any(|row| row.note == focus) {
                let reachable = relation_tree_reachable(
                    &metrics.relations.edges,
                    &tree.predicate,
                    focus,
                    tree.dir.as_deref().unwrap_or("incoming"),
                    tree.depth.unwrap_or(12),
                );
                matches.retain(|row| reachable.contains(&row.note));
            }
        }

        check_saved_view_cancelled(cancelled)?;
        let inline_view = request.view.is_some();
        let default_fields = if inline_view
            && matches!(
                view.kind,
                crate::views::SavedViewKind::List | crate::views::SavedViewKind::Table
            ) {
            self.default_panel_fields(&matches, view.kind)?
        } else {
            declared_fields
        };
        let fields = if inline_view && view.fields.is_empty() {
            default_fields.clone()
        } else {
            view.fields.clone()
        };
        let available_fields = self.declared_fields_for_rows(&matches)?;
        // After the columns are chosen, so typing does not change which ones are offered.
        if let Some(text) = filter.filter(|text| !text.is_empty())
            && matches!(
                view.kind,
                crate::views::SavedViewKind::List | crate::views::SavedViewKind::Table
            )
        {
            let text = text.to_lowercase();
            matches.retain(|row| saved_view_row_holds(row, &fields, &text));
        }
        let default_sort = [
            crate::views::SavedViewSort {
                field: crate::views::SavedViewField::File {
                    file: crate::views::IntrinsicFileField::Name,
                },
                dir: crate::views::SavedViewSortDirection::Asc,
            },
            crate::views::SavedViewSort {
                field: crate::views::SavedViewField::File {
                    file: crate::views::IntrinsicFileField::Path,
                },
                dir: crate::views::SavedViewSortDirection::Asc,
            },
        ];
        let sort = if inline_view
            && view.sort.is_empty()
            && matches!(
                view.kind,
                crate::views::SavedViewKind::List | crate::views::SavedViewKind::Table
            ) {
            &default_sort[..]
        } else {
            &view.sort
        };
        check_saved_view_cancelled(cancelled)?;
        let tree_root = request
            .focused_note
            .as_deref()
            .filter(|_| view.tree.is_some());
        matches.sort_by(|left, right| {
            if let Some(root) = tree_root {
                let left_is_root = left.note == root;
                let right_is_root = right.note == root;
                if left_is_root != right_is_root {
                    return right_is_root.cmp(&left_is_root);
                }
            }
            compare_saved_view_rows(left, right, sort)
        });
        check_saved_view_cancelled(cancelled)?;
        let matching_ids = matches
            .iter()
            .map(|row| row.note.as_str())
            .collect::<HashSet<_>>();
        let total = u32::try_from(matches.len()).unwrap_or(u32::MAX);
        let start = match request.cursor.as_deref() {
            None => 0,
            Some(cursor) => matches
                .iter()
                .position(|row| row.entity_id == cursor)
                .map(|position| position + 1)
                .ok_or_else(|| Error::InvalidQuery("saved view cursor is stale".into()))?,
        };
        let end = start
            .saturating_add(request.page_size as usize)
            .min(matches.len());
        let has_more = end < matches.len();
        let page_rows = matches[start..end].to_vec();
        let next_cursor = has_more
            .then(|| page_rows.last().map(|row| row.entity_id.clone()))
            .flatten();

        let grouping = view.group_by.as_ref().or(view.column_field.as_ref());
        let groups = grouping.map_or_else(Vec::new, |field| {
            let mut groups = Vec::<crate::views::SavedViewGroup>::new();
            for row in &page_rows {
                if cancelled() {
                    break;
                }
                let value = saved_view_field_value(row, field);
                if let Some(group) = groups
                    .iter_mut()
                    .find(|group| match (&group.value, &value) {
                        (Some(group), Some(value)) => json_values_equal(group, value),
                        (group, value) => group == value,
                    })
                {
                    group.entity_ids.push(row.entity_id.clone());
                } else {
                    groups.push(crate::views::SavedViewGroup {
                        value,
                        entity_ids: vec![row.entity_id.clone()],
                    });
                }
            }
            // Columns keep their places when a card moves: the declared choices in their
            // order, then other values in order, then the notes without one.
            let declared = self.declared_choices(field);
            let rank = |value: &Option<Value>| match value {
                Some(value) => declared
                    .iter()
                    .position(|choice| choice == value)
                    .map_or((1, 0), |at| (0, at)),
                None => (2, 0),
            };
            groups.sort_by(|a, b| {
                rank(&a.value)
                    .cmp(&rank(&b.value))
                    .then_with(|| match (&a.value, &b.value) {
                        (Some(Value::Number(a)), Some(Value::Number(b))) => a
                            .as_f64()
                            .unwrap_or_default()
                            .total_cmp(&b.as_f64().unwrap_or_default()),
                        (Some(a), Some(b)) => a
                            .to_string()
                            .to_lowercase()
                            .cmp(&b.to_string().to_lowercase()),
                        _ => std::cmp::Ordering::Equal,
                    })
            });
            groups
        });
        let visible_ids = page_rows
            .iter()
            .map(|row| row.note.as_str())
            .collect::<HashSet<_>>();
        let requested_predicates = if let Some(tree) = &view.tree {
            vec![tree.predicate.as_str()]
        } else if view.kind == crate::views::SavedViewKind::Graph {
            view.edge_predicates.iter().map(String::as_str).collect()
        } else {
            Vec::new()
        };
        let include_inferred = view
            .lens
            .as_ref()
            .and_then(|lens| lens.include_inferred)
            .unwrap_or(true);
        let inferred = if include_inferred
            && view.kind == crate::views::SavedViewKind::Graph
            && view.tree.is_none()
        {
            self.inferred_view_edges(view.lens.as_ref())?
        } else {
            Vec::new()
        };
        let qualifier_filters = view
            .lens
            .as_ref()
            .and_then(|lens| lens.qualifier_filter.as_deref())
            .unwrap_or_default();
        let qualified = if qualifier_filters.is_empty() {
            None
        } else {
            Some(self.stored_edges_with_qualifiers(qualifier_filters)?)
        };
        let edges = if view.tree.is_some() || view.kind == crate::views::SavedViewKind::Graph {
            metrics
                .relations
                .edges
                .into_iter()
                .filter(|edge| {
                    qualified.as_ref().is_none_or(|allowed| {
                        allowed.contains(&(
                            edge.predicate.clone(),
                            edge.source.clone(),
                            edge.target.clone(),
                        ))
                    })
                })
                .chain(inferred)
                .filter(|edge| {
                    !cancelled()
                        && (requested_predicates.is_empty()
                            || requested_predicates.contains(&edge.predicate.as_str()))
                })
                .filter(|edge| {
                    if view.tree.is_some() {
                        matching_ids.contains(edge.source.as_str())
                            && matching_ids.contains(edge.target.as_str())
                            && (visible_ids.contains(edge.source.as_str())
                                || visible_ids.contains(edge.target.as_str()))
                    } else {
                        matching_ids.contains(edge.source.as_str())
                            && matching_ids.contains(edge.target.as_str())
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        check_saved_view_cancelled(cancelled)?;

        Ok(crate::views::SavedViewResult {
            view_id: view.id.clone(),
            fields,
            default_fields,
            available_fields,
            total: Some(total),
            page: QueryPage {
                rows: page_rows,
                next_cursor,
            },
            groups,
            edges,
            unchecked: unchecked.into_iter().collect(),
        })
    }

    pub(super) fn default_panel_fields(
        &self,
        rows: &[QueryRow],
        kind: crate::views::SavedViewKind,
    ) -> Result<Vec<crate::views::SavedViewField>> {
        use crate::views::{IntrinsicFileField as File, SavedViewField as Field};

        let mut fields = vec![Field::File { file: File::Name }];
        if kind == crate::views::SavedViewKind::List {
            return Ok(fields);
        }
        fields.push(Field::File { file: File::Path });
        fields.push(Field::File {
            file: File::Modified,
        });
        if rows.is_empty() {
            return Ok(fields);
        }

        let mut common = None::<HashSet<String>>;
        for row in rows {
            let note_schemas: HashSet<String> =
                self.note_schema_ids(&row.note)?.into_iter().collect();
            common = Some(match common {
                None => note_schemas,
                Some(previous) => previous.intersection(&note_schemas).cloned().collect(),
            });
            if common.as_ref().is_some_and(HashSet::is_empty) {
                return Ok(fields);
            }
        }
        let Some(common) = common else {
            return Ok(fields);
        };
        if common.len() != 1 {
            return Ok(fields);
        }
        let representative = &rows[0].note;
        let mut statement = self.conn.prepare_cached(
            "SELECT r.key,r.value_type,r.items_json,r.object_value FROM field_rules r
             JOIN files f ON f.file_id=r.file_id
             WHERE f.path=?1
             ORDER BY r.required DESC,r.display_order,r.key COLLATE NOCASE",
        )?;
        let properties = statement
            .query_map([representative], |record| {
                Ok((
                    record.get::<_, String>(0)?,
                    record.get::<_, String>(1)?,
                    record.get::<_, Option<String>>(2)?,
                    record.get::<_, bool>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (key, value_type, items_json, object_value) in properties {
            if object_value {
                continue;
            }
            if value_type == "list"
                && items_json
                    .as_deref()
                    .and_then(|json| serde_json::from_str::<Value>(json).ok())
                    .and_then(|items| items.get("type").and_then(Value::as_str).map(str::to_owned))
                    .is_some_and(|kind| kind == "object")
            {
                continue;
            }
            fields.push(Field::Property(key));
            if fields.len() == 7 {
                break;
            }
        }
        Ok(fields)
    }

    pub(super) fn declared_fields_for_rows(&self, rows: &[QueryRow]) -> Result<Vec<String>> {
        let mut fields = Vec::new();
        let mut seen = HashSet::new();
        let mut statement = self.conn.prepare_cached(
            "SELECT r.key FROM field_rules r JOIN files f ON f.file_id=r.file_id
             WHERE f.path=?1
             ORDER BY r.required DESC,r.display_order,r.key COLLATE NOCASE",
        )?;
        for row in rows {
            let row_fields = statement
                .query_map([&row.note], |record| record.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for field in row_fields {
                if seen.insert(field.clone()) {
                    fields.push(field);
                }
            }
        }
        Ok(fields)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn saved_view_source_matches(
        &self,
        vault: &Vault,
        view: &crate::views::SavedViewSpec,
        request: &crate::views::SavedViewRequest,
        row: &QueryRow,
        metrics: &QueryMetrics,
        derivations: &crate::derivations::DerivationRegistry,
        query_request: &QueryRequest,
        source_expression: Option<&crate::formula::FormulaProgram>,
        tag_paths: Option<&HashSet<String>>,
        link_paths: Option<&HashSet<String>>,
        schema_id: Option<&str>,
        folder_glob: Option<&str>,
        unchecked: &mut std::collections::BTreeSet<String>,
    ) -> Result<bool> {
        match &view.source {
            crate::views::SavedViewSource::Name(name) if name == "focus" => {
                if view.tree.is_none() && request.focused_note.as_deref() != Some(row.note.as_str())
                {
                    return Ok(false);
                }
            }
            crate::views::SavedViewSource::Selector(_) => {
                if let Some(folder) = folder_glob {
                    let folder = folder.trim_matches('/');
                    // A plain folder name selects every note beneath it; a glob is
                    // matched as written.
                    let pattern = if folder.is_empty() {
                        "**".to_string()
                    } else if folder.contains('*') {
                        folder.to_string()
                    } else {
                        format!("{folder}/**")
                    };
                    if !crate::metadata::glob_match(&pattern, &row.note) {
                        return Ok(false);
                    }
                }
                if let Some(tags) = tag_paths
                    && !tags.contains(&row.note)
                {
                    return Ok(false);
                }
                if let Some(paths) = link_paths
                    && !paths.contains(&row.note)
                {
                    return Ok(false);
                }
                if let Some(schema_id) = schema_id {
                    let matched: bool = self.conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM schema_matches m JOIN files f ON f.file_id=m.file_id
                         WHERE f.path=?1 AND m.schema_id=?2)",
                        params![row.note, schema_id],
                        |record| record.get(0),
                    )?;
                    if !matched {
                        return Ok(false);
                    }
                }
            }
            _ => {}
        }
        let Some(source) = source_expression else {
            return Ok(true);
        };
        let file_id: String = self.conn.query_row(
            "SELECT file_id FROM files WHERE path=?1",
            [&row.note],
            |record| record.get(0),
        )?;
        let mut guard = EvalGuard::default();
        let mut context = DerivationContext {
            registry: derivations,
            request: query_request,
            metrics,
            guard: &mut guard,
            exclude_shape_diagnostics: false,
            known_properties: None,
        };
        let data = self.formula_data(
            vault,
            &file_id,
            &row.note,
            row.block_id.as_deref(),
            &row.properties,
            std::slice::from_ref(source),
            &mut context,
        )?;
        // The note's formulas, so `where` reads a formula field the view does not show.
        let mut engine = self.schema_formula_engine(&file_id, row.block_id.as_deref())?;
        engine.insert_program("__view_where", source.clone());
        let result = engine.evaluate("__view_where", &data)?;
        if super::view_rows::view_source_unjudged(&result) {
            unchecked.insert(row.note.clone());
        }
        view_source_verdict(&result, &row.note)
    }
}
