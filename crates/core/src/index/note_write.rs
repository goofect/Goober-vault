//! Writing one note's derived rows: front matter, tags, aliases, blocks, links and properties.

use super::*;

/// The strings under a front matter key: a list's items, or a single value (which, for
/// `tags`, may be several separated by commas or spaces).
pub(super) fn frontmatter_strings(
    value: Option<&serde_json::Value>,
    keys: &[&str],
    split: bool,
) -> Vec<String> {
    use serde_json::Value;
    let Some(Value::Object(map)) = value else {
        return Vec::new();
    };
    let scalar = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let mut out = Vec::new();
    for key in keys {
        let found = map
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v);
        let items: Vec<String> = match found {
            Some(Value::Array(items)) => items.iter().filter_map(scalar).collect(),
            Some(v) => scalar(v).into_iter().collect(),
            None => continue,
        };
        for item in items {
            if split {
                out.extend(
                    item.split(|c: char| c == ',' || c.is_whitespace())
                        .map(|t| t.trim_start_matches('#'))
                        .filter(|t| !t.is_empty())
                        .map(String::from),
                );
            } else if !item.trim().is_empty() {
                out.push(item.trim().to_string());
            }
        }
    }
    out
}

/// Obsidian front matter tags, without any `#`.
pub fn frontmatter_tags(value: Option<&serde_json::Value>) -> Vec<String> {
    frontmatter_strings(value, &["tags"], true)
}

/// Obsidian front matter aliases.
pub fn frontmatter_aliases(value: Option<&serde_json::Value>) -> Vec<String> {
    frontmatter_strings(value, &["aliases"], false)
}

/// `LIKE` pattern text with its wildcards escaped (by `\`).
pub(super) fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// A JSON path to one top-level key, quoted so any key works.
pub(super) fn json_key_path(key: &str) -> String {
    format!("$.\"{}\"", key.replace('\\', "\\\\").replace('"', "\\\""))
}

pub(super) fn catalog_property_value(value: Option<Value>) -> Value {
    match value {
        Some(value) if is_catalog_unset_value(&value) => Value::String("!unset".into()),
        Some(value) => value,
        None => Value::Null,
    }
}

pub(super) fn is_catalog_unset_value(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.len() == 1 && object.get("unset") == Some(&Value::Bool(true)))
}

/// How the note's lines end: one style, or 'mixed'. A note with one line reads as 'lf'.
fn line_ending(text: &str) -> &'static str {
    let bytes = text.as_bytes();
    let (mut lf, mut crlf, mut cr) = (false, false, false);
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => lf = true,
            b'\r' if bytes.get(i + 1) == Some(&b'\n') => {
                crlf = true;
                i += 1;
            }
            b'\r' => cr = true,
            _ => {}
        }
        i += 1;
    }
    match (lf, crlf, cr) {
        (_, false, false) => "lf",
        (false, true, false) => "crlf",
        (false, false, true) => "cr",
        _ => "mixed",
    }
}

