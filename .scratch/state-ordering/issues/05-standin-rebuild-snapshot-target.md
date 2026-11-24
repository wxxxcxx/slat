# 05: 重建替身时按当前布局重算截图目标，而不是复用 dismiss 时的目标

Status: ready-for-agent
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

- [ ] 显示器变化后重建：`present` 的 rect 与注册的 `SnapshotTarget` 来自同一次布局投影
      （`best_capture_size` 与新 rect 的比例一致）。
- [ ] 重建时窗口已不再是 proxy：不注册目标，下一次布局趟按 Normal 呈现。
- [ ] 重建失败（无 cached rect）的 abandon 路径不变。
- [ ] `cargo test -p spool-daemon`、`cargo test -p spool-domain` 通过。

## 测试范围

- `crates/spool-daemon/src/engine_host/tests.rs`：新增一条"布局矩形变化 → 替身 Space 不匹配 →
  重建"的用例，断言 fake `StandInPresenter` 收到的 `register_snapshot` 目标与 `present` 的 rect
  比例一致；同时断言旧的 `best_capture_size` 没有被使用。
- 既有 standin-space 用例（重建、abandon、rect 两级收敛）必须保持通过。

## 真机项（待人工验收）

- [ ] `RM-CAPTURE-001`（ScreenCaptureKit 与替身生命周期）— 待人工验收
- [ ] `RM-DISPLAY-002`（物理拔插显示器）— 待人工验收
