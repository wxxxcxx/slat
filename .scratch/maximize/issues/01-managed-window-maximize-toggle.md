# 01: Managed Window 的 Alt+Enter Maximize toggle

**需要构建：** 当 macOS 焦点窗口属于 Spool 管理的平铺或浮动窗口时，Alt+Enter 让该窗口铺满当前显示器 `visibleFrame`；再次触发恢复原布局。其他 Managed Window 使用现有 offscreen park 临时移开，菜单栏与 Dock 保留，且 Window Chain、Slot Profile、Focus Owner 与 Floating Layer 顺序不变。

**阻塞于：** 无（可立即开始）

**Status:** claimed

**Requires:** macos-27, accessibility, input-monitoring

**Evidence:** .scratch/maximize/evidence.json

- [ ] `maximize` 作为 typed `HotkeyAction` / `HotkeyCommand` 与 bundled `alt+return` binding 存在；hotkey router 生成现有 `spool-rpc-v1` typed `maximize` RPC，generated Swift protocol 同步。
- [ ] Alt+Enter 在焦点窗口受管时被精确匹配并消费一次；焦点窗口未受管时完全透传给前台应用。
- [ ] 平铺焦点窗口进入 Maximize 后真实 frame 铺满当前显示器 `visibleFrame`，不进入原生 fullscreen，不调用 fullscreen/activation API。
- [ ] 浮动焦点窗口同样进入 Maximize，并保留在 Floating Layer，`user_floating`、栈序与 MRU 序不变。
- [ ] 进入时 Focus Owner 仍指向被放大窗口；Window Chain 内容与 Slot Profile 不变。
- [ ] 当前 Space 中其他 Managed Window 使用既有 `offscreenCorner` 计算 offscreen frame 并 `park_interactive`；它们仍在管理集合内，Sheet/dialog 放行规则由 02 加厚。
- [ ] 再次 Alt+Enter 退出：平铺窗口按当前 Window Chain + Slot Profile 重建几何；浮动窗口回到 Maximize Return Frame；临时停放窗口被拉回并按当前链重建。
- [ ] 原本由替身覆盖的目标窗口遵循 `orderFront → 下一帧 frame write → dismiss stand-in`；写入失败保留替身，退出后若原本为替身则代理态仍成立。
- [ ] 写入失败不等待、不回读；后续 dirty reconcile 对同一幂等目标再次写入。
- [ ] Maximize 无动画，使用既有 `InstantTransition`。
- [ ] domain、daemon、platform hotkey、IPC 的确定性测试通过；不删除或改名既有测试，如有覆盖账本变化在同一提交更新。
- [ ] 真机 Alt+Enter 消费/透传、AX frame 写入、WindowServer 层级与视觉空闲空隙：待人工验收。
