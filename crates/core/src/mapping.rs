//! The ontological mapping (REQ-ONT-37 to REQ-ONT-39): what notes, properties and relations
//! mean as RDF terms, the identifiers that follow from that, and TriG output.
//!
//! Every value here is derived from the declarations and the index. Nothing is written back
//! to a note or the catalog, so a note's stored identity never changes with what it says.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

use crate::correspondences::{Correspondence, Correspondences};
use crate::predicates::PredicateRegistry;
use crate::source_offset::without_bom;
use crate::{Error, Result};

mod coverage;
mod vocabulary;
pub use coverage::{Coverage, CoverageGroup, CoverageItem, coverage};
pub(crate) use vocabulary::percent_encode;
pub use vocabulary::{DEFAULT_BASE, SKOS, load_rdf_maps};

pub const MAPPING_PATH: &str = ".notes-app/mapping.json";
const MAX_MAPPING_BYTES: u64 = 1024 * 1024;
/// Hex characters of each digest: 64 bits.
const DIGEST_LEN: usize = 16;

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
/// The term a note's full ID is written under, beside its address.
const IDENTIFIER: &str = "http://purl.org/dc/terms/identifier";
/// The column of an SSSOM row that says why it was written.
const JUSTIFICATION: &str = "https://w3id.org/sssom/mapping_justification";
/// The namespaces SSSOM files abbreviate without declaring them, beside [`PREFIXES`].
const SSSOM_PREFIXES: [(&str, &str); 2] = [
    ("semapv", "https://w3id.org/semapv/vocab/"),
    ("sssom", "https://w3id.org/sssom/"),
];
/// The W3C namespaces a file may abbreviate without declaring them.
const PREFIXES: [(&str, &str); 5] = [
    ("rdf", RDF),
    ("rdfs", "http://www.w3.org/2000/01/rdf-schema#"),
    ("xsd", XSD),
    ("owl", "http://www.w3.org/2002/07/owl#"),
    ("skos", SKOS),
];

/// How the notes of one schema are named and typed. The first rule whose schema a note
/// matches applies.
#[derive(Debug, Clone, PartialEq)]
struct SubjectRule {
    schema: String,
    iri: Option<String>,
    types: Vec<String>,
}

/// How one property is written as a literal or IRI.
#[derive(Debug, Clone, Default, PartialEq)]
struct PropertyRule {
    term: Option<String>,
    datatype: Option<String>,
    language: Option<String>,
    iri: bool,
}

/// `.notes-app/mapping.json`. An absent file maps everything by name under the default base.
#[derive(Debug, Clone, Default)]
pub struct Mapping {
    base: Option<String>,
    prefixes: BTreeMap<String, String>,
    subjects: Vec<SubjectRule>,
    properties: BTreeMap<String, PropertyRule>,
    /// Predicate name to IRI from the schemes' `rdf_map`.
    scheme_terms: BTreeMap<String, String>,
    pub diagnostics: Vec<String>,
}

impl Mapping {
    /// Reads the mapping file and the schemes' `rdf_map`. A mapping file that cannot be read
    /// as written is skipped whole and reported, never half applied.
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join(MAPPING_PATH);
        let mut mapping = match std::fs::metadata(&path) {
            Ok(meta) if meta.len() > MAX_MAPPING_BYTES => Self::skipped("it is larger than 1 MiB"),
            Ok(_) => Self::from_bytes(&std::fs::read(&path).map_err(|source| Error::Io {
                path: path.clone(),
                source,
            })?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(source) => return Err(Error::Io { path, source }),
        };
        match load_rdf_maps(root) {
            Ok(terms) => mapping.scheme_terms = terms,
            Err(Error::Catalog(reason)) => mapping.diagnostics.push(format!(
                "A scheme's rdf_map is skipped: {}.",
                reason.trim_end_matches('.')
            )),
            Err(error) => return Err(error),
        }
        Ok(mapping)
    }

