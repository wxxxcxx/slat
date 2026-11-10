# 缺陷修复报告：平铺窗口被外力拖移后无法自动拉回平铺槽位

## 1. 涉及的代码改动及设计决策理由

### 1.1 缺陷根因回顾
在 Spool 运行过程中，`LayoutApplier.needsApply` 已经完整实现了对真实窗口位置变化的校验（向 Accessibility 查询 `liveFrame`，当发现真实窗口物理位置不在预期容器内时，`!liveWindowIsInPlace` 会返回 `true` 并重新对该窗口应用几何位置以将其拉回）。
然而，在 `Sources/SpoolCore/TilingCoordinator.swift` 的 0.3s `syncWindows()` 定时器回调中：
```swift
let membershipChanged = model.reconcileMembership()
focus.recoverFocusIfFloatLost(config: config)

if membershipChanged {
    applyLayout()
} else {
    checkAndUpdateFocus()
}
```
当屏幕上的受管窗口数量/归属未发生增减时（`membershipChanged == false`），`syncWindows()` 仅仅调用了 `checkAndUpdateFocus()`，跳过了 `applyLayout()`。这导致即使真实平铺窗口被用户鼠标拖动或外部事件挪出槽位，`LayoutApplier` 也根本没有机会被调用，从而无法自动将其拉回原位。

### 1.2 代码修改清单
1. **`Sources/SpoolCore/TilingCoordinator.swift`**：
   - 将 `syncWindows()` 中的布局应用由条件分支改为无条件触发：无论 `membershipChanged` 为 `true` 还是 `false`，均调用 `applyLayout()`。
   - 当 `!membershipChanged` 时，继续调用 `checkAndUpdateFocus()` 保持焦点跟踪行为。
   - 将 `private func syncWindows()` 提升为 `internal func syncWindows()`，以便单元测试直接调度验证。
   - 增加测试观测与隔离钩子：
     - `internal var onApplyLayout: (() -> Void)?`：允许测试观测每次 `applyLayout()` 的触发。
     - `internal var membershipReconciler: (() -> Bool)?`：允许测试模拟窗口纳管增删状态（隔离物理系统真实窗口的影响）。
     - `internal func setDragToSwapActiveForTesting(_ active: Bool)`：允许测试验证 `dragToSwap.isDragging` 保护分支。

2. **`Sources/SpoolCore/UI/DragToSwap.swift`**：
   - 将 `isDragging` 访问级别由 `private(set)` 改为 `internal(set)`，以支持跨模块测试守卫断言。

3. **`Tests/SpoolKitTests/LayoutSkipTests.swift`**：
   - 新增 6 组测试（测试总数从 295 增加至 301），覆盖物理位移判定、周期同步触发、状态保护守卫以及完整恢复闭环。

### 1.3 设计决策理由
- **无额外重绘开销**：`applyLayout()` 本身严格受 `LayoutApplier` 纳管，只有当窗口真实物理位置偏移容差范围（`!liveWindowIsInPlace`）时才会发起 `AXPosition` 写入；未移动窗口在 `needsApply` 处直接 skip，不会引入额外的重绘或 CPU 浪费。
- **守卫条件完全保持**：`guard isEnabled, !dragToSwap.isDragging, !geometry.isSettling else { return }` 继续在 `syncWindows()` 顶层拦截，保证用户主动交互与浮动窗口沉降期间不受定时器干扰。
- **职责边界清晰与单一职责原则（SRP）**：浮动窗口不加入 `model.tree`，完全不受平铺 `applyLayout()` 影响；定时器与布局判定各司其职。

---

## 2. 新增测试的断言设计及变异测试结果

### 2.1 新增测试用例设计
在 `Tests/SpoolKitTests/LayoutSkipTests.swift` 中新增了以下单元测试：
1. `visibleTiledWindowDraggedAwayApplies`：
   - 断言：受管平铺窗口（State 1 / 2）物理位置被外力拖移离开预定槽位时（`strayedFrame` 的 origin 偏移），`LayoutApplier.needsApply` 返回 `true`，确保触发重应用。
2. `visibleTiledWindowInPlaceSkips`：
   - 断言：受管平铺窗口物理位置在容差范围（`frameTolerance = 1.0`）内时，`needsApply` 返回 `false`，跳过重绘。
3. `syncWindowsAppliesLayoutWhenMembershipUnchanged`：
   - 断言：当 `membershipChanged == false`（无窗口增删）时，调用 `syncWindows()` 必须执行 `applyLayout()`（`layoutPassCount == 1`）。
4. `syncWindowsAppliesLayoutWhenMembershipChanged`：
   - 断言：当 `membershipChanged == true` 时，`syncWindows()` 保持执行 `applyLayout()`。
