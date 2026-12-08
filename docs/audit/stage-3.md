# Stage 3 audit — Formulas, relations, and saved views

Spec: `docs/implementation-roadmap.md`, §6, §10, applicable decisions
D3, D14, D25–D30, D36, D39, D42, D55–D60, and Appendices A–B. The in-repo
roadmap is authoritative; its existing user changes are preserved and were not
edited for this task.

| Roadmap requirement | Where it lives in the code (or “missing”) | Status | Planned change |
| --- | --- | --- | --- |
| Bounded expression grammar, static type checks, lazy `if`, metrics, property references, arithmetic, comparisons, booleans, and supported date/list functions (6.1, D3, D21). | `crates/core/src/formula.rs::{Parser,validate_static_types,EvalState}`; `index.rs::formula_data`; formula and typed-query tests | ok | Keep the typed parser/evaluator and cover its grammar, diagnostics, and date behavior with the section 10 cases. |
| Expression and evaluation limits: 4,096 bytes, 128 nodes, depth 16, four nested filters, and 10,000 candidates per result cell; overflow returns null with a diagnostic and never a partial count (D14). | `formula.rs` limit constants, parser, and `EvalState::eval`; quantifier/cap regression tests | ok | Keep the limits and null-with-diagnostic behavior. Query paging is separate from the per-cell scan cap. |
| Structural children, tasks, ancestors, descendants, related, incoming, outgoing, and schema-bound relational children; `count`, `any`, `all`, and `is_empty`; no partial result when a collection exceeds its cap (6.1, D55). | `formula.rs::FormulaCollections` and `Collection`; `index.rs::formula_data`; `relational_collections_and_nearest_use_declared_predicates_and_schema_binding`; cap tests | implemented | Predicate collections are populated only from declarations; `relational_children` is bound by `x-notes.children` and is unavailable without a binding. |
| Metrics for backlinks excluding self, incoming relations, structural and relational children, tasks, progress, and warning-or-worse diagnostics; empty task progress is null with an info diagnostic (6.1, D55). | `formula.rs::metric_value`; `index.rs::{backlink_metrics,relation_metrics,formula_data}`; formula/index tests | implemented | `diagnostic_count` excludes formula and guard diagnostics; empty task progress remains null with informational severity. The index-building info state and live-query delta remain deferred. |
| Recursive formula closure keyed by `(entity_id, property_key)`; same-key child rollups do not create false cycles (6.1). | `formula.rs::EvalState::{property,stack}`; index candidate construction; cycle and rollup tests | ok | Keep the entity/key stack and regression coverage for direct and indirect cycles. |
| Declared predicates in `.notes-app/predicates.json`: inverse, symmetric, bounded transitive closure, acyclic, cardinality, schema-ID domain/range, and undeclared links retained as ordinary relations (6.2, D26). | `crates/core/src/predicates.rs`; `index.rs::{refresh_relation_caches,relation_metrics}`; `predicate_rules`; declared-predicate tests | ok | Keep registry validation as diagnostics, synthesize inverse declarations, and preserve edge spans. |
| Dual-axis inheritance follows structural inheritance, then declared `inherits` predicates (D27). | `metadata.rs::resolve_effective_properties` is structural only; no predicate inheritance axis | missing | Defer: D27 is explicitly proposed. Do not enable or implement it without a roadmap decision. |
| Relation mirrors and inverse properties are virtual/read-only; reciprocal Markdown is written only by an explicit revision-checked edit (6.2). | `predicates.rs::synthesize_inverse_definitions`; `index.rs::add_virtual_relation_properties`; Stage 2 patch path | ok | Keep virtual projection and explicit patching; no automatic Markdown rewrite. |
| Derivation rules in `.notes-app/rules/*.toml`: authored value wins, conflicting derivations diagnose, relation hops stay bounded, and only dependency-cycle members are disabled (6.2, D29). | `crates/core/src/derivations.rs`; `index.rs::add_derived_properties`; derivation tests | ok | Keep derived values virtual/read-only and preserve per-key cycle disabling. |
| Saved views load from `.notes-app/views/*.json`, validate typed sources/fields/sort/group rules, and writebacks use revision-checked patches (6.3, D30). | `crates/core/src/views.rs`; `session.rs::{saved_views,save_saved_view,run_saved_view,saved_view_write_back}`; Tauri commands; saved-view tests | partial; UI deferred | Core list/read/validate/save/run and `on_drop`/`on_connect` writeback APIs are implemented. The app-side predicate prompt and replace-confirmation UI are deferred. |
| Typed query requests/pages/rows/deltas cross Host; formula IDs are accepted, but SQL and formula source are not sent from the UI (6.3, D14). | `crates/core/src/query.rs`; `VaultSession::{query,query_subscribe,query_unsubscribe}`; `app/src-tauri/src/lib.rs`; generated `app/src/host/bindings/` | ok | Keep typed Host inputs and regenerate bindings from Rust. |
| Queries page and filter without applying the per-cell formula cap to the whole query (6.3, D14). | `index.rs::IndexReader::query`; `QueryRequest` validation; paging/filter tests | ok | Keep cursor-based pages and apply the 10,000 limit only within a single formula result. |
| Schema link disambiguation affects completion ranking only; it does not alter normal target resolution (D36). | `metadata.rs::FieldSchema::disambiguate_by`; `index.rs::suggest_links_for_note`; `Vault::resolve_link` unchanged; ranking tests | ok | Keep policy-driven ranking limited to suggestions. Alias and ambiguous bare-link cases produce diagnostics. |
| Link promotion uses declared scopes, records predicate/source/block/span, excludes embeds and code, merges duplicates logically, and never rewrites prose (6.4, D39). | `links` span columns; `index.rs::refresh_relation_caches`; relation origins and promotion tests | ok | Keep promotion read-only and derive it from indexed link spans, without rereading note bodies. |
| D42 maintains real ancestry, effective-property, relation, closure, and promoted-edge caches plus FTS5; Appendix A views remain the oracle (D42). | `index.rs` cache tables and refresh functions; Appendix A views; `ancestry_and_effective_property_caches_match_views_after_full_and_incremental_sync`; FTS prefix-scan test | ok | Keep all cache tables transactional and derived. Stage 2 benchmark results selected ancestry and effective properties first; relation caches followed when Stage 3 predicates and promotion inputs existed. |
| Appendix A regression harness stays green and compares every cache with its view after full and incremental indexing. | `index.rs::assert_query_caches_match_oracles` and full/incremental sync test | ok | Keep the view-oracle comparison for ancestry, effective properties, relation edges, promoted edges, and relation closure. |
| D25: no hardcoded user property, predicate, schema, view, panel, or layout names; only generic primitives and the closed Obsidian interop keys are permitted. | Runtime relation special cases were removed from `index.rs`; schema selectors live in each schema; `tags` and `aliases` remain the Obsidian interop keys. Test fixtures no longer use the domain examples listed below. | ok | Keep names in `.notes-app/` declarations. Retain only documented Markdown interop names and grammar-defined metrics. |

