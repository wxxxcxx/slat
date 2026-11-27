# 其它窗口管理器如何对「别的 App 的真实窗口」做移动/缩放动画

> 2026-11-27，只读调研。分支 `wxxxcxx/research-wm-window-anim`，基线 `main` `c75b188c`。
> 方法：优先读一手源码（GitHub raw，按 `file:line` 定位）与官方文档；`w-research` 的「一手来源优先」原则。没有改代码、没有碰桌面、没有跑真机。
> 范围：macOS（yabai / Rectangle / Hammerspoon / Amethyst / AeroSpace）、Windows（DWM / Snap / FancyZones / komorebi）、Linux（KWin / Mutter / Hyprland / sway / swayfx / i3 / picom）。
> 二手来源（博客、issue）只作补充并标注；查不到一手证据的写「未核实」。

## 0. 一句话结论

**能不能对「别的进程的真实窗口」做真动画，取决于你是否拥有合成器（compositor / display server）。Wayland 合成器和 Windows 的 DWM 在系统内部拥有窗口画面；macOS 的 WindowServer 不属于任何第三方，所以 macOS 上的第三方 WM 只有三条路：让目标 App 自己动（不可控）、自己按帧写 AX（Rectangle/Hammerspoon）、或自己画一个截图替身并让真实窗口瞬间到位（yabai；Windows 的 komorebi 是同类）。没有一条是「对真实窗口调用某个动画 API」。**

对 spool 的直接含义：当前 `place_animated`（保留目标 App 的 `AXEnhancedUserInterface` 动画）是第 1 条路的变体，**所有受调查的 WM 都没有把它当作动画机制**，因为它不可控、逐 App 不一致。要可控的「屏内动画 + 屏外瞬时」，可执行的是「Spool 自己的替身 overlay 动画」（复用现有 SnapshotProxy/stand-in）或「Spool 自己按帧写 AX」（Rectangle/Hammerspoon 路线）；私有 SLS 直接动真实窗口已被本仓库实测否掉，yabai 的 transform 只作用于它自己的代理窗口。

## 1. 总表

| 对象 | 平台 | 对其它进程真实窗口做动画？ | 机制 | 粒度 / 时长 | 主要代价与副作用 |
| --- | --- | --- | --- | --- | --- |
| **yabai** | macOS | **是（视觉上）** | 截图 + 自建 SLS proxy 窗口；`SLSTransactionSetWindowTransform` + alpha，CVDisplayLink 驱动；真实窗口**立即**到终点 | 可配 `window_animation_duration` / `window_animation_easing`；显示链路帧率 | Screen Recording + **SIP 部分关闭** + scripting addition 注入；代理/真实窗口切换需同步；崩溃后真实窗口已在终点 |
| **Rectangle 2.0.5** | macOS | **是（实验性，默认关）** | 自己补间：60–120 fps 反复写 AX `AXPosition`/`AXSize`，写时关闭 enhanced UI | 默认 0.24 s（`WindowAnimationCurve.duration`），曲线内置 | 每帧一次 AX 写；读回、恢复、per-app 特例；约 900 行 animator；默认不启用 |
| **Hammerspoon** | macOS | **是（默认开）** | Lua 17 ms 定时器 + `quadOut`，每帧调 `_setFrame`（内部 3 步 AX 写并关 enhanced UI） | 默认 0.2 s，可 0 关闭 | 每帧写真实窗口；终端/离屏/贴边窗口自动不动画；无读回 |
| **Amethyst / Silica** | macOS | 否 | AX `size→position→size`，写入时关 enhanced UI | 瞬时 | 无动画代码 |
| **AeroSpace** | macOS | 否（刻意） | AX 写入，`disableAnimations` 显式关 enhanced UI；不用私有 API、不要求关 SIP | 瞬时 | 无 |
| **Magnet / Spectacle** | macOS | 否（Magnet 闭源；Spectacle 无动画） | 与 Spectacle 同源的 AX 写入 | 瞬时 | 未逐行核（闭源/归档） |
| **Windows Snap / DWM** | Windows | 系统自身的 snap/minimize 有动画 | DWM 合成 + Shell 内部实现 | 系统决定 | **没有公开 API**让第三方请求「动画这个外部 HWND 的几何」 |
| **FancyZones** | Windows | 否 | `SetWindowPlacement`（`WPF_ASYNCWINDOWPLACEMENT`） | 瞬时 | 无 |
| **komorebi** | Windows | **是（默认关）** | ghost = DWM thumbnail / 快照 + layered host 窗口；真实窗口 cloak 后瞬间 resize；旧路径逐帧 `move_window` | 默认 250 ms / 60 fps / Linear，可配 | DWM thumbnail；cloak 外部 HWND 需未文档化 `IApplicationView::SetCloak`；ghost 内容是静态图 |
| **KWin** | Linux（X11+Wayland） | **是**（作为合成器） | 合成器逐帧变换窗口 quads（wobblywindows）；几何本身立即下发 | 效果自定；wobbly 只挂用户拖动 | 必须拥有合成器；无内建「程序化移动补间」 |
| **Mutter** | Linux/Wayland | **是**（actor 层） | `MetaWindowActor` 在 Clutter scene graph；几何经 `meta_window_move_resize_internal` | Shell/扩展控制 | 没有跨进程动画 API，全在进程内 |
| **Hyprland** | Linux/Wayland | **是** | `CAnimatedVariable<Vector2D>` 的 `realPosition`/`realSize` + `windowsMove` 动画节点 | 配置 duration/curve | 合成器拥有 surface；客户端只收 configure |
| **sway** | Linux/Wayland | 否 | transaction 里直接设 scene node 位置 | 瞬时（200 ms 等 ack） | 无动画代码 |
| **swayfx** | Linux/Wayland | **是**（fork） | 定时器 + `ease_out_cubic` + 每帧 `get_animated_value` 后重排 | `animation_duration_ms` 0–5000 | 需用 fork |
| **i3** | Linux/X11 | 否 | 一次 `xcb_configure_window` | 瞬时 | 无合成器 |
| **picom** | Linux/X11（外部合成器） | 否 | 合成已有 pixmap；只有 opacity fade | fade step 可配 | 不拥有几何，且不做几何补间 |

