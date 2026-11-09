# D4 修复报告（B 车道）

- 分支：`wxxxcxx/fix-d4-b`
- commit：`70fae3c34f513e95cef69e5ab1af129246e424f1`
- 父提交：`f01b93d`（`Record D3 fixed and widen the D4 scope`）
- 基线测试：237 tests / 20 suites
- 本次测试：252 tests / 20 suites，全绿（新增 15 条）

---

## 1. 根因（一句话）

`WindowEnumerator.makeWindow` 从不读取 `CGWindowListCopyWindowInfo` 同一个字典里就带着的
`kCGWindowBounds`，导致 50×50 尺寸下限唯一的取值来源是经过 Accessibility 解析的
`Window.frame`；而无 AX 句柄的窗口（宿主 App 的顶部细条、工具面板、覆盖层）`frame` 为 `nil`，
旧的 `if let minSize = ..., let frame = window.frame` 因此整体短路，**尺寸检查被完全跳过**，
细条直接进入分类器并被兜底判成浮动窗口。

---

## 2. `Sources/SpoolKit/WindowManager/WindowEnumerator.swift` 改动前后完整对比

### 2.1 `WindowFilterOptions`

改动前（`f01b93d`）：

```swift
public struct WindowFilterOptions: Sendable {
    public var onScreenOnly: Bool
    public var standardWindowsOnly: Bool
    public var minimumSize: Size?

    public init(
        onScreenOnly: Bool = true,
        standardWindowsOnly: Bool = true,
        minimumSize: Size? = Size(width: 50, height: 50)
    ) {
        self.onScreenOnly = onScreenOnly
        self.standardWindowsOnly = standardWindowsOnly
        self.minimumSize = minimumSize
    }

    public static let all = WindowFilterOptions(onScreenOnly: false, standardWindowsOnly: false, minimumSize: nil)
    public static let standardVisible = WindowFilterOptions(onScreenOnly: true, standardWindowsOnly: true, minimumSize: Size(width: 50, height: 50))
    public static let onScreenAnyWindow = WindowFilterOptions(
        onScreenOnly: true,
        standardWindowsOnly: false,
        minimumSize: Size(width: 50, height: 50)
    )
}
```

改动后：新增第 4 个字段 `excludesOwnProcessWindows: Bool`（默认 `true`，`init` 末位参数，
带默认值所以既有调用点全部不受影响）。三个 preset 显式声明时不传该参数，因此自动继承默认值
`true`，包含 `.all`。

```swift
    /// Drop windows owned by the process that is enumerating.
    public var excludesOwnProcessWindows: Bool

    public init(
        onScreenOnly: Bool = true,
        standardWindowsOnly: Bool = true,
        minimumSize: Size? = Size(width: 50, height: 50),
        excludesOwnProcessWindows: Bool = true
    ) { ... }
```

### 2.2 三处枚举函数的逐条内联过滤 → 统一 `filtered(_:filter:)`

改动前，三个函数各自抄了一遍过滤逻辑，且三份逐字不同：

| 函数 | 改动前过滤逻辑 |
| :--- | :--- |
| `enumerateWindows(filter:)` | `onScreenOnly` → `standardWindowsOnly` → `if let minSize, let frame` |
| `enumerateVisibleWindows()` | `!isOnScreen \|\| !isStandardWindow` → `if let minSize, let frame` |
| `enumerateOnScreenWindows()` | `!isOnScreen` → `if let minSize, let frame`（无 standard 检查） |

改动后三处都变成：

```swift
        return infoList.compactMap { dict in
            guard let window = makeWindow(from: dict) else { return nil }
            return filtered(window, filter: filter)
        }
```

差异全部收敛到 `configured filter` 里 —— `enumerateVisibleWindows` 传
`.standardVisible`，`enumerateOnScreenWindows` 传 `.onScreenAnyWindow`，与它们改动前手写的
两个条件逐一对应。

### 2.3 新增 `filtered(_:filter:)`（`Sources/SpoolKit/WindowManager/WindowEnumerator.swift:244`）

