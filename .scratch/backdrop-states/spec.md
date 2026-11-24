# Spool Backdrop 状态规格（焦点 / 拖动源 / 拖动目标 / 调整比例 / 最大化）

> **Status:** `accepted`（决策已由 owner 拍板；实现按 01→05 逐票落地。真机项保持 `待人工验收`）

## 问题陈述

现在的「backdrop」只有一种语义：**聚焦气泡底板**。它是一个垫在聚焦容器下方的磨砂窗口，
填满该叶容器的 padding 带，用一圈 1pt 白边勾轮廓
（`crates/spool-domain/src/focus.rs:129-160`、`crates/spool-platform/src/focus_backdrop.rs:16-184`）。

但用户需要知道的「Spool 现在认为什么重要」不止焦点一件事：

- 拖动 Slot 时，源槽位与目标槽位的反馈走的是另一套独立窗口（`SlotDragFeedback`，
  白色 / Accent 轮廓，`crates/spool-domain/src/presentation.rs:135-193`），
  几何用的是**窗口可用区域**而不是容器矩形，层级是 Floating。
- 拖动 Split Handle 时没有任何「我正在改哪块区域」的整体提示，只有把手本身。
- Maximize 期间没有任何常驻提示，用户只能靠窗口铺满屏幕来推断状态。

owner 要求把 backdrop 升级成**统一的状态提示**：

> 把 backdrop 调整为一个状态提示功能。包含了当前焦点窗口，拖动状态，和当前接收拖动的
> 窗口状态等等。使用不同的背景颜色和边框颜色区分。并提供配置选项。

## 已定决策（不再重开）

1. **覆盖范围**：只在「焦点窗口」以及「拖动中的源/目标」等状态出现；
   **不是**每个窗口常驻一圈边框。
2. **状态集合**：焦点（常态）、拖动源、拖动目标、调整比例中、最大化中。
3. **配置粒度**：每个状态只配 `backgroundColor` 与 `borderColor` 两项；
   边框宽度、圆角沿用既有设置，不新增配置项。
4. **几何**：底板画在**容器的 padding 带**里，与 ADR-0027 的容器模型一致，
   不另造一套矩形。
5. **默认值**：升级后开箱观感不变——焦点状态仍是「白色 1pt 边框、无额外底色」。

## 现状（实现依据）

| 事实 | 位置 |
| --- | --- |
| 焦点归属 | `crates/spool-domain/src/known_spaces.rs:485`（每 Space）、`:792`（当前 Space）；出口 `crates/spool-domain/src/engine.rs:341` |
| 平铺/浮动判定 | `crates/spool-domain/src/focus.rs:36-59`（`FocusOwner`），`:149` 只接受 tiling |
| 底板几何 | `crates/spool-domain/src/focus.rs:139-159`：`bubble_rect = compute_container_layout[node]`，圆角 `window_corner_radius + container_padding` |
| 底板呈现端口 | `crates/spool-domain/src/focus.rs:184-187`（`FocusBackdropPresenting::present(space, placement)`，每次只有一个） |
| AppKit 底板窗口 | `crates/spool-platform/src/focus_backdrop.rs:16-95`（每 Space 一个窗口）、`:146-184`（present / hide） |
| 底板视觉常量 | `crates/spool-domain/src/presentation.rs:75-102`（HudWindow 材质、BelowNormal(1)、白色 1pt） |
| 颜色枚举与映射 | `crates/spool-domain/src/presentation.rs:21-26`；`crates/spool-platform/src/presentation.rs:30-36` |
| Slot Drag 状态 | daemon 字段 `crates/spool-daemon/src/engine_host.rs:256`；开始 `crates/spool-daemon/src/engine_host/interaction.rs:150-157` |
| Slot Drag 源/目标 | `crates/spool-domain/src/slot_drag.rs:48-105`；反馈列表 `:156-178`（`slot_rect` = 窗口可用区域，见 `:76`） |
| Slot Drag 反馈窗口 | `crates/spool-platform/src/system_interaction.rs:168-172`、`:569-656`（Floating、border-only、`ignoresMouseEvents`） |
| Split Handle 拖动 | daemon 字段 `crates/spool-daemon/src/engine_host.rs:254`；开始 `interaction.rs:174-182`；每次移动 `interaction.rs:451-482` |
| Split Handle 事实 | `crates/spool-domain/src/overlay.rs:210-291`（`SplitHandleDrag`）；placement `:73-80` 含 `parent_rect`；由 `compute_container_layout` 计算 `:90-137` |
| Maximize 状态 | `crates/spool-domain/src/known_spaces.rs:78-88`；出口 `crates/spool-domain/src/engine.rs:603-613` |
| Maximize 实际几何 | 目标窗口直接写到 `display.visible_frame`：`crates/spool-daemon/src/engine_host.rs:648-662` + `crates/spool-domain/src/layout.rs:879` |
| 覆盖时隐藏底板的规则 | `crates/spool-daemon/src/engine_host.rs:55-59`、`:3100-3131` |
| 配置解析 | `crates/spool-config/src/parse.rs:10-44`；内置默认 `crates/spool-config/resources/default.lua`；README「配置」一节 |
| 容器密铺（容器矩形无重叠） | `crates/spool-domain/src/tree.rs:211-235`（子容器按 ratios 顺序切分，不扣间隙） |

