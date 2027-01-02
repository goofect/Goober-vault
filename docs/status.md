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
| REQ-STO-01 | built | The vault and classification tests pass (CI); refusing a network drive is checked only by the opt-in `storage_detection_platform_probe`. On macOS, 2026-12-28, the probe saw a WebDAV mount as a network filesystem and refused the stores there; its vault-on-the-mount part needs the Network Volumes permission and has not run |
| REQ-STO-02 | verified | `declared_sync_root_is_reported_by_session_startup` passes: an index folder in a declared sync root is refused (CI) |
| REQ-STO-03 | verified | `sqlite_version_policy_requires_3_54_1_or_later`, `linked_bundled_sqlite_meets_the_wal_reset_floor`, `the_bundled_sqlite_meets_the_version_rule`, `the_lockfile_has_one_sqlite_binding_at_the_required_versions` (CI) |
| REQ-STO-04 | verified | `index_and_reader_connections_use_the_safe_sqlite_profile`, `draft_store_uses_the_supported_sqlite_floor_and_safe_profile` (CI) |
| REQ-STO-05 | verified | `one_writer_takes_saves_from_many_threads_while_readers_search`, `reader_connection_cannot_write`, `parallel_indexing_matches_parsing_one_note_at_a_time` (CI) |
| REQ-STO-06 | verified | `save_completes_while_a_large_vault_index_pass_is_active` (CI) |
| REQ-STO-07 | verified | `a_rebuild_swaps_a_finished_file_in_and_clears_stale_sidecars`, `a_schema_version_mismatch_drops_the_derived_index_and_rebuilds`, `a_damaged_index_is_rebuilt`, `readers_see_the_old_index_until_a_rebuild_commits` (CI) |
| REQ-STO-08 | verified | `paths_that_differ_only_by_case_index_cleanly_and_share_a_fold` (CI) |
| REQ-STO-09 | verified | `a_read_only_vault_has_an_in_memory_index_and_writes_nothing`, the folder-prompt tests in `app/src/state/vault.test.ts` (CI) |
| REQ-STO-10 | verified | `a_read_only_vault_stays_current_and_refresh_rescans`, `a_read_only_vault_has_an_in_memory_index_and_writes_nothing`, `file-tree/readOnly.test.tsx`, `NoteView.readOnly.test.tsx` (CI) |
| REQ-STO-11 | verified | `save_is_compare_and_swap`, `d151_save_conflicts_when_another_writer_holds_the_note_file_lock` (CI) |
| REQ-STO-12 | verified | `token_matches_only_the_issued_bytes`, `deletion_token_matches_only_an_absent_path`, `app_saves_are_reported_as_saves_not_external_changes`, `a_settings_file_the_app_creates_is_not_reported_as_an_outside_change` (CI) |
| REQ-STO-13 | verified | `reading_an_unavailable_note_keeps_its_indexed_blocks`, `rebuilding_with_an_unavailable_note_keeps_its_effective_cache_and_block_identity`, `unavailable_source_note_does_not_become_a_relink_review`, release gate 3 (`gate_sync_resilience`) (CI) |
| REQ-STO-14 | verified | `active_download_is_visible_as_a_diagnostic`, `hydration_worker_pool_keeps_bulk_reads_within_its_concurrency_limit` |
| REQ-STO-15 | verified | `a_note_emptied_from_outside_is_flagged_until_it_has_text_again` passes (CI) |
| REQ-STO-16 | verified | `layered_cloud_and_syncthing_roots_produce_a_vault_warning`, `finds_markers_known_roots_and_dropbox_configuration` (CI) |
| REQ-STO-17 | verified | `any_subset_of_artifacts_is_survivable`, `conflict_copies_are_flagged_and_left_in_place`, `conflict_copies_need_an_original_beside_them_and_case_collisions_are_flagged`, release gate 3 (`gate_sync_resilience`) (CI) |
| REQ-STO-18 | verified | `sync_settings_declare_roots_and_add_or_remove_conflict_patterns`, `sync_settings_reload_when_the_file_changes`, `remembering_the_index_folder_keeps_other_keys_and_never_replaces_a_broken_file` (CI) |
| REQ-STO-19 | built | The classification tests pass (CI); the warning is checked only by the opt-in `storage_detection_platform_probe`. On macOS, 2026-12-28, the probe saw a WebDAV mount as a network filesystem and refused the stores there; its vault-on-the-mount part needs the Network Volumes permission and has not run |
| REQ-STO-20 | verified | `import_and_export_leave_the_source_untouched`, `import_preserves_hidden_files_and_never_follows_symlinks_or_overwrites`, `a_copy_that_fails_verification_is_reported_and_not_left_behind` (CI) |
| REQ-STO-21 | verified | `obsidian_export_excludes_app_data_and_backup_verifies_manifest` (CI) |
| REQ-STO-22 | verified | `default_workspace_backup_covers_every_declared_app_data_area`, `draft_snapshot_is_off_by_default_listed_with_the_vault_and_verified`, `a_backup_that_fails_verification_is_an_error` (CI) |
| REQ-STO-23 | verified | `syncthing_conflict_copies_among_app_files_are_warned_about` passes (CI) |
| REQ-STO-24 | verified | `indexing_never_asks_to_download_and_opening_a_note_does`. Manual check on macOS 27.0, 2026-12-28: with a note evicted from iCloud Drive, listing, index rebuild and search left it in the cloud, and rendering that note downloaded it (CLI, the same core the app uses); the content readers refuse a download unless the note was asked for |
| REQ-STO-25 | verified | `the_index_the_app_builds_is_the_contract_schema` (CI) |
| REQ-STO-26 | verified | `a_rename_into_a_linked_folder_is_refused_and_changes_nothing`, `a_rename_out_of_a_folder_that_became_a_link_is_refused`, `undo_is_refused_when_the_old_folder_became_a_link`, `undo_is_refused_when_what_moved_is_now_behind_a_link`, `finishing_or_undoing_a_rename_never_rewrites_through_a_linked_folder` |
| REQ-STO-27 | verified | `trash_refuses_a_linked_trash_folder_and_deletes_nothing` |
| REQ-STO-28 | verified | `a_linked_app_folder_is_refused_before_anything_is_written_through_it` |
| REQ-STO-29 | verified | `a_read_only_note_opens_read_only_and_refuses_every_write`, `a_rename_leaves_links_in_a_read_only_note_and_lists_it`, `a_block_move_or_extract_from_a_read_only_note_writes_nothing`, `a_migration_skips_a_read_only_note`, `a_note_this_user_cannot_write_is_refused_although_others_can` |
| REQ-STO-30 | verified | `restore_puts_things_back_where_they_were`, `restore_never_replaces_a_file`, `restore_goes_to_the_top_when_the_old_place_is_unknown_or_unusable`, `restore_does_not_believe_a_place_outside_the_vault`, `restoring_brings_app_values_back_with_the_note`, `TrashPanel.test.tsx` (CI). Tried in the real app on Linux: undo, the sheet and the panel |

## IDN: Identity and catalog

