# 窗口移动/缩放动画来源：能否把「屏外瞬时」和「屏内动画」拆开

> 2026-11-27，只读调研。基线 `main` `90bf2794`（worktree `wxxxcxx/move-anim-research`）。
> 方法：仓库源码逐行追踪 + 仓库内已有的一手实测记录（`/tmp` / `.scratch` 的探针数据），以及 Apple 官方 API 契约与本机 SDK 头文件核查。
> 本轮没有改产品代码、没有碰桌面、没有跑真机；任何未证实的 macOS 行为在文末列为「未确认」。

## 0. 一句话结论

**Spool 对外部窗口没有自己做补间：屏幕上看到的移动/缩放来自目标应用响应 AX `AXSize`/`AXPosition` 写入时的表现（尤其 `AXEnhancedUserInterface` 开启时的应用侧动画/异步布局），Spool 自己刻意用 `with_enhanced_ui_disabled` 在每次写入前后压制它；因此「屏外瞬时 + 屏内保留动画」在现有架构下可以直接拆：在 `WindowWriting` 上区分 park/restore 与屏内 place，分别决定是否进入 enhanced-UI 抑制（若目标动画由 Apple 系统级 WindowServer 补间产生而非应用 enhanced UI，则仅靠这个开关拆不开，见 §5 未确认项与验证方案）。**

owner 的「macOS 默认会补间窗口移动」与本仓库实测并不完全同一件事：普通 AppKit 窗口的 AX 写入 **1–10 ms 就读回、AX 没有动画中间值**（`.scratch/standin-spaces/issues/06-startup-fault-noise.md:20`、`.scratch/standin-spaces/spec.md:160`）；可见的平滑过渡只在应用侧的 enhanced UI / 开窗动画里量到（`.scratch/window-flash/report.md:66`：应用开窗时自己的缩放动画约 140 ms；`.scratch/split-handle-bounds/issues/06-disable-animation-when-restoring-from-proxy.md`：`place_interactive` 绕过 guard 时窗口从屏外恢复有可见滑动/拉伸动画，改走普通 `place` 后消失）。**对「谁产生动画」的判断是：Spool 代码里没有逐帧写真实窗口、没有模拟拖拽、没有私有 SLS/CGS 移动、没有对外部窗口的 Core Animation；动画只可能来自接收 AX 写入的进程或系统对写入的处理，而不是 Spool 自己。** Apple 官方文档与本机 SDK 头文件并没有把 AX setter 文档化为动画（无 `animated` 参数、无插值承诺）；AppKit 文档化了的平滑 resize 是调用进程自己 `NSWindow` 的 opt-in `setFrame:display:animate:`（§4）。

## 1. 三条路径的代码定位

### ① 移出屏幕外（park）

- 几何：`calculate_offscreen_rect()` 把真实窗口放到当前显示器边界外（默认 `bottom-right`：原点为 `screen.origin + size - 1`，`crates/spool-domain/src/layout.rs:225-250`；配置默认 `OffscreenCorner::BottomRight` 见 `crates/spool-domain/src/config.rs:160,181`）。
- 决策：布局的 `LayoutEffect::SnapshotProxy` / `ParkedRealWindow` 都携带 `offscreen_rect`（`crates/spool-domain/src/layout.rs:90-96, 106-110, 729-731`）。
- 写入：`write_effect()` 对两种 effect 都调用 `writer.park(window_id, offscreen_rect)`（`crates/spool-domain/src/layout.rs:729-741`）。
- Trait 默认：`WindowWriting::park()` 只是 `place(..., clamping=false)`（`crates/spool-domain/src/ports.rs:521-523`）。
- 平台实现：`SystemWindowWriter` 没有 override `park`，因此 park 走 `place()` → `place_frame()` → `run_protocol()`（`crates/spool-platform/src/system_window_writer.rs:148-155, 96-140`）。
- 新窗口首帧的 park 走 `PlannedWindowWrite::Cover` → `place_for_pid(pid, park_at, false)`（`crates/spool-daemon/src/engine_host/reconcile.rs:232-235`）。
- 交互 resize 时的 offscreen resize 走 `park_interactive()`（`crates/spool-daemon/src/standin_host.rs:270`），它落到 `place_interactive()`（`crates/spool-domain/src/ports.rs:524-526`）。

