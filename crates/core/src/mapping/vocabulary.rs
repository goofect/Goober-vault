//! What the graph export and the ontological mapping share: the default IRI base, IRI
//! escaping and the schemes' `rdf_map`.

use std::collections::BTreeMap;
use std::path::Path;

use crate::concepts::{ConceptRegistry, MAX_SCHEME_FILE_BYTES, declaration_files, read_limited};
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
    let mut unread = ConceptRegistry::default();
    let base = root.join(".notes-app");
    let files = declaration_files(&base, ".notes-app", "schemes", "json", &mut unread);
    if let Some(problem) = unread.diagnostics.pop() {
        return Err(Error::Catalog(problem.message));
    }
    let mut map = BTreeMap::<String, String>::new();
    for (_, path, _) in files {
        let bytes = read_limited(&path, MAX_SCHEME_FILE_BYTES).map_err(Error::Catalog)?;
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
            if !super::is_iri(&iri) {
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
