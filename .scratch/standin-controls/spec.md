# 替身红绿灯与模糊遮罩带规格

> **Status:** `ready-for-agent`
> **决策来源:** `.scratch/standin-controls/research.md`（Apple primary source + macOS 27 原型 + 仓库代码索引）、owner 需求（2026-11-24）与 owner 追加（红绿灯 hover 才显示、平时隐藏）。
> **范围:** 只在 Snapshot Proxy 替身窗口上增加关闭 / 最小化 / 全屏控件与常驻模糊遮罩带；不改真实窗口的布局语义、不改 overlay、不加 IPC 命令。

## 1. 问题陈述

Snapshot Proxy 替身出现时，真实窗口被 park 在屏幕外（`layout.rs:221-254` 保留 1px 锚点），用户只能看到一张持续刷新的截图。截图里带着真实窗口自己的红绿灯，但那些像素只是图片，点了没有用；用户也无法从替身上关闭、最小化或全屏真实窗口。直接点击替身今天会聚焦并激活真实窗口（`interaction.rs:185-196`），而真实窗口在屏外，用户看不到任何反馈。

同时，截图里原有的红绿灯和我们要画的新控件会叠在一起。需要一条常驻的模糊遮罩带（band）把截图里的原灯盖掉，并让控件在指针移入替身时才淡入，平时不显示。

## 2. 目标与非目标

**目标**

1. 替身窗口显示与真实窗口能力一致的红 / 黄 / 绿控件；不可用的控件隐藏或置灰。
2. 点击映射到真实窗口的关闭 / 最小化 / 全屏；动作后 Spool 通过既有事实链自动对账。
3. 左上角一条常驻的模糊遮罩带，遮住截图里原有的红绿灯，向内容区渐清。
4. 控件默认隐藏，指针进入替身时淡入，离开时淡出；隐藏时不占命中。
5. 绿色按钮悬停出一个自建小菜单（至少含「进入全屏」）。
6. 全部视觉值由 `spool-domain::presentation` 拥有；配置只增加 `standinControls` 表。
7. 不破坏既有的三态渲染、Space 对账、overlay input shape、无回读协议与 pointer 交互不变量。

**非目标**

- 不做 zoom / macOS 半屏 tile（布局会立刻覆盖，见 research §2.4）。
- 不新增键盘快捷键、RPC/CLI 命令或 Swift App 代码。
- 不把 FullscreenApp Space 纳入平铺；不改变全屏窗口离开布局的既有语义。
- 不重做替身窗口的层级 / collection behavior / 截图刷新机制。
- 不做跨 app 的标题栏几何识别；控件用固定原生尺寸。
- 不做完整的 VoiceOver 控件树（只加 label，完整暴露留后续）。

## 3. 术语

使用 `GLOSSARY.md` 中新增的：**Stand-In Controls（替身控件）**、**Control Band（控件遮罩带）**、**Hover Reveal（悬停显形）**、**Control Capabilities（控件能力）**、**Control Action Grace（控件动作宽限期）**、**Control Menu（控件菜单）**。

## 4. 用户故事

1. 作为看到替身的用户，我想在替身上看到红黄绿，以便知道可以直接操作那个被停放的窗口。
2. 作为不想被控件干扰的用户，我想让红绿灯平时隐藏、鼠标移入才出现，以便截图保持干净。
3. 作为想关闭窗口的用户，我想点红点关闭真实窗口，以便不用先把它弄回场上。
4. 作为想最小化窗口的用户，我想点黄点把真实窗口收进 Dock，以便腾出容器。
5. 作为想全屏的用户，我想点绿点让真实窗口进入原生全屏，以便立即获得全屏内容。
6. 作为使用自定义标题栏 app 的用户，我想让不支持的控件隐藏而不是点了没反应。
7. 作为使用不可最小化窗口的用户，我想让黄点置灰，以便知道这个动作现在不可用。
8. 作为从替身进入全屏的用户，我想看到从替身矩形开始的动画，而不是从屏幕角落飞入。
9. 作为关闭带未保存改动文档的用户，我想看到保存 sheet，而不是一个屏外对话框。
10. 作为想快速选择全屏的用户，我想把鼠标停在绿点上看到一个小菜单，以便执行全屏（以及后续扩展动作）。
11. 作为使用多个 Space 的用户，我想让替身控件只在其所属 Space 可见时可操作，以便不会跨 Space 抢焦点。
12. 作为看到截图里旧红绿灯的用户，我想让模糊带始终盖住它们，以便不出现两套红绿灯。
13. 作为关注性能的用户，我想让 band 不增加每帧滤镜，以便 idle 时没有额外开销。
14. 作为想在极小容器里保留内容的用户，我想在替身太小时不显示控件但保留遮罩带。
15. 作为维护者，我想在日志里看到控件动作、结果与宽限期超时，以便定位 app 不支持或全屏失败。
16. 作为审查者，我想让控件留在替身窗口内、不进入 overlay input shape，以便 overlay 的不变量继续成立。

