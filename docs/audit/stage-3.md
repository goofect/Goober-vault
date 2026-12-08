# Stage 3 audit — Formulas, relations, and saved views

Spec: `/Users/goofect/Downloads/implementation-roadmap-3.md`, §§1–6, §10,
D25–D44, and Appendices A–B. The downloaded file is authoritative. The
in-repo roadmap remains untouched.

| Roadmap requirement | Where it lives in the code (or “missing”) | Status | Planned change |
| --- | --- | --- | --- |
| Bounded expression grammar, static type checks, lazy `if`, metrics, property references, arithmetic, comparisons, booleans, and supported date/list functions (6.1, D3, D21). | `crates/core/src/formula.rs::{Parser,validate_static_types,EvalState}`; `index.rs::formula_data`; formula and typed-query tests | ok | Keep the typed parser/evaluator and cover its grammar, diagnostics, and date behavior with the section 10 cases. |
| Expression and evaluation limits: 4,096 bytes, 128 nodes, depth 16, four nested filters, and 10,000 candidates per result cell; overflow returns null with a diagnostic and never a partial count (D14). | `formula.rs` limit constants, parser, and `EvalState::eval`; quantifier/cap regression tests | ok | Keep the limits and null-with-diagnostic behavior. Query paging is separate from the per-cell scan cap. |
| Structural children, tasks, ancestors, descendants, and related collections; `count`, `any`, `all`, and `is_empty`; no partial result when a collection exceeds its cap (6.1). | `formula.rs::FormulaCollections` and `Collection`; `index.rs::formula_data` and relation closure; formula/index tests | drifted | Keep generic declared-predicate collections. `relational_children` remains unavailable because the roadmap defines it through a fixed relation while D25 forbids naming that predicate; see Questions. |
| Metrics for backlinks excluding self, incoming relations, structural and relational children, tasks, progress, and warning-or-worse diagnostics; empty task progress is null with an info diagnostic (6.1). | `formula.rs::metric_value`; `index.rs::{backlink_metrics,relation_metrics,formula_data}`; formula/index tests | drifted | Keep implemented metrics. Do not invent a mapping for `relational_child_count`; record the missing diagnostic behavior for this unavailable mapping as a Question. |
| Recursive formula closure keyed by `(entity_id, property_key)`; same-key child rollups do not create false cycles (6.1). | `formula.rs::EvalState::{property,stack}`; index candidate construction; cycle and rollup tests | ok | Keep the entity/key stack and regression coverage for direct and indirect cycles. |
| Declared predicates in `.notes-app/predicates.json`: inverse, symmetric, bounded transitive closure, acyclic, cardinality, schema-ID domain/range, and undeclared links retained as ordinary relations (6.2, D26). | `crates/core/src/predicates.rs`; `index.rs::{refresh_relation_caches,relation_metrics}`; `predicate_rules`; declared-predicate tests | ok | Keep registry validation as diagnostics, synthesize inverse declarations, and preserve edge spans. |
| Dual-axis inheritance follows structural inheritance, then declared `inherits` predicates (D27). | `metadata.rs::resolve_effective_properties` is structural only; no predicate inheritance axis | missing | Defer: D27 is explicitly proposed. Do not enable or implement it without a roadmap decision. |
| Relation mirrors and inverse properties are virtual/read-only; reciprocal Markdown is written only by an explicit revision-checked edit (6.2). | `predicates.rs::synthesize_inverse_definitions`; `index.rs::add_virtual_relation_properties`; Stage 2 patch path | ok | Keep virtual projection and explicit patching; no automatic Markdown rewrite. |
| Derivation rules in `.notes-app/rules/*.toml`: authored value wins, conflicting derivations diagnose, relation hops stay bounded, and only dependency-cycle members are disabled (6.2, D29). | `crates/core/src/derivations.rs`; `index.rs::add_derived_properties`; derivation tests | ok | Keep derived values virtual/read-only and preserve per-key cycle disabling. |
| Saved views load from `.notes-app/views/*.json`, validate typed sources/fields/sort/group rules, and writebacks use revision-checked patches (6.3, D30). | `crates/core/src/views.rs`; `session.rs::{saved_views,save_saved_view,run_saved_view,saved_view_write_back}`; Tauri commands; saved-view tests | drifted | Keep core list/read/validate/save/run and `on_drop`/`on_connect` writeback APIs. The choice UI for multiple connect targets remains outside this stage; see Questions. |
| Typed query requests/pages/rows/deltas cross Host; formula IDs are accepted, but SQL and formula source are not sent from the UI (6.3, D14). | `crates/core/src/query.rs`; `VaultSession::{query,query_subscribe,query_unsubscribe}`; `app/src-tauri/src/lib.rs`; generated `app/src/host/bindings/` | ok | Keep typed Host inputs and regenerate bindings from Rust. |
| Queries page and filter without applying the per-cell formula cap to the whole query (6.3, D14). | `index.rs::IndexReader::query`; `QueryRequest` validation; paging/filter tests | ok | Keep cursor-based pages and apply the 10,000 limit only within a single formula result. |
| Schema link disambiguation affects completion ranking only; it does not alter normal target resolution (D36). | `metadata.rs::FieldSchema::disambiguate_by`; `index.rs::suggest_links_for_note`; `Vault::resolve_link` unchanged; ranking tests | ok | Keep policy-driven ranking limited to suggestions. Alias and ambiguous bare-link cases produce diagnostics. |
| Link promotion uses declared scopes, records predicate/source/block/span, excludes embeds and code, merges duplicates logically, and never rewrites prose (6.4, D39). | `links` span columns; `index.rs::refresh_relation_caches`; relation origins and promotion tests | ok | Keep promotion read-only and derive it from indexed link spans, without rereading note bodies. |
| D42 maintains real ancestry, effective-property, relation, closure, and promoted-edge caches plus FTS5; Appendix A views remain the oracle (D42). | `index.rs` cache tables and refresh functions; Appendix A views; `ancestry_and_effective_property_caches_match_views_after_full_and_incremental_sync`; FTS prefix-scan test | ok | Keep all cache tables transactional and derived. Stage 2 benchmark results selected ancestry and effective properties first; relation caches followed when Stage 3 predicates and promotion inputs existed. |
| Appendix A regression harness stays green and compares every cache with its view after full and incremental indexing. | `index.rs::assert_query_caches_match_oracles` and full/incremental sync test | ok | Keep the view-oracle comparison for ancestry, effective properties, relation edges, promoted edges, and relation closure. |
| D25: no hardcoded user property, predicate, schema, view, panel, or layout names; only generic primitives and the closed Obsidian interop keys are permitted. | Runtime relation special cases were removed from `index.rs`; schema selectors live in each schema; `tags` and `aliases` remain the Obsidian interop keys. Test fixtures no longer use the domain examples listed below. | ok | Keep names in `.notes-app/` declarations. Retain only documented Markdown interop names and grammar-defined metrics. |

