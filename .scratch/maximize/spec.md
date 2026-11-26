# Maximize 规格

> **Status:** `ready-for-agent`
> **决策来源:** ADR-0023「Maximize 是 Known Space 的瞬时布局模式」。

## 问题陈述

用户需要一个随时把焦点窗口铺满当前显示器可用区域的快捷路径，同时继续看见菜单栏与 Dock、继续用 Spool 的 Space/Focus/Window Chain 模型工作。现有的 tile、floating 与原生 macOS fullscreen 都不能表达这个需求：原生全屏会隐藏或改变系统界面，且不参与 Spool 的 Focus Owner 与窗口生命周期；普通平铺仍保留其他窗口与槽位分割。

用户还要求最大化是可逆的：再次触发、窗口被关闭、daemon 重启或显示器拓扑变化时，窗口必须回到原来的布局关系，而不是停在任意 frame 或变成第二份手工布局。

## 解决方案

- 用户按 Alt+Enter 时，如果 macOS 当前焦点窗口是 Spool 的 Managed Window，则进入或退出 **Maximize**；否则该 key event 必须完整下传给前台应用。
- 进入 Maximize 时，被放大的窗口铺满其当前显示器的 `visibleFrame`，不进入原生 fullscreen，因此菜单栏与 Dock 保留。
- 平铺窗口与浮动窗口都受支持。被放大窗口仍留在原 Window Chain slot 或 Floating Layer；Focus Owner 与两层顺序不变。
- 其他 Managed Window 在该模式下使用现有 `park_interactive` 与 `offscreenCorner` 机制临时移至屏外器；它们仍由 Spool 管理与对账，但不是被移出管理集合。
- 窗口的原始 frame 只在进入时记录为 **Maximize Return Frame**。对平铺窗口，退出后由当前 Window Chain 与 Slot Profile 重建槽位几何；对浮动窗口，退出后回到记录的 frame。原 frame 不进入链、不持久化，也不成为第二份布局真值。
- 退出时，先用真实窗口写入覆盖被放大窗口，再按当前链重建其他窗口并拉回临时停放的窗口。若该窗口原本处于 Snapshot/Icon 代理态，则还原后继续呈现代理态，而不是错误地显示真实窗口。
- 放大期间新出现的标准窗口立即被 park；sheet、dialog 与保存面板放行，不 park，也不替换当前被放大窗口。
- 退出路径固定为再次 Alt+Enter、放大窗口被关闭、daemon 重启、显示器拓扑变化。daemon 重启不 persistent maximize state；shutdown graceful restore 先恢复被 park 的窗口。
- 不做动画、不等待、不做 frame 回读。每次写入失败只记录诊断；下一轮 dirty reconcile 重新计算同一幂等目标并重试。
- 不做 CLI 或独立 Local IPC 新命令；本轮用户入口是全局 Alt+Enter。

## 用户故事