| ID | State | Evidence |
| --- | --- | --- |
| REQ-IDN-01 | verified | `first_open_mints_an_id_and_later_opens_read_it`, `a_moved_vault_keeps_its_id_without_asking`, `a_moved_vault_reuses_its_index_and_stores` (CI) |
| REQ-IDN-02 | verified | `a_broken_identity_file_is_preserved_and_writable_identity_is_refused`, `backup_and_recreate_preserves_the_invalid_file_before_writing_a_new_id`, `a_writable_open_with_an_invalid_identity_falls_back_to_read_only_and_offers_recovery` (CI) |
| REQ-IDN-03 | verified | `portable_anchor_placement_matches_block_kinds`, `anchors_list_headings_and_block_ids` (CI) |
| REQ-IDN-04 | verified | `external_note_move_keeps_values_orphaned_until_unique_relink_confirmation`, `external_anchor_move_is_suggested_then_keeps_id_after_confirmation`, `pinned_note_identity_follows_in_app_rename_and_does_not_guess_external_moves`, `confirming_a_note_rename_restores_every_block_id`, `a_renamed_and_edited_note_is_offered_by_its_recorded_blocks`, `a_file_put_where_a_renamed_note_was_takes_nothing`, `swapped_file_names_offer_each_note_where_its_text_went`, `a_canvas_card_follows_a_confirmed_note_rename` (CI). A new file that reads exactly like the note that left its path cannot be told apart |
| REQ-IDN-05 | verified | `block_ids_survive_reopen_and_aliases_resolve_transitively`, `app_edits_keep_generated_ids_for_the_changed_block`, `block_identity_path_tracks_an_in_app_note_rename`, `ids_minted_as_device_and_counter_are_read_beside_new_ones` (CI) |
| REQ-IDN-06 | verified | `an_id_holding_a_pipe_is_refused_from_a_write_and_from_sync` (CI) |
| REQ-IDN-07 | verified | `a_chain_of_aliases_is_listed_in_one_step`, `an_alias_never_starts_from_a_temporary_handle` (CI) |
| REQ-IDN-08 | verified | `a_vault_inside_a_declared_sync_root_keeps_one_file_per_event`, `segment_writer_appends_hashed_lines_and_rolls_over_every_500_events`, `segment_writer_rolls_over_before_a_line_would_pass_one_mebibyte` (CI) |
| REQ-IDN-09 | verified | `a_device_checkpoints_after_a_thousand_events_or_sixteen_mebibytes`, `incomparable_checkpoints_merge_their_resolved_state` (CI) |
| REQ-IDN-10 | verified | `catalog_reader_stops_at_a_bad_or_unterminated_segment_line`, `sequence_gaps_hold_later_events_and_pause_local_writes_until_repaired` (CI) |
| REQ-IDN-11 | verified | `a_duplicated_event_file_applies_once`, `two_events_with_one_sequence_both_apply_and_are_reported`, `a_fork_no_checkpoint_covers_is_still_read_and_kept` (CI) |
| REQ-IDN-12 | verified | `recreated_note_at_same_path_gets_new_identity_and_keeps_old_values_for_review`, `recreated_note_is_a_review_candidate_even_when_its_content_changed`, `a_note_wholly_replaced_while_closed_is_a_new_note`, `an_edited_note_is_still_itself_after_a_restart` (CI) |
| REQ-IDN-13 | verified | `block_app_property_mints_identity_and_stays_with_it_after_reinsert`, `racing_block_app_property_writes_mint_once_and_conflict_on_the_second_write` (CI) |
| REQ-IDN-14 | verified | `block_identity_reviews_survive_restart_and_dismissal_tracks_candidates`, `note_identity_reviews_survive_restart_and_match_dismissed_candidate_sets`, `a_rewritten_block_shows_its_old_text_and_can_be_relinked`, `candidates_in_the_same_note_come_first`, `a_block_that_carries_nothing_raises_no_review`, `a_block_that_only_a_canvas_card_holds_raises_a_review`, `a_short_common_line_is_not_offered_as_moved_to_another_note`, `a_dismissed_review_stays_dismissed_after_an_unrelated_edit` (CI) |
| REQ-IDN-15 | verified | `a_rename_finished_at_open_moves_identities_like_one_finished_in_session` (CI) |
| REQ-IDN-16 | verified | `undoing_the_first_write_of_an_app_value_records_a_removal` (CI) |
| REQ-IDN-17 | verified | `two_ids_for_one_block_are_joined_and_every_device_shows_the_smaller`, `different_values_under_joined_ids_surface_as_a_conflict`, `a_join_can_be_undone_and_is_not_made_again`, `a_join_undone_after_compaction_still_has_both_values`, `a_block_moved_in_front_of_an_identical_one_takes_nothing_from_it` (CI). Joining happens when the vault opens |
| REQ-IDN-18 | verified | `a_catalog_that_arrives_before_its_note_loses_nothing`, `a_catalog_that_arrives_before_an_edit_keeps_the_block_bound`, `a_value_set_on_retyped_text_reaches_the_other_device` (CI) |
| REQ-IDN-19 | verified | `a_note_put_back_to_a_recorded_text_gets_its_ids_again`, `a_text_put_back_while_the_app_was_closed_gets_its_ids_again`, `an_index_rebuild_finds_the_recorded_ids`, `a_saved_text_is_recorded_once_with_a_short_excerpt`, `an_edit_made_in_the_app_is_recorded_as_made_by_it` (CI). Records are marked as observed, made by the app, or confirmed by a person |
| REQ-IDN-20 | verified | `one_longest_alignment_keeps_its_pairs`, `identical_blocks_ask_when_the_answer_could_be_either`, `a_whole_unique_section_or_item_keeps_its_ids_wherever_it_went`, `an_authored_anchor_keeps_its_block_through_a_rewrite_or_a_move`, `rewritten_split_merged_and_swapped_text_asks`, `a_value_follows_the_one_block_it_can_have_been`, `a_value_waits_for_a_person_when_two_blocks_could_hold_it`, `an_edit_typed_in_the_app_keeps_the_ids_of_the_text_it_left`, `a_save_without_editor_ranges_keeps_only_what_the_text_decides`, `a_checkbox_or_property_edit_keeps_every_id_of_the_note` (CI). After an index rebuild there is no earlier version to match, so path, heading, text and rank still decide |
| REQ-IDN-21 | verified | `files_that_differ_only_by_unicode_form_open_and_stay_two_notes`, `a_block_of_a_decomposed_file_name_takes_an_app_value`, `a_rename_between_unicode_forms_keeps_the_note` (CI) |
| REQ-IDN-22 | verified | `a_vault_opens_after_two_devices_named_one_block`, `files_that_differ_only_by_unicode_form_open_and_stay_two_notes`, `a_reused_path_does_not_collide_with_the_note_renamed_from_it`, `a_torn_device_state_is_set_aside_and_loses_no_event`, `a_duplicated_event_file_applies_once` (CI) |
| REQ-IDN-23 | verified | `a_copied_device_folder_takes_a_new_id`, `a_device_state_restored_from_a_backup_starts_a_new_device_and_asks_before_retiring`, `a_torn_device_state_is_set_aside_and_loses_no_event`, `a_device_that_finds_its_own_events_forked_takes_a_new_id` (CI) |
| REQ-IDN-24 | verified | `a_temporary_handle_is_refused_once_its_note_changes` (CI) |

## RET: Device retirement

| ID | State | Evidence |
| --- | --- | --- |
| REQ-RET-01 | verified | `retired_devices_cannot_resume_with_their_old_identity` asserts an unconfirmed call records nothing |
| REQ-RET-02 | verified | `retired_devices_cannot_resume_with_their_old_identity`, `a_checkpoint_never_covers_what_a_retired_device_wrote_after_retirement`, `another_devices_checkpoint_does_not_make_post_retirement_events_prunable` (CI) |
| REQ-RET-03 | verified | `retiring_a_silent_device_lets_covered_events_be_pruned` (CI) |
| REQ-RET-04 | verified | `retirement_record_covered_by_checkpoint_clock_rejects_stale_checkpoint`, `checkpoint_does_not_apply_a_retirement_written_after_its_author_was_retired` (CI) |
| REQ-RET-05 | verified | `stale_checkpoint_without_known_retirement_is_rejected_and_replayed`, `loader_keeps_newest_checkpoint_that_lists_every_known_retirement`, `concurrent_retirements_keep_values_already_pruned_into_a_checkpoint` (CI) |
| REQ-RET-06 | verified | `incomparable_checkpoints_replay_block_moves_in_both_load_orders`, `incomparable_checkpoints_keep_covered_events_until_a_common_checkpoint_exists` (CI) |
| REQ-RET-07 | verified | `checkpoints_compact_state_and_wait_for_each_active_device_before_pruning`, `pruning_keeps_events_covered_by_an_incomparable_rejected_checkpoint` (CI) |
| REQ-RET-08 | verified | `a_retired_device_that_returns_reports_what_it_never_published` (CI) |
| REQ-RET-09 | verified | `retired_device_reemits_anchored_identity_and_alias_history_to_local_report`, `retired_device_aliases_reemitted_identity_to_an_existing_identity`, `retired_device_reconciles_anchored_history_after_a_note_rename` (CI) |
| REQ-RET-10 | verified | `a_device_state_restored_from_a_backup_starts_a_new_device_and_asks_before_retiring` (CI) |

## PAT: Patching and moves

| ID | State | Evidence |
| --- | --- | --- |
| REQ-PAT-01 | verified | `maps_mixed_line_endings_and_preserves_untouched_bytes`, `bom_round_trips_and_normalization_is_explicit`, `rejects_offsets_inside_utf8_characters_surrogates_and_crlf`, `an_edit_beside_a_lone_cr_never_joins_two_line_breaks_into_one`, `every_small_edit_keeps_the_editor_text_and_the_untouched_bytes` (CI) |
| REQ-PAT-02 | verified | `invalid_utf8_note_is_read_only_to_the_patch_command`, `link_slot_patch_refuses_a_non_utf8_note_without_changing_its_bytes` (CI) |
| REQ-PAT-03 | verified | `patch_preserves_bom_crlf_and_unicode_bytes`, `frontmatter_span_patching_preserves_the_d46_lossless_yaml_corpus`, `task_toggle_uses_the_declared_complete_character`; property add and remove keep BOM and CRLF in `patch_removes_a_property_through_the_revision_checked_core_path` |
| REQ-PAT-04 | verified | `saving_unchanged_text_does_not_touch_the_file`, the write every property patch goes through; `frontmatter_span_patching_preserves_the_d46_lossless_yaml_corpus` shows that a no-op patch yields the same bytes (CI) |
| REQ-PAT-05 | verified | `stale_revision_conflicts_exit_two_for_remove_and_task_toggle`, `racing_patch_commands_with_one_revision_produce_one_save_and_one_conflict` (CI) |
| REQ-PAT-06 | verified | `an_added_property_goes_before_the_blocks_anchor`, `an_anchor_that_would_not_take_is_refused_not_written` (CI) |
| REQ-PAT-07 | verified | `portable_anchor_format_and_collision_derivation_are_stable`, `move_makes_generated_block_portable_with_deterministic_anchor` (CI) |
| REQ-PAT-08 | verified | `dismiss_before_the_commit_point_drops_only_the_journal`, `extract_recovery_rolls_forward_after_the_create_only_commit_point`, `dismiss_after_the_commit_point_keeps_both_copies_and_moves_the_identity`, `recovery_never_removes_a_block_edited_after_the_commit` (CI) |
| REQ-PAT-09 | verified | `extract_heading_to_new_note_shifts_headings_heals_links_and_keeps_block_ids`, `an_extraction_into_a_template_that_has_the_anchor_is_refused`, `extracting_a_heading_makes_a_note_beside_the_source_and_leaves_an_embed` (CI) |
| REQ-PAT-10 | verified | `parses_declared_templates_without_expanding_them`, `keeps_unicode_constructor_templates_literal`, `template_values_that_look_like_templates_are_inserted_as_written` (CI) |
| REQ-PAT-11 | verified | `a_link_in_a_padded_table_cell_keeps_its_own_byte_range`, `a_wikilink_after_same_line_display_math_is_still_a_link`, `every_wikilink_in_a_front_matter_list_is_a_link` pass (CI) |
| REQ-PAT-12 | waiting | The spike has not been run |
| REQ-PAT-13 | verified | `moving_a_tab_nested_item_keeps_its_sibling`, `extracting_a_nested_item_keeps_the_list_around_it`, `a_move_that_would_change_a_remaining_block_is_refused`, `recovery_leaves_a_block_whose_removal_would_now_change_others` (CI) |
| REQ-PAT-14 | verified | `moving_a_nested_item_with_children_completes`, `a_destination_ending_in_an_unclosed_fence_or_comment_is_refused`, `a_change_inside_a_list_item_is_refused` (CI) |
| REQ-PAT-15 | verified | `removing_the_last_item_of_an_unindented_list_keeps_the_front_matter_valid`, `a_front_matter_patch_that_breaks_the_yaml_or_changes_another_property_is_refused`, `a_fence_inside_a_text_value_does_not_end_the_front_matter` (CI) |
| REQ-PAT-16 | verified | `an_empty_front_matter_block_does_not_swallow_the_body`, `removing_the_only_property_leaves_the_body_readable`, `a_property_line_after_an_empty_front_matter_block_belongs_to_its_block`, `text_the_parser_shows_as_body_holds_no_front_matter_properties` (CI) |
| REQ-PAT-17 | verified | `an_inline_value_that_would_not_read_back_is_refused`, `an_inline_value_that_reaches_past_its_own_text_is_refused`, `inline_values_that_read_back_are_written`, `a_refused_property_edit_leaves_the_file_and_the_draft_unchanged`, `spaces_around_an_inline_value_are_trimmed_not_refused` (CI) |
| REQ-PAT-18 | verified | `setting_an_empty_list_item_keeps_its_comment_apart` (CI) |
| REQ-PAT-19 | verified | `a_new_name_that_links_cannot_spell_is_refused_and_writes_nothing`, `existing_names_that_links_cannot_spell_can_still_be_moved_and_renamed`, `markdown_links_encode_hash_and_percent`, `a_markdown_link_naming_a_file_with_a_hash_follows_that_file`, `a_wikilink_is_never_rewritten_into_a_folder_it_cannot_spell` (CI) |
| REQ-PAT-20 | verified | `a_rename_right_after_a_save_rewrites_the_saved_link`, `a_rename_rewrites_a_link_saved_while_it_waited_for_the_index` (CI) |
| REQ-PAT-21 | verified | `a_rename_keeps_the_escaped_pipe_of_a_table_link`, `a_rename_rewrites_a_link_wrapped_around_another_link`, `a_rename_replaces_the_whole_destination_of_a_markdown_link`, `a_rename_rewrites_links_written_in_front_matter`, `a_front_matter_link_stays_valid_yaml_when_the_new_name_needs_escaping`, `a_link_written_as_a_property_shows_on_both_notes`, `move_rewrites_block_links_in_tables_and_around_parentheses` (CI) |
| REQ-PAT-22 | verified | `a_rename_to_a_used_name_keeps_other_links_on_their_note`, `a_move_nearer_the_top_keeps_links_on_the_note_they_meant`, `a_move_that_takes_no_link_over_rewrites_nothing_else` (CI) |

