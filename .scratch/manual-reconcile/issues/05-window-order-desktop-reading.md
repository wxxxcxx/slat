# 05: 窗口层序进入 Desktop Reading

Status: resolved

**需要构建：** 真实窗口拖动只通过 `Desktop Reading` 获取光标下的窗口层序，并选择最靠前、属于当前 `Container Tree` 的窗口。Spool 覆盖层、替身、浮动窗口和无关窗口不会导致选错对象，测试可由 `FakeDesktop` 预设层序而不启动真实 WindowServer。

**阻塞于：** 01 — 锁定 daemon 的 AppKit 事件入口先决条件


- [x] `Desktop Reading` 提供只读能力：给定引擎坐标中的点，返回该点下窗口 ID 的从前到后顺序。
- [x] 生产读数由系统能力层实现，WindowServer 层序读取不会出现在协调器或引擎的其他位置；协调器不得直接调用 `CGWindowListCopyWindowInfo`。
- [x] 协调器按返回顺序选择第一个属于当前 `Container Tree` 的窗口；Spool 自身覆盖层、替身、浮动窗口和其他非树窗口由成员筛选自然排除。
- [x] `FakeDesktop` 可以预设窗口层序，测试不依赖真实 WindowServer。
- [x] `kCGWindowBounds` 到 `Rect` 的转换只有一份实现，现有窗口枚举与新的层序读取共用它。
- [x] 测试覆盖最上层为非树窗口而第二层为树内窗口、Spool 自身层序项、多个树内窗口及无关窗口，并证明最终选择正确。
- [x] 真机在目标窗口上方放置一个覆盖窗口，按住 `cmd+alt` 按下时仍选择层序较下但属于当前树的窗口。
- [x] 开工前与提交前各运行一次 `swift test`，测试声明数不低于 394，且不使用 `--no-verify`。

## Answer

已把窗口层序收进 `DesktopReading`：新增 `windowIDs(at:)`，返回引擎坐标点下从前到后的窗口 ID。
`SystemDesktop` 使用 WindowServer `.optionAll` 读取完整层序，`WindowStackProbe` 的直接 CoreGraphics
入口已删除；协调器只调用注入的 `DesktopReading`，再从返回顺序里选第一个属于当前 `Container Tree`
的窗口。因此 Spool 覆盖层、替身、浮动窗口与无关窗口都通过成员筛选自然排除。

`kCGWindowBounds` 到 `Rect` 的转换收口到 `WindowServerBounds` 的唯一实现，窗口枚举与点下层序共用
同一份解码。`FakeDesktop.setWindowOrder(_:)` 可以预设层序并记录读取点，测试无需启动 WindowServer。

新增 6 条自动化测试，覆盖预设层序、真实字典的两条 bounds 消费路径、最上层非树窗口、Spool 自身层序项、
浮动/无关窗口、多扇树内窗口的层序优先，以及引擎源码不得直接调用 `CGWindowListCopyWindowInfo` 的架构
回归。测试从 `408 tests / 45 suites / 0 failures` 增至
`414 tests / 46 suites / 0 failures`。

真机探针在真实 WindowServer 上创建同一位置的 AppKit 目标窗口与更高层 `NSPanel` 覆盖窗口，实测层序为
`[overlay, target, …]`；协调器选中了层序较低的目标窗口，随后把 `cmd+alt` 交给同一条
`ModifierDragSwap.mouseDown` 路径，手势为 armed 且被拖窗口是 target。证据边界：探针没有物理按下
`cmd+alt` 并经过完整 HID → daemon 监视器链路，只验证了真实 WindowServer 层序、协调器选择与修饰键
手势判定在同一点上的组合；完整事件投递由 ticket 01 的 AppKit 入口覆盖。

## Comments

### 评审修复

规范轴判断 6：协调器的 `handleGesture`、`handleProxyEvent` 与 `tiledWindowUnderCursor` 恢复为 private。
测试改从注入的 `SystemEventSources` 与 `ProxyEventSource` 端口驱动公开边界，并通过一次真实
`mouseDown` / `mouseUp` 松手换位来观察层序选择结果，不再直调私有选择函数。新增测试仍覆盖最上层
非树窗口、Spool 界面、浮动窗口、无关窗口和多个树内窗口的优先级。
