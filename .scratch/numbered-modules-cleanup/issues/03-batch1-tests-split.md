# 03 — 测试分块第一批：`commands` / `control` / `display` / `drag` / `floating` / `focus` / `fullscreen`

Status: ready-for-agent
Blocked by: 02
Requires: none

Type: task

## 目标

把 21 个数字后缀测试分块按**被测行为**重切进命名目录，测试体字节级不变：

| 现有分块 | 行数 | 用例 | 目标模块 |
| --- | --- | --- | --- |
| `commands_2.rs` … `commands_8.rs`（7 个） | 2,773 | 56 | `tests/commands/` 目录（见下） |
| `control_2.rs` … `control_4.rs`（3 个） | 1,227 | 40 | `tests/control/` 目录 |
| `display_2.rs` … `display_4.rs`（3 个） | 1,207 | 22 | `tests/display/` 目录 |
| `drag_2.rs` … `drag_5.rs`（4 个） | 1,696 | 29 | `tests/drag/` 目录 |
| `floating_2.rs`、`floating_3.rs`（2 个） | 777 | 20 | `tests/floating/` 目录 |
| `focus_2.rs`（1 个） | 352 | 12 | `tests/focus/` 目录 |
| `fullscreen_2.rs`（1 个） | 213 | 4 | `tests/fullscreen/` 目录 |

用例数按现有 `#[test]` 标注粗计（少数辅助 `fn` 与多行属性会偏差 1–3 个），迁移进度的权威口径是 `.scratch/rust-core-rewrite/test-ledger.toml`。

主题目录内的文件名按行为定，建议切法：