    fn skipped(reason: &str) -> Self {
        Self {
            diagnostics: vec![format!("{MAPPING_PATH} is skipped: {reason}.")],
            ..Self::default()
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self::parse(bytes).unwrap_or_else(|reason| Self::skipped(&reason))
    }

    fn parse(bytes: &[u8]) -> std::result::Result<Self, String> {
        let value: Value = serde_json::from_slice(without_bom(bytes))
            .map_err(|error| format!("invalid JSON ({error})"))?;
        let file = value.as_object().ok_or("it must hold an object")?;
        let text = |value: &Value, what: &str| {
            value
                .as_str()
                .filter(|text| !text.trim().is_empty())
                .map(str::to_string)
                .ok_or(format!("{what} must be a non-empty string"))
        };
        let mut out = Self::default();
        for (key, value) in file {
            match key.as_str() {
                "base" => out.base = Some(text(value, "base")?),
                "prefixes" => {
                    for (prefix, iri) in value.as_object().ok_or("prefixes must be an object")? {
                        let iri = text(iri, &format!("prefix '{prefix}'"))?;
                        if !is_iri(&iri) {
                            return Err(format!("prefix '{prefix}' is not an absolute IRI"));
                        }
                        out.prefixes.insert(prefix.clone(), iri);
                    }
                }
                "subjects" => {
                    for rule in value.as_array().ok_or("subjects must be a list")? {
                        let rule = rule.as_object().ok_or("each subject must be an object")?;
                        known_keys(rule, &["schema", "iri", "types"], "a subject")?;
                        let types = match rule.get("types") {
                            None => Vec::new(),
                            Some(Value::Array(items)) => items
                                .iter()
                                .map(|item| text(item, "a type"))
                                .collect::<std::result::Result<_, _>>()?,
                            Some(_) => return Err("types must be a list".into()),
                        };
                        out.subjects.push(SubjectRule {
                            schema: text(rule.get("schema").unwrap_or(&Value::Null), "schema")?,
                            iri: rule.get("iri").map(|v| text(v, "iri")).transpose()?,
                            types,
                        });
                    }
                }
                "properties" => {
                    for (name, rule) in value.as_object().ok_or("properties must be an object")? {
                        let rule = rule.as_object().ok_or("each property must be an object")?;
                        known_keys(rule, &["term", "datatype", "language", "as"], name)?;
                        let get = |key: &str| {
                            rule.get(key)
                                .map(|v| text(v, &format!("{name}.{key}")))
                                .transpose()
                        };
                        let language = get("language")?;
                        if language.as_deref().is_some_and(|tag| !is_language(tag)) {
                            return Err(format!("{name}.language is not a language tag"));
                        }
                        out.properties.insert(
                            name.clone(),
                            PropertyRule {
                                term: get("term")?,
                                datatype: get("datatype")?,
                                language,
                                iri: match get("as")?.as_deref() {
                                    None | Some("literal") => false,
                                    Some("iri") => true,
                                    Some(_) => {
                                        return Err(format!("{name}.as must be literal or iri"));
                                    }
                                },
                            },
                        );
                    }
                }
                other => return Err(format!("'{other}' is not a known key")),
            }
        }
        if out.base.as_deref().is_some_and(|base| !is_iri(base)) {
            return Err("base is not an absolute IRI".into());
        }
        Ok(out)
    }

    /// Sets the IRI base, as `--base` does. The file's own `base` is used when `None`.
    pub fn with_base(mut self, base: Option<String>) -> Result<Self> {
        if let Some(base) = base {
            if !is_iri(&base) {
                return Err(Error::Catalog(format!("'{base}' is not an absolute IRI")));
            }
            self.base = Some(base);
        }
        Ok(self)
    }

    /// The IRI base of every minted identifier.
    pub fn base(&self) -> &str {
        self.base.as_deref().unwrap_or(DEFAULT_BASE)
    }

    fn minted(&self, kind: &str, name: &str) -> String {
        format!("{}{kind}/{}", self.base(), percent_encode(name))
    }

    /// `prefix:name` with a known prefix becomes the full IRI; other text is left alone.
    fn expand(&self, term: &str) -> String {
        if let Some((prefix, rest)) = term.split_once(':') {
            if let Some(iri) = self.prefixes.get(prefix) {
                return format!("{iri}{rest}");
            }
            if let Some((_, iri)) = PREFIXES.iter().find(|(name, _)| *name == prefix) {
                return format!("{iri}{rest}");
            }
        }
        term.to_string()
    }

    fn declared_iri(&self, term: &str, what: &str, report: &mut Vec<String>) -> Option<String> {
        let iri = self.expand(term);
        if is_term(&iri) {
            return Some(iri);
        }
        report.push(format!(
            "{what}: '{term}' is not an IRI or a declared prefix."
        ));
        None
    }

    /// The term of a relation: its declared `term`, else the schemes' `rdf_map`, else one
    /// minted from its name.
    fn predicate_iri(
        &self,
        predicates: &PredicateRegistry,
        name: &str,
        report: &mut Vec<String>,
    ) -> String {
        predicates
            .definitions
            .get(name)
            .and_then(|definition| definition.term.as_deref())
            .and_then(|term| self.declared_iri(term, &format!("Relation '{name}'"), report))
            .or_else(|| self.scheme_terms.get(name).cloned())
            .unwrap_or_else(|| self.minted("predicate", name))
    }

    /// The relations whose declared `term` is an IRI, or a prefixed name that expands to one.
    pub fn declared_terms(&self, predicates: &PredicateRegistry) -> BTreeMap<String, String> {
        predicates
            .definitions
            .iter()
            .filter_map(|(name, definition)| {
                let iri = self.expand(definition.term.as_deref()?);
                is_term(&iri).then(|| (name.clone(), iri))
            })
            .collect()
    }

    fn property_iri(&self, name: &str, report: &mut Vec<String>) -> String {
        self.properties
            .get(name)
            .and_then(|rule| rule.term.as_deref())
            .and_then(|term| self.declared_iri(term, &format!("Property '{name}'"), report))
            .unwrap_or_else(|| self.minted("property", name))
    }

    /// Fills `{…}` in an IRI template. `None` when a value is missing or the result is not an
    /// IRI: a template is never half filled.
    fn fill(&self, template: &str, value: impl Fn(&str) -> Option<String>) -> Option<String> {
        fill_text(&self.expand(template), value).filter(|iri| is_term(iri))
    }

    /// What a relation is called in a note ID's digest: its declared term as written, else
    /// the schemes' `rdf_map`, else its name. Never a minted IRI, so that neither the base
    /// nor the mapping file changes a note's ID.
    fn predicate_key(&self, predicates: &PredicateRegistry, name: &str) -> String {
        predicates
            .definitions
            .get(name)
            .and_then(|definition| definition.term.clone())
            .or_else(|| self.scheme_terms.get(name).cloned())
            .unwrap_or_else(|| name.to_string())
    }
}

fn known_keys(
    rule: &serde_json::Map<String, Value>,
    known: &[&str],
    of: &str,
) -> std::result::Result<(), String> {
    match rule.keys().find(|key| !known.contains(&key.as_str())) {
        Some(key) => Err(format!("'{key}' is not a known key of {of}")),
        None => Ok(()),
    }
}

fn fill_text(template: &str, value: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let close = open + rest[open..].find('}')?;
        let filled = value(&rest[open + 1..close])?;
        if filled.is_empty() {
            return None;
        }
        out.push_str(&rest[..open]);
        out.push_str(&percent_encode(&filled).replace('/', "%2F"));
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// One note as the mapping reads it: file-level properties only.
#[derive(Debug, Clone, Default)]
pub struct NoteFacts {
    pub id: String,
    pub path: String,
    pub schemas: Vec<String>,
    /// `(key, value type, value)`, conflicted keys left out.
    pub properties: Vec<(String, String, Value)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A note, by its stored identity.
    Note(String),
    Concept {
        id: String,
        uri: Option<String>,
    },
    /// A name that no note or concept has.
    Unresolved(String),
}

#[derive(Debug, Clone)]
pub struct QualifierFacts {
    pub key: String,
    pub value_type: String,
    pub value: Value,
    pub target: Option<Target>,
}

#[derive(Debug, Clone)]
pub struct StatementFacts {
    pub source: String,
    pub predicate: String,
    pub target: Target,
    pub qualifiers: Vec<QualifierFacts>,
    /// Derived by a declared rule, not written in a note.
    pub inferred: bool,
}

#[derive(Debug, Clone, Default)]
pub struct GraphFacts {
    pub notes: Vec<NoteFacts>,
    pub statements: Vec<StatementFacts>,
    /// Every concept by entity id, with the URI it declares.
    pub concepts: BTreeMap<String, Option<String>>,
    /// The mapping files, read by the caller: they are not indexed.
    pub correspondences: Correspondences,
}

/// A note's identifiers under the mapping.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
pub struct NoteName {
    /// The stored identity, followed by `~` and a digest of the relations the note states.
    pub id: String,
    /// The IRI a subject template gives, else one minted from the stored identity, so that
    /// it does not change with the note's relations.
    pub iri: String,
}

/// The stored identity inside a note ID, whatever relations it was written with. A note ID
/// copied before the note's relations changed still finds the note.
pub fn stored_note_id(id: &str) -> &str {
    match id.rsplit_once('~') {
        Some((stored, digest))
            if !stored.is_empty()
                && digest.len() == DIGEST_LEN
                && digest.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            stored
        }
        _ => id,
    }
}

/// A digest over length-prefixed fields, so no two lists of fields share an encoding.
fn digest<'a>(fields: impl IntoIterator<Item = &'a str>) -> String {
    let mut hasher = blake3::Hasher::new();
    for field in fields {
        hasher.update(&(field.len() as u64).to_le_bytes());
        hasher.update(field.as_bytes());
    }
    hasher.finalize().to_hex()[..DIGEST_LEN].to_string()
}

