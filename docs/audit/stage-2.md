# Stage 2 audit — Metadata and revision-checked editing

Spec: `/Users/goofect/Downloads/implementation-roadmap-3.md`, §5, §10,
Appendix A, and D10–D13, D25, D28, D32–D34, D41–D43, and D46.

| Roadmap requirement | Where it lives in the code (or “missing”) | Status | Planned change |
| --- | --- | --- | --- |
| Typed file, heading, block, and inline-span properties, origins, exact value spans, and block-contained inline spans. | `crates/core/src/metadata.rs::extract_properties`; `crates/core/src/index.rs` property rows | ok | Keep the unified representation; regression coverage remains in `metadata::tests` and Appendix A tests. |
| File-root and nested scopes, heading property paragraphs, duplicate conflicts, and nearest structural inheritance. | `metadata.rs::resolve_effective_properties`; indexed block parent rows; metadata/index tests | ok | Keep structural inheritance. D27 dual-axis inheritance is proposed and remains deferred. |
| `override`, `union`, `intersect`, `min`, and `max`; `!unset` clears inherited/default values while empty and null remain values (D28). | `metadata.rs::resolve_effective_properties` and `merge_values`; merge/unset tests | ok | Keep all strategies and sentinel behavior; tests cover empty and null as ordinary values. |
| Schema-local selector arrays with property operators, property→tag→folder precedence, and schema-ID ties within each class (D10, D25; user clarification). | `SchemaRegistry::resolve` and `MatchSelector` in `metadata.rs`; selector tests for operators, composition, and deterministic ties | ok | Keep selectors in each schema; there is no vault-wide type key or default selector. |
| Ordered `extends`, shared-ancestor deduplication, overrides, and cycle/missing-parent diagnostics (D32). | `SchemaRegistry::compose_document`; extends tests | ok | Keep graph composition and non-blocking diagnostics. |
| Scalar and list link fields retain their declared link/list types (D26). | `parse_schema_value`; schema-link test | ok | A scalar `string` annotated `x-notes.kind: link` resolves as a link; link-valued arrays remain lists. |
| Schema storage authority, app-only declaration checks, and both-stores conflict diagnostics. | `SchemaRegistry::validate`; catalog-backed index properties; index tests | ok | Keep diagnostics-only validation and full/incremental indexing coverage. |
| Placement defaults and explicit placement; revision-checked promote/demote (D32). | Field placement is parsed in `metadata.rs`, persisted in `field_rules`, and exposed by `property_inspector`; `VaultSession::{promote_property,demote_property}` and catalog tombstones | drifted | Keep scope defaults and promotion commands. Explicit placement that disagrees with the selected scope is not applied until its behavior is specified; see Questions. |
| Seed defaults are lowest-precedence effective values, cleared by `!unset`, and never written by indexing (D34). | `FieldSchema.default`, `resolve_effective_properties`, index reader; default/unset tests | ok | Keep defaults virtual and non-persistent. |
| Shapes and transitions create non-blocking diagnostics and never block saves (D33). | `SchemaRegistry::validate`; indexed `metadata_diagnostics`; save test | drifted | Direct shape constraints, transition-state diagnostics, and type/enum/range checks are implemented. Defer `requires_if` expression evaluation to Stage 3's grammar and test each supported guard there. |
| Inspector controls derive from schema fields, direct values precede collapsed inherited/computed values with source pills, one add control, and scope breadcrumb (D43). | `app/src/features/editor/PropertyInspector.tsx`; `IndexReader::property_inspector`; component tests | ok | Keep schema-generated controls and the file/heading/block breadcrumb. |
| Property writes are revision checked, lossless, and validation never blocks saves. | `metadata::patch_property`; `VaultSession::patch_property`; editor `noteSaveEdits`; session and source-offset tests | ok | Preserve exact-revision writes, byte spans, and diagnostics-only validation. |
| Task completion defaults to `x`/`X`, while status mapping and exclusion from the rollup denominator are configurable (D15). | `crates/core/src/markdown.rs` maps `x`/`X` to complete; `crates/core/src/index.rs` stores every task with `counts=1`; no configuration reader exists | drifted | Keep the specified default; leave status remapping/exclusion open until the roadmap defines its declaration location and shape. |
| `SourceOffsetMap` is immutable per revision; preserve BOM and untouched LF/CRLF/CR; inserted breaks use dominant ending; invalid UTF-8 stays read-only; normalization is explicit only (D13, D41). | `crates/core/src/source_offset.rs`; explicit normalization command; `EditorSession` transaction queue | ok | Keep one new map per transaction revision; never normalize automatically. |
| Property/task patches preserve unrelated YAML, prose, spacing, comments, blank lines, and reject stale revisions. | `metadata.rs::patch_source`, `toggle_task`, source-span patcher; property and Stage 2 edit tests | ok | Keep source-span editing; D46 corpus is now a regression test. |
| D46 frontmatter corpus: no-op and value changes preserve comments, quoting, flow style, order, aliases, and custom tags without a YAML writer. | `metadata::tests::frontmatter_span_patching_preserves_the_d46_lossless_yaml_corpus` | ok | Keep `yaml-rust2` read-only and the span patcher as writer. |
| D42 benchmark uses 50k, 500k, and multi-million-row fixtures, checks filter placement, and compares Appendix A views with candidate full and incremental cache work before Stage 3 cache selection. | `crates/core/tests/index_cache_bench.rs` (explicit release benchmark); results in `docs/spikes/index-cache-benchmark.md` | ok | Use the measurements to choose Stage 3 caches; do not build cache tables before reporting the results. |
| D25: core does not hardcode user note/property/predicate/view/panel/layout names; schema and rule declarations live in `.notes-app/`. | Schema and predicate names come from declarations; formulas use only the grammar’s fixed metrics; `tags` and `aliases` are Obsidian interop keys. Stage 3 audit records the repo-wide generic-fixture sweep. | ok | Keep names in declarations or generic primitives; do not add built-in workspace modes. |
| Replace Obsidian-types-driven property editing with the schema inspector without losing raw YAML access. | Former `PropertiesWidget` and `.obsidian/types.json` controls in `blocks.ts`/`obsidian.rs`; current `PropertyInspector.tsx`, read-only frontmatter widget, and Edit YAML action | obsolete | Old type-specific facets and the extra free-form add control were removed. Schema inspector is the sole Add property control; raw YAML editing remains. |

