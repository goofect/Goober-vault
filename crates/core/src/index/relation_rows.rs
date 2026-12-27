//! IndexReader: what points at a note, shown among its properties.

use super::*;

impl<C> IndexReader<C>
where
    C: Deref<Target = Connection>,
{
    pub(super) fn add_virtual_relation_properties(
        &self,
        path: &str,
        relations: &RelationMetrics,
        properties: &mut Vec<EffectiveProperty>,
    ) {
        let declared = relations
            .virtual_properties
            .iter()
            .map(|entry| (entry, true));
        let incoming = relations
            .incoming_properties
            .iter()
            .map(|entry| (entry, false));
        for (((target, key), sources), declared) in declared.chain(incoming) {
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
                // An undeclared relation is plain: it never adds to a value the note holds.
                if !declared && holds_own_value(existing) {
                    continue;
                }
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

    /// Adds what points at the note to `properties`, as a table reads them, so that formulas
    /// and rules give the panel the same result. The inspector's rows edit the note, though,
    /// and a list row sends back the position it shows: `AsWritten::show` puts each value the
    /// note holds back as written, with what points at the note listed beside it.
    pub(super) fn add_relation_rows(
        &self,
        path: &str,
        relations: &RelationMetrics,
        properties: &mut Vec<EffectiveProperty>,
    ) -> AsWritten {
        let mut written = properties.clone();
        written.retain(holds_own_value);
        let mut beside = Vec::new();
        self.add_virtual_relation_properties(path, relations, &mut beside);
        beside.retain(|row| {
            written
                .iter()
                .any(|own| own.key.eq_ignore_ascii_case(&row.key))
        });
        written.retain(|own| {
            beside
                .iter()
                .any(|row| row.key.eq_ignore_ascii_case(&own.key))
        });
        self.add_virtual_relation_properties(path, relations, properties);
        AsWritten { written, beside }
    }
}

/// The values a note holds under keys that something also points at it by.
#[derive(Default)]
pub(super) struct AsWritten {
    written: Vec<EffectiveProperty>,
    beside: Vec<EffectiveProperty>,
}

impl AsWritten {
    pub(super) fn show(self, properties: &mut Vec<EffectiveProperty>) {
        for own in self.written {
            if let Some(shown) = properties
                .iter_mut()
                .find(|property| property.key.eq_ignore_ascii_case(&own.key))
            {
                shown.value_type = own.value_type;
                shown.value = own.value;
            }
        }
        properties.extend(self.beside);
    }
}

/// Whether the note or the app holds this value, rather than a default or a computation.
fn holds_own_value(property: &EffectiveProperty) -> bool {
    !matches!(
        property.origin,
        PropertyOrigin::Default | PropertyOrigin::Virtual
    )
}