struct Named<'a> {
    note: &'a NoteFacts,
    iri: Option<String>,
    types: Vec<String>,
}

struct Resolved<'a> {
    facts: &'a StatementFacts,
    predicate: String,
    graph: Option<String>,
    /// `graph` as the declaration writes it, filled but with its prefix unexpanded.
    graph_key: Option<String>,
}

/// The facts with their terms worked out.
pub struct Mapped<'a> {
    mapping: &'a Mapping,
    predicates: &'a PredicateRegistry,
    notes: BTreeMap<&'a str, Named<'a>>,
    statements: Vec<Resolved<'a>>,
    concepts: &'a BTreeMap<String, Option<String>>,
    correspondences: &'a [Correspondence],
    names: BTreeMap<&'a str, NoteName>,
    /// What could not be mapped as declared. Never silent, never a guess.
    pub report: Vec<String>,
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn stem(path: &str) -> &str {
    Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(path)
}

fn note_value(note: &NoteFacts, key: &str) -> Option<String> {
    match key {
        "id" => Some(note.id.clone()),
        "name" => Some(stem(&note.path).to_string()),
        _ => note
            .properties
            .iter()
            .find(|(name, ..)| name == key)
            .and_then(|(.., value)| scalar(value)),
    }
}

impl<'a> Mapped<'a> {
    pub fn new(
        mapping: &'a Mapping,
        predicates: &'a PredicateRegistry,
        facts: &'a GraphFacts,
    ) -> Self {
        let mut report = mapping.diagnostics.clone();
        report.extend(
            facts
                .correspondences
                .problems
                .iter()
                .map(|problem| problem.message.clone()),
        );
        let mut notes = BTreeMap::new();
        let mut taken = BTreeMap::<String, Vec<&str>>::new();
        for note in &facts.notes {
            let rule = mapping
                .subjects
                .iter()
                .find(|rule| note.schemas.contains(&rule.schema));
            let iri = rule.and_then(|rule| rule.iri.as_deref()).and_then(|iri| {
                let filled = mapping.fill(iri, |key| note_value(note, key));
                if filled.is_none() {
                    report.push(format!(
                        "{}: '{iri}' cannot be filled, so the note keeps its default IRI.",
                        note.path
                    ));
                }
                filled
            });
            if let Some(iri) = &iri {
                taken.entry(iri.clone()).or_default().push(&note.id);
            }
            let types = rule
                .map(|rule| {
                    let what = format!("Type '{}'", rule.schema);
                    rule.types
                        .iter()
                        .filter_map(|term| mapping.declared_iri(term, &what, &mut report))
                        .collect()
                })
                .unwrap_or_default();
            notes.insert(note.id.as_str(), Named { note, iri, types });
        }
        // Two notes under one IRI would be read as one thing: neither gets it.
        for (iri, ids) in taken.iter().filter(|(_, ids)| ids.len() > 1) {
            let mut paths = Vec::new();
            for id in ids {
                if let Some(named) = notes.get_mut(id) {
                    named.iri = None;
                    paths.push(named.note.path.as_str());
                }
            }
            paths.sort_unstable();
            report.push(format!(
                "<{iri}> is made by {}; each keeps its default IRI.",
                paths.join(", ")
            ));
        }
        let mut out = Self {
            mapping,
            predicates,
            notes,
            statements: Vec::new(),
            concepts: &facts.concepts,
            correspondences: &facts.correspondences.rows,
            names: BTreeMap::new(),
            report,
        };
        out.resolve_statements(facts);
        out.name_notes();
        out
    }

