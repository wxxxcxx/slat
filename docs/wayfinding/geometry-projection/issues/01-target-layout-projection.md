# 目标桌面布局的 Render / Diff / Present / Write 四层拆分

Id: 01
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [从状态到桌面布局](../map.md)
Blocked by: none

## Question

把"状态 → 桌面布局"这条线拆成三个各司其职的模块：一个纯函数把状态算成目标桌面布局，一个纯差的模块比对当前与目标，一个只负责动画的模块驱动前者趋近后者。现在这三件事混在 `position_layout_windows`、`window_frame.rs` 与若干写入点里。切口在哪、目标布局的类型是什么、用户手势与外部观测这类非声明式输入往哪一层放？

## 现状（只读核对，基线 `eac688e`）

1. **"算目标"这一步不纯，也不成模块。** `position_layout_windows`（[layout.rs:2115](../../../../src/ecs/layout.rs)，`Update` 链末端）既读 `LayoutStrip`/`Display`/`Config`，也读并写 `Position`、写 `DesiredWindowFrame`、写 `WindowFrameMotion`。它同时做了：读条带偏移、调 `projected_window_frame` 纯几何、以及**决定要不要 snap**（`context.swiping || offscreen_move`）。
2. **目标布局没有类型。** 结果直接散落到每窗口的 `DesiredWindowFrame` 组件上；没有"某时刻整张桌面的目标布局"这个值可以整体比对、整体断言、或单独快照。
3. **"差"这一步不存在。** 目前靠 Bevy 变更检测（`Changed<LayoutPosition>`/`Changed<Bounds>`，[layout.rs:114](../../../../src/ecs/layout.rs)）和 `WindowFrameMotion` 标记来隐式表达"这个窗口还没到位"。没有显式的 diff，也就没有"哪些窗口变了、变成什么"这份数据。
4. **"动画"已经基本独立，但边界不干净。** `FrameTransition`/`animate_presented_window_frames`（[window_frame.rs](../../../../src/ecs/window_frame.rs)）只做缓动插值，方向是对的；但它同时内含复杂的 `fresh`/`retarget` 语义、`WindowFrameCommitSuspended` 的中止判定、以及 `WindowStateSync::finish_frame_attempt` 的记账——动画与"写原生失败后的预算"耦合在一处。
5. **`set_desired_frame` 的 snap 参数把两件事搅在一起。** 同一个函数既改目标，又决定"这一帧是否直接跳到终点、不走动画"。
6. **非声明式输入有四类**，都写进同一条投影路径：条带偏移（`Position.x`，[scroll.rs:90](../../../../src/ecs/scroll.rs) 等 5 处写入点）、外部手势（[window_geometry.rs:605](../../../../src/ecs/window_geometry.rs)）、命令 marker（`RepositionMarker`/`ResizeMarker` 经 `apply_window_frame_requests`）、以及 `DesiredWindowFrame` 的 6 个生产写入点（`floating_geometry.rs:265`、`native_space.rs:1355`、`systems.rs:2022/2041`、`triggers.rs:1399/1668`）。
7. **已有可对照的先例**：Bar 的 [02 号票](../../bar-surface-seam/issues/02-pure-viewstate-render-frame.md) 把 `ViewState` 纯化、让绘制只读一个预算好的 `RenderFrame`；[ADR 0014](../../../adr/0014-position-mode-and-strip-offset-state.md) 刚把条带偏移变成显式保留状态，使 `render = f(layout, focus, offset, mode)` 成为可能。
8. **方向已有依据**：[ADR 0001](../../../adr/0001-declarative-window-frame-pipeline.md) 的三投影（Desired/Presented/Observed）与 [ADR 0006](../../../adr/0006-declarative-state-driven-window-management.md) 的"意图与实现分离"。本票不是另立方向，而是把这两个 ADR 的意图落成一个可测试的模块切口。

## Answer

