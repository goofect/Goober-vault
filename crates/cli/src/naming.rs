//! The ontological mapping from the command line: RDF export and note IDs (REQ-ONT-38,
//! REQ-ONT-39). Reads the vault and an existing index, and writes neither.

use std::collections::BTreeMap;

use notes_core::Vault;
use notes_core::index::IndexReader;
use notes_core::mapping::{GraphFacts, Mapped, Mapping, stored_note_id};
use notes_core::predicates::PredicateRegistry;

fn inputs(
    vault: &Vault,
    index: &IndexReader,
    base: Option<String>,
    include_inferred: bool,
) -> Result<(Mapping, PredicateRegistry, GraphFacts), String> {
    let mapping = Mapping::load(vault.root())
        .and_then(|mapping| mapping.with_base(base))
        .map_err(|error| error.to_string())?;
    let predicates = PredicateRegistry::load(vault.root()).map_err(|error| error.to_string())?;
    let facts = index
        .mapping_facts(include_inferred)
        .map_err(|error| error.to_string())?;
    Ok((mapping, predicates, facts))
}

/// The relation terms of a Turtle or JSON-LD export: the schemes' `rdf_map`, overridden by a
/// relation's declared `term`.
pub fn predicate_terms(vault: &Vault) -> Result<BTreeMap<String, String>, String> {
    let mut terms = notes_core::semantic_export::load_rdf_maps(vault.root())
        .map_err(|error| error.to_string())?;
    let mapping = Mapping::load(vault.root()).map_err(|error| error.to_string())?;
    let predicates = PredicateRegistry::load(vault.root()).map_err(|error| error.to_string())?;
    terms.extend(mapping.declared_terms(&predicates));
    Ok(terms)
}

/// Prints the vault as TriG 1.1. What could not be mapped as declared goes to stderr.
pub fn trig(
    vault: &Vault,
    index: &IndexReader,
    base: Option<String>,
    include_inferred: bool,
) -> Result<(), String> {
    let (mapping, predicates, facts) = inputs(vault, index, base, include_inferred)?;
    let mut mapped = Mapped::new(&mapping, &predicates, &facts);
    print!("{}", mapped.trig());
    for message in &mapped.report {
        eprintln!("mapping\t{message}");
    }
    Ok(())
}

/// Prints one note's ID and URI. `note` is its path, or an ID copied earlier.
pub fn note_id(
    vault: &Vault,
    index: &IndexReader,
    note: &str,
    base: Option<String>,
    json: bool,
) -> Result<(), String> {
    let (mapping, predicates, facts) = inputs(vault, index, base, false)?;
    let found = facts
        .notes
        .iter()
        .find(|candidate| candidate.path == note)
        .or_else(|| {
            let stored = stored_note_id(note);
            facts.notes.iter().find(|candidate| candidate.id == stored)
        })
        .ok_or_else(|| format!("no indexed note has the path or ID '{note}'"))?;
    let mapped = Mapped::new(&mapping, &predicates, &facts);
    let name = mapped
        .note_name(&found.id)
        .ok_or_else(|| format!("'{note}' has no ID"))?;
    if json {
        let value = serde_json::json!({ "path": found.path, "id": name.id, "uri": name.iri });
        println!("{value}");
    } else {
        println!("path\t{}\nid\t{}\nuri\t{}", found.path, name.id, name.iri);
    }
    Ok(())
}
