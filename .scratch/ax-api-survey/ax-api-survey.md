# AX 接口实测：Spool 实际调用的每一个 AX 接口的用途、成功率与耗时

> 测量日期 2026-11-25（01:11–01:14 UTC）。分支 `wxxxcxx/ax-survey`，基于 main `ffd6ddde`。
> 机器：macOS 27.0.1（build 26A434），arm64，单外接屏 1920×1080，被测时 25 个在屏窗口 / 1524 个 CoreGraphics 窗口。
> 方法：一次性 Swift 夹具（本目录 `ax_probe*.swift`）直接调用公开 AX C API 加一个私有符号 `_AXUIElementGetWindow`，每个元素在测量前按生产的 500 ms `AXUIElementSetMessagingTimeout` 设置。读的目标是一个临时创建的 accessory AppKit 窗口（`ax_probe_target`，不属于任何用户应用），写 / 动作只作用于该窗口和 10 个从未显示的离屏窗口。
> 证据：`results/ax-probe-2026-11-25.json`（主表）、`results/ax-support-matrix-2026-11-25.json`（跨应用属性支持）、`results/ax-enhanced-ui-telegram-2026-11-25.json`（enhanced-UI 写路径）。

## 0. 结论

1. **单次 AX 读的中位数是 8–30 µs，唯一例外是 `AXWindows`（75 µs 中位、均值 111 µs、最大 6 ms）。** `AXPosition` 17 µs、`AXSize` 15 µs、`AXTitle` 13 µs、`_AXUIElementGetWindow` 8.6 µs、`AXUIElementGetPid` 与 `AXValueGetValue` 是 0 µs（本地调用，不过 AX 服务器）。这些都是同步跨进程往返，所以"快"只是相对 500 ms 超时而言，**不等于可以每帧调用**。
2. **一个快照代的 AX 部分是 24.9 ms 均值 / 22.7 ms 中位 / 33.2 ms p95**（12 个在屏 pid、25 个窗口、每个窗口 12 次读）。成本不由单次调用的中位数决定，而由长尾决定：个别应用单次 `AXWindows` 能到 6 ms，`control_capabilities` 能到 5.8 ms。
3. **`AXMinSize` / `AXMaxSize` 在本机对每一个被查的应用都返回 `-25205`（attributeUnsupported），而且根本不在 `AXUIElementCopyAttributeNames` 的 28–29 个属性里。** 每个窗口每个快照为这两个"永远读不到"的属性花掉约 25 µs 和两次失败往返；尺寸限制实际来自 SkyLight。这两个读要么删掉，要么改成"探测一次即记住不支持"。
   **后续（2026-11-25，已落地）：** 见 [`ax-limits-availability.md`](ax-limits-availability.md)。
   五个应用各 10 次复核确认这是 macOS 27 窗口元素的普遍缺失，生产代码已改为进程级
   "探测一次即缓存不支持"；`AXIdentifier` 的 `-25212` 经复核是合法的 noValue（部分应用有值），
   因此仍按窗口读取。
4. **系统级 `AXFocusedApplication` 在这台机器上 200/200 全部 `-25204`（cannotComplete），耗时 0.25 µs —— 它立即失败，不是超时。** 这与 `accessibility::focus_sources` 注释里 2026-11-24 的记录一致：系统级焦点查询在本机不可用，AppKit 的 frontmost 才是唯一可用源。回退分支只为"AppKit 说不出前台应用"的机器保留，在本机是纯损失（一次失败调用，0.25 µs，可忽略，但不要指望它兜底）。
5. **焦点快路径（AppKit frontmost → `AXFocusedWindow` → `_AXUIElementGetWindow` → `AXUIElementGetPid`）实测 53.8 µs 均值 / 36 µs 中位。** 事件路径可以同步读，前提是前台应用健康；`AXFocusedWindow` 返回 `-25212`（noValue，"这个应用没有焦点窗口"）时它是可读的答案，不是失败。
6. **写路径分三档**：`AXPosition` 36 µs、`AXRaise` 40 µs、`AXFocused` 41 µs、`AXMain` 110 µs 属于"可以同步发"；`AXSize` 357 µs、`place` 协议（position+size+position）265 µs 属于"每趟布局一次可以，交互每帧不行"；`AXMinimized` **279 ms**（中位 289 ms，25 次全部如此）、全屏按钮 52 ms、关闭 5.8 ms 属于"只能异步发，绝不等待"。`AXMinimized` 的写入会阻塞到 Dock 动画结束。
7. **AX 通知的投递延迟稳定在 33.3 ms（1/30 s），移动与缩放都一样。** 事件驱动路径必须按"约 30 Hz 合并投递"设计：写入返回 ≠ 事件已到，事件到达也不是逐帧的。
8. **`AXEnhancedUserInterface` 的写返回 `-25208`（notImplemented）但仍然生效。** 在 Telegram（属性读出为 true）上连续 10 轮 `false → 读回 false → true → 读回 true`，值在 2 秒后仍是写入值，但 `AXUIElementSetAttributeValue` 每次都返回 `-25208`。所以**不能用返回码判断有没有生效**，只能读回确认 —— 生产代码正是这么做的（`with_enhanced_ui_disabled` 只在读回确认失败时报错）。
9. **`AXWindows` 返回成功但空数组 ≠ 应用没有窗口。** 本机 Orca（2 个在屏窗口）和 Ghostty（3 个）的 `AXWindows` 都是 `0/0`，而 CoreGraphics 看得见这些窗口。这类"读不到"以成功码出现，快照必须把它当成"未读到"，不能当成"没有窗口"。