用户 2026-10-02 逐项裁决。第 3、5 项在用户澄清"要的是可打断动画 + 独立移动模块"后已修正。

### 已定

1. **目标布局成为一个值。** 新增聚合类型 `DesktopLayout`（窗口 → 目标矩形，带单调版本号），作为纯函数的返回值。每窗口的 `DesiredWindowFrame` 降级为由它派生的下游投影，仍供效果层使用。差异模块因此可以对着两个完整的值算差，测试可整体断言。
2. **纯函数全部按值传入。** 输入为 `LayoutStrip`（或其只读视图）+ 焦点 + 条带偏移 + 位置模式 + 视口/每显示器可用区域 + 配置；不读 World、不写 World、可脱离 Bevy 单独测试。条带偏移是保留状态，天然是输入之一 —— 这正是 ADR 0014 建立的 `render = f(layout, focus, offset, mode)` 形状。
3. **差异模块负责算差异，并在目标变化时算一次。** 输出"哪些窗口变了、从什么变成什么"，并对每项标记"立即到位"还是"动画"。`set_desired_frame` 的 `snap` 布尔（[window_frame.rs:388](../../../../src/ecs/window_frame.rs)，判据在 [layout.rs:2193](../../../../src/ecs/layout.rs) 的 `context.swiping || offscreen_move`）随之取消：该判定回到差异层。
4. **非声明式输入统一归到「输入状态」。** 条带偏移本就是保留状态，直接作为纯函数输入（ADR 0014 已定它只被两处写）。外部手势与命令只改布局/状态，不再写目标。`RepositionMarker`/`ResizeMarker` 路径保留（它们承载"同一批命令内累积 pending 几何"的语义，撤掉会改变行为），但改为写"输入状态"而不是写目标。
5. **动画可打断，且保速度。** 目标变化时，新动画从当前**位置**、以当前**速度**继续跑向新目标：连续改目标（连按方向键、连续 resize）不会每改一次就顿一下。这要求动画模块**持有每窗口的速度状态**，不能是无状态纯 `lerp(origin, target, t)`。现有 [FrameTransition::retarget](../../../../src/ecs/window_frame.rs) 只重置 `elapsed`（速度归零），是本次要改掉的行为；现有测试 `native_frame_change_during_motion_does_not_splice_the_trajectory` 只守住"位置不被外部矩形插进来"，不覆盖速度连续性，需补速度连续性的回归。
6. **目标变化当帧即起步。** 目标变了，同一帧就用该帧自己的正常 `dt` 算第一步，而不是先空一帧。旧实现刻意让出生帧 `delta = 0`（[window_frame.rs:341](../../../../src/ecs/window_frame.rs)），以免卡顿帧（Bevy 上限 250ms）一步吃掉整个缓动；在保速度模型下"重新起缓动被卡顿吃完"不再成立，但**卡顿帧会让窗口走 250ms 的位移**，这是保速度的应有之义。旧测试 `a_large_idle_delta_does_not_collapse_the_first_animated_step`（[window_frame.rs:726](../../../../src/ecs/window_frame.rs)）需按新语义重写，而非删除。
7. **「移动」独立成模块，只做写原生这件事。** 动画模块产出"这一帧窗口应该在哪"（纯计算，不碰原生）；移动模块拿这个位置去 `write_presented_frame`（[systems.rs:1633](../../../../src/ecs/systems.rs)）。准入闸门（ownership、全屏、不活跃 tab、手势 settling）与 `WindowStateSync` 的尝试预算记账**留在现有效果层不动**，是否搬迁留待下一票。这样动画可脱离原生单独测试，移动可被 mock 替换。
8. **一次切换。** 单次改动内建齐纯投影/差异/动画/移动四层并把投影调用点接上（像列宽片的"所有 writer 同次迁移"），不做留待下票的重复实现。可先建纯函数与差异并单测，再接管线。
9. **6 个写入点一并迁移。** `native_space.rs:1355`、`triggers.rs:1399/1668`（观测类 → 写状态）；`floating_geometry.rs:265`（→ 归浮动投影）；`systems.rs:2022/2041`（→ 收敛到派生）。目标只有纯函数这一个产出者。
10. **动画改为一阶→二阶：临界阻尼弹簧，`animation_speed` 直接当 ω。** 一阶指数缓动没有独立速度状态（`v(0) = rate·(target − position)` 被位置与目标的差唯一决定），所以"位置连续"与"速度连续"不可兼得 —— 要保速度就必须显式持有 `(position, velocity)`。采用临界阻尼（阻尼比 1，无过冲、无振荡、最快收敛），不新增配置项。**已知代价是手感变化**：同样 `ω=8`、`t=0.125s`，当前一阶走完 63%，临界阻尼只走 26%，从静止起步明显更慢；`ω` 的系数需真机调。

