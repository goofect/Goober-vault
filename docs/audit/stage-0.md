# Stage 0 audit — Baseline

Spec: `docs/implementation-roadmap.md`, §3 and D45. The
existing uncommitted work is preserved and listed below. The baseline
characterization tests were committed in `2d10b2c`; this audit records their
current status. Feature work is reviewed in its own stage.

| Roadmap requirement | Where it lives in the code | Status | Planned change |
| --- | --- | --- | --- |
| Keep the single SQLite writer thread and characterize concurrent saves while readers query. | `crates/core/src/session.rs` (`VaultSession::open`, `run_worker`); `crates/core/tests/baseline.rs::one_writer_takes_saves_from_many_threads_while_readers_search` | ok | Keep the single named writer worker and the concurrency characterization. |
| Keep parallel note parsing and characterize its indexed output against serial parsing. | `crates/core/src/index.rs` parallel parse path; `crates/core/tests/baseline.rs::parallel_indexing_matches_parsing_one_note_at_a_time` | ok | Keep the test as the parser baseline. |
| Use a separate read-only SQLite connection for index readers and characterize that it cannot write. | `crates/core/src/index.rs::Index::reader`; `crates/core/src/index.rs::tests::reader_connection_cannot_write` | ok | Keep the read-only connection and its characterization test. |
| Keep the file tree virtualized with a bounded DOM and characterize it at large input size. | `app/src/features/file-tree/FileTree.tsx`; `app/src/features/file-tree/FileTree.test.tsx::keeps_the_rows_in_the_page_bounded_not_one_per_note` | ok | Keep the bounded-row test. |
| Record the editor used by the app; Milestone 1 stays on it (D22). | `app/src/features/editor/Editor.tsx`; CodeMirror 6 dependencies in `app/package.json` | ok | Record CodeMirror 6 as the current editor. Keep it through Stages 1–3. |
| D45: use bundled SQLite with the WAL-reset fix, assert and reject unsupported versions, configure the safe connection pragmas, and truncate the WAL when idle. | `Cargo.lock` (rusqlite 0.43.0, bundled SQLite 3.54.1); `crates/core/src/index.rs::ensure_supported_sqlite_version`, `try_open`, `Index::reader`, `checkpoint_wal_if_idle`; `crates/core/src/session.rs::run_worker`; D45 tests in `index.rs` and `session.rs` | ok | Keep the linked bundled release and enforce the accepted floor at session/index startup and in CI. Apply WAL, NORMAL, foreign keys, busy timeout, and a 64 MiB journal limit; truncate after idle batches and every 30 seconds while idle. Leave benchmark-tuned pragmas unset. |
| D45: keep the index, WAL, and scratch data outside vaults and known sync roots; warn on a sync-root index path. | `crates/core/src/session.rs::index_path`, `detected_sync_roots`, `index_sync_root_diagnostic`, and `Shared::diagnostics`; `DiagnosticKind::IndexInSyncRoot` Host binding | ok | Preserve the vault boundary check. Emit a warning-only startup diagnostic for conventional provider roots, provider environment variables, macOS CloudStorage roots, and Syncthing `.stfolder` roots. |
| Audit and preserve existing user edits and work. | Dirty core, Tauri, Host, audit, spike, and inbox files are preserved; `docs/implementation-roadmap.md` remains user-modified and was not edited for this task. | ok | No commits were made; each stage's audit records its implementation and deferred work. |
| Commit a baseline with the Stage 0 characterization tests. | Commit `2d10b2c` and `crates/core/tests/baseline.rs`, `app/src/features/file-tree/FileTree.test.tsx`, and the read-only connection test above | ok | Keep the existing baseline commit; the current audit edits remain in the shared worktree. |

## Questions

The D45 version rule is a floor, not a pin; the bundled 3.54.1 release is
supported. Sync-root detection is best-effort; user-declared roots in
`sync.json` supplement provider paths and markers. The current editor is
CodeMirror 6.

`app/src-tauri/src/drafts.rs` uses a separate durable drafts database with
`synchronous=FULL`; D45 appears scoped to the rebuildable index. Keep the
draft-store durability profile until the roadmap says whether its connection
settings should also change.

## Earlier stage summary (historical verification)

- **Already correct:** one writer worker, parallel indexing, separate read-only
  reader connections, virtualized file-tree rows, and the CodeMirror 6 editor.
- **Changed:** enforced the supported bundled SQLite range, applied the safe
  connection profile, added idle WAL truncation, and added warning-only
  sync-root detection plus generated Host typing.
- **Verified in the earlier run:** `cargo fmt --all -- --check`, `cargo test --workspace`,
  `cargo clippy --workspace -- -D warnings`, `cd app && npm run typecheck`,
  `cd app && npm test`, and the Host binding freshness test all pass.