## 决定

### 1. 一个窗口至多一个底板面

新增领域概念 **Backdrop Surface（底板面）**：一个由引擎算出的 `(rect, state, corner_radius)`
三元组，平台侧把它映射成一个透明、不接收鼠标事件的 AppKit 窗口。

面按**稳定 key** 去重，避免每次布局趟次（Spine Tree 每趟重建，`NodeId` 不稳定）都销毁重建窗口：

```rust
pub enum BackdropSurfaceKey {
    Window(WindowId),   // 焦点 / 拖动源 / 拖动目标 / 最大化：都归属于具体窗口
    SplitResize,        // 同一时刻最多一个
}
```

因此每个平铺窗口**最多一个**底板面：它在同一时刻只表达一个状态。状态冲突由优先级在
一维上解决（见 §2），而不是叠两个面在同一圈 padding 带上。

一个 Space 的底板面数量上界：`平铺窗口数 + 1`（splitResize 单例），有界且不为每次拖动增长。

### 2. 状态优先级

```
dragTargetActive > dragTarget > dragSource > splitResize > maximized > focus
```

理由：**正在进行的直接操纵压过一切派生状态**。

- `dragTargetActive`（指针当前悬停的目标）比其它候选目标更重要，因为它回答
  「松手会发生什么」；失去它就等于失去落点提示。
- `dragTarget` 比 `dragSource` 更「即将发生」：源已经确定，目标还在选择。
- `splitResize` 也是直接操纵，但它覆盖整块区域、视觉重量大，因此排在拖动之后。
  它与 Slot Drag 互斥（`crates/spool-daemon/src/engine_host/interaction.rs:147-149`
  在任一手势进行中拒绝新的 pointer interaction），所以这条排序只影响规则完备性。
- `maximized` 是模式而不是手势，低于直接操纵，高于常态焦点。
- `focus` 是环境态，永远兜底。

实现规则（可纯函数测试）：

1. 先给每个平铺窗口算出**候选状态集合**；
2. 按上表从高到低取第一个「该状态未整体关闭」（见 §4 的 `none`）的状态；
3. `splitResize` 存在时，抑制其 `parent_rect` 内的窗口级底板面（否则同一圈 padding 带
   会被两块颜色叠加）；
4. 某个 Space 处于 maximize 模式时，只输出最大化窗口的底板面，其他被 park 的窗口不输出。

### 3. 几何：容器矩形，唯一例外是最大化

