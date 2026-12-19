# 屏幕对象分三层：下方 Underlay、上方 Overlay 与常驻 Proxy

> Status: Accepted. 2026-11-27.
> 模型依据：`.scratch/layer-model/model.md`（已合入 `faac67ec`）。owner 于 2026-11-27 拍板本文列出的全部取舍。
> 修订：ADR-0029（`maximized` 的层级与 Backdrop Surface 的窗口形态）、ADR-0024（代理窗口的销毁重建收敛）、ADR-0028（把手的承载画板）、ADR-0023（maximize 目标铺满 `visibleFrame` 的几何）。
> 保留：ADR-0021、ADR-0025、ADR-0027、ADR-0031。

当前屏幕上有三套互不统一的表达：每 `(Space, surface key)` 一个 `BelowNormal(1)` 底板窗口（`crates/spool-platform/src/backdrop.rs:29-40`）、每个 Space 一个承载全部把手与 `maximized` 边框的 Floating overlay（`crates/spool-platform/src/overlay.rs:1-8`）、以及按需创建又销毁的替身窗口（`crates/spool-platform/src/system_standin.rs:406-509`、`:571-580`）。结果是「常驻物」与「瞬态反馈」被混在同一个 Floating overlay 里，`maximized` 边框为了不被窗口遮住只能画在窗口之上，替身窗口则在每次 `dismiss` 时消失。

本决定把屏幕对象收敛成三类，并用一条规则决定每个成员放在哪一层。

## 决策

### 1. 三类对象

| 对象 | 数量 | 层级 | 成员 | 输入 |
| --- | --- | --- | --- | --- |
| **Underlay 画板** | 每 Space 一块 | `BelowNormal(1)` | backdrop band（focus / drag / splitResize）、Split Handle、Slot Drag Handle、`maximized` 边框 | 只有把手需要；只手在未被窗口覆盖的像素上可达 |
| **Overlay 画板** | 每 Space 一块 | `Floating` | 拖拽轮廓、目标高亮、split resize 高亮等**瞬态反馈** | 无；它不承载把手 |
| **Proxy 窗口** | 每受管理窗口一个 | `Normal`（`Shown` 时） | `Hidden` / `Shown` 两状态加属性 | 按现有替身控件路径 |

两块画板都遵守同一条结构约束：**一块面板 + 若干 `CALayer`，不得用子 `NSWindow` 承载成员**。每块画板以 Space 为键常驻；Space 显隐交给 macOS 的 collection affinity，daemon 只在 Known Space 集合收缩或停止时退休窗口（ADR-0028 的结论）。

### 2. 核心规则：常驻 → 下面，瞬态 → 上面

这是本次决定的核心，其他取舍都由它推出。

- **常驻物**：只要它描述的对象/模式还存在，就应该一直可见或可用。backdrop band、两个把手、`maximized` 边框都属于此类。
- **瞬态反馈**：只属于一次手势或一次过渡，手势结束就应消失。拖拽轮廓、目标高亮、split resize 高亮都属于此类。

规则：**常驻物放普通窗口下方的 Underlay；瞬态反馈放普通窗口上方的 Overlay。** 因此没有手势、没有动画时，Overlay 没有任何可见图层；Underlay 只剩它当前真正需要画的常驻成员。

「常驻」描述的是**画板成员资格与生命周期**，不是「永远画着」。`maximized` 边框只在 maximize 模式成立时绘制，但它属于 Underlay 这块常驻画板，而不是某次手势的反馈；maximize 模式本身仍是 ADR-0023 的瞬时布局模式，二者的生命周期不冲突。

这条规则替代了今天「谁需要盖住窗口谁就上 Floating」的隐式排序。它带来两个直接后果：

1. 常驻物可以被普通窗口和浮动窗口遮挡，这是 owner 明确接受的取舍（见第 4 节）。
2. Overlay 从「承载一切」退化为「只在交互中短暂出现」，静止时为零可见图层、零输入形状。

### 3. Underlay 合并现有 backdrop

现在每个 `BackdropSurface` 是一个独立 `NSWindow`（`backdrop.rs:3-5` 的模块注释写明 “One borderless window per `(Space, surface key)`”）。目标改为**每个 Space 一块 Underlay 面板**，所有 band、把手与 `maximized` 边框都是这块面板里的 layer。