- `tests/commands/profiles_and_restore.rs`：`scripted_desktop_restores_only_the_profile_and_…`、`scripted_desktop_keeps_slot_profiles_isolated_per_known_space`、`scripted_desktop_restores_hidden_window_to_its_original_slot`、`scripted_desktop_restores_a_window_to_its_original_slot_…`、`scripted_desktop_appends_restored_window_when_its_old_slot_…`、`scripted_desktop_preserves_multiple_background_slots_during_…`（6 个用例，来自 `commands.rs`、`commands_3.rs`）。
- `tests/commands/startup_and_adoption.rs`：`scripted_insert_moves_content_to_an_exact_slot_…`、`scripted_desktop_inserts_new_windows_after_focus_…`、`scripted_desktop_orders_same_round_discoveries_…`、`a_layout_pass_without_a_current_space_still_runs_…`、`a_user_move_during_a_deferred_startup_adoption_wins`、`a_layout_pass_recomputes_the_difference_from_the_new_stac…`（6 个，来自 `commands.rs`、`commands_3.rs`、`commands_8.rs`）。
- `tests/commands/directional_focus_and_swap.rs`：`scripted_directional_focus_and_swap_stay_inside_the_windo…`、`directional_hotkey_swaps_in_tiling_domain_and_has_no_writ…`、`directional_hotkey_surfaces_pause_without_panicking_or_h…`、`directional_focus_never_switches_to_the_target_space`、`layer_toggle_moves_focus_immediately_and_the_next_hotkey_…`（5 个，来自 `commands_2.rs`、`commands_6.rs`）。
- `tests/commands/ratio_shortcuts.rs`：`layout_ratio_shortcuts_edit_the_focused_split_and_…`、`a_ratio_shortcut_without_a_neighbour_is_a_diagnos…`、`scripted_window_minimum_only_constrains_the_frame…`（3 个，来自 `commands.rs`）。
- `tests/commands/move_and_follow.rs`：`moving_a_window_to_a_hidden_space_keeps_focus_on_the_sour…`、`moving_a_window_submits_exactly_that_window_once`、`moving_a_window_into_a_nonempty_target_chain_appends_afte…`、`moving_a_window_with_desktop_io_disabled_does_not_adopt_u…`、`moving_with_follow_switches_to_the_target_space_and_focus…`、`moving_a_window_…` 系列与 `follow_*` 系列（约 14 个，来自 `commands_4.rs`、`commands_5.rs`、`commands_6.rs`、`commands_7.rs`）。
- `tests/commands/display_moves.rs`：`tiled_container_display_moves_follow_and_restore_by_direc…`、`a_display_move_lands_in_the_target_display_current_space_…`、`a_display_move_lays_the_container_out_with_the_target_dis…`、`a_display_move_inserts_after_the_target_space_focus`、`a_display_move_appends_to_the_target_chain_tail_when_it_h…`、`an_unconfirmed_display_move_reports_failed_and_does_not_c…`、`a_display_move_follow_failure_keeps_the_window_in_the_tar…`、`follow_true_switches_the_display_only_after_the_move_is_c…`（8 个，来自 `commands_5.rs`、`commands_6.rs`）。
- `tests/commands/pending_and_deferred.rs`：`same_binding_pressed_twice_posts_no_second_gesture`、`a_pending_different_target_skips_the_switch_tail`、`a_pending_same_target_keeps_the_switch_tail`、`a_superseded_switch_hands_its_target_to_the_next_dispatch…`、`a_pending_rebuild_waits_for_the_target_space_and_then_pre…`、`a_user_move_during_deferred_wins_before_the_window_become…`（6 个，来自 `commands_4.rs`、`commands_6.rs`、`commands_7.rs`）。
- `tests/commands/retry_and_failure.rs`：`command_layout_retries_when_window_facts_are_unreadable`、`failed_switches_do_not_mutate_engine_state_in_any_mode`、`follow_failure_after_full_move_keeps_engine_on_source_and…`、`follow_activation_failure_restores_source_space_and_repor…`、`an_unconfirmed_action_clears_on_timeout_and_is_diagnosed`、`an_unconfirmed_minimize_clears_on_timeout_and_is_diagnose…`、`a_move_that_never_confirms_fails_after_three_ticks_and_le…`、`a_slot_action_on_a_non_tiling_window_fails_the_whole_acti…`、`a_refused_follow_keeps_the_confirmed_move_and_never_switc…`、`a_platform_refusal_or_unsupported_move_fails_the_action_o…`、`an_indeterminate_dispatch_waits_for_readback_like_a_dispa…`、`an_unreadable_*_spends_the_bounded_retry_and_fa…` 三条、`a_user_move_during_a_deferred_startup_adoption_wins`、`a_follow_verification_failure_restores_the_source_space`（约 15 个，来自 `commands_3.rs`–`commands_7.rs`）。
- `tests/control/standin_clicks.rs`：`clicking_a_stand_in_*`（9 个，来自 `control.rs`、`control_2.rs`）、`a_hidden_standin_click_never_starts_a_control_press`、`a_resize_deferred_by_a_control_action_grace_is_written_on…`、`dragging_off_the_button_cancels_the_press`。
- `tests/control/z_order_guard.rs`：`the_z_order_guard_*`（4 个）、`a_window_in_front_that_does_not_cover_the_pointer_never_m…`、`a_lower_layer_window_listed_before_the_stand_in_does_not_…`、`a_window_behind_the_stand_in_does_not_mask_it`、`a_higher_layer_window_masks_the_stand_in_whatever_the_enu…`、`a_fully_transparent_window_does_not_mask_the_stand_in`、`an_own_process_window_that_is_not_a_stand_in_never_masks`、`an_unreadable_window_order_fails_open_and_is_diagnosed_on…`、`a_window_in_another_space_never_masks_the_stand_in`、`system_windowserver_windows_never_mask_a_slot_dra…`、`offscreen_and_other_space_windows_never_mask_a_slot_dra…`、`a_click_delivered_elsewhere_does_not_start_a_hand…`（约 14 个，来自 `control.rs`、`control_2.rs`、`control_3.rs`）。
- `tests/control/window_controls.rs`：`clicking_the_minimize_control_minimizes_without_moving_th…`、`a_disabled_or_missing_minimize_button_never_dispatches`、`a_minimize_write_returns_without_activating_or_pressing`、`a_refused_minimize_write_presses_the_button_from_the_engi…`、`a_late_minimize_fact_confirms_without_pressing`、`an_absent_minimize_fact_presses_once_and_is_diagnosed`、`a_timed_out_button_is_diagnosed_once_and_does_not_block`、`a_disabled_or_missing_close_button_never_dispatches_close`、`capability_probing_is_bounded_and_never_runs_on_the_point…`（9 个，来自 `control_3.rs`）。
- `tests/control/fullscreen_menu.rs`：`a_disabled_or_missing_fullscreen_button_never_dispatches`、`an_absent_fullscreen_fact_presses_the_button_from_the_eng…`、`a_click_outside_the_menu_closes_it_and_returns_to_the_ord…`、`choosing_the_menu_entry_enters_fullscreen_once`、`dragging_off_a_menu_row_cancels_it`、`a_menu_entry_disabled_by_a_new_capability_read_never_disp…`、`a_space_switch_and_a_dismissal_close_the_menu`、`the_menu_path_never_reads_accessibility`、`a_control_action_outside_the_pointer_space_is_refused`、`a_menu_click_outside_the_pointer_space_is_refused`、`a_vanished_window_closes_its_menu`、`a_missing_fullscreen_capability_closes_an_open_menu`、`clicking_a_button_while_the_menu_is_open_closes_the_menu_…`（13 个，来自 `control_4.rs`）。
- `tests/display/focus_display_target.rs`：`focus_display_uses_the_owner_rule_when_two_displays_show_…`、`focus_display_skips_wrong_space_and_unreadable_membership…`、`focus_display_skips_a_candidate_that_vanishes_before_acti…`、`focus_display_skips_unreadable_windows_before_the_frontmo…`、`focus_display_ignores_non_normal_layer_windows_in_front`、`focus_display_all_vanished_candidates_fall_back_to_pointe…`、`focus_display_upserts_a_new_frontmost_window_into_an_exis…`、`focus_display_activates_the_frontmost_managed_window_in_t…`（8 个，来自 `display_2.rs`）。
- `tests/display/focus_display_direction.rs`：`focus_display_direction_on_single_display_returns_no_neig…`、`focus_display_same_display_noop_does_not_store_focus_disp…`、`focus_display_activation_and_pointer_failures_leave_local…`、`focus_display_activates_floating_container_when_target_tr…`、`focus_display_falls_back_to_the_next_live_window_after_th…`、`focus_display_activates_the_focused_window_in_the_target_…`、`focus_display_never_switches_any_display_space`、`focus_display_activates_a_window_on_the_direction…`（8 个，来自 `display.rs`、`display_3.rs`）。
- `tests/display/focus_display_failures.rs`：`focus_display_activates_the_target_window_without_moving_…`、`focus_display_on_an_empty_display_moves_only_the_pointer`、`focus_display_fails_when_the_target_space_is_unreadable`、`focus_display_remembered_display_wins_over_the_active_one`、`focus_display_missing_exact_id_fails_without_side…`、`focus_display_on_a_fullscreen_sibling_moves_only_the_poin…`（6 个，来自 `display_3.rs`、`display_4.rs`）。
- `tests/display/two_display_sync.rs`：`replugging_a_display_only_rereads_facts_and_resto…`、`a_vanished_space_keeps_its_known_state_and_index_…`、`display_change_exit_retries_after_the_display_inv…`、`two_screens_publish_owner_frame_geometry_and_one_…`、`an_unchanged_two_display_sync_does_not_rewrite_th…`、`a_managed_window_visible_on_a_secondary_display_i…`、`a_rebuild_after_a_display_change_registers_the_target_of_…`、`the_rule_display_falls_back_to_the_focus_display_when_no_…`（8 个，来自 `display.rs`、`display_4.rs`）。
- `tests/display/focus_adoption.rs`：`system_focus_can_adopt_a_window_on_another_visibl…`、`first_adoption_writes_no_geometry_and_uses_the_ow…`（2 个，来自 `display.rs`）。
- `tests/drag/slot_drag_commit.rs`：`slot_drag_swaps_only_source_and_target_and_commits_once_i…`、`slot_drag_does_not_arm_when_occlusion_inventory_is_unread…`、`invalid_slot_drag_release_has_no_effect_and_reopens_the_g…`、`slot_drag_without_a_target_cancels_and_reopens_the_gate`、`a_screen_covering_source_keeps_its_drag_outline_surface`、`a_slot_drag_mouseup_swap_animates_the_swapped_win…`、`a_slot_drag_commit_mid_animation_retargets_the_ru…`、`slot_drag_rejects_floating_and_ignored_window_occlusion`（8 个，来自 `drag.rs`、`drag_2.rs`、`drag_4.rs`）。
- `tests/drag/slot_drag_cancel.rs`：`cancelling_an_invisible_space_slot_drag_clears_that_overl…`、`slot_drag_any_tracked_window_loss_cancels_before_release`、`slot_drag_profile_change_cancels_before_the_old_target_ca…`、`slot_drag_source_disappearance_cancels_without_commit_or_…`、`slot_drag_lifecycle_interruptions_cancel_and_release_the_…`、`changing_one_visible_display_space_does_not_cance…`（6 个，来自 `drag.rs`、`drag_3.rs`）。
- `tests/drag/native_press_gate.rs`：`a_native_press_on_a_managed_window_closes_the_drag_gate`、`a_press_on_an_unmanaged_or_own_window_never_closes_the_ga…`、`a_stand_in_under_the_pointer_never_arms_a_native_press`、`mouse_up_after_a_native_drag_converges_in_one_pass`、`a_second_mouse_down_while_a_native_press_is_live_is_refus…`、`mouse_up_ordering_with_slot_drag_keeps_producers_independ…`、`cancel_all_pointer_interactions_releases_a_native_press`、`a_space_change_outside_the_press_space_cancels_the_native…`、`an_unreadable_hit_test_order_leaves_the_gate_open`、`manual_reconcile_forces_the_native_press_gate_open`、`a_force_release_keeps_a_live_slot_drag_gated`、`manual_reconcile_queues_behind_a_gate_and_disable…`（12 个，来自 `drag.rs`、`drag_4.rs`、`drag_5.rs`）。
- `tests/drag/drag_diagnostics.rs`：`the_e2e_debug_gate_rides_the_producer_counts`、`a_long_lived_native_press_reports_once_after_ten_seconds`、`a_fresh_native_press_reports_no_overdue_diagnostic`、`native_drag_does_not_rewrite_the_window_until_mouse_up`、`slot_drag_gate_still_commits_one_interactive_layout_throu…`、`an_unreadable_hit_test_inventory_clears_the_difference_an…`、`enter_down_up_and_leave_drive_the_three_grip_states_throu…`（7 个，来自 `drag_5.rs`）。
- `tests/floating/floating_writes.rs`：`a_refused_floating_write_is_an_outcome_not_a_transport_fa…`、`a_partial_floating_write_is_reported_as_a_clamped_actual_…`、`floating_move_reports_no_focus_refusal_and_unreadable_geo…`、`floating_move_reports_clamping_and_still_writes_the_targe…`、`floating_move_reports_a_platform_clamp_from_the_observed_…`、`a_zero_floating_move_is_a_noop_and_a_platform_refusal_is_…`、`floating_move_fails_when_the_target_becomes_unreadable_af…`、`subpoint_floating_moves_write_once_and_oversized_windows_…`、`move_and_resize_use_the_focused_float_and_report_…`（9 个，来自 `floating.rs`、`floating_2.rs`）。
- `tests/floating/floating_focus_and_order.rs`：`floating_raise_is_bottom_to_top_and_active_float_is_activ…`、`active_floating_settle_rejects_reentrant_focus_toggle_and…`、`moving_a_floating_container_to_another_space_keeps_it_flo…`、`hidden_space_floating_containers_are_removed_when_their_w…`、`returning_to_a_space_restores_its_floating_focus`、`floating_focus_rejects_display_move_without_side_effects`（6 个，来自 `floating_2.rs`）。
- `tests/floating/tiling_toggle.rs`：`toggling_a_tiled_window_to_floating_reflows_the_c…`、`toggling_a_floating_window_back_to_tiling_restore…`、`empty_and_float_only_screens_publish_no_handles`、`toggling_a_parked_window_to_floating_restores_it_…`、`a_floating_removal_in_a_background_pass_defers_no…`、`graceful_restore_includes_managed_floating_window…`、`externally_moved_user_floating_container_stays_floating_i…`、`a_non_resizable_window_moving_to_another_space_joins_its_…`、`a_user_toggle_adopts_a_rule_ignored_window_as_floating`（9 个，来自 `floating.rs`、`floating_3.rs`）。
- `tests/floating/floating_rules.rs`：`a_floating_rule_applies_once_to_a_new_window_and_the_user…`、`a_floating_window_migrates_as_a_floating_container`、`a_failed_space_and_floating_action_rolls_the_floating_ove…`（3 个，来自 `floating_3.rs`）。
- `tests/floating/floating_hotkeys.rs`：`directional_hotkey_moves_a_floating_window_by_the…`、`a_floating_directional_hotkey_does_not_inherit_a_…`、`repeated_keydowns_submit_one_independent_configur…`（3 个，来自 `floating.rs`）。
- `tests/focus/focus_command_surfaces.rs`：`focus_command_activates_the_winner_and_presents_t…`、`disabled_backdrop_config_presents_no_focus_surfac…`、`focus_command_presents_tree_geometry_before_known…`、`focus_command_presents_tree_geometry_while_snapsh…`、`focus_command_keeps_tree_geometry_when_coverage_f…`、`focus_command_hides_for_a_known_full_screen_fact`、`focus_command_hides_for_a_known_screen_covering_f…`、`focus_command_uses_the_latest_remembered_coverage`（8 个，来自 `focus.rs`）。
- `tests/focus/focus_adoption.rs`：`system_activation_adopts_background_focus_while_s…`、`application_activation_adopts_the_live_focus_with…`、`a_live_focus_adoption_is_not_undone_by_a_stale_ba…`、`an_unreadable_live_focus_read_keeps_the_previous_…`、`system_activation_without_a_background_focus_fact`、`membership_change_with_unreadable_focus_keeps_the…`（6 个，来自 `focus.rs`）。
- `tests/focus/background_focus_adoption.rs`：`background_focus_adoption_follows_a_changed_focused_windo…`、`background_focus_adoption_raises_the_floating_layer_like_…`、`background_focus_adoption_ignores_suppressed_system_focus…`、`background_focus_adoption_clears_suppression_when_a_new_f…`、`unreadable_focus_is_retried_a_bounded_number_of_times_and…`、`focus_command_in_the_visible_space_activates_without_swit…`、`focus_command_refuses_activation_when_the_live_space_is_u…`、`ax_focus_in_an_invisible_space_keeps_the_visible_space_an…`、`background_focus_in_an_invisible_space_cannot_move_the_cu…`、`ax_focus_in_a_visible_space_still_updates_focus_and_its_d…`、`repeated_ax_focus_in_the_same_invisible_space_is_diagnose…`、`system_activation_fast_path_still_requeues_the_full_recon…`（12 个，来自 `focus.rs`、`focus_2.rs`）。
- `tests/fullscreen/fullscreen_spaces.rs`：`a_display_showing_a_fullscreen_space_refuses_the_…`、`an_unconfirmed_fullscreen_clears_on_timeout_and_i…`、`the_is_full_screen_fact_confirms_and_clears_the_g…`、`fullscreen_removes_the_window_and_dismisses_the_s…`、`a_fullscreen_window_matches_now_and_a_class_actio…`、`a_fullscreen_window_defers_a_space_move_until_it_…`、`adopt_existing_true_defers_a_fullscreen_startup_w…`、`a_fullscreen_startup_window_retries_after_leaving`（8 个，来自 `fullscreen.rs`）。
- `tests/fullscreen/fullscreen_siblings.rs`：`a_fullscreen_sibling_still_tiles_the_other_display`、`one_display_in_fullscreen_does_not_pause_the_engine`、`leaving_fullscreen_readopts_the_window_and_leaves_the_sib…`、`a_fullscreen_active_display_never_becomes_the_engine_curr…`（4 个，来自 `fullscreen_2.rs`）。

