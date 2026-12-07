# Stage 2 audit — Metadata and revision-checked editing

Spec: `/Users/goofect/Downloads/implementation-roadmap-3.md`, §5, §10
metadata/schema and offsets/patching tests, D10–D13, D25, D28, D32–D34,
D41, D43, and D46. Existing uncommitted schema-adjacent and query work is
preserved; this audit describes the checkout before Stage 2 changes.

| Roadmap requirement | Where it lives in the code (or “missing”) | Status | Planned change |
| --- | --- | --- | --- |
| Normalize file, heading, block, and inline-span properties into typed rows with origins and exact value spans; keep inline spans within their containing block. | `crates/core/src/metadata.rs::extract_properties`, `crates/core/src/index.rs` (`properties` table, `parent_id`); Appendix A regression tests | ok | Preserve the unified representation and add any missing span/scope regression cases while extending schema handling. |
| File-root and nested block scopes; headings and list descendants; heading property paragraphs attach to their heading; duplicates conflict and block inheritance. | `crates/core/src/metadata.rs::resolve_effective_properties`; `metadata::tests` for extraction, duplicate scopes, and fingerprints | ok | Keep structural nearest-scope behavior; expand tests for nested lists, heading-only property paragraphs, and duplicate YAML keys. |
| Merge strategies `override`, `union`, `intersect`, `min`, and `max`; `!unset` clears inherited/default values, while empty and null remain values (D28). | `FieldSchema.merge` is parsed, but `resolve_effective_properties` only special-cases `union`; no `!unset` handling found | drifted | Implement each declared strategy with compatible-type diagnostics, then implement the sentinel consistently for inline and YAML values. Add tests that empty and null do not clear. |
| Schema matching order is type, then tag, then folder; deterministic tag order, folder specificity, same-key diagnostics, and required-field union (D10). | `SchemaRegistry::resolve` already orders type/tag/folder and sorts matches; it hardcodes frontmatter keys `type`, `tags`, and `tag` | drifted | Preserve and test precedence/specificity; remove hardcoded property identifiers per D25 after resolving the declaration shape listed under Questions. |
| Schema `extends` composition, ordered overrides, shared-ancestor deduplication, and cycle diagnostics (D32). | `SchemaDocument` has no parent list; `SchemaRegistry::resolve` only composes direct matching documents | missing | Add graph-based composition, preserve match order, deduplicate shared ancestors, and report cycles without preventing other schema matches. |
| Schema storage authority, app-only declaration checks, and conflict when both stores contain a field. | `FieldSchema.storage`; `SchemaRegistry::validate`; `resolve_effective_properties`; catalog-backed rows in `crates/core/src/index.rs` | ok | Keep the existing conflict behavior and add tests for both-stores and undeclared app-backed values through full and incremental indexing. |
| Placement defaults and explicit placement; promote/demote between catalog and Markdown through revision-checked writes (D32). | No `placement`, promote, or demote implementation found; existing `property_patch` only patches Markdown | missing | Add placement to schema declarations and explicit promote/demote commands that compare the Markdown revision and app-property heads before changing either store. |
| Seed defaults are lowest-precedence effective values, cleared by `!unset`, and never written by the indexer (D34). | `FieldSchema` has no default; effective properties only include authored/catalog values | missing | Add default-origin effective rows without writes; test precedence and clearing, and leave constructor-only materialization for its later roadmap stage. |
| Shapes and transitions emit non-blocking diagnostics and never block saves or revert external edits (D33). | `SchemaDocument` and `SchemaRegistry::validate` have no shape or transition declarations | missing | Parse and evaluate supported non-expression constraints in Rust; keep diagnostics indexed and non-blocking. Expression guards that need Stage 3 grammar are tracked under Questions. |
| Validation diagnostics for required/type/enum/range/storage conflicts never block a save. | `SchemaRegistry::validate` emits diagnostics during indexing; `VaultSession::save_note` and `patch_property` use revision checks | ok | Preserve diagnostics-only validation; add a test that an invalid schema value still saves and appears as a diagnostic after indexing. |
| D25: no core code names note types, property names, predicates, views, panels, or layouts; declarations live in `.notes-app/`. | `metadata.rs` hardcodes `type`/`tags`/`tag`; `obsidian.rs` hardcodes `tags`/`aliases`/`cssclasses`; `markdown.rs`, `census.rs`, `index.rs`, and the current formula code have further names (listed in Stage 1 audit) | drifted | Audit the whole repository for name-specific branches and move the names into declarations or generic primitives; keep only fallback layout/keymap defaults in code. |
| Inspector controls derive from schema fields, name no property, tier direct values before collapsed inherited/derived values with source pills, and provide one “Add property” control (D43). | No property inspector feature exists; `app/src/features/editor/blocks.ts::PropertiesWidget` renders Obsidian-type-driven controls, shows property names, and has a free-form add field plus YAML edit button | drifted | Build schema-driven controls and tiering while preserving safe YAML access; add source pills and a scope breadcrumb. Record any removed user-facing behavior here before changing it. |
| Scope breadcrumb selects file, heading path, or block scope. | No breadcrumb component or scope selection found in `app/src/features/` | missing | Add the breadcrumb to the property inspector and test selecting each scope. |
| Immutable `SourceOffsetMap` per exact revision; mixed LF/CRLF/CR preserved, inserted breaks use dominant terminator, BOM preserved, invalid UTF-8 read-only; LF normalization only by explicit action (D13, D41). | `crates/core/src/source_offset.rs::SourceOffsetMap` has private immutable fields, exact-byte map, BOM and per-line terminators; explicit `normalize_line_endings`; `note.rs` rejects invalid-UTF-8 saves and `app/src/features/editor/session.ts` makes lossy/mixed-ending notes read-only | ok | Keep maps revision-local and never mutate them; add multi-line successive-edit and no-normalization-on-open/import/save tests, including the full offset corpus. |
| Lossless property/task patches preserve comments, order, spacing, blank lines, prose, and stale-revision safety. | `metadata.rs::patch_property`, `toggle_task`, `patch_source`; tests cover scalar value edits, stale revisions, and portable anchors | drifted | Expand byte-preservation and stale-revision tests for YAML and inline properties, task status, unsafe formatting, BOM, and line-ending variants. |
| Choose a frontmatter writer by the D46 corpus; no-op and value patches preserve comments, quoting, flow style, order, anchors/aliases, custom tags. Do not use `serde_yaml` or `yaml-rust` to write. | `yaml-rust2` is used for parsing; writes use source spans in `metadata.rs`; no D46 corpus test found | drifted | Add and run the corpus against the existing source-span patcher. Keep YAML libraries read-only; use the patcher only if every case preserves unrelated bytes and tagged values. |
| D42 benchmark decides which real index caches to add before Stage 3 cache implementation. | Existing `crates/core/tests/budgets.rs` measures broad synthetic-vault indexing only; no cache comparison benchmark found | missing | Add a reproducible benchmark comparing Appendix A reference views and candidate cache maintenance for full and incremental sync; report numbers before implementing any cache table. |

