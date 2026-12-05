# 01 — `spool-domain`：全长几何、三态 hover 状态机与光标方向

Status: resolved
Blocked by: none
Requires: none

Type: task

## 目标

把调比分割线的**纯几何与状态模型**落进 `spool-domain`，不动平台绘制与 daemon 串联：

1. 热区铺满整条接缝（`available_length`），跨接缝宽 `max(gap, 8pt)`，居中于接缝。
2. 新增 `SplitDivider` 的三态（Idle / Hover / Dragging）与 hover 状态机
   （0ms 进入、120ms 退出），带 `SplitDividerPresentationSpec` 的视觉比例。
3. 遮挡差集进入 placement（`visible_rects` / `reveals_at`），供 daemon 与平台裁决显形。
4. 核实 `SplitOrientation` ↔ `PointerCursor` 的方向，并写单测锁定。
5. `GLOSSARY.md` 与 `.scratch/split-divider/` 落盘。

## 背景

- `crates/spool-domain/src/overlay.rs:63` 的 `SplitHandlePlacement` 早就有 `available_length`，
  但 `split_handle_placements` 只用了 `handle_thumb_max_length = 64.0` 与
  `handle_thumb_fraction = 0.5` 算出一小段药丸，`available_length` 只供拖动归一化使用。
- `crates/spool-domain/src/presentation/interaction.rs:73-96` 是 `InteractionPresentationSpec`，
  里面的 `handle_thumb_*` 描述的是那块药丸，没有「整条线」与三态的概念。
- `crates/spool-domain/src/slot_drag/occlusion.rs:22` 已有 `visible_rect_difference`，
  Slot Drag Handle 用它算显形差集；分割线需要同一套语义。
- 旧测试 `handles_use_one_visible_pill_per_sibling_boundary` 正向断言了「只有中间 64pt 是热区」，
  这条断言在改成长覆盖后必须反转。

## 修复

- `crates/spool-domain/src/overlay/split_divider.rs`（新文件）：
  `seam_gap`（`2 × container_padding`）、`divider_thickness`（`max(gap, floor)`）、
  `divider_line_thickness`（`min(gap.max(4), 8)`）、`divider_rect`（全长矩形）、
  `SplitDividerState`（Idle/Hover/Dragging + `alpha(spec)` + `is_visible`）、
  `SplitDividerHover`（`pointer_moved` / `advance` / `set_dragging` / `reset`）。
- `crates/spool-domain/src/overlay/mod.rs`：`split_handle_placements` 改用
  `divider_thickness(seam_gap(container_padding), spec.min_hot_thickness)`，`collect` 不再接收
  `max_length` / `length_fraction`；`SplitHandlePlacement` 增加
  `visible_rects(occluders)` 与 `reveals_at(point, occluders)`。
- `crates/spool-domain/src/presentation/interaction.rs`：新增
  `SplitDividerPresentationSpec`（`min_hot_thickness = 8.0`、`min_line_thickness = 4.0`、
  `max_line_thickness = 8.0`、`idle_alpha = 0.0`、`hover_alpha = 0.6`、`dragging_alpha = 0.9`）、
  `SPLIT_DIVIDER_ENTER_DELAY = 0ms`、`SPLIT_DIVIDER_EXIT_DELAY = 120ms`，
  并挂到 `InteractionPresentationSpec.split_divider`。
- 测试搬到 `crates/spool-domain/src/overlay/tests.rs`（`overlay.rs` 已超 500 行上限，
  改成模块目录）。旧药丸测试改名为
  `one_divider_covers_the_whole_seam_between_each_sibling_pair`，账本
  `.scratch/rust-core-rewrite/test-ledger.toml` 的 `overlayplacementtests-1` 同步。
- `scripts/check-workspace` 的公开模块白名单与 `scripts/real-machine-regression` 的
  `PathAreaRule` 从 `src/overlay.rs` 改为 `src/overlay/`。

## 测试范围

```shell
cargo test -p spool-domain
cargo check --workspace
./scripts/check
```

覆盖：