## PRP: Properties and schemas

| ID | State | Evidence |
| --- | --- | --- |
| REQ-PRP-01 | verified | `AddPropertyForm.test.tsx`, the "adding any property" tests in `PropertyInspector.test.tsx` (CI) |
| REQ-PRP-02 | verified | `a_defined_type_matches_the_note_it_came_from`, `a_type_rule_counts_the_notes_that_the_type_then_takes`, `defining_a_type_never_replaces_a_file`, `type_ids_are_safe_file_names`, `DefineTypeDialog.test.tsx`, `vault.test.ts`, `generation.test.ts` (CI) |
| REQ-PRP-03 | verified | `extracts_typed_values_and_flags_duplicate_scope_keys`, `inline_span_brackets_are_balanced`, `code_creates_no_properties` (CI) |
| REQ-PRP-04 | verified | `heading_property_paragraph_attachment_obeys_blank_and_block_boundaries` (CI) |
| REQ-PRP-05 | verified | `extracts_typed_values_and_flags_duplicate_scope_keys`, `a_store_conflict_belongs_to_the_scope_that_holds_it` (CI) |
| REQ-PRP-06 | verified | `seed_defaults_are_lowest_precedence_and_empty_or_null_are_not_unset`, `catalog_unset_stops_inheritance_and_remove_resumes_it_in_views_and_cache`, `a_cleared_app_value_reads_as_no_value_on_a_note_and_in_its_blocks` (CI) |
| REQ-PRP-07 | verified | `gate_oracle_fuzz`, `one_wrong_typed_scope_is_an_invalid_type_in_every_combining_mode`, `a_wrong_typed_scope_is_an_invalid_type_in_the_live_app` (CI) |
| REQ-PRP-08 | verified | `merge_strategies_and_unset_resolve_structural_scopes_without_mutation`, `effective_merge_views_cache_and_resolver_match_d103`, `a_field_without_a_type_reads_the_same_on_a_note_and_in_its_blocks` (CI) |
| REQ-PRP-09 | verified | `combining_modes_skip_a_conflicted_scope`, `conflicted_or_misstored_unset_does_not_stop_a_combining_merge`, `a_conflicted_scope_adds_nothing_to_a_combining_merge_in_the_schema`, `gate_oracle_fuzz` (CI) |
| REQ-PRP-10 | verified | `union_and_intersect_keep_json_types_distinct`, `min_max_mixing_numbers_and_dates_is_a_type_conflict`, `datetime_min_merge_uses_epoch_millisecond_tie_order_across_oracles`, `mixed_numbers_and_dates_are_a_type_conflict_in_the_live_app` (CI) |
| REQ-PRP-11 | verified | `integers_beyond_two_to_the_53_are_stored_and_read_exactly`, `effective_property_json_sends_big_integers_as_strings`, `integers_above_two_to_the_53_stay_exact_in_max`, `a_big_integer_in_a_min_or_max_field_is_merged_exactly` (CI) |
| REQ-PRP-12 | verified | `schema_match_precedence_and_validation_are_stable`, `schema_selector_ties_are_broken_by_id_within_each_class` (CI) |
| REQ-PRP-13 | verified | `property_match_selectors_support_operators_composition_and_no_default_match`, `match_selectors_support_all_normalized_text_nested_tags_and_specificity` (CI) |
| REQ-PRP-14 | verified | `unsupported_schema_keywords_are_reported_once_as_info_on_the_schema_file`, `pattern_and_format_report_values_that_do_not_match` (CI) |
| REQ-PRP-15 | verified | `schema_validation_diagnostics_do_not_block_revision_checked_saves` (CI) |
| REQ-PRP-16 | verified | `a_note_schema_matches_notes_only_and_a_block_schema_blocks_only`, `a_block_schema_adds_its_fields_and_computes_its_formulas_at_that_block` |
| REQ-PRP-17 | verified | `declared_task_statuses_drive_rollups_diagnostics_and_reload`, `open_tasks_are_not_undeclared_with_or_without_a_status_file` (CI) |
| REQ-PRP-18 | verified | `declared_task_statuses_drive_rollups_diagnostics_and_reload` (CI) |
| REQ-PRP-19 | verified | `effective_properties_report_the_structural_axis_and_defer_declared_axes` (CI) |
| REQ-PRP-20 | verified | `derived_values_follow_authored_inherited_default_clear_and_conflict_precedence`, `authored_and_app_values_override_formulas_on_current_and_linked_notes` (CI) |
| REQ-PRP-21 | verified | `derivation_rules_are_read_only_ordered_and_conflicting_rules_are_disabled_per_key` (CI) |
| REQ-PRP-22 | verified | `null_schema_formulas_leave_seed_defaults_on_current_and_linked_notes`, `disagreeing_schema_formulas_and_rules_conflict_on_current_and_linked_notes` (CI) |
| REQ-PRP-23 | verified | `rule_compile_errors_are_reported_once_on_the_rule_file_with_a_line`, `a_problem_names_its_own_rule_after_a_byte_order_mark_or_a_comment`, `disables_only_rules_in_a_dependency_cycle`, `derivation_failures_are_note_warnings_and_summarized_once_per_note` (CI) |
| REQ-PRP-24 | built | `a_schema_file_is_added_changed_and_listed_as_it_was_written`, `a_schema_the_app_could_not_use_is_refused_and_an_unusable_file_is_listed`, `deleting_a_schema_keeps_the_notes_and_the_file`, `SchemasPanel.test.tsx`. Tried in the real app on Linux |

## ONT: Ontology and relations

