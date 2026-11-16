# macOS 窗口无动画移动与缩放：能力验证与实现建议

> 面向 Spool 的研究文档。目标是让**其他应用的窗口**在 AX 跨进程写入后立即到达目标 frame，而不是出现可见的平滑动画。
>
> 当前实现位于 `Sources/SpoolOS/WindowManager/SystemWindowWriter.swift` 与 `Sources/SpoolOS/OS/AccessibilityBridge.swift`：通过 AX 写入 position/size，配合多步写入、readback 和重试。仓库现有私有 API 使用集中在 `Sources/SpoolOS/OS/SkyLightBridge.swift`（Space/窗口查询、排序、尺寸约束）以及 `AccessibilityBridge._AXUIElementGetWindow`。

## 结论先行

1. **首选方案是 AX 写入，加上作用域内的 `AXEnhancedUserInterface` 处理。** 在移动/缩放开始前读取目标应用的 `AXEnhancedUserInterface`；若为 true，临时设为 false，完成 frame 写入和 readback 后再恢复。这是 Rectangle、Hammerspoon、Amethyst、yabai 等实现共同采用的方向，不需要关闭 SIP。
2. **多步写入和 readback 仍然必要。** 推荐继续保留 Spool 现有的 position/size 多步协议、容差和异步应用重试。`AXEnhancedUserInterface` 只能消除一类系统/应用侧动画，不能保证所有应用都同步完成几何变更。
3. **不要依赖 `NSAnimationContext` 控制其他应用的窗口。** 它只影响调用进程自己的 AppKit 动画，无法接管目标应用或 WindowServer 对 AX 写入的处理。
4. **私有 SLS 移动 API 不是当前 Spool 的可直接用方案。** `SLSMoveWindow`、`SLSMoveWindowWithGroup` 等符号在 macOS 27 上存在，但普通进程对**其他应用**的窗口调用时可能返回 `0` 却完全不动；拿到 owner connection ID 也不解决问题。yabai 能工作的调用位于 Dock 注入的 scripting addition（SA）上下文。
5. **`_AXUIElementSetWindowFrame` 在 macOS 27 上不存在。** SDK `.tbd` 和 ApplicationServices 运行时都没有该符号，不能把它当作简化 AX 写入的备用路径。
6. **SLS/CGS transform 只适合代理窗口或自有窗口。** 本次对外部窗口调用 `SLSSetWindowTransform` 返回成功，但 transform 和 bounds 都没有变化。transform 也不等同于提交真实窗口 frame。
7. **`AXEnhancedUserInterface` 的 setter 返回值不可信。** 在 Chrome 157 上，写入 true/false 后 readback 确实发生变化，但 setter 返回 `kAXErrorNotImplemented (-25208)`。因此必须通过 readback 判断是否生效和是否成功恢复。

### 一句话建议

**当前 daemon 应继续走 AX 路径：作用域保护 `AXEnhancedUserInterface`，保留确定性的多步 frame 写入和 readback；不要把 SLS 移动/transform 当作普通进程可用的“无动画后门”。只有未来明确引入特权 helper/SA 时，才重新评估 SLS。**

### 验证环境

- macOS 27.0.1，arm64。
- SIP 已启用，Accessibility 权限已授权。
- 使用普通 Swift 探针进程，不是 Dock 注入的 scripting addition。
- 测试对象包括普通 AppKit 窗口，以及正在运行的 Chrome 157 进程。

## 1. 当前 Spool 实现

### `Sources/SpoolOS/WindowManager/SystemWindowWriter.swift`

- `place(_:at:clamping:)` 先解析 AX element，并在需要时通过 `desktop.limits(of:)` 夹取目标尺寸。
- 快路径 `runProtocol` 依次写入 **position、size、position**，随后执行 `waitForReadback`，默认等待 50 ms。
- 快路径未收敛时进入慢路径：最多两次 `runSettledProtocol`，每次在 position 和 size 之间等待 0.2 秒，再读回最多 0.2 秒。
- readback 同时检查 origin 和 size，分别使用 `WindowWriteTolerance.origin` 与 `WindowWriteTolerance.size`。
- `raise`、`activate`、`minimize` 是独立的 AX 操作。

### `Sources/SpoolOS/OS/AccessibilityBridge.swift`