### 模块命名

用户 2026-10-02 选定，采用 `ARCHITECTURE.md` 既有的流水线阶段名，不新造词：

| 模块 | 名字 | 依据 |
|---|---|---|
| 1 | **Render** | ARCHITECTURE §2 阶段 1「Render: `position_layout_windows` derives `DesiredWindowFrame` from Layout State」 |
| 2 | **Diff** | 无既有先例，直白准确 |
| 3 | **Present** | ARCHITECTURE 阶段 2「Present: `animate_presented_window_frames` derives `PresentedWindowFrame`」——`Presented` 这个词就是为它起的 |
| 4 | **Write** | 阶段 3 叫 `Commit`，但那个词含准入门 + 记账（留在效果层），模块本身叫 write 更准 |

**弃用"投影"（projection）的理由**：它在 `docs/` + `src/` 已有 312 处用法，至少覆盖五种不同东西（`Observed Window Frame` = "the physical projection"、State Snapshot = "externally readable projection"、Navigable Layout = "a read-only projection"、整条帧流水线 = "projections"），所以"纯投影"**不区分任何东西**。而 `Render`/`Present` 与既有的 `DesiredWindowFrame`/`PresentedWindowFrame` 一一对应，新读者能从既有文档接上。

**与 Bar 的 `RenderFrame` 不冲突**：`src/bar/runtime.rs` 已有 `RenderFrame` / `render_frame()`，指的是"Bar 该画成什么样"，与"窗口该在哪"无关；本票用 `DesktopLayout` 做返回值，`RenderFrame` 不出现在本票的接口面，不要因名字相近而合并两者。

### 四个模块的切口

```
Render   render_desktop_layout(strip, focus, offset, mode, viewports, config) -> DesktopLayout
Diff     diff_desktop_layout(current: &DesktopLayout, target: &DesktopLayout) -> Vec<FrameChange>
         FrameChange { entity, from: IRect, to: IRect, snap: bool }   // 目标变化时算一次
Present  WindowSpring::advance(&mut self, dt: f64, rate: f64) -> IRect
         私有状态 (position, velocity)；可打断且保速度
Write    write_window_frame(window, target, observed, complete) -> Result<IRect>
         只写原生，不读布局语义
```

（四个名字在 `src/` 与 `crates/` 中均无撞车：`render_desktop_layout`、`diff_desktop_layout`、`present_window_frames`、`write_window_frame`、`DesktopLayout`、`FrameChange` 全部命中 0。）

### 模块功能

**1. Render — `render_desktop_layout`**

- **输入**（全部按值）：`&LayoutStrip`、焦点实体、该 Space 的条带偏移、`PositionMode`、每显示器可用区域、`&Config`。
- **输出**：`DesktopLayout`。
- **做什么**：把条带的列宽/stack 高度求解（`relative_positions`，[layout.rs:1509](../../../../src/ecs/layout.rs)）、坐标投影（`projected_window_frame`，[layout.rs:1970](../../../../src/ecs/layout.rs)）、以及偏移/模式的落位合成一张 `窗口 → IRect` 的表。
- **不做什么**：不读 World、不写 World、不决定动画、不认识原生。目前这两段几何数学**已经**是纯函数，本模块只是把它们从 `position_layout_windows` 的 World 访问里提出来（[layout.rs:2115](../../../../src/ecs/layout.rs)）。
- **可测**：脱离 Bevy，用构造的条带 + 视口直接断言整张目标布局。

