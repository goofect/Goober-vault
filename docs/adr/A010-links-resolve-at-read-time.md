# A010: Link targets resolve at read time

Status: accepted (2026-12-21, the owner). Amended by [A019](A019-one-schema.md): the index now also stores each link's `target_file_id`, `target_anchor` and `is_embed`, refreshed after every parse, so that the schema matches the contract. Reads still resolve at read time, as decided here.

## Context

The roadmap's `links` table stores `target_file_id`, `target_anchor` and `is_embed`, which implies resolving each link when the note is indexed. The roadmap does not say whether resolution must be stored or may happen at read time.

Stored resolution means a rename, an alias change, or a new note can change what an old link points to without the linking note changing. Every such event would need a re-resolve pass over all links, with its own staleness and conflict handling.

## Decision

The live `links` table keeps only what the note itself says: `source_file_id`, `source_block_id`, `target_raw`, `kind`, `line`, `wiki` and `byte_start`/`byte_end`. Resolution to a file or block happens when links are read. No resolution cache is added.

- `target_file_id` and `target_anchor` are not columns. Backlink and relation metrics join through the same read-time resolver the rest of the app uses.
- `is_embed` is not a column. `kind = 'embed'` carries it.
- If a measured read cost ever justifies a cache, it is a `cache_` table with a reference oracle view, not a column on `links`.

## Consequences

- Renames and alias edits need no link rewrite pass in the index.
- `docs/contracts/schema.sql` keeps `target_file_id`, `target_anchor` and `is_embed` as the target shape. `schema_contract.rs` tests the contract itself, not the live schema, so the two may differ here.
- The roadmap is not edited. This record is the place where the difference is stated.
