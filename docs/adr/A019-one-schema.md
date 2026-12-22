# A019: One schema, built from `docs/contracts/schema.sql`

Status: accepted (2026-12-22; the owner asked for the exact match, the choice for each difference is agent-made and flagged for review). Replaces A014.

## Context

A014 listed how the live index differed from the reference schema. the owner asked for the two to match exactly. A difference can be closed from either side, so each one needed a direction.

## Decision

The app creates `index.sqlite` from `docs/contracts/schema.sql` itself (`include_str!`), so the two cannot differ.

**The app took the contract's shape** where the difference was a name, or something the app had not built:

- `files.content_hash`, `blocks.authored_anchor` and `properties.prop_id`.
- `properties.scope_id`, never NULL, in place of `block_id`: the note's `file_id` or a block id. The effective views use `scope_id` and `source_scope_id`.
- `files.revision` and `files.line_ending`, `blocks.heading_level` and `blocks.task_counts`, with the block `kind` and byte range checks.
- `links.target_file_id`, `target_anchor` and `is_embed`, and the `note_link_metrics` view. Reads still resolve a link when read (A010, REQ-ONT-16). The stored target is refreshed after every parse.
- Scope inheritance stops at 128 ancestors, the contract's number, where the app used 256.

**The contract took the app's behaviour** where the reference SQL did not follow the rulebook or could not serve the readers:

- Columns the readers need (`size`, `lossy`, `frontmatter_*`, `title_key`, `fts_rowid`, `line_start`, `line_end`, `anchor_status`, the matching columns, `value_json`, `conflict`, `conflict_kind`, `links.kind`, `line`, `wiki`), and the extra tables, views and indexes.
- The effective views: an empty value adds nothing to a merge, a value in a store the field does not declare is a conflict even when alone, and a result carries `status`, `has_conflict` and `limit_exceeded`.
- `block_resolution` returns `ref_id`, `block_id` and `file_id`.
- The reference-only views `scope_ancestry`, `scope_key_status`, `merge_walk` and `combining_scope_diagnostics` are gone. `block_ancestry` and the merge views do their work.

One part of the reference SQL did follow the rulebook and the app did not have it: a list that holds no JSON array is `malformed_value` (INV-SAFE-01). The views now report it. The indexer writes every list as an array, so this guards other writers.

The relation caches (`cache_relation_edges`, `cache_relation_closure`, `cache_promoted_edges`) are keyed by note id, with a note's path standing in for a note the index never read. The `cached_*` views give readers current paths. This replaces the path keys of A015.

## Consequences

A schema change is now an edit to `schema.sql`, with a `SCHEMA_VERSION` bump so existing indexes are rebuilt. `the_index_the_app_builds_is_the_contract_schema` checks that building and syncing adds or changes no object. The release gate's oracle fuzzing covers one schema against one model. The second model, for the reference views, went with them.
