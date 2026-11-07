# 从状态到桌面布局

Label: wayfinder:map
Status: open

把"状态 → 桌面布局"拆成四个职责单一的模块：**Render**（状态算成目标桌面布局）、**Diff**（当前与目标的差）、**Present**（驱动趋近的动画，可打断）、**Write**（写原生）。名字取自 [ARCHITECTURE.md](../../ARCHITECTURE.md) 既有的流水线阶段，不新造词。ADR 0001 的三投影与 ADR 0006 的意图/实现分离是方向基线；本图只记录次序与边界，决策细节存子票。

## Destination

让"某时刻整张桌面的目标布局"成为一个可以先算好的**值**：给定状态与几何输入，纯函数产出它；Diff 只描述当前与它的差别；Present 只负责把当前值推向目标值，不认识布局语义、不读配置、不碰原生失败预算；Write 只做写原生。四步各自可单独测试。

## Notes

- 基线 `7ed7515`。术语见 [领域词汇](../../CONTEXT.md)（Strip Offset、Position Mode、Desired Window Frame）。
- 拆分的动机（实现前）：目标计算混在 `position_layout_windows` 里（读世界、写组件、还顺带决定 snap）；目标没有类型，靠 Bevy 变更检测隐式表达"还没到位"；动画层（`FrameTransition`）方向已对，但与提交中止和尝试预算耦合。以上均已在 01 号票中解决。
- 可对照的先例：[Bar 表面接缝 02 号票](../bar-surface-seam/issues/02-pure-viewstate-render-frame.md)（纯 ViewState + 绘制只读 RenderFrame）、[ADR 0014](../../adr/0014-position-mode-and-strip-offset-state.md)（条带偏移成为显式保留状态，使 `render = f(layout, focus, offset, mode)` 成立）。
- marker 管道（`RepositionMarker`/`ResizeMarker`）保留：它承载"同一批命令内累积 pending 几何"的语义。02 号票之后它只写输入状态，不再写 `DesiredWindowFrame`。
- 不启动三专家策略；裁决由用户逐项给出。

## Decisions so far