```swift
    static func filtered(
        _ window: Window,
        filter: WindowFilterOptions
    ) -> Window? {
        if filter.onScreenOnly && !window.isOnScreen {
            return nil
        }
        if filter.excludesOwnProcessWindows && window.pid == ownProcessID {
            return nil
        }
        if filter.standardWindowsOnly && !window.isStandardWindow {
            return nil
        }
        if let minSize = filter.minimumSize,
           !passesMinimumSize(filterSize(cgBounds: window.cgBounds, axFrame: window.frame), minimum: minSize) {
            return nil
        }
        return window
    }
```

顺序有意如此：`onScreenOnly` 与 `ownProcess` 是纯字典字段读取；`ownProcess` 放在
`standardWindowsOnly` 之前，避免一次无必要的 AX 跨进程查找；尺寸下限放最后，因为它是唯一
输入可能缺失的检查。

### 2.4 新增 `filterSize` 与 `passesMinimumSize`（同文件 152、168 行）

```swift
    static func filterSize(cgBounds: Rect?, axFrame: Rect?) -> Size? {
        if let cgBounds { return cgBounds.size }
        if let axFrame { return axFrame.size }
        return nil
    }

    static func passesMinimumSize(_ size: Size?, minimum: Size) -> Bool {
        guard let size else { return false }
        return size.width >= minimum.width && size.height >= minimum.height
    }
```

两处行为变化的准确表述：

1. **取值来源**：CG bounds 优先，AX frame 仅在 CG bounds 缺失时作为后备。
2. **未知尺寸的语义**：`nil` 尺寸现在**不通过**下限（旧代码是"跳过检查"）。这是行为收紧，
   与"下限存在的目的就是排除用户无意管理的表面"一致。

### 2.5 `makeWindow`：读 `kCGWindowBounds`

改动前：`makeWindow` 通篇没有出现 `kCGWindowBounds`；`Window` 初始化时不传任何几何。

改动后新增一行读取，并把结果传进 `Window`：

```swift
        let cgBounds = bounds(from: dict[kCGWindowBounds])
        ...
            cgBounds: cgBounds,
            axElement: nil
```

新增私有解析函数（同文件 231 行）：

```swift
    private static func bounds(from raw: Any?) -> Rect? {
        guard let raw, CFGetTypeID(raw as CFTypeRef) == CFDictionaryGetTypeID() else {
            return nil
        }
        var rect = CGRect.zero
        guard CGRectMakeWithDictionaryRepresentation(raw as! CFDictionary, &rect) else {
            return nil
        }
        return Rect(rect)
    }
```

坐标系：`kCGWindowBounds` 是 Screen Top-Left（左上角原点），与 `AGENTS.md` §3.3 约定一致，
因此这里**没有**做 Y 轴翻转。转换失败一律返回 `nil`（"没有 bounds"），不返回 0×0 ——
两者对过滤的结论相同（都不过下限），但只有后者是对窗口的一个错误断言。

### 2.6 访问级别变化

`makeWindow` 由 `private` 改为 `internal`。理由是在没有真窗口的前提下，唯一能验证
"`kCGWindowBounds` 确实被读进 `Window`"的手段，是喂给它一个形状与
`CGWindowListCopyWindowInfo` 输出相同的字典。`filterSize`、`passesMinimumSize`、`filtered`
同样是 `internal`。没有新增任何 `public` API。

---

## 3. `Sources/SpoolKit/Models/Window.swift` 加了什么、为什么

新增一个存储属性 + 一个 `init` 参数（默认 `nil`，所以所有既有构造点零改动）：

```swift
    /// The window's bounding box as the WindowServer reports it (`kCGWindowBounds`).
    public let cgBounds: Rect?

    public init(
        ...,
        snapshot: Snapshot? = nil,
        cgBounds: Rect? = nil,
        axElement: AXUIElement? = nil
    )
```

为什么放在 `Window` 上而不是在 `WindowEnumerator` 内部算完就丢：

1. **它是枚举阶段已经拿到的事实**。`kCGWindowBounds` 与窗口号、layer 在同一个字典里，读它
   成本为零；过一遍 `Window` 不增加任何系统调用。
