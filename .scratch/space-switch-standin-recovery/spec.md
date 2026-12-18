# Fix Missing Resident Stand-In After System Space Switch (`Item 203`)

## 1. 背景与根因

通过系统快捷键切换 Space 再切回 Space 1 时，已停车的常驻替身窗口（`SnapshotProxy`）有时不再显示，导致真实窗口停在屏幕外、槽位留空：

1. **源头缺陷**：`transition/host.rs` 的 `finalize_interrupted_transition` 在 `interruption.landing == None`（常驻替身 cover-only 动画）被离开 Space 打断时，错误调用了 `standins.dismiss(window_id)` 与 `standins.unregister_snapshot(window_id)`，将单 Space 常驻替身主动 `orderOut` 并移出花名册。
2. **切回跳过**：切回 Space 1 后，`layout/settled/preview.rs` 见 `LayoutMemory` 中该窗口已是 `SnapshotProxy`（`already_applied == true`）而跳过 `prepare_effect`；`standins/space.rs` 又只扫描仍在 `presented_standins()` 中的替身，导致永久缺失。
3. **次生缺口与可观测性**：`standin_host/engine.rs` 的 `capture_failed` 在 `presented_rects` 为空时只打日志不重新呈现；`dump/window.rs` 的 `standin`/`onscreen` 只读 `LayoutMemory` 与真实窗快照，掩盖了代理窗口不在屏的事实。

## 2. 边界与约束

- **100% 保持单 Space 可见方案**：绝不修改 `can_join_all_spaces = false`（ADR-0024），替身窗口始终只绑定于其所属单个 Space。
- **不破坏临时过渡替身（`landing: Some(...)`）**：离开 Space 中断普通真窗的过渡动画仍按既有落地逻辑处理。

## 3. 修复规格

1. **源头修正（`finalize_interrupted_transition`）**：
   - 当 `interruption.landing` 为 `None`（常驻替身）时，**不再调用 `dismiss` 和 `unregister_snapshot`**；
   - 取消该窗口在途补间动画（停止时间线/淡出），将常驻替身保持在 `StandInMode::Resident` 并贴齐到最终目标槽位（保留在 `presented_rects` / `visible_windows` 与快照注册表中）。切走 Space 时由 macOS 单 Space 机制自动隐藏，切回原 Space 时原生直接显现。
2. **兜底不变量（`reconcile_standin_spaces`）**：
   - 对当前**可见 Space** 内 `LayoutMemory` 标记为 `SnapshotProxy` 的每个受管平铺窗口，若其不在 `presented_standins()` 中，自动在该可见 Space 上重新 `present`（或走既有 rebuild 路径）并注册快照，杜绝「真窗已 park、代理永久缺失」的静默空洞。
3. **`capture_failed` 状态一致**：
   - `standin_host/engine.rs` 处理截屏失败显示空白占位时，确保与 `ManagedStandIns` 内部状态一致（不出现日志声称展示占位但实际未呈现的分裂）。
4. **可观测性（`dump`）**：
   - `spool status --windows --json` 反映代理窗口实际是否已呈现（避免把仅存在 `LayoutMemory` 但未呈现的替身误报为正常在屏）。

## 4. 验证策略

- **确定性测试**：
  - 模拟系统 `SpaceChanged` 中断 `landing: None` 常驻替身过渡动画：断言替身未被 `dismiss` / `unregister_snapshot`，切回原 Space 后仍在 `presented_standins()` 中且位于目标槽位；
  - 模拟可见 Space 中 `LayoutMemory` 为 `SnapshotProxy` 但 `presented_standins()` 缺失：断言 `reconcile_standin_spaces` 自动补拉起替身；
  - 模拟 `capture_failed` 与 dump 输出校验；
  - 全量 7 条确定性门禁通过。
- **真机回归登记**：在 `docs/agents/real-machine-regression.md` 与 `scripts/real-machine-regression` 双向登记真机验收项（标记 `待人工验收`）。
