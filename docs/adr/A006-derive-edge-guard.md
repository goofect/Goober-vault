# A006: The `when` guard on `[[derive_edge]]`

Status: accepted (agent-chosen; roadmap revision 3 is silent on what a guard may read, flagged for review)

## Context

`[[derive]]` and `[[style]]` rules carry a `when` formula; `[[derive_edge]]` (roadmap section 7 stage 3) did not, so every matching chain produced an edge. ADR A003 left the guard out because the roadmap does not say what it may read.

## Decision

`when` is an optional non-empty string in the bounded expression language, evaluated once per **source note** of a matching chain. The rule produces the edge only when the result is `true`; `false`, null or an error closes it for that source, silently.

- **It reads the source note's own file-level properties** (`property("status")`), taken from the index: frontmatter, line and inline properties on the file root, and app values. It does not see inherited block properties, derived values or schema formula fields.
- **It may not read relations or the date.** A guard that names `incoming_count`, `outgoing_count`, `nearest`, a relational collection or `today()` is rejected when the rules load, with an `invalid_inference_rule` diagnostic that skips only that rule. The inferred cache is rebuilt from stored edges and properties alone, so nothing else could keep it current.
- A guard that does not compile is rejected the same way.
- The guard text is part of the rules hash, so editing it refreshes the cache without any note changing. Editing a note's properties re-runs the guards at that note's next sync.

## Consequences

The guard is not a join condition on the target. If a person needs one, a second rule over the inverse chain, or a later change to this ADR, is the way. Guarded rules are evaluated outside `derive`, which stays a pure function of stored edges, qualifiers and the allowed source set, so the randomized differential test still applies.
