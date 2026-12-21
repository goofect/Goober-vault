# A012: Read-only ontology host operations

Status: accepted (agent-chosen where the roadmap is silent, flagged for review)

## Context

The roadmap (revision 3) listed three read-only host operations for extensions: `ontology.get_schemes`, `ontology.get_predicates` and `graph.traverse`. It gives no request or response shapes, no capability, and no limits for the walk.

## Decision

All three need the `read_index` capability, the one `query.run` already uses, and run on the same cancellable worker with the same 1 MiB response cap. Requests reject unknown fields.

- `ontology.get_schemes` takes no fields and returns `{"schemes":[{scheme_id,title,base_uri,pack_id,origin,concepts}]}` in id order.
- `ontology.get_predicates` takes no fields and returns `{"predicates":{<name>:<declared definition>}}` as `predicates.json` was parsed, including defaults (`cycle_policy` `warn`).
- `graph.traverse` takes `start` (a note path or note id) and `predicate`, and optionally `direction` (`outgoing` default, or `incoming`), `max_depth` (1 to 32; default the predicate's declared `max_depth`, else 12), `limit` (1 to 1,000 notes, default 1,000) and `include_inferred` (default `true`, matching the lens default in section 6). It returns `{predicate,nodes:[{path,depth}],edges:[{source,target,origins}],truncated}`. A walk is breadth first, so each note carries its shortest distance. `origins` lists `stored` (including the declared `inverse` and `symmetric` mirrors) and `inferred`. `truncated` is true when `limit` stopped it. Both ends are notes; concept and block ends are left out.
- An undeclared predicate returns the start note alone, not an error, because a declared predicate with no edges does the same.
- Nothing accepts SQL, formula text or a view body. The extension cannot read more than the host's own readers return.

## Consequences

The three operations are available to any extension that already has `read_index`; no new capability needs declaring. Walks over `cache_inferred_edges` see only the notes the index knows.
