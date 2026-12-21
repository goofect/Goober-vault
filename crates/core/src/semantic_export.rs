//! Optional, explicitly lossy graph export (roadmap sections 1, 6 and 8, W5 O3): `csv-edges`,
//! Turtle 1.1 and JSON-LD 1.1. Only note-to-note edges leave the app. Nothing here fetches
//! anything: a JSON-LD `@context` is embedded from a file the caller read locally, never from
//! a URL. See docs/adr/A013.

use std::collections::BTreeSet;

use crate::index::ExportEdge;
use crate::{Error, Result};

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

/// The IRI base for notes and predicates when the caller gives none.
pub const DEFAULT_BASE: &str = "urn:notes:";

#[derive(Debug, Clone)]
pub struct GraphExportOptions {
    /// Prefix of every generated IRI. Notes are `<base>note/<path>`, predicates
    /// `<base>predicate/<name>`.
    pub base: String,
    /// The `@context` object of a locally cached JSON-LD context, embedded by value.
    pub context: Option<serde_json::Value>,
}

impl Default for GraphExportOptions {
    fn default() -> Self {
        Self {
            base: DEFAULT_BASE.to_string(),
            context: None,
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

fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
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
            note_iri(&options.base, &edge.source),
            predicate_iri(&options.base, &edge.predicate),
            note_iri(&options.base, &edge.target),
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
                        "@id": predicate_iri(&options.base, name),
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
            items.push(serde_json::json!({"@id": note_iri(&options.base, &edge.target)}));
        }
    }
    let graph: Vec<serde_json::Value> = nodes
        .into_iter()
        .map(|(source, mut node)| {
            let mut object = serde_json::Map::new();
            object.insert("@id".into(), note_iri(&options.base, &source).into());
            object.append(&mut node);
            serde_json::Value::Object(object)
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({"@context": context, "@graph": graph}))
        .map(|text| text + "\n")
        .map_err(|error| Error::Catalog(error.to_string()))
}

/// Reads one cached JSON-LD context file's `@context`. A URL is refused: contexts are never
/// fetched (roadmap section 6).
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
            context: None,
        };
        assert!(render(&[], GraphFormat::Turtle, &options).is_err());
    }
}
