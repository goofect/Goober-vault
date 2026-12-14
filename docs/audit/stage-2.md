# Stage 2 audit — Metadata and revision-checked editing

Scope: roadmap §5 and decisions D10–D13, D18–D19, D25, D28, D31–D37,
D41, D43, D46, D52–D54, D62, D70, D74, D75, D82, D83, D85, D95, D121, and
D122. Sections 5.8–5.9 are after
Milestone 1; by D75, user migrations belong to W5 and constructors to W1, not
Stage 2 closeout.

### D95 transition-batch verification

Markdown transition inputs commit through one revision-checked patch. App inputs
use one `property.set` event after the catalog writer lock validates every
key's expected heads. Mixed-storage transitions name every participating field
and remain disabled. The full check and Appendix A oracle pass; D33/D95 are
complete for Stage 2.

| Requirement | Status | Code | Test or measurement |
| --- | --- | --- | --- |
| Extract frontmatter, line and span properties into typed scoped values with byte spans; attach only adjacent heading property paragraphs with zero or one blank line and no intervening block (D11, D121). | done | `crates/core/src/metadata.rs`, `crates/core/src/index.rs` | `metadata::tests::extracts_typed_values_and_flags_duplicate_scope_keys`; `metadata::tests::heading_property_paragraph_attachment_obeys_blank_and_block_boundaries` covers zero, one, and two blank lines plus intervening rule, list, and text blocks; `stage2_edits::adding_a_heading_property_keeps_spacing_and_existing_properties_attached` |
| Resolve block/file inheritance, merge rules, duplicate conflicts, and `!unset`; keep the deferred second inheritance axis ignored and diagnosed (D12, D27, D28, D54). | done | `crates/core/src/metadata.rs`, `crates/core/src/predicates.rs` | `metadata::tests::merge_strategies_and_unset_resolve_structural_scopes_without_mutation`; `seed_defaults_are_lowest_precedence_and_empty_or_null_are_not_unset`; `D27` defer diagnostics covered by predicate tests |
| Resolve schema selectors, operators, normalized text, nested tags, deterministic specificity, `extends`, cycle handling, conflict diagnostics, and shared ancestors (D10, D32, D59). | done | `crates/core/src/metadata.rs`, `crates/core/src/index.rs` | `property_match_selectors_support_operators_composition_and_no_default_match`; `match_selectors_support_all_normalized_text_nested_tags_and_specificity`; `schema_extends_orders_overrides_deduplicates_ancestors_and_reports_cycles`; index schema-match/cache oracle tests |
| Support the declared JSON Schema Draft 2020-12 subset; accept, ignore, and report unsupported keywords once (D122). | done | `crates/core/src/metadata.rs`, `crates/core/src/index.rs`, `crates/core/src/session.rs` | `session::tests::unsupported_schema_keywords_are_reported_once_as_info_on_the_schema_file` covers all listed unsupported keywords, aggregation to one schema-file info diagnostic, and continued field control generation; `session::tests::schema_const_limits_the_control_and_reports_without_blocking_save` covers `const` validation, its singleton enum control, and non-blocking saves; `metadata::tests::exclusive_numeric_bounds_reject_the_boundary_values` verifies strict exclusive bounds; `metadata::tests::string_length_bounds_count_unicode_code_points` verifies the length boundaries use Unicode code points. `node tools/work.mjs check` passed with 396 Rust tests, Clippy, typecheck, 391 UI tests, and the Appendix A cache/view oracle. `pattern` and `format` are now validated (`metadata::tests::pattern_and_format_report_values_that_do_not_match`). Remaining: `email` and `uri` input types, `title` and `description` in controls, and constraints on list items; the roadmap does not say how annotations appear. `pattern` and `format` validation: `metadata::tests::pattern_and_format_report_values_that_do_not_match`. |
| Validate typed fields, required values, ranges, enums, storage authority, and non-blocking schema diagnostics. | done | `crates/core/src/metadata.rs`, `crates/core/src/index.rs` | `metadata::tests::schema_match_precedence_and_validation_are_stable`; `session::tests::schema_validation_diagnostics_do_not_block_revision_checked_saves` |
| Evaluate `exactly_one_of`, `mutually_exclusive`, `disjoint_with`, and `requires_if`; evaluate transition guards and collect required inputs in one same-storage batch (D33, D74, D95). | done | `crates/core/src/metadata.rs`, `crates/core/src/index.rs`, `crates/core/src/catalog.rs`, `crates/core/src/session.rs`, `app/src-tauri/src/lib.rs`, `app/src/features/editor/PropertyInspector.tsx` | `metadata::tests::requires_if_shapes_evaluate_conditions_and_transitions_accept_object_form`; `index::tests::shape_conditions_exclude_shape_diagnostics_but_formula_counts_include_them`; `catalog::tests::app_property_batch_is_one_event_and_survives_checkpoint_reopen`; `catalog::tests::stale_head_on_one_app_batch_key_rejects_the_whole_event`; `PropertyInspector.test.tsx` covers one Markdown patch, one app batch with per-key heads, and named mixed-storage fields. Full `node tools/work.mjs check --budget` passed, including the Appendix A full/incremental cache/view oracle. |
| Apply seed defaults only as effective values, respect `!unset`, and never write defaults during indexing (D34). | done | `crates/core/src/metadata.rs`, `crates/core/src/index.rs` | `metadata::tests::seed_defaults_are_lowest_precedence_and_empty_or_null_are_not_unset`; `index::tests::property_inspector_returns_schema_fields_scopes_and_seed_defaults` |
| Present typed property controls, inherited/derived tiers with source and depth, override actions, scope navigation, and optional fields through a schema-driven inspector (D43). | done | `crates/core/src/metadata.rs` and `app/src/features/editor/PropertyInspector.tsx` render declared typed controls, source and depth, override actions, and scope breadcrumb navigation | `PropertyInspector.test.tsx`, `PropertyInspector.typed-controls.test.tsx`, `PropertyInspector.rating.test.tsx`, `PropertyInspector.override.test.tsx`, `PropertyInspector.scope.test.tsx`, `PropertyInspector.slots.test.tsx`, and `PropertyInspector.list-items.test.tsx` cover controls, tiers, source/depth, override, scope navigation, slots, and typed list/link items. |
| Expose declared list-item schema and scalar/list link cardinality; edit typed items, preserve untouched source, and keep unsupported schemas read-only (D82). | done | `crates/core/src/metadata.rs` parses the `items` schema and cardinality, patches one item, appends, and removes with source-span edits; `crates/core/src/index.rs` caches and returns the schema; generated Host bindings expose the patch variants; `app/src/features/editor/PropertyInspector.tsx` renders typed controls, fuzzy link selection, and "Edit in source" for unsupported schemas | Rust tests cover scalar/list cardinality, flow/block edit and removal, append, empty lists, comments, CRLF, and anchors. `app/src/features/editor/PropertyInspector.list-items.test.tsx` covers enum, number, boolean, date, text, scalar/list links, app list removal, and unsupported schemas. Full suite passes below. |
| Mount the inspector as a focus-following `record` panel in the three-panel in-code fallback (D83). | done | `app/src/features/record/RecordPanel.tsx` binds the inspector to the active note and its canonical editor session; `app/src/features/workspace/Workspace.tsx` mounts the file tree, note, and record panels; `app/src/features/editor/Editor.tsx` registers focus for each open session | `Workspace.test.tsx` mounts all three fallback panels; `RecordPanel.test.tsx` checks focus-following paths and a revision-checked edit through the normal session patch path; `registry.test.ts` checks session lookup and editor focus. Full check passed with 329 Rust and 269 UI tests. |
| Apply authored/inherited, derived, and seed-default precedence; conflicts and `!unset` stop fallback (D85). | done | `crates/core/src/metadata.rs` resolves structural authored values, conflicts, clears, and seed defaults; `crates/core/src/index.rs::add_derived_properties` applies derivations after those values and emits the hidden-value info diagnostic only when a non-conflicted authored value wins | `metadata::tests::seed_defaults_are_lowest_precedence_and_empty_or_null_are_not_unset`; `index::tests::derived_values_follow_authored_inherited_default_clear_and_conflict_precedence` covers default-to-derived, inherited authored precedence and info diagnostic, and conflict/`!unset` stopping both fallbacks. Full check passed with 329 Rust and 269 UI tests. |
| Keep one immutable-per-revision UTF-16/UTF-8 map; preserve mixed endings and BOM; reject invalid UTF-8 and unsafe boundaries; only normalize endings on explicit action (D13, D41). | done | `crates/core/src/source_offset.rs`, `crates/core/src/live.rs`, `app/src/features/editor/Editor.tsx` | all offset, BOM, invalid UTF-8, mixed-ending, CRLF-boundary, and later-revision tests in `source_offset.rs`; `live::tests` randomized Unicode/mixed-ending transactions |
| Patch only target bytes through the Rust patch path; reject stale revisions; preserve YAML formatting and never patch under unsaved editor text (D22, D46). | done | `crates/core/src/metadata.rs`, `crates/core/src/session.rs`, `crates/core/tests/stage2_edits.rs` | `frontmatter_span_patching_preserves_the_d46_lossless_yaml_corpus`; `stage2_edits` task-toggle, heading, and block-move cases; `metadata::tests::patch_changes_only_the_yaml_value_and_rejects_stale_revision`; session save and edit tests |
| Keep generated IDs out of Markdown; make a block portable with deterministic collision-safe anchors and recover the commit boundary (D4, D18). | done | `crates/core/src/metadata.rs`, `crates/core/src/catalog.rs`, `crates/core/src/block_ops.rs` | `block_ops::tests::move_makes_generated_block_portable_with_deterministic_anchor`; `index::tests::indexing_recovers_a_portable_anchor_saved_before_catalog_aliasing`; anchor placement tests in `stage2_edits.rs` |
| Move blocks using a journal, destination commit, revision checks, referrer rewrites, identity transition, and restart recovery; never auto-heal external moves (D19). | done | `crates/core/src/block_ops.rs`, `crates/core/src/session.rs` | block move tests cover stale referrers, crash resume, changed referrers, destination, alias resolution, and post-commit sweep; `session::tests::external_note_move_keeps_values_orphaned_until_unique_relink_confirmation` |
| Keep scope separate from placement; journal app/Markdown/scope moves, verify the destination, refuse occupied destinations, preserve interrupted copies, and use the same path for promote/demote (D32, D52, D62). | done | `crates/core/src/session.rs`, `crates/core/src/catalog.rs` | `promote_and_demote_use_the_shared_journaled_move_path`; `general_property_move_changes_note_scope_and_storage_safely`; `app_property_move_changes_scope_without_touching_markdown`; `property_move_rejects_an_occupied_destination_without_writing`; `interrupted_property_move_is_reported_and_retry_retires_source` |
| Track task-status declarations, fallback, reload, undeclared characters, stable task identity, and rollups (D15, D53). | done | `crates/core/src/metadata.rs`, `crates/core/src/index.rs`, `crates/core/src/session.rs` | `stage2_edits::task_toggle_uses_the_declared_complete_character`; `index::tests::declared_task_statuses_drive_rollups_diagnostics_and_reload`; `task_status_changes_do_not_change_block_identity` |
| Build Make portable and block move support with parser-derived spans and the Comrak parser; do not let editor parsing own core structure. | done | `crates/core/src/markdown.rs`, `crates/core/src/block_ops.rs`, `crates/core/src/index.rs` | `block_ops` and `stage2_edits` tests; parser/syntax parity suite `crates/core/tests/syntax_spec.rs` |
| Use neutral fixtures and keep app-defined types, properties, predicates, schemas, and layouts out of core code (D25). | done | `crates/core/src/metadata.rs`, `crates/core/src/index.rs`, `app/src/features/editor/PropertyInspector.test.tsx` | tests use neutral names such as `item`, `field_status`, `Alpha`, and `Bravo`; repository-wide hardcoding review is scheduled in Part 3 |

