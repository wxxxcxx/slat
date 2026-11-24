# 04: 拖动轮廓与最大化边框迁入 T 层

Status: needs-info
Blocked by: 02 — 每 Space 一个 Floating 全屏 overlay，迁移 Slot Drag Handle；外部前置 EXT（`.scratch/backdrop-states/issues/02–04` 合入集成分支）；以及 spec §9 的 Q1/Q2 owner 答复
Requires: none

**需要构建：** 拖动源/目标/悬停轮廓与最大化边框不再各自占用 `Floating` 窗口，而是作为纯绘制 layer 画在所属 Space 的 T 层 overlay 上。它们的位置、颜色、宽度与圆角与今天/backdrop-states 一致；它们永远不进入 input shape，因此点击轮廓或最大化边框仍然穿透到下面的窗口。

- [ ] Q1/Q2 已答复，实现按选定方案把 `Floating` 面送入 T overlay；同一状态不会同时在 B 层和 T 层出现两份绘制。
- [ ] 拖动源、目标与悬停轮廓作为 `CALayer` 出现在所属 Space 的 overlay 中，矩形、颜色、边框宽度、alpha 与圆角来自 `spool-domain::presentation` 的现有 spec，不新造视觉常量。
- [ ] 最大化边框作为 `CALayer` 出现在 T overlay 中，贴在窗口实际 frame / `visible_frame` 边缘，圆角与边框宽度沿用 backdrop-states 的 `maximized` 规格；它不进入 input shape。
- [ ] 拖动开始、目标变化、悬停、取消与最大化进出只增删/更新 layer；不创建或销毁这些状态的 `NSWindow`，取消后没有残留 layer。
- [ ] 纯绘制层不改变 shape：轮廓或最大化边框覆盖的区域点击仍落到下面的 app；shape 仍只由可交互把手决定。
- [ ] Space 隔离：轮廓与边框只画在所属 Space 的 overlay 上；切换 Space 由 macOS 隐藏/显示，不在另一 Space 留下残影；退休时一并移除。
- [ ] 若 Q1 决定把拖动状态保留在 `BelowNormal` 的 B 层，本票范围缩小为只迁移最大化边框，并在 `## Answer` 明确记录拖动轮廓仍由 backdrop-states 的 B 层承担；不得为了满足本票而把同一轮廓画两次。
- [ ] 诊断的 layer 计数包含这些纯绘制层，并能区分「可交互 layer」与「纯绘制 layer」；probe 不把它们误判为 shape 的一部分。
- [ ] backdrop-states 已退役的 `SlotDragFeedbackWindow` 不被重新引入；04 票不产生第二个拖动反馈实现。

**测试范围：** `cargo test -p spool-domain`（backdrop state/presentation）；`cargo test -p spool-daemon`（`BackdropPresenting` 调用与状态优先级）；`cargo test -p spool-platform`（layer 属性与 shape 不变）；`./scripts/check`。

**不做什么：** 不改焦点底板（B 层）；不合并 `splitResize` 的 B 层面；不改任何状态的颜色、宽度、圆角、优先级或几何算法；不做动画；不把纯绘制层放进 input shape。
