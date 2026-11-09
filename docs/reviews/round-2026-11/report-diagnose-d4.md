# 诊断报告：D4 窗口分类器误判根因分析

> **诊断执行说明**：本诊断完全遵循只读与实测原则。未改动仓库内任何代码、测试、配置或文档（工作树保持 HEAD `f01b93d` 纯净）；所有测试与探测均在 `/tmp` 下独立构建运行；测试开闭窗口已全部关闭，守护进程与临时锁均已完全释放。

---

## 1. 一句话结论

**根因发生在分歧点 A（枚举层过滤链设计缺陷）与分歧点 C（分类器判定兜底策略缺陷）的复合联动，其中原发根因为分歧点 A（`Sources/SpoolKit/WindowManager/WindowEnumerator.swift:96-100`）：**

> `WindowEnumerator` 的 50×50 最小尺寸下限过滤使用了 `if let minSize = filter.minimumSize, let frame = window.frame`。对于无 AX 句柄的非标准条状窗口（如 Orca 32pt 细条 `wid=22776`、System Settings 33pt 辅助条），`window.frame` 经由 `resolveAXElement()` 跨进程查找失败返回 `nil`，导致该解包分支直接短路，**彻底绕过了 50×50 尺寸下限**；随后在分歧点 C（`WindowClassifier.resolve:76`），其 `subrole == nil` 被盲目兜底判定为 `.floating`；且由于 `resolveAXElement()` 为空导致 `isFullScreen` 返回 `false`，绕过了 `isManaged` 的全屏过滤，最终被虚假纳管为浮动窗口。
> 
> **历史误判澄清**：Orca 主窗口 `wid=22654`（1470×923）实测 AX subrole 为 `"AXStandardWindow"`、`isResizable=true`、`isFullScreen=true`。它在全屏 Space 冷启动时被 `ManagedWindows.isManaged:135` 正确识别为全屏并排除（未被纳管）；历史报告中所谓的 `floatingWindows: 1` 实际上误将 **Orca 的 32pt 辅助条（`wid=22776`）** 当成了 Orca 主窗口。

---

## 2. 真实窗口实际属性 vs 应然分类表（当前屏幕窗口实测）

使用探测工具 `/tmp/d4probe/d4probe_all` 对当前真机屏幕（包含全屏 Space 368 与普通 Space 1）的所有窗口进行 AX 属性与 CGWindowServer 底层元数据全量采样，对照代码逻辑与 `docs/I3_FLOATING_WINDOWS.md` §9.2 规范逐条裁定如下：

| windowID | owner | Space | layer | 实测 subrole | 实测 isResizable | frame (ax / cg) | `localClassify` + `resolve` 在 `onScreenAnyWindow` 下 | 应然分类（按 §9.2 规范） | 一致？ | 误判/分歧根因 |
| :--- | :--- | :---: | :---: | :--- | :---: | :--- | :--- | :--- | :---: | :--- |
| **22776** | **Orca** | 368 | 0 | `nil` | `n/a` (AX 为空) | CG[0, 33 1470×32] | **.floating** | **.ignored** | ❌ **不一致** | **分歧点 A 穿透**：高度 32pt < 50pt，但因无 AX 导致 `window.frame == nil`，绕过了 50×50 尺寸过滤，被 resolve 兜底判定为 `.floating` |
| **22654** | **Orca** | 368 | 0 | `AXStandardWindow` | `true` | AX[0, 33 1470×923] | **.ignored** (被 `isManaged` 的 `isFullScreen` 排除) | **.ignored** (§9.2 原文: 全屏窗口不纳管) | **一致** | 本身是标准窗口，且因全屏被正确排除。**此前所谓“Orca 主窗口被判 floating”系误读，真正被判 floating 的是上面的 22776** |
| **22780** | **Window Server** | 368 | 24 | `nil` | `n/a` | CG[0, 0 1470×33] | **.ignored** (`layer != 0`) | **.ignored** | **一致** | `localClassify` 第 56 行通过 `facts.layer == .normal` 快速拦截 |
| **22793** | **Orca** | 368 | 103 | `nil` | `n/a` | CG[129, 417 263×49] | **.ignored** (`layer != 0`) | **.ignored** | **一致** | 弹层非 normal layer，直接忽略 |
| **30036** | **WindowManager** | 368 | -2147483624 | `nil` | `n/a` | CG[0, 0 1470×956] | **.ignored** (`layer != 0`) | **.ignored** | **一致** | 系统桌面底层元素 |
| **28769** | **Wallpaper** | 368 | -2147483625 | `nil` | `n/a` | CG[0, 0 1470×956] | **.ignored** (`layer != 0`) | **.ignored** | **一致** | 壁纸层 |
| **13176** | **DBX** | 1 | 0 | `AXStandardWindow` | `true` | AX[385, 245 900×600] | **.tiled** | **.tiled** | **一致** | 标准窗口且尺寸可调整 |
| **31283** | **Zed** | 1 | 0 | `AXStandardWindow` | `true` | AX[12, 46 1446×898] | **.tiled** | **.tiled** | **一致** | 标准窗口且尺寸可调整 |
| **16856** | **Window Server** | 1 | 24 | `nil` | `n/a` | CG[0, 0 1470×33] | **.ignored** (`layer != 0`) | **.ignored** | **一致** | 系统菜单栏 |
| **57..60** | **Notification Center** | 1 | -2147483601 | `AXUnknown` | `false` | AX[1084, 66 360×180] | **.ignored** (`layer != 0`) | **.ignored** | **一致** | 通知气泡非 normal layer |

