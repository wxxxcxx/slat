# 替身红绿灯 + 模糊遮罩带：研究

> 分支：`wxxxcxx/standin-controls`（worktree of `main`）
> 日期：2026-11-24
> 范围：替身窗口（Snapshot Proxy）上的关闭 / 最小化 / 全屏控件与常驻模糊遮罩带；owner 追加「默认隐藏、鼠标移入才显示」。
> 方法：Apple SDK 头文件与 developer.apple.com（primary source）+ 仓库代码索引 + 一次性 Swift/AppKit 原型（macOS 27，本机实测）。

## 0. 结论速览

| 问题 | 结论 | 置信度 |
| --- | --- | --- |
| 四个红绿灯常量是什么 | `kAXCloseButtonAttribute` / `kAXMinimizeButtonAttribute` / `kAXZoomButtonAttribute` / `kAXFullScreenButtonAttribute` 都是 **window 的属性**，值是 button 元素；对元素执行 `kAXPressAction`。window 本身不暴露 `AXPress`。 | 高（SDK 头文件） |
| 如何探测「不支持」 | 属性读取返回 `kAXErrorAttributeUnsupported` / `kAXErrorNoValue`；press 返回 `kAXErrorActionUnsupported`；`kAXErrorNotImplemented` 表示整个进程没有可用 AX。还应检查值确实是 `AXUIElement`、其 action 列表含 `AXPress`、`AXEnabled != false`。 | 高 |
| 离屏停放的窗口还能按吗 | **能**。原型在 macOS 27 上把标准窗口停到 `(1469, -371)`（1470×956 屏，只有窗口左上角 1pt 在屏内，红绿灯完全在屏外）。在这个位置 `AXPress` 最小化成功；重新 park 到同一位置后 `AXPress` 全屏成功并产生真实 Space 切换；再次 park 后关闭也成功。 | 高（本机原型，自有 AppKit 进程） |
| 前台激活是前提吗 | Apple 没有文档化的 frontmost 前提；macOS 14+ 激活是「请求」。原型里应用始终是 active（`NSApp.deactivate()` 未生效），**inactive app 未测**。设计上先直接 press，失败再走既有 `activate`，不依赖强制激活。 | 中 |
| 哪些 app 不支持 | 无标准按钮的窗口（无标题栏、自定义标题栏、部分 panel/sheet、全屏-only app）会合法地缺属性；Electron `frame:false` 没有按钮，`titleBarStyle: hidden/hiddenInset` 保留。元素存在也不保证可 press。 | 高（头文件「Required for windows that have a close button」） |
| 全屏的真实影响 | 原生全屏把窗口移入**新的 Space**；原桌面 Space 保留；退出时回到原桌面 Space。公开 AX 通知里**没有** fullscreen 通知，只有 Created/Moved/Resized/Miniaturized/Deminiaturized。 | 高 |
| 对 Spool 模型的影响 | 全屏窗口 `is_layout_writable()` 为 false，现有 reconcile 会把它移出该 Space 的 Window Chain（`engine_host.rs:2671-2680`），替身由 `retain_presented` 撤销；退出全屏后成员对账会把它重新加入，若仍装不下再生成新替身。 | 高（代码） |
| 推荐全屏策略 | **先 reveal（把真实窗口按替身矩形 place + activate），再 press 绿色按钮**；关闭同理（保证保存 sheet 可见）；最小化直接按。失败/超时后由 reconcile 恢复代理态。 | 中（决策，原型支持可行性） |
| 控件画在哪 | **替身窗口内部**，不画在 T 层 overlay、不进 input shape。overlay 规格已明文规定 stand-in 永不进入 shape（`.scratch/overlay-composition/spec.md:74`），且替身窗口已经接收鼠标。 | 高 |
| 模糊带能否只用 NSVisualEffectView | **不够**。`.withinWindow` + `maskImage` 确实模糊了替身自己的截图，但材质太透，原截图的红黄绿仍可辨认（原型像素证据）。必须叠加**渐变 veil**（近簇处 α≈0.8）或改用「截图自身的模糊副本 + 渐变遮罩」。 | 高（原型） |
| 配置 | `standinControls = { enabled = true, blur = true }`；其余视觉值进 `spool-domain::presentation`。 | 推荐 |
| 原生红绿灯尺寸（macOS 27 实测） | 直径 **14pt**、中心间距 **23pt**、距窗口左上边缘 **9pt**（2x 截图量得）。 | 高（本机） |

## 1. AX 动作可行性

### 1.1 常量是属性，值是 button 元素

四个常量都在 `AXAttributeConstants.h` 中声明为 **window 元素**的属性：

| 常量 | 原始字符串 | 头文件语义 |
| --- | --- | --- |
| `kAXCloseButtonAttribute` | `AXCloseButton` | 「An AXUIElementRef of the window's close button element」 |
| `kAXMinimizeButtonAttribute` | `AXMinimizeButton` | 同上，最小化按钮 |
| `kAXZoomButtonAttribute` | `AXZoomButton` | 同上，缩放按钮 |
| `kAXFullScreenButtonAttribute` | `AXFullScreenButton` | 同上，全屏按钮 |