    fn resolve_statements(&mut self, facts: &'a GraphFacts) {
        for statement in &facts.statements {
            let predicate =
                self.mapping
                    .predicate_iri(self.predicates, &statement.predicate, &mut self.report);
            let (graph, graph_key) = self.graph_of(statement);
            self.statements.push(Resolved {
                facts: statement,
                predicate,
                graph,
                graph_key,
            });
        }
    }

    fn graph_of(&mut self, statement: &StatementFacts) -> (Option<String>, Option<String>) {
        let Some(template) = self
            .predicates
            .definitions
            .get(&statement.predicate)
            .and_then(|definition| definition.graph.as_deref())
        else {
            return (None, None);
        };
        let subject = self.notes.get(statement.source.as_str()).map(|n| n.note);
        let object = match &statement.target {
            Target::Note(id) => self.notes.get(id.as_str()).map(|n| n.note),
            _ => None,
        };
        let value = |name: &str| {
            let (of, key) = name.split_once('.')?;
            match of {
                "subject" => note_value(subject?, key),
                "object" => note_value(object?, key),
                "qualifier" => statement
                    .qualifiers
                    .iter()
                    .find(|q| q.key == key)
                    .and_then(|q| scalar(&q.value)),
                _ => None,
            }
        };
        let filled = self.mapping.fill(template, value);
        // Kept even when the prefix is undeclared: a note's ID must not follow the mapping file.
        let key = fill_text(template, value);
        if filled.is_none() {
            self.report.push(format!(
                "{}: the graph of '{}' cannot be filled from '{template}'; the statement is in \
                 the default graph.",
                subject.map_or(statement.source.as_str(), |n| n.path.as_str()),
                statement.predicate
            ));
        }
        (filled, key)
    }