## 1. 清单：项目里实际调用的每一个 AX 接口

全部调用都集中在 `crates/spool-platform/src/` 的五个文件：`accessibility.rs`（唯一直接接触 `objc2_application_services` 的模块）、`window_snapshot.rs`、`system_desktop.rs`、`system_observation.rs`、`system_window_writer.rs`。`Sources/`（Swift App）与 `crates/spool-platform/src/bin/`（probe）不直接调用 AX：probe 走 `SystemDesktop` 端口，间接覆盖同一条路径。

### 1.1 进程与元素

| 接口 | 位置 | 用途 |
| --- | --- | --- |
| `AXIsProcessTrusted` | `accessibility.rs:40` | 每个读 / 写入口的权限门（`accessibility_granted`） |
| `AXUIElementCreateApplication(pid)` | `accessibility.rs:44`、`:145` | 为 pid 建 application 元素（`application_element` / `locate_window`） |
| `AXUIElementCreateSystemWide` | `accessibility.rs:381` | 系统级元素，只用于 `AXFocusedApplication` 的 fallback |
| `AXUIElementSetMessagingTimeout(0.5)` | `accessibility.rs:46`、`:131`、`:147`、`:164`、`:305`、`:383`、`:394`、`:411`、`:471` | 每个新建的 application / window / button 元素各设一次 500 ms |
| `_AXUIElementGetWindow`（私有符号） | 声明 `accessibility.rs:15`，调用 `:705` | AX 元素 → CGWindowID：快照、observer、`locate_window` 的匹配键 |
| `AXUIElementGetPid` | `accessibility.rs:417` | 焦点窗口的归属进程 |

### 1.2 application 元素上的读

| 属性 | 位置 | 用途 |
| --- | --- | --- |
| `AXWindows` | `accessibility.rs:115`（快照 / observer）、`:149`（locate_window） | 枚举该应用的全部窗口元素 |
| `AXHidden` | `accessibility.rs:108` | 应用是否被隐藏（快照 `hidden_by_pid`、`focused_live_window`） |
| `AXFocusedWindow` | `accessibility.rs:402` | 该应用当前的焦点窗口（焦点快路径的第二步） |
| `AXFocusedApplication`（系统级元素） | `accessibility.rs:385` | 系统认为的当前焦点应用（fallback 源的第一步） |
| `AXEnhancedUserInterface` | `accessibility.rs:63`、`:73` | place 前后读动画抑制开关，决定是否需要临时关闭动画 |

### 1.3 window 元素上的读（`read_facts` 一次 12 个）

`read_facts` 的顺序就是下表顺序（`accessibility.rs:173-201`），`frame` 由 `AXPosition` + `AXSize` 合成（`:681-682`）。

| 属性 | 位置 | 用途 |
| --- | --- | --- |
| `AXMinSize` | `accessibility.rs:174` | 最小尺寸（`WindowLimits.min_*`） |
| `AXMaxSize` | `accessibility.rs:175` | 最大尺寸（`WindowLimits.max_*`） |
| `AXPosition` | `accessibility.rs:681` | 窗口原点（frame） |
| `AXSize` | `accessibility.rs:682` | 窗口尺寸（frame） |
| `AXTitle` | `accessibility.rs:178` | 窗口标题（`LiveWindow.title`） |
| `AXSubrole` | `accessibility.rs:179` | 判定 `AXStandardWindow`（`is_standard_window`） |
| `AXIdentifier` | `accessibility.rs:180` | 区分辅助面板（`LiveWindow.identifier`） |
| `AXCloseButton` | `accessibility.rs:181` | 元素存在即视为有标题栏（`has_titlebar`） |
| `AXUIElementIsAttributeSettable(AXPosition)` | `accessibility.rs:196` | 是否可移动（`is_movable`） |
| `AXUIElementIsAttributeSettable(AXSize)` | `accessibility.rs:197` | 是否可缩放（`is_resizable`） |
| `AXMinimized` | `accessibility.rs:198` | 是否最小化（`LiveWindow.is_minimized`） |
| `AXFullScreen` | `accessibility.rs:199` | 是否原生全屏（`LiveWindow.is_full_screen`） |

### 1.4 button 元素上的读（`control_capabilities`，每次 reconcile 边界）