- **非焦点窗口的曝光不再移动条带**（2026-10-04 修复并验证，用户裁决）。原先被标记的窗口若不是焦点，`reshuffle_layout_strip` 会把它**完整夹进视口**并据此改写条带偏移——于是**焦点窗口被推离位置模式给它的位置**。用探针实测（3 窗口、`center`、视口 1024、窗口 400）：焦点列居中于 **312**；标记任一邻居后它变成 **400** 或 **224**，位移恰好等于「把那个邻居夹到边上所需的量」（±88）。这就是 01 号票 −608 的同一机制（`654 − 1262 = −608`），此前 84 次突发测试没碰到它，因为突发中被标记的总是刚获焦点的窗口。**修法**：这条分支整个删除——屏幕外的列在渲染上**必然露出 5 点**（`config.sliver_width()`），所以「确实看不见」在平铺列上永不成立，没有可"曝光"的东西；位置归焦点窗口的模式。回归测试 `a_non_focused_exposure_does_not_move_the_strip` 断言标记邻居后焦点窗口仍在 312。
- **偷看改成了叠加层，`Position` 不再被它写**（2026-10-04 修复并验证，用户裁决"叠加"）。原先两条路径写条带的 `Position`：`animate_entities`（PostUpdate，把 `Position` 朝条带上的 `RepositionMarker` 即请求偏移做指数逼近）与 `apply_scrolling_constraints`（Update，把手势的夹取后值直接写进去）。因为 PostUpdate 在 Update 之后，**只要有 marker 在飞，动画就是最后写的那个**——探针实测：条带正朝 −100 动画时滚动，手势说该在 −270，条带实际停在 −176，**被拽回 94px**。现改为：`Scrolling` 存的是**位移增量**（`delta`），渲染读偏移时 `Position + delta`，偷看不再写 `Position`；`animate_entities` 成为 `Position` 的唯一常规写者（另一处是显示器视口变化时的平移，那是同一决定换坐标，不是第二个意见）。**三处连带**在改动中暴露：① 渲染的唤醒条件原本依赖偷看写 `Position`（`position_layout_strips` 的 `Changed<Position>`），现加入 `Changed<Scrolling>`；② 松手后的"回到原位"同样要靠渲染跑一次，旧代码由恢复观察者写 `Position` 顺带触发，现由 `peek_ended` 观察者显式标记；③ 测试里"条带在哪"的读取一律改为"基点 + 增量"。行为不变的部分：手势期间窗口仍然跳变（snap）而非动画，夹取仍然把手势截在内容边缘。
- **不引入"命令类型"（只改状态 / 直接操作窗口）这一分类。** 这条曾被提出为设计方向，查证后否决：分类的轴是**目标窗口**，不是命令——同一个 `Move` 对平铺窗口是状态编辑、对浮动窗口是帧请求，同一个 `SetWidth` 也同样分叉。代码里这一分叉重复了 11 处（`commands/targeted.rs`，覆盖 Move/Snap/Maximize/Center/Resize 五个操作），但**效果本就不同**（改条带偏移 vs 发帧请求），所以没有可合并的函数体，能改进的只是把"走哪条通道"这个名字说出来。更要紧的是反面：一个真正"直接写窗口"的命令类型会**成为第二个原生帧写入者**，绕过 Present/Write，同时丢掉动画、拒绝处理与观测回读——正是本轮刚删掉的那类缺陷（一个事实两个写者）。
- **脚本/Lua 的布局操作已经走同一条链，不需要新机制**（2026-10-04 查证）。结构类操作（`Swap`/`Stack`/`Unstack`/`SetWidth`）只编辑 `LayoutStrip`，链随后从状态重算目标；`SetFrame` 只发帧请求 marker，由适配器写目标帧。两者都经 `commands/admission.rs` 的同一 invoke 准入。查证时专门确认：**命令层没有任何绕过写入层的直接原生帧写入**，全仓库只有一个写入者（`write::write_window_frame`，由 `commit_window_frame` 调用）。
- [浮动窗口的几何归平台所有](../../adr/0015-floating-geometry-belongs-to-the-platform.md) — 用户 2026-10-04 裁决，并已实施：**删掉整个浮动几何层**（`FloatingGeometry`、`FloatingRepair`、`FloatingMoveRefused`、`derive_floating_frames`）。两条依据是实测的：① 该层在 `src/` 里唯一的外部读者是 `window inspect` 的诊断；② 它持有的帧本来就不落盘，而系统自己记住并恢复窗口位置——所以它是在替系统记第二遍。浮动的**标记**保留，所以焦点、顶栏浮动区、窗口规则、移动/吸附/居中/最大化/调整尺寸全部照旧。**这一手同时取消了 06 号票的问题**：不再有"浮动的目标帧要并进平铺目标表"这回事。**一处实现漏洞在删除中暴露并修好**：`apply_window_frame_requests` 按 02 号票的决定不写 `DesiredWindowFrame`（排队的请求不是派生目标），而被删的那层原本是浮动窗口唯一的写入者——所以浮动窗口的请求必须由该适配器写目标，且仅对浮动窗口写。**行为变更**：浮动窗口不再被夹回屏幕内、显示器拔掉后不再由 Spool 搬迁（交系统）；脚本 `SetFrame` 原样落位（撤销 02 号票的夹取裁决，因为夹取随该层一起消失）；`window inspect` 失去 floating 组与"为什么没动"的诊断。
- [目标桌面布局的 Render / Diff / Present / Write 四层拆分](issues/01-target-layout-projection.md) — 用户 2026-10-02 裁决十项：目标布局成为聚合值 `DesktopLayout`；Render 纯函数全部按值传入；Diff 在目标变化时算一次；非声明式输入统一归「输入状态」；Present 可打断且保速度、目标变化当帧起步、改为临界阻尼弹簧且 `animation_speed` 当 ω；Write 独立成只写原生的模块（准入与记账留在效果层）；一次切换并一并迁移 6 个写入点。**模块命名采用既有流水线阶段名 Render / Diff / Present / Write，弃用"投影"**（该词在仓库已有 312 处、五种含义）。**已实现、验收并推送**（`5b15d2a`、`a09ed2f`）；裁决 9 当初只完成 4/6，缺口转 02 号票。
- [pending 几何的累加基准不再借用 DesiredWindowFrame](issues/02-pending-geometry-base.md) — 01 号票裁决 4 的缺口，分两步关闭：① 浮动意图的种子改从窗口自身的逻辑几何取（原先从 `DesiredWindowFrame` 取，而该字段可能存着排队未提交的几何，会给出满高帧并把后续移动钳成空操作）；② 用户 2026-10-02 选择选项 1，让脚本 `SetFrame` 陈述浮动意图，从而摘掉适配器对 `DesiredWindowFrame` 的写入。**裁决 4 完成**：该字段的生产写入者只剩派生目标与采纳的观测。**行为变更**：脚本把浮动窗口设到屏幕外时，帧现在会被夹回可用视口。
- [已聚焦窗口的曝光重设条带偏移，压掉位置模式](issues/03-exposure-overrides-position-mode.md) — 真机验收浮动路径时发现的**既有**缺陷（非本轮引入）：`position_mode = "center"` 下聚焦第 1 列，窗口稳定停在左边缘 x=4 而非居中 329。已按用户裁决修复：`reshuffle_layout_strip` 按"被标记的是不是焦点窗口"分流——焦点窗口走 `placement_offset`（与焦点路径同一规则），非焦点窗口当时保持夹取（**2026-10-04 更新：这条分支已删除**，见「已裁决」里那一条）。**真机验证 10 次往返 0 异常**。
- [条带偏移的写入权收进一个地方](issues/04-strip-offset-single-writer.md) — 用户 2026-10-02 选选项 B。保留偏移独立成 `StripOffset` 组件，唯一写入者 `set_strip_offset`；`Position` 降为呈现值（动画趋近 + 偷看覆盖）。**修掉本会话引入的缺陷**：偷看结束时改读**当前**保留值而非手势起点的快照，于是手势期间的布局变化不再被丢弃。回归测试 `a_layout_change_during_a_peek_survives_the_release`（鉴别力已验证）。1393 通过。这条同时关闭了 03 号票留下的"偏移多写者"遗留。
- [原生全屏改成窗口级事实，不再造临时 Space](issues/07-unify-fullscreen-with-floating.md) — 用户 2026-10-04 裁决做法（图标要保住、列宽只从系统还原的框取数值、退出要动画、全屏中切焦点不响应）。实施前先查清了"空间销毁路径的全屏分支除返回外还做什么"（结论：只做返回，承重的是条带上的 `NativeFullscreenMarker` 门；把门拿掉才会红那批与全屏无关的重排测试）。**已实施**：`NativeFullscreen` 窗口组件取代条带形状；进入=摘出所有条带+打标记；退出在 `Last` 采纳系统还原的矩形再走普通接纳；顶栏按保留的 `DeclaredSpace.observed` 归位；`Column::Fullscreen` 等一并删除，`ColumnKind::Fullscreen` 保留。见 [ADR 0016](../../adr/0016-native-fullscreen-is-a-window-fact.md)。真机观感待现场验收。

## Open

（无。）

## Closed without implementing

- [呈现值由「坐标 + 变换」组合，动画只改变换](issues/05-transform-composition.md) — 用户 2026-10-02 提出后经追问**证伪**，以 `rejected` 结案。它给的两个理由都不成立：① "多来源相加取代优先级择一" 有反例——拖动时窗口必须严格跟随鼠标，与动画相加是错的，今天那条优先级链是**正确行为**；而同类的组合（偷看 + Present）**今天已经通过"条带偏移 → 渲染算目标 → 动画趋近"存在**。② "状态可算、动画不污染状态" 是真实的，但已由 01、04 两票交付。票内保留了推理与可行性约束，以免重复讨论。

## Not yet specified

- Space 交接、退出恢复期间的链暂停如何表达（全屏那条已并入 07 号票）。