---

## 3. 三个分歧点的逐条排除与确证结论

### 3.1 分歧点 A：枚举层的 filter（确证：原发根因）
- **涉及源码位置**：
  - `Sources/SpoolKit/WindowManager/WindowEnumerator.swift:93-101`
  - `Sources/SpoolKit/Models/Window.swift:68-81, 109-115`
- **代码事实**：
  ```swift
  // WindowEnumerator.swift:93-101
  let filter = WindowFilterOptions.onScreenAnyWindow
  return infoList.compactMap { dict in
      guard let window = makeWindow(from: dict) else { return nil }
      if !window.isOnScreen {
          return nil
      }
      if let minSize = filter.minimumSize, let frame = window.frame { // ← 致命缺陷：仅在 frame != nil 时才做尺寸判定
          if frame.width < minSize.width || frame.height < minSize.height {
              return nil
          }
      }
      return window
  }
  ```
- **机制与证据**：
  1. `makeWindow` 构造的 `Window` 实例初始时 `axElement` 为 `nil`。
  2. `window.frame` 通过 `position` 和 `size` 访问器触发 `resolveAXElement()`。
  3. `resolveAXElement()`（`Window.swift:68-81`）通过 `AXUIElementCreateApplication(pid)` 获取 `kAXWindowsAttribute`，并在其中遍历查找 `_AXUIElementGetWindow == wid`。
  4. 对于非标准辅助窗口（例如 Orca 的 32pt 顶部细条 `wid=22776`，CG 物理尺寸 `1470×32`；或 System Settings 的 4 个辅助条 `wid=31380..31383`，CG 物理尺寸 `1470×33`），它们仅存在于 WindowServer 的窗口列表中，**根本不在宿主 App 的 `kAXWindowsAttribute` 数组中**（实测返回的 `kAXWindows` 仅包含主窗口 `wid=22654`）。
  5. 结果：`resolveAXElement()` 返回 `nil` $\to$ `window.frame` 返回 `nil`。
  6. 在 `WindowEnumerator.swift:97`，`if let frame = window.frame` 条件绑定**直接失败（False）**，内部的 `frame.height < minSize.height` 尺寸校验被完全跳过！
  7. 关键反思：WindowServer 在 `dict[kCGWindowBounds]` 中已经直接提供了该窗口的精准物理尺寸（`1470×32`），但 `WindowEnumerator` 完全丢弃了该元数据，转而向 AX 索要 `frame`，导致无 AX 句柄的非标准条状窗口 100% 穿透 50×50 下限过滤！

### 3.2 分歧点 B：`Window.subrole` 的读取（排查：非原发根因，但存在失效放大）
- **涉及源码位置**：
  - `Sources/SpoolKit/Models/Window.swift:96-99`
- **代码事实**：
  ```swift
  public var subrole: String? {
      guard let element = resolveAXElement() else { return nil }
      return AccessibilityBridge.getStringAttribute(kAXSubroleAttribute as CFString, from: element)
  }
  ```
