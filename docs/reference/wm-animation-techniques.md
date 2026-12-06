# 其他窗口管理器如何实现窗口移动 / 缩放 / 切换动画

> 面向 Spool 的调研文档。Spool 在 macOS 上只能通过 AX（Accessibility API）写别的应用的窗口 frame，动画只有两条路：让应用自己补间（直写路径），或用一块 AppKit 替身窗口（截图）承载飞行（替身路径），见 `docs/adr/0044-layout-animation-dual-path-native-tweens.md`。本文回答一个问题：**别的窗口管理器把这件事做成什么样了，哪些机制对 Spool 成立、哪些根本不可移植。**
>
> 来源口径：每条事实只取一手来源——项目官方文档站、官方仓库源码（`blob` 链接带行号）、官方 issue/PR。二手博客、教程、视频一律不用；查不到一手来源的条目直接剔除或标「未核实」并写明原因。所有链接为本次调研实际抓取过的地址。
>
> 调研日期 2026-12-06，基于 main `e6aff067` 的 Spool 实现。本文不含实现方案，也不做跨平台移植建议。

## 分类轴线：动画期间谁拥有像素、谁驱动帧

这是全文的主轴，因为 Spool 的约束恰好卡在第二列：它**不拥有别人的像素**，也不能驱动别人的重绘。

| 类别 | 像素归属 | 谁驱动帧 | 代表 |
| --- | --- | --- | --- |
| A. 合成器逐帧改视图几何 | 合成器（客户端 buffer 被拉伸） | 合成器渲染循环 | Hyprland |
| B. 绘制期变换 | 合成器场景图 | 合成器绘制阶段 | Wayfire、KWin |
| C. 快照飞行 + 真实窗口冻结/反缩放 | WM 自己造的副本 | WM（合成器 / AppKit） | Mutter + GNOME Shell、Spool 替身路径 |
| D. 真实窗口逐帧写几何 | 应用自己（每帧重绘） | WM 或应用主循环 | 见 macOS / Windows 两节 |
| E. 不做动画 | 应用自己，瞬时 | 无人 | i3 / sway / bspwm / dwm |

关键分界：A、B 之所以能"零成本平滑"，前提是**合成器已经拥有别人的画布**。macOS 上没有这个画布——窗口的 pixels 属于应用进程，Spool 能写的是 frame 属性。所以 A/B 的实现细节对 Spool 是参照系，C 才是同构物，D 是 Spool 直写路径的同类，E 是对照组。

## 合成器即 WM（自带合成与场景图）

### Hyprland（类别 A）

Hyprland 自己合成、自己绘制客户端 buffer，动画就是**逐帧插值窗口的渲染矩形**，客户端全程不知道。

- **像素归属**：合成器。窗口几何由 `CWindow` 的两个动画变量 `m_realPosition` / `m_realSize` 决定，渲染时按当前值算盒子 https://github.com/hyprwm/Hyprland/blob/main/src/desktop/view/types/GeometricMovableAnimated.cpp#L7-L35 。盒子尺寸与客户端 buffer 尺寸不等时走缩放分支（`WINDOW_SIZE_MISALIGN`），只有 `surface->m_current.size * scale == box.w/h` 才走"不透明区直接复用"的快路径 https://github.com/hyprwm/Hyprland/blob/main/src/render/ElementRenderer.cpp#L44-L56 。
- **移动**：`move()` 就是给动画变量赋新目标 `*m_realPosition = x;` https://github.com/hyprwm/Hyprland/blob/main/src/desktop/view/types/GeometricMovableAnimated.cpp#L37-L43 。配置叶 `windowsMove` 的官方定义是 "everything in between, moving, dragging, resizing" https://wiki.hypr.land/configuring/core/animations/ ，在动画树里注册为 `windows` 的子节点 https://github.com/hyprwm/Hyprland/blob/main/src/config/shared/animation/AnimationTree.cpp#L34-L38 。
- **缩放**：纹理拉伸 + 一次真实 configure。`resize()` 只改动画目标；`m_realSize` 在 `setCallbackOnBegin` 里把**最终尺寸**发给客户端一次，之后每 tick 只更新装饰并发 `resize` 事件 https://github.com/hyprwm/Hyprland/blob/main/src/desktop/view/window/Window.cpp#L552-L593 。即途中是旧 buffer 被拉伸。
- **时长与缓动**：全部可配，当前是 Lua API `hl.animation({leaf, enabled, speed, curve|bezier|spring, style})`，`speed` 单位是分秒（`speed = 1` → 100 ms），`curve` 引用 bezier 或 spring；叶名含 `windows` / `windowsIn` / `windowsOut` / `windowsMove` / `layers` / `workspaces` 系列 https://wiki.hypr.land/configuring/core/animations/ 。根默认值硬编码 800 ms + `default` 曲线 https://github.com/hyprwm/Hyprland/blob/main/src/config/shared/animation/AnimationTree.cpp#L62-L67 ；未设子节点继承父节点。
- **在飞改目标**：**从当前值继续走向新目标，不回弹**。`operator=` 的语义是 `m_Goal = v; m_Begun = m_Value;`（起点取当前值而非旧目标）https://github.com/hyprwm/hyprutils/blob/main/include/hyprutils/animation/AnimatedVariable.hpp#L225-L248 ；spring 曲线额外按 `OLDDELTA / NEWDELTA` 缩放速度，避免改目标时速度被截断。瞬时落位用 `setValueAndWarp()` / `warp()` https://github.com/hyprwm/hyprutils/blob/main/include/hyprutils/animation/AnimatedVariable.hpp#L191-L205 。
- **逐帧成本**：合成器。每个活跃变量每帧 `update()` 求 `m_Value = m_Begun + (m_Goal - m_Begun) * step`，另有每帧装饰重算与 `resize` 事件 https://github.com/hyprwm/hyprutils/blob/main/include/hyprutils/animation/AnimatedVariable.hpp#L273-L291 。应用侧零逐帧成本。
- **已知限制**：`loop` 样式（`borderangle`/`shadowangle`/`glowangle`）强制按刷新率持续出帧，官方明说压 CPU/GPU、影响续航，且"即使动画被禁用或相关装饰不可见仍会生效" https://wiki.hypr.land/configuring/core/animations/ ；X11 override-redirect 窗口跳过入出场位移动画（源码注释 "Do not apply movement anims to X11 ORs"）https://github.com/hyprwm/Hyprland/blob/main/src/desktop/view/animationControllers/WindowAnimationController.cpp#L156-L186 。issue 级 bug 清单未核实（本轮未检索其 issue 库）。
- **对 Spool**：**仅作参照**。配置模型（动画树 + 叶继承 + bezier/spring + speed 分秒）与"从当前值续接、弹簧保速度"的重定向语义可以照搬到 Spool 的动画调度；像素级实现不可移植——AX 只能写 frame，不能接管窗口内容的采样。

### Wayfire（类别 B）

animate 插件**只覆盖 open / close / minimize**，插件自述 "provides animations when a window is opened or closed"，选项只有 `open_animation` / `close_animation` / `minimize_animation` https://github.com/wayfirewm/wayfire/blob/master/metadata/animate.xml#L1-L70 。移动/缩放本身**没有动画**。

- **像素归属**：合成器 + 场景图。动画不改窗口几何，而是给视图的 transformed node 挂 `view_2d_transformer_t`，绘制时对该节点纹理做缩放/平移/透明 https://github.com/wayfirewm/wayfire/blob/master/plugins/animate/basic_animations.hpp#L9-L58 。
- **移动**：animate 插件无 move hook；需要"动"时由别的插件在合成器侧逐帧写视图位置，例如 wobbly `view->move(model->x + wm.x - new_bbox.x, ...)` https://github.com/wayfirewm/wayfire/blob/master/plugins/wobbly/wobbly.cpp#L478-L484 。
- **缩放**：纹理缩放（`scale_x/scale_y`），客户端不重渲染。zoom 把 `alpha`、`scale`（1/3 → 1）、`translation_x/y` 一起插值；最小化按 `xdg_toplevel` 的 minimize hint 反算目标缩放 https://github.com/wayfirewm/wayfire/blob/master/plugins/animate/basic_animations.hpp#L61-L148 。
- **时长与缓动**：`animate` 段，键名与默认值来自 `metadata/animate.xml`：`animate/duration`（400ms）、`animate/fade_duration`（400ms）、`animate/zoom_duration`（`500ms circle`）、`animate/squeezimize_duration`（`150ms linear`）等；选项类型 `type="animation"`，值格式是「时长 + 缓动名」写在同一字段 https://github.com/wayfirewm/wayfire/blob/master/metadata/animate.xml#L89-L160 。参与动画的窗口用 matcher `animate/enabled_for` 过滤 https://github.com/wayfirewm/wayfire/blob/master/metadata/animate.xml#L84-L88 。
- **在飞改目标**：**反向续播，不重起**。显示↔隐藏方向变化时只调 `animation->reverse()`，进度曲线原地反向 https://github.com/wayfirewm/wayfire/blob/master/plugins/animate/animate.cpp#L144-L161 。没有"以当前值为起点朝新目标"的一般机制——一个视图同时只挂一种类型动画。
- **逐帧成本**：合成器渲染线程 + 每帧两次整窗 `damage()`（hook 前后各一次）https://github.com/wayfirewm/wayfire/blob/master/plugins/animate/animate.cpp#L47-L57 。
- **已知限制**：关闭动画时底层 (sub)surface 可能已被销毁，源码注释明写必须用"fake node"快照代替真实内容 https://github.com/wayfirewm/wayfire/blob/master/plugins/animate/animate.cpp#L109-L121 ；动画绑死"当前输出"，换输出要重新挂 hook 否则不再推进 https://github.com/wayfirewm/wayfire/blob/master/plugins/animate/animate.cpp#L59-L81 。issue 级清单未核实。
- **对 Spool**：**仅作参照**。"给节点加一层 scale/translate/alpha 绘制期变换"正是 macOS 替身窗口该用的手法，但对"移动别人的真实窗口"它连自己的 WM 内 move 都不做动画，没有可移植的移动策略。