## 5. 设计

### 5.1 控件能力（Control Capabilities）

新增纯值：

```rust
pub struct ControlAvailability {
    pub available: bool,
    pub enabled: bool,
}

pub struct StandInControlCapabilities {
    pub close: ControlAvailability,
    pub minimize: ControlAvailability,
    pub fullscreen: ControlAvailability,
    pub is_full_screen: bool,
}
```

来源与判定（详见 research §1.2、§1.6）：

- `close`：window 的 `AXCloseButton` 属性存在，值是 `AXUIElement`，其 action 列表含 `AXPress`，且 `AXEnabled != false`。
- `minimize`：`AXMinimizeButton` 满足上述条件；**或** window 的 `AXMinimized` 属性可写（现有 `WindowWriting::minimize` 走这条）。
- `fullscreen`：`AXFullScreenButton` 满足上述条件；**或** `AXFullScreen` 属性可写（best-effort fallback，未文档化）。
- `is_full_screen`：沿用现有 `AXFullScreen` 读取（`accessibility.rs:198`）。
- 不读、不使用 `AXZoomButton` 作为全屏。

读取时机（关键，避免 pointer 路径上的 AX IPC）：

- 新增 `WindowReading::control_capabilities(window_id)`，默认实现返回 `Ok(None)`（未知/不支持）。
- daemon 在**消费 Dirty Mark 的 reconcile 边界**为「已呈现且没有缓存」的替身读取能力，每趟最多 2 个；不在 `MouseMoved` / `MouseDown` 处理里读 AX。
- 缓存 `BTreeMap<WindowId, StandInControlCapabilities>`；以下情况失效：该窗口任一 `WindowFactChange`、替身 dismiss、AX snapshot invalidate、Space 切换。
- 未知能力时控件簇先按「全部禁用」绘制；下一个 reconcile 拿到能力后更新。因为控件只在 hover 时可见，通常用户看到时已经就绪。
- Accessibility 被拒绝：不显示控件，记一次 `Error`（desktop category），不反复重试。

### 5.2 控件布局（纯函数）

`spool-domain::presentation` 增加 `StandInControlsPresentationSpec`（默认值见 §5.9），并提供一个纯布局函数（放 `spool-domain::standin` 或 `presentation`，不依赖 AppKit）：

```rust
pub struct StandInControlClusterLayout {
    pub buttons: Vec<(StandInControl, Rect)>,       // 视觉圆
    pub hit_rects: Vec<(StandInControl, Rect)>,     // 命中（外扩）
    pub menu_origin: Option<Point>,                  // 相对替身；无绿钮时为 None
}

/// 遮罩带矩形；即使控件簇因替身太小而不画，band 仍然返回（clamp 到 bounds）。
pub fn standin_control_band(standin: Rect, spec: &StandInControlsPresentationSpec) -> Option<Rect>;

/// 控件簇；替身低于最小尺寸时返回 None。
pub fn standin_control_cluster(
    standin: Rect,
    controls: &[StandInControl],
    spec: &StandInControlsPresentationSpec,
) -> Option<StandInControlClusterLayout>;
```

规则：

- 坐标系：替身窗口局部、左上原点、points（与引擎 `Rect` 一致；平台层再做 AppKit 翻转）。
- 按钮从左到右：close、minimize、fullscreen；缺失的控件不占位（剩余按钮按原顺序左对齐）。
- 簇尺寸：`diameter * n + gap * (n - 1)`；`leading_inset` / `top_inset`。
- 命中矩形：视觉圆外扩 `button_hit_padding`，且不重叠。
- band：左上角 `band_width × band_height`，clamp 到替身 bounds；圆角 `band_corner_radius`。band 永远绘制（若 `enabled && blur`），与控件是否显示无关。
- 控件簇在 `standin.width < minimum_standin_width || standin.height < minimum_standin_height` 时返回 `None`（只有 band）。
- 菜单矩形：绿钮下缘 + `menu_offset`，水平与绿钮左缘对齐；若无绿钮则不提供菜单。底部放不下时翻到绿钮上方，两轴 clamp 到屏幕 visible frame。**翻转与 clamp 由纯函数 `standin_control_menu_layout` 在 domain 一次算成屏幕坐标**，引擎命中与平台绘制共用这个 rect；平台只按给定 rect 画，不重复计算（否则命中与显示会各算一套而错位）。