| 状态 | 底板矩形 | 圆角 |
| --- | --- | --- |
| focus | 聚焦叶窗口的**容器矩形**（`compute_container_layout`） | `windowCornerRadius + containerPadding` |
| dragSource / dragTarget / dragTargetActive | 该槽位叶窗口的**容器矩形** | 同上 |
| splitResize | 被拖动 Split 的**父容器矩形**（`SplitHandlePlacement.parent_rect`） | 同上 |
| maximized | 最大化窗口的**实际 frame** = `display.visible_frame` | `windowCornerRadius` |

- 前三类都是 `compute_container_layout` 的直接结果，容器矩形按 ratios 密铺
  （`tree.rs:211-235`），所以相邻容器的底板边界正好落在 `2 × containerPadding` 缝的中间，
  与 ADR-0027 完全一致，不引入第二套矩形。
- `splitResize` 用父容器矩形而不是逐个叶容器：子容器矩形之并**恒等于**父容器矩形，
  一块面就能勾出「正在被调整的整块区域」，且不会在每个内部接缝画两条重合的边框。
- **最大化必须例外**：`apply_maximize_layout` 把目标窗口直接写到 `visible_frame`
  （`layout.rs:879`），它会完整盖住自己那圈的容器矩形。BelowNormal 的底板放在
  `compute_container_layout` 上会被这扇窗口**完全遮住**，用户什么也看不到。
  所以最大化状态画在窗口**之上**（Floating、纯边框、`ignoresMouseEvents`），
  矩形取窗口实际 frame。这是本设计唯一一处「不按容器矩形画」的地方，写进 ADR。

### 4. 配置 schema

沿用仓库既有惯例：Lua 顶层全局量、camelCase、表字段可省略、省略取内置默认
（`crates/spool-config/src/parse.rs:10-44`）。下面是**最终形状**；实现票按状态逐个加入这些键
（01 只加 `enabled` + `focus`，02 加三个拖动键，03 加 `splitResize`，04 加 `maximized`），
避免出现「配了但还没生效」的字段。

```lua
backdrop = {
  enabled = true,                                          -- 整个功能的总开关

  focus            = { background = "none", border = "white" },
  -- 这三个状态的 border 由 Floating overlay 绘制，backdrop 不使用；
  -- backdrop 只画 background（padding 带里的底色）。
  dragSource       = { background = "none", border = "white" },
  dragTarget       = { background = "none", border = "accent" },
  dragTargetActive = { background = "none", border = "white" },
  splitResize      = { background = "accent", border = "accent" },
  maximized        = { background = "none", border = "accent" },
}
```

**颜色值语法**（字符串，唯一一种用户可写形式）：

| 写法 | 含义 |
| --- | --- |
| `"none"` | 不画这一项（见下方「关闭」规则） |
| `"#RRGGBB"` | sRGB，不透明 |
| `"#RRGGBBAA"` | sRGB，带 alpha（`AA` 为 00–FF） |
| `"white"` / `"label"` / `"accent"` | 语义色，映射既有 `PresentationColor`（`presentation.rs:21-26`）。`accent` 跟随系统强调色 |

- 为什么字符串而不是结构化表：现有配置里**没有任何颜色字段**，没有可继承的先例；
  `spacePadding`、`minContainerSize` 这类表都描述多个数值，而颜色是单值。
  十六进制串是用户唯一不需要额外文档就能读懂的形式，同时便于在默认值里使用语义名。
- 为什么保留语义名：默认值必须**逐像素复现**今天的观感，而 `dragTarget` 现在用的是
  `NSColor.controlAccentColor()`（`crates/spool-platform/src/presentation.rs:30-36`），
  它随用户强调色变化，不能写死成某个十六进制。