## 2. macOS

### 2.1 yabai：截图代理窗口 + 私有 SLS 事务，真实窗口立即到终点

一手源码（`koekeishiya/yabai` master）：

- 动画总开关是 `window_animation_duration`；为 0 时直接 `window_manager_set_window_frame`（`src/window_manager.c:707-718`）。
- 开启动画时 `window_manager_animate_window_list_async`：
  - 用 `SLSHWCaptureWindowList` 抓真实窗口画面（`src/window_manager.c:523`），
  - 用私有 `SLSNewWindowWithOpaqueShapeAndContext` 建一个自己的 proxy 窗口，把截图画进去（`window_manager_create_window_proxy`，约 `:470-535`），
  - **先把真实窗口用 AX 写到终点**（`___set_frame` 段，`:694-699`；走 `window_manager_set_window_frame`，外层是 `AX_ENHANCED_UI_WORKAROUND`，`:731-765`），
  - 再用 `CVDisplayLink` 驱动每一帧：`lerp` 出 tx/ty/tw/th，构造 translation+scale 的 `CGAffineTransform`，用 `SLSTransactionSetWindowTransform` 提交到 proxy（`:539-598`，transform 在 `:569`），
  - 动画结束把 proxy 换出、销毁（`:578-598`）。
- 文档明确：`window_animation_duration` **Requires Screen Recording permissions**，且 **System Integrity Protection must be partially disabled**（`doc/yabai.asciidoc:203-211`）。
- proxy 换入/换出调用的是 `scripting_addition_swap_window_proxy_in/out`（`:582`），即 yabai 注入 Dock 的 scripting addition；本仓库已有实测：普通进程对**外部窗口**调 `SLSMoveWindow` / `SLSSetWindowTransform` 返回 0 但几何不变，只有 SA 上下文有效（`docs/reference/window-move-without-animation.md:134-198`）。

判定：yabai 的「动画」不是对真实窗口补间，而是**真实窗口瞬移 + 自己的截图代理做视觉过渡**。这条路的代价（屏幕录制、SIP 部分关闭、注入、代理同步）对 spool 都不可接受（见 §6）。

### 2.2 Rectangle 2.0.5：自己按帧写 AX，enhanced UI 关掉

这是本轮最重要的新发现。Rectangle 在 2026-11-20 发布的 `v2.0.5` 里已有完整的 direct animation 引擎（该 tag 下 `Rectangle/WindowAnimation/DirectWindowAnimator.swift` 存在，932 行）。

- 驱动：`displayLink`（按屏幕 `maximumFramesPerSecond` 取 60–120）或 `Timer`，`drivingInterval = 1/frameRate`（`DirectWindowAnimator.swift:884-926`）。
- 补间：`WindowFrameAnimation` 按 `progress` 计算 frame，**中间帧直接写入目标窗口的 AX**（`WindowAnimationElement.setAnimationFrame` → `writeAnimationSize`/`writeAnimationPosition`，`WindowAnimationElement.swift:103-110`；写入循环在 `DirectWindowAnimator.swift:602-618`）。
- 时长/曲线：`WindowAnimationCurve.duration = 0.24`，自带 cubic/quintic 曲线（`WindowAnimationCurve.swift:4-30`）。
- 动画期间**关闭目标 App 的 enhanced UI**：`performFrameAdjustment` 读 `AXEnhancedUserInterface`，为 true 就写 false，结束后按策略恢复（`AccessibilityElement.swift:221-235`；策略枚举与 `performWindowAdjustment` 在 `:643-740`，包含 Chromium 系「不恢复」的 `automatic` 模式）。
- 开关：`experimentalWindowAnimations`（`Rectangle/Config/Defaults.swift:17`）——**实验性、默认关闭**。
- 复杂度：动画器有 size 写节流、读回验证、失败恢复、per-app native resize 例外（`directAnimationNativeResizeApps`，`Defaults.swift:133`，例如 IINA）。这是「能做，但很贵」的直接证据。

