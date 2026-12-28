//! IndexReader: search, backlinks, tags, link suggestions, anchors and property lookups.

use super::*;
use crate::link_source::property_links;

impl<C> IndexReader<C>
where
    C: Deref<Target = Connection>,
{
    /// Every indexed block's note path and content hash.
    pub(crate) fn block_contents(&self) -> Result<Vec<(String, String)>> {
        let mut statement = self.conn.prepare(
            "SELECT f.path, b.identity_key FROM blocks b JOIN files f ON f.file_id=b.file_id
             WHERE b.identity_key IS NOT NULL",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut found = Vec::new();
        for row in rows {
            let (path, key) = row?;
            if let Ok(fingerprint) = serde_json::from_str::<crate::catalog::BlockFingerprint>(&key)
            {
                found.push((path, fingerprint.content_hash));
            }
        }
        Ok(found)
    }

    /// Notes matching every word (as a prefix), best first. Paths only: the caller reads
    /// the files for snippets.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<String>> {
        let Some(q) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare_cached(
            "SELECT f.path FROM note_fts JOIN files f ON f.file_id = note_fts.file_id
             WHERE note_fts MATCH ?1 ORDER BY bm25(note_fts, 0.0, 10.0, 1.0, 1.0) LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![q, limit as i64], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The notes that cite a library work, in path and line order (REQ-LIB-09).
    pub fn citing_notes(&self, work_id: &str) -> Result<Vec<CitingNote>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT f.path, r.article_id, r.line FROM reference_links r
             JOIN files f ON f.file_id = r.source_file_id
             WHERE r.work_id = ?1 ORDER BY f.path, r.line",
        )?;
        let rows = stmt.query_map([work_id], |row| {
            Ok(CitingNote {
                source_path: row.get(0)?,
                article_id: row.get(1)?,
                line: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Finds links whose current vault resolution points at `target_path`. This scans the
    /// indexed link rows, not note bodies, so aliases, fragments, and note-name resolution
    /// follow the same rules as `Vault::resolve_link`.
    pub fn backlinks(&self, vault: &Vault, target_path: &str) -> Result<Vec<Backlink>> {
        let entry = vault.lookup(target_path)?;
        if entry.kind != EntryKind::Note {
            return Err(crate::Error::NotANote(target_path.to_string()));
        }

        let mut backlinks = Vec::new();
        let mut links = self.links()?;
        for (source, yaml) in self.front_matter_with_links()? {
            links.extend(
                property_link_lines(&yaml)
                    .map(|(target, line)| (source.clone(), target, LinkKind::Wikilink, line)),
            );
        }
        links.sort_by(|a, b| (&a.0, a.3).cmp(&(&b.0, b.3)));
        for (source_path, target, kind, line) in links {
            if vault
                .resolve_link(&link_name(&target, kind))
                .is_some_and(|resolved| resolved.path == target_path)
            {
                backlinks.push(Backlink {
                    source_path,
                    target,
                    line,
                });
            }
        }
        Ok(backlinks)
    }

    /// The notes the note at `source_path` links to, in the order written. A link no file
    /// matches is `missing`. Attachments, `ref:` links and links to the note itself are left out.
    pub fn outgoing(&self, vault: &Vault, source_path: &str) -> Result<Vec<OutgoingLink>> {
        let entry = vault.lookup(source_path)?;
        if entry.kind != EntryKind::Note {
            return Err(crate::Error::NotANote(source_path.to_string()));
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT l.target_raw, l.kind, l.line
             FROM links l JOIN files f ON f.file_id = l.source_file_id
             WHERE f.path = ?1 ORDER BY l.line, l.link_id",
        )?;
        let rows = stmt.query_map([source_path], |r| {
            let kind = match r.get::<_, String>(1)?.as_str() {
                "embed" => LinkKind::Embed,
                "markdown" => LinkKind::Markdown,
                _ => LinkKind::Wikilink,
            };
            Ok((r.get::<_, String>(0)?, kind, r.get::<_, u32>(2)?))
        })?;
        let mut written = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let yaml: Option<String> = self.conn.query_row(
            "SELECT frontmatter_raw FROM files WHERE path = ?1",
            [source_path],
            |r| r.get(0),
        )?;
        written.extend(
            property_link_lines(&yaml.unwrap_or_default())
                .map(|(target, line)| (target, LinkKind::Wikilink, line)),
        );
        written.sort_by_key(|(_, _, line)| *line);
        let mut links = Vec::new();
        for (target, kind, line) in written {
            let decoded = link_name(&target, kind);
            let name = decoded.split(['#', '|']).next().unwrap_or("").trim();
            if name.is_empty() || name.to_ascii_lowercase().starts_with("ref:") {
                continue;
            }
            let (path, missing) = match vault.resolve_link(&decoded) {
                Some(found) if found.kind == EntryKind::Note && found.path != source_path => {
                    (found.path.clone(), false)
                }
                Some(_) => continue,
                None if names_a_file(name) => continue,
                None if is_note(Path::new(name)) => (name.to_string(), true),
                None => (format!("{name}.md"), true),
            };
            links.push(OutgoingLink {
                target,
                line,
                path,
                missing,
            });
        }
        Ok(links)
    }

    pub(crate) fn indexed_note_revision(
        &self,
        path: &str,
    ) -> Result<Option<crate::note::Revision>> {
        Ok(self
            .conn
            .query_row(
                "SELECT size, modified, content_hash FROM files WHERE path = ?1",
                [path],
                |row| {
                    Ok(crate::note::Revision {
                        size: row.get::<_, i64>(0)? as u64,
                        mtime_ms: row.get::<_, Option<i64>>(1)?.map(|value| value as u64),
                        hash: row.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    /// The front matter of each note that has `[[` in it: (note, YAML as written).
    pub(crate) fn front_matter_with_links(&self) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT path, frontmatter_raw FROM files
             WHERE instr(frontmatter_raw, '[[') > 0 ORDER BY path",
        )?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every indexed link: (source note, target as written, kind, line), by note and line.
    pub fn links(&self) -> Result<Vec<(String, String, LinkKind, u32)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT f.path, l.target_raw, l.kind, l.line
             FROM links l JOIN files f ON f.file_id = l.source_file_id
             ORDER BY f.path, l.line, l.link_id",
        )?;
        let rows = stmt.query_map([], |r| {
            let kind = match r.get::<_, String>(2)?.as_str() {
                "embed" => LinkKind::Embed,
                "markdown" => LinkKind::Markdown,
                _ => LinkKind::Wikilink,
            };
            Ok((r.get(0)?, r.get(1)?, kind, r.get(3)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The line of the block a link fragment points at: `^id` for an authored block ID
    /// (the first one if duplicated), otherwise a heading by its text or heading path.
    pub fn fragment_line(&self, path: &str, fragment: &str) -> Result<Option<u32>> {
        let sql = if let Some(id) = fragment.strip_prefix('^') {
            return Ok(self
                .conn
                .query_row(
                    "SELECT b.line_start FROM blocks b JOIN files f ON f.file_id = b.file_id
                     WHERE f.path = ?1 AND b.authored_anchor = ?2 COLLATE NOCASE ORDER BY b.ordinal LIMIT 1",
                    params![path, id],
                    |r| r.get(0),
                )
                .optional()?);
        } else {
            "SELECT b.line_start FROM blocks b JOIN files f ON f.file_id = b.file_id
             WHERE f.path = ?1 AND b.kind = 'heading'
               AND (b.heading_path = ?2 COLLATE NOCASE OR b.heading_path LIKE '%#' || ?2 ESCAPE '\\' OR b.heading_path = ?2)
             ORDER BY b.ordinal LIMIT 1"
        };
        Ok(self
            .conn
            .query_row(sql, params![path, fragment], |r| r.get(0))
            .optional()?)
    }

    /// Diagnostics found in note content: invalid front matter, duplicate IDs, non-UTF-8.
    pub fn diagnostics(&self) -> Result<Vec<Diagnostic>> {
        let mut stmt = self.conn.prepare(
            "SELECT f.path, d.code, d.message FROM diagnostics d JOIN files f ON f.file_id = d.file_id WHERE d.source_tag='file' ORDER BY f.path, d.diag_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (path, kind, message) = row?;
            if let Some(kind) = DiagnosticKind::parse(&kind) {
                out.push(Diagnostic {
                    path,
                    kind,
                    message,
                });
            }
        }
        Ok(out)
    }

    /// Returns indexed schema, shape, and metadata diagnostics for the workspace Problems panel.
    pub fn workspace_metadata_problems(&self) -> Result<Vec<WorkspaceProblem>> {
        let mut stmt = self.conn.prepare(
            "SELECT f.path,d.code,d.severity,d.message,d.key
             FROM diagnostics d JOIN files f ON f.file_id=d.file_id
             WHERE d.source_tag='metadata'
             ORDER BY f.path,d.diag_id",
        )?;
        let rows = stmt.query_map([], |row| {
            let severity = match row.get::<_, String>(2)?.as_str() {
                "error" => Some(DiagnosticSeverity::Error),
                "warning" => Some(DiagnosticSeverity::Warning),
                "info" => Some(DiagnosticSeverity::Info),
                _ => None,
            };
            Ok(WorkspaceProblem {
                path: row.get(0)?,
                code: row.get(1)?,
                severity,
                message: row.get(3)?,
                key: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Counts notes with runtime derivation warnings. This is computed on request so
    /// failures stay attached to their note without being copied into the durable index.
    pub fn rule_failure_summaries(
        &self,
        vault: &Vault,
        today: &str,
    ) -> Result<Vec<crate::derivations::RuleFailureSummary>> {
        let registry = crate::derivations::DerivationRegistry::load(vault.root());
        if registry.rules.is_empty() {
            return Ok(Vec::new());
        }
        let locations = registry
            .rules
            .iter()
            .map(|rule| (rule.id.clone(), (rule.path.clone(), rule.line)))
            .collect::<BTreeMap<_, _>>();
        let metrics = QueryMetrics {
            backlinks: self.backlink_metrics(vault)?,
            relations: self.relation_metrics(vault)?,
        };
        let known_properties = self.known_rule_properties(vault, &registry)?;
        let mut failures = BTreeMap::<String, BTreeSet<String>>::new();
        let mut cursor = None;
        loop {
            let request = QueryRequest {
                scope: QueryScope::Notes,
                filters: Vec::new(),
                formula_ids: Vec::new(),
                cursor: cursor.clone(),
                page_size: 1000,
                today: today.to_string(),
                note: None,
            };
            let page = self.query_with_context(
                vault,
                &request,
                &metrics,
                &registry,
                known_properties.as_ref(),
            )?;
            for row in page.rows {
                let note_rules = row
                    .properties
                    .iter()
                    .flat_map(|property| &property.diagnostics)
                    .filter(|diagnostic| {
                        diagnostic.severity == Some(crate::metadata::DiagnosticSeverity::Warning)
                    })
                    .filter_map(|diagnostic| diagnostic.source.as_deref())
                    .filter_map(|source| source.strip_prefix("rule:"))
                    .collect::<BTreeSet<_>>();
                for rule_id in note_rules {
                    failures
                        .entry(rule_id.to_string())
                        .or_default()
                        .insert(row.note.clone());
                }
            }
            let Some(next) = page.next_cursor else {
                break;
            };
            if next.is_empty() || cursor.as_deref() == Some(next.as_str()) {
                return Err(Error::InvalidQuery(
                    "derivation summary query did not advance its cursor".into(),
                ));
            }
            cursor = Some(next);
        }
        Ok(failures
            .into_iter()
            .filter_map(|(rule_id, notes)| {
                let (path, line) = locations.get(&rule_id)?;
                Some(crate::derivations::RuleFailureSummary {
                    rule_id,
                    path: path.clone(),
                    line: *line,
                    failed_notes: notes.len().min(u32::MAX as usize) as u32,
                })
            })
            .collect())
    }

    /// Every tag in the vault with the number of notes carrying it, by name. Spellings
    /// that differ only in case count as one tag, shown as most notes write it.
    pub fn tags(&self) -> Result<Vec<TagCount>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT (SELECT t2.tag FROM tags t2 WHERE t2.key = t.key
                     GROUP BY t2.tag ORDER BY count(*) DESC, t2.tag LIMIT 1),
                    count(DISTINCT t.file_id)
             FROM tags t GROUP BY t.key ORDER BY t.key",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(TagCount {
                name: r.get(0)?,
                notes: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Notes tagged `tag` or a tag nested under it (`scope` finds `scope/alpha`).
    pub fn notes_with_tag(&self, tag: &str) -> Result<Vec<String>> {
        let key = tag.trim_start_matches('#').to_lowercase();
        let mut stmt = self.conn.prepare_cached(
            "SELECT DISTINCT f.path FROM tags t JOIN files f ON f.file_id = t.file_id
             WHERE t.key = ?1 OR t.key LIKE ?2 ESCAPE '\\' ORDER BY f.path",
        )?;
        let rows = stmt.query_map(params![key, format!("{}/%", like_escape(&key))], |r| {
            r.get(0)
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(super) fn alias_completion_label(&self, file_id: &str, title: &str) -> Result<String> {
        let fields = {
            let mut stmt = self.conn.prepare_cached(
                "SELECT disambiguate_json FROM field_rules
                 WHERE file_id=?1 AND value_type='link' ORDER BY display_order",
            )?;
            stmt.query_map([&file_id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut keys = Vec::new();
        let mut seen_keys = HashSet::new();
        for json in fields {
            let field_keys = serde_json::from_str::<Vec<String>>(&json)
                .map_err(|error| Error::Catalog(error.to_string()))?;
            for key in field_keys {
                if seen_keys.insert(key.to_lowercase()) {
                    keys.push(key);
                }
            }
        }

        let mut values = Vec::new();
        for key in keys {
            let property = self
                .conn
                .query_row(
                    "SELECT value_type,value_text,COALESCE(value_num,value_int),value_json FROM properties
                     WHERE file_id=?1 AND scope_id=file_id AND key=?2 COLLATE NOCASE AND conflict=0
                     ORDER BY prop_id DESC LIMIT 1",
                    params![file_id, key],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, Option<String>>(1)?,
                            get_number(row, 2)?,
                            row.get::<_, Option<String>>(3)?,
                        ))
                    },
                )
                .optional()?;
            let value = property.and_then(|(value_type, text, number, json)| {
                if value_type == "number" {
                    number.map(Value::Number)
                } else {
                    relation_property_value(&value_type, text, json)
                }
            });
            let value = match value {
                Some(value) => Some(value),
                None => self
                    .conn
                    .query_row(
                        "SELECT default_json FROM field_rules
                         WHERE file_id=?1 AND key=?2 COLLATE NOCASE AND default_json IS NOT NULL",
                        params![file_id, key],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
                    .map(|json| {
                        serde_json::from_str::<Value>(&json)
                            .map_err(|error| Error::Catalog(error.to_string()))
                    })
                    .transpose()?,
            };
            if let Some(value) = value {
                let value = match value {
                    Value::String(value) => value,
                    value => value.to_string(),
                };
                values.push(format!("{key}: {value}"));
            }
        }

        Ok(if values.is_empty() {
            title.to_string()
        } else {
            format!("{title} — {}", values.join(", "))
        })
    }

    /// Notes to offer while typing `[[query`: names and aliases containing the query, those
    /// that start with it first, then shorter names.
    pub fn suggest_links(&self, query: &str, limit: usize) -> Result<Vec<LinkSuggestion>> {
        let q = query.trim().to_lowercase();
        let prefix = format!("{}%", like_escape(&q));
        // Every typed word must be found, in the name or in the folders above it.
        let mut patterns: Vec<String> = q
            .split_whitespace()
            .take(8)
            .map(|word| format!("%{}%", like_escape(word)))
            .collect();
        if patterns.is_empty() {
            patterns.push("%".into());
        }
        let each = |test: &dyn Fn(usize) -> String, join: &str| {
            (0..patterns.len())
                .map(|at| test(at + 3))
                .collect::<Vec<_>>()
                .join(join)
        };
        let like = |column: &str, at: usize| format!("{column} LIKE ?{at} ESCAPE '\\'");
        let title = each(
            &|at| {
                format!(
                    "({} OR {})",
                    like("f.title_key", at),
                    like("lower(f.path)", at)
                )
            },
            " AND ",
        );
        let alias = each(
            &|at| format!("({} OR {})", like("a.key", at), like("lower(f.path)", at)),
            " AND ",
        );
        // An alias is offered only when it matched itself, not just the note's folder.
        let alias_itself = each(&|at| like("a.key", at), " OR ");
        let label = each(&|at| like("lower(l.label)", at), " AND ");
        let sql = format!(
            "SELECT suggestions.file_id,suggestions.path,suggestions.title,suggestions.alias,
                    suggestions.alias IS NOT NULL AND (
                      SELECT COUNT(DISTINCT other.file_id) FROM aliases other
                      WHERE other.key=suggestions.alias_key
                    )>1
             FROM (
               SELECT f.file_id AS file_id,f.path,f.title,NULL AS alias,f.title_key AS key,
                      NULL AS alias_key FROM files f
               WHERE {title}
               UNION ALL
               SELECT f.file_id AS file_id,f.path,f.title,a.alias,a.key,a.key AS alias_key
               FROM aliases a JOIN files f ON f.file_id = a.file_id
               WHERE {alias} AND ({alias_itself})
               UNION ALL
               SELECT f.file_id,f.path,f.title,l.label,lower(l.label),NULL
               FROM concept_labels l
               JOIN entities e ON e.entity_id = l.entity_id AND e.entity_kind = 'note'
               JOIN files f ON f.file_id = e.file_id
               WHERE l.origin <> 'frontmatter' AND {label}
             ) suggestions
             ORDER BY key LIKE ?1 ESCAPE '\\' DESC, length(key), key, path
             LIMIT ?2"
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let mut values: Vec<rusqlite::types::Value> = vec![prefix.into(), (limit as i64).into()];
        values.extend(patterns.into_iter().map(Into::into));
        let rows = stmt.query_map(rusqlite::params_from_iter(values), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, bool>(4)?,
            ))
        })?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        let notes = rows
            .into_iter()
            .map(|(file_id, path, title, alias, colliding_alias)| {
                Ok(LinkSuggestion {
                    path,
                    title: title.clone(),
                    alias,
                    label: colliding_alias
                        .then(|| self.alias_completion_label(&file_id, &title))
                        .transpose()?,
                    concept: None,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let concepts = self.suggest_concepts(&q, limit)?;
        Ok(merge_suggestions(notes, concepts, &q, limit))
    }

    /// Declared concepts (docs/adr/A001, A007) whose label contains `query`, one row per
    /// concept, best label first. A concept's hidden labels match but never show.
    fn suggest_concepts(&self, query: &str, limit: usize) -> Result<Vec<LinkSuggestion>> {
        let pattern = format!("%{}%", like_escape(query));
        let prefix = format!("{}%", like_escape(query));
        let mut stmt = self.conn.prepare_cached(
            "SELECT e.entity_id, s.title, cl.label, cl.scope_note,
                    (SELECT p.label FROM concept_labels p
                      WHERE p.entity_id = e.entity_id AND p.kind = 'pref'
                      ORDER BY p.lang <> '', p.lang, p.label_id LIMIT 1)
               FROM concept_labels cl
               JOIN entities e ON e.entity_id = cl.entity_id
                AND e.entity_kind = 'concept' AND e.status = 'active'
               LEFT JOIN schemes s ON s.scheme_id = e.scheme_id
              WHERE lower(cl.label) LIKE ?1 ESCAPE '\\'
              ORDER BY lower(cl.label) LIKE ?2 ESCAPE '\\' DESC, length(cl.label),
                       lower(cl.label), e.entity_id, cl.label_id
              LIMIT ?3",
        )?;
        // Several labels of one concept can match; only the best one is offered.
        let rows = stmt.query_map(
            params![pattern, prefix, (limit.saturating_mul(8).min(2_000)) as i64],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            },
        )?;
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for row in rows {
            let (entity_id, scheme_title, matched, scope_note, preferred) = row?;
            let Some(target) = entity_id.strip_prefix("concept:") else {
                continue;
            };
            if !seen.insert(entity_id.clone()) {
                continue;
            }
            let title = preferred.unwrap_or_else(|| matched.clone());
            let label = match (scheme_title, scope_note) {
                (Some(scheme), Some(note)) if !note.trim().is_empty() => {
                    Some(format!("{scheme}: {note}"))
                }
                (Some(scheme), _) => Some(scheme),
                (None, note) => note,
            };
            out.push(LinkSuggestion {
                path: String::new(),
                alias: (matched != title).then_some(matched),
                title,
                label,
                concept: Some(target.to_string()),
            });
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    /// Ranks candidates against a note's declared link-field policy.
    pub fn suggest_links_for_note(
        &self,
        current_note: &str,
        field: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<LinkSuggestion>> {
        self.suggest_links_for_note_filtered(current_note, Some(field), query, limit, &[])
    }

    /// Filters a link field's candidates to its declared range, ranked by the field's
    /// `disambiguate_by` policy when it has one.
    pub fn suggest_links_in_range(
        &self,
        current_note: &str,
        field: &str,
        query: &str,
        limit: usize,
        range: &[String],
    ) -> Result<Vec<LinkSuggestion>> {
        self.suggest_links_for_note_filtered(current_note, Some(field), query, limit, range)
    }

    /// The `disambiguate_by` keys of one link field of a note, none when it declares none.
    fn disambiguation_keys(&self, file_id: &str, field: &str) -> Result<Vec<String>> {
        let declared: Option<String> = self
            .conn
            .query_row(
                "SELECT disambiguate_json FROM field_rules
                 WHERE file_id=?1 AND key=?2 COLLATE NOCASE AND value_type='link'",
                params![file_id, field],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        Ok(declared
            .as_deref()
            .map(serde_json::from_str::<Vec<String>>)
            .transpose()
            .map_err(|error| Error::Catalog(error.to_string()))?
            .unwrap_or_default())
    }

    /// Whether a link field of the note at `path` ranks its candidates by `disambiguate_by`.
    pub fn field_disambiguates(&self, path: &str, field: &str) -> Result<bool> {
        let file_id: Option<String> = self
            .conn
            .query_row("SELECT file_id FROM files WHERE path=?1", [path], |row| {
                row.get(0)
            })
            .optional()?;
        match file_id {
            Some(file_id) => Ok(!self.disambiguation_keys(&file_id, field)?.is_empty()),
            None => Ok(false),
        }
    }

    pub(super) fn suggest_links_for_note_filtered(
        &self,
        current_note: &str,
        field: Option<&str>,
        query: &str,
        limit: usize,
        range: &[String],
    ) -> Result<Vec<LinkSuggestion>> {
        let file_id: String = self
            .conn
            .query_row(
                "SELECT file_id FROM files WHERE path=?1",
                [current_note],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| Error::NotANote(current_note.to_string()))?;
        let keys = match field {
            Some(field) => self.disambiguation_keys(&file_id, field)?,
            None => Vec::new(),
        };
        if keys.is_empty() && range.is_empty() {
            return self.suggest_links(query, limit);
        }

        let normalized = query.trim().to_lowercase();
        let pattern = format!("%{}%", like_escape(&normalized));
        let prefix = format!("{}%", like_escape(&normalized));
        let mut arguments = vec![
            rusqlite::types::Value::Text(pattern),
            rusqlite::types::Value::Text(prefix),
            rusqlite::types::Value::Text(current_note.to_string()),
        ];
        let mut policy_terms = Vec::with_capacity(keys.len());
        for key in keys {
            let position = arguments.len() + 1;
            arguments.push(rusqlite::types::Value::Text(key));
            policy_terms.push(format!(
                "EXISTS(
                   SELECT 1 FROM properties candidate_value
                   JOIN properties current_value
                     ON current_value.file_id=current.file_id
                    AND current_value.scope_id=current_value.file_id
                    AND current_value.key=candidate_value.key COLLATE NOCASE
                   WHERE candidate_value.file_id=candidate.file_id
                     AND candidate_value.scope_id=candidate_value.file_id
                     AND candidate_value.key=?{position} COLLATE NOCASE
                     AND candidate_value.conflict=0 AND current_value.conflict=0
                     AND candidate_value.value_type=current_value.value_type
                     AND candidate_value.value_text IS current_value.value_text
                     AND candidate_value.value_num IS current_value.value_num
                     AND candidate_value.value_int IS current_value.value_int
                     AND candidate_value.value_json IS current_value.value_json)"
            ));
        }
        let policy_match = if policy_terms.is_empty() {
            "1".to_string()
        } else {
            policy_terms.join(" AND ")
        };
        let policy_order = if policy_terms.is_empty() {
            String::new()
        } else {
            format!("CASE WHEN ({policy_match}) THEN 1 ELSE 0 END DESC,")
        };
        let range_filter = if range.is_empty() {
            String::new()
        } else {
            let mut positions = Vec::with_capacity(range.len());
            for schema in range {
                let position = arguments.len() + 1;
                arguments.push(rusqlite::types::Value::Text(schema.clone()));
                positions.push(format!("?{position}"));
            }
            format!(
                "WHERE EXISTS (
                   SELECT 1 FROM schema_matches candidate_schema
                   WHERE candidate_schema.file_id=candidate.file_id
                     AND candidate_schema.schema_id IN ({})
                 )",
                positions.join(",")
            )
        };
        let limit_position = arguments.len() + 1;
        arguments.push(rusqlite::types::Value::Integer(limit as i64));
        let sql = format!(
            "SELECT suggestions.file_id,suggestions.path,suggestions.title,suggestions.alias,
                    suggestions.alias IS NOT NULL AND (
                      SELECT COUNT(DISTINCT other.file_id) FROM aliases other
                      WHERE other.key=suggestions.alias_key
                    )>1
             FROM (
               SELECT f.file_id AS file_id,f.path,f.title,NULL AS alias,f.title_key AS key,
                      NULL AS alias_key FROM files f
               WHERE f.title_key LIKE ?1 ESCAPE '\\'
               UNION ALL
               SELECT f.file_id AS file_id,f.path,f.title,a.alias,a.key,a.key AS alias_key
               FROM aliases a JOIN files f ON f.file_id=a.file_id
               WHERE a.key LIKE ?1 ESCAPE '\\'
             ) suggestions
             JOIN files candidate ON candidate.path=suggestions.path
             JOIN files current ON current.path=?3
             {range_filter}
             ORDER BY {policy_order}
                      suggestions.key LIKE ?2 ESCAPE '\\' DESC,
                      length(suggestions.key),suggestions.key,suggestions.path
             LIMIT ?{limit_position}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(arguments.iter()), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, bool>(4)?,
            ))
        })?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        rows.into_iter()
            .map(|(file_id, path, title, alias, colliding_alias)| {
                Ok(LinkSuggestion {
                    path,
                    title: title.clone(),
                    alias,
                    label: colliding_alias
                        .then(|| self.alias_completion_label(&file_id, &title))
                        .transpose()?,
                    concept: None,
                })
            })
            .collect()
    }

    /// The headings and block IDs of one note, in order, for `[[Note#` and `[[Note#^`.
    pub fn anchors(&self, path: &str) -> Result<NoteAnchors> {
        let mut out = NoteAnchors::default();
        let mut stmt = self.conn.prepare_cached(
            "SELECT b.kind, b.line_start, b.authored_anchor, b.heading_path
             FROM blocks b JOIN files f ON f.file_id = b.file_id
             WHERE f.path = ?1 AND (b.kind = 'heading' OR b.anchor_status = 'primary')
             ORDER BY b.ordinal",
        )?;
        let mut rows = stmt.query([path])?;
        while let Some(r) = rows.next()? {
            let kind: String = r.get(0)?;
            let line: u32 = r.get(1)?;
            let anchor: Option<String> = r.get(2)?;
            let heading_path: Option<String> = r.get(3)?;
            if let Some(path) = heading_path.filter(|_| kind == "heading") {
                let text = path.rsplit('#').next().unwrap_or(&path).to_string();
                out.headings.push(HeadingAnchor { text, path, line });
            }
            if let Some(id) = anchor {
                out.blocks.push(BlockAnchor { id, kind, line });
            }
        }
        Ok(out)
    }

    /// Notes whose front matter has `key`; with `value`, only those where it equals the
    /// value or, for a list, contains it. Text compares case-insensitively.
    pub fn notes_with_property(&self, key: &str, value: Option<&str>) -> Result<Vec<String>> {
        let path = json_key_path(key);
        let rows: Vec<String> = match value {
            None => {
                let mut stmt = self.conn.prepare_cached(
                    "SELECT path FROM files
                     WHERE json_valid(frontmatter_json) AND json_type(frontmatter_json, ?1) IS NOT NULL
                     ORDER BY path",
                )?;
                stmt.query_map([path], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            }
            Some(v) => {
                let v = match v {
                    "true" => "1",
                    "false" => "0",
                    v => v,
                };
                let mut stmt = self.conn.prepare_cached(
                    "SELECT f.path FROM files f
                     WHERE json_valid(f.frontmatter_json) AND json_type(f.frontmatter_json, ?1) IS NOT NULL
                       AND EXISTS (SELECT 1 FROM json_each(f.frontmatter_json, ?1) j
                                   WHERE lower(CAST(j.value AS TEXT)) = lower(?2))
                     ORDER BY f.path",
                )?;
                stmt.query_map(params![path, v], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            }
        };
        Ok(rows)
    }

    /// Every front matter key in the vault, with how many notes use it.
    pub fn property_keys(&self) -> Result<Vec<PropertyKey>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT j.key, count(*) FROM files f, json_each(f.frontmatter_json) j
             WHERE json_valid(f.frontmatter_json) AND json_type(f.frontmatter_json) = 'object'
             GROUP BY j.key ORDER BY count(*) DESC, j.key",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(PropertyKey {
                key: r.get(0)?,
                notes: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The values used for one front matter key (list items one by one), most used first.
    pub fn property_values(&self, key: &str, limit: usize) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT CAST(j.value AS TEXT) AS v FROM files f, json_each(f.frontmatter_json, ?1) j
             WHERE json_valid(f.frontmatter_json) AND json_type(f.frontmatter_json, ?1) IS NOT NULL
               AND j.type IN ('text', 'integer', 'real', 'true', 'false')
             GROUP BY v ORDER BY count(*) DESC, v LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![json_key_path(key), limit as i64], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn note_count(&self) -> Result<u64> {
        Ok(self
            .conn
            .query_row("SELECT count(*) FROM files", [], |r| r.get::<_, i64>(0))? as u64)
    }

    /// The front matter of a note: the exact YAML text and its JSON tree, if valid.
    pub fn frontmatter(&self, path: &str) -> Result<Option<(String, Option<serde_json::Value>)>> {
        let row: Option<(Option<String>, Option<String>)> = self
            .conn
            .query_row(
                "SELECT frontmatter_raw, frontmatter_json FROM files WHERE path = ?1",
                [path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.and_then(|(raw, json)| {
            raw.map(|raw| (raw, json.and_then(|j| serde_json::from_str(&j).ok())))
        }))
    }
}

/// Notes and concepts in one list, by the order `suggest_links` already gives notes: names
/// that start with the query first, then shorter names, then alphabetical. Each input stays
/// in its own order, and a name tie goes to the note.
fn merge_suggestions(
    notes: Vec<LinkSuggestion>,
    concepts: Vec<LinkSuggestion>,
    query: &str,
    limit: usize,
) -> Vec<LinkSuggestion> {
    if concepts.is_empty() {
        return notes;
    }
    let rank = |suggestion: &LinkSuggestion| {
        let name = suggestion
            .alias
            .as_deref()
            .unwrap_or(&suggestion.title)
            .to_lowercase();
        (!name.starts_with(query), name.chars().count(), name)
    };
    let mut merged = Vec::with_capacity(limit.min(notes.len() + concepts.len()));
    let mut notes = notes.into_iter().peekable();
    let mut concepts = concepts.into_iter().peekable();
    while merged.len() < limit {
        let next = match (notes.peek(), concepts.peek()) {
            (Some(note), Some(concept)) => {
                if rank(note) <= rank(concept) {
                    notes.next()
                } else {
                    concepts.next()
                }
            }
            (Some(_), None) => notes.next(),
            (None, Some(_)) => concepts.next(),
            (None, None) => break,
        };
        merged.extend(next);
    }
    merged
}

/// Whether a link that matches nothing asks for an attachment rather than a note. A dot alone
/// does not say so: "Release 1.2" is a note's name.
fn names_a_file(name: &str) -> bool {
    const TYPES: &[&str] = &[
        "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif", "pdf", "mp3", "wav", "m4a",
        "ogg", "mp4", "mov", "webm", "zip", "canvas",
    ];
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| TYPES.iter().any(|t| e.eq_ignore_ascii_case(t)))
}

/// The links a front matter block holds as property values, with the line of the note each
/// is on. The first line of the block is the note's second, after the `---`.
fn property_link_lines(yaml: &str) -> impl Iterator<Item = (String, u32)> + '_ {
    property_links(yaml).into_iter().map(|link| {
        let line = 2 + yaml[..link.path.start].matches('\n').count() as u32;
        (link.target, line)
    })
}
