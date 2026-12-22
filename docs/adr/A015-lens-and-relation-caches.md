# A015: Lens fields and the `cache_relation_*` keys

Status: accepted (agent-chosen where the roadmap is silent, flagged for review)

## Context

The roadmap (revision 3) gave the lens five fields: `schemes`, `qualifier_filter`, `include_inferred`, `max_inference_hops` and `as_of`, and says saved views, fenced view blocks and `context.compile` accept it. It defines none of them beyond the name. It named `cache_relation_closure` and `cache_promoted_edges`, and the live index also has `cache_relation_edges`; its reference schema and `schema.sql` define none of the three, so the roadmap gives no keys for them.

## Decision

**Lens.** `include_inferred` (A008), `max_inference_hops` and `qualifier_filter` are built on saved views and on context specs. A fenced `view` block holds a view spec, so it takes the same fields.

- `max_inference_hops` (1 to 32) drops inferred edges whose `depth` is greater. Stored edges are not affected.
- `qualifier_filter` is a list of `{key, equals?}`, at most 8, all of which must hold. A stored edge passes when its assertion has a qualifier with that key (and, with `equals`, a value that reads as that text, whether stored as text or number), from any origin. An inferred edge passes when the qualifiers its rules propagated (A003) satisfy the same test, so a filter on a key the predicate does not list in `propagate_qualifiers` removes the inferred edges. The virtual `inverse` and `symmetric` mirrors of a stored edge are not stored assertions, so a qualifier filter removes them.
- No lens field names a property or qualifier: the keys come from the file.
- Defaults differ on purpose. A view draws inferred edges unless `include_inferred` is `false` (the roadmap's "implied links appear in normal views"). A context keeps stored edges only unless it says `include_inferred: true`, so a context written before lenses existed compiles byte for byte as it did.
- `schemes` and `as_of` are not built. The roadmap does not say what a scheme filter selects on a note-to-note edge, nor which qualifiers hold the dates `as_of` compares, and any answer would name a qualifier in code. The lens rejects them as unknown keys rather than ignoring them. Open for the owner.

**`cache_relation_*`.** (Replaced by [A019](A019-one-schema.md): they are now keyed by note id.) They stay keyed by note path. They are derived caches, rebuilt from `relation_edges` (which is keyed by file id since PR 233) in the same transaction as every parse, so a rename rewrites rows but never loses data, and the roadmap states no column list to follow. Re-keying them would touch about 76 sites in eight files for no change in behaviour. Revisit if profiling shows rename cost, or if section 9 gains definitions.

## Consequences

A view or context that sets a lens key outside this list fails validation with the key named. Contexts and views share one `ViewLens` type, so the Host binding and both JSON schemas carry the same three fields.