- 单 split（1000×800、默认 6pt padding）：`handle_rect == Rect::new(494.0, 0.0, 12.0, 800.0)`，
  `available_length == 1000.0`，中心点命中。
- 接缝两端（y = 1 / 100 / 400 / 799）都是热区，说明不再是 64pt 药丸。
- 三个子容器（0.25/0.5/0.25）→ 两条全长分割线，x 分别为 244.0 与 744.0。
- 纵向 split：`Rect::new(0.0, 394.0, 1000.0, 12.0)`，`available_length == 800.0`。
- `container_padding = 0`：热区仍有 8pt 下限（`Rect::new(496.0, 0.0, 8.0, 800.0)`）。
- `container_padding = 20`：热区 40pt，但画出来的线仍是 8pt。
- 遮挡：盖住上半段只让下半段可显形；盖满整条热区则 `visible_rects` 为空、
  `reveals_at` 为假。
- 状态机：进入即 Hover（alpha 0.6），离开 119ms 仍 Hover、120ms 回 Idle，
  60ms 内划回取消隐藏，Idle 时离开不产生过渡，Dragging 压过 hover，`reset` 清掉待触发的隐藏。
- 光标：`Horizontal` split → `HorizontalResize`，`Vertical` split → `VerticalResize`。

## 真机验收

本票只改 domain 纯数据与状态机，平台绘制尚未切换（Ticket 02），因此没有可观察的
真机行为变化，不登记真机项。

## 验收

- [x] 热区铺满整条接缝：1000×800、默认 padding 下
  `handle_rect == Rect::new(494.0, 0.0, 12.0, 800.0)`，`available_length == 1000.0`
- [x] 接缝两端（y = 1 / 100 / 400 / 799）全部命中，旧 64pt 药丸断言已删除
- [x] 三个子容器给出两条全长分割线（x = 244.0 与 744.0）
- [x] `container_padding = 0` 时热区仍有 8pt 下限；`container_padding = 20` 时热区 40pt、线宽仍 8pt
- [x] 三态 alpha：Idle 0.0 / Hover 0.6 / Dragging 0.9，且 `presents()` 在 Idle 为假
- [x] 进入 0ms 显形、离开 119ms 仍显形、120ms 回 Idle、60ms 内划回取消隐藏
- [x] 遮挡差集：盖住上半段则下半段可显形；盖满热区则 `visible_rects` 为空且 `reveals_at` 为假
- [x] 光标方向锁定：`Horizontal` → `HorizontalResize`，`Vertical` → `VerticalResize`
- [x] `cargo test -p spool-domain` 405 passed、`cargo check --workspace` 与 `./scripts/check` 全绿
- [x] `GLOSSARY.md` 收录 `Split Divider（调比分割线）` 与 `Split Divider Hot Zone`
- [x] `.scratch/split-divider/` 落盘 spec 与三张票
- [x] 测试账本 `.scratch/rust-core-rewrite/test-ledger.toml` 同步改名测试的身份

## Answer

已实现。`crates/spool-domain/src/overlay/` 成为模块目录：`mod.rs` 保留 placement、命中、
光标与拖动状态，`split_divider.rs` 放全长几何、三态与 hover 状态机，`tests.rs` 放测试。
`split_handle_placements` 的热区由 `max(2 × container_padding, 8pt)` 决定并铺满整条接缝，
旧 64pt 药丸几何与其断言一并删除（账本同步）。
光标方向核实为**正确**，无需修复：`SplitOrientation::Horizontal` 是两列并排、接缝为竖线，
左右拖动对应 `HorizontalResize`（左右缩放），与 #113 的「光标跟拖动轴」一致，
由 `the_cursor_follows_the_drag_axis_not_the_seam_axis` 锁定。
`handle_thumb_*` 暂时保留，因为 `crates/spool-platform/src/underlay/plan.rs` 的
`split_handle_pill_rect` 还在读它们（Ticket 02 负责切换视觉）。
`cargo test -p spool-domain` 405 passed；`cargo check --workspace`、`./scripts/check` 全绿。
