# A013: Optional graph export and the SKOS label lint

Status: accepted (agent-chosen where the roadmap is silent, flagged for review)

## Context

Roadmap sections 1, 6, 8 (W5 O3) and 11 call for an optional, explicitly lossy export to RDF 1.1 / Turtle 1.1, to JSON-LD 1.1 using locally cached contexts only, and to `csv-edges`, plus an opt-in SKOS lint (`S13`, `S14`, `S27`, non-transitive `skos:broader`). They say `schemes/<id>.json` may carry "RDF 1.1/SKOS maps", but no shape for those maps, no IRI scheme for notes, and no command name.

## Decision

- `notes graph-export <vault> --index <file> --format <csv-edges|turtle-1.1|json-ld-1.1>` reads an existing index and prints to stdout. `rdf-1.1` is accepted as a spelling of `turtle-1.1`. It never creates or updates an index and never makes a network request.
- Only note-to-note edges leave the app. Stored edges are exported as written (authored or promoted, deduplicated); `--include-inferred` adds edges from `cache_inferred_edges`. The virtual `inverse` and `symmetric` mirrors that `predicates.json` implies are not exported, because the export does not carry the declarations. Properties, blocks, concepts and qualifiers are not exported. This is the "lossy" part.
- IRIs are `<base>note/<percent-encoded path>` and `<base>predicate/<name>`, with `--base` defaulting to `urn:notes:`. Because no scheme map shape exists, predicates are not mapped to `skos:` or other vocabularies. A scheme-level IRI map is open for the owner.
- Turtle is one triple per line, valid Turtle 1.1 and N-Triples, sorted and deduplicated. JSON-LD groups edges by source under `@graph`; its `@context` is generated from the predicates present, or taken by value from `--context-file`. A `--context-file` holding `://` is refused: contexts are never fetched, and the cached context is embedded, so the output has no remote reference.
- `--lint skos` prints findings to stderr as `lint<TAB>code<TAB>severity<TAB>message` and never changes the exit code, so it cannot constrain a vault. Built: `S13` (preferred, alternative and hidden labels of one concept are pairwise disjoint) and `S14` (at most one preferred label per language). Not built: `S27` and the non-transitive `skos:broader` check, which need a predicate-to-SKOS mapping.

## Consequences

The round trip in the verification matrix is covered for Turtle by an exporter and reader test with no HTTP. JSON-LD round-trips through a cached context only as far as the embedded context is faithful. RDF 1.2, JSON-LD 1.3 and SHACL 1.2 Rules stay deferred.