- **alpha 规则**：给了 `#RRGGBBAA` 就以字符串里的 alpha 为准；语义名沿用该状态内置的
  alpha 常量（见 §5 表格）；`background = "none"` 表示「不额外加色」，底板材质
  （focus 的 HudWindow 磨砂）仍然存在——这是「无额外底色」的准确含义。

**关闭规则**（三级）：

1. `backdrop.enabled = false`：整个功能关闭，现有 Overlay 一个都不出现；
2. 某个状态 `background = "none"` 且 `border = "none"`：该状态视为**未配置**，
   优先级下沉到下一个适用状态（保证关掉拖动目标不会连带把焦点底板一起关掉）；
3. 只关一项（例如 `border = "none"`、保留 `background`）：该状态只画底色。

**缺省 = 今天的观感：**

| 状态 | 默认边框 | 默认背景 | 宽度（内部常量） | 现状来源 |
| --- | --- | --- | --- | --- |
| focus | `white` | `none` | 1pt | `presentation.rs:93-94` |
| dragSource | 由 overlay 绘制 | `none` | 归 overlay | 旧 3pt 白轮廓留给 overlay |
| dragTarget | 由 overlay 绘制 | `none` | 归 overlay | 旧 2pt accent 轮廓留给 overlay |
| dragTargetActive | 由 overlay 绘制 | `none` | 归 overlay | 旧 4pt 白轮廓留给 overlay |
| splitResize | `accent` | `accent`（语义背景固定 12% alpha） | 1pt | 新状态，owner 已定 |
| maximized | `accent` | `none` | 1pt | 新状态，owner 已定 |

焦点状态的 alpha 是 1.0、材质是 `HudWindow`、层级是 `BelowNormal(1)`、圆角是
`windowCornerRadius + containerPadding`——全部沿用
`crates/spool-domain/src/presentation.rs:75-102` 与 `crates/spool-domain/src/focus.rs:157`。
默认配置下，焦点底板的矩形、颜色、宽度、圆角、层级与今天**逐像素相同**。

### 5. 呈现管线

```rust
pub enum BackdropState {
    Focus, DragSource, DragTarget, DragTargetActive, SplitResize, Maximized,
}

pub struct BackdropSurface {
    pub key: BackdropSurfaceKey,
    pub state: BackdropState,
    pub rect: Rect,
    pub corner_radius: f64,
}

pub trait BackdropPresenting {
    /// `space` 为 `None` 或 `surfaces` 为空表示当前可见 Space 没有底板面。
    fn present(&mut self, space: Option<SpaceId>, surfaces: &[BackdropSurface]);
    /// 按 Known Space 集合退休窗口（与 ADR-0028 的把手生命周期同构）。
    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>);
}
```

- 平台侧 `BTreeMap<(SpaceId, BackdropSurfaceKey), BackdropWindow>`；同 key 只在
  rect / state 变化时移动，绝不每次布局重建（复用 `needs_placement`，
  `crates/spool-domain/src/focus.rs:162-164`）。
- 切换 Space 时**不** `orderOut` 其它 Space 的窗口（ADR-0028 的同一条理由：
  显隐由 macOS 的 collection affinity 决定）；只有 Known Space 集合收缩或 daemon 停止
  才退休。
- 每个面按状态取 `BackdropStyle { material, background, border, width, level, behavior }`；
  focus 保留 HudWindow 材质，其余状态默认无材质（纯轮廓），复现今天的行为。
  层级：所有 band 面（包括三种拖动状态）都用 `BelowNormal(1)`，只有 `maximized` 用
  Floating。拖动轮廓因此从「窗口之上」移到「窗口之下」；默认只有边框时没有可见差异，
  但用户配置的底色永远不会遮住窗口内容。
- daemon 侧把 `present_focus_backdrop()` 改名为 `present_backdrop()`，所有既有调用点
  （`engine_host.rs:475,478,498,642,821,2003,2032,2880,2888,2900,2919,2931,2935,2941,2953,2962,2979`、
  `interaction.rs:194,478`、`reconcile.rs:153,165,176,180,211`）语义不变。