| 接口 | 位置 | 用途 |
| --- | --- | --- |
| `AXCloseButton` / `AXMinimizeButton` / `AXFullScreenButton` | `accessibility.rs:251-253` | 取三个标题栏按钮元素；缺失即该控件隐藏 |
| `AXEnabled` | `accessibility.rs:310` | 按钮是否可用（`ControlAvailability.enabled`） |
| `AXUIElementCopyActionNames` | `accessibility.rs:319` | 按钮是否支持 `AXPress`（`button_supports_press`） |
| `AXUIElementIsAttributeSettable(AXMinimized)` / `(AXFullScreen)` | `accessibility.rs:254-255` | 按钮不存在时，可写的窗口属性作为能力 fallback |
| `AXFullScreen` | `accessibility.rs:256` | 当前是否已全屏 |

### 1.5 window 元素上的写与动作

| 接口 | 位置 | 用途 |
| --- | --- | --- |
| set `AXPosition` | `accessibility.rs:432`，调用点 `system_window_writer.rs:49`、`:51` | place 协议的第 1、3 次写（先定位、再改尺寸、再定位） |
| set `AXSize` | `accessibility.rs:443`，调用点 `system_window_writer.rs:50` | place 协议的第 2 次写 |
| set `AXMinimized = true` | `system_window_writer.rs:140` | 最小化的首选路径 |
| `AXPress` on `AXMinimizeButton` | `system_window_writer.rs:146` | 最小化 fallback（应用拒绝属性写入时） |
| `AXPress` on `AXCloseButton` | `system_window_writer.rs:160` | 关闭窗口的唯一路径 |
| `AXPress` on `AXFullScreenButton` | `accessibility.rs:484` | 进入全屏的首选路径 |
| set `AXFullScreen = true` | `accessibility.rs:494` | 进入全屏的 fallback（仅当属性 settable） |
| `AXRaise` | `system_window_writer.rs:109`、`:130` | raise；activate 的第一步 |
| set `AXMain = true` / `AXFocused = true` | `system_window_writer.rs:131-132` | activate 的第 2、3 步 |
| `AXPress`（通用入口） | `accessibility.rs:473`、`:513` | 所有按钮 press 都经 `press_window_button` → `perform_action` |

### 1.6 application 元素上的写

| 接口 | 位置 | 用途 |
| --- | --- | --- |
| set `AXFrontmost = true` | `accessibility.rs:102` | `set_application_hidden` 的前置：先置前再隐藏 |
| set `AXHidden` | `accessibility.rs:104` | 隐藏 / 显示应用 |
| set `AXEnhancedUserInterface` false / true | `accessibility.rs:68`、`:72` | place 前后临时关闭应用动画（`with_enhanced_ui_disabled`） |

### 1.7 通知（`AXObserver`）

| 接口 | 位置 | 用途 |
| --- | --- | --- |
| `AXObserverCreate(pid, …)` | `system_observation.rs:213` | 每个被观察的应用一个 observer |
| `AXObserverGetRunLoopSource` + `CFRunLoopAddSource` | `system_observation.rs:220-222` | 把 observer 接到 worker run loop 的 common modes |
| `AXObserverAddNotification` on application：`AXWindowCreated` | `system_observation.rs:236` | 应用新建窗口 |
| `AXObserverAddNotification` on application：`AXFocusedWindowChanged` | `system_observation.rs:245` | 焦点切换（失败可接受，是增强） |
| `AXObserverAddNotification` on window：`AXWindowMoved`、`AXWindowResized`、`AXWindowMiniaturized`、`AXWindowDeminiaturized`、`AXUIElementDestroyed` | `system_observation.rs:391-400`（名字在 `:25-31`） | 每个可观察窗口注册 5 个通知 |

生产代码**不调用** `AXObserverRemoveNotification`：窗口失效或重新注册时整个 observer 被丢弃重建。

### 1.8 对照：没有在项目里出现的用法

| 用法 | 说明 |
| --- | --- |
| `AXWindows` 打在 window 元素上 | 项目从不这样做；实测返回 `-25205`（见主表 control 行） |
| `AXFocusedWindow` 打在系统级元素上 | 项目先取 `AXFocusedApplication` 再取它的 `AXFocusedWindow` |
| `AXUIElementCopyAttributeNames` | 项目不使用；本文用它区分"确实没有"和"读不到" |
| `AXObserverRemoveNotification` | 项目不使用；只在本文里量了 add+remove 一对的成本 |

## 2. 实测

### 2.1 环境

- macOS 27.0.1（26A434），arm64，单外接屏 1920×1080。
- 25 个在屏窗口、1524 个 CG 窗口（`optionAll`）、12 个有在屏窗口的 pid；被测目标 `ax_probe_target` 是其中一个 pid、一个窗口。
- 测量期间用户 daemon 仍在运行（`spool run`，pid 29310）。它会周期性读取全部窗口，是本次测量里唯一无法排除的并发 AX 负载；没有运行 probe 或测试套件。
- 目标应用是空闲的 accessory AppKit 应用（无 Dock 图标），窗口 `AX Probe 0` 为 `AXStandardWindow`。写 / 动作只在它自己的窗口上执行，结束即关闭进程。