取舍与代价：

- **窗口数从 N 降到 1**：Space 亲和状态从每 surface 一份变成每 Space 一份；`retain_spaces`、Space 绑定与重建的失败面显著缩小。
- **材质表达变弱**：今天每个 band 窗口可以各自选择 material/plain（`BackdropContent::Material` / `Plain`，`backdrop.rs:41-49`），焦点 band 用 `NSVisualEffectView` 的 `HudWindow` 材质。一块面板内的 `CALayer` 不能逐层复用 `NSVisualEffectView`；要么整块面板取一种材质，要么全部用 CALayer 绘制。**这是合并的主要视觉风险，必须由实现的视觉对照覆盖，不能假设逐像素等价。**
- **单点失败面变大**：一块面板的 Space 错位或 order-out 会影响该 Space 的全部常驻物；换来的是只有一条绑定路径，而不是 N 条各自可能错位的路径。
- **输入形状集中**：把手迁入后，输入形状只需装在一处；但 Underlay 位于普通窗口下方，点击只在未被窗口覆盖的像素上到达它（见第 4、5 节）。
- **迁移面大**：`BackdropPresenting`（`crates/spool-domain/src/backdrop.rs:186-195`）、`SystemBackdrop`、部分 `InteractionPresenting` 与 `level_dispatch`（`crates/spool-daemon/src/level_dispatch.rs:1-8`）都要跟着改；迁移期间不允许同时存在两套绘制路径。

### 4. 接受把手被遮挡

把手从 Floating overlay 移到普通窗口下方的 Underlay 后，**被窗口盖住的像素不再可见，也不再可点**。owner 明确接受这一点：它换来分层规则统一，且把手只在 padding 带/接缝附近出现，正常布局下大部分区域可见。

这条取舍把「把手输入」从「Floating 窗口上的静态 input shape」变成「Underlay 窗口上、只对未覆盖像素生效的 input shape」。实现必须显式证明：

- 把手可见像素上的点击仍会开始原有拖动；
- 被窗口覆盖的把手像素不再吃掉窗口的点击；
- 屏幕其余像素继续穿透到下面的应用。

这是模型层与现行输入的冲突，单独立票验证（见后果中的实现票）。

### 5. Proxy 窗口：两状态 + 属性，落点由事实决定

`StandInWindow` 的窗口壳子抽成通用 **Proxy 窗口**：每个受管理窗口懒创建后**常驻**，不再因为 `dismiss` 而销毁。替身只是 Proxy 的一个调用方/内容形态。

只有两个状态：

| 状态 | 含义 |
| --- | --- |
| `Hidden` | 窗口存在但不在场上；`orderOut`，截图与控件都不显示。 |
| `Shown` | 窗口在场上，显示替身截图（可叠加控件）。 |

**「动画中」不是第三个状态**，而是 `Shown` 的属性组合：控件关闭 + frame 跟随中间帧。属性还包括位置/尺寸、层级（`Normal`，当前 `StandInPresentationSpec::default().window_level`，`crates/spool-domain/src/presentation.rs:74-80`）与内容（截图或毛玻璃底板加徽标，`crates/spool-domain/src/standin.rs:11-14`）。

**结束状态由事实决定**：一次替身呈现结束时，看目标位置能否显示真实窗口：

1. 目标 Space 是否可见（`spaces_of_window` 与 Visible Space 集合相交，`crates/spool-domain/src/ports.rs:434`）；
2. 目标 frame 是否在 owner display 的 `visible_frame` 内（`crates/spool-domain/src/restore.rs:183-190` 的 `frame_is_visible`）；
3. 窗口是否最小化/隐藏（`LiveWindow::is_minimized` / `is_hidden`，`crates/spool-domain/src/window.rs:36-38`；快照侧同名事实见 `crates/spool-domain/src/ports.rs:87-89`）；
4. 写入是否落地：`WindowWriteError`、`ApplicationClamped`，以及下一次 live frame 是否等于目标。

全部说「能」才 `Hidden`；任一说「不能」或读不到事实，就留在 `Shown` 占位。读不到事实按「不能」处理是仓库的保守规则，不能静默当作成功。

