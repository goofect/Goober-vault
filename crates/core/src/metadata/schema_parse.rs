//! Parsing schema files: values, formats, unsupported keywords, selectors, globs and placement rules.

use super::*;

pub(super) fn parse_schema(bytes: &[u8], path: &Path) -> Result<SchemaDocument> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|e| Error::Catalog(format!("{}: {e}", path.display())))?;
    let fallback = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("schema");
    let mut document = parse_schema_value(&value, fallback)?;
    if let Some(order) = serde_json::from_slice::<SchemaPropertyOrder>(bytes)
        .ok()
        .and_then(|schema| schema.properties)
    {
        let mut seen = HashSet::new();
        let mut field_order = order
            .0
            .into_iter()
            .filter(|key| document.fields.contains_key(key) && seen.insert(key.clone()))
            .collect::<Vec<_>>();
        field_order.extend(
            document
                .field_order
                .iter()
                .filter(|key| seen.insert((*key).clone()))
                .cloned(),
        );
        document.field_order = field_order;
    }
    Ok(document)
}

/// The ID a schema file declares. An error says why the registry would leave the file out.
pub(crate) fn declared_schema_id(bytes: &[u8], path: &Path) -> Result<String> {
    Ok(parse_schema(bytes, path)?.id)
}

impl<'de> Deserialize<'de> for OrderedPropertyNames {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct PropertyNamesVisitor;

        impl<'de> serde::de::Visitor<'de> for PropertyNamesVisitor {
            type Value = OrderedPropertyNames;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a schema properties object")
            }

            fn visit_map<M>(self, mut map: M) -> std::result::Result<Self::Value, M::Error>
            where
                M: serde::de::MapAccess<'de>,
            {
                let mut names = Vec::new();
                while let Some(name) = map.next_key::<String>()? {
                    let _: serde::de::IgnoredAny = map.next_value()?;
                    names.push(name);
                }
                Ok(OrderedPropertyNames(names))
            }
        }

        deserializer.deserialize_map(PropertyNamesVisitor)
    }
}