### 5.3 悬停显形（Hover Reveal）

- 控件默认 `visible = false`；band 常驻。
- 指针进入替身矩形、且该替身属于指针所在 Visible Space（复用 `stand_in_is_in_pointer_space`，`interaction.rs:205-242`）时，daemon 调 `standins.set_controls_visible(window, true)`；平台用 `hover_fade_in_seconds`（默认 0.12s）淡入。
- 指针离开替身，且没有打开的菜单时，`set_controls_visible(false)`；平台用 `hover_fade_out_seconds`（0.18s）淡出。
- 指针进入菜单矩形时保持可见；离开「替身 ∪ 菜单」后关闭菜单并淡出。
- 不使用 `NSTrackingArea` 作为主路径：现有全局/本地 pointer monitor 已经提供事件（`system_event_sources.rs:120-150`），hover 状态在 Engine Loop 里计算，可确定性测试。平台只负责动画。
- Space 不匹配、Space 切换、显示器变化、Stage Manager 暂停、替身 dismiss、daemon stop：立即 `set_controls_visible(false)`、关闭菜单、清 hover 状态。
- 隐藏时没有命中矩形：点击回到既有替身行为（聚焦/激活真实窗口）。

**可发现性（owner 追加问题 4）**：不做首次强制提示；band 的存在本身就是「这里原来有红绿灯」的视觉暗示。可选后续：第一次 hover 时用一次轻微的高亮/延迟；v1 不做。

### 5.4 点击路由

顺序（在 `begin_pointer_interaction` 的 stand-in 分支之前）：

1. **菜单打开且点中菜单项** → 记录 pressed 菜单项；不进入替身聚焦路径。
2. **控件可见且点中按钮命中矩形** → 记录 pressed 控件；不进入替身聚焦路径。
3. **菜单打开且点在菜单外** → 关闭菜单；继续走普通路径（点击可能落到下面的 app）。
4. 否则走今天的 `stand_in_at` → 聚焦/激活真实窗口。

派发规则：

- **MouseDown**：只记录 pressed（button / menu item），显示按下态；不派发、不聚焦。
- **MouseUp**：如果指针仍在同一命中矩形内，派发动作；否则取消。菜单项同理。
- **MouseDragged**：取消 pressed（原生按钮允许拖出取消）。
- **z-order 守卫**：派发前必须确认指针下的顶层窗口就是该替身的 NSWindow（`windowNumber(at:belowWindowWithWindowNumber:)` 或 desktop 端口等价能力）。`stand_in_at` 只按矩形，不能单独作为派发依据。hover 显形不要求 z-order 守卫。
- 点击不被 consume/rewrite：事件仍会到达替身窗口；Spool 只是观察并在引擎里决定动作。替身是 borderless、默认不能成为 key，点击不会激活 Spool。

### 5.5 动作与策略

| 控件 | 动作 | AX 实现 | 失败处理 |
| --- | --- | --- | --- |
| 红 · 关闭 | 关闭真实窗口 | 先 reveal（§5.5），再 `AXPress(AXCloseButton)` | 不撤销、不重试；宽限期结束后 reconcile 恢复；记 Error |
| 黄 · 最小化 | 最小化真实窗口 | 直接 `AXMinimized = true`（现有 `minimize`）；失败再 `AXPress(AXMinimizeButton)`；若失败原因指向 app 未激活，可 `activate_application`（不 reveal）后重试一次 | 仍失败记 Error；窗口保持原状 |
| 绿 · 全屏 | 进入原生全屏 | 先 reveal + activate（§5.6），再 `AXPress(AXFullScreenButton)`；fallback `AXFullScreen = true`（若可写） | 宽限期结束仍未全屏 → 记 Error，reconcile 重新 park |

为什么关闭 / 全屏 reveal-first：