- 暂停平铺、Stage Manager、没有目标显示器、没有当前 Space 树时，仍然
  `present(None, &[])`（沿用 `engine_host.rs:3067-3081` 的三个 early return）。
- **覆盖规则按面判定**：某个面所属窗口如果是原生全屏或铺满 `visible_frame`
  （`engine_host.rs:3100-3120` 的 `WindowCoverage::Covered`），跳过这个 band 面。
  `maximized` 面不受这条规则约束——它存在的理由正是窗口铺满屏幕。

### 6. 状态真值来源（引擎里已有的事实，不新增状态机）

| 状态 | 权威事实 | 备注 |
| --- | --- | --- |
| focus | `engine.focus_owner()` → `FocusOwner::Tiling(window_id)`（`engine.rs:341`、`focus.rs:43-48`） | 浮动焦点不画（保持现状，见 §8） |
| dragSource | `self.slot_drag`（`engine_host.rs:256`）的 `source_window()` / 源槽位（`slot_drag.rs:125-131`） | 手势期间不变 |
| dragTarget / dragTargetActive | 同一 `SlotDragState` 的 `targets`（`slot_drag.rs:71-87`）与 `target_at` 的悬停结果（`:133-150`） | 前后遮挡判定不变，不在本功能里重写 |
| splitResize | `self.split_handle_drag`（`engine_host.rs:254`）的 `active` placement（`overlay.rs:210-291`），用 `parent_rect` | 每次 `drag()` 后重算 |
| maximized | `engine.maximize_for_space(space)` / `is_maximizing()`（`engine.rs:603-613`） | 目标窗口 frame = 本趟传给 `apply_maximize_layout` 的 `visible_frame` |

底板**只读**这些事实：不写窗口、不读 live AX frame、不产生 Dirty Mark、不触发 reconcile、
不改 Window Chain / Slot Profile / Focus Owner / Floating Layer。

### 7. 视觉与可达性

- **边框承载信号，底色只是辅助。** padding 带下面是任意壁纸或视频，底色必须半透明
  （建议 alpha ≤ 0.25）才不会挡住桌面；1pt 不透明边框在任何背景上都可读。
- **不只靠色相区分**：五个状态在**出现时机**上本就不同（focus 常驻；两个拖动状态只在
  手势期间；splitResize 只在拖把手时；maximized 是模式），颜色是第二重线索，
  色觉障碍用户仍能靠时机与位置辨认。
- 建议的状态色族（新状态，待确认）：`splitResize` 用系统强调色，与 Split Handle 药丸同族；
  `maximized` 也用强调色，但贴屏幕可用区边缘、与把手/拖动时机完全不重叠。
- 浅色壁纸下白色边框对比不足：这是当前默认观感，本切片**不改默认**；README 里给出
  「浅色桌面可把 `focus.border` 改成 `#000000` 或加深 alpha」的建议。
- 支持逐状态关闭（§4 的三级规则），也支持整体关闭。
- 不做动画、不做淡入淡出、不响应 Reduce Transparency / Increase Contrast
  （现有 Overlay 也没有；列为非目标）。

### 8. 不做什么

- 不改 Window Chain、Slot Profile、布局几何、`compute_layout` / `compute_container_layout`。
- 不改 Slot Drag 的落点规则、前后遮挡判定与交换语义（`.scratch/drag-to-slot/spec.md`）。
- 不改 collection behavior，不改真实窗口的层级、焦点与 frame。
- 不引入第二套矩形模型；除 maximized 那个写明理由的例外，所有面都必须来自
  `compute_container_layout`。
- 不为浮动焦点发明几何：浮动窗口的 frame 不是容器矩形，给它画 padding 带等于新造一套矩形，
  因此维持「浮动焦点无底板」。
- 不做主题系统、颜色文件引用、渐变或多色边框。

## 已拍板（2026-11-24）