pub(super) fn parse_schema_value(value: &Value, fallback_id: &str) -> Result<SchemaDocument> {
    let unsupported_keywords = unsupported_schema_keywords(value);
    let id = value
        .get("$id")
        .and_then(Value::as_str)
        .unwrap_or(fallback_id)
        .to_string();
    let notes = value.get("x-notes").and_then(Value::as_object);
    let constructor = ConstructorDefinition::parse(fallback_id, value);
    let constructor_diagnostic = notes
        .is_some_and(|notes| notes.contains_key("constructor") && constructor.is_none())
        .then(|| SchemaDiagnostic {
            code: "constructor_invalid".into(),
            message: "x-notes.constructor needs a non-empty string path; properties must be an object and body a string when present.".into(),
            schema_id: Some(id.clone()),
            key: Some("constructor".into()),
            span: None,
        });
    let selectors = notes
        .and_then(|notes| notes.get("match"))
        .map(parse_match_selectors)
        .unwrap_or_default();
    let applies_to = match notes.and_then(|notes| notes.get("applies_to")) {
        None => AppliesTo::Note,
        Some(value) => match value.as_str() {
            Some("note") => AppliesTo::Note,
            Some("block") => AppliesTo::Block,
            Some("both") => AppliesTo::Both,
            _ => {
                return Err(Error::Catalog(format!(
                    "schema '{id}': x-notes.applies_to must be note, block or both"
                )));
            }
        },
    };
    let inherit_from_declared = notes.is_some_and(|notes| notes.contains_key("inherit_from"));
    let children_predicate = notes
        .and_then(|notes| notes.get("children"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let required = value
        .get("required")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    // `extends` is an `x-notes` member (REQ-PRP-14); the older top-level spelling still loads.
    let extends = notes
        .and_then(|notes| notes.get("extends"))
        .or_else(|| value.get("extends"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let shapes = notes
        .and_then(|notes| notes.get("shapes"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let transitions = notes
        .and_then(|notes| notes.get("transitions"))
        .map(|transitions| match transitions {
            Value::Array(items) => items.clone(),
            Value::Object(_) => vec![transitions.clone()],
            _ => Vec::new(),
        })
        .unwrap_or_default();
    let mut fields = BTreeMap::new();
    let mut field_order = Vec::new();
    if let Some(properties) = value.get("properties").and_then(Value::as_object) {
        for (key, field) in properties {
            field_order.push(key.clone());
            let notes = field.get("x-notes").and_then(Value::as_object);
            let mut value_type = field
                .get("enum")
                .and_then(Value::as_array)
                .filter(|values| !values.is_empty())
                .map(|_| PropertyType::Enum)
                .or_else(|| {
                    field.get("type").and_then(Value::as_str).and_then(|kind| {
                        match field.get("format").and_then(Value::as_str) {
                            Some("date") if kind == "string" => Some(PropertyType::Date),
                            Some("date-time") if kind == "string" => Some(PropertyType::Datetime),
                            _ => parse_property_type(kind),
                        }
                    })
                })
                .or_else(|| {
                    field
                        .get("items")
                        .and_then(|i| i.get("x-notes"))
                        .and_then(|x| x.get("kind"))
                        .and_then(Value::as_str)
                        .map(|_| PropertyType::List)
                });
            if field.get("type").and_then(Value::as_str) == Some("string")
                && notes
                    .and_then(|notes| notes.get("kind"))
                    .and_then(Value::as_str)
                    == Some("link")
            {
                value_type = Some(PropertyType::Link);
            }
            let relation_cardinality = if notes
                .and_then(|notes| notes.get("kind"))
                .and_then(Value::as_str)
                == Some("link")
            {
                Some(RelationCardinality::One)
            } else if field
                .get("items")
                .and_then(|items| items.get("x-notes"))
                .and_then(|notes| notes.get("kind"))
                .and_then(Value::as_str)
                == Some("link")
            {
                Some(RelationCardinality::Many)
            } else {
                None
            };
            fields.insert(
                key.clone(),
                FieldSchema {
                    value_type,
                    items: field.get("items").cloned(),
                    relation_cardinality,
                    enum_values: field
                        .get("enum")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default(),
                    enum_declared: field.get("enum").is_some(),
                    const_value: field.get("const").cloned(),
                    minimum: field.get("minimum").and_then(Value::as_f64),
                    maximum: field.get("maximum").and_then(Value::as_f64),
                    exclusive_minimum: field.get("exclusiveMinimum").and_then(Value::as_f64),
                    exclusive_maximum: field.get("exclusiveMaximum").and_then(Value::as_f64),
                    min_length: field.get("minLength").and_then(Value::as_u64),
                    max_length: field.get("maxLength").and_then(Value::as_u64),
                    pattern: field
                        .get("pattern")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    format: field
                        .get("format")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    storage: notes
                        .and_then(|o| o.get("storage"))
                        .and_then(Value::as_str)
                        .unwrap_or("markdown")
                        .to_string(),
                    merge: notes.and_then(|o| o.get("merge")).map_or_else(
                        || "override".into(),
                        |mode| {
                            mode.as_str()
                                .map_or_else(|| mode.to_string(), str::to_string)
                        },
                    ),
                    default: field.get("default").cloned(),
                    placement: notes
                        .and_then(|o| o.get("placement"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    auto_link: notes
                        .and_then(|o| o.get("auto_link"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    canonicalize_aliases: notes
                        .and_then(|o| o.get("canonicalize_aliases"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    widget: notes
                        .and_then(|o| o.get("widget"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    mirror: notes
                        .and_then(|o| o.get("mirror"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    disambiguate_by: notes
                        .and_then(|o| o.get("disambiguate_by"))
                        .and_then(Value::as_array)
                        .map(|values| {
                            values
                                .iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default(),
                    relation: notes.and_then(|o| o.get("kind")).and_then(Value::as_str)
                        == Some("link")
                        || field
                            .get("items")
                            .and_then(|items| items.get("x-notes"))
                            .and_then(|notes| notes.get("kind"))
                            .and_then(Value::as_str)
                            == Some("link"),
                    formula: notes
                        .and_then(|o| o.get("formula"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    prompt: notes
                        .and_then(|o| o.get("prompt"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                },
            );
        }
    }
    Ok(SchemaDocument {
        id,
        constructor,
        constructor_diagnostic,
        unsupported_keywords,
        selectors,
        applies_to,
        extends,
        inherit_from_declared,
        children_predicate,
        fields,
        field_order,
        required,
        shapes,
        transitions,
    })
}

pub(super) const SUPPORTED_JSON_SCHEMA_KEYWORDS: &[&str] = &[
    "$schema",
    "$id",
    "title",
    "description",
    "type",
    "enum",
    "const",
    "default",
    "required",
    "properties",
    "items",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "minLength",
    "maxLength",
    "pattern",
    "format",
    "x-notes",
    // Retained for the schema composition form used by the Appendix B examples.
    "extends",
];

/// Compiled `pattern` values, shared because validation runs for every note.
pub(super) fn pattern_regex(pattern: &str) -> Option<regex::Regex> {
    static CACHE: LazyLock<Mutex<HashMap<String, Option<regex::Regex>>>> =
        LazyLock::new(Default::default);
    CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(pattern.to_string())
        .or_insert_with(|| regex::Regex::new(pattern).ok())
        .clone()
}

/// The D122 formats. A date without the date shape is already a type mismatch.
pub(super) fn matches_format(format: &str, text: &str) -> bool {
    match format {
        "date" => !is_date(text) || text.parse::<chrono::NaiveDate>().is_ok(),
        // Local times without an offset are valid datetimes here.
        "date-time" => {
            !is_datetime(text)
                || chrono::DateTime::parse_from_rfc3339(text).is_ok()
                || ["%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%M:%S%.f"]
                    .iter()
                    .any(|shape| chrono::NaiveDateTime::parse_from_str(text, shape).is_ok())
        }
        "email" => text.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && !domain.is_empty()
                && !domain.contains('@')
                && !text.chars().any(char::is_whitespace)
        }),
        "uri" => text.split_once(':').is_some_and(|(scheme, _)| {
            scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
                && !text.chars().any(char::is_whitespace)
        }),
        _ => true,
    }
}

pub(super) fn unsupported_schema_keywords(value: &Value) -> Vec<String> {
    fn visit(value: &Value, unsupported: &mut BTreeSet<String>) {
        let Some(object) = value.as_object() else {
            return;
        };
        for (keyword, value) in object {
            // A pattern this engine cannot compile (look-around, backreferences) is ignored too.
            let unusable =
                keyword == "pattern" && value.as_str().is_some_and(|p| pattern_regex(p).is_none());
            if unusable || !SUPPORTED_JSON_SCHEMA_KEYWORDS.contains(&keyword.as_str()) {
                unsupported.insert(keyword.clone());
                continue;
            }
            match keyword.as_str() {
                "properties" => {
                    if let Some(properties) = value.as_object() {
                        for schema in properties.values() {
                            visit(schema, unsupported);
                        }
                    }
                }
                "items" => visit(value, unsupported),
                _ => {}
            }
        }
    }

    let mut unsupported = BTreeSet::new();
    visit(value, &mut unsupported);
    unsupported.into_iter().collect()
}

pub(super) fn unsupported_schema_keyword_diagnostic(
    schema_id: &str,
    keywords: &[String],
) -> SchemaDiagnostic {
    SchemaDiagnostic {
        code: "unsupported_schema_keyword_info".into(),
        message: format!(
            "Unsupported JSON Schema keywords are ignored: {}.",
            keywords.join(", ")
        ),
        schema_id: Some(schema_id.to_string()),
        key: None,
        span: None,
    }
}

pub(super) fn parse_match_selectors(value: &Value) -> Vec<MatchSelector> {
    let mut selectors = Vec::new();
    if let Some(items) = value.as_array() {
        for item in items {
            let Some(item) = item.as_object() else {
                continue;
            };
            if let Some(property) = item.get("property").and_then(Value::as_str) {
                for operator in ["equals", "in", "contains", "exists"] {
                    if let Some(value) = item.get(operator) {
                        selectors.push(MatchSelector::Property {
                            property: property.to_string(),
                            operator: operator.to_string(),
                            value: Some(value.clone()),
                        });
                        break;
                    }
                }
            } else if let Some(tag) = item.get("tag").and_then(Value::as_str) {
                selectors.push(MatchSelector::Tag(tag.to_string()));
            } else if let Some(folder) = item.get("folder").and_then(Value::as_str) {
                selectors.push(MatchSelector::Folder(folder.to_string()));
            } else if let Some(all) = item.get("all") {
                let children = parse_match_selectors(all);
                if !children.is_empty() {
                    selectors.push(MatchSelector::All(children));
                }
            }
        }
        return selectors;
    }

    // Revision 3 schemas used an object form. Read it generically so a key such as
    // `type` is just a selector named by the schema, not a property name in core code.
    let Some(matching) = value.as_object() else {
        return selectors;
    };
    for (property, expected) in matching {
        match property.as_str() {
            "tags" => {
                if let Some(tags) = expected.as_array() {
                    selectors.extend(
                        tags.iter()
                            .filter_map(Value::as_str)
                            .map(|tag| MatchSelector::Tag(tag.to_string())),
                    );
                }
            }
            "folders" => {
                if let Some(folders) = expected.as_array() {
                    selectors.extend(
                        folders
                            .iter()
                            .filter_map(Value::as_str)
                            .map(|folder| MatchSelector::Folder(folder.to_string())),
                    );
                }
            }
            _ => selectors.push(MatchSelector::Property {
                property: property.clone(),
                operator: "equals".into(),
                value: Some(expected.clone()),
            }),
        }
    }
    selectors
}

pub(super) fn compatible_type(expected: PropertyType, actual: PropertyType) -> bool {
    expected == actual
        // Membership is checked against the declared values, which may be of any scalar type.
        || (expected == PropertyType::Enum && actual != PropertyType::List)
        || (expected == PropertyType::List && actual == PropertyType::Link)
}

pub(crate) fn glob_match(glob: &str, path: &str) -> bool {
    let pattern = glob.split('/').collect::<Vec<_>>();
    let parts = path.split('/').collect::<Vec<_>>();
    fn match_parts(p: &[&str], s: &[&str]) -> bool {
        if p.is_empty() {
            return s.is_empty();
        }
        if p[0] == "**" {
            return match_parts(&p[1..], s) || (!s.is_empty() && match_parts(p, &s[1..]));
        }
        if s.is_empty() || !segment_match(p[0], s[0]) {
            return false;
        }
        match_parts(&p[1..], &s[1..])
    }
    fn segment_match(p: &str, s: &str) -> bool {
        // Iterative wildcard match with single-star backtracking: `*` matches any run of
        // characters within one path segment.
        let (p, s) = (p.as_bytes(), s.as_bytes());
        let (mut pi, mut si) = (0, 0);
        let mut star: Option<(usize, usize)> = None;
        while si < s.len() {
            if pi < p.len() && p[pi] == b'*' {
                star = Some((pi, si));
                pi += 1;
            } else if pi < p.len() && p[pi] == s[si] {
                pi += 1;
                si += 1;
            } else if let Some((star_pi, star_si)) = star {
                pi = star_pi + 1;
                si = star_si + 1;
                star = Some((star_pi, si));
            } else {
                return false;
            }
        }
        p[pi..].iter().all(|byte| *byte == b'*')
    }
    match_parts(&pattern, &parts)
}

pub(crate) fn validate_property_placement(
    storage: &str,
    placement: Option<&str>,
    target: &PropertyTarget,
) -> Result<()> {
    if storage == "app" {
        return Ok(());
    }
    let unrepresentable = matches!(
        (target, placement),
        (PropertyTarget::Block(_), Some("frontmatter")) | (PropertyTarget::File, Some("inline"))
    );
    if unrepresentable {
        return Err(Error::UnsafePatch(
            "the declared Markdown placement cannot represent this property scope".into(),
        ));
    }
    Ok(())
}
