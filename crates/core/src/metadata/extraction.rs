//! Extracting properties from a note, duplicate marking, and schema statuses.

use super::*;

/// Extracts frontmatter, `key:: value` lines, and `[key:: value]` / `(key:: value)` spans.
/// Scope IDs come from the catalog-minted identity vector in block order.
pub fn extract_properties(source: &str, analysis: &Analysis, block_ids: &[String]) -> Metadata {
    let mut metadata = Metadata::default();
    let lines = line_table(source);
    let frontmatter = front_matter(source).map(|(yaml, _)| yaml);
    if let Some(yaml) = &frontmatter {
        let (fm_start, fm_end) = (yaml.start, yaml.end);
        let mut seen = HashMap::<String, Vec<usize>>::new();
        for (line_index, &(line_start, line_end, _)) in lines.iter().enumerate() {
            if line_start < fm_start || line_start >= fm_end {
                continue;
            }
            let line = &source[line_start..line_end];
            if line.starts_with(char::is_whitespace) || line.trim_start().starts_with('#') {
                continue;
            }
            let Some((key, value_start, value_end)) = split_yaml_key(line) else {
                continue;
            };
            if value_start < key.len() + 1 {
                continue;
            }
            // A value owns every following line that is not itself a top-level key:
            // block lists, nested maps, block scalars and wrapped flow or quoted values.
            let last_line = frontmatter_value_last_line(source, &lines, line_index, fm_end);
            let block_end = lines[last_line].1;
            let multiline = last_line > line_index;
            let (value, patchable) = if multiline {
                match parse_multiline_value(&source[line_start..block_end], &key) {
                    Some(value) => (value, true),
                    None => (
                        Value::String(source[line_start + value_start..block_end].to_string()),
                        false,
                    ),
                }
            } else if value_start < value_end {
                (parse_value(&line[value_start..value_end]), true)
            } else {
                (Value::Null, true)
            };
            let index = metadata.properties.len();
            seen.entry(key.to_lowercase()).or_default().push(index);
            let span_end = if multiline {
                block_end
            } else {
                line_start + value_end
            };
            metadata.properties.push(ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key,
                origin: PropertyOrigin::Frontmatter,
                value_type: property_type(&value),
                value,
                value_span: patchable.then_some(ByteSpan {
                    start: (line_start + value_start) as u32,
                    end: span_end as u32,
                }),
                remove_span: ByteSpan {
                    start: line_start as u32,
                    end: lines[last_line].2.max(block_end) as u32,
                },
                conflicted: false,
            });
        }
        mark_duplicates(&mut metadata, seen, None);
    }

    let mut line_property_offsets = Vec::new();
    let mut scopes = HashMap::<String, Vec<usize>>::new();
    for (line_index, &(line_start, line_end, after)) in lines.iter().enumerate() {
        if frontmatter
            .as_ref()
            .is_some_and(|yaml| line_start < yaml.end)
        {
            continue;
        }
        let line = &source[line_start..line_end];
        let marker = list_marker_len(line);
        let Some((key, value_start, value_end)) = split_key_value(&line[marker..], "::") else {
            continue;
        };
        let (value_start, value_end) = (marker + value_start, marker + value_end);
        let block = block_for_offset(analysis, line_start + marker);
        let key_at = line.len() - line[marker..].trim_start().len();
        if analysis.in_code(line_start + key_at) {
            continue;
        }
        let (mut scope_id, mut ordinal) = block_id(block, block_ids);
        // A property-only paragraph immediately after a heading is a heading declaration.
        if let Some(current) = block.filter(|b| b.kind == "paragraph")
            && source
                .get(current.byte_start as usize..current.byte_end as usize)
                .is_some_and(|s| {
                    s.split(['\r', '\n'])
                        .filter(|l| !l.is_empty())
                        .all(|l| split_key_value(l, "::").is_some())
                })
            && let Some(heading) = analysis
                .blocks
                .iter()
                .take(current.ordinal as usize)
                .next_back()
                .filter(|b| b.kind == "heading")
            && heading.line_end.saturating_add(2) >= current.line_start
        {
            (scope_id, ordinal) = block_id(Some(heading), block_ids);
        }
        // A block anchor ending the line is the block's identity, not part of the value.
        let anchor_at = block.and_then(|b| b.anchor.as_deref()).and_then(|anchor| {
            let before = line[..value_end]
                .trim_end()
                .strip_suffix(&format!("^{anchor}"))?;
            before
                .ends_with([' ', '\t'])
                .then(|| before.trim_end().len().max(value_start))
        });
        let value_end = anchor_at.unwrap_or(value_end);
        let value = parse_value(&line[value_start..value_end]);
        let index = metadata.properties.len();
        if let Some(id) = &scope_id {
            scopes.entry(id.clone()).or_default().push(index);
        }
        metadata.properties.push(ExtractedProperty {
            block_id: scope_id,
            block_ordinal: ordinal,
            key: key.clone(),
            origin: PropertyOrigin::Line,
            value_type: property_type(&value),
            value,
            value_span: Some(ByteSpan {
                start: (line_start + value_start) as u32,
                end: (line_start + value_end) as u32,
            }),
            remove_span: {
                // Nested lines hang from the bullet, so it stays when the property goes.
                let indent = |text: &str| text.len() - text.trim_start().len();
                let nests = marker > 0
                    && lines.get(line_index + 1).is_some_and(|&(start, end, _)| {
                        let next = &source[start..end];
                        !next.trim().is_empty() && indent(next) > indent(line)
                    });
                let (start, end) = if anchor_at.is_some() {
                    // Removing the line must leave the anchor on the block: the text
                    // above takes it back, or it stays alone where the property was.
                    let continues = block.is_some_and(|b| {
                        lines
                            .get(b.line_start.saturating_sub(1) as usize)
                            .is_some_and(|&(start, _, _)| start < line_start)
                    });
                    match line_index.checked_sub(1).filter(|_| continues) {
                        Some(previous) => (lines[previous].1, line_start + value_end),
                        None => (line_start + marker, line_start + value_end),
                    }
                } else if nests {
                    (line_start + marker, line_end)
                } else {
                    (line_start, after.max(line_end))
                };
                ByteSpan {
                    start: start as u32,
                    end: end as u32,
                }
            },
            conflicted: false,
        });
        line_property_offsets.push((line_start, line_end));
    }

    for (offset, key, value_start, value_end, full_start, full_end) in span_properties(source, 0) {
        let Some(block) = block_for_offset(analysis, offset) else {
            continue;
        };
        if analysis.in_code(offset) {
            continue;
        }
        if line_property_offsets
            .iter()
            .any(|(a, b)| offset >= *a && offset <= *b)
        {
            continue;
        }
        let (scope, ordinal) = block_id(Some(block), block_ids);
        let value = parse_value(&source[value_start..value_end]);
        let index = metadata.properties.len();
        if let Some(id) = &scope {
            scopes.entry(id.clone()).or_default().push(index);
        }
        metadata.properties.push(ExtractedProperty {
            block_id: scope,
            block_ordinal: ordinal,
            key,
            origin: PropertyOrigin::Span,
            value_type: property_type(&value),
            value,
            value_span: Some(ByteSpan {
                start: value_start as u32,
                end: value_end as u32,
            }),
            remove_span: ByteSpan {
                start: full_start as u32,
                end: full_end as u32,
            },
            conflicted: false,
        });
    }

    for indices in scopes.into_values() {
        let mut by_key = HashMap::<String, Vec<usize>>::new();
        for index in indices {
            by_key
                .entry(metadata.properties[index].key.to_lowercase())
                .or_default()
                .push(index);
        }
        mark_duplicates(&mut metadata, by_key, None);
    }
    metadata
}