- `setPointAttribute` 和 `setSizeAttribute` 使用 `AXValueCreate` 创建 `CGPoint`/`CGSize`，再调用 `AXUIElementSetAttributeValue`。
- 还暴露私有 `_AXUIElementGetWindow`，用于 AX element 到 `CGWindowID` 的映射。

### `Sources/SpoolOS/OS/SkyLightBridge.swift`

- 当前使用的私有 SLS 能力主要是 Space 与显示器查询、窗口 Space 映射、窗口排序，以及通过 `SLSWindowQuery*` 和 `SLSWindowIteratorGetConstraints` 读取尺寸约束。
- 目前没有通过 SLS 移动或缩放窗口。

### 影响

Spool 能否“瞬间摆放”窗口，当前完全取决于目标应用如何处理 AX 几何写入。只要应用或系统进入 enhanced UI、异步布局、动画或写入合并模式，即使 Spool 完成多步写入，也可能出现可见动画或中间状态。

## 2. AX 路径

### 2.1 `AXUIElementSetAttributeValue`

- `AXUIElementSetAttributeValue` 是公开 Accessibility API，用来修改 `AXUIElement` 的属性。
- 窗口位置和尺寸使用 `kAXPositionAttribute` 与 `kAXSizeAttribute`，值分别包装为 `AXValue` 类型的 `CGPoint` 和 `CGSize`。
- Apple 的 API 契约没有规定 AX frame 写入是否会被目标应用动画化。实际表现取决于目标应用和无障碍状态，尤其是 `AXEnhancedUserInterface`。
- 因此，“无动画摆放”不是一个单独的公开开关，而是 **AX 写入协议 + enhanced UI 处理 + readback 收敛** 的组合。

### 2.2 `AXEnhancedUserInterface`

`AXEnhancedUserInterface` 是应用级、未文档化但被广泛使用的 accessibility 属性。C/Objective-C 中通常通过字符串 `"AXEnhancedUserInterface"` 或 `CFSTR("AXEnhancedUserInterface")` 访问。

启用后，AX 驱动的移动/缩放可能表现出：

- 窗口平滑移动或缩放；
- 应用响应变慢；
- position 与 size 写入互相覆盖；
- 最终 frame 不准确，需要重试；
- Chromium/Electron、Firefox、Keyboard Viewer、部分辅助功能工具与第三方应用触发后出现异常。

仓库中记录的主要外部证据：

- Chromium Issue 40865608：切换 `AXEnhancedUserInterface` 会造成卡顿、动画和窗口管理异常。
- Mozilla Bug 1664992：enhanced UI 会导致窗口管理器移动变慢或落点错误。
- Rectangle PR #285 与 Issue #1065：Rectangle 在操作期间暂时关闭 enhanced UI，以避免错误的动画和尺寸行为。
- Hammerspoon #3224、#2794、#3035：Keyboard Viewer、Chrome、Firefox 等场景下的 enhanced UI 动画/错误落点及恢复时机问题。

### 2.3 macOS 27 实测结果

在 Chrome 157 上：

- 读取 `AXEnhancedUserInterface` 成功。
- 写入 true 后，下一次读取为 true。
- 写入 false 后，下一次读取为 false。
- 两次 setter 都返回 `kAXErrorNotImplemented (-25208)`。

在独立 AppKit 测试窗口上：

- 属性可读，`AXUIElementIsAttributeSettable` 也报告可写。
- 实际写入不生效。

结论：

- 该属性只能尽力而为，不同应用支持程度不同。
- **不能依据 setter 返回值判断是否成功。**
- 必须在修改前后立即 readback，并比较实际值。
- 恢复原值时也应 readback，避免永久改变目标应用的 accessibility 状态。

### 2.4 推荐保护模式

对目标应用的 AX application element 执行以下流程：

1. 读取原始 `AXEnhancedUserInterface`。
2. 若原值为 true，尝试设为 false，并通过 readback 确认。
3. 执行 position/size 多步写入。
4. 等待 frame readback 收敛。
5. 在 `defer` 等所有退出路径中恢复原值。
6. 恢复后再次 readback 检查。
7. 对同一应用串行化这些操作，避免多个工具交错修改。

需要特别处理：

- readback 失败时是否继续 frame 写入；
- 原始值不可读时是否跳过保护；
- 多个窗口共享同一个应用 element 时的并发；
- 异步应用在恢复 enhanced UI 之前是否已经完成布局。

### 2.5 写入顺序

macOS 和目标应用可能根据当前屏幕边界、目标显示器或尺寸约束拒绝/修正某一轴，因此单次写入 position+size 往往不够。