判定：这是 macOS 上**只用公开 API、不依赖目标 App 自身动画**的补间：先压制 App 的动画，再由 Rectangle 自己逐帧写 AX。适用于愿意配合的普通 AppKit 窗口；对终端、被约束/量化的窗口需要特例。

### 2.3 Hammerspoon：同一路线的「轻量版」，默认开

- `hs.window.animationDuration` 初值 0.2 s，设 0 关闭（`extensions/window/window.lua:21-30`）。
- 每 17 ms（约 59 fps）跑一次 `animate()`，用 `quadOut` 插值 x/y/w/h，然后 `anim.window:_setFrame(f)`（`window.lua:263-291`）。
- `_setFrame` 落到 `HSuicore.m:748-778`：读应用级 `AXEnhancedUserInterface`，为 true 则置 false；执行 **size → position → size**；再恢复 true。这与 spool 的 guard 逻辑相同。
- 它明确对「不适合动画」的窗口退化为瞬时：窗口跨屏/部分离屏、终端或已到最小尺寸、贴边且移动距离不足 100 pt 时 `duration=0`（`window.lua:325-351`）。

判定：Hammerspoon 证明「逐帧写 AX + 每帧关 enhanced UI」在真实用户机器上可长期工作；也证明必须为不配合的窗口留瞬时退化路径。

### 2.4 Amethyst / Silica：只写，不动画

- Amethyst 通过 Silica 的 `setFrame` 摆窗口；Silica 的实现是：读 `AXEnhancedUserInterface` → 置 false → 需要时写 size → 写 position → 再写 size → 恢复（`Silica/Sources/SIAccessibilityElement.m:196-226`）。
- 在 Amethyst 的 Window/Manager/Layout 源码里搜不到 `animat`；`WindowTransitionCoordinator.swift` 只是「换窗/移屏/移 Space」的业务协调，不做补间。
- 结论：Amethyst 是「瞬时 + 关 enhanced UI」，不做动画。

### 2.5 AeroSpace：刻意不做，且拒绝私有 API / SIP

- README：「Fast workspaces switching **without animations** and without the necessity to disable SIP」（`README.md:20`）；「Fancy appearance features are not _practical_ (e.g. window borders, transparency, **animations**, etc.)」（`:122`）；「dark magic (aka private APIs, code injections) must be avoided as much as possible」「will never require you to disable SIP」（`:123-126`）。
- 用户指南里唯一的动画抱怨是 **Space 切换**动画无法关闭（`docs/guide.adoc:433-434`），不是窗口移动。
- 写窗口：`setAxFrame` → `disableAnimations(app:) { setFrame(...) }`；`disableAnimations` 读 `AXEnhancedUserInterface`，为 true 则置 false，`defer` 恢复；`setFrame` 是 `size → position → size`（`Sources/AppBundle/tree/MacApp.swift:174-181, 484-510`）。

判定：AeroSpace 是「瞬时」哲学最完整的样本：宁可没有动画，也不引入私有 API 或 SIP 依赖。

### 2.6 Magnet / Spectacle / ChunkWM

- **Magnet** 闭源，App Store 版无法读源码；没有一手证据能证明它对外部窗口做补间，按「未核实」处理。
- **Spectacle** 是 Rectangle 的前身，归档项目；其模型是每次动作算目标 frame 后一次 AX 写入，没有动画引擎。
- **ChunkWM** 是 yabai 的前身；本轮访问其源码仓库返回 404（已归档/迁移），未逐行核实。按 yabai 的演化关系推测它没有完整的代理动画，但**不作为结论证据**。

## 3. Windows

### 3.1 系统层：DWM 合成，但没有「动画外部窗口几何」的公开 API

- `SetWindowPos` 只描述「changes the size, position, and Z order」；参数与 Remarks 里**没有任何动画/时长/插值**语义（Microsoft Learn, `SetWindowPos`）。
- `AnimateWindow` 明确写：「**The calling thread must own this window.**」，并且「If the thread does not own the window … AnimateWindow fails but GetLastError returns ERROR_SUCCESS」（Microsoft Learn, `AnimateWindow`）。这是硬边界：不能拿它动画别的进程的窗口。
- DWM 提供的是**每窗口的过渡开关**，不是几何补间：`DWMWA_TRANSITIONS_FORCEDISABLED`「Enables or forcibly disables DWM transitions」；`DWMWA_CLOAK` 可以让窗口不可见但仍被 DWM 合成（Microsoft Learn, `DWMWINDOWATTRIBUTE`）。没有「把 HWND 从 A 动画到 B」的属性。
- Snap Layouts / Snap Groups 的动画是 Shell/DWM **内部**行为，公开文档没有给第三方调用入口。第三方 WM 只能自己实现（见 komorebi）。此点为结构性推断，未找到可直接引用的官方「Snap 动画 API」文档。

