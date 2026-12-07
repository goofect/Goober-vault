# Stage 1 audit — App data, identity, and transfer

Spec: `/Users/goofect/Downloads/implementation-roadmap-3.md`, §4, D2, D4,
D8, D19, D25, D31, D40, D47, and the transfer/identity/catalog tests in §10.
Existing uncommitted formula/query/schema work is preserved for its later stage.

| Roadmap requirement | Where it lives in the code (or “missing”) | Status | Planned change |
| --- | --- | --- | --- |
| Keep synced app data in `.notes-app/`; keep device ID/counters and SQLite index in per-user app data outside the vault; there is no `.vault/` tree (D2). | `crates/core/src/catalog.rs` (`CATALOG_DIR`, `device_state_path_for`); `crates/core/src/session.rs::index_path`; no `.vault/` path found in runtime code | drifted | Keep the existing boundaries and add the missing declared `.notes-app` directories and backup coverage. Do not introduce `.vault/`. |
| Remove named or built-in workspace modes (D8). | `crates/core/src/session.rs::is_hidden_below` and `VaultSession::watch` allow/watch `.notes-app/modes`; `crates/core/src/transfer.rs::BackupOptions` and `selected_backup_path`; `app/src/features/catalog/transfer.ts`, its test, and generated `BackupOptions` binding use `catalog_and_modes` | obsolete | Remove the mode setting/path/option and its tests/UI. Do not delete any existing `.notes-app/modes` files; no migration or deletion is specified. |
| Keep current per-event catalog writing until the D40 spike is approved; accept both the current immutable event-file layout and proposed per-device NDJSON segments with per-line BLAKE3 hashes. | `crates/core/src/catalog.rs::append_raw` writes `<sequence>.json`; `read_catalog` only indexes `.json` files and parses one event per file; no `line_hash` validation or segment reader | drifted | Add a reader for `<first-seq>.ndjson` segments, contiguous event lines, newline/torn-line detection, and hash validation. Keep `append_raw` on the existing per-event-file writer pending approval. |
| Build the D40 sync-provider spike harness for append, rollover, interrupted sync, and dataless iCloud load cases. | missing | missing | Add a repeatable harness for the provider matrix and record which cases were actually exercised. Do not switch the catalog writer in this stage. |
| Device-local state, sequence-prefix application, restore detection, checkpoint dominance/merge, acknowledgements, pruning, and retirement (4.2–4.4). | `crates/core/src/catalog.rs` (`Catalog::open`, `read_catalog`, checkpoints, `acknowledge_checkpoint`, pruning); catalog tests for gaps, restore, checkpoints, acks, retirement, and pruning | ok | Keep the current behavior and expand the reader tests for segment input without changing the checkpoint or device lifecycle rules. |
| App-property revisions are scoped to `(entity, key)`; competing heads remain visible and resolve deterministically (4.3). | `crates/core/src/catalog.rs::set_app_property`, `resolve_app_property`; `app_property_revision_is_scoped_and_conflicts_are_retained` | ok | Preserve the scoped compare-and-set and conflict resolution behavior. |
| Generated IDs stay in the catalog; fingerprints are position-independent; aliases remain transitive; external moves require confirmation (4.5, D4, D19). | `crates/core/src/catalog.rs` fingerprint/identity/alias logic; `crates/core/src/index.rs` reconciliation; `crates/core/src/session.rs` identity review/relink; related catalog/index/session tests | ok | Keep the existing identity rules; add tests only where the new segment reader affects replay or alias state. |
| Import/export preserves source bytes and `.obsidian`, verifies BLAKE3, avoids overwrites, and skips symlinks; Obsidian export contains Markdown only (4.6, §10). | `crates/core/src/transfer.rs` import/export helpers and tests for verification, hidden files, `.obsidian`, links, collisions, and source preservation | ok | Keep these safety guarantees and add regression coverage if the transfer options refactor touches their selection logic. |
| Workspace backup has separate options for schemas, predicates, catalog, themes/rules, views, layouts/keymap, migrations/contexts, and Yrs logs, with a verified manifest (4.6). | `crates/core/src/transfer.rs::BackupOptions` only has `schemas`, `catalog_and_modes`, `themes_and_rules`, and `yrs_logs`; selection omits predicates/views/layouts/keymap/migrations/contexts | drifted | Replace the combined mode option with the roadmap categories, include the newly declared paths, and keep manifest verification. |
| Watch the exact `.notes-app` paths in 4.7, ignore other hidden paths, and suppress app-owned writes via write tokens. | `crates/core/src/session.rs::VaultSession::watch`, `is_hidden_below`, `crates/core/src/write_token.rs`; current explicit list omits `predicates.json`, views, layouts, keymap, migrations, and contexts, and still includes modes | drifted | Match the explicit list in §4.7, remove modes, continue ignoring other hidden paths, and keep write-token filtering. |
| D47: detect evicted/placeholder files before content reads; hydrate on demand with bounded concurrency and timeout diagnostics; retain indexed rows and IDs; distinguish unavailable from deleted. | `crates/core/src/vault.rs` performs a metadata walk; `crates/core/src/index.rs::prepare` reads in bounded chunks, but failed reads are treated as unreadable and stale index rows are deleted; no platform availability check, download state, or timeout diagnostic | drifted | Add a platform availability/hydration boundary, make unavailability non-destructive to index identity, expose downloading/timeout state, and test with an injectable provider-state fixture. |
| D47: flag conflict copies as ordinary indexed files, never merge/delete automatically; warn on layered sync engines; report case-only path collisions (4.7, §10). | `crates/core/src/vault.rs` indexes ordinary files but has no conflict-copy or case-collision diagnostics; `transfer.rs` only checks case-insensitive destination collisions; no layered-sync diagnostic | drifted | Add non-blocking diagnostics for recognized conflict-copy names, case-only vault paths, and a vault under both a known cloud root and a Syncthing marker. Keep files ordinary and do not alter them. |
| D25: core code declares no note types, properties, predicates, views, panels, or layouts by name. | Hardcoded names remain in `crates/core/src/index.rs` (frontmatter `tags`/`tag`, `aliases`/`alias`, relation `parent`/`children`, formula metric names); `metadata.rs` (`type`/`tags` matching); `obsidian.rs` (built-in `tags`/`aliases`); `census.rs` (tag fields); formula/query code has named metrics. | drifted | Remove mode names now. Move schema-, relation-, and formula-provided names into `.notes-app` declarations in Stages 2–3; retain only generic primitives. Record each removal in the final report. |
| Preserve existing uncommitted work and user edits while separating commits by stage. | Formula/query/schema changes in Rust/Host files and `docs/editor-host-contract.md`; user-modified `docs/implementation-roadmap.md` | ok | Keep the unrelated work and roadmap edit out of Stage 1 commits; make Stage 1 commits from audited hunks only. |

## Questions

- The provider spike needs folders that are actually synchronized by iCloud,
  Dropbox, OneDrive, Google Drive, and Syncthing to measure provider behavior.
  No provider-specific result can be claimed from a local filesystem simulation.
  Build the harness and report which providers are available to run; keep D40's
  writer gate closed until real results and approval.
- D47 names conflict-copy examples but does not define every provider's
  numbered-duplicate rule or the timeout duration. Use only the listed patterns
  plus a conservative “numbered sibling beside an existing file” heuristic, and
  make timeout duration a named configuration constant unless the spec supplies
  a value elsewhere.
- D47 does not specify platform APIs for dataless/recall detection. Implement
  platform-specific checks behind one core availability interface and keep
  unknown states non-destructive; record platform gaps rather than treating an
  uncertain file as empty or deleted.

## Stage summary

- **Already correct:** app state and the SQLite index are kept outside the vault
  as specified; device/checkpoint lifecycle, identity review, transfer safety,
  and BLAKE3 manifest verification have substantial coverage.
- **Changed:** audit only; implementation has not started.
- **Deferred:** the D40 writer change remains spike-gated; D25 property/formula
  declarations belong to Stages 2–3; Stage 4 and later remain out of scope.
