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

    /// The inspector's rows edit the note, and a list row sends back the position it shows.
    /// So a value the note holds stays exactly as written, and what points at the note under
    /// the same name is returned, to be listed beside it.
    pub(super) fn add_relation_rows(
        &self,
        path: &str,
        relations: &RelationMetrics,
        properties: &mut Vec<EffectiveProperty>,
    ) -> Vec<EffectiveProperty> {
        let mut pointing = Vec::new();
        self.add_virtual_relation_properties(path, relations, &mut pointing);
        let mut beside = Vec::new();
        for row in pointing {
            match properties
                .iter_mut()
                .find(|property| property.key.eq_ignore_ascii_case(&row.key))
            {
                Some(existing) if holds_own_value(existing) => beside.push(row),
                Some(existing) => *existing = row,
                None => properties.push(row),
            }
        }
        beside
    }
}

/// Whether the note or the app holds this value, rather than a default or a computation.
fn holds_own_value(property: &EffectiveProperty) -> bool {
    !matches!(
        property.origin,
        PropertyOrigin::Default | PropertyOrigin::Virtual
    )
}
