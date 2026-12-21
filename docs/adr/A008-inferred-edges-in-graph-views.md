# A008: Inferred edges in graph views

Status: accepted (agent-chosen; roadmap revision 3 says implied edges "appear in normal views" and names a `lens` filter without fixing either, flagged for review)

## Context

Roadmap sections 1 and 6 say implied links appear beside written ones in the `Tree`, `Graph`, `Table` and `record` views, with a hover trace, and that a lens can filter asserted against inferred edges. `cache_inferred_edges` was only read by the record panel (`read_overlay.rs`), so no view drew an inferred edge.

## Decision

A saved graph view adds the inferred note-to-note edges to its `edges`, each with the single origin `inferred`. Everything else about the edge is unchanged: the same `edge_predicates` filter, and both ends must be rows the view matched.

- One edge per predicate, source and target, however many rules imply it. Rows whose ends are blocks or concepts are left out, since a view draws notes.
- A stored edge (authored or promoted) is never repeated; the cache already excludes them.
- Only the `graph` kind. A tree view keeps stored edges: its closure rows would hang each descendant under every ancestor. Formula collections (`incoming`, `outgoing`), `context.compile` and the metrics keep stored edges only, as section 6 requires.
- The canvas draws an edge whose only origin is `inferred` dashed (2D renderer; the WebGPU path draws it solid, as an enhancement fallback). Hover provenance stays in the record panel.
- There is no switch yet. Section 6 puts `include_inferred` in the lens, and the lens is not built (gap G07), so inferred edges are always on. When the lens lands, `include_inferred: false` turns them off.

## Consequences

A view that mixes stored and inferred edges has to read `origins` to tell them apart. Table and list views still show only stored properties and virtual inverse values.
