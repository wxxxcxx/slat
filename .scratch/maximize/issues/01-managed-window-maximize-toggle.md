# 01: Managed Window 的 Alt+Enter Maximize toggle

**需要构建：** 当 macOS 焦点窗口属于 Spool 管理的平铺或浮动窗口时，Alt+Enter 让该窗口铺满当前显示器 `visibleFrame`；再次触发恢复原布局。其他 Managed Window 使用现有 offscreen park 临时移开，菜单栏与 Dock 保留，且 Window Chain、Slot Profile、Focus Owner 与 Floating Layer 顺序不变。

**阻塞于：** 无（可立即开始）

**Status:** resolved

**Requires:** macos-27, accessibility, input-monitoring

**Evidence:** .scratch/maximize/evidence.json

- [x] `maximize` 作为 typed `HotkeyAction` / `HotkeyCommand` 与 bundled `alt+return` binding 存在；hotkey router 生成现有 `spool-rpc-v1` typed `maximize` RPC，generated Swift protocol 同步。
- [x] Alt+Enter 在焦点窗口受管时被精确匹配并消费一次；焦点窗口未受管时完全透传给前台应用。
- [x] 平铺焦点窗口进入 Maximize 后真实 frame 铺满当前显示器 `visibleFrame`，不进入原生 fullscreen，不调用 fullscreen/activation API。
- [x] 浮动焦点窗口同样进入 Maximize，并保留在 Floating Layer，`user_floating`、栈序与 MRU 序不变。
- [x] 进入时 Focus Owner 仍指向被放大窗口；Window Chain 内容与 Slot Profile 不变。
- [x] 当前 Space 中其他 Managed Window 使用既有 `offscreenCorner` 计算 offscreen frame 并 `park_interactive`；它们仍在管理集合内，Sheet/dialog 放行规则由 02 加厚。
- [x] 再次 Alt+Enter 退出：平铺窗口按当前 Window Chain + Slot Profile 重建几何；浮动窗口回到 Maximize Return Frame；临时停放窗口被拉回并按当前链重建。
- [x] 原本由替身覆盖的目标窗口遵循 `orderFront → 下一帧 frame write → dismiss stand-in`；写入失败保留替身，退出后若原本为替身则代理态仍成立。
- [x] 写入失败不等待、不回读；后续 dirty reconcile 对同一幂等目标再次写入。
- [x] Maximize 无动画，使用既有 `InstantTransition`。
- [x] domain、daemon、platform hotkey、IPC 的确定性测试通过；不删除或改名既有测试，如有覆盖账本变化在同一提交更新。
- [ ] 真机 Alt+Enter 消费/透传、AX frame 写入、WindowServer 层级与视觉空闲空隙：待人工验收。

## Answer

已实现 Managed Window 的 Alt+Enter Maximize toggle，并把瞬时状态限制在 `KnownSpaceState`：目标窗口仍属于原 Window Chain slot 或 Floating Layer，Focus Owner、Slot Profile、`user_floating` 与两层顺序不变。平铺目标铺满当前显示器 `visibleFrame`，浮动目标同样铺满；其他 Managed Window 使用既有 `offscreenCorner` + `park_interactive` 临时移开，仍在管理集合内。退出时平铺目标按当前链/profile 重建，浮动目标回到 Maximize Return Frame，停放窗口回到可见区。原本由替身覆盖的目标按 `orderFront → frame write → 下一帧 dismiss` 路径处理，失败时保留替身并在 dirty reconcile 中幂等重试；无等待、无回读、无动画，也未进入原生 fullscreen。

确定性验证在 runtime commit `ee881c71` 上通过：`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`。IPC / hotkey / domain / daemon 测试分别覆盖 typed `maximize`、受管焦点消费与未受管透传、平铺/浮动目标、替身次序、失败重试与退出重建路径。

真机 Alt+Enter 消费/透传、AX frame 写入、WindowServer 层级与视觉空闲空隙未执行：当前环境 `accessibility` 与 `input-monitoring` 为 BLOCKED，该验收框保持未勾选并标记 `待人工验收`；deterministic 与 E2E 结果不冒充真机 PASS。