    /// What an object is, for digests: its template IRI where it has one, so that two
    /// folders agree, else its stored identity. Never its note ID, which would make two notes
    /// that point at each other impossible to name.
    fn object_key(&self, target: &Target) -> String {
        match target {
            Target::Note(id) => self
                .notes
                .get(id.as_str())
                .and_then(|named| named.iri.clone())
                .unwrap_or_else(|| format!("note:{id}")),
            Target::Concept { id, uri } => uri.clone().unwrap_or_else(|| id.clone()),
            Target::Unresolved(name) => format!("name:{name}"),
        }
    }

    fn name_notes(&mut self) {
        let mut stated = BTreeMap::<&str, BTreeSet<(String, String, String)>>::new();
        for statement in self.statements.iter().filter(|s| !s.facts.inferred) {
            stated
                .entry(statement.facts.source.as_str())
                .or_default()
                .insert((
                    self.mapping
                        .predicate_key(self.predicates, &statement.facts.predicate),
                    match &statement.facts.target {
                        Target::Note(id) => format!("note:{id}"),
                        Target::Concept { id, .. } => format!("concept:{id}"),
                        Target::Unresolved(name) => format!("name:{name}"),
                    },
                    statement.graph_key.clone().unwrap_or_default(),
                ));
        }
        for (id, named) in &self.notes {
            let full = match stated.get(id) {
                Some(relations) => format!(
                    "{id}~{}",
                    digest(relations.iter().flat_map(|(p, o, g)| [
                        p.as_str(),
                        o.as_str(),
                        g.as_str()
                    ]))
                ),
                None => (*id).to_string(),
            };
            let iri = named
                .iri
                .clone()
                .unwrap_or_else(|| self.mapping.minted("note", id));
            self.names.insert(id, NoteName { id: full, iri });
        }
    }

    pub fn note_name(&self, stored_id: &str) -> Option<&NoteName> {
        self.names.get(stored_id)
    }