## Hardcoded-name audit

- Removed the runtime relation-name special cases from formula data, virtual
  properties, and relation metrics. Predicate names now come from
  schema mirrors or `.notes-app/predicates.json`; the unspecified
  `relational_children` mapping remains unavailable and is listed below.
- In the core and frontend tests, replaced domain examples such as `book`,
  `claim`, `ethics`, `Projects/Plan.md`, `score`, `rating`, and `category` with
  schema-declared `fixture_*` names and neutral `Group/Entry.md` paths. The
  formula and derivation fixtures use generic field and relation names.
- In `crates/core/src/session.rs`, replaced `item`/`amount` schema fixtures
  with `fixture_schema` and `fixture_field`. The property inspector, link/tag
  completion, and live preview tests in `app/src/features/editor/` now use
  generic field keys and fixture tags instead of `score` and `project`.
- Removed singular frontmatter `tag` and `alias` handling. `tags` and `aliases`
  remain the closed Obsidian interop keys; schema `tag` selectors are a selector
  class, not a note property. `cssclasses` is not consumed by this core.
- `type` remains a JSON Schema keyword or serialized discriminator, not a
  built-in note-property selector. Formula metric names are the fixed grammar
  listed in §6.1. Saved-view kinds and Markdown block/link kinds are generic
  primitives; user view names and predicate names come from `.notes-app/`.
- `Library/CloudStorage` remains only in platform-specific sync-root detection
  tests; it names a macOS filesystem location, not sample vault content.

## Questions

- D58 still needs its Stage 3 relation-cache benchmark and incremental refresh.
  The current refresh rebuilds relation caches globally; record this work as
  deferred until the benchmark measures per-edit cost, bulk import/migration,
  and writer latency at the specified depths.
- D60 `nearest` uses indexed file-level effective values. Whether remote
  derivation or virtual relation values should participate in `nearest` is not
  defined; those values are not currently included.
- D55 specifies an unavailable-value info diagnostic and live-query delta while
  an index/cache is building. The current synchronous index has no such
  formula-building state; defer that enhancement.
- D55's single compile-time diagnostic location for an unavailable name inside
  a derivation rule or saved-view source expression is not specified. Schema
  field formulas are validated against declarations; the other holders remain
  an open question.
- D56 core writes are revision checked, use the selected fixed/prompt/tree
  predicate, and route app storage to catalog events. Domain/range warning
  evaluation and presentation, the app-side prompt, and explicit replace flow
  remain deferred.
- D57's inspector diagnostic suggests the piped alias form, but there is no
  structured/apply-fix action contract yet. The alias is never used to resolve
  the bare wikilink.

## Roadmap wording and gaps

- The in-repo roadmap still says “type > tag > folder” and does not state
  the closed Obsidian interop-key exception. Per the user's clarification,
  implementation uses schema-local property selectors, then tag, then folder,
  with schema-ID ties within each class. The roadmap file remains unedited as
  required.

## Earlier stage summary (historical verification)

- **Already correct:** typed query paging and Host boundaries, backlink
  self-exclusion, formula cycle tracking, schema-driven inspector tiers, and the
  Stage 2 cache benchmark.