1. 作为一个平铺窗口用户，我想要按 Alt+Enter 把焦点窗口放大到当前显示器可用区，以便专注当前任务而不进入原生全屏。
2. 作为一个平铺窗口用户，我想要仍然看到菜单栏与 Dock，以便保留系统状态与常用入口。
3. 作为一个浮动窗口用户，我想要 Alt+Enter 对浮动窗口同样生效，以便统一两个 Focus Domain 的放大操作。
4. 作为一个刚刚进入 Maximize 的用户，我想要再次按 Alt+Enter 退出，以便快速回到原布局。
5. 作为一个平铺窗口用户，我想要退出后回到原 Window Chain slot，以便保持原来的窗口顺序与槽位关系。
6. 作为一个调整过 Slot Profile 的用户，我想要退出后按当前 Slot Profile 重建几何，以便不会丢掉我调整过的比例。
7. 作为一个浮动窗口用户，我想要退出后回到进入 Maximize 前的 frame，以便浮窗不会因为放大而永久变形。
8. 作为一个正在最大化窗口的用户，我想要其他 Managed Window 被暂时移开，以便它们不会遮挡放大窗口。
9. 作为一个用户，我想要其他窗口仍被 Spool 管理，以便它们不会因为暂时移开而失去焦点、对账或 Space 归属。
10. 作为一个用户，我想要临时移开的窗口使用现有 offscreen corner 配置，以便保持与代理态一致的停放位置语义。
11. 作为一个用户，我想要在最大化期间新出现的标准窗口也被移开，以便放大窗口保持无遮挡。
12. 作为一个用户，我想要 sheet、dialog 与保存面板不被移开，以便完成保存、确认或权限操作。
13. 作为一个用户，我想要密码或打开文件等系统保存面板不被移走，以便它们不会被错误当作普通标准窗口。
14. 作为一个用户，我想要 Alt+Enter 只在焦点属于 Spool 管理窗口时被消费，以便在不受管理应用中仍能正常使用该快捷键。
15. 作为一个用户，我想要焦点属于未纳管的应用或窗口时 Alt+Enter 透传，以便前台应用自己决定这个按键的含义。
16. 作为一个用户，我想要放大窗口被关闭时自动退出 Maximize，以便其他窗口立即回到正常布局。
17. 作为一个用户，我想要 daemon 重启后窗口回到可用布局，以便不会留下屏外的窗口或陈旧的放大状态。
18. 作为一个用户，我想要显示器拓扑变化时退出 Maximize 并使用新的 visibleFrame，以便几何与当前屏幕一致。
19. 作为一个用户，我想要原本是替身的窗口退出 Maximize 后仍显示替身，以便不会短暂露出桌面或错误显示真实窗口。
20. 作为一个用户，我想要从替身恢复时先召回真实窗口、下一帧写入 frame、再撤销替身，以便放大与退出都不出现空白帧。
21. 作为一个用户，我想要 Maximize 没有动画，以便布局立即落定。
22. 作为一个用户，我想要一次写入失败不会卡住界面，以便同一 dirty reconcile 在下一轮继续收敛。
23. 作为一个用户，我想要无需等待 frame 回读，以便 Alt+Enter 和布局都不阻塞输入。
24. 作为一个自动化/维护者，我想要 Maximize 不新增第二份窗口列表或链，以便后续窗口关闭、插入与 Space 操作继续只有一套布局真值。
25. 作为一个维护者，我想要 Alt+Enter 复用现有全局热键表与 Local IPC 命令路由，以便配置、日志与 RPC 行为保持一致。
26. 作为一个用户，我想要最大化期间窗口“已经铺满 visibleFrame”不被重复写成 dirty 循环，以便空闲时不会持续写入。
27. 作为一个用户，我想要焦点在最大化窗口上时，后续 focus 操作不意外把临时停放的窗口拉回屏幕，以便 Maximize 保持稳定直到明确退出。
28. 作为一个用户，我想要焦点发生其他变化时 Maximize 仍然存在，直到约定退出路径触发，以便不会因为一次点击就丢失窗口的放大状态。
29. 作为一个用户，我想要临时停放的窗口在退出后按当前链顺序重建，而不是按旧 frame 逐个恢复，以便窗口关闭或链变化后几何仍然正确。
30. 作为一个用户，我想要 Maximize 不改变 `user_floating`，以便浮动窗口退出后仍属于 Floating Layer。
31. 作为一个用户，我想要最大化窗口的标题栏仍可访问，以便不会出现无法关闭或拖动的窗口。
32. 作为一个维护者，我想要真实的 Alt+Enter 消费与透传分别由可观察的热键决策测试覆盖，以便不靠猜测平台事件顺序。
33. 作为一个维护者，我想要确定性测试观察到替身的 `orderFront → frame write → next-frame dismiss` 次序，以便不靠截图验证中间帧。
34. 作为一个维护者，我想要真机项明确标记为待人工验收，以便不把 UDS、fake writer 或临时测试 lock 冒充真实 WindowServer/AX 证据。