**与 ADR-0024 的边界**：ADR-0024 的事实结论仍然成立——一个窗口的 Space 归属由它第一次 `orderFrontRegardless()` 时的前台 Space 决定，之后重新 order-in 不会重新绑定；错位只能销毁重建。Proxy 常驻不改变这个事实，因此：

- 同一 Space 内的 `Hidden`/`Shown` 切换只改属性，窗口常驻；
- 一旦发现代理窗口绑在错误的 Space，它必须被退休并在目标 Space 重建——这是常驻规则的**唯一例外**，也是 ADR-0024 的收敛路径；
- 不能靠把常驻窗口搬到另一个 Space 来「复用」它。

`Shown` 的层级取 `Normal`，参与普通窗口遮挡，不浮到最上层。owner 的理由是真实窗口移动时并不浮到最上层；代理在动画中也不应假装置顶。

### 6. `maximized` 边框进 Underlay，并给最大化窗口留一圈外沿（ring）

`maximized` 边框是**常驻物**，按第 2 节放进 Underlay。但今天它被特意画在窗口之上，原因写在 `GLOSSARY.md:260-262`：最大化窗口铺满 `visibleFrame`，band 会被完全遮住。直接搬进下方的 Underlay 会让边框**必然不可见**。

owner 2026-11-27 的最终选择是：**最大化窗口不再铺满整个 `visibleFrame`，而是向内缩一圈 ring；边框画在这圈里，所以从下方仍然可见。** 他先说过「最大化算瞬时状态」，随后改成这个方案；本文以「留一圈外沿」为最终决定。

机制：

- maximize 模式的布局目标从 `visibleFrame` 改为 `visibleFrame` 向内缩 `ring` 后的矩形（今天是 `PlaceRealWindow(screen_bounds)`，`crates/spool-domain/src/layout.rs:1180`；`screen_bounds` 来自 `display.visible_frame`，`crates/spool-daemon/src/engine_host.rs:1197`）。
- 边框 layer 与 band 一起画在 Underlay 的 ring 区域内，层级 `BelowNormal(1)`。
- 退出 maximize 时仍按现有返回 frame 恢复（ADR-0023 的布局真值不变）。

代价（必须在实现与验收时承认）：

- 最大化后窗口比今天略小，外沿露出桌面/backdrop；这是用户可见的行为变化，不是纯重构。
- 屏幕边缘的 padding 视觉会变化，需要与焦点 band、`space_padding` 的外沿一起看，避免出现双重边或宽度跳变。
- 全屏 Space、菜单栏自动隐藏、cover-first（ADR-0021）与焦点 band 在 ring 上的表现需要真机确认。

**不在本文定死的取值**：ring 宽度是沿用 `space_padding`（`crates/spool-domain/src/config.rs:188`，默认 6pt）、沿用 `container_padding`（`:191`，默认 6pt），还是新增独立配置项，列为实现票的设计点。本文只要求：ring 宽度有单一来源、与 band 的 padding 关系写清楚，并且不引入第二套几何真值。

换来的是：分层规则统一（所有常驻物都在下面），`maximized` 边框不需要为「画在窗口之上」开特例，Overlay 在 maximize 时也保持零常驻成员。

## 与既有 ADR 的关系

| ADR | 结论 | 本决定的影响 |
| --- | --- | --- |
| ADR-0021 替身切换先覆盖后撤离 | 进入代理先呈现替身，再停放真实窗口；回真实窗口先写 frame，再撤替身 | **保留**。`Hidden` 的事实判定是「撤离」这一步的加强：事实不足就继续 `Shown`，不提前露出桌面。 |
| ADR-0023 Maximize 是瞬时布局模式 | maximize 是 Known Space 上的瞬时模式，不新建第二套布局真值 | **保留**模式语义；**修订**目标几何：不再铺满 `visibleFrame`，改为缩 ring。 |
| ADR-0024 Space 错位靠销毁重建 | 重新 order-in 不会重绑 Space，错位只能销毁重建 | **保留**事实结论；**修订**适用范围：Proxy 默认常驻，只有 Space 错位这一种情况仍销毁重建。 |
| ADR-0028 把手窗口常驻、macOS 管显隐 | 以 Space 为键常驻，Known Space 收缩才退休 | **保留**生命周期原则；**修订**载体：把手从 Floating overlay 移入 Underlay。 |
| ADR-0029 Backdrop 是状态指示器 | 五状态、一个窗口至多一块面、优先级与几何规则 | **保留**状态模型、优先级、key 去重与配置语义；**修订**「Backdrop Surface 映射成一个 AppKit 窗口」（改为 Underlay 面板里的 layer）与 `maximized` 画在窗口之上。 |
| ADR-0027 容器 padding 拥有间隙 | 面矩形取 Container Rect，不引入第二套矩形 | **保留**。ring 不是 container padding，不能把两者混成同一几何来源。 |
| ADR-0025 替身总显示截图、图标是徽标 | 内容契约 | **保留**；Proxy 的 `Shown` 沿用同一内容。 |
| ADR-0031 替身控件在替身窗口内 | 控件是窗口内 layer | **保留**；控件是 `Shown` 的属性，不是新状态。 |