pub(super) fn write_note(
    tx: &Transaction<'_>,
    id: Option<&str>,
    entry: &TreeEntry,
    file: &NoteFile,
    analysis: &Analysis,
    options: NoteWriteOptions<'_>,
) -> rusqlite::Result<String> {
    let fm = analysis.frontmatter.as_ref();
    let fm_raw = fm.map(|f| f.raw.as_str());
    let fm_json = fm.and_then(|f| f.value.as_ref()).map(|v| v.to_string());
    let title = note_title(entry);
    let r = &file.revision;
    let line_ending = line_ending(&file.text_lossy());
    let id = match id {
        Some(id) => {
            tx.execute(
                "UPDATE files SET revision=revision+(content_hash<>?5), path=?2, size=?3, modified=?4, content_hash=?5, title=?6, lossy=?7,
                 frontmatter_raw=?8, frontmatter_json=?9, title_key=?10, line_ending=?11 WHERE file_id=?1",
                params![
                    id,
                    entry.path,
                    r.size as i64,
                    r.mtime_ms.map(|m| m as i64),
                    r.hash,
                    title,
                    options.lossy,
                    fm_raw,
                    fm_json,
                    title.to_lowercase(),
                    line_ending
                ],
            )?;
            tx.execute("DELETE FROM blocks WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM properties WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM diagnostics WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM field_rules WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM block_field_rules WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM schema_matches WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM schema_bindings WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM tags WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM aliases WHERE file_id=?1", [id])?;
            tx.execute("DELETE FROM links WHERE source_file_id=?1", [id])?;
            tx.execute("DELETE FROM reference_links WHERE source_file_id=?1", [id])?;
            let fts_rowid: i64 = tx.query_row(
                "SELECT fts_rowid FROM files WHERE file_id=?1",
                [id],
                |row| row.get(0),
            )?;
            tx.execute("DELETE FROM note_fts WHERE rowid=?1", [fts_rowid])?;
            id.to_string()
        }
        None => {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO files(file_id, path, size, modified, content_hash, title, lossy, frontmatter_raw, frontmatter_json, title_key, line_ending, revision)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 1)",
            )?;
            // INV-IDX-01: the catalog mints file ids. A vault without a catalog (read-only or
            // in memory) gets an id that lives only as long as this index.
            let file_id = options
                .catalog_file_ids
                .get(&entry.path)
                .cloned()
                .unwrap_or_else(|| format!("session-{}", uuid::Uuid::new_v4()));
            stmt.execute(params![
                file_id,
                entry.path,
                r.size as i64,
                r.mtime_ms.map(|m| m as i64),
                r.hash,
                title,
                options.lossy,
                fm_raw,
                fm_json,
                title.to_lowercase(),
                line_ending
            ])?;
            drop(stmt);
            file_id
        }
    };
    let fts_rowid: i64 = tx.query_row(
        "SELECT fts_rowid FROM files WHERE file_id=?1",
        [&id],
        |row| row.get(0),
    )?;
    // Tags, front matter values and link targets: what a note says outside its drawn text.
    let mut terms = frontmatter_tags(fm.and_then(|f| f.value.as_ref()));
    terms.extend(analysis.tags.iter().map(|tag| tag.name.clone()));
    if let Some(value) = fm.and_then(|f| f.value.as_ref()) {
        search_values(value, &mut terms);
    }
    terms.extend(analysis.links.iter().map(|link| link.target.clone()));
    let search_terms = terms.join(" ");
    let mut fts_stmt = tx.prepare_cached(
        "INSERT INTO note_fts(rowid, file_id, title, body, tags) VALUES(?1, ?2, ?3, ?4, ?5)",
    )?;
    fts_stmt.execute(params![fts_rowid, id, title, analysis.text, search_terms])?;
    drop(fts_stmt);

    let mut stmt = tx.prepare_cached(
        "INSERT INTO blocks(block_id, file_id, parent_id, ordinal, kind, task_status, line_start, line_end, byte_start, byte_end, authored_anchor, anchor_status, heading_path, match_own, match_span, identity_key, heading_level, task_counts)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
    )?;
    let pieces = crate::matching::outline(&file.text_lossy(), analysis);
    for (b, piece) in analysis.blocks.iter().zip(&pieces) {
        let key = options
            .fingerprints
            .get(b.ordinal as usize)
            .and_then(|fingerprint| fingerprint.key().ok());
        let kind = if b.task_status.is_some() {
            "task"
        } else {
            b.kind
        };
        let status = b.anchor_status.map(|s| match s {
            AnchorStatus::Primary => "primary",
            AnchorStatus::Duplicate => "duplicate",
        });
        let task_counts = b.task_status.map(|status| {
            match options.task_statuses.classify(status).map(|d| d.counts) {
                Some(crate::metadata::TaskStatusCounts::Complete) => "complete",
                Some(crate::metadata::TaskStatusCounts::Excluded) => "excluded",
                // An undeclared status counts as open.
                Some(crate::metadata::TaskStatusCounts::Open) | None => "open",
            }
        });
        let parent_id = b
            .parent_ordinal
            .and_then(|ordinal| options.block_ids.get(ordinal as usize));
        stmt.execute(params![
            options
                .block_ids
                .get(b.ordinal as usize)
                .map(String::as_str)
                .unwrap_or(""),
            id,
            parent_id,
            b.ordinal,
            kind,
            b.task_status.map(|c| c.to_string()),
            b.line_start,
            b.line_end,
            b.byte_start,
            b.byte_end,
            b.anchor,
            status,
            b.heading_path,
            piece.own,
            piece.span as i64,
            key,
            b.heading_level,
            task_counts
        ])?;
    }
    let source = file.text();
    if let Some(source) = source {
        let mut metadata = extract_properties(source, analysis, options.block_ids);
        for entry in options
            .app_properties
            .get(&entry.path)
            .into_iter()
            .flatten()
        {
            if entry.state.value.is_none() && !entry.state.conflicted {
                continue;
            }
            let value = catalog_property_value(entry.state.value.clone());
            metadata
                .properties
                .push(crate::metadata::ExtractedProperty {
                    block_id: None,
                    block_ordinal: None,
                    key: entry.key.clone(),
                    origin: PropertyOrigin::Catalog,
                    value_type: crate::metadata::property_type(&value),
                    value,
                    value_span: None,
                    remove_span: crate::metadata::ByteSpan { start: 0, end: 0 },
                    conflicted: entry.state.conflicted,
                });
        }
        for (ordinal, block_id) in options.block_ids.iter().enumerate() {
            for entry in options.app_properties.get(block_id).into_iter().flatten() {
                if entry.state.value.is_none() && !entry.state.conflicted {
                    continue;
                }
                let value = catalog_property_value(entry.state.value.clone());
                metadata
                    .properties
                    .push(crate::metadata::ExtractedProperty {
                        block_id: Some(block_id.clone()),
                        block_ordinal: Some(ordinal as u32),
                        key: entry.key.clone(),
                        origin: PropertyOrigin::Catalog,
                        value_type: crate::metadata::property_type(&value),
                        value,
                        value_span: None,
                        remove_span: crate::metadata::ByteSpan { start: 0, end: 0 },
                        conflicted: entry.state.conflicted,
                    });
            }
        }
        // Both stores conflict only within one scope (D32).
        let mut origins = HashMap::<(Option<String>, String), (bool, bool)>::new();
        let scope_key = |property: &crate::metadata::ExtractedProperty| {
            (property.block_id.clone(), property.key.to_lowercase())
        };
        for property in &metadata.properties {
            let seen = origins.entry(scope_key(property)).or_default();
            if property.origin == PropertyOrigin::Catalog {
                seen.1 = true;
            } else {
                seen.0 = true;
            }
        }
        for property in &mut metadata.properties {
            if origins
                .get(&scope_key(property))
                .is_some_and(|(markdown, catalog)| *markdown && *catalog)
            {
                property.conflicted = true;
            }
        }
        let body_tags = analysis
            .tags
            .iter()
            .map(|tag| tag.name.clone())
            .collect::<Vec<_>>();
        let mut resolved =
            options
                .schemas
                .resolve_with_tags(&entry.path, &metadata.properties, &body_tags);
        let nearest_fields = resolved
            .fields
            .iter()
            .filter_map(|(key, field)| (field.merge == "nearest").then_some(key.clone()))
            .collect::<Vec<_>>();
        for key in nearest_fields {
            let schema_id = resolved.field_sources.get(&key).cloned();
            if let Some(field) = resolved.fields.get_mut(&key) {
                field.merge = "override".into();
            }
            resolved
                .diagnostics
                .push(crate::metadata::SchemaDiagnostic {
                    code: "unknown_merge_mode".into(),
                    message: format!(
                        "Field '{key}' declares unknown merge mode 'nearest'; 'override' is used."
                    ),
                    schema_id,
                    key: Some(key),
                    span: None,
                });
        }
        let mut schema_match_stmt = tx.prepare_cached(
            "INSERT INTO schema_matches(file_id,schema_id,ordinal) VALUES(?1,?2,?3)",
        )?;
        for (ordinal, schema_id) in resolved.matched.iter().enumerate() {
            schema_match_stmt.execute(params![id, schema_id, ordinal as i64])?;
        }
        drop(schema_match_stmt);
        tx.execute(
            "INSERT INTO schema_bindings(file_id,children_predicate) VALUES(?1,?2)",
            params![id, resolved.children_predicate],
        )?;
        let mut stmt=tx.prepare_cached("INSERT INTO properties(file_id,scope_id,key,origin,value_type,value_text,value_num,value_int,value_json,byte_start,byte_end,conflict,conflict_kind) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)")?;
        // Which stores hold each key in a scope, to say why a property is conflicted.
        let mut stores = HashMap::<(Option<String>, String), (bool, bool)>::new();
        for p in &metadata.properties {
            let seen = stores
                .entry((p.block_id.clone(), p.key.to_lowercase()))
                .or_default();
            if p.origin == PropertyOrigin::Catalog {
                seen.1 = true;
            } else {
                seen.0 = true;
            }
        }
        for p in &metadata.properties {
            let conflict_kind = p.conflicted.then(|| {
                if stores
                    .get(&(p.block_id.clone(), p.key.to_lowercase()))
                    .is_some_and(|(markdown, catalog)| *markdown && *catalog)
                {
                    "storage"
                } else if p.origin == PropertyOrigin::Catalog {
                    "catalog_heads"
                } else {
                    "duplicate"
                }
            });
            let origin = match p.origin {
                crate::metadata::PropertyOrigin::Frontmatter => "frontmatter",
                crate::metadata::PropertyOrigin::Line => "line",
                crate::metadata::PropertyOrigin::Span => "span",
                crate::metadata::PropertyOrigin::Catalog => "catalog",
                crate::metadata::PropertyOrigin::Virtual => {
                    unreachable!("virtual properties are query-only")
                }
                crate::metadata::PropertyOrigin::Default => {
                    unreachable!("seed defaults are derived, not extracted rows")
                }
            };
            let mut property_type = p.value_type;
            if resolved
                .fields
                .get(&p.key)
                .is_some_and(|field| !field.enum_values.is_empty())
            {
                property_type = PropertyType::Enum;
            }
            let value_type = match property_type {
                PropertyType::Text => "text",
                PropertyType::Number => "number",
                PropertyType::Boolean => "boolean",
                PropertyType::Date => "date",
                PropertyType::Datetime => "datetime",
                PropertyType::Link => "link",
                PropertyType::Enum => "enum",
                PropertyType::List => "list",
            };
            let value_text = p
                .value
                .as_str()
                .map(str::to_string)
                .or_else(|| p.value.as_bool().map(|v| v.to_string()));
            let merge_field = resolved.fields.get(&p.key).or_else(|| {
                resolved
                    .fields
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(&p.key))
                    .map(|(_, field)| field)
            });
            let merge_type = merge_field
                .and_then(|field| field.value_type)
                .unwrap_or(property_type);
            let value_int = (property_type == PropertyType::Number)
                .then(|| integer_beyond_double(&p.value))
                .flatten();
            // The table forbids both number columns at once.
            let value_num = if value_int.is_some() {
                None
            } else {
                p.value.as_f64().or_else(|| {
                    merge_field
                        .filter(|field| matches!(field.merge.as_str(), "min" | "max"))
                        .and_then(|_| indexed_value_number(merge_type, &p.value))
                })
            };
            let catalog_unset = p.origin == PropertyOrigin::Catalog
                && options
                    .app_properties
                    .get(p.block_id.as_deref().unwrap_or(entry.path.as_str()))
                    .is_some_and(|entries| {
                        entries.iter().any(|entry| {
                            entry.key.eq_ignore_ascii_case(&p.key)
                                && entry
                                    .state
                                    .value
                                    .as_ref()
                                    .is_some_and(is_catalog_unset_value)
                        })
                    });
            // Non-text enum values keep their JSON type: text alone would drop numbers.
            let value_json = catalog_unset
                .then(|| r#"{"unset":true}"#.to_string())
                .or_else(|| {
                    (matches!(property_type, PropertyType::List | PropertyType::Link)
                        || (property_type == PropertyType::Enum && !p.value.is_string()))
                    .then(|| p.value.to_string())
                });
            stmt.execute(params![
                id,
                p.block_id.as_deref().unwrap_or(&id),
                p.key,
                origin,
                value_type,
                value_text,
                value_num,
                value_int,
                value_json,
                p.value_span.as_ref().map(|s| s.start),
                p.value_span.as_ref().map(|s| s.end),
                p.conflicted,
                conflict_kind
            ])?;
        }
        drop(stmt);
        let mut stmt=tx.prepare_cached("INSERT INTO diagnostics(file_id,scope_id,code,severity,message,source_tag,byte_start,byte_end) VALUES(?1,?2,?3,'warning',?4,'metadata',?5,?6)")?;
        for d in &metadata.diagnostics {
            stmt.execute(params![
                id,
                d.block_id,
                d.code,
                d.message,
                d.span.as_ref().map(|s| s.start),
                d.span.as_ref().map(|s| s.end)
            ])?;
        }
        let mut rule_stmt = tx.prepare_cached(
            "INSERT INTO field_rules(file_id,key,value_type,items_json,object_value,relation_cardinality,merge_mode,storage,schema_id,
              default_json,placement,enum_json,minimum,maximum,auto_link,
              canonicalize_aliases,widget,formula,mirror,disambiguate_json,relation,
              display_order,required,prompt)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24)",
        )?;
        let mut field_keys = resolved.field_order.clone();
        for key in resolved.fields.keys() {
            if !field_keys.contains(key) {
                field_keys.push(key.clone());
            }
        }
        for (display_order, key) in field_keys.iter().enumerate() {
            let Some(field) = resolved.fields.get(key) else {
                continue;
            };
            let value_type = match field.value_type.unwrap_or(PropertyType::Text) {
                PropertyType::Text => "text",
                PropertyType::Number => "number",
                PropertyType::Boolean => "boolean",
                PropertyType::Date => "date",
                PropertyType::Datetime => "datetime",
                PropertyType::Link => "link",
                PropertyType::Enum => "enum",
                PropertyType::List => "list",
            };
            let merge = field.merge.as_str();
            let storage = if field.storage == "app" {
                "app"
            } else {
                "markdown"
            };
            rule_stmt.execute(params![
                id,
                key,
                value_type,
                field.items.as_ref().map(Value::to_string),
                field.value_type.is_none(),
                field
                    .relation_cardinality
                    .map(|cardinality| match cardinality {
                        crate::metadata::RelationCardinality::One => "one",
                        crate::metadata::RelationCardinality::Many => "many",
                    }),
                merge,
                storage,
                resolved.field_sources.get(key),
                field.default.as_ref().map(Value::to_string),
                field.placement,
                Value::Array(field.enum_values_for_control()).to_string(),
                field.minimum,
                field.maximum,
                field.auto_link,
                field.canonicalize_aliases,
                field.widget,
                field.formula,
                field.mirror,
                serde_json::to_string(&field.disambiguate_by).unwrap_or_else(|_| "[]".into()),
                field.relation,
                display_order as i64,
                resolved.required.contains(key),
                field.prompt,
            ])?;
        }
        drop(rule_stmt);
        let preliminary_validation = options
            .schemas
            .validate_with_diagnostic_count(&resolved, &metadata, 0);
        let warning_count = |code: &str| !code.ends_with("_info");
        let non_shape_schema_count = preliminary_validation
            .iter()
            .filter(|diagnostic| warning_count(&diagnostic.code))
            .filter(|diagnostic| !diagnostic.code.starts_with("shape_"))
            .count();
        let existing_diagnostic_count = metadata.diagnostics.len()
            + analysis.diagnostics.len()
            + usize::from(options.lossy)
            + resolved
                .diagnostics
                .iter()
                .filter(|diagnostic| warning_count(&diagnostic.code))
                .count()
            + non_shape_schema_count;
        let validation_diagnostics = options.schemas.validate_with_diagnostic_count(
            &resolved,
            &metadata,
            existing_diagnostic_count,
        );
        let schema_diagnostics = resolved
            .diagnostics
            .iter()
            .chain(validation_diagnostics.iter())
            .collect::<Vec<_>>();
        let mut diag_stmt = tx.prepare_cached(
            "INSERT INTO diagnostics(file_id,code,severity,message,source_tag,schema_id,key,byte_start,byte_end)
             VALUES(?1,?2,?3,?4,'metadata',?5,?6,?7,?8)",
        )?;
        for diagnostic in schema_diagnostics {
            diag_stmt.execute(params![
                id,
                diagnostic.code,
                severity(&diagnostic.code),
                diagnostic.message,
                diagnostic.schema_id,
                diagnostic.key,
                diagnostic.span.as_ref().map(|span| span.start),
                diagnostic.span.as_ref().map(|span| span.end),
            ])?;
        }
        if options.schemas.describes_blocks() {
            let (diagnostics, fields) = check_blocks(
                options.schemas,
                analysis,
                options.block_ids,
                &metadata.properties,
            );
            for (block_id, fields) in fields {
                tx.prepare_cached(
                    "INSERT OR REPLACE INTO block_field_rules(block_id,file_id,fields_json) VALUES(?1,?2,?3)",
                )?
                .execute(params![
                    block_id,
                    id,
                    serde_json::to_string(&fields)
                        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?
                ])?;
            }
            let mut stmt = tx.prepare_cached(
                "INSERT INTO diagnostics(file_id,scope_id,code,severity,message,source_tag,schema_id,key,byte_start,byte_end)
                 VALUES(?1,?2,?3,?4,?5,'metadata',?6,?7,?8,?9)",
            )?;
            for (block_id, diagnostic) in diagnostics {
                stmt.execute(params![
                    id,
                    block_id,
                    diagnostic.code,
                    severity(&diagnostic.code),
                    diagnostic.message,
                    diagnostic.schema_id,
                    diagnostic.key,
                    diagnostic.span.as_ref().map(|span| span.start),
                    diagnostic.span.as_ref().map(|span| span.end),
                ])?;
            }
        }
        for (key, field) in &resolved.fields {
            if let Some(source) = &field.formula {
                match crate::formula::FormulaProgram::compile(source) {
                    Err(error) if crate::formula::unknown_metric_name(&error).is_some() => {}
                    Err(error) => {
                        diag_stmt.execute(params![
                            id,
                            "invalid_formula",
                            "warning",
                            format!("Formula for '{key}' could not compile: {error}"),
                            resolved.field_sources.get(key),
                            key,
                            Option::<u32>::None,
                            Option::<u32>::None,
                        ])?;
                    }
                    Ok(_) => {}
                }
            }
        }
    }
    let mut stmt = tx.prepare_cached(
        "INSERT INTO tasks(block_id,status_char,done,counts) VALUES(?1,?2,?3,?4)",
    )?;
    let mut status_diagnostic = tx.prepare_cached(
        "INSERT INTO diagnostics(file_id,code,severity,message,source_tag) VALUES(?1,'undeclared_task_status','info',?2,'file')",
    )?;
    for block in &analysis.blocks {
        if let Some(status) = block.task_status {
            let definition = options.task_statuses.classify(status);
            let done = definition.is_some_and(|definition| {
                definition.counts == crate::metadata::TaskStatusCounts::Complete
            });
            let counts = definition.is_none_or(|definition| {
                definition.counts != crate::metadata::TaskStatusCounts::Excluded
            });
            stmt.execute(params![
                options
                    .block_ids
                    .get(block.ordinal as usize)
                    .map(String::as_str)
                    .unwrap_or(""),
                status.to_string(),
                done,
                counts,
            ])?;
            if options.task_statuses.is_undeclared(status) {
                status_diagnostic.execute(params![
                    id,
                    format!(
                        "Task status '{status}' is not declared in .notes-app/tasks.json; it counts as open."
                    )
                ])?;
            }
        }
    }
    let mut stmt = tx.prepare_cached(
        "INSERT INTO links(source_file_id,target_raw,kind,line,wiki,source_block_id,byte_start,byte_end,target_anchor,is_embed,relation)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
    )?;
    for l in &analysis.links {
        let kind = serde_json::to_value(l.kind)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default();
        let block_id = {
            analysis
                .blocks
                .iter()
                .filter(|block| block.byte_start <= l.start && l.end <= block.byte_end)
                // A one-item list spans exactly its item: the item owns what is written
                // there, as it does a property.
                .min_by_key(|block| {
                    (
                        block.byte_end.saturating_sub(block.byte_start),
                        block.kind == "list",
                    )
                })
                .and_then(|block| options.block_ids.get(block.ordinal as usize))
        };
        // `target_file_id` is filled once every note of the pass is indexed.
        let anchor = l.target.split_once('#').map(|(_, anchor)| anchor);
        stmt.execute(params![
            id,
            l.target,
            kind,
            l.line,
            l.wiki,
            block_id,
            l.start,
            l.end,
            anchor,
            l.kind == LinkKind::Embed,
            l.relation,
        ])?;
    }
    let mut stmt = tx.prepare_cached(
        "INSERT INTO reference_links(source_file_id, work_id, article_id, line) VALUES(?1, ?2, ?3, ?4)",
    )?;
    for c in &analysis.citations {
        stmt.execute(params![id, c.work_id, c.article_id, c.line])?;
    }
    let fm_value = fm.and_then(|f| f.value.as_ref());
    let mut stmt =
        tx.prepare_cached("INSERT INTO tags(file_id, tag, key, line) VALUES(?1, ?2, ?3, ?4)")?;
    for t in frontmatter_tags(fm_value) {
        stmt.execute(params![id, t, t.to_lowercase(), None::<u32>])?;
    }
    for t in &analysis.tags {
        stmt.execute(params![id, t.name, t.name.to_lowercase(), t.line])?;
    }
    let mut stmt =
        tx.prepare_cached("INSERT INTO aliases(file_id, alias, key) VALUES(?1, ?2, ?3)")?;
    let aliases = frontmatter_aliases(fm_value);
    for a in &aliases {
        stmt.execute(params![id, a, a.to_lowercase()])?;
    }
    super::overlay::write_note_overlay(tx, &id, &title, &aliases)?;
    let mut stmt = tx.prepare_cached(
        "INSERT INTO diagnostics(file_id, code, severity, message, source_tag) VALUES(?1, ?2, 'warning', ?3, 'file')",
    )?;
    if options.lossy {
        stmt.execute(params![
            id,
            DiagnosticKind::NotUtf8.as_str(),
            "Not valid UTF-8: shown with replacement characters and read-only."
        ])?;
    }
    for (kind, message) in &analysis.diagnostics {
        stmt.execute(params![id, kind.as_str(), message])?;
    }
    refresh_note_query_caches(tx, &id, analysis, options.block_ids)?;
    Ok(id)
}