- **Yabai**：在 `AX_ENHANCED_UI_WORKAROUND` 内执行 **size → position → size**。原因是窗口在屏幕边界处可能需要先调整尺寸才能移动，移动后又需要再次调整尺寸。
- **Hammerspoon**：`hs.window:_setFrame` 同样使用三步 size → position → size，并在操作期间处理 enhanced UI。
- **Spool**：当前使用 position → size → position → size，加 readback 与异步重试。它比 yabai/Hammerspoon 多一步，但能覆盖 macOS 27 上尺寸写入导致 origin 回退的情况。

建议：

- 不直接照搬 yabai/Hammerspoon 的顺序，而是在 enhanced UI guard 下按应用实测。
- 保留现有的异步重试和 readback。
- 仅在快路径未收敛时支付慢路径延迟，避免所有窗口都承担固定 sleep。

## 3. 私有 API 能力验证

### 3.1 符号存在不等于可执行

在 macOS 27 上，以下 SkyLight 符号都能通过 `dlsym` 解析：

- `SLSMainConnectionID`
- `SLSMoveWindow`
- `SLSMoveWindowWithGroup`
- `SLSReassociateWindowsSpacesByGeometry`
- `SLSSetWindowTransform`
- `SLSGetWindowTransform`
- `SLSTransactionCreate`
- `SLSTransactionSetWindowTransform`
- `SLSTransactionCommit`

但符号存在不代表跨进程调用有权限，也不代表返回成功时窗口真的移动。

### 3.2 实测结果

| 场景 | 调用结果 | 窗口结果 | 结论 |
|---|---|---|---|
| 窗口所属进程移动自己的 `NSWindow` | `SLSMoveWindow` 返回 `0` | 窗口移动 | 签名和基本调用方式正确，但需要所属 WindowServer 上下文 |
| 其他进程使用 main CID 调用 `SLSMoveWindow` | 返回 `0` | CG/AX bounds 均不变 | 成功返回码是假阳性 |
| 其他进程使用 main CID 调用 `SLSMoveWindowWithGroup` | 返回 `0` | 不变 | 同上 |
| 通过 `SLSGetWindowOwner` 取得 owner CID，再调用 `SLSMoveWindow` | 返回 `0x10000003` | 不变 | owner CID 不等于拥有该窗口的 WindowServer 上下文 |
| 使用 owner CID 调用 `SLSMoveWindowWithGroup` | 返回 `0` | 不变 | 仍是假阳性 |
| 对外部窗口调用 `SLSSetWindowTransform` | 返回 `0` | transform 与 bounds 均不变 | 不能直接修改外部窗口的视觉位置 |
| 对外部窗口尝试事务式 transform | 没有产生可见变化 | 不变 | transaction 不是普通进程直接操控外部窗口的捷径 |
| 调用 `SLSReassociateWindowsSpacesByGeometry` | 观察到返回值等于 main CID | 不会单独移动窗口 | 返回值不能当作可靠的 `CGError` 状态使用 |

`SLSReassociateWindowsSpacesByGeometry` 在 yabai 的 `do_window_move` 中用于移动后的 Space 几何重关联，但它本身不是移动操作。yabai 也忽略该调用的返回值。

### 3.3 `_AXUIElementSetWindowFrame`

验证结果：

- macOS 27 SDK 的 ApplicationServices/HIServices `.tbd` 中没有 `_AXUIElementSetWindowFrame`。
- ApplicationServices 运行时 `dlsym` 返回 null。
- `_AXUIElementGetWindow` 仍然存在。

因此：

- 不存在可直接使用的单次私有 AX frame setter。
- 不要把网络资料中的历史名称当作当前系统能力。
- 如果未来其他 macOS 版本重新导出该符号，也必须经过 `dlsym` 探测、签名验证和几何 readback。

### 3.4 Transform 与 transaction

`SLSSetWindowTransform`、`SLSGetWindowTransform`、`SLSTransactionSetWindowTransform` 的真实用途与 yabai 的代理窗口动画有关：

- yabai 先捕获目标窗口图像。
- 它创建自己的 SLS proxy window。
- 它通过单独的 animation connection，对 proxy window 应用 transform。
- 动画结束后再提交真实窗口 frame，并切换 proxy 与真实窗口的可见性。

这条路径不是“直接修改任意外部窗口 frame”，也不能自动消除 AX 写入动画。

