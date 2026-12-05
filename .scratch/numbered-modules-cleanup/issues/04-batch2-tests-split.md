# 04 — 测试分块第二批：`handle` / `hover` / `maximize` / `membership` / `park` / `reconcile` / `rules`

Status: ready-for-agent
Blocked by: 03
Requires: none

Type: task

## 目标

把 19 个数字后缀测试分块按**被测行为**重切进命名目录，测试体字节级不变：

| 现有分块 | 行数 | 用例 | 目标模块 |
| --- | --- | --- | --- |
| `handle_2.rs` … `handle_4.rs`（3 个） | 1,143 | 18 | `tests/handle/` |
| `hover_2.rs`（1 个） | 365 | 9 | `tests/hover/` |
| `maximize_2.rs` … `maximize_6.rs`（5 个） | 2,069 | 32 | `tests/maximize/` |
| `membership_2.rs`（1 个） | 360 | 8 | `tests/membership/` |
| `park_2.rs` … `park_4.rs`（3 个） | 950 | 24 | `tests/park/` |
| `reconcile_2.rs`、`reconcile_3.rs`（2 个） | 782 | 17 | `tests/reconcile/` |
| `rules_2.rs` … `rules_5.rs`（4 个） | 1,387 | 23 | `tests/rules/` |

用例数按现有 `#[test]` 标注粗计，权威口径是 `.scratch/rust-core-rewrite/test-ledger.toml`。

主题目录内的建议切法：

