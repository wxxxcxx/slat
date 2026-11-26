# 03: 绿点全屏与悬停菜单

**需要构建：** 把绿点接上真实窗口的原生全屏：能力可用时启用；点击走 reveal-first（真实窗口按缓存替身矩形 place + activate），再 `AXPress(AXFullScreenButton)`，fallback 可写的 `AXFullScreen`；进入宽限期直到 `is_full_screen` / `SpaceChanged` / 超时。绿点悬停 320ms 打开 Spool 自有的非激活 borderless panel 菜单，至少含「进入全屏」，随指针离开「替身 ∪ 菜单」、菜单外点击、Space 切换、替身 dismiss 关闭。

**阻塞于：** 01「替身控件带、悬停显形与红点关闭」

**Status:** ready-for-human

**Requires:** none

**Type:** task

## 验收

- [x] 绿点能力映射：只认 `AXFullScreenButton`（element + `AXPress` + `AXEnabled`）或 `AXFullScreen` settable；**不把 `AXZoomButton` 当全屏**。不可用 → 隐藏绿点；disabled → 置灰。
- [x] `WindowWriting` 增加 `enter_fullscreen(window_id)`（默认 unsupported 错误）；`SystemWindowWriter` 用 `AXFullScreenButton` + `AXPress` 实现，失败时尝试 `AXFullScreen=true`（仅当 settable）。`spool-testkit` / fake 记录调用。
- [x] 绿点点击走 reveal-first：缓存替身矩形 `place_interactive` → `activate_window` → press；不得读 live frame。reveal 写入绕过 grace 抑制包装器。动作成功后替身保持到事实链 dismiss。
- [x] Control Action Grace：`is_full_screen == true` 或 `SpaceChanged` 且窗口已离开布局时清除；超时 4s 清除并记 `Error`；清除后 mark dirty。宽限期内该窗口的 `place/park` 被丢弃，且不再 `present`/`orderFront` 该替身；成员对账、`dismiss` 与移出 Space 照常。
- [x] 全屏后：窗口 `is_layout_writable()` 为 false → 移出原 Space → 替身 dismiss；全屏 Space 不被当作平铺 Space；退出全屏后成员对账重新加入；若仍装不下重新生成替身并重新探测能力。既有 backdrop 全屏隐藏不受影响。
- [x] 动作只在替身属于指针所在 Visible Space 时允许；跨 Space/不可读 Space 拒绝并记既有 activation refusal 诊断。
- [x] 菜单：平台新增一个共享的 child borderless `NSPanel`（`.nonactivatingPanel`、`canBecomeKey=false`、`becomesKeyOnlyIfNeeded=true`、level Floating、`Transient | IgnoresCycle`、`hasShadow=true`）；不使用 `NSPopover`。菜单 rect 由 domain 纯布局函数一次算成屏幕坐标（含翻上/两轴 clamp），引擎命中与平台绘制共用；平台只绘制给定 rect。
- [x] 菜单触发在 Engine Loop 的 LoopBoundary 检查（绿钮命中持续 `menu_open_delay_seconds`），不新增定时器；菜单打开期间控件保持可见；指针进入菜单不关闭；离开「替身 ∪ 菜单」、菜单外 MouseDown、Space 切换、替身 dismiss、暂停、动作派发后关闭。
- [x] 菜单项用与按钮相同的 pressed/MouseUp 语义；v1 至少「进入全屏」，结构可扩展（`最大化（Spool）` / `移到下一个显示器` 由 owner 拍板后追加）。不提供 zoom/半屏。
- [x] 诊断：engine 记全屏派发/宽限超时；desktop 记 AX 失败；不新增 category/level。
- [x] 确定性测试：能力映射（含 AXFullScreen settable fallback、AXZoomButton 排除）；点击派发一次 enter_fullscreen 且不触发 focus；reveal 次序（place → activate → press）；grace 抑制与清除/超时；is_full_screen 后移出布局、替身 dismiss；退出后重新加入/重建；同一 Space 校验；menu 320ms 触发、进入菜单保持、离开关闭、菜单外点击关闭、菜单项派发、Space 切换/暂停关闭；pointer 路径零 AX 读。
- [x] `cargo test -p spool-domain -p spool-config -p spool-daemon -p spool-platform` 通过。
- [ ] 提交前完整确定性套件（`cargo test --workspace`、`./scripts/check`、`./scripts/test-*`）：按 owner 范围未运行，留给统一收尾验证。
- [ ] 真机行为/视觉项（待人工验收，未运行）：Chrome / Telegram / Notes 替身上点绿点进入原生全屏，动画从替身矩形开始；全屏 Space 切换正确；退出后回到原 Space 并恢复布局/替身；绿钮悬停菜单出现/关闭；不出现「按了没反应」或窗口留在屏外。未运行前不写 PASS。

