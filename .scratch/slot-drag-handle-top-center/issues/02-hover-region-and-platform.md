# 02 — `spool-daemon` 显形触发区 + `spool-platform` 横向 grip 渲染 + 全量门禁

Status: resolved
Blocked by: 01
Requires: none

Type: task

## 目标

接上 Ticket 01 的几何，让「显形」与「可点」彻底分开：

1. **显形触发区改为 `slot_rect ∪ visible_rects`**。指针进入被聚焦 Slot 的窗口矩形、
   或进入把手自身未被遮挡的像素，**0ms 立即显形**；两者都离开后 150ms 隐藏。
   `visible_rects` 为空（把手被完全盖住）时不显形。
2. **点击热区不变**：Overlay 的 input shape 与 `accepts_drag_at` 仍然只覆盖
   `placement.visible_rects`（把手的可见像素），绝不覆盖 `slot_rect`——
   窗口内容照常收点击。
3. **核查 `spool-platform` 的 3×2 横向渲染**：`crates/spool-platform/src/slot_grip.rs`
   的 `dot_centers` 按 `dot_count = (3, 2)` 与 `hit_size = (36, 10)` 算出三列两行，
   `crates/spool-platform/src/overlay/window.rs` 的 `place_slot_handle` 把整层放到
   `placement.handle_rect`；确认渲染位置、圆角、三态颜色在真机上正确。
4. 跑全量门禁并登记真机项。

## 背景

Ticket 01（已合入本分支）把几何改成「Slot 顶边正上方外侧居中」：

- `crates/spool-domain/src/slot_drag/placement.rs` 的 `handle_rect(slot_rect, ceiling_y,
  presentation)`：`y + height == slot_rect.origin.y`，压入 Slot 内容 0px；
  窄间隙压缩高度到 `(slot_rect.origin.y - ceiling_y).max(0.0)`。
- `hit_size = (36.0, 10.0)`、`dot_count = (3, 2)`、`grip_padding = 3.0`、
  `SLOT_DRAG_HANDLE_ENTER_DELAY = 0ms`、`EXIT = 150ms`。

于是把手整条都落在 `slot_rect` **外面**。这带来一个必须解决的副作用：
`crates/spool-daemon/src/engine_host/interaction/drag.rs:61` 与
`crates/spool-daemon/src/engine_host/interaction/drag.rs:322` 分别是

```rust
if !handle.handle_rect.contains(point) { return None; }
```

和 `self.slot_handle_presenter.accepts_drag_at(point)`，两者都只认
`handle_rect` / `visible_rects`。指针必须精确落在 36×10 的细条上才能显形——而
`crates/spool-daemon/src/engine_host/hover/slot.rs` 的 `SlotHandleHover::pointer_moved`
判断的也是 `contains(point)`，即只在 `visible_rects` 里算「inside」。
细条之外的窗口内容区域不触发显形，控件会显得「藏起来了」。

这不是 bug 而是设计缺口：把手的显形区应当是**用户认为相关的整个区域**（窗口自身），
而可点区域必须是**把手自身**。两者分离后：

- 用户在窗口里工作时，把手自然出现（不遮挡任何内容，因为它在窗口上方的间隙里）。
- 用户想拖窗口时，仍然必须瞄准细条——误触窗口内容不会开始 Slot Drag。
- 被浮动窗口盖住的把手像素既不画也不吃点击，这是 ADR-0043 §2 已有的差集语义。

## 修复

- `crates/spool-daemon/src/engine_host/hover/slot.rs`：
  - `SlotHandleHover` 增加 `reveal_rects: Vec<Rect>`（显形区）与
    `hit_rects: Vec<Rect>`（可点区，即 `visible_rects`）的区分，或者更小的改动：
    增加 `reveal_contains(point)`，判断「`visible_rects` 中任一矩形包含指针」
    **或**「`slot_rect` 包含指针且 `visible_rects` 非空」；
    `pointer_moved` 用 `reveal_contains`，`contains` 保持只认 `visible_rects`。
  - `presents()` 的语义不变（machine 显现 **且** 至少一像素可达），
    因此「窗口内容里显形但把手被邻居完全盖住」仍然是隐藏。