### KWin（类别 B，策略层最完整）

- **像素归属**：合成器。`AnimationEffect::paintWindow` 在把窗口交给下游绘制前，按动画属性修改 `WindowPaintData`（透明度/亮度/缩放/位移/旋转/裁剪）https://github.com/KDE/kwin/blob/master/src/effect/animationeffect.cpp#L501-L600 。需要掩盖"客户端还在按旧尺寸重绘"时用 `CrossFadePrevious` 把上一帧重定向到 offscreen 再交叉淡入 https://github.com/KDE/kwin/blob/master/src/effect/animationeffect.cpp#L236-L244 。
- **移动**：两条路。绘制期平移 `Effect.Translation` / `Effect.Position`（后者按目标锚点算 `dest - (x[0] + prgrs*(x[1]-x[0]))` 再 translate）https://github.com/KDE/kwin/blob/master/src/effect/animationeffect.cpp#L549-L596 ；真实几何移动仍是 `Window::moveResize()` → `setMoveResizeGeometry()`，即时生效不带动画 https://github.com/KDE/kwin/blob/master/src/window.cpp#L3503-L3511 。
- **缩放**：绘制期 X/Y 缩放 + 锚点补偿。`Effect.Size` 用 `dest / frameGeometry().size()` 当比例，`geometryCompensation()` 平移补偿锚点；`Effect.Scale` 是绝对倍数 https://github.com/KDE/kwin/blob/master/src/effect/animationeffect.cpp#L525-L578 。客户端不会因动画被逐帧重配尺寸。
- **时长与缓动**：调用方显式给 `animate(window, attribute, ms, to, from, metaData, curve, delay, ...)`，`curve` 是 `QEasingCurve` https://develop.kde.org/docs/plasma/kwin/api/ 。全局速度倍率 `[KDE] AnimationDurationFactor` 读入 `animationTimeFactor()` https://github.com/KDE/kwin/blob/master/src/options.cpp#L88-L92 。各效果自己的基准时长不一致（maximize `animationTime(250)` https://github.com/KDE/kwin/blob/master/src/plugins/maximize/package/contents/code/main.js#L35-L40 ；slide 根本没有时长键 https://github.com/KDE/kwin/blob/master/src/plugins/slide/slide.kcfg#L8-L22 ）。
- **在飞改目标**：四件套语义写得最清楚，这是本文最值得抄的部分。
  - `retarget(id, newTarget, newRemainingTime)`：`from` 取当前插值值，写入新 `to`，`timeLine.reset()` → **从当前视觉位置续接，不回旧起点** https://github.com/KDE/kwin/blob/master/src/effect/animationeffect.cpp#L290-L321 。
  - `redirect(id, direction, terminationFlags)`：改播放方向并清 `TerminateAtTarget` https://github.com/KDE/kwin/blob/master/src/effect/animationeffect.cpp#L343-L368 。
  - `freezeInTime(id, t)`：冻结进度 https://github.com/KDE/kwin/blob/master/src/effect/animationeffect.cpp#L322-L341 。
  - `cancel()` / `complete()`：立即移除 / 直跳终点 https://github.com/KDE/kwin/blob/master/src/effect/animationeffect.cpp#L369-L406 。
  - 不回弹由 `TimeLine` 的重定向模式给出：源侧 `Strict`、目标侧 `Relaxed`，`p_animate` 里显式设置 https://github.com/KDE/kwin/blob/master/src/effect/timeline.h#L232-L289 。刚结束的 id 会被 `retarget` 拒绝（`m_justEndedAnimation`）。
- **逐帧成本**：合成器绘制阶段。时间基准是墙钟 `QElapsedTimer::elapsed()` 而非帧时间 https://github.com/KDE/kwin/blob/master/src/effect/animationeffect.cpp#L33-L38 ；每次 `animate()` 末尾 `triggerRepaint()` 排下一帧 https://github.com/KDE/kwin/blob/master/src/effect/animationeffect.cpp#L277-L289 。
- **已知限制**：maximize 效果在动画途中收到几何变化**直接 cancel 不做 retarget**（注释 "Cancel animation if window got resized halfway through it."）https://github.com/KDE/kwin/blob/master/src/plugins/maximize/package/contents/code/main.js#L106-L127 ；`retarget` 对刚结束的动画返回 false，调用方必须能接受失败 https://github.com/KDE/kwin/blob/master/src/plugins/maximize/package/contents/code/main.js#L42-L72 ；多段动画必须同帧收尾，否则共享窗口 role 提前释放（注释 "Make sure all animations end on the same frame..."）https://github.com/KDE/kwin/blob/master/src/plugins/maximize/package/contents/code/main.js#L73-L105 。绘制期变换不移动输入区域，输入侧行为未核实（未读 `src/input.cpp`）。
- **对 Spool**：**仅作参照（渲染层不可移植，策略层可借鉴）**。绘制期假几何需要合成器，macOS 没有；但它把"在飞改目标"拆成 retarget/redirect/freeze/cancel 四个显式操作，并且用 `Strict`/`Relaxed` 重定向模式表达"不回弹"——Spool 现在缺的正是这套词汇。

### Mutter / GNOME Shell（类别 C）

这是与 Spool 替身路径结构最像的实现：真实窗口的 frame 是权威值，动画由**旧内容快照 + 真实 actor 冻结/反缩放**承担。

