# W3 live style coverage

## Requirements and implementation

| Requirement | Implementation | Regression coverage |
| --- | --- | --- |
| Buffer query updates received before subscription setup returns, then apply them after the initial rows. | `app/src/features/rules/queryDeltas.ts` captures and replays pending row state; `noteRuleStyles.ts` attaches the listener after installing initial rows. | `noteRuleStyles.test.ts` covers default and caller-provided listeners, early updates, clear-on-stop, and diagnostics. |
| Apply editor block styles across every block in one note while preserving ordinary query paging. | `IndexReader::query_all_pages` is restricted to note-scoped block requests; the session uses it for initial and live subscription refreshes. | `session::tests::note_block_subscriptions_cover_every_page_and_keep_the_last_page_live` covers 1,001 blocks and a later appended block. |
| Revalidate style, derivation, and morph property references against schema fields, indexed keys, formulas, derivations, and the `tags`/`aliases` interop keys. | The index computes the vault-wide known-key set; rule and schema watchers trigger reconciliation; diagnostics are de-duplicated by file. | Index vocabulary tests, rules and derivation diagnostics tests, schema/key refresh session tests, and watcher path tests. |
| Keep known optional keys valid when absent from a particular note. | Unknown-key checks use the vault-wide set and evaluation treats a missing value as null. | Rules tests and live key-set/schema-change session tests. |
| Surface non-blocking diagnostics accessibly and bound TOML reads. | `RuleDiagnostics.tsx` announces diagnostics in a polite live region with visible severity text. Rule and derivation loaders read at most 1 MiB plus one byte. | `RuleDiagnostics.test.tsx`; bounded-reader and oversized-file tests in `rules.rs`. |
| Reject the superseded `[[rule]]` format and arbitrary `data-*` output. | The loader accepts declared `[[style]]` entries and closed typed token names only. | `rules::tests::old_rule_section_is_rejected_without_loading_legacy_attributes`. |

## Remaining renderer work

The editor applies typed block styles. List, table, and tree row renderers and graph canvas nodes still need to consume the shared token mapping. The renderer work remains in its W1 and W6 slices; this audit does not mark it complete.

W5 migration flows are also not implemented. Re-evaluation after a migration completes remains an integration check for that workstream.

## Verification

- `CARGO_NET_OFFLINE=true node tools/work.mjs check` passed: 405 Rust tests,
  clean Clippy, current types and host bindings, and 396 UI tests. The Rust suite
  includes the Appendix A cache oracle.
- `cargo fmt --all` and `git diff --check` passed.
- `sh tools/graph-refresh.sh` refreshed the local graph: 6,466 nodes,
  16,721 edges, 260 communities, and zero model tokens.
