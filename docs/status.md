# Status

What is built, for each requirement in [the rulebook](implementation-roadmap.md). One row per requirement, under its topic:

```markdown
| REQ-ONT-01 | verified | `undeclared_typed_links_are_relations_in_a_plain_vault` |
```

Evidence marked (CI) names tests that passed in the required checks on `main`.

The states are `verified` (built, and the named check passes), `built` (built, but the check is missing, or manual and not yet run), `not built`, and `waiting` (gated or deferred). Use `verified` only after running the check.

## STO: Storage and sync

| ID | State | Evidence |
| --- | --- | --- |
| REQ-STO-01 | built | The vault and classification tests pass (CI); refusing a network drive is checked only by the opt-in `storage_detection_platform_probe` |
| REQ-STO-02 | not built | Such a folder raises a warning (`index_sync_root_diagnostic`) and is still used |
| REQ-STO-03 | verified | `sqlite_version_policy_requires_3_54_1_or_later`, `linked_bundled_sqlite_meets_the_wal_reset_floor`, `the_bundled_sqlite_meets_the_version_rule`, `the_lockfile_has_one_sqlite_binding_at_the_required_versions` (CI) |
| REQ-STO-04 | verified | `index_and_reader_connections_use_the_safe_sqlite_profile`, `draft_store_uses_the_supported_sqlite_floor_and_safe_profile` (CI) |
| REQ-STO-05 | verified | `one_writer_takes_saves_from_many_threads_while_readers_search`, `reader_connection_cannot_write`, `parallel_indexing_matches_parsing_one_note_at_a_time` (CI) |
| REQ-STO-06 | verified | `save_completes_while_a_large_vault_index_pass_is_active` (CI) |
| REQ-STO-07 | verified | `a_rebuild_swaps_a_finished_file_in_and_clears_stale_sidecars`, `a_schema_version_mismatch_drops_the_derived_index_and_rebuilds`, `a_damaged_index_is_rebuilt`, `readers_see_the_old_index_until_a_rebuild_commits` (CI) |
| REQ-STO-08 | verified | `paths_that_differ_only_by_case_index_cleanly_and_share_a_fold` (CI) |
| REQ-STO-09 | verified | `a_read_only_vault_has_an_in_memory_index_and_writes_nothing` (CI) |
| REQ-STO-10 | verified | `a_read_only_vault_stays_current_and_refresh_rescans`, `a_read_only_vault_has_an_in_memory_index_and_writes_nothing` (CI) |
| REQ-STO-11 | verified | `save_is_compare_and_swap`, `d151_save_conflicts_when_another_writer_holds_the_note_file_lock` (CI) |
| REQ-STO-12 | verified | `token_matches_only_the_issued_bytes`, `deletion_token_matches_only_an_absent_path`, `app_saves_are_reported_as_saves_not_external_changes` (CI) |
| REQ-STO-13 | verified | `reading_an_unavailable_note_keeps_its_indexed_blocks`, `rebuilding_with_an_unavailable_note_keeps_its_effective_cache_and_block_identity`, `unavailable_source_note_does_not_become_a_relink_review` (CI) |
| REQ-STO-14 | built | Hydration workers and the download diagnostic exist; no test checks the bound |
| REQ-STO-15 | not built | No check for a 0-byte overwrite was found |
| REQ-STO-16 | verified | `layered_cloud_and_syncthing_roots_produce_a_vault_warning`, `finds_markers_known_roots_and_dropbox_configuration` (CI) |
| REQ-STO-17 | verified | `any_subset_of_artifacts_is_survivable`, `conflict_copies_are_flagged_and_left_in_place`, `conflict_copies_need_an_original_beside_them_and_case_collisions_are_flagged` (CI) |
| REQ-STO-18 | verified | `sync_settings_declare_roots_and_add_or_remove_conflict_patterns`, `sync_settings_reload_when_the_file_changes`, `remembering_the_index_folder_keeps_other_keys_and_never_replaces_a_broken_file` (CI) |
| REQ-STO-19 | built | The classification tests pass (CI); the warning is checked only by the opt-in `storage_detection_platform_probe` |
| REQ-STO-20 | verified | `import_and_export_leave_the_source_untouched`, `import_preserves_hidden_files_and_never_follows_symlinks_or_overwrites`, `a_copy_that_fails_verification_is_reported_and_not_left_behind` (CI) |
| REQ-STO-21 | verified | `obsidian_export_excludes_app_data_and_backup_verifies_manifest` (CI) |
| REQ-STO-22 | verified | `default_workspace_backup_covers_every_declared_app_data_area`, `draft_snapshot_is_off_by_default_listed_with_the_vault_and_verified`, `a_backup_that_fails_verification_is_an_error` (CI) |
| REQ-STO-23 | not built | No such warning was found |
| REQ-STO-24 | not built | The policy is not set; `SF_DATALESS` is checked before reading |