### 3.2 FancyZones：直接摆，瞬时

- `FancyZonesWindowUtils::MoveWindowToZone` 用 `SetWindowPlacement`，设置 `WPF_ASYNCWINDOWPLACEMENT`，为确保缩放/多屏正确会**连写两次**（`src/modules/fancyzones/FancyZonesLib/WindowUtils.cpp:235-272`，调用在 `:255` 与 `:269`）。
- 没有插值、没有逐帧写入、没有 `AnimateWindow`。

### 3.3 komorebi：ghost（DWM thumbnail / 快照）+ 真实窗口瞬间到位

komorebi 是 Windows 上「第三方 WM 也能动画」的完整样本，默认关闭。

- 模块自述：「While a movement animation runs, **the real window stays cloaked and still**, and a thumbnail of it is moved and scaled instead. Every thumbnail is composed onto one shared host window … animating a ghost costs a single `DwmUpdateThumbnailProperties` call per frame」（`komorebi/src/animation/ghost.rs:1-11`）。
- 流程（`komorebi/src/animation/ghost_dispatcher.rs`）：
  - `pre_render_move`：创建 ghost（截图），用 `SetCloak(..., 1, 2)` 把真实窗口 cloaked，然后**立刻** resize 到目标（`:187-211`）。源码注释说明 `DwmSetWindowAttribute(DWMWA_CLOAK)` 对**外部 HWND** 返回 `E_ACCESSDENIED`，所以走未文档化的 `IApplicationView::SetCloak`（`:200-205`）。
  - `render(progress)`：有 ghost 时只更新 ghost 的 rect/opacity（`ghost.update_clipped`，`:545-578`）；无 ghost 的 legacy 路径才逐帧 `WindowsApi::move_window(self.hwnd, &logical, …)`（`:580-584`）。
  - `post_render`：legacy 路径最后 `position_window` + `DwmFlush` 等一帧；ghost 路径在合适时机 reveal、fade out（`:588-604`）。
- 配置默认：`DEFAULT_ANIMATION_ENABLED = false`、`DEFAULT_ANIMATION_STYLE = Linear`、`DEFAULT_ANIMATION_DURATION = 250` ms、`DEFAULT_ANIMATION_FPS = 60`、`DEFAULT_GHOST_MOVEMENT = false`（`komorebi/src/animation/mod.rs:64-68`）。

判定：komorebi 与 yabai 同构——**真实窗口瞬移，代理做视觉**。差别是 Windows 有公开的 DWM thumbnail，代理不需要私有 SLS；但「让外部窗口不可见」仍需未文档化接口。

## 4. Linux

### 4.1 为什么 Wayland 合成器能动画

Wayland 下 compositor 就是 display server：客户端把 surface 交给 compositor，位置/尺寸由 compositor 的 scene graph 决定，客户端只收 configure 并自行重绘。因此 compositor 可以在任意帧把 surface 画在任意位置/缩放下，而「真实窗口几何」就是它自己的状态。