- `crates/spool-daemon/src/engine_host/hover/present.rs`：`accepts_drag_at` 保持
  `presents() && contains(point)`；`refresh` 里 `pointer_inside` 的判据同步换成
  `reveal_contains`，否则刷新会立刻把刚显形的状态判成「指针在外」。
- `crates/spool-platform/src/slot_grip.rs`：只核查，不改几何计算。已核对
  `dot_centers` 在 `(3, 2)` / `(36, 10)` 下给出 x = 14/18/22、y = 4/8（左上原点），
  3pt 点在 10pt 高内不越界；列方向仍满足 `grip_padding = 3.0`，行方向只剩 1.5pt 余量。
- `crates/spool-daemon/src/engine_host/hover/tests.rs`：补一条「窗口内容里立即显形、
  细条外不 arm」的用例。

## 测试范围

```shell
cargo test -p spool-daemon
cargo test -p spool-domain
cargo test -p spool-platform
cargo check --workspace
cargo fmt --all --check
./scripts/check
./scripts/test-fast
./scripts/test-contract
./scripts/test-e2e
```

覆盖：

- 指针落在 `slot_rect` 内、远离把手：`presents()` 为真（0ms 立即），
  `accepts_drag_at` 为假（不 arm）。
- 指针落在把手细条上：`presents()` 为真，`accepts_drag_at` 为真（arm）。
- 把手的 `visible_rects` 为空时，指针落在 `slot_rect` 里仍 `presents()` 为假。
- 指针从 `slot_rect` 移到屏幕空白（不在任何 Slot 内、不在把手内）：150ms 后隐藏。
- 窄间隙退化下（高度 4pt）细条仍可点，窗口内容仍不可 arm。

## 真机验收

本票改了显形触发区与平台渲染，属于真机可观察的行为变化，登记：

- `RM-INPUT-001`（Slot Drag Handle 按下与拖动）：**待人工验收**——把手现在位于窗口
  顶边上方，合成拖动需先移指针到顶部间隙。
- `RM-INPUT-002`（显现后才可点）：**待人工验收**——0ms 进入延迟意味着
  `SLOT_DRAG_HANDLE_ENTER_DELAY` 那次 dwell 已无意义，探针里的 dwell 可以保留（0ms 是幂等的）。
- 新增用例（若 runner 支持）：窗口内容内部移动 → 顶部细条出现；点击窗口内容
  → 不开始 Slot Drag。

## 验收

- [x] 显形触发区 = `slot_rect ∪ visible_rects`，`visible_rects` 为空时不显形
      （`crates/spool-daemon/src/engine_host/hover/slot.rs` 的 `reveal_contains`；
      测试 `engine_host::tests::hover_2::slot_content_reveals_the_handle_while_every_click_stays_with_the_window`、
      `engine_host::hover::tests::a_fully_covered_handle_reveals_nothing_even_from_the_slot_content`）
- [x] 点击热区仍只覆盖 `visible_rects`，指针在 `slot_rect` 内不 arm
      （`SlotHandlePresenter::accepts_drag_at` 仍走 `SlotHandleHover::contains`；
      Overlay input shape 仍只装 `placement.visible_rects`；
      测试 `engine_host::tests::hover_2::a_floating_window_over_the_bar_keeps_its_pixels_undrawn_and_unclickable`
      与 `spool-platform` 的 `overlay::tests::the_overlay_installs_a_shape_only_through_the_slot_handle_path`
      新增的「生产代码不得出现 `slot_rect`」结构性断言）
- [x] `slot_grip` 在 `(3, 2)` / `(36, 10)` 下渲染为三列两行、不越界
      （`crates/spool-platform/src/slot_grip.rs::dot_grid_is_centered_and_spaced_by_the_spec`
      现在直接断言 x = 14/18/22、y = 3/7，并断言每个点的圆盘都在 hit rect 内）