## IDN: Identity and catalog

| ID | State | Evidence |
| --- | --- | --- |
| REQ-IDN-01 | verified | `first_open_mints_an_id_and_later_opens_read_it`, `a_moved_vault_keeps_its_id_without_asking`, `a_moved_vault_reuses_its_index_and_stores` (CI) |
| REQ-IDN-02 | verified | `a_broken_identity_file_is_preserved_and_writable_identity_is_refused`, `backup_and_recreate_preserves_the_invalid_file_before_writing_a_new_id`, `a_writable_open_with_an_invalid_identity_falls_back_to_read_only_and_offers_recovery` (CI) |
| REQ-IDN-03 | verified | `portable_anchor_placement_matches_block_kinds`, `anchors_list_headings_and_block_ids` (CI) |
| REQ-IDN-04 | verified | `external_note_move_keeps_values_orphaned_until_unique_relink_confirmation`, `external_anchor_move_is_suggested_then_keeps_id_after_confirmation`, `pinned_note_identity_follows_in_app_rename_and_does_not_guess_external_moves` (CI) |
| REQ-IDN-05 | verified | `block_ids_survive_reopen_and_aliases_resolve_transitively`, `fingerprint_normalizes_line_endings_and_unicode`, `app_edits_keep_generated_ids_for_the_changed_block`, `block_identity_path_tracks_an_in_app_note_rename` (CI) |
| REQ-IDN-06 | not built | Generated IDs hold no `|`, and nothing refuses one that does |
| REQ-IDN-07 | built | `block_ids_survive_reopen_and_aliases_resolve_transitively` checks resolution, not the stored rows |
| REQ-IDN-08 | verified | `a_vault_inside_a_declared_sync_root_keeps_one_file_per_event`, `segment_writer_appends_hashed_lines_and_rolls_over_every_500_events`, `segment_writer_rolls_over_before_a_line_would_pass_one_mebibyte` (CI) |
| REQ-IDN-09 | verified | `a_device_checkpoints_after_a_thousand_events_or_sixteen_mebibytes`, `incomparable_checkpoints_merge_their_resolved_state` (CI) |
| REQ-IDN-10 | verified | `catalog_reader_stops_at_a_bad_or_unterminated_segment_line`, `sequence_gaps_hold_later_events_and_pause_local_writes_until_repaired` (CI) |
| REQ-IDN-11 | built | The catalog reader drops repeated identity history by device and sequence; no test names this |
| REQ-IDN-12 | verified | `recreated_note_at_same_path_gets_new_identity_and_keeps_old_values_for_review`, `recreated_note_is_a_review_candidate_even_when_its_content_changed` (CI) |
| REQ-IDN-13 | verified | `block_app_property_mints_identity_and_stays_with_it_after_reinsert`, `racing_block_app_property_writes_mint_once_and_conflict_on_the_second_write` (CI) |
| REQ-IDN-14 | verified | `block_identity_reviews_survive_restart_and_dismissal_tracks_candidates`, `note_identity_reviews_survive_restart_and_match_dismissed_candidate_sets` (CI) |
| REQ-IDN-15 | verified | `a_rename_finished_at_open_moves_identities_like_one_finished_in_session` (CI) |
| REQ-IDN-16 | built | `undoing_an_app_value_appends_a_restore_and_a_later_write_makes_it_stale` covers undo, not the first write |
| REQ-IDN-17 | verified | `competing_fingerprint_ids_are_not_silently_merged` (CI) |

## RET: Device retirement