### ② 屏内移动

- 布局的 `LayoutEffect::PlaceRealWindow(frame)` → `writer.place(window_id, frame, false)`（`crates/spool-domain/src/layout.rs:716-728`）。
- 通用 `place()` / `place_for_pid()` / `place_off_space()` 都在同一个 `place_frame[_for_pid]()` 里收口（`crates/spool-platform/src/system_window_writer.rs:148-180`）。
- 分割把手拖拽落地走 `apply_interactive_layout`；真实窗口之间的连续 resize 用 `place_interactive()`（`crates/spool-daemon/src/engine_host/standin_controls.rs:1401`、`crates/spool-domain/src/layout.rs:1259-1289`）。若上一效果是 parked proxy，则强制走普通 `place`（历史修复，见 `.scratch/split-handle-bounds/issues/06-disable-animation-when-restoring-from-proxy.md`）。
- 替身控件「reveal」也走 `place_interactive()`（`crates/spool-daemon/src/engine_host/standin_controls.rs:1401`）。

### ③ 放大缩小（resize）

- 与移动共用一条 `run_frame_protocol()`：写顺序固定为 **size → position → size**（`crates/spool-platform/src/system_window_writer.rs:284-302`，测试 `:357-371`；原因：macOS 把 size 钳到窗口「当前所在显示器」，先移动后写 size 会按旧屏钳一次）。
- 因此 resize 与 move 在同一个 AX 写入请求里完成，平台层没有把「放大缩小」与「移动」拆成两套 API。
- 交互 resize 的目标是同一个 `place_interactive()` / `park_interactive()`（见②）；settled resize 走 `place()`。
- 浮窗几何命令的 resize 走 `write_floating_frame()` → `place()`（`crates/spool-daemon/src/engine_host.rs:1644-1658`）。

### 共同终点：唯一的真实窗口写入机制

所有三条路径最终都调用 `accessibility::set_size()` / `set_position()`（`crates/spool-platform/src/system_window_writer.rs:76-84`），它们构造 `AXValue(CGPoint/CGSize)` 并调用 `AXUIElementSetAttributeValue`（`crates/spool-platform/src/accessibility.rs:985-1005`）。写入外层统一包 `with_enhanced_ui_disabled(pid, ...)`（`crates/spool-platform/src/system_window_writer.rs:135-137, 189-191`；实现 `crates/spool-platform/src/accessibility.rs:237-280`：按 pid 加锁，读应用级 `AXEnhancedUserInterface`，原值 true 则写 false，执行写入，恢复 true 并读回确认）。

**明确排除的机制**（全源码搜索，见 §4）：

- 没有逐帧写真实窗口位置/尺寸；`TransitionKind` 只有 `Instant`（`crates/spool-domain/src/layout.rs:15-47`），`TransitionPolicy` 只报告 from/to，不驱动写入。
- 没有为外部窗口合成鼠标拖拽；`CGEvent` 仅用于全局热键 tap 与 Space 切换手势（`crates/spool-platform/src/hotkeys.rs:219-251`、`crates/spool-platform/src/skylight.rs:442-475, 613-619`）；`warp_pointer` 用 `CGWarpMouseCursorPosition`，只动光标（`crates/spool-platform/src/system_desktop.rs:860-871`）。
- 没有对外部窗口用 SLS/CGS 移动或 transform：私有 `SLSMoveWindowsToManagedSpace` 只用于 Space membership 移动（`crates/spool-platform/src/window_space_worker/backend.rs:229-241`），`SLSGetWindowBounds` 等只用于读（仓库既有研究 `docs/reference/window-move-without-animation.md:134-198` 实测普通进程对外部窗口调用 SLS move/transform 返回 0 但不产生几何变化）。
- 没有对外部窗口做 Core Animation：Core Animation 只用于 Spool **自己的** overlay/替身控件的 opacity 与截图拉伸（`crates/spool-platform/src/overlay.rs:764-773, 995-997`、`crates/spool-platform/src/standin_controls.rs:289-292`）。替身/菜单 NSWindow 显式设 `NSWindowAnimationBehavior::None`（`crates/spool-platform/src/system_standin.rs:81,419`、`crates/spool-platform/src/standin_menu.rs:19,50`），这只影响 Spool 自有窗口，见 `docs/adr/0021-stand-in-switch-is-covered-and-instant.md`。

