# Overlay Reveal：合并 Slot Drag Handle 与 Split Divider 显现裁决（Deepening）

> **Status:** ready-for-agent
> **来源：** Item 147（`/w-improve-codebase-architecture` 候选 1，owner 经两轮 `/w-grilling` 锁定 Q1–Q9 全部决策）
> **前置阅读：** `GLOSSARY.md`、`docs/adr/0043-slot-drag-handle-returns-to-overlay-with-hover-grip.md`、`docs/adr/0045-split-divider-moves-to-overlay-with-visible-shape.md`

## 问题陈述

当前 daemon 侧的 Interaction Overlay 成员显现裁决拆在两套并行、彼此独立的浅模块里（`SlotHandlePresenter` + `SplitDividerPresenter`）：
1. **重复状态与重复读栈**：两边各自维护状态机、窗口栈遮挡缓存、dirty 标记与 unreadable episode 状态；同一帧或同一布局变化下常重复调用 `window_hit_test_order` 与 `pointer_location`。
2. **成对调用泄漏到调用方**：`mark_diff_dirty`、`clear_context` / `reset`、`advance_*` 散落在 `presentation.rs`、`reconcile/tick.rs`、`layout.rs`、`interaction/{mod,drag,split}.rs`、`standins/floating.rs` 等 9 个非测试文件中成对出现，稍有遗漏就会出现单边失效。
3. **三处已核实的行为不对称与丢弃边界**：
   - `slot_drag` 活动期间 Slot 冻结但 Split Divider 仍被 judge（而 Split 拖动时两侧均冻结）；
   - `standins/floating.rs` 的 tiling-off 分支只清 Slot 不清 Divider，`cancel_slot_drag` 不清 presenter 而 `cancel_split_handle_drag` 会 `reset()`；
   - `advance` 判定翻面隐藏时若当前 `placement` 为空会直接 `return`，不下发隐藏。
4. **术语与死代码漂移**：`SPLIT_DIVIDER_ENTER_DELAY` 生产零引用；`GLOSSARY.md` 只有单边 `Slot Handle Presenter` 且 `Slot Drag Handle` 留有过期「聚焦 Slot」口径与不存在的 `Visible Difference` 引用；ADR-0043 §5 正文仍留过期 `≈80ms`。

## 设计决策（Q1–Q9 全部定稿）

1. **Seam 位置（Q1）**：新建纯进程内深模块 `OverlayReveal`（`crates/spool-daemon/src/engine_host/overlay_reveal/mod.rs`），接收读取接口 `HandleFrameReading`、注入时钟 `Instant`、当前 Space、placements 与手势冻结状态，**不持有 `InteractionOverlay` adapter**，返回结构化的声明式结果由 `EngineHost` 下发。**零平台层改动**：`input_shape` 并集继续唯一留在 `spool-platform/src/overlay/window.rs` 的 `OverlayWindow::install_input_shape`（ADR-0045 §2 契约原样保留）。
2. **成员建模（Q2）**：显式建模 Slot Drag Handle 与 Split Divider 两类具体成员，内部共享遮挡快照、dirty 生命周期与纯计时显现机制，不引入泛化 `dyn OverlayMember` 插件注册表。
3. **领域命名与校准（Q3 + Q9）**：在 `GLOSSARY.md` 中用 **Overlay Reveal** 取代单边旧词条 `Slot Handle Presenter`，补齐 **Visible Difference** 词条，校准 `Slot Drag Handle` 为「指针悬停的平铺 Slot」，校准 ADR-0043 §5 过期 `≈80ms` 为 `0ms`。
4. **状态机与延迟常量（Q6）**：保留现有体感——入延迟均为 `0ms`，出延迟 Slot `150ms`（`SLOT_DRAG_HANDLE_EXIT_DELAY`）、Divider `120ms`（`SPLIT_DIVIDER_EXIT_DELAY`）；删除零引用死常量 `SPLIT_DIVIDER_ENTER_DELAY`。模块内部收拢为共用退出滞后计时原语（Divider 另持 `Dragging` 覆盖态），**保持 Slot 与 Divider 两类成员的显现裁决互不覆盖**（满足 ADR-0045 约束）。
5. **共享遮挡快照与诊断（Q7）**：`OverlayReveal` 内部仅维护一份共享窗口栈遮挡快照（一次 `window_hit_test_order` 同时派生 `normal_occluders` 与 `drag_occluders`）、一个 `stack_dirty` 标记与一套一次性 `unreadable` episode 诊断（`"overlay reveal visibility unreadable"`）。
6. **收正三处不对称与隐藏边界（Q8）**：
   - 任一拖拽手势（`slot_drag` 或 `split_handle_drag`）期间，非拖拽成员的 hover 统一冻结；
   - 所有上下文清理入口（Space 切换、tiling 关闭、`standins/floating.rs`、`cancel_slot_drag`、`cancel_split_handle_drag`）统一调用 `overlay_reveal.reset_context()`（保留 Slot 的 `pointer_blocked` 不变量与共享 `stack_dirty` 语义）；
   - 翻面隐藏时即便当时无法取到新 placement，仍显式返回隐藏/清空信号，交由 `EngineHost` 下发，不静默丢弃。
7. **测试策略：替换而非叠加（Q4）**：穿过 `OverlayReveal` 公开接口编写完整确定性测试后，删除旧 `hover/tests.rs`（15 个）与 `hover/divider_tests.rs`（8 个）内部浅单测，并在 `.scratch/rust-core-rewrite/test-ledger.toml` 登记替代证据（不改护栏基线）。全部 22 个既有 `engine_host/tests/hover/*` 外部行为测试与平台 `overlay/tests.rs` 保留并通过。
8. **实施排期（Q5）**：本文档与术语校准先合入 `main`；代码实现排在 Item #145（动画两段写）与 Item #137（死条目驱逐）全部合入 `main` 之后，按票 01 → 票 02 顺序从最新 `main` 动工。

## 非目标

- 不修改 `crates/spool-platform`（不触碰 `OverlayWindow::install_input_shape` 及其源码结构断言）。
- 不改变两类控件的视觉样式、热区尺寸、指针归属规则（`hovered_tiled_window`）或退出防抖时长（150ms / 120ms）。
- 不涉及替身控件的 `Hover Reveal`。

## 拆票

- `issues/01-overlay-reveal-deep-module.md`：`OverlayReveal` 深模块 + 共享遮挡快照 + 共用退出滞后计时 + 接口级确定性测试 + 清理死常量 `SPLIT_DIVIDER_ENTER_DELAY`。
- `issues/02-wire-engine-host-and-retire-shallow-presenters.md`：`EngineHost` 全接线 + Q8 三处不对称收正 + 退役旧浅 presenter/23 个碎单测并登记 `test-ledger.toml`。