## 实现决策

- **状态归属。** Maximize 状态属于 `KnownSpaceState`，不进入 `Window Chain`、`Slot Profile`、`Floating Layer`、`user_floating` 或全局 `EngineState`。内容为被放大的 `WindowID`、原层级、Maximize Return Frame，以及用于退出时判断是否还原替身的原始 effect/frame。
- **唯一布局真值不变。** 不建立第二棵布局树或“最大化窗口列表”。平铺窗口仍在 Window Chain 中，浮动窗口仍在 Floating Layer 中；临时停放由 Layout Memory 的 offscreen effect 投影表达。
- **焦点语义。** 进入 Maximize 时 Focus Owner 仍指向被放大窗口；退出仍指向同一窗口。若窗口关闭，按现有 removal 规则回退焦点。其他窗口的临时停放不改 Focus Owner。Maximize 期间若系统焦点短暂落到非目标窗口（通常来自新出现的 sheet/dialog/panel），FocusCheck 仍保留放大目标为 Focus Owner，避免下一轮对账把停放窗口拉回或替换目标。
- **键位与消费。** Alt+Enter 使用现有 `KeyChord` / `KeyBindingTable` / `HotkeyAction` / `HotkeyCommand` 路径，新增 `maximize` 动作与 `alt+return` bundled binding。平台 tap 的精确匹配仍负责识别 chord；是否消费由 daemon 在系统焦点窗口是否受管这一点上决定。未受管时事件保持原样下传；受管时消费并发送一次 maximize toggle。
- **RPC 与命令入口。** 新增 typed `maximize` Local IPC 方法与 RPC 路由；全局 hotkey 只生成这一命令请求。CLI 不新增用户入口。`spool-rpc-v1` schema 保持不变，generated Swift DTO 同步生成。
- **进入写入次序。** 若目标窗口当前由替身覆盖，先召回真实窗口 `orderFront`（不激活、不抢焦点），下一帧发出当前最大化 frame 写入，写入成功发起后再 dismiss 替身。若真实窗口已被 park，则先把目标窗口放回可见区，再按同一次序恢复代态。写入失败保留替身，下一次 dirty reconcile 幂等重写。
- **非目标窗口 parking。** 不同时对每个窗口做逐次 `park_interactive`；一次布局趟次把当前 Space 中不属于放大目标、且属于 Managed Window 的窗口投影为 offscreen effect，并调用现有 `park_interactive`。sheet/dialog/保存面板是例外：它们允许保持原 frame 并视为放行窗口。
- **parking 的坐标。** offscreen frame 由现有 `calculate_offscreen_rect` + `offscreenCorner` 计算；不新增第二个 corner 规则，也不新增“最大化专用”几何常量。
- **退出写入次序。** 退出先重建平铺窗口几何，再拉回被临时停放的窗口。对原为浮动窗口的目标，回到 Maximize Return Frame；对原著为替身代态的窗口，不直接用普通 `place` 当作已还原，而是通过现有 reveal-first / proxy decision 再次决定是 Normal、Centered、Snapshot 还是 IconOnly。
- **幂等失败。** 不等待 frame 落地、不读回。被拒绝/未落地的写入沿用 Layout Memory 的 Unconfirmed Retry 语义；不引入“maximize 连续失败就停手”的状态。
- **新窗口规则。** 对已识别为 standard window 的新窗口，在最大化状态下计算 offscreen effect 并 park；dialog、sheet、system dialog 与保存/password 面板放行。分类由 domain 的 `maximize_window_disposition(&LiveWindow)` 单点决定，daemon 只消费 `Park` / `LeaveVisible`，不再解码顶层 AX subrole 字符串。
- **新窗口分类依据。** 只有仍在当前可见 Known Space 内、可 layout 写入且顶层 subrole 精确等于 `AXStandardWindow` 的窗口进入 park；`AXIdentifier` 为 `open-panel` / `save-panel` 时优先放行，因为系统打开/保存面板可能按呈现模式报告 standard-window subrole。dialog、sheet、floating/system floating、空或不可读 subrole，以及不可写窗口都保持可见。判定使用 `is_layout_writable_ignoring_on_screen`：已被 park 的窗口在下一轮仍是同一幂等目标，不能因为 WindowServer 的 on-screen 事实变化而被误判为放行。该判定只使用 `LiveWindow` 的原始事实，不扩宽三字段 `WindowFacts` 分类器（ADR-0008）。
- **新窗口 park 的返回 frame。** 新窗口第一次写入 offscreen effect 前，把当时的 live frame 幂等写入 `MaximizeState.parked_return_frames`；已有条目不覆盖。写入被拒时该窗口仍保持可见，Layout Memory 不记录已完成的 park，下一轮 dirty reconcile 从同一目标重新 park，不等待、不回读。退出时只有“当前仍属于 `LeaveVisible` 且 Layout Memory 从未记录 offscreen park”的窗口跳过 return-frame 拉回，避免把从未停放的 sheet/panel 按旧 frame 移走；已经真正停放过的窗口即使 subrole 后来读成 dialog/sheet，也按 recorded effect 拉回，不遗留 offscreen effect。
- **新窗口焦点。** Maximize 期间插入非目标窗口不改变 Focus Owner；Window Chain 插入顺序仍按 arrival 规则处理，Focus Owner 继续指向被放大目标。sheet/panel 出现也不抢走该焦点。
- **退出触发。** Alt+Enter toggle、放大目标关闭、daemon 重启、display topology 变化。daemon 重启后 `EngineState::new` 不包含 maximize 状态，启动 layout 与 graceful restore 将窗口拉回；显示器变化先记 pending 意图，在下一次 dirty reconcile 的 membership/layout 之前退出所有 Known Space 的 Maximize，然后按各自新 visibleFrame 重建。display inventory 不可读时保留意图并让下一轮重试，不留下“已退出但未恢复”的半状态。`tiling off` 与 Stage Manager pause 同样在全局清理 Layout Memory 或暂停前退出每个 `maximizing_spaces()`；普通 Space 切换保留该 Space 的瞬时状态。
- **不做动画。** 继续使用 `InstantTransition` / `TransitionKind::Instant`；不新增 `MaximizeTransitionPolicy`。
- **不做 native fullscreen。** 不调用 `AXFullScreen`，不改变 menu bar / Dock behavior，不使用 `NSWindow` fullscreen style。
- **不做 CLI 入口。** `spool` CLI 与 App 菜单都不新增 `maximize` 用户命令；hotkey 是本轮唯一入口，RPC 只为现有 hotkey router 与后续自动化保留 typed 边界。

