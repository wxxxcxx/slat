# 05 — 测试分块第三批：`space` / `standin` / `transition` / `writes`（清空数字后缀基线）

Status: ready-for-agent
Blocked by: 04
Requires: none

Type: task

## 目标

把最后 18 个数字后缀测试分块按**被测行为**重切进命名目录，测试体字节级不变；完成后 `scripts/numbered-module-baseline.txt` 只剩注释，Ticket 01 的禁令对全仓生效：

| 现有分块 | 行数 | 用例 | 目标模块 |
| --- | --- | --- | --- |
| `space_2.rs` … `space_7.rs`（6 个） | 2,361 | 42 | `tests/space/` |
| `standin_2.rs`（1 个） | 177 | 4 | `tests/standin/` |
| `transition_2.rs` … `transition_9.rs`（8 个） | 3,210 | 35 | `tests/transition/` |
| `writes_2.rs` … `writes_4.rs`（3 个） | 986 | 18 | `tests/writes/` |

用例数按现有 `#[test]` 标注粗计，权威口径是 `.scratch/rust-core-rewrite/test-ledger.toml`。`transition_8.rs` 里 25 个 `fn` 大多是 `impl PlatformPresenter for …` 的方法，真正的用例只有 1 个，迁移时要把这个 fake presenter 整体搬到 `tests/support/` 或 `tests/transition/fakes/`，不要把它当成 25 个用例。

主题目录内的建议切法：

