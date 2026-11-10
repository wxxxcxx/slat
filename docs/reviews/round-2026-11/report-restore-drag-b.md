# 报告：平铺窗口被外力拖移后无法自动拉回（restore-drag-b）

- 任务：修复 `syncWindows()` 在 `membershipChanged == false` 时跳过 `applyLayout()`，导致被拖动标题栏移出槽位的平铺窗口永远停留在原地。
- 分支：`wxxxcxx/restore-drag-b`
- 最终 commit：`40be5e03819353ed7ac4340a7bcbe5eae0f8ca1d`
- 基线 commit：`54c7c3f`（本轮开工前的 HEAD）

---

## 1. 改动清单与设计决策

### 1.1 新增 `Sources/SpoolCore/Runtime/SyncTick.swift`

一次 0.3s 巡检在 `reconcileMembership()` 之后要做的事，从 coordinator 里的一个 `if/else` 变成一份**有序步骤清单**：

```swift
static func steps(afterReconciling membershipChanged: Bool) -> [Step] {
    membershipChanged ? [.layout] : [.layout, .focusCheck]
}

@MainActor
static func run(afterReconciling membershipChanged: Bool, on runner: SyncTickRunner) {
    for step in steps(afterReconciling: membershipChanged) {
        switch step {
        case .layout:      runner.applyLayout()
        case .focusCheck:  runner.checkAndUpdateFocus(fromClick: false)
        }
    }
}
```

**为什么用 `[Step]` 而不是两个布尔量**：顺序本身是规则的一部分 —— 必须先把窗口摆回槽位，再去看 OS 焦点落在谁身上。把顺序写成数组，顺序错了 `steps(...) == [.layout, .focusCheck]` 就会失败；用两个独立调用就断言不到顺序。

**为什么引入 `SyncTickRunner` 协议**：`syncWindows()` 是 `private`，而且它开头就调 `model.pendingSpaceChange()`（会问 SkyLight 当前 Space）。测试里调不到它。协议的**唯一目的**是给 `SyncTick.run` 一个可替换的执行者，让"这一步清单被完整执行"可以在无桌面环境下断言。生产环境只有 `TilingCoordinator` 一个实现，且它实现的两个方法（`applyLayout`、`checkAndUpdateFocus`）本来就是 `public` 命令，没有新增转发方法。

判据（AGENTS.md §1.1）：这是 Extract Class 的"方法要连数据一起搬"的反向应用 —— `SyncTick` 不持有任何状态、不读任何字段，所以它**不应该**成为 `TilingCoordinator` 的注入依赖；反过来，它要驱动的两件事恰好是 coordinator 已经对外承诺的两个命令，接口因此没有额外耦合。`SyncTickRunner` 的 2 个方法全部来自既有 public API（Feature Envy 不成立：`SyncTick.run` 只转发，不读任何对象内部数据 —— 它是 Middle Man，但它替代的是 coordinator 里同样的两行转发，且带来可测试性，属于可接受的一层）。

### 1.2 修改 `Sources/SpoolCore/TilingCoordinator.swift`

```swift
-        if membershipChanged {
-            applyLayout()
-        } else {
-            checkAndUpdateFocus()
-        }
+        SyncTick.run(afterReconciling: membershipChanged, on: self)
```

`syncWindows()` 的三道门（`isEnabled` / `dragToSwap.isDragging` / `geometry.isSettling`）和 Space 切换分支**完全保留**，位置不变：

```swift
private func syncWindows() {
    guard isEnabled, !dragToSwap.isDragging, !geometry.isSettling else { return }
    if model.pendingSpaceChange() != nil { handleSpaceChanged(); return }
    let membershipChanged = model.reconcileMembership()
    focus.recoverFocusIfFloatLost(config: config)
    SyncTick.run(afterReconciling: membershipChanged, on: self)
}
```

### 1.3 新增 `Sources/SpoolCore/UI/OverlayPlacement.swift` + 两个浮层各加 1 个字段

布局应用现在每 0.3s 都会跑，而它会重画两个浮层窗口（焦点底板、Gap 分割把手）。`LayoutApplier.needsApply` 保证了**真实窗口**不重复写，但浮层原来是无条件 `setFrame`；`SplitHandleOverlay.update(gapRect:)` 还会先 `removeTrackingArea` 再 `addTrackingArea`。所以新增一条与 `needsApply` 同形的规则：

```swift
static func needsPlacing(current: Rect?, isVisible: Bool, next: Rect) -> Bool {
    guard isVisible, let current else { return true }
    return current != next
}
```

- `FocusBackdropWindow`：新增 `private var placedRect: Rect?`，命中即 `return`，不重设 frame、不重设圆角。
- `SplitHandleOverlay`：新增 `private var placedGapRect: Rect?`，命中即 `return`，不重设 frame、不重建 tracking area。

两处都在 `NSScreen.screens.first` 查到之后才记录"已放置"矩形，所以"本次没放成"不会被误记成"已放在那里"。

第 3 条要求（"不得引入额外的重复重绘开销"）就是这两处：**真实窗口**由 `needsApply` 守，**浮层**由 `needsPlacing` 守。

### 1.4 修改 `docs/DESIGN_SPEC.md`

在 §四.4（禁止手动拉边框 & 拖拽标题栏交换位置）之后新增 **§四.5 外力移出槽位的窗口必须被拉回（Restore on Drift）**，把这条行为规则、实现点、浮动窗口豁免、测试位置写进规范。

### 1.5 禁止清单核对

| 禁止项 | 状态 |
| :--- | :--- |
| 不得破坏 `LayoutApplier.needsApply` / `LayoutEffect` | `Layout/LayoutApplier.swift` **零改动**（`git diff 54c7c3f HEAD -- Sources/SpoolCore/Layout/` 为空） |
| 不得改变浮动窗口独立性 | 浮动窗口不在 `ContainerTree`，`tree.allLeaves()` 不产出它们；新增代码没有触碰 `FloatingLayer` / `ManagedWindows` |
| 不得引入阻塞或死循环 | `SyncTick.run` 是纯顺序调用；没有 `sleep`、没有 `while`、没有轮询 |

---

## 2. 新增测试的断言设计与变异测试

### 2.1 `Tests/SpoolKitTests/SyncTickTests.swift`（7 个测试）

用一个 `RecordingRunner: SyncTickRunner` 记录被调用的步骤名与 `fromClick` 值，不碰任何真实窗口。

| 测试 | 断言 | 守住什么 |
| :--- | :--- | :--- |
| `changedMembershipLaysOut` | `steps(true) == [.layout]`，且 `calls == ["layout"]` | 成员变化时仍然只布局、不重复查焦点 |
| `unchangedMembershipStillLaysOut` | `steps(false) == [.layout, .focusCheck]`，且 `calls == ["layout", "focusCheck"]` | **顺序**与**内容**都对 |
| `regressionUnchangedMembershipKeepsLayout` | `calls` 含 `"layout"`，且 `"layout"` 恰好出现 1 次 | 缺陷本体（跳过布局）+ 过度修复（每次跑两遍布局） |
| `focusCheckIsNotAClick` | `clickFlags == [false]` | 巡检不是点击路径 |
| `draggedWindowIsPulledBackByTheTick` | `steps(false).contains(.layout)` **且** `needsApply(effect: 容器矩形, lastApplied: 同, liveFrame: 被拖 300pt 的矩形) == true` | 把"巡检会布局"与"布局会拉回被拖窗口"两段接起来 |
| `unmovedWindowSkipsTheExtraPass` | `needsApply(..., liveFrame: 容器矩形) == false` | 未移动的窗口不产生写入 |
| `coordinatorTickDelegatesToSyncTick` | 读 `TilingCoordinator.swift` 源码，取 `private func syncWindows() { … }` 的函数体，断言含 `SyncTick.run(afterReconciling: membershipChanged, on: self)`，且函数体内**不含** `applyLayout()` / `checkAndUpdateFocus()` | 调用点本身 |

**关于最后那条"读源码"的测试**：`syncWindows()` 是 `private`，且第一句就向 SkyLight 询问当前 Space，测试进程里既拿不到也走不通。变异测试数据（见 2.3 的 M6）证明：把调用点改回旧 `if/else`，**其它所有测试仍然全绿**——如果不读源码，这个缺陷可以无声回归。读一个函数体、断言两句存在/不存在，是这一层能拿到的最小守卫；代价是在函数被改名或移动时会误报，所以注释里写明了原因。

### 2.2 `Tests/SpoolKitTests/OverlayPlacementTests.swift`（5 个测试）

纯值比较，不创建 `NSWindow`：

| 测试 | 断言 |
| :--- | :--- |
| `firstPlacementAlwaysRuns` | `current == nil` → 必须放置 |
| `hiddenOverlayIsPlaced` | `isVisible == false` 且矩形相同 → 必须放置（隐藏后只有放置路径会 `orderFront`） |
| `unchangedVisibleOverlaySkips` | 可见 + 矩形相同 → 跳过 |
| `movedOverlayIsPlaced` | 可见 + 矩形变化 → 放置 |
| `subPointChangeCounts` | 1pt 位移算真变化（这里比较的是布局算出的 `Rect`，不是 AX 回读的圆整值，所以不用 `frameTolerance`） |

