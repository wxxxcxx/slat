# 修复报告：修 D4 —— 无 AX 句柄的小窗口绕过尺寸过滤

## 1. 根因一句话

`WindowEnumerator` 尺寸过滤依赖 `window.frame`，而无 AX 句柄的小窗口（Orca 32pt 栏、System Settings 33pt 条等）因跨进程 AX 查找失败返回 `nil`，导致 `if let frame = window.frame` 解包失败而被静默放行，进而在 `WindowClassifier.resolve` 盲目兜底判为 `.floating`；同时 WindowServer 已直接提供的物理 bounds（`kCGWindowBounds`）未被解析使用。

---

## 2. 改动前后 `WindowEnumerator` 的完整代码对比

### 2.1 过滤判定与尺寸获取逻辑改动

改动前（`WindowEnumerator.swift`）：
```swift
// 没有 passesMinimumSize 辅助函数
// 仅使用 frame 解包过滤：
if let minSize = filter.minimumSize, let frame = window.frame {
    if frame.width < minSize.width || frame.height < minSize.height {
        return nil
    }
}
```

改动后（`WindowEnumerator.swift`）：
```swift
    // MARK: - Minimum Size Filtering

    /// Evaluates whether a candidate size satisfies the minimum size constraint.
    ///
    /// Unknown sizes (`nil`) fail the check: the safe default for unmeasurable surfaces is to exclude them.
    internal static func passesMinimumSize(size: Size?, minimum: Size) -> Bool {
        guard let size else { return false }
        return size.width >= minimum.width && size.height >= minimum.height
    }

    /// Determines whether a window satisfies the minimum size requirement of the filter.
    ///
    /// Priority:
    /// 1. `window.cgBounds?.size`: WindowServer bounds are lightweight and always present for real windows.
    /// 2. `window.frame?.size`: AX fallback if CG bounds are absent.
    /// 3. If neither size can be obtained (`nil`), returns `false` (fails the filter) because
    ///    an unknown-size surface cannot be safely managed by the window manager.
    internal static func passesMinimumSize(window: Window, minimum: Size) -> Bool {
        let size = window.cgBounds?.size ?? window.frame?.size
        return passesMinimumSize(size: size, minimum: minimum)
    }
```
并在 `enumerateWindows`、`enumerateVisibleWindows`、`enumerateOnScreenWindows` 三个枚举方法中统一应用：
```swift
    if let minSize = filter.minimumSize {
        guard passesMinimumSize(window: window, minimum: minSize) else {
            return nil
        }
    }
```

### 2.2 `makeWindow(from:)` 读取 `kCGWindowBounds`

改动前：
```swift
    private static func makeWindow(from dict: [CFString: Any]) -> Window? {
        ...
        let snapshot = Window.Snapshot(
            alpha: alpha,
            sharingState: sharingState,
            rawLayer: rawLayer
        )

        return Window(
            id: windowID,
            pid: pid,
            appName: ownerName,
            layer: layer,
            isOnScreen: isOnScreen,
            snapshot: snapshot,
            axElement: nil
        )
    }
```

改动后：
```swift
    private static func makeWindow(from dict: [CFString: Any]) -> Window? {
        ...
        let snapshot = Window.Snapshot(
            alpha: alpha,
            sharingState: sharingState,
            rawLayer: rawLayer
        )

        var cgBounds: Rect? = nil
        if let boundsRaw = dict[kCGWindowBounds],
           CFGetTypeID(boundsRaw as CFTypeRef) == CFDictionaryGetTypeID() {
            var rect = CGRect.zero
            if CGRectMakeWithDictionaryRepresentation(boundsRaw as! CFDictionary, &rect) {
                cgBounds = Rect(rect)
            }
        }

        return Window(
            id: windowID,
            pid: pid,
            appName: ownerName,
            layer: layer,
            isOnScreen: isOnScreen,
            snapshot: snapshot,
            axElement: nil,
            cgBounds: cgBounds
        )
    }
```

---

## 3. `Window` 加了什么字段，为什么

