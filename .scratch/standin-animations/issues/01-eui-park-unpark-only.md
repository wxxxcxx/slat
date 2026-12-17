# Ticket 01: EUI 抑制精准收窄至仅停车（`Park`）与还原（`Unpark`）

- Status: ready-for-implementation
- Blocked by: none
- Requires: none
- Evidence: none

## 目标

将全仓 `AXEnhancedUserInterface`（EUI）临时关闭范围严格收窄到仅真实窗口的「停车（`Park`）」与「还原（`Unpark`）」两种操作，彻底移除时间线级长期 EUI 抑制与普通 `Place` 写操作的默认 EUI 抑制。

## 范围

1. `spool-domain::ports::write`：
   - 在 `WriteKind` / `WriteIntent` 中显式表达「还原（`Unpark`）」语义（例如 `WriteKind::Unpark` 或 `WriteIntent::unpark(frame)`，与 `WriteKind::Park` 并列），使其与普通 `WriteKind::Place` 在类型层面明确区分。
   - 所有将真实窗口从屏外停车位还原到屏幕内目标槽位的写入点（`layout/effect.rs` 的还原路径、landing / maximize exit / unpark 路径）改用 `Unpark`。
2. `spool-platform::system_window_writer` & `accessibility::enhanced_ui_guard`：
   - `WindowWriting::write` 仅对 `WriteKind::Park` 与 `WriteKind::Unpark` 传递 `suppress = true`（调用 `with_enhanced_ui_suppressed`）；所有 `WriteKind::Place`（无论 `Instant` 还是 `Animated`）一律 `suppress = false`。
   - 删除 `enhanced_ui_guard` 中给逐帧时间线使用的 `begin_timeline` / `end_timeline`（及 `timelines` 持有集合），并移除 `WindowWriting` trait 与各 writer 透传栈中的 `begin_frame_timeline` / `end_frame_timeline` 方法。
3. 确定性单测：
   - 验证 `Park` 与 `Unpark` 触发单次 EUI 抑制与恢复；
   - 验证普通 `Place` 写操作不触发 EUI 读取或关闭；
   - 更新受影响的 `frame_animator_suppression` 与 `enhanced_ui_guard` 单测。

## 不做

- 本票不删除 `FrameAnimator.animations`（留待 Ticket 03）。
- 本票不修改替身样式或截屏降级（留待 Ticket 02）。
- 不做真机测试或修改 `.scratch/standin-animations/spec.md`。

## 真机验收

- [ ] 停车/还原（`Park`/`Unpark`）期间真实应用不出现自身变慢动画；普通布局写入与 `Animated` 时间线期间不关闭也不读取 `AXEnhancedUserInterface`（`RM-WRITE-001` / `RM-PERF-003` 相关观察）。待人工验收

## 验收标准

- [ ] 全仓仅 `WriteKind::Park` 与 `WriteKind::Unpark` 会调用 `with_enhanced_ui_suppressed`；`WriteKind::Place` 永不关闭 EUI。
- [ ] `begin_frame_timeline` / `end_frame_timeline` 及时间线级 EUI 持有机制已彻底删除。
- [ ] 对应单测覆盖 `Park` / `Unpark` 抑制与 `Place` 不抑制。
- [ ] `cargo fmt --check`、`cargo test --workspace`、`./scripts/check`、`./scripts/check-workspace`、`./scripts/check-file-policy` 全绿。
