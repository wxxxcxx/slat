# 04 — 替身呈现 port，让"先盖后移"成为可断言的不变量

Status: resolved
Blocked by: 03

## 目标

替身窗口的呈现与销毁从引擎里直接 new 一个窗口子类，改为经一条 port 表达。

## 背景

替身窗口是四态渲染里唯一不可测的部分。布局应用的四态分支本身很薄，但它调用的呈现、停车、销毁全是真窗口操作，因此今天只能测到"四态判定对不对"，测不到"这一趟布局对每个窗口做了什么、按什么顺序做"。

替身窗口类同时装着三类东西，只有一类是它自己的职责：

- 产品视觉：毛玻璃材质、圆角、白色描边、应用图标尺寸计算、标题隐藏阈值。
- 坐标翻转：把引擎坐标（左上原点、Y 向下）翻成 AppKit 坐标，并且又一次读了屏列表第一块。
- 四态切换：带截图还是纯图标。

## 范围

新增替身呈现 port，两个方法：

- `present(standIn:at:showing:)` —— `standIn` 是它替的真实窗口标识；`at` 是引擎坐标系的矩形；`showing` 只有两个取值：带截图、纯图标。
- `dismiss(for:)` —— 按真实窗口标识销毁。

引擎只告诉它"该显示什么"，不告诉它圆角多少、图标多大。

该 port 属引擎层，不进系统能力层——它承载产品视觉与策略，不是系统 API 的封装。

真实实现留在引擎层的界面目录，坐标翻转只发生在其内部，并改为使用经读数 port 取到的显示器，不再直接读屏列表。

## 测试

假实现记录每次呈现与销毁，进共用事件日志。

断言：

1. 四态判定为模糊截图代理时，`present` 携带"带截图"，且矩形等于容器矩形。
2. 四态判定为纯图标代理时，`present` 携带"纯图标"。
3. 窗口回到能装下的状态时，`dismiss` 被调用一次。
4. 次序：`present` 必须排在真实窗口 `park` 之前。

## 验收

- 引擎里不再有 `new` 替身窗口的调用点。
- 替身窗口实现里不再直接读屏列表。
- 四态评估与呈现的关系只经由 port 表达。
- 全部测试通过，测试数量不减少。

## 不在范围

- 替身窗口的视觉调整。
- 判断"容器太小该不该降级"的逻辑（属四态评估，不改）。
- 拖拽交换的手势处理（不改）。

## Answer

已完成，两个提交：`fb2712f`（port、真实现、引擎接线、假实现）与 `5553255`（四个断言的测试）。

**接口**：
- `StandIn` 是 `WindowID` 的类型别名（spec 原文："`StandIn` 是窗口标识"）。
- `StandInContent` 只有两个取值：`.snapshot(WindowScreenshot?)` 与 `.iconOnly`。`Equatable` 手写而不是合成，因为 `WindowScreenshot` 不实现它：比较截图要比 PNG 字节，只比尺寸会让两张不同的图相等。
- `StandInPresenter`：`present(standIn:at:showing:)` 与 `dismiss(for:)`。属 `Sources/SpoolCore/UI/`，不进 `SpoolKit`。

**三个岔口的定稿**（见 `/Users/W/Workspace/Personal/spool-notes/design/04-standin-decisions.md`）：
1. port 只给窗口标识，真实现 `SystemStandInPresenter` 持有 `DesktopReading` 自取 pid——图标与标题是"替哪个进程"的属性，不该由引擎传。
2. 截图异步后到：布局那一刻传 `.snapshot(nil)`，worker 拍到帧后按 `ManagedWindows.presentedRects` 记下的矩形再 `present` 一次。presenter 不自己抓图：背压与节流（500ms 周期、按容器宽高比反算尺寸）属引擎调度，不是呈现。
3. `orderFront` 只留在真实现的 `present` 里。`LayoutApplier` 的两处 `proxy.orderFront(nil)` 与 `OverflowProxyWindow.update` 内部的 `if !isVisible { orderFront }` 全部删除，`TilingCoordinator.handleProxyEvent` 里点击替身后的 `orderFront` 也删除——那一次本来就已在场上。

**测试**：`swift test` 320 条 / 27 套件全绿；测试声明数 431 → 435（新增 4 条，无删减）。新增 `Tests/SpoolKitTests/StandInPresenterTests.swift`，四条断言对应 ticket 原文的四条；次序断言比较共用事件日志里 `.standIn(.present)` 与 `.write(.park)` 的下标。测试假实现 `FakeStandInPresenter` 与假读数、假写入、假诊断共用 `OrderedEventLog`，后者新增 `case standIn`。

**验收证明**：
- `grep -rn "OverflowProxyWindow(" Sources` → 只有 `SystemStandInPresenter.swift:67` 一处。
- `grep -rn "orderFront" Sources/SpoolCore` → 替身相关只剩 `SystemStandInPresenter` 的 `present`/`raise` 两处。
- `grep -rn "NSScreen" Sources/SpoolCore` → 零命中。

**两处偏差与判断**：
1. `hideAllProxies()`（暂停平铺的路径）改为逐条 `dismiss`，不再"藏起窗口并保留复用"。port 只有呈现与销毁两个方法，而暂停之后再布局本来就该重新呈现一次（图标与截图都要按当时的容器重新算）。把"藏起来"留成真实实现的私有分支会让真假两条路径分叉，而那正是这条接缝要统一掉的东西。
2. `place`/`park` 的写入路径不变：`ManagedWindows` 仍持有替身矩形记录，`LayoutApplier` 仍先 `present` 再 `park`，所以"先盖后移"的次序由代码顺序保证、由测试断言钉住。

**不在范围**：替身视觉常量（圆角 10、图标 48、标题隐藏阈值 100）一个未改；四态判定逻辑未改；拖拽交换手势未改。`OverflowProxyWindow.update` 里那个从未被使用的 `config` 参数被删掉——它不是行为改动。
