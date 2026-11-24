# 05: 重建替身时按当前布局重算截图目标，而不是复用 dismiss 时的目标

Status: resolved
Blocked by: none
Requires: none

**用户可见结果：** 显示器或分辨率变化后重建的替身，画面比例和新替身矩形一致；不会出现一次
"按旧尺寸抓取、再拉伸到新矩形"的错误画面。

**依据：** ADR-0032 约束 1；审计 V7。`rebuild_pending_standins` 用 `cached_rebuild_rect` 取新矩形，
却注册 dismiss 时捕获的 `entry.snapshot_target`
（`crates/spool-daemon/src/engine_host/standin_space.rs:456`；capture 在 `:388`）。

## 要做的

1. 重建注册前从 `LayoutMemory` 的当前状态重算 `SnapshotTarget`（与 `prepare_effect` /
   `LayoutEffect::SnapshotProxy` 同一来源），不要复用 `PendingRebuild::snapshot_target`。
2. 如果当前状态已不是 `SnapshotProxy`（例如 layout memory 被清），就不要注册截图目标；让下一次
   布局趟按新事实注册。
3. `PendingRebuild` 里的 `snapshot_target` 字段如不再需要就删除，避免留下第二份真相；如果保留，
   改名并注释"仅用于重建期间不清缓存"的用途。
4. 不要改 `MAX_REBUILDS_PER_RECONCILE` / abandon 语义。

## 验收

- [x] 显示器变化后重建：`present` 的 rect 与注册的 `SnapshotTarget` 来自同一次布局投影
      （`best_capture_size` 与新 rect 的比例一致）。
- [x] 重建时窗口已不再是 proxy：不注册目标，下一次布局趟按 Normal 呈现。
- [x] 重建失败（无 cached rect）的 abandon 路径不变。
- [x] `cargo test -p spool-daemon`、`cargo test -p spool-domain` 通过。

## 测试范围

- `crates/spool-daemon/src/engine_host/tests.rs`：新增一条"布局矩形变化 → 替身 Space 不匹配 →
  重建"的用例，断言 fake `StandInPresenter` 收到的 `register_snapshot` 目标与 `present` 的 rect
  比例一致；同时断言旧的 `best_capture_size` 没有被使用。
- 既有 standin-space 用例（重建、abandon、rect 两级收敛）必须保持通过。

## 真机项（待人工验收）

- [ ] `RM-CAPTURE-001`（ScreenCaptureKit 与替身生命周期）— 待人工验收
- [ ] `RM-DISPLAY-002`（物理拔插显示器）— 待人工验收

## Answer

替身重建现在从 Layout Memory 的当前投影重算截图目标，rect 与 `SnapshotTarget` 读自同一次
`LayoutEffect::SnapshotProxy`，不再复用 dismiss 时捕获的旧目标；`PendingRebuild` 里的第二份真相
已删除。

- `crates/spool-domain/src/layout.rs`：新增 `LayoutEffect::snapshot_target()`，`prepare_effect`
  与 `LayoutMemory::projected_snapshot_target()` 共用这一份"proxy 字段 → SnapshotTarget"的映射；
  `projected_snapshot_target` 只从 `last_applied` 投影，非 proxy 返回 `None`。
- `crates/spool-daemon/src/engine_host/standin_space.rs`：`PendingRebuild::snapshot_target` 字段与
  dismiss 时的 capture 删除；重建改用 `cached_rebuild_projection`，一次读取同一份 Layout Memory
  得到 `(rect, Option<SnapshotTarget>)`。目标为 `None`（记忆已不是 proxy）时不注册，留给下一次
  布局趟按新事实注册。`MAX_REBUILDS_PER_RECONCILE`、失败计数与 abandon 语义未改。
- `crates/spool-domain/src/layout.rs` 测试：`memory_projects_a_snapshot_target_only_while_the_window_is_a_proxy`
  —— proxy 投影出目标，切回 `PlaceRealWindow` 或未知窗口返回 `None`。
- `crates/spool-daemon/src/engine_host/tests.rs`：
  `a_rebuild_after_a_display_change_registers_the_target_of_its_own_layout_projection` ——
  替身在目标 Space 隐藏时被 dismiss，重建待办期间显示器缩小；下一次 tick 的布局趟按新矩形重排
  并注册新目标，重建随后 `present` 新矩形。断言最后注册的目标等于布局趟刚注册的目标、与旧目标
  不同、`target_aspect_ratio` 与 `best_capture_size` 的比例都等于 `present` 的 rect 比例，且旧的
  `best_capture_size` 未被使用。既有重建 / abandon / rect 两级收敛用例保持通过。
- 既有 `a_window_that_stops_being_a_proxy_drops_its_pending_rebuild` 仍覆盖"不再是 proxy 时不重建"；
  `retain` 按 `has_standin_proxy` 剪除待办，使重建阶段的 `None` 分支成为防御性兜底。

测试：`cargo test -p spool-domain`（226 passed）、`cargo test -p spool-daemon`（367 passed）、
`cargo test -p spool-platform`（146 passed）；`cargo fmt --all` 已运行。`RM-CAPTURE-001` /
`RM-DISPLAY-002` 未执行，保持 `待人工验收`。