- 关闭可能弹出保存 sheet，sheet 附着在真实窗口上；真实窗口在屏外时用户看不到。reveal 让 sheet 出现在替身位置。
- 全屏的 AppKit 语义偏向 frontmost 窗口；reveal + activate 让动画从用户看到的矩形开始，而不是屏外。
- 最小化不会有需要用户决策的 UI，直接按；原型证明离屏按最小化可行。

reveal 的具体步骤（全部在 Engine Loop / AppKit 主线程，复用既有 writer）：

1. 取该替身当前呈现的代理矩形（`EngineStandIns::standin_rect` 或 `LayoutMemory::interaction_rect`；不读真实窗口 live frame）。
2. `writer.place_interactive(window, proxy_rect)`：把真实窗口放到替身位置；app 可能按 min size clamp（已知且可接受）。若已知 `SnapshotTarget.best_capture_size`，把 clamp 后的目标矩形以替身矩形中心对齐，避免窗口只向右/下溢出；不得为此读真实窗口 live frame。
3. `activate_window(window)`：复用 `system_window_writer.rs:114-136` 的 activate → AXRaise → AXMain → AXFocused。
4. 执行按钮 press。
5. 替身保持 present；真实窗口在它上面（内容相同），用户看到的是真实窗口。动作成功后由事实链收敛；失败后宽限期结束、下一趟布局重新 park，替身恢复。

### 5.6 Control Action Grace（动作宽限期）

目的：动作发出后、事实到达前，避免下一趟 reconcile 把真实窗口重新 park / place，打断全屏动画或关闭过程。

- 派发动作前插入 `PendingControlAction { window_id, action, deadline }`。
- 宽限期内，布局写入包装器对该窗口丢弃 `place` / `park` / `place_interactive`；其他窗口照常。成员对账、`is_layout_writable` 判断、`removals` 照常执行（因此全屏/最小化后窗口仍会被移出 Space）。
- 宽限期内还要跳过该窗口的 `standins.present` / `orderFront`：reveal 已经把真实窗口抬到替身之上，若下一趟布局重新 `orderFrontRegardless` 替身，会把真实窗口/保存 sheet 盖住。`dismiss` 仍按成员移除路径执行，不跳过。
- reveal 的那一次 `place_interactive` 必须在插入 pending 之后**直接走底层 writer**（绕过抑制包装器），否则会被自己挡住。
- 清除条件：
  - close：收到 `Vanished` 或窗口从快照消失 → 清除；超时 1.5s → 清除并记 `Notice`（app 可能弹出了 sheet，窗口仍在）。
  - minimize：收到 `Minimized` 或 `Restored` → 清除；超时 1.5s → 清除并记 `Notice`。
  - fullscreen：下一趟 reconcile 读到 `is_full_screen == true` 或收到 `SpaceChanged` 且窗口已离开布局 → 清除；超时 4s → 清除并记 `Error`。
- 清除后 mark dirty，让下一趟 reconcile 恢复常规布局（若窗口仍在代理态则重新 park）。
- 宽限期不是「回读」：仍然只消费事实，不做 live frame read。

### 5.7 全屏与 Space

- 全屏窗口离开原 Space 的 Window Chain（`is_layout_writable` false → `removals`），替身由 `retain_managed_standins` dismiss。
- 全屏 Space 是 `SpaceType::FullscreenApp`；Spool 不把它当平铺 Space，不新增管理逻辑。退出全屏后，窗口回到原桌面 Space，成员对账重新加入；若容器仍装不下，重新生成替身。
- 绿色控件只出现在替身上，所以它只表达「进入全屏」。退出全屏在真实窗口的全屏 Space 里发生（macOS 自己的绿钮），不在替身上。
- 动作只在替身属于指针所在 Visible Space 时允许；跨 Space 一律拒绝（复用现有激活拒绝路径与诊断）。
- 全屏期间 backdrop 继续由既有 `visible_backdrop_surfaces` 隐藏（`engine_host.rs:3280-3310`）。

### 5.8 控件菜单（Control Menu）