### 3.5 权限模型结论

移动其他应用窗口的 SLS 路径，在当前实测中只有在类似 yabai SA 的注入/特权上下文中才有效。普通 Spool daemon：

- 可以继续使用 SLS 读取空间和约束；
- 不应使用 SLS 移动或 transform 其他应用的窗口；
- 即使 API 返回 `0`，也必须以 CG/AX 实际几何作为成功依据。

## 4. 其他 macOS 窗口管理器

### 4.1 Yabai

- 主布局路径使用 AX `size → position → size`。
- 操作由 `AX_ENHANCED_UI_WORKAROUND` 包裹。
- 当前宏定义位于 `src/misc/helpers.h`：读取应用级属性；原值为 true 时写入 false；执行操作；恢复 true；忽略 setter 返回值。
- 动画路径使用截图、proxy window、`SLSTransactionSetWindowTransform` 和单独的 animation connection。
- `SLSMoveWindowWithGroup` 与 `SLSReassociateWindowsSpacesByGeometry` 位于 Dock 注入的 `payload.m`。
- Issue #148 详细讨论了代理动画与真实 frame 同步的困难。

来源：

- https://github.com/asmvik/yabai
- https://github.com/asmvik/yabai/blob/master/src/window_manager.c
- https://github.com/asmvik/yabai/blob/master/src/osax/payload.m
- https://github.com/asmvik/yabai/blob/master/src/misc/helpers.h
- https://github.com/asmvik/yabai/issues/148

### 4.2 AeroSpace

- 窗口控制主要使用公开 AX API。
- 私有 API 基本局限于 `_AXUIElementGetWindow`，用于取得 CGWindowID。
- frame 设置通过 `MacWindow.setAxFrame` / `MacApp.setAxFrame` 走 AX。
- 代码中定义了可写 `enhancedUserInterfaceAttr`，说明需要时可操作该属性。
- AeroSpace 的 workspace 是虚拟工作区模型，不等同于 Mission Control Space 动画。

来源：

- https://github.com/nikitabobko/AeroSpace
- https://github.com/nikitabobko/AeroSpace/blob/main/Sources/AppBundle/tree/MacWindow.swift
- https://github.com/nikitabobko/AeroSpace/blob/main/Sources/AppBundle/util/accessibility.swift

### 4.3 Amethyst

- 使用 Silica 的 `SIWindow`/`AXWindow` 抽象和应用层 frame 阈值逻辑。
- PR #1276 明确处理 `AXEnhancedUserInterface`：
  - 需要时在移动前关闭；
  - 属性设置在应用 element，而不是窗口 element；
  - 对重排进行串行化，避免交错写入。
- 这是 AX 窗口管理器处理 enhanced UI 干扰的重要实现参考。

来源：

- https://github.com/ianyh/Amethyst
- https://github.com/ianyh/Amethyst/pull/1276

### 4.4 Rectangle

- 正常使用公开 AX API，不要求关闭 SIP。
- 操作前按需关闭 `AXEnhancedUserInterface`，完成后恢复。
- PR #285 说明 enhanced UI 会导致错误的 resize 动画或落点。
- Issue #1065 解释了为什么 Rectangle 必须处理该属性。

来源：

- https://github.com/rxhanson/Rectangle
- https://github.com/rxhanson/Rectangle/pull/285
- https://github.com/rxhanson/Rectangle/issues/1065

### 4.5 Hammerspoon

- `hs.window:_setFrame` 使用 size → position → size，并在操作期间处理 enhanced UI。
- 当 `hs.window.animationDuration > 0` 时，Hammerspoon 自己在 Lua 侧逐步调用 frame 写入；设为 0 只表示不做 Hammerspoon 侧插值，不保证目标应用完全无动画。
- #3224、#2794、#3035 记录了 Chrome、Firefox、Keyboard Viewer 等场景下的 enhanced UI 干扰和恢复时机问题。

来源：

- https://github.com/Hammerspoon/hammerspoon
- https://github.com/Hammerspoon/hammerspoon/blob/master/extensions/window/libwindow.m
- https://github.com/Hammerspoon/hammerspoon/blob/master/extensions/window/window.lua

### 4.6 Phoenix

轻量级 AX/脚本化窗口管理器，历史上也受 AX 和 enhanced UI 行为影响。它的价值主要是旁证：无动画移动仍然依赖正确的 AX 写入与 readback，而不是某个公开的“禁用动画”参数。