## 2. 动画到底由谁产生

### 2.1 Apple 的公开契约（一手）

- `AXUIElementSetAttributeValue` 的文档只说明「sets an attribute of an accessibility element」，`kAXPositionAttribute` / `kAXSizeAttribute` 是可用 `AXValue` 读写的应用窗口属性；官方 API 没有 `animated` 参数，也没有承诺系统将插值移动窗口。本机 SDK 的 `AXUIElement.h` / `AXAttributeConstants.h` 同样没有动画相关参数或说明（详见 §「一手来源」）。
- 因此 **AX 写入本身没有「系统默认补间」的契约**。Apple 对 AppKit 自身的 `-[NSWindow setFrame:display:animate:]` 才显式定义了 `animate:` 参数，而且那是调用进程**自己的** NSWindow（`docs/adr/0021-stand-in-switch-is-covered-and-instant.md` 与 `docs/reference/window-move-without-animation.md:11` 也明确：NSAnimationContext/NSWindow 属性不能控制外部应用窗口）。

### 2.2 仓库内的一手实测

1. **AX 写入没有中间值**：普通 AppKit 窗口的位置/尺寸在 1–10 ms 内读回最终值，没有观察到动画中间值；早先「窗口还在动画途中」的假设被实测推翻（`.scratch/standin-spaces/issues/06-startup-fault-noise.md:14-28`、`.scratch/standin-spaces/spec.md:158-161`）。
2. **enhanced UI 是可见动画的实际来源**：历史 bug 记录写明 `place_interactive`（不进 enhanced-UI guard）在 proxy → real 恢复时导致可见滑动/拉伸动画，改走普通 `place`（进 guard）后人工验收 PASS（`.scratch/split-handle-bounds/issues/06-disable-animation-when-restoring-from-proxy.md:9-35`、`.scratch/split-handle-bounds/evidence.json` 的 `manual_observations[1]`）。仓库无动画研究文档也把 `AXEnhancedUserInterface` 列为 Apple 契约之外的应用侧行为，并实测其写返回值不可信、必须读回（`docs/reference/window-move-without-animation.md:58-99`、`.scratch/ax-api-survey/ax-api-survey.md:21`）。
3. **应用自己的开窗动画独立于 AX**：新窗口刚出现时，AppKit 自己约 140 ms 的缩放动画围绕（被 Spool 改写后的）新 frame 继续播放；Spool 没有逐帧驱动它（`.scratch/window-flash/report.md:66, 176-178`）。这类动画不是 AX 移动补间。
4. **写本身的花费极低**：`place` 协议中位 161–275 µs（`.scratch/wm-research/window-management-comparison.md:23`、`.scratch/ax-api-survey/ax-api-survey.md:179-181`），不可能承载逐帧补间。

**判定**：Spool 看到的「平滑移动/缩放」= 目标应用（ enhanced UI / NSWindow 动画行为 / 开窗动画）对 AX 写入的响应，或系统对这些写入的处理；**不是** Spool 自己写的帧序列。对 owner 的说法的精确回答：对**用户用鼠标原生拖窗口**，macOS 确实有系统级的平滑跟随；但把这两条路径混同会误导——Spool 摆窗口用的是 AX 写入，仓库一手实测里这条路径没有系统级补间的证据，而 enhanced UI 的应用侧动画有明确的前后对照证据。若某应用在 enhanced UI 关闭后仍出现系统级补间，属于本轮未确认项（§5）。

## 3. 能否拆：屏外瞬时 + 屏内动画

**结论：结构性地可以拆，且 seam 已经存在；但要清楚「动画」在你想要保留的那一侧必须由谁产生。**