### 2.2 读

样本：每项 200 次（control 项 10 次）。冷调用一次丢弃，随后 3 次 warm-up 不计入。单次耗时只包含 AX 调用本身（本地 `AXValue` 解码行也只包含解码）。复合路径（`read_facts`、`locate_window`、`control_capabilities`、焦点快路径）列在 2.5。

| 接口 | 用途 | 目标 | 样本 | 成功 | 平均 µs | 中位 µs | p95 µs | 最大 µs | 错误码 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| AXIsProcessTrusted | 每个快照/写入入口前的权限检查 (accessibility_granted) | 进程自身 | 200 | 200/200 | 0.38 | 0.00 | 1.0 | 9.0 | — |
| AXUIElementCreateApplication | 为每个 pid 建 application 元素 (application_element) | pid | 200 | 200/200 | 0.07 | 0.00 | 1.0 | 1.0 | — |
| AXUIElementSetMessagingTimeout | 每个新建元素设 500ms 超时 (每个 application/window/button 元素一次) | application 元素 | 200 | 200/200 | 0.01 | 0.00 | 0.00 | 1.0 | — |
| AXUIElementCreateSystemWide | 系统级元素 (focused_window 的 fallback 源) | 系统级 | 200 | 200/200 | 0.06 | 0.00 | 1.0 | 1.0 | — |
| AXWindows (application) | 枚举一个应用的全部窗口元素 (window_elements / locate_window / 快照) | application 元素 | 200 | 200/200 | 111 | 75 | 113 | 5,995 | — |
| AXHidden (application) | 读应用是否被隐藏 (application_is_hidden / 快照 hidden_by_pid) | application 元素 | 200 | 200/200 | 15 | 12 | 27 | 120 | — |
| AXFocusedWindow (application) | 读应用当前焦点窗口 (focused_window_of) | application 元素 | 200 | 200/200 | 29 | 31 | 46 | 82 | — |
| AXFocusedApplication (system-wide) | 读系统级当前焦点应用 (system_wide_focused_window 的入口) | 系统级元素 | 200 | 0/200 | 0.25 | 0.00 | 1.0 | 1.0 | -25204×200 |
| AXEnhancedUserInterface (application) | 读应用动画抑制开关 (with_enhanced_ui_disabled 前后各读一次) | application 元素 | 200 | 200/200 | 16 | 11 | 33 | 55 | — |
| AXMinSize (window) | 读最小尺寸 (WindowLimits.min_*) | window 元素 | 200 | 0/200 | 12 | 11 | 13 | 54 | -25205×200 |
| AXMaxSize (window) | 读最大尺寸 (WindowLimits.max_*) | window 元素 | 200 | 0/200 | 13 | 13 | 16 | 26 | -25205×200 |
| AXPosition (window) | 读窗口原点 (frame) | window 元素 | 200 | 200/200 | 17 | 15 | 30 | 37 | — |
| AXValueGetValue CGPoint | 把已读到的 AXPosition AXValue 解码成 CGPoint (frame) | AXValue（无系统调用） | 200 | 200/200 | 0.01 | 0.00 | 0.00 | 1.0 | — |
| AXSize (window) | 读窗口尺寸 (frame) | window 元素 | 200 | 200/200 | 15 | 13 | 29 | 93 | — |
| AXTitle (window) | 读窗口标题 (LiveWindow.title) | window 元素 | 200 | 200/200 | 13 | 11 | 17 | 89 | — |
| AXSubrole (window) | 判定 AXStandardWindow (is_standard_window) | window 元素 | 200 | 200/200 | 13 | 13 | 15 | 20 | — |
| AXIdentifier (window) | 区分辅助面板 (LiveWindow.identifier) | window 元素 | 200 | 0/200 | 12 | 12 | 15 | 25 | -25212×200 |
| AXCloseButton (window) | 有标题栏判定 + 取关闭按钮元素 (has_titlebar, control_capabilities) | window 元素 | 200 | 200/200 | 16 | 16 | 20 | 38 | — |
| AXMinimizeButton (window) | 取最小化按钮元素 (control_capabilities) | window 元素 | 200 | 200/200 | 16 | 15 | 19 | 29 | — |
| AXFullScreenButton (window) | 取全屏按钮元素 (control_capabilities / enter_fullscreen) | window 元素 | 200 | 200/200 | 14 | 14 | 16 | 25 | — |
| AXEnabled (button) | 按钮是否可用 (ControlAvailability.enabled) | 关闭按钮元素 | 200 | 200/200 | 14 | 14 | 18 | 24 | — |
| AXUIElementCopyActionNames (button) | 按钮是否支持 AXPress (button_supports_press) | 关闭按钮元素 | 200 | 200/200 | 20 | 17 | 31 | 203 | — |
| AXUIElementIsAttributeSettable AXPosition | 窗口是否可移动 (is_movable) | window 元素 | 200 | 200/200 | 26 | 28 | 42 | 71 | — |
| AXUIElementIsAttributeSettable AXSize | 窗口是否可缩放 (is_resizable) | window 元素 | 200 | 200/200 | 12 | 10 | 25 | 38 | — |
| AXUIElementIsAttributeSettable AXMinimized | 最小化能力 fallback (control_capabilities) | window 元素 | 200 | 200/200 | 9.8 | 10 | 12 | 17 | — |
| AXUIElementIsAttributeSettable AXFullScreen | 全屏能力 fallback (control_capabilities / enter_fullscreen) | window 元素 | 200 | 200/200 | 10 | 10 | 13 | 19 | — |
| AXMinimized (window) | 读是否最小化 (LiveWindow.is_minimized) | window 元素 | 200 | 200/200 | 10 | 10 | 12 | 17 | — |
| AXFullScreen (window) | 读是否原生全屏 (LiveWindow.is_full_screen) | window 元素 | 200 | 200/200 | 9.4 | 9.0 | 11 | 17 | — |
| _AXUIElementGetWindow | AX 元素 → CGWindowID (window_id_of，快照与 observer 全靠它) | window 元素 | 200 | 200/200 | 8.6 | 8.0 | 10 | 15 | — |
| AXUIElementGetPid | 读焦点窗口的归属进程 (focused_window_of) | window 元素 | 200 | 200/200 | 0.00 | 0.00 | 0.00 | 0.00 | — |
| AXWindows (window) [control] | 对照：AXWindows 只对 application 元素有意义 | window 元素 | 10 | 0/10 | 18 | 16 | 29 | 29 | -25205×10 |
| AXWindows (application, 10 windows) | 枚举成本随窗口数增长；快照对每个 pid 都付一次 | application 元素 | 20 | 20/20 | 211 | 200 | 241 | 381 | — |

