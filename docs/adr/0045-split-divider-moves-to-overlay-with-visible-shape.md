# Split Divider 迁到 Overlay：显形才画、显形才可点

> Status: Accepted. 2026-12-05.
> 修订：ADR-0043 §1（「Split Handle 不动，留在 Underlay」）与它「豁免目前只有 Slot Drag Handle 一例」的单例裁定；ADR-0038 §4 对 Split Divider 一并反转。
> 保留：ADR-0022（Split Divider 跟随 Visible Space）、ADR-0029（私有 input shape 语义）、ADR-0038 的「常驻物放 Underlay」对 backdrop band 的其余结论。
> 起点票：`.scratch/split-divider/spec.md`（Ticket 01–03），本轮迁移为 Ticket 04。

ADR-0043 §1 把 Split Divider（调比分割线，旧名 Split Handle）留在 Underlay，理由是「接缝被窗口覆盖的像素占比远小于 Slot 顶部 padding 带，实测未出现点不到的报告」。那个理由只评估了**能不能点到**，没评估**点到了会不会被抢**。落地后暴露出两件事：

1. **Underlay 在正常窗口之下，接缝两端归旁窗的 resize 边缘。** 一条铺满接缝的分割线，其像素在 WindowServer 看来先是下面那条 band，再往下才是正常窗口；指针只要落在相邻窗口的 resize 边缘带内（macOS 的窗口边缘通常有 4–8pt 的抓取区，正好覆盖 8pt 热区的边缘部分），点击就由那个窗口的 resize 拿走。分割线的热区边缘因此系统性失守，表现是「在接缝靠窗一侧按下没反应，往里挪几像素才行」。
2. **画在 Underlay 上的线会被它分隔的两个窗口盖住。** 线的意义是「这里可以拖」，但它位于被拖的两个窗口之下：只要窗口贴边，线就看不见；只有 `Container Padding` 撑出的缝隙恰好落在 band 上时才可见。一个「默认透明、hover 显形」的控件如果在显形时也看不见，显形就白花了。

结论：**Split Divider 与 Slot Drag Handle 一起迁到 Floating Overlay**，代价（线的像素在窗口之上）用 ADR-0043 已经验证过的两条机制压住：**显形才画**与**只对可达像素装 input shape**。静止时 Overlay 依然零可见图层、零输入形状、完全穿透。

## 决策

### 1. 常驻豁免从单例改为按载体分类的通用规则

ADR-0043 §1 定的规则原文是：

> 常驻物放 Underlay，但「承载唯一交互入口的常驻物」如果实测在正常布局下被系统性遮挡，允许移到 Overlay 并以 hover 显现换取常驻感。该豁免目前只有 Slot Drag Handle 一例；新增豁免必须走新的 ADR。

本文把「新增豁免必须走新的 ADR」执行到底，并同时把豁免的判据写成可复核的条件，而不是「再点名一个控件」：

**一个常驻控件可以住在 Overlay，当且仅当它同时满足三条**：

1. **它在 Underlay 上的可达像素被别的窗口或别的窗口的输入边缘系统性夺走**（不是偶发，不是某一次布局）；
2. **它不做手势时不可见**：静止态不绘制任何像素，视觉上不存在；
3. **它只在不做手势时也不可点**：静止态不进 input shape，Overlay 保持整窗穿透。

三条都满足的控件，迁到 Overlay 的净效果是「可达性变好、静止态观感不变」；缺任何一条，它就成了第二个常驻画板，ADR-0038 §2 的「常驻 → 下面」规则重新生效。

Split Divider 三条全中：接缝两端被旁窗 resize 边缘吃掉（§背景 1）、`Idle` 态 `alpha = 0`（ADR-0043 之外的 `.scratch/split-divider/spec.md` 三态表）、静止时无人 hover 故无形状。Slot Drag Handle 当初也是这三条。

**豁免仍然不是「所有把手都上去」**：backdrop band（聚焦带、最大化边框、`splitResize` 高亮区）继续留在 Underlay。它不是交互入口，没有「被抢点击」的问题，把它搬上去只会让 Overlay 变成常驻画板。

### 2. 两种把手共用一块 Overlay、一个 input shape

同一个 Space 的 Overlay 面板现在同时管理两类成员：

| 成员 | 层 | 显形条件 | 进 input shape 的矩形 |
| --- | --- | --- | --- |
| Slot Drag Handle | 常驻 layer（`slot_layer`） | daemon 的显现状态机（ADR-0043 §5） | 把它盖住后剩下的 hit rect，`visible_rects` |
| Split Divider | 每条接缝一组 strip layer | `Hover`（`alpha 0.6`）或 `Dragging`（`alpha 0.9`） | 每条接缝可达像素与热区的交集 |

