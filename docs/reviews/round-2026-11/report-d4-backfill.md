# 回灌报告：D4 落选方案（B）优点回灌进主线（A）

> **回灌工作区**：`/Users/W/.orca/workspaces/spool/d4-backfill` (branch: `wxxxcxx/d4-backfill`)  
> **基线 HEAD**：`efd7da2`  
> **本次 Commit**：`6140970f6849510b3c0bcc7ba762f44ebbff3ebb`  
> **Commit Message**：`Backport the stronger window-size filter tests and choke point`

---

## 1. 三点回灌各自的状态

### 1.1 最高优先级：B 的测试回灌与「优先级反转」校验
- **状态**：**已完成**
- **改动说明**：
  1. 完整引入 B 的 `Tests/SpoolKitTests/WindowSizeFilterTests.swift`（共 15 条纯函数测试，无 live AX 依赖）。
  2. 在 `Sources/SpoolKit/WindowManager/WindowEnumerator.swift` 中，将 `filterSize(cgBounds:axFrame:)`、`passesMinimumSize(_:minimum:)`、`makeWindow(from:)` 以及 `filtered(_:filter:)` 从 `private` 提升为 `internal`，使单测能够解耦纯函数逻辑并测试字典解析及真实对抗条件。
  3. `Window.init` 调整为支持 `cgBounds` 与 `axElement` 的灵活初始化顺序，提供向后兼容便利构造函数，使得跨测试用例的 `Window` 构造均可无缝工作。
  4. 删除了 A 现存测试中 `WindowFilterTests.swift` 的假对照组 `smallCGWithMock`。

### 1.2 中优先级：引入 `filtered(_:filter:)` 统一 chokepoint
- **状态**：**已完成**
- **改动说明**：
  1. 在 `WindowEnumerator` 中收敛统一过滤逻辑为 `static func filtered(_ window: Window, filter: WindowFilterOptions) -> Window?`。
  2. 将 `enumerateWindows(filter:)`、`enumerateVisibleWindows()` 与 `enumerateOnScreenWindows()` 三个枚举入口全部改为内部紧凑调用 `filtered(window, filter: filter)`，彻底消除了尺寸、屏幕状态和进程过滤的分散拷贝代码（遵循 DRY 原则）。
  3. 过滤行为与顺序完全等价：先判在屏（`onScreenOnly`），再判自身进程排除（`excludesOwnProcessWindows`），再判标准窗口（`standardWindowsOnly`），最后执行尺寸判定（`passesMinimumSize`）。

### 1.3 低优先级：自身进程排除下沉到枚举层
- **状态**：**已完成**
- **改动说明**：
  1. `WindowFilterOptions` 增加 `excludesOwnProcessWindows: Bool` 字段（默认 `true`）。
  2. 自身进程排除下沉至 `WindowEnumerator.filtered()` 中，直接依据 `ProcessInfo.processInfo.processIdentifier` 进行 PID 判定。
  3. 在 `Sources/SpoolCore/Floating/ManagedWindows.swift` 中，删除了原先不稳定的字符串硬编码检查 `appName == "SpoolApp" || appName == "spool"`，保持严格按 PID 判定的纯粹防御。

---

## 2. 第 2.3 节的风险核实结论（DEF-B2）

### 2.1 对 `WindowModel.allOpenIDs` 的影响核实
- **源码路径**：`Sources/SpoolCore/Runtime/WindowModel.swift:189`
- **调用方式**：`let allOpenIDs = Set(SpoolKit.windows(filter: .all).map { $0.id })`
- **核实结论**：**无任何负面影响，完全安全**。
- **依据**：
  `allOpenIDs` 唯一用于 `unconfirmedIDs = managedIDs.subtracting(currentIDs)` 的差集检测循环：
  ```swift
  for id in unconfirmedIDs {
      if !allOpenIDs.contains(id) {
          // Window is completely closed / terminated in the OS
          removeFromCurrentSpace(id)
      } else { ... }
  }
  ```
  其中 `managedIDs = Set(tree.allWindowIDs).union(managed.floatingLayer.order)`。Spool 自身的窗口（`OverflowProxyWindow`、`FocusBackdropWindow` 等）在纳管层 `managed.classify` 会被阻断，绝不会进入平铺树或浮动层，因此 `managedIDs` 永远不可能包含 Spool 自身进程的窗口。
  因此，`unconfirmedIDs` 中永远不会出现 Spool 自身的 window ID，`!allOpenIDs.contains(id)` 根本不会对自身窗口进行查验，不会产生任何错误移除或误判。