5. `syncWindowsSuppressedByGuards`：
   - 断言：在 `!isEnabled`、`isApplyingFloatingGeometry == true`、`dragToSwap.isDragging == true` 三种状态下，`syncWindows()` 严格被拦截，不得调用 `applyLayout()`。
6. `displacedTiledWindowRecoveryCycle`：
   - 断言：模拟平铺窗口正常静止（`needsApply == false`）→ 外部扰动拖移（`needsApply == true`）的完整恢复路径。

### 2.2 变异测试（Mutation Testing）验证
为了证明新增测试有效守护目标逻辑，进行了变异测试：
- **变异注入**：将 `syncWindows()` 回退为修复前的缺陷代码：
  ```swift
  if membershipChanged {
      applyLayout()
  } else {
      checkAndUpdateFocus()
  }
  ```
- **测试执行结果**：
  ```text
  ✘ Test "syncWindows invokes applyLayout when membership is unchanged to restore dragged windows" recorded an issue at LayoutSkipTests.swift:470:9: Expectation failed: layoutPassCount == 1
  ↳ syncWindows must invoke applyLayout even when membershipChanged is false so displaced windows can be restored
  ↳ layoutPassCount == 1 → false
  ↳   layoutPassCount → 0
  ✘ Test "syncWindows invokes applyLayout when membership is unchanged to restore dragged windows" failed after 0.117 seconds with 1 issue.
  ✘ Test "syncWindows suppresses layout when disabled, settling, or dragging to swap" recorded an issue at LayoutSkipTests.swift:527:9: Expectation failed: layoutPassCount == 1
  ↳ syncWindows executes normally when all guards clear
  ↳ layoutPassCount == 1 → false
  ↳   layoutPassCount → 0
  ✘ Suite "Layout pass skips unchanged windows" failed after 0.144 seconds with 2 issues.
  ```
- **结论**：变异代码被新增测试 100% 捕获，证明断言具有高度有效性与精准守卫能力。

---

## 3. `swift build` 与 `swift test` 完整命令输出

### 3.1 `swift build` 命令输出
```text
$ swift build
Building for debugging...
[Using on-disk description]
Build complete! (0.42 sec)
```

### 3.2 `swift test` 命令输出
```text
$ swift test
Building for debugging...
[Using on-disk description]
Build complete! (0.42 sec)
Test Suite 'All tests' started at 2026-11-10 08:14:13.910.
...
✔ Suite "SpaceID Tests" passed after 0.073 seconds.
✔ Suite "Floating geometry" passed after 0.073 seconds.
✔ Suite "Floating layer" passed after 0.073 seconds.
✔ Suite "Window size floor reads CG bounds (D4)" passed after 0.073 seconds.
✔ Suite "Container Tree & i3 Layout Tests" passed after 0.073 seconds.
✔ Suite "LPC / Local IPC & RPC Protocol Tests" passed after 0.073 seconds.
✔ Suite "Lua configuration loading" passed after 0.073 seconds.
✔ Suite "Focus ownership" passed after 0.073 seconds.
✔ Suite "spool config file operations" passed after 0.073 seconds.
✔ Suite "Swap Command Wiring Tests" passed after 0.073 seconds.
✔ Suite "Layout Command Wiring Tests" passed after 0.073 seconds.
✔ Suite "Display Type Tests" passed after 0.073 seconds.
✔ Suite "LayoutConfig JSON decoding & config file loading" passed after 0.073 seconds.
✔ Suite "Four-State Tiling Evaluator Tests" passed after 0.073 seconds.
✔ Suite "KeyChord parsing" passed after 0.073 seconds.
✔ Suite "SpoolKit Unified Window Model Tests" passed after 0.110 seconds.
✔ Suite "Floating window defect fixes D1-D5" passed after 0.244 seconds.
✔ Suite "Window filter presets" passed after 0.245 seconds.
✔ Suite "Configured key bindings" passed after 0.246 seconds.
✔ Suite "Layout pass skips unchanged windows" passed after 0.258 seconds.
✔ Suite "Lua runtime" passed after 0.262 seconds.
✔ Suite "Floating window classification" passed after 3.078 seconds.
✔ Test run with 301 tests in 22 suites passed after 3.079 seconds.
```
22 个测试套件，共 301 条单元测试（包含原 295 条及新增 6 条）全部 100% 通过。

---

## 4. 最终生成的 Git Commit SHA
- **Git Commit SHA**: `98303f3c8cefbc57f5cced861440fad3eb98c1e1`
- **提交信息**: `fix(core): restore displaced tiled windows on periodic sync ticks`