### 2.3 变异测试结果

脚本：`/tmp/mutate3.sh`；原始输出：`/tmp/mutation3.txt`。每个变异测完立即从备份恢复源码，最后一并复跑确认回到 307 全绿。

| # | 变异 | 结果 | 失败测试数 |
| :--- | :--- | :--- | :--- |
| M1 | `steps(false) = [.focusCheck]`（**还原原始缺陷**） | 失败 | 5 个 issue / 3 个测试 |
| M2 | `steps(false) = [.focusCheck, .layout]`（顺序颠倒） | 失败 | 2 |
| M3 | `steps(false) = [.layout, .focusCheck, .layout]`（布局跑两遍） | 失败 | 3 |
| M4 | `steps(true) = [.focusCheck]`（成员变化时不再布局） | 失败 | 2 |
| M5 | `run` 里传 `fromClick: true` | 失败 | 1 |
| M6 | coordinator 改回旧 `if/else`（**绕过 `SyncTick`**） | 失败 | 2（正是 2.1 最后一条测试） |
| M7 | `needsPlacing` 恒返回 `true`（每个 tick 都重画浮层） | 失败 | 1 |
| M8 | `needsPlacing` 恒返回 `false`（浮层再也不跟布局） | 失败 | 4 |
| M9 | `needsPlacing` 忽略 `isVisible`（隐藏的浮层回不来） | 失败 | 1 |

9 个变异全部被守卫。其中 M1–M5、M7–M9 由 2.1 / 2.2 的行为测试直接抓住；M6 一开始**全绿通过**（因为调用点是 private，没有任何测试能观察到它），加入 2.1 最后那条读源码测试之后才被抓住。

---

## 3. `swift build` 与 `swift test` 的完整输出

### 3.1 环境

```
swift-driver version: 1.168.6 Apple Swift version 6.4 (swiftlang-6.4.0.34.1 clang-2100.3.34.1)
Target: arm64-apple-macosx27.0
```

### 3.2 `swift build`（先 `rm -rf .build`，全量重建）

```text
Building for debugging...
[Constructing description]
[Planning deferred tasks]
[54 / 160] Spool_SpoolKit
[56 / 160]
[81 / 171] CLua
[97 / 171]
[99 / 174]
[114 / 174] CLua
[121 / 174] CLua
[127 / 174] CLua
[133 / 174] CLua
[133 / 174] SpoolKit
[143 / 251]
[145 / 251] CLua
[148 / 251]
[157 / 251]
[158 / 251]
[160 / 251]
[165 / 251]
[167 / 251]
[169 / 251]
[172 / 251]
[176 / 251]
[178 / 251]
[181 / 251]
[182 / 251]
[191 / 251]
[194 / 251]
[195 / 251]
[197 / 251]
[200 / 251]
[201 / 251]
[212 / 251] SpoolKit
[213 / 251] SpoolKit
[220 / 252] OrcaLimitsExample-product
[222 / 253] SpoolKit
[222 / 253] OrcaLimitsExample-product
[229 / 266] SpoolCore
[230 / 266] OrcaLimitsExample-product
[232 / 266] SpoolCore
[240 / 266] SpoolCore
[245 / 266] SpoolCore-product
[252 / 267]
[253 / 268] SpoolCore
[257 / 272]
[259 / 272] SpoolCore
[259 / 272] spool-product
[263 / 275] SpoolApp-product
[267 / 275] spool-product
[269 / 275] SpoolApp-product
[271 / 275] spool-product
Build complete! (19.31 sec)
SWIFT_BUILD_EXIT=0
```

### 3.3 `swift test`（先 `rm -rf .build` 后顺序执行，首次运行含编译）