- `WindowWriting` 已经有五个语义不同的入口：`place` / `place_for_pid` / `place_off_space` / `place_interactive` / `park` / `park_interactive`（`crates/spool-domain/src/ports.rs:471-525`）。其中 park 有独立的 trait 方法，平台实现目前只是把它默认落到 `place`（`crates/spool-platform/src/system_window_writer.rs` 没有 override `park`）。
- 动画抑制目前不分路径：`place_frame()` 与 `place_interactive()` **都**调用 `with_enhanced_ui_disabled`（`crates/spool-platform/src/system_window_writer.rs:135,189`）。这就是「屏内想保留动画」时要拆的地方。
- `TransitionKind` / `TransitionPolicy` 已经在布局报告里携带 `(from, to, kind)`（`crates/spool-domain/src/layout.rs:15-47, 74-79`），但只报告、不驱动写入；可以用它表达「这次是屏外 park，策略=瞬时」与「屏内 place，策略=动画」，而不需要第二套写入路径。
- 风险：把 enhanced-UI guard 从屏内路径去掉，会让历史 bug（proxy→real 恢复的滑动/拉伸）回归；必须按「上一效果是否 parked proxy」区分（`crates/spool-domain/src/layout.rs:1663` 等处的 `last_applied` 投影），或者只在真正连续的 real→real 动画里放开。

### 最小改动清单（只列改哪里，不含实现）

1. **`crates/spool-domain/src/ports.rs:471-525`（WindowWriting trait）**：给写入入口增加「动画意图」的显式语义（例如给 `place`/`park` 增加 `TransitionKind`/动画意图参数，或新增区分 instant/animated 的方法）；保持 `park` 与 `place` 的调用点区分。
2. **`crates/spool-platform/src/system_window_writer.rs:96-194`（place_frame / place / place_interactive / run_protocol）**：把 `with_enhanced_ui_disabled` 变成按意图可选——park/restore 强制进入瞬时（抑制 enhanced UI），屏内移动/缩放按配置决定是否进入；`run_frame_protocol` 的 size→position→size 顺序不变。
3. **`crates/spool-domain/src/layout.rs:708-743`（write_effect）与 `:1259-1374`（交互 layout）**：把 effect（ParkedRealWindow / SnapshotProxy / PlaceRealWindow）与 transition 意图一起传给 writer；proxy→real 的回场必须仍按历史修复走瞬时。交互 layout 的具体选择点在 `crates/spool-domain/src/layout.rs:1335-1341`（`transition` 与 planned write 一起构造）；`crates/spool-daemon/src/engine_host/standin_controls.rs:1593-1631` 是写入器转发层，转发时不能丢掉意图。`crates/spool-daemon/src/engine_host/standin_controls.rs` 的 control grace 只管「控件动作期间跳过布局写入」，与动画意图是两件事，不要混用。
4. **`crates/spool-domain/src/restore.rs:721-802`（graceful_restore / write_frame）与 `crates/spool-daemon/src/engine_host.rs:875,896,1651`（各类恢复/撤销 write）**：所有「从屏外回来」的写入显式选瞬时；不要误把普通屏内 place 也变成瞬时。
5. **配置与策略 seam**：`crates/spool-domain/src/layout.rs:15-47` 的 `TransitionKind` 增加动画 kind（例如 `Animated`），`LayoutConfig` / `spool-config` 的 Lua 校验增加动画开关；不动 #108 的 `spaceSwitchAnimation`（那套是 Space 切换，不是窗口 frame 写入）。
6. **回声抑制 seam**：`arm_layout_echoes()` 消费 `result.transition`（`crates/spool-daemon/src/engine_host.rs:5659-5675`），`LayoutGeometryEcho::for_transition()`（`:173-199`）目前只从 `from`/`to` 推导位移与缩放、完全忽略 `kind`。屏内动画若产生中间帧，100 ms 时间窗的回声吸收会先吞掉这些中间事实，随后 Dirty Mark 可能在动画收敛前触发额外写入；需要在该 seam 区分 instant/animated 的抑制策略。
7. **测试 seam**：`crates/spool-domain/src/layout.rs` 的 recording writer/transition-policy 测试（如 `:3090-3135`）、`crates/spool-daemon/src/engine_host/tests.rs` 的 writer 假实现（`:721,755,787`），断言 park/restore 走瞬时、屏内连续 real→real 走动画；真机项只做人工验收（见 §5）。

注意：以上只回答「改哪里」；按任务约束本轮不实现、不改代码。

## 4. 一手来源清单

### 仓库源码（本轮逐行追踪）