## 后果

### 代码接缝

- `StandInWindow` / `SystemStandInPresenter`（`crates/spool-platform/src/system_standin.rs:92-109`、`:231-241`）抽出通用 Proxy：懒创建、`Hidden`/`Shown`、属性更新与退休分开；`ManagedStandIns`（`crates/spool-daemon/src/standin_host/traits.rs:7-13`、`managed.rs:26-45`）必须区分「代理存在」与「当前 `Shown`」，否则 `stand_in_at` 会命中不可见代理。
- `SystemBackdrop` 与 `OverlayWindow` 的常驻部分合并成 Underlay；`route_backdrop_surfaces`（`crates/spool-domain/src/backdrop.rs:170-184`）、`LevelDispatchBackdrop`（`crates/spool-daemon/src/level_dispatch.rs:73-120`）与 `present_overlay_surfaces`（`crates/spool-platform/src/system_interaction.rs:359-375`）的路由要跟着改，不能留两套绘制。
- `input_shape` 目前装在 Floating overlay 上（`crates/spool-platform/src/input_shape.rs:1-9`、`crates/spool-platform/src/overlay.rs:240-275`），需验证同一私有形状能否装到 `BelowNormal` 窗口；不能假设层级无关就等于命中行为相同。
- `maximized` 的 `PlaceRealWindow(screen_bounds)`（`crates/spool-domain/src/layout.rs:1180`）与 `apply_maximize_layout_for` 传入的 `display.visible_frame`（`crates/spool-daemon/src/engine_host.rs:1197`）是 ring 的几何入口。

### 术语

实现落地前，以下术语仍按旧模型描述，**后续票必须同步**，本步不改（以下为 2026-12-10 之前的行号快照，`GLOSSARY.md` 行号现已失效，按词条名定位）：

- `GLOSSARY.md:256-262` **Backdrop Surface**：写着「映射成一个 AppKit 窗口」；目标是一块 Underlay 面板里的 layer。
- `GLOSSARY.md:329-334` **Interaction Overlay**：写着承载把手与最大化边框；目标只剩瞬态反馈。
- `GLOSSARY.md:270-272` **Split Handle** 与 `:326-327` **Slot Drag Handle**：写着是 overlay 里的 layer；目标在 Underlay。
- `GLOSSARY.md:336-340` **Input Shape**：定义在 Interaction Overlay 上；把手迁入 Underlay 后，命中区域由 Underlay 承载，需要重写。
- `GLOSSARY.md` 的 **Resident Handle Window** 也随载体变化需要复核。

### 不做

- 不决定 #109 的移动动画路线；`Shown` 的「中间帧 + 控件关闭」只作为模型能力保留，是否进入实现由那个决定驱动。
- 不改变 Window Chain、Slot Profile、Focus Owner、Layout Memory 或真实窗口写入路径。
- 不恢复 Swift daemon/backend selector；App 仍只通过 Local IPC 驱动 Rust daemon。
- `maximized` 仍是瞬时模式，不是第二套布局树；ring 只改目标矩形。

### 真机风险

勾选任何「分层正确」的结论前，必须在真机确认：把手被窗口遮挡时的可见/可点行为；`maximized` ring 的观感与边框可见性；全屏 Space、菜单栏自动隐藏、cover-first 与焦点 band 在 ring 上的表现；Space 切换后 Underlay 与 Proxy 不重绑、不闪空白。确定性的窗口数/图层数断言不能替代这些观察。