| ID | State | Evidence |
| --- | --- | --- |
| REQ-RET-01 | built | `retire_device` refuses an unconfirmed call; no test names this |
| REQ-RET-02 | verified | `retired_devices_cannot_resume_with_their_old_identity`, `a_checkpoint_never_covers_what_a_retired_device_wrote_after_retirement`, `another_devices_checkpoint_does_not_make_post_retirement_events_prunable` (CI) |
| REQ-RET-03 | verified | `retiring_a_silent_device_lets_covered_events_be_pruned` (CI) |
| REQ-RET-04 | verified | `retirement_record_covered_by_checkpoint_clock_rejects_stale_checkpoint`, `checkpoint_does_not_apply_a_retirement_written_after_its_author_was_retired` (CI) |
| REQ-RET-05 | verified | `stale_checkpoint_without_known_retirement_is_rejected_and_replayed`, `loader_keeps_newest_checkpoint_that_lists_every_known_retirement`, `concurrent_retirements_keep_values_already_pruned_into_a_checkpoint` (CI) |
| REQ-RET-06 | verified | `incomparable_checkpoints_replay_block_moves_in_both_load_orders`, `incomparable_checkpoints_keep_covered_events_until_a_common_checkpoint_exists` (CI) |
| REQ-RET-07 | verified | `checkpoints_compact_state_and_wait_for_each_active_device_before_pruning`, `pruning_keeps_events_covered_by_an_incomparable_rejected_checkpoint` (CI) |
| REQ-RET-08 | verified | `a_retired_device_that_returns_reports_what_it_never_published` (CI) |
| REQ-RET-09 | verified | `retired_device_reemits_anchored_identity_and_alias_history_to_local_report`, `retired_device_aliases_reemitted_identity_to_an_existing_identity`, `retired_device_reconciles_anchored_history_after_a_note_rename` (CI) |
| REQ-RET-10 | verified | `restoring_device_state_from_a_backup_starts_a_new_device_and_retires_the_old_one` (CI) |

## PAT: Patching and moves

| ID | State | Evidence |
| --- | --- | --- |
| REQ-PAT-01 | verified | `maps_mixed_line_endings_and_preserves_untouched_bytes`, `bom_round_trips_and_normalization_is_explicit`, `rejects_offsets_inside_utf8_characters_surrogates_and_crlf` (CI) |
| REQ-PAT-02 | verified | `invalid_utf8_note_is_read_only_to_the_patch_command`, `link_slot_patch_refuses_a_non_utf8_note_without_changing_its_bytes` (CI) |
| REQ-PAT-03 | verified | `patch_preserves_bom_crlf_and_unicode_bytes`, `frontmatter_span_patching_preserves_the_d46_lossless_yaml_corpus`, `task_toggle_uses_the_declared_complete_character` (CI) |
| REQ-PAT-04 | verified | `saving_unchanged_text_does_not_touch_the_file` (CI) |
| REQ-PAT-05 | verified | `stale_revision_conflicts_exit_two_for_remove_and_task_toggle`, `racing_patch_commands_with_one_revision_produce_one_save_and_one_conflict` (CI) |
| REQ-PAT-06 | verified | `an_added_property_goes_before_the_blocks_anchor` (CI) |
| REQ-PAT-07 | verified | `portable_anchor_format_and_collision_derivation_are_stable`, `move_makes_generated_block_portable_with_deterministic_anchor` (CI) |
| REQ-PAT-08 | verified | `dismiss_before_the_commit_point_drops_only_the_journal`, `extract_recovery_rolls_forward_after_the_create_only_commit_point`, `dismiss_after_the_commit_point_keeps_both_copies_and_moves_the_identity`, `recovery_never_removes_a_block_edited_after_the_commit` (CI) |
| REQ-PAT-09 | verified | `extract_heading_to_new_note_shifts_headings_heals_links_and_keeps_block_ids`, `extracting_a_heading_makes_a_note_beside_the_source_and_leaves_an_embed` (CI) |
| REQ-PAT-10 | verified | `parses_declared_templates_without_expanding_them`, `keeps_unicode_constructor_templates_literal` (CI) |
| REQ-PAT-11 | not built | The shared syntax spec has a block `$$` case only |
| REQ-PAT-12 | waiting | The spike has not been run |

## PRP: Properties and schemas

| ID | State | Evidence |
| --- | --- | --- |
| REQ-PRP-01 | verified | `AddPropertyForm.test.tsx`, `PropertyInspector.test.tsx` |
| REQ-PRP-02 | verified | the named tests in `crates/core/src/session/tests.rs`, `DefineTypeDialog.test.tsx` |

## ONT: Ontology and relations

| ID | State | Evidence |
| --- | --- | --- |
| REQ-ONT-02 | verified | the three named tests in `crates/core/src/session/tests.rs` |
| REQ-ONT-03 | verified | `DefineRelationDialog.test.tsx`, `PropertyInspector.test.tsx` |

## VUE: Queries and views

| ID | State | Evidence |
| --- | --- | --- |

## EDT: Editor and inspector

| ID | State | Evidence |
| --- | --- | --- |

## WRK: Workbench and styling

| ID | State | Evidence |
| --- | --- | --- |
| REQ-WRK-02 | verified | `FileTree.test.tsx` (CI) |

## EXT: Extensions and CLI

| ID | State | Evidence |
| --- | --- | --- |

## COL: Canvas and collaboration

| ID | State | Evidence |
| --- | --- | --- |

## LIB: Encyclopedia Library

| ID | State | Evidence |
| --- | --- | --- |
