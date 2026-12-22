# A003: Predicate algebra, derive_edge rules and qualifier propagation

Status: accepted (agent-chosen; roadmap revision 3 names these and gives no format, flagged for review). A017 removes `property_chain` and the `chain` rule kind.

## Context

The roadmap (revision 3) listed `sub_property_of`, `property_chain` and `[[derive_edge]]`, and `cache_inferred_edges` has `sub_property`, `chain` and `derived_rule` rule kinds and a `propagated_qual_json` column. None of the formats or semantics are fixed. ADR A002 built `symmetric`, `inverse` and `transitive` only.

## Decision: declarations

All names come from files (INV-OPEN-01); the code names no predicate.

**`predicates.json`**, per predicate, three optional fields:

| Field | Meaning |
| --- | --- |
| `sub_property_of` | A predicate name or an array of names. An edge of this predicate also holds under each of them, and under theirs transitively. |
| `property_chain` | Up to 16 chains of 2 to 4 steps. A path that follows the steps from X to Y implies `this_predicate(X, Y)`. |
| `propagate_qualifiers` | Up to 16 qualifier keys copied onto the rows this predicate's rules produce. |

A step is a predicate name, or `^name` to walk that predicate backward.

**`rules/*.toml`**, `[[derive_edge]]`: `id` (unique in the vault), `predicate` (what it produces), `chain` (1 to 4 steps, same syntax), and optional `propagate_qualifiers`. A one-step chain copies or reverses a predicate. An optional `when` guard is defined in A006.

A malformed field or rule is skipped as a whole with an `invalid_inference_rule` diagnostic. The rest still load. Predicates named in a rule need not be declared; a rule over a predicate that never has edges derives nothing.

## Decision: semantics

- **Input is stored edges only**, as in A002. A derived row never feeds another rule, so a `sub_property_of` cycle terminates and rules do not depend on each other's order.
- **`sub_property`**: `predicate` is the implied predicate, `rule_id` the declaring predicate, `depth` 1. The hierarchy is followed transitively and cycle-safe; the declaring predicate is never implied by itself.
- **`chain`**: `rule_id` is `<predicate>#<n>` (n counts the predicate's chains from 1). **`derived_rule`**: `rule_id` is the rule's `id`. Both have `depth` equal to the step count.
- A row is never a stored edge, a self edge, or a duplicate of the same rule. Different rules may derive the same triple, each as its own row.
- **Trace.** `derivation_json` for chains is `{"rule", "id", "predicate", "chain": [steps], "path": [entity ids], "via": [stored edges]}`. When several paths reach the same pair, the one found first in name order is recorded.
- **Limit.** More than 500,000 rows is a breach: the cache is left empty and an `invalid_inference_rule` diagnostic says so (INV-SAFE-01).

## Decision: qualifier propagation

`propagated_qual_json` is `{key: [{"type", "value"}, ...]}` over the **Markdown-origin** qualifiers (`span`, `child_block`) of the edges in the row's own trace, for the keys the rule's owner lists in `propagate_qualifiers`. The owner is the predicate that declares the rule, or the `derive_edge` rule itself. Values are deduplicated and sorted; the column is NULL when nothing matches. `catalog` and `pack` qualifiers are never read, so propagation stays behind the Dual-Authority Gate.

## Not built

`asymmetric`, `irreflexive`, `disjoint_with` and `cycle_policy` are validation, not inference, and are left for a later change.

## Consequences

Only `inferred.rs`, `predicates.rs` and `inference_rules.rs` change if the roadmap later fixes a different format. The randomized differential test checks the rows against a set-algebra oracle and every trace against the qualifier table.