**2. Diff — `diff_desktop_layout`**

- **输入**：当前布局（上一帧动画的真实结果）、目标布局。
- **输出**：`Vec<FrameChange>`；每项 `{ entity, from, to, snap }`。
- **做什么**：按实体求差；`snap = true` 表示"直接到位、不做动画"。snap 的判据今天散在调用点（`context.swiping || offscreen_move`，[layout.rs:2193](../../../../src/ecs/layout.rs)），本模块把它收进来。
- **不做什么**：不改状态、不写原生、不认识时间。目标变化时算一次，不是每帧。

**3. Present — `WindowSpring::advance`**

- **私有状态**：每窗口 `(position, velocity)`。**这是模块的核心**——保速度必须有它。
- **接口**：`advance(dt, rate)` 返回本帧位置；目标变化时只换目标，保留 position 与 velocity（这正是"可打断、不顿挫"）。
- **数学**：临界阻尼一阶解，给定位移 `u = position − target`、`u₀`、`v₀`：`u(t) = (u₀ + (v₀ + ω·u₀)·t)·e^(−ω·t)`。过冲为零，收敛最快。
- **速率来源**：`ω` 由调用方传入（`animation_speed` 配置值），模块自身不读 `Config`。
- **不做什么**：不认识布局语义、不碰原生、不判中止、不记账。
- **手感变化（已知代价）**：`animation_speed = 32.0` 从"一阶衰减率"改为"ω"后，同样 `ω=8`、`t=0.125s`，当前一阶走完 63%，临界阻尼只走 26%，从静止起步明显更慢。这是上二阶的固有代价，需真机调 ω 的系数。

**4. Write — `write_window_frame`**

- **接口**：`write_window_frame(window, target, observed, complete) -> Result<IRect>`（今天叫 `write_presented_frame`，[systems.rs:1633](../../../../src/ecs/systems.rs)）。
- **做什么**：决定用 `set_frame` / `resize_preserving_origin` / `reposition` 三种原生调用中的哪一种，然后写。
- **不做什么**：不读布局、不判准入、不记账。**已经是独立函数**（[systems.rs:1633](../../../../src/ecs/systems.rs)），本票只是明确它的归属并让动画/移动之间只通过"位置"这一种数据通信。
- **不属本模块**：准入闸门（ownership、全屏、不活跃 tab、settling）与 `WindowStateSync` 尝试预算，仍在效果层 `commit_window_frames`（[systems.rs:1721](../../../../src/ecs/systems.rs)）。

**数据值 `DesktopLayout`**：`Entity → IRect` 的映射 + 单调版本号。它不是模块，是模块间的货币——`Render` 的返回值、`Diff` 的两个入参。

```mermaid
flowchart TB
    INPUTS["状态与输入（按值传入）<br/>LayoutStrip · 焦点 · Strip Offset<br/>Position Mode · 视口/可用区域 · Config"]

    DERIVE["1 Render<br/>render_desktop_layout(...)<br/>纯函数，不读不写 World"]
    TARGET["DesktopLayout 目标<br/>窗口 → 目标矩形 · 版本号"]

    CURRENT["DesktopLayout 当前<br/>上一帧 Present 的结果"]
    DIFF["2 Diff<br/>diff_desktop_layout(current, target)<br/>目标变化时算一次"]
    CHANGES["FrameChange 列表<br/>entity · from → to · snap?"]

    ANIM["3 Present<br/>每帧 advance(dt, rate)<br/>持有每窗口速度"]
    NEXT["本帧位置"]

    GATE["准入闸门 + 尝试预算记账<br/>ownership · 全屏 · 不活跃 tab · settling<br/>（留在效果层，本票不动）"]
    MOVE["4 Write<br/>write_window_frame<br/>只写原生"]
    OS["macOS 窗口"]

    INPUTS --> DERIVE
    DERIVE --> TARGET
    TARGET --> DIFF
    CURRENT --> DIFF
    DIFF --> CHANGES
    CHANGES --> ANIM
    ANIM --> NEXT
    NEXT --> GATE
    GATE --> MOVE
    MOVE --> OS
    NEXT -.->|反馈| CURRENT
```

