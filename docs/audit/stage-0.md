# Stage 0 audit — Baseline

Scope: roadmap §3, architecture invariants 3 and 11, decisions D45, D50,
D65–D69 where they govern the index and local data directory. Status uses only
`done`, `partial`, or `missing`. Platform and provider measurements are recorded
as unmeasured when this checkout cannot produce them.

| Requirement | Status | Code | Test or measurement |
| --- | --- | --- | --- |
| Characterize one SQLite writer, parallel parsing, read-only readers, and bounded file-tree rendering. | done | `crates/core/src/session.rs`, `crates/core/src/index.rs`, `app/src/features/file-tree/FileTree.tsx` | `baseline::one_writer_takes_saves_from_many_threads_while_readers_search`; `baseline::parallel_indexing_matches_parsing_one_note_at_a_time`; `index::tests::reader_connection_cannot_write`; `FileTree.test.tsx::keeps_the_rows_in_the_page_bounded_not_one_per_note` |
| Record the shipped editor and keep Milestone 1 on it (D22). | done | `app/src/features/editor/Editor.tsx`, `app/package.json` | CodeMirror 6 dependencies; no editor substitution in Stages 0–3 |
| Enforce the bundled SQLite floor, accept supported versions, reject 3.52.0, and assert the linked version (D45, D50). | done | `crates/core/src/index.rs`, `Cargo.lock`, `app/src-tauri/src/drafts.rs` | `index::tests::sqlite_version_policy_rejects_releases_without_the_wal_reset_fix`; `index::tests::linked_bundled_sqlite_meets_the_wal_reset_floor`; `drafts::tests::draft_store_uses_the_supported_sqlite_floor_and_safe_profile` |
| Apply the safe WAL, synchronous, foreign-key, busy-timeout, and journal-limit profile; truncate the WAL after idle batches (D45). | done | `crates/core/src/index.rs`, `crates/core/src/session.rs`, `app/src-tauri/src/drafts.rs` | `index::tests::index_and_reader_connections_use_the_safe_sqlite_profile`; `index::tests::idle_wal_checkpoint_truncates_the_sidecar`; `session::tests::writer_truncates_wal_after_an_idle_index_batch` |
| Set any extra SQLite tuning only from a Stage 2 benchmark (D45). | done | `crates/core/src/index.rs` | `docs/spikes/index-cache-benchmark.md` records measured writer cache-size trials and the selected 16,384-page value; release `budgets::synthetic_vault_budgets` covers the startup and query limits |
| Keep every durable app database outside the vault; use `FULL` for durable drafts, never remove drafts during index rebuild, and include drafts only through the optional verified backup (D50, D61). | done | `crates/core/src/session.rs`, `app/src-tauri/src/drafts.rs`, `crates/core/src/transfer.rs` | `session::tests::the_index_must_not_live_inside_the_vault`; `drafts::tests::draft_store_uses_the_supported_sqlite_floor_and_safe_profile`; `transfer::tests::draft_snapshot_is_off_by_default_listed_with_the_vault_and_verified` |
| Detect known and declared sync roots, provider markers/config, and remote filesystems; warn on a sync-managed index path without claiming complete discovery (D50). | partial | `crates/core/src/storage.rs`, `crates/core/src/session.rs` | `storage::tests::classifies_network_and_fuse_filesystems`; `storage::tests::finds_markers_known_roots_and_dropbox_configuration`; `session::tests::detected_sync_root_produces_a_startup_warning`; real provider and mount checks remain unmeasured in `docs/spikes/catalog-sync.md` |
| Refuse network-drive index and draft locations and use the conservative path for remote vaults (D65). | partial | `crates/core/src/storage.rs`, `crates/core/src/session.rs`, `crates/core/src/vault.rs` | UNC and filesystem classifier tests run on this host; Windows `GetDriveType`, mapped drives, UNC shares, and real remote mounts are not built or run here; see `docs/spikes/catalog-sync.md` |
| Offer a usable local-folder fallback; when none is available, open read-only with an in-memory index, no device identity, and no durable writes (D66). | done | `crates/core/src/storage.rs`, `crates/core/src/session.rs`, `app/src-tauri/src/lib.rs`, `app/src/state/vault.ts` | `storage::tests::a_usable_index_folder_is_created_and_written`; `session::tests::a_read_only_vault_has_an_in_memory_index_and_writes_nothing`; `session::tests::a_moved_vault_reuses_its_index_and_stores` |
| Keep a read-only index current through watcher updates, overflow reconciliation, and explicit Refresh (D69). | done | `crates/core/src/session.rs`, `crates/core/src/index.rs`, `app/src-tauri/src/lib.rs` | `session::tests::a_read_only_vault_stays_current_and_refresh_rescans`; `session::tests::queue_overflow_forces_full_reconciliation`; `session::tests::a_read_only_vault_has_an_in_memory_index_and_writes_nothing` |

## Check results

- `cargo fmt --all -- --check`: passed after the latest Rust changes.
- `node tools/work.mjs check`: passed after commit `b047d74` (286 Rust tests),
  including baseline/budget/data-safety/index-cache/relation-cache integrations,
  8 Stage 2 edit tests, 2 Stage 4 embed tests, syntax spec, Host bindings, and
  doc tests. The Appendix A cache/view oracle passed. Two release-only
  benchmark tests remain ignored by the default suite.
- That full check also passed workspace clippy with warnings denied, frontend
  typecheck, native WASM tests, the WASM runtime test, and 209 UI tests across
  23 files.
- `npm run build`: passed with a Vite warning that the main JavaScript chunk is
  larger than 500 kB after minification.

## Unmeasured platform checks

Windows drive classification and placeholder attributes, real network/FUSE
mounts, and provider folder behavior remain unmeasured on this macOS checkout.
The exact ledger rows are in `docs/spikes/catalog-sync.md`.