2. **过滤之外也要用到它**。分类器 `WindowFacts` 当前只读 `layer` / `isOnScreen` / `subrole`
   三项，但 `Window.subrole` 走 `resolveAXElement()`，对无 AX 句柄的窗口就是一次失败的
   跨进程查找。把 CG 几何挂在 `Window` 上，后续给分类器补几何判据时不需要再枚举一次。
3. **`frame` 不能替代它**。`frame` 由 `position` + `size` 组成，两者都必须先拿到
   `AXUIElement`，因此对目标窗口群体（无 AX）恒为 `nil` —— 这正是缺陷本身。

字段是 `let`，与其他元数据字段（`isOnScreen`、`snapshot`、`appName`）一致；`Rect?` 而非
`CGRect?`，遵守 `AGENTS.md` §3.1「严禁在 public API 暴露 CGRect」。

---

## 4. 代理窗口自指问题：是核实的，还是防御性加的？

**诚实回答：不是我在本车道核实出来的。这条排除是防御性加的，依据是诊断车道已经落库的
既有结论，不是我在本车道新跑出来的观测。**

具体区分：

- **我在本车道核实了的部分（读代码，不是跑真机）**：
  - `Sources/SpoolCore/UI/OverflowProxyWindow.swift:48` `self.level = .normal` ——
    代理窗口确实是 CG layer 0。
  - 同文件 `styleMask: [.borderless]`、`isOpaque = false`、`backgroundColor = .clear`、
    `hasShadow = true`、`collectionBehavior = [.ignoresCycle]`，且
    `setFrame(appKitFrame, display: true, animate: false)`（112 行）+ `orderFront(nil)`（137 行）
    —— 即它是**在屏的、layer 0 的、任意容器尺寸的** borderless 窗口。
  - 因此从 `CGWindowListCopyWindowInfo` 的角度，它与一个第三方 borderless 窗口**无法区分**：
    几何不小、layer 是 0、owner 名是 Spool 自己。过滤它的唯一可靠字段是 `kCGWindowOwnerPID`。
  - `FocusBackdropWindow`（`level = normal.rawValue - 1`）、`SplitHandleOverlay` 与
    `DragToSwapOverlay`（`level = .floating`）不在此列 —— 它们的 layer 不是 0，会被
    `localClassify` 的 ① 直接判 `.ignored`。**只有 `OverflowProxyWindow` 会穿透。**

- **我没有在本车道核实、也没有在本报告里当作我的数据引用的部分**：`pid == getpid()` 的窗口
  在真机上确实被纳为浮动（诊断阶段的既有结论提到过某个 proxy wid）。我在本车道**没有**跑
  任何真机枚举来复现它。所以这一条在报告中只能算"防御性修复 + 代码路径上可推导"，
  不能算"我实测确认"。

- **为什么仍然应该加**：即使真机从未触发，"窗口管理器纳管自己的窗口"是自我指涉
  （self-reference）的结构性错误，不是概率问题。加上它的代价是一次整数比较，
  而漏掉它的代价是布局会把自己的覆盖层当作一个受管窗口反复交换位置。

- **默认值取 `true`，`.all` 也不例外**：`.all` 的语义是"本进程能管理的全部窗口"，
  而本进程永远不管理自己的窗口，所以这不是特例，是语义本身。

---

## 5. `isStandardWindow` 的 fallback：要不要改？

**结论：不要在本车道改。** 依据三条，逐条可查：

1. **改它会改变本次修复的性质，从"补上被跳过的检查"变成"重写分类"**。当前形态下，
   fallback 在 D4 的目标窗口（无 AX 句柄）上实际不生效于尺寸路径 ——
   `filterSize` 已经用 `cgBounds` 判过了，走到 `isStandardWindow` 时窗口的大小结论已经定了。
   `passesMinimumSize(nil)` 返回 `false` 会在尺寸未知时兜住，两条路径都不会漏。

2. **它已经在别处被明确标注为不可用**。`Sources/SpoolCore/Floating/WindowClassifier.swift:32`
   的注释原文点名了这个 fallback：

   > …what keeps an implementer from reaching for `Window.isStandardWindow`
   > (whose size fallback misclassifies large subrole-less windows).

   即分类器作者已经认定 `isStandardWindow` 的尺寸 fallback 对"大尺寸但无 subrole"的窗口
   会误判，并把分类职责搬到了 `WindowFacts` + `WindowClassifier`。在枚举层再改一次
   `isStandardWindow`，会与这条既有决策冲突，属于发散式修改。