| ID | State | Evidence |
| --- | --- | --- |
| REQ-ONT-01 | verified | `undeclared_typed_links_are_relations_in_a_plain_vault`, `what_points_at_a_note_never_joins_the_value_it_writes` |
| REQ-ONT-02 | verified | `defining_a_relation_keeps_other_entries_and_unknown_keys`, `editing_a_relation_keeps_the_byte_order_mark`, `a_hand_edit_made_meanwhile_is_kept`, `an_unreadable_definition_file_is_left_alone` (CI) |
| REQ-ONT-03 | verified | `DefineRelationDialog.test.tsx`, the "defining a relation" tests in `PropertyInspector.test.tsx`, `vault.test.ts`, `generation.test.ts` (CI) |
| REQ-ONT-04 | verified | `declared_predicates_build_inverse_closure_and_non_blocking_diagnostics`, `reads_predicate_options_and_caps_transitive_depth` (CI) |
| REQ-ONT-05 | verified | `invalid_predicate_documents_are_diagnostics_not_load_failures`, `bad_declarations_are_reported_and_never_stop_indexing`, `a_malformed_rule_is_reported_and_the_other_rules_still_apply` (CI) |
| REQ-ONT-06 | verified | `declared_predicates_build_inverse_closure_and_non_blocking_diagnostics`, `property_link_suggestions_use_the_range_and_field_ranking` (CI) |
| REQ-ONT-07 | verified | `promoted_links_respect_heading_scopes_and_skip_embeds_and_code`, `a_promotion_scope_uses_a_default_only_where_nothing_is_written` (CI) |
| REQ-ONT-08 | verified | `relational_collections_and_nearest_use_declared_predicates_and_schema_binding`, `unavailable_formula_names_are_reported_once_and_evaluate_silently` (CI) |
| REQ-ONT-09 | verified | `ambiguous_bare_links_and_duplicate_aliases_are_diagnostics`, "uses a collision label while keeping alias insertion intact" in `completion.test.ts` (CI) |
| REQ-ONT-10 | verified | `schema_disambiguation_ranks_only_completion_candidates`, `alias_suggestion_labels_use_each_candidates_ordered_link_keys`, `a_shared_alias_label_shows_a_number_as_the_note_writes_it` (CI) |
| REQ-ONT-11 | verified | `link_metrics_exclude_self_edges_and_inferred_rows`, `in_degree_distinct_and_in_edge_count_exclude_self_edges_and_count_occurrences`, `inferred_edges_never_count_in_link_metrics`, `in_degree_is_not_a_formula_name` (CI) |
| REQ-ONT-12 | verified | `effective_properties_report_the_structural_axis_and_defer_declared_axes` (CI) |
| REQ-ONT-13 | verified | `relational_collections_and_nearest_use_declared_predicates_and_schema_binding`, `nearest_skips_conflicted_file_roots_and_ignores_block_values` (CI) |
| REQ-ONT-14 | verified | `nearest_reports_the_unreadable_notes_it_skipped` (CI) |
| REQ-ONT-15 | verified | `constructor_hints_use_unresolved_edge_spans_and_join_ranges_in_registry_order` (CI) |
| REQ-ONT-16 | verified | `a_backlink_is_read_once_the_missing_note_appears_without_reading_the_source_again` |
| REQ-ONT-17 | verified | `declared_schemes_and_concepts_become_entities_labels_and_redirects`, `an_invalid_concepts_file_is_reported_and_leaves_no_rows`, `limits_skip_the_file_with_a_diagnostic` (CI) |
| REQ-ONT-18 | verified | `a_vocabulary_pack_fills_the_same_tables_with_origin_pack_and_follows_its_files`, `the_vaults_own_scheme_wins_over_a_pack_and_the_clash_is_reported` (CI) |
| REQ-ONT-19 | verified | `redirect_updates_are_cycle_guarded_and_kind_is_checked`, `redirects_to_unknown_concepts_or_that_close_a_cycle_are_dropped_with_a_diagnostic` (CI) |
| REQ-ONT-20 | verified | `homonym_concepts_from_two_schemes_are_both_offered_with_their_own_scheme_and_scope`, `an_alt_label_matches_and_shows_as_the_alias_of_the_preferred_label`, `deprecated_concepts_are_not_offered_and_a_concept_appears_once`, `a_link_field_with_a_declared_range_offers_notes_only` (CI) |
| REQ-ONT-21 | verified | `child_bullets_under_a_relation_become_qualifiers_with_byte_spans`, `an_inline_span_in_the_relations_block_qualifies_it` (CI) |
| REQ-ONT-22 | verified | `the_assertion_key_survives_text_inserted_above_and_a_reorder`, `duplicate_relations_get_distinct_keys_that_do_not_depend_on_position` (CI) |
| REQ-ONT-23 | verified | `duplicate_relations_without_an_anchor_suggest_make_portable_and_anchored_or_unique_ones_do_not` (CI) |
| REQ-ONT-24 | verified | `a_link_valued_qualifier_resolves_to_the_note_it_names_and_is_null_when_it_does_not` (CI) |
| REQ-ONT-25 | waiting | The indexer side is tested; the gate has not been passed |
| REQ-ONT-26 | verified | `inferred_rows_carry_a_trace_and_are_not_stored_edges`, `the_oracle_derives_symmetric_inverse_and_transitive_edges_without_duplicating_stored_ones` (CI) |
| REQ-ONT-27 | verified | `a_sub_property_hierarchy_cycle_terminates_and_never_infers_the_predicate_itself`, `property_chain_points_to_derive_edge` (CI) |
| REQ-ONT-28 | verified | `chain_steps_read_a_caret_as_backward`, `derive_edge_rules_load_in_file_order_and_a_bad_rule_skips_only_itself`, `a_when_guard_lets_a_derive_edge_fire_only_for_sources_it_accepts`, `a_when_guard_must_compile_and_read_only_the_source_notes_properties`, `a_when_guard_reads_number_properties` (CI) |
| REQ-ONT-29 | verified | `a_breach_of_the_row_limit_yields_nothing_not_a_partial_result` (CI) |
| REQ-ONT-30 | verified | `an_irreflexive_predicate_flags_a_note_that_relates_to_itself`, `an_asymmetric_predicate_flags_both_directions_of_a_pair`, `a_cycle_warns_by_default_errors_on_request_and_is_silent_when_ignored`, `disjoint_predicates_flag_the_same_pair_in_the_same_direction_once_per_edge` (CI) |
| REQ-ONT-31 | verified | `qualifier_origin_decides_whether_an_edge_id_is_allowed`, `catalog_qualifiers_survive_an_edge_rebuild_and_markdown_ones_do_not` (CI) |
| REQ-ONT-32 | verified | `a_concept_is_added_to_a_declared_scheme_and_completes_as_a_link`, `a_concept_is_added_with_a_new_scheme_named_by_its_title`, `a_field_that_takes_only_notes_takes_no_concept` (CI), `NewConceptDialog.test.tsx`, `completion.test.ts` |
| REQ-ONT-33 | verified | `a_suggested_id_is_the_name_in_lower_case_with_hyphens`, `a_second_meaning_of_one_name_is_shown_and_takes_the_next_number` (CI) |
| REQ-ONT-34 | verified | `adding_a_concept_keeps_every_existing_byte`, `a_concept_is_refused_when_the_file_cannot_take_it_and_nothing_is_written`, `a_new_scheme_does_not_take_the_id_of_a_vocabulary_pack_scheme` (CI) |
| REQ-ONT-35 | verified | `a_typed_link_states_its_relation_wherever_it_is_written`, `one_written_link_states_one_relation`, `a_typed_link_is_a_property_of_its_note_and_follows_edits`, `a_rename_of_a_typed_link_keeps_its_relation`, `comrak_meets_the_shared_syntax_spec` |
| REQ-ONT-36 | verified | `a_typed_link_takes_qualifiers_and_declared_rules`, `what_is_said_under_a_relation_is_checked_and_never_refused` |
| REQ-ONT-37 | verified | `a_mapping_file_is_used_whole_or_not_at_all`, `what_cannot_be_mapped_is_reported_and_never_guessed`, `an_undeclared_prefix_is_reported_and_never_written`, `a_misspelled_mapping_key_skips_the_file` |
| REQ-ONT-38 | verified | `a_note_id_carries_its_relations_and_still_finds_the_note`, `a_note_name_carries_relations_and_any_copy_of_it_finds_the_note`, `trig_and_note_id_carry_the_relations_and_an_old_id_still_finds_its_note`, `an_exported_address_stays_when_relations_change`, `a_note_id_does_not_change_with_the_base_or_the_mapping_file` |
| REQ-ONT-39 | verified | `statements_carry_subject_predicate_object_graph_and_term`, `trig_and_note_id_carry_the_relations_and_an_old_id_still_finds_its_note` |
| REQ-ONT-40 | verified | `a_deprecated_or_abstract_relation_warns_where_it_is_written`, `max_and_target_max_count_each_end`, `min_reaches_a_note_in_the_domain_that_names_nothing`, `qualifier_values_bounds_and_a_closed_list_are_checked` |
| REQ-ONT-41 | verified | `the_relations_list_has_declared_and_written_relations_with_their_uses`, `saving_a_relation_schema_keeps_the_rest_and_refuses_a_new_problem`, `deleting_a_relation_forgets_it_elsewhere_and_leaves_notes_alone`, `RelationsPanel.test.tsx`; tried in the real app on Linux |
| REQ-ONT-42 | verified | `renaming_a_relation_previews_then_rewrites_every_place_it_is_written`, `a_rename_skips_what_it_would_merge_and_refuses_a_stale_preview`, `RelationsPanel.test.tsx`; tried in the real app on Linux |
| REQ-ONT-43 | verified | `a_mapping_file_is_read_as_sssom_writes_it`, `an_invalid_mapping_file_is_reported_and_gives_no_rows`, `a_row_naming_a_missing_or_retired_concept_is_reported`, `a_mapping_file_is_exported_with_why_each_row_is_there`, `a_concept_card_shows_its_labels_replacement_and_mappings_both_ways`, `ConceptCardDialog.test.tsx` |
| REQ-ONT-44 | verified | `coverage_lists_what_has_no_term_and_what_export_leaves_out`, `coverage_reports_a_bad_term_once_and_a_skipped_mapping_file`, `coverage_of_an_empty_vault_is_all_zero`, `mapping_coverage_prints_gaps_and_writes_nothing`, `CoverageDialog.test.tsx` |

## VUE: Queries and views