- `crates/spool-platform/src/accessibility.rs:241-280, 985-1005`（AX 写入与 enhanced-UI guard）
- `crates/spool-platform/src/system_window_writer.rs:76-85, 96-194, 284-302`（唯一写入协议）
- `crates/spool-domain/src/layout.rs:15-47, 225-250, 708-743, 1259-1374`（park 几何、写入分流、transition seam）
- `crates/spool-domain/src/ports.rs:471-525`（WindowWriting 五入口）
- `crates/spool-domain/src/restore.rs:721-802`、`crates/spool-daemon/src/engine_host/reconcile.rs:232-235`（恢复写入）
- `crates/spool-daemon/src/standin_host.rs:270`、`crates/spool-daemon/src/engine_host/standin_controls.rs:1401, 1580-1635`（交互写入）
- `crates/spool-platform/src/hotkeys.rs:219-251`、`skylight.rs:442-475, 613-619`、`system_desktop.rs:860-871`（排除 CGEvent 拖拽 / SLS 移动）
- `crates/spool-platform/src/overlay.rs:764-773, 995-997`、`standin_controls.rs:289-292`、`system_standin.rs:81,419`、`standin_menu.rs:19,50`（排除外部窗口 Core Animation / 自有窗口动画开关）

### 仓库内已有的第一手实测/决策记录

- `.scratch/standin-spaces/issues/06-startup-fault-noise.md:14-28`；`.scratch/standin-spaces/spec.md:158-161`（AX 无中间值，1–10 ms 读回）
- `.scratch/split-handle-bounds/issues/06-disable-animation-when-restoring-from-proxy.md`；`.scratch/split-handle-bounds/evidence.json`（guard 缺失 → 可见动画，加上后人工 PASS）
- `.scratch/window-flash/report.md:66, 176-178`（应用自己开窗动画与 AX 写入的关系）
- `.scratch/ax-api-survey/ax-api-survey.md:21, 179-181`（enhanced-UI 写返回 -25208 但仍生效；写入耗时）
- `docs/reference/window-move-without-animation.md:52-99, 134-198`（Apple 契约不承诺 AX 动画；SLS move/transform 普通进程无效；未文档化属性限制）
- `docs/adr/0021-stand-in-switch-is-covered-and-instant.md`（InstantTransition；NSWindowAnimationBehavior 只作用于自有窗口）
- `.scratch/wm-research/window-management-comparison.md:20, 57-63, 76-88`（其它 WM 的 guard 与动画路径对照）

### Apple / SDK 一手资料（核查 macOS SDK 头文件与 Apple 官方文档）

1. **AX 写入是无动画参数的普通属性 setter**：Xcode SDK `.../MacOSX.sdk/System/Library/Frameworks/ApplicationServices.framework/Versions/A/Frameworks/HIServices.framework/Versions/A/Headers/AXUIElement.h:207-223` 的 `AXUIElementSetAttributeValue(element, attribute, value)` 文档原文是 "Sets the accessibility object's attribute to the specified value."（同文件 `:60` 的 "Prompting occurs asynchronously" 说的是授权弹窗，不是写入）。头文件中 "animat" 零命中；Apple 在线文档 https://developer.apple.com/documentation/applicationservices/axuielementsetattributevalue 同样没有动画、时长或插值承诺。
2. **`AXPosition` / `AXSize` 的定位**：同 SDK `HIServices.framework/.../Headers/AXAttributeConstants.h:609-641` — "The global screen position of the top-left corner of an element. Value: An AXValueRef with type kAXValueCGPointType... Writable? Generally no. However, some elements that can be moved by the user through direct manipulation (like windows) should offer a writable position attribute." 尺寸条目同理（`kAXValueCGSizeType`；`AXValue.h:38-39` 定义包装类型）。二者都没有动画语义说明。
3. **AppKit 的动画是显式 opt-in、且属于接收进程自己的窗口**：Apple 文档 https://developer.apple.com/documentation/appkit/nswindow/setframe(_:display:animate:) 原文 "Sets the origin and size of the window's frame rectangle, with optional animation..."；参数 "Specifies whether the window performs a smooth resize. true to perform the animation, whose duration is specified by animationResizeTime." 本机 SDK `AppKit.framework/.../Headers/NSWindow.h:361-369` 同样写明 `setFrame:display:animate:` 在 `animateFlag == NO` 时等价于普通 `setFrame:display:`，`YES` 时才做 smooth resize，时长由 `-animationResizeTime:` 给出（文档 https://developer.apple.com/documentation/appkit/nswindow/animationresizetime(_:) 说默认 0.20 s，且可因 macOS 版本而异）。`setFrameOrigin(_:)` / `setContentSize(_:)` 的文档没有动画措辞。`NSAnimatablePropertyContainer` 文档（https://developer.apple.com/documentation/appkit/nsanimatablepropertycontainer）说明只有向 `animator` 代理发 setter 才触发隐含动画；`NSAnimationContext.h` 写明 `allowsImplicitAnimation` 默认是 `NO`。**这些 API 都是调用进程操作自己的 `NSWindow`，不能用来控制外部应用窗口。**
4. **私有 CGS 符号存在但没有公开契约**：`MacOSX.sdk/System/Library/Frameworks/CoreGraphics.framework/Versions/A/CoreGraphics.tbd` 的符号表能找到 `CGSSetWindowTransform`、`CGSMoveWindow`、`CGSMoveWindowWithGroup`、`CGSSetWindowAnimationProgress`、`CGSPackagesSetWindowDragTransform`；全 SDK 的 `.h` 中查不到这些名字，没有一手文档说明其动画语义。`CGEvent.h:41-58,347-353` 只描述事件投递（"posts the specified event immediately before any event taps instantiated for that location"），零 "animat" 命中；HIG（https://developer.apple.com/design/human-interface-guidelines/windows）只说用户可以通过拖动边框移动/缩放窗口，Core Animation 指南只说它位于 AppKit 之下，**都没有 WindowServer 对窗口移动做插值的声明**。