    fn target_iri(&self, target: &Target) -> Option<String> {
        match target {
            Target::Note(id) => self.names.get(id.as_str()).map(|name| name.iri.clone()),
            Target::Concept { id, uri } => Some(
                uri.clone()
                    .filter(|uri| is_iri(uri))
                    .unwrap_or_else(|| self.mapping.minted("concept", id)),
            ),
            Target::Unresolved(_) => None,
        }
    }

    /// The IRI a term of a mapping row stands for: a concept of this folder, else the row's
    /// `curie_map`, else a prefix of `mapping.json`, else an IRI as written.
    fn row_term(&self, row: &Correspondence, term: &str) -> Option<String> {
        let parts = term.split_once(':');
        if let Some((scheme, id)) = parts {
            let entity = crate::concepts::entity_id(scheme, id);
            if let Some(uri) = self.concepts.get(&entity) {
                return self.target_iri(&Target::Concept {
                    id: format!("{scheme}:{id}"),
                    uri: uri.clone(),
                });
            }
        }
        let declared = parts.and_then(|(prefix, rest)| {
            let iri = row.prefixes.get(prefix).map(String::as_str).or_else(|| {
                SSSOM_PREFIXES
                    .iter()
                    .find(|(name, _)| *name == prefix)
                    .map(|(_, iri)| *iri)
            })?;
            Some(format!("{iri}{rest}"))
        });
        Some(declared.unwrap_or_else(|| self.mapping.expand(term))).filter(|iri| is_term(iri))
    }

    /// Each mapping row as a triple and a reified statement that says why it is there. A
    /// negated row is never written as if it held.
    fn correspondence_lines(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let mut negated = 0usize;
        for row in self.correspondences {
            if row.negated {
                negated += 1;
                continue;
            }
            let terms = [
                &row.subject,
                &row.predicate,
                &row.object,
                &row.justification,
            ]
            .map(|term| self.row_term(row, term).ok_or_else(|| term.clone()));
            let [Ok(subject), Ok(predicate), Ok(object), Ok(justification)] = &terms else {
                let unknown = terms.into_iter().filter_map(std::result::Result::err);
                for term in unknown {
                    self.report.push(format!(
                        "{}: '{term}' is no concept, IRI or declared prefix, so its mapping \
                         is left out.",
                        row.path
                    ));
                }
                continue;
            };
            out.push(format!("<{subject}> <{predicate}> <{object}> ."));
            let reifier = format!(
                "<{}>",
                self.mapping.minted(
                    "mapping",
                    &digest([subject, predicate, object, justification].map(String::as_str))
                )
            );
            out.push(format!("{reifier} <{RDF}type> <{RDF}Statement> ."));
            for (part, term) in [
                ("subject", subject),
                ("predicate", predicate),
                ("object", object),
            ] {
                out.push(format!("{reifier} <{RDF}{part}> <{term}> ."));
            }
            out.push(format!("{reifier} <{JUSTIFICATION}> <{justification}> ."));
        }
        if negated > 0 {
            self.report
                .push(format!("Mappings marked Not, left out: {negated}."));
        }
        out
    }

    /// The identifier of one written statement: what it says, and what is said under it.
    fn statement_iri(&self, statement: &Resolved<'_>) -> String {
        let mut qualifiers = statement
            .facts
            .qualifiers
            .iter()
            .map(|q| {
                let target = q.target.as_ref().map(|t| self.object_key(t));
                format!(
                    "{}\0{}",
                    q.key,
                    target.unwrap_or_else(|| q.value.to_string())
                )
            })
            .collect::<Vec<_>>();
        qualifiers.sort();
        let object = self.object_key(&statement.facts.target);
        let fields = [
            statement.facts.source.as_str(),
            statement.predicate.as_str(),
            object.as_str(),
            statement.graph.as_deref().unwrap_or(""),
        ];
        self.mapping.minted(
            "statement",
            &digest(
                fields
                    .into_iter()
                    .chain(qualifiers.iter().map(String::as_str)),
            ),
        )
    }