- **Hyprland**：窗口位置/尺寸是 `CAnimatedVariable<Vector2D>`（`src/helpers/AnimatedVariable.hpp` 把 `CGenericAnimatedVariable` 绑定到 `SAnimationContext`）；窗口创建时 `realPosition/realSize` 绑定 `windowsIn`（`src/desktop/view/window/Window.cpp:124-125`），移动时切到 `windowsMove`（`:1138`）。动画节点在 `src/config/shared/animation/AnimationTree.cpp:35-37`（`windowsIn` / `windowsOut` / `windowsMove`）。全部在合成器内完成。
- **swayfx**（sway fork）：`animation_duration_ms`（README `:26`）；`animation_manager` 用 `wl_event_source_timer`，每 tick `progress += delta`，`ease_out_cubic`，调用各动画的 `update`（`sway/animation_manager.c:33-56`）；窗口 animation 的 update 用 `get_animated_value(from, to, …)` 算出 x/y/w/h 后重排（`sway/desktop/transaction.c:66-101`）。这是「合成器自己补间自己的 scene node」。
- **KWin**：合成器效果可以直接改绘制。`wobblywindows` 在 `prePaintWindow` 里 `data.setTransformed()`，在 `apply` 里把窗口 quads 细分后按 Bézier 逐顶点 `v.move(...)`（`src/plugins/wobblywindows/wobblywindows.cpp:248-310`），且只挂在 `windowStartUserMovedResized` 等用户拖动信号上（`:321-343`）。KWin 自己的几何下发是立即的：`Window::moveResize` → `moveResizeInternal`（`src/window.cpp:3497-3504`），`WindowItem::setPosition(m_window->pos())`（`src/scene/windowitem.cpp:208`）。也就是说：**合成器有能力做逐帧变换，但 KWin 没有为「程序化移动」内建补间**；动画要么是用户交互效果，要么由脚本/效果自己实现。
- **Mutter**：`MetaWindowActor` 是「An actor representing a top-level window in the scene graph」（`src/compositor/meta-window-actor.c:6`）；几何经 `meta_window_move_resize_internal` 应用到客户端（`src/core/window.c:4331-4500`）。合成器拥有 actor，所以 Shell/扩展可以在 actor 层做动画；但同样没有「让另一个进程的窗口补间」的跨进程 API。
- **sway**（原版）：transaction 直接 `wlr_scene_node_set_position(...)`（`sway/desktop/transaction.c:472` 等），`arrange.c` 只算 pending 几何；没有插值。
- **i3**：没有合成器；一次 `xcb_configure_window` 同时写 x/y/w/h（`src/xcb.c:107-115`），瞬时。X11 下要给窗口做视觉动画，只能靠外部 compositor 的绘制变换。
- **picom**（X11 外部合成器）：man page 的动画能力只有 fade（`--fade-in-step` / `--fade-out-step` / `--fade-delta`，`man/picom.1.adoc:40-56`），没有几何补间。它合成的是 X server 已经摆好的 pixmap，不拥有窗口位置。

判定：Linux 的结论最清楚——**拥有合成器的（Wayland compositor、KWin、Mutter、Compiz 类 WM+compositor）能做真动画；只发 EWMH/X configure 的（i3、sway 原版）不能；外部 compositor（picom）只做像素后处理，通常不补间几何。**

## 5. 两类机制：为什么「拥有合成器」能做，而「只发请求」不能

| | 拥有合成器 / display server | 只发请求（macOS 第三方、X11 WM、Win32 WM） |
| --- | --- | --- |
| 谁决定窗口在屏幕上的位置 | 自己（scene graph / surface 状态） | 目标进程或系统 WindowServer |
| 每帧能否改位置 | 能，渲染时用当前动画值 | 不能；只能再发一次离散请求 |
| 动画实现 | 插值自己的状态变量 | 自己按帧发请求（C）、或画代理（B）、或依赖目标 App（D） |
| 典型 | Hyprland、swayfx、KWin、Mutter | yabai（代理）、Rectangle/Hammerspoon（逐帧 AX）、FancyZones/i3/sway（瞬移） |

macOS 的关键事实：WindowServer 是系统进程，第三方 daemon 既不是它的 owner，也没有公开的「移动/变换外部窗口」API；私有 SLS 的 move/transform 对**外部窗口**在普通进程里返回成功但不产生几何变化（spool 已有实测，`docs/reference/window-move-without-animation.md:134-198`）。所以 spool 属于右列，只能选 B/C/D。

## 6. 对 spool 的取舍建议

先对齐现状（本 worktree `c75b188c` 已实现，不是待实现）：

- `TransitionKind::{Instant, Animated}` 与 `OnScreenTransitionPolicy` 已存在；只有 from/to **都在屏内**且 `window_frame_animation` 为 true 才给 `Animated`（`crates/spool-domain/src/layout.rs:15-89`）。
- `window_frame_animation` 默认 **true**（`crates/spool-domain/src/config.rs:207,231`）。
- `Animated` 的落地方式是 `place_animated` / `place_animated_for_pid` / `place_interactive_animated`：**不进入** `with_enhanced_ui_disabled`，把补间交给目标 App（`crates/spool-platform/src/system_window_writer.rs:91-97,232-250`）。
- `park` / restore / `place_off_space` / 普通 `place` 都走 guard（瞬时）（`system_window_writer.rs:198-260`、`ports.rs:529-560`）。

也就是说，spool 现在走的是第 4 条路（D：目标 App 的 enhanced-UI 动画）。以下是可选路线。

### 路线 A（推荐）：Spool 自己的替身 overlay 动画，真实窗口瞬时到位

**做法**：屏内 real→real 的 `Animated` 不再调用目标 App 的动画，而是：
1. 用已有的截图/替身能力抓当前窗口画面（或继续用 live capture），在 `from` 矩形显示 Spool 自己的 overlay；
2. 用 guard 把**真实窗口瞬时写到 `to`**（这一写与今天的 `park`/`place` 相同，目标 App 不会自己动）；
3. Spool 用 60 fps 把 overlay 从 `from` 动画到 `to`（Core Animation / 自绘均可，都是 Spool 自己的窗口）；
4. 动画结束后按 ADR-0021 的 cover-first 次序把 overlay 撤掉、露出已在终点的真实窗口。

