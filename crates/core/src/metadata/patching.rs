//! The patch path: property patches, previews, line endings, portable blocks and task toggles.

use super::*;

pub(super) fn patch_source(
    source: &str,
    analysis: &Analysis,
    block_ids: &[String],
    metadata: &Metadata,
    target: &PropertyTarget,
    key: &str,
    patch: &PropertyPatch,
) -> Result<String> {
    if let PropertyPatch::Batch(entries) = patch {
        if !matches!(target, PropertyTarget::File) || entries.is_empty() {
            return Err(Error::UnsafePatch(
                "a property batch must contain file-level edits".into(),
            ));
        }
        let mut current = source.to_string();
        for entry in entries {
            let analysis = analyze(&current);
            let metadata = extract_properties(&current, &analysis, block_ids);
            if entry.key.trim().is_empty() {
                return Err(Error::UnsafePatch(
                    "a property batch contains an empty key".into(),
                ));
            }
            let operation = match &entry.operation {
                PropertyPatchOperation::Set(value) => PropertyPatch::Set(value.clone()),
                PropertyPatchOperation::Add(value) => PropertyPatch::Add(value.clone()),
                PropertyPatchOperation::SetListItem(item) => {
                    PropertyPatch::SetListItem(item.clone())
                }
                PropertyPatchOperation::RemoveListItem(index) => {
                    PropertyPatch::RemoveListItem(*index)
                }
            };
            current = patch_source(
                &current, &analysis, block_ids, &metadata, target, &entry.key, &operation,
            )?;
        }
        return Ok(current);
    }

    // File-scope edits land in the front matter, unless the property is a line in the body.
    let in_front_matter = matches!(target, PropertyTarget::File)
        && metadata
            .properties
            .iter()
            .filter(|p| p.block_id.is_none() && p.key.eq_ignore_ascii_case(key))
            .all(|p| p.origin == PropertyOrigin::Frontmatter);
    // An inline value cannot hold the spaces around it, so they are not written.
    let trimmed = |value: &Value| match value {
        Value::String(text) if !in_front_matter => {
            Value::String(text.trim_matches([' ', '\t']).into())
        }
        other => other.clone(),
    };
    let patch = &match patch {
        PropertyPatch::Set(value) => PropertyPatch::Set(trimmed(value)),
        PropertyPatch::Add(value) => PropertyPatch::Add(trimmed(value)),
        other => other.clone(),
    };
    let write = |patch: &PropertyPatch| {
        write_patch(source, analysis, block_ids, metadata, target, key, patch)
    };
    let patched = write(patch)?;
    if patched == source {
        return Ok(patched);
    }
    if in_front_matter {
        check_front_matter_patch(source, &patched, key)?;
    }
    let after = extract_properties(&patched, &analyze(&patched), block_ids);
    check_read_back(metadata, &after, target, key, patch)?;
    // A value written into the body is Markdown there, so the rest of the note is compared
    // with the same edit writing a value that cannot mean anything.
    if !in_front_matter && let Some(neutral) = neutral_patch(patch) {
        check_body_value(&write(&neutral)?, &patched, block_ids, target, key)?;
    }
    Ok(patched)
}