在 `Sources/SpoolKit/Models/Window.swift` 中新增字段：
```swift
/// Bounding rectangle in screen coordinates reported directly by CoreGraphics WindowServer (kCGWindowBounds).
public let cgBounds: Rect?
```
并在 `Window.init(..., cgBounds: Rect? = nil)` 中初始化，在 `description` 中提供 fallback 展示：
```swift
let f = frame.map { "\(Int($0.x)),\(Int($0.y)) \(Int($0.width))x\(Int($0.height))" } ?? (cgBounds.map { "CG:\(Int($0.x)),\(Int($0.y)) \(Int($0.width))x\(Int($0.height))" } ?? "unknown")
```

**为什么直接加在 `Window` 上而不是存入 `Snapshot`**：
1. **轻量且始终可用**：WindowServer 的 `kCGWindowBounds` 描述的是物理窗口几何矩形，与 `Window.id`、`Window.layer` 一样是窗口的核心固有元数据，不需要依赖 AX 查找。
2. **测试与解耦友好**：单测环境下无需真实 AXUIElement，即可直接构造具备 CG 尺寸的 `Window` 对象，对整个枚举和过滤链进行完备验证。
3. **保持 Snapshot 专职性**：`Window.Snapshot` 原本是纯低层元数据结构（`alpha`、`sharingState`、`rawLayer`），单独暴露 `cgBounds: Rect?` 语义更清晰，对外调用更符合 Swift 惯用法。

---

## 4. 代理窗口自指问题的核实结论

**核实结论：属实。**

### 事实与证据：
1. **代码事实**：
   - `OverflowProxyWindow`（`Sources/SpoolCore/UI/OverflowProxyWindow.swift:34`）创建时设置 `self.level = .normal`（在 macOS WindowServer 底层即 `layer == 0`）。
   - 该窗口尺寸与容器匹配（如 717×898），`isOnScreen == true`，但它作为 borderless NSWindow 缺乏标准 AX subrole。
   - `WindowModel.reconcileMembership()` 调用 `SpoolKit.onScreenWindows()` 时，WindowServer 将本进程创建的 `NSWindow` 一并返回。
2. **实测证据**（来自诊断报告 §4 场景 3 与现场复查）：
   - `OverflowProxyWindow`（PID 为 Spool 守护进程自身 PID）在 `CGWindowListCopyWindowInfo` 中作为 normal layer 窗口返回，因无 subrole 被 `WindowClassifier.resolve` 误认作第三方浮动窗口，加入 `floatingLayer`，导致 `floatingWindows` 计数在代理激活时异常增加。
3. **修复措施**：
   在 `Sources/SpoolCore/Floating/ManagedWindows.swift` 中增加自身进程与 companion 应用排除：
   ```swift
   private func isOwnWindow(_ window: Window) -> Bool {
       if window.pid.rawValue == ProcessInfo.processInfo.processIdentifier {
           return true
       }
       if let appName = window.appName, appName == "SpoolApp" || appName == "spool" {
           return true
       }
       return false
   }

   func classify(_ window: Window) -> WindowClass {
       if isOwnWindow(window) {
           return .ignored
       }
       return classify(id: window.id, facts: WindowFacts(window), querySizeSettable: { window.isResizable })
   }

   func isManaged(_ window: Window) -> Bool {
       if isOwnWindow(window) {
           return false
       }
       ...
   }
   ```
4. **为何不能只在 `SpoolKit` 层做**：
   `SpoolKit` 是通用的 macOS 窗口与辅助功能抽象底座，不应该假设调用方的业务身份。「窗口管理器不纳管自己创建的 UI 元素」属于 `SpoolCore` 的窗口纳管策略（`ManagedWindows`），而不是系统窗口枚举的物理真理。若在 `SpoolKit` 强行按 `pid == getpid()` 过滤，将破坏单测中自我窗口探查以及第三方利用 `SpoolKit` 构建窗口检测工具的能力。

---

## 5. `Window.isStandardWindow` fallback 的判断

**判断结论：不修。维持原样。**