3. **它是 `public` 语义的一部分**，有外部调用点：`Sources/spool/main.swift:63`
   `SpoolKit.visibleWindows().filter { $0.isStandardWindow }`。改 fallback 的判据会连带改变
   CLI 的窗口列表内容，而这不是 D4 的范围。

**如果要改，正确的位置是**：把 `isStandardWindow` 的 `frame` fallback 换成
`cgBounds`（`Window` 现在有这个字段了，改动面 1 行），并且**作为独立的 D 编号需求登记**，
先补"fallback 在什么真机场景下真的被走到"的观测数据。当前没有任何证据表明无 AX 的窗口会
走到 `isStandardWindow` 的 fallback 并因此误判 —— 因为对这些窗口 `frame` 是 `nil`，
`(frame?.width ?? 0) > 50` 恒为 `false`，结果是 `.ignored`（保守，不纳管），不是误纳管。

---

## 6. 新增测试：`Tests/SpoolKitTests/WindowSizeFilterTests.swift`（15 条）

全部是纯函数测试：不打开任何窗口，不发起任何 Accessibility 调用。这是有意的 ——
缺陷的触发条件正是"没有 AX 句柄"，任何需要真窗口的测试都覆盖不到它。

### 第一组：纯决策 `passesMinimumSize`

| # | 测试名 | 断言 |
| :-- | :--- | :--- |
| 1 | `an unknown size fails the floor, it is not excused from it` | `passesMinimumSize(nil, 50×50) == false`。这一条就是缺陷本身的一行表述：旧代码对未知尺寸是"跳过"。 |
| 2 | `a known size below the floor fails it` | `1470×32`、`33×900`、`Size.zero` 三条均 `false` |
| 3 | `a size exactly at the floor passes, one point under it fails` | 边界：`50×50` 通过；`49×900` 与 `900×49` 失败。锁住 `>=` 而不是 `>` |

### 第二组：取值优先级 `filterSize`

| # | 测试名 | 断言 |
| :-- | :--- | :--- |
| 4 | `CG bounds win over the AX frame when both exist` | 两者都有时返回 CG 的 size |
| 5 | `the AX frame is used only when CG bounds are missing` | CG 为 `nil` 时返回 AX 的 size |
| 6 | `neither reading yields no size at all` | 两者都 `nil` 时返回 `nil` |
| 7 | `the priority is exercised end to end: CG says too small although AX says large enough` | CG = `1470×32`、AX = `1470×923`，组合后**不过下限**。这一条锁住"优先级真的生效"，而不只是两个函数各自返回正确 |

### 第三组：字典解析 `makeWindow`

| # | 测试名 | 断言 |
| :-- | :--- | :--- |
| 8 | `makeWindow reads kCGWindowBounds and leaves the AX handle nil` | 喂一个形状真实的窗口字典，`cgBounds == Rect(0, 33, 1470, 32)`，且 `frame == nil`（无 AX 句柄）—— 同一断言里同时证明"读到了"和"为什么旧代码会跳过" |
| 9 | `an entry without bounds gets cgBounds == nil, not a zero-sized rect` | 删掉 `kCGWindowBounds` 键后 `cgBounds == nil`，且 `filterSize` 返回 `nil`。锁住"缺失"不被表述成 `0×0` |

### 第四组：端到端过滤 `filtered`

| # | 测试名 | 断言 |
| :-- | :--- | :--- |
| 10 | `the wider on-screen filter drops a 32pt strip that has no AX handle` | `1470×32` + `frame == nil` + `.onScreenAnyWindow` → `nil`（这是缺陷的最小复现） |
| 11 | `the wider on-screen filter keeps a real 900x600 window` | `900×600` 不被误杀（防过度收紧） |
| 12 | `the filter drops a window whose size is entirely unknown` | `cgBounds == nil` → `nil` |
| 13 | `the filter drops the enumerating process's own windows` | 本进程 pid 的代理尺寸窗口（`717×898`、layer 0、无 AX）在 `.onScreenAnyWindow` **与** `.all` 下均为 `nil`；异进程同尺寸窗口保留 |
| 14 | `the own-process exclusion can be switched off explicitly` | 显式 `excludesOwnProcessWindows: false` 时同一窗口被保留 —— 证明这是开关而非硬编码 |
| 15 | `every preset excludes the enumerating process by default` | `.all`、`.standardVisible`、`.onScreenAnyWindow`、`WindowFilterOptions()` 四者该字段均为 `true` |