pub(super) fn mark_duplicates(
    metadata: &mut Metadata,
    seen: HashMap<String, Vec<usize>>,
    block_id: Option<String>,
) {
    for (key, indices) in seen {
        if indices.len() > 1 {
            for &i in &indices {
                metadata.properties[i].conflicted = true;
            }
            metadata.diagnostics.push(MetadataDiagnostic {
                code: "duplicate_property".into(),
                message: format!("Property '{key}' appears more than once in this scope."),
                block_id: block_id.clone(),
                span: indices
                    .first()
                    .and_then(|i| metadata.properties[*i].value_span.clone()),
                source: None,
                severity: None,
            });
        }
    }
}

pub(super) fn span_properties(
    slice: &str,
    base: usize,
) -> Vec<(usize, String, usize, usize, usize, usize)> {
    let bytes = slice.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let open = bytes[i] as char;
        if open != '[' && open != '(' {
            i += 1;
            continue;
        }
        // `[[name:: target]]` is a typed link, not a property span inside a bracket.
        if slice[i..].starts_with("[[")
            && let Some(length) = slice[i + 2..].find("]]")
            && let inner = &slice[i + 2..i + 2 + length]
            && !inner.contains(['[', ']', '\n'])
            && crate::markdown::split_relation(inner).0.is_some()
        {
            i += length + 4;
            continue;
        }
        let close = if open == '[' { b']' } else { b')' };
        // Nested pairs belong to the value: `[key:: [[link]]]`.
        let mut depth = 0usize;
        let Some(end_rel) = bytes[i + 1..].iter().position(|&b| {
            if b == bytes[i] {
                depth += 1;
            } else if b == close {
                if depth == 0 {
                    return true;
                }
                depth -= 1;
            }
            false
        }) else {
            i += 1;
            continue;
        };
        let end = i + 1 + end_rel;
        let inside = &slice[i + 1..end];
        if let Some((key, value_start, value_end)) = split_key_value(inside, "::") {
            let absolute_value_start = base + i + 1 + value_start;
            let absolute_value_end = base + i + 1 + value_end;
            out.push((
                base + i,
                key,
                absolute_value_start,
                absolute_value_end,
                base + i,
                base + end + 1,
            ));
            i = end + 1;
        } else {
            i += 1;
        }
    }
    out
}