- [x] `cargo test --workspace`、`cargo fmt --all --check`、`./scripts/check` 全绿
- [x] `swift test --package-path .`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build` 全绿
      （日志 `/tmp/142-t02-verify.log`）
- [ ] 真机项登记为**待人工验收**（不勾选，见下节）

## Answer

显形区与可点区在 `crates/spool-daemon/src/engine_host/hover/slot.rs` 里彻底分开：

- `SlotHandleHover` 新增 `slot_rect: Option<Rect>`（由 `observe_placement` 从
  `placement.slot_rect` 取，`clear_context` 清掉），新增模块级纯函数
  `reveal_contains(point, slot_rect, visible_rects)`：`visible_rects` 为空直接 `false`，
  否则「命中任一可见像素 **或** 落在 `slot_rect` 内」。
- `pointer_moved` 改判 `reveal_contains`，`contains` 保持只认 `visible_rects`，
  `SlotHandlePresenter::accepts_drag_at`（`presents() && contains`）与 Overlay 的
  input shape 都因此仍只覆盖把手可见像素，窗口内容照常收点击。
- `present.rs` 的 `refresh` 里 `pointer_inside` 同步换成 `reveal_contains(point,
  Some(placement.slot_rect), &rects)`，否则一次刷新会把刚显形的状态判成「指针在外」。
- `presents()` 语义与空差集短路都没动：把手被完全盖住时 `adopt_region` 走
  `machine.reset()`，即使指针在 Slot 里也不显形。

遮挡不变量：`visible_rects` 始终由 `handle_rect` 减去遮挡窗口算出，而顶部外侧居中的
`handle_rect` 整条落在 `slot_rect` 外面，所以目标窗口自身绝不会出现在遮挡清单里——
不需要额外过滤，`reveal_contains` 的 `slot_rect` 那半边也只是「判断指针位置」，不参与
遮挡计算。

`crates/spool-platform` 只做核查与清理，几何计算未改：

- `dot_centers` 在 `dot_count = (3, 2)` / `hit_size = (36, 10)` 下给出三列 x = 14/18/22、
  两行 y = 3/7（左上原点）。上一版注释写 y 4/8 是错的（`(10 - (3 + 4)) / 2 + 1.5 = 3.0`），
  本次连同注释一起改正，并在测试里直接断言这两组具体数值，另加「每个点的圆盘都在
  hit rect 内」的越界断言。
- `top_inset` 已从 `SlotDragHandlePresentationSpec` 删除（字段、`Default` 初始化、
  `crates/spool-domain/src/presentation/tests.rs` 的断言、ADR-0043 的表述一并更新）。
  全仓只剩 `standin_controls` 的同名字段，属于替身控制簇，与本把手无关。
- `overlay/window.rs` 的 `input_shape_rects` / `present_slot_handle` 未改：hidden 时装
  空形状、revealed 时装 `placement.visible_rects`，符合本票「绝不扩大到 `slot_rect`」。
  为了让这条不变量不只靠人读，`crates/spool-platform/src/overlay/tests.rs` 的
  `the_overlay_installs_a_shape_only_through_the_slot_handle_path` 新增一条结构性断言：
  Overlay 的生产代码（`affinity.rs` / `facts.rs` / `feedback.rs` / `panel.rs` /
  `surface.rs` / `window.rs` 去掉 `#[cfg(test)]` 之后的部分）不得出现 `slot_rect`
  字样——显形区是 daemon 侧的判断，平台层一旦知道 `slot_rect` 就有可能把它装进
  input shape，从而吃掉窗口的点击。

单测：

- `crates/spool-daemon/src/engine_host/hover/tests.rs` 新增 4 条（`slot_rect` 命名
  `slot_content`）：

  - `the_slot_content_reveals_the_handle_but_never_arms_it`
  - `moving_from_the_slot_content_onto_the_bar_keeps_the_reveal_and_arms_it`
  - `a_fully_covered_handle_reveals_nothing_even_from_the_slot_content`
  - `leaving_the_slot_and_the_bar_hides_after_the_exit_delay`

- `crates/spool-daemon/src/engine_host/tests/hover_2.rs` 新增 4 条集成用例：

  - `slot_content_reveals_the_handle_while_every_click_stays_with_the_window`
  - `moving_from_the_slot_content_onto_the_bar_keeps_the_handle_revealed_and_arms_it`
  - `a_floating_window_over_the_bar_keeps_its_pixels_undrawn_and_unclickable`
  - `leaving_both_the_slot_and_the_bar_hides_after_the_exit_delay`

全是新增测试，没有删除或改名，`test-ledger.toml` 无需更新。
