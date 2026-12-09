# Stage 2 audit — Metadata and revision-checked editing

Spec: `docs/implementation-roadmap.md`, §5, §10, Appendix A, and D4,
D10–D13, D15, D18–D19, D25, D28, D32–D37, D41–D43, D46, and D52–D54.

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
| Shapes and transitions create non-blocking diagnostics and never block saves (D33). | `SchemaRegistry::validate`; indexed `metadata_diagnostics`; save test | partial; deferred | Direct shape constraints and transition-state diagnostics are non-blocking. `requires_if`, transition guards, and `require_input` patch collection are not implemented; defer them pending the declared guard/control flow contract. |
| Inspector controls derive from schema fields, direct values precede collapsed inherited/computed values with source pills, one add control, and scope breadcrumb (D43). | `app/src/features/editor/PropertyInspector.tsx`; `IndexReader::property_inspector`; component tests | partial | Inherited/computed groups open through five rows and start collapsed above five; `PropertyInspector.test.tsx` covers one, five, and six rows. The add-property picker is present and tested. Specialized rating, list, and link[] controls and an override-here action remain W1 work. |
| Property writes are revision checked, lossless, and validation never blocks saves. | `metadata::patch_property`; `VaultSession::patch_property`; editor `noteSaveEdits`; session and source-offset tests | ok | Preserve exact-revision writes, byte spans, and diagnostics-only validation. |
| Task completion defaults to `x`/`X`, while status mapping and exclusion from the rollup denominator are configurable (D15, D53). | `metadata.rs::TaskStatusMap`; `index.rs` task rollups and inspector response; `session.rs::toggle_task`; tests `declared_task_statuses_drive_rollups_diagnostics_and_reload` and `task_toggle_uses_the_declared_complete_character` | partial; deferred | Core reads `.notes-app/tasks.json`, reloads changes, applies open/complete/excluded counts, reports undeclared characters, and toggles to the declared complete character. The Live Preview checkbox still writes `x`/space directly and there is no custom status picker; defer that UI work. |
| `SourceOffsetMap` is immutable per revision; preserve BOM and untouched LF/CRLF/CR; inserted breaks use dominant ending; invalid UTF-8 stays read-only; normalization is explicit only (D13, D41). | `crates/core/src/source_offset.rs`; explicit normalization command; `EditorSession` transaction queue | ok | Keep one new map per transaction revision; never normalize automatically. |
| Property/task patches preserve unrelated YAML, prose, spacing, comments, blank lines, and reject stale revisions. | `metadata.rs::patch_source`, `toggle_task`, source-span patcher; property and Stage 2 edit tests | ok | Keep source-span editing; D46 corpus is now a regression test. |
| Deterministic portable anchors use the block fingerprint, resolve collisions, follow block-kind placement, reject headings, and recover an interrupted catalog alias (5.6, D4, D18). | `metadata.rs::{portable_anchor,unique_portable_anchor,make_block_portable,recover_portable_identities}`; `block_ops.rs::plan_block_move`; anchor placement, revision, collision, and recovery tests | partial; embed UI deferred | The core make-portable command and move path create or reuse portable anchors; headings remain path-addressed. No editor insertion flow makes a target portable before inserting a cross-note embed, so that UI behavior remains deferred. |
| Cross-note block moves plan the destination and referrers, revision-check writes, journal the commit sequence, rewrite links, update identity, and resume after interruption (5.7, D19). | `crates/core/src/block_ops.rs`; `VaultSession::{plan_block_move,commit_block_move,resume_block_move}`; Tauri block-move commands; block-move recovery and referrer tests | partial; move UI deferred | The core protocol and Host commands are present, including recovery and a follow-up referrer sweep. The editor has no drag or “Move block to…” flow; defer that UI. |
| Migrations are dry-run first, journaled, revision-checked per file, resumable, and recorded once as `migration.apply` (5.8, D35). | `.notes-app/migrations/` is watched and backed up; there is no migration planner, executor, or `notes migrate` command | deferred (planned after Milestone 1) | Implement the declared migration runner only when that later milestone is scheduled. |
| Constructors create or insert from declarative templates, stay inside the vault, never overwrite, and seed defaults only during construction (5.9, D34, D37). | Schema seed defaults are implemented; no constructor parser, resolver, or create/insert command exists | deferred (planned after Milestone 1) | Build constructors in the later milestone; preserve the path and overwrite constraints in §5.9. |
| D46 frontmatter corpus: no-op and value changes preserve comments, quoting, flow style, order, aliases, and custom tags without a YAML writer. | `metadata::tests::frontmatter_span_patching_preserves_the_d46_lossless_yaml_corpus` | ok | Keep `yaml-rust2` read-only and the span patcher as writer. |
| D42 benchmark uses 50k, 500k, and multi-million-row fixtures, checks filter placement, and compares Appendix A views with candidate full and incremental cache work before Stage 3 cache selection. | `crates/core/tests/index_cache_bench.rs` (explicit release benchmark); results in `docs/spikes/index-cache-benchmark.md` | ok | Use the measurements to choose Stage 3 caches; do not build cache tables before reporting the results. |
| D25: core does not hardcode user note/property/predicate/view/panel/layout names; schema and rule declarations live in `.notes-app/`. | Schema and predicate names come from declarations; formulas use only the grammar’s fixed metrics; `tags` and `aliases` are Obsidian interop keys. Stage 3 audit records the repo-wide generic-fixture sweep. | ok | Keep names in declarations or generic primitives; do not add built-in workspace modes. |
| Replace Obsidian-types-driven property editing with the schema inspector without losing raw YAML access. | Former `PropertiesWidget` and `.obsidian/types.json` controls in `blocks.ts`/`obsidian.rs`; current `PropertyInspector.tsx`, read-only frontmatter widget, and Edit YAML action | obsolete | Old type-specific facets and the extra free-form add control were removed. Schema inspector is the sole Add property control; raw YAML editing remains. |