**要改哪里**：
- `crates/spool-domain/src/layout.rs`：`OnScreenTransitionPolicy` 仍只负责「该不该动画」；把 `TransitionKind::Animated` 的写入从 `place_animated*` 改走「瞬时写真实窗口 + 请求替身动画」；
- `crates/spool-domain/src/ports.rs`：`place_animated*` 的语义从「让 App 动」改为「瞬时写 + 通知 presenter」；`park`/`place_off_space` 保持不变；
- `crates/spool-domain` 的 `StandInPresenter` / `crates/spool-daemon/src/standin_host.rs`：新增「animated reveal/adopt」状态，overlay 的 from/to 矩形、时长、曲线；
- 配置仍用 `window_frame_animation`，但语义变成「屏内是否使用 Spool overlay 动画」；
- 回声抑制不需要改：真实窗口只收到一次终值写入，中间帧只发生在 overlay 上。

**代价/风险**：
- 动画期间 overlay 是静态截图（yabai/komorebi 同样如此）；若要求动画中内容继续更新，需要 ScreenCaptureKit live 流，复杂度和 CPU 都上升。
- overlay 的 z-order、阴影、圆角、多显示器/多 Space 坐标、与现有 stand-in 的 reveal/adopt 次序都要处理；ADR-0021 的「先覆盖后撤离」不能破。
- 需要 Screen Recording 权限（spool 的 stand-in 已经在用，见 AGENTS 的 capture/stand-in 架构）。
- 窗口动画期间用户点击 overlay 的命中测试需要决定（穿透或不穿透）。

**能否满足「屏内动画 + 屏外瞬时」**：**能，而且天然满足**。屏内走 overlay；park/restore/off-space 继续走真实窗口瞬时写，不产生 overlay。这是和现有 `ParkedRealWindow` / `SnapshotProxy` 最贴合的一条。

### 路线 B：Spool 自己按帧写 AX（Rectangle/Hammerspoon 路线）

**做法**：`Animated` 时在 `spool-platform` 内起一个 60 fps 的 animator，按曲线算中间 frame，每帧调用 `run_frame_protocol`（`size → position → size`）写真实窗口；写时不进 `with_enhanced_ui_disabled`（否则会被 App 的动画干扰），或反过来——保留 guard 但由自己提供帧。动画结束写终值。

**要改哪里**：
- `crates/spool-platform/src/system_window_writer.rs`：新增 animator（独立线程/display link 或 tokio timer），复用 `run_protocol`；
- `crates/spool-domain`：`Animated` 的写入语义改为「多帧」；`arm_layout_echoes` 的 100 ms 回声中窗必须能容忍中间帧（或 animator 独占期间暂停布局写入）；
- `LayoutMemory` 的 `record_live_frame` 不能在中间帧更新，否则下一趟布局会以为窗口已到位/被拖动。

**代价/风险**：
- 每秒 60 次 AX 写；spool 自己实测 `place` 中位 161–275 µs，单窗口 1 秒约 10–17 ms CPU，可接受，但多窗口同时动画会线性增长。
- 目标 App 可能夹住/量化/异步；Rectangle 为此写了读回、恢复、per-app 例外和 900 行状态机。spool 也必须为终端、离屏、贴边、最小尺寸窗口退化为瞬时（Hammerspoon 的做法）。
- 与 spool 的回声抑制、`ApplicationClamped`、Dirty Mark 的交互需要重新设计；这是比路线 A 更大的行为风险。
- 优点：内容是**实时**的（真实窗口在动），没有截图滞后/权限问题（仍只需 Accessibility）。

**能否满足「屏内动画 + 屏外瞬时」**：**能**。屏内逐帧写；park/restore 仍走单次 guard 写。

### 路线 C（不建议）：私有 SLS/CGS 直接对真实窗口补间

**结论：不可行，且已有本仓库实测否证。**
- 普通进程对外部窗口 `SLSMoveWindow` / `SLSMoveWindowWithGroup` / `SLSSetWindowTransform` 返回 0，但 CG/AX bounds 不变（`docs/reference/window-move-without-animation.md:134-198`，macOS 27 实测）。
- yabai 的 `SLSTransactionSetWindowTransform` 只作用于它**自己创建的 proxy 窗口**（`window_manager.c:569`），真实窗口是 AX 瞬移的；proxy 的换入/换出在 Dock 注入的 scripting addition 里（`:582`），需要 `load-sa` + SIP 部分关闭（`yabai.asciidoc:203-211`）。
- 因此「私有 SLS 直接动真实窗口」只有两条前提：SIP 部分关闭 + 代码注入，二者都与 spool 的约束（AGENTS 的边界、无特权 helper）冲突。

