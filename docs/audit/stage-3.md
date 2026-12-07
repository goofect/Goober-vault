# Stage 3 audit — Typed queries, formulas, and relations

Spec source: `/Users/goofect/Downloads/implementation-roadmap-3.md`, §§1–6,
§10, D1–D44, and Appendices A–B. The in-repo roadmap is not the source for
this audit and remains untouched by this work.

This audit starts from the Stage 3 work already present in the working tree.
That work remains uncommitted and is being carried forward.

| Roadmap requirement | Where it lives in the code (or “missing”) | Status | Planned change |
| --- | --- | --- | --- |
| Bounded expression grammar: literals, named metrics, property references, arithmetic, comparisons, booleans, `min`, `max`, `coalesce`, lazy `if`, `today`, and `days_between` (D3, D21). | `crates/core/src/formula.rs::{lex,Parser,FormulaProgram,EvalState}` | drifted | Keep the parser and current limits; complete type/arity checks and add section 10 cases for every supported operator, null/type errors, division by zero, dates, and lazy branches. |
| Collection filters for structural children, relational children, and tasks; closure collections `ancestors`, `descendants`, and `related`; `any`, `all`, and `is_empty`; no partial result above the per-cell scan cap (D14). | `formula.rs::Expr::Count` and `EvalState::eval` support only `count`; `IndexReader::formula_data` loads only direct structural children, one hard-coded mirrored relation, and tasks | drifted | Add closure-aware collections and generic quantifiers, bound every collection scan, preserve null propagation and the 10,000-candidate per-cell diagnostic, and test each scope and limit. See Questions for the conflict between `relational_children` and D25. |
| Metrics: backlinks excluding self, incoming relation count, structural/relational/task counts, task progress, and warning-or-worse `diagnostic_count`; empty task rollup is info. | `formula.rs::metric_value`; `index.rs::{backlink_metrics,relation_metrics,formula_data}` | drifted | Keep correct backlink and task behavior; add diagnostic counting and implement relation metrics from declared predicates and their closure. Remove hard-coded user predicate/property assumptions. |
| Recursive formula closure, keyed by `(entity_id, property_key)`; block rollups may read same-key child values without false cycle reports. | `formula.rs::EvalState::property`, `stack`, and index candidate builders | drifted | Preserve the current cycle stack, extend it through collection/derived evaluation, and add same-key child, indirect-cycle, rule-cycle, and related-entity regression cases. |
| Declared predicates in `.notes-app/predicates.json`: inverse, symmetric, bounded transitive closure, acyclic, cardinality, domain/range by schema ID, and undeclared links retained as ordinary relations (D26). | `index.rs::relation_metrics` currently infers links from schema `relation`/`mirror` columns; no predicate registry or relation validation exists | missing | Load/validate predicate declarations, build authored and virtual edges, apply inverse/symmetry/closure and schema-ID constraints, and emit non-blocking diagnostics with source spans. |
| Dual-axis inheritance: structural first, then declared `inherits` predicates, with same-distance conflicts and axis/source metadata (D27). | `metadata.rs::resolve_effective_properties` implements structural inheritance only | missing | Defer because D27 is proposed; do not add code. Keep this in Questions. |
| Relation mirrors and virtual inverse properties; reciprocal Markdown is written only by an explicit edit. | `index.rs::{relation_metrics,add_virtual_children_property}` special-cases `parent`/`children` | drifted | Replace special cases with declared predicate inverse/mirror metadata; keep projected edges read-only and route explicit edits through the revision-checked patcher. |
| Derivation rules in `.notes-app/rules/*.toml`: read-only virtual values, authored value wins, conflicting rules diagnose, two relation hops maximum, dependency cycles disable only involved rules (D29). | No rule loader or derivation evaluator; formula fields in `field_rules` are the only computed values | missing | Load declared derivation rules, evaluate with the bounded grammar and dependency graph, return source/diagnostics, and add no Markdown writes. |
| Saved view specs in `.notes-app/views/*.json` compile to typed query inputs; generic kinds, source, fields, sorting/grouping and rules; write-backs use revision-checked patching (D30). | `query.rs` and `IndexReader::query` provide ad hoc typed filters/pages; no saved-view loader or write-back operation | missing | Add validated saved-view loading and execution over typed filters/formula IDs; implement `on_drop`/`on_connect` actions through the existing revision-checked patch path. Leave panel/layout rendering to later workstreams. |
| Typed query requests, pages and row deltas; formula IDs cross Host, never raw SQL or formula source. | `crates/core/src/query.rs`; `VaultSession::{query,query_subscribe,query_unsubscribe}`; Tauri Host and generated query types | ok | Preserve typed Host boundaries and publication-ordered deltas; adapt only for generic view/predicate results and regenerate bindings after Rust API changes. |
| Query source/filter semantics and pagination; queries stream and are not capped by the per-cell scan limit (D14). | `IndexReader::query` pages by path/ID and evaluates filters in Rust | drifted | Keep streaming pages; add validated expression/schema/folder/tag sources for saved views, correct cursor behavior for filtered pages, and test that only per-cell formula scans use the 10,000-row cap. |
| Schema link disambiguation ranks by declared `disambiguate_by`; Markdown's normal target resolution does not change (D36). | `IndexReader::suggest_links` ranks by name/alias only; no schema policy or current-note context | missing | Add declaration-driven completion ranking and alias-collision diagnostics. Leave `Vault::resolve_link` and existing links unchanged; test equal-policy and no-policy cases. |
| Link promotion converts links only inside declared matching scopes to read-only edges, records origin/block/span, merges authored duplicates, and never rewrites prose (D39). | Markdown links are indexed in `links`; no scope selectors or promoted edge representation exists | missing | Add predicate-scoped selectors over inherited properties or heading names; project provenance-bearing promoted edges, include them in relation checks/metrics, and test excluded embeds/code/out-of-scope links and duplicate origins. |
| D42 caches: `block_ancestry`, `effective_properties`, relation closure, and promoted edges are maintained transactionally; FTS5 is real; Appendix A views remain test oracles. | `index.rs` has Appendix A reference views and FTS5; it has no cache tables or view-equality regression harness | drifted | Use Stage 2 results to add ancestry and effective-property caches first; keep the views and add full plus incremental equality tests. Add relation/promotion caches when those semantics exist, then compare each to its reference view. Benchmark results are in `docs/spikes/index-cache-benchmark.md`. |
| Appendix A regression fixture: inheritance, conflicts, union, rollups, link metrics, alias move resolution, cycle guard. | Coverage is scattered through `index.rs` tests; no named Appendix A harness or common fixture exists | drifted | Consolidate/reference a deterministic fixture and assert its expected view rows. Keep it green as cache tables are added. |
| Section 10 formula, relation, views, promotion, link-ranking, and generated-binding tests. | Existing coverage: basic formula arithmetic/`if`/`count`, date delta, formula cycle, query paging, schema formula values, task/backlink counts, and query subscription removal in `formula.rs`, `index.rs`, `session.rs`; most requested cases are absent | drifted | Add missing tests alongside each implementation row, including full and incremental cache equality and Host binding freshness. |
| D25: no hard-coded user note/property/predicate/view/panel/layout names. | Hard-coded relation names `parent` and `children` in `index.rs`; built-in formula metrics are named by §6; Stage 3 test fixtures also use book/status/author examples | drifted | Remove named relation/property behavior from runtime code; use `.notes-app/` declarations and generic primitives. Keep only grammar-defined metrics and the closed Obsidian interop keys. Replace book-specific fixtures with neutral schema-local examples where practical. |