| ID | State | Evidence |
| --- | --- | --- |
| REQ-VUE-01 | verified | `the_expression_limits_match_the_contract`, `a_row_over_the_scan_limit_names_the_row_and_formula`, `reports_cycles_null_errors_and_collection_limits_without_partial_counts` (CI) |
| REQ-VUE-02 | verified | `query_run_rejects_sql_and_runs_a_typed_view_spec`, `saved_views_filter_sort_group_and_page_without_sending_query_text_from_host`, `expressions_compile_with_stage_3_grammar_and_never_sql`, `a_board_keeps_equal_numbers_in_one_column_wherever_they_come_from` (CI) |
| REQ-VUE-03 | verified | `date_functions_use_iso_dates`, `today_rules_change_with_the_date_and_report_their_use`, `declared_task_statuses_drive_rollups_diagnostics_and_reload`, `typed_queries_filter_pages_and_evaluate_schema_formulas_and_relations`, `in_degree_distinct_and_in_edge_count_exclude_self_edges_and_count_occurrences` (CI) |
| REQ-VUE-04 | verified | `diagnostic_count_excludes_formula_diagnostics`, `shape_conditions_exclude_shape_diagnostics_but_formula_counts_include_them` (CI) |
| REQ-VUE-05 | verified | `loads_valid_views_and_keeps_malformed_specs_as_diagnostics` (CI) |
| REQ-VUE-06 | verified | `an_inline_spec_needs_only_kind_and_source_and_takes_in_memory_defaults`, `in_memory_panel_defaults_keep_intrinsic_fields_typed_and_refresh_modified_stat` (CI) |
| REQ-VUE-07 | verified | `in_memory_panel_defaults_keep_intrinsic_fields_typed_and_refresh_modified_stat` (CI) |
| REQ-VUE-08 | verified | `saved_tree_defaults_use_predicate_depth_and_fall_back_to_twelve`, `tree_panel_depth_defaults_to_the_predicate_limit`, `a_tree_panel_that_follows_focus_needs_no_source` (CI) |
| REQ-VUE-09 | verified | `saved_tree_view_expands_a_focused_note_through_declared_inverse_edges`, the multiple-parent cases in `QueryTree.test.tsx` (CI) |
| REQ-VUE-10 | verified | `column_overrides_apply_to_a_saved_view_and_keep_its_own_fields_as_defaults`, `saved_view_rows_with_equal_values_are_ordered_by_name_then_path`, the column and sort cases in `app/src/features/views` (`SavedViewPanel.test.tsx`) (CI) |
| REQ-VUE-11 | verified | `fenced_view_blocks_run_from_live_and_static_editor_sessions`, `a_saved_view_id_stands_alone_on_one_line`, `live_view_block_requests_carry_the_core_note_revision_and_ordinal` (CI) |
| REQ-VUE-12 | verified | "draws a static block read-only, capped at its row limit, and counts the rest" (`ViewBlock.test.tsx`), and `viewBlocks.static.test.ts` for the 20-row page request (CI) |
| REQ-VUE-13 | verified | `saved_view_drop_and_connect_use_revision_checked_property_patches`, `racing_saved_view_connections_do_not_overwrite_each_other` (CI) |
| REQ-VUE-14 | verified | `saved_view_connect_writes_only_after_confirming_failed_domain_and_range`, `saved_view_connect_does_not_check_undeclared_domain_or_range` (CI) |
| REQ-VUE-15 | verified | `cardinality_one_connect_requires_confirmation_and_rechecks_the_seen_value`, `patch_requires_replace_confirmation_and_stale_revisions_exit_two` (CI) |
| REQ-VUE-16 | verified | `app_property_write_emits_index_update_for_saved_view_refresh` (CI) |
| REQ-VUE-17 | verified | `a_lens_can_turn_inferred_edges_off`, `max_inference_hops_cuts_inferred_edges_deeper_than_it_but_not_stored_ones`, `a_qualifier_filter_keeps_stored_and_inferred_edges_that_carry_the_qualifier`, `a_lens_key_that_is_not_built_is_rejected_instead_of_ignored` (CI) |
| REQ-VUE-18 | waiting | Deferred |
| REQ-VUE-19 | verified | `a_graph_view_adds_inferred_edges_and_never_repeats_a_stored_one`, `only_a_graph_view_gets_inferred_edges` (CI) |
| REQ-VUE-20 | verified | `ancestry_and_effective_property_caches_match_views_after_full_and_incremental_sync`, `randomized_edits_match_full_reparse_for_index_caches`, `the_cache_matches_the_oracle_across_random_edits_deletes_and_dangling_links` (CI) |
| REQ-VUE-21 | verified | `a_connection_from_a_block_is_written_under_that_heading` |
| REQ-VUE-22 | verified | `a_row_without_a_modified_time_sorts_last_in_either_direction` |
| REQ-VUE-23 | verified | "opens an entry that is clicked" (`QueryList.test.tsx`), "opens an entry whose name is clicked, and only selects other cells" (`QueryTable.test.tsx`), "opens a clicked note, and folds a branch from its arrow without opening it" (`QueryTree.test.tsx`) (CI) |
| REQ-VUE-24 | verified | `boardDrag.test.tsx` (with "keeps a column in its place once its last card has left, so the card can go back"), "moves a card to another column when the view declares the drop" (`BoardPanel.test.tsx`), "lets a card move only on a live, saved board whose view declares the drop" (`ViewBlock.test.tsx`) (CI) |
| REQ-VUE-25 | verified | "says so and reads again, instead of claiming no note links here" (`Backlinks.test.tsx`), "shows why the headings could not be read, and reads them again" (`Outline.test.tsx`), "reads the board again after it could not be read" (`BoardPanel.test.tsx`), "reads a view again after it could not be read" (`SavedViewPanel.test.tsx`) (CI) |
| REQ-VUE-26 | verified | "names the folder of an entry in one, and nothing for one at the top" (`QueryList.test.tsx`), "places each row below the height of the one above, so fields can wrap", "says a note's name once, without .md, with its folder apart" (`QueryTree.test.tsx`) (CI); a narrow list, a narrow tree and a board seen in the running app on Linux only |
| REQ-VUE-27 | verified | "shows the line that links, with the link marked, reading each note once", "stays where it was scrolled when the index changes, and follows the arrow keys", "keeps an explicit empty state when no source links are present" (`Backlinks.test.tsx`), "puts the cursor at the end of the text on a click below it, but not beside it" (`Editor.test.tsx`) (CI) |
| REQ-VUE-28 | verified | "groups the lines of one note under its name and marks the words" (`Search.test.tsx`) (CI) |
| REQ-VUE-29 | verified | "shows each view control as an icon with its name" (`SavedViewPanel.test.tsx`) (CI); seen in the running app on Linux |
| REQ-VUE-30 | verified | `outgoing_links_name_the_note_and_mark_the_missing_ones`, "lists each linked note once, marks the missing ones and offers to create them", "offers no creation in a read-only folder" (`Outgoing.test.tsx`) (CI); a missing note created from the panel in the running app on Linux |
| REQ-VUE-31 | verified | "ends an open menu inside its panel", "closes a view menu on Escape, on a press outside and when the other one opens" (`SavedViewPanel.test.tsx`) (CI); seen under two test themes in the running app on Linux |
| REQ-VUE-32 | verified | "draws a list as a table without writing, and save keeps what is shown" (`SavedViewPanel.test.tsx`), `saving_an_expression_panel_resolves_its_source_from_the_layout` (CI) |
| REQ-VUE-33 | verified | `a_filter_keeps_the_panel_rows_that_hold_its_text`, "narrows a list by typed text through the core, and closing the box restores it" (`SavedViewPanel.test.tsx`) (CI) |
| REQ-VUE-34 | verified | `the_blocks_the_insert_dialog_writes_are_read`, "insert a view" (`InsertViewDialog.test.tsx`) |

## EDT: Editor and inspector

| ID | State | Evidence |
| --- | --- | --- |
| REQ-EDT-01 | built | `attachment` tests and `imageInsert.test.ts` pass; checked in the running app on Linux only, not on macOS or Windows |
| REQ-EDT-02 | verified | `Outline.test.tsx` and the sidebar tab tests |
| REQ-EDT-03 | verified | `sanitizer_removes_active_content`, `sanitizer_drops_only_the_classes_that_cover_the_window` (CI) |
| REQ-EDT-04 | verified | `PropertyInspector.test.tsx`, `PropertyInspector.focus.test.tsx`, `RecordPanel.test.tsx`, "shows them in a card behind a button, and leaves them to a panel beside the note" in `Editor.test.tsx` (CI). Tried in the real app on Linux, light and dark |
| REQ-EDT-05 | verified | `PropertyInspector.slots.test.tsx` (CI) |
| REQ-EDT-06 | verified | `PropertyInspector.list-items.test.tsx` (CI) |
| REQ-EDT-07 | verified | `PropertyInspector.slots.test.tsx`, `a_link_field_with_a_range_finds_the_same_notes_as_the_editor` (CI) |
| REQ-EDT-08 | verified | `PropertyInspector.slots.test.tsx` (CI) |
| REQ-EDT-09 | verified | `mirror.integration.test.ts` (CI) |
| REQ-EDT-10 | verified | `liveSync.test.ts` (CI) |
| REQ-EDT-11 | verified | `splitCheck.test.ts` (CI) |
| REQ-EDT-12 | verified | "mirrors a block of the same note and stops only when that block recurs" in `mirror.integration.test.ts` (CI) |
| REQ-EDT-13 | verified | `mounts a mirror as it nears the viewport, without it taking focus` in `mirror.integration.test.ts` |
| REQ-EDT-14 | verified | `livePreview.test.ts` (CI) |
| REQ-EDT-15 | verified | `livePreview.views.test.ts`, `frontMatterGuard.test.ts` (CI) |
| REQ-EDT-16 | verified | `threeWay.test.ts`, `an_external_edit_pauses_writing_until_the_compare_is_resolved`; the clean-note reload is covered in `session.test.ts` |
| REQ-EDT-17 | verified | `session.undo.test.ts`, "undoes what was typed before another note was opened, and keeps the cursor" in `Editor.test.tsx` (CI). Tried in the real app on Linux |
| REQ-EDT-18 | waiting | No recorded pass on physical devices |
| REQ-EDT-19 | built | `linkGuard.test.ts` and `only_the_apps_own_page_may_load` pass; checked in the running app on Linux only, not on macOS or Windows |
| REQ-EDT-20 | verified | `note_ids_are_prefixed`, `in_note_anchor_links_follow_the_prefixed_ids`, `attributes_that_name_an_id_are_prefixed_with_it` and `a_wikilink_to_a_heading_of_the_same_note_keeps_its_target` in the core crate, and `a_markdown_article_keeps_its_footnote_links` in the library crate (CI) |
| REQ-EDT-21 | verified | `noteContainment.test.mjs` (CI) |
| REQ-EDT-22 | verified | "keeps the indent of a paragraph on its wrapped lines", "indents text under a list item, a task and a footnote like the list, and leaves other blocks alone" and "lines up roman numerals that are a few spaces out, and shows real nesting" in `livePreview.test.ts`, "keeps one indent per line as the cursor moves and the text changes" in `livePreview.views.test.ts` (CI); seen in the running app on Linux |
| REQ-EDT-23 | verified | `tableEdit.test.ts`, `tableWidget.test.ts` and `comrak_splits_table_rows_as_the_editor_does` (CI). Tried in the real app on Linux: typing, keys, rows, columns, undo, a quoted table and CRLF. No input method was tried |
| REQ-EDT-24 | verified | `listKeys.test.ts`, "steps over the closing mark after typing, and leaves no stars behind" in `formatting.test.ts` (CI) |

## WRK: Workbench and styling

