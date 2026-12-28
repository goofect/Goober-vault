//! IndexReader: block locations, effective properties and the property inspector.

use super::*;

impl<C> IndexReader<C>
where
    C: Deref<Target = Connection>,
{
    /// Current location and source revision for a block in the published index.
    pub fn block_location(&self, block_id: &str) -> Result<Option<BlockLocation>> {
        let row = self
            .conn
            .query_row(
                "SELECT f.path,b.ordinal,b.authored_anchor,f.content_hash FROM blocks b
                 JOIN files f ON f.file_id=b.file_id WHERE b.block_id=?1",
                [block_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, u32>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;
        Ok(
            row.map(|(path, ordinal, anchor, revision_hash)| BlockLocation {
                path,
                ordinal,
                anchor,
                revision_hash,
            }),
        )
    }

    pub fn contains_block_id(&self, block_id: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM blocks WHERE block_id=?1)",
            [block_id],
            |row| row.get(0),
        )?)
    }

    /// Effective values for a block. Override conflicts stop inheritance; combining modes
    /// skip conflicted scopes and report their diagnostics.
    pub fn effective_properties(&self, block_id: &str) -> Result<Vec<EffectiveProperty>> {
        self.resolve_block_properties(block_id, false)
    }

    /// `local_only` answers what the block itself holds for combining fields (D103), since
    /// item edits must index that list and not the combined one.
    pub(super) fn resolve_block_properties(
        &self,
        block_id: &str,
        local_only: bool,
    ) -> Result<Vec<EffectiveProperty>> {
        let target: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT b.file_id,b.block_id FROM block_resolution r
                 JOIN blocks b ON b.block_id=r.block_id WHERE r.ref_id=?1 LIMIT 1",
                [block_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((file_id, canonical_id)) = target else {
            return Ok(Vec::new());
        };

        let IndexedPropertyData {
            mut parents,
            mut properties,
            schema,
            blocks,
            ..
        } = self.indexed_property_data(&file_id)?;
        let mut schema = block_schema(&schema, &blocks, &canonical_id).into_owned();
        if local_only {
            parents.clear();
            schema.fields.retain(|_, field| field.merge != "override");
            properties.retain(|property| {
                property.block_id.as_deref() == Some(canonical_id.as_str())
                    && schema
                        .fields
                        .keys()
                        .any(|key| key.eq_ignore_ascii_case(&property.key))
            });
        }
        let mut resolved =
            resolve_index_effective_properties(Some(&canonical_id), &parents, &properties, &schema);
        if local_only {
            resolved.retain(|property| property.origin != PropertyOrigin::Default);
        }
        self.attach_conflict_kinds(&file_id, &mut resolved)?;
        Ok(resolved)
    }

    /// Fills `conflict_kind` on conflicted properties from the stored rows.
    pub(super) fn attach_conflict_kinds(
        &self,
        file_id: &str,
        properties: &mut [EffectiveProperty],
    ) -> Result<()> {
        if !properties.iter().any(|property| property.conflicted) {
            return Ok(());
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT NULLIF(scope_id,file_id),lower(key),conflict_kind FROM properties
             WHERE file_id=?1 AND conflict=1 ORDER BY prop_id",
        )?;
        let rows = stmt
            .query_map([file_id], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // A merge with no value already says why.
        for property in properties
            .iter_mut()
            .filter(|property| property.conflicted && property.conflict_kind.is_none())
        {
            let key = property.key.to_lowercase();
            property.conflict_kind = rows
                .iter()
                .find(|(block, row_key, _)| *row_key == key && *block == property.source_block_id)
                .or_else(|| rows.iter().find(|(_, row_key, _)| *row_key == key))
                .map(|(_, _, kind)| kind.clone());
        }
        Ok(())
    }

    pub(super) fn indexed_property_data(&self, file_id: &str) -> Result<IndexedPropertyData> {
        let mut parents = HashMap::new();
        let mut stmt = self
            .conn
            .prepare_cached("SELECT block_id,parent_id FROM blocks WHERE file_id=?1")?;
        let rows = stmt.query_map([&file_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?;
        for row in rows {
            let (id, parent) = row?;
            parents.insert(id, parent);
        }
        drop(stmt);

        let mut properties = Vec::new();
        let mut stmt = self.conn.prepare_cached(
            "SELECT NULLIF(scope_id,file_id),key,origin,value_type,value_text,COALESCE(value_num,value_int),value_json,
                    byte_start,byte_end,conflict
             FROM properties WHERE file_id=?1 ORDER BY prop_id",
        )?;
        let mut property_json = HashMap::new();
        let rows = stmt.query_map([&file_id], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                get_number(row, 5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<u32>>(7)?,
                row.get::<_, Option<u32>>(8)?,
                row.get::<_, bool>(9)?,
            ))
        })?;
        for row in rows {
            let (block_id, key, origin, kind, text, number, json, start, end, conflicted) = row?;
            let json_source = (block_id.clone(), key.to_lowercase(), origin.clone());
            let raw_json = json.clone();
            let catalog_unset = origin == "catalog" && json.as_deref() == Some(r#"{"unset":true}"#);
            let origin = match origin.as_str() {
                "frontmatter" => PropertyOrigin::Frontmatter,
                "line" => PropertyOrigin::Line,
                "span" => PropertyOrigin::Span,
                "catalog" => PropertyOrigin::Catalog,
                "virtual" => PropertyOrigin::Virtual,
                _ => continue,
            };
            let value_type = PropertyType::parse(&kind)
                .ok_or_else(|| Error::Catalog(format!("unknown indexed property type '{kind}'")))?;
            let value = if catalog_unset {
                json.as_deref()
                    .and_then(|value| serde_json::from_str(value).ok())
            } else {
                match value_type {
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
            }
            .unwrap_or(Value::Null);
            let span = start
                .zip(end)
                .map(|(start, end)| crate::metadata::ByteSpan { start, end });
            properties.push(ExtractedProperty {
                block_id,
                block_ordinal: None,
                key,
                origin,
                value_type,
                value,
                value_span: span.clone(),
                remove_span: span.unwrap_or(crate::metadata::ByteSpan { start: 0, end: 0 }),
                conflicted,
            });
            property_json.insert(json_source, raw_json);
        }
        drop(stmt);

        let mut schema = ResolvedSchema::default();
        let mut stmt = self.conn.prepare_cached(
            "SELECT key,value_type,object_value,items_json,relation_cardinality,merge_mode,storage,schema_id,default_json,placement,
                    enum_json,minimum,maximum,auto_link,canonicalize_aliases,widget,
                    formula,mirror,disambiguate_json,relation
             FROM field_rules WHERE file_id=?1",
        )?;
        let rows = stmt.query_map([&file_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, Option<f64>>(11)?,
                row.get::<_, Option<f64>>(12)?,
                row.get::<_, bool>(13)?,
                row.get::<_, bool>(14)?,
                row.get::<_, Option<String>>(15)?,
                row.get::<_, Option<String>>(16)?,
                row.get::<_, Option<String>>(17)?,
                row.get::<_, String>(18)?,
                row.get::<_, bool>(19)?,
            ))
        })?;
        for row in rows {
            let (
                key,
                kind,
                inferred_type,
                items_json,
                relation_cardinality,
                merge,
                storage,
                source,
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
            let value_type = PropertyType::parse(&kind)
                .ok_or_else(|| Error::Catalog(format!("unknown indexed property type '{kind}'")))?;
            schema.fields.insert(
                key.clone(),
                FieldSchema {
                    value_type: (!inferred_type).then_some(value_type),
                    items: items_json
                        .as_deref()
                        .map(serde_json::from_str)
                        .transpose()
                        .map_err(|error| Error::Catalog(error.to_string()))?,
                    relation_cardinality: parse_relation_cardinality(relation_cardinality)?,
                    enum_values: serde_json::from_str(&enum_json)
                        .map_err(|error| Error::Catalog(error.to_string()))?,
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
                        .map_err(|error| Error::Catalog(error.to_string()))?,
                    placement,
                    auto_link,
                    canonicalize_aliases,
                    widget,
                    mirror,
                    disambiguate_by: serde_json::from_str(&disambiguate_json)
                        .map_err(|error| Error::Catalog(error.to_string()))?,
                    relation,
                    formula,
                    prompt: false,
                },
            );
            if let Some(source) = source {
                schema.field_sources.insert(key, source);
            }
        }
        let blocks = self
            .conn
            .prepare_cached("SELECT block_id,fields_json FROM block_field_rules WHERE file_id=?1")?
            .query_map([&file_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .map(|row| {
                let (block_id, json) = row?;
                let fields = serde_json::from_str(&json)
                    .map_err(|error| Error::Catalog(error.to_string()))?;
                Ok((block_id, fields))
            })
            .collect::<Result<_>>()?;

        Ok(IndexedPropertyData {
            blocks,
            parents,
            properties,
            schema,
            property_json,
        })
    }

    /// The schema fields and effective values for one selected note scope. With no explicit
    /// target, the deepest block containing `line` is selected, falling back to file scope.
    pub fn property_inspector(
        &self,
        path: &str,
        line: Option<u32>,
        requested_target: Option<crate::metadata::PropertyTarget>,
    ) -> Result<crate::metadata::PropertyInspector> {
        use crate::metadata::{InspectorField, PropertyScope};

        let (file_id, revision) = self
            .conn
            .query_row(
                "SELECT file_id,size,modified,content_hash FROM files WHERE path=?1",
                [path],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        Revision {
                            size: row.get::<_, i64>(1)? as u64,
                            mtime_ms: row.get::<_, Option<i64>>(2)?.map(|value| value as u64),
                            hash: row.get(3)?,
                        },
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| Error::NotANote(path.to_string()))?;

        #[derive(Clone)]
        struct ScopeRow {
            block_id: String,
            parent_id: Option<String>,
            kind: String,
            line_start: u32,
            line_end: u32,
            heading_path: Option<String>,
            ordinal: u32,
        }

        let mut stmt = self.conn.prepare_cached(
            "SELECT block_id,parent_id,kind,line_start,line_end,heading_path,ordinal
             FROM blocks WHERE file_id=?1 ORDER BY ordinal",
        )?;
        let scope_rows = stmt
            .query_map([&file_id], |row| {
                Ok(ScopeRow {
                    block_id: row.get(0)?,
                    parent_id: row.get(1)?,
                    kind: row.get(2)?,
                    line_start: row.get(3)?,
                    line_end: row.get(4)?,
                    heading_path: row.get(5)?,
                    ordinal: row.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let by_id = scope_rows
            .iter()
            .map(|row| (row.block_id.as_str(), row))
            .collect::<HashMap<_, _>>();

        let chosen = match requested_target {
            Some(crate::metadata::PropertyTarget::Block(id)) => {
                let row = by_id.get(id.as_str()).ok_or_else(|| {
                    Error::UnsafePatch("property scope is not in this note".into())
                })?;
                Some(*row)
            }
            Some(crate::metadata::PropertyTarget::File) => None,
            None => line.and_then(|line| {
                scope_rows
                    .iter()
                    .filter(|row| row.line_start <= line && line <= row.line_end)
                    .min_by_key(|row| {
                        (
                            row.line_end.saturating_sub(row.line_start),
                            std::cmp::Reverse(row.ordinal),
                        )
                    })
            }),
        };

        let target = chosen.map_or(crate::metadata::PropertyTarget::File, |row| {
            crate::metadata::PropertyTarget::Block(row.block_id.clone())
        });
        let mut chain = Vec::new();
        let mut current = chosen;
        let mut seen = HashSet::new();
        while let Some(row) = current {
            if !seen.insert(row.block_id.as_str()) {
                return Err(Error::Catalog("block scope cycle in index".into()));
            }
            chain.push(row);
            current = row
                .parent_id
                .as_deref()
                .and_then(|parent| by_id.get(parent).copied());
        }
        chain.reverse();
        let mut breadcrumb = vec![PropertyScope {
            target: crate::metadata::PropertyTarget::File,
            label: path.to_string(),
        }];
        breadcrumb.extend(chain.iter().map(|row| {
            PropertyScope {
                target: crate::metadata::PropertyTarget::Block(row.block_id.clone()),
                label: row
                    .heading_path
                    .as_deref()
                    .and_then(|heading| heading.rsplit('#').next())
                    .filter(|heading| !heading.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{} · {}", row.kind, row.line_start)),
            }
        }));

        let properties = match &target {
            crate::metadata::PropertyTarget::File => self.note_properties(&file_id)?,
            crate::metadata::PropertyTarget::Block(block_id) => {
                self.effective_properties(block_id)?
            }
        };
        let mut stmt = self.conn.prepare_cached(
            "SELECT key,value_type,items_json,relation_cardinality,enum_json,minimum,maximum,storage,placement,widget,
                    required,prompt,(formula IS NOT NULL)
             FROM field_rules WHERE file_id=?1 ORDER BY display_order,key COLLATE NOCASE,key",
        )?;
        let fields = stmt
            .query_map([&file_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<f64>>(5)?,
                    row.get::<_, Option<f64>>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, Option<String>>(9)?,
                    row.get::<_, bool>(10)?,
                    row.get::<_, bool>(11)?,
                    row.get::<_, bool>(12)?,
                ))
            })?
            .map(|row| {
                let (
                    key,
                    kind,
                    items_json,
                    relation_cardinality,
                    enum_json,
                    minimum,
                    maximum,
                    storage,
                    placement,
                    widget,
                    required,
                    prompt,
                    computed,
                ) = row?;
                Ok(InspectorField {
                    key,
                    value_type: PropertyType::parse(&kind)
                        .ok_or_else(|| Error::Catalog(format!("unknown property type '{kind}'")))?,
                    items: items_json
                        .as_deref()
                        .map(serde_json::from_str)
                        .transpose()
                        .map_err(|error| Error::Catalog(error.to_string()))?,
                    relation_cardinality: parse_relation_cardinality(relation_cardinality)?,
                    enum_values: serde_json::from_str(&enum_json)
                        .map_err(|error| Error::Catalog(error.to_string()))?,
                    minimum,
                    maximum,
                    storage,
                    placement,
                    widget,
                    required,
                    prompt,
                    computed,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT code,message,schema_id,key,byte_start,byte_end FROM diagnostics
             WHERE file_id=?1 AND source_tag='metadata' AND (schema_id IS NOT NULL OR key IS NOT NULL
               OR code IN ('ambiguous_link','alias_collision','unresolved_alias'))
             ORDER BY diag_id",
        )?;
        let diagnostics = stmt
            .query_map([&file_id], |row| {
                let start = row.get::<_, Option<u32>>(4)?;
                let end = row.get::<_, Option<u32>>(5)?;
                Ok(crate::metadata::SchemaDiagnostic {
                    code: row.get(0)?,
                    message: row.get(1)?,
                    schema_id: row.get(2)?,
                    key: row.get(3)?,
                    span: start
                        .zip(end)
                        .map(|(start, end)| crate::metadata::ByteSpan { start, end }),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut status_stmt = self.conn.prepare_cached(
            "SELECT character,label,counts FROM task_statuses ORDER BY character",
        )?;
        let task_statuses = status_stmt
            .query_map([], |row| {
                let counts = match row.get::<_, String>(2)?.as_str() {
                    "complete" => crate::metadata::TaskStatusCounts::Complete,
                    "excluded" => crate::metadata::TaskStatusCounts::Excluded,
                    _ => crate::metadata::TaskStatusCounts::Open,
                };
                Ok(crate::metadata::TaskStatusDefinition {
                    character: row.get(0)?,
                    label: row.get(1)?,
                    counts,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut fields = fields;
        if let crate::metadata::PropertyTarget::Block(block_id) = &target {
            for (key, field) in self.block_fields(block_id)? {
                let at = fields.iter().position(|known| known.key == key);
                // A block schema that says no type leaves the note's.
                let value_type = field
                    .value_type
                    .or_else(|| at.map(|at| fields[at].value_type))
                    .unwrap_or(PropertyType::Text);
                let shown = InspectorField {
                    key,
                    value_type,
                    items: field.items,
                    relation_cardinality: field.relation_cardinality,
                    enum_values: field.enum_values,
                    minimum: field.minimum,
                    maximum: field.maximum,
                    storage: field.storage,
                    placement: field.placement,
                    widget: field.widget,
                    required: at.is_some_and(|at| fields[at].required),
                    prompt: field.prompt,
                    computed: field.formula.is_some(),
                };
                match at {
                    Some(at) => fields[at] = shown,
                    None => fields.push(shown),
                }
            }
        }

        let local = match &target {
            crate::metadata::PropertyTarget::File => Vec::new(),
            crate::metadata::PropertyTarget::Block(block_id) => {
                self.resolve_block_properties(block_id, true)?
            }
        };

        Ok(crate::metadata::PropertyInspector {
            local,
            revision,
            target,
            breadcrumb,
            fields,
            properties,
            diagnostics,
            task_statuses,
            transitions: Vec::new(),
        })
    }

    pub fn property_inspector_with_context(
        &self,
        vault: &Vault,
        path: &str,
        line: Option<u32>,
        target: Option<crate::metadata::PropertyTarget>,
        today: &str,
    ) -> Result<crate::metadata::PropertyInspector> {
        let mut inspector = self.property_inspector(path, line, target)?;
        let file_id: String =
            self.conn
                .query_row("SELECT file_id FROM files WHERE path=?1", [path], |row| {
                    row.get(0)
                })?;
        let metrics = QueryMetrics {
            backlinks: self.backlink_metrics(vault)?,
            relations: self.relation_metrics(vault)?,
        };
        let derivations = crate::derivations::DerivationRegistry::load(vault.root());
        let known_rule_properties = self.known_rule_properties(vault, &derivations)?;
        let derived_fields = derivations
            .rules
            .iter()
            .flat_map(|rule| rule.set.keys())
            .collect::<HashSet<_>>();
        for field in &mut inspector.fields {
            if derived_fields.contains(&field.key) {
                field.computed = true;
            }
        }
        let as_written = match inspector.target {
            crate::metadata::PropertyTarget::File => {
                self.add_relation_rows(path, &metrics.relations, &mut inspector.properties)
            }
            crate::metadata::PropertyTarget::Block(_) => Default::default(),
        };
        self.add_relation_diagnostics(path, &metrics.relations, &mut inspector.properties);
        let request = QueryRequest {
            scope: QueryScope::Notes,
            filters: Vec::new(),
            formula_ids: Vec::new(),
            cursor: None,
            page_size: 1,
            today: today.to_string(),
            note: None,
        };
        let mut guard = EvalGuard::default();
        self.add_derived_properties(
            vault,
            &file_id,
            path,
            match &inspector.target {
                crate::metadata::PropertyTarget::File => None,
                crate::metadata::PropertyTarget::Block(block_id) => Some(block_id),
            },
            &mut inspector.properties,
            DerivationContext {
                registry: &derivations,
                request: &request,
                metrics: &metrics,
                guard: &mut guard,
                exclude_shape_diagnostics: false,
                known_properties: known_rule_properties.as_ref(),
            },
        )?;
        // Last: rules and formulas above read the values a table reads.
        as_written.show(&mut inspector.properties);
        let matched_schema_ids = {
            let mut stmt = self.conn.prepare_cached(
                "SELECT schema_id FROM schema_matches WHERE file_id=?1 ORDER BY ordinal",
            )?;
            stmt.query_map([&file_id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let transition_declarations = crate::metadata::SchemaRegistry::load(vault.root())
            .map(|registry| registry.transitions_for_matches(&matched_schema_ids))?;
        if !transition_declarations.is_empty() {
            let mut root_properties = self.note_properties(&file_id)?;
            self.add_virtual_relation_properties(path, &metrics.relations, &mut root_properties);
            self.add_relation_diagnostics(path, &metrics.relations, &mut root_properties);
            let mut transition_guard = EvalGuard::default();
            self.add_derived_properties(
                vault,
                &file_id,
                path,
                None,
                &mut root_properties,
                DerivationContext {
                    registry: &derivations,
                    request: &request,
                    metrics: &metrics,
                    guard: &mut transition_guard,
                    exclude_shape_diagnostics: false,
                    known_properties: known_rule_properties.as_ref(),
                },
            )?;
            let mut transition_context = DerivationContext {
                registry: &derivations,
                request: &request,
                metrics: &metrics,
                guard: &mut transition_guard,
                exclude_shape_diagnostics: false,
                known_properties: known_rule_properties.as_ref(),
            };
            let roots = transition_declarations
                .iter()
                .flat_map(|(_, transition)| {
                    transition
                        .get("edges")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|edge| edge.get("guard").and_then(Value::as_str))
                        .filter_map(|guard| FormulaProgram::compile(guard).ok())
                })
                .collect::<Vec<_>>();
            let transition_data = self.formula_data(
                vault,
                &file_id,
                path,
                None,
                &root_properties,
                &roots,
                &mut transition_context,
            )?;
            let mut guard_engine = FormulaEngine::default();
            for (schema_id, transition) in transition_declarations {
                let Some(field) = transition.get("field").and_then(Value::as_str) else {
                    continue;
                };
                let Some(edges) = transition.get("edges").and_then(Value::as_array) else {
                    continue;
                };
                for (ordinal, edge) in edges.iter().enumerate() {
                    let (Some(from), Some(to)) = (edge.get("from"), edge.get("to")) else {
                        continue;
                    };
                    let guard = edge
                        .get("guard")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let (enabled, disabled_reason) = if let Some(guard) = guard.as_deref() {
                        let formula_id = format!("__transition_guard_{ordinal}");
                        match guard_engine.insert(formula_id.clone(), guard) {
                            Err(error) => (false, Some(error.to_string())),
                            Ok(()) => match guard_engine.evaluate(&formula_id, &transition_data) {
                                Ok(result) if result.value == FormulaValue::Bool(true) => {
                                    (true, None)
                                }
                                Ok(result) if result.value == FormulaValue::Bool(false) => {
                                    (false, Some(format!("Condition is not met: {guard}")))
                                }
                                Ok(_) => (
                                    false,
                                    Some(
                                        "Condition cannot be evaluated from the current index."
                                            .into(),
                                    ),
                                ),
                                Err(error) => (false, Some(error.to_string())),
                            },
                        }
                    } else {
                        (true, None)
                    };
                    let require_input = edge
                        .get("require_input")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    inspector
                        .transitions
                        .push(crate::metadata::InspectorTransition {
                            schema_id: schema_id.clone(),
                            field: field.to_string(),
                            from: from.clone(),
                            to: to.clone(),
                            enabled,
                            guard,
                            disabled_reason,
                            require_input,
                        });
                }
            }
        }
        Ok(inspector)
    }

    pub fn effective_properties_with_context(
        &self,
        vault: &Vault,
        block_id: &str,
        today: &str,
    ) -> Result<Vec<EffectiveProperty>> {
        let location = self
            .block_location(block_id)?
            .ok_or_else(|| Error::BlockGone(format!("Block '{block_id}' is not indexed.")))?;
        let file_id: String = self.conn.query_row(
            "SELECT file_id FROM files WHERE path=?1",
            [&location.path],
            |row| row.get(0),
        )?;
        let mut properties = self.effective_properties(block_id)?;
        let metrics = QueryMetrics {
            backlinks: self.backlink_metrics(vault)?,
            relations: self.relation_metrics(vault)?,
        };
        self.add_relation_diagnostics(&location.path, &metrics.relations, &mut properties);
        let request = QueryRequest {
            scope: QueryScope::Blocks,
            filters: Vec::new(),
            formula_ids: Vec::new(),
            cursor: None,
            page_size: 1,
            today: today.to_string(),
            note: None,
        };
        let derivations = crate::derivations::DerivationRegistry::load(vault.root());
        let known_rule_properties = self.known_rule_properties(vault, &derivations)?;
        let mut guard = EvalGuard::default();
        self.add_derived_properties(
            vault,
            &file_id,
            &location.path,
            Some(block_id),
            &mut properties,
            DerivationContext {
                registry: &derivations,
                request: &request,
                metrics: &metrics,
                guard: &mut guard,
                exclude_shape_diagnostics: false,
                known_properties: known_rule_properties.as_ref(),
            },
        )?;
        Ok(properties)
    }

    /// Returns the authored value at exactly one patch target, without following
    /// inheritance or exposing SQL to the caller.
    pub(crate) fn field_storage(&self, path: &str, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT r.storage FROM field_rules r JOIN files f ON f.file_id=r.file_id
                 WHERE f.path=?1 AND lower(r.key)=lower(?2)",
                params![path, key],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub(crate) fn field_placement(&self, path: &str, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT r.placement FROM field_rules r JOIN files f ON f.file_id=r.file_id
                 WHERE f.path=?1 AND lower(r.key)=lower(?2)",
                params![path, key],
                |row| row.get(0),
            )
            .optional()?
            .flatten())
    }

    pub(crate) fn direct_property_value(
        &self,
        path: &str,
        target: &crate::metadata::PropertyTarget,
        key: &str,
    ) -> Result<Option<Value>> {
        self.direct_property_value_with_storage(path, target, key, None)
    }

    pub(crate) fn direct_property_value_with_storage(
        &self,
        path: &str,
        target: &crate::metadata::PropertyTarget,
        key: &str,
        storage: Option<crate::metadata::PropertyStorage>,
    ) -> Result<Option<Value>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT p.value_type,p.value_text,COALESCE(p.value_num,p.value_int),p.value_json,p.conflict
             FROM properties p JOIN files f ON f.file_id=p.file_id
             WHERE f.path=?1 AND lower(p.key)=lower(?2)
               AND p.scope_id=COALESCE(?3,p.file_id)
               AND (?4 IS NULL OR
                    (?4=1 AND p.origin='catalog') OR
                    (?4=0 AND p.origin!='catalog'))
             ORDER BY p.prop_id",
        )?;
        let block_id = match target {
            crate::metadata::PropertyTarget::File => None,
            crate::metadata::PropertyTarget::Block(block_id) => Some(block_id.as_str()),
        };
        let rows = stmt
            .query_map(
                params![
                    path,
                    key,
                    block_id,
                    storage
                        .map(|storage| i64::from(storage == crate::metadata::PropertyStorage::App))
                ],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        get_number(row, 2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, bool>(4)?,
                    ))
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if rows.len() > 1 || (storage.is_none() && rows.first().is_some_and(|row| row.4)) {
            return Err(Error::UnsafePatch(format!(
                "property '{key}' has duplicate values in this scope"
            )));
        }
        let Some((value_type, text, number, json, _)) = rows.into_iter().next() else {
            return Ok(None);
        };
        let value_type = PropertyType::parse(&value_type)
            .ok_or_else(|| Error::Formula(format!("unknown property type {value_type}")))?;
        let value = match value_type {
            PropertyType::Number => number.map(Value::from),
            PropertyType::Boolean => text
                .as_deref()
                .and_then(|value| value.parse::<bool>().ok())
                .map(Value::Bool),
            PropertyType::List | PropertyType::Link => json
                .as_deref()
                .and_then(|value| serde_json::from_str(value).ok())
                .or_else(|| text.map(Value::String)),
            _ => text.map(Value::String),
        };
        Ok(value)
    }
}

/// The fields that apply at one block: the note's, with those of the block's own schemas
/// over them (REQ-PRP-16).
pub(super) fn block_schema<'a>(
    note: &'a ResolvedSchema,
    blocks: &BlockFields,
    block_id: &str,
) -> std::borrow::Cow<'a, ResolvedSchema> {
    match blocks.get(block_id) {
        None => std::borrow::Cow::Borrowed(note),
        Some(fields) => {
            let mut schema = note.clone();
            schema.fields.extend(fields.clone());
            std::borrow::Cow::Owned(schema)
        }
    }
}