- **像素归属**：分两层。Mutter 核心只有 actor 与 `MetaShapedTexture`（纹理按 surface 尺寸出图，屏幕大小由 actor 分配尺寸决定）https://github.com/GNOME/mutter/blob/main/src/compositor/meta-shaped-texture.c#L239-L290 ；真正的动画在 GNOME Shell：`actor.paint_to_content(oldFrameRect)` 生成 `St.Widget` clone（`Clutter.OffscreenRedirect.ALWAYS`）叠在 uiGroup 上，真实 actor 冻结 https://github.com/GNOME/gnome-shell/blob/main/js/ui/windowManager.js#L1312-L1337 。
- **移动**：Mutter 核心不做移动动画（`meta_window_move_frame()` 直接落位，`meta_window_actor_sync_actor_geometry()` 立刻 set position/size）https://github.com/GNOME/mutter/blob/main/src/compositor/meta-window-actor.c#L1044-L1105 。Shell 侧观感是 `actorClone.ease({x, y, scale_x, scale_y, opacity:0})` + 真实 actor 设 `translation_x/y` 与 `1/scaleX` 再 ease 回 1 https://github.com/GNOME/gnome-shell/blob/main/js/ui/windowManager.js#L1352-L1387 。
- **缩放**：clone 按 `targetRect.width / sourceRect.width` 缩放淡出；真实 actor 先 `1/scaleX` 再 ease 回 1，且**不等动画结束就 `actor.thaw()`**，代码注释给出原因 "otherwise our scale will be applied to the old texture size" https://github.com/GNOME/gnome-shell/blob/main/js/ui/windowManager.js#L1389-L1400 。最终画面是客户端按新尺寸重新渲染的 buffer，不是拉伸。
- **时长与缓动**：硬编码常量，不经 gsettings：`WINDOW_ANIMATION_TIME = 250`、`MINIMIZE_WINDOW_ANIMATION_TIME = 400`、`SHOW_WINDOW_ANIMATION_TIME = 150`、`DESTROY_WINDOW_ANIMATION_TIME = 150`，resize 用 `Clutter.AnimationMode.EASE_OUT_QUAD` https://github.com/GNOME/gnome-shell/blob/main/js/ui/windowManager.js#L28-L34 。可配的只有总开关与减动效 `enable-animations` / `reduced-motion` https://github.com/GNOME/gnome-shell/blob/main/src/st/st-settings.c#L26-L40 ；开减动效时 resize 目标 rect 直接取源 rect（等于不动画）https://github.com/GNOME/gnome-shell/blob/main/js/ui/windowManager.js#L1345-L1352 。
- **在飞改目标**：**不做 retarget，按事件重铺/丢弃**。`size-change`（即将改尺寸）阶段若已有 `__animationInfo` 就直接 `_clearAnimationInfo()` 并把上一段算作完成，再重新快照 freeze https://github.com/GNOME/gnome-shell/blob/main/js/ui/windowManager.js#L1312-L1337 ；`size-changed` 阶段 `if (this._resizing.has(actor)) return;` —— 动画已开始后的新尺寸变化**不会改目标，当前动画继续走向旧 target** https://github.com/GNOME/gnome-shell/blob/main/js/ui/windowManager.js#L1339-L1343 ；完成回调把 scale/translation 硬置 1/0 防残影 https://github.com/GNOME/gnome-shell/blob/main/js/ui/windowManager.js#L1414-L1430 。真实 actor 的几何始终等于 `get_frame_rect()`，所以松手即落位，机制上不存在视觉回弹（此为读码结论，非文档原话）。
- **逐帧成本**：合成器（Clutter 帧时钟驱动 clone 的 offscreen 重绘与 actor 变换）。Mutter 核心用 `size_change_in_progress` 计数阻止重叠，不配对时打 warning 并归零（"Error in size change accounting."）https://github.com/GNOME/mutter/blob/main/src/compositor/meta-window-actor.c#L984-L996 。应用侧只有一次真实 resize 重绘。
- **已知限制**：只有 `Meta.WindowType.NORMAL` 且 `oldFrameRect` 宽高 > 0 才动画 https://github.com/GNOME/gnome-shell/blob/main/js/ui/windowManager.js#L1299-L1311 ；冻结期间几何更新被抑制，`sync_actor_geometry` 提前返回（注释说明是为了原子地移动+缩放）https://github.com/GNOME/mutter/blob/main/src/compositor/meta-window-actor.c#L1053-L1064 ；裸 Mutter 没有内置 size-change 动画，没有插件回应时 `size_change_in_progress` 立即回退，改尺寸是瞬时的 https://github.com/GNOME/mutter/blob/main/src/compositor/meta-window-actor.c#L1178-L1196 ；overview 可见或 workspace 手势激活时禁用动画 https://github.com/GNOME/gnome-shell/blob/main/js/ui/windowManager.js#L1137-L1157 。
- **对 Spool**：**可借鉴**。快照飞行 + 真实窗口冻结/反缩放 + "动画中途再来一次几何变化就重铺或丢弃"的弱 retarget 语义，与 Spool 替身路径一一对应；代价也同样——飞行期间画面里同时存在两份内容。

## macOS 跨进程型

### 共同底座：写 frame 前先关 `AXEnhancedUserInterface`

三个可查源码的实现（yabai、Amethyst 的 Silica、Hammerspoon）在写 frame 前都做同一件事：读目标应用的 `AXEnhancedUserInterface`，为 true 就临时置 false，写完三步 size→position→size 再恢复。这不是可选优化，是共识原语 https://github.com/asmvik/yabai/blob/master/src/misc/helpers.h#L511-L530 https://github.com/ianyh/Silica/blob/master/Silica/Sources/SIAccessibilityElement.m#L191-L225 https://github.com/Hammerspoon/hammerspoon/blob/master/Hammerspoon/HSuicore.m#L748-L776 。Spool 的直写路径反其道而行：`Animated` 意图下**不清**这个开关，正是为了借用应用自己的 tween——所以同一开关在 Spool 是"动画开关"，在别人那里是"瞬时开关"。

### yabai（类别 C，但像素来自私有 SkyLight 代理窗口）

yabai 7.1.x 有窗口 frame 动画，实现是「窗口截图 + SkyLight 代理窗口纹理变换」，不是逐帧写真实窗口。

- **像素归属**：yabai 进程持有的 SkyLight 代理窗口（一张 `SLSHWCaptureWindowList` 硬件截图）。代理用私有 `SLSNewWindowWithOpaqueShapeAndContext` 在独立连接上创建，配 `SLSSetWindowAlpha` / `SLSSetWindowLevel` / `SLWindowContextCreate` https://github.com/asmvik/yabai/blob/master/src/window_manager.c#L465-L535 。真实窗口的**最终 frame 在动画开始前就已写入**（proxy 换入后立刻调 `window_manager_set_window_frame`）https://github.com/asmvik/yabai/blob/master/src/window_manager.c#L686-L699 。若 scripting addition 已加载，则通过注入 Dock 的 SA 把真实窗口 system alpha 置 0（彻底隐形），动画结束再恢复 https://github.com/asmvik/yabai/blob/master/src/osax/payload.m#L812-L855 。
- **移动**：纹理平移。每帧对代理提交 `CGAffineTransformMakeTranslation` + `MakeScale` 的合成变换（`SLSTransactionSetWindowTransform`）https://github.com/asmvik/yabai/blob/master/src/window_manager.c#L558-L575 。
- **缩放**：同一张位图的纹理拉伸（`scale = 原始尺寸 / 当前插值尺寸`），客户端不重渲染、也不重截图 https://github.com/asmvik/yabai/blob/master/src/window_manager.c#L566-L570 。由此产生的文字变形，维护者定性为预期行为，2026-01 表示「有解法但没有时间表」https://github.com/asmvik/yabai/issues/2727#issuecomment-3762954020 。SA 未加载时代理不隐藏真实窗口，于是出现 #2618 的「拉伸叠加」 https://github.com/asmvik/yabai/issues/2618 。
- **时长与缓动**：`window_animation_duration <FLOAT>`（秒，`0.0` 关）与 `window_animation_easing <EASING>`（easings.net 的 22 条曲线），默认 `0.0` / `ease_out_circ` https://github.com/asmvik/yabai/blob/master/doc/yabai.asciidoc#L110-L117 https://github.com/asmvik/yabai/blob/master/src/window_manager.c#L2729-L2731 。文档明确写 "Requires Screen Recording permissions. System Integrity Protection must be partially disabled." https://github.com/asmvik/yabai/blob/master/doc/yabai.asciidoc#L203-L211 。（`skip_window_focus_animation` 是另一件事：跳 macOS 的 Space 切换动画。）
- **在飞改目标**：从当前位置继续、不回弹、不重新截图。新请求在同 wid 的在飞条目里把旧动画 `skip` 置 true（旧动画下一帧自行退出），新动画继承旧代理当前插值出的 `tx/ty/tw/th` 与同一张 `CGImage`（`CFRetain`），时间基准归零 https://github.com/asmvik/yabai/blob/master/src/window_manager.c#L633-L666 。代价（源码可推）：每段都用满时长 + 满缓动，速度不连续；反复 retarget 复用同一张旧位图，越缩越糊。
- **逐帧成本**：yabai 进程内一条 `CVDisplayLink` 回调线程算 lerp + 提交 `SLSTransaction`（GPU 合成由 WindowServer 做）；动画启动时每窗口一个 pthread 截屏建代理 https://github.com/asmvik/yabai/blob/master/src/window_manager.c#L539-L577 。
- **已知限制**：代理窗口泄漏（屏幕上留冻结副本，重启 yabai 才清） https://github.com/asmvik/yabai/issues/2835 ；空间操作被"正在动画"状态锁死 https://github.com/asmvik/yabai/issues/2841 。历史上的能力结论同样有价值：`SLSSetWindowTransformation` 能移动窗口但**不带动画**，真正逐帧动画需要拿到目标窗口的 NSWindow（只有 Dock 被注入时才有）#148 https://github.com/asmvik/yabai/issues/148 ；同一线程记录 `SLSTransaction` 函数族自 Monterey 12.5 起失效 https://github.com/asmvik/yabai/issues/148#issuecomment-1219588961 。
- **对 Spool**：**仅作参照**。它做到了 Spool 做不到的一步——把真实窗口隐形（SA 改 system alpha），因此可以让替身独占像素；代价是部分关闭 SIP + 注入 Dock。可借的只有「截图 + 纹理变换 + retarget 时继承当前插值位置、不回弹」。

### Amethyst（类别 D，无动画）

