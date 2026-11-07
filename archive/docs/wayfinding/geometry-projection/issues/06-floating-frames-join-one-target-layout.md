# 浮动几何并入同一张目标布局（只并输出，不并修复）

Id: 06
Type: decision
Label: wayfinder:decision
Status: superseded
Assignee: none
Parent: [从状态到桌面布局](../map.md)
Blocked by: none

**已由 [ADR 0015](../../../adr/0015-floating-geometry-belongs-to-the-platform.md) 取代（2026-10-04，用户裁决）。**
问题前提被推翻：本票问"浮动的目标帧如何并入平铺的目标表"，而用户选择的方向是**Spool 不再持有浮动窗口的几何**——没有目标帧要并，也没有表要合。下面保留的是调查过程与两个切口（甲/乙/丙）的分析，以及实施前的阻塞清单，作为"为什么合并这条路不值得走"的记录。

## Question

`FloatingGeometry` 派生出的目标帧，应当作为目标帧进入同一张 `DesktopLayout`、与平铺共用 Diff/Present/Write，还是继续由浮动投影自己直接写 `Position`/`Bounds`/`DesiredWindowFrame`/`PresentedWindowFrame`（今天的状态）。

## 现状（只读核对，基线 `cb76a57`）

### 1. 两条路各写一半

平铺走完整的四层（01 号票拆出的形态）：

| 阶段 | 位置 |
|---|---|
| Render（从布局与输入算出目标） | [`render_desktop_layout`](../../../../src/ecs/render.rs) `render.rs:147` |
| 目标值对象 | [`DesktopLayout`](../../../../src/ecs/render.rs) `render.rs:52` |
| Diff（新旧对比，决定跳或动画） | [`diff_desktop_layout`](../../../../src/ecs/diff.rs) `diff.rs:29` |
| Present/Write | [`apply_frame_changes`](../../../../src/ecs/layout.rs) `layout.rs:2145` |

驱动它的是 [`position_layout_windows`](../../../../src/ecs/layout.rs)（`layout.rs:2220`），而它只遍历条带成员：

```rust
let members = strip.all_windows();      // layout.rs:2236
```

浮动窗口带 `Floating` 而不在条带里，**因此根本不在这张目标表上**。

浮动走 `derive_floating_frames`（`layout.rs:263`），自己算、自己写四个字段：`Position`（`floating_geometry.rs:263`）、`Bounds`（`:265`）、`DesiredWindowFrame`（`:271`）、`PresentedWindowFrame` 或 `WindowFrameMotion`。

代码自陈这是例外，`layout.rs:2207`：

> `DesiredWindowFrame` is only ever written from the derived `DesktopLayout` here (or seeded from an observation at spawn, and derived by the floating projection for floating windows).

### 2. `DesiredWindowFrame` 的生产写入者（沿用 02 号票的表，行号已更新）

| 写入者 | 性质 |
|---|---|
| `layout.rs:2166/2170`（`apply_frame_changes`） | 平铺目标的派生 |
| `floating_geometry.rs:271`（`derive_floating_frames`） | 浮动几何意图的派生 |
| `systems.rs:1997`（默认事务） | 采纳已确认几何为状态 |
| `systems.rs:2021`（浮动指针 resize） | 采纳已确认几何为意图 |
| `window_frame.rs:226`（`seed_observed_window_frame`） | 出生时的观测种子 |

02 号票关掉的是 marker 适配器那两处（`window_frame.rs` 的写入已摘除）。**本票要处理的就是第二行**：它让"目标由派生得出"这件事仍有两个产出方。

### 3. 链序已经有利

两者在同一条 `.chain()` 里，浮动在前（`layout.rs:263`）、平铺在后（`layout.rs:275`）：

```
apply_window_frame_requests
derive_floating_frames        ← 浮动
release_detached
display_viewport_changed
refresh_column_width_defaults
layout_sizes_changed
derive_strip_offset
layout_strip_changed
reshuffle_layout_strip
ensure_visible_in_strip
position_layout_strips
position_layout_windows       ← 平铺（含共享的 Diff/Write）
finish_restore
```

所以"浮动先陈述目标、共用层后书写"不需要改顺序。

### 4. 但触发条件不兼容

`position_layout_windows`（`layout.rs:2231`）在没有任何"被重新定位的窗口"时直接返回：

```rust
let repositioned_entities = repositioned.iter().collect::<EntityHashSet>();
if repositioned_entities.is_empty() { return; }
```

而 `repositioned` 的定义（`layout.rs:116`）是：

```rust
Or<(Changed<LayoutPosition>, Changed<Bounds>)>,
With<Window>, Without<LayoutStrip>, Without<WindowSpaceReassignmentPending>
```

`LayoutPosition` 在窗口生成时**人人都插一份**（`triggers.rs:1650`，浮动窗口也是），但它只被 `layout_strip_changed`（`layout.rs:1767`）写给条带成员——浮动窗口那份永远停在默认值。所以浮动窗口只能靠 `Changed<Bounds>` 进入这个集合，而**纯位移（尺寸不变）不进**。