| ID | State | Evidence |
| --- | --- | --- |
| REQ-WRK-01 | verified | "go to note" tests in `CommandPalette.test.tsx` |
| REQ-WRK-02 | verified | `FileTree.test.tsx` (CI) |
| REQ-WRK-03 | verified | `parses_nested_layouts_and_retains_unknown_members`, `appendix_b_layout_tree_loads_with_required_panel_members`, `optional_panel_defaults_and_kind_specific_bindings_are_stable` (CI) |
| REQ-WRK-04 | verified | `Workspace.test.tsx` (CI) |
| REQ-WRK-05 | verified | `layout_panel_view_reads_expression_from_layout_file_and_rejects_unknown_ids`, `accepts_the_long_ids_the_layout_loader_generates` (CI) |
| REQ-WRK-06 | verified | `track the last focused editor's note without taking keyboard focus` |
| REQ-WRK-07 | verified | `diagnostics_panel_is_a_supported_builtin_panel_kind`, `ProblemsPanel.test.tsx`, `ConflictList.test.tsx`, `Workspace.test.tsx`, `problemsDock.test.ts` (CI) |
| REQ-WRK-08 | verified | `layout_saves_preserve_unknown_members_and_reject_stale_revisions`, `layout_edits_reject_new_reader_diagnostics_but_keep_existing_ones`, `layout_edit_noop_keeps_the_original_bytes` (CI) |
| REQ-WRK-09 | verified | "stores resized split weights in device-local workspace state" in `Workspace.test.tsx` (CI) |
| REQ-WRK-10 | verified | `commands.test.ts` (CI) |
| REQ-WRK-11 | verified | `keymapWhen.test.ts` (CI) |
| REQ-WRK-12 | verified | `schema_files_contribute_only_declared_constructor_recipes`, `constructor_creation_keeps_two_racing_actions_from_overwriting_each_other`, `a_new_note_gets_the_same_file_name_however_its_accents_were_typed` (CI) |
| REQ-WRK-13 | verified | `invalid_theme_files_never_apply_partial_tokens`, `shipped_base_palette_passes_every_contrast_pair`, `unrepairable_text_foreground_falls_back_without_partial_tokens`, `each_part_of_a_theme_is_checked_against_its_own_appearance`, `a_theme_sets_typefaces_ornament_and_shapes_within_bounds`, `a_theme_value_cannot_name_a_file_or_an_address`, `text_over_a_hard_to_read_paint_is_reported_and_not_refused` (CI) |
| REQ-WRK-14 | verified | `lineBoxes.test.ts`, `text_size_above_the_fixed_line_height_boundary_falls_back_with_a_diagnostic` |
| REQ-WRK-15 | verified | `style_shapes_targets_keys_and_values_are_closed_and_typed`, `values_must_be_valid_css_for_their_property`, `a_value_left_open_is_refused` (CI) |
| REQ-WRK-16 | verified | `matching_style_tags_accumulate_in_order_deduplicate_and_stop_at_eight`, `style_tag_names_are_validated_without_dropping_the_other_tokens` (CI) |
| REQ-WRK-17 | verified | `scopeIsolation.test.ts` (CI) |
| REQ-WRK-18 | verified | `unavailable_materials_and_reduced_transparency_resolve_to_none`, `unknown_window_material_reports_info_and_falls_back_to_none`, `material.test.ts` (CI) |
| REQ-WRK-19 | verified | `permits_data_and_theme_asset_urls_but_drops_other_addresses`, `decodes_escaped_url_functions_and_rejects_dynamic_addresses`, `skips_an_oversized_stylesheet_whole`, `the_chosen_theme_brings_its_own_file_in_front_of_the_vaults`, `a_themes_file_is_filtered_reported_by_name_and_never_takes_the_vaults_down`, "goes into the last layer, and a new version replaces it" in `freeFormCss.test.ts`, "keeps every feature's styles in a declared layer" in `layers.test.mjs` (CI). Picture and font files next to the stylesheet pass the filter but are not served to the page yet |
| REQ-WRK-20 | verified | `a_missing_or_off_switch_applies_nothing_whatever_the_file_holds`, `an_invalid_switch_keeps_the_css_off_and_can_be_repaired` (CI) |
| REQ-WRK-21 | verified | `freeFormProtection.test.mjs`, `heightCheck.test.ts` with stubbed heights, `a_safe_start_applies_nothing_and_writes_nothing`, `a_start_that_never_became_ready_turns_the_css_off`, `a_failed_start_with_a_version_that_worked_before_changes_nothing`, `css_commands_switch_the_device_and_check_the_file` (CI). Tried by hand in the Linux app. Not tried on Windows or macOS |
| REQ-WRK-22 | verified | `styleHooks.test.tsx`, "names the dock and each tab that Dockview draws, for a person's own CSS" in `DockArea.test.tsx`, and panes and panel kinds in `Workspace.test.tsx` (CI) |
| REQ-WRK-23 | verified | `text_outside_the_markers_and_custom_blocks_is_untouched_by_a_write`, `an_unpaired_marker_gives_css_maker_unbalanced_and_blocks_every_write`, `the_first_change_moves_the_blocks_and_keeps_a_copy_of_the_stylesheet` (CI). The app uses it only to move look blocks into the looks file |
| REQ-WRK-25 | verified | `wording.test.mjs`, `has one command for the JSON editor, which the Layout editor's button uses too`, "opens the layout's file in the JSON editor from its menu" in `Arrange.test.tsx` (CI) |
| REQ-WRK-26 | verified | `Arrange.test.tsx` (with "starts with a few things to do, and keeps the rest behind More", "moves a space beside another or to a side of the window, by dragging and by pressing", "puts the window back as it was when it opened, and Undo takes that back", "says on the help line what is picked", "names a tab and says whether it follows the open note", "still undoes an empty start after Done, on the layout it emptied", "drops the history of a file that was changed outside" and "forgets the history of a layout that is deleted"), `arrangeTree.test.ts`, `arrangeHostile.test.ts`, `a_part_the_app_cannot_read_moves_as_it_is`, `drawing.test.ts`, `arranging_moves_panels_with_their_ids_and_keeps_unknown_members`, `an_arrangement_that_copies_or_invents_a_part_changes_nothing`, `an_arrangement_of_a_file_that_changed_is_a_conflict`, `a_side_of_the_window_moves_to_another_side_whole` (CI). Tried in the real app on Linux at 1240 and 700 pixels wide, light and dark. Not tried with a screen reader, on macOS or on Windows |
| REQ-WRK-27 | verified | `StandalonePanels.test.tsx`, "opens the folded dock that holds it, and says when there is none" in `Workspace.test.tsx`, `sidebar_lists_are_panel_kinds_that_need_nothing_chosen` (CI) |
| REQ-WRK-28 | verified | `dockRoom.test.ts`, `spaceSizes.test.ts`, "lets one space fill the window, and shows them all again", "folds a side that leaves the middle too narrow, and keeps it open once asked" and "remembers the strip on this device, and opens it when its name is chosen" in `Workspace.test.tsx`, `folded_spaces_are_device_local_and_old_state_has_none` (CI). Not tried with a screen reader |
| REQ-WRK-29 | verified | `fitSizes.test.ts`, `spaceSizes.test.ts`, "stays as wide in another window, and remembers a drag in pixels on this device" in `Workspace.test.tsx`, "has a space keep its width, and stretch again" in `Arrange.test.tsx`, `a_space_can_keep_its_size_and_an_unusable_one_is_reported`, `arranging_writes_the_sizes_spaces_keep_and_leaves_the_rest_of_keep_alone`, `kept_sizes_are_device_local_and_must_be_usable` (CI) |
| REQ-WRK-30 | verified | `LookPanel.test.tsx`, `color.test.ts`, "carries the tags of rules and the note's own look, and says when the look sets colors or a typeface" in `Editor.test.tsx`, `a_look_is_kept_with_colors_for_dark_and_leaves_when_empty`, `a_look_stays_out_of_the_note_and_follows_a_rename`, `a_note_with_only_a_look_is_asked_about_when_it_is_moved_outside_the_app`, `a_checkpoint_keeps_the_newest_look_of_each_note`, `a_note_takes_a_theme_from_its_look_while_that_theme_loads`, `only_a_note_can_name_a_theme_and_not_for_dark_alone`, "gives the note one of the folder's themes, and says when that theme is gone" in `LookPanel.test.tsx`, "wears the theme the note's look names while that theme loads" in `NoteView.readOnly.test.tsx`, "draws a note's theme inside that note alone, each appearance's colors with the window's" in `apply.test.ts` (CI). Tried in the app on Linux only. File tree rows carry the look's tag, but not yet the tags of rules |
| REQ-WRK-31 | verified | `spaceDress.test.ts`, "styles the note's space, and undoes it where it was made" in `LookPanel.test.tsx`, "styles a line, and undoes it" in `Arrange.test.tsx`, "projects the selected registry layout, reloads a refreshed document, and returns to fallback" in `Workspace.test.tsx`, `a_space_can_have_a_look_and_a_line_its_own_style`, `a_look_is_given_to_a_space_and_taken_away`, `arranging_writes_lines_and_leaves_looks_on_their_spaces`, `the_app_writes_the_css_and_dark_replaces_light` (CI). Tried in the real app on Linux, light and dark |
| REQ-WRK-32 | verified | `ButtonsPanel.test.tsx` (with "cannot be pressed while the Layout editor is open"), "puts a heading and buttons in a space, and says what they do" and "keeps the size of a space drawn too thin to stretch" and "changes the buttons beside the folder's name, starting from the app's own", "changes the menu over a note, starting from the app's own" , "gives a button an icon or a menu of its own" and "shows one row for each button, opens one at a time, and puts them in another order" in `Arrange.test.tsx`, `NoteMenu.test.tsx`, `a_button_can_open_a_menu_and_a_menu_can_hold_a_list`, "shows the buttons the layout names in their place, and no new note in a read-only folder" in `Sidebar.a11y.test.tsx`, `buttons_and_a_heading_are_panels_and_a_bad_button_is_reported`, `the_buttons_beside_the_folder_name_come_from_the_layout` (CI). Tried in the real app on Linux |
| REQ-WRK-33 | verified | `tokens.test.mjs`, "takes its color from the theme, with the keyboard in the note or elsewhere" in `selection.test.ts`, `contrast_reference_matches_the_shipped_light_and_dark_tokens`, `a_font_only_theme_uses_the_readable_shipped_base_palette`, `a_theme_sets_heights_small_corners_lines_and_marks`, "flags the words a theme chooses, and has the long lists measure their rows again" in `apply.test.ts`, "carries the tags of rules and the note's own look, and says when the look sets colors or a typeface" in `Editor.test.tsx` (CI). Tried in the real app on Linux, light and dark, except a theme that sets lines, marks, links and heights |
| REQ-WRK-34 | verified | `tooltip.test.tsx`, `names.test.mjs` (CI). Tried in the real app on Linux, hover and keyboard focus, light and dark. Not tried with a screen reader |
| REQ-WRK-35 | verified | "has a name for every picture, and one control open at a time", "gives headings a typeface of their own, and puts graphics on the note" in `LookPanel.test.tsx`, "sets how one part of the window looks" in `ThemeEditor.test.tsx`, "flags what a theme says about parts of the window, so only those rules apply" in `apply.test.ts`, `styleHooks.test.tsx`, `a_theme_says_how_each_part_of_the_window_looks`, `a_note_can_have_its_own_headings_and_graphics` (CI). The theme's parts have not been tried in the real app |
| REQ-WRK-36 | verified | `regions.test.ts`, `ContextMenu.test.tsx` (CI). F6 and the file tree menu tried in the real app on Linux. Not tried with a screen reader |
| REQ-WRK-37 | verified | `freeFormProtection.test.mjs`, `guards.test.ts` (CI). The focus guard was tried in the real app on Linux against a file that removes every outline. The motion guard was not tried with the system setting on |
| REQ-WRK-38 | verified | `rank.test.ts`, `CommandPalette.test.tsx`, "lists each by the name in its file, and runs it" in `commands.test.ts`, "draws the rows for the open note, and opens the one that is clicked in place of the dialog" in `CanvasDialog.test.tsx` (CI). Tried in the real app on Linux |
| REQ-WRK-39 | verified | `StartActions.test.tsx`, `NoteView.landmarks.test.tsx`, `makes_a_new_folder_and_refuses_a_taken_name` (CI). Tried in the real app on Linux, including creating a folder |
| REQ-WRK-40 | verified | `iconNames.test.ts`, "let a shown icon name set the width of its button" in `tokens.test.mjs` (CI). Tried in the real app on Linux |
| REQ-WRK-41 | verified | "puts them where the layout says, and opens the card for hidden ones when asked" in `Editor.test.tsx`, `RecordPanel.test.tsx`, "chooses where a note keeps its properties" in `Arrange.test.tsx`, "tells a note's panel where the properties go, and says nothing of it otherwise" in `layoutProjection.test.ts`, "leaves the text most of the note, and scrolls what does not fit" in `record.styles.test.mjs`, "lets the keyboard stop on each part that scrolls by itself along the bottom, and only there" in `RecordPanel.test.tsx`, `a_note_says_where_its_properties_go_and_an_unknown_place_is_reported` (CI). Tried in the real app on Linux, light and dark |
| REQ-WRK-42 | verified | `noteHistory.test.tsx` (CI). Arrows and keys tried in the real app on Linux, where the web view does not pass the side buttons on |
| REQ-WRK-43 | verified | `floating_pieces_are_read_and_a_bad_one_is_reported`, `a_floating_piece_written_with_decimal_points_is_the_same_piece`, `a_floating_piece_with_a_fraction_or_a_huge_number_is_reported_and_kept`, `arranging_lifts_a_panel_over_the_window_and_puts_it_back`, `FloatingPieces.test.tsx`, "floats what a space holds, moves and sizes it, and puts it back", "lays a new piece over the window, and gives it a frame" and "sizes a piece from any side, and takes its place and size as numbers" and "puts each new piece a step aside from the ones already there" in `Arrange.test.tsx`, "moves only what was pulled, and stops at the least size and at the window" and "steps up and to the left when there is no room below, and stays in the window" in `arrangeTree.test.ts`, "draws a floating piece over the spaces and brings its panel forward when asked" in `Workspace.test.tsx` (CI). Tried in the real app on Linux, light and dark |
| REQ-WRK-44 | verified | `Pieces.test.tsx`, "says what a text, a line and an ornament show" in `Arrange.test.tsx`, `text_pictures_lines_and_ornaments_are_read_and_a_wrong_one_is_reported` (CI). Tried in the real app on Linux |
| REQ-WRK-45 | verified | `statusSetting.test.tsx`, `the_status_bar_setting_is_read_and_what_cannot_be_is_reported`, `the_status_bar_is_moved_and_put_back_keeping_what_this_version_does_not_know` (CI). Tried in the real app on Linux |
| REQ-WRK-46 | verified | `layoutDesign.test.tsx`, `a_layout_names_a_theme_and_hides_the_note_bar`, `a_copied_design_has_its_own_theme_and_space_looks` (CI). Copying a design has not been tried in the real app |
| REQ-WRK-47 | verified | `layoutDesign.test.tsx`, `noteBar.test.mjs`, `a_layout_names_a_theme_and_hides_the_note_bar` (CI) |
| REQ-WRK-48 | verified | "picks several pieces, groups them, moves them as one, and copies them with the keys" in `Arrange.test.tsx`, `groups.test.ts`, `a_group_is_kept_with_its_pieces_and_a_new_piece_takes_the_look_it_copies` (CI). Tried in the real app on Linux. Not tried on macOS or Windows |
| REQ-WRK-49 | verified | "locks a piece where it is, hides it, and brings it back from the list" in `Arrange.test.tsx`, "holds a whole group still when one of it is locked, and copies come unlocked and shown" in `groups.test.ts`, `a_locked_or_hidden_piece_is_written_so_and_stays_in_the_file` (CI). Tried in the real app on Linux |
| REQ-WRK-50 | verified | `opening_an_empty_folder_saves_no_theme_or_layout`, "opens in the layout the folder names, and leaves a later choice alone" in `vault.test.ts`, "opens in the layout the folder names, however late this device's saved state arrives" in `Workspace.test.tsx` (CI). Tried in the real app on Linux |
| REQ-WRK-51 | verified | `noteTabs.test.tsx` (CI). Tried in the real app on Linux |
| REQ-WRK-52 | verified | `themeChoice.test.ts`, `the_themes_that_load_are_listed_by_name`, `choosing_a_theme_keeps_it_through_renderer_writes_until_cleared` (CI) |
| REQ-WRK-53 | verified | "shows and hides a side from a command, and says when there is none" in `Workspace.test.tsx` (CI). Tried in the real app on Linux |
| REQ-WRK-54 | verified | "remembers the strip on this device, and opens it when its name is chosen", "offers it only once a panel is closed, by command and by right click, and draws the layout again" in `Workspace.test.tsx`, "brings a closed panel back when its name on the strip is chosen" in `DockArea.test.tsx`, "offers Paste and Select all, and pastes the clipboard at the caret" in `commands.test.ts` (CI). Tried in the real app on Linux |
| REQ-WRK-55 | verified | `ThemeEditor.test.tsx`, `a_saved_theme_changes_only_what_was_edited`, `a_theme_save_is_refused_when_the_file_changed_or_a_value_is_wrong`, `a_new_theme_is_empty_or_a_copy_and_never_replaces_a_file`, `a_preview_draws_what_a_save_would` (CI). Tried in the real app on Linux |
| REQ-WRK-56 | verified | `a_theme_file_name_sets_and_reads_the_pages_value`, `each_theme_file_color_name_is_the_one_a_theme_sets` (CI) |
| REQ-WRK-57 | verified | `appearance.test.ts` (CI). Not tried in the real app |
| REQ-WRK-58 | verified | `a_folder_names_its_layout_and_theme_and_keeps_what_else_the_file_holds`, `a_folder_default_is_refused_for_what_is_not_there_and_leaves_a_broken_file`, "offers what is in use, writes it, and offers nothing in a read-only folder" in `themeChoice.test.ts` (CI). Not tried in the real app |
| REQ-WRK-59 | verified | `a_look_is_kept_with_colors_for_dark_and_leaves_when_empty`, `a_change_keeps_what_the_file_holds_that_this_version_does_not_know`, `a_look_cannot_hide_what_it_is_on_or_name_an_address`, `blocks_are_read_until_the_first_change_moves_them`, `the_first_change_moves_the_blocks_and_keeps_a_copy_of_the_stylesheet`, `a_broken_looks_file_is_left_as_it_is`, "works with the CSS file off, and offers to turn it on for a look written there" in `LookPanel.test.tsx` (CI). Not tried in the real app |
| REQ-WRK-60 | verified | `a_page_line_counts_only_at_the_top_level_of_the_note`, `a_heading_section_ends_at_a_page_line`, `pages_are_added_at_the_end_or_before_a_line`, `pages_are_renamed_moved_joined_and_deleted`, `a_change_the_note_would_not_take_is_refused`, `positions_are_counted_in_editor_units`, `pageView.test.ts` (CI). Tried in the real app on Linux |
| REQ-WRK-61 | verified | `a_note_is_listed_in_other_folders_without_a_change_to_any_file`, `a_renamed_page_is_followed_and_a_removed_one_is_kept_on_the_list`, `a_folder_list_follows_a_renamed_note_and_a_renamed_folder`, `a_folder_list_is_kept_when_the_vault_is_reopened_and_its_folder_is_gone`, `a_folder_or_page_that_is_not_there_is_refused_and_records_nothing`, `a_checkpoint_keeps_the_newest_record_of_each_note_and_folder`, `listed.test.tsx` (CI). Tried in the real app on Linux |
| REQ-WRK-62 | verified | `layers.test.tsx`, "carries the names the file gives each space and dock, and its layer" in `spaceDress.test.ts` (CI) |
| REQ-WRK-63 | verified | `guard.test.ts`, `sanitizer_drops_the_names_the_app_styles_itself_by` (CI). Tried against hostile CSS in Chromium and in the Linux app. Not tried on Windows or macOS |
| REQ-WRK-64 | verified | `a_space_a_dock_and_a_floating_piece_carry_the_names_a_person_gives_them`, `a_space_is_given_names_and_has_them_taken_away`, "carries the names the file gives each space and dock, and its layer" in `spaceDress.test.ts`, "gives a space names for the person's own CSS, and takes them away" in `Arrange.test.tsx` (CI) |
| REQ-WRK-65 | verified | `frameNames.test.mjs` (CI). What panels and dialogs hold still uses classes |
| REQ-WRK-66 | verified | `LiveBackdrop.test.tsx`, `a_background_is_copied_in_once_and_never_replaces_another`, `only_a_picture_or_a_video_in_the_backgrounds_folder_is_read`, `a_link_is_not_followed_out_of_the_vault`, `a_theme_names_a_background_file_and_how_much_shows` (CI). MP4 and WebM played in the Linux app (2026-12-28). Not tried on Windows or macOS, and the file dialog was not driven by hand |
| REQ-WRK-67 | verified | `Settings.test.tsx`, `statusSetting.test.tsx` (CI). Layout, Relations and Schemas tried in the real app on Linux |
| REQ-WRK-68 | verified | `places.test.ts`, `the_default_layout_of_the_app_is_a_layout_file_like_any_other`, "restores the fallback layout into real Dockview and reads it back" in `layoutProjection.test.ts` (CI). Tried in the real app on Linux, light and dark. Not tried on macOS or Windows |
| REQ-WRK-69 | built | "finds a piece by its name, its group and the word on its tab", "puts a piece from the gallery where it is dropped", "fills a space from the gallery, with a saved view beside a built-in piece" and "lays a new piece over the window, and gives it a frame" in `Arrange.test.tsx`. Tried in the real app on Linux. Not tried on macOS or Windows |
| REQ-WRK-70 | built | "tries a look and goes back, and remembers none of it" in `Arrange.test.tsx`, "turns a layout the other way round and back, and keeps only some of its spaces" in `arrangeTree.test.ts`. Tried in the real app on Linux, light and dark. Not tried on macOS or Windows |
| REQ-WRK-71 | built | `a_piece_says_how_it_moves_and_a_motion_that_cannot_be_used_is_reported`, `timing.test.ts`, `drawn.test.ts`, `Moving.test.tsx`, `MotionPanel.test.tsx`. Effects made with the Layout editor alone in the real app on Linux (2027-01-02). Not tried on macOS or Windows, or with a screen reader |
| REQ-WRK-72 | built | `path.test.ts`, "stands on a path, spaces and copies too" in `Moving.test.tsx`, "puts a piece on a path, and it goes round at once" in `MotionPanel.test.tsx`. Each shape tried in the real app on Linux (2027-01-02). Not tried on macOS or Windows |
| REQ-WRK-73 | built | `small_pieces_are_read_and_a_form_of_another_kind_is_reported`, `layouts_schema_accepts_unbound_builtin_panels_and_rejects_dead_bindings`, `SmallPieces.test.tsx`, "is a switch for what a command turns on and off, and a link to a note" in `ButtonsPanel.test.tsx`, "adds the small pieces, and turns one into another of its kind" in `Arrange.test.tsx`. Each piece used in the real app on Linux (2027-01-02). Not tried on macOS or Windows, or with a screen reader |
| REQ-WRK-74 | built | `drawing.test.ts`, `guides.test.ts`, `matching.test.ts`, "divides into equal parts or a grid after a line, and changes its mind" and "lays a piece over the window where a small box is drawn, and puts it in the window instead" in `Arrange.test.tsx`. Each tried in the real app on Linux (2027-01-02). Not tried on macOS or Windows, or with a pen or a finger |