### 2.3 写与动作

样本：普通写 50 次；最小化 25 个"最小化 / 还原"循环（每次只计时最小化那一次写，Dock 动画与还原在计时窗口之外）；全屏 3 个循环；关闭 10 个从未显示的离屏窗口（每个窗口只能关一次）。

| 接口 | 用途 | 目标 | 样本 | 成功 | 平均 µs | 中位 µs | p95 µs | 最大 µs | 错误码 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| set AXPosition (write) | 移动窗口：place 协议的第 1/3 步 | window 元素 | 50 | 50/50 | 36 | 35 | 58 | 82 | — |
| set AXSize (write) | 缩放窗口：place 协议的第 2 步 | window 元素 | 50 | 50/50 | 357 | 245 | 471 | 4,683 | — |
| place protocol (position+size+position) | SystemWindowWriter::run_protocol 的三次写入 | window 元素 | 50 | 50/50 | 265 | 161 | 186 | 5,217 | — |
| set AXEnhancedUserInterface false (write) | place 前关闭应用动画 (with_enhanced_ui_disabled)；本目标不支持该属性时的返回码也是真实成本 | application 元素 | 50 | 0/50 | 8.8 | 9.0 | 10 | 10 | -25208×50 |
| set AXEnhancedUserInterface true (write) | place 后恢复动画开关 | application 元素 | 50 | 0/50 | 13 | 13 | 17 | 35 | -25208×50 |
| place with enhanced-UI disabled (composite) | 真实 place 路径：读开关 → 关 → position+size+position → 恢复 → 读回确认 | application + window | 50 | 50/50 | 275 | 188 | 242 | 4,386 | — |
| set AXMinimized true (write) | 最小化：minimize 的首选路径 | window 元素 | 25 | 25/25 | 279,238 | 288,915 | 305,894 | 314,692 | — |
| set AXFullScreen true (write) | 全屏：按钮不可用时的属性写入 fallback | window 元素 | 3 | 3/3 | 28,057 | 25,085 | 49,669 | 49,669 | — |
| set AXMain true (write) | activate()：把窗口设为主窗口 | window 元素 | 50 | 50/50 | 110 | 95 | 166 | 213 | — |
| set AXFocused true (write) | activate()：把键盘焦点给窗口 | window 元素 | 50 | 50/50 | 41 | 39 | 51 | 70 | — |

动作（`AXPress` / `AXRaise`）:

| 接口 | 用途 | 目标 | 样本 | 成功 | 平均 µs | 中位 µs | p95 µs | 最大 µs | 错误码 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| AXRaise (action) | 把窗口提到应用内最前 (raise) | window 元素 | 50 | 50/50 | 40 | 38 | 59 | 72 | — |
| AXPress AXMinimizeButton (action) | 本行样本全是**对已最小化窗口的 no-op press**，不代表真实路径；真实窗口 press 见下方更正 | 最小化按钮元素 | 25 | 25/25 | 3,460 | 426 | 3,274 | 72,753 | — |
| AXPress AXFullScreenButton (action) | 进入/退出原生全屏的首选路径 | 全屏按钮元素 | 3 | 3/3 | 51,803 | 48,176 | 106,258 | 106,258 | — |
| AXPress AXCloseButton (action) | 关闭窗口：close 的唯一路径 | 关闭按钮元素 | 10 | 10/10 | 5,814 | 1,031 | 18,312 | 18,312 | — |