来源：

- https://github.com/kasper/phoenix
- https://github.com/kasper/phoenix

## 5. 方案评估

| 方案 | 对“无动画”的作用 | 优点 | 风险 | 对 Spool 的适配度 |
|---|---|---|---|---|
| 作用域内关闭/恢复 `AXEnhancedUserInterface` | 可消除一部分应用/系统的 AX 动画和写入合并 | 有成熟项目先例；不需要关闭 SIP | 未文档化；setter 返回值不可信；不同应用支持不同；必须正确恢复 | **最高，首选** |
| 优化 AX 写入顺序 + 严格 readback | 减少中间状态和错误落点 | 使用公开 AX；与 Spool 现有架构兼容 | 跨屏、边界夹取、异步应用仍需逐项验证 | **高，保留并评估** |
| AX 写入串行化 | 避免同一应用多个窗口交错写入 | 修正底层竞态 | 需要按应用/窗口设计锁 | **中** |
| `SLSMoveWindowWithGroup` + Space 重关联 | 直接由 WindowServer 移动窗口 | yabai SA 证明在特权上下文可行 | 普通进程返回成功也可能是空操作（no-op）；仅移动 origin；需要 SA | **无 SA 时不可用** |
| SLS/CGS transform 或 proxy 动画 | 可制造视觉变换 | 适合代理动画 | 不提交真实 frame；容易失步；复杂 | **低，不适合当前目标** |
| `_AXUIElementSetWindowFrame` | 潜在的单次 frame 写入 | 若存在可减少调用次数 | macOS 27 不存在 | **不可用** |
| `NSAnimationContext` | 对其他应用无效 | 无 | 只影响本进程 AppKit 动画 | **不适用** |
| 依赖 Reduce Motion 等全局设置 | 可能改变部分系统动画 | 无需代码 | 不是 Spool 可控的产品方案 | **不适用** |

## 6. 建议实施计划

### 第一步：加入作用域化的 enhanced UI guard

在 `AccessibilityBridge` 或 `SystemWindowWriter` 中增加：

- 按 pid 创建/缓存应用的 AX element；
- 读取 `AXEnhancedUserInterface`；
- 在需要时写入 false；
- 使用 readback 判断写入是否生效；
- 在 `defer` 中恢复原值；
- 恢复后再次 readback；
- 同一应用的 frame 操作与属性切换串行化。

建议把 setter 返回值仅作为诊断信息，不决定控制流。原因是 Chrome 实测出现“写入生效但返回 `kAXErrorNotImplemented`”。

### 第二步：把 guard 放到正确的范围

推荐包住整个 `place` 关键区，而不只是单次 `AXUIElementSetAttributeValue` 调用：

```text
read original enhanced UI
if true:
    set false
    verify readback
run position/size protocol
wait for frame convergence
restore original enhanced UI
verify restoration
```

这样 position/size 的多步写入不会在 enhanced UI 状态来回切换时交错。

### 第三步：实测写入顺序

在有 guard 的前提下，对以下顺序做 A/B 验收：

- 当前：position → size → position → size
- Yabai/Hammerspoon 风格：size → position → size

比较：

- 首次 frame 收敛时间；
- 是否出现中间动画；
- 最终 origin/size 误差；
- 跨显示器移动；
- 靠近屏幕边界时的夹取行为；
- Zed 一类异步应用的慢路径触发率。

### 第四步：建立应用测试矩阵

至少覆盖：

- Finder；
- Terminal；
- Safari；
- Chrome；
- VS Code/Electron；
- Firefox；
- 有最小/最大尺寸约束的应用；
- 有异步 resize 行为的应用，例如 Zed；
- 多显示器、跨 Space、靠近屏幕边缘的窗口；
- 开启 VoiceOver/辅助功能后再次验证。

每项至少记录：

- enhanced UI 原值；
- 是否接受 false 写入；
- setter 返回值；
- readback 值；
- frame 是否收敛；
- 是否观察到动画；
- 恢复是否成功。

### 第五步：不要采用私有移动 API

当前 daemon 不应引入：

- `SLSMoveWindowWithGroup` 作为普通窗口移动路径；
- `SLSSetWindowTransform` 作为真实 frame 提交；
- `_AXUIElementSetWindowFrame`。

只有未来明确引入 privileged helper/SA，并且接受版本兼容、签名、SIP 和分发成本后，才重新评估这些路径。

