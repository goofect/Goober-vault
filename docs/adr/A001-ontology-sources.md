# A001: Scheme and concept declaration formats

Status: accepted (agent-chosen; roadmap revision 3 is silent, flagged for review)

## Context

Roadmap section 5 lists `.notes-app/schemes/<scheme-id>.json` and `.notes-app/concepts/<scheme-id>.ndjson`, and Rekey PR 4 asks for live `schemes`, `concept_labels`, `entities` and `entity_redirects`. It gives no file format. INV-OPEN-01 requires that the declarations, not the code, carry every name.

## Decision

The simplest shape that fills the section 9 tables.

**`schemes/<scheme-id>.json`**: one JSON object. `title` is required (`schemes.title` is `NOT NULL`). `base_uri` and `pack_id` are optional strings. The scheme id is the file stem and must be non-empty and contain no `:`. Indexed with `origin = 'vault'`; `origin = 'pack'` stays reserved for vocabulary packs (W5, not built).

**`concepts/<scheme-id>.ndjson`**: one JSON object per line, blank lines ignored.

| Key | Meaning |
| --- | --- |
| `id` | Required, unique in the file. |
| `uri` | Optional, stored as `canonical_uri`. |
| `status` | `active` (default), `deprecated`, `split`, `merged`. |
| `labels` | Array of `{label, lang?, kind?, scope_note?}`. `kind` is `pref` (default), `alt`, `notation`, `symbol`, `hidden`. Indexed with `origin = 'scheme'`. |
| `redirects` | Array of `{to, kind, effective_year?}`. `to` is another concept id in the same scheme; `kind` is `merged_into`, `split_into` or `replaced_by`. |

A concept's entity id is `concept:<scheme-id>:<id>`, which cannot collide with note or block ids. Notes and anchored blocks are entities too (ids are their `file_id` and `block_id`); a note's title is a `pref` label and its `aliases` are `alt` labels, both with `origin = 'frontmatter'`.

**Limits.** 16 MiB and 200,000 concepts per concepts file, 64 labels per concept, 1 MiB per scheme file. A breach, an unreadable file or any invalid line skips the whole file with an `invalid_concept_declaration` diagnostic, never a partial result. A redirect to an undeclared concept, or one that would close a cycle, is dropped with a diagnostic; the table triggers stay as the backstop.

**Refresh.** The registry hash (`metadata_state.concept_hash`) is compared at each sync; rows are replaced only when it changes. Note edits never touch concept rows, and concept changes never touch note rows.

## Consequences

Packs, `skos` maps and `derive_edge` rules can later add other `origin`s without changing these tables. If the roadmap later fixes a different format, only `crates/core/src/concepts.rs` changes. 
## Vocabulary packs

A pack is a folder `<app-data>/vocab/<pack_id>/` (device-local and read-only, roadmap section 12) holding the same two formats inside it: `schemes/<scheme-id>.json` and `concepts/<scheme-id>.ndjson`. There is no manifest. The folder name is the pack id; it must not start with `.` or contain `:` or a slash, or the pack is skipped with a diagnostic. Packs are read in folder-name order, with the same size limits and the same skip-the-whole-file rule as the vault's own declarations.

- A pack scheme has `origin = 'pack'` and `pack_id` set to the folder name (whatever the file declared). Its concepts' labels have `origin = 'pack'`. Entity ids stay `concept:<scheme-id>:<id>`.
- **The vault wins a clash.** If a scheme id (from a scheme or a concepts file) is already declared by the vault or by an earlier pack, that scheme in the pack is skipped with a `pack_scheme_shadowed` diagnostic, so no entity id can collide and a user can always override a pack by declaring the scheme themselves.
- The index reads packs when `Index::set_vocab_dir` names the folder (the session sets `<data_dir>/vocab`). The refresh is gated by the combined hash of the vault declarations and the packs. `notes index rebuild` reads packs too: it takes `<data_dir>/vocab` from the index path when that path is `<data_dir>/vaults/<key>/index.sqlite`, and otherwise from `--settings-dir`.
- Pack diagnostics reuse `invalid_concept_declaration` and name the file as `vocab/<pack_id>/...`.
- The indexer never writes `pack`-origin qualifiers (Dual-Authority Gate).

Pack rows land in the same tables, so a link-valued qualifier can name a pack concept (A004). Surfacing labels in `[[` completion is not built.