## Hardcoded-name audit

- Removed the runtime `parent`/`children` relation special cases from formula
  data, virtual properties, and relation metrics. Predicate names now come from
  schema mirrors or `.notes-app/predicates.json`; the unspecified
  `relational_children` mapping remains unavailable and is listed below.
- In `crates/core/src/index.rs` and `crates/core/src/metadata.rs`, replaced
  fixture names such as `book`, `topic`, `claim`, `ethics`, `Library/**`,
  `kind`, `score`, `rating`, `domain`, and `category` with schema-declared
  `fixture_*` keys, values, IDs, and paths. The formula and derivation fixtures
  now use generic field and relation names.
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

## Questions

- §6.1 defines `relational_children` and `relational_child_count` using a
  predicate name while D25 forbids core code from naming that predicate. The
  collection returns unavailable/null rather than guessing. Quantifier use
  reports `collection_unavailable`; the scalar metric currently returns null.
  The roadmap should specify how the relation is selected and whether the
  scalar unavailable case needs a diagnostic.
- §6.1 names `diagnostic_count` in the metric and guard text but omits it from
  the formula grammar's named-metric list. It is implemented from the explicit
  metric requirement; the grammar list should include it.
- §6.3 does not say how `on_connect` chooses among several offered predicates
  or targets. The core accepts the declared action and revision-checks the
  patch; interactive choice remains for the later view UI.
- D36 says ranking only and leaves normal resolution unchanged, but does not
  state whether a wikilink written using an alias should resolve to that alias
  target. No resolver behavior was changed.
- Alias-collision diagnostics combine candidates' `disambiguate_by` keys. The
  roadmap does not specify how to compare candidates whose schemas declare
  different policy keys.
- The Stage 2 D42 benchmark measures ancestry/effective-property views and
  candidate caches. It does not measure relation-closure or promoted-edge
  rebuild cost. Those tables are maintained and checked against Appendix A, but
  their refresh cost has not been isolated.

## Roadmap wording and gaps

- The downloaded roadmap still says “type > tag > folder” and does not state
  the closed Obsidian interop-key exception. Per the user's clarification,
  implementation uses schema-local property selectors, then tag, then folder,
  with schema-ID ties within each class. The roadmap file remains unedited as
  required.

## Stage summary

- **Already correct:** typed query paging and Host boundaries, backlink
  self-exclusion, formula cycle tracking, schema-driven inspector tiers, and the
  Stage 2 cache benchmark.
- **Changed:** completed bounded formulas and declared relations; added
  derivations, saved-view APIs and revision-checked writebacks, link ranking and
  diagnostics, read-only promotion, relation/cache tables, full/incremental
  oracle tests, and generic fixture names. Stored link spans prevent derived
  link checks from hydrating note bodies a second time.
- **Deferred:** D27 because it is proposed; relational-child mapping and the
  open questions above because the roadmap does not settle them. Stage 4 and
  later work remains out of scope.
- **Verification:** `cargo fmt --all -- --check`, `cargo test --workspace --offline`
  (186 core unit tests, 2 baseline tests, 7 Stage 2 edit tests, integration
  suites, and Host binding freshness), `cargo clippy --workspace --offline -- -D
  warnings`, `cd app && npm run typecheck`, `cd app && npm test` (85 tests),
  `cd app && npm run budget` (249,432 B gzipped entry JS; 40,292 B CSS), and
  `cargo run -p notes-app --example export_host_bindings` all passed. The
  release indexing budget failed: first open for 3,000 notes was 3,647.9 ms
  against 1,000 ms. The threshold is unchanged; cache build cost remains a
  performance issue to address.