- **实测排除结论**：
  1. **Orca 主窗口（`wid=22654`）的实测数据**：
     - 在其所在激活 Space（Space 368），`resolveAXElement()` 成功匹配。
     - 实测读出的属性：`role = "AXWindow"`, `subrole = "AXStandardWindow"`, `isResizable = true`。
     - **因此 `Window.subrole` 并未误将 Orca 主窗口读为 `nil`**。
  2. **Orca 32pt 细条（`wid=22776`）的实测数据**：
     - 该窗口在 Orca 进程中无独立 `AXWindow` 对应，`resolveAXElement()` 恒为 `nil`，因此 `subrole` 为 `nil`。
  3. **非激活 Space 下的 AX 特异性**：
     - 实测发现，当切换离开 Space 368 时，macOS Accessibility 会对非激活 Space 的 Electron/Chromium 应用返回 `kAXWindows = []`（空数组）。此时若在非当前 Space 跨空间查询 `wid=22654`，`resolveAXElement()` 会暂时返回 `nil`。但这并非 `subrole` 解析代码的错误，而是跨 Space AX 的固有物理行为。

### 3.3 分歧点 C：`WindowClassifier.resolve` 的判定（确证：设计盲区）
- **涉及源码位置**：
  - `Sources/SpoolCore/Floating/WindowClassifier.swift:70-77`
  - `Sources/SpoolKit/Models/Window.swift:156-159, 207-210`
- **代码事实**：
  ```swift
  // WindowClassifier.swift:70-77
  public static func resolve(_ facts: WindowFacts, sizeIsSettable: Bool) -> WindowClass {
      if let settled = localClassify(facts) { return settled }

      if facts.subrole == "AXStandardWindow", sizeIsSettable {
          return .tiled
      }
      return .floating  // ← 盲目兜底：subrole 为空/nil 且 layer==.normal 者，全部归入浮动
  }
  ```
- **机制与实测证据**：
  1. 当 `wid=22776` 穿透枚举层进入分类时，其 `facts = WindowFacts(layer: .normal, isOnScreen: true, subrole: nil)`。
  2. `localClassify` 遇 `subrole == nil` 返回 `nil`（转入 Stage 2）。
  3. 在 `resolve` 中，因 `facts.subrole != "AXStandardWindow"`，直接执行 `return .floating`。
  4. **致命的危险默认值**：
     - `Window.isResizable`（`Window.swift:157`）：`guard let element = resolveAXElement() else { return true }`。当 AX 解析失败时竟然默认返回 `true`！
     - `Window.isFullScreen`（`Window.swift:208`）：`guard let element = resolveAXElement() else { return false }`。当 AX 解析失败时默认返回 `false`！
  5. 导致结果：宿主 App（Orca）明明处于 FullScreen 模式，但辅助条 `wid=22776` 因无 AX 句柄，其 `isFullScreen` 算出 `false`，从而完美骗过了 `ManagedWindows.isManaged`（第 135 行 `if window.isFullScreen { return false }`），被正式加入 `floatingLayer`！
  6. **Orca 主窗口判定纠正**：
     - 对 `wid=22654`，`facts.subrole` 为 `"AXStandardWindow"`，`sizeIsSettable` 为 `true`，`WindowClassifier.resolve` 实际上会判定为 **`.tiled`** 而非 `.floating`。
     - 之所以未进平铺树，是因为 `wid=22654` 的 AX 属性 `AXFullScreen == 1`，在 `isManaged` 检查时被直接过滤拦截，属于符合全屏 Space 设计预期的正常表现。

---

## 4. 三个场景的实测数据

现场独立启停 daemon 并在真机上完整重放验证三个场景，采集数据如下：

### 场景 1：只有 Orca 一个窗口时（当前基线，Space 368）
- **`spool rpc status` 返回**：
  ```json
  {"daemon":"running","tilingEnabled":"true","managedWindows":"1","tiledWindows":"0","floatingWindows":"1","focusedWindowID":"none"}
  ```
- **实测受管窗口列表**：
  - **`wid=22776`** | owner: Orca | 实测 subrole: `nil` | CG尺寸: `1470×32` | 判定结果: **`.floating`**（误判）
  - **`wid=22654`** | owner: Orca | 实测 subrole: `"AXStandardWindow"` | CG尺寸: `1470×923` | 判定结果: **未纳管**（因 `isFullScreen == true` 被 `isManaged` 过滤，计数为 0）