    /// The literal or IRI terms a property value is written as.
    fn value_terms(
        &mut self,
        key: &str,
        value_type: &str,
        value: &Value,
        rule: Option<&PropertyRule>,
    ) -> Vec<String> {
        if let Value::Array(items) = value {
            return items
                .iter()
                .flat_map(|item| self.value_terms(key, value_type, item, rule))
                .collect();
        }
        let Some(text) = scalar(value) else {
            return Vec::new();
        };
        if value_type == "unset" {
            return Vec::new();
        }
        if rule.is_some_and(|rule| rule.iri) {
            return self
                .mapping
                .declared_iri(&text, &format!("Property '{key}'"), &mut self.report)
                .map(|iri| format!("<{iri}>"))
                .into_iter()
                .collect();
        }
        let literal = format!("\"{}\"", escape(&text));
        if let Some(language) = rule.and_then(|rule| rule.language.as_deref()) {
            return vec![format!("{literal}@{language}")];
        }
        let datatype = match rule.and_then(|rule| rule.datatype.as_deref()) {
            Some(declared) => {
                self.mapping
                    .declared_iri(declared, &format!("Property '{key}'"), &mut self.report)
            }
            None => match value {
                Value::Bool(_) => Some(format!("{XSD}boolean")),
                Value::Number(n) if n.is_i64() || n.is_u64() => Some(format!("{XSD}integer")),
                Value::Number(_) => Some(format!("{XSD}double")),
                _ => match value_type {
                    "date" => Some(format!("{XSD}date")),
                    "datetime" => Some(format!("{XSD}dateTime")),
                    _ => None,
                },
            },
        };
        vec![match datatype {
            Some(datatype) => format!("{literal}^^<{datatype}>"),
            None => literal,
        }]
    }

    fn qualifier_triples(&mut self, reifier: &str, index: usize) -> Vec<String> {
        let statement = self.statements[index].facts;
        let rules = self
            .predicates
            .definitions
            .get(&statement.predicate)
            .map(|definition| &definition.qualifiers);
        let mut out = Vec::new();
        for qualifier in &statement.qualifiers {
            let rule = rules.and_then(|rules| rules.get(&qualifier.key));
            let declared = rule.and_then(|rule| rule.term.as_deref()).and_then(|term| {
                self.mapping.declared_iri(
                    term,
                    &format!("Qualifier '{}'", qualifier.key),
                    &mut self.report,
                )
            });
            // A qualifier that is itself a relation is stated under that relation's term.
            let predicate = match (declared, rule.and_then(|rule| rule.relation.as_deref())) {
                (Some(iri), _) => iri,
                (None, Some(relation)) => {
                    self.mapping
                        .predicate_iri(self.predicates, relation, &mut self.report)
                }
                (None, None) => self.mapping.property_iri(&qualifier.key, &mut self.report),
            };
            let objects = match &qualifier.target {
                Some(target) => self
                    .target_iri(target)
                    .map(|iri| format!("<{iri}>"))
                    .into_iter()
                    .collect(),
                None if matches!(&qualifier.value, Value::String(_))
                    && holds_link(&qualifier.value) =>
                {
                    self.report.push(format!(
                        "Qualifier '{}' of '{}' links to no note or concept and is left out.",
                        qualifier.key, statement.predicate
                    ));
                    Vec::new()
                }
                None => {
                    let property = self.mapping.properties.get(&qualifier.key);
                    self.value_terms(
                        &qualifier.key,
                        &qualifier.value_type,
                        &qualifier.value,
                        property,
                    )
                }
            };
            for object in objects {
                out.push(format!("{reifier} <{predicate}> {object} ."));
            }
        }
        out
    }

