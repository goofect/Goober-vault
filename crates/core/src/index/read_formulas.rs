//! IndexReader: query context, note properties, relation metrics, nearest values and formulas.

use super::*;

impl<C> IndexReader<C>
where
    C: Deref<Target = Connection>,
{
    pub(super) fn query_with_context(
        &self,
        vault: &Vault,
        request: &QueryRequest,
        metrics: &QueryMetrics,
        derivations: &crate::derivations::DerivationRegistry,
        known_properties: Option<&BTreeSet<String>>,
    ) -> Result<QueryPage> {
        let mut candidates = Vec::new();
        let mut has_more = false;
        match request.scope {
            QueryScope::Notes => {
                let mut stmt = self.conn.prepare_cached(
                    "SELECT file_id,path,modified FROM files
                     WHERE (?1 IS NULL OR path>?1) AND (?2 IS NULL OR path=?2) ORDER BY path",
                )?;
                let mut rows = stmt.query([request.cursor.as_deref(), request.note.as_deref()])?;
                while let Some(row) = rows.next()? {
                    let file_id: String = row.get(0)?;
                    let path: String = row.get(1)?;
                    let modified: Option<i64> = row.get(2)?;
                    let mut properties = self.note_properties(&file_id)?;
                    self.add_virtual_relation_properties(
                        &path,
                        &metrics.relations,
                        &mut properties,
                    );
                    self.add_relation_diagnostics(&path, &metrics.relations, &mut properties);
                    let mut guard = EvalGuard::default();
                    self.add_derived_properties(
                        vault,
                        &file_id,
                        &path,
                        None,
                        &mut properties,
                        DerivationContext {
                            registry: derivations,
                            request,
                            metrics,
                            guard: &mut guard,
                            exclude_shape_diagnostics: false,
                            known_properties,
                        },
                    )?;
                    if !query_filters_match(&request.filters, &properties) {
                        continue;
                    }
                    if candidates.len() == request.page_size as usize {
                        has_more = true;
                        break;
                    }
                    candidates.push((file_id, path, modified, None, None, properties));
                }
            }
            QueryScope::Blocks => {
                let mut stmt = self.conn.prepare_cached(
                    "SELECT b.file_id,f.path,b.block_id,b.kind,f.modified
                     FROM blocks b JOIN files f ON f.file_id=b.file_id
                     WHERE (?1 IS NULL OR b.block_id>?1) AND (?2 IS NULL OR f.path=?2)
                     ORDER BY b.block_id",
                )?;
                let mut rows = stmt.query([request.cursor.as_deref(), request.note.as_deref()])?;
                while let Some(row) = rows.next()? {
                    let file_id: String = row.get(0)?;
                    let path: String = row.get(1)?;
                    let block_id: String = row.get(2)?;
                    let kind: String = row.get(3)?;
                    let modified: Option<i64> = row.get(4)?;
                    let mut properties = self.effective_properties(&block_id)?;
                    self.add_relation_diagnostics(&path, &metrics.relations, &mut properties);
                    let mut guard = EvalGuard::default();
                    self.add_derived_properties(
                        vault,
                        &file_id,
                        &path,
                        Some(&block_id),
                        &mut properties,
                        DerivationContext {
                            registry: derivations,
                            request,
                            metrics,
                            guard: &mut guard,
                            exclude_shape_diagnostics: false,
                            known_properties,
                        },
                    )?;
                    if !query_filters_match(&request.filters, &properties) {
                        continue;
                    }
                    if candidates.len() == request.page_size as usize {
                        has_more = true;
                        break;
                    }
                    candidates.push((
                        file_id,
                        path,
                        modified,
                        Some(block_id),
                        Some(kind),
                        properties,
                    ));
                }
            }
        }

        let visual_rules = crate::rules::RuleRegistry::load(vault.root());
        let mut rows = Vec::with_capacity(candidates.len());
        for (file_id, note, modified, block_id, kind, properties) in candidates {
            let entity_id = block_id.clone().unwrap_or_else(|| note.clone());
            let needs_data = !request.formula_ids.is_empty() || !visual_rules.rules.is_empty();
            let (formulas, rules) = if needs_data {
                let mut guard = EvalGuard::default();
                let mut context = DerivationContext {
                    registry: derivations,
                    request,
                    metrics,
                    guard: &mut guard,
                    exclude_shape_diagnostics: false,
                    known_properties,
                };
                let fields = self.schema_formulas(&file_id)?;
                let roots = request
                    .formula_ids
                    .iter()
                    .filter_map(|id| fields.get(id))
                    .chain(visual_rules.rules.iter().map(|rule| &rule.program))
                    .cloned()
                    .collect::<Vec<_>>();
                let data = self.formula_data(
                    vault,
                    &file_id,
                    &note,
                    block_id.as_deref(),
                    &properties,
                    &roots,
                    &mut context,
                )?;
                let formulas = if request.formula_ids.is_empty() {
                    BTreeMap::new()
                } else {
                    self.evaluate_formulas(&file_id, &request.formula_ids, &data)?
                };
                let rules = if visual_rules.rules.is_empty() {
                    None
                } else {
                    let mut engine = self.schema_formula_engine(&file_id)?;
                    Some(visual_rules.evaluate_with_known_properties(
                        &mut engine,
                        &data,
                        known_properties,
                    ))
                };
                (formulas, rules)
            } else {
                (BTreeMap::new(), None)
            };
            rows.push(QueryRow {
                entity_id,
                note,
                modified,
                block_id,
                kind,
                properties,
                formulas,
                rules,
            });
        }
        let next_cursor = has_more.then(|| {
            rows.last()
                .map(|row| row.entity_id.clone())
                .unwrap_or_default()
        });
        Ok(QueryPage { rows, next_cursor })
    }

    pub(super) fn note_properties(&self, file_id: &str) -> Result<Vec<EffectiveProperty>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT p.key,p.origin,p.value_type,p.value_text,COALESCE(p.value_num,p.value_int),p.value_json,p.conflict,
                    p.byte_start,p.byte_end
             FROM properties p WHERE p.file_id=?1 AND p.block_id IS NULL ORDER BY p.property_id",
        )?;
        let rows = stmt.query_map([&file_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                get_number(row, 4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, bool>(6)?,
                row.get::<_, Option<u32>>(7)?,
                row.get::<_, Option<u32>>(8)?,
            ))
        })?;
        let mut properties = Vec::new();
        for row in rows {
            let (key, origin, kind, text, number, json, conflicted, start, end) = row?;
            let value_type = PropertyType::parse(&kind)
                .ok_or_else(|| Error::Formula(format!("unknown property type {kind}")))?;
            let origin = match origin.as_str() {
                "frontmatter" => PropertyOrigin::Frontmatter,
                "line" => PropertyOrigin::Line,
                "span" => PropertyOrigin::Span,
                "catalog" => PropertyOrigin::Catalog,
                "virtual" => PropertyOrigin::Virtual,
                _ => continue,
            };
            let value = match value_type {
                PropertyType::Number => number.map(Value::from),
                PropertyType::Boolean => text
                    .as_deref()
                    .and_then(|value| value.parse::<bool>().ok())
                    .map(Value::Bool),
                PropertyType::List | PropertyType::Link | PropertyType::Enum => json
                    .as_deref()
                    .and_then(|value| serde_json::from_str(value).ok())
                    .or_else(|| text.map(Value::String)),
                _ => text.map(Value::String),
            }
            .unwrap_or(Value::Null);
            let span = start
                .zip(end)
                .map(|(start, end)| crate::metadata::ByteSpan { start, end });
            properties.push(crate::metadata::ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key,
                origin,
                value_type,
                value,
                value_span: span.clone(),
                remove_span: span.unwrap_or(crate::metadata::ByteSpan { start: 0, end: 0 }),
                conflicted,
            });
        }
        drop(stmt);

        let mut schema = ResolvedSchema::default();
        let mut stmt = self.conn.prepare_cached(
            "SELECT key,value_type,items_json,relation_cardinality,merge_mode,storage,default_json,placement,enum_json,
                    minimum,maximum,auto_link,canonicalize_aliases,widget,formula,mirror,
                    disambiguate_json,relation
             FROM field_rules WHERE file_id=?1",
        )?;
        let rows = stmt.query_map([&file_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, Option<f64>>(9)?,
                row.get::<_, Option<f64>>(10)?,
                row.get::<_, bool>(11)?,
                row.get::<_, bool>(12)?,
                row.get::<_, Option<String>>(13)?,
                row.get::<_, Option<String>>(14)?,
                row.get::<_, Option<String>>(15)?,
                row.get::<_, String>(16)?,
                row.get::<_, bool>(17)?,
            ))
        })?;
        for row in rows {
            let (
                key,
                kind,
                items_json,
                relation_cardinality,
                merge,
                storage,
                default_json,
                placement,
                enum_json,
                minimum,
                maximum,
                auto_link,
                canonicalize_aliases,
                widget,
                formula,
                mirror,
                disambiguate_json,
                relation,
            ) = row?;
            schema.fields.insert(
                key.clone(),
                FieldSchema {
                    value_type: Some(
                        PropertyType::parse(&kind).ok_or_else(|| {
                            Error::Formula(format!("unknown property type {kind}"))
                        })?,
                    ),
                    items: items_json
                        .as_deref()
                        .map(serde_json::from_str)
                        .transpose()
                        .map_err(|error| Error::Formula(error.to_string()))?,
                    relation_cardinality: parse_relation_cardinality(relation_cardinality)?,
                    enum_values: serde_json::from_str(&enum_json)
                        .map_err(|error| Error::Formula(error.to_string()))?,
                    enum_declared: enum_json != "[]",
                    const_value: None,
                    minimum,
                    maximum,
                    exclusive_minimum: None,
                    exclusive_maximum: None,
                    min_length: None,
                    max_length: None,
                    pattern: None,
                    format: None,
                    storage,
                    merge,
                    default: default_json
                        .as_deref()
                        .map(serde_json::from_str)
                        .transpose()
                        .map_err(|error| Error::Formula(error.to_string()))?,
                    placement,
                    auto_link,
                    canonicalize_aliases,
                    widget,
                    mirror,
                    disambiguate_by: serde_json::from_str(&disambiguate_json)
                        .map_err(|error| Error::Formula(error.to_string()))?,
                    relation,
                    formula,
                    prompt: false,
                },
            );
        }
        let mut resolved =
            resolve_index_effective_properties(None, &HashMap::new(), &properties, &schema);
        self.attach_conflict_kinds(file_id, &mut resolved)?;
        Ok(resolved)
    }

    pub(super) fn note_metadata(&self, file_id: &str) -> Result<Metadata> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT key,origin,value_type,value_text,COALESCE(value_num,value_int),value_json,conflict,
                    byte_start,byte_end
             FROM properties WHERE file_id=?1 AND block_id IS NULL ORDER BY property_id",
        )?;
        let rows = stmt.query_map([&file_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                get_number(row, 4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, bool>(6)?,
                row.get::<_, Option<u32>>(7)?,
                row.get::<_, Option<u32>>(8)?,
            ))
        })?;
        let mut metadata = Metadata::default();
        for row in rows {
            let (key, origin, kind, text, number, json, conflicted, start, end) = row?;
            let value_type = PropertyType::parse(&kind)
                .ok_or_else(|| Error::Formula(format!("unknown property type {kind}")))?;
            let origin = match origin.as_str() {
                "frontmatter" => PropertyOrigin::Frontmatter,
                "line" => PropertyOrigin::Line,
                "span" => PropertyOrigin::Span,
                "catalog" => PropertyOrigin::Catalog,
                "virtual" => PropertyOrigin::Virtual,
                _ => continue,
            };
            let value = match value_type {
                PropertyType::Number => number.map(Value::Number),
                PropertyType::Boolean => text
                    .as_deref()
                    .and_then(|value| value.parse::<bool>().ok())
                    .map(Value::Bool),
                PropertyType::List | PropertyType::Link | PropertyType::Enum => json
                    .as_deref()
                    .and_then(|value| serde_json::from_str(value).ok())
                    .or_else(|| text.map(Value::String)),
                _ => text.map(Value::String),
            }
            .unwrap_or(Value::Null);
            let span = start
                .zip(end)
                .map(|(start, end)| crate::metadata::ByteSpan { start, end });
            metadata.properties.push(ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key,
                origin,
                value_type,
                value,
                value_span: span.clone(),
                remove_span: span.unwrap_or(crate::metadata::ByteSpan { start: 0, end: 0 }),
                conflicted,
            });
        }
        Ok(metadata)
    }

    pub(super) fn note_body_tags(&self, file_id: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT tag FROM tags WHERE file_id=?1 AND line IS NOT NULL ORDER BY key,tag",
        )?;
        Ok(stmt
            .query_map([&file_id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub(super) fn backlink_metrics(&self, vault: &Vault) -> Result<HashMap<String, usize>> {
        let mut sources = HashMap::<String, HashSet<String>>::new();
        for (source, target, kind, _) in self.links()? {
            if let Some(entry) = vault.resolve_link(&link_name(&target, kind))
                && entry.kind == EntryKind::Note
                && entry.path != source
            {
                sources
                    .entry(entry.path.clone())
                    .or_default()
                    .insert(source);
            }
        }
        Ok(sources
            .into_iter()
            .map(|(path, notes)| (path, notes.len()))
            .collect())
    }

    pub(super) fn relation_metrics(&self, vault: &Vault) -> Result<RelationMetrics> {
        let mut predicates = crate::predicates::PredicateRegistry::load(vault.root())
            .map_err(|error| Error::Catalog(error.to_string()))?;
        let mut stmt = self
            .conn
            .prepare_cached("SELECT key,mirror FROM field_rules WHERE mirror IS NOT NULL")?;
        let mirrors = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        for (field, inverse) in mirrors {
            predicates.add_schema_mirror(&field, &inverse);
        }

        let mut virtual_properties = HashMap::<(String, String), Vec<String>>::new();
        let source_edges = read_relation_edges(
            &self.conn,
            "SELECT predicate,origin_key,source_path,target_path,target_text,origin,
                    block_id,byte_start,byte_end
               FROM relation_edge_sources
              ORDER BY predicate,source_path,target_text,edge_id",
        )?;
        for edge in &source_edges {
            if edge
                .origins
                .iter()
                .any(|origin| origin.kind == RelationOriginKind::Promoted)
            {
                let values = virtual_properties
                    .entry((edge.source.clone(), edge.predicate.clone()))
                    .or_default();
                if let Some(target) = &edge.target {
                    values.push(target.clone());
                }
            }
            let Some(target) = edge.target.as_deref() else {
                continue;
            };
            if !predicates.definitions.contains_key(&edge.predicate) {
                virtual_properties
                    .entry((target.to_string(), edge.predicate.clone()))
                    .or_default()
                    .push(edge.source.clone());
            }
            if let Some(definition) = predicates.definitions.get(&edge.predicate) {
                if let Some(inverse) = definition.inverse.as_deref() {
                    virtual_properties
                        .entry((target.to_string(), inverse.to_string()))
                        .or_default()
                        .push(edge.source.clone());
                }
                if definition.symmetric {
                    virtual_properties
                        .entry((target.to_string(), edge.predicate.clone()))
                        .or_default()
                        .push(edge.source.clone());
                }
            }
        }
        let edges = read_relation_edges(
            &self.conn,
            "SELECT predicate,origin_key,source_path,target_path,target_text,origin,
                    block_id,byte_start,byte_end
               FROM cache_relation_edges
              ORDER BY predicate,source_path,target_text,cache_id",
        )?;

        let mut result = RelationMetrics {
            declared_predicates: predicates.definitions.keys().cloned().collect(),
            virtual_properties,
            ..RelationMetrics::default()
        };
        for sources in result.virtual_properties.values_mut() {
            sources.sort();
            sources.dedup();
        }
        let mut unique = HashMap::<(String, String, Option<String>, Option<String>), usize>::new();
        let mut unique_edges = Vec::<RelationEdge>::new();
        for edge in edges {
            let identity = (
                edge.predicate.clone(),
                edge.source.clone(),
                edge.target.clone(),
                edge.target.is_none().then(|| edge.target_text.clone()),
            );
            if let Some(index) = unique.get(&identity).copied() {
                for origin in edge.origins {
                    if !unique_edges[index].origins.contains(&origin) {
                        unique_edges[index].origins.push(origin);
                    }
                }
            } else {
                unique.insert(identity, unique_edges.len());
                unique_edges.push(edge);
            }
        }
        let mut by_predicate = HashMap::<String, Vec<RelationEdge>>::new();
        result.edges = unique_edges
            .iter()
            .filter_map(|edge| {
                let target = edge.target.clone()?;
                let mut origins = edge
                    .origins
                    .iter()
                    .map(|origin| match origin.kind {
                        RelationOriginKind::Authored => "authored".to_string(),
                        RelationOriginKind::Promoted => "promoted".to_string(),
                    })
                    .collect::<Vec<_>>();
                origins.sort();
                origins.dedup();
                Some(crate::views::SavedViewEdge {
                    predicate: edge.predicate.clone(),
                    source: edge.source.clone(),
                    target,
                    origins,
                })
            })
            .collect();
        // Origins may have separate source rows, but each predicate/source/target is one edge.
        let mut counted_edges = HashSet::new();
        for edge in &source_edges {
            let Some(target) = edge.target.as_deref() else {
                continue;
            };
            if counted_edges.insert((edge.predicate.clone(), edge.source.clone(), target)) {
                *result.in_degree.entry(target.to_string()).or_default() += 1;
                if edge.source != target {
                    *result
                        .in_degree_distinct
                        .entry(target.to_string())
                        .or_default() += 1;
                }
            }
        }
        // One stored row per occurrence: every authored row, plus promoted rows no authored row
        // already covers.
        let authored_edges = source_edges
            .iter()
            .filter(|edge| {
                edge.origins
                    .iter()
                    .any(|origin| origin.kind == RelationOriginKind::Authored)
            })
            .filter_map(|edge| {
                Some((
                    edge.predicate.as_str(),
                    edge.source.as_str(),
                    edge.target.as_deref()?,
                ))
            })
            .collect::<HashSet<_>>();
        for edge in &source_edges {
            let Some(target) = edge.target.as_deref() else {
                continue;
            };
            if edge.source == target {
                continue;
            }
            let promoted_only = edge
                .origins
                .iter()
                .all(|origin| origin.kind == RelationOriginKind::Promoted);
            if promoted_only
                && authored_edges.contains(&(edge.predicate.as_str(), edge.source.as_str(), target))
            {
                continue;
            }
            *result.in_edge_count.entry(target.to_string()).or_default() += 1;
        }
        for edge in unique_edges {
            by_predicate
                .entry(edge.predicate.clone())
                .or_default()
                .push(edge);
        }

        let mut schema_matches = HashMap::<String, HashSet<String>>::new();
        let mut stmt = self.conn.prepare_cached(
            "SELECT f.path,m.schema_id FROM schema_matches m JOIN files f ON f.file_id=m.file_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (path, schema_id) = row?;
            schema_matches.entry(path).or_default().insert(schema_id);
        }
        drop(stmt);

        for (predicate, edges) in &by_predicate {
            let definition = predicates.definitions.get(predicate);
            for edge in edges {
                let Some(target) = edge.target.as_deref() else {
                    if definition.is_some() {
                        push_relation_diagnostic(
                            &mut result,
                            edge,
                            "relation_unresolved",
                            format!("Predicate '{predicate}' has an unresolved target."),
                        );
                    }
                    continue;
                };
                let Some(definition) = definition else {
                    continue;
                };
                if !definition.domain.is_empty()
                    && !definition.domain.iter().any(|schema| {
                        schema_matches
                            .get(&edge.source)
                            .is_some_and(|matched| matched.contains(schema))
                    })
                {
                    push_relation_diagnostic(
                        &mut result,
                        edge,
                        "relation_domain",
                        format!(
                            "Predicate '{predicate}' has a source outside its declared domain."
                        ),
                    );
                }
                if !definition.range.is_empty()
                    && !definition.range.iter().any(|schema| {
                        schema_matches
                            .get(target)
                            .is_some_and(|matched| matched.contains(schema))
                    })
                {
                    push_relation_diagnostic(
                        &mut result,
                        edge,
                        "relation_range",
                        format!("Predicate '{predicate}' has a target outside its declared range."),
                    );
                }
            }

            if definition.is_some_and(|definition| {
                definition.cardinality == Some(crate::predicates::PredicateCardinality::One)
            }) {
                let mut targets = HashMap::<&str, HashSet<&str>>::new();
                for edge in edges {
                    if let Some(target) = edge.target.as_deref() {
                        targets.entry(&edge.source).or_default().insert(target);
                    }
                }
                for edge in edges {
                    if edge.target.is_some()
                        && targets
                            .get(edge.source.as_str())
                            .is_some_and(|targets| targets.len() > 1)
                    {
                        push_relation_diagnostic(
                            &mut result,
                            edge,
                            "relation_cardinality",
                            format!("Predicate '{predicate}' allows only one target."),
                        );
                    }
                }
            }

            if let Some(definition) = definition {
                check_relation_shape(&mut result, predicate, definition, edges);
            }
        }
        check_disjoint_predicates(&mut result, &predicates, &by_predicate);

        for diagnostic in &predicates.diagnostics {
            if diagnostic.code.ends_with("_info") {
                continue;
            }
            let matching = by_predicate
                .iter()
                .filter(|(name, _)| {
                    diagnostic
                        .predicate
                        .as_deref()
                        .is_none_or(|predicate| predicate == name.as_str())
                })
                .flat_map(|(_, edges)| edges.iter())
                .collect::<Vec<_>>();
            for edge in matching {
                push_relation_diagnostic(
                    &mut result,
                    edge,
                    &diagnostic.code,
                    diagnostic.message.clone(),
                );
            }
        }

        let mut stmt = self.conn.prepare_cached(
            "SELECT predicate,source_path,target_path,depth FROM cache_relation_closure
             ORDER BY predicate,source_path,target_path",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, u8>(3)?,
            ))
        })?;
        for row in rows {
            let (predicate, source, target, depth) = row?;
            result
                .ancestors
                .entry((predicate.clone(), source.clone()))
                .or_default()
                .push(target.clone());
            result
                .ancestor_depths
                .entry((predicate.clone(), source.clone()))
                .or_default()
                .push((depth, target.clone()));
            result
                .descendants
                .entry((predicate.clone(), target.clone()))
                .or_default()
                .push(source.clone());
            result
                .related
                .entry((predicate.clone(), source.clone()))
                .or_default()
                .push(target.clone());
            result
                .related
                .entry((predicate, target.clone()))
                .or_default()
                .push(source);
        }
        for related in result.related.values_mut() {
            related.sort();
            related.dedup();
        }
        Ok(result)
    }

    pub(super) fn add_virtual_relation_properties(
        &self,
        path: &str,
        relations: &RelationMetrics,
        properties: &mut Vec<EffectiveProperty>,
    ) {
        for ((target, key), sources) in &relations.virtual_properties {
            if target != path {
                continue;
            }
            let mut values = sources
                .iter()
                .map(|source| Value::String(format!("[[{}]]", note_title_for_path(source))))
                .collect::<Vec<_>>();
            if let Some(existing) = properties
                .iter_mut()
                .find(|property| property.key.eq_ignore_ascii_case(key))
            {
                if existing.origin == PropertyOrigin::Default {
                    values.sort_by_key(Value::to_string);
                    values.dedup();
                    existing.value_type = PropertyType::List;
                    existing.value = Some(Value::Array(values));
                    existing.source = Some(format!("predicate:{key}"));
                    existing.origin = PropertyOrigin::Virtual;
                    existing.conflicted = false;
                    existing.diagnostics.clear();
                    continue;
                }
                if let Some(value) = existing.value.take() {
                    match value {
                        Value::Array(previous) => values.extend(previous),
                        value => values.push(value),
                    }
                }
                values.sort_by_key(Value::to_string);
                values.dedup();
                existing.value_type = PropertyType::List;
                existing.value = Some(Value::Array(values));
            } else {
                properties.push(EffectiveProperty {
                    key: key.clone(),
                    value_type: PropertyType::List,
                    value: Some(Value::Array(values)),
                    source: Some(format!("predicate:{key}")),
                    source_block_id: None,
                    origin: PropertyOrigin::Virtual,
                    axis: None,
                    inheritance_depth: 0,
                    conflicted: false,
                    conflict_kind: None,
                    diagnostics: Vec::new(),
                });
            }
        }
    }

    pub(super) fn add_relation_diagnostics(
        &self,
        path: &str,
        relations: &RelationMetrics,
        properties: &mut [EffectiveProperty],
    ) {
        if let Some(diagnostics) = relations.diagnostics.get(path) {
            for diagnostic in diagnostics {
                if let Some(property) = properties
                    .iter_mut()
                    .find(|property| property.key.eq_ignore_ascii_case(&diagnostic.key))
                {
                    property
                        .diagnostics
                        .push(crate::metadata::MetadataDiagnostic {
                            code: diagnostic.code.clone(),
                            message: diagnostic.message.clone(),
                            block_id: diagnostic.block_id.clone(),
                            span: diagnostic.span.clone(),
                            source: None,
                            severity: diagnostic.severity,
                        });
                }
            }
        }
    }

    /// What the `roots` programs, and the formula fields they read, need of one entity.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn formula_data(
        &self,
        vault: &Vault,
        file_id: &str,
        note: &str,
        block_id: Option<&str>,
        properties: &[EffectiveProperty],
        roots: &[FormulaProgram],
        context: &mut DerivationContext<'_>,
    ) -> Result<FormulaData> {
        let mut data = FormulaData {
            entity_id: block_id.unwrap_or(note).to_string(),
            properties: formula_properties(properties),
            today: context.request.today.clone(),
            ..FormulaData::default()
        };
        for property in properties {
            let key = property.key.to_lowercase();
            if property.conflicted
                || property
                    .value
                    .as_ref()
                    .and_then(Value::as_str)
                    .is_some_and(|value| value == "!unset")
            {
                data.formula_blocked.insert(key.clone());
            }
            if property
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "derived_conflict")
            {
                data.formula_conflicts.insert(key.clone());
            }
            let derived = property.origin == PropertyOrigin::Virtual
                && property
                    .source
                    .as_deref()
                    .is_some_and(|source| source == "formula" || source.starts_with("rule:"));
            if property.origin != PropertyOrigin::Default && !derived {
                data.formula_overrides.insert(key);
            }
        }
        data.metrics.insert(
            "backlink_count".into(),
            FormulaValue::Number(context.metrics.backlinks.get(note).copied().unwrap_or(0) as f64),
        );
        for (name, counts) in [
            (
                "in_degree_distinct",
                &context.metrics.relations.in_degree_distinct,
            ),
            ("in_edge_count", &context.metrics.relations.in_edge_count),
        ] {
            data.metrics.insert(
                name.into(),
                FormulaValue::Number(counts.get(note).copied().unwrap_or(0) as f64),
            );
        }
        data.metrics.insert(
            "in_degree".into(),
            FormulaValue::Number(
                context
                    .metrics
                    .relations
                    .in_degree
                    .get(note)
                    .copied()
                    .unwrap_or(0) as f64,
            ),
        );
        let diagnostic_count: i64 = self.conn.query_row(
            "SELECT
               (SELECT COUNT(*) FROM diagnostics
                 WHERE file_id=?1 AND source_tag='file' AND severity IN ('warning','error')) +
               (SELECT COUNT(*) FROM diagnostics
                 WHERE file_id=?1 AND source_tag='metadata' AND severity IN ('warning','error')
                   AND code NOT IN ('invalid_formula')
                   AND code NOT LIKE 'formula_%'
                   AND code NOT LIKE 'derive_%'
                   AND code NOT LIKE 'transition_guard%')",
            [&file_id],
            |row| row.get(0),
        )?;
        let excluded_shape_count = if context.exclude_shape_diagnostics {
            self.conn.query_row(
                "SELECT COUNT(*) FROM diagnostics
                 WHERE file_id=?1 AND source_tag='metadata' AND severity IN ('warning','error')
                   AND code LIKE 'shape_%'",
                [&file_id],
                |row| row.get::<_, i64>(0),
            )?
        } else {
            0
        };
        let diagnostic_count = diagnostic_count.saturating_sub(excluded_shape_count)
            + context
                .metrics
                .relations
                .diagnostics
                .get(note)
                .map_or(0, |diagnostics| diagnostics.len() as i64);
        data.metrics.insert(
            "diagnostic_count".into(),
            FormulaValue::Number(diagnostic_count as f64),
        );

        let structural_ids = if let Some(block_id) = block_id {
            let mut stmt = self.conn.prepare_cached(
                "SELECT block_id FROM blocks WHERE parent_id=?1 ORDER BY ordinal",
            )?;
            stmt.query_map([block_id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            let mut stmt = self.conn.prepare_cached(
                "SELECT block_id FROM blocks WHERE file_id=?1 AND parent_id IS NULL ORDER BY ordinal",
            )?;
            stmt.query_map([&file_id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for child in structural_ids {
            data.collections
                .structural_children
                .push(self.formula_candidate_for_block(&child)?);
        }
        data.metrics.insert(
            "structural_child_count".into(),
            FormulaValue::Number(data.collections.structural_children.len() as f64),
        );

        for predicate in &context.metrics.relations.declared_predicates {
            let incoming = context
                .metrics
                .relations
                .edges
                .iter()
                .filter(|edge| edge.predicate == *predicate && edge.target == note)
                .map(|edge| edge.source.clone())
                .collect::<BTreeSet<_>>();
            let outgoing = context
                .metrics
                .relations
                .edges
                .iter()
                .filter(|edge| edge.predicate == *predicate && edge.source == note)
                .map(|edge| edge.target.clone())
                .collect::<BTreeSet<_>>();
            let incoming_candidates =
                self.formula_candidates_for_notes(&incoming.iter().cloned().collect::<Vec<_>>())?;
            let outgoing_candidates =
                self.formula_candidates_for_notes(&outgoing.iter().cloned().collect::<Vec<_>>())?;
            data.collections
                .incoming
                .insert(predicate.clone(), incoming_candidates);
            data.collections
                .outgoing
                .insert(predicate.clone(), outgoing_candidates);
        }
        let children_predicate: Option<String> = self
            .conn
            .query_row(
                "SELECT children_predicate FROM schema_bindings WHERE file_id=?1",
                [&file_id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        data.collections.relational_children = children_predicate
            .and_then(|predicate| data.collections.incoming.get(&predicate).cloned());

        let task_ids = if let Some(block_id) = block_id {
            let mut stmt = self.conn.prepare_cached(
                "SELECT t.block_id FROM tasks t JOIN block_ancestry a ON a.block_id=t.block_id
                 WHERE a.ancestor_id=?1 AND t.counts=1 ORDER BY t.block_id",
            )?;
            stmt.query_map([block_id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            let mut stmt = self.conn.prepare_cached(
                "SELECT t.block_id FROM tasks t JOIN blocks b ON b.block_id=t.block_id
                 WHERE b.file_id=?1 AND t.counts=1 ORDER BY b.ordinal",
            )?;
            stmt.query_map([&file_id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for task in task_ids {
            data.collections
                .tasks
                .push(self.formula_candidate_for_task(&task)?);
        }
        data.metrics.insert(
            "task_count".into(),
            FormulaValue::Number(data.collections.tasks.len() as f64),
        );
        let completed = data
            .collections
            .tasks
            .iter()
            .filter(|task| task.task_complete == Some(true))
            .count();
        data.metrics.insert(
            "completed_task_count".into(),
            FormulaValue::Number(completed as f64),
        );
        if !data.collections.tasks.is_empty() {
            data.metrics.insert(
                "task_progress".into(),
                FormulaValue::Number(completed as f64 / data.collections.tasks.len() as f64),
            );
        }
        for predicate in &context.metrics.relations.declared_predicates {
            let ancestors = context
                .metrics
                .relations
                .ancestors
                .get(&(predicate.clone(), note.to_string()))
                .cloned()
                .unwrap_or_default();
            let descendants = context
                .metrics
                .relations
                .descendants
                .get(&(predicate.clone(), note.to_string()))
                .cloned()
                .unwrap_or_default();
            let related = context
                .metrics
                .relations
                .related
                .get(&(predicate.clone(), note.to_string()))
                .cloned()
                .unwrap_or_default();
            data.collections.ancestors.insert(
                predicate.clone(),
                self.formula_candidates_for_notes(&ancestors)?,
            );
            data.collections.descendants.insert(
                predicate.clone(),
                self.formula_candidates_for_notes(&descendants)?,
            );
            data.collections.related.insert(
                predicate.clone(),
                self.formula_candidates_for_notes(&related)?,
            );
        }
        if let Some(children) = &data.collections.relational_children {
            data.metrics.insert(
                "relational_child_count".into(),
                FormulaValue::Number(children.len() as f64),
            );
        }

        let fields = self.schema_formulas(file_id)?;
        let mut programs = roots.to_vec();
        let mut read = BTreeSet::new();
        let mut next = 0;
        while next < programs.len() {
            for key in programs[next].referenced_properties() {
                if let Some(program) = fields.get(&key)
                    && read.insert(key)
                {
                    programs.push(program.clone());
                }
            }
            next += 1;
        }
        let nearest_references = programs
            .iter()
            .flat_map(|program| program.relation_references().nearest_properties)
            .collect::<BTreeSet<_>>();
        self.populate_nearest(vault, note, &nearest_references, &mut data, context)?;

        let mut filters = Vec::<(Collection, Vec<FormulaProgram>)>::new();
        for (collection, filter) in programs.iter().flat_map(FormulaProgram::collection_filters) {
            match filters.iter_mut().find(|(known, _)| *known == collection) {
                Some((_, known)) => known.push(filter),
                None => filters.push((collection, vec![filter])),
            }
        }
        for (collection, filters) in filters {
            let own_note = matches!(
                collection,
                Collection::StructuralChildren | Collection::Tasks
            )
            .then_some((file_id, note));
            if let Some(candidates) = data.collections.candidates_mut(&collection) {
                self.resolve_candidates(vault, candidates, own_note, &filters, context)?;
            }
        }
        Ok(data)
    }

    /// Gives the candidates of one collection what its `where` filters read, as each one's
    /// own effective values: derived values, its formula fields, and, when a filter asks,
    /// its metrics and collections. `own_note` is set for blocks of the current note.
    pub(super) fn resolve_candidates(
        &self,
        vault: &Vault,
        candidates: &mut [FormulaCandidate],
        own_note: Option<(&str, &str)>,
        filters: &[FormulaProgram],
        context: &mut DerivationContext<'_>,
    ) -> Result<()> {
        let keys = filters
            .iter()
            .flat_map(FormulaProgram::referenced_properties)
            .collect::<BTreeSet<_>>();
        let deep = filters.iter().any(FormulaProgram::needs_entity_data);
        // Over the scan limit the cell is null whatever the candidates hold.
        if candidates.len() > crate::formula::MAX_CELL_SCAN || (keys.is_empty() && !deep) {
            return Ok(());
        }
        for candidate in candidates {
            if candidate.blocked.is_none() {
                self.resolve_candidate(vault, candidate, own_note, &keys, deep, filters, context)?;
            }
            // The filter is null from the first candidate it cannot read.
            if candidate.blocked.is_some() {
                break;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_candidate(
        &self,
        vault: &Vault,
        candidate: &mut FormulaCandidate,
        own_note: Option<(&str, &str)>,
        keys: &BTreeSet<String>,
        deep: bool,
        filters: &[FormulaProgram],
        context: &mut DerivationContext<'_>,
    ) -> Result<()> {
        let (file_id, note, block_id) = match own_note {
            Some((file_id, note)) => (
                file_id.to_string(),
                note.to_string(),
                Some(candidate.entity_id.clone()),
            ),
            None => {
                let note = candidate.entity_id.clone();
                let file_id = self.conn.query_row(
                    "SELECT file_id FROM files WHERE path=?1",
                    [&note],
                    |row| row.get::<_, String>(0),
                )?;
                (file_id, note, None)
            }
        };
        let block_id = block_id.as_deref();
        let fields = self.schema_formulas(&file_id)?;
        let mut needed = keys.clone();
        let registry = context.registry.producing(&mut needed, &fields);
        let mut properties = match block_id {
            Some(block_id) => self.effective_properties(block_id)?,
            None => {
                let mut properties = self.note_properties(&file_id)?;
                self.add_virtual_relation_properties(
                    &note,
                    &context.metrics.relations,
                    &mut properties,
                );
                properties
            }
        };
        let no_formula_keys = BTreeSet::new();
        self.add_derived_properties_for_formula_keys(
            vault,
            &file_id,
            &note,
            block_id,
            &mut properties,
            Some(&no_formula_keys),
            DerivationContext {
                registry: &registry,
                request: context.request,
                metrics: context.metrics,
                guard: &mut *context.guard,
                exclude_shape_diagnostics: context.exclude_shape_diagnostics,
                known_properties: context.known_properties,
            },
        )?;
        // A rule stopped by a limit or a cycle leaves its key unknown, not empty.
        for property in properties
            .iter()
            .filter(|property| keys.contains(&property.key))
        {
            if let Some(problem) = property.diagnostics.iter().find(|diagnostic| {
                diagnostic
                    .code
                    .strip_prefix("derive_")
                    .is_some_and(crate::formula::stops_rollup)
            }) {
                candidate.failed.insert(
                    property.key.clone(),
                    crate::formula::FormulaDiagnostic {
                        code: problem.code["derive_".len()..].into(),
                        message: problem.message.clone(),
                        severity: FormulaSeverity::Warning,
                    },
                );
            }
        }
        for key in keys.iter().filter(|key| fields.contains_key(*key)) {
            let (value, problem) = self.formula_property_value(
                vault,
                &file_id,
                &note,
                block_id,
                key,
                &properties,
                context,
            )?;
            if let Some(problem) = problem {
                candidate.failed.insert(key.clone(), problem);
            }
            if let Some(value) = value {
                merge_formula_property(&mut properties, value);
            }
        }
        candidate.properties = formula_properties(&properties);
        if deep {
            let data = self.formula_data(
                vault,
                &file_id,
                &note,
                block_id,
                &properties,
                filters,
                context,
            )?;
            candidate.metrics = data.metrics;
            candidate.collections = data.collections;
        }
        Ok(())
    }

    pub(super) fn populate_nearest(
        &self,
        vault: &Vault,
        note: &str,
        references: &BTreeSet<(String, String)>,
        data: &mut FormulaData,
        context: &mut DerivationContext<'_>,
    ) -> Result<()> {
        for (predicate, key) in references {
            if !context
                .metrics
                .relations
                .declared_predicates
                .contains(predicate)
            {
                continue;
            }
            let visit = (note.to_string(), key.to_lowercase());
            let candidates = context
                .metrics
                .relations
                .ancestor_depths
                .get(&(predicate.clone(), note.to_string()))
                .cloned()
                .unwrap_or_default();
            let mut result = crate::formula::FormulaNearest::default();
            if !context.guard.stack.insert(visit.clone()) {
                result.cycle = true;
                data.collections
                    .nearest
                    .insert((predicate.clone(), key.clone()), result);
                continue;
            }
            if candidates.len() > 10_000 {
                result.scan_limited = true;
                result.candidate_count = candidates.len();
                context.guard.stack.remove(&visit);
                data.collections
                    .nearest
                    .insert((predicate.clone(), key.clone()), result);
                continue;
            }
            let mut by_depth = BTreeMap::<u8, Vec<String>>::new();
            for (depth, candidate) in candidates {
                by_depth.entry(depth).or_default().push(candidate);
            }
            let mut note_properties = HashMap::<String, Vec<EffectiveProperty>>::new();
            'distances: for paths in by_depth.values_mut() {
                paths.sort();
                let mut found = Vec::<(String, FormulaValue)>::new();
                for path in paths {
                    if !note_properties.contains_key(path) {
                        let file_id: Option<String> = self
                            .conn
                            .query_row(
                                "SELECT file_id FROM files WHERE path=?1",
                                [path.as_str()],
                                |row| row.get(0),
                            )
                            .optional()?;
                        let mut properties = match &file_id {
                            Some(file_id) => self.note_properties(file_id)?,
                            None => Vec::new(),
                        };
                        if file_id.is_none() {
                            result.skipped_notes.push(path.clone());
                        }
                        if let Some(file_id) = file_id {
                            self.add_virtual_relation_properties(
                                path,
                                &context.metrics.relations,
                                &mut properties,
                            );
                            self.add_relation_diagnostics(
                                path,
                                &context.metrics.relations,
                                &mut properties,
                            );
                            let no_formula_keys = BTreeSet::new();
                            self.add_derived_properties_for_formula_keys(
                                vault,
                                &file_id,
                                path,
                                None,
                                &mut properties,
                                Some(&no_formula_keys),
                                DerivationContext {
                                    registry: context.registry,
                                    request: context.request,
                                    metrics: context.metrics,
                                    guard: &mut *context.guard,
                                    exclude_shape_diagnostics: context.exclude_shape_diagnostics,
                                    known_properties: context.known_properties,
                                },
                            )?;
                            let (formula_value, problem) = self.formula_property_value(
                                vault,
                                &file_id,
                                path,
                                None,
                                key,
                                &properties,
                                context,
                            )?;
                            if let Some(problem) = problem {
                                result.cycle |= problem.code.ends_with("cycle");
                                result.scan_limited |= problem.code == "scan_limit";
                            }
                            if let Some(formula_value) = formula_value {
                                merge_formula_property(&mut properties, formula_value);
                            }
                        }
                        note_properties.insert(path.clone(), properties);
                    }
                    if let Some(property) = note_properties[path]
                        .iter()
                        .find(|property| property.key.eq_ignore_ascii_case(key))
                    {
                        if property.conflicted {
                            result.conflicted_notes.push(path.clone());
                            continue;
                        }
                        if property.origin != PropertyOrigin::Default
                            && let Some(value) = &property.value
                            && !value.is_null()
                        {
                            found.push((path.clone(), FormulaValue::from_json(value)));
                        }
                    }
                }
                if found.is_empty() {
                    continue;
                }
                let first_value = found[0].1.clone();
                if found.iter().any(|(_, value)| *value != first_value) {
                    result.conflict_notes = found.into_iter().map(|(path, _)| path).collect();
                } else {
                    result.value = Some(first_value);
                }
                break 'distances;
            }
            data.collections
                .nearest
                .insert((predicate.clone(), key.clone()), result);
            context.guard.stack.remove(&visit);
        }
        Ok(())
    }

    /// One formula field of a note or block that is not the row being evaluated.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn formula_property_value(
        &self,
        vault: &Vault,
        file_id: &str,
        note: &str,
        block_id: Option<&str>,
        key: &str,
        properties: &[EffectiveProperty],
        context: &mut DerivationContext<'_>,
    ) -> Result<CandidateFormula> {
        let fields = self.schema_formulas(file_id)?;
        let Some((key, program)) = fields
            .iter()
            .find(|(field, _)| field.eq_ignore_ascii_case(key))
        else {
            return Ok((None, None));
        };
        let entity = block_id.unwrap_or(note);
        let visit = (entity.to_string(), format!("formula:{key}"));
        if let Some(known) = context.guard.formulas.get(&visit) {
            return Ok(known.clone());
        }
        if context.guard.depth >= crate::formula::MAX_DEPTH {
            return Ok((
                None,
                candidate_problem(
                    "formula_depth",
                    "formula evaluation exceeded depth 16".into(),
                ),
            ));
        }
        if !context.guard.stack.insert(visit.clone()) {
            return Ok((
                None,
                candidate_problem(
                    "formula_cycle",
                    format!("recursive formula at {entity}.{key}"),
                ),
            ));
        }
        context.guard.depth += 1;
        let data = self.formula_data(
            vault,
            file_id,
            note,
            block_id,
            properties,
            std::slice::from_ref(program),
            context,
        )?;
        let mut engine = FormulaEngine::default();
        for (formula_key, formula_program) in &fields {
            engine.insert_program(formula_key.clone(), formula_program.clone());
        }
        let result = engine.evaluate(key, &data)?;
        context.guard.depth -= 1;
        context.guard.stack.remove(&visit);
        let problem = result
            .diagnostics
            .iter()
            .find(|diagnostic| crate::formula::stops_rollup(&diagnostic.code));
        let value = formula_value_as_json(&result.value)
            .filter(|value| !value.is_null())
            .map(|value| EffectiveProperty {
                key: key.clone(),
                value_type: crate::metadata::property_type(&value),
                value: Some(value),
                source: Some("formula".into()),
                source_block_id: None,
                origin: PropertyOrigin::Virtual,
                axis: None,
                inheritance_depth: 0,
                conflicted: false,
                conflict_kind: None,
                diagnostics: Vec::new(),
            });
        let outcome = (value, problem.cloned());
        // Depth stops are kept too: a null with a reason is safe, and re-walking a dense
        // cycle from every path would not finish.
        context.guard.formulas.insert(visit, outcome.clone());
        Ok(outcome)
    }

    pub(super) fn add_derived_properties(
        &self,
        vault: &Vault,
        file_id: &str,
        note: &str,
        block_id: Option<&str>,
        properties: &mut Vec<EffectiveProperty>,
        context: DerivationContext<'_>,
    ) -> Result<()> {
        self.add_derived_properties_for_formula_keys(
            vault, file_id, note, block_id, properties, None, context,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn add_derived_properties_for_formula_keys(
        &self,
        vault: &Vault,
        file_id: &str,
        note: &str,
        block_id: Option<&str>,
        properties: &mut Vec<EffectiveProperty>,
        formula_keys: Option<&BTreeSet<String>>,
        context: DerivationContext<'_>,
    ) -> Result<()> {
        let all_formulas = self.schema_formulas(file_id)?;
        let formulas = all_formulas
            .iter()
            .filter(|(key, _)| {
                formula_keys.is_none_or(|keys| {
                    keys.iter()
                        .any(|candidate| candidate.eq_ignore_ascii_case(key))
                })
            })
            .map(|(key, program)| (key.clone(), program.clone()))
            .collect::<BTreeMap<_, _>>();
        if formulas.is_empty() && context.registry.evaluation_order.is_empty() {
            return Ok(());
        }
        let mut engine = FormulaEngine::default();
        for (key, program) in &all_formulas {
            engine.insert_program(key.clone(), program.clone());
        }

        let mut context = context;
        let mut roots = context
            .registry
            .evaluation_order
            .iter()
            .filter_map(|index| FormulaProgram::compile(&context.registry.rules[*index].when).ok())
            .collect::<Vec<_>>();
        roots.extend(formulas.values().cloned());
        let mut data = self.formula_data(
            vault,
            file_id,
            note,
            block_id,
            properties,
            &roots,
            &mut context,
        )?;
        for index in &context.registry.evaluation_order {
            let rule = &context.registry.rules[*index];
            if let Some(known_properties) = context.known_properties {
                let unknown = rule.unknown_property_keys(known_properties);
                if !unknown.is_empty() {
                    let Some((key, value)) = rule.set.first_key_value() else {
                        continue;
                    };
                    let source = format!("rule:{}", rule.id);
                    let diagnostic = crate::metadata::MetadataDiagnostic {
                        code: "derive_unknown_property".into(),
                        message: format!(
                            "Rule '{}' ({} line {}) did not apply: unknown property key(s): {}",
                            rule.id,
                            rule.path,
                            rule.line,
                            unknown.join(", ")
                        ),
                        block_id: block_id.map(str::to_string),
                        span: None,
                        source: Some(source.clone()),
                        severity: Some(crate::metadata::DiagnosticSeverity::Warning),
                    };
                    if let Some(existing) = properties
                        .iter_mut()
                        .find(|property| property.key.eq_ignore_ascii_case(key))
                    {
                        if !existing.diagnostics.iter().any(|current| {
                            current.code == diagnostic.code && current.source == diagnostic.source
                        }) {
                            existing.diagnostics.push(diagnostic);
                        }
                    } else {
                        properties.push(EffectiveProperty {
                            key: key.clone(),
                            value_type: crate::metadata::property_type(value),
                            value: None,
                            source: Some(source),
                            source_block_id: block_id.map(str::to_string),
                            origin: PropertyOrigin::Virtual,
                            axis: None,
                            inheritance_depth: 0,
                            conflicted: false,
                            conflict_kind: None,
                            diagnostics: vec![diagnostic],
                        });
                    }
                    continue;
                }
            }
            let condition_id = format!("__derive_when_{}", rule.id);
            if engine.insert(condition_id.clone(), &rule.when).is_err() {
                continue;
            }
            let condition = engine.evaluate(&condition_id, &data);
            let Ok(mut condition) = condition else {
                continue;
            };
            condition
                .diagnostics
                .retain(|diagnostic| diagnostic.severity != FormulaSeverity::Info);
            match condition.value {
                FormulaValue::Bool(true) => {
                    for (key, value) in &rule.set {
                        let existing = properties
                            .iter_mut()
                            .find(|property| property.key.eq_ignore_ascii_case(key));
                        if let Some(existing) = existing {
                            if matches!(existing.origin, PropertyOrigin::Default) {
                                existing.value_type = crate::metadata::property_type(value);
                                existing.value = Some(value.clone());
                                existing.source = Some(format!("rule:{}", rule.id));
                                existing.origin = PropertyOrigin::Virtual;
                                existing.conflicted = false;
                                existing.diagnostics.clear();
                            } else if !matches!(existing.origin, PropertyOrigin::Virtual)
                                // Only two rules conflict. A relation mirror is projected
                                // from written links, so it wins like an authored value.
                                || !existing
                                    .source
                                    .as_deref()
                                    .is_some_and(|source| source.starts_with("rule:"))
                            {
                                if !existing.conflicted && existing.value.is_some() {
                                    existing.diagnostics.push(
                                        crate::metadata::MetadataDiagnostic {
                                            code: "derived_authored_wins".into(),
                                            message: format!(
                                                "Rule '{}' has a value for '{key}', but the authored value takes precedence.",
                                                rule.id
                                            ),
                                            block_id: existing.source_block_id.clone(),
                                            span: None,
                                            source: Some(format!("rule:{}", rule.id)),
                                            severity: Some(
                                                crate::metadata::DiagnosticSeverity::Info,
                                            ),
                                        },
                                    );
                                }
                            } else if existing.value.as_ref() != Some(value) {
                                existing.value = None;
                                existing.conflicted = true;
                                existing.diagnostics.push(crate::metadata::MetadataDiagnostic {
                                    code: "derived_conflict".into(),
                                    message: format!(
                                        "More than one derivation produces a different value for '{key}'."
                                    ),
                                    block_id: existing.source_block_id.clone(),
                                    span: None,
                                    source: existing.source.clone(),
                                    severity: Some(crate::metadata::DiagnosticSeverity::Error),
                                });
                            }
                        } else {
                            properties.push(EffectiveProperty {
                                key: key.clone(),
                                value_type: crate::metadata::property_type(value),
                                value: Some(value.clone()),
                                source: Some(format!("rule:{}", rule.id)),
                                source_block_id: None,
                                origin: PropertyOrigin::Virtual,
                                axis: None,
                                inheritance_depth: 0,
                                conflicted: false,
                                conflict_kind: None,
                                diagnostics: Vec::new(),
                            });
                        }
                        let derived_value = properties
                            .iter()
                            .find(|property| property.key.eq_ignore_ascii_case(key))
                            .and_then(|property| property.value.as_ref())
                            .map(FormulaValue::from_json)
                            .unwrap_or(FormulaValue::Null);
                        data.properties.insert(key.clone(), derived_value);
                        if properties.iter().any(|property| {
                            property.key.eq_ignore_ascii_case(key)
                                && property
                                    .diagnostics
                                    .iter()
                                    .any(|diagnostic| diagnostic.code == "derived_conflict")
                        }) {
                            let normalized = key.to_lowercase();
                            data.formula_conflicts.insert(normalized.clone());
                            data.formula_blocked.insert(normalized);
                        }
                    }
                }
                FormulaValue::Null if !condition.diagnostics.is_empty() => {
                    for key in rule.set.keys() {
                        if let Some(existing) = properties
                            .iter_mut()
                            .find(|property| property.key.eq_ignore_ascii_case(key))
                        {
                            existing
                                .diagnostics
                                .extend(condition.diagnostics.iter().map(|diagnostic| {
                                    crate::metadata::MetadataDiagnostic {
                                        code: format!("derive_{}", diagnostic.code),
                                        message: format!(
                                            "Rule '{}' could not be evaluated: {}",
                                            rule.id, diagnostic.message
                                        ),
                                        block_id: existing.source_block_id.clone(),
                                        span: None,
                                        source: Some(format!("rule:{}", rule.id)),
                                        severity: Some(
                                            crate::metadata::DiagnosticSeverity::Warning,
                                        ),
                                    }
                                }));
                        } else {
                            properties.push(EffectiveProperty {
                                key: key.clone(),
                                value_type: PropertyType::Text,
                                value: None,
                                source: Some(format!("rule:{}", rule.id)),
                                source_block_id: None,
                                origin: PropertyOrigin::Virtual,
                                axis: None,
                                inheritance_depth: 0,
                                conflicted: false,
                                conflict_kind: None,
                                diagnostics: condition
                                    .diagnostics
                                    .iter()
                                    .map(|diagnostic| crate::metadata::MetadataDiagnostic {
                                        code: format!("derive_{}", diagnostic.code),
                                        message: format!(
                                            "Rule '{}' could not be evaluated: {}",
                                            rule.id, diagnostic.message
                                        ),
                                        block_id: None,
                                        span: None,
                                        source: Some(format!("rule:{}", rule.id)),
                                        severity: Some(
                                            crate::metadata::DiagnosticSeverity::Warning,
                                        ),
                                    })
                                    .collect(),
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        // Resolve formula dependencies before readers so they see a formula/rule conflict.
        let mut dependency_counts = BTreeMap::new();
        let mut formula_readers = BTreeMap::<String, Vec<String>>::new();
        for (key, program) in &formulas {
            let dependencies = program
                .referenced_properties()
                .into_iter()
                .filter(|dependency| formulas.contains_key(dependency))
                .collect::<BTreeSet<_>>();
            dependency_counts.insert(key.clone(), dependencies.len());
            for dependency in dependencies {
                formula_readers
                    .entry(dependency)
                    .or_default()
                    .push(key.clone());
            }
        }
        let mut ready = dependency_counts
            .iter()
            .filter_map(|(key, count)| (*count == 0).then_some(key.clone()))
            .collect::<BTreeSet<_>>();
        let mut formula_order = Vec::with_capacity(formulas.len());
        while let Some(key) = ready.pop_first() {
            if let Some(readers) = formula_readers.get(&key) {
                for reader in readers {
                    let count = dependency_counts
                        .get_mut(reader)
                        .expect("formula dependency");
                    *count -= 1;
                    if *count == 0 {
                        ready.insert(reader.clone());
                    }
                }
            }
            formula_order.push(key);
        }
        formula_order.extend(
            dependency_counts
                .into_iter()
                .filter_map(|(key, count)| (count > 0).then_some(key)),
        );
        for key in formula_order {
            let normalized = key.to_lowercase();
            if let Some(existing) = properties
                .iter_mut()
                .find(|property| property.key.eq_ignore_ascii_case(&key))
            {
                if data.formula_overrides.contains(&normalized) {
                    let diagnostic = crate::metadata::MetadataDiagnostic {
                        code: "derived_authored_wins".into(),
                        message: format!(
                            "Formula field '{key}' was not evaluated because an authored or app value takes precedence."
                        ),
                        block_id: existing.source_block_id.clone(),
                        span: None,
                        source: Some("formula".into()),
                        severity: Some(crate::metadata::DiagnosticSeverity::Info),
                    };
                    if !existing.diagnostics.iter().any(|current| {
                        current.code == diagnostic.code && current.source == diagnostic.source
                    }) {
                        existing.diagnostics.push(diagnostic);
                    }
                    continue;
                }
                if existing.conflicted
                    || existing
                        .value
                        .as_ref()
                        .and_then(Value::as_str)
                        .is_some_and(|value| value == "!unset")
                {
                    continue;
                }
            }
            let result = engine.evaluate(&key, &data)?;
            let Some(value) = formula_value_as_json(&result.value).filter(|value| !value.is_null())
            else {
                continue;
            };
            let formula = EffectiveProperty {
                key: key.clone(),
                value_type: crate::metadata::property_type(&value),
                value: Some(value.clone()),
                source: Some("formula".into()),
                source_block_id: None,
                origin: PropertyOrigin::Virtual,
                axis: None,
                inheritance_depth: 0,
                conflicted: false,
                conflict_kind: None,
                diagnostics: Vec::new(),
            };
            merge_formula_property(properties, formula);
            let effective = properties
                .iter()
                .find(|property| property.key.eq_ignore_ascii_case(&key))
                .expect("merged formula property");
            if effective.conflicted {
                data.formula_conflicts.insert(normalized.clone());
                data.formula_blocked.insert(normalized.clone());
            }
            data.properties.insert(
                key,
                effective
                    .value
                    .as_ref()
                    .map(FormulaValue::from_json)
                    .unwrap_or(FormulaValue::Null),
            );
        }
        Ok(())
    }

    pub(super) fn formula_candidates_for_notes(
        &self,
        paths: &[String],
    ) -> Result<Vec<FormulaCandidate>> {
        paths
            .iter()
            .map(|path| self.formula_candidate_for_note(path))
            .collect()
    }

    pub(super) fn formula_candidate_for_note(&self, path: &str) -> Result<FormulaCandidate> {
        let file_id: Option<String> = self
            .conn
            .query_row("SELECT file_id FROM files WHERE path=?1", [path], |row| {
                row.get(0)
            })
            .optional()?;
        // A linked note can be evicted or unreadable and so have no index rows.
        let Some(file_id) = file_id else {
            return Ok(FormulaCandidate {
                entity_id: path.to_string(),
                blocked: Some(crate::formula::FormulaDiagnostic {
                    code: "candidate_unavailable".into(),
                    message: format!("'{path}' is linked but not available to read."),
                    severity: FormulaSeverity::Warning,
                }),
                ..FormulaCandidate::default()
            });
        };
        let properties = self.note_properties(&file_id)?;
        Ok(FormulaCandidate {
            entity_id: path.to_string(),
            properties: formula_properties(&properties),
            metrics: BTreeMap::new(),
            collections: FormulaCollections::default(),
            task_complete: None,
            blocked: None,
            failed: BTreeMap::new(),
        })
    }

    pub(super) fn formula_candidate_for_block(&self, block_id: &str) -> Result<FormulaCandidate> {
        let properties = self.effective_properties(block_id)?;
        Ok(FormulaCandidate {
            entity_id: block_id.to_string(),
            properties: formula_properties(&properties),
            metrics: BTreeMap::new(),
            collections: FormulaCollections::default(),
            task_complete: None,
            blocked: None,
            failed: BTreeMap::new(),
        })
    }

    pub(super) fn formula_candidate_for_task(&self, block_id: &str) -> Result<FormulaCandidate> {
        let mut candidate = self.formula_candidate_for_block(block_id)?;
        let (done, counts): (bool, bool) = self.conn.query_row(
            "SELECT done,counts FROM tasks WHERE block_id=?1",
            [block_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        candidate.task_complete = Some(done && counts);
        Ok(candidate)
    }

    /// The compiled formula fields of one note. One that does not compile is left out;
    /// its own diagnostic reports it.
    pub(super) fn schema_formulas(
        &self,
        file_id: &str,
    ) -> Result<BTreeMap<String, FormulaProgram>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT key,formula FROM field_rules WHERE file_id=?1 AND formula IS NOT NULL",
        )?;
        let rows = stmt.query_map([&file_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut programs = BTreeMap::new();
        for row in rows {
            let (key, source) = row?;
            if let Ok(program) = FormulaProgram::compile(&source) {
                programs.insert(key, program);
            }
        }
        Ok(programs)
    }

    /// The schema formulas of one note, so a rule's `property("x")` reads a formula field.
    pub(super) fn schema_formula_engine(&self, file_id: &str) -> Result<FormulaEngine> {
        let mut engine = FormulaEngine::default();
        for (key, program) in self.schema_formulas(file_id)? {
            engine.insert_program(key, program);
        }
        Ok(engine)
    }

    pub(super) fn evaluate_formulas(
        &self,
        file_id: &str,
        formula_ids: &[String],
        data: &FormulaData,
    ) -> Result<BTreeMap<String, crate::formula::FormulaResult>> {
        let mut engine = FormulaEngine::default();
        let mut compile_errors = HashMap::new();
        let mut diagnosed_formulas = HashSet::new();
        let mut unavailable_formula_names = HashSet::new();
        {
            let mut stmt = self.conn.prepare_cached(
                "SELECT key FROM diagnostics
                 WHERE file_id=?1 AND source_tag='metadata' AND code='invalid_formula' AND key IS NOT NULL",
            )?;
            diagnosed_formulas.extend(
                stmt.query_map([&file_id], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?,
            );
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT key,formula FROM field_rules WHERE file_id=?1 AND formula IS NOT NULL",
        )?;
        let rows = stmt.query_map([&file_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (key, source) = row?;
            if let Err(error) = engine.insert(key.clone(), &source) {
                let message = error.to_string();
                if crate::formula::unknown_metric_name(&error).is_some() {
                    unavailable_formula_names.insert(key);
                } else if !diagnosed_formulas.contains(&key) {
                    compile_errors.insert(key, message);
                }
            }
        }
        drop(stmt);
        let mut results = BTreeMap::new();
        for formula_id in formula_ids {
            let result = if diagnosed_formulas.contains(formula_id)
                || unavailable_formula_names.contains(formula_id)
            {
                crate::formula::FormulaResult {
                    value: FormulaValue::Null,
                    diagnostics: Vec::new(),
                }
            } else if let Some(message) = compile_errors.get(formula_id) {
                crate::formula::FormulaResult {
                    value: FormulaValue::Null,
                    diagnostics: vec![crate::formula::FormulaDiagnostic {
                        code: "invalid_formula".into(),
                        message: message.clone(),
                        severity: FormulaSeverity::Warning,
                    }],
                }
            } else if !engine.contains(formula_id) {
                crate::formula::FormulaResult {
                    value: FormulaValue::Null,
                    diagnostics: vec![crate::formula::FormulaDiagnostic {
                        code: "unknown_formula".into(),
                        message: format!(
                            "No formula named '{formula_id}' is defined for this note."
                        ),
                        severity: FormulaSeverity::Warning,
                    }],
                }
            } else {
                let mut result = engine.evaluate_property(formula_id, data);
                // A limit names the row and formula that hit it (D134).
                for diagnostic in &mut result.diagnostics {
                    if matches!(diagnostic.code.as_str(), "scan_limit" | "formula_depth") {
                        diagnostic.message = format!(
                            "{} (formula '{formula_id}' on '{}')",
                            diagnostic.message, data.entity_id
                        );
                    }
                }
                result
            };
            results.insert(formula_id.clone(), result);
        }
        Ok(results)
    }
}

/// The shape rules one predicate declares over its stored edges: irreflexive, asymmetric and
/// the cycle policy. Every finding is a non-blocking diagnostic on the edge's own span.
fn check_relation_shape(
    result: &mut RelationMetrics,
    predicate: &str,
    definition: &crate::predicates::PredicateDefinition,
    edges: &[RelationEdge],
) {
    use crate::metadata::DiagnosticSeverity;
    use crate::predicates::CyclePolicy;

    if definition.irreflexive {
        for edge in edges {
            if edge.target.as_deref() == Some(edge.source.as_str()) {
                push_relation_diagnostic(
                    result,
                    edge,
                    "relation_irreflexive",
                    format!("Predicate '{predicate}' may not relate a note to itself."),
                );
            }
        }
    }
    if definition.asymmetric {
        let pairs = edges
            .iter()
            .filter_map(|edge| Some((edge.source.as_str(), edge.target.as_deref()?)))
            .collect::<HashSet<_>>();
        for edge in edges {
            if let Some(target) = edge.target.as_deref()
                && pairs.contains(&(target, edge.source.as_str()))
            {
                push_relation_diagnostic(
                    result,
                    edge,
                    "relation_asymmetric",
                    format!("Predicate '{predicate}' is asymmetric, but the reverse edge exists."),
                );
            }
        }
    }
    // A symmetric predicate is a cycle by definition.
    if definition.cycle_policy == CyclePolicy::Ignore || definition.symmetric {
        return;
    }
    let severity = match definition.cycle_policy {
        CyclePolicy::Error => DiagnosticSeverity::Error,
        _ => DiagnosticSeverity::Warning,
    };
    let mut adjacency = HashMap::<String, HashSet<String>>::new();
    for edge in edges {
        if let Some(target) = &edge.target {
            adjacency
                .entry(edge.source.clone())
                .or_default()
                .insert(target.clone());
        }
    }
    for edge in edges {
        if let Some(target) = edge.target.as_deref()
            && relation_reaches(&adjacency, target, &edge.source)
        {
            push_relation_diagnostic_with_severity(
                result,
                edge,
                "relation_cycle",
                format!("Predicate '{predicate}' contains a cycle."),
                Some(severity),
            );
        }
    }
}

/// `disjoint_with`: two predicates that may not hold between the same pair in the same
/// direction. The relation is symmetric, so a pair declared from both sides is checked once.
fn check_disjoint_predicates(
    result: &mut RelationMetrics,
    predicates: &crate::predicates::PredicateRegistry,
    by_predicate: &HashMap<String, Vec<RelationEdge>>,
) {
    let mut checked = HashSet::<(&str, &str)>::new();
    for (predicate, definition) in &predicates.definitions {
        for other in &definition.disjoint_with {
            let pair = if predicate <= other {
                (predicate.as_str(), other.as_str())
            } else {
                (other.as_str(), predicate.as_str())
            };
            if !checked.insert(pair) {
                continue;
            }
            let (Some(first), Some(second)) = (by_predicate.get(pair.0), by_predicate.get(pair.1))
            else {
                continue;
            };
            for (edges, own, against) in [(first, pair.0, second), (second, pair.1, first)] {
                let against_name = if own == pair.0 { pair.1 } else { pair.0 };
                let held = against
                    .iter()
                    .filter_map(|edge| Some((edge.source.as_str(), edge.target.as_deref()?)))
                    .collect::<HashSet<_>>();
                for edge in edges {
                    if let Some(target) = edge.target.as_deref()
                        && held.contains(&(edge.source.as_str(), target))
                    {
                        push_relation_diagnostic(
                            result,
                            edge,
                            "relation_disjoint",
                            format!(
                                "Predicate '{own}' is disjoint with '{against_name}', which also relates these notes."
                            ),
                        );
                    }
                }
            }
        }
    }
}