三条边界：

- **动画与移动之间的准入带不属本票。** 今天 `commit_window_frames`（[systems.rs:1721](../../../../src/ecs/systems.rs)）同时干选目标、五道准入门、尝试预算记账、写原生。本票只把最后一步拆成"移动"；准入门与 `WindowStateSync` 留在效果层（图上 `NEXT → GATE → MOVE`，GATE 不属本票）。
- **反馈边 `NEXT ⇢ CURRENT` 是"可打断"的关键。** 动画每帧的结果同时成为下一份差异的 `current`，所以目标一变就以当前速度续跑，而不是从不动的起点重新起缓动。
- **纯投影的输入含 Strip Offset 是刻意的。** 偏移是保留状态（ADR 0014），作为纯函数的一个**输入**，`render = f(layout, focus, offset, mode)` 才成立。

`Position` 与 `Bounds` 仍是 `LayoutStrip` 内部的临时输入（ADR 0001 已记），不因本票改变；本票动的是它们**下游**的目标产出者。

## 需要用户裁决

无。十项已于 2026-10-02 裁决完毕（见上；第 3、5 项经用户修正）。

## Resolution

用户 2026-10-02 裁决完毕：目标布局成为聚合值、纯函数全部按值传入、差异在目标变化时算一次、非声明式输入归「输入状态」、**动画可打断且保速度、当帧起步、改为临界阻尼弹簧且 `animation_speed` 当 ω**、**移动独立成只写原生的模块**、一次切换并一并迁移 6 个写入点。要求按本地 tracker 约定先落规格再实施。

## Implementation

四层已落地（2026-10-02），规格与实现的对应：

| 层 | 位置 | 说明 |
|---|---|---|
| Render | `src/ecs/render.rs` | `render_desktop_layout` + `DesktopLayout`（帧表 + 版本号 + snap 策略）。纯函数，脱离 Bevy 单测。 |
| Diff | `src/ecs/diff.rs` | `FrameChange { entity, from, to, snap }` + `diff_desktop_layout`。snap 判据（swiping ∨ 竖直跳变）在此。 |
| Present | `src/ecs/present.rs` | `WindowSpring`（私有 position/velocity，临界阻尼，`ω = animation_speed`）+ `present_window_frames` 系统。 |
| Write | `src/ecs/write.rs` | `write_window_frame`（原 `write_presented_frame`），只写原生。 |

接线：`layout::position_layout_windows` 现在渲染→求差→应用；`DesiredWindowFrame`
对每个目标成员都由 Render 的产物物化（presented 已等于目标时也写，避免意图滞后）。
`WindowFrameMotion` 仍是动画准入标记，`WindowFrameCommitSuspended` 与
`WindowStateSync` 记账留在效果层。

与规格的两处出入，均有测试证据：

1. **`systems.rs` 的两处 `desired.set_if_neq` 保留**（默认事务与浮动指针 resize 的
   提交路径）。删掉会让 `moving_frame`（读 `DesiredWindowFrame`）与物理帧脱节，
   7 个测试失败。它们是"把已确认几何采纳为意图"，不是布局目标的第二产出者。
