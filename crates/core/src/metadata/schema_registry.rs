//! Field schemas and the schema registry: loading, resolving and validating declared schemas.

use super::*;

impl FieldSchema {
    pub fn enum_values_for_control(&self) -> Vec<Value> {
        match &self.const_value {
            Some(constant) if self.enum_declared => self
                .enum_values
                .iter()
                .filter(|value| *value == constant)
                .cloned()
                .collect(),
            Some(constant) => vec![constant.clone()],
            None => self.enum_values.clone(),
        }
    }
}

pub(super) fn parse_property_type(name: &str) -> Option<PropertyType> {
    match name {
        "string" => Some(PropertyType::Text),
        "number" | "integer" => Some(PropertyType::Number),
        "boolean" => Some(PropertyType::Boolean),
        "array" => Some(PropertyType::List),
        _ => None,
    }
}

impl SchemaRegistry {
    pub fn load(root: &Path) -> Result<Self> {
        let dir = root.join(".notes-app/schemas");
        let mut registry = Self::default();
        let entries = match fs::read_dir(&dir) {
            Ok(v) => v,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                registry.content_hash = blake3::hash(b"").to_hex().to_string();
                return Ok(registry);
            }
            Err(e) => {
                return Err(Error::Io {
                    path: dir,
                    source: e,
                });
            }
        };
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|source| Error::Io {
                path: dir.clone(),
                source,
            })?;
            let path = entry.path();
            if !entry
                .file_type()
                .map_err(|source| Error::Io {
                    path: path.clone(),
                    source,
                })?
                .is_file()
                || path.extension().and_then(|s| s.to_str()) != Some("json")
            {
                continue;
            }
            paths.push(path);
        }
        paths.sort();
        let mut hasher = blake3::Hasher::new();
        for path in paths {
            let bytes = fs::read(&path).map_err(|source| Error::Io {
                path: path.clone(),
                source,
            })?;
            hasher.update(
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .as_bytes(),
            );
            hasher.update(&[0]);
            hasher.update(&bytes);
            match parse_schema(&bytes, &path) {
                Ok(doc) => {
                    if !doc.unsupported_keywords.is_empty() {
                        registry
                            .diagnostics
                            .push(unsupported_schema_keyword_diagnostic(
                                &doc.id,
                                &doc.unsupported_keywords,
                            ));
                    }
                    if let Some(diagnostic) = &doc.constructor_diagnostic {
                        registry.diagnostics.push(diagnostic.clone());
                    }
                    registry.documents.push(doc);
                }
                Err(e) => registry.diagnostics.push(SchemaDiagnostic {
                    code: "invalid_schema".into(),
                    message: e.to_string(),
                    schema_id: path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .map(|stem| stem.strip_suffix(".schema").unwrap_or(stem).to_string()),
                    key: None,
                    span: None,
                }),
            }
        }
        registry.content_hash = hasher.finalize().to_hex().to_string();
        registry.documents.sort_by(|a, b| a.id.cmp(&b.id));
        let predicates = crate::predicates::PredicateRegistry::load(root)
            .map_err(|error| Error::Catalog(error.to_string()))?;
        registry.validate_formula_relation_names(&predicates);
        Ok(registry)
    }

    pub fn constructor_selection(&self, schema_hints: &[String]) -> ConstructorSelection {
        let mut counts = HashMap::<&str, usize>::new();
        for document in &self.documents {
            *counts.entry(&document.id).or_default() += 1;
        }
        let duplicates = counts
            .into_iter()
            .filter_map(|(schema_id, count)| (count > 1).then_some(schema_id))
            .collect::<HashSet<_>>();
        let constructors = self
            .documents
            .iter()
            .filter(|document| !duplicates.contains(document.id.as_str()))
            .filter_map(|document| document.constructor.clone())
            .collect();
        constructor_selection(constructors, schema_hints)
    }

    /// Every schema ID the vault declares, in order.
    pub(crate) fn ids(&self) -> std::collections::BTreeSet<String> {
        self.documents
            .iter()
            .map(|document| document.id.clone())
            .collect()
    }

    /// Whether a schema file already claims this ID.
    pub(crate) fn declares(&self, schema_id: &str) -> bool {
        self.documents
            .iter()
            .any(|document| document.id == schema_id)
    }

    pub(crate) fn constructor_definition(&self, schema_id: &str) -> Option<&ConstructorDefinition> {
        let mut documents = self
            .documents
            .iter()
            .filter(|document| document.id == schema_id);
        let document = documents.next()?;
        if documents.next().is_some() {
            return None;
        }
        document.constructor.as_ref()
    }

    pub fn from_json_documents(documents: impl IntoIterator<Item = (String, Value)>) -> Self {
        let mut registry = Self::default();
        let mut hasher = blake3::Hasher::new();
        for (id, value) in documents {
            hasher.update(id.as_bytes());
            hasher.update(value.to_string().as_bytes());
            match parse_schema_value(&value, &id) {
                Ok(doc) => {
                    if !doc.unsupported_keywords.is_empty() {
                        registry
                            .diagnostics
                            .push(unsupported_schema_keyword_diagnostic(
                                &doc.id,
                                &doc.unsupported_keywords,
                            ));
                    }
                    if let Some(diagnostic) = &doc.constructor_diagnostic {
                        registry.diagnostics.push(diagnostic.clone());
                    }
                    registry.documents.push(doc);
                }
                Err(e) => registry.diagnostics.push(SchemaDiagnostic {
                    code: "invalid_schema".into(),
                    message: e.to_string(),
                    schema_id: Some(id),
                    key: None,
                    span: None,
                }),
            }
        }
        registry.content_hash = hasher.finalize().to_hex().to_string();
        registry.documents.sort_by(|a, b| a.id.cmp(&b.id));
        registry.validate_formula_relation_names(&crate::predicates::PredicateRegistry::default());
        registry
    }

    /// Every field name declared in a valid schema document, including schemas that do
    /// not currently match a note. Used to distinguish an unknown rule reference from a
    /// known optional field that has no value on a particular note.
    pub(crate) fn declared_property_names(&self) -> BTreeSet<String> {
        self.documents
            .iter()
            .flat_map(|document| {
                let mirrors = document
                    .fields
                    .values()
                    .filter_map(|field| field.mirror.clone());
                document.fields.keys().cloned().chain(mirrors)
            })
            .collect()
    }

    pub fn resolve(&self, path: &str, properties: &[ExtractedProperty]) -> ResolvedSchema {
        self.resolve_with_tags(path, properties, &[])
    }

    pub(crate) fn requires_if_schema_ids(&self) -> Vec<String> {
        self.documents
            .iter()
            .filter(|document| {
                document.shapes.iter().any(|shape| {
                    shape_constraint(shape).is_some_and(|(kind, _)| kind == "requires_if")
                })
            })
            .map(|document| document.id.clone())
            .collect()
    }

    pub fn resolve_with_tags(
        &self,
        path: &str,
        properties: &[ExtractedProperty],
        body_tags: &[String],
    ) -> ResolvedSchema {
        self.resolve_scope(Some(path), properties, body_tags)
    }

    /// Whether any schema describes blocks.
    pub(crate) fn describes_blocks(&self) -> bool {
        self.documents
            .iter()
            .any(|document| document.applies_to != AppliesTo::Note)
    }

    /// The IDs of the schemas that apply to notes, matched or not.
    pub fn note_type_ids(&self) -> Vec<String> {
        self.documents
            .iter()
            .filter(|document| document.applies_to != AppliesTo::Block)
            .map(|document| document.id.clone())
            .collect()
    }

    /// The schemas one block matches by its own properties and tags, composed (REQ-PRP-16).
    /// The properties are given without their block ID.
    pub(crate) fn resolve_block(
        &self,
        properties: &[ExtractedProperty],
        tags: &[String],
    ) -> ResolvedSchema {
        self.resolve_scope(None, properties, tags)
    }

    /// `path` is the note's for a note, and None for a block.
    fn resolve_scope(
        &self,
        path: Option<&str>,
        properties: &[ExtractedProperty],
        body_tags: &[String],
    ) -> ResolvedSchema {
        let excluded = match path {
            Some(_) => AppliesTo::Block,
            None => AppliesTo::Note,
        };
        let mut tags: Vec<String> = properties
            .iter()
            .filter(|p| p.block_id.is_none() && p.key.eq_ignore_ascii_case("tags"))
            .flat_map(|p| match &p.value {
                Value::Array(items) => items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
                Value::String(s) => s
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .map(str::to_string)
                    .collect(),
                _ => Vec::new(),
            })
            .map(|t| t.trim_start_matches('#').to_lowercase())
            .collect();
        tags.extend(
            body_tags
                .iter()
                .map(|tag| tag.trim_start_matches('#').to_lowercase()),
        );
        tags.sort();
        tags.dedup();
        let mut matches = self
            .documents
            .iter()
            .filter(|document| document.applies_to != excluded)
            .filter_map(|document| {
                let matching = document
                    .selectors
                    .iter()
                    .filter(|selector| selector_matches(selector, path, properties, &tags))
                    .collect::<Vec<_>>();
                if matching.is_empty() {
                    return None;
                }
                let class = matching
                    .iter()
                    .map(|selector| selector_class(selector))
                    .min()
                    .unwrap_or(3);
                let specificity: SelectorSpecificity = match class {
                    0 => matching
                        .iter()
                        .flat_map(|selector| property_specificities(selector))
                        .min()
                        .unwrap_or_default(),
                    1 => matching
                        .iter()
                        .flat_map(|selector| tag_specificities(selector))
                        .min()
                        .unwrap_or_default(),
                    _ => matching
                        .iter()
                        .flat_map(|selector| {
                            folder_specificities(selector, path.unwrap_or_default())
                        })
                        .min()
                        .unwrap_or_default(),
                };
                Some((class, specificity, document))
            })
            .collect::<Vec<_>>();
        matches.sort_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then_with(|| left.1.cmp(&right.1))
                .then_with(|| left.2.id.cmp(&right.2.id))
        });
        let ordered = matches.into_iter().map(|(_, _, document)| document);
        let mut resolved = ResolvedSchema::default();
        for doc in ordered {
            let mut composed = ResolvedSchema::default();
            self.compose_document(doc, &mut Vec::new(), &mut HashSet::new(), &mut composed);
            let mut field_keys = composed.field_order.clone();
            for key in composed.fields.keys() {
                if !field_keys.contains(key) {
                    field_keys.push(key.clone());
                }
            }
            for key in field_keys {
                let Some(field) = composed.fields.get(&key).cloned() else {
                    continue;
                };
                if resolved.fields.contains_key(&key) {
                    let previous = resolved
                        .field_sources
                        .get(&key)
                        .cloned()
                        .unwrap_or_else(|| "another schema".into());
                    let source = composed
                        .field_sources
                        .get(&key)
                        .cloned()
                        .unwrap_or_else(|| doc.id.clone());
                    // One declaration reached twice through a shared parent is not a tie.
                    if previous == source {
                        continue;
                    }
                    resolved.diagnostics.push(SchemaDiagnostic {
                        code: "schema_field_tie".into(),
                        message: format!(
                            "Field '{key}' is defined by both '{previous}' and '{source}'; the first match wins."
                        ),
                        schema_id: Some(source),
                        key: Some(key),
                        span: None,
                    });
                } else {
                    resolved.field_sources.insert(
                        key.clone(),
                        composed
                            .field_sources
                            .get(&key)
                            .cloned()
                            .unwrap_or_else(|| doc.id.clone()),
                    );
                    resolved.field_order.push(key.clone());
                    resolved.fields.insert(key, field);
                }
            }
            resolved.required.extend(composed.required);
            if let Some(predicate) = composed.children_predicate {
                if resolved
                    .children_predicate
                    .as_ref()
                    .is_some_and(|existing| existing != &predicate)
                {
                    resolved.diagnostics.push(SchemaDiagnostic {
                        code: "schema_children_tie".into(),
                        message: format!(
                            "Matched schemas bind relational_children to different relations; '{predicate}' is ignored."
                        ),
                        schema_id: Some(doc.id.clone()),
                        key: None,
                        span: None,
                    });
                } else {
                    resolved.children_predicate = Some(predicate);
                }
            }
            for schema_id in composed.matched {
                if !resolved.matched.contains(&schema_id) {
                    resolved.matched.push(schema_id);
                }
            }
            resolved.shapes.extend(composed.shapes);
            resolved.transitions.extend(composed.transitions);
            resolved.diagnostics.extend(composed.diagnostics);
        }
        // The index accepts only these, so anything else must not reach it.
        for (key, field) in &mut resolved.fields {
            if !matches!(
                field.merge.as_str(),
                "override" | "nearest" | "union" | "intersect" | "min" | "max"
            ) {
                resolved.diagnostics.push(SchemaDiagnostic {
                    code: "unknown_merge_mode".into(),
                    message: format!(
                        "Field '{key}' declares unknown merge mode '{}'; 'override' is used.",
                        field.merge
                    ),
                    schema_id: resolved.field_sources.get(key).cloned(),
                    key: Some(key.clone()),
                    span: None,
                });
                field.merge = "override".into();
            }
        }
        resolved.diagnostics.extend(
            self.diagnostics
                .iter()
                .filter(|diagnostic| !is_schema_level_diagnostic(diagnostic))
                .cloned(),
        );
        resolved
    }

    pub(crate) fn transitions_for_matches(&self, matched_ids: &[String]) -> Vec<(String, Value)> {
        let mut transitions = Vec::new();
        let mut seen = HashSet::new();
        for id in matched_ids {
            let Some(document) = self.documents.iter().find(|document| document.id == *id) else {
                continue;
            };
            let mut composed = ResolvedSchema::default();
            self.compose_document(
                document,
                &mut Vec::new(),
                &mut HashSet::new(),
                &mut composed,
            );
            for (schema_id, transition) in composed.transitions {
                if seen.insert((schema_id.clone(), transition.to_string())) {
                    transitions.push((schema_id, transition));
                }
            }
        }
        transitions
    }

    pub(super) fn validate_formula_relation_names(
        &mut self,
        predicates: &crate::predicates::PredicateRegistry,
    ) {
        let mut reports = Vec::new();
        let mut seen = HashSet::new();
        for document in self.documents.clone() {
            let mut resolved = ResolvedSchema::default();
            self.compose_document(
                &document,
                &mut Vec::new(),
                &mut HashSet::new(),
                &mut resolved,
            );
            for (key, field) in resolved.fields {
                let Some(source) = field.formula.as_deref() else {
                    continue;
                };
                let source_schema = resolved
                    .field_sources
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| document.id.clone());
                let mut unavailable = Vec::new();
                match crate::formula::FormulaProgram::compile(source) {
                    Ok(program) => {
                        let references = program.relation_references();
                        unavailable.extend(
                            references
                                .predicates
                                .iter()
                                .filter(|predicate| {
                                    !predicates.definitions.contains_key(*predicate)
                                })
                                .cloned(),
                        );
                        if references.relational_children {
                            match resolved.children_predicate.as_deref() {
                                Some(predicate)
                                    if predicates.definitions.contains_key(predicate) => {}
                                Some(predicate) => unavailable.push(predicate.to_string()),
                                None => unavailable.push(
                                    "relational_children has no x-notes.children binding".into(),
                                ),
                            }
                        }
                    }
                    Err(error) => {
                        if let Some(metric) = crate::formula::unknown_metric_name(&error) {
                            unavailable.push(format!("unknown metric {metric}"));
                        }
                    }
                }
                unavailable.sort();
                unavailable.dedup();
                for name in unavailable {
                    if seen.insert((source_schema.clone(), key.clone(), name.clone())) {
                        reports.push(SchemaDiagnostic {
                            code: "formula_unavailable_name".into(),
                            message: format!(
                                "Formula for '{key}' refers to unavailable name '{name}'."
                            ),
                            schema_id: Some(source_schema.clone()),
                            key: Some(key.clone()),
                            span: None,
                        });
                    }
                }
            }
            let mut control_expressions = Vec::<(&str, String, &str)>::new();
            for shape in &document.shapes {
                if let Some(("requires_if", body)) = shape_constraint(shape)
                    && let Some(source) = body.get("when").and_then(Value::as_str)
                {
                    let key = body
                        .get("require")
                        .or_else(|| body.get("fields"))
                        .and_then(Value::as_array)
                        .and_then(|fields| fields.first())
                        .and_then(Value::as_str)
                        .unwrap_or("shape")
                        .to_string();
                    control_expressions.push(("shape_condition", key, source));
                }
            }
            for transition in &document.transitions {
                let key = transition
                    .get("field")
                    .and_then(Value::as_str)
                    .unwrap_or("transition")
                    .to_string();
                for edge in transition
                    .get("edges")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(source) = edge.get("guard").and_then(Value::as_str) {
                        control_expressions.push(("transition_guard", key.clone(), source));
                    }
                }
            }
            for (kind, key, source) in control_expressions {
                let mut unavailable = Vec::new();
                match crate::formula::FormulaProgram::compile(source) {
                    Ok(program) => {
                        let references = program.relation_references();
                        unavailable.extend(
                            references
                                .predicates
                                .iter()
                                .filter(|predicate| {
                                    !predicates.definitions.contains_key(*predicate)
                                })
                                .cloned(),
                        );
                        if references.relational_children {
                            match resolved.children_predicate.as_deref() {
                                Some(predicate)
                                    if predicates.definitions.contains_key(predicate) => {}
                                Some(predicate) => unavailable.push(predicate.to_string()),
                                None => unavailable.push(
                                    "relational_children has no x-notes.children binding".into(),
                                ),
                            }
                        }
                    }
                    Err(error) => {
                        if let Some(metric) = crate::formula::unknown_metric_name(&error) {
                            unavailable.push(format!("unknown metric {metric}"));
                        } else {
                            let code = format!("{kind}_compile");
                            let detail = error.to_string();
                            if seen.insert((document.id.clone(), key.clone(), detail.clone())) {
                                reports.push(SchemaDiagnostic {
                                    code,
                                    message: format!(
                                        "Expression for '{key}' could not compile: {detail}."
                                    ),
                                    schema_id: Some(document.id.clone()),
                                    key: Some(key.clone()),
                                    span: None,
                                });
                            }
                            continue;
                        }
                    }
                }
                unavailable.sort();
                unavailable.dedup();
                for name in unavailable {
                    if seen.insert((document.id.clone(), key.clone(), name.clone())) {
                        reports.push(SchemaDiagnostic {
                            code: format!("{kind}_unavailable_name"),
                            message: format!(
                                "Expression for '{key}' refers to unavailable name '{name}'."
                            ),
                            schema_id: Some(document.id.clone()),
                            key: Some(key.clone()),
                            span: None,
                        });
                    }
                }
            }
        }
        self.diagnostics.extend(reports);
    }

    pub(super) fn compose_document(
        &self,
        document: &SchemaDocument,
        active: &mut Vec<String>,
        seen: &mut HashSet<String>,
        output: &mut ResolvedSchema,
    ) {
        if active.iter().any(|id| id == &document.id) {
            output.diagnostics.push(SchemaDiagnostic {
                code: "schema_extends_cycle".into(),
                message: format!(
                    "Schema composition contains a cycle through '{}'.",
                    document.id
                ),
                schema_id: Some(document.id.clone()),
                key: None,
                span: None,
            });
            return;
        }
        if !seen.insert(document.id.clone()) {
            return;
        }
        active.push(document.id.clone());
        if document.inherit_from_declared {
            output.diagnostics.push(SchemaDiagnostic {
                code: "inheritance_axis_deferred_info".into(),
                message: "Non-structural inheritance is deferred; this declaration is loaded but ignored.".into(),
                schema_id: Some(document.id.clone()),
                key: None,
                span: None,
            });
        }
        for parent_id in &document.extends {
            if let Some(parent) = self.documents.iter().find(|item| item.id == *parent_id) {
                self.compose_document(parent, active, seen, output);
            } else {
                output.diagnostics.push(SchemaDiagnostic {
                    code: "schema_extends_missing".into(),
                    message: format!(
                        "Schema '{}' extends missing schema '{parent_id}'.",
                        document.id
                    ),
                    schema_id: Some(document.id.clone()),
                    key: None,
                    span: None,
                });
            }
        }
        active.pop();

        for key in &document.field_order {
            if !output.field_order.contains(key) {
                output.field_order.push(key.clone());
            }
        }
        for key in document.fields.keys() {
            if !output.field_order.contains(key) {
                output.field_order.push(key.clone());
            }
        }
        for (key, field) in &document.fields {
            output.fields.insert(key.clone(), field.clone());
            output
                .field_sources
                .insert(key.clone(), document.id.clone());
        }
        output.required.extend(document.required.iter().cloned());
        if document.children_predicate.is_some() {
            output.children_predicate = document.children_predicate.clone();
        }
        output.matched.push(document.id.clone());
        output.shapes.extend(
            document
                .shapes
                .iter()
                .cloned()
                .map(|shape| (document.id.clone(), shape)),
        );
        output.transitions.extend(
            document
                .transitions
                .iter()
                .cloned()
                .map(|transition| (document.id.clone(), transition)),
        );
    }

    pub fn validate(
        &self,
        resolved: &ResolvedSchema,
        metadata: &Metadata,
    ) -> Vec<SchemaDiagnostic> {
        self.validate_with_diagnostic_count(resolved, metadata, 0)
    }

    pub(crate) fn validate_with_diagnostic_count(
        &self,
        resolved: &ResolvedSchema,
        metadata: &Metadata,
        diagnostic_count: usize,
    ) -> Vec<SchemaDiagnostic> {
        let mut out = Vec::new();
        let mut formula_data = FormulaData {
            today: chrono::Local::now().date_naive().to_string(),
            ..FormulaData::default()
        };
        for property in metadata
            .properties
            .iter()
            .filter(|property| property.block_id.is_none())
        {
            formula_data.properties.insert(
                property.key.clone(),
                if property.conflicted || is_unset_value(&property.value) {
                    FormulaValue::Null
                } else {
                    FormulaValue::from_json(&property.value)
                },
            );
        }
        for (key, field) in &resolved.fields {
            if let Some(default) = &field.default {
                formula_data
                    .properties
                    .entry(key.clone())
                    .or_insert_with(|| FormulaValue::from_json(default));
            }
        }
        formula_data.metrics.insert(
            "diagnostic_count".into(),
            FormulaValue::Number(diagnostic_count as f64),
        );
        for required in &resolved.required {
            let asserted = metadata.properties.iter().any(|property| {
                property.block_id.is_none()
                    && property.key.eq_ignore_ascii_case(required)
                    && !property.conflicted
                    && !is_unset_value(&property.value)
            });
            let has_default = resolved
                .fields
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(required))
                .is_some_and(|(_, field)| field.default.is_some());
            if !asserted && !has_default {
                out.push(SchemaDiagnostic {
                    code: "required_property".into(),
                    message: format!("Required property '{required}' is missing."),
                    schema_id: None,
                    key: Some(required.clone()),
                    span: None,
                });
            }
        }
        for property in &metadata.properties {
            let Some(field) = resolved.fields.get(&property.key) else {
                if property.origin == PropertyOrigin::Catalog {
                    out.push(SchemaDiagnostic {
                        code: "app_storage_undeclared".into(),
                        message: format!(
                            "App-only property '{}' has no schema declaration.",
                            property.key
                        ),
                        schema_id: None,
                        key: Some(property.key.clone()),
                        span: property.value_span.clone(),
                    });
                }
                continue;
            };
            if field.storage != "app"
                && let Some(placement) = field.placement.as_deref()
                && ((property.block_id.is_some() && placement == "frontmatter")
                    || (property.block_id.is_none() && placement == "inline"))
            {
                out.push(SchemaDiagnostic {
                    code: "placement_scope".into(),
                    message: format!(
                        "Property '{}' uses an unrepresentable Markdown placement for this scope.",
                        property.key
                    ),
                    schema_id: resolved.field_sources.get(&property.key).cloned(),
                    key: Some(property.key.clone()),
                    span: property.value_span.clone(),
                });
            }
            if (field.storage == "app" && property.origin != PropertyOrigin::Catalog)
                || (field.storage != "app" && property.origin == PropertyOrigin::Catalog)
            {
                out.push(SchemaDiagnostic {
                    code: "storage_conflict".into(),
                    message: format!(
                        "Property '{}' conflicts with its declared storage.",
                        property.key
                    ),
                    schema_id: resolved.field_sources.get(&property.key).cloned(),
                    key: Some(property.key.clone()),
                    span: property.value_span.clone(),
                });
                continue;
            }
            if property.conflicted {
                continue;
            }
            let actual = property_type(&property.value);
            if field
                .value_type
                .is_some_and(|expected| !compatible_type(expected, actual))
            {
                out.push(SchemaDiagnostic {
                    code: "property_type".into(),
                    message: format!("Property '{}' has the wrong type.", property.key),
                    schema_id: resolved.field_sources.get(&property.key).cloned(),
                    key: Some(property.key.clone()),
                    span: property.value_span.clone(),
                });
            }
            if field.enum_declared && !field.enum_values.contains(&property.value) {
                out.push(SchemaDiagnostic {
                    code: "property_enum".into(),
                    message: format!(
                        "Property '{}' is not one of its allowed values.",
                        property.key
                    ),
                    schema_id: resolved.field_sources.get(&property.key).cloned(),
                    key: Some(property.key.clone()),
                    span: property.value_span.clone(),
                });
            }
            if field
                .const_value
                .as_ref()
                .is_some_and(|constant| constant != &property.value)
            {
                out.push(SchemaDiagnostic {
                    code: "property_const".into(),
                    message: format!(
                        "Property '{}' does not match its declared constant value.",
                        property.key
                    ),
                    schema_id: resolved.field_sources.get(&property.key).cloned(),
                    key: Some(property.key.clone()),
                    span: property.value_span.clone(),
                });
            }
            if let Some(n) = property.value.as_f64()
                && (field.minimum.is_some_and(|min| n < min)
                    || field.maximum.is_some_and(|max| n > max)
                    || field.exclusive_minimum.is_some_and(|min| n <= min)
                    || field.exclusive_maximum.is_some_and(|max| n >= max))
            {
                out.push(SchemaDiagnostic {
                    code: "property_range".into(),
                    message: format!("Property '{}' is outside its allowed range.", property.key),
                    schema_id: resolved.field_sources.get(&property.key).cloned(),
                    key: Some(property.key.clone()),
                    span: property.value_span.clone(),
                });
            }
            if let Some(text) = property.value.as_str() {
                let length = text.chars().count() as u64;
                if field.min_length.is_some_and(|minimum| length < minimum)
                    || field.max_length.is_some_and(|maximum| length > maximum)
                {
                    out.push(SchemaDiagnostic {
                        code: "property_length".into(),
                        message: format!(
                            "Property '{}' is outside its allowed length.",
                            property.key
                        ),
                        schema_id: resolved.field_sources.get(&property.key).cloned(),
                        key: Some(property.key.clone()),
                        span: property.value_span.clone(),
                    });
                }
                if field
                    .pattern
                    .as_deref()
                    .and_then(pattern_regex)
                    .is_some_and(|pattern| !pattern.is_match(text))
                {
                    out.push(SchemaDiagnostic {
                        code: "property_pattern".into(),
                        message: format!(
                            "Property '{}' does not match its declared pattern.",
                            property.key
                        ),
                        schema_id: resolved.field_sources.get(&property.key).cloned(),
                        key: Some(property.key.clone()),
                        span: property.value_span.clone(),
                    });
                }
                if field
                    .format
                    .as_deref()
                    .is_some_and(|format| !matches_format(format, text))
                {
                    out.push(SchemaDiagnostic {
                        code: "property_format".into(),
                        message: format!(
                            "Property '{}' does not match its declared format.",
                            property.key
                        ),
                        schema_id: resolved.field_sources.get(&property.key).cloned(),
                        key: Some(property.key.clone()),
                        span: property.value_span.clone(),
                    });
                }
            }
        }

        for (schema_id, shape) in &resolved.shapes {
            let Some((kind, body)) = shape_constraint(shape) else {
                continue;
            };
            match kind {
                "exactly_one_of" | "mutually_exclusive" => {
                    let fields = shape_fields(body);
                    let present = fields
                        .iter()
                        .filter(|key| schema_field_is_asserted(key, resolved, metadata))
                        .collect::<Vec<_>>();
                    let invalid = if kind == "exactly_one_of" {
                        present.len() != 1
                    } else {
                        present.len() > 1
                    };
                    if invalid {
                        let offenders = if present.is_empty() {
                            fields.first().into_iter().collect::<Vec<_>>()
                        } else {
                            present
                        };
                        for key in offenders {
                            let span = metadata
                                .properties
                                .iter()
                                .find(|property| {
                                    property.block_id.is_none()
                                        && property.key.eq_ignore_ascii_case(key)
                                })
                                .and_then(|property| property.value_span.clone());
                            out.push(SchemaDiagnostic {
                                code: format!("shape_{kind}"),
                                message: if kind == "exactly_one_of" {
                                    format!("Exactly one of {} must be set.", fields.join(", "))
                                } else {
                                    format!(
                                        "These fields cannot be set together: {}.",
                                        fields.join(", ")
                                    )
                                },
                                schema_id: Some(schema_id.clone()),
                                key: Some(key.clone()),
                                span,
                            });
                        }
                    }
                }
                "disjoint_with" => {
                    for disallowed in shape_fields(body) {
                        if resolved
                            .matched
                            .iter()
                            .any(|matched| matched == &disallowed)
                        {
                            out.push(SchemaDiagnostic {
                                code: "shape_disjoint_with".into(),
                                message: format!(
                                    "Schema '{schema_id}' cannot be combined with '{disallowed}'."
                                ),
                                schema_id: Some(schema_id.clone()),
                                key: None,
                                span: None,
                            });
                        }
                    }
                }
                "requires_if" => {}
                _ => {}
            }
        }

        for (schema_id, transition) in &resolved.transitions {
            let Some(field) = transition.get("field").and_then(Value::as_str) else {
                continue;
            };
            let Some(current) = metadata.properties.iter().find(|property| {
                property.block_id.is_none() && property.key.eq_ignore_ascii_case(field)
            }) else {
                continue;
            };
            if current.conflicted || is_unset_value(&current.value) {
                continue;
            }
            let edges = transition.get("edges").and_then(Value::as_array);
            let known_state = edges.into_iter().flatten().any(|edge| {
                edge.get("from") == Some(&current.value) || edge.get("to") == Some(&current.value)
            });
            if !known_state {
                out.push(SchemaDiagnostic {
                    code: "transition_state".into(),
                    message: format!(
                        "Value of '{field}' is outside the declared transition edges."
                    ),
                    schema_id: Some(schema_id.clone()),
                    key: Some(field.to_string()),
                    span: current.value_span.clone(),
                });
            }
        }
        out.extend(self.validate_requires_if_with_data(resolved, metadata, &formula_data));
        out
    }

    pub(crate) fn validate_requires_if_with_data(
        &self,
        resolved: &ResolvedSchema,
        metadata: &Metadata,
        formula_data: &FormulaData,
    ) -> Vec<SchemaDiagnostic> {
        let mut out = Vec::new();
        let mut engine = FormulaEngine::default();
        for (schema_id, shape) in &resolved.shapes {
            let Some(("requires_if", body)) = shape_constraint(shape) else {
                continue;
            };
            let Some(when) = body.get("when").and_then(Value::as_str) else {
                continue;
            };
            if engine.insert("__shape_when", when).is_err()
                || !engine
                    .evaluate("__shape_when", formula_data)
                    .is_ok_and(|result| result.value == FormulaValue::Bool(true))
            {
                continue;
            }
            let fields = body
                .get("require")
                .or_else(|| body.get("fields"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>();
            for key in fields {
                if schema_field_is_asserted(&key, resolved, metadata) {
                    continue;
                }
                let span = metadata
                    .properties
                    .iter()
                    .find(|property| {
                        property.block_id.is_none() && property.key.eq_ignore_ascii_case(&key)
                    })
                    .and_then(|property| property.value_span.clone());
                out.push(SchemaDiagnostic {
                    code: "shape_requires_if".into(),
                    message: format!(
                        "Property '{key}' is required when the declared condition is true."
                    ),
                    schema_id: Some(schema_id.clone()),
                    key: Some(key),
                    span,
                });
            }
        }
        out
    }
}
