//! Optional, explicitly lossy graph export (REQ-EXT-11): `csv-edges`,
//! Turtle 1.1 and JSON-LD 1.1. Only note-to-note edges leave the app. Nothing here fetches
//! anything: a JSON-LD `@context` is embedded from a file the caller read locally, never from
//! a URL.

use std::collections::{BTreeMap, BTreeSet};

use crate::index::{ExportEdge, SkosFinding};
use crate::predicates::PredicateRegistry;
use crate::{Error, Result};

pub use crate::mapping::{DEFAULT_BASE, SKOS, load_rdf_maps};
use crate::markdown::percent_encode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphFormat {
    CsvEdges,
    Turtle,
    JsonLd,
}

impl GraphFormat {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "csv-edges" => Some(Self::CsvEdges),
            "turtle-1.1" | "rdf-1.1" => Some(Self::Turtle),
            "json-ld-1.1" => Some(Self::JsonLd),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GraphExportOptions {
    /// Prefix of every generated IRI. A note with no URI of its own is `<base>note/<path>`,
    /// predicates
    /// `<base>predicate/<name>`.
    pub base: String,
    /// The `@context` object of a locally cached JSON-LD context, embedded by value.
    pub context: Option<serde_json::Value>,
    /// Predicate name to absolute IRI, from the `rdf_map` of `.notes-app/schemes/*.json`.
    /// A predicate with no entry gets `<base>predicate/<name>`.
    pub predicate_iris: BTreeMap<String, String>,
    /// Note path to the note's URI under the vault's mapping, as `trig-1.1` names it. A path
    /// with no entry gets `<base>note/<path>`.
    pub note_iris: BTreeMap<String, String>,
}

impl Default for GraphExportOptions {
    fn default() -> Self {
        Self {
            base: DEFAULT_BASE.to_string(),
            context: None,
            predicate_iris: BTreeMap::new(),
            note_iris: BTreeMap::new(),
        }
    }
}

pub fn render(
    edges: &[ExportEdge],
    format: GraphFormat,
    options: &GraphExportOptions,
) -> Result<String> {
    if options.base.contains(char::is_whitespace) || options.base.contains(['<', '>', '"']) {
        return Err(Error::Catalog(
            "the IRI base may not hold spaces, '<', '>' or '\"'".into(),
        ));
    }
    Ok(match format {
        GraphFormat::CsvEdges => csv_edges(edges),
        GraphFormat::Turtle => turtle(edges, options),
        GraphFormat::JsonLd => json_ld(edges, options)?,
    })
}

/// A note IRI: unreserved characters and `/` stay, everything else is percent-encoded.
pub fn note_iri(base: &str, path: &str) -> String {
    format!("{base}note/{}", percent_encode(path))
}

pub fn predicate_iri(base: &str, name: &str) -> String {
    format!("{base}predicate/{}", percent_encode(name))
}

fn predicate_iri_for(options: &GraphExportOptions, name: &str) -> String {
    options
        .predicate_iris
        .get(name)
        .cloned()
        .unwrap_or_else(|| predicate_iri(&options.base, name))
}

fn note_iri_for(options: &GraphExportOptions, path: &str) -> String {
    options
        .note_iris
        .get(path)
        .cloned()
        .unwrap_or_else(|| note_iri(&options.base, path))
}

fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

fn csv_edges(edges: &[ExportEdge]) -> String {
    let mut out = String::from("predicate,source,target,origin\n");
    for edge in edges {
        out.push_str(&format!(
            "{},{},{},{}\n",
            csv_field(&edge.predicate),
            csv_field(&edge.source),
            csv_field(&edge.target),
            csv_field(&edge.origins.join("+")),
        ));
    }
    out
}

/// One triple per line, which is valid Turtle 1.1 and valid N-Triples.
fn turtle(edges: &[ExportEdge], options: &GraphExportOptions) -> String {
    let mut triples = BTreeSet::new();
    for edge in edges {
        triples.insert(format!(
            "<{}> <{}> <{}> .\n",
            note_iri_for(options, &edge.source),
            predicate_iri_for(options, &edge.predicate),
            note_iri_for(options, &edge.target),
        ));
    }
    triples.into_iter().collect()
}

fn json_ld(edges: &[ExportEdge], options: &GraphExportOptions) -> Result<String> {
    let context = match &options.context {
        Some(context) => context.clone(),
        None => {
            let names: BTreeSet<&str> = edges.iter().map(|e| e.predicate.as_str()).collect();
            let mut map = serde_json::Map::new();
            for name in names {
                map.insert(
                    name.to_string(),
                    serde_json::json!({
                        "@id": predicate_iri_for(options, name),
                        "@type": "@id",
                    }),
                );
            }
            serde_json::Value::Object(map)
        }
    };
    let mut nodes: std::collections::BTreeMap<String, serde_json::Map<String, serde_json::Value>> =
        std::collections::BTreeMap::new();
    for edge in edges {
        let node = nodes.entry(edge.source.clone()).or_default();
        let list = node
            .entry(edge.predicate.clone())
            .or_insert_with(|| serde_json::Value::Array(Vec::new()));
        if let serde_json::Value::Array(items) = list {
            items.push(serde_json::json!({"@id": note_iri_for(options, &edge.target)}));
        }
    }
    let graph: Vec<serde_json::Value> = nodes
        .into_iter()
        .map(|(source, mut node)| {
            let mut object = serde_json::Map::new();
            object.insert("@id".into(), note_iri_for(options, &source).into());
            object.append(&mut node);
            serde_json::Value::Object(object)
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({"@context": context, "@graph": graph}))
        .map(|text| text + "\n")
        .map_err(|error| Error::Catalog(error.to_string()))
}

/// SKOS graph checks (REQ-EXT-12), over the edges about to be
/// exported and the predicates mapped to SKOS terms. Optional export diagnostics only:
///
/// - `S27`: `skos:related` is disjoint with `skos:broaderTransitive`. A pair that is related
///   in either direction and also lies on a broader chain is reported once.
/// - `skos_broader_transitive`: a predicate mapped to `skos:broader` or `skos:narrower` is
///   declared transitive. SKOS keeps those two non-transitive; the transitive terms exist
///   for that.
pub fn skos_graph_findings(
    edges: &[ExportEdge],
    predicate_iris: &BTreeMap<String, String>,
    predicates: &PredicateRegistry,
) -> Vec<SkosFinding> {
    let term = |iri: &str| iri.strip_prefix(SKOS).map(str::to_string);
    let mut findings = Vec::new();
    for (name, iri) in predicate_iris {
        if matches!(term(iri).as_deref(), Some("broader" | "narrower"))
            && predicates
                .definitions
                .get(name)
                .is_some_and(|d| d.transitive)
        {
            findings.push(SkosFinding {
                code: "skos_broader_transitive",
                severity: "info",
                entity_id: name.clone(),
                message: format!(
                    "'{name}' is mapped to {iri} but declared transitive; SKOS broader and narrower are not transitive, use the Transitive terms."
                ),
            });
        }
    }
    // `(child, parent)` pairs: the parent is broader than the child.
    let mut up = BTreeSet::<(String, String)>::new();
    let mut related = BTreeSet::<(String, String)>::new();
    for edge in edges {
        let Some(kind) = predicate_iris
            .get(&edge.predicate)
            .and_then(|iri| term(iri))
        else {
            continue;
        };
        match kind.as_str() {
            "broader" | "broaderTransitive" => {
                up.insert((edge.source.clone(), edge.target.clone()));
            }
            "narrower" | "narrowerTransitive" => {
                up.insert((edge.target.clone(), edge.source.clone()));
            }
            "related" => {
                related.insert((edge.source.clone(), edge.target.clone()));
            }
            _ => {}
        }
    }
    let mut closure = up.clone();
    loop {
        let mut grown = Vec::new();
        for (a, b) in &closure {
            for (c, d) in &closure {
                if b == c && a != d && !closure.contains(&(a.clone(), d.clone())) {
                    grown.push((a.clone(), d.clone()));
                }
            }
        }
        if grown.is_empty() {
            break;
        }
        closure.extend(grown);
    }
    let mut reported = BTreeSet::new();
    for (a, b) in &related {
        if closure.contains(&(a.clone(), b.clone())) || closure.contains(&(b.clone(), a.clone())) {
            let pair = if a <= b {
                (a.clone(), b.clone())
            } else {
                (b.clone(), a.clone())
            };
            if reported.insert(pair.clone()) {
                findings.push(SkosFinding {
                    code: "S27",
                    severity: "warning",
                    entity_id: pair.0.clone(),
                    message: format!(
                        "{} and {} are related and also on one broader chain; skos:related is disjoint with skos:broaderTransitive.",
                        pair.0, pair.1
                    ),
                });
            }
        }
    }
    findings
}

/// Reads one cached JSON-LD context file's `@context`. A URL is refused: contexts are never
/// fetched (REQ-EXT-11).
pub fn load_cached_context(path: &std::path::Path) -> Result<serde_json::Value> {
    let shown = path.to_string_lossy();
    if shown.contains("://") {
        return Err(Error::Catalog(
            "a JSON-LD context must be a local file; contexts are never fetched".into(),
        ));
    }
    let bytes = std::fs::read(path).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|error| Error::Catalog(error.to_string()))?;
    match value {
        serde_json::Value::Object(mut object) if object.contains_key("@context") => {
            Ok(object.remove("@context").expect("checked"))
        }
        other @ serde_json::Value::Object(_) => Ok(other),
        _ => Err(Error::Catalog(
            "a cached JSON-LD context must be a JSON object".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(p: &str, s: &str, t: &str) -> ExportEdge {
        ExportEdge {
            predicate: p.into(),
            source: s.into(),
            target: t.into(),
            origins: vec!["stored".into()],
        }
    }

    /// Reads back the one-triple-per-line form the exporter writes.
    fn read_triples(text: &str, base: &str) -> Vec<(String, String, String)> {
        let unwrap = |part: &str, marker: &str| -> String {
            let inner = part.trim().trim_start_matches('<').trim_end_matches('>');
            let rest = inner
                .strip_prefix(&format!("{base}{marker}"))
                .expect("prefix");
            let mut out = Vec::new();
            let bytes = rest.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'%' {
                    out.push(u8::from_str_radix(&rest[i + 1..i + 3], 16).unwrap());
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            String::from_utf8(out).unwrap()
        };
        text.lines()
            .map(|line| {
                let line = line.strip_suffix(" .").expect("triple ends with ' .'");
                let mut parts = line.splitn(3, ' ');
                let (s, p, o) = (
                    parts.next().unwrap(),
                    parts.next().unwrap(),
                    parts.next().unwrap(),
                );
                (
                    unwrap(s, "note/"),
                    unwrap(p, "predicate/"),
                    unwrap(o, "note/"),
                )
            })
            .collect()
    }

    #[test]
    fn turtle_round_trips_every_edge_including_awkward_paths() {
        let edges = [
            edge("part", "A b/Entry é.md", "C.md"),
            edge("part", "C.md", "D#1.md"),
            edge("peer", "C.md", "A b/Entry é.md"),
        ];
        let text = render(&edges, GraphFormat::Turtle, &GraphExportOptions::default()).unwrap();
        let mut back = read_triples(&text, DEFAULT_BASE);
        back.sort();
        let mut want: Vec<_> = edges
            .iter()
            .map(|e| (e.source.clone(), e.predicate.clone(), e.target.clone()))
            .collect();
        want.sort();
        assert_eq!(back, want);
        assert!(!text.contains("http://") && !text.contains("https://"));
    }

    #[test]
    fn csv_edges_quotes_fields_and_lists_origins() {
        let mut e = edge("part", "A,b.md", "C.md");
        e.origins = vec!["inferred".into(), "stored".into()];
        let text = render(&[e], GraphFormat::CsvEdges, &GraphExportOptions::default()).unwrap();
        assert_eq!(
            text,
            "predicate,source,target,origin\npart,\"A,b.md\",C.md,inferred+stored\n"
        );
    }

    #[test]
    fn json_ld_embeds_a_local_context_by_value_and_groups_edges_by_source() {
        let edges = [edge("part", "A.md", "B.md"), edge("part", "A.md", "C.md")];
        let text = render(&edges, GraphFormat::JsonLd, &GraphExportOptions::default()).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["@context"]["part"]["@id"], "urn:notes:predicate/part");
        assert_eq!(value["@graph"].as_array().unwrap().len(), 1);
        assert_eq!(value["@graph"][0]["part"].as_array().unwrap().len(), 2);

        let options = GraphExportOptions {
            context: Some(serde_json::json!({"part": "urn:cached:part"})),
            ..GraphExportOptions::default()
        };
        let cached: serde_json::Value =
            serde_json::from_str(&render(&edges, GraphFormat::JsonLd, &options).unwrap()).unwrap();
        assert_eq!(cached["@context"]["part"], "urn:cached:part");
    }

    #[test]
    fn a_context_url_is_refused_and_never_fetched() {
        let error = load_cached_context(std::path::Path::new("https://schema.org/context.json"))
            .unwrap_err();
        assert!(error.to_string().contains("never fetched"));
    }

    #[test]
    fn a_base_with_markup_characters_is_refused() {
        let options = GraphExportOptions {
            base: "urn:a> <b:".into(),
            ..GraphExportOptions::default()
        };
        assert!(render(&[], GraphFormat::Turtle, &options).is_err());
    }

    fn maps(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn a_mapped_predicate_uses_its_iri_in_turtle_and_json_ld() {
        let options = GraphExportOptions {
            predicate_iris: maps(&[("part", "http://example.invalid/vocab#part")]),
            ..GraphExportOptions::default()
        };
        let edges = [edge("part", "A.md", "B.md"), edge("peer", "A.md", "C.md")];
        let turtle = render(&edges, GraphFormat::Turtle, &options).unwrap();
        assert!(turtle.contains("<http://example.invalid/vocab#part>"));
        assert!(turtle.contains("<urn:notes:predicate/peer>"));
        let ld: serde_json::Value =
            serde_json::from_str(&render(&edges, GraphFormat::JsonLd, &options).unwrap()).unwrap();
        assert_eq!(
            ld["@context"]["part"]["@id"],
            "http://example.invalid/vocab#part"
        );
    }

    #[test]
    fn rdf_maps_expand_the_skos_prefix_and_refuse_conflicts_and_relative_iris() {
        let dir = tempfile::tempdir().unwrap();
        let schemes = dir.path().join(".notes-app/schemes");
        std::fs::create_dir_all(&schemes).unwrap();
        std::fs::write(
            schemes.join("a.json"),
            r#"{"title":"A","rdf_map":{"part":"skos:broader","peer":"skos:related"}}"#,
        )
        .unwrap();
        std::fs::write(
            schemes.join("b.json"),
            r#"{"title":"B","rdf_map":{"part":"skos:broader"}}"#,
        )
        .unwrap();
        let map = load_rdf_maps(dir.path()).unwrap();
        assert_eq!(map["part"], format!("{SKOS}broader"));
        std::fs::write(
            schemes.join("b.json"),
            r#"{"title":"B","rdf_map":{"part":"urn:x:other"}}"#,
        )
        .unwrap();
        assert!(load_rdf_maps(dir.path()).is_err());
        std::fs::write(
            schemes.join("b.json"),
            r#"{"title":"B","rdf_map":{"other":"relative"}}"#,
        )
        .unwrap();
        assert!(load_rdf_maps(dir.path()).is_err());
        assert!(load_rdf_maps(&dir.path().join("none")).unwrap().is_empty());
    }

    #[test]
    fn an_rdf_map_follows_the_rules_of_scheme_files_and_of_terms() {
        let dir = tempfile::tempdir().unwrap();
        let schemes = dir.path().join(".notes-app/schemes");
        std::fs::create_dir_all(&schemes).unwrap();
        let file = schemes.join("a.json");
        let text = |iri: &str| format!(r#"{{"title":"A","rdf_map":{{"part":"{iri}"}}}}"#);

        // Not valid between `<` and `>`, so a relation's own `term` may not hold them either.
        for iri in [
            "https://example.org/{a}",
            "https://example.org/a^b",
            "https://example.org/a\u{a0}b",
        ] {
            std::fs::write(&file, text(iri)).unwrap();
            assert!(load_rdf_maps(dir.path()).is_err(), "{iri}");
        }

        // Over the size limit the scheme is skipped, and so is its map.
        let large = crate::concepts::MAX_SCHEME_FILE_BYTES as usize;
        std::fs::write(&file, text("https://example.org/a") + &" ".repeat(large)).unwrap();
        let error = load_rdf_maps(dir.path()).unwrap_err().to_string();
        assert!(error.contains("the limit is"), "{error}");
        let mapping = crate::mapping::Mapping::load(dir.path()).unwrap();
        assert!(mapping.diagnostics[0].contains("the limit is"));

        // A linked file is no scheme.
        #[cfg(unix)]
        {
            let outside = dir.path().join("outside.json");
            std::fs::write(&outside, text("https://example.org/a")).unwrap();
            std::fs::remove_file(&file).unwrap();
            std::os::unix::fs::symlink(&outside, &file).unwrap();
            assert!(load_rdf_maps(dir.path()).unwrap().is_empty());
        }
    }

    #[test]
    fn s27_reports_a_related_pair_that_is_also_on_a_broader_chain() {
        let iris = maps(&[
            ("part", &format!("{SKOS}broader")),
            ("peer", &format!("{SKOS}related")),
        ]);
        let edges = [
            edge("part", "A.md", "B.md"),
            edge("part", "B.md", "C.md"),
            edge("peer", "C.md", "A.md"),
            edge("peer", "A.md", "D.md"),
        ];
        let found = skos_graph_findings(&edges, &iris, &PredicateRegistry::default());
        let messages: Vec<_> = found
            .iter()
            .map(|f| (f.code, f.entity_id.as_str()))
            .collect();
        assert_eq!(messages, [("S27", "A.md")]);
        assert!(found[0].message.contains("A.md and C.md"));
    }

    #[test]
    fn a_transitive_predicate_mapped_to_skos_broader_is_reported() {
        let iris = maps(&[
            ("part", &format!("{SKOS}broader")),
            ("below", &format!("{SKOS}broaderTransitive")),
        ]);
        let predicates = PredicateRegistry::from_bytes(
            br#"{"part":{"transitive":true},"below":{"transitive":true}}"#,
        );
        let found = skos_graph_findings(&[], &iris, &predicates);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].code, "skos_broader_transitive");
        assert_eq!(found[0].entity_id, "part");
    }
}