> **更正（2026-11-25）**：`AXPress AXMinimizeButton` 的 426 µs 是**对已最小化窗口的 no-op press**；对真实窗口 press 要等 Dock 动画，阻塞 **552–575 ms**，daemon 的 0.5 s 消息超时会让它返回 `kAXErrorCannotComplete`（-25204，动作仍已生效）。证据：`/tmp/minverify/REPORT.md`。任何把 `AXPress` 放同步路径的结论都必须以真实窗口为样本。

### 2.4 通知

| 接口 | 用途 | 目标 | 样本 | 成功 | 平均 µs | 中位 µs | p95 µs | 最大 µs | 错误码 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| AXObserverCreate + run loop source | 为一个应用建通知观察者 (ObserverWorker::observe_one) | pid | 20 | 20/20 | 45 | 6.0 | 16 | 779 | — |
| AXObserverAddNotification AXWindowMoved (window) | 按窗口注册移动通知 (register_windows_in) | window 元素 | 50 | 50/50 | 100 | 93 | 168 | 177 | — |
| AXObserverAddNotification AXWindowCreated (application) | 按应用注册新窗口通知 (observe_one) | application 元素 | 50 | 50/50 | 58 | 57 | 65 | 74 | — |
| AXWindowMoved delivery | 移动通知从写入返回 → 回调执行 (observer 事件路径) | pid 通知回调 | 25 | 25/25 | 33,324 | 33,301 | 41,166 | 42,708 | — |
| AXWindowResized delivery | 缩放通知从写入返回 → 回调执行 | pid 通知回调 | 25 | 25/25 | 33,310 | 33,353 | 33,932 | 33,954 | — |

`AXWindowMoved` / `AXWindowResized` delivery 的样本是"写入返回 → 回调执行"的完整等待，因此 33 ms 就是投递延迟本身。冷调用一次 `AXWindowResized delivery` 在 1.5 s 内没有回调（记为失败，warm-up 后全部成功），说明刚注册时的第一条通知可能丢失。

### 2.5 复合路径

这些行是生产代码真正调用的形状，不是单次调用。

| 接口 | 用途 | 目标 | 样本 | 成功 | 平均 µs | 中位 µs | p95 µs | 最大 µs | 错误码 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| read_facts (composite) | 一次读全 AXWindowFacts：AXMinSize+AXMaxSize+AXPosition+AXSize+AXTitle+AXSubrole+AXIdentifier+AXCloseButton+2×IsSettable+AXMinimized+AXFullScreen | window 元素 | 50 | 50/50 | 193 | 187 | 265 | 268 | — |
| locate_window (composite) | CGWindowID → pid → application 元素 → AXWindows → 逐个 _AXUIElementGetWindow 匹配 | pid + window id | 50 | 50/50 | 100 | 98 | 111 | 135 | — |
| control_capabilities (composite) | locate_window + AXCloseButton/Minimize/FullScreen + AXEnabled + 2×IsSettable + AXFullScreen | pid + window id | 50 | 50/50 | 371 | 249 | 317 | 5,830 | — |
| focused_window (composite, production order) | AppKit frontmost pid → application 元素 → AXFocusedWindow → _AXUIElementGetWindow → AXUIElementGetPid | 系统焦点 | 50 | 50/50 | 54 | 36 | 78 | 606 | — |
| system_wide focus (composite, fallback) | 系统级元素 → AXFocusedApplication → AXFocusedWindow → _AXUIElementGetWindow | 系统级 | 50 | 0/50 | 0.36 | 0.00 | 1.0 | 6.0 | -25204×50 |
| focused_window (composite, helper frontmost) | 同一个生产读取在「前台应用能回答 AXFocusedWindow」时的耗时 | 系统焦点 | 50 | 50/50 | 79 | 72 | 111 | 114 | — |
| full snapshot AX part (composite) | 一个快照代：对每个在屏 pid 建元素、AXWindows、逐窗口 _AXUIElementGetWindow + read_facts 的 12 次读 | 全部在屏应用 | 10 | 10/10 | 24,878 | 22,733 | 33,233 | 33,233 | — |

`read_facts` 把 `-25205` / `-25212` 计为成功（生产把它们映射成 `None` 并继续），只有超时 / 权限 / 其他错误才算失败。

### 2.6 跨应用支持矩阵：读不到 vs 确实没有

同一套读，打在用户正在运行的每个应用上（只读，不写、不移动）。`results/ax-support-matrix-2026-11-25.json` 是完整 JSON；每个窗口另有 `AXUIElementCopyAttributeNames` 的结果。