pub(super) fn is_schema_level_diagnostic(diagnostic: &SchemaDiagnostic) -> bool {
    matches!(
        diagnostic.code.as_str(),
        "formula_unavailable_name"
            | "shape_condition_compile"
            | "shape_condition_unavailable_name"
            | "transition_guard_compile"
            | "transition_guard_unavailable_name"
            | "unsupported_schema_keyword_info"
            | "constructor_invalid"
    )
}

pub(crate) fn schema_statuses(root: &Path, catalog: &Catalog) -> Result<Vec<SchemaStatus>> {
    catalog.refresh()?;
    let working = catalog.working_schema_files()?;
    let registry = SchemaRegistry::load(root)?;
    let mut by_id = BTreeMap::<String, Vec<&crate::catalog::WorkingSchemaFile>>::new();
    for file in &working {
        by_id.entry(file.schema_id.clone()).or_default().push(file);
    }
    let duplicate_ids = by_id
        .iter()
        .filter(|(_, files)| files.len() > 1)
        .map(|(id, _)| id.clone())
        .collect::<HashSet<_>>();
    let mut ids = catalog.schema_ids().into_iter().collect::<BTreeSet<_>>();
    ids.extend(by_id.keys().cloned());
    let mut statuses = Vec::new();
    for schema_id in ids {
        let files = by_id.get(&schema_id).cloned().unwrap_or_default();
        let missing_path = || {
            let suffix = blake3::hash(schema_id.as_bytes()).to_hex();
            format!(".notes-app/schemas/schema-{suffix}.json")
        };
        if files.is_empty() {
            statuses.push(make_schema_status(
                &schema_id,
                missing_path(),
                None,
                catalog,
                &registry,
                false,
            ));
        } else {
            for file in files {
                statuses.push(make_schema_status(
                    &schema_id,
                    file.path.clone(),
                    Some(file.hash.clone()),
                    catalog,
                    &registry,
                    duplicate_ids.contains(&schema_id),
                ));
            }
        }
    }
    statuses.sort_by(|left, right| {
        left.schema_id
            .cmp(&right.schema_id)
            .then_with(|| left.path.cmp(&right.path))
    });
    Ok(statuses)
}

pub(super) fn make_schema_status(
    schema_id: &str,
    path: String,
    working_hash: Option<String>,
    catalog: &Catalog,
    registry: &SchemaRegistry,
    duplicate_id: bool,
) -> SchemaStatus {
    let active_hash = catalog.active_schema_hash(schema_id);
    let heads = catalog.schema_heads(schema_id);
    let state = if heads.len() > 1 {
        SchemaState::Conflict
    } else if working_hash.is_some() && working_hash == active_hash {
        SchemaState::InSync
    } else {
        SchemaState::WorkingDiffers
    };
    let mut diagnostics = registry
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.schema_id.as_deref() == Some(schema_id))
        .map(|diagnostic| SchemaStatusDiagnostic {
            code: diagnostic.code.clone(),
            severity: if diagnostic.code.ends_with("_info") {
                SchemaSeverity::Info
            } else {
                SchemaSeverity::Error
            },
            message: diagnostic.message.clone(),
        })
        .collect::<Vec<_>>();
    if duplicate_id {
        diagnostics.push(SchemaStatusDiagnostic {
            code: "duplicate_schema_id".into(),
            severity: SchemaSeverity::Error,
            message: format!("More than one schema file declares '{schema_id}'."),
        });
    }
    SchemaStatus {
        schema_id: schema_id.into(),
        path,
        working_hash,
        active_hash,
        heads,
        state,
        diagnostics,
    }
}