- **Deferred:** later-stage items are listed in their stage audits; Stage 0 has
  no remaining implementation item in §3 or D45.

## Historical check against an earlier downloaded copy

This was a check against a downloaded copy, before the in-repo roadmap became the
source of truth. Its run counts below are historical; the final workspace check
for this task is recorded at the end of this audit.

- `cargo test -p notes-core`: passed (179 unit tests, 2 baseline tests, and the
  core integration suites; one multi-million-row benchmark remains explicitly
  ignored unless invoked in release mode).
- `cd app && npm test -- --run src/features/file-tree/FileTree.test.tsx`:
  passed (1 test).
- `cargo fmt --all -- --check`: passed.

The historical 3.53 pin question is closed by D45: the version rule is a floor,
and the bundled 3.54.1 release satisfies it.

## Recheck against the in-repo roadmap (D45 revised, D50)

Spec: `docs/implementation-roadmap.md` §3, D45, D50. This revision answers the
earlier 3.53-pin question: the version rule is a floor, not a pin.

| Roadmap requirement | Where it lives in the code (or “missing”) | Status | Planned change |
| --- | --- | --- | --- |
| D45 floor, not a pin: accept any release at or above the floor, refuse everything below it and 3.52.0 by name. | `index.rs::sqlite_version_is_supported` accepts 3.51.3–3.51.x and ≥ 3.53.0 and refuses all of 3.52; bundled 3.54.1 | ok | None. The earlier pin question is closed. |
| D50: the floor and location rule cover every app-owned SQLite file. | `app/src-tauri/src/drafts.rs` opens beside the index through `notes_core::index_path`, which refuses a path inside the vault. It uses the same linked SQLite, whose floor is checked at session open. | ok | Keep. An explicit check in `DraftStore::open` would guard a future store opened without a session. |
| D50: a store that cannot be rebuilt uses `synchronous = FULL` and is never removed by “rebuild index”. | `drafts.rs` sets `synchronous = FULL`; `VaultSession::rebuild_index` deletes no files | ok | None. |
| D50, D61: the non-rebuildable store has its own backup option: an “unsaved drafts” item in the workspace backup, off by default, taken with SQLite's online backup API, listed in the manifest with the vault identity, restored only after a prompt into the same vault; `sync.json` and the index never included. | `transfer.rs::{BackupOptions::drafts,backup_workspace_with_drafts,find_draft_backup}`; Tauri `vault_backup_workspace` passes the draft store; `vault_restore_drafts` checks the synced vault ID, asks first (`confirmation_required`), and adds only missing drafts | fixed | The local index is keyed by the synced `vault_id`; see Stage 1 D67. |
| D50: sync-root detection is best-effort: default locations, documented provider config files, provider marker files (`.stfolder`, `.dropbox`), placeholder and reparse attributes on ancestors, filesystem type (network, FUSE), and a device-local list of user-declared roots. | `crates/core/src/storage.rs::{sync_root_for,cloud_root_for,filesystem_kind}`; `session.rs::index_sync_root_diagnostic` names the reason | fixed | Also the roots declared in `sync.json` (D61), stored with the index at `<app local data>/vault-index/sync.json` as `{"sync_roots": [absolute paths], "conflict_patterns": {"add": [{"provider", "suffix"}], "remove": [provider names]}}`. Problems in the file are reported as `invalid_sync_settings` diagnostics and never stop the vault opening. |
| D65: the index and the draft store are refused on a network drive. | `session.rs::index_path` returns `IndexOnNetworkDrive` when `storage::filesystem_kind` reports a network filesystem (Windows: `GetDriveType` remote, or a UNC path) | fixed | FUSE is not refused, only warned about as a possible sync root. Windows code is not compiled or run here; see the spike ledger. |
| D50: the guarantee is the default app-data location plus refusing an index or draft path inside the vault. | Tauri passes `app_local_data_dir()/vault-index`; `index_path` returns `IndexInsideVault` | ok | None. |

### Questions (revision)

The earlier questions are answered by D61 and D65; the follow-ups (fallback folder,
a vault identity that survives a move, editing `sync.json`) by D66–D68. See the
Stage 1 recheck for those.

## Final checks for Stages 0–3

The final shared-workspace checks passed for this stage:

- `cargo fmt --all -- --check` and `cargo clippy --workspace -- -D warnings`.
- `cargo test --workspace`: 218 core unit tests, baseline and integration
  suites, app tests, Host binding freshness, and doc tests passed.
- `cd app && npm run typecheck` and `cd app && npm test`: passed; 94 frontend
  tests across 13 files.
- `cargo run -p notes-app --example export_host_bindings` and
  `cargo test -p notes-app --test host_bindings`: passed.
- Stage 0 baseline concurrency and reader tests passed as part of the workspace
  suite. The Appendix A cache-oracle test also passed.