- **像素归属**：应用自己；无动画，写完即下一帧重绘。
- **移动 / 缩放**：Silica 的 `setFrame:withThreshold:` 一次性三步 AX 写（size → position → size，跨屏时补写 size），25pt 阈值去重，注释写明「still occasionally silently fails to set the correct size」https://github.com/ianyh/Silica/blob/master/Silica/Sources/SIAccessibilityElement.m#L191-L258 。缩放由客户端重排内容。
- **时长与缓动**：不存在。`Amethyst/` 里 `grep -i animat` 零命中，配置无对应键。
- **在飞改目标**：写即落位，无在飞状态。多窗口 reflow 是一次性批量写。
- **逐帧成本**：无逐帧；单次成本是「每窗口 2–3 次同步 AX 写 + 应用重绘」，落在 Amethyst 进程侧。
- **已知限制**：维护者原话 *"As far as I know there is no way for amethyst to support animated window transitions."*，并称「我认为必须关 SIP 才能拿到动画；谁有不开 SIP 的办法我很乐意收 PR」 https://github.com/ianyh/Amethyst/issues/1263 。社区两次做过截图式动画 PR（截图 → 系统合成器滑图 → 真实窗口幕后移动 → 应用重绘后把新截图融进滑动图，默认关闭、需屏幕录制权限）https://github.com/ianyh/Amethyst/pull/1888 ，被拒收的两个理由：维护量太大 + 不愿承担屏幕录制权限；更早一次 #537 因不活跃关闭。
- **对 Spool**：**仅作参照**。它是"绝不做动画"的对照样本，但它的写 frame 序列（size→position→size、阈值、临时关 `AXEnhancedUserInterface`）正是 Spool 直写路径的原语。

### Hammerspoon（类别 D，真实窗口逐帧 AX 写）

- **像素归属**：应用自己。没有任何覆盖窗口或纹理——`hs.window` 的动画每 tick 只调 `win:_setFrame(f)`，`hs.canvas` 不参与窗口移动/缩放路径 https://github.com/Hammerspoon/hammerspoon/blob/master/extensions/window/window.lua#L274-L292 。
- **移动 / 缩放**：`hs.timer` 每 0.017 s（≈60 Hz）按 `quadOut` 插值 x/y/w/h，然后一次 `_setFrame`（内部三步 size/position/size）https://github.com/Hammerspoon/hammerspoon/blob/master/extensions/window/window.lua#L262-L292 ；形状由应用按新尺寸重排。
- **时长与缓动**：`hs.window.animationDuration`（秒，初始 0.2，设 0 关闭），每个方法可带 `duration` 参数覆盖 https://www.hammerspoon.org/docs/hs.window.html 。缓动**不可配置**：只有一个硬编码 `quadOut`（`1-(1-l)^2`） https://github.com/Hammerspoon/hammerspoon/blob/master/extensions/window/window.lua#L262-L273 。例外：`hs.window:minimize()` 不受该开关影响，文档原文 "always animate per your system settings"。
- **在飞改目标**：从当前位置继续、不回弹。`setFrame` 先 `stopAnimation(self, false, id)`（`snap=false`，取消但不落位），再用 `self:_frame()` 读当前真实 frame 作新起点，时长重设 https://github.com/Hammerspoon/hammerspoon/blob/master/extensions/window/window.lua#L299-L320 。起点天然继承上一段视觉进度，但每段仍从 0 套 `quadOut`，速度不连续（快-慢-快-慢）。
- **逐帧成本**：Hammerspoon 进程主循环 + AX 往返延迟；每 tick 每窗口 3 次 AX 属性写，应用每帧重绘。
- **已知限制**：`setFrameCorrectness = true` 的官方代价是 *"the window might appear to jump around briefly before setting toward its destination frame, and, in some cases, the move/resize animation (if requested) might be skipped entirely"*（默认 `false`）https://www.hammerspoon.org/docs/hs.window.html 。另有底边/Dock 粘滞、跨屏残留、终端只按整行整列离散缩放等平台性失败模式 https://github.com/Hammerspoon/hammerspoon/blob/master/extensions/window/window.lua#L388-L406 。它的降级策略很实用：先把窗口瞬移并缩到"安全区"，读回真实尺寸再决定是否动画；跨屏/越界/终端/最小尺寸/贴边窗口直接把 `duration` 归零放弃动画 https://github.com/Hammerspoon/hammerspoon/blob/master/extensions/window/window.lua#L322-L350 。
- **对 Spool**：**可借鉴**。这是与 Spool 约束最接近的实现——60 Hz 定时器 + 真实窗口 AX 写 + 取消不落位、以当前 frame 为新起点，外加"不可动画则放弃"的降级策略可直接照搬。

### Rectangle（补充对象：与 Spool 直写路径同形的完整实现）

任务清单没列 Rectangle，但它是唯一公开的「只靠公开 AX、逐帧动画真实窗口」的生产实现，与 Spool 直写路径同形，因此收录。

- **像素归属**：应用自己（`DirectWindowAnimator` 自述 *"Animates the actual window through Accessibility frame writes."*）https://github.com/rxhanson/Rectangle/tree/main/Rectangle/WindowAnimation 。
- **移动 / 缩放**：逐帧 AX frame 写；模块拆成 `WindowAnimationInterruptionPolicy`、`WindowAnimationPacing`、`WindowAnimationResizePause`、`WindowAnimationSettlement` 等 17 个文件（同目录链接）。
- **时长与缓动**：未逐一核实具体配置键（本轮只读了动画模块的结构与节流策略）。
- **在飞改目标**：有 `keyboard-animation-retarget` 诊断事件，说明 retarget 是被显式建模的一等场景 https://github.com/rxhanson/Rectangle/blob/main/Rectangle/WindowAnimation/DirectWindowAnimator.swift#L409 。
- **逐帧成本**：按实测单帧成本在 30–120 Hz 之间自适应调频（连续 3 帧超预算降档，连续 12 帧余量充足升档），驱动用 `NSView.displayLink` + `CAFrameRateRange`，优先取屏 `maximumFramesPerSecond` https://github.com/rxhanson/Rectangle/blob/main/Rectangle/WindowAnimation/WindowAnimationPacing.swift#L4-L42 https://github.com/rxhanson/Rectangle/blob/main/Rectangle/WindowAnimation/DirectWindowAnimator.swift#L912-L922 。
- **中断策略**：激活进程不是目标进程就取消整段动画 https://github.com/rxhanson/Rectangle/blob/main/Rectangle/WindowAnimation/WindowAnimationInterruptionPolicy.swift#L1-L8 。
- **已知限制**：未核实（本轮未检索其 issue 库）。
- **对 Spool**：**可借鉴**。它证明"逐帧 AX 写"在真实产品里可运维，并且给出 Spool 目前没有的两件东西：按实测单帧成本自适应调频、显式中断/retarget 策略。

### Moom（商业工具）

- 只能确认产品级事实，无实现文档：动画默认开、可在 General 设置关（*"Moom animates certain kinds of window resizing/moving by default now. You can switch this off in the general settings."*，Moom 4.0）；遵守 Reduce Motion（*"Animations are disabled if the user has 'Reduce Motion' enabled …"*，Moom 4.1.1）；另有吸附轮廓动画可关 https://manytricks.com/moom/releasenotes/ 。
- 其余全部字段（像素归属、移动/缩放手段、配置键、retarget、逐帧成本）：**未核实**——官方站点只有产品页与更新说明，`/moom/help/`、`/moomfaq`、`/moom/manual/` 均 404。
- **对 Spool**：**仅作参照**，只有"有总开关 + 尊重 Reduce Motion"两条产品事实可引。

### BetterTouchTool（商业工具，剔除窗口动画）

官方文档里叫 "Animated" 的东西**不是窗口动画**：*"Animated (with Duration) animates the preview overlay, and Use rounded corners (with Radius) rounds its corners."* https://docs.folivora.ai/docs/window-snapping/advanced 。窗口本体的移动/缩放路径（拖拽吸附、`Start Moving`/`Stop Moving`）文档只讲触发与时序，没有任何动画说明 https://docs.folivora.ai/docs/window-snapping/moving-resizing 。

**结论**：BTT 的窗口本体动画按"无一手来源"剔除；能引的只有"动画做在自己的 overlay 上、窗口本体瞬写"这条产品取舍，对 Spool 无可借技术。

## Windows 型

Windows 上没有「合成器即 WM」的选项：组合式 WM（komorebi、Seelen UI）只能 `SetWindowPos` 写别人的 HWND，能拿到的合成器能力只有 DWM（`DwmRegisterThumbnail`、cloak）。所以这一组的做法与 macOS 高度同构。

### komorebi（类别 C：快照 + DWM thumbnail）