```text
Building for debugging...
[Computing dependencies]
[Pre-planning 1 / 299]
[Planning deferred tasks]
[12 / 45]
[18 / 29] SpoolKitTests-product
[20 / 46]
[22 / 46]
[23 / 46]
[24 / 46]
[35 / 46] SpoolKitTests-product
[40 / 46] SpoolKitTests-product
[42 / 46] SpoolKitTests-product
Build complete! (15.24 sec)
Test Suite 'All tests' started at 2026-11-10 09:06:40.756.
Test Suite 'All tests' passed at 2026-11-10 09:06:40.758.
	 Executed 0 tests, with 0 failures (0 unexpected) in 0.000 (0.002) seconds
◇ Test run started.
↳ Testing Library Version: 2084
↳ Target Platform: arm64e-apple-macos14.0
◇ Suite "Layout pass skips unchanged windows" started.
◇ Suite "Overlay redraw is skipped when nothing moved" started.
◇ Suite "Container Tree & i3 Layout Tests" started.
◇ Suite "Display Type Tests" started.
◇ Suite "Window size floor reads CG bounds (D4)" started.
◇ Suite "LayoutConfig JSON decoding & config file loading" started.
◇ Suite "Floating geometry" started.
◇ Suite "SpoolKit Unified Window Model Tests" started.
◇ Suite "Four-State Tiling Evaluator Tests" started.
◇ Suite "Floating layer" started.
◇ Suite "Lua configuration loading" started.
◇ Suite "Configured key bindings" started.
◇ Suite "Floating window defect fixes D1-D5" started.
◇ Suite "Lua runtime" started.
◇ Suite "LPC / Local IPC & RPC Protocol Tests" started.
◇ Suite "Floating window classification" started.
◇ Suite "spool config file operations" started.
◇ Suite "Focus ownership" started.
◇ Suite "Sync tick lays out without a membership change" started.
◇ Suite "KeyChord parsing" started.
◇ Suite "SpaceID Tests" started.
◇ Suite "Window filter presets" started.
◇ Suite "Layout Command Wiring Tests" started.
◇ Suite "Swap Command Wiring Tests" started.
◇ Test "a visible overlay already at the requested rectangle is left alone" started.
◇ Test "a visible overlay moves when the requested rectangle changed" started.
◇ Test "DisplayID equality and hashing" started.
◇ Test "a parked window resized by the snapshot worker still skips" started.
◇ Test "an overlay no pass has placed yet is placed" started.
◇ Test "a one-point change is a real move, not rounding to ignore" started.
◇ Test "a hidden overlay is placed even when its rectangle did not change" started.
◇ Test "SpaceType description distinguishes known from unknown values" started.
◇ Test "second identical icon-proxy pass is skipped" started.
◇ Test "a changed normal size applies" started.
◇ Test "SpaceType sends unmeasured values to other(Int)" started.
◇ Test "DisplayID encodes as a bare JSON string, not an object" started.
◇ Test "a changed normal frame applies" started.
◇ Test "DisplayID accepts the measured UUID string form" started.
◇ Test "SpaceType rawValue round-trips for known and unknown values" started.
◇ Test "second identical normal pass is skipped" started.
◇ Test "the record round-trips, is dropped by forget, and is pruned" started.
◇ Test "setOrientation: focusedNodeID keeps the same node identity" started.
◇ Test "Rule 8: Focused split container as starting point is treated as child of parent" started.
◇ Test "Invalid enum value is rejected, not silently defaulted" started.
◇ Test "Rule 4: 'off' mode does not wrap at boundary" started.
◇ Test "SpaceType Codable roundtrip for known and unknown values" started.
◇ Test "dropping a proxy, hiding all proxies and discarding all proxies drop the records" started.
◇ Test "Broken config file falls back to defaults instead of crashing" started.
◇ Test "Node swapping swaps window positions" started.
◇ Test "Valid Lua config file is loaded from disk" started.
◇ Test "DisplayID accepts the empty string" started.
◇ Test "Single window insertion preserves sibling container size and avoids flattening" started.
◇ Test "Geometry types operations (Point, Size, Rect)" started.
◇ Test "sub-point rounding on a parked window still skips" started.
◇ Test "neither reading yields no size at all" started.
◇ Test "DisplayBridge maps the main display to a non-empty DisplayID" started.
◇ Test "Window enumerator queries unified Window list" started.
◇ Test "a partial change is a clamp that reports the value to build on" started.
◇ Test "one axis applied and the other clamped is still a clamp" started.
◇ Test "first pass always applies: an empty record never skips" started.
◇ Test "a known size below the floor fails it" started.
◇ Test "snapshot proxy: a changed aspect ratio or capture size applies" started.
◇ Test "swapDirection: split target descends along focus stack (hsplit[ A, vsplit[ B, C ] ])" started.
◇ Test "Partial config JSON keeps defaults for unmentioned fields" started.
◇ Test "Missing config file is created from the bundled default, then loaded" started.
◇ Test "Type mismatch is rejected" started.
◇ Test "icon proxy: same proxyRect but a different offscreenRect applies" started.
◇ Test "SpaceType maps the two measured values" started.
◇ Test "swapDirection: at the edge with focusWrapping .on wraps to the other end" started.
◇ Test "i3 spellings yes/no map to on/off in JSON" started.
◇ Test "Capture options and non-existent window handling" started.
◇ Test "an unknown size fails the floor, it is not excused from it" started.
◇ Test "swapDirection: direction that matches no axis has no neighbour" started.
◇ Test "Default focusWrapping is off (deliberate divergence from i3's on)" started.
◇ Test "Unknown fields are ignored, not rejected" started.
◇ Test "Partial padding block keeps defaults for omitted sides" started.
◇ Test "parked window dragged away is re-parked even though the state is unchanged" started.
◇ Test "resize to the left and up moves the origin so the far edge stays put" started.
◇ Test "snapshot proxy: same proxyRect but a different offscreenRect applies" started.
◇ Test "a size exactly at the floor passes, one point under it fails" started.
◇ Test "setOrientation: focus on a split resolves the target to that split's parent" started.
◇ Test "DisplayBridge output converts back to the same CGDirectDisplayID" started.
◇ Test "focusNext and focusPrev in parent orientation" started.
◇ Test "the wider on-screen filter keeps a real 900x600 window" started.
◇ Test "Rule 2: Axis mismatch does not stop search and bubbles up (hsplit[ A, vsplit[ B, C ] ])" started.
◇ Test "a centred window whose container moved but whose frame did not still skips" started.
◇ Test "the filter drops a window whose size is entirely unknown" started.
◇ Test "blurSnapshotProxy -> iconOnlyProxy applies" started.
◇ Test "Window model initialization and properties" started.
◇ Test "Full config JSON decodes every field" started.
◇ Test "WindowLimits clamps proposed sizes correctly" started.
◇ Test "resize to the right and down pushes the far edge out" started.
◇ Test "visible window resized by its application is re-applied" started.
◇ Test "Permissions query does not crash" started.
◇ Test "re-recording overwrites the previous effect" started.
◇ Test "Hierarchical focus parent and child navigation" started.
◇ Test "sub-pixel noise counts as equal" started.
◇ Test "Fixed-size slack is per-axis: an unfixed height axis still proxies when too short" started.
◇ Test "the settle window is long enough for the measured latency" started.
◇ Test "Single window dwindle occupies entire padded screen area" started.
◇ Test "the shipped default.lua parses to the documented defaults" started.
◇ Test "the AX frame is used only when CG bounds are missing" started.
◇ Test "removing clears both orders and the cache" started.
◇ Test "State 2: Centered when container exceeds maxWidth or maxHeight" started.
◇ Test "Window removal collapses singleton split container" started.
◇ Test "an unreadable live frame is not evidence that the window is in place" started.
◇ Test "a syntax error falls back to the whole built-in default" started.
◇ Test "an entry without bounds gets cgBounds == nil, not a zero-sized rect" started.
◇ Test "every preset excludes the enumerating process by default" started.
◇ Test "proxy -> normal applies" started.
◇ Test "cached size-settability survives until invalidated" started.
◇ Test "SpoolKit top-level facade with unified Window" started.
◇ Test "an infinite loop is aborted within the budget and falls back to defaults" started.
◇ Test "move shifts only the axis of the direction, by the fixed step" started.
◇ Test "second identical snapshot-proxy pass is skipped" started.
◇ Test "setOrientation: noop on an already-matching target leaves the tree untouched" started.
◇ Test "snapshot proxy: a changed proxyRect applies" started.
◇ Test "setOrientation: three-level chain flips every level" started.
◇ Test "Rule 6: focusParent twice then direction press moves at top level" started.
◇ Test "CG bounds win over the AX frame when both exist" started.
◇ Test "the filter drops the enumerating process's own windows" started.
◇ Test "Rule 7: focusChild returns the focus-stack top leaf" started.
◇ Test "a partial padding table keeps 12 for the omitted sides" started.
◇ Test "the config sandbox removes the coroutine library" started.
◇ Test "setOrientation: a single-leaf tree has no parent container to flip" started.
◇ Test "makeWindow reads kCGWindowBounds and leaves the AX handle nil" started.
◇ Test "Two window dwindle splits horizontally when W >= H" started.
◇ Test "the own-process exclusion can be switched off explicitly" started.
◇ Test "a pcall-guarded infinite loop is aborted, not swallowed (the §4bis gap)" started.
◇ Test "an empty layer has no neighbour" started.
◇ Test "the wider on-screen filter drops a 32pt strip that has no AX handle" started.
◇ Test "setOrientation: four-level chain flips every level, ratios byte-for-byte identical" started.
◇ Test "State 4: Icon-Only Proxy when container drops below iconOnlyThreshold" started.
◇ Test "an entry without a chord rejects the whole configuration" started.
◇ Test "an unknown action name rejects the whole configuration" started.
◇ Test "all 12 bindings in the bundled default.lua parse" started.
◇ Test "Three window dwindle splits W2 container vertically" started.
◇ Test "Rule 5: 'force' vs 'on' divergence in hsplit[ X, hsplit[ A, B ] ]" started.
◇ Test "a field with the wrong type falls back to the whole built-in default" started.
◇ Test "the priority is exercised end to end: CG says too small although AX says large enough" started.
◇ Test "a keys table with 3 entries parses to 3 bindings, in order" started.
◇ Test "an unwritable config location falls back to defaults instead of crashing" started.
◇ Test "backdropSpread defaults to half the gap" started.
◇ Test "setOrientation: flips the whole ancestor chain, not just the nearest split" started.
◇ Test "unchanged geometry is a refusal, not a clamp" started.
◇ Test "swapDirection: ratios stay bound to slots, not to windows" started.
◇ Test "a missing init.lua is created from the bundled default and then loaded" started.
◇ Test "State 3: Blur Snapshot Proxy when container drops below minWidth" started.
◇ Test "a chord bound twice rejects the whole configuration" started.
◇ Test "setOrientation: single level flips the root, keeping child order and ratios" started.
◇ Test "a leftover config.json is reported and left untouched" started.
◇ Test "Rule 1: Sibling walk inside horizontal and vertical splits" started.
◇ Test "an absent keys global yields an empty binding list" started.
◇ Test "the table keeps the first entry for a repeated chord" started.
◇ Test "adding appends to the top of the stack" started.
◇ Test "a table field with the wrong shape is rejected" started.
◇ Test "swapDirection: horizontal siblings exchange slots, focus stays on the moved window" started.
◇ Test "no bindings means nothing matches and nothing crashes" started.
◇ Test "the step is 20 px, not a tunable guess" started.
◇ Test "repeated moves accumulate from the observed current value" started.
◇ Test "the user config path is ~/.config/spool/init.lua" started.
◇ Test "Rule 3: 'on' mode at outer edge wraps to focus-stack top (not array order)" started.
◇ Test "Fixed-size window (minW == maxW == 740): only far-below-min widths proxy" started.
◇ Test "Codable decoding of LayoutConfig still works" started.
◇ Test "D2: an empty floating layer keeps every candidate" started.
◇ Test "scripting mode keeps pcall and coroutine (the documented contrast)" started.
◇ Test "D2: the surviving candidates still dwindle in active Z-order" started.
◇ Test "a whole config round-trips through JSON with its keys intact" started.
◇ Test "a chunk cannot rebuild pcall in pure Lua to swallow the abort" started.
◇ Test "D5: geometry command re-entrancy is rejected during active settle" started.
◇ Test "empty table has length zero" started.
◇ Test "State 1: Normal when container accommodates window limits" started.
◇ Test "one missing modifier does not match" started.
◇ Test "an exact hit is applied" started.
◇ Test "swapDirection: vertical siblings exchange slots" started.
◇ Test "the startup summary lists every configured chord" started.
◇ Test "left and right walk the stack in order" started.
◇ Test "the config sandbox removes pcall, xpcall and error" started.
◇ Test "a window not in the layer starts from the far end" started.
◇ Test "swapDirection: at the edge with focusWrapping .off nothing moves" started.
◇ Test "both conversion paths agree with each other" started.
◇ Test "IPCServer and IPCClient roundtrip over Unix Domain Socket" started.
◇ Test "Resizable window (minW 400, maxW 1200) is unaffected by the fixed-size slack" started.
◇ Test "D2: focusFloating on an empty layer does not get trapped" started.
◇ Test "the sandbox removes the dangerous entry points" started.
◇ Test "Directional navigation among leaf containers" started.
◇ Test "recency is independent of the stacking order" started.
◇ Test "D2: forget focused float falls back to tiling focus" started.
◇ Test "JSON decoding rejects an unknown action name" started.
◇ Test "a bound chord fires on an exact modifier match" started.
◇ Test "unknown globals are ignored" started.
◇ Test "D2: one float plus one tiled window yields one tiled leaf, and the counts add up" started.
◇ Test "reads a string array field" started.
◇ Test "the bundled default.lua is the resource that Package.swift copies" started.
◇ Test "wrong type throws instead of returning zero" started.
◇ Test "the default budget does not trip on a large config-like chunk" started.
◇ Test "a bound modifier set on the wrong key does not match" started.
◇ Test "D2: floats that are not visible change nothing" started.
◇ Test "variables are retained between evaluates" started.
◇ Test "a single float wraps to itself" started.
◇ Test "IPCClient detects when daemon is not running" started.
◇ Test "the default keys table evaluates without error and holds the 12 bindings" started.
◇ Test "one extra modifier does not match" started.
◇ Test "runaway recursion is aborted" started.
◇ Test "D2: tilingCandidates drops the floating windows and keeps Z-order of the rest" started.
◇ Test "R2 (Bug 2, P7): all focus and layer mutating entry points are guarded against re-entrancy during active settle" started.
◇ Test "R4 (Bug 4, P2): AX hiccup (nil subrole) does not downgrade cached tiled classification" started.
◇ Test "an empty init.lua yields every built-in default without an error" started.
◇ Test "reads number, string and boolean globals" started.
◇ Test "every HotkeyAction converts to its GlobalHotkeyManager.Action and back" started.
◇ Test "adding an existing window raises it instead of duplicating it" started.
◇ Test "a config that only sets gap keeps every other built-in default" started.
◇ Test "keys = {} is a legal empty list and the other fields still apply" started.
◇ Test "setBindings installs the parsed bindings and an empty list clears them" started.
◇ Test "a new layer is empty" started.
◇ Test "runtime error propagates the Lua message" started.
◇ Test "off-screen windows are ignored regardless of subrole" started.
◇ Test "every one of the 12 action names parses and renders back unchanged" started.
◇ Test "pruning drops windows that no longer exist" started.
◇ Test "D1: runtime subrole change invalidates classification cache" started.
◇ Test "an existing init.lua is never modified" started.
◇ Test "raise sequence is bottom-to-top, which is the order to raise them in" started.
◇ Test "R1 (Bug 1): forget focused float falls back to surviving float when tree is empty" started.
◇ Test "repeated reads do not drift the stack" started.
◇ Test "the runtime is usable after an abort" started.
◇ Test "D2: when every visible window is floating the candidate list is empty" started.
◇ Test "NSEvent.ModifierFlags map onto the four nameable modifiers" started.
◇ Test "D4: toggleFloating single leaf leaves coherent focus state" started.
◇ Test "an unparseable chord rejects the whole configuration" started.
◇ Test "up and down do nothing on a float" started.
◇ Test "CGEventFlags map onto the four nameable modifiers" started.
◇ Test "stage two does not override a locally settled class" started.
◇ Test "unknown subroles are floating, not tiled" started.
◇ Test "reset leaves the config file equal to the bundled default" started.
◇ Test "tableLength of a non-table is zero" started.
◇ Test "only CG layer 0 is managed" started.
◇ Test "check accepts the bundled default itself" started.
◇ Test "WindowFacts reads the three fields classification uses" started.
◇ Test "an infinite loop is aborted by the instruction budget" started.
◇ Test "standard windows defer to the size probe" started.
◇ Test "JSON decoding rejects an unparseable chord" started.
◇ Test "the top of the stack is the fallback entry point" started.
◇ Test "userConfigPath forwards LayoutConfig.userConfigPath" started.
◇ Test "missing globals: optionalNumber is nil, the typed readers throw" started.
◇ Test "missing fields return nil or an empty array" started.
◇ Test "reads number and boolean fields" started.
◇ Test "a standard window becomes tiled only when it accepts a size write" started.
◇ Test "reset when bundled default is missing throws and leaves config untouched" started.
◇ Test "dialogs are floating without any AX probe" started.
◇ Test "a binding round-trips through JSON" started.
◇ Test "syntax error names the chunk and the line" started.
◇ Test "successive evaluates accumulate in one state" started.
◇ Test "evaluates an arithmetic expression" started.
◇ Test "reset backs up an existing config, and the backup holds the original bytes" started.
◇ Test "an entry without an action rejects the whole configuration" started.
◇ Test "shift maps to .shift" started.
◇ Test "an infinite loop is aborted by the wall-clock budget" started.
◇ Test "reads fields of an array of tables" started.
◇ Test "a tiling owner reports the node, not a window" started.
◇ Test "check rejects a syntax error and a wrong field type" started.
◇ Test "a dragged tiled window is pulled back by the layout pass of an unchanged-membership tick" started.
◇ Test "check reports a missing file with the path in the message" started.
◇ Test "check never creates the file it is asked about" started.
◇ Test "cmd and command both map to .command" started.
◇ Test "a floating owner reports the window, not a node" started.
◇ Test "no owner reports neither" started.
◇ Test "a changed-membership tick lays out and does not re-check focus" started.
◇ Test "Hashable conformance in Set and Dictionary" started.
◇ Test "the two layers are distinguishable in one value" started.
◇ Test "both ends wrap unconditionally" started.
◇ Test "an unchanged-membership tick lays out first, then re-checks focus" started.
◇ Test "Integer literal construction sets rawValue" started.
◇ Test "check accepts a valid config and reports its values" started.
◇ Test "reset overwrites a stale .bak instead of refusing to back up" started.
◇ Test "reset without the bundled default touches nothing" started.
◇ Test "Regression: a tick with no membership change still performs the layout pass" started.
◇ Test "reset with no existing config creates the file and no backup" started.
◇ Test "description uses the canonical ctrl, alt, shift, cmd order" started.
◇ Test "RPCMethod.layout rawValue is "layout" and allCases has no duplicate rawValues" started.
◇ Test "existing presets keep their meaning" started.
◇ Test "a window that did not move costs no write on the extra layout pass" started.
◇ Test "space, tab, return, escape and esc parse" started.
◇ Test "Orientation words: valid spellings parsed case-insensitively, illegal spellings rejected" started.
◇ Test "Codable roundtrip and single number representation" started.
◇ Test "window passesMinimumSize checks cgBounds and handles nil" started.
◇ Test "all 11 punctuation keys parse to distinct key codes" started.
◇ Test "SpaceID and WindowID do not cross-contaminate in AnyHashable" started.
◇ Test "the printed default equals the bundled default.lua" started.
◇ Test "Equality and inequality comparisons" started.
◇ Test "the coordinator's tick delegates to SyncTick rather than deciding for itself" started.
◇ Test "onScreenAnyWindow differs from standardVisible only in the standard flag" started.
◇ Test "a nil subrole never resolves to tiled, even when it accepts a size write" started.
◇ Test "an unknown key throws unknownKey" started.
◇ Test "Direction words: illegal spellings are rejected" started.
◇ Test "CustomStringConvertible description returns raw number string" started.
◇ Test "single leaf tree has no ancestor split: returns false and does not crash" started.
◇ Test "chord parsing is case-insensitive" started.
◇ Test "the focus re-check a tick runs is never the click path" started.
◇ Test "modifier order does not affect equality" started.
◇ Test "passesMinimumSize returns false when size is below minimum dimensions" started.
◇ Test "the 12 hardcoded GlobalHotkeyManager bindings all parse" started.
◇ Test "RPCMethod.swap still serialises as "swap"" started.
◇ Test "a string of only separators throws emptyChord" started.
◇ Test "passesMinimumSize returns false when candidate size is unknown (nil)" started.
◇ Test "error descriptions name the offending token" started.
◇ Test "ManagedWindows excludes windows belonging to Spool's own process" started.
◇ Test "three-level chain flips every level, distinguishing whole-chain from single-level flip" started.
◇ Test "an unknown modifier throws unknownModifier" started.
◇ Test "swapDirection at the edge with focusWrapping .off: nil, tree unchanged" started.
◇ Test "the wider enumeration never returns a window the narrow one lacks" started.
◇ Test "swapDirection with a neighbour: returns (A, B) and swaps the slots" started.
◇ Test "focus on split resolves target to parent split" started.
◇ Test "redundant separators are tolerated" started.
◇ Test "Direction words: all 8 aliases are accepted, case-insensitively" started.
◇ Test "noop when target already has orientation: returns false and tree untouched" started.
◇ Test "the wider enumeration still applies the size floor" started.
◇ Test "valid flip returns true and flips root orientation, keeping children order and ratios" started.
◇ Test "modifiers without a key throw noKey" started.
◇ Test "ctrl and control both map to .control" started.
◇ Test "a bare key parses with empty modifiers" started.
◇ Test "description round-trips through init(parsing:)" started.
◇ Test "alt, opt and option all map to .option" started.
◇ Test "empty or whitespace-only input throws emptyChord" started.
◇ Test "the four arrow keys have distinct non-zero key codes" started.
◇ Test "the memberwise init agrees with parsing, and with description" started.
◇ Test "all 10 digits parse to distinct key codes" started.
◇ Test "parsed key codes equal the Carbon kVK_* constants" started.
◇ Test "all 26 letters parse to distinct key codes" started.
◇ Test "KeyModifiers is an OptionSet with distinct bits" started.
◇ Test "a repeated modifier throws duplicateModifier" started.
◇ Test "all four modifiers together" started.
spool: config error at /var/folders/md/fq1p0pls2w50zwnfcmp_dv780000gn/T/spool-config-broken-F4649925-EA8F-426F-B7BC-41EB9F5713DE/init.lua: config.lua:1: unexpected symbol near ')'; using built-in defaults.
spool: config error at /var/folders/md/fq1p0pls2w50zwnfcmp_dv780000gn/T/spool-lua-config-5361DEB4-77D7-494F-B14E-33540EC78581/init.lua: config.lua:1: unexpected symbol near <eof>; using built-in defaults.
spool: config error at /var/folders/md/fq1p0pls2w50zwnfcmp_dv780000gn/T/spool-lua-config-3C9F5DCF-39FC-4FA0-A4E5-52CB90A02818/init.lua: config.lua:1: attempt to call a nil value (global 'pcall'); using built-in defaults.
spool: config error in config.lua: config.lua: keys[1].chord is missing, expected a string; using built-in defaults.
spool: config error in config.lua: config.lua: keys[1].action is "nosuchaction", expected one of retile, focusLeft, focusRight, focusUp, focusDown, focusParent, focusChild, toggleTiling, focusFloating, focusTiling, toggleFloating, quit; using built-in defaults.
spool: config error in config.lua: config.lua: keys[1].action is "nosuchaction", expected one of retile, focusLeft, focusRight, focusUp, focusDown, focusParent, focusChild, toggleTiling, focusFloating, focusTiling, toggleFloating, quit; using built-in defaults.
spool: config error at /var/folders/md/fq1p0pls2w50zwnfcmp_dv780000gn/T/spool-lua-config-C25249D9-CB1A-4903-8624-9188E68B2784/init.lua: config.lua: global 'windowCornerRadius' is string, expected a number; using built-in defaults.
spool: config error in config.lua: config.lua: global 'windowCornerRadius' is string, expected a number; using built-in defaults.
spool: config error in config.lua: config.lua: keys[2].chord "alt+cmd+h" is already bound at keys[1]; each chord can appear once; using built-in defaults.
spool: found /var/folders/md/fq1p0pls2w50zwnfcmp_dv780000gn/T/spool-lua-config-40C8B91D-E222-4AC4-946F-4194608E3D63/config.json but it is no longer read; the config is now /var/folders/md/fq1p0pls2w50zwnfcmp_dv780000gn/T/spool-lua-config-40C8B91D-E222-4AC4-946F-4194608E3D63/init.lua
spool: config error at /var/folders/md/fq1p0pls2w50zwnfcmp_dv780000gn/T/spool-lua-config-27E9B50C-F30C-438E-BAE2-6FA5D6CE6A1E/blocked/init.lua: cannot write the default configuration: Error Domain=NSCocoaErrorDomain Code=516 "The file “blocked” couldn’t be saved in the folder “spool-lua-config-27E9B50C-F30C-438E-BAE2-6FA5D6CE6A1E” because a file with the same name already exists." UserInfo={NSFilePath=/var/folders/md/fq1p0pls2w50zwnfcmp_dv780000gn/T/spool-lua-config-27E9B50C-F30C-438E-BAE2-6FA5D6CE6A1E/blocked, NSURL=file:///var/folders/md/fq1p0pls2w50zwnfcmp_dv780000gn/T/spool-lua-config-27E9B50C-F30C-438E-BAE2-6FA5D6CE6A1E/blocked, NSUnderlyingError=0x7aa12702d0 {Error Domain=NSPOSIXErrorDomain Code=17 "File exists"}}; using built-in defaults.
spool: config error at /var/folders/md/fq1p0pls2w50zwnfcmp_dv780000gn/T/spool-lua-config-C8662970-6223-4741-A37F-54C36E61A36C/init.lua: config evaluation exceeded its instruction budget of 2000000 instructions; using built-in defaults.
spool: config error in config.lua: config.lua: keys[1].chord is "cmd+nosuchkey": unknown key 'nosuchkey'; using built-in defaults.
spool: config error in config.lua: config.lua: keys[1].chord is "hyper+h": unknown modifier 'hyper' (expected cmd, alt, ctrl, or shift); using built-in defaults.
spool: config error in config.lua: config.lua: keys[1].action is missing, expected a string; using built-in defaults.
spool: config error at /var/folders/md/fq1p0pls2w50zwnfcmp_dv780000gn/T/spool-lua-config-2E36B06E-938E-440A-8253-9605CC9286B1/init.lua: config.lua:2: config evaluation exceeded its instruction budget of 2000000 instructions; using built-in defaults.
✔ Test "a visible overlay already at the requested rectangle is left alone" passed after 0.044 seconds.
✔ Test "an overlay no pass has placed yet is placed" passed after 0.045 seconds.
✔ Test "DisplayID equality and hashing" passed after 0.045 seconds.
✔ Test "a visible overlay moves when the requested rectangle changed" passed after 0.045 seconds.
✔ Test "a hidden overlay is placed even when its rectangle did not change" passed after 0.045 seconds.
✔ Test "a one-point change is a real move, not rounding to ignore" passed after 0.045 seconds.
✔ Test "SpaceType description distinguishes known from unknown values" passed after 0.045 seconds.
✔ Test "SpaceType sends unmeasured values to other(Int)" passed after 0.045 seconds.
✔ Test "SpaceType rawValue round-trips for known and unknown values" passed after 0.045 seconds.
✔ Test "DisplayID accepts the measured UUID string form" passed after 0.045 seconds.
✔ Test "DisplayID encodes as a bare JSON string, not an object" passed after 0.045 seconds.
✔ Test "DisplayID accepts the empty string" passed after 0.046 seconds.
✔ Test "Geometry types operations (Point, Size, Rect)" passed after 0.046 seconds.
✔ Test "neither reading yields no size at all" passed after 0.046 seconds.
✔ Test "Rule 4: 'off' mode does not wrap at boundary" passed after 0.046 seconds.
✔ Test "Node swapping swaps window positions" passed after 0.046 seconds.
✔ Test "setOrientation: focusedNodeID keeps the same node identity" passed after 0.046 seconds.
✔ Test "Rule 8: Focused split container as starting point is treated as child of parent" passed after 0.046 seconds.
✔ Test "a partial change is a clamp that reports the value to build on" passed after 0.046 seconds.
✔ Test "Single window insertion preserves sibling container size and avoids flattening" passed after 0.046 seconds.
✔ Test "one axis applied and the other clamped is still a clamp" passed after 0.046 seconds.
✔ Test "SpaceType Codable roundtrip for known and unknown values" passed after 0.046 seconds.
✔ Test "a known size below the floor fails it" passed after 0.046 seconds.
✔ Test "SpaceType maps the two measured values" passed after 0.046 seconds.
✔ Test "Partial config JSON keeps defaults for unmentioned fields" passed after 0.046 seconds.
✔ Test "swapDirection: split target descends along focus stack (hsplit[ A, vsplit[ B, C ] ])" passed after 0.046 seconds.
✔ Test "swapDirection: at the edge with focusWrapping .on wraps to the other end" passed after 0.046 seconds.
✔ Test "i3 spellings yes/no map to on/off in JSON" passed after 0.046 seconds.
✔ Test "an unknown size fails the floor, it is not excused from it" passed after 0.046 seconds.
✔ Test "Unknown fields are ignored, not rejected" passed after 0.046 seconds.
✔ Test "resize to the left and up moves the origin so the far edge stays put" passed after 0.046 seconds.
✔ Test "Partial padding block keeps defaults for omitted sides" passed after 0.046 seconds.
✔ Test "Default focusWrapping is off (deliberate divergence from i3's on)" passed after 0.046 seconds.
✔ Test "swapDirection: direction that matches no axis has no neighbour" passed after 0.046 seconds.
✔ Test "a size exactly at the floor passes, one point under it fails" passed after 0.046 seconds.
✔ Test "setOrientation: focus on a split resolves the target to that split's parent" passed after 0.046 seconds.
✔ Test "focusNext and focusPrev in parent orientation" passed after 0.046 seconds.
✔ Test "Rule 2: Axis mismatch does not stop search and bubbles up (hsplit[ A, vsplit[ B, C ] ])" passed after 0.046 seconds.
✔ Test "Type mismatch is rejected" passed after 0.046 seconds.
✔ Test "Invalid enum value is rejected, not silently defaulted" passed after 0.047 seconds.
✔ Test "Window model initialization and properties" passed after 0.046 seconds.
✔ Test "the filter drops a window whose size is entirely unknown" passed after 0.046 seconds.
✔ Test "Full config JSON decodes every field" passed after 0.046 seconds.
✔ Test "resize to the right and down pushes the far edge out" passed after 0.046 seconds.
✔ Test "WindowLimits clamps proposed sizes correctly" passed after 0.046 seconds.
✔ Test "Valid Lua config file is loaded from disk" passed after 0.047 seconds.
✔ Test "Broken config file falls back to defaults instead of crashing" passed after 0.047 seconds.
✔ Test "Hierarchical focus parent and child navigation" passed after 0.046 seconds.
✔ Test "Fixed-size slack is per-axis: an unfixed height axis still proxies when too short" passed after 0.046 seconds.
✔ Test "the settle window is long enough for the measured latency" passed after 0.046 seconds.
✔ Test "sub-pixel noise counts as equal" passed after 0.046 seconds.
✔ Test "Single window dwindle occupies entire padded screen area" passed after 0.046 seconds.
✔ Test "the AX frame is used only when CG bounds are missing" passed after 0.046 seconds.
✔ Test "removing clears both orders and the cache" passed after 0.046 seconds.
✔ Test "State 2: Centered when container exceeds maxWidth or maxHeight" passed after 0.046 seconds.
✔ Test "Window removal collapses singleton split container" passed after 0.046 seconds.
✔ Test "an entry without bounds gets cgBounds == nil, not a zero-sized rect" passed after 0.046 seconds.
✔ Test "every preset excludes the enumerating process by default" passed after 0.046 seconds.
✔ Test "cached size-settability survives until invalidated" passed after 0.046 seconds.
✔ Test "a syntax error falls back to the whole built-in default" passed after 0.046 seconds.
✔ Test "the shipped default.lua parses to the documented defaults" passed after 0.046 seconds.
✔ Test "move shifts only the axis of the direction, by the fixed step" passed after 0.046 seconds.
✔ Test "setOrientation: noop on an already-matching target leaves the tree untouched" passed after 0.046 seconds.
✔ Test "setOrientation: three-level chain flips every level" passed after 0.046 seconds.
✔ Test "Rule 6: focusParent twice then direction press moves at top level" passed after 0.046 seconds.
✔ Test "CG bounds win over the AX frame when both exist" passed after 0.046 seconds.
✔ Test "the filter drops the enumerating process's own windows" passed after 0.046 seconds.
✔ Test "a partial padding table keeps 12 for the omitted sides" passed after 0.046 seconds.
✔ Test "Missing config file is created from the bundled default, then loaded" passed after 0.047 seconds.
✔ Test "Rule 7: focusChild returns the focus-stack top leaf" passed after 0.046 seconds.
✔ Test "setOrientation: a single-leaf tree has no parent container to flip" passed after 0.046 seconds.
✔ Test "the config sandbox removes the coroutine library" passed after 0.046 seconds.
✔ Test "Two window dwindle splits horizontally when W >= H" passed after 0.046 seconds.
✔ Test "makeWindow reads kCGWindowBounds and leaves the AX handle nil" passed after 0.046 seconds.
✔ Test "a pcall-guarded infinite loop is aborted, not swallowed (the §4bis gap)" passed after 0.046 seconds.
✔ Test "an empty layer has no neighbour" passed after 0.046 seconds.
✔ Test "the own-process exclusion can be switched off explicitly" passed after 0.046 seconds.
✔ Test "the wider on-screen filter drops a 32pt strip that has no AX handle" passed after 0.046 seconds.
✔ Test "State 4: Icon-Only Proxy when container drops below iconOnlyThreshold" passed after 0.046 seconds.
✔ Test "setOrientation: four-level chain flips every level, ratios byte-for-byte identical" passed after 0.046 seconds.
✔ Test "an entry without a chord rejects the whole configuration" passed after 0.046 seconds.
✔ Test "Three window dwindle splits W2 container vertically" passed after 0.046 seconds.
✔ Test "an unknown action name rejects the whole configuration" passed after 0.046 seconds.
✔ Test "Rule 5: 'force' vs 'on' divergence in hsplit[ X, hsplit[ A, B ] ]" passed after 0.046 seconds.
✔ Test "all 12 bindings in the bundled default.lua parse" passed after 0.047 seconds.
✔ Test "a field with the wrong type falls back to the whole built-in default" passed after 0.046 seconds.
✔ Test "the priority is exercised end to end: CG says too small although AX says large enough" passed after 0.046 seconds.
✔ Test "a keys table with 3 entries parses to 3 bindings, in order" passed after 0.046 seconds.
✔ Test "backdropSpread defaults to half the gap" passed after 0.046 seconds.
✔ Test "setOrientation: flips the whole ancestor chain, not just the nearest split" passed after 0.046 seconds.
✔ Test "unchanged geometry is a refusal, not a clamp" passed after 0.046 seconds.
✔ Test "swapDirection: ratios stay bound to slots, not to windows" passed after 0.046 seconds.
✔ Test "a missing init.lua is created from the bundled default and then loaded" passed after 0.046 seconds.
✔ Test "State 3: Blur Snapshot Proxy when container drops below minWidth" passed after 0.046 seconds.
✔ Test "a chord bound twice rejects the whole configuration" passed after 0.046 seconds.
✔ Test "setOrientation: single level flips the root, keeping child order and ratios" passed after 0.046 seconds.
✔ Test "a leftover config.json is reported and left untouched" passed after 0.046 seconds.
✔ Test "Rule 1: Sibling walk inside horizontal and vertical splits" passed after 0.046 seconds.
✔ Test "the table keeps the first entry for a repeated chord" passed after 0.046 seconds.
✔ Test "an absent keys global yields an empty binding list" passed after 0.046 seconds.
✔ Test "adding appends to the top of the stack" passed after 0.046 seconds.
✔ Test "a table field with the wrong shape is rejected" passed after 0.046 seconds.
✔ Test "swapDirection: horizontal siblings exchange slots, focus stays on the moved window" passed after 0.046 seconds.
✔ Test "no bindings means nothing matches and nothing crashes" passed after 0.046 seconds.
✔ Test "the step is 20 px, not a tunable guess" passed after 0.046 seconds.
✔ Test "repeated moves accumulate from the observed current value" passed after 0.046 seconds.
✔ Test "the user config path is ~/.config/spool/init.lua" passed after 0.047 seconds.
✔ Test "Rule 3: 'on' mode at outer edge wraps to focus-stack top (not array order)" passed after 0.046 seconds.
✔ Test "an unwritable config location falls back to defaults instead of crashing" passed after 0.047 seconds.
✔ Test "Fixed-size window (minW == maxW == 740): only far-below-min widths proxy" passed after 0.046 seconds.
✔ Test "D2: an empty floating layer keeps every candidate" passed after 0.046 seconds.
✔ Test "D2: the surviving candidates still dwindle in active Z-order" passed after 0.046 seconds.
✔ Test "Codable decoding of LayoutConfig still works" passed after 0.047 seconds.
✔ Test "scripting mode keeps pcall and coroutine (the documented contrast)" passed after 0.047 seconds.
✔ Test "a whole config round-trips through JSON with its keys intact" passed after 0.046 seconds.
✔ Test "empty table has length zero" passed after 0.047 seconds.
✔ Test "State 1: Normal when container accommodates window limits" passed after 0.047 seconds.
✔ Test "the wider on-screen filter keeps a real 900x600 window" passed after 0.047 seconds.
✔ Test "an exact hit is applied" passed after 0.046 seconds.
✔ Test "swapDirection: vertical siblings exchange slots" passed after 0.047 seconds.
✔ Test "one missing modifier does not match" passed after 0.047 seconds.
✔ Test "left and right walk the stack in order" passed after 0.047 seconds.
✔ Test "the config sandbox removes pcall, xpcall and error" passed after 0.047 seconds.
✔ Test "swapDirection: at the edge with focusWrapping .off nothing moves" passed after 0.047 seconds.
✔ Test "both conversion paths agree with each other" passed after 0.047 seconds.
✔ Test "a window not in the layer starts from the far end" passed after 0.047 seconds.
✔ Test "the startup summary lists every configured chord" passed after 0.047 seconds.
✔ Test "Resizable window (minW 400, maxW 1200) is unaffected by the fixed-size slack" passed after 0.047 seconds.
✔ Test "the sandbox removes the dangerous entry points" passed after 0.047 seconds.
✔ Test "Directional navigation among leaf containers" passed after 0.047 seconds.
✔ Test "recency is independent of the stacking order" passed after 0.047 seconds.
✔ Test "JSON decoding rejects an unknown action name" passed after 0.047 seconds.
✔ Test "a bound chord fires on an exact modifier match" passed after 0.047 seconds.
✔ Test "unknown globals are ignored" passed after 0.047 seconds.
✔ Test "D2: one float plus one tiled window yields one tiled leaf, and the counts add up" passed after 0.047 seconds.
✔ Test "reads a string array field" passed after 0.047 seconds.
✔ Test "the bundled default.lua is the resource that Package.swift copies" passed after 0.047 seconds.
✔ Test "wrong type throws instead of returning zero" passed after 0.047 seconds.
✔ Test "a bound modifier set on the wrong key does not match" passed after 0.047 seconds.
✔ Test "the default budget does not trip on a large config-like chunk" passed after 0.047 seconds.
✔ Test "D2: floats that are not visible change nothing" passed after 0.047 seconds.
✔ Test "a single float wraps to itself" passed after 0.047 seconds.
✔ Test "variables are retained between evaluates" passed after 0.047 seconds.
✔ Test "an infinite loop is aborted within the budget and falls back to defaults" passed after 0.048 seconds.
✔ Test "IPCClient detects when daemon is not running" passed after 0.047 seconds.
✔ Test "the default keys table evaluates without error and holds the 12 bindings" passed after 0.047 seconds.
✔ Test "one extra modifier does not match" passed after 0.047 seconds.
✔ Test "D2: tilingCandidates drops the floating windows and keeps Z-order of the rest" passed after 0.047 seconds.
✔ Test "an empty init.lua yields every built-in default without an error" passed after 0.047 seconds.
✔ Test "reads number, string and boolean globals" passed after 0.047 seconds.
✔ Test "every HotkeyAction converts to its GlobalHotkeyManager.Action and back" passed after 0.047 seconds.
✔ Test "adding an existing window raises it instead of duplicating it" passed after 0.047 seconds.
✔ Test "a config that only sets gap keeps every other built-in default" passed after 0.047 seconds.
✔ Test "keys = {} is a legal empty list and the other fields still apply" passed after 0.047 seconds.
✔ Test "a new layer is empty" passed after 0.047 seconds.
✔ Test "runtime error propagates the Lua message" passed after 0.047 seconds.
✔ Test "pruning drops windows that no longer exist" passed after 0.047 seconds.
✔ Test "every one of the 12 action names parses and renders back unchanged" passed after 0.047 seconds.
✔ Test "off-screen windows are ignored regardless of subrole" passed after 0.047 seconds.
✔ Test "an existing init.lua is never modified" passed after 0.047 seconds.
✔ Test "raise sequence is bottom-to-top, which is the order to raise them in" passed after 0.047 seconds.
✔ Test "repeated reads do not drift the stack" passed after 0.047 seconds.
✔ Test "the runtime is usable after an abort" passed after 0.047 seconds.
✔ Test "D2: when every visible window is floating the candidate list is empty" passed after 0.047 seconds.
✔ Test "NSEvent.ModifierFlags map onto the four nameable modifiers" passed after 0.047 seconds.
✔ Test "an unparseable chord rejects the whole configuration" passed after 0.047 seconds.
✔ Test "up and down do nothing on a float" passed after 0.047 seconds.
✔ Test "CGEventFlags map onto the four nameable modifiers" passed after 0.047 seconds.
✔ Test "stage two does not override a locally settled class" passed after 0.047 seconds.
✔ Test "unknown subroles are floating, not tiled" passed after 0.047 seconds.
✔ Test "reset leaves the config file equal to the bundled default" passed after 0.047 seconds.
✔ Test "tableLength of a non-table is zero" passed after 0.047 seconds.
✔ Test "only CG layer 0 is managed" passed after 0.047 seconds.
✔ Test "check accepts the bundled default itself" passed after 0.047 seconds.
✔ Test "DisplayBridge maps the main display to a non-empty DisplayID" passed after 0.049 seconds.
✔ Test "DisplayBridge output converts back to the same CGDirectDisplayID" passed after 0.048 seconds.
✔ Test "standard windows defer to the size probe" passed after 0.047 seconds.
✔ Test "JSON decoding rejects an unparseable chord" passed after 0.047 seconds.
✔ Test "the top of the stack is the fallback entry point" passed after 0.047 seconds.
✔ Test "userConfigPath forwards LayoutConfig.userConfigPath" passed after 0.047 seconds.
✔ Test "missing globals: optionalNumber is nil, the typed readers throw" passed after 0.047 seconds.
✔ Test "missing fields return nil or an empty array" passed after 0.047 seconds.
✔ Test "reads number and boolean fields" passed after 0.047 seconds.
✔ Test "a standard window becomes tiled only when it accepts a size write" passed after 0.047 seconds.
✔ Test "dialogs are floating without any AX probe" passed after 0.047 seconds.
✔ Test "a binding round-trips through JSON" passed after 0.047 seconds.
✔ Test "an infinite loop is aborted by the instruction budget" passed after 0.047 seconds.
✔ Test "syntax error names the chunk and the line" passed after 0.047 seconds.
✔ Test "successive evaluates accumulate in one state" passed after 0.047 seconds.
✔ Test "evaluates an arithmetic expression" passed after 0.047 seconds.
✔ Test "reset when bundled default is missing throws and leaves config untouched" passed after 0.047 seconds.
✔ Test "an entry without an action rejects the whole configuration" passed after 0.047 seconds.
✔ Test "shift maps to .shift" passed after 0.047 seconds.
✔ Test "reset backs up an existing config, and the backup holds the original bytes" passed after 0.047 seconds.
✔ Test "reads fields of an array of tables" passed after 0.047 seconds.
✔ Test "a tiling owner reports the node, not a window" passed after 0.047 seconds.
✔ Test "check rejects a syntax error and a wrong field type" passed after 0.047 seconds.
✔ Test "check reports a missing file with the path in the message" passed after 0.047 seconds.
✔ Test "runaway recursion is aborted" passed after 0.048 seconds.
✔ Test "a floating owner reports the window, not a node" passed after 0.047 seconds.
✔ Test "cmd and command both map to .command" passed after 0.047 seconds.
✔ Test "check never creates the file it is asked about" passed after 0.047 seconds.
✔ Test "Hashable conformance in Set and Dictionary" passed after 0.047 seconds.
✔ Test "no owner reports neither" passed after 0.047 seconds.
✔ Test "the two layers are distinguishable in one value" passed after 0.047 seconds.
✔ Test "both ends wrap unconditionally" passed after 0.047 seconds.
✔ Test "Integer literal construction sets rawValue" passed after 0.047 seconds.
✔ Test "a chunk cannot rebuild pcall in pure Lua to swallow the abort" passed after 0.048 seconds.
✔ Test "check accepts a valid config and reports its values" passed after 0.047 seconds.
✔ Test "reset overwrites a stale .bak instead of refusing to back up" passed after 0.047 seconds.
✔ Test "description uses the canonical ctrl, alt, shift, cmd order" passed after 0.047 seconds.
✔ Test "RPCMethod.layout rawValue is "layout" and allCases has no duplicate rawValues" passed after 0.047 seconds.
✔ Test "existing presets keep their meaning" passed after 0.047 seconds.
✔ Test "Orientation words: valid spellings parsed case-insensitively, illegal spellings rejected" passed after 0.047 seconds.
✔ Test "space, tab, return, escape and esc parse" passed after 0.047 seconds.
✔ Test "reset with no existing config creates the file and no backup" passed after 0.047 seconds.
✔ Test "window passesMinimumSize checks cgBounds and handles nil" passed after 0.047 seconds.
✔ Test "Codable roundtrip and single number representation" passed after 0.047 seconds.
✔ Test "all 11 punctuation keys parse to distinct key codes" passed after 0.047 seconds.
✔ Test "SpaceID and WindowID do not cross-contaminate in AnyHashable" passed after 0.047 seconds.
✔ Test "Equality and inequality comparisons" passed after 0.047 seconds.
✔ Test "reset without the bundled default touches nothing" passed after 0.047 seconds.
✔ Test "a nil subrole never resolves to tiled, even when it accepts a size write" passed after 0.047 seconds.
✔ Test "the printed default equals the bundled default.lua" passed after 0.047 seconds.
✔ Test "Direction words: illegal spellings are rejected" passed after 0.047 seconds.
✔ Test "onScreenAnyWindow differs from standardVisible only in the standard flag" passed after 0.047 seconds.
✔ Test "CustomStringConvertible description returns raw number string" passed after 0.047 seconds.
✔ Test "single leaf tree has no ancestor split: returns false and does not crash" passed after 0.047 seconds.
✔ Test "chord parsing is case-insensitive" passed after 0.047 seconds.
✔ Test "an unknown key throws unknownKey" passed after 0.047 seconds.
✔ Test "passesMinimumSize returns false when size is below minimum dimensions" passed after 0.047 seconds.
✔ Test "modifier order does not affect equality" passed after 0.047 seconds.
✔ Test "RPCMethod.swap still serialises as "swap"" passed after 0.047 seconds.
✔ Test "a string of only separators throws emptyChord" passed after 0.047 seconds.
✔ Test "the 12 hardcoded GlobalHotkeyManager bindings all parse" passed after 0.047 seconds.
✔ Test "passesMinimumSize returns false when candidate size is unknown (nil)" passed after 0.047 seconds.
✔ Test "error descriptions name the offending token" passed after 0.047 seconds.
✔ Test "a parked window resized by the snapshot worker still skips" passed after 0.050 seconds.
✔ Test "an unknown modifier throws unknownModifier" passed after 0.047 seconds.
✔ Test "the coordinator's tick delegates to SyncTick rather than deciding for itself" passed after 0.047 seconds.
✔ Test "three-level chain flips every level, distinguishing whole-chain from single-level flip" passed after 0.047 seconds.
✔ Test "swapDirection at the edge with focusWrapping .off: nil, tree unchanged" passed after 0.047 seconds.
✔ Test "swapDirection with a neighbour: returns (A, B) and swaps the slots" passed after 0.047 seconds.
✔ Test "focus on split resolves target to parent split" passed after 0.047 seconds.
✔ Test "second identical icon-proxy pass is skipped" passed after 0.050 seconds.
✔ Test "redundant separators are tolerated" passed after 0.047 seconds.
✔ Test "Direction words: all 8 aliases are accepted, case-insensitively" passed after 0.047 seconds.
✔ Test "noop when target already has orientation: returns false and tree untouched" passed after 0.047 seconds.
✔ Test "a changed normal frame applies" passed after 0.050 seconds.
✔ Test "valid flip returns true and flips root orientation, keeping children order and ratios" passed after 0.047 seconds.
✔ Test "a changed normal size applies" passed after 0.050 seconds.
✔ Test "modifiers without a key throw noKey" passed after 0.047 seconds.
✔ Test "ctrl and control both map to .control" passed after 0.047 seconds.
✔ Test "second identical normal pass is skipped" passed after 0.050 seconds.
✔ Test "a bare key parses with empty modifiers" passed after 0.047 seconds.
✔ Test "empty or whitespace-only input throws emptyChord" passed after 0.047 seconds.
✔ Test "alt, opt and option all map to .option" passed after 0.047 seconds.
✔ Test "description round-trips through init(parsing:)" passed after 0.047 seconds.
✔ Test "the four arrow keys have distinct non-zero key codes" passed after 0.047 seconds.
✔ Test "the memberwise init agrees with parsing, and with description" passed after 0.047 seconds.
✔ Test "parsed key codes equal the Carbon kVK_* constants" passed after 0.047 seconds.
✔ Test "all 10 digits parse to distinct key codes" passed after 0.047 seconds.
✔ Test "all 26 letters parse to distinct key codes" passed after 0.047 seconds.
✔ Test "KeyModifiers is an OptionSet with distinct bits" passed after 0.047 seconds.
✔ Test "the record round-trips, is dropped by forget, and is pruned" passed after 0.050 seconds.
✔ Test "a repeated modifier throws duplicateModifier" passed after 0.047 seconds.
✔ Test "all four modifiers together" passed after 0.047 seconds.
✔ Test "dropping a proxy, hiding all proxies and discarding all proxies drop the records" passed after 0.050 seconds.
✔ Test "sub-point rounding on a parked window still skips" passed after 0.050 seconds.
✔ Test "first pass always applies: an empty record never skips" passed after 0.050 seconds.
✔ Test "snapshot proxy: a changed aspect ratio or capture size applies" passed after 0.050 seconds.
✔ Test "icon proxy: same proxyRect but a different offscreenRect applies" passed after 0.050 seconds.
✔ Test "parked window dragged away is re-parked even though the state is unchanged" passed after 0.050 seconds.
✔ Test "snapshot proxy: same proxyRect but a different offscreenRect applies" passed after 0.050 seconds.
✔ Test "a centred window whose container moved but whose frame did not still skips" passed after 0.050 seconds.
✔ Test "blurSnapshotProxy -> iconOnlyProxy applies" passed after 0.050 seconds.
✔ Test "visible window resized by its application is re-applied" passed after 0.050 seconds.
✔ Test "re-recording overwrites the previous effect" passed after 0.050 seconds.
✔ Test "an unreadable live frame is not evidence that the window is in place" passed after 0.050 seconds.
✔ Test "proxy -> normal applies" passed after 0.050 seconds.
✔ Test "second identical snapshot-proxy pass is skipped" passed after 0.050 seconds.
✔ Test "snapshot proxy: a changed proxyRect applies" passed after 0.050 seconds.
✔ Suite "Overlay redraw is skipped when nothing moved" passed after 0.052 seconds.
✔ Suite "Display Type Tests" passed after 0.052 seconds.
✔ Suite "Window size floor reads CG bounds (D4)" passed after 0.052 seconds.
✔ Suite "Container Tree & i3 Layout Tests" passed after 0.052 seconds.
✔ Suite "Floating geometry" passed after 0.052 seconds.
✔ Suite "LayoutConfig JSON decoding & config file loading" passed after 0.052 seconds.
✔ Suite "Four-State Tiling Evaluator Tests" passed after 0.052 seconds.
✔ Suite "Floating layer" passed after 0.052 seconds.
✔ Suite "Lua configuration loading" passed after 0.052 seconds.
✔ Suite "spool config file operations" passed after 0.052 seconds.
✔ Suite "KeyChord parsing" passed after 0.052 seconds.
✔ Suite "Focus ownership" passed after 0.052 seconds.
✔ Suite "SpaceID Tests" passed after 0.052 seconds.
✔ Suite "Layout Command Wiring Tests" passed after 0.052 seconds.
✔ Suite "Swap Command Wiring Tests" passed after 0.052 seconds.
✔ Suite "Layout pass skips unchanged windows" passed after 0.053 seconds.
✔ Test "IPCServer and IPCClient roundtrip over Unix Domain Socket" passed after 0.063 seconds.
✔ Suite "LPC / Local IPC & RPC Protocol Tests" passed after 0.065 seconds.
✔ Test "Permissions query does not crash" passed after 0.069 seconds.
✔ Test "Capture options and non-existent window handling" passed after 0.075 seconds.
✔ Test "Window enumerator queries unified Window list" passed after 0.102 seconds.
✔ Test "the wider enumeration still applies the size floor" passed after 0.099 seconds.
✔ Test "SpoolKit top-level facade with unified Window" passed after 0.102 seconds.
✔ Suite "SpoolKit Unified Window Model Tests" passed after 0.103 seconds.
✔ Test "the wider enumeration never returns a window the narrow one lacks" passed after 0.106 seconds.
✔ Test "D5: geometry command re-entrancy is rejected during active settle" passed after 0.111 seconds.
✔ Test "D2: focusFloating on an empty layer does not get trapped" passed after 0.123 seconds.
✔ Test "D2: forget focused float falls back to tiling focus" passed after 0.139 seconds.
✔ Test "R2 (Bug 2, P7): all focus and layer mutating entry points are guarded against re-entrancy during active settle" passed after 0.151 seconds.
✔ Test "R4 (Bug 4, P2): AX hiccup (nil subrole) does not downgrade cached tiled classification" passed after 0.154 seconds.
✔ Test "setBindings installs the parsed bindings and an empty list clears them" passed after 0.155 seconds.
✔ Suite "Configured key bindings" passed after 0.158 seconds.
✔ Test "D1: runtime subrole change invalidates classification cache" passed after 0.157 seconds.
✔ Test "R1 (Bug 1): forget focused float falls back to surviving float when tree is empty" passed after 0.188 seconds.
✔ Test "D4: toggleFloating single leaf leaves coherent focus state" passed after 0.214 seconds.
✔ Suite "Floating window defect fixes D1-D5" passed after 0.217 seconds.
✔ Test "Regression: a tick with no membership change still performs the layout pass" passed after 0.214 seconds.
✔ Test "a dragged tiled window is pulled back by the layout pass of an unchanged-membership tick" passed after 0.214 seconds.
✔ Test "a changed-membership tick lays out and does not re-check focus" passed after 0.214 seconds.
✔ Test "an unchanged-membership tick lays out first, then re-checks focus" passed after 0.214 seconds.
✔ Test "a window that did not move costs no write on the extra layout pass" passed after 0.214 seconds.
✔ Test "the focus re-check a tick runs is never the click path" passed after 0.214 seconds.
✔ Suite "Sync tick lays out without a membership change" passed after 0.217 seconds.
✔ Test "ManagedWindows excludes windows belonging to Spool's own process" passed after 0.214 seconds.
✔ Suite "Window filter presets" passed after 0.218 seconds.
✔ Test "an infinite loop is aborted by the wall-clock budget" passed after 0.236 seconds.
✔ Suite "Lua runtime" passed after 0.239 seconds.
✔ Test "WindowFacts reads the three fields classification uses" passed after 3.068 seconds.
✔ Suite "Floating window classification" passed after 3.071 seconds.
✔ Test run with 307 tests in 24 suites passed after 3.072 seconds.
SWIFT_TEST_EXIT=0
```