/// Makes the edit a single (non-batch) patch asks for; `patch_source` checks the result.
fn write_patch(
    source: &str,
    analysis: &Analysis,
    block_ids: &[String],
    metadata: &Metadata,
    target: &PropertyTarget,
    key: &str,
    patch: &PropertyPatch,
) -> Result<String> {
    let offsets = SourceOffsetMap::new(source.as_bytes())
        .map_err(|error| Error::UnsafePatch(format!("source cannot be mapped safely: {error}")))?;
    let matches: Vec<_> = metadata
        .properties
        .iter()
        .filter(|p| {
            p.key.eq_ignore_ascii_case(key)
                && match target {
                    PropertyTarget::File => p.block_id.is_none(),
                    PropertyTarget::Block(id) => p.block_id.as_deref() == Some(id),
                }
        })
        .collect();
    if matches.iter().any(|p| p.conflicted) || matches.len() > 1 {
        return Err(Error::UnsafePatch(format!(
            "property '{key}' has duplicate values in this scope"
        )));
    }
    match (patch, matches.first()) {
        (PropertyPatch::SetListItem(_), None) => Err(Error::UnsafePatch(format!(
            "property '{key}' does not exist in this scope"
        ))),
        (PropertyPatch::SetListItem(item), Some(property)) => {
            let items = property
                .value
                .as_array()
                .ok_or_else(|| Error::UnsafePatch(format!("property '{key}' is not a list")))?;
            if item.index > items.len() {
                return Err(Error::UnsafePatch(format!(
                    "property '{key}' has no item at index {}",
                    item.index
                )));
            }
            if !(item.value.is_null()
                || item.value.is_string()
                || item.value.is_number()
                || item.value.is_boolean())
            {
                return Err(Error::UnsafePatch(
                    "inspector list items must stay scalar values".into(),
                ));
            }
            let span = property.value_span.as_ref().ok_or_else(|| {
                Error::UnsafePatch("this list's formatting cannot be patched safely".into())
            })?;
            let item_spans = list_item_spans(source, span)?;
            if item_spans.len() != items.len() {
                return Err(Error::UnsafePatch(
                    "list item source spans do not match the parsed list".into(),
                ));
            }
            if item.index == items.len() {
                return append_list_item(source, &offsets, span, &item_spans, &item.value);
            }
            let current = items.get(item.index).ok_or_else(|| {
                Error::UnsafePatch(format!(
                    "property '{key}' has no item at index {}",
                    item.index
                ))
            })?;
            if current == &item.value {
                return Ok(source.to_string());
            }
            if !current.is_null()
                && !(current.is_string() || current.is_number() || current.is_boolean())
            {
                return Err(Error::UnsafePatch(
                    "nested list items cannot be edited by the inspector".into(),
                ));
            }
            let range = item_spans.get(item.index).ok_or_else(|| {
                Error::UnsafePatch("this list item has no safe source span".into())
            })?;
            let original = source.get(range.clone()).ok_or_else(|| {
                Error::UnsafePatch("this list item has an invalid source span".into())
            })?;
            if original.trim_start().starts_with('&') || original.trim_start().starts_with('!') {
                return Err(Error::UnsafePatch(
                    "anchored or tagged list items cannot be edited safely".into(),
                ));
            }
            let mut serialized = serialize_list_item(&item.value);
            if range.start > 0 && source.as_bytes().get(range.start - 1) == Some(&b'-') {
                serialized.insert(0, ' ');
            }
            // An empty item's span ends where its comment starts, and `#` needs the space.
            if range.is_empty() && source.as_bytes().get(range.end) == Some(&b'#') {
                serialized.push(' ');
            }
            replace_source_span(&offsets, range.clone(), &serialized)
        }
        (PropertyPatch::RemoveListItem(_), None) => Err(Error::UnsafePatch(format!(
            "property '{key}' does not exist in this scope"
        ))),
        (PropertyPatch::RemoveListItem(index), Some(property)) => {
            let items = property
                .value
                .as_array()
                .ok_or_else(|| Error::UnsafePatch(format!("property '{key}' is not a list")))?;
            if *index >= items.len() {
                return Err(Error::UnsafePatch(format!(
                    "property '{key}' has no item at index {index}"
                )));
            }
            let span = property.value_span.as_ref().ok_or_else(|| {
                Error::UnsafePatch("this list's formatting cannot be patched safely".into())
            })?;
            let item_spans = list_item_spans(source, span)?;
            if item_spans.len() != items.len() {
                return Err(Error::UnsafePatch(
                    "list item source spans do not match the parsed list".into(),
                ));
            }
            remove_list_item(source, &offsets, span, &item_spans, *index)
        }
        (PropertyPatch::Set(_), None) => Err(Error::UnsafePatch(format!(
            "property '{key}' does not exist in this scope"
        ))),
        (PropertyPatch::Set(value), Some(property)) => {
            if property.value == *value {
                return Ok(source.to_string());
            }
            let span = property.value_span.as_ref().ok_or_else(|| {
                Error::UnsafePatch("this value's formatting cannot be patched safely".into())
            })?;
            let (start, end) = (span.start as usize, span.end as usize);
            let bytes = source.as_bytes();
            let old = source.get(start..end).unwrap_or_default();
            let mut serialized = match value {
                Value::String(text) if old.starts_with('\'') && !text.contains(['\n', '\r']) => {
                    format!("'{}'", text.replace('\'', "''"))
                }
                Value::String(text) if old.starts_with('"') => {
                    Value::from(text.as_str()).to_string()
                }
                _ => serialize_patch_value(value, property.origin),
            };
            // Blank first line (`key:`, `key: # note`, or `key:` over a block list):
            // keep the colon separated from the value and the comment valid.
            if start > 0 && bytes[start - 1] == b':' {
                serialized.insert(0, ' ');
            }
            // `#` starts a comment and `^` a block anchor: both need the space.
            if start == end && matches!(bytes.get(end), Some(b'#' | b'^')) {
                serialized.push(' ');
            }
            replace_source_span(&offsets, start..end, &serialized)
        }
        (PropertyPatch::Add(_), Some(_)) => Err(Error::UnsafePatch(format!(
            "property '{key}' already exists in this scope"
        ))),
        (PropertyPatch::Remove, None) => Ok(source.to_string()),
        (PropertyPatch::Remove, Some(property)) => replace_source_span(
            &offsets,
            property.remove_span.start as usize..property.remove_span.end as usize,
            "",
        ),
        (PropertyPatch::Add(value), None) => {
            let serialized = serialize_patch_value(
                value,
                match target {
                    PropertyTarget::File => PropertyOrigin::Frontmatter,
                    PropertyTarget::Block(_) => PropertyOrigin::Line,
                },
            );
            match target {
                PropertyTarget::File => {
                    let lines = line_table(source);
                    if let Some((_, fm_end)) = frontmatter_bounds(source, &lines) {
                        let newline = newline_for(&offsets);
                        let insert = fm_end;
                        let text = format!("{}: {serialized}{newline}", yaml_string(key));
                        replace_source_span(&offsets, insert..insert, &text)
                    } else {
                        let bom = usize::from(source.starts_with('\u{feff}')) * 3;
                        let newline = newline_for(&offsets);
                        let prefix = format!(
                            "---{newline}{}: {serialized}{newline}---{newline}",
                            yaml_string(key)
                        );
                        replace_source_span(&offsets, bom..bom, &prefix)
                    }
                }
                PropertyTarget::Block(id) => {
                    let ordinal = block_ids
                        .iter()
                        .position(|block_id| block_id == id)
                        .ok_or_else(|| {
                            Error::UnsafePatch("target block has no current source range".into())
                        })?;
                    let block = analysis.blocks.get(ordinal).ok_or_else(|| {
                        Error::UnsafePatch("target block has no current source range".into())
                    })?;
                    let refused = || {
                        Error::UnsafePatch(format!(
                            "a property line added here would not belong to this {}",
                            block.kind
                        ))
                    };
                    // After a table, HTML or a list the line joins something else.
                    if !matches!(
                        block.kind,
                        "heading" | "paragraph" | "list_item" | "quote" | "callout" | "footnote"
                    ) {
                        return Err(refused());
                    }
                    let newline = newline_for(&offsets);
                    let lines = line_table(source);
                    let mut at = (block.byte_end as usize).min(source.len());
                    let insertion = if block.kind == "heading" {
                        // A heading's properties are the `key:: value` paragraph directly
                        // after it. Add to the end of that paragraph so the existing ones
                        // stay attached; otherwise start one, separated from what follows.
                        let last_property = metadata
                            .properties
                            .iter()
                            .filter(|p| {
                                p.block_id.as_deref() == Some(id.as_str())
                                    && matches!(p.origin, PropertyOrigin::Line)
                            })
                            .filter_map(|p| p.value_span.as_ref().map(|span| span.start as usize))
                            .max();
                        if let Some(start) = last_property {
                            at = lines
                                .iter()
                                .find(|(line_start, line_end, _)| {
                                    start >= *line_start && start <= *line_end
                                })
                                .map(|(_, line_end, _)| *line_end)
                                .ok_or_else(|| {
                                    Error::UnsafePatch(
                                        "the heading's property line is outside the source".into(),
                                    )
                                })?;
                            format!("{newline}{key}:: {serialized}")
                        } else {
                            let text_follows = lines.get(block.line_end as usize).is_some_and(
                                |(start, end, _)| !source[*start..*end].trim().is_empty(),
                            );
                            if text_follows {
                                format!("{newline}{key}:: {serialized}{newline}")
                            } else {
                                format!("{newline}{key}:: {serialized}")
                            }
                        }
                    } else if block.kind == "list_item"
                        && anchor_line(source, analysis, block) != block.line_end
                    {
                        return Err(Error::UnsafePatch(
                            "this list item has nested items, so a property line would attach to \
                             a nested item"
                                .into(),
                        ));
                    } else {
                        format!("{newline}{key}:: {serialized}")
                    };
                    if !source.is_char_boundary(at) {
                        return Err(Error::UnsafePatch(
                            "target block ends inside a UTF-8 character".into(),
                        ));
                    }
                    // An anchor stays the last token of its block (D142), so the new line goes
                    // before one that ends it. A heading's own line keeps its anchor.
                    let from = block
                        .anchor
                        .as_deref()
                        .filter(|_| block.kind != "heading")
                        .and_then(|anchor| {
                            let text = source[..at].trim_end_matches([' ', '\t']);
                            let before = text.strip_suffix(&format!("^{anchor}"))?;
                            before
                                .ends_with([' ', '\t'])
                                .then(|| before.trim_end_matches([' ', '\t']).len())
                        })
                        .unwrap_or(at);
                    let insertion = format!("{insertion}{}", &source[from..at]);
                    let patched = replace_source_span(&offsets, from..at, &insertion)?;
                    // A nested fence, or a key that lines cannot spell, leaves it unread.
                    let analysis = analyze(&patched);
                    if !extract_properties(&patched, &analysis, block_ids)
                        .properties
                        .iter()
                        .any(|p| p.block_id.as_ref() == Some(id) && p.key.eq_ignore_ascii_case(key))
                    {
                        return Err(refused());
                    }
                    Ok(patched)
                }
            }
        }
        (PropertyPatch::Batch(_), _) => Err(Error::UnsafePatch(
            "nested property batches are not supported".into(),
        )),
    }
}

