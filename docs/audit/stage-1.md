# Stage 1 audit — App data, identity, and transfer

Spec: `docs/implementation-roadmap.md`, §4, D2, D4,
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
| D31: layout and keymap declarations sync in the vault; active layout, open tabs, zoom, and window geometry are device-local, with a minimal fallback. | `.notes-app/layouts/` and `keymap.json` are watched and backed up; no layout loader, active-layout state, or keymap resolver is present in the app. | partial; deferred | Preserve the file boundary and fallback editor behavior. Defer layout activation and device-local selection state to the layout/view work; do not add named modes. |
| Watch the exact `.notes-app` paths in 4.7, ignore other hidden paths, and suppress app-owned writes via write tokens. | `crates/core/src/session.rs::VaultSession::watch`, `is_hidden_below`, `crates/core/src/write_token.rs` | ok | Keep the explicit directories and files from §4.7 and the hidden-path/write-token filters. |
| D47: detect evicted/placeholder files before content reads; hydrate on demand with bounded concurrency and timeout diagnostics; retain indexed rows and IDs; distinguish unavailable from deleted. | `crates/core/src/vault.rs` metadata availability checks; `crates/core/src/note.rs` bounded four-worker reader, 32-job queue, 30-second timeout; `crates/core/src/index.rs::prepare`; status diagnostics in `app/src/features/metrics/StatusBar.tsx` | ok | Keep unavailable/read-error rows through failed reads; remove them only after a later metadata walk confirms the path is gone. The 30-second timeout was selected by the user. |
| D47: flag conflict copies as ordinary indexed files, never merge/delete automatically; warn on layered sync engines; report case-only path collisions (4.7, §10). | `crates/core/src/vault.rs::record_path_diagnostics`; `crates/core/src/session.rs::layered_sync_diagnostic` | ok | Keep files unchanged and indexed. The numbered-copy recognizer handles a same-folder `name (N).md` when `name.md` exists. |
| D25: core code declares no user note types, properties, predicates, views, panels, or layouts by name. | `metadata.rs::MatchSelector` reads per-schema selectors; `predicates.rs` reads declarations; formula metrics are the fixed §6.1 grammar; `index.rs` keeps only the Obsidian `tags` and `aliases` interop keys. Domain examples in Rust and frontend fixtures were replaced with generic fixture names. | ok | Keep domain declarations in `.notes-app/`; retain only generic primitives and the documented Markdown interop keys. |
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
  D40's writer change stays gated. D31 layout activation and device-local
  selection state are deferred; D25 declarations belong to Stages 2–3. Stage 4
  and later work remains out of scope.

## Recheck against the in-repo roadmap (D51, `tasks.json`)

Spec: `docs/implementation-roadmap.md` §4.1, §4.6, §4.7, D40, D51, D53.

| Roadmap requirement | Where it lives in the code (or “missing”) | Status | Planned change |
| --- | --- | --- | --- |
| `.notes-app/tasks.json` is part of the layout (4.1, D53). | `TaskStatusMap::load`, exact watcher path, `task_status_hash`, and the D53 Stage 2 recheck | fixed | Core parsing and reload are implemented; the editor status picker remains deferred in Stage 2. |
| Watch `tasks.json` with the other explicit paths (4.7). | `session.rs::is_hidden_below`, the watch list, and the watch test include `tasks.json` | fixed | None. |
| Workspace backup covers “schemas, predicates, and task statuses” (4.6). | `transfer.rs::BackupOptions::data_model` selects schemas, `predicates.json` and `tasks.json` (D61) | fixed | None. |
| D51 results ledger: a provider × OS × scenario matrix in `docs/spikes/catalog-sync.md`, each cell `not run`, `pass`, or `fail` with fallback. | `docs/spikes/catalog-sync.md` results ledger | fixed | Every cell is `not run`: no provider folder or second device has been supplied. D40 stays proposed. |
| D51 conflict copies: patterns are data with shipped defaults (Dropbox, Syncthing, iCloud `name 2.ext`, OneDrive `name-<computer>.ext`, generic `name (1).ext`); a device-local setting adds or removes entries. | `vault.rs::{ConflictPattern,default_conflict_patterns}`: each pattern is a provider name plus a suffix expression | fixed | `sync.json` adds or removes patterns by provider name (D61); `VaultSession` opens every vault scan with them. |
| D51: a name match alone never decides; the original must exist beside it and the content must differ. | `vault.rs::record_path_diagnostics` requires the sibling original and flags a size difference; `session.rs::Shared::diagnostics` compares indexed hashes for same-size notes | fixed | Same-size attachments are not flagged, because they have no indexed hash. |
| D51 other platforms: detect network and FUSE filesystems by type, mark them “possibly remote”, and use the conservative read path. | `storage.rs::filesystem_kind`; `Vault::possibly_remote`; `note.rs` reports read and save failures there as unavailable | fixed | All reads already use the bounded queue with its timeout. D65: Windows remote drives (`GetDriveTypeW`) and UNC paths count as network, and cloud-file attributes on any folder in the walk or above the root mark the vault possibly remote. A `possibly_remote` warning is shown for such a vault. The Windows code was not compiled or run here. |