- 呈现：一个 Spool 自有的 child borderless `NSPanel`；`.nonactivatingPanel`、`canBecomeKey = false`、`becomesKeyOnlyIfNeeded = true`、level `Floating`、`collectionBehavior = Transient | IgnoresCycle`、`hasShadow = true`。不用 `NSPopover`（理由见 research §3.5）。
- 触发：指针在绿钮命中矩形内持续 `menu_open_delay_seconds`（默认 0.32s）；在 Engine Loop 的 LoopBoundary 检查，不新增定时器。
- 内容（v1，owner 2026-11-25 拍板）：
  - `进入全屏` —— 等同绿钮点击。
  - `最大化（Spool）` 与 `移到下一个显示器` **推迟到后续票**，不在 03 落地。原因：替身场景下真实窗口在屏外且未聚焦，既有 `EngineCommand::Maximize` 依赖异步到达的 AX 焦点事实来选目标，紧跟 reveal 调用很容易变成「按了没反应」；要可靠必须先给 Maximize 增加显式 target 入口并处理焦点落地，属于跨模块改动。菜单类型（`StandInControlMenuAction`）与呈现结构已按可扩展形状实现，新增条目只需加变体与一个 dispatch 分支。
  - 不提供 zoom / 半屏 tile。
- 交互：菜单项按下/抬起与按钮同一套 pressed 语义；选中后派发动作并关闭菜单。
- 关闭：指针离开「替身 ∪ 菜单」、菜单外 MouseDown、Space 切换、替身 dismiss、暂停、动作派发后。
- 命中：菜单矩形是额外命中区域；菜单 panel 自身捕获点击（`ignoresMouseEvents = false`），但动作仍由引擎派发。菜单 panel 不需要私有 input shape。
- 菜单与替身同 Space：panel 在替身所在 Space 上 order front；切 Space 时关闭（不常驻）。

### 5.9 呈现规格（domain presentation）

`StandInControlsPresentationSpec`（默认值，单位 pt）：

```rust
pub struct StandInControlsPresentationSpec {
    pub enabled: bool,                 // 来自 config
    pub blur: bool,                    // 来自 config
    pub material: PresentationMaterial,          // HudWindow（band 可选底）
    pub blending: PresentationBlending,          // WithinWindow
    pub effect_state: PresentationState,         // Active
    pub button_diameter: f64,          // 14.0
    pub button_gap: f64,               // 9.0
    pub leading_inset: f64,            // 9.0
    pub top_inset: f64,                // 9.0
    pub button_hit_padding: f64,       // 4.0
    pub band_width: f64,               // 120.0
    pub band_height: f64,              // 44.0
    pub band_corner_radius: f64,       // 10.0
    pub band_veil_alpha: f64,          // 0.85（仅 fade 区；平台期恒为 1.0）
    pub band_fade_exponent: f64,       // 1.2
    pub band_blur_downscale: f64,      // 14.0
    pub minimum_standin_width: f64,    // 84.0
    pub minimum_standin_height: f64,   // 36.0
    pub hover_fade_in_seconds: f64,    // 0.12
    pub hover_fade_out_seconds: f64,   // 0.18
    pub menu_open_delay_seconds: f64,  // 0.32
    pub menu_width: f64,               // 180.0
    pub menu_item_height: f64,         // 24.0
    pub menu_offset: f64,              // 4.0
    pub close_color: PresentationColor,      // 需要新的 Rgba 变体或固定色
    pub minimize_color: PresentationColor,
    pub fullscreen_color: PresentationColor,
}
```

红/黄/绿的精确色值（`#FF5F57` / `#FEBC2E` / `#28C840`）需要 `PresentationColor` 增加一个 `Rgba` 语义（或在 spec 中用 `BackdropColor::Rgba`）。不要把这些十六进制写进 `spool-platform`；`scripts/check-workspace:386-394` 会检查视觉 token。

平台映射：`spool-platform/src/presentation.rs` 增加 `material` / `blending` / `color` / `color_rgba` 的映射；新模块 `standin_controls.rs` 只消费 spec 与映射，不出现 `NSVisualEffectMaterial::`、`whiteColor` 等 token。

### 5.10 遮罩带实现

**主方案（推荐，原型验证）**：截图模糊副本 + 2D 渐变 + veil。