2. **`window_frame::apply_window_frame_requests` 仍写 `DesiredWindowFrame`**。
   这是 `RepositionMarker`/`ResizeMarker` 的 legacy 输入适配器，去掉后 5 个浮动/
   脚本帧测试失败——marker 承载"同一批命令内累积 pending 几何"的语义，输入状态
   单独表达不了。

其余四个写入点已迁移：`native_space.rs`（Space 交接回读只写状态）、
`triggers.rs` 两处（经 `seed_observed_window_frame` 声明为观测种子）、
`floating_geometry.rs`（浮动投影自带）。

## Review and acceptance (2026-10-02, coordinator)

四层已落地并通过独立验收。以下结论来自协调者自己的探针与复现，不是实施方摘要的转述。

### 独立验证的行为

| 断言 | 方法 | 结果 |
|---|---|---|
| 保速度（反向 retarget） | 直接测 `WindowSpring`：正向跑到 v=2738 后反向设目标 | 首步位移 20.00，而 `v·dt` = 22.82 —— 速度确实带过去了（一阶实现此处约为 0） |
| 连续改目标仍在动 | 30 帧每帧换目标 | 累计位移 680px |
| 精确收敛、尺寸不漂 | 400→800 宽 | 73 帧后精确落在目标，速度归零，宽度全程 800 |
| 当帧起步（端到端） | 一个 16ms 帧内改目标 | 400 → **476**（不是 0，也不是 800） |
| 滚动偷看还原 | 逐帧采样 | 312 → 97 → −11 → … → −217（惯性衰减）→ **312** |
| 四种位置模式 | 原生焦点后读条带偏移 | center −88 / left −400 / packed −88 / visible 0，与重构前逐位一致 |
| 全量 | `cargo test --workspace --locked` | 1391 passed / 0 failed / 2 ignored（基线 1375 + 16 新增） |
| 静态检查 | 两套 clippy + `cargo fmt --check` | 全绿 |

### 两处与裁决的偏差（已核对证据，非合理化）

1. **裁决 9 只完成 4/6。** 保留的写入点是 `systems.rs` 的默认事务采纳与浮动指针 resize 采纳。协调者独立复现：去掉 `apply_window_frame_requests` 的 `desired` 写入恰好 5 个测试变红（`floating_geometry`、`layout_ops`×2、`tiling`、`window_state_sync`），**无一是平铺布局目标**。平铺路径确实由 Render 独占——marker 适配器在 `Update` 链中位于 `position_layout_windows` **之前**，Render 随后为每个成员重写目标。故该保留成立。

2. **但 `RepositionMarker`/`ResizeMarker` 适配器仍写 `DesiredWindowFrame`，未按裁决 4 改为写「输入状态」。** 后果：该字段仍承载两种含义——「Render 的产出」与「同批命令内 pending 几何的累加基准」（`moving_frame` 读它）。这正是本次重构要消除的"一件事被两处表达"。建议另立一票，把 pending 几何累加基准移入独立的输入状态字段；本票不阻塞。

3. **`DesktopLayout.version` 目前只有诊断价值。** 它被计算、递增、写进 trace、在测试中断言，但没有任何生产逻辑读取它。裁决 1 明确要求"带单调版本号"，故不是缺陷；但按仓库"删除无重量代码"的标准，若后续不产生消费方，应考虑去掉。

### 边界确认

- 窗口策略（哪些窗口被管理、平铺 vs 浮动）未变，`docs/WINDOW_POLICY.md` 无需同步。
- 浮动窗口几何仍走 `floating_geometry.rs` 自己的投影，未并入 `DesktopLayout`（属 map 的 Not yet specified）。
- 真机手感验收待用户授权重启守护进程后进行；`animation_speed = 32.0` 在新弹簧模型下 ω=32，0.125s 覆盖约 91%，预期比旧一阶更干脆。

### 真机验收（2026-10-02，重建二进制后）