/// Explicitly normalizes a note to LF while preserving a UTF-8 BOM and all non-newline
/// bytes. The exact source revision is checked before the atomic save.
pub fn normalize_line_endings(vault: &Vault, path: &str, base: &Revision) -> Result<Edit> {
    let file = vault.read_note(path)?;
    if file.revision.hash != base.hash {
        return Ok(Edit {
            outcome: SaveOutcome::Conflict {
                disk: file.revision,
            },
            identity_error: None,
        });
    }
    let source = file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(path.to_string()))?;
    let offsets = SourceOffsetMap::new(source.as_bytes())
        .map_err(|error| Error::UnsafePatch(format!("source cannot be mapped safely: {error}")))?;
    let normalized = offsets.normalize_to_lf();
    let outcome = vault.save_note(path, &normalized, base)?;
    Ok(Edit {
        outcome,
        identity_error: None,
    })
}

/// Adds a deterministic authored anchor to the block identified at `base`. A stale
/// revision never writes Markdown or records an alias. Catalog identity bookkeeping
/// follows the successful Markdown commit.
pub fn make_block_portable(
    vault: &Vault,
    catalog: &Catalog,
    path: &str,
    base: &Revision,
    block_id: &str,
) -> Result<PortableEdit> {
    let file = vault.read_note(path)?;
    if file.revision.hash != base.hash {
        return Ok(PortableEdit::Conflict {
            disk: file.revision,
        });
    }
    let source = file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(path.to_string()))?;
    let offsets = SourceOffsetMap::new(source.as_bytes())
        .map_err(|error| Error::UnsafePatch(format!("source cannot be mapped safely: {error}")))?;
    catalog.refresh()?;
    let analysis = analyze(source);
    let fingerprints = catalog.fingerprints(path, source, &analysis);
    let raw_ids = catalog.identities_or_provisional(&fingerprints, source)?;
    let wanted = catalog.resolve_handle(block_id)?;
    let matches = raw_ids
        .iter()
        .enumerate()
        .filter_map(|(ordinal, id)| {
            (catalog.resolve_identity(id).ok().as_deref() == Some(wanted.as_str()))
                .then_some(ordinal)
        })
        .collect::<Vec<_>>();
    let [ordinal] = matches.as_slice() else {
        return Err(if matches.is_empty() {
            Error::BlockGone("the target block is no longer present in this revision".into())
        } else {
            Error::BlockAmbiguous("the target block identity is ambiguous in this note".into())
        });
    };
    let ordinal = *ordinal;
    let block = analysis
        .blocks
        .get(ordinal)
        .ok_or_else(|| Error::BlockGone("the target block is no longer present".into()))?;
    if block.kind == "heading" {
        return Err(Error::BlockNotPortable(
            "headings cannot carry authored block anchors".into(),
        ));
    }
    if let Some(anchor) = block.anchor.as_deref() {
        if block.anchor_status != Some(AnchorStatus::Primary) {
            return Err(Error::DuplicateAnchor(
                "the target block has a duplicate authored anchor".into(),
            ));
        }
        return Ok(PortableEdit::Saved {
            revision: file.revision,
            anchor: anchor.to_string(),
            already_portable: true,
            identity_warning: None,
        });
    }
    let fingerprint = fingerprints
        .get(ordinal)
        .ok_or_else(|| Error::UnsafePatch("the target block fingerprint is missing".into()))?;
    let anchor = unique_portable_anchor(fingerprint, &analysis, ordinal)?;
    let edited = portable_anchor_edit(source, &offsets, &analysis, block, &anchor)?;
    let before = snapshot_block_identities(catalog, path, source);
    let outcome = vault.save_note(path, &edited, base)?;
    match outcome {
        SaveOutcome::Saved { revision } => {
            let carry = AppEdit {
                kept: None,
                target: Some(ordinal),
            };
            let identity_warning = catalog
                .mint_identity(fingerprint)
                .and_then(|_| carry_app_edit(catalog, &before, path, &edited, carry))
                .err()
                .map(|error| error.to_string());
            Ok(PortableEdit::Saved {
                revision,
                anchor,
                already_portable: false,
                identity_warning,
            })
        }
        SaveOutcome::Conflict { disk } => Ok(PortableEdit::Conflict { disk }),
    }
}