主题目录的 `mod.rs` 只写 `mod xxx;` 声明，原 `commands.rs`、`control.rs`、`display.rs`、`drag.rs`、`floating.rs`、`focus.rs`、`fullscreen.rs` 变成 `commands/mod.rs` 等，保留其中未被迁移的用例直到全部迁完。

## 背景

- 这 7 个主题共 21 个分块、8,245 行。切分理由是「每个文件到 480 行就换下一个编号」，所以同一主题（例如 `commands_5/6/7` 的「跨显示器/跨 Space 移动后跟随焦点」）被切成三段，`commands_8.rs` 只剩 2 个用例 85 行、`fullscreen_2.rs` 只剩 4 个用例 213 行。
- 父模块用 `#[path]`/`mod xxx_2;` 挂载这些分块，`use super::*` 让分块共享 `tests/mod.rs` 的导入；迁移进子目录后每层需要多一级 `super::`。
- 迁移后每文件远低于 1000 行（Ticket 01 的纯测试上限），目测目标文件都在 150–500 行区间。

## 修复

- 新建 `tests/commands/`、`tests/control/`、`tests/display/`、`tests/drag/`、`tests/floating/`、`tests/focus/`、`tests/fullscreen/` 七个目录与其 `mod.rs`。
- 按上表把用例逐条移入目标文件（`git mv` + 内容剪切，不重写用例体）；只允许的改动：`use super::super::…` 深度、把跨文件共享的辅助函数放宽到 `pub(super)`/`pub(crate)`、把原先定义在分块里的局部辅助 `fn` 挪到对应目标文件或 `tests/support/`。
- 删除 21 个数字后缀分块，同步从 `scripts/numbered-module-baseline.txt` 删掉 21 条（61 → 40）。
- `.scratch/rust-core-rewrite/test-ledger.toml`：把这 7 个主题相关 suite 的 `path` / `replacement` 指向新文件；`scripts/check-ledger --staged` 必须通过。