- `tests/space/visible_sync.rs`：`a_space_switch_lands_the_leaving_transitions_on_t…`、`display_change_exit_keeps_a_space_whose_display_r…`、`a_space_change_reregisters_the_observed_applicati…`、`each_display_current_visible_space_gets_a_full_la…`、`visible_space_sync_restores_handles_for_the_activ…`、`a_space_reported_by_two_displays_publishes_only_t…`、`a_duplicate_space_hits_handles_only_inside_the_ac…`、`a_duplicate_space_moves_its_owner_when_the_active…`、`visible_handle_sync_updates_every_visible_space_witho…`、`visible_handle_sync_clears_a_visible_space_without_ti…`、`explicit_space_switch_keeps_the_departed_space_handle…`、`a_space_switch_preserves_each_spaces_stand_ins_for_re…`、`space_switch_keeps_offscreen_inactive_space_standins_…`（13 个，来自 `space.rs`、`space_2.rs`、`space_3.rs`）。
- `tests/space/switch_errors.rs`：`unreadable_displays_hide_every_space_backdrop_without…`、`repeated_pointer_space_refusals_collapse_into_one_not…`、`an_unreadable_pointer_space_guard_still_reports_an_er…`、`an_unreadable_pointer_space_still_reports_an_error`、`switch_space_platform_failures_do_not_mutate_engine_l…`、`unsupported_window_space_bridge_does_not_mutate_the_c…`、`an_unreadable_candidate_space_fails_open_and_is_diagn…`、`a_space_switch_with_unreadable_ax_facts_keeps_the_cha…`、`an_unreadable_display_space_inventory_defers_the_inde…`、`an_unreadable_space_id_inventory_defers_and_a_readabl…`（10 个，来自 `space_3.rs`、`space_4.rs`、`space_6.rs`、`space_7.rs`）。
- `tests/space/switch_targets.rs`：`switch_space_target_updates_the_focus_display_space_a…`、`space_switch_passes_the_configured_mode_to_the_platfo…`、`every_space_switch_mode_reaches_the_platform_with_its…`、`space_index_switches_to_the_nth_space_and_an_out_of_r…`、`switch_space_to_empty_secondary_space_keeps_focus_dis…`、`switch_space_target_activates_the_active_leaf_of_reme…`、`switch_space_platform_noop_commits_local_state_and_re…`、`relative_space_switch_steps_onto_a_fullscreen_neighbo…`、`focus_display_empty_target_warps_pointer_and_persists…`（9 个，来自 `space_4.rs`、`space_5.rs`）。
- `tests/space/tree_payload.rs`：`tree_payload_reports_remembered_focus_for_each_initia…`、`tree_payload_falls_back_when_hidden_space_focused_con…`、`tree_payload_exposes_namespaced_container_ids_and_str…`、`tree_payload_marks_only_the_active_floating_container…`（4 个，来自 `space_4.rs`、`space_5.rs`）；`focused_window`、`collect_focused` 两个递归辅助 `fn` 留在本文件。
- `tests/space/standin_and_rebuild.rs`：`a_misplaced_standin_is_dismissed_and_rebuilt_once_in_…`、`a_persistently_unreadable_standin_space_escalates_to_…`、`a_target_space_visibility_flip_allows_a_new_rebuild_r…`、`a_window_that_moved_while_pending_rebuilds_in_its_cur…`、`space_change_never_presents_surfaces_for_a_space_no_d…`、`a_second_display_move_into_the_same_space_restores_th…`（6 个，来自 `space_5.rs`、`space_6.rs`）。
- `tests/space/multi_display_sync.rs`：`multi_display_sync_restores_the_space_the_pass_starte…`、`multi_display_sync_prefers_the_active_display_space_o…`、`multi_display_sync_falls_back_to_the_active_space_rea…`、`multi_display_sync_diagnoses_a_restore_with_no_readab…`（4 个，来自 `space_6.rs`）。
- `tests/space/space_index_rules.rs`：`a_space_index_rule_moves_a_new_window_only_after_memb…`、`a_space_index_out_of_range_fails_with_a_diagnostic_an…`、`a_space_index_resolves_against_the_windows_owner_disp…`、`moving_a_container_to_a_lower_numbered_space_moves_in…`（4 个，来自 `space_3.rs`、`space_6.rs`、`space_7.rs`）。
- `tests/standin/rebuild_lifecycle.rs`：`three_failed_rebuilds_abandon_the_window_with_a_s…`、`a_correctly_placed_standin_stays_quiet_on_the_def…`、`dismiss_all_and_stop_clear_pending_rebuilds`、`a_window_that_stops_being_a_proxy_drops_its_pendi…`、`a_rect_mismatch_rewrites_the_standin_frame_once_a…`、`a_second_rect_mismatch_dismisses_and_rebuilds_fro…`、`a_persistently_clamped_rect_abandons_after_three_…`、`a_rebuilt_standin_reuses_the_capabilities_already_rea…`、`a_closed_window_dismisses_its_standin`、`disabling_the_feature_restores_the_plain_standin`、`minimizing_clears_grace_and_dismisses_the_standin_the…`（11 个，来自 `standin.rs`、`standin_2.rs`）。
- `tests/transition/flight_and_landing.rs`：`a_refused_transition_landing_keeps_the_cover_and_reco…`、`a_window_that_vanishes_mid_animation_cancels_the_time…`、`a_window_minimized_mid_animation_cancels_the_timeline`、`a_display_change_resolves_transitions_on_the_display_…`、`a_fullscreen_space_does_not_interrupt_its_animating_w…`、`an_unobtainable_target_restores_the_pre_animation_fra…`、`a_refused_landing_keeps_the_cover_and_lets_reconcile_…`、`an_unobtainable_target_with_a_refused_restore_is_diag…`、`an_application_termination_mid_animation_drops_the_ti…`（9 个，来自 `transition_2.rs`、`transition_3.rs`）；`seed_two_flights`、`seeded_flight_frames` 两个夹具函数跟着调用方走，或提升到 `tests/support/`。
- `tests/transition/retarget_and_swap.rs`：`a_swap_during_an_animation_retargets_to_the_latest_la…`、`a_manual_reconcile_animates_the_corrected_window_and_…`、`a_no_change_event_storm_presents_nothing`、`a_display_change_animates_the_surviving_displays_refl…`、`a_closed_windows_neighbours_animate_into_the_freed_sp…`、`a_minimized_windows_neighbours_animate_into_the_freed…`、`hiding_an_app_animates_the_surviving_windows_reflow`、`a_second_closure_mid_animation_retargets_the_running_…`、`a_display_change_rescues_a_parked_window_without_a_la…`、`rapid_repeated_swaps_execute_every_command_and_land_o…`、`same_key_mid_flight_chains_zero_steps_from_the_in_fli…`（11 个，来自 `transition_4.rs`、`transition_5.rs`、`transition_6.rs`、`transition_7.rs`）。
- `tests/transition/commands_and_covers.rs`：`a_closed_transition_switch_writes_the_swap_instantly`、`a_transition_cover_walks_the_existing_space_mismatch_…`、`a_closed_transition_switch_writes_the_command_entries…`、`a_refused_restore_keeps_the_preexisting_proxy_cover`、`a_space_transition_does_not_make_an_untouched_rule_lo…`、`an_insert_animates_changed_windows_through_standins_a…`、`a_ratio_shortcut_animates_changed_windows_and_persist…`、`a_slot_profile_reset_animates_the_whole_space_at_once`、`a_floating_move_keeps_the_application_animation_switc…`（9 个，来自 `transition_3.rs`、`transition_6.rs`、`transition_7.rs`）。
- `tests/transition/resident_proxy.rs`：`a_swap_flight_cancels_before_it_animates_and_flies_th…`、`resident_proxy_swap_flies_the_proxy_tween_without_rep…`、`resident_proxy_second_swap_mid_flight_retargets_to_th…`、`resident_proxy_swap_with_fitting_limits_lands_the_rea…`、`a_space_interrupt_leaves_resident_real_windows_parked…`、`resident_cover_completion_lifts_the_resize_parking_su…`（6 个，来自 `transition_8.rs`、`transition_9.rs`）；`proxy_scenario` 夹具留在本文件。
- `tests/transition/fakes/coverage_presenter.rs`（新）：`transition_8.rs` 里那 25 个 `fn` 全是 `impl PlatformPresenter for CoveragePresenter` 的方法（`present`、`dismiss`、`reveal_real`、`set_controls_visible`、`present_controls`、`present_control_menu`、`register_snapshot`、`animate_stand_in_frame`、`cancel_stand_in_animation`、`drain_completed_stand_in_animations`、`start`、`stop`、`drain_events`、`dismiss_all`、`retain_presented`、`set_visible_windows`、`stand_in_at`、`stand_in_rect`、`standin_window_number`、`presented_windows`、`set_transition_resize_parking_suppressed`、`presented_standins`、`standin_content`、`standin_snapshot_target`、`standin_window_frame`），整份搬进这个文件，保持 `pub(crate)` 可见性；这不是用例，不计入用例数。
- `tests/writes/echo_suppression.rs`：`floating_move_echo_suppression_stays_window_scoped_ty…`、`settled_layout_writes_suppress_their_own_geometry_ech…`、`a_geometry_echo_expectation_expires_with_the_burst_wi…`、`a_settled_tiled_write_stays_instant_and_a_park_keeps_…`、`every_tiled_entry_writes_through_the_instant_port`、`a_tiled_write_arms_only_the_instant_echo_burst`、`an_absorbed_layout_geometry_echo_leaves_one_info_diag…`、`facts_that_are_not_absorbed_leave_no_echo_diagnostic`、`an_echo_whose_window_server_frame_matches_the_write_i…`、`an_echo_whose_window_server_frame_contradicts_the_wri…`、`a_geometry_fact_outside_the_echo_round_is_untouched`、`an_echo_without_a_recorded_expectation_is_absorbed_wi…`、`an_echo_with_an_unreadable_window_server_frame_is_abs…`、`a_rejected_layout_write_does_not_seed_geometry_echo`（14 个，来自 `writes_2.rs`、`writes_3.rs`）。
- `tests/writes/write_paths.rs`：`a_tween_echo_absorbs_a_mid_flight_frame_and_expires_i…`、`a_window_gone_pass_direct_writes_the_survivors_and_ar…`、`the_instant_configuration_arms_the_burst_not_the_twee…`、`the_direct_write_switch_off_writes_instant_too`、`move_and_resize_facts_still_reconcile_instantly`、`a_lagged_removal_in_a_background_pass_defers_the_…`、`a_removal_in_a_window_gone_pass_does_not_defer_th_…`、`scripted_reconcile_writes_only_an_externally_disp…`、`scripted_resize_echo_does_not_swallow_a_later_rea…`、`directional_hotkey_floating_move_absorbs_its_echo`、`scripted_floating_move_preserves_layout_truth_and…`（11 个，来自 `writes.rs`、`writes_4.rs`）。