## Answer

**实现（决定 A：v1 菜单只放「进入全屏」）**

- `spool-domain`：
  - `standin_controls.rs` 新增 `StandInControlMenuAction`（v1 只有 `Fullscreen`，新增菜单专属动作加变体即可）、`StandInControlMenuItem`、`StandInControlMenuPresentation` / `…Item`、`StandInControlMenuLayout`，以及纯布局函数 `standin_control_menu_layout`。菜单 rect 在 domain 以屏幕坐标一次性算好（优先绿钮下方，底部不够则翻到绿钮上方，两轴 clamp 到屏幕 visible frame），引擎命中和平台绘制共用这一个 rect，避免两处各算一次 clamp 后错位。票面写的「平台按屏幕边缘 clamp/翻转」由这个纯函数承担，平台只绘制。
  - `WindowWriting` 新增 `enter_fullscreen`（默认 Platform 错误）；`StandInPresenter` 新增 `present_control_menu`（默认空实现）。
  - `StandInControlsPresentationSpec` 增加菜单 window level / collection behavior、材质/混合/状态、圆角、文字色/缩进/字号、hover/pressed tint；`PresentationBlending` 增加 `WithinWindow`。平台没有新增视觉常量。
- `spool-platform`：
  - `SystemWindowWriter::enter_fullscreen` → `accessibility::enter_fullscreen`：先按 `AXFullScreenButton`；失败且 `AXFullScreen` settable 时写 `AXFullScreen=true`；两者都失败保留主错误并附加 fallback 原因。`AXZoomButton` 不参与。
  - 新增 `standin_menu.rs`：一个共享的 child borderless `NSPanel`（`.nonactivatingPanel`、无动画、Floating、`Transient|IgnoresCycle`、`hasShadow`），离屏 content 为 `NSVisualEffectView`（材质/混合/状态来自 spec），行文字用 `NSTextField`，hover/pressed/disabled 全部来自 `StandInControlMenuPresentation`。替身 dismiss 时隐藏菜单，避免子面板留在屏上。`StandInWindowAttributes` 增加 `menu_open`。
- `spool-daemon`：
  - `is_wired` 纳入全屏；绿点派发走既有 reveal-first（`place_interactive` → `activate` → `enter_fullscreen`），替身在事实链 dismiss 前保持 present。
  - grace 按 action 分时长：全屏 4s 并记 `Error`（close/minimize 仍是 1.5s Notice）。确认来源：reconcile 能力读取到 `is_full_screen == true`；`SpaceChanged` 且窗口已离开布局（`confirm_fullscreen_grace_after_space_change`）；替身 dismiss 时清 stale pending。
  - 菜单：`menu_hover_since` 在指针停到绿钮命中矩形时记录，`on_tick` 的 LoopBoundary 检查 `menu_open_delay_seconds` 后打开（不新增定时器）；进入菜单/替身保持显形，离开「替身 ∪ 菜单」关闭；菜单外 MouseDown 关闭并回落普通路径；菜单行与按钮同一套 pressed/MouseUp/拖出取消语义；Space 切换、暂停、替身 dismiss、动作派发都关闭菜单。菜单条目能力沿用 01 口径：缺失隐藏条目，available 但 disabled 时画灰且不可派发。
  - pointer 路径零 AX 读：能力仍只在 reconcile 边界读取。