/// Applies one property change to a note after checking its exact Markdown revision.
/// Existing YAML formatting, comments, and all unrelated bytes are preserved.
pub fn patch_property(
    vault: &Vault,
    catalog: &Catalog,
    path: &str,
    base: &Revision,
    target: PropertyTarget,
    key: &str,
    patch: PropertyPatch,
) -> Result<Edit> {
    let file = vault.read_note(path)?;
    if file.revision.hash != base.hash {
        return Ok(Edit {
            outcome: SaveOutcome::Conflict {
                disk: file.revision,
            },
            identity_error: None,
        });
    }
    let source = file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(path.to_string()))?;
    catalog.refresh()?;
    let prepared =
        prepare_property_patch_source(vault.root(), catalog, path, source, &target, key, &patch)?;
    let before = snapshot_block_identities(catalog, path, source);
    let outcome = vault.save_note(path, &prepared.text, base)?;
    let mut identity_error = None;
    if matches!(outcome, SaveOutcome::Saved { .. }) {
        let edit = AppEdit {
            kept: None,
            target: prepared.identity.map(|(_, ordinal, _)| ordinal),
        };
        identity_error = carry_app_edit(catalog, &before, path, &prepared.text, edit).err();
    }
    Ok(Edit {
        outcome,
        identity_error,
    })
}