守护进程以优雅方式停掉旧实例并用新二进制重启（`service quit` → `service run`，新 pid）。单显示器 1920×1050，两个被管理窗口（Chrome 101617、Orca 103633），`position_mode = "center"`，`animation_speed = 32.0`。

**通过**：

- 停稳后的居中断言，3 轮 × 2 方向往返全部正确：焦点窗始终落在 x = 329（= (1920−1262)/2），非焦点列按 sliver 规则露出 329 点。三个投影（desired/presented/observed）在停稳后逐位一致。
- 方向焦点往返（east/west）可把被推出屏幕的列拉回，条带未卡死。
- 快速连续切换焦点 8 次（间隔 50ms，远小于 ω=32 对应的约 125ms 稳定时间，每次必然打断进行中的动画）：20 轮受控复现，终态全部收敛且焦点窗正确居中，0 次异常。

**一个未复现的偶发观测（如实记录）**：

在一次早期的不受控 8 次快速切换后，终态为 Chrome 在 654、Orca 在 −608（条带偏移 −608）。该值是一个**自洽的合法条带位置**，只是不是最后一次命令算出的居中偏移（应为 −933 → Chrome 在 329）。随后任何一次焦点切换都立即纠正它，未观察到卡死。

判定依据：

- `focus.rs` 与 `position.rs` 在本次提交中**未被改动**（`git show --stat 5b15d2a` 可验），偏移计算 `placement_offset` 与焦点的模式应用逻辑与重构前逐字相同；条带的动画路径 `animate_entities`（`AnimatedPositions`，`Without<Window>`）同样未改。
- 因此该现象位于本次重构未触及的条带偏移/条带动画域，而非 Render/Diff/Present/Write。
- 受控条件下 20 轮 + 3 轮往返均未复现；出现概率低于约 1/30。

需要区分"既有偶发"与"本次引入"的话，需用重构前的二进制在同一桌面上跑同样的突发序列；这需要再次替换正在运行的守护进程。**未完成，留待用户决定**。

`animation_speed = 32.0` 在新模型下 ω=32：0.125s 覆盖约 91%，手感比旧一阶更干脆，未观察到明显的过冲或迟滞。

**后续（2026-10-02，结案）**：−608 的算术含义已确定，且经 84 次突发测试（20 轮固定 50ms + 60 轮随机 20–120ms 间隔 + 4 次刻意聚焦）**不可复现**。

−608 对应一个可指名的动作。当时显示器 1920×1050（padding 4 → 视口 x 范围 `[4, 1916]`），1262 宽窗口的合法原点范围是 `[4, 654]`。于是：

```
第 2 列（layout_x = 1262）被夹到 x = 654（贴右）  →  条带偏移 = 654 − 1262 = −608
```

即**曝光路径把第 2 列夹到右边缘**。同一算式下第 1 列的对应值是 `4 − 0 = 4`——正是 03 号票复现出的那个 x=4。

03 号票已把**焦点窗口**的曝光改走位置模式，而未聚焦分支仍保留夹取（那是它的职责）。突发中每次被标记的正是刚获得焦点的窗口，因此走的是模式分支，旧的夹取路径不被触及——这解释了为什么不可复现，但**不能据此宣布该分支安全**：若将来出现"标记落在非焦点窗口且该窗口在屏外"的时序，同一条夹取会再次改写偏移。

**测量失误记录**：调查初期曾据 1920×1050 报出"复现"（焦点窗偏 225）。实际显示器在会话期间已变为 **1470×923**（外部改变），视口宽 1462；用正确视口复算后偏差为 0。旧值 225 = `(1912 − 1462) / 2`，恰是两个视口宽度差的一半。

## 同步（2026-10-06）

03 号票（read-path-consistency）已把 `Windows::moving_frame` 改名为 `target_frame`、`requested_frame` 改名为 `input_frame`，并删除 `Windows::frame`。本文正文里的 `moving_frame` 均为当时的名字，阅读时按新名理解。