### 2.2 对 `spool status` "Active System Windows" 列表的影响核实
- **源码路径**：`Sources/spool/main.swift:63`
- **调用方式**：`let windows = SpoolKit.visibleWindows().filter { $0.isStandardWindow }`
- **核实结论**：**无任何负面影响，列表内容不会减少任何有效项**。
- **依据**：
  1. `spool status` 是在独立的 CLI 进程中运行的，其 `ProcessInfo.processIdentifier` 为该 CLI 工具自身的 PID，CLI 进程本身无任何系统窗口。
  2. 后台 daemon 属于独立进程（独立 PID），daemon 自身的辅助窗口（`OverflowProxyWindow`）由于无 AX 句柄且非标准窗口，即使不过滤 PID 也会被 `filter { $0.isStandardWindow }` 过滤掉。
  3. `spool status` 仅显示其它用户级应用程序的标准窗口，自身进程排除完全不影响用户窗口的展示。

---

## 3. 三条变异的实测结果

在回灌后的基线上逐一注入三项缺陷变异，均实测稳定变红，断言拦截精准有效：

### 变异 1：`filterSize` / `passesMinimumSize` 的 cgBounds 与 AX 优先级反转
- **变异代码**：
  ```swift
  static func filterSize(cgBounds: Rect?, axFrame: Rect?) -> Size? {
      if let axFrame { return axFrame.size }   // 故意反转：AX 优先
      if let cgBounds { return cgBounds.size }
      return nil
  }
  ```
- **实测变红测试**：**2 条测试变红失败**（成功抓取优先级反转）
  1. `WindowSizeFilterTests`: `the priority is exercised end to end: CG says too small although AX says large enough`
     ```
     ✘ Expectation failed: WindowEnumerator.passesMinimumSize(...) == false
     ```
  2. `WindowSizeFilterTests`: `CG bounds win over the AX frame when both exist`
     ```
     ✘ Expectation failed: chosen == cg.size
     ↳ chosen -> Size(800.0x600.0)
     ↳ cg.size -> Size(1470.0x32.0)
     ```

### 变异 2：own-process 排除关掉
- **变异代码**：
  ```swift
  // 注释掉 filtered 中的 own-process 拦截
  // if filter.excludesOwnProcessWindows && window.pid == ownProcessID { return nil }
  ```
- **实测变红测试**：**1 条测试（2 处 issue）变红失败**
  1. `WindowSizeFilterTests`: `the filter drops the enumerating process's own windows`
     ```
     ✘ Expectation failed: WindowEnumerator.filtered(proxy, filter: .onScreenAnyWindow) == nil (got proxy)
     ✘ Expectation failed: WindowEnumerator.filtered(proxy, filter: .all) == nil (got proxy)
     ```

### 变异 3：`nil` 尺寸改成放行
- **变异代码**：
  ```swift
  static func passesMinimumSize(_ size: Size?, minimum: Size) -> Bool {
      guard let size else { return true }  // 故意放行未知尺寸
      return size.width >= minimum.width && size.height >= minimum.height
  }
  ```
- **实测变红测试**：**4 条测试跨 2 个 Suite 变红失败**
  1. `WindowSizeFilterTests`: `an unknown size fails the floor, it is not excused from it`
  2. `WindowSizeFilterTests`: `the filter drops a window whose size is entirely unknown`
  3. `WindowFilterTests`: `passesMinimumSize returns false when candidate size is unknown (nil)`
  4. `WindowFilterTests`: `window passesMinimumSize checks cgBounds and handles nil`

---

## 4. 删掉的 A 测试与 B 的覆盖对照

### 删掉的测试
在 `Tests/SpoolKitTests/WindowFilterTests.swift` 的 `windowSizeFilterPriority` 中删除了第 4 个用例：
```swift
// 4. Priority check: cgBounds takes precedence over frame fallback
let smallCGWithMock = Window(
    id: WindowID(88888),
    pid: ProcessID(12345),
    layer: .normal,
    isOnScreen: true,
    snapshot: nil,
    axElement: nil,
    cgBounds: Rect(x: 0, y: 0, width: 20, height: 20)
)
#expect(WindowEnumerator.passesMinimumSize(window: smallCGWithMock, minimum: minSize) == false)
```
- **删除理由**：`smallCGWithMock` 的 `axElement` 恒为 `nil`，导致其 `window.frame` 恒为 `nil`。由于缺乏非空的 AX frame，无论优先级是 `cgBounds ?? axFrame` 还是 `axFrame ?? cgBounds`，计算结果恒为 `20x20`，根本无法形成两者竞争与优先级检验，属于假对照组。

### B 的对应覆盖
B 的 `WindowSizeFilterTests` 通过以下两条测试完整且严格地覆盖了该行为：
1. `WindowSizeFilterTests.cgBoundsWins`：同时传入有效的 `cgBounds` (1470×32) 与 `axFrame` (800×600)，直接断言 `filterSize` 采纳 `cgBounds.size`。
2. `WindowSizeFilterTests.cgBoundsDecidesAgainstAX`：同时传入 `cgBounds` (1470×32，小于下限) 与 `axFrame` (1470×923，大于下限)，断言端到端尺寸下限判定结果为 `false`（CG 细条否定 AX 大尺寸）。