- **像素归属**：合成器（DWM）。真窗口先被 cloak 隐藏，屏幕上是「窗口快照（`PrintWindow(PW_RENDERFULLCONTENT)` 位图）」贴在一个 layered 宿主窗口上、再由 DWM thumbnail 复合的一层：「While a movement animation runs, the real window stays cloaked and still, and a thumbnail of it is moved and scaled instead. Every thumbnail is composed onto one shared host window that covers the whole virtual screen」https://github.com/LGUG2Z/komorebi/blob/72aa4c97ade72b802a008bdba4bf59cca04df665/komorebi/src/animation/ghost.rs#L1-L14 。宿主是 `WS_EX_LAYERED|TOOLWINDOW|NOACTIVATE|TRANSPARENT` 的 `WS_POPUP`，覆盖整个虚拟屏，非缩略图区透明、不吃鼠标 https://github.com/LGUG2Z/komorebi/blob/72aa4c97ade72b802a008bdba4bf59cca04df665/komorebi/src/animation/ghost.rs#L269-L297 。
- **移动**：不逐帧写真实窗口。每帧只调一次 `DwmUpdateThumbnailProperties` 改缩略图目标矩形——「animating a ghost costs a single DwmUpdateThumbnailProperties call per frame: no window has to be moved」同文件 L6-L8；真窗口在动画开始后由**独立线程**一次性 `position_window(hwnd, target, top, false)` https://github.com/LGUG2Z/komorebi/blob/72aa4c97ade72b802a008bdba4bf59cca04df665/komorebi/src/animation/ghost_dispatcher.rs#L187-L221 。legacy 兜底路径才逐帧 `move_window`（窗口最小化/已销毁、缩略图不可用时）同文件 L579-L584。
- **缩放**：纹理缩放（DWM 在 GPU 上拉伸静态位图）。真窗口在 ghost 期间已在新尺寸下完成布局，进度到 `REVEAL_AT = 0.55` 时把真窗口显示出来、ghost 淡出，所以末端看到的是真窗口目标尺寸内容而不是被拉伸的旧图 https://github.com/LGUG2Z/komorebi/blob/72aa4c97ade72b802a008bdba4bf59cca04df665/komorebi/src/animation/ghost.rs#L850-L877 。对 swap chain 类窗口（Chromium/Electron/Terminal/WPF）额外做「多 1px 再回来」的 resize 抖动，逼 DirectComposition 按最终尺寸重建渲染目标 同文件 L879-L895——这与 Spool 的「组合写坑」属同一类客户端怪癖。
- **时长与缓动**：用户配置决定，`komorebi.json` 的 `animation` 对象：`animation.enabled`、`animation.duration`（默认 250 ms，可按类型 `{"movement":250,"workspace":350}`）、`animation.fps`（默认 60）、`animation.style`（默认 `Linear`）、`animation.ghost_movement` https://github.com/LGUG2Z/komorebi/blob/72aa4c97ade72b802a008bdba4bf59cca04df665/docs/common-workflows/animations.md 。缓动是内置枚举 31 个具名 + `CubicBezier(f64,f64,f64,f64)` https://github.com/LGUG2Z/komorebi/blob/72aa4c97ade72b802a008bdba4bf59cca04df665/komorebi/src/core/animation.rs#L12-L79 。起始 rect 取真窗口当前实际 rect，因此半路重启不跳 https://github.com/LGUG2Z/komorebi/blob/72aa4c97ade72b802a008bdba4bf59cca04df665/komorebi/src/window.rs#L394-L470 。
- **在飞改目标**：取消重起但从屏幕当前位置继续。同 hwnd 的在飞动画先 `cancel(key)`，旧 dispatcher 的 `cleanup_on_cancel` 把真窗口 `position_window` 到「最后一次 ghost 画到的 rect」，然后 uncloak、销毁 ghost，新动画以该 rect 为起点；注释直说这就是不回弹机制：「Snap the real window to wherever the ghost was last drawn so the next dispatcher can capture an accurate start_rect.」https://github.com/LGUG2Z/komorebi/blob/72aa4c97ade72b802a008bdba4bf59cca04df665/komorebi/src/animation/ghost_dispatcher.rs#L636-L688
- **逐帧成本**：像素合成在 DWM/GPU；每帧 CPU 是一个 batch 一条线程做 lerp + 每 ghost 一次 `DwmUpdateThumbnailProperties` + `DwmFlush()`，再 `sleep` 补足 `1000/fps` https://github.com/LGUG2Z/komorebi/blob/72aa4c97ade72b802a008bdba4bf59cca04df665/komorebi/src/animation/engine.rs#L137-L193 。官方警告 fps 与 duration 越高 CPU 越高。
- **已知限制**：官方文档直接写「This feature is not considered stable, and you may encounter visual artifacts from time to time.」，且只对同显示器同 workspace 生效 https://github.com/LGUG2Z/komorebi/blob/72aa4c97ade72b802a008bdba4bf59cca04df665/docs/common-workflows/animations.md 。#1781：shared ghost host 的缩略图在 landing 卡住时永不回收 → 整屏残留置顶「幽灵图片」，`post_render→reveal(1.0)→finish_resize()` 是无超时 `join()` https://github.com/LGUG2Z/komorebi/issues/1781 。#1729：`ghost_movement: true` 时 Win+D 会污染 workspace 状态 https://github.com/LGUG2Z/komorebi/issues/1729 。
- **对 Spool**：**仅作参照（分层思路可借鉴）**。「快照/纹理 + 覆盖层 + 被动画对象隐藏 + 目标一次性落位 + 中断时对齐到屏幕位置」与 Mac 上「AppKit 替身 + AX 写 frame」一一对应；但它 90% 的实现价值建立在 DWM thumbnail 这个 macOS 没有的 API 上。

### Seelen UI（类别 C/D 双模式，最贴近 Spool 的约束）

- **两种模式，像素归属不同**：`Realtime` 由**应用自己**重绘（每帧 `SetWindowPos`，内容实时 reflow，帧率受目标 app 处理 resize 的速度限制）；`Buffered` 由**合成器纹理**承担（真窗口 cloak 后一次 resize，屏幕上动画的是被拉伸的 DWM thumbnail，「Frames are pure composition, so fps does not depend on the target app, but content is scaled during the animation instead of reflowing」）https://github.com/eythaann/Seelen-UI/blob/de267004b459ec2f2307914272ffe6e36109ee9a/libs/positioning/src/lib.rs#L24-L35 。产品里调用点写死 `Buffered`，只有 app quirk `breaks_when_cloaked` 才降级 `Realtime`，模式不暴露给用户 https://github.com/eythaann/Seelen-UI/blob/de267004b459ec2f2307914272ffe6e36109ee9a/src/service/modules/window_positioning/application/mod.rs#L55-L96 。
- **移动**：Buffered 每帧只改缩略图矩形（「the target app is never awaited during the animation」）；Realtime 每帧 `SetWindowPos`，但**移动每帧做、resize 隔帧做**（最后一帧必 resize），且插值像素没变就跳过本次调用 https://github.com/eythaann/Seelen-UI/blob/de267004b459ec2f2307914272ffe6e36109ee9a/libs/positioning/src/lib.rs#L328-L397 。
- **缩放**：Buffered 是纹理拉伸，并按 `DWMWA_EXTENDED_FRAME_BOUNDS` 扣掉不可见边框外扩，否则纹理被边框比例拉变形 https://github.com/eythaann/Seelen-UI/blob/de267004b459ec2f2307914272ffe6e36109ee9a/libs/positioning/src/windows/overlay.rs#L119-L140 。一般 app 在 cloak 状态下**预 resize**，缩略图展示目标尺寸内容、最后一帧 1:1 清晰落位；Chromium/Electron 这类「cloak 时停渲染」的 app 则不预 resize，拉伸旧内容，真 resize 放到 uncloak 前 https://github.com/eythaann/Seelen-UI/blob/de267004b459ec2f2307914272ffe6e36109ee9a/libs/positioning/src/lib.rs#L410-L426 。
- **时长与缓动**：`animations.enabled`（默认 true）、`animations.durationMs`（默认 200）、`animations.easeFunction`（默认 `EaseOut`，字符串名，解析失败回落 `Linear`）https://github.com/eythaann/Seelen-UI/blob/de267004b459ec2f2307914272ffe6e36109ee9a/libs/core/src/state/settings/mod.rs#L323-L340 ；帧间隔硬下限 `FRAME_DURATION = 8ms`（≈120 fps 上限）。
- **在飞改目标**：Buffered **就地 retarget，不重起、不回弹**——`AnimationSignal::Retarget` 发给运行中的线程，线程以「屏幕上当前 rect」为新起点重建 segment，复用线程/覆盖层/缩略图/cloak；进度到位那一刻先关 retarget 闸门再 drain 一次，避免最后一刻的 retarget 丢失 https://github.com/eythaann/Seelen-UI/blob/de267004b459ec2f2307914272ffe6e36109ee9a/libs/positioning/src/lib.rs#L165-L272 。Realtime 是取消重起（`interrupt()` + `wait()`），且拒绝 retarget。中断时把真窗口留在「用户最后看到的位置」：注释原文 "Leave the real window where the user last saw it so the next animation starts from there instead of jumping." 同文件 L489-L547。Realtime 还有漂移重基线：真窗口实际 rect 与上一帧设定值偏差 >10px（跨 DPI 时 OS 会同步改尺寸）就把 segment 起点重设为实际 rect。
- **逐帧成本**：Buffered 由 GPU 出帧，CPU 每窗口一条线程，用高精度可等待计时器（`CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`，~100ns vs `thread::sleep` 的 ~15.6ms）按绝对时刻 sleep，线程优先级提到 `THREAD_PRIORITY_HIGHEST` https://github.com/eythaann/Seelen-UI/blob/de267004b459ec2f2307914272ffe6e36109ee9a/libs/positioning/src/windows/timer.rs#L13-L58 。`DwmFlush` 只在覆盖层 Drop 时调一次，不在逐帧路径上。
- **已知限制**：源码按窗口类维护 quirk 表，等于官方登记的失败模式——`CabinetWClass`/`ExplorerWClass` 每帧必须带 redraw；`Chrome_WidgetWin_*` cloak 期间停渲染、不能预 resize；`MozillaWindowClass` 被 cloak 会误判在别的虚拟桌面并新开空窗口，因此永不 buffered https://github.com/eythaann/Seelen-UI/blob/de267004b459ec2f2307914272ffe6e36109ee9a/libs/positioning/src/windows/mod.rs#L58-L73 。另有 `SWP_NOSENDCHANGING` 必须带的坑（否则 Explorer 对每帧 `WM_WINDOWPOSCHANGING` 反应导致严重瑕疵），以及 `DeferWindowPos` 不支持该 flag 故被弃用 https://github.com/eythaann/Seelen-UI/blob/de267004b459ec2f2307914272ffe6e36109ee9a/libs/positioning/src/windows/window.rs#L66-L106 。最小化动画实现 `AnimateWindow(AW_SLIDE…)+sleep(1000)` 整段被注释掉、未启用 https://github.com/eythaann/Seelen-UI/blob/de267004b459ec2f2307914272ffe6e36109ee9a/libs/positioning/src/minimization.rs#L1-L48 。
- **对 Spool**：**可借鉴**。它是「只有写别人窗口 frame 的能力 + 自建覆盖层」前提下的完整实现，与 macOS 上「AX 写 frame + AppKit 替身」一一对应；`Realtime/Buffered` 双模式、quirk 表、retarget 复用资源、绝对时刻帧计时这四件结构可直接搬。

