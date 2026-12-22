# A008: Inferred edges in graph views

Status: accepted (agent-chosen; roadmap revision 3 says implied edges "appear in normal views" and names a `lens` filter without fixing either, flagged for review). Superseded in part by A015, which builds the `qualifier_filter` and `max_inference_hops` lens keys.

## Context

The roadmap (revision 3) said implied links appear beside written ones in the `Tree`, `Graph`, `Table` and `record` views, with a hover trace, and that a lens can filter asserted against inferred edges. `cache_inferred_edges` was only read by the record panel (`read_overlay.rs`), so no view drew an inferred edge.

## Decision

A saved graph view adds the inferred note-to-note edges to its `edges`, each with the single origin `inferred`. Everything else about the edge is unchanged: the same `edge_predicates` filter, and both ends must be rows the view matched.

- One edge per predicate, source and target, however many rules imply it. Rows whose ends are blocks or concepts are left out, since a view draws notes.
- A stored edge (authored or promoted) is never repeated; the cache already excludes them.
- Only the `graph` kind. A tree view keeps stored edges: its closure rows would hang each descendant under every ancestor. Formula collections (`incoming`, `outgoing`), `context.compile` and the metrics keep stored edges only, as section 6 requires.
- The canvas draws an edge whose only origin is `inferred` dashed (2D renderer; the WebGPU path draws it solid, as an enhancement fallback). Hover provenance stays in the record panel.
- A saved view can set `lens.include_inferred` (default `true`, section 6) to `false` to draw stored edges only. The other lens keys the roadmap names (`schemes`, `qualifier_filter`, `max_inference_hops`, `as_of`) are not built, so the lens rejects unknown keys (`deny_unknown_fields`) instead of silently ignoring them. This leaves the tree view's inferred edges (PR 232) under their own opt-in switch; the roadmap's "on by default" is applied to graph views only, flagged for review.

## Consequences

A view that mixes stored and inferred edges has to read `origins` to tell them apart. Table and list views still show only stored properties and virtual inverse values.