## Questions

- D27 explicitly marks the second inheritance axis proposed. It is deferred and
  remains unimplemented.
- §6 defines `relational_children` as notes whose `parent` relation points to a
  note, while D25 forbids core code from naming a predicate. The formula metric
  cannot be implemented without choosing how that collection maps to declared
  predicates. This audit leaves it open and continues with structural/task
  collections, generic predicate closure, and unrelated Stage 3 work.
- §6 lists `diagnostic_count` in the metrics paragraph and uses it in guards,
  but omits it from the grammar's named-metrics list. Treat it as required from
  the explicit metrics paragraph; record the omission for roadmap correction.
- Section 6.1 calls `mirror` shorthand for an inverse but does not define how a
  schema's `mirror` value selects a predicate declaration. Keep this in Questions
  until the rule for mapping a field annotation to a predicate is explicit.
- Section 6.3 specifies saved-view fields and write-back intent, but does not
  define a Host CRUD surface or how `on_connect` chooses a value when several
  predicates are offered. Implement read/list/run and a revision-checked
  write-back helper; leave interactive selection to the later workspace UI.
- The roadmap's selector examples still use exact `type` matching. Per the
  user's clarification, Stage 2 uses schema-local selector arrays and the
  closed interop keys `tags`, `aliases`, and `cssclasses`; the roadmap remains
  unchanged as requested.

## Stage summary

- **Already correct:** typed query data shapes and Host separation, bounded
  expression parsing, initial query paging/subscriptions, backlink self-exclusion,
  and Stage 2 benchmark fixture/report.
- **Change in this stage:** address the drift and missing rows in the table above
  while keeping the existing Stage 3 work intact.
- **Deferred:** D27 dual-axis inheritance; the `relational_children` mapping is
  blocked on the D25 conflict recorded above. Later-stage panel rendering,
  themes, CodeMirror sessions, live mirrors, graph, and canvas are outside scope.
- **Verification:** pending Stage 3 implementation.