### GlazeWM（类别 E，官方明确不做）

- **移动 / 缩放**：一次性 `SetWindowPos`（`SWP_NOACTIVATE|NOZORDER|NOCOPYBITS|NOSENDCHANGING|ASYNCWINDOWPOS|FRAMECHANGED`），resize 走 `SWP_NOMOVE` 变体 https://github.com/glzr-io/glazewm/blob/5709ad0a3c7c386bbc3e38166a865ffc12937515/packages/wm-platform/src/platform_impl/windows/native_window.rs#L200-L247 。无覆盖层、无纹理。
- **时长与缓动**：不存在。`user_config.rs` 与 `sample-config.yaml` 中 animation/fade/transition 全为 0 命中 https://github.com/glzr-io/glazewm/blob/5709ad0a3c7c386bbc3e38166a865ffc12937515/packages/wm/src/user_config.rs 。历史澄清（易误读）：v2 的 "window animations" 开关是 `SystemParametersInfo(SPI_SETANIMATION)` 开关 Windows 自带的最小化/最大化动画，不是自己的移动动画 https://github.com/glzr-io/glazewm/pull/389 。
- **在飞改目标**：不适用；相邻行为是工作区切换用 **cloaking**（`IApplicationView::set_cloak`），维护者原话「We use a new method called 'cloaking' for showing/hiding windows between workspaces, which doesn't have animations.」https://github.com/glzr-io/glazewm/issues/647#issuecomment-2511433824
- **已知限制**：社区三次提交动画实现均未合入主干——PR #1199（open，含开幕/移动/缩放 + 刷新率感知 + cancel-and-replace）、#1392（closed 未 merge）、#818（closed 未 merge）https://github.com/glzr-io/glazewm/pull/1199 。
- **对 Spool**：**仅作参照**。「纯 `SetWindowPos` + cloak 的无动画路径在 Windows 上完全可用」是可引的基线，无过渡实现细节。

### FancyZones（类别 E，不做动画）

- **移动**：一次 `SetWindowPlacement`（`WPF_ASYNCWINDOWPLACEMENT`），并因历史 issue #365 连着调两次让 Windows 正确处理缩放 https://github.com/microsoft/PowerToys/blob/7060cd09a87bc9b9ace904987ab21771bb7d9d27/src/modules/fancyzones/FancyZonesLib/WindowUtils.cpp#L213-L274 。无逐帧、无纹理、无覆盖层。
- **时长与缓动**：不存在，官方文档页通篇 0 次出现 animation https://learn.microsoft.com/en-us/windows/powertoys/fancyzones 。
- **已知限制**：能力请求长期 open、官方未实现——Issue #12572 正文直说放大到 zone「happens without any animation」https://github.com/microsoft/PowerToys/issues/12572 ；#19912 被维护者 `/dup #12572` 关闭 https://github.com/microsoft/PowerToys/issues/19912 。与动画相邻但不同的问题：zones 覆盖层淡入不遵循系统「关闭动画」设置 https://github.com/microsoft/PowerToys/issues/1911 。
- **对 Spool**：**不可借鉴**（作为动画方案），零实现；只作为反面对照，证明「一次性写 frame」在第三方窗口上足够稳。

## 不做几何动画的对照组

四个「不做」的实现，加上两个「在别人的合成器上做」的实例（SwayFX、picom）。后者很重要：**任务给定前提「picom 只能做透明度、不能改窗口几何」在 picom v12（2024-08）之后不成立**，它的 `geometry` 触发器正是 Spool 替身路径的技术骨架。

### i3（类别 E）

一次 `xcb_configure_window`，不插值；自己触发的 ConfigureNotify 直接丢掉（`add_ignore_event`）https://github.com/i3/i3/blob/next/src/xcb.c#L105-L116 。官方 User's Guide 全文无动画/时长/缓动指令 https://i3wm.org/docs/userguide.html 。维护者 orestisfl 在官方 Discussions 回答「切工作区有转场能否关掉」：「i3 doesn't have any animations, this is probably a compositor you are using. The most popular compositor to use with i3 is picom.」https://github.com/i3/i3/discussions/6009 。已知限制是长期没有真正的双缓冲，切 stack 容器时闪烁（2012 年 issue 至今 open）https://github.com/i3/i3/issues/661 。**对 Spool：不可借鉴**（作为动画模型），只证明「WM 对别人的窗口只能一次写 frame」。

### sway（类别 E）

`sway.5.scd` 里 `animat` 0 命中，配置集只有静态 `opacity`，没有 duration/easing https://github.com/swaywm/sway/blob/master/sway/sway.5.scd 。官方拒绝理由有三条一手回复：#3380「No, sorry, this isn't planned.」https://github.com/swaywm/sway/issues/3380 ；#5998「I don't want to maintain such code. Feel free to implement the feature in a fork」https://github.com/swaywm/sway/issues/5998 ；#7107 给出技术理由——「effects are out of scope, and opacity is nontrivial when an app uses multiple surfaces (e.g. sub-surfaces and popups)」https://github.com/swaywm/sway/issues/7107 。**对 Spool：仅作参照**——「一个应用有多个 surface 时对『窗口』整体做效果难以定义」这条与 macOS 上一个 app 有多个 AX 窗口的子窗口问题同构。

### SwayFX（补充对象：sway 的 fork，类别 A，wlroots 上做几何动画的完整范式）

- **移动**：不写客户端窗口位置，插值 scene node 坐标（`from_x/to_x` → `_arrange_container`）https://github.com/WillPower3309/swayfx/blob/master/sway/desktop/transaction.c#L79-L89 。
- **缩放**：**拉伸纹理**。`wlr_scene_buffer_set_dest_size(buffer, current_content_width, current_content_height)` https://github.com/WillPower3309/swayfx/blob/master/sway/desktop/output.c#L330-L332 。
- **时长与缓动**：`animation_duration_ms <0–5000>` 可配 https://github.com/WillPower3309/swayfx/blob/master/sway/sway.5.scd#L421-L423 ；缓动硬编码 `ease_out_cubic` https://github.com/WillPower3309/swayfx/blob/master/sway/animation_manager.c#L29-L31 。文档只写了 open/close，但代码也补间 move/resize（文档滞后）。
- **在飞改目标**：**取消重起 + 位置吸附（不回弹）**。`add_animation()` 先移除该动画的旧实例、把 progress 归零 https://github.com/WillPower3309/swayfx/blob/master/sway/animation_manager.c#L59-L76 ；起新动画前 `snap_animation_position()` 用上一帧全局坐标算漂移并重写 `from_x/from_y` https://github.com/WillPower3309/swayfx/blob/master/sway/desktop/transaction.c#L139-L146 。
- **已知限制**：代码注释承认补间中 tiled 容器会互相重叠（「animations can have tiled containers overlap in flight」），并因此关掉 blur 的优化路径 https://github.com/WillPower3309/swayfx/blob/master/sway/desktop/output.c#L242-L244 。
- **对 Spool**：**可借鉴**。动画期贴图缩放 + 结束后让客户端到目标尺寸 + retarget 从当前视觉位置续飞，与 AppKit 替身窗口的取舍完全同构（代价同样是缩放期内容模糊）。