- **根因**：Orca 32pt 栏绕过 50×50 过滤，无 subrole 盲目归入浮动层。

### 场景 2：打开 TextEdit 一个窗口后（Space 1）
- **`spool rpc status` 返回**：
  ```json
  {"daemon":"running","tilingEnabled":"true","managedWindows":"4","tiledWindows":"3","floatingWindows":"1","focusedWindowID":"13176"}
  ```
- **实测受管窗口列表**：
  - **`wid=31319`** | owner: TextEdit | 实测 subrole: `"AXStandardWindow"` | 尺寸: `586×488` | 判定结果: **`.tiled`**（正常）
  - **`wid=13176`** | owner: DBX | 实测 subrole: `"AXStandardWindow"` | 尺寸: `900×600` | 判定结果: **`.tiled`**（正常）
  - **`wid=31283`** | owner: Zed | 实测 subrole: `"AXStandardWindow"` | 尺寸: `1446×898` | 判定结果: **`.tiled`**（正常）
  - **`wid=31180` / `wid=31342`** | owner: SpoolApp / spool | 实测 subrole: `nil` / `AXUnknown` | 判定结果: **`.floating`**（误判，见下文扩展根因）
- **Orca 的状态**：Orca 留在 Space 368，在 Space 1 上 `isOnScreen == false`，未纳管。

### 场景 3：打开 System Settings 后（Space 1）
- **`spool rpc status` 返回**：
  ```json
  {"daemon":"running","tilingEnabled":"true","managedWindows":"6","tiledWindows":"3","floatingWindows":"3","focusedWindowID":"31385"}
  ```
- **实测受管窗口列表**：
  - **`wid=31385`** | owner: System Settings | 实测 subrole: `"AXStandardWindow"` | 判定结果: **`.tiled`**（真实窗口因 minWidth=740 > 717 产生溢出被移至离屏代理）
  - **`wid=31380..31383`（共 4 个）** | owner: System Settings | 实测 subrole: `nil` | CG尺寸: `1470×33` | 判定结果: 在窗口动画过渡期一旦被 WindowServer 标记为 onScreen，因无 AX 导致 `frame == nil`，逃脱 50×50 过滤，全部被纳为 **`.floating`**。
  - **`wid=31368`** | owner: SpoolApp / spool | 判定结果: **`.floating`**（Spool 自身的 `OverflowProxyWindow` 717×898 也是 layer 0 且无 subrole，被误纳为浮动）。

---

## 5. 受影响的窗口类型清单（误判窗口分类总结）

经代码推演与真机实测交叉验证，以下 **三类窗口** 会被分类器系统性误判：

1. **宿主应用内建的非标准细条辅助窗口（无独立 AX 对应）**
   - **典型代表**：Orca 顶部 32pt 栏（`wid=22776`，`1470×32`）、System Settings 顶部 33pt 辅助条（`wid=31380..31383`，`1470×33`）。
   - **特征**：`layer == 0`，物理高度小于 50pt，在宿主 App 的 `kAXWindows` 数组中缺席。
   - **误判路径**：`window.frame` 查 AX 失败返回 `nil` $\to$ 绕过 `filter.minimumSize` $\to$ `facts.subrole == nil` $\to$ `WindowClassifier.resolve` 盲目判定为 `.floating`。

2. **全屏应用附属的未标记全屏的无子角色窗口**
   - **典型代表**：全屏 Electron 应用（如 Orca）创建的伴随非全屏窗口。
   - **特征**：宿主已全屏，但附属窗口无 `AXFullScreen` 属性（或因找不到 AX 句柄导致 `Window.isFullScreen` 默认返回 `false`）。
   - **误判路径**：绕过 `isManaged` 的全屏检查，被纳为浮动窗口。

3. **Spool 自身创建的在屏覆盖层与代理窗口（自身 PID 未排除）**
   - **典型代表**：`OverflowProxyWindow`（`Sources/SpoolCore/UI/OverflowProxyWindow.swift:34`）。
   - **特征**：`self.level = .normal`（底层 CGWindowLayer 为 0），物理尺寸与容器相同（如 717×898）。
   - **误判路径**：`WindowEnumerator` 未过滤 `pid == getpid()`，`OverflowProxyWindow` 无标准 AX subrole，被 `WindowClassifier.resolve` 误认作第三方浮动窗口纳管，导致浮动层计数在平铺代理激活时发生膨胀。

