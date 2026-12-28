# Extensions and CLI

How the `EXT` rules of [the rulebook](../implementation-roadmap.md#ext-extensions-and-cli) behave.

## Extensions

Extensions are WebAssembly modules run by Wasmtime with ABI v1 and manifest v1. Kinds are `command`, `importer`, and `exporter`. Which are on is recorded in the device-local `extensions-enabled.json` (`REQ-EXT-02`), with a hash of the manifest and module; a changed extension is off until it is turned on again. An importer call is never given `read_notes` or `read_index`: it works from the file handed to it. Each call gets a fresh `Store`, bounded by a `ResourceLimiter`, a supervised epoch ticker (50 ms), and a stack limit (`REQ-EXT-01`). A manifest may lower a limit, not raise it. Writes go through `REQ-EXT-03`.

The default 1,000-slot pooling allocator trades resident memory against a large CPU cost, so pooling waits for a profile (`REQ-EXT-05`). Measured on an Apple M4 release build, 1,000 calls of the example extension without pooling took 31 to 37 ms, with about 30 to 40 ms of CPU time and 0.4 MB more resident memory, so none is configured. `wasmi` is only for rare cold hooks.

## Host operations

`ontology.get_schemes`, `ontology.get_predicates`, and `graph.traverse` need the `read_index` capability and share `query.run`'s worker and 1 MiB response cap. `graph.traverse` takes `start`, `predicate`, `direction`, `max_depth` (1 to 32), `limit` (1 to 1,000), and `include_inferred`, and reports `truncated`. Shapes are in [A012](../adr/A012-ontology-host-operations.md) (`REQ-EXT-04`).

## The notes CLI

Subcommands are `tree`, `search`, `render`, `index`, `validate`, `query`, `patch`, `migrate`, `transfer`, `catalog`, `doctor`, `context`, `graph-export`, `mapping-coverage`, `note-id`, and `ref`. Exit codes are `REQ-EXT-06`. A draft in the app blocks `patch` with `note_has_unsaved_draft` (`REQ-EXT-07`), and two patches from one revision give one winner (`REQ-EXT-08`).

## Migrations

A `rename_predicate` step rewrites property keys, typed links and the declarations that name the relation ([Renaming a relation](ontology-and-relations.md#renaming-a-relation)).

A migration is planned, shown, and applied. Applying records a `migration.apply` catalog event with the spec hash and outcome, so another device does not run it again (`REQ-EXT-09`).

A run that skips notes, for example one with an unsaved draft or a changed revision, is recorded as `partial` and still counts as run: applying the same migration again answers `already_applied`. To retry the skipped notes, write the migration again under a new ID.

## Context slices

`notes context` cuts only between blocks and reports what it left out. A `lens` narrows it, with inferred edges off unless asked for (`REQ-EXT-10`).

## Graph export

`notes graph-export --format csv-edges|turtle-1.1|json-ld-1.1` exports note-to-note edges. `--format trig-1.1` is the fuller [ontology export](ontology-and-relations.md#rdf-export). Properties, blocks, concepts, and qualifiers stay behind, which is why it is called lossy. An optional `rdf_map` in a scheme file maps predicates to terms, and a relation's declared `term` overrides it. A `@context` is embedded by value and a remote one is refused: fetching contexts is slow, can pull very large files, and opens server-side request forgery (`REQ-EXT-11`). `--lint skos` prints `S13`, `S14`, `S27`, and non-transitive `skos:broader` findings (`REQ-EXT-12`). See [A013](../adr/A013-graph-export.md). Newer drafts are `REQ-EXT-13`.

`notes mapping-coverage <vault> --index <file>` lists what has no RDF term and what `trig-1.1` leaves out ([Mapping coverage](ontology-and-relations.md#mapping-coverage)).