---

## 5. 三个真机场景的数字（修复前 vs 回灌后对比）

在真机上遵循 `/tmp/spool-realcheck.lock` 严格执行测试，三场景实测数据如下：

| 场景 | 诊断前基线 | A 修复后数据 | 本次回灌后数据 | 状态与验证结论 |
| :--- | :---: | :---: | :---: | :--- |
| **场景 1：系统既有窗口** | `floating=1`, `tiled=0` | `floating=0`, `tiled=2` | `floating=0`, `tiled=6` (含桌面现有 app) | ✅ `floating` 稳固为 **0**，Orca 32pt 条被准确过滤 |
| **场景 2：打开 2 个 TextEdit** | `floating=1`, `tiled=3` | `floating=0`, `tiled=4` (+2) | `floating=0`, `tiled=8` (+2) | ✅ `tiled` 严格增加 2，`floating` 保持为 **0** |
| **场景 3：打开 System Settings** | `floating=3`, `tiled=3` | `floating=0`, `tiled=3` | `floating=0`, `tiled=7` | ✅ System Settings 正常平铺，辅助条全被排除，`floating` 仍为 **0** |

---

## 6. `swift build` + `swift test` 原始输出尾部

```
✔ Test "evaluates an arithmetic expression" passed after 0.040 seconds.
✔ Test "wrong type throws instead of returning zero" passed after 0.040 seconds.
✔ Test "tableLength of a non-table is zero" passed after 0.040 seconds.
✔ Test "the runtime is usable after an abort" passed after 0.040 seconds.
✔ Test "runaway recursion is aborted" passed after 0.040 seconds.
✔ Test "passesMinimumSize returns false when candidate size is unknown (nil)" passed after 0.031 seconds.
✔ Test "window passesMinimumSize checks cgBounds and handles nil" passed after 0.031 seconds.
✔ Test "existing presets keep their meaning" passed after 0.031 seconds.
✔ Test "passesMinimumSize returns false when size is below minimum dimensions" passed after 0.031 seconds.
✔ Test "onScreenAnyWindow differs from standardVisible only in the standard flag" passed after 0.031 seconds.
✔ Test "an unknown size fails the floor, it is not excused from it" passed after 0.029 seconds.
✔ Test "a known size below the floor fails it" passed after 0.029 seconds.
✔ Test "CG bounds win over the AX frame when both exist" passed after 0.029 seconds.
✔ Test "makeWindow reads kCGWindowBounds and leaves the AX handle nil" passed after 0.029 seconds.
✔ Test "the wider on-screen filter drops a 32pt strip that has no AX handle" passed after 0.029 seconds.
✔ Test "the own-process exclusion can be switched off explicitly" passed after 0.029 seconds.
✔ Test "the filter drops a window whose size is entirely unknown" passed after 0.029 seconds.
✔ Test "neither reading yields no size at all" passed after 0.029 seconds.
✔ Test "the priority is exercised end to end: CG says too small although AX says large enough" passed after 0.029 seconds.
✔ Test "the wider on-screen filter keeps a real 900x600 window" passed after 0.029 seconds.
✔ Test "every preset excludes the enumerating process by default" passed after 0.029 seconds.
✔ Test "the filter drops the enumerating process's own windows" passed after 0.029 seconds.
✔ Test "a size exactly at the floor passes, one point under it fails" passed after 0.029 seconds.
✔ Test "the AX frame is used only when CG bounds are missing" passed after 0.029 seconds.
✔ Test "an entry without bounds gets cgBounds == nil, not a zero-sized rect" passed after 0.029 seconds.
✔ Suite "Window size floor reads CG bounds (D4)" passed after 0.044 seconds.
✔ Suite "Window filter presets" passed after 0.215 seconds.
✔ Test run with 256 tests in 20 suites passed after 0.221 seconds.
```

单测总数由合并基线的 **241 tests (19 suites)** 增至 **256 tests (20 suites)**，全部通过。

---

## 7. `git status --porcelain`

```sh
$ git status --porcelain
# (输出为空，工作区整洁)
```

---

## 8. Commit SHA

```
6140970f6849510b3c0bcc7ba762f44ebbff3ebb
```

---

## 9. `git diff --name-only efd7da2..HEAD`

```
Sources/SpoolCore/Floating/ManagedWindows.swift
Sources/SpoolKit/Models/Window.swift
Sources/SpoolKit/WindowManager/WindowEnumerator.swift
Tests/SpoolKitTests/WindowFilterTests.swift
Tests/SpoolKitTests/WindowSizeFilterTests.swift
```