1. 每趟截图刷新时（`snapshot_refresh_interval_ms`，默认 500ms），从新截图的左上 band 区域生成 downsample 副本（`band_blur_downscale`），保存为 band 视图的 contents。
2. band 视图拉伸回 band 矩形（bilinear 平滑即模糊），用 `CALayer.mask`（2D alpha ramp）淡出；mask 图小（如 64×32）并拉伸。
3. veil：同尺寸纯色（中性深色）图层，与 band 共用同一 ramp。ramp 是**不透明平台期 + 衰减**：在控件簇命中包络（`standin_control_plateau_size`，默认 73×27 pt）内**完全不透明（α = 1.0）**，这是固定规格、不随 `band_veil_alpha` 变化；出了平台期用 `BAND_VEIL_PLATEAU_TRANSITION` 宽的 smoothstep 从 1.0 平滑回落到 `band_veil_alpha * (1-progress)^p` 指数曲线，衰减到右/下 0。`band_veil_alpha`（默认 0.85）只控制平台期外的 fade 强度。平台边界与过渡终点都连续（平台边界零斜率，过渡终点与指数曲线同值同斜率），不会出现台阶或跳变；簇正下方的烘死灯（含聚焦窗口彩灯）因此被完全盖住。band 被小替身裁短时按真实 band 尺寸重新光栅化 ramp，平台期在屏幕上仍是 73×27 pt。
4. z-order：`snapshot_view` → `band_view`（模糊副本）→ `veil_view` → `icon_view` → `controls_view`。按钮/徽标必须在 band 之上（`maskImage` / layer mask 不 mask 兄弟视图，但 band 不应盖住它们）。
5. band 的裁剪区域按**替身 bounds** 的左上角计算，再映射到截图的 stretched 坐标（截图用 `ScaleAxesIndependently` 填满 bounds，`system_standin.rs:58`），保证与屏幕上的截图逐像素对齐。
6. `blur = false`：不创建 band/veil；控件仍在 hover 时显示（截图原灯会露出，用户自选）。
7. `enabled = false`：不创建 band、不创建控件、不读能力，完全回到今天的行为。

**可选底**：在模糊副本下再放 `NSVisualEffectView(.withinWindow, material)`，默认关闭；开启时 veil 仍不可省（research §4.2 证明材质单独不够）。

**退化方案**：若无 snapshot 图像可用（截图尚未到达），band 显示为纯 veil（无模糊副本）；仍能遮住底板/徽标区域，不闪空。

**性能**：band 只在截图刷新时重新生成；稳态无每帧滤镜。不要用 `CALayer.backgroundFilters` 或每帧 `CIGaussianBlur`。每个替身最多一个 band 图 + 一个 veil 图 + 控件 layer。

### 5.11 平台呈现接口

扩展 `StandInPresenter`（domain，带默认实现以保持 fake 兼容）：

```rust
fn set_controls_visible(&mut self, _stand_in: StandIn, _visible: bool) {}
fn present_controls(&mut self, _stand_in: StandIn, _capabilities: StandInControlCapabilities) {}
fn present_control_menu(&mut self, _stand_in: StandIn, _menu: Option<StandInControlMenuPresentation>) {}
```

- `StandInControlMenuPresentation` 携带菜单项标题、启用态与矩形；platform 只负责画，不算命中、不决定动作。
- `ManagedStandIns` 直接转发；`SystemStandInPresenter` 实现绘制与动画；`spool-testkit` / 测试 fake 用默认实现或记录事件。
- 菜单由一个共享 panel 承载（同一时刻最多一个菜单），由 `SystemStandInPresenter` 持有；替身 dismiss 时关闭。
- 控件绘制用 CALayer（圆 + SF Symbol glyph）或 `NSImageView`；不使用可交互的 `NSButton`（避免 AppKit 自己处理点击造成双派发）。所有点击由引擎 pointer stream 决定。
- `StandInWindowAttributes` 扩展只读事实供 probe/测试：`band_enabled`、`controls_visible`、`button_frames`、`menu_open`、`controls_opacity`。

### 5.12 配置

```lua
-- 替身红绿灯与遮罩带。enabled=false 完全回到旧行为；blur=false 保留控件但不画遮罩带。
standinControls = {
  enabled = true,
  blur = true,
}
```

- 严格解析：未知字段报错，类型错误报错（与 `backdrop` 一致，`parse.rs:110-160`）。
- 默认值进 `LayoutConfig::default()`；缺省时行为不变（enabled/blur 默认 true，即新行为默认开启）。
- 不新增其他配置键；视觉微调走 presentation spec 的默认值（需要用户可调时再开票）。

## 6. 生命周期与事件交互