**结论**：`307 tests in 24 suites passed`，退出码 0。其中 295 条是原有测试，12 条是本次新增（`SyncTickTests` 7 条 + `OverlayPlacementTests` 5 条）。

---

## 4. 最终 commit

```
40be5e03819353ed7ac4340a7bcbe5eae0f8ca1d
Pull a tiled window back after it is dragged out of its container
```

改动文件（8 个，+372 / −9）：

```
 Sources/SpoolCore/Runtime/SyncTick.swift        |  69 +++++++++++
 Sources/SpoolCore/TilingCoordinator.swift       |  20 +--
 Sources/SpoolCore/UI/FocusBackdropWindow.swift  |  16 +++
 Sources/SpoolCore/UI/OverlayPlacement.swift     |  27 ++++
 Sources/SpoolCore/UI/SplitHandleOverlay.swift   |  16 +++
 Tests/SpoolKitTests/OverlayPlacementTests.swift |  57 ++++++++
 Tests/SpoolKitTests/SyncTickTests.swift         | 170 ++++++++++++++++++++++++
 docs/DESIGN_SPEC.md                             |   6 +
```

---

## 5. 未做的事（明确边界）

1. **没有在真实桌面上跑过**：本次验证全部是单元测试 + 编译。真实拖拽（鼠标按住标题栏移动窗口）后 0.3s 内被拉回，需要 `spool` 守护真机运行才能确认。本次不改动任何 AX 写路径，且 `LayoutApplier` 的拉回逻辑本来就是既有并被测试覆盖的，所以风险在于"巡检是否真的每 tick 都布局"——这一层已被 M6 守住。
2. **没有验证"每 3 秒写一次"的性能账**：`needsApply` 已经保证未移动的窗口不写 AX；新增 `OverlayPlacement` 保证未变的浮层不重设 frame。但每 tick 仍会 `computeLayout` + 对每个窗口读一次 `window.frame`（`LayoutApplier.apply` 里 `liveFrame(of:against:)`）。未做真机 CPU 采样，因此无法给出具体的 CPU 占用数字。
3. **`SyncTickTests` 的读源码测试有已知脆弱点**：`syncWindows` 若被改名或改成 `async`，该测试会以"找不到函数体"失败。这是有意选择的：宁可显式失败，也不要静默不设防。