## 7. 风险与待确认项

- **setter 返回值不可信**：必须以 readback 为准。
- **应用支持差异**：Chrome 接受变更，简单 AppKit 窗口不接受；不能假设所有应用相同。
- **恢复时机**：恢复过早可能重新触发应用动画，恢复过晚可能影响辅助功能。
- **并发**：多个窗口共享同一应用 element，必须避免交错切换。
- **读写竞态**：应用可能在 Spool readback 后再次改变 frame。
- **私有 API 假阳性**：`SLSMoveWindow*` 可能返回 `0` 但窗口不动；未来所有私有调用都必须通过实际几何验证。
- **平台漂移**：macOS 可能保留符号但改变签名、权限或行为。
- **视觉无动画尚未全应用证明**：本次验证确认了 API 能力、权限边界、返回值陷阱和 Chrome 上的属性 readback 行为；没有证明所有应用都能完全消除动画。

## 8. 验证记录

### 2026-11-13：外部窗口 SLS 能力

- 环境：macOS 27.0.1，arm64；SIP 已启用；Accessibility 已授权。
- 独立 AppKit 目标进程 + 独立探针进程。
- 外部窗口通过 main CID 调用 `SLSMoveWindow` / `SLSMoveWindowWithGroup`：返回 `0`，bounds 不变。
- 通过 owner CID 调用：返回 `0x10000003` 或 `0`，bounds 不变。
- 外部窗口 transform：返回 `0`，transform/bounds 不变。
- 自有窗口调用 `SLSMoveWindow`：返回 `0`，窗口实际移动。

### 2026-11-13：`_AXUIElementSetWindowFrame`

- SDK tbd：不存在。
- ApplicationServices 运行时：`dlsym` 不存在。
- `_AXUIElementGetWindow`：存在。

### 2026-11-13：`AXEnhancedUserInterface`

- Chrome 157：setter 返回 `-25208`，但 readback 可从 false 变为 true，再恢复 false。
- 独立 AppKit 窗口：报告 settable，但实际写入不生效。

## 参考资料

### Spool 本地

- `Sources/SpoolOS/WindowManager/SystemWindowWriter.swift`
- `Sources/SpoolOS/OS/AccessibilityBridge.swift`
- `Sources/SpoolOS/OS/WindowWriting.swift`
- `Sources/SpoolOS/OS/SkyLightBridge.swift`

### Apple / 平台

- `AXUIElementSetAttributeValue`
- `AXUIElementCreateApplication`
- `AXValueCreate`
- `kAXPositionAttribute`
- `kAXSizeAttribute`
- https://developer.apple.com/documentation/applicationservices

### 窗口管理器与 issue

- Yabai：https://github.com/asmvik/yabai
  - `src/window_manager.c`
  - `src/osax/payload.m`
  - `src/misc/helpers.h`
  - Issue #148：https://github.com/asmvik/yabai/issues/148
- AeroSpace：https://github.com/nikitabobko/AeroSpace
- Amethyst：https://github.com/ianyh/Amethyst
  - PR #1276：https://github.com/ianyh/Amethyst/pull/1276
- Rectangle：https://github.com/rxhanson/Rectangle
  - PR #285：https://github.com/rxhanson/Rectangle/pull/285
  - Issue #1065：https://github.com/rxhanson/Rectangle/issues/1065
- Hammerspoon：https://github.com/Hammerspoon/hammerspoon
  - `extensions/window/libwindow.m`
  - `extensions/window/window.lua`
  - Issue #3224：https://github.com/Hammerspoon/hammerspoon/issues/3224
  - Issue #2794：https://github.com/Hammerspoon/hammerspoon/issues/2794
  - Issue #3035：https://github.com/Hammerspoon/hammerspoon/issues/3035
- Phoenix：https://github.com/kasper/phoenix

### 浏览器 / 供应商 issue

- Chromium Issue 40865608：https://issuetracker.google.com/issues/40865608
- Mozilla Bug 1664992：https://bugzilla.mozilla.org/show_bug.cgi?id=1664992

### 其他技术参考

- DeepWiki yabai：https://deepwiki.com/asmvik/yabai
- Rift SLS 参考：https://deepwiki.com/acsandmann/rift/6.1-macos-window-server-apis
- `node-window-manager`：https://github.com/sentialx/node-window-manager
- NotificationNanny：https://github.com/chessper53/NotificationNanny