## Amendment（2026-12-06：焦点环是 Interaction Overlay 的瞬态过渡层）

item #150（owner 三轮拍板，决策正文 `.scratch/focus-truth-monocle/spec.md`）修订本文两处：§1 三层表的 Underlay 成员，与 §2 的两条判据（静止态定义、Overlay 可见成员集合）。**Underlay 与 Backdrop 都不退役**——退役的只有 Backdrop 的 `focus` 状态（ADR-0029 同日 Amendment）。

裁决：

1. **Underlay 成员收窄为**「backdrop band（drag / splitResize）、Split Handle、Slot Drag Handle、`maximized` 边框」。§1 表里 `backdrop band（focus / drag / splitResize）` 的焦点项删除，其余成员、层级 `BelowNormal(1)`、每 Space 一块面板、输入形状规则全部不变。焦点不再在 Underlay 上建层。
2. **焦点环是 Overlay 的瞬态过渡层**，不是常驻成员：
   - **每次跨窗口焦点变化独立一层**：环在焦点窗口的真实外缘新建、淡出、动画完成后自删；多环并发互不打断。这与 §2「瞬态反馈放上面」同一条规则，不构成第四类对象，也不给 Overlay 增加常驻成员资格。
   - **永不进入 `input_shape`**：环是纯绘制层，与拖拽轮廓、`maximized` 边框同类。它不吃点击、不挡输入；`SLSSetWindowEventShape` 不可用时的 fail-closed 行为对它无影响（它本就不进形状）。
   - **不是新的事件源**：环由领域事件（焦点变化）驱动，不自建 AX 观察、不对自己的绘制取事实——ADR-0014「事件路径不自察」继续成立。Space 显隐随面板，daemon 不销毁重建。
3. **Overlay 事实新增在途环计数**：`OverlayPanelFacts` 增加 `active_focus_ring_count`，用于观察「此刻有几个环还在淡出」。**`visible_layer_count` 不计入在途的环**——环是过渡，不是可见常驻图层；把两者混在一个计数里会让「静止态」断言失去意义。
4. **「静止态」重定义为**：无手势 **且所有环已淡出完毕**。满足该定义时，本文 §2 的结论逐字成立——Overlay 零可见图层、零输入形状。这个新判据取代原「没有手势、没有动画时 Overlay 没有任何可见图层」的宽松说法，让确定性断言可以区分「正在淡出」与「已经静止」。
5. **§2 核心规则不变**：「常驻 → 下面，瞬态 → 上面」。焦点环是本规则的新证据而不是例外：焦点环瞬态、归 Overlay；`maximized` 边框常驻、归 Underlay。

后果：

- Overlay 的可见成员集合扩大了一项（瞬时环），常驻成员集合不变；`maximized` 边框、把手、backdrop band 的位置一律不动。
- 环的并发上限、时长、颜色、外扩与描边属于 `spool-domain::presentation` 的呈现常量与 `focusRing` 配置，不由本文裁决；本文只裁层级、输入形状与静止态判据。
- 真机项随之增加：多环并发、浮动窗口的环、跨显示器环、环不拦截输入。全部登记为 `待人工验收`，确定性断言只能证明「在途环时 `visible_layer_count == 0` 且 `active_focus_ring_count == n`」，不能证明观感。

一致性：GLOSSARY「Interaction Overlay」「Input Shape」已把焦点环列入 Overlay 成员与纯绘制层，新增「Focus Ring（焦点发光环）」词条；ADR-0029 同日 Amendment 记录 `focus` 状态退役。

## Amendment（2026-12-06：Toast 是 Interaction Overlay 的瞬态过渡层，已被 2026-12-10 Amendment 取代）

> 本节已被下方 **Amendment（2026-12-10：Toast 升格为每显示器常驻跨 Space 瞬态窗口）** 取代：Toast 不再是 Interaction Overlay 的成员，也不再以 Space 为键挂在面板上。以下裁决仅保留为历史上下文，不再描述当前实现。

item #153（决策正文 `.scratch/toast/spec.md`，owner 拍板六类场景全上）在 Overlay 上新增 **Toast**，修订本文 §1 三层表的 Overlay 成员与 §2 的「静止态」判据。Underlay、Proxy 与三类对象的划分不变。