### bspwm（类别 E）

一次 `xcb_configure_window` https://github.com/baskerville/bspwm/blob/master/src/window.c#L843-L847 ；`bspwm(1)` 的 Settings 全表没有任何时间/时长/缓动键 https://github.com/baskerville/bspwm/blob/master/doc/bspwm.1.asciidoc 。作者本人在 #478 指出：想切桌面时保留窗口内容需要合成器——「If bsp had some compositor functionality, this would not have been a problem… you could just hide the pixmap containing the window and just not call the unmap function.」，并对照「dwm uses the dirty hack: it doesn't map/unmap anything.」https://github.com/baskerville/bspwm/issues/478 。用户给出的「动画」办法是给 `bspc` 塞 sleep 循环 https://github.com/baskerville/bspwm/issues/831 （该 issue 无 maintainer 回复，不作为拒绝表态）。**对 Spool：不可借鉴**，价值是「每帧一条 configure 请求」的成本反例。

### dwm（类别 E）

`resizeclient()` 一次 `XConfigureWindow` + `XSync`，不插值 https://git.suckless.org/dwm/file/dwm.c.html 。配置只有编译期 `config.h`；官方 patch 列表里与动画相关的只有 `fadeinactive`（非活动窗口淡出），无几何动画 patch https://dwm.suckless.org/patches/ 。官方 FAQ 无动画/合成/透明度条目 https://dwm.suckless.org/faq/ 。**注意**：suckless 官方只有一般性哲学表述「Our philosophy is about keeping things simple, minimal and usable.」https://suckless.org/philosophy/ ，没有点名动画的句子——所以「dwm 为什么不做动画」只能说是代码量预算的结果，不能引作者表态。**对 Spool：不可借鉴**。

### picom（类别 C：合成期偏移 + 纹理缩放 + 旧图混合）

- **像素归属**：合成器。picom 持有窗口 pixmap（X Composite `NameWindowPixmap`），动画期间画的是这份图像。
- **移动**：不改真实 X 窗口几何，而是给绘制层加偏移 `out_layer->window.origin = w->g.x + win_animatable_get(w, WIN_SCRIPT_OFFSET_X)`——窗口在 X 里已经一次性到目标位置，picom 在合成时把它「画回」动画中的位置 https://github.com/yshui/picom/blob/next/src/renderer/layout.c#L54-L60 。
- **缩放**：纹理缩放 `out_layer->scale = {WIN_SCRIPT_SCALE_X, WIN_SCRIPT_SCALE_Y}`，resize 时额外保留旧 pixmap 做 `saved-image-blend`（旧图按 `saved_win_image_scale` 混合）https://github.com/yshui/picom/blob/next/src/renderer/command_builder.c#L99-L130 。
- **时长与缓动**：全部可配。trigger 有 `open/close/show/hide/size/position/color`，`geometry` 是 `size + position` 的别名；timing function 支持 `linear`、`cubic-bezier(...)`、`steps(n, jumpterm)`，加 `delay/duration/start/end` https://github.com/yshui/picom/blob/next/man/picom.1.adoc 。官方 CHANGELOG：「Animations! Yes, now picom officially supports animations.」（v12-rc1，2024-08-12）https://github.com/yshui/picom/blob/next/CHANGELOG.md 。
- **在飞改目标**：**从当前视觉状态续飞，不回弹**。代码注释「Interrupt the old animation and start the new animation from where the old has left off.」；若尺寸或位置变化，把 `offset-x/offset-y` 加上 `x_before - x` 的增量、把 `scale-x/scale-y` 乘以 `width_before / width`，「so that the window will stay in the same position and size after applying the animation. This way the window's size and position won't change discontinuously.」https://github.com/yshui/picom/blob/next/src/wm/win.c#L1945-L1996 。文档层的 `suppressions` 描述同一语义 https://github.com/yshui/picom/blob/next/man/picom.1.adoc 。
- **已知限制**：`size`/`position` 触发器标注 EXPERIMENTAL，官方 WARNING 明说「这些动画也会在你手动拖动/缩放窗口时触发」——它无法区分「WM 布局导致的几何变化」与「用户拖拽」，两者会打架；`geometry-change` 预设同样带 experimental 警告；历史 bug 包含 unredirect 期间使用 geometry 动画崩溃 https://github.com/yshui/picom/blob/next/CHANGELOG.md 。
- **对 Spool**：**可借鉴（机制层面）**。它证明「几何动画可以在客户端不动的前提下，由合成阶段用『偏移 + 纹理缩放 + 旧图混合 + 从当前状态续飞』完成」——这正是替身窗口方案的技术骨架；差别只在像素来源（它拿得到别人的窗口像素，macOS 只能自己截图）。

## 通用机制：为什么「逐帧写别人的窗口几何」是另一条路

两条协议底座的原文，解释了 A/B 类与 D 类的分界不是品味而是规范：

- **X11 / ICCCM**：WM 移动顶层窗口后客户端会收到 synthetic `ConfigureNotify`，「Clients must not respond to being moved by attempting to move themselves to a better location.」；改尺寸时「The response of the client to being resized should be to accept the size it has been given and to do its best with it.」https://xorg.freedesktop.org/archive/X11R7.6/doc/xorg-docs/specs/ICCCM/icccm.html#window_move 。推论（本文分析）：每帧 configure 就是每帧向 X server 发请求、每帧产生 ConfigureNotify、客户端每帧重新布局重绘——这正是 Hammerspoon 那条路（真实窗口逐帧 AX 写）在 X11 上的等价物，也是 Spool 直写路径的等价物。
- **Wayland / xdg-shell**：`xdg_surface.configure` 是 compositor 提议、客户端 `ack_configure` 后自己重排；且「If the client receives multiple configure events before it can respond to one, it is free to discard all but the last event it received.」——**用 configure 事件流驱动逐帧动画在协议层就被允许丢弃** https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/stable/xdg-shell/xdg-shell.xml#L598-L619 。`wl_surface.set_buffer_scale` 要求客户端补更大的 buffer；compositor 单方面缩放纹理只是拉伸 https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml#L1845-L1866 。推论：Wayland 上的「几何动画」天然是合成器贴图动画，而不是真的改窗口尺寸——与 macOS「替身窗口贴图」在工程上同构。

这解释了为什么 A/B/C 类实现全部把「真实几何落位」与「动画」解耦：**协议不允许/不鼓励用几何事件流驱动帧**。macOS 的 AX 写入比 X11 configure 更糟——它没有协议层的 coalescing 保证，也没有 `removeAllAnimations` 这种取消原语。

## 横向对照表

| 对象 | 类别 | 动画期像素归属 | 移动手段 | 缩放手段 | 时长/缓动归属 | 在飞改目标 | 逐帧成本 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Hyprland | A | 合成器拉伸客户端 buffer | 插值渲染矩形 | 旧 buffer 拉伸 + 起点一次 configure | WM 配置（动画树叶 + bezier/spring） | 从当前值续接，弹簧保速度 | 合成器渲染循环 |
| Wayfire | B | 场景图 transformer | 不做（wobbly 例外） | transformer 缩放 | WM 配置（`animate/*_duration`） | `reverse()` 反向续播 | 合成器 + 每帧双次 damage |
| KWin | B | 绘制期 `WindowPaintData` | `Effect.Translation`/`Position` | `Effect.Size`（绘制期缩放） | 调用方毫秒 + `QEasingCurve`，全局倍率 | `retarget`/`redirect`/`freezeInTime`/`cancel` | 合成器绘制阶段 |
| Mutter + Shell | C | 快照 clone + 真实 actor | clone 移动 + actor 反变换 | clone 缩放 + 解冻后客户端重绘 | 硬编码常量，仅总开关 | 未完成的丢弃重铺，已开始的忽略 | 合成器（clone offscreen） |
| yabai | C（私有 SLS） | SkyLight 代理窗口（截图） | 纹理平移 | 纹理拉伸（同一张图） | `window_animation_duration` / `_easing` | 继承当前插值 + 复用旧位图 | yabai 进程 CVDisplayLink + WindowServer |
| Hammerspoon | D | 应用 | 真实窗口逐帧 AX 写（60 Hz） | 应用重渲染 | `hs.window.animationDuration`，缓动硬编码 | 取消不落位、以当前 frame 重起 | Lua 定时器 + AX 往返 |
| Rectangle | D | 应用 | 逐帧 AX 写 | 应用重渲染 | 未核实 | 显式建模（`retarget` 诊断事件） | displayLink + 自适应 30–120 Hz |
| Amethyst | D（无动画） | 应用 | AX 一次到位 | 应用重渲染 | 无 | 无 | 无 |
| komorebi | C（DWM） | DWM thumbnail（快照位图） | 每帧一次 `DwmUpdateThumbnailProperties` | 拉伸快照，55% 进度切真窗口 | `animation.duration/fps/style` | 取消 + 对齐到最后一帧 ghost | DWM GPU + 动画线程 |
| Seelen UI | C/D | thumbnail 或应用 | `/` 每帧调用 | 拉伸或 reflow | `animations.durationMs/easeFunction` | Buffered 就地 retarget，Realtime 取消重起 | GPU 或应用 + 高精度 timer |
| GlazeWM | E | 应用 | 一次性 `SetWindowPos` | 应用重排 | 无 | 不适用 | 无 |
| FancyZones | E | 应用 | 一次性 `SetWindowPlacement` | 应用重排 | 无 | 不适用 | 无 |
| SwayFX | A | 合成器 | 插值 scene node 坐标 | 拉伸纹理 | `animation_duration_ms`，缓动硬编码 | 取消重起 + 位置吸附 | 合成器 |
| picom | C | 合成器（窗口 pixmap） | 合成期偏移 | 纹理缩放 + 旧图混合 | `animations` 脚本（duration/bezier/steps） | 从当前视觉状态续飞 | 合成器 |
| i3 / sway / bspwm / dwm | E | 应用 | 一次 configure | 应用重排 | 无 | 瞬时落位 | 无 |

