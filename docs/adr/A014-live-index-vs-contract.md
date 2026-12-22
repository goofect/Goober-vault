# A014: How the live index differs from `docs/contracts/schema.sql`

Status: superseded by [A019](A019-one-schema.md) (2026-12-22). The live index is now created from the contract file, so there are no differences to list.

## Context

The roadmap (revision 3) said the live `index.sqlite` should be created from `docs/contracts/schema.sql`, with the writer, queries and `effective_*` views moved in one pass and Host shapes kept compatible by an adapter. The rekey landed as a series of smaller PRs instead (file ids, block ids and scopes, `properties`, `note_fts`, `relation_edges`, the overlay tables). Several differences from the contract remain, some by earlier decision and some because nothing needed to change them yet. Until now nothing listed them.
