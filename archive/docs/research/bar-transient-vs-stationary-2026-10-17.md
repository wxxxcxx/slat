# Bar 在 Mission Control 里隐藏：Transient vs Stationary（2026-10-17）

> 状态：已定案，建议从 `Stationary` 切回 `Transient`。每个事实断言都跟到一手来源。

## 背景

F 悬浮 pill 目前是 `CanJoinAllSpaces | Stationary | FullScreenAuxiliary | IgnoresCycle`
（`bar_collection_behavior`，`src/bar/appkit.rs`），并有一个测试把它锁死
（`the_panel_is_stationary_so_expose_cannot_take_the_bar_away`）。
用户要求：Mission Control 时 Bar 不应显示。备选是用窗口类型让系统代劳，
而不是修 Dock AX 通知那条检测链（日志里从未见过 `MissionControlShow*` 事件）。

## 一手结论（Apple 官方文档）

来源：[Setting Window Collection Behavior](https://developer.apple.com/library/archive/documentation/Cocoa/Conceptual/WinPanel/Articles/SettingWindowCollectionBehavior.html)
（Apple Cocoa 概念文档，Exposé 组行为的定义处）：

- 三个 Exposé 行为 `Managed / Transient / Stationary`，**同一时间只能用一个**
  （"Only one of these options may be used at a time"）。所以切换就是二选一，
  不存在叠加。
- `Transient` = "float in Spaces and be hidden in Exposé"（浮于所有 Space，
  Exposé 时隐藏）。这正是想要的效果。
- `Stationary` = "unaffected by Exposé; stays put, like the desktop window"
  （Exposé 时不受影响、钉在原地）。这正是现在 pill 在 MC 里赖着不走的原因。
- `Managed` = "takes part in Exposé as a normal window"（作为普通窗口参与
  Exposé，即变成 MC 网格里的一块缩略图）。已排除，测试里的断言保留。
- 关键一句：**"This is the default behavior if the window level is not
  `NSNormalWindowLevel`"** —— 非普通层级的窗口默认就是 Transient。
  我们的 panel 层级是 `NSMainMenuWindowLevel + 2`，也就是说：现在是用
  `Stationary` 在**覆盖系统默认值**，切回 `Transient` 是顺水推舟，不是逆流而上。

本地实证（代码注释，`src/bar/appkit.rs:1322`）：去掉 `Stationary` 后，
"window server scales the panel to a point the moment Mission Control or Show
Desktop runs" —— 在本机 macOS 上 MC 与 Show Desktop 都会让非 Stationary
高层级 panel 消失，与文档一致。

## 代价清单（逐项）

1. **MC / App Exposé / Show Desktop 里点不了 Bar。** 窗口被系统拿走，
   不是隐藏是"不在场"。之前 Stationary 时 pill 留在原地且可点
   （appkit 注释甚至依赖这点挡住穿透点击）。以后要在 MC 里点 Bar，
   必须先退 MC。这是本改动唯一的真实功能代价，且正是用户要的效果。
2. **正常状态零影响。** 层级、点击、焦点（NonactivatingPanel）、多 Space
   归属（`CanJoinAllSpaces` 不动）、全屏 Space（`FullScreenAuxiliary` 不动）、
   Cmd-Tab 忽略（`IgnoresCycle` 不动）都不变。Transient 只管 Exposé 那一刻，
   与输入行为正交；菜单栏 extra、tooltip 类窗口本来就活在 Transient 下。
3. **退出 MC 自动回来。** 系统行为，无需代码；我们原来那套
   `set_overview_hidden` 逐帧隐藏变成冗余但无害（两边结论一致：开则藏，
   关则回），建议保留不动，少碰。
4. **Dock AX 检测链不再是 Bar 的必需品。** 修不修它，pill 都会被系统藏好。
   但检测链还有别的消费者（layout / focus / reconcile 在 MC 期间的行为），
   它们的问题另案处理，不在此改动内。
5. **测试与文档要同步翻转。** `the_panel_is_stationary_so_expose_cannot_take_the_bar_away`
   改名为隐藏语义并反转断言；ADR 0018 第 45 行（"keeps Stationary"）被取代，
   建议补 ADR 0020 一则。

## 建议

切。diff 只有两行（behavior 掩码 + 注释）加一个测试翻转，加一则 ADR。
验证：进 MC 截图顶边（pill 消失）、退 MC（pill 回来）、期间点顶边无响应。
