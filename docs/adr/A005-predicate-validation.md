# A005: Predicate validation (asymmetric, irreflexive, disjoint_with, cycle_policy)

Status: accepted (agent-chosen; roadmap revision 3 names the keys and one default but not their meaning, flagged for review)

## Context

Roadmap sections 6 and 7 list `asymmetric`, `irreflexive`, `disjoint_with` and `cycle_policy` as predicate algebra, and section 11 ships `cycle_policy = warn`. Section 6 adds that validation is open-world and never blocks a save or indexing. The code had only the legacy `acyclic` flag.

## Decision

All four live in `.notes-app/predicates.json` per predicate and are checked over the stored (authored and promoted) edges of the declared predicates, as non-blocking diagnostics on the edge's own property and span. Inferred edges are not checked.

| Key | Meaning | Diagnostic |
| --- | --- | --- |
| `asymmetric` | An edge `a -> b` and an edge `b -> a` may not both exist. A self-edge counts as its own reverse. | `relation_asymmetric`, on both edges |
| `irreflexive` | No edge `a -> a`. | `relation_irreflexive` |
| `disjoint_with` | A predicate name or a list. The two predicates may not both hold between the same pair in the same direction. The relation is symmetric, so declaring it from either side is enough. This is OWL's disjoint object properties; the older schema-level `disjoint_with` (archived D33) is a different, schema-ID check and is not built. | `relation_disjoint`, on the edges of both predicates |
| `cycle_policy` | `ignore`, `warn` (default) or `error`. `error` only raises the diagnostic severity; nothing is ever blocked. | `relation_cycle`, severity `warning` or `error` |

- `acyclic: true` stays as the legacy spelling of `cycle_policy: "error"`. An explicit `cycle_policy` wins over it.
- A symmetric predicate is never checked for cycles, since two stored opposite edges are what it means.
- A predicate that declares both `symmetric` and `asymmetric` gets `predicate_contradictory_declaration`, and every pair is then reported.
- An unknown `cycle_policy` falls back to what `acyclic` implies, with `predicate_invalid_cycle_policy`. A `disjoint_with` entry that names the predicate itself or is not a name is dropped with `predicate_invalid_inference_rule`.
- A synthesized inverse predicate inherits `cycle_policy`, `asymmetric` and `irreflexive`, not `disjoint_with`.

## Consequences

Because `warn` is the default, a declared, non-symmetric predicate whose stored edges form a cycle now shows a warning without any opt-in; `cycle_policy: "ignore"` silences it for predicates where cycles are normal (dualities, mutual definitions). Checking inferred edges is left out because the stored edge is where a person can fix the problem; it can be added later without changing the keys.