owner 逐条答复，以下不再开放：

1. **优先级**：按 `dragTargetActive > dragTarget > dragSource > splitResize >
   maximized > focus`。
2. **拖动轮廓与底板分层**（2026-11-24 调整）。拖动源/目标/悬停的**轮廓**由 Floating
   overlay（T 层，窗口之上，overlay 阶段 1）绘制；backdrop 对这三个状态**只保留
   padding 带里的背景色**，不画边框。配置里三者的 `border` 字段保留给 overlay 消费，
   backdrop 不读取。默认外观允许变化；旧的 `present_slot_drag_feedback` 与
   `SlotDragFeedbackKind` 退役。
3. **边框宽度**保留各状态现有值（1 / 3 / 2 / 4 / 1 / 1pt），圆角统一为容器圆角；
   两者都不进配置。冲突以本条为准。
4. **拖动目标拆成 `dragTarget` + `dragTargetActive` 两项**。
5. **默认色**：`splitResize` = accent 半透明填充 + accent 边框；
   `maximized` = accent 边框、不加填充。两者都可配置覆盖。
6. **最大化画在窗口之上**（Floating、纯边框、`windowCornerRadius`）已确认，
   是唯一不按容器矩形画的例外。
7. **浮动焦点继续不画底板**。

## 拆票

| # | 票 | 用户可见能力 | Blocked by |
| --- | --- | --- | --- |
| 01 | [底板状态模型与可配置的焦点底板](issues/01-backdrop-state-model-and-configurable-focus.md) | 焦点底板可以用 `backdrop.focus` 改颜色 / 关闭；默认外观不变 | — |
| 02 | [拖动源与拖动目标接管既有拖拽反馈](issues/02-drag-source-and-target-states.md) | 拖动时的源/目标提示统一成状态底板（含 hover 强调） | 01 |
| 03 | [调整比例状态](issues/03-split-resize-state.md) | 拖 Split Handle 时整块被调整区域亮起 | 01 |
| 04 | [最大化状态](issues/04-maximized-state.md) | Maximize 期间屏幕可用区边缘出现状态边框 | 01 |
| 05 | [文档、默认值与迁移收尾](issues/05-docs-defaults-and-migration.md) | README/GLOSSARY/default.lua 与真机 case 登记 | 02, 03, 04 |

每票都是纵向切片（配置 → domain → daemon → platform → 测试），不做「只改 domain」「只改
platform」的横向票。owner 已拍板，五票按依赖顺序实现。

## 验收与证据边界

- 确定性覆盖：状态优先级、矩形来源、关闭规则、颜色解析、面数量与生命周期、
  Space 切换不销毁窗口、暂停/无显示器时清空、以及「底板不写窗口、不产生 Dirty Mark」。
- 真机项（`macos-27`、`accessibility`、`visual-observation`）在各票里标 `待人工验收`，
  不写成 PASS。
- 新的真机 case（建议编号 `RM-VISUAL-005`）需要在**产生新证据的那次 runtime commit**
  里登记进 `docs/agents/real-machine-regression.md`；本次纯文档提交不动那个文件
  （证据契约把该文件的允许改动限制在 `## Current HEAD Evidence` 小节）。

## 相关文档

- `docs/adr/0029-backdrop-is-a-state-indicator.md`（本设计的决策记录）
- `docs/adr/0027-container-padding-owns-the-gap.md`（底板几何 = 容器矩形）
- `docs/adr/0023-maximize-is-transient-per-space-state.md`（最大化是瞬时模式）
- `docs/adr/0028-handle-windows-stay-resident-and-macos-owns-space-visibility.md`（窗口常驻与 Space 显隐）
- `.scratch/container-padding/spec.md`、`.scratch/focus-navigation/spec.md`、
  `.scratch/drag-to-slot/spec.md`、`.scratch/maximize/spec.md`、`.scratch/space-isolation/spec.md`