合并规则只有一条，且是**并集**，不是「后写的覆盖先写的」：

```text
input_shape = slot_handle 显形时的 visible_rects
            ∪ { divider.visible_rects | divider.state ∈ {Hover, Dragging} }
```

- 并集为空 → `setIgnoresMouseEvents(true)`，整窗穿透。
- 并集非空 → 装这个并集，`setIgnoresMouseEvents(false)`。
- 只有一条安装路径：`OverlayWindow::install_input_shape`。它是唯一同时写 `set_handles` 与 `setIgnoresMouseEvents` 的地方，`crates/spool-platform/src/overlay/tests.rs` 的结构断言锁定 `set_handles(` 的出现次数（安装 + 撤回两处）与 `setIgnoresMouseEvents(` 的四处，防止未来有人绕过并集单独装某个成员的形状。

**为什么必须是并集而不是「谁的形状新谁装」**：两个成员的显形互相独立，但形状只有一个。若按「最近一次事件」装形状，指针停在分割线上时 Slot Drag Handle 的显现会被下一次 divider 呈现覆盖掉，反之亦然——表现是其中一个控件在另一个控件显形期间突然点不动。并集让两者共存，也让 `ShapeState` 的冻结语义（mouse down 冻结、mouse up 重算）对两个成员一致。

### 3. 画在窗口之上，所以必须切成可达段来画

迁到 Overlay 之后，分割线的像素在窗口之上。若按整条接缝一次画完，被浮窗或普通窗口盖住的那段就会盖在窗口内容上——这正是本文要避免的代价。

规则：**一条接缝只画可达段。** 可达段 = 该接缝的 `visible_rects`（搭建时按窗口前后栈算出的差集）与线的几何矩形的交集，逐段一个 strip layer：

- 一条接缝最多 N 段（N = 可达段数），每段一个 `CALayer`，由 `crates/spool-platform/src/overlay/divider.rs::visible_segments` 算出，纯函数、可单测。
- 完全被盖住 → 零段 → 该接缝不建任何图层（不是建一层再隐藏），因此不存在「画上去但看不见」的中间态。
- 段集合不变时复用已有图层（只改 frame、颜色、不透明度），段数变化时增删，接缝消失时移除——与 Overlay 其他成员同一套复用规则。

不用 `CAShapeLayer` 加 path/mask 的理由：本 crate 现有的 Overlay 绘制只用 `CALayer` 的 frame + 背景色，一个 mask 图层会引入第二条几何写入路径（mask 的坐标系、`masksToBounds`、动画抑制都要单独验证），而 strip 方案把「画哪里」变成「有几个图层、每个图层多大」，与既有的层几何漏斗一致，也让确定性测试能直接断言「可达段数 = 图层数」。

### 4. `Idle` 不建图层：静止态与迁移前逐像素等价

`Idle` 的分割线不建图层、不进形状。这与 Slot Drag Handle 的隐藏态不同（后者保留一个 `hidden = true` 的常驻层），差别的理由是**数量**：Slot Drag Handle 每 Space 最多一个，留一层不心疼；分割线随 split 树增长，一个 4×4 的四分屏有 3 条接缝，深一点的布局十几条——留空层会让「静止时 Overlay 上没有任何 divider 像素」这件事无法从图层数上检查。

因此静止态的可复核断言变成两条同时成立：

1. `OverlayPanelFacts.split_dividers` 的 `painted == 0`；
2. `input_shape_rects` 为空且 `ignores_mouse_events == true`。

容器树变化（split 增删、窗口移动导致可达段变化）走同一条呈现路径：呈现方给出每条接缝的 placement（含 `state` 与 `visible_rects`），平台只按它建/改/删图层。

### 5. 状态判据来自 daemon，平台不自己推导

`state`（`Idle`/`Hover`/`Dragging`）与 `visible_rects` 都是 daemon 的裁决，随 placement 下发：

- `state` 由 hover 状态机给出（0ms 进、120ms 出，`.scratch/split-divider/spec.md`）；
- `visible_rects` 由窗口前后栈差集给出，daemon 侧 `SplitDividerPresenter::visible_rects_for` 是目前唯一来源，非当前 Space 的分割线一律 `Idle` + 空 `visible_rects`。

平台只做两件纯事：把 `state` 映射成 `(alpha, visible)`，把 `visible_rects` 与线几何相交成段。它不读窗口栈、不判遮挡、不算时间——否则同一个遮挡事实会有两份真值。