## Resolved decisions and remaining work

- D70 settles cross-scope placement: a declaration gets a non-blocking
  diagnostic, an unrepresentable write is refused, and existing text is left
  untouched. Coverage: `metadata::tests::schema_validation_reports_markdown_placements_that_do_not_fit_the_scope` and
  `session::tests::structured_property_writes_refuse_unrepresentable_placements_without_touching_text`.
- D74 settles shape diagnostic counting; the test above checks that a shape
  condition excludes its own shape diagnostics while formulas retain them.
- D75 schedules migrations (§5.8, D35) to W5 and constructors (§5.9, D37) to
  W1, so they are not rows of the Stage 2 table. Neither is implemented yet:
  constructors and block extraction are tracked as `missing` in `w1.md`, and
  migrations wait for the W5 audit. Every Stage 2 requirement marked `done`
  above passes; D122 was closed later (#119).
- D82's schema transport, scalar/list cardinality, typed item controls, fuzzy
  link selection, unsupported-schema read-only action, and lossless item edits
  pass their Rust and UI tests; D82 is complete for §5.3.
- D83's fallback has the file tree, note editor, and focus-following record
  panel. The record inspector sends Markdown edits through the revision-checked
  preview and active editor session path; the full check passed.
- D85 now has index-level coverage for derived values replacing seed defaults,
  inherited authored values winning with an info diagnostic, and conflicts or
  `!unset` blocking both derived and default values.
- D121's exact heading-property boundaries have a focused regression test.
- D122 has passing session regressions for unsupported-keyword diagnostics and
  `const` validation/control generation, plus metadata coverage for exclusive
  numeric bounds and Unicode code-point string lengths. Pattern validation,
  format/annotation controls, and inspector transport remain open for follow-up
  Stage 2 slices.
- The remaining inspector controls and combined transition input patch are
  complete for Stage 2; W1/W5 work is tracked separately.

## Check results

- `cargo fmt --all -- --check`: passed.
- On 2026-12-11, `node tools/work.mjs check` passed: 391 Rust tests, Clippy,
  typecheck, and 391 UI tests. The Appendix A full/incremental cache/view oracle
  passed in `index::tests::ancestry_and_effective_property_caches_match_views_after_full_and_incremental_sync`;
  Host bindings, native WASM tests, and the WASM runtime test passed as part of
  the check.