**对 owner 说法的一手证据判定**：Apple 一手资料里没有「AX 写入默认会补间」的声明；结论应是「AX 写入**未被文档化为动画**，按瞬时/未规定处理」，而不是「已证明系统绝不补间」——契约沉默不等于渲染路径证明。反过来，「系统默认会补间」如果指的是用户原生拖拽（HIG 的拖动窗口）或 AppKit 自己的 `setFrame:display:animate:`（opt-in，默认 0.2 s smooth resize），那确实存在，但那是不同机制。仓库里 enhanced-UI guard 的前后对照（§2.2）是「哪些可见动画能被 Spool 的写入开关影响」的最强本地证据。

## 5. 风险与未确认项

1. **未确认（最重要）**：在一个具体应用上，关闭 `AXEnhancedUserInterface` 之后是否还存在**系统级** WindowServer 补间——即 owner 所说的「macOS 默认补间」。本轮没有占桌面做真机对照实验；仓库一手数据显示普通 AppKit 窗口 AX 写入无中间值，但不足以覆盖所有应用/所有 macOS 版本。判定方法：在同一应用上分别以 guard 开/关写同一个跨屏位移，用 60 fps CG bounds 轨迹看是否有中间帧（不是看 AX 回显，见 memory「Restore: WindowServer vs AX」）。**需要真机验证时先回报，不能自己占桌面。**
2. **guard 的可靠性**：`AXEnhancedUserInterface` 是未文档化属性；setter 可能返回 `-25208` 却生效，也可能不支持；生产代码已用 readback 兜底（`crates/spool-platform/src/accessibility.rs:256-274`），但「应用侧动画是否真的被关掉」仍需逐应用人工确认。
3. **动画的副作用**：屏内放开 guard 会让写入变成可能异步/被合并；布局的回声抑制（100 ms 时间窗）与 `(from, to)` 核对、control grace 都要重新评估，否则动画中间帧可能被当成用户拖动或写入失败。
4. **替身切换次序**：ADR-0021 的「先覆盖后撤离」对不同 transition kind 必须保持；不能因为引入动画就把 cover-first / reveal-first 次序改掉。
5. **#108 空间动画隔离**：本任务不碰 `spaceSwitchAnimation` / `DockSwipeStep`；屏内窗口动画若需要合成输入（类似 Space 过渡）属于另一个 feature，不应混进这里的 `WindowWriting` seam。
6. **不扩大到最后落地**：本报告只给拆分方案与改动点，未做实现、未跑 `cargo test` / `swift test`（调研任务不需要），真机项全部留待人工验收。