- `tests/handle/split_handle_drag.rs`：`scripted_split_handle_release_persists_the_slot_p…`、`split_handle_drag_tracks_the_cursor_through_sub_t…`、`clamped_handle_drag_does_not_rewrite_an_unchanged…`、`canceled_handle_gesture_persists_the_ratio_it_alr…`、`focus_change_within_a_visible_space_does_not_canc…`、`split_handle_drag_presents_one_resize_surface_unt…`、`a_split_handle_drag_reads_placements_and_ratios_o…`、`split_handle_drag_changes_only_the_adjacent_ratio_and_k…`（8 个，来自 `handle.rs`、`handle_2.rs`）。
- `tests/handle/handle_presentation.rs`：`a_split_handle_drag_takes_no_windows_and_presents_nothi…`、`a_split_handle_release_lands_the_dual_path_once`、`a_release_tween_is_exempt_from_the_following_settled_pa…`、`a_release_landing_a_commanded_swap_direct_writes_both_l…`、`a_canceled_split_handle_drag_writes_nothing_and_keeps_t…`、`a_zero_delta_split_handle_release_writes_nothing`、`a_split_handle_drag_leaves_transitions_outside_its_casc…`、`split_handle_gate_still_closes_and_opens_through_produc…`、`pointer_gestures_outside_the_slot_drag_handle_remain_un…`（9 个，来自 `handle_3.rs`、`handle_4.rs`）。
- `tests/handle/resident_handles.rs`：`slot_drag_handle_follows_tiling_focus_and_disappears_fo…`、`a_space_switch_keeps_resident_handles_and_reuses_their_…`、`a_slot_handle_placement_change_moves_the_same_space_win…`、`a_vanished_container_destroys_only_its_split_handle`、`daemon_shutdown_retires_every_resident_handle`、`a_slot_drag_handle_press_survives_an_invalidated_window…`、`a_slot_drag_handle_press_reads_windowserver_bounds_with…`、`a_stand_in_space_refusal_does_not_swallow_a_slot_drag_h…`（8 个，来自 `handle_2.rs`）。
- `tests/handle/mod.rs` 保留 `handle.rs` 未见例外；`assert_places_are_animated` 辅助挪进 `tests/support/`（它是断言工具，不是夹具世界构造）。
- `tests/hover/reveal_machine.rs`：`gestures_freeze_the_reveal_machine`、`tiling_off_resets_the_reveal_context`、`the_reveal_starts_centred_on_the_standin_when_the…`、`the_menu_waits_for_the_green_control_dwell`、`entering_the_menu_keeps_the_cluster_visible_and_l…`、`losing_the_pointer_space_hides_a_visible_cluster`（6 个，来自 `hover.rs`）。
- `tests/hover/visible_difference.rs`：`the_visible_difference_follows_the_window_stack_without…`、`a_fully_covered_handle_carries_an_empty_difference_and_…`、`a_pointer_inside_the_difference_enters_and_a_pass_throu…`、`slot_content_reveals_the_handle_while_every_click_stays…`、`moving_from_the_slot_content_onto_the_bar_keeps_the_han…`、`a_floating_window_over_the_bar_keeps_its_pixels_undrawn…`、`leaving_both_the_slot_and_the_bar_hides_after_the_exit_…`（7 个，来自 `hover_2.rs`）。
- `tests/hover/cluster_capabilities.rs`：`hover_reaches_the_platform_presenter_through_the_…`、`hovering_a_standin_reveals_the_cluster_and_leavin…`、`a_space_return_reuses_the_known_capabilities_inst…`、`a_window_fact_keeps_the_last_known_cluster_until_…`、`a_cluster_with_no_capability_read_yet_is_never_dr…`、`hover_reveals_the_cluster_without_waiting_for_a_w…`、`hovering_outside_the_pointer_space_keeps_the_clus…`、`clicking_the_red_light_dispatches_close_once_afte…`、`a_click_on_a_hidden_cluster_focuses_the_real_wind…`、`clicking_the_green_control_enters_fullscreen_once…`（10 个，来自 `hover.rs`）。
- `tests/hover/mod.rs` 把 `slot_content_point`、`slot_content_…` 辅助 `fn` 留在模块内（它们是 hover 专用坐标工具），不要放 `tests/support/`。
- `tests/maximize/entry_and_press.rs`：`maximize_hotkey_is_consumed_for_a_managed_focus_a…`、`maximize_press_follows_focus_to_another_window_an…`、`maximize_press_with_an_auxiliary_window_focused_s…`、`maximize_entry_parks_other_windows_interactively_…`、`maximize_insets_the_window_by_the_space_padding_r…`、`maximize_clears_tiled_split_and_slot_controls_and…`、`maximize_floating_target_returns_to_its_frame_without_t…`、`maximize_proxy_target_reveals_writes_then_dismisses_on_…`、`maximize_proxy_target_dismisses_its_cover_on_the_next_t…`、`maximize_proxy_target_keeps_the_standin_when_the_frame_…`（10 个，来自 `maximize.rs`、`maximize_2.rs`、`maximize_3.rs`）。
- `tests/maximize/exit_and_restore.rs`：`maximize_exit_restores_parked_neighbours_in_the_same_co…`、`maximize_exit_parks_a_constrained_target_without_writin…`、`maximize_exit_marks_the_layout_deferred_when_windowserv…`、`maximize_exit_retries_a_mismatched_windowserver_frame_w…`、`maximize_press_after_exit_uses_the_engine_focus_when_ax…`、`maximize_refused_target_is_retried_by_the_next_dirty_re…`、`maximize_exit_restores_a_parked_window_even_if_its_subr…`（7 个，来自 `maximize_2.rs`–`maximize_4.rs`）。
- `tests/maximize/parking_new_windows.rs`：`maximize_parks_a_new_standard_window_but_leaves_sheets_…`、`maximize_does_not_park_a_new_window_that_belongs_to_an_…`、`maximize_retries_a_refused_new_window_park_without_read…`、`maximize_uses_the_live_focus_fact_instead_of_the_last_s…`、`maximize_falls_back_to_the_cached_focus_when_the_live_r…`、`background_focus_adoption_respects_maximize_target`（6 个，来自 `maximize_4.rs`、`maximize_6.rs`）。
- `tests/maximize/display_change_and_pause.rs`：`display_change_exits_maximize_before_rebuilding_the_cur…`、`display_change_ends_maximize_in_every_space_not_only_th…`、`display_change_without_a_maximize_does_not_cancel_one_e…`、`display_change_exit_does_not_touch_a_maximize_entered_a…`、`toggling_tiling_off_restores_maximize_neighbours_before…`、`toggling_tiling_off_exits_maximize_in_background_spaces…`、`stage_manager_pause_after_maximize_restores_parked_neig…`、`stage_manager_pause_exits_maximize_in_background_spaces…`（8 个，来自 `maximize_5.rs`、`maximize_6.rs`）。
- `tests/maximize/lifecycle.rs`：`closing_the_maximized_target_restores_parked_neighbours…`、`graceful_restore_moves_a_window_parked_by_maximize_back…`、`daemon_restart_does_not_reuse_maximize_state_and_startu…`、`refused_maximize_exit_restore_is_retried_by_the_next_di…`、`returning_to_maximized_space_still_restores_its_layout_…`、`hiding_the_maximized_target_restores_parked_neighbours`、`focus_moves_from_a_parked_standin_to_a_visible_window_a…`（7 个，来自 `maximize_5.rs`、`maximize_6.rs`）。
- `tests/membership/startup_chain.rs`：`startup_builds_the_window_chain_in_snapshot_order`、`scripted_desktop_uses_first_seen_order_not_snapsh…`、`a_new_window_joins_the_visible_space_its_live_mem…`、`a_cross_display_window_joins_only_one_visible_spa…`、`an_unreadable_membership_falls_back_to_geometry_a…`、`a_non_resizable_window_never_enters_the_window_chain`、`an_unreadable_seed_window_keeps_its_chain_slot`（7 个，来自 `membership.rs`、`membership_2.rs`）。
- `tests/membership/focus_owner.rs`：`membership_change_keeps_the_system_focus_owner_ov…`、`membership_change_adopts_system_focus_that_alread…`、`unreadable_space_membership_is_diagnosed_not_trea…`、`a_cross_space_move_keeps_membership_and_layout_fa…`、`an_unreadable_or_empty_space_membership_never_des…`、`scripted_desktop_restores_multiple_windows_in_sta…`、`corrupt_profile_store_uses_defaults_reports_diagn…`（7 个，来自 `membership.rs`）。
- `tests/membership/observation.rs`：`an_unreadable_membership_readback_defers_instead_of_fai…`、`a_platform_that_applies_membership_immediately_confirms…`、`a_startup_window_with_unreadable_membership_resolves_ag…`、`application_launch_attaches_observation_in_the_launch_b…`、`application_activation_retries_observation`、`failed_application_observation_is_diagnosed_with_its_po…`（6 个，来自 `membership_2.rs`）。
- `tests/park/rescue.rs`：`rescue_skips_the_engines_own_parked_window_and_moves_a_…`、`startup_runs_orphan_rescue_before_the_initial_layout`、`rescue_reports_an_unreadable_frame_instead_of_claiming_…`、`rescue_skips_a_parked_window_that_belongs_to_a_backgrou…`、`rescue_restores_an_orphan_parked_in_a_background_space`、`rescue_counts_an_orphan_neither_locator_can_find`、`a_parked_rescue_that_cannot_read_the_display_inve…`、`a_refused_parked_rescue_leaves_a_failure_diagnost…`、`the_parked_rescue_leaves_a_user_window_on_the_van…`、`unplugging_the_display_that_holds_a_parked_window…`、`a_parked_window_still_outside_a_current_display_i…`（11 个，来自 `park.rs`、`park_2.rs`、`park_3.rs`）。
- `tests/park/graceful_restore.rs`：`graceful_restore_counts_each_refused_window_exactly_onc…`、`graceful_restore_observes_the_writes_it_made_through_a_…`、`graceful_restore_lands_a_parked_window_without_a_readab…`、`graceful_restore_accepts_a_window_server_frame_the_appl…`、`graceful_restore_reports_a_parked_window_accessibility_…`、`graceful_restore_restores_a_managed_offscreen_window_wi…`、`graceful_restore_counts_a_managed_offscreen_window_whos…`、`graceful_restore_leaves_a_minimized_window_the_snapshot…`、`graceful_restore_restores_a_parked_window_of_a_backgrou…`、`graceful_restore_uses_the_off_space_locator_when_axwind…`、`graceful_restore_counts_a_window_neither_locator_can_fi…`、`graceful_restore_centers_a_background_space_window_on_i…`、`graceful_restore_leaves_a_window_alone_when_its_space_i…`（13 个，来自 `park_2.rs`、`park_3.rs`）。
- `tests/park/shutdown_and_membership.rs`：`shutdown_restores_once_and_reuses_the_same_result`、`shutdown_reports_an_unreadable_restore_inventory_as_inc…`、`the_vanished_fact_clears_the_grace_period`、`shutdown_restore_dispatches_to_the_installed_runner`、`hidden_and_minimized_managed_windows_are_not_restored`、`hidden_and_minimized_windows_release_their_slot_a…`、`a_window_on_an_invisible_space_is_not_adopted_and…`、`membership_change_after_a_window_vanishes_adopts_…`、`an_appeared_window_on_an_invisible_space_is_not_w…`、`an_appeared_window_that_cannot_fit_is_parked_from…`、`an_appeared_window_that_cannot_fit_is_covered_bef…`（11 个，来自 `park.rs`、`park_3.rs`、`park_4.rs`）。
- `tests/reconcile/manual_reconcile.rs`：`a_converged_manual_reconcile_presents_nothing`、`a_manual_reconcile_leaves_an_invisible_spaces_win…`、`manual_reconcile_corrects_geometry_before_returni…`、`manual_reconcile_on_a_converged_scripted_desktop_…`、`manual_reconcile_retries_when_membership_facts_ar…`、`manual_reconcile_without_a_readable_display_inven…`、`manual_reconcile_rereads_membership_inside_the_request`、`manual_reconcile_that_finishes_first_time_reads_one_sna…`、`manual_reconcile_keeps_layout_facts_of_an_unrelated_kno…`、`manual_reconcile_preserves_tree_ratios_while_correcting…`、`a_queued_manual_reconcile_also_rearms_a_clamped_window`、`manual_reconcile_corrects_geometry_after_a_transient_cl…`（12 个，来自 `reconcile.rs`、`reconcile_2.rs`、`reconcile_3.rs`）。
- `tests/reconcile/dirty_marks_and_ticks.rs`：`engine_loop_status_includes_dirty_reason_counts_a…`、`repeated_scripted_reconcile_has_zero_window_write…`、`a_tick_without_a_readable_display_inventory_does_…`、`a_tick_with_unreadable_membership_facts_does_not_…`、`a_tick_that_reads_only_some_visible_spaces_does_n…`、`window_facts_only_mark_dirty_until_the_next_tick`、`external_geometry_membership_and_system_events_each_mar…`、`dirty_tick_waits_for_window_snapshot_without_losing_or_…`、`a_move_recorded_outside_the_sync_pass_marks_the_schedul…`（9 个，来自 `reconcile.rs`、`reconcile_2.rs`、`reconcile_3.rs`）。
- `tests/reconcile/settled_and_switching.rs`：`the_settled_pass_after_a_fast_path_write_does_not_write`、`an_unreadable_appeared_window_defers_to_the_reconcile`、`switching_spaces_keeps_each_tree_and_ratios_then_reconc…`、`reconcile_evicts_a_window_that_floats_in_a_background_k…`、`hidden_space_floating_containers_stay_out_of_the_tiling…`、`one_reconcile_rebuilds_at_most_two_standins_and_the_nex…`、`rects_differing_exactly_at_the_tolerance_boundary_stay_…`（7 个，来自 `reconcile_2.rs`、`reconcile_3.rs`）。
- `tests/rules/matching_and_decisions.rs`：`a_rule_that_claims_the_window_before_the_fast_pat…`、`adopt_existing_false_keeps_a_pre_existing_window_…`、`an_ignore_rule_leaves_the_window_completely_unman…`、`a_window_with_no_matching_rule_behaves_exactly_li…`、`the_first_matching_rule_wins_and_later_rules_do_n…`、`an_unreadable_bundle_id_defers_the_decision_until…`、`a_definite_absent_bundle_id_is_a_no_match_and_is_…`、`a_vanished_window_drops_its_decision_and_class_ov…`、`a_disabled_rule_set_evaluates_nothing`、`a_rule_move_dismisses_a_snapshot_proxy_and_rebuil…`（10 个，来自 `rules.rs`）。
- `tests/rules/rule_actions.rs`：`a_title_regex_rule_reads_only_current_facts`、`a_rule_slot_is_one_based_and_clamps_to_the_chain_tail`、`a_space_and_slot_rule_moves_and_inserts_in_one_atomic_a…`、`a_user_move_during_a_pending_rule_move_wins_and_the_rul…`、`a_layer_switch_during_a_pending_move_wins_and_the_rule_…`、`a_rule_space_id_that_no_display_lists_fails_instead_of_…`、`a_cross_display_rule_move_fails_with_the_multi_display_…`、`a_minimized_window_matches_and_defers_until_restored`、`a_background_space_window_never_gets_a_decision_or_firs…`、`a_deferred_window_that_becomes_writable_in_the_rule_tar…`（10 个，来自 `rules_2.rs`、`rules_3.rs`、`rules_5.rs`）。
- `tests/rules/explain_and_undo.rs`：`rules_explain_reports_the_matched_rule_and_matches_the_…`、`rules_explain_distinguishes_no_match_unmanaged_not_foun…`、`rules_undo_moves_a_rule_moved_window_back_and_clears_it`、`rules_undo_reports_partial_when_the_engine_commit_fails`、`rules_undo_does_not_need_a_session_decision`、`rules_undo_works_on_a_fresh_host_and_still_matching_rul…`、`rules_undo_clears_a_rule_class_override_without_moving_…`（7 个，来自 `rules_3.rs`）。
- `tests/rules/adoption_and_diagnostics.rs`：`adopt_existing_true_adopts_a_visible_startup_window_onc…`、`adopt_existing_false_leaves_startup_windows_to_the_clas…`、`adopt_existing_true_does_not_adopt_a_window_outside_the…`、`adopt_existing_true_defers_a_minimized_startup_window_w…`、`adopt_existing_true_defers_a_hidden_startup_window_unti…`、`rule_diagnostics_emit_one_line_per_episode_and_never_a_…`（6 个，来自 `rules_4.rs`）。