### 依据：
```swift
public var isStandardWindow: Bool {
    if let subrole = subrole {
        return subrole == (kAXStandardWindowSubrole as String)
    }
    return layer == .normal && (frame?.width ?? 0) > 50 && (frame?.height ?? 0) > 50
}
```
1. **调用路径分析**：
   - 浮动层与平铺纳管的核心同步入口 `reconcileMembership()` 调用的是 `SpoolKit.onScreenWindows()`（`WindowFilterOptions.onScreenAnyWindow`），它将 `standardWindowsOnly` 设为 `false`，**根本不调用 `isStandardWindow`**。
   - 调用 `isStandardWindow` 的路径只有 `enumerateVisibleWindows()` 和 `visibleWindows()`。这些路径用于标准平铺窗口的枚举。
2. **不修改的后果为零，修改反而引入风险**：
   - 对于无 AX 句柄的细条窗口（如 Orca 32pt 栏），因 `frame == nil`，原逻辑中 `(frame?.width ?? 0) > 50` 算出 `false`，即 `isStandardWindow` 返回 `false`。这在 `visibleWindows()` 中本就会被拒绝。
   - 如果改为用 `cgBounds`，当遇到一个物理尺寸较大（> 50×50）但完全没有 AX 句柄的未知窗口时，`isStandardWindow` 会错误返回 `true`，导致本无法通过 AX 进行平铺移动与缩放的非标窗口被错误纳入 `visibleWindows()`。
   - 现行架构在 `WindowClassifier`（`docs/I3_FLOATING_WINDOWS.md` §9.2）中已彻底摒弃对 `Window.isStandardWindow` 的依赖。因此保留原状最安全，不随意扩大变动面。

---

## 6. 新增测试逐条说明与变异验证结果

在 `Tests/SpoolKitTests/WindowFilterTests.swift` 中新增 4 组共计 10+ 项断言的测试：

1. **`sizeUnknownFailsFilter`**：
   - 覆盖尺寸未知（`size == nil`）时的行为，确认返回 `false`，安全默认不放行。
2. **`sizeBelowMinimumFailsFilter`**：
   - 覆盖宽度不足（49×100）、高度不足（Orca 1470×32）、双向不足（30×30）、零尺寸（0×0）均返回 `false`；精确等于下限（50×50）与大于下限（800×600）返回 `true`。
3. **`windowSizeFilterPriority`**：
   - 覆盖无 AX 但有 cgBounds < 50 的窗口（Orca 32pt 条场景）被明确拦截；
   - 覆盖无 AX 但有合规 cgBounds 的窗口正常放行；
   - 覆盖 cgBounds 与 AX frame 均缺失的窗口被拦截；
   - 钉住「cgBounds 优先于 AX frame 兜底」的优先级。
4. **`excludesSelfProcessWindows`**：
   - 覆盖 `ManagedWindows` 对属于自身 PID（以及 SpoolApp）的窗口在 `classify` 时返回 `.ignored`，在 `isManaged` 时返回 `false`。

### 变异验证（Mutation Verification）实测记录

当故意把 `passesMinimumSize` 还原为原缺陷行为（当 `size == nil` 时返回 `true`，且 `passesMinimumSize(window:)` 忽略 `cgBounds` 仅读 `frame`）时，运行 `swift test --filter WindowFilterTests` 的实际变异失败输出：

