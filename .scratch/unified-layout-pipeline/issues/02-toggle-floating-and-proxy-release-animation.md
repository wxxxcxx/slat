# 02: 切换浮动与关闭平铺接入统一入口及替身代理释放动画

Status: ready-for-agent
Blocked by: 01
Requires: macos-27, gui-session, accessibility, screen-recording, skylight

**需要构建：** 修复切换浮动（`ToggleFloating`）时平铺窗口动画消失的问题，并将「替身代理窗（`SnapshotProxy` / parked）解除代理」时的恢复流程动画化：无论是平铺→浮动还是关闭/暂停平铺，替身代理窗都先由替身动画过渡到真实窗口的目标大小与位置，再将真实窗口 `unpark` 到替身正下方，最后替身淡出；同时彻底消除命令执行层中的裸写 `unpark`。

## 期望行为

- **平铺 ↔ 浮动（`ToggleFloating`）**：
  - 平铺层剩余窗口通过唯一布局入口的 `Cached` 模式重排，在可见 Space 上统一走替身动画补位（不再走 `apply_reflow_layout` + `Background` 瞬切）。
  - 浮动 → 平铺：刚加入平铺的窗口已有屏幕上可见起点，与被挤开的旧平铺窗口同步走替身动画滑入目标槽位。
  - 平铺 → 浮动：
    - 若该窗口原本正常显示在槽位内，原地变为浮动窗，不移动。
    - 若该窗口原本处于 `SnapshotProxy`（真实窗口被 parked 在屏幕外、由替身代理），不再裸调 `writer.write(unpark)`：替身先从当前槽位 rect **动画过渡到真实窗口的目标大小与位置**，动画结束时将真实窗口 `unpark` 到替身下方完全重合的位置，随后替身淡出并清理代理状态。
- **关闭/暂停平铺（`Toggle` 开→关）**：
  - 普通可见平铺窗原地不动；
  - 所有处于替身代理状态的 parked 窗口复用同一套替身释放动画（替身过渡到真实大小 → `unpark` 到替身下方 → 替身淡出），不再裸写 `unpark`；若平铺被关闭前动画尚未结束，仍需保证该释放动画完成落地（不被「tiling disabled」误杀导致窗口卡在屏幕外）。

## 不做什么

- 不修改浮动窗口自身的键盘移动/缩放。
- 不改变平铺→浮动时非代理可见窗口的原地位置。
- 不在本票运行真机测试；真机项标记 `待人工验收`。

## 验收标准

- [ ] `apply_reflow_layout` 移除或收编进唯一布局入口；`ToggleFloating` 在平铺→浮动与浮动→平铺两个方向上，平铺层受影响窗口均产生替身动画（`begins` 非空）。
- [ ] 命令执行层中 `ToggleFloating` 与 `Toggle(false)` 的裸写 `WriteIntent::unpark` 已移除，统一改为替身释放动画流程（替身过渡到真实窗口大小/位置 → 落地 `unpark` → 替身淡出）。
- [ ] 确定性测试覆盖：
  - 平铺→浮动时剩余平铺窗动画补位；
  - 浮动→平铺时新入窗与旧平铺窗同步动画；
  - 替身代理窗切去浮动时，替身先飞向真实大小/位置，落地后再 `unpark` 并淡出，不发生裸写瞬切；
  - 关闭平铺时，替身代理窗完成释放动画并安全 `unpark` 回到屏幕内，不会被 tiling-off 取消逻辑遗留在屏幕外。
- [ ] `cargo test -p spool-domain` 与 `cargo test -p spool-daemon` 全绿，`cargo fmt --all --check` 通过。
- [ ] 真机验证：切换浮动（含窄窗代理态切浮动）与开关平铺时，平铺补位与替身过渡→unpark→淡出无闪烁、无瞬切（`待人工验收`）。
