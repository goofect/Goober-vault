//! What the graph export and the ontological mapping share: the default IRI base, IRI
//! escaping and the schemes' `rdf_map`.

use std::collections::BTreeMap;
use std::path::Path;

use crate::{Error, Result};

/// The SKOS namespace, for the `skos:` prefix in a scheme's `rdf_map`.
pub const SKOS: &str = "http://www.w3.org/2004/02/skos/core#";

/// The IRI base for notes and predicates when the caller gives none.
pub const DEFAULT_BASE: &str = "urn:notes:";

pub(crate) fn percent_encode(text: &str) -> String {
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

/// Reads the optional `rdf_map` of every `.notes-app/schemes/*.json`: an object from predicate
/// name to an absolute IRI, where a `skos:` prefix stands for the SKOS namespace. Files are
/// read in name order. A predicate mapped to two different IRIs is refused rather than
/// guessed, and so is an IRI that is not absolute or holds markup characters.
pub fn load_rdf_maps(root: &Path) -> Result<BTreeMap<String, String>> {
    let dir = root.join(".notes-app/schemes");
    let mut names = Vec::new();
    match std::fs::read_dir(&dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(|source| Error::Io {
                    path: dir.clone(),
                    source,
                })?;
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "json") && path.is_file() {
                    names.push(path);
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(source) => return Err(Error::Io { path: dir, source }),
    }
    names.sort();
    let mut map = BTreeMap::<String, String>::new();
    for path in names {
        let bytes = std::fs::read(&path).map_err(|source| Error::Io {
            path: path.clone(),
            source,
        })?;
        let Ok(serde_json::Value::Object(file)) =
            serde_json::from_slice::<serde_json::Value>(super::without_bom(&bytes))
        else {
            continue;
        };
        let Some(entries) = file.get("rdf_map") else {
            continue;
        };
        let Some(entries) = entries.as_object() else {
            return Err(Error::Catalog(format!(
                "{}: rdf_map must be an object from relation name to IRI",
                path.display()
            )));
        };
        for (predicate, iri) in entries {
            let iri = iri.as_str().ok_or_else(|| {
                Error::Catalog(format!(
                    "{}: rdf_map.{predicate} must be a string",
                    path.display()
                ))
            })?;
            let iri = match iri.strip_prefix("skos:") {
                Some(rest) => format!("{SKOS}{rest}"),
                None => iri.to_string(),
            };
            if !is_absolute_iri(&iri) {
                return Err(Error::Catalog(format!(
                    "{}: rdf_map.{predicate} is not an absolute IRI",
                    path.display()
                )));
            }
            if let Some(previous) = map.insert(predicate.clone(), iri.clone())
                && previous != iri
            {
                return Err(Error::Catalog(format!(
                    "relation '{predicate}' is mapped to two different IRIs by the schemes"
                )));
            }
        }
    }
    Ok(map)
}

fn is_absolute_iri(iri: &str) -> bool {
    let Some((scheme, rest)) = iri.split_once(':') else {
        return false;
    };
    scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && !rest.is_empty()
        && !iri.contains(char::is_whitespace)
        && !iri.contains(['<', '>', '"'])
}