## 测试范围

```shell
cargo test -p spool-daemon
./scripts/check-ledger --staged
./scripts/check-file-policy .
```

覆盖：

- `cargo test -p spool-daemon` 通过；用例总数与迁移前一致（执行者把迁移前后的 `cargo test -p spool-daemon -- --list | wc -l` 记进 evidence）。
- `./scripts/check-ledger --staged` 通过（账本引用的测试身份全部存在）。
- `./scripts/check-file-policy .` 无 FAIL；`scripts/numbered-module-baseline.txt` 剩 40 条。
- `rg 'commands_[0-9]|control_[0-9]|display_[0-9]|drag_[0-9]|floating_[0-9]|focus_[0-9]|fullscreen_[0-9]' crates/spool-daemon/src` 无输出。

## 真机验收

只移动测试代码，不改产品运行时行为，不登记真机项。

## 验收

- [ ] 21 个数字后缀分块被 7 个主题目录下的命名文件取代
- [ ] 用例数不变（`cargo test -p spool-daemon -- --list` 前后一致，数值记入 evidence）
- [ ] `scripts/numbered-module-baseline.txt` 删除 21 条，剩 40 条
- [ ] `.scratch/rust-core-rewrite/test-ledger.toml` 同步，`./scripts/check-ledger --staged` 通过
- [ ] `cargo test -p spool-daemon` 与 `./scripts/check-file-policy .` 全绿
