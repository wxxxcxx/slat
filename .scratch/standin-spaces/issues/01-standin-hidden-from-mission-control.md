# 01 — 替身窗口不该进 Mission Control，也不该跨 Space

Status: resolved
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

## Answer

提交：`b993f0f`（窗口属性）、`28eb862`（切 Space 销毁 + 注入透传 + 对应测试）。两者都基于
`e0acd62`。

做了什么：

- `OverflowProxyWindow.init` 的 `collectionBehavior` 从 `[.ignoresCycle]` 改成
  `[.transient, .ignoresCycle]`，注释写明三条理由（三者互斥、`.transient` 是唯一被验证过的
  那一位、不用"加入所有 Space"、不换 `NSPanel`）。
- `TilingCoordinator.handleSpaceChanged()` 在 `focus.hideBackdrop()` 之后、`adoptSpace()` 之前
  调 `managed.discardAllProxies()`，注释写明顺序理由（销毁早于 `adoptSpace`，否则随后的
  `applyLayout()` 会复用旧 Space 的替身）。
- 测试可断言事件次序：`WindowModel.init` 与 `TilingCoordinator.init` 各透传一个
  `standIns: StandInPresenter? = nil`，既有调用点不受影响。

新增 4 条自动化测试（两个新测试文件，覆盖本 ticket 列出的三条断言）：

- `Tests/SpoolOSTests/StandInWindowBehaviorTests.swift` — 新构造的替身含 `.transient`、不含
  `.managed`、不含 `.canJoinAllSpaces`（2 条）。
- `Tests/SpoolOSTests/SpaceSwitchStandInTests.swift` — 切 Space 后 `log.standIns` 的次序是
  `present`（旧 Space）→ `dismiss` → `present`（新 Space），且被 dismiss 的是旧 Space 呈现过的那个
  窗口；窗口在新 Space 不存在时不留下任何立着的替身（2 条）。
  - 已做过反向验证：删掉 `handleSpaceChanged()` 里那行 `discardAllProxies()` 后，次序断言变红
    （`kinds` 只剩旧 Space 的那一条 `present`），恢复后变绿。

验证：

- `swift test`：**334 条 / 31 套件全绿**（改动前 330 / 30）。
- 测试声明计数：**448 → 452**（`grep -rho -e '@Test' -e 'func test[A-Za-z0-9_]*(' Tests | wc -l`）。
- `grep -rn "canJoinAllSpaces" Sources/SpoolCore/UI/OverflowProxyWindow.swift`：**零命中**
  （代码里没有该标识符；注释里也只写"加入所有 Space 的那一位"，不出现字面量）。

真机三步（**第 2 条已验证通过，第 1、3 条部分验证**，2026-11-11 在 macOS 27.0.1 上复测）：

1. 打开一个应用的窗口，把它缩到一个容器小到装不下 → 出现模糊截图代理：**已验证**。`spool status` 里 7 个受管窗口中，Zed（`#5696`，460x240）与 Telegram（`#74`，1169x584）处于 State 3，真实窗口停在 `offscreenCorner` 算出的 `(1919, 1048)` 与 `(1919, 1014)`，替身立在容器里。
2. 按 F3 打开 Mission Control → 替身不应出现在窗口铺排里：**已验证通过**。截图中 Mission Control 只铺出 7 个真实窗口（Orca、Finder×2、Chrome、Telegram、Ghostty、Zed），**没有任何毛玻璃替身块**。
3. 切到另一个 Space，再切回来 → 替身不应在错的那个 Space 上出现过：**未完成**。这台机器只有一个普通 Space（`ManagedSpaceID=1`；另两个是 `type=4` 的全屏空间），无法构造这台机器上的第二个普通 Space，所以这一条本轮没有条件验证。它依赖 `handleSpaceChanged()` 里 `discardAllProxies()` 早于 `adoptSpace()` 的次序，而那条次序已由 `SpaceSwitchStandInTests` 的自动化断言钉住（并做过反向验证）。

第 3 条留给有多个普通 Space 的机器复测，结论不得由本 ticket 推定。

顺带发现两条与本张无关的新缺陷，另开为 05 号：`orphanRescue()` 会把我们自己停在屏外的 State 3 窗口当孤儿拉回屏幕中央（日志里 `window rescued from offscreen | window=74` 就是 Telegram 被拉回的那一次），以及证据不足而进了浮动层的窗口在子角色变可读之后仍无法回到树里。