**决定记录：**「最大化（Spool）」与「移到下一个显示器」推迟到后续票。原因：替身场景下真实窗口在屏外且未聚焦，既有 `EngineCommand::Maximize` 通过异步 AX 焦点事实选目标，紧跟 reveal 调用容易变成「按了没反应」；需要显式 target 入口与焦点落地处理，属跨模块改动。spec §5.8 与 §12 已同步记录。菜单结构已按可扩展形状实现。

**测试（最终代码树）：**

```shell
cargo fmt --all
cargo test -p spool-domain -p spool-config -p spool-platform -p spool-daemon
# spool-domain 226 passed; spool-config 35 passed; spool-platform 101 passed; spool-daemon 344 passed
```

新增确定性测试覆盖：菜单纯布局（下方/翻上/两轴 clamp/行 rect/无绿钮无菜单/空菜单）、v1 条目、绿点单击一次 `enter_fullscreen` 且事件顺序 `write → activate → fullscreen`、disabled/missing 不派发、超时清除并记 Error、`is_full_screen` 确认清 grace、全屏后移出布局并 dismiss 替身、退出后重建并重探能力、dwell 未到不打开、进入菜单保持显形/离开关闭、菜单外点击关闭、菜单项派发、拖出取消、能力变 disabled 后条目不派发、Space 切换关闭、菜单路径零 AX 读。testkit `ScriptedWindowWriter` 记录 `EnterFullscreen`。

未运行（按 owner 范围）：`cargo test --workspace`、`./scripts/check`、`swift test`、`./scripts/test-*`、真机 probe。

**w-code-review 修复项：**

- 规范轴：把「完整确定性套件」从未运行的说明性勾选改成单独未勾选项（按 owner 范围未跑）；ticket/spec 的菜单 clamp 描述改成实际设计（domain 纯函数一次算好、命中与绘制共用）；菜单面板不再借用 stand-in 的动画常量（新增本地 `MENU_ANIMATION_BEHAVIOR`，`STANDIN_ANIMATION_BEHAVIOR` 恢复私有），并去掉 `setFloatingPanel` / `setWorksWhenModal` 这类不在 spec 里的面板策略；行标识从裸 `usize` 改为 `StandInControlMenuAction`；抽出 `menu_item_is_enabled` 消除三处重复能力判断；`confirm_fullscreen_grace_after_space_change` 复用 `clear_control_grace`。
- 规格轴：补齐「动作只在替身属于指针所在 Visible Space 时允许」——按钮与菜单项在 MouseUp 派发前走既有 `stand_in_is_in_pointer_space`（读 display/Space 事实，不读 AX），拒绝时复用既有 activation refusal 诊断；菜单外 MouseDown 现在即使落在按钮上也先关闭菜单；能力重读发现全屏能力对窗口消失时关闭整个菜单（条目消失），仅 disabled 时保留灰行；tiling off 增加 `reset_standin_controls` 清掉 pending/hover/menu；补确定性测试：同 Space 拒绝（按钮与菜单两条路径）、Vanished 关菜单、Stage Manager 暂停关菜单、能力缺失关菜单、菜单开时点按钮先关菜单再派发、默认 dwell 0.32s。
- 未改（判断题）：`StandInControl{,Action}` 的映射分支仍分散在几处；`standin_controls.rs` 仍同时承担 hover/dwell/菜单按压/grace 确认。两者都是既有结构，拆模块需要单独票。菜单 panel 的 `canBecomeKey=false` 由 borderless + `.nonactivatingPanel` 保证（ticket 要求的行为），代码里用 `debug_assert` 固定该事实，没有为一个只读属性引入子类。

**真机验证步骤（待人工验收，未运行）：**

1. Chrome / Telegram / Notes 替身：指针停在绿钮约 0.32s 出现「进入全屏」菜单；指针进入菜单控件保持可见，离开「替身 ∪ 菜单」后菜单消失、控件淡出。
2. 点绿钮或菜单项：真实窗口先出现在替身矩形并进入原生全屏，动画从替身开始；全屏 Space 切换正确；退出全屏后回到原 Space，装不下时替身重建。
3. 菜单外点击、切 Space、Stage Manager 暂停都不会留下菜单；不出现「按了没反应」或窗口留在屏外。