/// Prepares the same revision-checked property patch for an open editor session. The
/// returned coordinates apply to the supplied LF editor document; writing still goes
/// through `save_note_edits`, which checks the base revision and maps them to exact bytes.
#[allow(clippy::too_many_arguments)]
pub fn preview_property_patch(
    vault: &Vault,
    catalog: &Catalog,
    path: &str,
    base: &Revision,
    source: &str,
    target: PropertyTarget,
    key: &str,
    patch: PropertyPatch,
) -> Result<Option<Vec<SourceEdit>>> {
    let file = vault.read_note(path)?;
    if file.revision.hash != base.hash {
        return Ok(None);
    }
    catalog.refresh()?;
    let prepared =
        prepare_property_patch_source(vault.root(), catalog, path, source, &target, key, &patch)?;
    Ok(Some(
        single_editor_edit(source, &prepared.text).map_or_else(Vec::new, |edit| vec![edit]),
    ))
}

/// Exact post-patch text for a revision-checked internal transaction. The caller can
/// journal its expected hash before the write, so a retry distinguishes the app's own
/// destination write from a later external edit.
pub(crate) fn preview_property_patch_text(
    vault: &Vault,
    catalog: &Catalog,
    path: &str,
    base: &Revision,
    target: PropertyTarget,
    key: &str,
    patch: PropertyPatch,
) -> Result<Option<String>> {
    let file = vault.read_note(path)?;
    if file.revision.hash != base.hash {
        return Ok(None);
    }
    let source = file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(path.to_string()))?;
    catalog.refresh()?;
    let prepared =
        prepare_property_patch_source(vault.root(), catalog, path, source, &target, key, &patch)?;
    Ok(Some(prepared.text))
}