### 路线 D（现状）：保留目标 App 的 enhanced-UI 动画

**要改哪里**：已经实现，无需改。
**代价/风险**：不可控。时长、曲线、是否真的动，全由目标 App 决定；不同 App 表现不一致（Rectangle 的 `EnhancedUI` 策略专门为 Chromium 系做了例外，`AccessibilityElement.swift:643-740` 可作旁证）；无法保证多窗口同步。**受调查的 WM 没有一个把它当作动画机制**——yabai/Hammerspoon/Rectangle 都是在动画期间**关闭**它。
**能否满足「屏内动画 + 屏外瞬时」**：形式上能（`OnScreenTransitionPolicy` 已经这么分），但「动画」只在部分 App 上出现，不是产品级可控动画。适合作为 best-effort 回退，不适合作为主路线。

### 推荐

**推荐路线 A**，理由：
1. 它复用 spool 已有、且是架构核心的 SnapshotProxy/stand-in 与 capture 能力，改动集中在 `StandInPresenter`/`standin_host` 与 `WindowWriting` 的意图语义，不引入私有 API、不需要 SIP。
2. 它天然满足 owner 的「屏内动画 + 屏外瞬时」：park/restore 根本不经过 overlay。
3. 它不依赖目标 App 配合，也不受 AX 夹取/量化影响；动画的时长/曲线完全由 spool 决定。
4. yabai（macOS）与 komorebi（Windows）已经证明「真实窗口瞬移 + 代理动画」是这类平台的可行模式；spool 只是把代理从私有 SLS 窗口换成自己的 NSWindow/CA，代价从「SIP + 注入」降到「截图精度 + 权限」。

**如果 owner 明确要求动画中内容实时更新**（不接受静态截图），则退而选 **路线 B**，并把 per-app 退化、回声抑制、读回恢复列为必须先设计的风险项；不要直接照搬「每帧写 AX」而不做这些。

## 7. 明确回答：macOS 上第三方进程有没有「不依赖目标 App 自身动画」的窗口补间方案？

**有，共两类，但没有一类是「调用系统的窗口动画 API」。**

1. **自己按帧写 AX**（Rectangle 2.0.5 实验性、Hammerspoon 默认开）。
   - 机制：关闭 `AXEnhancedUserInterface`，60–120 fps 写 `AXPosition`/`AXSize`，自己插值。
   - 稳定性：对普通 AppKit 窗口可用；对终端、被 min/max 约束、会量化 size、离屏/贴边的窗口需要退化或特例（Hammerspoon `window.lua:325-351`、Rectangle 的 `ApplicationClamped` 与 per-app 例外）。不是「对所有 App 都稳定」。
2. **代理/替身 overlay**（yabai；Windows 的 komorebi 同构）。
   - yabai 的原版实现用**私有 SLS** 做 proxy transform，并要求 Screen Recording + SIP 部分关闭 + scripting addition 注入（`yabai.asciidoc:203-211`、`window_manager.c:539-598`）。这条对我们不可用。
   - **用户级变体**（不需要私有 SLS）：自己截一张图，放进自己的 NSWindow/CALayer，盖住真实窗口，真实窗口瞬时到位，动画只发生在自己的窗口上。技术上完全可行（spool 已有 stand-in/capture），稳定，但动画期间是静态画面，且要处理 z-order/权限/撤场闪烁。

**不存在的**：一个公开的、让 WindowServer 对其它进程窗口做几何插值的 API。`AXUIElementSetAttributeValue` 没有动画参数（本仓库 `research.md` 已引 Apple 文档与 SDK 头文件）；`NSWindow.setFrame:display:animate:` 只作用于调用进程自己的窗口；私有 SLS 对普通进程的外部窗口是假成功。**所以「不依赖目标 App」的补间，只能是「自己逐帧写」或「自己画代理」；前者是真实窗口在动，后者是替身在动。**

## 8. 未确认 / 边界

1. **Windows Snap Layouts 的动画实现**：本文只证明了「DWM 有合成与每窗口 transition 开关」「`AnimateWindow` 要求拥有窗口」「第三方 WM 必须自己动画」。Snap 动画由 Shell 内部完成，未找到公开文档描述其 API；按「系统内部行为、第三方不可调用」处理。
2. **Magnet**：闭源，未能核实其是否对其它窗口做补间；按无证据处理。
3. **ChunkWM / Phoenix / Spectacle**：ChunkWM 源码仓库本轮 404，未逐行核实；Spectacle 为归档项目；Phoenix 未查。三者都不作为结论依据。
4. **KWin 的「程序化移动补间」**：本文证明 KWin 作为合成器**有能力**逐帧变换 quads（wobblywindows），且几何下发是即时的；没有找到 KWin 内建的「把窗口从 A 动画到 B」策略。第三方 KWin 脚本若要动画，需要自己在 effect 层实现。
5. **Mutter/GNOME Shell 的 JS 动画入口**：本轮未取到 `gnome-shell` 的 `js/ui/window.js`（raw 404），因此只对 Mutter 的 actor/scene graph 与 `meta_window_move_resize_internal` 下结论；Shell 的 open/close 动画属于 actor 层，不影响「跨进程无 API」的结论。
6. **spool 现状**：本报告只描述 `c75b188c` 已有实现，不决定 `windowFrameAnimation` 默认值（owner 决定）。