### Seam 决策

- **最高 seam：EngineHost / MainThreadInput。** 测试从“焦点窗口是否为 Managed Window、Alt+Enter 命令、writer/presenter 次序、park 目标、退出触发”这些用户可观察外部行为进入，不测试私有布局函数。优先复用：
  - `spool-domain` 的 `EngineCommand` + `KnownSpaceView` + Layout Memory / Writer port；
  - `spool-daemon` 的 `EngineHost` scripted desktop/writer 与 Recording stand-in；
  - `spool-platform` 的 `GlobalHotkeyManager` 消费/透传决策 seam；
  - `spool-ipc` / `spool-daemon` 的 typed RPC 路由 seam；
  - 不新增一套 fake，也不新增第二个 maximize-only host。

## 测试决策

- **什么算好测试。** 只测外部行为：按键是否被消费、当前 Space 的哪些窗口被 park、目标窗口的 frame effect 是否铺满 `visibleFrame`、focus/layer 真值是否不变、退出时先写后 dismiss 的次序、以及同一失败后的下一轮 reconcile 是否再次写。不要测私有 `MaximizeState` 字段布局或具体函数调用链的内部细节。
- **domain seam。** 在 `spool-domain` 覆盖：
  - 平铺/浮动目标的进入与退出；
  - Window Chain、Slot Profile、Focus Owner、Floating Layer 顺序与 `user_floating` 不变；
  - 退出时按当前链/profile 重建而非旧 frame；
  - 浮动目标使用 Maximize Return Frame；
  - 关闭目标自动退出；
  - 新窗口 park 与 dialog/sheet 放行分类；
  - 非可见 Known Space / 非当前 Space 的新窗口不误 park；
  - 写入拒绝后幂等重试。