结论：并入之后，"浮动窗口只挪位置不改变尺寸"这种最常见的编辑不会触发共用层。这是并入的第一个具体阻塞点，不是理论风险。

### 5. 快照策略不同，且差异是故意的

平铺的跳/动画判定（`diff.rs:41`）：

```rust
let snap = target.swiping()
    || (i64::from(from.min.y) - i64::from(to.min.y)).abs()
        > i64::from(target.vertical_move_threshold());
```

`swiping` 与阈值（视口高的 80%，`render.rs:189`）都由 `DesktopLayout` 携带，**按整张表一份**。

浮动没有跳的分支：只要呈现帧 ≠ 派生帧就插 `WindowFrameMotion`。这段的注释说明它是刻意的：

> A window that has never presented this frame starts there; one that has animated to it, so a repair is visible rather than a jump.

即**显示器被拔掉后的搬迁应当被看见**，不该瞬移。并入时不能把这层语义丢掉。

## 已裁决的切口（用户 2026-10-04）

只并**输出**，不并**修复**。浮动继续自己持有意图、自己修（夹进视口、拔屏搬迁、采纳外部拖动），只是把"这一帧该去哪"发布成目标帧，交给共用层书写。

三条具体决定：

- **A 快照策略：浮动永不 snap。** 保留"修复应当被看见"。`FrameChange.snap` 本来就是按实体算的（`diff.rs:43`），所以这是一条按实体的规则，不需要把整张表拆开。
- **B 触发：浮动意图变化必须能触发共用层。** 需要把谓词从"仅 `Changed<LayoutPosition>/Changed<Bounds>`"扩展到覆盖浮动意图的修订——`FloatingGeometry` 的 `revision` 本就是为"这次修订派生过没有"准备的（`floating_geometry.rs:57`）。
- **C 字段归属：`Position`/`Bounds`/`DesiredWindowFrame`/`PresentedWindowFrame` 由共用层单写。** `derive_floating_frames` 此后只写意图与修复记录（`FloatingGeometry`、`FloatingRepair`、`FloatingMoveRefused`），不再写那四个字段。这同时消掉 02 号票表里的第二行。

明确**不做**：把 `clamped_into`、`shifted_into`、`FloatingRepair` 的历史搬进 `diff`。`DesktopLayout` 的定位是"阶段之间的流通值"，不是模块（`render.rs:44`）；让它知道怎么修窗口会把 Diff 从"比较两个值"变成"知道浮动几何怎么修"。

## 实施前发现的阻断：目标表按 Space 建，浮动目标是全局的（2026-10-04）

**这条推翻上面那个切口的核心前提，需重新裁决。**

「并入同一张 `DesktopLayout`」假定两者是同一维度上的东西。读代码后发现不是：

- **平铺目标是按 Space 的。** `render_desktop_layout` → `diff` → `apply_frame_changes` **全部在一次 workspace 循环体内**（[layout.rs:2254-2276](../../../../src/ecs/layout.rs)）：

  ```rust
  for (strip, Position(strip_position), swiping, child_of) in &workspaces {
      ...
      let target = render::render_desktop_layout(strip, focus, *strip_position, ..., next_version);
      let current = presented_frames(&mut windows, &members);
      let changes = diff::diff_desktop_layout(&current, &target);
      apply_frame_changes(&mut windows, &target, &changes, &mut commands);
  }
  ```

  即：每次只建一个条带的目标表，算完、写完、丢掉。成员来自 `strip.all_windows()`，偏移来自该条带的 `Position`。

- **浮动目标是全局的。** `derive_floating_frames` 的查询是 `With<Floating>`，不含任何 Space 关系；它对显示器视口推导，一个浮动窗口的位置**不随 Space 变**。

要把浮动帧放进那张按 Space 的表，就得先知道它属于哪个 Space。而 Space 归属在 Spool 里**不是 ECS 关系**，是一次原生成员扫描（`WindowMemberships`，见 [state.rs:122](../../../../src/ecs/state.rs)），注释还写明它"只在真有浮动窗口要摆时才取"。让布局流水线去读原生成员关系，是新引入的一层依赖。

### 因此有两个切口，需重选

- **切口甲（票内原案，代价已查明）**：连表一起并。需要给布局流水线加原生成员扫描这一输入，并处理"一次扫描供该帧所有条带共用"。收益是目标只有一个产出方；代价是把一个原生事实引进了纯布局推导。
- **切口乙（推荐）**：**只并步骤，不并表。** 把 `diff_desktop_layout` + `apply_frame_changes` 收成一个共享入口，平铺与浮动各自按自己的维度建目标（平铺按 Space、浮动全局），然后**调用同一个书写实现**。`DesktopLayout` 仍是平铺的流通值；浮动的目标表是它自己的一行。
  - 达成原意的主干：`DesiredWindowFrame`/`PresentedWindowFrame` 只剩**一份书写实现**（原案表里的第二行消失），快照策略只有一个判定点，浮动传入"不 snap"。
  - 不达成的：字面意义上的"同一张表"。但两者的目标本来就不同维度，硬并进一张表只是把 Space 归属问题换个地方付账。