- **Changed:** completed bounded formulas and declared relations; added
  derivations, saved-view APIs and revision-checked writebacks, link ranking and
  diagnostics, read-only promotion, relation/cache tables, full/incremental
  oracle tests, and generic fixture names. Stored link spans prevent derived
  link checks from hydrating note bodies a second time.
- **Deferred:** D27 because it is proposed; D58 incremental relation refresh
  and its benchmark; formula-building state and live delta; remote derived or
  virtual values for D60; D56 app UI and replacement confirmation; and
  structured D57 fix actions. Stage 4 and later work remains out of scope.
- **Verification:** `cargo fmt --all -- --check`, `cargo test --workspace --offline`
  (186 core unit tests, 2 baseline tests, 7 Stage 2 edit tests, integration
  suites, and Host binding freshness), `cargo clippy --workspace --offline -- -D
  warnings`, `cd app && npm run typecheck`, `cd app && npm test` (85 tests),
  `cd app && npm run budget` (249,432 B gzipped entry JS; 40,292 B CSS), and
  `cargo run -p notes-app --example export_host_bindings` all passed. The
  release indexing budget failed: first open for 3,000 notes was 3,647.9 ms
  against 1,000 ms. The threshold is unchanged; cache build cost remains a
  performance issue to address.

## Final recheck against the in-repo roadmap (D55–D58, D60)

| Requirement | Current implementation and evidence | Status |
| --- | --- | --- |
| Incoming/outgoing collections and counts; `relational_children` bound by schema with no built-in predicate (D55). | `FormulaCollections`, `schema_bindings`, and `formula_data`; `relational_collections_and_nearest_use_declared_predicates_and_schema_binding`. | implemented |
| Unavailable predicate, missing children binding, or unknown metric is reported at schema load; affected values are null without per-cell diagnostics; a declared predicate with no edges is empty/zero (D55). | `SchemaRegistry::validate_formula_relation_names`; `unavailable_formula_names_are_reported_once_and_evaluate_silently`. Unknown-metric error handling is covered at compile and evaluation time. | implemented for schema field formulas; derivation and saved-view source reporting remains open |
| `diagnostic_count` excludes formula and transition-guard diagnostics and behaves as a metric leaf (D55). | Formula codes are filtered from note diagnostic counts; derived formula-result diagnostics are not added. `diagnostic_count_excludes_formula_diagnostics` covers a compile failure. Transition-guard evaluation is not implemented. | implemented for formulas; guard support deferred |
| Unavailable values while index/cache work is in progress return null with info severity and update through a live-query delta (D55). | The synchronous formula/index path has no building-state value or delta. | deferred |
| `nearest(predicate,key)` returns the closest file-level effective value, names same-distance conflicts, obeys predicate depth and the scan cap, and works in formulas, derivations, and view fields (D60). | Formula parser/evaluator, `populate_nearest`, derivation evaluation, and query formula fields; relation/nearest integration test covers closest value and same-depth conflict. Remote derived and virtual values are not loaded as nearest candidates. | implemented with that limitation open |
| Relation refresh changes only nodes within `max_depth`; benchmark covers full rebuild, edit depths 3/12/32, 10k-edge import/migration, and writer latency (D58). | `refresh_relation_caches` still rebuilds globally; the existing benchmark does not measure relation closure. | deferred pending relation benchmark and incremental implementation |
| `on_connect` supports fixed and prompted predicates, one-entry prompt elision, and tree default; writes at origin scope and routes app fields through catalog (D56). | `SavedViewConnect::connect_predicates`, tree defaulting, and `session::saved_view_write_back`; integration test verifies tree default and no Markdown write for app storage. Source revisions are checked; a cardinality-one replacement is refused. | core write path implemented; domain/range warning checks and prompt UI deferred |
| A cardinality-one replacement is confirmed in two steps with the old value's revision; stale confirmation conflicts (D63 detail included under D56). | Core refuses silent replacement; no `confirmation_required`/`replace_of` flow or UI exists. | deferred |
| Bare aliases never resolve; a unique unresolved alias suggests the piped form; pair collision follows both schemas' keys and names comparisons (D57). | `vault.rs::resolve_link`; `refresh_link_diagnostics`; `ambiguous_bare_links_and_duplicate_aliases_are_diagnostics`; inspector surfaces the alias suggestion. | implemented; structured apply-fix action deferred |

## Final checks

The Stage 3 checks passed: `cargo fmt --all -- --check`,
`cargo clippy --workspace -- -D warnings`, `cargo test --workspace` (218 core
unit tests and all baseline, integration, Host, and doc-test suites),
`cd app && npm run typecheck`, and `cd app && npm test` (94 tests). Host bindings
regenerated and passed the freshness test. The Appendix A Rust cache-oracle test
passed after full and incremental indexing. The D42 benchmark passed; D58's
relation-specific benchmark and incremental refresh remain deferred.

The roadmap names `work/test_schema.py`, but this repository has no `work/`
directory or such script. Appendix A cache/view behavior is covered by the Rust
oracle test `index::tests::ancestry_and_effective_property_caches_match_views_after_full_and_incremental_sync`;
whether a separate schema-validation script is still required is an open
roadmap question.