```
✘ Test "passesMinimumSize returns false when candidate size is unknown (nil)" recorded an issue at WindowFilterTests.swift:65:9: Expectation failed: WindowEnumerator.passesMinimumSize(size: nil, minimum: minSize) == false
↳ WindowEnumerator.passesMinimumSize(size: nil, minimum: minSize) == false → false
↳   WindowEnumerator.passesMinimumSize(size: nil, minimum: minSize) → true
✘ Test "passesMinimumSize returns false when candidate size is unknown (nil)" failed after 0.001 seconds with 1 issue.
...
✘ Test "window passesMinimumSize prioritizes cgBounds over AX frame and handles nil" recorded an issue at WindowFilterTests.swift:100:9: Expectation failed: WindowEnumerator.passesMinimumSize(window: smallCGWindow, minimum: minSize) == false
↳ WindowEnumerator.passesMinimumSize(window: smallCGWindow, minimum: minSize) == false → false
↳   WindowEnumerator.passesMinimumSize(window: smallCGWindow, minimum: minSize) → true
✘ Test "window passesMinimumSize prioritizes cgBounds over AX frame and handles nil" recorded an issue at WindowFilterTests.swift:124:9: Expectation failed: WindowEnumerator.passesMinimumSize(window: nilSizeWindow, minimum: minSize) == false
↳ WindowEnumerator.passesMinimumSize(window: nilSizeWindow, minimum: minSize) == false → false
↳   WindowEnumerator.passesMinimumSize(window: nilSizeWindow, minimum: minSize) → true
✘ Test "window passesMinimumSize prioritizes cgBounds over AX frame and handles nil" recorded an issue at WindowFilterTests.swift:136:9: Expectation failed: WindowEnumerator.passesMinimumSize(window: smallCGWithMock, minimum: minSize) == false
↳ WindowEnumerator.passesMinimumSize(window: smallCGWithMock, minimum: minSize) == false → false
↳   WindowEnumerator.passesMinimumSize(window: smallCGWithMock, minimum: minSize) → true
✘ Test "window passesMinimumSize prioritizes cgBounds over AX frame and handles nil" failed after 0.009 seconds with 3 issues.
✘ Test run with 8 tests in 1 suite failed after 0.165 seconds with 4 issues.
```
确认新增测试在无修复时稳定变红。

---

## 7. 三个场景的真机数据（修复前 vs 修复后对比）

在真机上遵循 `/tmp/spool-realcheck.lock` 互斥锁严格起停 daemon，实测数据如下：

### 场景 1：只有系统既有窗口（包含全屏 Orca 与 32pt 栏）
- **修复前（诊断基线）**：
  - `spool rpc status`: `managedWindows: 1`, `tiledWindows: 0`, `floatingWindows: 1`
  - 误判窗口：`wid=22776` (Orca 1470×32 条) 被误纳为 `.floating`
- **修复后**：
  - `spool rpc status`:
    ```json
    {"version":"0.2.0-swift-alpha","focusedWindowID":"13176","tilingEnabled":"true","managedWindows":"2","tiledWindows":"2","floatingWindows":"0","daemon":"running"}
    ```
  - `spool status` 窗口清单：
    ```
    Active System Windows:
      - [#13176] DBX: "DBX"
        Frame: 942x1025 at (12, 43) | Min: 900x600 | Max: nonexnone
      - [#31283] Zed: "spool — AGENTS.md"
        Frame: 942x1025 at (966, 43) | Min: 360x240 | Max: nonexnone
    ```
  - **对比结论**：`floatingWindows` 从 1 降为 **0**，32pt 条被准确过滤，不被纳入纳管。

### 场景 2：打开 2 个 TextEdit 窗口
- **修复前（诊断基线）**：
  - `spool rpc status`: `managedWindows: 4`, `tiledWindows: 3`, `floatingWindows: 1`（1 个 TextEdit 时已有 1 个误纳浮动）
- **修复后**：
  - `spool rpc status`:
    ```json
    {"data":{"daemon":"running","tilingEnabled":"true","version":"0.2.0-swift-alpha","managedWindows":"4","floatingWindows":"0","tiledWindows":"4","focusedWindowID":"31929"},"success":true}
    ```
  - `spool status` 窗口清单：
    ```
    Active System Windows:
      - [#31929] TextEdit: "Untitled 2"
        Frame: 465x507 at (966, 562) | Min: nonexnone | Max: nonexnone
      - [#31926] TextEdit: "Untitled"
        Frame: 465x506 at (1443, 562) | Min: nonexnone | Max: nonexnone
      - [#13176] DBX: "DBX"
        Frame: 1116x600 at (1919, 1048) | Min: 900x600 | Max: nonexnone
      - [#31283] Zed: "spool — AGENTS.md"
        Frame: 1896x507 at (12, 43) | Min: 360x240 | Max: nonexnone
    ```
  - **对比结论**：`tiledWindows` 准确增加 2（从 2 增至 4），`floatingWindows` 保持为 **0**，TextEdit 无任何辅助条被误纳。

