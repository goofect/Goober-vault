# A014: How the live index differs from `docs/contracts/schema.sql`

Status: accepted as a record (agent-chosen where the roadmap is silent, flagged for review)

## Context

The roadmap (revision 3) said the live `index.sqlite` should be created from `docs/contracts/schema.sql`, with the writer, queries and `effective_*` views moved in one pass and Host shapes kept compatible by an adapter. The rekey landed as a series of smaller PRs instead (file ids, block ids and scopes, `properties`, `note_fts`, `relation_edges`, the overlay tables). Several differences from the contract remain, some by earlier decision and some because nothing needed to change them yet. Until now nothing listed them.

## Decision

`crates/core/src/index/schema_parity_tests.rs` loads both schemas and compares every table, view, index and trigger: column names, the declared type, NOT NULL, default and key of each table column, CHECK constraints, foreign keys and uniqueness rules, `WITHOUT ROWID`, and the SQL text of views, indexes, triggers and virtual tables, without comments or layout. The test reads [the list](#the-list) below. A new difference, or one that gets closed, fails it, so the list is the gap. An object that only one side has is listed by name, and a later change to its definition is not noticed. The differences fall into five groups:

1. **Decided earlier, so kept.** `links` has no `target_file_id`, `target_anchor` or `is_embed`, because links resolve at read time (A010). Because of that, `note_link_metrics` is not a view of the live index; the metrics are computed at read time and `in_degree` stays a deprecated alias of `in_degree_distinct` (A011).
2. **Same data under another name.** `files.hash` is the contract's `content_hash`, `blocks.anchor` its `authored_anchor`, `properties.property_id` its `prop_id`, `properties.block_id` is the unscoped half of `scope_id`. These are renames only. They were not done here: each touches many SQL strings across the core and the Tauri crate, with no behaviour gained.
3. **Live-only columns the readers need.** `files.size`, `lossy`, `frontmatter_*`, `title_key`, `fts_rowid`; `blocks.line_start`, `line_end`, `anchor_status`, `match_own`, `match_span`, `identity_key` (matching a changed note, REQ-IDN-20); `properties.value_json`, `conflict`, `conflict_kind`; `links.kind`, `line`, `wiki`. The contract is a subset here.
4. **Not carried yet.** `files.revision` and `line_ending`, `blocks.heading_level` and `task_counts`. The `effective_*` views keep their legacy column shape (`target_id`, `has_conflict`, `limit_exceeded`) beside the contract's `status` and `value_int`, and the contract's versions are not in the live index. `tests/gate_oracle_fuzz.rs` fuzzes each schema's views against its own Rust model, `tests/schema_contract.rs` runs the checks a merge rule names on both, and `session/merge_tests.rs` checks that the live views, cache and Host response agree. Both leave a conflicted scope out of a combining merge (REQ-PRP-09). The two models differ where the reference SQL does not follow the rulebook: the live views leave an empty value out. `scope_ancestry`, `scope_key_status`, `merge_walk`, `combining_scope_diagnostics` and `file_effective_properties` are therefore absent from the live schema.
5. **Constraints, keys and indexes.** Comparing by column name did not show these. The live index does not enforce some contract CHECKs (`files.line_ending`; block `kind`, byte range, `heading_level` and `task_counts`; `links.is_embed`, which has no column), leaves `heading_path` and link byte ranges nullable, and has CHECKs, foreign keys and indexes of its own. They are recorded here, not fixed: adding a constraint needs the writers checked first.

## Consequences

The live index and the contract can drift no further without a test failing. Converging them fully means renaming (group 2), adding the missing columns with their writers (group 4), and replacing the live `effective_*` views with the contract's, which changes every reader of `target_id`. That is a decision for the owner: it follows the roadmap literally but changes about a hundred SQL sites for no change in behaviour.

## The list

One line for each difference. The test prints the lines to add or delete.

```text
index aliases_by_key: only in the live index
index blocks_by_anchor: only in the live index
index blocks_by_parent: only in the live index
index cache_block_ancestry_by_ancestor: only in the live index
index cache_effective_properties_by_key: only in the live index
index cache_promoted_edges_by_target: only in the live index
index cache_relation_closure_by_target: only in the live index
index cache_relation_edges_by_source: only in the live index
index cache_relation_edges_by_target: only in the live index
index diagnostics_by_code: only in the live index
index diagnostics_by_file: only in the live index
index idx_blocks_anchor: only in the contract
index idx_blocks_file: only in the contract
index idx_blocks_parent: only in the contract
index idx_links_source: only in the contract
index idx_links_target: only in the contract
index idx_properties_key_val: only in the contract
index idx_properties_scope_key: only in the contract
index links_by_source: only in the live index
index links_by_target: only in the live index
index properties_by_block: only in the live index
index properties_by_file: only in the live index
index properties_by_file_id: only in the live index
index schema_matches_by_id: only in the live index
index tags_by_key: only in the live index
table aliases: only in the live index
table blocks: contract-only column heading_level
table blocks: column heading_path is `TEXT notnull=0 default=- pk=0 hidden=0`, contract `TEXT notnull=1 default=- pk=0 hidden=0`
table blocks: contract-only column authored_anchor
table blocks: contract-only column task_counts
table blocks: live-only column line_start
table blocks: live-only column line_end
table blocks: live-only column anchor
table blocks: live-only column anchor_status
table blocks: live-only column match_own
table blocks: live-only column match_span
table blocks: live-only column identity_key
table blocks: contract-only check byte_end > = byte_start
table blocks: contract-only check byte_start > = 0
table blocks: contract-only check heading_level is null or heading_level between 1 and 6
table blocks: contract-only check kind in ( 'heading' , 'paragraph' , 'list_item' , 'task' , 'quote' , 'callout' , 'table' , 'code' )
table blocks: contract-only check task_counts is null or task_counts in ( 'open' , 'complete' , 'excluded' )
table blocks: live-only rule unique ["file_id", "ordinal"]
table cache_block_ancestry: only in the live index
table cache_effective_properties: only in the live index
table cache_promoted_edges: only in the live index
table cache_relation_closure: only in the live index
table cache_relation_edges: only in the live index
table diagnostics: live-only check ( byte_start is null ) = ( byte_end is null )
table diagnostics: live-only check source_tag in ( 'file' , 'metadata' )
table field_rules: column value_type is `TEXT notnull=1 default=- pk=0 hidden=0`, contract `TEXT notnull=1 default='text' pk=0 hidden=0`
table files: column file_id is `TEXT notnull=1 default=- pk=0 hidden=0`, contract `TEXT notnull=0 default=- pk=1 hidden=0`
table files: contract-only column content_hash
table files: contract-only column revision
table files: contract-only column line_ending
table files: live-only column fts_rowid
table files: live-only column size
table files: live-only column hash
table files: live-only column title_key
table files: live-only column lossy
table files: live-only column frontmatter_raw
table files: live-only column frontmatter_json
table files: contract-only check line_ending in ( 'lf' , 'crlf' , 'cr' , 'mixed' )
table links: contract-only column target_file_id
table links: contract-only column target_anchor
table links: contract-only column is_embed
table links: column byte_start is `INTEGER notnull=0 default=- pk=0 hidden=0`, contract `INTEGER notnull=1 default=- pk=0 hidden=0`
table links: column byte_end is `INTEGER notnull=0 default=- pk=0 hidden=0`, contract `INTEGER notnull=1 default=- pk=0 hidden=0`
table links: live-only column kind
table links: live-only column line
table links: live-only column wiki
table links: contract-only check is_embed in ( 0 , 1 )
table links: live-only check ( byte_start is null ) = ( byte_end is null )
table links: live-only check wiki in ( 0 , 1 )
table links: contract-only rule foreign key ["target_file_id"] to ["file_id"] files on update NO ACTION on delete SET NULL
table metadata_state: only in the live index
table note_fts: SQL differs (live e06aa308b753, contract 40256bd825cb)
table predicate_rules: only in the live index
table properties: contract-only column prop_id
table properties: column scope_id is `TEXT notnull=0 default=- pk=0 hidden=3`, contract `TEXT notnull=1 default=- pk=0 hidden=0`
table properties: live-only column property_id
table properties: live-only column block_id
table properties: live-only column value_json
table properties: live-only column conflict
table properties: live-only column conflict_kind
table properties: contract-only check origin < > 'catalog' or ( byte_start is null and byte_end is null )
table properties: live-only check ( byte_start is null ) = ( byte_end is null )
table properties: live-only check ( conflict = 1 ) = ( conflict_kind is not null )
table properties: live-only check conflict in ( 0 , 1 )
table properties: live-only check conflict_kind is null or conflict_kind in ( 'duplicate' , 'storage' , 'catalog_heads' )
table properties: live-only check origin < > 'catalog' or byte_start is null
table properties: live-only check value_json is null or json_valid ( value_json )
table properties: live-only rule foreign key ["block_id"] to ["block_id"] blocks on update NO ACTION on delete CASCADE
table properties: live-only rule foreign key ["file_id"] to ["file_id"] files on update NO ACTION on delete CASCADE
table relation_edge_promotions: only in the live index
table relation_edge_unavailable_targets: only in the live index
table schema_bindings: only in the live index
table schema_matches: only in the live index
table tags: only in the live index
table task_statuses: only in the live index
table tasks: only in the live index
view block_ancestry: only in the live index
view block_resolution: contract-only column query_id
view block_resolution: contract-only column canonical_id
view block_resolution: contract-only column file_path
view block_resolution: contract-only column byte_start
view block_resolution: contract-only column byte_end
view block_resolution: live-only column ref_id
view block_resolution: live-only column block_id
view block_resolution: SQL differs (live 21b0798d4e8c, contract b3adc85b4778)
view block_task_rollup: only in the live index
view combining_scope_diagnostics: only in the contract
view effective_extreme_properties: contract-only column file_id
view effective_extreme_properties: contract-only column scope_id
view effective_extreme_properties: contract-only column merge_mode
view effective_extreme_properties: contract-only column source_scope_id
view effective_extreme_properties: contract-only column depth
view effective_extreme_properties: live-only column target_id
view effective_extreme_properties: live-only column value_json
view effective_extreme_properties: live-only column source_block_id
view effective_extreme_properties: live-only column inheritance_depth
view effective_extreme_properties: live-only column has_conflict
view effective_extreme_properties: SQL differs (live 811ec568c81e, contract c928a5fffb4c)
view effective_list_properties: contract-only column file_id
view effective_list_properties: contract-only column scope_id
view effective_list_properties: contract-only column merge_mode
view effective_list_properties: contract-only column source_scope_id
view effective_list_properties: contract-only column depth
view effective_list_properties: live-only column target_id
view effective_list_properties: live-only column value_type
view effective_list_properties: live-only column value_num
view effective_list_properties: live-only column value_int
view effective_list_properties: live-only column value_json
view effective_list_properties: live-only column source_block_id
view effective_list_properties: live-only column inheritance_depth
view effective_list_properties: live-only column has_conflict
view effective_list_properties: SQL differs (live 081f7dda5149, contract 3e44152e248d)
view effective_merge_empty_properties: only in the live index
view effective_properties: contract-only column file_id
view effective_properties: contract-only column scope_id
view effective_properties: contract-only column source_scope_id
view effective_properties: contract-only column depth
view effective_properties: contract-only column axis
view effective_properties: live-only column target_id
view effective_properties: live-only column value_json
view effective_properties: live-only column source_block_id
view effective_properties: live-only column inheritance_depth
view effective_properties: live-only column has_conflict
view effective_properties: live-only column limit_exceeded
view effective_properties: SQL differs (live a518886d8190, contract 463e2720ba8b)
view effective_properties_override: contract-only column file_id
view effective_properties_override: contract-only column scope_id
view effective_properties_override: contract-only column source_scope_id
view effective_properties_override: contract-only column depth
view effective_properties_override: contract-only column axis
view effective_properties_override: live-only column target_id
view effective_properties_override: live-only column value_json
view effective_properties_override: live-only column source_block_id
view effective_properties_override: live-only column inheritance_depth
view effective_properties_override: live-only column has_conflict
view effective_properties_override: SQL differs (live fe6495c97ff8, contract 9b5b060d2e59)
view effective_unset_properties: only in the live index
view file_effective_properties: only in the contract
view file_task_rollup: only in the live index
view merge_contributors: only in the live index
view merge_type_problems: only in the live index
view merge_walk: only in the contract
view note_link_metrics: only in the contract
view promoted_edges: only in the live index
view property_candidates: only in the live index
view relation_closure: only in the live index
view relation_edge_facets: only in the live index
view relation_edges_expanded: only in the live index
view scope_ancestry: only in the contract
view scope_key_status: only in the contract
view scope_property_states: only in the live index
```