倾向 **乙**。

## 已裁决：切口丙（用户 2026-10-04）

**推翻上一条的"倾向乙"，改选丙。** 修正一处我先前说重了的代价：我曾把"问系统窗口在哪个桌面"说成丙要新加的依赖，**这是错的**——Spool 今天已在多处问这件事（窗口出现时的登记 `triggers.rs:2022`、定期核对 `reconcile.rs:1089`、桌面观察 `native_space.rs:880/1240`、交接 `handover.rs:370`、工作区 `workspace.rs:147/669`）。平铺窗口的 Space 归属就是其中一处的结果。

因此三个切口的真实形态是：

- **甲仍不可取**：它把这层访问放进**画图纸那一步**，而那一步被刻意做成纯函数（`render.rs:147` 无 World、无 manager 访问），正是 01 号票能单独测试它的原因。甲会把刚建好的东西拆掉。
- **丙 = 把已经在做的观察留下来**，不是新增依赖。改动是"多记一份 + 别让它过期"。

### 丙的内容

| 项 | 内容 |
|---|---|
| 记什么 | 每个 Space 一份浮动窗口名单（窗口 → 所属 Space）。今天这份名单不存在，顶栏按需现算（`state.rs:105-130`）。 |
| 何时问 | **不在画图纸那一步问**。沿用已经在问的几处：窗口出现时登记，之后定期核对纠正。 |
| 改哪里 | 窗口登记处现在是"是浮动的就跳过"（`triggers.rs:2008`，注释 "Avoid managing window if it's floating"）；丙不再跳过，浮动的也记一份。 |
| 防过期 | 丙唯一的真实风险：记录说窗口在 Space A、实际在 B。控制手段现成——`reconcile.rs` 的定期核对已在观察成员关系，必须以系统为准纠正该记录。 |
| 顺带解决 | ① 顶栏不再需要按需扫描；② 本票"待验证的风险"里的触发条件问题（纯位移不唤醒重画）自然获得答案：知道该唤醒哪个 Space。 |

### 实施前第一件事（失败则退回乙）

**验证纠正路径覆盖浮动记录**：故意把记录改错，确认系统能纠正回来。做不到就不做丙。

### 仍然不做

把 `clamped_into`、`shifted_into`、`FloatingRepair` 的历史搬进 `diff`；把夹取/拔屏搬迁/采纳外部拖动搬进共用层。浮动的意图与修复仍归 `FloatingGeometry`。

## 待验证的风险（实施前须先查清）

1. **`derive_floating_frames` 的幂等守卫会换位置。** 今天的守卫是 `geometry.derived == geometry.revision → continue`（`floating_geometry.rs:258`），它的职责是"这次修订只派生一次"。并入后共用层每帧都会跑 Diff，而 `apply_frame_changes` 对每个成员都写 `DesiredWindowFrame`（`layout.rs:2166`）——"只派生一次"由谁保证需明确，否则会出现每帧重复插 `WindowFrameMotion` 的可能。
2. **两种"没变"的判定不同。** 共用层用"呈现帧 == 目标帧"（`diff.rs:38`）；浮动用修订号。同一个窗口同时走两条判定时，哪条说了算需定，否则修复与观测采纳可能互相覆盖——`FloatingGeometry.derived` 的文档注释说它防的正是"本帧内先被采纳的观测被过期的意图覆盖"。
3. **`Bounds` 的语义分歧。** 平铺的 `Bounds` 是布局分配的尺寸（由 `layout_strip_changed` 写）；浮动的 `Bounds` 是意图的尺寸。并入后若共用层写 `Bounds`，需确认不会与平铺那条赋值打架。

## 验收

- 浮动窗口的位置编辑（尺寸不变）经共用层走到 `PresentedWindowFrame`，有测试反向验证：把共用层的书写摘掉即变红。
- 浮动窗口的跳/动画行为与今天逐帧一致：搬迁（`display_gone` 修复）仍动画，不瞬移。
- `DesiredWindowFrame` 的生产写入者减少到 02 号票表里的其余四行，`derive_floating_frames` 不再出现在其中。
- 平铺路径行为不变：现有的 `diff`/`tiling`/`render` 测试全绿。
- `cargo test -p spool`、两套 clippy、`cargo fmt --check` 干净。

## 边界

- 不做：浮动几何是否**应该**并入（本票假定要并；map 上"是否"的问题由本票的裁决回答）。
- 不做：Render/Diff/Present/Write 四层的再拆分（01 票已完成）。
- 不做：`Position`/`Bounds` 整体退役（ADR 0001 已记为临时输入）。
- 不做：全屏/空间交接期间暂停投影（map 上另一条 Not yet specified，本票若成立会让它从两个开关变成一个，但不在票内）。
- 不做：浮动几何是否走 `PositionMode`（今天的模式只作用于条带偏移；浮动不经条带）。