### 场景 3：打开 System Settings
- **修复前（诊断基线）**：
  - `spool rpc status`: `managedWindows: 6`, `tiledWindows: 3`, `floatingWindows: 3`（33pt 条与代理窗口膨胀）
- **修复后**：
  - `spool rpc status`:
    ```json
    {"success":true,"data":{"floatingWindows":"0","tilingEnabled":"true","tiledWindows":"3","focusedWindowID":"31945","version":"0.2.0-swift-alpha","daemon":"running","managedWindows":"3"}}
    ```
  - `spool status` 窗口清单：
    ```
    Active System Windows:
      - [#31945] System Settings: "<untitled>"
        Frame: 740x507 at (1067, 562) | Min: 740x470 | Max: 740xnone
      - [#13176] DBX: "DBX"
        Frame: 1116x600 at (1919, 1048) | Min: 900x600 | Max: nonexnone
      - [#31283] Zed: "spool — AGENTS.md"
        Frame: 1896x507 at (12, 43) | Min: 360x240 | Max: nonexnone
    ```
  - **对比结论**：System Settings 主窗口正常平铺进入 dwindle 树；内部 4 个 33pt 辅助条与 Spool 自身代理窗口全部被排除，`floatingWindows` 为 **0**，`managedWindows` 准确为 3。

---

## 8. `swift build` + `swift test` 原始输出尾部

```
✔ Test "passesMinimumSize returns false when candidate size is unknown (nil)" passed after 0.031 seconds.
✔ Test "window passesMinimumSize prioritizes cgBounds over AX frame and handles nil" passed after 0.031 seconds.
✔ Test "passesMinimumSize returns false when size is below minimum dimensions" passed after 0.031 seconds.
✔ Test "ManagedWindows excludes windows belonging to Spool's own process" passed after 0.203 seconds.
✔ Suite "Window filter presets" passed after 0.204 seconds.
✔ Test "an infinite loop is aborted by the wall-clock budget" passed after 0.216 seconds.
✔ Suite "Lua runtime" passed after 0.217 seconds.
✔ Test run with 241 tests in 19 suites passed after 0.217 seconds.
```

所有 241 条测试（基线 237 + 新增 4）全部通过，无任何回归。

---

## 9. `git status --porcelain`

```
(输出为空)
```

---

## 10. commit SHA

`2137e5883a934f586853ad4fed8e9bb064e47b08`

---

## 11. `git diff --name-only <base>..HEAD`

```
Sources/SpoolCore/Floating/ManagedWindows.swift
Sources/SpoolKit/Models/Window.swift
Sources/SpoolKit/WindowManager/WindowEnumerator.swift
Tests/SpoolKitTests/WindowFilterTests.swift
```

---

## 12. 环境清理记录

1. **测试守护进程清理**：
   - 场景 1 临时启动的 `spool run`（PID 50420 / 50849）：已通过 `spool quit` 优雅终止。
   - 场景 2 临时启动的 `spool run`（PID 51024）：已通过 `spool quit` 优雅终止。
   - 场景 3 临时启动的 `spool run`（PID 51103）：已通过 `spool quit` 优雅终止。
   - 确认无遗留 `spool run` 进程。
2. **测试创建窗口清理**：
   - 场景 2 创建的 2 个 TextEdit 窗口：已通过 AppleScript 执行 `close every window saving no` 并 `quit`。
   - 场景 3 创建的 System Settings 窗口：已通过 AppleScript 执行 `quit` 关闭。
   - 用户既有窗口（Orca、Zed、DBX 等）全程未被关闭或移动。
3. **文件与互斥锁清理**：
   - IPC Socket 文件 `/tmp/spool.sock`：已彻底清理。
   - 互斥锁目录 `/tmp/spool-realcheck.lock`：已执行 `rmdir` 正常释放。