裁决：

1. **Toast 是 Overlay 的瞬态过渡层**，不是第四类对象：§1 表 Overlay 成员「拖拽轮廓、目标高亮、split resize 高亮等**瞬态反馈**」扩为含 Toast。它不为 Overlay 增加常驻成员资格，§2 核心规则「常驻 → 下面，瞬态 → 上面」不变，Toast 是本规则的新证据而不是例外。
2. **同一 Space 同一时刻至多一条**：出现 → 停留 → 淡出 → 自删；后发的 Toast 直接替换在途的那条，不排队、不叠字。它**永不进入 `input_shape`**（与环同类的纯绘制层），**不是新的事件源**（ADR-0014「事件路径不自察」继续成立），Space 显隐随面板，daemon 不销毁重建。
3. **Overlay 事实新增在途 Toast 计数**：`OverlayPanelFacts` 增加 `active_toast_count`，用来观察「此刻还有几条 Toast 在停留或淡出」。**`visible_layer_count` 不计入在途的 Toast**——理由与上一条 Amendment 的焦点环相同：过渡不是可见常驻图层，把两者混在一个计数里会让静止态断言失去意义。
4. **「静止态」再重定义为**：无手势 **且所有焦点环与 Toast 均已结束**（环淡出完毕、Toast 已消失）。满足该定义时，§2 的结论逐字成立——Overlay 零可见图层、零输入形状。本判据取代上一条 Amendment 的「无手势且所有环已淡出完毕」，让确定性断言能区分「还有一条 Toast 在淡出」与「已经静止」。
5. **与焦点环互不依赖**：两者可同时在途，也各自独立结束。Toast **没有热区**，因此不参与 Overlay Reveal 的显现裁决（ADR-0043 / ADR-0045 的显现与冻结规则只覆盖可交互成员）。

后果：

- Overlay 的可见成员集合再扩大一项（瞬时 Toast），常驻成员集合不变；`maximized` 边框、把手与 backdrop band 的位置一律不动。
- Toast 的停留时长、淡出时长、位置、字号、开关与触发点文案属于呈现常量与配置，不由本文裁决；本文只裁层级、输入形状与静止态判据。
- 提示只描述**已经发生**的状态改变：命令失败或被拒绝、事实读不到时不发 Toast（ADR-0032 的不回滚与「失败必须可见」在这条上并不冲突，前者管状态，后者管诊断）。
- 真机项随之增加：六类文案的观感与位置、快速连替、跨显示器落在目标屏、不拦截点击、Toast 结束后静止态零可见图层。全部登记为 `待人工验收`。

一致性（历史口径，已被 2026-12-10 Amendment 取代）：当时 GLOSSARY 新增「Toast（瞬态提示）」词条，并把 Toast 列入「Interaction Overlay」的瞬态成员与「Input Shape」的纯绘制层清单；真机观感项登记在 `docs/agents/real-machine-regression.md` 的 `human-required` case（`RM-VISUAL-005` 至 `RM-VISUAL-007`）。

## Amendment（2026-12-10：Toast 升格为每显示器常驻跨 Space 瞬态窗口）

item #176（决策正文 `.scratch/toast-window/spec.md`，取代 `.scratch/toast/spec.md`）把 Toast 从 Interaction Overlay 里拆出来，改为**每块活跃显示器一个常驻跨 Space 瞬态窗口**，并把 Space 切换的触发点从 reconcile 末尾解耦。Underlay、Interaction Overlay 与 Proxy 三类对象、它们的三层划分与 per-Space 归属一律不变；本文 §1 表与 §2 核心规则「常驻 → 下面，瞬态 → 上面」对它们逐字成立。

裁决：