| 应用 | subrole | AXWindows | AXMinSize | AXMaxSize | AXIdentifier | AXCloseButton | AXEnhancedUserInterface | 属性数 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Telegram | AXStandardWindow | 0 / 1 | -25205 | -25205 | 0 | 0 | true | 29 |
| FlClash | AXStandardWindow | 0 / 1 | -25205 | -25205 | 0 | 0 | false | 29 |
| Activity Monitor | AXStandardWindow | 0 / 1 | -25205 | -25205 | 0 | 0 | false | 29 |
| Google Chrome | AXStandardWindow | 0 / 1 | -25205 | -25205 | -25212 | 0 | true | 28 |
| Terminal | AXStandardWindow | 0 / 1 | -25205 | -25205 | 0 | 0 | false | 29 |
| 微信 | AXStandardWindow | 0 / 1 | -25205 | -25205 | -25212 | 0 | true | 28 |
| Notification Center | AXUnknown | 0 / 4 | -25205 | -25205 | -25212 | -25212 | false | 28 |
| spool（自己的 overlay） | AXSystemDialog | 0 / 5 | -25205 | -25205 | -25212 | -25212 | false | 28 |
| Window Server | — | -25204 | — | — | — | — | -25204 | 0 |
| Ghostty | — | 0 / 0（CG 有 3 个在屏窗口） | — | — | — | — | 0 / false | 0 |
| Orca | — | 0 / 0（CG 有 2 个在屏窗口） | — | — | — | — | 0 / true | 0 |

区分方法：

| 现象 | 含义 | 判定 |
| --- | --- | --- |
| `-25205` 且属性不在 `AXUIElementCopyAttributeNames` 里 | 这个元素类型**确实没有**这个属性 | 不要重试。`AXMinSize` / `AXMaxSize` 在本机所有应用都属此类 |
| `-25212`（noValue），属性在 names 里 | 属性存在，但当前没有值（无标识符、无焦点窗口、对话框没有关闭按钮） | **确实没有**，是合法答案；`focused_window_of` 把它当 `Ok(None)` 是对的 |
| `0` + 空数组 | AX 成功但没有给出任何窗口 | **读不到**，不是"应用没有窗口"：Orca / Ghostty 的 CG 窗口看得见、AX 看不见 |
| `-25204`（cannotComplete）且耗时接近 500 ms | 应用在 500 ms 内没有应答 | **读不到**（忙 / 挂起 / 权限被撤销）。本次所有窗口级读都没有出现；系统级 `AXFocusedApplication` 是立即返回 `-25204`，不是超时 |
| `-25201` / `-25202`（invalid UI element） | 缓存的元素已失效 | **读不到**，重新 `locate_window`。实测进入原生全屏后窗口元素身份会变，旧元素立刻变 `-25202` |
| `-25211`（apiDisabled） | TCC 权限被撤销 | 全局失败 |

## 3. 结论：什么能上热路径

**可以同步、放在按需 / 事件路径（几十 µs 量级）**

- `_AXUIElementGetWindow`（8.6 µs）、`AXUIElementGetPid`（0 µs）、`AXValueGetValue`（0 µs）：本地映射，没有 AX 往返。
- `AXIsProcessTrusted`（0.4 µs）、`AXUIElementCreateApplication`（0.1 µs）、`AXUIElementSetMessagingTimeout`（0 µs）：包装开销可以忽略。
- 单个窗口属性读（9–20 µs）与 `IsAttributeSettable`（10 µs）：按下 / 悬停时读一两个字段没有问题。
- 焦点快路径 36–54 µs：`ApplicationActivated` 后立即读一次，完全够用。

**只能异步或按趟读（数百 µs 到数 ms）**

- `AXWindows`（75 µs 中位，尾部 6 ms）：每个 pid 一次的快照级调用，不能放进每帧或每次指针移动。
- `read_facts`（187 µs 中位）：一个窗口一趟，不能对全部窗口在每个交互帧里做。
- 整个快照（22.7 ms 中位、33.2 ms p95）：只能在后台线程按代生成；任何"按下时等一个新鲜快照"的设计都会输给输入延迟预算。
- `control_capabilities`（249 µs 中位、尾部 5.8 ms）：reconcile 边界一次可以，交互路径不行。

**只能发出去、绝不等待（毫秒级）**

- `AXMinimized` 写：289 ms 中位（阻塞到动画结束）。
- 全屏按钮 press：48 ms 中位；`AXFullScreen` 属性写：25 ms。
- 关闭按钮 press：1 ms 中位、18 ms p95。
- `AXSize` 写（245 µs 中位、4.7 ms 最大）和 `place` 协议（161 µs 中位）：每趟布局一次可以，逐帧跟随不行 —— 交互跟随要么靠 stand-in/proxy，要么接受落帧。

**应该由 CoreGraphics 承担**

- 只要位置 / 尺寸 / 层 / 是否在屏：CGWindowList 一行就够，不需要 AX，也不需要 AX 授权。
- 遮挡顺序（Slot Drag 的 z-order）：必须用 CG 的 on-screen 列表；AX 的 `AXWindows` 顺序不可靠且对 Orca/Ghostty 为空。
- 窗口身份（CGWindowID ↔ 窗口）：仍然必须经过 `_AXUIElementGetWindow`，但可以只对"CG 已经认定存在"的窗口做。