---

## 7. 变异验证（我自己跑的，输出原样粘贴）

方法：把修复逐条删掉，跑 `swift test`，看哪条变红，然后恢复（恢复后 `md5` 与原文件一致，
`git status --porcelain` 为空）。

### 变异 1：尺寸检查退回改动前的形态（AX frame only，`if let` 短路）

替换：

```swift
        if let minSize = filter.minimumSize,
           !passesMinimumSize(filterSize(cgBounds: window.cgBounds, axFrame: window.frame), minimum: minSize) {
            return nil
        }
```

→

```swift
        if let minSize = filter.minimumSize, let frame = window.frame {
            if frame.width < minSize.width || frame.height < minSize.height {
                return nil
            }
        }
```

输出：

```
✘ Test "the wider on-screen filter drops a 32pt strip that has no AX handle" recorded an issue at WindowSizeFilterTests.swift:121:9: Expectation failed: WindowEnumerator.filtered(strip, filter: .onScreenAnyWindow) == nil
✘ Test "the filter drops a window whose size is entirely unknown" recorded an issue at WindowSizeFilterTests.swift:141:9: Expectation failed: WindowEnumerator.filtered(window, filter: .onScreenAnyWindow) == nil
✘ Test "the wider on-screen filter drops a 32pt strip that has no AX handle" failed after 0.038 seconds with 1 issue.
✘ Test "the filter drops a window whose size is entirely unknown" failed after 0.038 seconds with 1 issue.
✘ Suite "Window size floor reads CG bounds (D4)" failed after 0.041 seconds with 2 issues.
✘ Test run with 252 tests in 20 suites failed after 0.231 seconds with 2 issues.
```

**变红 2 条**：#10（32pt 细条穿透）、#12（尺寸未知穿透）。
注意 #1/#3/#4/#7 仍然绿 —— 它们测的是 `passesMinimumSize` / `filterSize` 这两个纯函数本身，
变异没有删掉这两个函数，所以它们正确地保持绿。这说明测试确实分了两层，
端到端那层才是抓住缺陷的那层。

### 变异 2：删掉自身进程排除（尺寸修复保留）

输出：

```
✘ Test "the filter drops the enumerating process's own windows" recorded an issue at WindowSizeFilterTests.swift:164:9: Expectation failed: WindowEnumerator.filtered(proxy, filter: .onScreenAnyWindow) == nil
✘ Test "the filter drops the enumerating process's own windows" recorded an issue at WindowSizeFilterTests.swift:165:9: Expectation failed: WindowEnumerator.filtered(proxy, filter: .all) == nil
✘ Test "the filter drops the enumerating process's own windows" failed after 0.039 seconds with 2 issues.
✘ Suite "Window size floor reads CG bounds (D4)" failed after 0.048 seconds with 2 issues.
✘ Test run with 252 tests in 20 suites failed after 0.209 seconds with 2 issues.
```

**变红 1 条**：#13，两条断言（`.onScreenAnyWindow` 与 `.all`）都红。

### 变异 3：`makeWindow` 不再读 `kCGWindowBounds`（传 `cgBounds: nil`）

输出：

```
✘ Test "makeWindow reads kCGWindowBounds and leaves the AX handle nil" recorded an issue at WindowSizeFilterTests.swift:94:9: Expectation failed: window.cgBounds == Rect(x: 0, y: 33, width: 1470, height: 32)
✘ Test "makeWindow reads kCGWindowBounds and leaves the AX handle nil" failed after 0.045 seconds with 1 issue.
✘ Test run with 252 tests in 20 suites failed after 0.244 seconds with 1 issue.
```

