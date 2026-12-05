# 01 — `spool-domain`：顶部外侧居中几何、横向 3×2 常量、0ms 进入延迟

Status: resolved
Blocked by: none
Requires: none

Type: task

## 目标

把 Slot Drag Handle 的**纯几何、常量与显现节奏**落进 `spool-domain`，不动 daemon 的
hover 触发区，也不动平台的绘制：

1. `handle_rect` 从「Slot 右边缘骑缝」改为「Slot 顶边正上方外侧、水平居中」，
   压入 `slot_rect` 的高度为 **0px**。
2. 顶部可用间隙不足 `hit_size` 高度时**高度自适应压缩**，顶边停在 `ceiling_y`，
   绝不向下压入 Slot；间隙为 0 时高度为 0。
3. `hit_size = (36.0, 10.0)`、`dot_count = (3, 2)`、`grip_padding = 3.0`。
4. `SLOT_DRAG_HANDLE_ENTER_DELAY` 改 `Duration::ZERO`，`EXIT_DELAY` 保持 150ms。
5. `.scratch/slot-drag-handle-top-center/` 落盘 spec 与本票、Ticket 02。

## 背景

改动前 `crates/spool-domain/src/slot_drag/placement.rs:137` 的 `handle_rect` 是：

```rust
let width = presentation.hit_size.0;
let height = presentation.hit_size.1;
Rect::new(
    slot_rect.origin.x + slot_rect.size.width - width / 2.0,
    slot_rect.origin.y + presentation.top_inset,
    width,
    height,
)
```

即 20×20 的方块一半挂在 Slot 右边缘外侧、一半压在 Slot 内容上，垂直方向还有
`top_inset = 6pt` 的下移。搬回 Floating Interaction Overlay（ADR-0043 §1）之后这段几何
变成了压在窗口左上角（交通灯附近）的方块。

`source_slot_placement` 原本没有拿到「顶部可用边界」：它只有 `layouts`（每个 NodeId 的
窗口矩形）和 `presentation`。两个调用方
（`crates/spool-domain/src/slot_drag/state.rs` 的 `SlotDragState::begin` 与
`SlotDragState::handle_placement`）手里都有 `screen_bounds`，因此把 `ceiling_y` 显式传进
接缝即可，不需要在 domain 里重新推导 padding 链。

## 修复

- `crates/spool-domain/src/slot_drag/placement.rs`：
  - `handle_rect(slot_rect, ceiling_y, presentation)`：
    `width = hit_width.min(slot_rect.width)`，
    `height = hit_height.min((slot_rect.origin.y - ceiling_y).max(0.0))`，
    `x = slot_rect.origin.x + (slot_rect.width - width) / 2.0`，
    `y = slot_rect.origin.y - height`，`y + height == slot_rect.origin.y`。
  - `source_slot_placement` 增加 `screen_bounds: Rect` 参数，传
    `screen_bounds.origin.y` 作 `ceiling_y`。
  - `SlotDragHandlePlacement::uncovered_rect` 语义收紧为「`handle_rect` 减去
    `slot_rect.origin.y` 以下的像素」；`click_point` 仍是它的中心。
- `crates/spool-domain/src/slot_drag/state.rs`：两处 `source_slot_placement` 调用补
  `screen_bounds`。
- `crates/spool-domain/src/presentation/interaction.rs`：默认值改
  `dot_count: (3, 2)`、`grip_padding: 3.0`、`hit_size: (36.0, 10.0)`
  （`dot_diameter 3.0`、`dot_spacing 4.0`、`corner_radius 4.0`、三态颜色不变）；
  `SLOT_DRAG_HANDLE_ENTER_DELAY = Duration::from_millis(0)`；
  `top_inset` 保留字段并注明「已不参与 placement」。
- `.scratch/slot-drag-handle-top-center/spec.md` 与本目录两张票。

## 测试范围

```shell
cargo fmt --all --check
cargo test -p spool-domain
cargo check --workspace
./scripts/check
```

覆盖（`crates/spool-domain/src/slot_drag/tests/drag_state.rs`）：

- 三叶水平布局、屏幕 900×600：`slot_rect == Rect::new(12.0, 12.0, 284.0, 576.0)`，
  `handle_rect == Rect::new(136.0, 2.0, 36.0, 10.0)`；水平中心与 Slot 中心相等，
  底边正好等于 `slot_rect.origin.y`；Floating 焦点没有把手。
- 0px 压入：`uncovered_rect() == handle_rect`，且与所有平铺窗口都不相交；
  `click_point` 命中把手并启动 Slot Drag；同 x 向下 1pt 不启动。
- 窄间隙：`container_padding` 即顶部间隙、`space_padding` 归零时，间隙 4pt →
  `Rect::new(432.0, 0.0, 36.0, 4.0)`；间隙 10pt → 完整 10pt 高；间隙 0pt → 高度 0
  且 `uncovered_rect()` 为 `None`。
- 上界跟随 Space：整个 `screen_bounds` 下移 100pt 后把手同样下移，
  `Rect::new(432.0, 100.0, 36.0, 4.0)`。
- 窄 Slot 钳位：40pt 宽的屏幕里 `handle_rect.size.width == slot_rect.size.width`，
  仍然居中、底边仍贴 Slot 顶边。
- 常量：`dot_count == (3, 2)`、`hit_size == (36.0, 10.0)`、`grip_padding == 3.0`、
  `ENTER == Duration::ZERO`、`EXIT == 150ms`、点阵不越出 hit rect。

## 真机验收

本票只改 domain 纯数据与单测，daemon 的 hover 触发区与平台绘制都没切换，
因此没有可观察的真机行为变化，不登记真机项。真机核查见 Ticket 02。

## 验收

- [x] `handle_rect` 位于 `slot_rect` 顶部正上方外侧并水平居中，压入 `slot_rect` 0px
- [x] 窄间隙退化单测通过（4pt / 10pt / 0pt 三档）
- [x] `dot_count = (3, 2)`、`hit_size = (36, 10)`、`ENTER_DELAY = 0ms`、`EXIT_DELAY = 150ms`
- [x] `.scratch/slot-drag-handle-top-center/` 落盘 spec 与两张票
- [x] `cargo fmt --all --check`、`cargo test -p spool-domain`、`cargo check --workspace`、`./scripts/check` 全绿

## Answer

`handle_rect` 已改为顶部外侧居中：宽度取 `min(hit_width, slot_width)` 并居中，
高度取 `min(hit_height, 可用顶部间隙)`，底边恒等于 `slot_rect.origin.y`，
所以压入 Slot 的高度恒为 0。`ceiling_y` 由 `source_slot_placement` 的新参数
`screen_bounds` 提供，两个调用方都原样传自己的 `screen_bounds`，
daemon 与平台的调用点无需改动（`cargo check --workspace` 通过即可证明）。
`uncovered_rect` 从「超出右边缘的那一条」改为「`handle_rect` 裁到 Slot 顶边以上」，
`click_point` 语义不变，因此 `crates/spool-daemon` 里读 `click_point()` 的测试
（`tests/drag_4.rs`、`tests/drag_5.rs`）不需要改。
`top_inset` 保留但不再参与几何，平台侧的清理与渲染核查交给 Ticket 02。
`cargo test -p spool-domain` 408 passed；`cargo check --workspace`、
`./scripts/check` 全绿。