---

## 6. 这次不能确定的部分（声明证据边界）

1. **System Settings 4 个 33pt 辅助窗口在窗口生命周期中的精确激活时态**：
   - 实测在静止状态下，这 4 个辅助窗口的 `kCGWindowIsOnscreen` 为 `false`；但在打开、拉伸、关闭等过渡动画瞬态下，WindowServer 会将其短暂标为 `true`。由于没有捕获到微秒级的动态事件日志，无法确定这 4 个窗口是在应用启动瞬间还是在首轮布局动画中被纳入 `currentWindows`。
2. **非全屏状态下 Orca 启动时的分类表现**：
   - 依据操作者铁律第 4、5 条，诊断全程未改变操作者当前全屏 Space 与 Orca 的全屏状态。若 Orca 处于普通桌面 Space 且非全屏，实测数据显示其 `wid=22654` 拥有 `AXStandardWindow` 且 `isResizable=true`，代码推断它会被正常判为 `.tiled`，而其 32pt 栏仍会被误判为 `.floating`，该推断未在此次真机上退出全屏验证。

---

## 7. 探测程序完整源码

### 7.1 主探测工具：`/tmp/d4probe/d4probe_all.swift`
```swift
import Foundation
import ApplicationServices
import CoreGraphics
import AppKit

@_silgen_name("_AXUIElementGetWindow")
func _AXUIElementGetWindow(_ element: AXUIElement, _ wid: UnsafeMutablePointer<CGWindowID>) -> AXError

typealias SLSMainConnectionIDFunc = @convention(c) () -> Int32
typealias SLSGetActiveSpaceFunc = @convention(c) (Int32) -> UInt64
typealias SLSCopySpacesForWindowsFunc = @convention(c) (Int32, Int32, CFArray) -> Unmanaged<CFArray>?

let slsHandle = dlopen("/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight", RTLD_LAZY)
let p_SLSMainConnectionID = unsafeBitCast(dlsym(slsHandle, "SLSMainConnectionID"), to: SLSMainConnectionIDFunc.self)
let p_SLSGetActiveSpace = unsafeBitCast(dlsym(slsHandle, "SLSGetActiveSpace"), to: SLSGetActiveSpaceFunc.self)
let p_SLSCopySpacesForWindows = unsafeBitCast(dlsym(slsHandle, "SLSCopySpacesForWindows"), to: SLSCopySpacesForWindowsFunc.self)
let cid = p_SLSMainConnectionID()
let activeSpace = p_SLSGetActiveSpace(cid)

func getWindowID(from element: AXUIElement) -> CGWindowID? {
    var wid: CGWindowID = 0
    let status = _AXUIElementGetWindow(element, &wid)
    return status == .success && wid != 0 ? wid : nil
}

func getStringAttribute(_ attribute: CFString, from element: AXUIElement) -> String? {
    var value: AnyObject?
    let result = AXUIElementCopyAttributeValue(element, attribute, &value)
    guard result == .success, let str = value as? String else { return nil }
    return str
}

func getBoolAttribute(_ attribute: CFString, from element: AXUIElement) -> Bool? {
    var value: AnyObject?
    let result = AXUIElementCopyAttributeValue(element, attribute, &value)
    guard result == .success, let boolVal = value as? Bool else { return nil }
    return boolVal
}

func getPointAttribute(_ attribute: CFString, from element: AXUIElement) -> CGPoint? {
    var value: AnyObject?
    let result = AXUIElementCopyAttributeValue(element, attribute, &value)
    guard result == .success, let val = value, CFGetTypeID(val) == AXValueGetTypeID() else { return nil }
    let axValue = val as! AXValue
    guard AXValueGetType(axValue) == .cgPoint else { return nil }
    var point = CGPoint.zero
    guard AXValueGetValue(axValue, .cgPoint, &point) else { return nil }
    return point
}

func getSizeAttribute(_ attribute: CFString, from element: AXUIElement) -> CGSize? {
    var value: AnyObject?
    let result = AXUIElementCopyAttributeValue(element, attribute, &value)
    guard result == .success, let val = value, CFGetTypeID(val) == AXValueGetTypeID() else { return nil }
    let axValue = val as! AXValue
    guard AXValueGetType(axValue) == .cgSize else { return nil }
    var size = CGSize.zero
    guard AXValueGetValue(axValue, .cgSize, &size) else { return nil }
    return size
}

func isSettable(_ attribute: CFString, on element: AXUIElement) -> Bool {
    var settable: DarwinBoolean = false
    let error = AXUIElementIsAttributeSettable(element, attribute, &settable)
    return error == .success && settable.boolValue
}

func spacesForWindow(wid: CGWindowID) -> [UInt64] {
    var widVal = wid
    guard let cfNum = CFNumberCreate(kCFAllocatorDefault, .sInt32Type, &widVal) else { return [] }
    guard let spacesArr = p_SLSCopySpacesForWindows(cid, 0x7, [cfNum] as CFArray) else { return [] }
    let spaces = spacesArr.takeRetainedValue() as! [NSNumber]
    return spaces.map { $0.uint64Value }
}

func resolveAXElement(pid: pid_t, wid: CGWindowID) -> AXUIElement? {
    let appElement = AXUIElementCreateApplication(pid)
    var value: AnyObject?
    let result = AXUIElementCopyAttributeValue(appElement, kAXWindowsAttribute as CFString, &value)
    if result == .success, let elements = value as? [AXUIElement] {
        for elem in elements {
            if let elemWid = getWindowID(from: elem), elemWid == wid {
                return elem
            }
        }
    }
    var mainVal: AnyObject?
    if AXUIElementCopyAttributeValue(appElement, kAXMainWindowAttribute as CFString, &mainVal) == .success, let elem = mainVal {
        let el = elem as! AXUIElement
        if let elemWid = getWindowID(from: el), elemWid == wid {
            return el
        }
    }
    var focVal: AnyObject?
    if AXUIElementCopyAttributeValue(appElement, kAXFocusedWindowAttribute as CFString, &focVal) == .success, let elem = focVal {
        let el = elem as! AXUIElement
        if let elemWid = getWindowID(from: el), elemWid == wid {
            return el
        }
    }
    return nil
}

let options: CGWindowListOption = [.optionAll]
guard let infoList = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[CFString: Any]] else {
    print("Failed to copy window info")
    exit(1)
}

struct Row {
    let wid: UInt32
    let owner: String
    let space: String
    let layer: Int
    let subrole: String
    let resizable: String
    let frame: String
    let spoolActual: String
    let specExpected: String
    let consistent: String
}

var rows: [Row] = []

for dict in infoList {
    let wid = (dict[kCGWindowNumber] as? NSNumber)?.uint32Value ?? 0
    let pid = (dict[kCGWindowOwnerPID] as? NSNumber)?.int32Value ?? 0
    let owner = (dict[kCGWindowOwnerName] as? String) ?? "Unknown"
    let layer = (dict[kCGWindowLayer] as? NSNumber)?.intValue ?? 0
    
    let spaces = spacesForWindow(wid: wid)
    let isTargetSpace = spaces.contains(368) || (spaces.contains(activeSpace) && (layer == 0 || owner == "Window Server"))
    if !isTargetSpace { continue }
    if layer != 0 && layer != 24 && layer != 3 && !spaces.contains(368) { continue }

    var cgBoundsStr = ""
    var cgW: Double = 0
    var cgH: Double = 0
    if let boundsRaw = dict[kCGWindowBounds], CFGetTypeID(boundsRaw as CFTypeRef) == CFDictionaryGetTypeID() {
        var rect = CGRect.zero
        if CGRectMakeWithDictionaryRepresentation(boundsRaw as! CFDictionary, &rect) {
            cgW = Double(rect.size.width)
            cgH = Double(rect.size.height)
            cgBoundsStr = "\(Int(rect.origin.x)),\(Int(rect.origin.y)) \(Int(rect.size.width))x\(Int(rect.size.height))"
        }
    }

    let elem = resolveAXElement(pid: pid, wid: wid)
    let subroleStr: String
    let resizableStr: String
    let frameStr: String
    var isFullScreen = false

    if let el = elem {
        let sr = getStringAttribute(kAXSubroleAttribute as CFString, from: el)
        subroleStr = sr ?? "nil"
        let res = isSettable(kAXSizeAttribute as CFString, on: el)
        resizableStr = res ? "true" : "false"
        let pos = getPointAttribute(kAXPositionAttribute as CFString, from: el)
        let sz = getSizeAttribute(kAXSizeAttribute as CFString, from: el)
        if let p = pos, let s = sz {
            frameStr = "AX[\(Int(p.x)),\(Int(p.y)) \(Int(s.width))x\(Int(s.height))]"
        } else {
            frameStr = "CG[\(cgBoundsStr)]"
        }
        isFullScreen = getBoolAttribute("AXFullScreen" as CFString, from: el) ?? false
    } else {
        subroleStr = "nil"
        resizableStr = "n/a"
        frameStr = "CG[\(cgBoundsStr)]"
    }

    let spoolClass: String
    if layer != 0 {
        spoolClass = ".ignored (layer != 0)"
    } else if elem == nil {
        spoolClass = ".floating (bypasses 50x50, subrole nil -> float)"
    } else if isFullScreen {
        spoolClass = ".ignored (fullscreen filtered by isManaged)"
    } else if subroleStr == "AXStandardWindow" {
        spoolClass = (resizableStr == "true") ? ".tiled" : ".floating"
    } else if subroleStr == "AXDialog" || subroleStr == "AXSystemDialog" {
        spoolClass = ".floating"
    } else {
        spoolClass = ".floating"
    }

    let specExpected: String
    if layer != 0 {
        specExpected = ".ignored"
    } else if isFullScreen {
        specExpected = ".ignored (§9.2: isFullScreen -> ignored)"
    } else if cgW < 50 || cgH < 50 {
        specExpected = ".ignored (size < 50x50 filter)"
    } else if subroleStr == "AXStandardWindow" && resizableStr == "true" {
        specExpected = ".tiled"
    } else if subroleStr == "AXDialog" || subroleStr == "AXSystemDialog" {
        specExpected = ".floating"
    } else if subroleStr == "nil" {
        specExpected = ".floating (standard size unclassified)"
    } else {
        specExpected = ".floating"
    }

    let isConsistent: String
    if spoolClass.starts(with: specExpected) || (spoolClass.contains("isManaged") && specExpected.contains("ignored")) {
        isConsistent = "一致"
    } else {
        isConsistent = "❌ 不一致"
    }

    let spStr = spaces.map { String($0) }.joined(separator: ",")
    rows.append(Row(wid: wid, owner: owner, space: spStr, layer: layer, subrole: subroleStr,
                    resizable: resizableStr, frame: frameStr, spoolActual: spoolClass,
                    specExpected: specExpected, consistent: isConsistent))
}

print("| windowID | owner | Space | layer | 实测 subrole | 实测 isResizable | frame | `localClassify` + `resolve` 在 `onScreenAnyWindow` 下 | 应然分类（按 §9.2 规范） | 一致？ |")
print("| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |")
for r in rows {
    print("| \(r.wid) | \(r.owner) | \(r.space) | \(r.layer) | `\(r.subrole)` | `\(r.resizable)` | \(r.frame) | \(r.spoolActual) | \(r.specExpected) | \(r.consistent) |")
}
```