pub(super) fn prepare_property_patch_source(
    vault_root: &Path,
    catalog: &Catalog,
    path: &str,
    source: &str,
    target: &PropertyTarget,
    key: &str,
    patch: &PropertyPatch,
) -> Result<PreparedPropertyPatch> {
    if let PropertyPatch::Batch(entries) = patch {
        if !matches!(target, PropertyTarget::File) || entries.is_empty() {
            return Err(Error::UnsafePatch(
                "a property batch must contain file-level edits".into(),
            ));
        }
        if entries.iter().any(|entry| entry.key.trim().is_empty()) {
            return Err(Error::UnsafePatch(
                "a property batch contains an empty key".into(),
            ));
        }
    }

    let analysis = analyze(source);
    let fingerprints = catalog.fingerprints(path, source, &analysis);
    let mut raw_ids = catalog.identities_or_provisional(&fingerprints, source)?;
    let target_ordinal = match &target {
        PropertyTarget::File => None,
        PropertyTarget::Block(id) => {
            let wanted = catalog.resolve_handle(id)?;
            Some(
                raw_ids
                    .iter()
                    .position(|candidate| {
                        catalog.resolve_identity(candidate).ok().as_deref() == Some(wanted.as_str())
                    })
                    .ok_or_else(|| {
                        Error::UnsafePatch(
                            "the target block is no longer present in this revision".into(),
                        )
                    })?,
            )
        }
    };
    let validation_metadata = extract_properties(source, &analysis, &raw_ids);
    let body_tags = analysis
        .tags
        .iter()
        .map(|tag| tag.name.clone())
        .collect::<Vec<_>>();
    let schemas = SchemaRegistry::load(vault_root)?;
    let resolved = schemas.resolve_with_tags(path, &validation_metadata.properties, &body_tags);
    if let PropertyPatch::Batch(entries) = patch {
        let derivations = crate::derivations::DerivationRegistry::load(vault_root);
        let derived_fields = derivations
            .rules
            .iter()
            .flat_map(|rule| rule.set.keys())
            .collect::<Vec<_>>();
        for entry in entries {
            let field = resolved
                .fields
                .iter()
                .find_map(|(field_key, field)| {
                    field_key.eq_ignore_ascii_case(&entry.key).then_some(field)
                })
                .ok_or_else(|| {
                    Error::UnsafePatch(format!(
                        "property '{}' is not declared by the matching schema",
                        entry.key
                    ))
                })?;
            if field.formula.is_some()
                || derived_fields
                    .iter()
                    .any(|key| key.eq_ignore_ascii_case(&entry.key))
                || field.storage != "markdown"
            {
                return Err(Error::UnsafePatch(format!(
                    "property '{}' cannot be included in a Markdown property batch",
                    entry.key
                )));
            }
            validate_property_placement(&field.storage, field.placement.as_deref(), target)?;
        }
    } else if let Some(field) = resolved
        .fields
        .iter()
        .find_map(|(field_key, field)| field_key.eq_ignore_ascii_case(key).then_some(field))
    {
        validate_property_placement(&field.storage, field.placement.as_deref(), target)?;
    }
    // An edit aimed at one block is the moment that block needs a durable identity.
    if let Some(ordinal) = target_ordinal
        && raw_ids[ordinal].starts_with(crate::catalog::PROVISIONAL_PREFIX)
    {
        raw_ids[ordinal] = catalog.mint_identity(&fingerprints[ordinal])?;
    }
    let block_ids = raw_ids
        .iter()
        .map(|id| catalog.resolve_identity(id))
        .collect::<Result<Vec<_>>>()?;
    let identity = target_ordinal.and_then(|ordinal| {
        fingerprints
            .get(ordinal)
            .cloned()
            .map(|old| (block_ids[ordinal].clone(), ordinal, old))
    });
    let resolved_target = match target_ordinal {
        None => PropertyTarget::File,
        Some(ordinal) => PropertyTarget::Block(block_ids[ordinal].clone()),
    };
    let metadata = extract_properties(source, &analysis, &block_ids);
    let text = patch_source(
        source,
        &analysis,
        &block_ids,
        &metadata,
        &resolved_target,
        key,
        patch,
    )?;
    Ok(PreparedPropertyPatch { text, identity })
}