## Clarification

The user selected schema-local `x-notes.match` arrays: property selectors use
`equals`, `in`, `contains`, or `exists`; tag and folder selectors are separate
classes. Property selectors precede tag, then folder, with schema-ID tie breaks.
There is no vault-wide selector key. `tags`, `aliases`, and `cssclasses` are
the closed Obsidian interop exception. The supplied roadmap still uses older
“type > tag > folder” wording; it remains unchanged as requested.

## Questions

- §5.1 gives file-scope `frontmatter` and block-scope `inline` defaults, but does
  not define where a block-scoped field with explicit `placement: frontmatter`
  should be stored, or where a file-scoped `placement: inline` value attaches.
- App properties on a file use its vault-relative path as catalog entity ID.
  The roadmap does not say whether these values follow a note rename or remain
  attached to the old path.
- D15 says task statuses can be remapped and excluded from the denominator, but
  does not say where that configuration lives or how it is represented. The
  current default recognizes `x`/`X` only and counts all tasks.
- D27 dual-axis inheritance is marked proposed. It remains unimplemented; Stage
  3 uses structural inheritance unless the roadmap changes.
- Expression-guarded shapes and transitions are now supported by the Stage 3
  bounded formula grammar; their diagnostics remain non-blocking.

## Stage summary

- **Already correct:** typed extraction, structural scopes, duplicate handling,
  immutable offset maps, and explicit line-ending normalization.
- **Changed:** schema selectors/composition/merges/defaults/diagnostics, the
  schema-driven inspector, promotion/demotion, lossless revision-checked editor
  transactions, scalar/link schema typing, D46 regression coverage, and the D42
  benchmark were added. The
  old Obsidian `types.json`-driven UI controls were removed while raw YAML edit
  access was retained.
- **Deferred:** explicit cross-scope placement until clarified; configurable
  task status mapping until D15 defines its declaration format; D27 because it
  is proposed; and file-app-property rename identity until the roadmap defines
  it. Expression-guarded shapes were implemented in Stage 3 with
  non-blocking diagnostics.
- **Verification:** `cargo test --workspace` (all tests passed; D42 multi-million
  benchmark is explicitly ignored in the default suite), `cargo clippy --workspace
  -- -D warnings`, `cargo fmt --all --check`, `npm run typecheck`, `npm test`
  (85 tests), the Host binding exporter/check, and the D42 release benchmark all
  passed. `npm run budget` passed (entry JS 249,306 bytes gzipped, CSS 40,292
  bytes). `cargo test --release -p notes-core --test budgets -- --nocapture`
  repeatedly exceeded its 1,000 ms first-open limit by 7–33 ms (1,007–1,033 ms);
  the remaining reported Rust budget measurements did not run after that
  assertion. The threshold was left unchanged.