### Questions (revision)

Answered by D61 and D65; none open for this section.

## Recheck: D66–D69 (vault identity, storage fallbacks, `sync.json`, read-only updates)

Spec: `docs/implementation-roadmap.md` §3 (fallbacks), §4.1 (layout, vault identity),
§4.6 (backup), §4.7 (watching), §10 (vault identity, fallback, `sync.json` tests), D66–D69.

| Roadmap requirement | Where it lives now | Status | Notes |
| --- | --- | --- | --- |
| D67: `.notes-app/vault.json` holds `{ "vault_id" }`, minted on first open, synced. | `identity.rs::read_or_mint` | fixed | Written through a temporary file and never over an existing one. An unreadable, invalid or unwritable file falls back to the path key with an `invalid_vault_identity` warning. The data-safety test now allows exactly this one write on first open. |
| D67: per-vault stores (index, drafts, device ID and counters, rewrite journal) under `<app-data>/vaults/<vault_id>/`; the path is a hint; a moved vault reuses them; a new ID means a new device ID. | `VaultSession::open_with`: `vaults/<id>/{index.sqlite, drafts.sqlite, device.json, journal/}`; path hints in `vaults.json` beside `vaults/` (§4.1); `identity::adopt_old_stores` moves stores from the older `vault-index/<hash>.*` and interim `index/<id>.*` layouts once | fixed | |
| D67: `sync.json` is device-wide. | `<app-data>/sync.json` | fixed | |
| D67: two paths with one ID ask copy or move; a copy gets a new ID. | `identity::resolve` returns `duplicate_vault_id`; the UI asks and reopens with the answer | fixed | Import skips `vault.json`, so an imported copy mints its own ID. |
| D67, §4.6: backup always includes `vault.json`; drafts restore only into a vault with that ID. | `transfer.rs::selected_backup_path`; Tauri restore compares `VaultSession::vault_key` | fixed | |
| §4.7: watch `vault.json`. | `session.rs` watch list and `is_hidden_below` | fixed | A changed ID takes effect on the next open. |
| D66: default local, non-roaming folder; when remote or unwritable, offer a picker once per session and remember a chosen folder in `sync.json`; a decline is not stored. | Tauri `data_dir` checks with `storage::usable_index_dir`; `index_location_needed`; `state/vault.ts::openAnswering` offers the picker once per app session; `index_location_set` writes `sync.json` keeping other keys | fixed | A folder inside the vault is refused before anything is created there. When `sync.json` cannot be written (the app-data folder is the one that failed), the chosen folder is used for the rest of the session. A second unusable choice opens read-only with a notice. |
| D66: with no usable folder, open read-only: in-memory index, no writer thread, no draft store, no catalog writes, no device ID, nothing written into the vault, a banner that offers the picker. | `SessionStorage::read_only` → `VaultSession::open_read_only`; `Index::open_in_memory`; `Catalog::open_read_only`; every changing session call returns `read_only`; Tauri has no draft store; status-bar banner with “Choose a local folder” | fixed | Block IDs the index needs while reading are held in memory under a placeholder that is never written. |
| D69: a read-only vault stays current: the watcher and incremental parse run, applied to the in-memory database by an in-process updater; overflow or a dropped event rescans; Refresh forces a rescan; the writer thread, drafts, catalog, device ID and vault writes stay off. | `session.rs::run_updater` (thread `read-only-updater`, no checkpoints, saves or moves); `watch()` runs in both modes; `VaultSession::reconcile` → Tauri `vault_refresh` → banner “Refresh” | fixed | Test `a_read_only_vault_stays_current_and_refresh_rescans`. |
| D68: malformed file ignored with a diagnostic, defaults apply; a change reloads without a restart. | `storage::SyncSettings::from_bytes`; `Shared::reload_settings` from the watcher | fixed | A new `index_location` takes effect on the next open. |

### Notes on the roadmap

- The §4.1 layout block still lists `device.json`, `index/<vault-id>.sqlite` and
  `journal/` at the top of per-user app data. The prose below it and D67 put them under
  `vaults/<vault_id>/`; the code follows the prose.
- Read-only mode refuses export and workspace backup too (“no writes of any kind”).
  Import is allowed: it creates a separate vault and does not touch the open one.

## Final checks for Stage 1

The shared checks passed: `cargo fmt --all -- --check`,
`cargo clippy --workspace -- -D warnings`, `cargo test --workspace` (218 core
unit tests, 2 baseline tests, 8 Stage 2 edit tests, and the remaining workspace
suites), `cd app && npm run typecheck`, and `cd app && npm test` (94 tests).
Host bindings regenerated and passed `cargo test -p notes-app --test
host_bindings`. The Appendix A Rust cache-oracle test passed. The D40 harness
test ran but reported `NOTES_CATALOG_SPIKE_ROOT` unset; no real provider or
second-device scenario ran, so the writer change remains gated.
