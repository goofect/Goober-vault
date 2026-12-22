//! Re-reading a patched note, so a patch that reaches further than its property is refused
//! before anything is written.

use super::*;

/// A front matter patch must leave YAML that parses and holds the same other keys.
pub(super) fn check_front_matter_patch(before: &str, after: &str, key: &str) -> Result<()> {
    // Front matter that already does not parse is still editable line by line.
    if let Some(old) = front_matter_without(before, key) {
        match front_matter_without(after, key) {
            None => return refused(key, "leave front matter that is not valid YAML"),
            Some(new) if new != old => return refused(key, "change another front matter property"),
            Some(_) => {}
        }
    }
    Ok(())
}

fn refused<T>(key: &str, what: &str) -> Result<T> {
    Err(Error::UnsafePatch(format!(
        "editing '{key}' here would {what}; edit the note's source instead"
    )))
}

/// The front matter's YAML documents without `key`, or `None` when it does not parse.
fn front_matter_without(source: &str, key: &str) -> Option<Vec<Yaml>> {
    let lines = line_table(source);
    let text = frontmatter_bounds(source, &lines).map_or("", |(start, end)| &source[start..end]);
    let mut documents = YamlLoader::load_from_str(text).ok()?;
    if documents.is_empty() {
        documents.push(Yaml::Null);
    }
    for document in &mut documents {
        match document {
            // No front matter and an empty one both hold no keys.
            Yaml::Null => *document = Yaml::Hash(Default::default()),
            Yaml::Hash(map) => {
                *map = std::mem::take(map)
                    .into_iter()
                    .filter(|(name, _)| {
                        let name = match name {
                            Yaml::String(s) | Yaml::Real(s) => s.clone(),
                            other => json_from_yaml(other).to_string(),
                        };
                        !name.eq_ignore_ascii_case(key)
                    })
                    .collect();
            }
            _ => {}
        }
    }
    Some(documents)
}

fn in_scope(property: &ExtractedProperty, target: &PropertyTarget, key: &str) -> bool {
    property.key.eq_ignore_ascii_case(key)
        && match target {
            PropertyTarget::File => property.block_id.is_none(),
            PropertyTarget::Block(id) => property.block_id.as_ref() == Some(id),
        }
}

/// `key` must read back as what `patch` asked for, and every other property as before.
pub(super) fn check_read_back(
    before: &Metadata,
    after: &Metadata,
    target: &PropertyTarget,
    key: &str,
    patch: &PropertyPatch,
) -> Result<()> {
    let old = before.properties.iter().find(|p| in_scope(p, target, key));
    let list = || {
        old.and_then(|p| p.value.as_array().cloned())
            .unwrap_or_default()
    };
    let expected = match patch {
        PropertyPatch::Set(value) | PropertyPatch::Add(value) => Some(value.clone()),
        PropertyPatch::SetListItem(item) => {
            let mut items = list();
            match items.get_mut(item.index) {
                Some(current) => *current = item.value.clone(),
                None => items.push(item.value.clone()),
            }
            Some(Value::Array(items))
        }
        PropertyPatch::RemoveListItem(index) => {
            let mut items = list();
            if *index < items.len() {
                items.remove(*index);
            }
            Some(Value::Array(items))
        }
        PropertyPatch::Remove | PropertyPatch::Batch(_) => None,
    };
    if let Some(expected) = &expected {
        let found: Vec<_> = after
            .properties
            .iter()
            .filter(|p| in_scope(p, target, key))
            .collect();
        // As the inspector receives them: an integer beyond 2^53 is a string there.
        let same =
            |value: &Value| exact_integers_as_strings(value) == exact_integers_as_strings(expected);
        if !matches!(found.as_slice(), [property] if same(&property.value)) {
            return refused(key, "not read back as the value you entered");
        }
    }
    // A removed property leaves nothing to skip afterwards: later blocks may move up into
    // its scope.
    let others = |metadata: &Metadata, skip: bool| {
        metadata
            .properties
            .iter()
            .filter(|p| !(skip && in_scope(p, target, key)))
            .map(|p| (p.origin, p.key.clone(), p.value.clone()))
            .collect::<Vec<_>>()
    };
    if others(before, true) != others(after, expected.is_some()) {
        return refused(key, "change another property");
    }
    Ok(())
}

/// Plain letters, so it is nothing but text wherever it is written.
const NEUTRAL: &str = "QzNeutralValueQz";

/// The same edit writing `NEUTRAL`, when the edit writes a value at all.
pub(super) fn neutral_patch(patch: &PropertyPatch) -> Option<PropertyPatch> {
    let value = Value::String(NEUTRAL.into());
    match patch {
        PropertyPatch::Set(_) => Some(PropertyPatch::Set(value)),
        PropertyPatch::Add(_) => Some(PropertyPatch::Add(value)),
        PropertyPatch::SetListItem(item) => Some(PropertyPatch::SetListItem(ListItemPatch {
            index: item.index,
            value,
        })),
        _ => None,
    }
}

/// A value in the body must stay inside its own text. `neutral` is the same edit with a
/// plain value: the blocks, and every tag, link and word around the value, must match it.
pub(super) fn check_body_value(
    neutral: &str,
    patched: &str,
    block_ids: &[String],
    target: &PropertyTarget,
    key: &str,
) -> Result<()> {
    let (plain, written) = (analyze(neutral), analyze(patched));
    let span = |source: &str, analysis: &Analysis| {
        extract_properties(source, analysis, block_ids)
            .properties
            .into_iter()
            .find(|p| in_scope(p, target, key))
            .and_then(|p| p.value_span)
    };
    let (Some(plain_span), Some(span)) = (span(neutral, &plain), span(patched, &written)) else {
        return refused(key, "not read back as the value you entered");
    };
    let blocks = |analysis: &Analysis| {
        analysis
            .blocks
            .iter()
            .map(|b| (b.kind, b.line_start, b.line_end, b.anchor.clone()))
            .collect::<Vec<_>>()
    };
    let outside_links = |analysis: &Analysis, span: &ByteSpan| {
        analysis
            .links
            .iter()
            .filter(|link| link.start < span.start || link.end > span.end)
            .map(|link| (link.target.clone(), link.kind, link.wiki))
            .collect::<Vec<_>>()
    };
    // A value may bring tags of its own, but never hide one.
    let mut tags: Vec<_> = written.tags.iter().map(|tag| &tag.name).collect();
    let tags_kept = plain.tags.iter().all(|tag| {
        let at = tags.iter().position(|name| **name == tag.name);
        at.map(|at| tags.swap_remove(at)).is_some()
    });
    // Letters and digits only: emphasis pairing across values takes the markers, not words.
    let words = |text: &str| {
        text.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    let text_kept = plain.text.split_once(NEUTRAL).is_none_or(|(head, tail)| {
        let text = words(&written.text);
        text.starts_with(&words(head)) && text.ends_with(&words(tail))
    });
    // An unescaped `|` in a table starts another cell, and cells past the last are dropped.
    let pipes = |source: &str| source.matches('|').count() - source.matches("\\|").count();
    let in_table = written
        .blocks
        .iter()
        .any(|b| b.kind == "table" && b.byte_start <= span.start && span.end <= b.byte_end);
    if blocks(&plain) != blocks(&written)
        || outside_links(&plain, &plain_span) != outside_links(&written, &span)
        || !tags_kept
        || !text_kept
        || (in_table && pipes(patched) != pipes(neutral))
    {
        return refused(key, "change other parts of the note");
    }
    Ok(())
}
