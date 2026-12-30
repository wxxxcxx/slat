# 05: Engine 时间线与插值（fake Platform 验证）

Status: resolved
Blocked by: 04 单 tick 调度器收拢 daemon 定时器
Requires: none

**需要构建：** 在 slat-engine 内实现替身飞行的完整时间线：起飞、重定向、打断续飞、端点落地、缓动与透明度数学。每 tick 用注入 now 算出中间帧并经 place(Moving, frame) 发给平台，端点发 place(Arrived, frame)。本票只用 fake Platform 验证时间线数学与帧序列，不切换真实路径、不触碰旧替身宿主或 NSAnimationContext，避免一次性切换后返工。

- [x] 假时间测试断言逐帧帧序列、缓动/透明度、打断续飞、时长到期精确落位。
- [x] 相同输入序列与时间步进结果完全可复现。
- [x] 同目标同 phase 的 place 为 no-op，不重启过渡。
- [x] 真实实现路径仍未切换，现状行为不变，相关测试通过。

## Answer

- 动画数学（`crates/slat-engine/src/animation.rs`）：新增 `ease_standin_flight`（从
  `system_standin/port.rs` 迁入的 cubic-bezier `(0.33, 1.0, 0.68, 1.0)`，固定 60 步二分求解保证可复现）、
  `STANDIN_FLIGHT_EASING_CONTROL_POINTS` 与 `interpolate_opacity`（线性 + 端点 clamp）；保留既有
  `ease_out_cubic` / `interpolate_frame` 供 domain 适配层继续使用。
- 时间线（`crates/slat-engine/src/timeline.rs`）：`FrameTimeline` 持有每窗飞行（起止帧、注入的
  `started_at`、可选 `OpacityFade`）。
  - 起飞 `begin` / `begin_with_opacity`：首 tick 发 `Moving(from)`；重定向以当前采样帧（与当前透明度）
    为新起点，不回跳旧起点；同目标（及同 opacity）重复调用为 no-op，不重置 `started_at` 或 deadline。
  - 逐 tick `advance(now)` 用注入 `now` 采样缓动帧与透明度，按句柄序输出 `TimelineFrame::Moving`；
    时长到期或超时输出 `TimelineFrame::Arrived`，携带精确目标帧与淡入淡出终值，并移除飞行。
  - 打断/续飞：`interrupt(window, now)` 停止飞行并返回当前帧、目标与「当前透明度 → 原终点」剩余 fade
    的 `InterruptedFlight`；`resume(interrupted, target, now)` 从被打断的可见帧继续飞向最新目标。
  - `TimelineFrame` 增加 `opacity: Option<f64>`，`FrameTimeline` 增加 `sample_at` 采样（帧与透明度）；
    `Engine` 本票只把 `frame` 经 `place(Moving/Arrived, frame)` 发出，透明度留待 ticket 07 接入实现包。
- fake Platform 验证（`crates/slat-engine/src/tests/`）：
  - `animation.rs`：`standin_flight_easing_matches_the_cubic_bezier_curve`、
    `opacity_interpolation_is_exact_at_the_endpoints_and_clamped`。
  - `timeline.rs`：`timeline_takeoff_advances_the_eased_frame_sequence_and_lands_exact`、
    `timeline_overshoot_clamps_to_the_exact_target_frame`、
    `timeline_repeats_of_the_same_target_and_opacity_are_noops`、
    `timeline_retarget_continues_from_the_current_visible_frame`、
    `timeline_opacity_rides_the_same_eased_progress_as_the_frame`、
    `timeline_interrupt_stops_and_resume_continues_from_the_interrupted_frame`、
    `timeline_step_sequence_is_reproducible_for_identical_inputs`。
  - `engine.rs`（fake `Platform`，`place` 按声明式幂等 no-op 记录实际生效写入）：
    `fake_time_engine_places_eased_moving_frames_and_lands_the_exact_endpoint`、
    `fake_time_engine_same_target_and_phase_is_noop_and_never_restarts`、
    `fake_time_engine_retarget_continues_from_the_current_visible_frame`、
    `fake_time_engine_frame_sequence_is_reproducible_for_identical_inputs`。
- 范围：本票只改 `slat-engine` 及其测试与 `scripts/check-workspace` 的 façade 期望；未触碰
  `slat-platform` / `standin_host` / `NSAnimationContext` 真实实现路径，daemon 仍以
  `write_desired = false` 运行旧路径。未迁移/删除既有测试，`test-ledger.toml` 无需更新。
- 验证：`cargo test -p slat-engine`（42 passed）；`cargo test --workspace` 全绿（log
  `/tmp/slat-workspace-test.log`，各 suite `test result: ok`，无 FAILED/panicked）；
  `./scripts/check-workspace`、`./scripts/check-doc-contracts`、`./scripts/check-file-policy`、
  `cargo fmt --all`、`git diff --check` 通过。未运行真机测试（本票无真机项）。
