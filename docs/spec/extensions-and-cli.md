# Extensions and CLI

How the `EXT` rules of [the rulebook](../implementation-roadmap.md#ext-extensions-and-cli) behave.

## Extensions

Extensions are WebAssembly modules run by Wasmtime with ABI v1 and manifest v1. Kinds are `command`, `importer`, and `exporter`. Which are on is recorded in the device-local `extensions-enabled.json` (`REQ-EXT-02`), with a hash of the manifest and module; a changed extension is off until it is turned on again. An importer call is never given `read_notes` or `read_index`: it works from the file handed to it. Each call gets a fresh `Store`, bounded by a `ResourceLimiter`, a supervised epoch ticker (50 ms), and a stack limit (`REQ-EXT-01`). A manifest may lower a limit, not raise it. Writes go through `REQ-EXT-03`.

The default 1,000-slot pooling allocator trades resident memory against a large CPU cost, so pooling waits for a profile (`REQ-EXT-05`). Measured on an Apple M4 release build, 1,000 calls of the example extension without pooling took 31 to 37 ms, with about 30 to 40 ms of CPU time and 0.4 MB more resident memory, so none is configured. `wasmi` is only for rare cold hooks.

## Host operations

`ontology.get_schemes`, `ontology.get_predicates`, and `graph.traverse` need the `read_index` capability and share `query.run`'s worker and 1 MiB response cap. `graph.traverse` takes `start`, `predicate`, `direction`, `max_depth` (1 to 32), `limit` (1 to 1,000), and `include_inferred`, and reports `truncated`. Shapes are [below](#ontology-operations) (`REQ-EXT-04`).

## The notes CLI

Subcommands are `tree`, `search`, `render`, `index`, `validate`, `query`, `patch`, `migrate`, `transfer`, `catalog`, `doctor`, `context`, `graph-export`, `mapping-coverage`, `note-id`, `css` ([free-form CSS](../free-form-css.md#19-cli)), and `ref`. Exit codes are `REQ-EXT-06`. A draft in the app blocks `patch` with `note_has_unsaved_draft` (`REQ-EXT-07`), and two patches from one revision give one winner (`REQ-EXT-08`).

## Migrations

A `rename_predicate` step rewrites property keys, typed links and the declarations that name the relation ([Renaming a relation](ontology-and-relations.md#renaming-a-relation)).

A migration is planned, shown, and applied. Applying records a `migration.apply` catalog event with the spec hash and outcome, so another device does not run it again (`REQ-EXT-09`).

A run that skips notes, for example one with an unsaved draft or a changed revision, is recorded as `partial` and still counts as run: applying the same migration again answers `already_applied`. To retry the skipped notes, write the migration again under a new ID. An app value that devices disagree about, also when one of them cleared it, is left alone and listed as `catalog_conflict:<key>`.

## Context slices

`notes context` cuts only between blocks and reports what it left out. A `lens` narrows it, with inferred edges off unless asked for (`REQ-EXT-10`).

## Graph export

`notes graph-export --format csv-edges|turtle-1.1|json-ld-1.1` exports note-to-note edges. `--format trig-1.1` is the fuller [ontology export](ontology-and-relations.md#rdf-export). Properties, blocks, concepts, and qualifiers stay behind, which is why it is called lossy. An optional `rdf_map` in a scheme file maps predicates to terms, and a relation's declared `term` overrides it. A `@context` is embedded by value and a remote one is refused: fetching contexts is slow, can pull very large files, and opens server-side request forgery (`REQ-EXT-11`). `--lint skos` prints `S13`, `S14`, `S27`, and non-transitive `skos:broader` findings (`REQ-EXT-12`). Details are [below](#graph-export). Newer drafts are `REQ-EXT-13`.

`notes mapping-coverage <vault> --index <file>` lists what has no RDF term and what `trig-1.1` leaves out ([Mapping coverage](ontology-and-relations.md#mapping-coverage)).

## Ontology operations

All three need the `read_index` capability, the one `query.run` already uses, and run on the same cancellable worker with the same 1 MiB response cap. Requests reject unknown fields.

- `ontology.get_schemes` takes no fields and returns `{"schemes":[{scheme_id,title,base_uri,pack_id,origin,concepts}]}` in id order.
- `ontology.get_predicates` takes no fields and returns `{"predicates":{<name>:<declared definition>}}` as `predicates.json` was parsed, including defaults (`cycle_policy` `warn`).
- `graph.traverse` takes `start` (a note path or note id) and `predicate`, and optionally `direction` (`outgoing` default, or `incoming`), `max_depth` (1 to 32; default the predicate's declared `max_depth`, else 12), `limit` (1 to 1,000 notes, default 1,000) and `include_inferred` (default `true`). It returns `{predicate,nodes:[{path,depth}],edges:[{source,target,origins}],truncated}`. A walk is breadth first, so each note carries its shortest distance. `origins` lists `stored` (including the declared `inverse` and `symmetric` mirrors) and `inferred`. `truncated` is true when `limit` stopped it. Both ends are notes; concept and block ends are left out.
- An undeclared predicate returns the start note alone, not an error, because a declared predicate with no edges does the same.
- Nothing accepts SQL, formula text or a view body. The extension cannot read more than the host's own readers return.

## Graph export

- `notes graph-export <vault> --index <file> --format <csv-edges|turtle-1.1|json-ld-1.1>` reads an existing index and prints to stdout. `rdf-1.1` is accepted as a spelling of `turtle-1.1`. It never creates or updates an index and never makes a network request.
- Only note-to-note edges leave the app. Stored edges are exported as written (authored or promoted, deduplicated); `--include-inferred` adds edges from `cache_inferred_edges`. The virtual `inverse` and `symmetric` mirrors that `predicates.json` implies are not exported, because the export does not carry the declarations. Properties, blocks, concepts and qualifiers are not exported. This is the "lossy" part.
- Note IRIs, the base and relation terms are those of `trig-1.1` under `.notes-app/mapping.json` (`REQ-ONT-38`), so the formats can be joined; a target with no indexed note is `<base>note/<percent-encoded path>`. Other relations are `<base>predicate/<name>`, with `--base` defaulting to `urn:notes:`. A predicate maps to a vocabulary term through an optional `rdf_map` in `.notes-app/schemes/<id>.json`: an object from predicate name to an absolute IRI, where `skos:` stands for the SKOS namespace. Files are read in name order; one predicate mapped to two different IRIs, or a relative IRI, is refused, and so is an IRI that could not stand between `<` and `>`. A scheme file the app skips for its size or because it is a link gives no terms, and a size over the limit is reported (`an_rdf_map_follows_the_rules_of_scheme_files_and_of_terms`). Predicates with no entry keep the default IRI.
- Turtle is one triple per line, valid Turtle 1.1 and N-Triples, sorted and deduplicated. JSON-LD groups edges by source under `@graph`; its `@context` is generated from the predicates present, or taken by value from `--context-file`. A `--context-file` holding `://` is refused: contexts are never fetched, and the cached context is embedded, so the output has no remote reference.
- `--lint skos` prints findings to stderr as `lint<TAB>code<TAB>severity<TAB>message` and never changes the exit code, so it cannot constrain a vault. Built: `S13` (preferred, alternative and hidden labels of one concept are pairwise disjoint) and `S14` (at most one preferred label per language). With an `rdf_map`, it also reports `S27` (`skos:related` disjoint with `skos:broaderTransitive`: a related pair that also lies on a broader chain, using `broader`, `broaderTransitive`, and `narrower` read backwards) and `skos_broader_transitive` (a predicate mapped to `skos:broader` or `skos:narrower` but declared transitive, `info`).