| 事件 | 行为 |
| --- | --- |
| 替身 present（首次） | 创建 band/controls layer；在下一个 reconcile 探测能力；控件默认隐藏 |
| 截图 Ready | 更新 snapshot + 重新生成 band 模糊副本 |
| 指针进入替身（同 Space） | hover 显形（淡入）；绿钮持续悬停开菜单 |
| 指针离开 | 关闭菜单、淡出；隐藏时无命中 |
| MouseDown/Up | pressed 跟踪；命中 + z-order 守卫 → 派发 |
| 动作派发 | 插入 grace → reveal（close/fullscreen）→ AX press |
| Vanished | 清状态、dismiss 替身、清能力缓存 |
| Minimized | 清状态、窗口移出布局、dismiss 替身 |
| Resized / Moved / SpaceChanged | 使能力缓存失效；全屏事实到达时清 grace |
| Space 切换 / 显示器变化 | 关闭菜单、隐藏控件、清 hover；能力缓存失效 |
| Stage Manager 暂停 / tiling off | 关闭菜单、隐藏控件、清全部状态（随 `dismiss_all`） |
| 替身 dismiss / `dismiss_all` / `stop` | 关闭菜单、清 hover、pressed、pending、capabilities |
| `standin-space` 重建替身 | 新替身重新 present；能力缓存按窗口 id 复用或重新探测 |

## 7. 诊断

复用既有六类 category，不新增：

- **engine**：`standin control action`（派发/完成/宽限超时），字段 `window`、`control`（close/minimize/fullscreen）、`action`（dispatch/reveal/press/grace-expired）、`outcome`、`reason`。派发成功记 `Notice`；宽限超时记 `Error`（fullscreen）或 `Notice`（close/minimize）。
- **desktop**：能力读取失败、AX press 失败、Accessibility 拒绝，字段同上 + `AXError` 数字。读取失败记 `Info`（一次），press 失败记 `Error`。
- 不新增 category 或 level（`DiagnosticLevel` 只有五档）。

## 8. 测试决策

**什么算好测试**：只断言调用方可观察的事实——能力值、控件是否可见、命中/派发了哪个动作、writer 是否收到写、grace 是否抑制了写、菜单是否打开/关闭、替身是否 dismiss。不断言私有函数调用顺序，不为测试暴露 production 可变旁路。

**确定性 seam**：`EngineHost` + scripted desktop + fake `EngineStandIns` + recording `WindowWriting` + fake `DiagnosticsReporting`。fake 需要表达：
- 指针位置、显示器/Space、窗口事实与能力；
- 顶层窗口命中（z-order 守卫）；
- writer 记录 `place` / `park` / `minimize` / `close` / `enter_fullscreen`；
- presenter 记录 `set_controls_visible` / `present_controls` / `present_control_menu`。

**必须覆盖的确定性行为**：

- 纯布局：不同替身尺寸/按钮数量下的 band、按钮、命中矩形；低于最小尺寸隐藏；缺失绿钮时红黄左对齐；菜单 origin 与边缘翻转。
- 配置：默认值；`enabled=false`；`blur=false`；未知字段/类型错误。
- 能力：四种组合（available/enabled）映射；`AXMinimized`/`AXFullScreen` settable fallback；`AXZoomButton` 不被当成 fullscreen。
- hover：进入替身 → `set_controls_visible(true)`；离开 → false；跨 Space → 不显示；暂停/切 Space → 隐藏；隐藏时点击走既有聚焦路径。
- 命中：可见时点红/黄/绿 → 对应 writer 调用一次，且不触发聚焦/激活；隐藏时点击 → 聚焦/激活，不派发；z-order 不命中 → 不派发；按下后拖出 → 不派发。
- 能力门控：unavailable/disabled → 不派发。
- 菜单：绿钮悬停 320ms → `present_control_menu(Some)`；进入菜单保持；离开两者 → None；点菜单项 → 派发；菜单外点击 → 关闭。
- grace：pending 期间该窗口的 `place/park` 被丢弃，其他窗口照常；匹配事实清除；超时清除并记诊断；reveal 的那次写入不被丢弃。
- close → Vanished 后替身 dismiss、状态清理；minimize → Minimized 后移出布局；fullscreen → `is_full_screen` 后移出布局、替身 dismiss；退出全屏后成员对账重新加入（现有行为）。
- 所有 pointer 处理路径**零 live AX 读取**：`live_window` / `control_capabilities` 只在 reconcile 边界调用。
- 无真实窗口写：hover/menu 路径不产生 `place/park`。

**真机测试决策（全部 `待人工验收`）**：

