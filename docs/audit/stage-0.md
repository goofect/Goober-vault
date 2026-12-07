# Stage 0 audit — Baseline

Spec: `/Users/goofect/Downloads/implementation-roadmap-3.md`, §3 and D45. The
existing uncommitted work is preserved and listed below. The baseline
characterization tests were committed in `2d10b2c`; this audit records their
status and is committed separately. Feature work is reviewed in its own stage.

| Roadmap requirement | Where it lives in the code | Status | Planned change |
| --- | --- | --- | --- |
| Keep the single SQLite writer thread and characterize concurrent saves while readers query. | `crates/core/src/session.rs` (`VaultSession::open`, `run_worker`); `crates/core/tests/baseline.rs::one_writer_takes_saves_from_many_threads_while_readers_search` | ok | Keep the single named writer worker and the concurrency characterization. |
| Keep parallel note parsing and characterize its indexed output against serial parsing. | `crates/core/src/index.rs` parallel parse path; `crates/core/tests/baseline.rs::parallel_indexing_matches_parsing_one_note_at_a_time` | ok | Keep the test as the parser baseline. |
| Use a separate read-only SQLite connection for index readers and characterize that it cannot write. | `crates/core/src/index.rs::Index::reader`; `crates/core/src/index.rs::tests::reader_connection_cannot_write` | ok | Keep the read-only connection and its characterization test. |
| Keep the file tree virtualized with a bounded DOM and characterize it at large input size. | `app/src/features/file-tree/FileTree.tsx`; `app/src/features/file-tree/FileTree.test.tsx::keeps_the_rows_in_the_page_bounded_not_one_per_note` | ok | Keep the bounded-row test. |
| Record the editor used by the app; Milestone 1 stays on it (D22). | `app/src/features/editor/Editor.tsx`; CodeMirror 6 dependencies in `app/package.json` | ok | Record CodeMirror 6 as the current editor. Keep it through Stages 1–3. |
| D45: use a fixed bundled SQLite version with the WAL-reset fix, assert and reject unsupported versions, configure the safe connection pragmas, and truncate the WAL when idle. | `Cargo.lock` (rusqlite 0.43.0, bundled SQLite 3.54.1); `crates/core/src/index.rs::ensure_supported_sqlite_version`, `try_open`, `Index::reader`, `checkpoint_wal_if_idle`; `crates/core/src/session.rs::run_worker`; D45 tests in `index.rs` and `session.rs` | ok | Keep the locked bundled SQLite 3.54.1 and enforce the accepted floor at session/index startup and in CI. Apply WAL, NORMAL, foreign keys, busy timeout, and a 64 MiB journal limit; truncate after idle batches and every 30 seconds while idle. Leave benchmark-tuned pragmas unset. |
| D45: keep the index, WAL, and scratch data outside vaults and known sync roots; warn on a sync-root index path. | `crates/core/src/session.rs::index_path`, `detected_sync_roots`, `index_sync_root_diagnostic`, and `Shared::diagnostics`; `DiagnosticKind::IndexInSyncRoot` Host binding | ok | Preserve the vault boundary check. Emit a warning-only startup diagnostic for conventional provider roots, provider environment variables, macOS CloudStorage roots, and Syncthing `.stfolder` roots. |
| Audit and preserve the existing uncommitted work. | `git diff`: Tauri/Host query API, formula/query core work, metadata and session/index changes; new `crates/core/src/query.rs`; `docs/editor-host-contract.md`; user-modified `docs/implementation-roadmap.md` | ok | Keep the existing feature work and user roadmap edit outside this Stage 0 commit; audit feature work against its own stage before changing or committing it. |
| Commit a baseline with the Stage 0 characterization tests. | Commit `2d10b2c` and `crates/core/tests/baseline.rs`, `app/src/features/file-tree/FileTree.test.tsx`, and the read-only connection test above | ok | Keep the existing baseline commit; commit this audit separately. |

## Questions

The plan permits SQLite 3.53.0 and later but also says to prefer the newest
3.53 patch. The locked bundled release is 3.54.1 and meets the stated floor; if
the preference means an exact 3.53 branch pin, clarify that. This work keeps
3.54.1. The plan also does not define how to discover arbitrary configured sync
roots. Detection covers conventional Dropbox, OneDrive, Google Drive, and
iCloud paths, provider environment variables, macOS `Library/CloudStorage`
directories, and Syncthing `.stfolder` markers; custom roots outside those
locations are not discoverable. The current editor is CodeMirror 6.

`app/src-tauri/src/drafts.rs` uses a separate durable drafts database with
`synchronous=FULL`; D45 appears scoped to the rebuildable index. Keep the
draft-store durability profile until the roadmap says whether its connection
settings should also change.

## Stage summary

- **Already correct:** one writer worker, parallel indexing, separate read-only
  reader connections, virtualized file-tree rows, and the CodeMirror 6 editor.
- **Changed:** enforced the supported bundled SQLite range, applied the safe
  connection profile, added idle WAL truncation, and added warning-only
  sync-root detection plus generated Host typing.
- **Verified:** `cargo fmt --all -- --check`, `cargo test --workspace`,
  `cargo clippy --workspace -- -D warnings`, `cd app && npm run typecheck`,
  `cd app && npm test`, and the Host binding freshness test all pass.
- **Deferred:** the uncommitted query, formula, schema, and Host API work remains
  for its corresponding stage audit.

## Recheck against the current downloaded revision

Re-read `/Users/goofect/Downloads/implementation-roadmap-3.md` before continuing.
The Stage 0 requirements are unchanged in this revision; no Stage 0 code changes
were needed. Rechecked the baseline tests, SQLite version policy and connection
profile, WAL truncation, sync-root warning, and editor record against §3 and D45.

- `cargo test -p notes-core`: passed (179 unit tests, 2 baseline tests, and the
  core integration suites; one multi-million-row benchmark remains explicitly
  ignored unless invoked in release mode).
- `cd app && npm test -- --run src/features/file-tree/FileTree.test.tsx`:
  passed (1 test).
- `cargo fmt --all -- --check`: passed.

The existing question about preferring the newest 3.53 patch versus the locked
3.54.1 build remains recorded above; the latter satisfies D45's stated minimum.