## 背景

- 最后 18 个分块、6,734 行，集中在 `space`（6 个）与 `transition`（8 个）两个最大的主题上：`transition_2.rs`…`transition_9.rs` 合计 3,210 行、35 个用例，`space` 合计 2,361 行、42 个用例。
- `transition_8.rs` 是机械切分的极端产物：248 行里 25 个 `fn` 是 fake presenter 的方法，只有 1 个真用例。
- 本票完成后 `scripts/numbered-module-baseline.txt` 只剩注释与说明，`scripts/check-file-policy` 的数字后缀禁令从此对全仓（含以后新增的 crate）生效。

## 修复

- 新建 `tests/space/`、`tests/standin/`、`tests/transition/`、`tests/writes/` 四个目录与各自的 `mod.rs`（必要时 `tests/transition/fakes/`）。
- 按上表移动用例与 fake presenter；`tests/mod.rs` 的 `mod space; mod standin; mod transition; mod writes;` 声明保持不动（主题目录接管同名模块）。
- 删除 18 个数字后缀分块，`scripts/numbered-module-baseline.txt` 从 21 条删到 0 条（只留注释）。
- 同步 `.scratch/rust-core-rewrite/test-ledger.toml` 的 `path` / `replacement`。
- 提交信息里注明「数字后缀基线已清空」。

## 测试范围

```shell
cargo test -p spool-daemon
cargo test --workspace
./scripts/check-ledger --staged
./scripts/check-file-policy .
./scripts/check
```

覆盖：

- `cargo test -p spool-daemon` 通过，用例总数与迁移前一致（前后 `-- --list` 计数写入 evidence）。
- `cargo test --workspace` 通过（本票是清理收尾，跑一次全量）。
- `./scripts/check-ledger --staged` 通过。
- `./scripts/check-file-policy .` 无 FAIL；`scripts/numbered-module-baseline.txt` 无条目。
- `find crates -name '*_[0-9]*.rs'` 无输出。
- `./scripts/check` 全绿。

## 真机验收

只移动测试代码，不登记真机项。

## 验收

- [ ] 18 个数字后缀分块被 4 个主题目录下的命名文件取代，`transition_8.rs` 的 fake presenter 搬进 `tests/transition/fakes/`
- [ ] 用例数不变（前后 `-- --list` 计数一致，数值记入 evidence）
- [ ] `scripts/numbered-module-baseline.txt` 清空到只剩注释
- [ ] `find crates -name '*_[0-9]*.rs'` 无输出
- [ ] `.scratch/rust-core-rewrite/test-ledger.toml` 同步，`./scripts/check-ledger --staged` 通过
- [ ] `cargo test --workspace`、`./scripts/check-file-policy .`、`./scripts/check` 全绿
