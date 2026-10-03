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

- [目标桌面布局的 Render / Diff / Present / Write 四层拆分](issues/01-target-layout-projection.md) — 用户 2026-10-02 裁决十项：目标布局成为聚合值 `DesktopLayout`；Render 纯函数全部按值传入；Diff 在目标变化时算一次；非声明式输入统一归「输入状态」；Present 可打断且保速度、目标变化当帧起步、改为临界阻尼弹簧且 `animation_speed` 当 ω；Write 独立成只写原生的模块（准入与记账留在效果层）；一次切换并一并迁移 6 个写入点。**模块命名采用既有流水线阶段名 Render / Diff / Present / Write，弃用"投影"**（该词在仓库已有 312 处、五种含义）。**已实现、验收并推送**（`5b15d2a`、`a09ed2f`）；裁决 9 当初只完成 4/6，缺口转 02 号票。
- [pending 几何的累加基准不再借用 DesiredWindowFrame](issues/02-pending-geometry-base.md) — 01 号票裁决 4 的缺口，分两步关闭：① 浮动意图的种子改从窗口自身的逻辑几何取（原先从 `DesiredWindowFrame` 取，而该字段可能存着排队未提交的几何，会给出满高帧并把后续移动钳成空操作）；② 用户 2026-10-02 选择选项 1，让脚本 `SetFrame` 陈述浮动意图，从而摘掉适配器对 `DesiredWindowFrame` 的写入。**裁决 4 完成**：该字段的生产写入者只剩派生目标与采纳的观测。**行为变更**：脚本把浮动窗口设到屏幕外时，帧现在会被夹回可用视口。
- [已聚焦窗口的曝光重设条带偏移，压掉位置模式](issues/03-exposure-overrides-position-mode.md) — 真机验收浮动路径时发现的**既有**缺陷（非本轮引入）：`position_mode = "center"` 下聚焦第 1 列，窗口稳定停在左边缘 x=4 而非居中 329。已按用户裁决修复：`reshuffle_layout_strip` 按"被标记的是不是焦点窗口"分流——焦点窗口走 `placement_offset`（与焦点路径同一规则），非焦点窗口保持夹取。**真机验证 10 次往返 0 异常**。
- [条带偏移的写入权收进一个地方](issues/04-strip-offset-single-writer.md) — 用户 2026-10-02 选选项 B。保留偏移独立成 `StripOffset` 组件，唯一写入者 `set_strip_offset`；`Position` 降为呈现值（动画趋近 + 偷看覆盖）。**修掉本会话引入的缺陷**：偷看结束时改读**当前**保留值而非手势起点的快照，于是手势期间的布局变化不再被丢弃。回归测试 `a_layout_change_during_a_peek_survives_the_release`（鉴别力已验证）。1393 通过。这条同时关闭了 03 号票留下的"偏移多写者"遗留。

## Open

- [呈现值由「坐标 + 变换」组合，动画只改变换](issues/05-transform-composition.md) — 用户 2026-10-02 提出的方向（React / 动画库做法），待评估。分析结论：**可行，但收益比"减少很多问题"窄，且用户的质疑改变了推荐做法**。它不减少字段或概念，也不解决"两个写者争一个保留值"（那类是状态归属问题，04 号票已解决）；具体收益是**多个运动来源共存时可以相加而不是按优先级择一**（今天 `commit_window_frames` 有一条优先级链），并**结构上排除** 04 号票那个偷看缺陷。**用户指出重定目标需要旧目标**（`T₂ = T₁ + C₁ − C₂`）：不缺状态，但把幂等赋值变成"必须恰好执行一次"的吸收步骤——与本会话刚修的偷看缺陷同类。因此推荐改为：**Present（帧动画）保持绝对基准（它持有会变的目标），只把不持有目标的叠加型来源（偷看、拖动）做成 delta 层**，三个收益同时成立而隐患不存在。

## Not yet specified

- 浮动窗口的目标几何是否并入同一张目标布局，还是走它自己的 `FloatingGeometry` 投影（`floating_geometry.rs`）。
- 原生全屏、Space 交接、退出恢复期间的投影暂停如何在同一接口下表达。
- 脚本/Lua 的布局操作是否经由此投影复核。
- `Position`（呈现值）仍由两条路径写：动画趋近保留值，偷看在手势期间覆盖它。两者语义正交，未收成一个系统。
- 01 号票真机验收记录的 −608 偶发：受控复现 0/30，证据指向条带偏移域；03 号票查明该域的曝光路径确有真实缺陷，两者是否同源未验。