来源：[kAXCloseButtonAttribute](https://developer.apple.com/documentation/applicationservices/kaxclosebuttonattribute)、[kAXZoomButtonAttribute](https://developer.apple.com/documentation/applicationservices/kaxzoombuttonattribute)、[kAXFullScreenButtonAttribute](https://developer.apple.com/documentation/applicationservices/kaxfullscreenbuttonattribute)、SDK `AXAttributeConstants.h`。头文件明确说这些是「convenience attribute」，并且「Required for all window elements that have a close button」——**没有按钮的窗口合法地没有该属性**。

执行方式是：

```c
AXUIElementRef button = ...; // 从 window 的 kAX...ButtonAttribute 读到
AXUIElementPerformAction(button, kAXPressAction);
```

`kAXPressAction` 文档：「Simulate clicking the UIElement, such as a button」（[kAXPressAction](https://developer.apple.com/documentation/applicationservices/kaxpressaction)、`AXActionConstants.h`）。

**不要把 `AXZoomButton` 当成全屏**。macOS 27 上绿色按钮可能同时被暴露为 `AXFullScreenButton` 与 `AXZoomButton`，两者的 action 列表都含 `AXPress` / `AXZoomWindow` / `AXShowMenu`（见 §9 原型日志）；按 `AXZoomButton` 可能执行经典 zoom 而不是进入全屏。Spool 的全屏动作只读 `AXFullScreenButton`。

### 1.2 探测顺序与错误分类

`AXUIElementCopyAttributeValue` 的返回码（`AXError.h` / [AXUIElement.h](https://developer.apple.com/documentation/applicationservices/axuielement_h)）：

| 返回码 | 含义 | 对控件的解释 |
| --- | --- | --- |
| `kAXErrorSuccess` | 成功 | 仍要检查值类型是 `AXUIElement` |
| `kAXErrorNoValue` | 属性存在但当前无值 | 视为「此刻没有按钮」 |
| `kAXErrorAttributeUnsupported` | 该元素不支持此属性 | 该窗口/app 不提供此控件 |
| `kAXErrorActionUnsupported` | 元素存在但不支持该 action | 有按钮但不可按 |
| `kAXErrorNotImplemented` | 进程不支持 AX | 整个 app 不可控，禁用全部控件 |
| `kAXErrorInvalidUIElement` | 元素失效 | 重新获取 window/button |
| `kAXErrorCannotComplete` | 目标 app 忙 / 超时 | 可重试；不等于失败 |
| `kAXErrorAPIDisabled` | 没有 Accessibility 权限 | 呈现权限状态，禁用控件 |

推荐探测流程（每条都是一次 AX IPC）：

1. `AXUIElementCopyAttributeNames(window)` 一次，得到该 window 支持哪些按钮属性（可选优化）。
2. 对每个按钮属性 `AXUIElementCopyAttributeValue`，检查 `CFGetTypeID(value) == AXUIElementGetTypeID()`。
3. 对 button 元素 `AXUIElementCopyActionNames`，要求包含 `AXPress`。
4. 读 button 的 `AXEnabled`（默认 true）；false → 显示为禁用。
5. 需要 fallback 时用 `AXUIElementIsAttributeSettable`（`AXMinimized`、`AXFullScreen`）。

本仓库已有等价基础：`accessibility.rs:366-383` 的 `copy_attribute` 已把 `NoValue` / `AttributeUnsupported` 映射为 `Ok(None)`，`APIDisabled` 映射为权限错误；`accessibility.rs:275-278` 的 `perform_action` 已封装 `AXPress`。缺的是「button 元素 + action 列表 + enabled」这一层探测。

### 1.3 Press 的语义与超时

- AX 调用是同步 IPC；`kAXErrorCannotComplete` 的文档语义是「目标 app 在 action 回调里做模态处理导致超时」，**不一定代表动作失败**。既有的 `MESSAGING_TIMEOUT_SECONDS = 0.5`（`accessibility.rs:10`）应继续用于每次调用；不要在 pointer 回调里做 AX。
- `kAXErrorCannotComplete` 之后应通过**事实变化**（window 消失 / minimized / fullScreen / frame）判断动作是否真的发生，而不是只看返回码。这一点和仓库现有的「写入只报告请求已发出、结果由下一趟布局对账」原则一致（ADR-0014 §4）。

### 1.4 离屏停放窗口：原型实测

原型 `.scratch/standin-controls/prototype/standin_controls_probe.swift` 创建一个标准 `NSWindow`（`.titled/.closable/.miniaturizable/.resizable`，520×372），用 AX 把它 park 到屏幕外，再按按钮。

环境：macOS 27、单屏 1470×956、2x backing、Accessibility 已授权（`AXIsProcessTrusted() == true`）。完整日志见 `.scratch/standin-controls/prototype/ax.log`。

关键输出：

```text
AX AXCloseButton=<element enabled=true actionError=0 actions=["AXPress"]>
AX AXMinimizeButton=<element enabled=true actionError=0 actions=["AXPress"]>
AX AXZoomButton=<element enabled=true actionError=0 actions=["AXPress","AXZoomWindow","AXShowMenu"]>
AX AXFullScreenButton=<element enabled=true actionError=0 actions=["AXPress","AXZoomWindow","AXShowMenu"]>

AX park error=0 readback=Optional((1469.0, -371.0))
AX press minimize error=0
AX after minimize: minimized=Optional(true) frame=Optional((1469.0, -371.0))
AX deminiaturize error=0
AX repark error=0 readback=Optional((1469.0, -371.0))
AX pre-fullscreen frame=Optional((1469.0, -371.0))
AX press fullscreen error=0
AX after fullscreen: fullScreen=Optional(true) frame=Optional((0.0, 33.0)) size=Optional((1470.0, 923.0))
AX press exit-fullscreen error=0
AX after exit: fullScreen=Optional(false) frame=Optional((475.0, 172.0)) size=Optional((520.0, 372.0))
AX --- close on parked window ---
AX close repark error=0 readback=Optional((1469.0, -371.0))
AX pre-close frame=Optional((1469.0, -371.0))
AX press close error=0
AX after close: window count=0
```

解读：

- park 到 `(1469, -371)`：窗口左上角贴在屏幕右上角，只有 1pt 在屏内；红绿灯位于窗口左上角内侧 9..69pt，**完全在屏幕外**。Spool 的 offscreen anchor 用同样的 `screen.width - 1` / `screen.height - 1`（`layout.rs:221-254`）。
- 在这个完全离屏的位置按最小化：`AXMinimized == true`，窗口保持在该 frame。
- deminiaturize 后系统可能把窗口移回屏内；脚本重新 park 到 `(1469, -371)` 再按全屏：`AXFullScreen == true`，frame 变成 `(0, 33) 1470×923`（全屏 Space）。退出后窗口回到 `(475, 172)`（屏内），脚本再次 park 到完全离屏位置。
- 在完全离屏位置按关闭：`AXWindows` 数量变为 0。

这直接回答了「被 parked 到屏幕外的窗口是否仍可执行 AXPress」：**在本机 AppKit 进程上可以**，最小化 / 全屏 / 关闭三者在按钮完全不可见时都成功。

**边界**：这是 Spool 自己的 AppKit 进程，不是第三方 app；`NSApp.deactivate()` 没有让应用变为 inactive（`appActiveAfterDeactivate=true`），所以「inactive app 上按按钮」未被本原型证明。第三方 app 的 AX 实现（Chrome/Telegram/Electron）差异必须由真机 ticket 覆盖。

### 1.5 前台 / 激活

- `AXUIElementPerformAction` 的公开契约没有 frontmost / visibility 前提。
- macOS 14 起激活是协作式的「请求」：`NSRunningApplication.activate(options:)` 可能返回 false，`activate(ignoringOtherApps:)` 已废弃且无效（[AppKit Release Notes for macOS 14](https://developer.apple.com/documentation/macos-release-notes/appkit-release-notes-for-macos-14)、[Cooperative activation](https://developer.apple.com/documentation/appkit/passing-control-from-one-app-to-another-with-cooperative-activation)）。
- 全屏的 AppKit 头文件措辞是「The **frontmost** window with this collection behavior will be the fullscreen window」（`NSWindow.h`），暗示全屏对 frontmost 敏感；社区也报告跨 Space 调全屏会「成功但无效果」。因此**全屏动作前应走既有的 `activate_window`**（`system_window_writer.rs:114-136`：activate → AXRaise → AXMain → AXFocused），关闭/最小化则先直接按，失败再考虑激活。

设计结论：不要新增「强制激活」逻辑；复用现有激活路径，并且**以事实变化验收**，不以返回码验收。关闭与全屏走 reveal + activate，所以 press 时 app 已激活；最小化不做 reveal，若真机发现 inactive app 上 `AXMinimized` 无效，ticket 02 可以在失败后 `activate_application`（不 reveal）再重试一次，仍失败则记 Error。

### 1.6 应用支持差异与能力策略

- 合法缺失：borderless、自定义标题栏、sheet/panel、fullscreen-only app。Electron `frame: false` 没有窗口控件；`titleBarStyle: 'hidden'/'hiddenInset'` 保留红绿灯（[Electron BaseWindow options](https://www.electronjs.org/docs/latest/api/structures/base-window-options)）。
- 元素存在 ≠ 可用：可能有零尺寸、离屏、`AXPress` no-op 的按钮。能力判定必须包含 `AXPress` action + `AXEnabled`。
- **推荐展示策略**：
  - 红/黄：能力可用但 `AXEnabled=false` → 画出来但置灰、不可点；属性缺失 → 隐藏该按钮（避免死 affordance）。
  - 绿：只有 `AXFullScreenButton` 可用时才显示。**不提供 Zoom**（原因见 §2.4：Spool 的布局会立刻覆盖 zoom 后的 frame）。
  - 整个簇在替身太小（低于 domain spec 的最小尺寸）时隐藏；遮罩带仍保留。
- **关闭的保存 sheet 风险**：未保存文档的窗口按关闭会弹出保存 sheet，sheet 附着在真实窗口上；真实窗口被 park 在屏外时 sheet 可能不可见。`AXEdited` 属性存在但语义未文档化。缓解：**关闭也走 reveal-first**（见 §2.4），让 sheet 出现在可见位置。

### 1.7 动作之后如何重新对账

Spool 不需要新增观察器；现有事实链已经覆盖：

| 动作 | 事实 | 代码 |
| --- | --- | --- |
| 关闭 | `AXUIElementDestroyed` → `WindowFactChange::Vanished` | `system_observation.rs:30`、`:306-312`；`observation.rs:6-13` |
| 最小化 | `AXWindowMiniaturized` → `Minimized` | `system_observation.rs:28`、`:296-300` |
| 恢复 | `AXWindowDeminiaturized` → `Restored` | `system_observation.rs:29`、`:301-305` |
| zoom / 全屏几何 | `AXWindowMoved/Resized` → `Moved/Resized`；全屏还会触发 Space 切换 | `system_observation.rs:26-27`、`:286-295` |
| 全屏状态 | 每趟 snapshot 读 `AXFullScreen`（未文档化字符串，但仓库已在用） | `accessibility.rs:198` |

**没有公开的 fullscreen 通知**（`AXNotificationConstants.h` 只有 Created/Moved/Resized/Miniaturized/Deminiaturized）。因此：

- 全屏之后的收敛靠 `Resized` / `SpaceChanged` + 下一趟 snapshot 的 `is_full_screen`；全屏窗口 `is_layout_writable()` 为 false，reconcile 会把它移出 Space（`window.rs:60-73`、`engine_host.rs:2671-2680`）。
- 动作发出后、事实到达前，下一趟 reconcile 可能把真实窗口重新 park / place，打断全屏动画。**必须引入 Control Action Grace（动作宽限期）**：在匹配事实或超时前，对该窗口跳过布局写入；其他窗口照常对账。见 spec §7。

## 2. 全屏的真实影响

### 2.1 原生全屏 = 新 Space

- AppKit 的 window delegate 注释：进入全屏的动画「including transitioning to a new space」；退出「including transitioning **back to the desktop space**」（`NSWindow.h` 的 `window:startCustomAnimationToEnterFullScreenWithDuration:` / `...ToExitFullScreen...`）。
- Apple Support：「If you use the app full screen, it appears in its own space」（[Work in multiple spaces on Mac](https://support.apple.com/en-ie/guide/mac-help/mh14112/27/mac/27)）。
- `collectionBehavior` 的 `.fullScreenPrimary` 头文件说「The frontmost window with this collection behavior will be the fullscreen window」；`.fullScreenAuxiliary` 跟随全屏 Space；`.fullScreenNone` 不支持。Spool **读不到**别的 app 的 collectionBehavior——没有 AX 属性暴露它。

### 2.2 对 Spool 的 Known Space / 替身 / 布局模型意味着什么

代码事实：

1. 全屏窗口 `LiveWindow::is_layout_writable()` 返回 false（`window.rs:60-73`：要求 `!is_minimized && !is_full_screen && !is_hidden`）。
2. reconcile 对当前 Space 的非可写窗口直接 `removals.push`，从该 Space 的 Window Chain 移除（`engine_host.rs:2671-2680`）。
3. `retain_managed_standins` 只保留仍在布局里的窗口（`engine_host.rs:3347-3353`），所以替身会被 dismiss。
4. 全屏 Space 是 `SpaceType::FullscreenApp`（`ids.rs:116`），Spool 只按当前显示器 current_space 做 `ensure_space`，通常会得到一个空的 Known Space；退出全屏后该 Space 消失/不再可见。这是**现有任何全屏 app 都会发生的行为**，不是本 feature 新增。
5. 退出全屏：窗口重新变为可写；全局成员对账把它重新插入已初始化的 Space（`engine_host.rs:2736-2770`）；若仍装不下，`evaluate_window_state` 再次给出 SnapshotProxy（`layout.rs:168-185`），生成新替身。
6. backdrop 已经在全屏时隐藏（`engine_host.rs:3280-3310` 的 `visible_backdrop_surfaces`）。

结论：允许替身态窗口直接全屏不会破坏 Known Space 模型——窗口会「离开布局」而不是「进入另一个可平铺 Space」。但替身会消失，用户被带到全屏 Space，这是原生行为。

### 2.3 策略备选

| 策略 | 行为 | 优点 | 缺点 |
| --- | --- | --- | --- |
| 拒绝 | 绿色禁用，先让容器变大 | 最简单、无 Space 扰动 | 违背 owner「绿=切换全屏」的要求 |
| 直接按（窗口仍在屏外） | activate → press green | 一次动作；原型证明可行 | 全屏动画从屏外开始，可能突兀；保存 sheet / 失败恢复不可见 |
| **Reveal-first（推荐）** | 先把真实窗口 place 到替身矩形（cached rect，无 live read）并 activate，再 press green | 动画从用户看到的矩形开始；失败/需要用户决策时窗口可见 | 多一次 frame 写入；窗口 min size 可能大于容器，短暂溢出 |

推荐 **Reveal-first**，理由：

- 全屏头文件强调 frontmost；reveal + activate 让目标窗口成为其 app 的 frontmost，最接近原生点击。
- 全屏动画从替身矩形的真实窗口开始，不会从屏幕角落飞入。
- 关闭也走同一路径，解决保存 sheet 屏外不可见的问题。
- 失败时宽限期结束，下一趟 reconcile 会重新 park 并恢复替身；不需要新状态机。

实现共享既有能力：`place_interactive`（`system_window_writer.rs:93-105`，无回读、enhanced-UI 关闭动画）、`activate`（`:114-136`）、`reveal_real`（`standin.rs:32`，目前只 `AXRaise`）。新行为需要把「真实窗口放到替身矩形」这一步显式化。

### 2.4 为什么不做 Zoom

即使 `AXZoomButton` 可按，普通 zoom 后的 frame 仍属于可写窗口；下一趟 Spool reconcile 会按 Window Chain / Slot Profile 重新 place，把 zoom 结果覆盖掉。**只有让窗口离开布局的动作（关闭 / 最小化 / 全屏）在 Spool 下是稳定的。**因此：

- 红 = 关闭（离开布局）。
- 黄 = 最小化（离开布局）。
- 绿 = 全屏（离开布局）。
- 不提供 zoom / 半屏；macOS 绿色悬停菜单里的半屏 tile 也与 Spool 布局冲突，不实现。

## 3. 点击如何落到替身 / overlay

### 3.1 替身窗口当前的事件事实

- 替身是 `NSWindowStyleMask::Borderless` 的普通 `NSWindow`（`system_standin.rs:278-296`），内容视图是 `NSVisualEffectView`，子视图是截图 `NSImageView` 与徽标 `NSImageView`（`:310-316`）。
- 没有设置 `ignoresMouseEvents`（默认 false），因此替身窗口**会接收鼠标事件**；borderless 窗口默认 `canBecomeKey == false`（AppKit 文档：只有 titled/resizable 的窗口默认可成为 key），所以点击不会让 Spool 变成前台 app。
- Spool 的鼠标决策不在窗口的 `mouseDown` 里，而在全局/本地 `NSEvent` monitor（`system_event_sources.rs:120-150`）→ Engine Loop → `begin_pointer_interaction`（`interaction.rs:139-197`）。
- 今天点击替身的行为：`stand_in_at(point)` 命中 → 校验替身属于指针所在 Space → 聚焦并激活**真实窗口**（`interaction.rs:185-196`；`activate_in_visible_space` → `activate_window`）。
- `stand_in_at` 目前只是矩形包含（`standin_host.rs:308-312`），不考虑 z-order / 遮挡。

### 3.2 方案 A：画在替身窗口内 vs 方案 B：画在 T 层 overlay

| 维度 | A. 替身窗口内 | B. 每 Space 的 T overlay |
| --- | --- | --- |
| 输入 | 窗口本来就接鼠标；用现有 pointer stream 命中；**不需要私有 input shape** | 必须把每个替身的按钮矩形加进 `SLSSetWindowEventShape` 的并集 |
| 既有不变量 | 不触碰 overlay 规格 | **违反** `.scratch/overlay-composition/spec.md:74`「stand-in 永不进入 shape」 |
| 模糊 | `.withinWindow` / 截图模糊副本天然只作用于替身自己的内容 | overlay 在替身之上；`.behindWindow` 会采样桌面与替身，语义不对；在 overlay 里做「替身内容的模糊」不可行 |
| Space / 生命周期 | 跟着替身窗口自动绑定、隐藏、销毁 | overlay 按 Space 常驻，需要自己跟踪替身增删与 z-order |
| 菜单 | 小 panel 独立于替身 | 同样需要独立 panel（overlay 会被裁切） |
| 命中精度 | 替身窗口的坐标系直接可用 | 需要 display→window 局部坐标转换；替身 rect 变化要重算 shape |
| hover | 引擎已有 pointer stream，无需 NSTrackingArea | 同样可用 pointer stream，但 shape 要随 hover 改变（频繁私有 API 调用） |

**推荐 A。** B 的唯一优势是「所有控件集中在一个窗口」，但代价是推翻一条刚写进 overlay 规格的不变量，并让 input shape 随 hover 变化；收益不足以抵消。ADR-0031 记录这个决定。

### 3.3 命中判定与 z-order（必须做）

`stand_in_at` 只按矩形判断，若另一个 Spool 窗口（floating / maximize target / 其他替身）盖在替身上，点击实际落在上层窗口，引擎却仍可能把它当成替身控件点击。要求：

- **hover 显形**可以只按矩形（显示的控件即使被遮挡也无害）。
- **派发动作**必须额外验证指针下的顶层窗口就是该替身：用 `NSWindow.windowNumber(at:belowWindowWithWindowNumber:)`（`input_shape.rs` 的 self-check 已在用）或等价的 desktop 端口，比较替身的 NSWindow number。第 1 章原型日志里的 `windowNumber` 就是这种身份。
- 这个检查同时保护「点击落在别的 app 窗口」的情况：全局 monitor 能看到别家 app 上的点击，只有 hit test 命中替身才派发。

### 3.4 隐藏时不占输入形状 / 不可点（owner 追加要求）

- 控件默认隐藏；隐藏时**没有** button 命中矩形，点击落回今天的替身行为（聚焦/激活真实窗口）。
- 只有 `hover_visible == true` 且指针在 button 矩形内、且 z-order 命中替身时，才拦截为控件动作。
- 遮罩带本身不参与命中（纯绘制）。
- 菜单打开时，菜单矩形额外成为命中区域；菜单关闭后立即移除。

### 3.5 菜单呈现

推荐 **child borderless `NSPanel`**，不用 `NSPopover`：

- `NSPopover` 需要一个可见的 positioning view、要求 `contentViewController`，并且 transient 行为对「只在需要时成为 key 的 panel」有例外；社区报告在 accessory app / 跨 Space 时可能不成为 key、留在旧 Space（[NSPopover](https://developer.apple.com/documentation/appkit/nspopover)、[NSPopover.Behavior](https://developer.apple.com/documentation/appkit/nspopover/behavior-swift.enum)）。它自带的箭头 chrome 也未必匹配。
- 自定义 panel：`.nonactivatingPanel`（不激活 app）、`canBecomeKey = false`（borderless 默认）、`becomesKeyOnlyIfNeeded = true`、level `Floating`、`collectionBehavior = Transient | IgnoresCycle`（与替身一致，不加入所有 Space）、`hasShadow = true`。Spool 已有同样的 panel 形态（`overlay.rs:588-602`）与 `acceptsFirstMouse` 处理（`overlay.rs:133-136`）。
- 菜单内容默认建议：`进入全屏`；可选 `最大化（Spool）`；不提供 macOS 半屏 tile / zoom。菜单项内容仍需 owner 拍板（见 §7）。
- 关闭条件：指针离开「替身 ∪ 菜单」、菜单外点击、Space 切换、替身 dismiss、daemon 暂停。Esc 只在能拿到键盘事件时处理，不作硬要求。

## 4. 模糊遮罩带

### 4.1 候选方案

| 方案 | 机制 | 能否遮住截图里的原红绿灯 | 成本 | 备注 |
| --- | --- | --- | --- | --- |
| A. `NSVisualEffectView(.withinWindow)` + `maskImage` | 窗口服务器模糊「同一窗口内、view 后面的内容」，alpha mask 控制范围 | **单独不够**：材质太透，原色仍可辨 | 每替身一个材质 view，合成由窗口服务器做 | `maskImage` 不 mask 子视图；`state=.active`；文档建议小 mask 图 + capInsets |
| B. 截图自身的模糊副本 + 渐变遮罩 | 每次截图刷新时生成 band 区域的 downsample/CIGaussianBlur 副本，用 2D alpha ramp 叠回 | 能；模糊半径足够时原灯变成不可辨色块，再加轻 veil 完全消失 | 每次截图（500ms）一次小图缩放；稳态零成本 | 与截图逐像素对齐；不依赖 `.withinWindow` |
| C. `CALayer.backgroundFilters = [CIGaussianBlur]` | 对 layer 后面的内容做实时 Core Image 模糊 | 能 | 每次内容变化重算，需 `layerUsesCoreImageFilters` | macOS-only；动画/刷新时成本不可控；不推荐 |
| D. 纯渐变实色带（无模糊） | 半透明色带淡出 | 能（α 高时） | 最低 | 不满足 owner「模糊背景」的要求 |

文档依据：`NSVisualEffectView` 的 `.withinWindow` 是「blends and blurs the visual effect view with contents behind the view in the current window only」，`.behindWindow` 是「desktop or other windows」（[withinWindow](https://developer.apple.com/documentation/appkit/nsvisualeffectview/blendingmode-swift.enum/withinwindow)、[behindWindow](https://developer.apple.com/documentation/appkit/nsvisualeffectview/blendingmode-swift.enum/behindwindow)）；`maskImage` 用 alpha 通道遮罩材质、**不遮罩子视图**（[maskImage](https://developer.apple.com/documentation/appkit/nsvisualeffectview/maskimage)、`NSVisualEffectView.h`）。`CALayer.mask` 是文档化的通用遮罩（[CALayer.mask](https://developer.apple.com/documentation/quartzcore/calayer/mask)），适合遮罩**普通 layer**（方案 B 的图片层）；对窗口服务器生成的材质是否生效未文档化。

### 4.2 原型结果

原型在窗口内容里画了一张「假截图」：左上有红/黄/绿三个圆点 + 高频文字与竖线；上面叠两种 band：

1. `NSVisualEffectView(.withinWindow, .hudWindow/.underWindowBackground)` + `fadeImage` alpha mask + 黑色渐变 veil。
2. 截图左上区域的 16× downsample 副本 + `CAGradientLayer` 对角遮罩 + 较轻的 veil。

截图：`.scratch/standin-controls/prototype/window.png`（2x，window-server 合成）。

像素采样（同一张图）：

| 位置 | 材质 + 0.62 veil | 材质 + 0.85 veil（`.underWindowBackground`） | 仅截图模糊副本 + 0.45 veil |
| --- | --- | --- | --- |
| band 左上 | (118,119,118) | (66,66,65) | 浅灰 |
| 原红点 | (129,53,48) 仍明显偏红 | (80,31,27) 几乎不可辨 | 仍是柔和粉色块 |
| band 右缘 | 213（接近外部 201，但仍有硬边） | 193（外部 158） | 渐变自然 |
| 外部背景 | 201 | 158 | 158 |

结论：

- `.withinWindow` **确实**模糊了替身自己的截图（不是桌面），机制可用。
- 材质单独 + 中等 veil 不足以隐藏原红绿灯；**veil 的 alpha 必须接近 0.8–0.85**，且要在簇的位置保持高位。
- 一维渐变（沿 x 或沿 y）会在另一边留下硬边；需要 **2D alpha ramp**（α = fx·fy 或等价的对角渐变）。
- 截图模糊副本与截图逐像素对齐，过渡最自然；但在浅 veil 下原色仍以柔斑形式可见，需要 0.7–0.8 的 veil 或更大的模糊。
- `maskImage` 不 mask 子视图 → **按钮/徽标必须是 band 的 sibling，且在 band 之上**。

### 4.3 推荐配方

**主方案：截图模糊副本 + 2D 渐变遮罩 + 渐变 veil。**

- 每次截图刷新时，从新截图的左上 band 区域生成一张 downsample 副本（例如 1/12–1/16），保存为 band 图层的 contents；显示时拉伸回 band 矩形（bilinear 平滑即模糊）。成本是 O(band 像素) 的一次缩放，2Hz，可忽略。
- veil：与 band 同尺寸的纯色（中性深色）图层，α 从左上 0.8 渐变到右/下 0；与 band 共用同一个 2D ramp（`CALayer.mask`，或直接生成带 alpha 的 veil 图）。
- 可选：在模糊副本下面再放一个 `NSVisualEffectView(.withinWindow)` 做材质底；默认关闭，避免双重成本与材质差异。若 owner 更喜欢原生材质感，可开启，但 veil 仍不可省。
- 如果图像处理成本或实现复杂度不可接受，退化方案 A（材质 + 0.85 veil）也能满足「看不见原红绿灯」，但观感更暗、更像一块实色磨砂。

**对齐**：band 的坐标与截图的左上角对齐；截图本身被拉伸到替身 bounds（`SNAPSHOT_IMAGE_SCALING = ScaleAxesIndependently`，`system_standin.rs:58`），所以 band 的裁剪区域必须按截图的 **stretched** 坐标计算——即在替身 bounds 的左上角取 band 矩形，而不是在原始 capture 像素里取固定偏移。这样无论替身如何缩放，模糊副本都与屏幕上的截图内容对齐。

**尺寸/缩放**：不随替身缩放。控件是固定 pt 的原生尺寸（见 §5），band 也是固定 pt。原因：SnapshotProxy 只在容器小于窗口 min size 时出现（`layout.rs:168-185`），截图是**缩小**显示的；固定的 band 足够覆盖缩小后的原灯，且避免在极小替身里把按钮缩到不可点。低于最小尺寸时隐藏控件、band 仍保留。

### 4.4 性能

- Apple 没有公开 `NSVisualEffectView` 的每窗口成本；文档只建议 mask 图尽量小并用 capInsets 拉伸，且不要子类化 `draw(_:)`。
- 方案 B 的稳态成本为零（窗口是静态的，截图 500ms 才更新一次）；每次更新只是一次小图缩放。相比每帧窗口服务器采样材质，B 更可预测。
- 方案 A 的材质由窗口服务器合成；替身数量通常很少（只有装不下的容器），可接受。但每个替身一个材质 view 仍是额外合成层。
- 不要用 `CALayer.backgroundFilters` 做常驻模糊；内容变化时会重算，且没有稳定的成本上限。

### 4.5 配置

新增 `standinControls` 表（与 `backdrop` 同样的严格解析：未知字段报错）：

```lua
standinControls = {
  enabled = true,  -- 关闭后既无控件也无遮罩带，回到今天的行为
  blur = true,     -- 关闭后保留控件，但不画遮罩带（截图里的原红绿灯会露出来）
}
```

其余视觉值（直径、间距、band 尺寸、veil alpha、淡入淡出时长、最小尺寸）全部进 `spool-domain::presentation::StandInControlsPresentationSpec`，不在 platform 硬编码。`scripts/check-workspace:386-394` 会拒绝 `NSVisualEffectMaterial::` / `whiteColor` 等 token 出现在 `spool-platform` 的非 `presentation.rs` 文件里；新控件模块必须只消费 spec。

## 5. 视觉规格

### 5.1 原生红绿灯测量（macOS 27，2x）

对原型窗口的 window-server 截图做像素测量（`.scratch/standin-controls/prototype/window.png`，2x）：

- 直径：28px → **14pt**
- 中心间距：46px → **23pt**
- 间隙：18px → **9pt**
- 第一个按钮左边缘距窗口左边缘：130-112=18px → **9pt**
- 顶边缘距窗口顶：94-76=18px → **9pt**

（不同 macOS 版本/辅助功能设置可能有差异；实现以 domain spec 的值为准，真机视觉验收时再校准。）

### 5.2 推荐 tokens

`StandInControlsPresentationSpec`（默认值）：

| 字段 | 值 | 说明 |
| --- | --- | --- |
| `button_diameter` | 14.0 | pt |
| `button_gap` | 9.0 | 边缘间距 |
| `leading_inset` | 9.0 | 簇左边缘到替身左边 |
| `top_inset` | 9.0 | 簇上边缘到替身上边 |
| `button_hit_padding` | 4.0 | 命中矩形外扩（22pt 目标） |
| `band_width` | 120.0 | 覆盖 60pt 簇 + 余量 |
| `band_height` | 44.0 | |
| `band_corner_radius` | 10.0 | 只影响 veil 的圆角/裁剪 |
| `band_veil_alpha` | 0.85 | 只控制平台期外的 fade 强度；控件簇命中包络内平台期恒为 α = 1.0（实现见 `standin_control_plateau_size`） |
| `band_fade_exponent` | 1.2 | 平台期后按 (1-progress)^p 衰减；边界用 smoothstep 过渡 |
| `band_blur_downscale` | 14.0 | 模糊副本的缩小倍数 |
| `minimum_standin_width` | 84.0 | 低于此值隐藏控件簇 |
| `minimum_standin_height` | 36.0 | |
| `hover_fade_in_seconds` | 0.12 | |
| `hover_fade_out_seconds` | 0.18 | |
| `menu_open_delay_seconds` | 0.32 | 悬停绿钮后 |
| `menu_item_height` | 24.0 | |
| `menu_width` | 180.0 | |
| `menu_offset` | 4.0 | 绿钮下缘到菜单 |
| `colors` | close `#FF5F57`、minimize `#FEBC2E`、fullscreen `#28C840` | 标准 macOS 色 |
| `glyph_color` | 深色（黑 α≈0.55） | xmark / minus / 对角双箭头 |
| `inactive_style` | 保持彩色 | 见 §7 决策 |

### 5.3 状态与观感

- **默认**：只有 band；三个按钮完全透明（opacity 0），不占命中。
- **hover 替身**：`hover_fade_in_seconds` 内淡入；按钮彩色实心，无 glyph（与 macOS 静止态一致）。
- **hover 单个按钮**：该按钮显示 glyph（SF Symbols：`xmark`、`minus`、`arrow.up.left.and.arrow.down.right`），亮度略升。
- **按下**：颜色加深 ~15%，动作在 mouse-up 派发（与原生一致）；派发后立即隐藏菜单/控件，等待事实。
- **能力禁用**：按钮存在但 `AXEnabled == false` → 灰度（去饱和），hover 不出 glyph，点击不派发。
- **不支持**：属性缺失 → 不画该按钮；整簇按剩余按钮重新排布（红/黄仍在原位，绿缺失时不留空位）。
- **菜单**：与 band 同样的深色磨砂底（复用 band 的材质/veil），白色文字，选中项高亮；出现在绿钮下方，靠近屏幕右/下边缘时翻转。
- **accessibility**：控件是自绘的；至少在控件视图上设置 `accessibilityLabel`（关闭/最小化/进入全屏），以便 VoiceOver。是否做完整 AX 暴露列为后续项。

## 6. 备选方案取舍汇总

- **overlay 绘制 vs 替身窗口绘制**：选替身窗口（§3.2）。
- **NSPopover vs 自定义 panel**：选自定义 panel（§3.5）。
- **纯材质 vs 截图模糊副本**：选模糊副本 + veil（§4.3）；材质作为可选底。
- **全屏直接按 vs reveal-first**：选 reveal-first（§2.3）。
- **zoom vs 无 zoom**：不做 zoom（§2.4）。
- **快捷键 / 新 RPC**：不需要。控件是 pointer 交互，走既有 Engine Loop；不新增 IPC 命令。若未来需要键盘触发，另开票。
- **Swift App 改动**：无。全部在 Rust daemon/platform。

## 7. 不确定点与需要 owner 拍板

1. **全屏 / 关闭是否 reveal-first**。推荐 reveal-first（动画与保存 sheet 可见）；代价是动作前真实窗口会短暂出现在替身位置，且窗口 min size 大于容器时会溢出。若 owner 更在意「绝不露出真实窗口」，可改为直接按（原型证明可行），但保存 sheet 风险仍在。
2. **绿钮悬停菜单的内容**。推荐：`进入全屏` + `最大化（Spool）`；不提供 zoom/半屏。是否要加 `移到下一个显示器`（需要 target 化现有的 display move）？
3. **veil 的视觉强度**。0.8 能可靠遮住原红绿灯，但 band 会明显偏暗；更轻的 veil 更漂亮但原色会以柔斑形式透出。推荐 0.8，真机视觉验收再调。
4. **inactive app 时按钮是否保持彩色**。推荐保持彩色（可发现性）；原生 macOS 在非 key 窗口是灰色。
5. **最小替身尺寸**。推荐 84×36 以下隐藏控件；更小的替身是否只保留 band？
6. **关闭带未保存改动的窗口**。是否接受 reveal-first 后由用户处理保存 sheet；还是检测 `AXEdited` 后只在有改动时 reveal？
7. **是否新增真机 RM case**。本任务不改 `scripts/`；实现票若新增 `RM-CONTROLS-*`，必须同提交改 runner 与 runbook（`scripts/check-doc-contracts` 要求一一对应）。

已由 owner 追加确认、不再询问：

- 红绿灯默认隐藏，指针进入替身时淡入、离开淡出。
- 隐藏时截图里原有的红绿灯仍要被遮住 → band 常驻（推荐）。
- 隐藏时按钮不占命中；只有显示时（且 z-order 命中替身）才可点。

## 8. 代码证据索引

| 事实 | 位置 |
| --- | --- |
| 替身窗口是 borderless NSWindow，内容为 NSVisualEffectView + snapshot/icon 子视图 | `crates/spool-platform/src/system_standin.rs:278-316` |
| 截图拉伸填满 bounds | `crates/spool-platform/src/system_standin.rs:58`、`:310-311` |
| 替身 `orderFrontRegardless` | `crates/spool-platform/src/system_standin.rs:397` |
| 替身 collection behavior / level / shadow 来自 presentation spec | `crates/spool-platform/src/system_standin.rs:286-295` |
| AX window 定位 | `crates/spool-platform/src/accessibility.rs:137-170` |
| AX facts 读取（含 `AXCloseButton`、`AXMinimized`、`AXFullScreen`） | `crates/spool-platform/src/accessibility.rs:172-200` |
| AX 属性读取错误映射 | `crates/spool-platform/src/accessibility.rs:366-383` |
| AX 动作封装 | `crates/spool-platform/src/accessibility.rs:275-278` |
| AX 500ms messaging timeout | `crates/spool-platform/src/accessibility.rs:10` |
| 真实窗口 activate（AXRaise/AXMain/AXFocused） | `crates/spool-platform/src/system_window_writer.rs:114-136` |
| 真实窗口 minimize（`AXMinimized=true`） | `crates/spool-platform/src/system_window_writer.rs:138-143` |
| `place_interactive` 无动画 scope | `crates/spool-platform/src/system_window_writer.rs:93-105` |
| `WindowWriting` 端口（place/park/raise/activate/minimize） | `crates/spool-domain/src/ports.rs:267-286` |
| SnapshotProxy 判定（容器 < min） | `crates/spool-domain/src/layout.rs:168-185` |
| offscreen anchor = screen - 1pt | `crates/spool-domain/src/layout.rs:221-254` |
| 先 cover 再 park；真实窗口出现时 dismiss 替身 | `crates/spool-domain/src/layout.rs:464-496` |
| `StandInPresenter` trait | `crates/spool-domain/src/standin.rs:26-48` |
| 替身命中仅按矩形 | `crates/spool-daemon/src/standin_host.rs:308-312` |
| 点击替身 → 聚焦/激活真实窗口 | `crates/spool-daemon/src/engine_host/interaction.rs:139-197` |
| 非可写（全屏/最小化/隐藏）窗口移出 Space | `crates/spool-daemon/src/engine_host.rs:2671-2680` |
| 全屏时隐藏 backdrop | `crates/spool-daemon/src/engine_host.rs:3280-3310` |
| Window Chain 只保留可写窗口 | `crates/spool-domain/src/window.rs:60-73` |
| AX 通知常量与事实映射 | `crates/spool-platform/src/system_observation.rs:25-31`、`:286-312` |
| `WindowFactChange` | `crates/spool-domain/src/observation.rs:6-13` |
| 全屏 Space 类型 | `crates/spool-domain/src/ids.rs:116` |
| 私有 input shape 模块 | `crates/spool-platform/src/input_shape.rs:1-20` |
| overlay 规格：stand-in 永不进入 shape | `.scratch/overlay-composition/spec.md:74` |
| 非激活 panel + acceptsFirstMouse | `crates/spool-platform/src/overlay.rs:588-602`、`:133-136` |
| presentation spec 与 AppKit 映射 | `crates/spool-domain/src/presentation.rs:43-73`、`crates/spool-platform/src/presentation.rs:12-76` |
| 配置结构与严格解析 | `crates/spool-domain/src/config.rs:132-167`、`crates/spool-config/src/parse.rs:110-160` |
| 产品视觉 token 守卫 | `scripts/check-workspace:295-302`、`:386-394` |

## 9. 实验证据

### 9.1 原型

- 源码：`.scratch/standin-controls/prototype/standin_controls_probe.swift`
- 运行：`.scratch/standin-controls/prototype/run_visual.sh`（截图）与 `swift ... --ax`（AX）
- 截图：`.scratch/standin-controls/prototype/window.png`
- 日志：`.scratch/standin-controls/prototype/visual-final.log`、`ax.log`
- 所有桌面动作都在 `./scripts/desktop-test-lock` 下串行执行。

### 9.2 AX 结论

见 §1.4；关键边界：自有 AppKit 进程、应用保持 active、第三方 app 未覆盖。第三方 app（Chrome/Telegram/Notes）的关闭/最小化/全屏必须由真机验收，不得用本原型冒充 PASS。

### 9.3 模糊结论

见 §4.2；像素采样与截图已保存。原型只证明「机制 + 配方方向」，最终观感（尤其在真实 app 截图上）需要真机视觉验收。

## 10. 外部来源

主要来源（Apple）：

- [kAXCloseButtonAttribute](https://developer.apple.com/documentation/applicationservices/kaxclosebuttonattribute)、[kAXZoomButtonAttribute](https://developer.apple.com/documentation/applicationservices/kaxzoombuttonattribute)、[kAXFullScreenButtonAttribute](https://developer.apple.com/documentation/applicationservices/kaxfullscreenbuttonattribute)、[kAXPressAction](https://developer.apple.com/documentation/applicationservices/kaxpressaction)、[AXUIElementPerformAction](https://developer.apple.com/documentation/applicationservices/1462091-axuielementperformaction)、[AXUIElement.h](https://developer.apple.com/documentation/applicationservices/axuielement_h)、[kAXMinimizedAttribute](https://developer.apple.com/documentation/applicationservices/kaxminimizedattribute)
- [NSWindow.CollectionBehavior](https://developer.apple.com/documentation/appkit/nswindow/collectionbehavior-swift.struct)、[fullScreenPrimary](https://developer.apple.com/documentation/appkit/nswindow/collectionbehavior-swift.struct/fullscreenprimary)、[fullScreenAuxiliary](https://developer.apple.com/documentation/appkit/nswindow/collectionbehavior-swift.struct/fullscreenauxiliary)、[toggleFullScreen](https://developer.apple.com/documentation/appkit/nswindow/togglefullscreen(_:))、[canBecomeKey](https://developer.apple.com/documentation/appkit/nswindow/canbecomekey)、[ignoresMouseEvents](https://developer.apple.com/documentation/appkit/nswindow/ignoresmouseevents)、[isOnActiveSpace](https://developer.apple.com/documentation/appkit/nswindow/isonactivespace)
- [NSVisualEffectView](https://developer.apple.com/documentation/appkit/nsvisualeffectview)、[maskImage](https://developer.apple.com/documentation/appkit/nsvisualeffectview/maskimage)、[withinWindow](https://developer.apple.com/documentation/appkit/nsvisualeffectview/blendingmode-swift.enum/withinwindow)、[behindWindow](https://developer.apple.com/documentation/appkit/nsvisualeffectview/blendingmode-swift.enum/behindwindow)、[NSVisualEffectView.State](https://developer.apple.com/documentation/appkit/nsvisualeffectview/state-swift.enum)
- [CALayer.mask](https://developer.apple.com/documentation/quartzcore/calayer/mask)、[CALayer.backgroundFilters](https://developer.apple.com/documentation/quartzcore/calayer/backgroundfilters)
- [NSPopover](https://developer.apple.com/documentation/appkit/nspopover)、[NSPopover.Behavior](https://developer.apple.com/documentation/appkit/nspopover/behavior-swift.enum)、[becomesKeyOnlyIfNeeded](https://developer.apple.com/documentation/appkit/nspanel/becomeskeyonlyifneeded)、[needsPanelToBecomeKey](https://developer.apple.com/documentation/appkit/nsview/needspaneltobecomekey)、[hitTest](https://developer.apple.com/documentation/appkit/nsview/hittest(_:))
- [NSRunningApplication.activate](https://developer.apple.com/documentation/appkit/nsrunningapplication/activate(options:))、[Cooperative activation](https://developer.apple.com/documentation/appkit/passing-control-from-one-app-to-another-with-cooperative-activation)、[AppKit Release Notes for macOS 14](https://developer.apple.com/documentation/macos-release-notes/appkit-release-notes-for-macos-14)
- [Work in multiple spaces on Mac](https://support.apple.com/en-ie/guide/mac-help/mh14112/27/mac/27)、[Use apps in full screen on Mac](https://support.apple.com/guide/mac-help/use-apps-in-full-screen-mchl9c21d2be/mac)

次要（仅作佐证，不作为决策依据）：

- [Electron BaseWindow options](https://www.electronjs.org/docs/latest/api/structures/base-window-options)、[Electron Custom Title Bar](https://www.electronjs.org/docs/latest/tutorial/custom-title-bar)
- [alt-tab-macos #447](https://github.com/lwouis/alt-tab-macos/issues/447)（跨 Space AX 不可靠）
- [agent-notifications #67](https://github.com/777genius/agent-notifications/issues/67)（minimized 窗口的 AXRaise 无效）
- [Hammerspoon hs.window](https://www.hammerspoon.org/docs/hs.window.html)
