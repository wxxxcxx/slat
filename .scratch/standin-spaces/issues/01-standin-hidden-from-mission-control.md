# 01 — 替身窗口不该进 Mission Control，也不该跨 Space

Status: ready-for-agent
Blocked by: —

Type: task

## 目标

替身窗口（Overflow Proxy Window）只在它所替的真实窗口所在的 Space 上出现，且不出现在 Mission Control 的窗口铺排里。

## 背景

真机观察到的两个现象：

1. 打开 Mission Control 时，替身窗口（一块毛玻璃 + 图标）作为普通窗口出现在铺排里。
2. 从 Space 1 切到 Space 2 时，替身**有概率**出现在 Space 2 上。

第一个现象的根因已实测确认。`Sources/SpoolCore/UI/OverflowProxyWindow.swift:49-52` 设的是：

    self.level = .normal
    self.collectionBehavior = [.ignoresCycle]

而 `NSWindow.h:104-108` 写明：`Managed` / `Transient` / `Stationary` **三者最多选一个**，"If neither is specified, the window gets the default behavior determined by its window level"，且 "`Managed` … Default behavior if `windowLevel == NSNormalWindowLevel`"。

只给 `.ignoresCycle` 等于这两样都没指定 → level 是 `.normal` → 落到 `.managed` → **参与 Spaces 与 Mission Control**。

第二个现象的两个可能来源（都要在真机上验证，见"测试"）：

- 替身缺 `.transient`，因此被当作普通 managed 窗口，归属随创建时的活动 Space；引擎在另一个 Space 上 `orderFront` 它时，macOS 会把它搬过去。
- `TilingCoordinator.handleSpaceChanged()`（`Sources/SpoolCore/TilingCoordinator.swift:301-315`）**从不处理替身**：顺序是 `hideBackdrop()` → `adoptSpace()` → `applyLayout()` → `syncWindows()`。旧 Space 的替身活到新 Space，新 Space 的 `applyLayout()` 会 `present` 已存在的那个窗口。

## 范围

1. `OverflowProxyWindow.init` 里的 `collectionBehavior` 改成 `[.transient, .ignoresCycle]`。
   - `.transient` 是 "Floats in spaces, hidden by exposé"（`NSWindow.h:107`），也是 Electron 的 `hiddenInMissionControl` 背后那一个位（`native_window_mac.mm:1174-1178`）。
   - **不要加 `.canJoinAllSpaces`**：那会让替身出现在所有 Space 上，比现状更错。替身替的是**一个** Space 上的真实窗口。
   - **不要换成 `NSPanel`**：面板默认 `hidesOnDeactivate = true`，应用失活时会把替身全藏起来，而"用户切到别的应用"正是替身必须留在场上的时刻。
2. `handleSpaceChanged()` 在 `adoptSpace()` **之前**把当前 Space 的替身全部销毁（`managed.discardAllProxies()`），让新 Space 的布局从零立替身。
   - 顺序要求：销毁必须早于 `adoptSpace`，否则 `applyLayout()` 会复用到旧 Space 留下、且已按新显示器摆过位的窗口。
   - `discardAllProxies()` 已经会同时清 `lastAppliedEffects`（ADR-0006 的约束），不要绕开它自己清。

## 测试

**这一张的验收必须包含真机步骤**，因为 `.transient` 在 Mission Control 里的效果无法在自动化测试里断言——它需要一个真实的 F3 按键。

可以先写的自动化断言（`Tests/SpoolOSTests/`，用构造值，不建真窗口）：

1. `OverflowProxyWindow` 的 `collectionBehavior` 含 `.transient`、不含 `.managed`、不含 `.canJoinAllSpaces`。这一条可以直接读一个刚构造的窗口属性，不需要显示它。
2. 切 Space 时替身被销毁：假替身呈现器在 `handleSpaceChanged()` 之后收到 `dismiss`，且新 Space 的 `applyLayout()` 产生的是 `present` 而不是复用。用现有 `FakeStandInPresenter` + `OrderedEventLog` 断言事件次序：`dismiss` 排在 `present` 之前。
3. 切换前后替身数量：切 Space 后，上一 Space 呈现过的替身标识全部不在 `presentedRects` 里。

真机步骤（写进本 ticket 的 `## Answer`，附观察结果）：

1. 打开一个应用的窗口，把它缩到一个容器小到装不下 → 出现模糊截图代理。
2. 按 F3 打开 Mission Control → **替身不应出现在窗口铺排里**。
3. 切到另一个 Space，再切回来 → **替身不应在错的那个 Space 上出现过**。

## 验收

- `grep -rn "canJoinAllSpaces" Sources/SpoolCore/UI/OverflowProxyWindow.swift` 零命中。
- `OverflowProxyWindow` 的 `collectionBehavior` 是 `.transient` 与 `.ignoresCycle` 两项。
- `handleSpaceChanged()` 在 `adoptSpace()` 之前调用 `discardAllProxies()`。
- 自动化断言三条全绿；`swift test` 全绿且测试声明计数不下降。
- 真机三条步骤的结果写进 `## Answer`（若某条未验证，明写"未验证"）。

## 不在范围

- 替身的视觉（圆角、图标尺寸、标题隐藏阈值）。
- `NSPanel` 改造。
- 聚焦气泡底板与分割把手的 `collectionBehavior`（它们用 `.canJoinAllSpaces` 是对的：气泡与把手在所有 Space 上都该在场）。
