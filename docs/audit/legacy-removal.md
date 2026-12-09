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
| Writable path-keyed local store fallback for invalid/unwritable `vault.json`. Invalid identity files are preserved and writable open is refused. At this commit, a path-derived ID still named D66's in-memory read-only session; D77 subsequently removed that last path-derived ID in the current worktree. | `crates/core/src/identity.rs`, `crates/core/src/session.rs`, `crates/core/src/error.rs` | `dca1f77` — “Remove path-keyed store fallback; D67 requires vault IDs”; D77 follow-up is in the current uncommitted Stage 1 work |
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

## Checks after `c33c660` and `dca1f77`

- `cargo fmt --all -- --check`: passed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passed.
- `node tools/work.mjs check`: passed on the current worktree; 278 Rust tests,
  clippy, typecheck, and 155 UI tests passed. The Appendix A full/incremental
  oracle `index::tests::ancestry_and_effective_property_caches_match_views_after_full_and_incremental_sync`
  passed. Integration, Stage 2 edit, Stage 4 embed, syntax-spec, Host binding,
  native/runtime WASM, D67 identity-refusal, and D71 nearest-conflict tests
  passed. Two release-only benchmark tests
  remain ignored in the default suite.
- `npm run build`: passed with a Vite warning that the main JavaScript chunk is
  larger than 500 kB after minification.
- `tools/graph-refresh.sh`: passed with zero model tokens after the latest code
  and audit batch. Graph queries found the D66/D67 functions and the writable
  identity-refusal test; `adopt_old_stores` is absent from the graph. The
  adapter check confirmed `store_dir` is the D67 path and read-only sessions
  have no persistent store directory.
  `graphify def adopt_old_stores` returned no symbol;
  two MCP reload attempts returned no JSON-RPC response frames; the tooling
  note is in `docs/audit/open-questions.md`.

## Lines removed

- The `c33c660` old-store cleanup deleted 133 lines and replaced one mutable
  binding with an immutable one.
- The `dca1f77` D67 change deleted 81 code lines while adding typed refusal
  handling and focused tests.
- D72 code was removed from uncommitted work before a separate patch or commit
  existed, so its line count is unmeasured rather than estimated.