## Clarification

The user selected schema-local `x-notes.match` arrays: property selectors use
`equals`, `in`, `contains`, or `exists`; tag and folder selectors are separate
classes. Property selectors precede tag, then folder, with schema-ID tie breaks.
There is no vault-wide selector key. `tags` and `aliases` are the only closed
Obsidian interop exception. The supplied roadmap still uses older
“type > tag > folder” wording; it remains unchanged as requested.

## Questions

- §5.1 gives file-scope `frontmatter` and block-scope `inline` defaults, but does
  not define where a block-scoped field with explicit `placement: frontmatter`
  should be stored, or where a file-scoped `placement: inline` value attaches.
- App properties on a file still use its vault-relative path as catalog entity
  ID; D52 specifies note identity, so note-scoped app values need the deferred
  entity-ID and relink work below.
- The make-portable command and journaled move protocol are available through
  core/Host, but the editor has no embed-anchor insertion or block-move UI.
- Migrations and constructors are explicitly scheduled after Milestone 1 in
  §§5.8–5.9; neither has an execution path yet and both remain deferred.
- The D53 data path is implemented. The Live Preview checkbox and custom task
  status picker remain deferred UI work.
- D27 dual-axis inheritance is marked proposed. It remains unimplemented; Stage
  3 uses structural inheritance unless the roadmap changes.
- Expression-guarded shapes, transition guards, and `require_input` patch
  collection remain deferred; direct shapes and transition-state validation
  report non-blocking diagnostics.

## Stage summary

- **Already correct:** typed extraction, structural scopes, duplicate handling,
  immutable offset maps, and explicit line-ending normalization.
- **Changed:** schema selectors/composition/merges/defaults/diagnostics, the
  schema-driven inspector, promotion/demotion, lossless revision-checked editor
  transactions, scalar/link schema typing, D46 regression coverage, and the D42
  benchmark were added. The
  old Obsidian `types.json`-driven UI controls were removed while raw YAML edit
  access was retained.
- **Deferred:** cross-scope placement rules; embed-anchor and block-move UI;
  D33 expression guards and batched inputs; the custom task-status UI; D35
  migrations; D37 constructors; D52 note identity/relink and move-value journal;
  and D27 because it is proposed. See the final recheck below.
- **Earlier verification (historical):** the previous workspace run, Host
  binding checks, and D42 release benchmark passed. The release startup budget
  exceeded its 1,000 ms target by 7–33 ms in that earlier run; the threshold
  was left unchanged. Final checks for this task are recorded below.

## Final recheck against the in-repo roadmap (D52–D54, D59)

| Requirement | Current implementation and evidence | Status |
| --- | --- | --- |
| D52 scope/placement separation and app values attached to stable note and block entity IDs; in-app identity transitions and confirmed external relinks. | Block identity exists; app values at file scope still use the vault-relative path. No note entity ID, transition, or note-value relink flow is present. | deferred: note identity and relink support |
| D52 moves are revision checked, journaled, verify the indexed destination, resume after interruption, and reject occupied destinations. | Existing promote/demote paths do not implement the full two-step move journal or resume contract. | deferred: general move-value protocol |
| D53 status declaration, fallback, reload, rollups, undeclared status diagnostic, and inspector data. | `TaskStatusMap`, `task_statuses` inspector response, watcher, and core integration tests cover the data path. UI status selection remains as described above. | partial; UI deferred |
| D54/D27 loads and ignores the second axis with diagnostics, reserves `axis`, and keeps structural inheritance first. | `EffectiveProperty.axis`; info diagnostics for `inherit_from` and `inherits`; D27 remains proposed. | implemented; second axis deferred by D27 |
| D59 selector forms, nested tag matches, NFC/trimmed property text, and deterministic class-specific specificity. | `MatchSelector`; selector resolution and tests `match_selectors_support_all_normalized_text_nested_tags_and_specificity`, `property_match_selectors_support_operators_composition_and_no_default_match`, and `schema_selector_ties...`. | implemented |

### Open and deferred Stage 2 requirements

- Explicit placement that crosses a file/block scope has no settled destination
  rule; keep that case open.
- D33 `requires_if`, expression transition guards, and `require_input` batching
  are not implemented. Saves remain non-blocking; defer guard evaluation and
  transition controls until the UI and diagnostic contract is specified.
- The custom task-status picker and Live Preview custom-character UI remain
  deferred. Core indexing, configured completion character, stable task identity
  across status edits, and task rollups are implemented.
- D52 note identity/relink and the full move-value journal remain deferred.

## Final checks

The Stage 2 checks passed: `cargo fmt --all -- --check`,
`cargo clippy --workspace -- -D warnings`, `cargo test --workspace` (218 core
unit tests, 2 baseline tests, 8 Stage 2 edit tests, and the other workspace
suites), `cd app && npm run typecheck`, and `cd app && npm test` (94 tests).
Host bindings regenerated and passed `cargo test -p notes-app --test
host_bindings`; the Appendix A cache-oracle test passed. The D42 release
benchmark passed at 50k, 500k, and 1.5M blocks; latest local results are in
`docs/spikes/index-cache-benchmark.md`. D52/D33/task-UI deferrals are listed
above.