## 背景

- 7 个主题共 19 个分块、7,056 行（1,143+365+2,069+360+950+782+1,387）。`maximize` 被切成 5 个 384–447 行的分块（`maximize_2`…`maximize_6`），`rules_5.rs` 只剩 1 个用例 62 行，`park_4.rs` 只剩 2 个用例 62 行 —— 都是机械切分的尾块。
- 依赖 Ticket 03：`tests/mod.rs` 的主题注册方式（`mod commands; mod control; …`）在 03 里定型，本票沿用同一形状，不重新设计父模块。

## 修复

- 新建 `tests/handle/`、`tests/hover/`、`tests/maximize/`、`tests/membership/`、`tests/park/`、`tests/reconcile/`、`tests/rules/` 七个目录与各自的 `mod.rs`。
- 按上表移动用例；`assert_places_are_animated` 这类断言辅助挪到 `tests/support/`，`slot_content_point`、`collect_focused` 这类主题专用工具留在本主题目录。
- 删除 19 个数字后缀分块，`scripts/numbered-module-baseline.txt` 从 40 条删到 21 条。
- 同步 `.scratch/rust-core-rewrite/test-ledger.toml` 的 `path` / `replacement`。

## 测试范围

```shell
cargo test -p spool-daemon
./scripts/check-ledger --staged
./scripts/check-file-policy .
```

覆盖：

- `cargo test -p spool-daemon` 通过，用例总数与迁移前一致（前后 `-- --list` 计数写入 evidence）。
- `./scripts/check-ledger --staged` 通过。
- `./scripts/check-file-policy .` 无 FAIL；数字后缀基线剩 21 条。
- `rg 'handle_[0-9]|hover_[0-9]|maximize_[0-9]|membership_[0-9]|park_[0-9]|reconcile_[0-9]|rules_[0-9]' crates/spool-daemon/src` 无输出。

## 真机验收

只移动测试代码，不登记真机项。

## 验收

- [ ] 19 个数字后缀分块被 7 个主题目录下的命名文件取代
- [ ] 用例数不变（前后 `-- --list` 计数一致，数值记入 evidence）
- [ ] `scripts/numbered-module-baseline.txt` 删除 19 条，剩 21 条
- [ ] `.scratch/rust-core-rewrite/test-ledger.toml` 同步，`./scripts/check-ledger --staged` 通过
- [ ] `cargo test -p spool-daemon` 与 `./scripts/check-file-policy .` 全绿
