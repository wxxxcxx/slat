# 03: 绿点全屏与悬停菜单

**需要构建：** 把绿点接上真实窗口的原生全屏：能力可用时启用；点击走 reveal-first（真实窗口按缓存替身矩形 place + activate），再 `AXPress(AXFullScreenButton)`，fallback 可写的 `AXFullScreen`；进入宽限期直到 `is_full_screen` / `SpaceChanged` / 超时。绿点悬停 320ms 打开 Spool 自有的非激活 borderless panel 菜单，至少含「进入全屏」，随指针离开「替身 ∪ 菜单」、菜单外点击、Space 切换、替身 dismiss 关闭。

**阻塞于：** 01「替身控件带、悬停显形与红点关闭」

**Status:** ready-for-agent

**Requires:** none

**Type:** task

## 验收

- [ ] 绿点能力映射：只认 `AXFullScreenButton`（element + `AXPress` + `AXEnabled`）或 `AXFullScreen` settable；**不把 `AXZoomButton` 当全屏**。不可用 → 隐藏绿点；disabled → 置灰。
- [ ] `WindowWriting` 增加 `enter_fullscreen(window_id)`（默认 unsupported 错误）；`SystemWindowWriter` 用 `AXFullScreenButton` + `AXPress` 实现，失败时尝试 `AXFullScreen=true`（仅当 settable）。`spool-testkit` / fake 记录调用。
- [ ] 绿点点击走 reveal-first：缓存替身矩形 `place_interactive` → `activate_window` → press；不得读 live frame。reveal 写入绕过 grace 抑制包装器。动作成功后替身保持到事实链 dismiss。
- [ ] Control Action Grace：`is_full_screen == true` 或 `SpaceChanged` 且窗口已离开布局时清除；超时 4s 清除并记 `Error`；清除后 mark dirty。宽限期内该窗口的 `place/park` 被丢弃，且不再 `present`/`orderFront` 该替身；成员对账、`dismiss` 与移出 Space 照常。
- [ ] 全屏后：窗口 `is_layout_writable()` 为 false → 移出原 Space → 替身 dismiss；全屏 Space 不被当作平铺 Space；退出全屏后成员对账重新加入；若仍装不下重新生成替身并重新探测能力。既有 backdrop 全屏隐藏不受影响。
- [ ] 动作只在替身属于指针所在 Visible Space 时允许；跨 Space/不可读 Space 拒绝并记既有 activation refusal 诊断。
- [ ] 菜单：平台新增一个共享的 child borderless `NSPanel`（`.nonactivatingPanel`、`canBecomeKey=false`、`becomesKeyOnlyIfNeeded=true`、level Floating、`Transient | IgnoresCycle`、`hasShadow=true`）；不使用 `NSPopover`。domain 提供 preferred origin，平台按屏幕边缘 clamp/翻转。
- [ ] 菜单触发在 Engine Loop 的 LoopBoundary 检查（绿钮命中持续 `menu_open_delay_seconds`），不新增定时器；菜单打开期间控件保持可见；指针进入菜单不关闭；离开「替身 ∪ 菜单」、菜单外 MouseDown、Space 切换、替身 dismiss、暂停、动作派发后关闭。
- [ ] 菜单项用与按钮相同的 pressed/MouseUp 语义；v1 至少「进入全屏」，结构可扩展（`最大化（Spool）` / `移到下一个显示器` 由 owner 拍板后追加）。不提供 zoom/半屏。
- [ ] 诊断：engine 记全屏派发/宽限超时；desktop 记 AX 失败；不新增 category/level。
- [ ] 确定性测试：能力映射（含 AXFullScreen settable fallback、AXZoomButton 排除）；点击派发一次 enter_fullscreen 且不触发 focus；reveal 次序（place → activate → press）；grace 抑制与清除/超时；is_full_screen 后移出布局、替身 dismiss；退出后重新加入/重建；同一 Space 校验；menu 320ms 触发、进入菜单保持、离开关闭、菜单外点击关闭、菜单项派发、Space 切换/暂停关闭；pointer 路径零 AX 读。
- [ ] `cargo test -p spool-domain -p spool-daemon -p spool-platform` 通过；提交前按 AGENTS.md 跑完整确定性套件（本票不跑真机）。
- [ ] 真机行为/视觉项（待人工验收）：Chrome / Telegram / Notes 替身上点绿点进入原生全屏，动画从替身矩形开始；全屏 Space 切换正确；退出后回到原 Space 并恢复布局/替身；绿钮悬停菜单出现/关闭；不出现「按了没反应」或窗口留在屏外。未运行前不写 PASS。

## Answer

（实现完成后填写。）
