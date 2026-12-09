# Legacy removal audit

Date: 2026-12-08

Scope: withdrawn D72 path-keyed app values, obsolete store-layout adoption,
older-version readers and SQLite upgrades. The implementation roadmap remains
unchanged.

## Removed

| Removed behavior | Files | Commit |
| --- | --- | --- |
| D72 path-keyed app-value migration, migration-conflict diagnostic, migration journal/API, conflict write guard, and related UI/bindings/tests. App values now resolve note paths to catalog entity IDs; an unindexed Markdown path cannot be used as a value key. | `crates/core/src/catalog.rs`, `crates/core/src/session.rs`, `crates/core/src/metadata.rs`, `crates/core/src/index.rs`, `crates/core/src/vault.rs`, `app/src-tauri/src/lib.rs`, `app/src-tauri/src/bindings.rs`, `app/src/features/catalog/CatalogStatus.tsx`, `app/src/features/catalog/catalog.ts`, `app/src/host/bindings/DiagnosticKind.ts`, `app/src/host/bindings/MetadataDiagnostic.ts`, `app/src/host/bindings/index.ts`, `app/src/styles/components.css` | No separate commit: this code was in the pre-existing uncommitted Stage 0–3 work and was removed without committing unrelated implementation. D72 was withdrawn because no older app or vault data exists. |
| Interim/older store discovery and adoption: `location.json` registry hints, cleanup of those hints, old `<key>.<suffix>` files, `vault-index`/`index` source directories, and the adopter test. | `crates/core/src/identity.rs`, `crates/core/src/session.rs`, `app/src-tauri/src/lib.rs` | `c33c660` — “Remove old store layout adoption; no legacy data exists” |
| Writable path-keyed local store fallback for invalid/unwritable `vault.json`, followed by the path-derived key for D66 in-memory read-only sessions. Invalid identity files are preserved; writable open falls back to read-only with a fresh random session ID, and recovery requires explicit backup/recreation. | `crates/core/src/identity.rs`, `crates/core/src/session.rs`, `app/src-tauri/src/lib.rs`, `app/src/state/vault.ts`, `app/src/features/metrics/StatusBar.tsx` | `dca1f77` — “Remove path-keyed store fallback; D67 requires vault IDs”; `3267ed5` — “Remove path-derived read-only IDs under D77” |
| Stale Stage 0–1 handoff note that described the removed `old_dirs` adapter. | `docs/inbox/2026-12-07-claude-to-codex-stage-0-1-in-progress.md` | Deleted in the worktree; not part of `c33c660`. |

The D67 store path is still created and opened directly by
`identity::store_dir(data_dir, vault_id)`, which returns
`<app-data>/vaults/<vault_id>`. `VaultSession::open_with` checks the D66
read-only fallback before creating a writable store; `open_read_only` uses an
in-memory index and has no durable store directory. The removed adapter only
searched obsolete `<key>.<suffix>` locations and moved files into the D67
destination before opening; no current-layout caller invokes it, and it is not
used by the D66 fallback. The D67 store opener and D66 read-only fallback
remain required. Coverage includes
`session::tests::a_moved_vault_reuses_its_index_and_stores`,
`session::tests::a_read_only_vault_has_an_in_memory_index_and_writes_nothing`,
and `session::tests::a_read_only_vault_stays_current_and_refresh_rescans`.

The per-event catalog reader and writer are kept because roadmap §4.2 and D40
require the fallback while provider behavior is gated. This is separate from
the removed device-local store adopter; the provider matrix remains unmeasured
in `docs/spikes/catalog-sync.md`.

No per-version SQLite upgrade code existed to remove. `Index::open` already
drops a derived database with a schema-version mismatch and rebuilds it. Added
`index::tests::a_schema_version_mismatch_drops_the_derived_index_and_rebuilds`
to assert the old table is absent after the rebuild.

## Kept

- **Per-event catalog reader and writer — kept because roadmap §4.2 and D40.**
  Until the provider gate passes, the writer uses one immutable file per event;
  the reader accepts that fallback and hashed NDJSON segments. The provider
  matrix remains unmeasured in `docs/spikes/catalog-sync.md`; the fallback test
  is roadmap coverage, not an upgrader for a released app format.
- Catalog/checkpoint `format_version` fields and version checks remain. No
  reader or upgrader for older app versions was added.
- User-facing `.notes-app/migrations` support remains scheduled for W5 under
  §5.8 and D35. No migration runner was removed; Stage 2 still records it as
  not implemented.
- `!unset`, conflict-copy detection, external-rename orphan handling, D66/D69
  read-only behavior, and SQLite floor checks remain as required by D28, D19,
  D52, D66, D69, D45, and D50.
- Deterministic in-memory block IDs used when a read-only D66 session has no
  writable catalog remain. They are not a reader for earlier persisted IDs.
- Semantic CSS token aliases remain because current UI styles use them; they
  do not read or convert stored data and belong to the W2a token layer.

## Unsure

No unresolved removal candidates remain. The removed store adopter was not
part of the D67 or D66 current layout; the current read-only fallback uses a
fresh in-memory ID and creates no durable store.

## Checks after `c33c660`, `dca1f77`, and `3267ed5`

- `cargo fmt --all -- --check`: passed.
- `node tools/work.mjs check --budget`: passed after `3267ed5`; 286 Rust tests,
  Clippy, typecheck, 209 UI tests, bundle budget, and the Appendix A
  full/incremental cache/view oracle passed. The WASM and Host binding checks
  are included in this command.
- `tools/graph-refresh.sh`: passed after the commit with zero model tokens;
  the graph timestamp advanced to `2026-12-09 02:08:15`. A query found the D77
  recovery path, and `rg` found no `identity::path_key`, `fn path_key`, or
  `path_key(&root)` in `crates/` or `app/`. The CLI serves current graph queries.
  Two MCP reload attempts previously returned no JSON-RPC response frames; the
  tooling note is in `docs/audit/open-questions.md`, and no further retry was made.
- The adapter check confirmed `identity::store_dir` resolves the required D67
  `<app-data>/vaults/<vault_id>` path and D66 read-only sessions have no durable
  store directory. The per-event catalog reader and writer remain kept because
  roadmap §4.2 and D40 require them.

## Lines removed

- The `c33c660` old-store cleanup deleted 133 lines and replaced one mutable
  binding with an immutable one.
- The `dca1f77` D67 change deleted 81 code lines while adding typed refusal
  handling and focused tests.
- The `3267ed5` D77 follow-up deleted 45 lines across code, tests, and audit
  text while removing the path-derived read-only ID and adding explicit
  recovery behavior and coverage.
- D72 code was removed from uncommitted work before a separate patch or commit
  existed, so its line count is unmeasured rather than estimated.
