# A002: Inferred edges and Markdown qualifiers in the live index

Status: accepted (agent-chosen; roadmap revision 3 leaves these open, flagged for review)

## Context

The reference schema defines `cache_inferred_edges` and `assertion_qualifiers` but not the inference semantics (depth, `rule_id`, trace shape) or exactly which Markdown becomes a qualifier. The earlier O1 to O3 status listed these as open.

## Decision: inferred edges

- **Input** is the stored relation edges only: authored, promoted and `both` rows of `relation_edges` whose source and target both resolve to notes, with self edges removed. Virtual inverse or symmetric rows and earlier inferred rows are never input, so inference does not feed itself.
- **Rules** come from `predicate_rules`, which is filled from `.notes-app/predicates.json` and schema mirrors. Kinds built: `symmetric`, `inverse`, `transitive`. `sub_property`, `chain` and `derived_rule` stay in the table's `CHECK` and are not produced yet.
- **A row is never** a stored edge, a self edge, or a duplicate. A transitive row has `depth >= 2`, the length of the shortest path, capped by the rule's `max_depth`. Symmetric and inverse rows have depth 1.
- **`rule_id`** is the name of the predicate whose rule produced the row.
- **`derivation_json`** is `{"rule": kind, "via": {predicate, source, target}}` for symmetric and inverse, and `{"rule": "transitive", "predicate": p, "path": [entity ids]}` for transitive. `propagated_qual_json` stays NULL until qualifier propagation is specified.
- **Refresh** rebuilds the whole cache whenever the relation caches change.
- **Oracle.** The differential test in `index/inferred.rs` compares the cache with an independent set-and-layer oracle over seeded random edit, delete and dangling-link sequences. A SQL `oracle_inferred_edges` view is not in the contract; this Rust oracle stands in for it.

## Decision: Markdown qualifiers

- A property on an **indented child bullet** under the relation's block is a `child_block` qualifier. An inline `[key:: value]` span in the **same block** is a `span` qualifier, except a key that is itself a relation predicate of that block. Each relation in the block gets the block's span qualifiers.
- `target_entity_id` is filled for link-valued qualifiers; see A004.
- **Key scope.** `assertion_key` is computed per note with the note as scope (not the block), so the same relation written in two blocks gets two keys by content and rank, and a key never depends on a block id that has no durable meaning without a catalog. Only an authored `^anchor` counts as the anchor.
- `catalog` and `pack` qualifiers are neither written nor deleted by the indexer (Dual-Authority Gate).
- The `edge_id` foreign key points at `relation_edges`, now the stored contract table. The closure walk and the derived caches read `relation_edges_expanded`, which adds the virtual inverse and symmetric rows.
- A relation written more than once in a note without a `^anchor` gets an `info` diagnostic `make_portable_suggested` (metadata source, `key` = the predicate, at the relation's byte range), computed by the same key pass (`suggest_portable_anchor`). It is non-blocking and rebuilt with the qualifiers.

## Consequences

If the roadmap later fixes depth, trace or span-qualifier semantics, only `inferred.rs` and `qualifiers.rs` change.