1. **Toast 不再是 Interaction Overlay 的成员**：它不再以 `SpaceId` 为窗口键、不走 `SpaceAffinity` 状态机、不占 Overlay 的成员名额，Overlay 的可见/常驻图层与 `input_shape` 里都不再出现它。`OverlayPanelFacts` 移除 `active_toast_count`；在途条数改由 Toast 窗口自己的事实快照观察（见第 2 条）。2026-12-06 Amendment 的「Toast 是 Overlay 的瞬态过渡层」「Overlay 事实新增在途 Toast 计数」两条裁决随之作废。
2. **Toast 窗口策略的唯一真相源是领域层的 `ToastWindowPresentationSpec`**：窗口层级 `Floating`，collection behavior 为 `transient = true`、`ignores_cycle = true`、`can_join_all_spaces = true`、`full_screen_auxiliary = true`，整窗无条件 `ignores_mouse_events = true`。平台层只把这套显式规格映射成 AppKit 原语（borderless non-activating panel、透明、无阴影），不得另行硬编码窗口策略或视觉常量。每块活跃显示器一个常驻窗口：空闲时保持 ordered-in 且零子图层，播放时只挂载子图层并跑既有 Core Animation，显示器插拔或尺寸变化时增删/更新 frame。播放遵循**跨屏全局 latest-wins**：新 Toast 先把其他显示器仍在途的 Toast 撤掉，再落在目标显示器 `visibleFrame` 顶部居中。
3. **可观测事实**：`ToastWindowFacts` 从 AppKit 显式回读窗口层级、`transient`、`ignores_cycle`、`can_join_all_spaces`、`full_screen_auxiliary` 与 `ignores_mouse_events`，并附带该显示器 frame 与当前在途条数（`ToastRegistry` 计数）。这四项行为位不得从领域 spec 反推——spec 说「加入所有 Space」而窗口只加入了当前 Space，必须能从外部区分。那次把 Toast 窗口送进 Mission Control 的历史事故，根因正是漏掉一个 collection behavior 位（`crates/spool-platform/src/toast/facts.rs` 的文档注释记录了它），因此四个位在确定性测试里逐位断言。诊断沿用既有 `desktop` 分类，不新增诊断分类，也不把该事实暴露到 `spool status` 或 IPC。
4. **与 ADR-0022 / ADR-0024 / ADR-0028 的 `canJoinAllSpaces` 否决显式对照**：那三份 ADR 否决 `canJoinAllSpaces` 的对象都是**具有 per-Space 归属语义的呈现**——按 Space 绑定的 Split Divider 与 Slot Drag Handle（ADR-0022、ADR-0028），以及靠「首次上屏时的前台 Space」收敛归属的替身（ADR-0024）。它们跨 Space 出现会错位、会把别的桌面污染成同一套几何，所以否决成立。Toast 是无状态的全局瞬态提示：它没有 per-Space 归属、不随 Space 显隐、不参与布局与焦点，跨 Space 显示正是它的需求，因此该否决理由不适用于 Toast。反过来，这次升格不放宽另外三类对象：Underlay、Interaction Overlay 与 Proxy 仍严格维持 `can_join_all_spaces = false`，Space 显隐继续由 macOS 按 collection affinity 管理。
5. **Space 切换 Toast 的发点从 reconcile 末尾彻底解耦**：
   - **spool 快捷键切 Space**：目标 Space 与所属显示器解析完成、派发系统切换手势**之前**立即预发 `3 / 4`，并把去重边（记录已发出 Toast 的落地 Space）推进到目标 Space；连按多次由 latest-wins 保留最新目标（ADR-0039）；系统落地通知到达同一目标时按去重边跳过，不重复弹；切换被拒绝、失败或未发生变化时把去重边回退到实际当前 Space，不影响下一次切换。
   - **系统原生手势/快捷键**：`SpaceChanged` 在事件入口直接按目标显示器的 Space 条发出 Toast，位置在 AX 重注册、shape 刷新、backdrop 提交与 `mark_dirty` 之前；它绕开 AX 快照失效门、reconcile 的布局同步与 `Settling` / `Dragging` 门。
   - reconcile 只负责首次启动的静默 Space seed；启动首次观察与单 Space 显示器保持静默，不产生 `1 / 1`。原生切换暂不引入私有 `SLSRegisterConnectionNotifyProc`。

后果：