## 9. 一手来源清单

### macOS

- yabai：`src/window_manager.c:470-598, 605-718, 731-765`；`src/misc/helpers.h:524-530`；`doc/yabai.asciidoc:203-211`。仓库 `https://github.com/koekeishiya/yabai`。
- Rectangle：`Rectangle/WindowAnimation/DirectWindowAnimator.swift:57-61, 602-618, 884-926`；`Rectangle/WindowAnimation/WindowAnimationElement.swift:103-110`；`Rectangle/WindowAnimation/WindowAnimationCurve.swift:4-30`；`Rectangle/General/AccessibilityElement.swift:221-235, 643-740`；`Rectangle/Config/Defaults.swift:17,133`。`v2.0.5`（2026-11-20）已包含该文件；仓库 `https://github.com/rxhanson/Rectangle`。
- Hammerspoon：`extensions/window/window.lua:21-30, 263-291, 325-351`；`Hammerspoon/HSuicore.m:748-778`。仓库 `https://github.com/Hammerspoon/hammerspoon`。
- Amethyst / Silica：`Silica/Sources/SIAccessibilityElement.m:196-226`；Amethyst `Managers/WindowManager.swift`、`Managers/WindowTransitionCoordinator.swift`（无动画）。仓库 `https://github.com/ianyh/Amethyst`、`https://github.com/ianyh/Silica`。
- AeroSpace：`README.md:20,122-126`；`docs/guide.adoc:433-434`；`Sources/AppBundle/tree/MacApp.swift:174-181, 484-510`。仓库 `https://github.com/nikitabobko/AeroSpace`。
- spool 自身既有实测：`docs/reference/window-move-without-animation.md:52-99, 134-198`；`.scratch/window-move-animation/research.md`；`.scratch/ax-api-survey/ax-api-survey.md`。

### Windows（官方文档）

- `SetWindowPos`：https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowpos （无动画语义）。
- `AnimateWindow`：https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-animatewindow （「The calling thread must own this window.」）。
- `DWMWINDOWATTRIBUTE`：https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute （`DWMWA_TRANSITIONS_FORCEDISABLED`、`DWMWA_CLOAK`）。
- DWM Overview：https://learn.microsoft.com/en-us/windows/win32/dwm/dwm-overview （DWM 负责桌面合成与系统过渡效果）。
- FancyZones：`src/modules/fancyzones/FancyZonesLib/WindowUtils.cpp:235-272`。仓库 `https://github.com/microsoft/PowerToys`。
- komorebi：`komorebi/src/animation/{mod.rs:64-68, ghost.rs:1-11, ghost_dispatcher.rs:187-211, 523-604}`。仓库 `https://github.com/LGUG2Z/komorebi`。

### Linux

- i3：`src/xcb.c:107-115`。仓库 `https://github.com/i3/i3`。
- sway：`sway/desktop/transaction.c:472` 等；`sway/tree/arrange.c:249-321`。仓库 `https://github.com/swaywm/sway`。
- swayfx：`README.md:26`；`sway/animation_manager.c:33-56`；`sway/desktop/transaction.c:66-101`。仓库 `https://github.com/WillPower3309/swayfx`。
- KWin：`src/plugins/wobblywindows/wobblywindows.cpp:248-310, 321-343`；`src/window.cpp:3497-3504`；`src/scene/windowitem.cpp:208`。仓库 `https://github.com/KDE/kwin`。
- Mutter：`src/core/window.c:4331-4500, 4711-4741`；`src/compositor/meta-window-actor.c:6`。仓库 `https://github.com/GNOME/mutter`。
- Hyprland：`src/desktop/view/window/Window.cpp:124-125, 1138`；`src/config/shared/animation/AnimationTree.cpp:35-37`；`src/helpers/AnimatedVariable.hpp`。仓库 `https://github.com/hyprwm/Hyprland`。
- picom：`man/picom.1.adoc:40-56`。仓库 `https://github.com/yshui/picom`。

## 10. 使用的 w 技能步骤

- `w-research`：一手来源优先、每条结论带 `file:line`/官方链接、结论写进仓库既有同类笔记位置（`.scratch/window-move-animation/`）。
- `w-domain-modeling`：**未使用**。本轮不新增领域术语或 ADR；「拥有合成器 vs 只发请求」的区分已足以支撑决策，术语若后续需要再补。
