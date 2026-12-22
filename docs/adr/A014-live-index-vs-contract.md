# A014: How the live index differs from `docs/contracts/schema.sql`

Status: accepted as a record (agent-chosen where the roadmap is silent, flagged for review)

## Context

The roadmap (revision 3) said the live `index.sqlite` should be created from `docs/contracts/schema.sql`, with the writer, queries and `effective_*` views moved in one pass and Host shapes kept compatible by an adapter. The rekey landed as a series of smaller PRs instead (file ids, block ids and scopes, `properties`, `note_fts`, `relation_edges`, the overlay tables). Several differences from the contract remain, some by earlier decision and some because nothing needed to change them yet. Until now nothing listed them.

## Decision

`crates/core/src/index/schema_parity_tests.rs` loads both schemas and compares every table and view by column name. It lists each difference that is allowed to remain. A new difference, or one that gets closed, fails the test until the list is edited, so the list is the gap. The differences fall into four groups:

1. **Decided earlier, so kept.** `links` has no `target_file_id`, `target_anchor` or `is_embed`, because links resolve at read time (A010). Because of that, `note_link_metrics` is not a view of the live index; the metrics are computed at read time and `in_degree` stays a deprecated alias of `in_degree_distinct` (A011).
2. **Same data under another name.** `files.hash` is the contract's `content_hash`, `blocks.anchor` its `authored_anchor`, `properties.property_id` its `prop_id`, `properties.block_id` is the unscoped half of `scope_id`. These are renames only. They were not done here: each touches many SQL strings across the core and the Tauri crate, with no behaviour gained.
3. **Live-only columns the readers need.** `files.size`, `lossy`, `frontmatter_*`, `title_key`, `fts_rowid`; `blocks.line_start`, `line_end`, `anchor_status`, `match_own`, `match_span`, `identity_key` (matching a changed note, REQ-IDN-20); `properties.value_json`, `conflict`, `conflict_kind`; `links.kind`, `line`, `wiki`. The contract is a subset here.
4. **Not carried yet.** `files.revision` and `line_ending`, `blocks.heading_level` and `task_counts`. The `effective_*` views keep their legacy column shape (`target_id`, `has_conflict`, `limit_exceeded`) beside the contract's `status` and `value_int`, and the contract's versions are not in the live index. `tests/gate_oracle_fuzz.rs` fuzzes each schema's views against its own Rust model, `tests/schema_contract.rs` runs the checks a merge rule names on both, and `session/merge_tests.rs` checks that the live views, cache and Host response agree. The two models differ where the reference SQL does not follow the rulebook: the live views leave a conflicted scope out of a combining merge (REQ-PRP-09) and leave an empty value out. `scope_ancestry`, `scope_key_status`, `merge_walk`, `combining_scope_diagnostics` and `file_effective_properties` are therefore absent from the live schema.

## Consequences

The live index and the contract can drift no further without a test failing. Converging them fully means renaming (group 2), adding the missing columns with their writers (group 4), and replacing the live `effective_*` views with the contract's, which changes every reader of `target_id`. That is a decision for the owner: it follows the roadmap literally but changes about a hundred SQL sites for no change in behaviour.
