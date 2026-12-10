# Stage 0 audit — Baseline

Scope: roadmap §3, architecture invariants 3 and 11, decisions D45, D50,
D65–D69 where they govern the index and local data directory. Status uses only
`done`, `partial`, or `missing`. Platform and provider measurements are recorded
as unmeasured when this checkout cannot produce them.

| Requirement | Status | Code | Test or measurement |
| --- | --- | --- | --- |
| Characterize one SQLite writer, parallel parsing, read-only readers, and bounded file-tree rendering. | done | `crates/core/src/session.rs`, `crates/core/src/index.rs`, `app/src/features/file-tree/FileTree.tsx` | `baseline::one_writer_takes_saves_from_many_threads_while_readers_search` records `IndexUpdated` callback thread IDs and verifies the single `index-writer`; the parallel test compares 200 notes' blocks, links, and tag membership with sequential `analyze`; `index::tests::reader_connection_cannot_write`; `FileTree.test.tsx::keeps_the_rows_in_the_page_bounded_not_one_per_note` |
| Record the shipped editor and keep Milestone 1 on it (D22). | done | `app/src/features/editor/Editor.tsx`, `app/package.json` | CodeMirror 6 dependencies; no editor substitution in Stages 0–3 |
| Enforce the bundled SQLite floor, accept supported versions, reject the full 3.52 line, and assert the linked version (D45, D50). | done | `crates/core/src/index.rs`, `Cargo.lock`, `app/src-tauri/src/drafts.rs` | `index::tests::sqlite_version_policy_uses_major_minor_patch_and_rejects_the_withdrawn_line` covers 3.51.2, .3, .4, 3.52.0, .1, 3.53.0, later 3.x, and a future three-digit minor; `index::tests::linked_bundled_sqlite_meets_the_wal_reset_floor`; `drafts::tests::draft_store_uses_the_supported_sqlite_floor_and_safe_profile` |
| Apply the safe WAL, synchronous, foreign-key, busy-timeout, and journal-limit profile; truncate the WAL after idle batches (D45). | done | `crates/core/src/index.rs`, `crates/core/src/session.rs`, `app/src-tauri/src/drafts.rs` | `index::tests::index_and_reader_connections_use_the_safe_sqlite_profile` checks the connection pragmas and the benchmark-selected 16,384-page writer cache while keeping the reader untuned; `index::tests::idle_wal_checkpoint_truncates_the_sidecar`; `session::tests::writer_truncates_wal_after_an_idle_index_batch` |
| Set any extra SQLite tuning only from a Stage 2 benchmark (D45). | done | `crates/core/src/index.rs` | `docs/spikes/index-cache-benchmark.md` records measured writer cache-size trials and the selected 16,384-page value; release `budgets::synthetic_vault_budgets` covers the startup and query limits |
| Keep every durable app database outside the vault; use `FULL` for durable drafts, never remove drafts during index rebuild, and include drafts only through the optional verified backup (D50, D61). | done | `crates/core/src/session.rs`, `app/src-tauri/src/drafts.rs`, `crates/core/src/transfer.rs` | `session::tests::the_index_must_not_live_inside_the_vault`; `session::tests::writable_index_and_draft_paths_are_derived_outside_the_vault`; `drafts::tests::draft_store_uses_the_supported_sqlite_floor_and_safe_profile`; `transfer::tests::draft_snapshot_is_off_by_default_listed_with_the_vault_and_verified` |
| Detect known and declared sync roots, provider markers/config, and remote filesystems; warn on a sync-managed index path without claiming complete discovery (D50). | partial | `crates/core/src/storage.rs`, `crates/core/src/session.rs` | `storage::tests::classifies_network_and_fuse_filesystems`; `storage::tests::finds_markers_known_roots_and_dropbox_configuration`; `session::tests::declared_sync_root_is_reported_by_session_startup`; Windows filesystem classification unit tests ran here; `session::tests::storage_detection_platform_probe` (opt-in) previously detected a real WebDAV mount and the iCloud Drive default folder on macOS; live provider/mount checks, macOS placeholder detection, and Linux mount behavior remain unmeasured in `docs/spikes/catalog-sync.md` |
| Refuse network-drive index and draft locations and use the conservative path for remote vaults (D65). | partial | `crates/core/src/storage.rs`, `crates/core/src/session.rs`, `crates/core/src/vault.rs` | `storage::refuse_network_before_creating` classifies the nearest existing folder before anything is created; Windows UNC/drive parsing and native code compiled and tests ran here. The opt-in probe refused a chosen folder and session store on a real macOS WebDAV mount; remote vault behavior and real mapped-drive/network volume checks remain unmeasured; see `docs/spikes/catalog-sync.md` |
| Offer a usable local-folder fallback; when none is available, open read-only with an in-memory index, no device identity, and no durable writes (D66). | done | `crates/core/src/storage.rs`, `crates/core/src/session.rs`, `app/src-tauri/src/lib.rs`, `app/src/state/vault.ts` | `storage_location_tests::index_folder_fallback_order_is_session_choice_then_sync_json_then_app_data`; `storage::tests::a_usable_index_folder_is_created_and_written`; `session::tests::a_read_only_vault_has_an_in_memory_index_and_writes_nothing`; `session::tests::a_moved_vault_reuses_its_index_and_stores` |
| Keep a read-only index current through watcher updates, overflow reconciliation, and explicit Refresh (D69). | done | `crates/core/src/session.rs`, `crates/core/src/index.rs`, `app/src-tauri/src/lib.rs` | `session::tests::a_read_only_vault_stays_current_and_refresh_rescans`; `session::tests::queue_overflow_forces_full_reconciliation`; `session::tests::a_read_only_vault_has_an_in_memory_index_and_writes_nothing` |