## EXT: Extensions and CLI

| ID | State | Evidence |
| --- | --- | --- |
| REQ-EXT-01 | verified | `runtime_invocation_uses_abi_v1_and_a_fresh_store_for_each_call`, `runtime_drops_stores_after_fuel_memory_and_timeout_traps`, `runtime_limits_payload_and_result_sizes_and_stubs_host_requests`, `runtime_catalog_cases_report_their_expected_diagnostics` (CI) |
| REQ-EXT-02 | verified | `extensions.test.ts` (CI) |
| REQ-EXT-03 | verified | `command_results_register_under_the_extension_id_and_apply_only_after_confirmation`, `importers_and_exporters_run_through_the_same_gate`, `exporter_results_write_only_to_the_user_picked_folder_outside_the_vault` (CI) |
| REQ-EXT-04 | verified | `ontology_operations_need_read_index_and_answer_from_the_session` (CI) |
| REQ-EXT-05 | verified | `a_thousand_calls_record_memory_and_cpu` (numbers in the topic spec) |
| REQ-EXT-06 | verified | `runtime_invalid_input_exits_1_not_conflict_code_2`, `patch_requires_replace_confirmation_and_stale_revisions_exit_two` (CI) |
| REQ-EXT-07 | verified | `patch_refuses_a_saved_draft_without_changing_the_note_or_draft_store`, `patch_fails_closed_on_an_unreadable_draft_database` (CI) |
| REQ-EXT-08 | verified | `racing_patch_commands_with_one_revision_produce_one_save_and_one_conflict` (CI) |
| REQ-EXT-09 | verified | `migrations_from_the_app_apply_only_the_reviewed_plan`, `concurrent_apply_processes_record_one_migration_result`, `a_value_changed_on_one_device_and_cleared_on_another_is_reported_by_every_step` (CI) |
| REQ-EXT-10 | verified | `concurrent_context_compiles_return_identical_bytes`, `context_max_chars_cuts_between_blocks_and_reports_left_out_counts`, `a_context_lens_adds_inferred_edges_only_when_asked_and_respects_its_hop_limit` (CI) |
| REQ-EXT-11 | verified | `turtle_round_trips_every_edge_including_awkward_paths`, `a_context_url_is_refused_and_never_fetched`, `csv_edges_lists_stored_edges_and_adds_inferred_ones_on_request` (CI), `turtle_and_json_ld_carry_the_same_edges` |
| REQ-EXT-12 | verified | `the_skos_lint_is_opt_in_and_never_changes_the_exit_code` (CI) |
| REQ-EXT-13 | waiting | Deferred |

