# Stage 1 audit — App data, identity, and transfer

Spec: `/Users/goofect/Downloads/implementation-roadmap-3.md`, §4, D2, D4,
D8, D19, D25, D31, D40, D47, and the transfer/identity/catalog tests in §10.
Existing uncommitted formula/query/schema work is preserved for its later stage.

| Roadmap requirement | Where it lives in the code (or “missing”) | Status | Planned change |
| --- | --- | --- | --- |
| Keep synced app data in `.notes-app/`; keep device ID/counters and SQLite index in per-user app data outside the vault; there is no `.vault/` tree (D2). | `crates/core/src/catalog.rs` (`CATALOG_DIR`, `device_state_path_for`); `crates/core/src/session.rs::index_path`; no `.vault/` path found in runtime code | ok | Keep the existing boundaries and declared app-data paths. Do not introduce `.vault/`. |
| Remove named or built-in workspace modes (D8). | `crates/core/src/session.rs::is_hidden_below` and `VaultSession::watch`; `crates/core/src/transfer.rs::BackupOptions`; `app/src/features/catalog/transfer.ts`; `docs/editor-host-contract.md` | obsolete | Removed mode-specific watch, backup, and UI option handling and corrected the stale Host contract. Existing `.notes-app/modes` files are not deleted. |
| Keep current per-event catalog writing until the D40 spike is approved; accept both the current immutable event-file layout and proposed per-device NDJSON segments with per-line BLAKE3 hashes. | `crates/core/src/catalog.rs::append_raw` still writes `<sequence>.json`; `read_catalog` reads both `.json` and `.ndjson`, checks canonical line hashes and contiguous prefixes | ok | Preserve the legacy writer until provider round-trip results are recorded and the writer switch is approved. |
| Build the D40 sync-provider spike harness for append, rollover, interrupted sync, and dataless iCloud load cases. | `catalog::tests::catalog_sync_provider_spike_harness`; `docs/spikes/catalog-sync.md` | ok | Run the harness in each actual provider root and on a second device; the current run was local-only. Do not switch the catalog writer in this stage. |
| Device-local state, sequence-prefix application, restore detection, checkpoint dominance/merge, acknowledgements, pruning, and retirement (4.2–4.4). | `crates/core/src/catalog.rs` (`Catalog::open`, `read_catalog`, checkpoints, `acknowledge_checkpoint`, pruning); catalog tests for gaps, restore, checkpoints, acks, retirement, and pruning | ok | Keep the current behavior and expand the reader tests for segment input without changing the checkpoint or device lifecycle rules. |
| App-property revisions are scoped to `(entity, key)`; competing heads remain visible and resolve deterministically (4.3). | `crates/core/src/catalog.rs::set_app_property`, `resolve_app_property`; `app_property_revision_is_scoped_and_conflicts_are_retained` | ok | Preserve the scoped compare-and-set and conflict resolution behavior. |
| Generated IDs stay in the catalog; fingerprints are position-independent; aliases remain transitive; external moves require confirmation (4.5, D4, D19). | `crates/core/src/catalog.rs` fingerprint/identity/alias logic; `crates/core/src/index.rs` reconciliation; `crates/core/src/session.rs` identity review/relink; related catalog/index/session tests | ok | Keep the existing identity rules; add tests only where the new segment reader affects replay or alias state. |
| Import/export preserves source bytes and `.obsidian`, verifies BLAKE3, avoids overwrites, and skips symlinks; Obsidian export contains Markdown only (4.6, §10). | `crates/core/src/transfer.rs` import/export helpers and tests for verification, hidden files, `.obsidian`, links, collisions, and source preservation | ok | Keep these safety guarantees and add regression coverage if the transfer options refactor touches their selection logic. |
| Workspace backup has separate options for schemas, predicates, catalog, themes/rules, views, layouts/keymap, migrations/contexts, and Yrs logs, with a verified manifest (4.6). | `crates/core/src/transfer.rs::BackupOptions`, `selected_backup_path`; `app/src/features/catalog/transfer.ts`; generated `BackupOptions.ts` | ok | Keep the eight independent options and verified manifest. `materializations` are included with Yrs logs. |
| Watch the exact `.notes-app` paths in 4.7, ignore other hidden paths, and suppress app-owned writes via write tokens. | `crates/core/src/session.rs::VaultSession::watch`, `is_hidden_below`, `crates/core/src/write_token.rs` | ok | Keep the explicit directories and files from §4.7 and the hidden-path/write-token filters. |
| D47: detect evicted/placeholder files before content reads; hydrate on demand with bounded concurrency and timeout diagnostics; retain indexed rows and IDs; distinguish unavailable from deleted. | `crates/core/src/vault.rs` metadata availability checks; `crates/core/src/note.rs` bounded four-worker reader, 32-job queue, 30-second timeout; `crates/core/src/index.rs::prepare`; status diagnostics in `app/src/features/metrics/StatusBar.tsx` | ok | Keep unavailable/read-error rows through failed reads; remove them only after a later metadata walk confirms the path is gone. The 30-second timeout was selected by the user. |
| D47: flag conflict copies as ordinary indexed files, never merge/delete automatically; warn on layered sync engines; report case-only path collisions (4.7, §10). | `crates/core/src/vault.rs::record_path_diagnostics`; `crates/core/src/session.rs::layered_sync_diagnostic` | ok | Keep files unchanged and indexed. The numbered-copy recognizer handles a same-folder `name (N).md` when `name.md` exists. |
| D25: core code declares no note types, properties, predicates, views, panels, or layouts by name. | Hardcoded names remain in `crates/core/src/index.rs` (frontmatter `tags`/`tag`, `aliases`/`alias`, relation `parent`/`children`, formula metric names); `metadata.rs` (`type`/`tags` matching); `obsidian.rs` (built-in `tags`/`aliases`); `census.rs` (tag fields); formula/query code has named metrics. | drifted | Remove mode names now. Move schema-, relation-, and formula-provided names into `.notes-app` declarations in Stages 2–3; retain only generic primitives. Record each removal in the final report. |
| Preserve existing uncommitted work and user edits while separating commits by stage. | Formula/query/schema changes in Rust/Host files and `docs/editor-host-contract.md`; user-modified `docs/implementation-roadmap.md` | ok | Keep the unrelated work and roadmap edit out of Stage 1 commits; make Stage 1 commits from audited hunks only. |

## Questions

- Provider round-trip needs real iCloud Drive, Dropbox, OneDrive, Google Drive,
  and Syncthing folders plus a second device. Only a temporary local filesystem
  run was available; see `docs/spikes/catalog-sync.md`. Keep D40's writer gate
  closed until provider results and approval.
- The roadmap does not define every provider's numbered-conflict naming rule.
  The implementation recognizes the named text markers and a same-folder
  `name (N).md` beside `name.md`; other naming rules remain an open question.
- The roadmap names macOS and Windows placeholder flags but leaves other platform
  signals open. Reads still use the bounded queue there, and read failures retain
  indexed rows. Provider-specific detection and data-less load behavior on other
  platforms remain unmeasured.

## Stage summary

- **Already correct:** app state and the SQLite index are outside the vault;
  device/checkpoint lifecycle, identity review, transfer safety, and manifest
  verification were already covered.
- **Changed:** mode-specific handling was removed; backup options and watch paths
  now match §4; the catalog reader and spike harness cover both layouts; D47
  availability, bounded reads, visible status, safe row retention, and sync
  diagnostics are implemented and tested.
- **Deferred:** actual provider and second-device results remain unavailable;
  D40's writer change stays gated. D25 declarations belong to Stages 2–3;
  Stage 4 and later remain out of scope.