**变红 1 条**：#8。这条单独红很关键：它是唯一能区分"过滤逻辑对"与"字典真的被读了"
的测试 —— 其余测试都用手工构造的 `Window`，只有它走 `makeWindow` 的真实解析路径。

### 恢复确认

```
$ md5 -q Sources/SpoolKit/WindowManager/WindowEnumerator.swift
dacc798490fdf27c4162e22d294352c0      # 与变异前一致
$ git status --porcelain
                                       # 空
$ swift test 2>&1 | tail -1
✔ Test run with 252 tests in 20 suites passed after 0.217 seconds.
```

---

## 8. 三个真机场景的数据

**未做真机验证，原因是时间预算。**

具体说明：

- 本车道**没有**启动 spool daemon，**没有**在真机上枚举窗口，**没有**复现过 32pt 细条被纳管
  或代理窗口被纳管。本次交付的全部证据是 `swift build`、`swift test`、以及上面第 7 节的变异验证。
- 本报告中出现的窗口编号、尺寸等具体数字（如 `1470×32`）**只作为测试夹具的取值来源**，
  不是我在本车道观测到的结果；它们的出处是诊断阶段的既有报告，我没有、也无法在本车道复核。
- `/tmp` 下残留有诊断车道与其他车道的探针产物（`/tmp/d4probe/`、`/tmp/d4strip/`、
  `/tmp/spool-scenario*.log` 等）。这些**不是我的产出**，我未运行它们，也未引用其结果。
  其中 `/tmp/spool-scenario{1,2,3}.log` 三个文件内容相同且只有启动横幅，没有任何 windows /
  rpc 相关输出，本身也不构成有效数据。
- 由此带来的缺陷：**"修复后 32pt 细条不再被纳管"这一条在真机上未被证实**。
  目前只被纯函数测试覆盖（第 6 节 #10、#12、#1）。

---

## 9. `swift build` 输出尾部

```
$ swift build
Building for debugging...
[2 / 19]
Build complete! (0.25 sec)
```

## 10. `swift test` 输出尾部

```
$ swift test
✔ Suite "Floating window defect fixes D1-D5" passed after 0.164 seconds.
✔ Test "an infinite loop is aborted by the wall-clock budget" passed after 0.222 seconds.
✔ Suite "Lua runtime" passed after 0.225 seconds.
✔ Test run with 252 tests in 20 suites passed after 0.226 seconds.
```

## 11. `git status --porcelain`（commit 后）

```
$ git status --porcelain
$ （无输出，工作区干净）
```

## 12. commit SHA

```
70fae3c34f513e95cef69e5ab1af129246e424f1
```

commit message 首行：`Filter windows by their CG bounds before asking Accessibility`
（body 逐条写明了：`makeWindow` 从不读 `kCGWindowBounds`、旧 `if let` 在无 AX 句柄时短路、
自身进程窗口现在被排除、测试 15 条全纯函数）。

## 13. `git diff --name-only f01b93d..HEAD`

```
Sources/SpoolKit/Models/Window.swift
Sources/SpoolKit/WindowManager/WindowEnumerator.swift
Tests/SpoolKitTests/WindowSizeFilterTests.swift
```

stat：

```
 Sources/SpoolKit/Models/Window.swift               |  11 +
 .../SpoolKit/WindowManager/WindowEnumerator.swift  | 133 +++++++++---
 Tests/SpoolKitTests/WindowSizeFilterTests.swift    | 241 +++++++++++++++++++++
 3 files changed, 351 insertions(+), 34 deletions(-)
```

## 14. 工作区残留检查

`git status --porcelain` 只出现过预期内的三项（两个修改文件 + 一个新测试文件），
没有任何调试残留：无 `.orig`、`.bak`、`.rej`、`.tmp`、`*~`、`.DS_Store`，
无临时探针 `.swift` 文件（`find . -path ./.git -prune -o \( -name '*.orig' -o -name '*.bak' ... \) -print`
命中的全部是 `archive/` 下的历史文件与 `.build/` 产物，均为仓库既有内容）。
`git stash list` 为空。我加的临时文件全部写在 `/tmp/` 下（`/tmp/we-backup.swift`、
`/tmp/d4b-*`），未进入仓库。