## Starting uncommitted work

The following changes were present before this Stage 0 pass and were left untouched
and unstaged: `app/spikes/editor-styling/harness.ts`,
`docs/implementation-roadmap.md`, and `docs/spikes/editor-styling.md`.
Untracked user/local files were also preserved: `.mcp.json`,
`docs/Notes App Workbench.html`, `docs/build-playbook.md`,
`docs/how-the-app-works.md`, and the `%SystemDrive%/` Windows cache artifacts.
The roadmap was not edited during this pass.

## Check results (2026-12-10, Windows x64)

- `cargo fmt --all -- --check`: passed.
- `cargo test --workspace`: 345 Rust tests passed, including the Host binding
  parity test and the Appendix A cache/view oracle; the two release-only
  benchmarks remain ignored by the default suite.
- `cargo clippy --workspace -- -D warnings`: passed.
- Frontend typecheck passed with `node node_modules/typescript/bin/tsc --noEmit`.
  The `wasm32-unknown-unknown` build, two native Comrak WASM tests, WASM runtime
  check, 329 Vitest tests (52 files), Vite production build, and bundle budget
  all passed. Vite emitted its existing warning that the entry chunk exceeds
  500 kB after minification.
- `node tools/work.mjs check --budget` ran Rust tests and clippy successfully,
  then stopped because Node's `spawnSync('npm')` cannot launch this Windows
  `npm.cmd` environment (`ENOENT`). The equivalent frontend steps were run
  directly and passed. A GitHub Actions check now runs the complete command on
  Ubuntu; its first remote run has not yet been observed.

## Remaining platform measurements and questions

Windows filesystem classification compiled and its unit tests ran in this
checkout. Live mapped/network-drive and cloud-placeholder checks were not run.
Linux network/FUSE mounts, macOS FUSE mounts and `SF_DATALESS` placeholders,
and provider folders other than iCloud Drive remain unmeasured; the macOS
network-vault probe was previously blocked by Network Volumes privacy. See
`docs/spikes/catalog-sync.md`.

The build-playbook slice 0.5 says not to set cache tuning yet, while roadmap §3
and D45 allow it after Stage 2 benchmark results. The existing benchmark
(`docs/spikes/index-cache-benchmark.md`) selected 16,384 pages, so the measured
writer cache setting is retained; the read-only reader stays at SQLite's
default. The roadmap/playbook wording should be reconciled by the project owner.
The current lock resolves `libsqlite3-sys` with bundled SQLite 3.54.1 and the linked
version test passes, but `Cargo.lock` pins that patch. D45 does not specify
whether newer patch adoption is a scheduled lockfile update or an automated,
floating build input.