### 6. Underlay 永久穿透

Split Divider 迁出后，Underlay 不再承载任何交互入口：

- `UnderlayPanel::attributes` 恒报 `handle_layer_count = 0`、`input_shape_rects` 为空；
- `UnderlayPanel::apply` 不再安装形状、不再把 `setIgnoresMouseEvents` 置回 `false`；
- `HandlePlan` 与 `handle_z` 从 `crates/spool-platform/src/underlay/plan.rs` 删除，`panel_frame` 回归纯 band 并集（不再为「画在 band 外的把手」撑大面板）；
- `crates/spool-platform/src/layers/checks.rs` 把这两条变成硬规则：Underlay 报出任何 handle 层或非空形状即 `UnderlayHandleMembers` / `UnderlayInputShape` 违规。

## 与既有 ADR / 术语的关系

| 对象 | 影响 |
| --- | --- |
| ADR-0043 §1（Split Handle 留守 Underlay） | **反转**：Split Divider 与 Slot Drag Handle 同住 Overlay。§1 的豁免规则改写为本文 §1 的三条判据，不再是单例点名。 |
| ADR-0043 §4（显现才可点，形状只含把手像素） | **推广**：对 Overlay 上所有显现中的成员成立，形状是成员的并集。 |
| ADR-0043 §5（显现状态机与防抖） | **保留**，两套状态机（slot 的、divider 的）各自独立，互不覆盖。 |
| ADR-0038 §4（接受把手被遮挡） | **对 Split Divider 一并反转**；对 backdrop band 继续成立。 |
| ADR-0038 §2（常驻 → 下面） | 继续成立，但豁免范围按 §1 判据开放；backdrop band 明确不在豁免内。 |
| ADR-0022（Split Handle 跟随 Visible Space） | **保留**，Space 归属与 `visible_rects` 的「非当前 Space 一律 Idle」同源。 |
| ADR-0029（私有 input shape 语义） | **原样沿用**，只是 Split Divider 也进这块形状。 |
| `crates/spool-domain::presentation` | `SplitDividerPresentationSpec` 仍是三态与几何的唯一来源；`SplitHandlePlacement.visible_rects` 是新增的承载字段。 |

## 后果

### 代码接缝

- `crates/spool-domain/src/overlay/` —— `SplitHandlePlacement` 增加 `visible_rects`；`visible_rects_against` 成为差集的唯一实现；`reveals_at` 读承载字段而不是重算，保证「画哪里」与「点哪里」同源。
- `crates/spool-daemon/src/engine_host/hover/divider.rs` —— `visible_rects_for` 是差集的唯一调用点；`crates/spool-daemon/src/engine_host/presentation.rs::stamp_divider_states` 同时刻 `state` 与 `visible_rects`。
- `crates/spool-platform/src/overlay/split.rs` —— 图层注册表、绘制、可见段、成员并集。
- `crates/spool-platform/src/overlay/divider.rs` —— 线几何、状态→`(alpha, visible)`、`visible_segments`。
- `crates/spool-platform/src/overlay/window.rs::install_input_shape` —— 唯一的形状安装点。
- `crates/spool-daemon/src/level_dispatch.rs` —— `update_split_handles_for_space` 路由到 Overlay；`PointerOrigin::Local` 门语义不变（Overlay 面板上的点击就是 Local）。
- 探针：`underlay_contract` 换成「band only、零 handle 层、零形状、band 像素穿透」；`overlay_contract` 增加 `split_dividers` 事实与合并形状。

### 不做

- 不改 Slot Drag Handle 的几何、显现节奏与手势语义。
- 不改 `PointerOrigin::Local` 的判定方式；Overlay 上的点击仍然是 Local。
- 不为替身、全平铺、Stage Manager 写分支：差集为空即不画不点，统一覆盖。
- 不引入 mask / `CAShapeLayer` 裁剪路径（§3）。

### 真机风险

确定性测试覆盖差集纯函数、可见段纯函数、并集安装与图层复用；以下必须真机确认（实现票标 `待人工验收`）：

1. 指针进入未遮挡接缝后线在 0ms 内显形，且按住能立刻开始调比；
2. 线在 `Floating` 层上不被 `Normal` 层窗口盖住，也不会盖住浮窗——被浮窗遮挡的段画不出来、也点不到；
3. 显形期间 Overlay 的点击不落到旁窗的 resize 边缘；
4. 静止态（无 hover、无手势）用手指在接缝附近点击，事件仍穿透到下方窗口；
5. 多显示器下每条接缝只在 owner display 的 Overlay 上显形，不在另一台显示器上残留。