- **daemon seam。** 在 `EngineHost` 的 scripted desktop/writer 覆盖：
  - Alt+Enter 受管焦点消费，未受管焦点透传；
  - offscreen park 使用配置 corner，且所有目标/非目标窗口的写入次序可观察；
  - 原本替身窗口的 `orderFront → frame write → next-frame dismiss` 次序；
  - 退出时拉回非目标窗口并重建当前链；
  - 显示器变化与 daemon restart 清掉瞬时状态；
  - 空闲第二次 settled reconcile 不重复写已就位窗口。
- **platform seam。** `GlobalHotkeyManager` 覆盖 exact chord 的消费与 non-match 的下传；Alt+Enter 只在 daemon 判定受管后消费，不能把现有“任何 exact chord 全消费”契约误解为“未受管也消费”。使用现有 fake backends，不测 AppKit 窗口渲染。
- **RPC/CLI seam。** `spool-ipc` 与 daemon 路由覆盖 `maximize` typed method、hotkey router 的 request shape 和 generated Swift DTO；不新增 CLI 参数测试。
- **先例。** 复用：
  - `crates/spool-domain/src/known_spaces.rs` 的 per-Space chain/focus 测试；
  - `crates/spool-domain/src/layout.rs` 的 Layout Effect / parked / stand-in 次序测试；
  - `crates/spool-daemon/src/engine_host/tests.rs` 的 Recording stand-in、scripted writer、Space/display 生命周期测试；
  - `crates/spool-platform/src/hotkeys.rs` 的 tap/local-monitor fake tests；
  - `crates/spool-daemon/src/hotkey_router.rs` 的 bundled binding 路由测试。
- **真机边界。** 本轮按用户要求不运行真机；所有必需项在 ticket 标 `待人工验收`，不写成 PASS。覆盖变化若删除/改名测试，同一提交更新 `.scratch/rust-core-rewrite/test-ledger.toml`。

## 不在范围内

- 原生 macOS fullscreen、全屏 Space、菜单栏/Dock 自动隐藏配置。
- Maximize 动画、渐隐渐现、窗口缩放动画。
- 最大化窗口的拖动、缩放、split handle 交互或手动 resize 语义。
- 多显示器之间迁移最大化窗口；显示器拓扑变化只退出 Maximize。
- CLI、App 菜单或脚本 API 新增独立 maximize 命令；只保留 typed RPC 供 hotkey router 使用。
- 最大化状态下新出现的非标准辅助窗口的全局分类重写；只使用 `maximize_window_disposition` 这一处 Maximize 专用判定，既有 Window Facts/分类边界保持不变。
- 真机 Accessibility、WindowServer、SkyLight、AppKit 与人眼视觉验收；这些保持待人工验收。

## 补充说明

- 本 spec 以用户已定的 9 条设计为不可重问项；未定项由本文件“实现决策”落定，并在 ADR-0023 记录架构依据。
- 本轮完成后只实现第一张 ticket；其余 ticket 按依赖顺序发布，不提前写成已实现。
- 现有 hotkey pass-through probe 的历史失败不自动转绿；本 feature 的真机项也不会用 deterministic 测试替代。