## COL: Canvas and collaboration

| ID | State | Evidence |
| --- | --- | --- |
| REQ-COL-01 | verified | "draws edges and minimap nodes with Canvas2D when WebGPU is unavailable" in `CanvasPanel.test.tsx` (CI) |
| REQ-COL-02 | verified | "mounts a live editor only while focused and restores its selection after blur" in `CanvasPanel.test.tsx` (CI) |
| REQ-COL-03 | verified | `canvas_moves_save_coordinates_and_keep_the_rest_of_the_view` (CI) |
| REQ-COL-04 | verified | `obsidian_canvas_imports_as_a_new_view_and_exports_without_replacing_a_file` (CI) |
| REQ-COL-05 | verified | `yrs_binding_refuses_malformed_updates_and_does_not_activate_by_default`, `collaboration_paths_name_the_shared_note_or_the_opt_in` (CI) |
| REQ-COL-06 | verified | `lease_is_held_until_it_expires`, `another_devices_live_lease_means_it_writes_and_release_hands_over` (CI) |
| REQ-COL-07 | verified | `empty_sessions_converge_after_the_first_local_edit`, `devices_that_seed_the_same_text_at_once_do_not_duplicate_it`, `undo_reverts_only_this_devices_edits` (CI) |
| REQ-COL-08 | verified | `different_starting_texts_are_never_merged` (CI) |
| REQ-COL-09 | verified | `backoff_follows_d118`, `the_collaboration_backoff_matches_the_contract` (CI) |
| REQ-COL-10 | verified | `a_text_card_takes_new_text_and_keeps_the_rest_of_the_view`; "saves a text card's new text when the box loses focus" in `CanvasPanel.test.tsx`, "scrolls the viewport until the button is let go" in `pan.test.ts`, "joins two cards by their IDs, with the arrowheads it asks for" in `viewport.test.ts`, "draws no minimap over a small canvas" in `CanvasPanel.test.tsx`, "writes one joined label for both directions of a pair" in `viewport.test.ts`, "asks for a predicate when the view declares multiple connect choices" in `CanvasPanel.test.tsx`, "titles a text card by its first line, never its ID" in `CanvasCard.test.ts` (CI); not tried by hand |

## LIB: Encyclopedia Library

| ID | State | Evidence |
| --- | --- | --- |
| REQ-LIB-01 | verified | `citations_round_trip_and_show_unresolved_once_the_work_is_removed` (CI) |
| REQ-LIB-02 | verified | `citations_round_trip_and_show_unresolved_once_the_work_is_removed`, `changed_sources_are_indexed_again_and_versions_rebuild` (CI) |
| REQ-LIB-03 | verified | `titles_are_searchable_before_the_later_passes_finish`, `an_interrupted_index_resumes_where_it_stopped` (CI) |
| REQ-LIB-04 | verified | `hostile_archives_are_refused_or_neutralized`, `hostile_markup_is_neutralized` (CI) |
| REQ-LIB-05 | verified | `citations_are_ordinary_markdown_links`, `citations_round_trip_through_their_link` (CI) |
| REQ-LIB-06 | verified | `a_reference_link_counts_as_neither_a_backlink_nor_a_relation_degree` |
| REQ-LIB-07 | verified | `excerpts_quote_and_credit` (CI) |
| REQ-LIB-08 | verified | "drops an answer that a newer question overtook" in `library.test.tsx` (CI) |
| REQ-LIB-09 | verified | `notes_citing_a_work_are_listed_apart_from_note_links`, `a_library_link_is_a_citation_in_any_case_and_with_a_bare_percent`; `library.test.tsx` |
| REQ-LIB-10 | waiting | Deferred |
| REQ-LIB-11 | built | `a_zim_work_is_read_in_place`, `corrupt_bytes_are_errors_never_panics`, `a_missing_zim_is_unavailable_and_keeps_its_index`; the comparison with downloaded ZIM files has not run |
| REQ-LIB-12 | built | `each_page_becomes_an_article_the_reader_opens`, `a_drawing_becomes_a_picture_in_its_place_with_its_labels_as_the_alternative_text`, `an_existing_file_is_never_overwritten`, `what_cannot_be_converted_is_refused_and_nothing_is_written`; no converted file has been opened in Kiwix |