- 视觉（human-required，profile `macos-27`、`gui-session`、`screen-recording`、`visual-observation`）：Chrome / Telegram / Notes 的替身上，band 完全遮住截图里的原红绿灯；hover 淡入、离开淡出；绿钮菜单；红黄绿观感与原生一致。
- 行为（desktop-disruptive，profile `macos-27`、`accessibility`、`multi-space`、`chrome-or-electron`）：对真实 parked 窗口关闭（含未保存文档）、最小化、进入全屏；确认全屏 Space 切换、退出后恢复；确认没有把窗口留在屏外或让 sheet 不可见。
- 回归：替身截图刷新、Space 对账重建、Maximize、焦点、Split/Slot Drag 不受影响。
- 本任务不改 `scripts/`；实现票若新增 `RM-CONTROLS-*`，必须在同一提交同时改 `scripts/real-machine-regression` 与 runbook，并跑 `./scripts/check-doc-contracts`。否则真机项只登记在 ticket 的验收框并标 `待人工验收`。

## 9. 不在范围内

- 键盘快捷键、RPC/CLI 命令、Swift App / 菜单栏 UI。
- zoom / macOS 半屏 / 平铺预览。
- 全屏 Space 的平铺管理、退出全屏自动恢复原 frame（沿用 macOS + 现有 reconcile）。
- 自定义标题栏几何检测、按 app 调整红绿灯位置。
- 替身窗口改成 NSPanel / 改 collection behavior / 改 input shape。
- 控件的完整 VoiceOver 控件树（只加 label）。
- 失败动作的自动重试或队列（只记诊断，由用户重试）。

## 10. 实现 ticket

依赖顺序：

1. [01: 替身控件带、悬停显形与红点关闭](issues/01-control-band-hover-and-close.md) —— `Blocked by: none`
2. [02: 黄点最小化真实窗口](issues/02-minimize.md) —— `Blocked by: 01`
3. [03: 绿点全屏与悬停菜单](issues/03-fullscreen-and-menu.md) —— `Blocked by: 01`
4. [04: 真机视觉与行为验收](issues/04-real-machine-verification.md) —— `Blocked by: 01, 02, 03`

每票都是用户可见的纵向切片；01 建立 band、hover、能力管线与关闭动作，02/03 各自打通一个动作，04 只做真机证据与视觉校准。

## 11. 验收（整体）

- [ ] `standinControls.enabled = false` 时与今天行为逐像素一致（无 band、无控件、无新 AX 读取）。
- [ ] 默认替身上只有 band，看不到截图原红绿灯；指针进入后红黄绿淡入。
- [ ] 红点关闭、黄点最小化、绿点全屏各自作用于真实窗口，并在动作后自动对账。
- [ ] 不支持的控件隐藏，disabled 的控件置灰不可点。
- [ ] 隐藏时点击替身仍是今天的聚焦/激活行为。
- [ ] 全屏进入/退出、Space 切换、替身重建、Stage Manager 暂停都能收敛。
- [ ] `cargo test -p spool-domain -p spool-config -p spool-daemon -p spool-platform` 通过；提交前按 AGENTS.md 跑完整确定性套件。
- [ ] 真机视觉/行为项在 ticket 中标 `待人工验收`，未运行前不写 PASS。

## 12. 需要 owner 拍板

1. 关闭 / 全屏是否 reveal-first（推荐是；代价是动作前真实窗口短暂出现在替身位置）。
2. 绿钮菜单内容（已决，2026-11-25）：v1 只放「进入全屏」；「最大化（Spool）」与「移到下一个显示器」推迟到后续票（见 §5.8）。
3. band veil 强度（已决，2026-11-25）：`band_veil_alpha` 由 0.80 提到 0.85，同时把 ramp 改成平台期 + 衰减；不加到 1.0、不整片加浓，避免变成实心灰板。
   - 后续修订（2026-11-25，owner 拍板）：真机实测 0.85 在平台区仍留约 15% 残差，聚焦窗口的彩灯仍可辨认。平台期（控件簇命中包络，~73×27 pt）改为**完全不透明 α = 1.0**，作为不随配置变化的规格；`band_veil_alpha` 0.85 只保留在平台期外的 fade 区。整片 band 仍是渐变，不是实心灰板。
4. inactive app 时按钮是否保持彩色（推荐保持）。
5. 最小替身尺寸 84×36 是否合适。
6. 关闭未保存文档：是否只在 `AXEdited` 为 true 时 reveal，还是始终 reveal。