## Questions

- D25 forbids naming properties in core code, while §5.2 requires a “type, then
  tag, then folder” matching order and current matching reads `type`/`tags`
  properties. What declaration shape should identify the type and tag selector
  properties without hardcoding those names? Continue with schema composition,
  merges, offsets, and lossless patching while this is unresolved.
- D27 is explicitly proposed. Dual-axis inheritance is not implemented in this
  stage; keep structural inheritance and list D27 again for Stage 3 unless the
  roadmap is confirmed.
- §5.2 says shape/transition guards use the Stage 3 expression grammar. Which
  Stage 2 diagnostics should run before that grammar exists? Implement direct
  shape constraints where they need no expressions; defer guarded transitions
  to Stage 3 and record that boundary in the Stage 3 audit.
- §5.8 and §5.9 explicitly place migrations and constructors after Milestone 1.
  Keep them deferred; their tests and Host APIs are not Stage 2 deliverables.

## Stage summary

- **Already correct:** typed property extraction, structural scopes, duplicate
  conflicts, type/tag/folder ordering, storage conflict diagnostics, explicit
  revision-checked LF normalization, and a private immutable offset map.
- **Changed:** pending Stage 2 implementation.
- **Deferred:** D27 dual-axis inheritance; expression-guarded transitions until
  Stage 3; migrations and constructors because §5.8–5.9 place them later.