/// Prepares one migration property patch without minting block identities or writing a
/// note. The migration runner journals the resulting text before its revision-checked save.
pub(crate) fn migration_property_patch_text(
    catalog: &Catalog,
    _path: &str,
    source: &str,
    ids: &[String],
    target: PropertyTarget,
    key: &str,
    patch: PropertyPatch,
) -> Result<String> {
    let analysis = analyze(source);
    let block_ids = ids
        .iter()
        .map(|id| catalog.resolve_identity(id))
        .collect::<Result<Vec<_>>>()?;
    let target = match target {
        PropertyTarget::File => PropertyTarget::File,
        PropertyTarget::Block(id) => {
            let wanted = catalog.resolve_identity(&id)?;
            let ordinal = block_ids
                .iter()
                .position(|candidate| candidate == &wanted)
                .ok_or_else(|| Error::BlockGone("the target block is no longer present".into()))?;
            PropertyTarget::Block(block_ids[ordinal].clone())
        }
    };
    let metadata = extract_properties(source, &analysis, &block_ids);
    patch_source(
        source, &analysis, &block_ids, &metadata, &target, key, &patch,
    )
}

pub(super) fn single_editor_edit(before: &str, after: &str) -> Option<SourceEdit> {
    if before == after {
        return None;
    }
    let left: Vec<char> = before.chars().collect();
    let right: Vec<char> = after.chars().collect();
    let mut prefix = 0;
    while prefix < left.len() && prefix < right.len() && left[prefix] == right[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < left.len() - prefix
        && suffix < right.len() - prefix
        && left[left.len() - suffix - 1] == right[right.len() - suffix - 1]
    {
        suffix += 1;
    }
    let from = left[..prefix]
        .iter()
        .map(|ch| ch.len_utf16())
        .sum::<usize>();
    let to = before.encode_utf16().count()
        - left[left.len() - suffix..]
            .iter()
            .map(|ch| ch.len_utf16())
            .sum::<usize>();
    Some(SourceEdit {
        from: u32::try_from(from).ok()?,
        to: u32::try_from(to).ok()?,
        insert: right[prefix..right.len() - suffix].iter().collect(),
    })
}

/// Toggles only the status character in a task marker such as `[ ]` or `[x]`.
pub fn toggle_task(
    vault: &Vault,
    catalog: &Catalog,
    path: &str,
    base: &Revision,
    block_id: &str,
    statuses: &TaskStatusMap,
) -> Result<Edit> {
    let file = vault.read_note(path)?;
    if file.revision.hash != base.hash {
        return Ok(Edit {
            outcome: SaveOutcome::Conflict {
                disk: file.revision,
            },
            identity_error: None,
        });
    }
    let source = file
        .text()
        .ok_or_else(|| Error::InvalidEncoding(path.to_string()))?;
    let offsets = SourceOffsetMap::new(source.as_bytes())
        .map_err(|error| Error::UnsafePatch(format!("source cannot be mapped safely: {error}")))?;
    catalog.refresh()?;
    let analysis = analyze(source);
    let fingerprints = catalog.fingerprints(path, source, &analysis);
    let ids = catalog.identities_or_provisional(&fingerprints, source)?;
    let canonical = catalog.resolve_handle(block_id)?;
    let ordinal = ids
        .iter()
        .position(|id| catalog.resolve_identity(id).ok().as_deref() == Some(canonical.as_str()))
        .ok_or_else(|| {
            Error::UnsafePatch("the task is no longer present in this revision".into())
        })?;
    let block = analysis.blocks.get(ordinal).ok_or_else(|| {
        Error::UnsafePatch("the task is no longer present in this revision".into())
    })?;
    let current = block
        .task_status
        .ok_or_else(|| Error::UnsafePatch("the target block is not a task".into()))?;
    let slice = source
        .get(block.byte_start as usize..block.byte_end as usize)
        .ok_or_else(|| Error::UnsafePatch("task byte range is invalid".into()))?;
    let mut marker = None;
    for (start, _) in slice.match_indices('[') {
        let after_open = start + 1;
        let Some(ch) = slice[after_open..].chars().next() else {
            continue;
        };
        let after_char = after_open + ch.len_utf8();
        if slice.as_bytes().get(after_char) == Some(&b']') {
            marker = Some((block.byte_start as usize + after_open, ch));
            break;
        }
    }
    let (status_at, observed) = marker.ok_or_else(|| {
        Error::UnsafePatch("task marker has no safely patchable status character".into())
    })?;
    if observed != current {
        return Err(Error::UnsafePatch(
            "task marker changed since it was parsed".into(),
        ));
    }
    let replacement = if statuses.is_complete(current) {
        ' '
    } else {
        statuses.complete_character().ok_or_else(|| {
            Error::UnsafePatch("no complete task status is declared in tasks.json".into())
        })?
    };
    let edited = replace_source_span(
        &offsets,
        status_at..status_at + current.len_utf8(),
        &replacement.to_string(),
    )?;
    let before = snapshot_block_identities(catalog, path, source);
    let outcome = vault.save_note(path, &edited, base)?;
    let mut identity_error = None;
    if matches!(outcome, SaveOutcome::Saved { .. }) {
        let edit = AppEdit {
            kept: None,
            target: Some(ordinal),
        };
        identity_error = carry_app_edit(catalog, &before, path, &edited, edit).err();
    }
    Ok(Edit {
        outcome,
        identity_error,
    })
}