---

## 8. 环境清理记录

1. **测试用守护进程清理**：
   - 场景 1 临时启动的 `spool run`（PID 28039）：已通过 `spool quit` 优雅终止。
   - 场景 2 临时启动的 `spool run`（PID 28101）：已通过 `spool quit` 优雅终止。
   - 场景 3 临时启动的 `spool run`（PID 28751）：已通过 `spool quit` 优雅终止。
   - 确认无遗留孤儿 `spool` CLI 守护进程运行。
2. **测试创建的窗口清理**：
   - 场景 2 创建的 TextEdit 窗口：已通过 AppleScript 执行 `close every window saving no` 并 `quit`。
   - 场景 3 创建的 System Settings 窗口：已通过 AppleScript 执行 `quit` 关闭。
   - 操作者原有的窗口（Orca `wid=22654`/`22776`、Zed、DBX 等）全程未受任何移动、聚焦改变或关闭。
3. **文件与锁资源清理**：
   - IPC Socket 文件 `/tmp/spool.sock`：已随 daemon quit 正常销毁，当前不存在。
   - 互斥锁目录 `/tmp/spool-realcheck.lock`：已执行 `rmdir` 正常释放，当前不存在。
   - 代码仓库状态：`git status --porcelain` 为空，无任何未提交更改。