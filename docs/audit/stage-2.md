# Stage 2 audit — Metadata and revision-checked editing

Scope: roadmap §5 and decisions D10–D13, D18–D19, D25, D28, D31–D37,
D41, D43, D46, D52–D54, D62, D70, D74, and D75. Sections 5.8–5.9 are after
Milestone 1; by D75, user migrations belong to W5 and constructors to W1, not
Stage 2 closeout.

| Requirement | Status | Code | Test or measurement |
| --- | --- | --- | --- |
| Extract frontmatter, line and span properties into typed scoped values with byte spans; attach heading property paragraphs as specified (D11). | done | `crates/core/src/metadata.rs`, `crates/core/src/index.rs` | `metadata::tests::extracts_typed_values_and_flags_duplicate_scope_keys`; `stage2_edits::adding_a_heading_property_keeps_spacing_and_existing_properties_attached` |
| Resolve block/file inheritance, merge rules, duplicate conflicts, and `!unset`; keep the deferred second inheritance axis ignored and diagnosed (D12, D27, D28, D54). | done | `crates/core/src/metadata.rs`, `crates/core/src/predicates.rs` | `metadata::tests::merge_strategies_and_unset_resolve_structural_scopes_without_mutation`; `seed_defaults_are_lowest_precedence_and_empty_or_null_are_not_unset`; `D27` defer diagnostics covered by predicate tests |
| Resolve schema selectors, operators, normalized text, nested tags, deterministic specificity, `extends`, cycle handling, conflict diagnostics, and shared ancestors (D10, D32, D59). | done | `crates/core/src/metadata.rs`, `crates/core/src/index.rs` | `property_match_selectors_support_operators_composition_and_no_default_match`; `match_selectors_support_all_normalized_text_nested_tags_and_specificity`; `schema_extends_orders_overrides_deduplicates_ancestors_and_reports_cycles`; index schema-match/cache oracle tests |
| Validate typed fields, required values, ranges, enums, storage authority, and non-blocking schema diagnostics. | done | `crates/core/src/metadata.rs`, `crates/core/src/index.rs` | `metadata::tests::schema_match_precedence_and_validation_are_stable`; `session::tests::schema_validation_diagnostics_do_not_block_revision_checked_saves` |
| Evaluate `exactly_one_of`, `mutually_exclusive`, `disjoint_with`, and `requires_if`; parse object-form transitions; evaluate guards in inspector context and expose `require_input` (D33, D74). | partial | `crates/core/src/metadata.rs`, `crates/core/src/index.rs`, `app/src/features/editor/PropertyInspector.tsx` | `metadata::tests::requires_if_shapes_evaluate_conditions_and_transitions_accept_object_form`; `shape_and_transition_expression_errors_are_reported_once_on_the_schema`; `index::tests::requires_if_shapes_read_relation_collections_and_nearest`; `index::tests::shape_conditions_exclude_shape_diagnostics_but_formula_counts_include_them`; `index::tests::property_inspector_exposes_transition_guards_and_required_inputs`; `session::tests::schema_validation_diagnostics_do_not_block_revision_checked_saves`. Indexing now evaluates `requires_if` with Stage 3 metrics, collections, derived values, and `nearest` after relation caches refresh. D74 excludes shape diagnostics through nested evaluation of a shape condition, while views, ordinary formulas, and guards still count them. The UI does not yet combine `require_input` fields into one revision-checked patch (W1/W5). |
| Apply seed defaults only as effective values, respect `!unset`, and never write defaults during indexing (D34). | done | `crates/core/src/metadata.rs`, `crates/core/src/index.rs` | `metadata::tests::seed_defaults_are_lowest_precedence_and_empty_or_null_are_not_unset`; `index::tests::property_inspector_returns_schema_fields_scopes_and_seed_defaults` |
| Present typed property controls, inherited/derived tiers, source and scope breadcrumb, and optional fields through a schema-driven inspector (D43). | partial | `crates/core/src/metadata.rs`, `app/src/features/editor/PropertyInspector.tsx` | Core field/value/source data is covered by inspector tests; frontend tests cover declared fields, the add-property picker, and inherited groups opening at five rows and collapsing above five. Specialized rating, list, and link[] controls, override-here actions, and full workspace scope navigation remain W1 work. |
| Keep one immutable-per-revision UTF-16/UTF-8 map; preserve mixed endings and BOM; reject invalid UTF-8 and unsafe boundaries; only normalize endings on explicit action (D13, D41). | done | `crates/core/src/source_offset.rs`, `crates/core/src/live.rs`, `app/src/features/editor/Editor.tsx` | all offset, BOM, invalid UTF-8, mixed-ending, CRLF-boundary, and later-revision tests in `source_offset.rs`; `live::tests` randomized Unicode/mixed-ending transactions |
| Patch only target bytes through the Rust patch path; reject stale revisions; preserve YAML formatting and never patch under unsaved editor text (D22, D46). | done | `crates/core/src/metadata.rs`, `crates/core/src/session.rs`, `crates/core/tests/stage2_edits.rs` | `frontmatter_span_patching_preserves_the_d46_lossless_yaml_corpus`; `stage2_edits` task-toggle, heading, and block-move cases; `metadata::tests::patch_changes_only_the_yaml_value_and_rejects_stale_revision`; session save and edit tests |
| Keep generated IDs out of Markdown; make a block portable with deterministic collision-safe anchors and recover the commit boundary (D4, D18). | done | `crates/core/src/metadata.rs`, `crates/core/src/catalog.rs`, `crates/core/src/block_ops.rs` | `block_ops::tests::move_makes_generated_block_portable_with_deterministic_anchor`; `index::tests::indexing_recovers_a_portable_anchor_saved_before_catalog_aliasing`; anchor placement tests in `stage2_edits.rs` |
| Move blocks using a journal, destination commit, revision checks, referrer rewrites, identity transition, and restart recovery; never auto-heal external moves (D19). | done | `crates/core/src/block_ops.rs`, `crates/core/src/session.rs` | block move tests cover stale referrers, crash resume, changed referrers, destination, alias resolution, and post-commit sweep; `session::tests::external_note_move_keeps_values_orphaned_until_unique_relink_confirmation` |
| Keep scope separate from placement; journal app/Markdown/scope moves, verify the destination, refuse occupied destinations, preserve interrupted copies, and use the same path for promote/demote (D32, D52, D62). | done | `crates/core/src/session.rs`, `crates/core/src/catalog.rs` | `promote_and_demote_use_the_shared_journaled_move_path`; `general_property_move_changes_note_scope_and_storage_safely`; `app_property_move_changes_scope_without_touching_markdown`; `property_move_rejects_an_occupied_destination_without_writing`; `interrupted_property_move_is_reported_and_retry_retires_source` |
| Track task-status declarations, fallback, reload, undeclared characters, stable task identity, and rollups (D15, D53). | done | `crates/core/src/metadata.rs`, `crates/core/src/index.rs`, `crates/core/src/session.rs` | `stage2_edits::task_toggle_uses_the_declared_complete_character`; `index::tests::declared_task_statuses_drive_rollups_diagnostics_and_reload`; `task_status_changes_do_not_change_block_identity` |
| Build Make portable and block move support with parser-derived spans and the Comrak parser; do not let editor parsing own core structure. | done | `crates/core/src/markdown.rs`, `crates/core/src/block_ops.rs`, `crates/core/src/index.rs` | `block_ops` and `stage2_edits` tests; parser/syntax parity suite `crates/core/tests/syntax_spec.rs` |
| Implement migrations dry-run-first and journaled, and constructors that never overwrite or leave the vault (D35, D37; §§5.8–5.9). | missing | no migration runner or constructor execution path is present | D75 schedules user migrations for W5 and constructors for W1; neither is Stage 2 closeout |
| Use neutral fixtures and keep app-defined types, properties, predicates, schemas, and layouts out of core code (D25). | done | `crates/core/src/metadata.rs`, `crates/core/src/index.rs`, `app/src/features/editor/PropertyInspector.test.tsx` | tests use neutral names such as `item`, `field_status`, `Alpha`, and `Bravo`; repository-wide hardcoding review is scheduled in Part 3 |

## Resolved decisions and remaining work

- D70 settles cross-scope placement: a declaration gets a non-blocking
  diagnostic, an unrepresentable write is refused, and existing text is left
  untouched. Coverage: `metadata::tests::schema_validation_reports_markdown_placements_that_do_not_fit_the_scope` and
  `session::tests::structured_property_writes_refuse_unrepresentable_placements_without_touching_text`.
- D74 settles shape diagnostic counting; the test above checks that a shape
  condition excludes its own shape diagnostics while formulas retain them.
- D75 schedules migrations to W5 and constructors to W1. Neither belongs to
  Stage 2 closeout; both remain not implemented here.
- The remaining inspector controls and combined transition input patch are UI
  work in W1/W5; no diagnostic blocks a save.

## Check results

- `cargo fmt --all -- --check`: passed after the latest Rust changes.
- `node tools/work.mjs check`: passed after commit `b047d74` (286 Rust tests),
  including 8 Stage 2 edit tests, workspace integrations, Host bindings, and
  doc tests. The Appendix A oracle also passed.
- Workspace clippy with warnings denied, frontend typecheck, native WASM tests,
  the WASM runtime test, and 209 UI tests across 23 files passed.