## 对 spool 的结论

### 1. Spool 的两条路径在这个分类里各有明确同构物

| Spool 路径 | 分类 | 最接近的实现 | 差在哪 |
| --- | --- | --- | --- |
| 直写路径（AX 写真实窗口，应用自己补间） | D | Hammerspoon、Rectangle、Amethyst | 那三家**自己插值**逐帧写；Spool 把插值交给应用，所以时长/缓动不可控 |
| 替身路径（AppKit 替身飞行 + 端点换身份） | C | Mutter + GNOME Shell、komorebi、Seelen `Buffered`、picom、SwayFX、yabai | 那几家都拥有或伪造了「隐藏真实窗口」的能力；Spool 只能 park，靠端点尺寸吻合避免露馅 |

### 2. 可借鉴（有同构物、机制成立）

1. **「真实几何一次性落位 + 动画只作用于可视层」是全部实现的共性，不是选择。** Mutter 的真实 actor 始终等于 `get_frame_rect()`；komorebi/Seelen 先把真窗口 cloak 后一次 resize、只动画纹理；picom 让窗口先在 X 里到位、再合成期画回动画位置；SwayFX 只插值 scene node。Spool 替身路径的 park + 端点替换正是这个结构的 AppKit 版本，方向是对的。
2. **retarget 必须「从当前视觉状态续飞」，且有显式词汇。** 七个独立实现在同一件事上做了同一个处理：Hyprland（`m_Begun = m_Value`）、picom（offset/scale 增量补偿）、komorebi（`Snap the real window to wherever the ghost was last drawn`）、Seelen（`Retarget` 复用资源）、SwayFX（`snap_animation_position`）、Hammerspoon（`stopAnimation(self, false)` + 读当前 frame）、yabai（继承 `tx/ty/tw/th`）。KWin 把这套词汇拆成 `retarget`/`redirect`/`freezeInTime`/`cancel` 四个动词并配 `Strict`/`Relaxed` 重定向模式。Spool 报的「在飞时改目标立刻落位、没有动画」正是缺这一层：要么取消时把可视对象留在当前位置并以其为新起点，要么明确走「瞬时落位」分支并出诊断——两者都不做就会出现观察到的现象。
3. **「不回弹」的通行做法是取消时不落位 + 以当前视觉位置为新起点，而不是从旧起点重新插值。** Hammerspoon 的 `stopAnimation(win, false)`、yabai 的 `skip` 标记、komorebi 的 `cleanup_on_cancel`、Seelen 的 "Leave the real window where the user last saw it" 是同一条规则的四种写法。这条能直接指导 Spool 的替身 retarget 与直写路径的第 2 段取消。
4. **帧节奏应当自适应，而不是固定 60 Hz。** Rectangle 按实测单帧成本在 30–120 Hz 调频；Seelen 用高精度绝对时刻 timer 而不是 `sleep`；komorebi 用 `DwmFlush` 对齐呈现。Spool 现在是引擎 loop 的 60 Hz `on_tick` 推进第 2 段，可借鉴的是「按实测成本升降频 + 绝对时刻」这一层，而不是具体数值。
5. **每帧只做一次最便宜的合成原语。** komorebi/Seelen 每帧只有一次 `DwmUpdateThumbnailProperties`；picom 每帧只改 offset/scale 两个标量。Spool 替身的 `NSAnimationContext` + `animator()` 已经把逐帧交给 AppKit，等价于这条；但反过来看，直写路径若未来需要自己插值，就要付 Hammerspoon 那笔 AX 往返账。
6. **应用怪癖表是必需品，不是补丁。** Seelen 按窗口类维护 quirk（Explorer 要逐帧 redraw、Chromium cloak 停渲染、Firefox cloak 误判）；komorebi 对 swap chain 窗口做 1px resize 抖动；Hammerspoon 对终端/最小尺寸/贴边窗口直接放弃动画。Spool 已有的「组合写位置分量被忽略」「echo 窗」「双轴拆段」属于同一性质，需要一张同类的有界怪癖/降级表。

### 3. 仅作参照（机制可读，不可移植）

- **合成器拥有别人的像素**：Hyprland、Wayfire、KWin、SwayFX 的零成本平滑建立在「合成器绘制别人的 buffer」上。macOS 上窗口像素归应用进程，AX 只能写 frame，没有对应物。
- **DWM thumbnail**：komorebi、Seelen `Buffered` 的每帧成本之所以是 O(1)，靠的是 `DwmUpdateThumbnailProperties`。AppKit 没有等价原语，替身只能自己截图。
- **私有 SkyLight 代理窗口 + SA 注入隐藏真实窗口**：yabai 能做到「替身独占像素、真实窗口彻底隐形」，代价是部分关闭 SIP + 注入 Dock。Spool 的替身路径只能 park（屏外），因此必须有「端点尺寸吻合」这条额外不变量——这也是 ADR-0044 里替身承载缩放的原因。
- **配置模型**（Hyprland 动画树、KWin `AnimationDurationFactor`、Wayfire matcher、komorebi 31 种缓动、Seelen `easeFunction`）：这些是「WM 自己拥有时间线」才能有的东西，对 Spool 的价值在形容词层面（说明「统一缓动」只可能来自自绘时间线），不在实现层面。

### 4. 不可借鉴

- **让应用决定时长**只有 macOS 这一条路（GNOME 把 250 ms 硬编码、其余所有 WM 都自己配置），所以「应用原生 tween 时长不可控、无统一缓动」不是实现缺陷，而是直写路径的结构属性：只要像素和插值都归应用，Spool 就无法统一缓动。
- **picom 无法区分「布局导致的几何变化」与「用户拖拽」**（官方 EXPERIMENTAL 警告）。Spool 的直写路径同样分不清——应用的 tween 对任何 frame 写都生效，包括 reconcile 的纠正写。这条限制在同类实现里普遍存在，不要期待存在干净的解法。
- **i3 / sway / bspwm / dwm 的「不做」不能被当成反例论证**：sway 给出的唯一技术理由是「一个应用有多个 surface 时 effects 难以定义」（#7107），dwm 根本没有表态，只有代码量预算。它们对 Spool 的价值仅是「一次写 frame 足够稳」这条基线。

### 5. 一句话结论

**所有做成动画的窗口管理器，都把「真实几何落位」和「可见运动」分开：谁拥有像素谁就拥有时间线；Spool 替身路径已经站在正确的一类里（C），缺的是 KWin/Hammerspoon 那套「取消不落位、从当前视觉位置续飞」的显式 retarget 语义；直写路径（D）在别处只有 Hammerspoon/Rectangle 这种「自己插值逐帧写」的形态，Spool 选择把插值交给应用，因此统一缓动与时长控制在结构上不可能，只能作为观感兜底。**

## 未核实清单

- Hyprland、Wayfire、Rectangle 的 issue 级 bug 清单：未核实（本轮只读文档与源码，未检索 issue 库）。
- KWin 动画期间真实窗口的输入区域行为：未核实（绘制期变换不影响几何是源码可证的，输入侧未读 `src/input.cpp`）。
- Clutter 帧时钟实现：未核实（属 clutter 仓库）。
- Moom 的动画实现方式、配置键、retarget、逐帧成本：官方只有更新说明，无技术文档（`/moom/help/`、`/moomfaq`、`/moom/manual/` 实测 404）。
- BetterTouchTool 窗口本体动画：官方文档只描述「对吸附预览覆盖层做动画」，窗口本体无一手说明，已按任务要求剔除。
- EWMH 中与 ICCCM `#window_move` 对应的条文：未定位（已读 §2/§3/§5/§10）。
- yabai 的 `window_animation_duration` 在 SIP 部分关闭但 SA 未加载时是否仍按文档工作：#2618 的现场表现暗示 SA 是必要条件，文档未写明。