- 「静止态」判据回到只描述 Overlay：无手势、焦点环淡出完毕时 Overlay 零可见图层、零输入形状；Toast 在途与否不再影响 Overlay 的静止态断言，它由 `ToastWindowFacts::active_toast_count` 单独观察。
- 常驻窗口的全局清理语义：Global Pause、tiling off 与 Stage Manager 暂停清空所有显示器上的在途 Toast 图层，常驻空窗口本身保持驻留，直到显示器移除或 daemon 退出；恢复后下一次提示依旧即时出现，不重新 order-in。
- Toast 的停留时长、淡出时长、位置、字号、开关与文案属于呈现常量与配置，不由本文裁决；`toast` 配置项完全向后兼容。
- 真机项：切 Space 过渡动画期间即见、原生全屏 App 上方可见、Mission Control / Exposé 自动隐藏且不被摊开成普通窗口、无条件点击穿透、多显示器落点与跨屏 latest-wins。`RM-VISUAL-005` / `RM-VISUAL-006` 已按此改写判据并登记为 `待人工验收`。

一致性：GLOSSARY 的「Toast（瞬态提示）」「Interaction Overlay」「Input Shape」与「Clear Tiling Presentation」已同步为独立常驻窗口口径；真机手册的 Toast 条目改为「目标显示器的独立常驻跨 Space Toast 窗口」。

## Amendment（2026-12-19：`maximized` ring 贴合单窗口平铺几何与发光外扩）

`.scratch/window-maximize/spec.md` §2.3 与 Ticket 02 调整了 §6 的 ring 几何：

1. `maximized` 目标 rect 与单窗口平铺 rect 完全一致：`visible_frame` 按四边 `space_padding` 内缩后再按 `container_padding` 内缩；不再把 `space_padding` 压成 `largest_inset()`。
2. `maximized` band 矩形是目标 rect 外扩最多 `4.0pt` 边框宽度（逐边不越过 `visible_frame`），描边贴合窗口并留在 padding ring 内；Underlay panel frame 再按发光半径 `12.0pt` 外扩，使 `CALayer` 柔和光晕不被面板窗口裁掉。边框仍属 BelowNormal Underlay 常驻 band，点击穿透与 Space 显隐规则不变。

后果：不对称 `space_padding` 与 `container_padding` 下，最大化窗口与 ring 四边宽度各自成立；真机观感登记为 `RM-WINDOW-MAXIMIZE-001`（`待人工验收`）。

一致性：ADR-0029 同日 Amendment 记录视觉 token 取值（4pt / 0.95 / glow 12pt / 0.6）；GLOSSARY「Maximize」「Backdrop Surface」已同步。


## Amendment（2026-12-20：常驻平铺焦点边框回到 Underlay）

Item 208 推翻了 2026-12-06 Amendment 的焦点环部分：

1. **Focus Ring 退役**：`overlay/focus_ring.rs`、`FocusRingRegistry`、`play_focus_ring`、`presentation/focus_ring.rs`、`OverlayPanelFacts.active_focus_ring_count` 与 `focusRing` 配置全部删除。Overlay 不再承担任何焦点绘制。
2. **Underlay 新增常驻成员 `Focused`**：Space 级单例 `BackdropSurfaceKey::Focused`，只对当前 Space 实时聚焦的受管平铺窗口绘制 2pt 柔和亮白细边 + 极淡底托（无发光），层级 BelowNormal(1)，纯绘制且永久 click-through。
3. **同 Space 焦点切换动画**：同一 Space 的现有 `Focused` 层在目标 container rect 变化时，以 200ms ease-out Core Animation 补间平滑移动/缩放；新建层（首次出现或跨 Space）直接就位，绝不从 `(0,0)` 飞入。
4. **静止态判据恢复**：没有手势且没有焦点边框时，Overlay 仍为零可见图层、零输入形状；Underlay 可持有 `Focused` 常驻层。
5. 真机项 `RM-UNDERLAY-FOCUS-001` 登记为 `待人工验收`。

## Amendment（2026-12-10：ADR-0024 修订后替身可直接跨 Space 搬移）

本节修订正文 §5「与 ADR-0024 的边界」中「错位只能销毁重建、不能靠搬移复用常驻窗口」的表述。ADR-0024 已于同日修订：对已上屏的 Spool 自有 `Transient | IgnoresCycle` 代理窗口，`SLSMoveWindowsToManagedSpace` + `SLSCopySpacesForWindows` 读回可以把它直接搬到目标 Space 并复用（保留截图与 chrome）；搬移失败时才走 `retire` + 在目标 Space 重建。`managed = false`、`can_join_all_spaces = false` 与同一 Space 内 `Hidden`/`Shown` 只改属性的常驻规则不变。