**读不到 vs 确实没有**见 2.6。一句话：错误码 + `AXUIElementCopyAttributeNames` 能区分"没有这个属性"与"这次读不到"；而"成功但空数组"必须先当作"读不到"，直到别的事实源（CG）证明它确实没有窗口。

## 4. 方法学与 caveat

- **单机、单屏、单目标应用。** 所有读 / 写都打在一个空闲的 accessory AppKit 窗口上；这代表"健康的本机应用"，不代表 Electron / 大型应用（Orca 在本机就是 0 个 AX 窗口、Ghostty 也是 0，原因未在本次测量里确认）或忙碌应用。快照的长尾（单次 `AXWindows` 6 ms、`control_capabilities` 5.8 ms）来自真实应用，而不是目标窗口。
- **样本量**：读 200、control 10、写 50、最小化 25 循环、全屏 3 循环、关闭 10（离屏一次性窗口）、通知注册 50、投递 25、快照 10（另有 1 次冷跑丢弃）。全屏与关闭的样本数受"会创建 Space / 窗口只能用一次"限制，只能给量级，不能给稳定 p95。
- **冷启动与长尾**：每个目标对象的第一次调用明显更贵。冷调用（丢弃前的那一次）：`focused_window` 复合 16.0 ms、`set AXSize` 1.16 ms、`AXEnabled` 459 µs、`AXWindows` 100 µs、`locate_window` 203 µs；而中位数是 36 µs、245 µs、14 µs、75 µs、98 µs。守护进程常驻时这些冷代价只付一次，但"刚启动就立刻快照"会看到它们。
- **测量期间 daemon 在跑。** 用户 daemon（pid 29310）持续读取全部窗口，属于真实负载的一部分，但会让 AX 服务器的排队时间随它的快照周期波动；同一台机器上单独复测可能有 ±20% 的漂移。没有停 daemon（任务要求），也没有运行 probe 或测试。
- **AX 目标应用忙闲**：目标应用空闲；AX 调用是同步 IPC，应用主线程忙时耗时直接抬高（500 ms 上限）。本机没有观察到窗口级读超时，但 `AXWindows` 的 6 ms 尾部说明这种风险真实存在。
- **权限**：夹具继承终端 / Claude Code 的 Accessibility 授权（`AXIsProcessTrusted = true`）。没有改任何 TCC 条目。
- **副作用**：写 / 动作只涉及自建进程的窗口；最小化 / 全屏 / 关闭会让那个临时应用在 Dock 与一个临时 Space 里出现几次；结束后进程被 SIGTERM 关闭，前台应用恢复为测量前的那一个。没有移动指针，没有向微信 / Orca 写入任何东西（对它们只做了只读的属性矩阵，且矩阵运行时它们本来就在被 daemon 读）。
- **计时**：`DispatchTime.uptimeNanoseconds`，单位 µs；表中 mean / p50 / p95 / max 都是单次调用耗时，不含两次采样之间的节奏等待（最小化 / 全屏的等待在计时窗口之外）。
- **未实测**：`AXFrontmost` / `AXHidden` 的写（会真的隐藏用户应用，无法安全测）、`AXFocusedWindowChanged` 通知的投递、跨 Space 窗口的 AX 行为、多显示器下的重定位成本。`AXFrontmost` 只出现在 `set_application_hidden` 里，属于 hide 应用路径，本次没有触发。

## 5. 复现

```sh
# 编译（一次性夹具，不属于 crate）
swiftc -O -swift-version 5 .scratch/ax-api-survey/ax_probe_target.swift  -o /tmp/ax-survey/ax_probe_target
swiftc -O -swift-version 5 .scratch/ax-api-survey/ax_probe.swift          -o /tmp/ax-survey/ax_probe
swiftc -O -swift-version 5 .scratch/ax-api-survey/ax_probe_support.swift  -o /tmp/ax-survey/ax_probe_support
swiftc -O -swift-version 5 .scratch/ax-api-survey/ax_probe_enhanced_ui.swift -o /tmp/ax-survey/ax_probe_enhanced_ui

# 主表（约 65 s；会短暂抢焦点、最小化 / 全屏一个临时窗口，结束时还原前台应用）
/tmp/ax-survey/ax_probe --target /tmp/ax-survey/ax_probe_target \
  --out .scratch/ax-api-survey/results/ax-probe-2026-11-25.json \
  --daemon "spool run pid 29310 running during the run"

# 只读的跨应用属性矩阵
/tmp/ax-survey/ax_probe_support --out .scratch/ax-api-survey/results/ax-support-matrix-2026-11-25.json

# enhanced-UI 写路径（需要 --pid 指向一个读出为 true 的应用；脚本会还原原值）
/tmp/ax-survey/ax_probe_enhanced_ui --pid <pid> --cycles 10 \
  --out .scratch/ax-api-survey/results/ax-enhanced-ui-<app>-2026-11-25.json
```

`--quick` 会把读样本降到 12、写降到 8，用于验证夹具本身（不用于结论）。