pub(super) fn rebuild_note_query_cache_indexes(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE INDEX cache_block_ancestry_by_ancestor
           ON cache_block_ancestry(ancestor_id,block_id);
         CREATE INDEX cache_effective_properties_by_key
           ON cache_effective_properties(key,scope_id);",
    )
}

/// Every text and number a front matter value holds, keys left out.
fn search_values(value: &serde_json::Value, into: &mut Vec<String>) {
    match value {
        serde_json::Value::String(text) => into.push(text.clone()),
        serde_json::Value::Number(number) => into.push(number.to_string()),
        serde_json::Value::Array(items) => items.iter().for_each(|item| search_values(item, into)),
        serde_json::Value::Object(map) => map.values().for_each(|item| search_values(item, into)),
        _ => {}
    }
}

fn severity(code: &str) -> &'static str {
    if code.ends_with("_info") {
        "info"
    } else {
        "warning"
    }
}

/// What the block schemas say about one block, and the fields they declare for it.
type BlockChecks = (
    Vec<(String, crate::metadata::SchemaDiagnostic)>,
    Vec<(
        String,
        std::collections::BTreeMap<String, crate::metadata::FieldSchema>,
    )>,
);

/// Matches each block that has properties or tags of its own against the block schemas.
fn check_blocks(
    schemas: &crate::metadata::SchemaRegistry,
    analysis: &crate::markdown::Analysis,
    block_ids: &[String],
    properties: &[crate::metadata::ExtractedProperty],
) -> BlockChecks {
    // A tag belongs to the smallest block its line is in.
    let mut tags = HashMap::<usize, Vec<String>>::new();
    for tag in &analysis.tags {
        let owner = analysis
            .blocks
            .iter()
            .filter(|block| (block.line_start..=block.line_end).contains(&tag.line))
            .min_by_key(|block| (block.line_end - block.line_start, block.kind == "list"));
        if let Some(block) = owner {
            tags.entry(block.ordinal as usize)
                .or_default()
                .push(tag.name.clone());
        }
    }
    let mut found = Vec::new();
    let mut fields = Vec::new();
    for (ordinal, block_id) in block_ids.iter().enumerate() {
        let own = properties
            .iter()
            .filter(|property| property.block_id.as_ref() == Some(block_id))
            .map(|property| crate::metadata::ExtractedProperty {
                block_id: None,
                ..property.clone()
            })
            .collect::<Vec<_>>();
        let tags = tags.get(&ordinal).map(Vec::as_slice).unwrap_or_default();
        if own.is_empty() && tags.is_empty() {
            continue;
        }
        let resolved = schemas.resolve_block(&own, tags);
        if resolved.matched.is_empty() {
            continue;
        }
        let metadata = crate::metadata::Metadata {
            properties: own,
            diagnostics: Vec::new(),
        };
        let checked = schemas.validate(&resolved, &metadata);
        if !resolved.fields.is_empty() {
            fields.push((block_id.clone(), resolved.fields.clone()));
        }
        found.extend(
            resolved
                .diagnostics
                .into_iter()
                .chain(checked)
                .map(|diagnostic| (block_id.clone(), diagnostic)),
        );
    }
    (found, fields)
}