    /// TriG 1.1: each relation as a triple in its graph, with a reified `rdf:Statement` that
    /// names it and carries its qualifiers; each note's types and properties. RDF 1.2 waits
    /// (REQ-EXT-13).
    pub fn trig(&mut self) -> String {
        let mut default = BTreeSet::new();
        let mut graphs = BTreeMap::<String, BTreeSet<String>>::new();
        let ids = self.notes.keys().copied().collect::<Vec<_>>();
        for id in ids {
            let name = &self.names[id];
            let subject = format!("<{}>", name.iri);
            default.insert(format!(
                "{subject} <{IDENTIFIER}> \"{}\" .",
                escape(&name.id)
            ));
            let (note, types) = {
                let named = &self.notes[id];
                (named.note, named.types.clone())
            };
            for kind in types {
                default.insert(format!("{subject} <{RDF}type> <{kind}> ."));
            }
            for (key, value_type, value) in &note.properties {
                // Links are relations, and are written as statements below.
                if value_type == "link" {
                    continue;
                }
                let Some(value) = without_links(value) else {
                    continue;
                };
                let predicate = self.mapping.property_iri(key, &mut self.report);
                let property = self.mapping.properties.get(key);
                for object in self.value_terms(key, value_type, &value, property) {
                    default.insert(format!("{subject} <{predicate}> {object} ."));
                }
            }
        }
        default.extend(self.correspondence_lines());
        let mut unresolved = 0usize;
        for index in 0..self.statements.len() {
            let statement = &self.statements[index];
            let Some(subject) = self.names.get(statement.facts.source.as_str()) else {
                continue;
            };
            let Some(object) = self.target_iri(&statement.facts.target) else {
                unresolved += 1;
                continue;
            };
            let triple = format!("<{}> <{}> <{object}>", subject.iri, statement.predicate);
            let graph = statement.graph.clone();
            let mut lines = vec![format!("{triple} .")];
            if !statement.facts.inferred {
                let reifier = format!("<{}>", self.statement_iri(statement));
                lines.push(format!("{reifier} <{RDF}type> <{RDF}Statement> ."));
                for (part, term) in [
                    ("subject", &subject.iri),
                    ("predicate", &statement.predicate),
                    ("object", &object),
                ] {
                    lines.push(format!("{reifier} <{RDF}{part}> <{term}> ."));
                }
                lines.extend(self.qualifier_triples(&reifier, index));
            }
            match graph {
                Some(graph) => graphs.entry(graph).or_default().extend(lines),
                None => default.extend(lines),
            }
        }
        if unresolved > 0 {
            self.report.push(format!(
                "Relations that point at no note or concept, left out: {unresolved}."
            ));
        }
        let mut out = String::new();
        for line in default {
            out.push_str(&line);
            out.push('\n');
        }
        for (graph, lines) in graphs {
            out.push_str(&format!("<{graph}> {{\n"));
            for line in lines {
                out.push_str(&format!("  {line}\n"));
            }
            out.push_str("}\n");
        }
        out
    }
}

fn holds_link(value: &Value) -> bool {
    match value {
        Value::String(text) => text.starts_with("[[") && text.ends_with("]]"),
        Value::Array(items) => items.iter().any(holds_link),
        _ => false,
    }
}

/// The value with the links in it taken out, or `None` when nothing is left.
fn without_links(value: &Value) -> Option<Value> {
    match value {
        Value::Array(items) => {
            let kept: Vec<Value> = items.iter().filter_map(without_links).collect();
            (!kept.is_empty()).then_some(Value::Array(kept))
        }
        _ => (!holds_link(value)).then(|| value.clone()),
    }
}

/// An IRI a declaration may name. `prefix:name` reads as an IRI too, so one with no `//`
/// after the colon is taken only under a scheme written that way; anything else is a prefix
/// nobody declared.
fn is_term(text: &str) -> bool {
    const SCHEMES: [&str; 12] = [
        "urn", "tag", "mailto", "doi", "info", "did", "ark", "tel", "geo", "file", "data", "isbn",
    ];
    is_iri(text)
        && text.split_once(':').is_some_and(|(scheme, rest)| {
            rest.starts_with("//") || SCHEMES.iter().any(|s| s.eq_ignore_ascii_case(scheme))
        })
}

/// An absolute IRI that can stand between `<` and `>`.
fn is_iri(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once(':') else {
        return false;
    };
    scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && !rest.is_empty()
        && !text.chars().any(|c| {
            c <= ' '
                || c.is_whitespace()
                || matches!(c, '<' | '>' | '"' | '{' | '}' | '|' | '^' | '`' | '\\')
        })
}

fn is_language(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let part = |text: &str, ok: fn(&u8) -> bool| {
        (1..=8).contains(&text.len()) && text.as_bytes().iter().all(ok)
    };
    parts
        .next()
        .is_some_and(|first| part(first, u8::is_ascii_alphabetic))
        && parts.all(|rest| part(rest, u8::is_ascii_alphanumeric))
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests;
