# W3 live rule gaps

## Requirements and implementation

| Requirement | Implementation | Regression coverage |
| --- | --- | --- |
| Install the live-query listener before subscription setup completes and retain deltas until initial rows are installed. | `app/src/features/rules/queryDeltas.ts`, `app/src/features/rules/noteRuleAttributes.ts` buffer and coalesce changes while setup is pending. | `noteRuleAttributes.test.ts` subscription-race cases. |
| Style every block in a note while retaining the public 1,000-row limit for ordinary queries. | `crates/core/src/index.rs` provides a note-scoped all-pages query; `crates/core/src/session.rs` uses it for initial and live block subscriptions. | `session::tests::note_block_subscriptions_cover_every_page_and_keep_the_last_page_live` uses 1,001 blocks and checks the appended block delta. |
| Validate every rule-file `property()` reference against schema fields, indexed keys with at least one value other than `!unset`, derivation/formula outputs, and the W3 interop keys `type`, `tags`, `aliases`, `cssclasses`, `title`, and `id`. | `IndexReader::known_rule_properties`; visual and derivation registries emit one file warning per rule; morph condition references are checked by `unknown_morph_property_diagnostics`. | `index::tests::rule_property_vocabulary_uses_schema_index_derivation_and_allowed_interop_keys`; `rules::tests::unknown_rule_properties_warn_but_known_optional_properties_may_be_missing`; `rules::tests::unknown_morph_properties_are_reported_on_the_rule_file`; session tests cover file diagnostics and schema/index key refresh. |
| Treat a known key absent from one note as null without warning. | Unknown checks use the vault-wide key set; rule evaluation skips no known optional key. | Visual-rule optional-field and live key-set session regressions. |
| Re-evaluate after schema, derivation, or distinct indexed-key changes. | Query evaluation reloads schema and rule declarations and reads the current index key set. The watcher schedules a reconcile for rule, schema, and predicate declarations excluded from note indexing. | Session tests cover schema edits, indexed key additions, rule-file edits, and watcher path classification. Derivation output vocabulary is covered by the index vocabulary test. |
| Expose rule diagnostics accessibly with textual severity; cap TOML reads before loading oversized files. | `RuleDiagnostics.tsx` uses a polite live region and text labels. Visual and derivation loaders share a bounded reader that stops at limit + 1. | `RuleDiagnostics.test.tsx`; bounded-reader and oversized-file Rust tests in `rules.rs`. |

## Batching boundary

The current vault import copies files before opening the destination session, so rule
evaluation starts after the import is complete. W5's user-facing migrations are not yet
implemented; their requirement to defer W3 reevaluation until the migration completes
remains an integration check for W5. It is not marked done here.

## Checks before the latest changes

- `CARGO_NET_OFFLINE=true node tools/work.mjs check` passed: 397 Rust tests,
  clean Clippy, successful typecheck, 383 UI tests, with Appendix A in the Rust
  suite. `cargo fmt --all -- --check` and `git diff --check` passed.
- Local Graphify refresh passed after the latest code edit (6,399 nodes, 16,500
  edges, 229 communities, zero model tokens). Graphify MCP is unavailable, so no
  server reload was possible.
- W5 user-facing migrations are not implemented; migration-level deferral of
  reevaluation remains an integration check for W5.

## Latest working-tree verification — 2026-12-11

- `CARGO_NET_OFFLINE=true node tools/work.mjs check --budget` passed with 397
  Rust tests, clean Clippy, successful typecheck, 387 UI tests, and the bundle
  budget step. The Appendix A full/incremental oracle passed in the Rust suite.
  Rust formatting and `git diff --check` passed. The budget emitted its existing
  informational chunk-size warning.
- The repository refresh tool produced a fresh graph with 6,410 nodes, 16,524
  edges, and 230 communities, using zero model tokens. Queries returned the
  changed `SavedViewPanel` and `known_rule_properties` nodes. The script exited
  1 after writing the graph and printing its summary; `refresh.log` contained no
  explicit error. This result is recorded under Tooling in
  `docs/audit/open-questions.md`; no second refresh was attempted.
- No Graphify MCP tools are connected in this session, so the MCP server could
  not be reloaded. The local graph itself is queryable and current for the code
  changes.
