# A017: `[[derive_edge]]` replaces `property_chain`

Status: accepted (in the approved clean core plan). Supersedes the `property_chain` parts of [A003](A003-inference-rules.md).

## Context

`property_chain` in `predicates.json` and `[[derive_edge]]` in `rules/*.toml` both built a relation from a chain of links. `derive_edge` also allows a one-step chain and a `when` guard.

## Decision

`[[derive_edge]]` is the only way. `property_chain` and the `chain` rule kind are removed, and the index schema version goes up so the derived index is rebuilt. A `predicates.json` that still has `property_chain` gets a `predicate_invalid_inference_rule` diagnostic that names `[[derive_edge]]`; the predicate's other settings load. The app has not shipped, so there is no migration.

## Consequences

A chain `[["a", "b"]]` on relation `c` becomes:

```toml
[[derive_edge]]
id = "c1"
predicate = "c"
chain = ["a", "b"]
```

`propagate_qualifiers` on the relation no longer reaches these edges; put it on the rule.
