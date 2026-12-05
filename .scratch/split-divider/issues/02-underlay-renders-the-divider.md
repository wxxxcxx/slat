# 02 — `spool-platform` Underlay：画全长分割线，接上三态

Status: ready-for-agent
Blocked by: 01
Requires: none

Type: task

## 目标

把 Underlay 面板里那块「药丸」换成一条贯通整条接缝的细线，并让线的透明度跟着
`SplitDividerState` 的 Idle / Hover / Dragging 三态走：

- Idle：完全不画（`alpha = 0.0`）。
- Hover：半透明细线（`alpha = 0.6`）。
- Dragging：高亮细线（`alpha = 0.9`），配合现有 `splitResize` 容器高亮。

## 背景

Ticket 01 已经把 domain 侧的全长几何与三态做完了：

- `crates/spool-domain/src/overlay/mod.rs` 的 `split_handle_placements`
  现在返回铺满接缝的 `handle_rect`（宽 `max(2 × container_padding, 8pt)`）。
- `crates/spool-domain/src/overlay/split_divider.rs` 的 `divider_line_thickness` 给出
  该画多粗（`min(gap.max(4), 8)`）。
- `crates/spool-domain/src/presentation/interaction.rs` 的 `SplitDividerPresentationSpec`
  给出颜色与三态 alpha。

平台侧还没跟上：`crates/spool-platform/src/underlay/plan.rs` 的 `split_handle_pill_rect`
仍按 `InteractionPresentationSpec::handle_thumb_*`（厚 8pt、最多长 64pt、取一半）构造药丸图层，
而且 `handle_thumb_alpha` 是常量 0.6，没有 Idle 与 Dragging。

## 修复

- `crates/spool-platform/src/underlay/plan.rs`：删掉 `split_handle_pill_rect` 与它对
  `handle_thumb_thickness` / `handle_thumb_max_length` / `handle_thumb_fraction` 的读取，
  改用 placement 的 `handle_rect`（横跨向按 `divider_line_thickness` 收窄）；
  图层 alpha 改读传入的三态。
- Underlay 的图层结构：每条分割线一个 `CALayer`，`corner_radius` 取线宽的一半（圆头），
  颜色取 `SplitDividerPresentationSpec.color`。
- 输入形状（`SLSSetWindowEventShape`）继续用 placement 的 `handle_rect` 静态并集，
  不因「线更细」而缩小——热区仍要整条可达。
- Idle 时不要为了省性能而 `orderOut` 图层：保留图层、alpha 置 0，避免 Space 切换时的
  重建抖动（ADR-0028）。

## 测试范围

```shell
cargo test -p spool-platform
cargo check --workspace
```

覆盖：

- 一条纵向分割线的图层 frame 覆盖整条接缝（高度等于 `handle_rect` 高度），
  粗细等于 `divider_line_thickness`。
- 三态各自的 alpha 与 `SplitDividerPresentationSpec` 一致；Idle 时 alpha 为 0 且图层仍在。
- 输入形状矩形等于 placement 的 `handle_rect` 并集（不因线细而缩小）。
- 一个 Space 有两条分割线时生成两个图层，位置分别对应两条边界。

## 真机验收

1. 两列窗口之间默认看不到任何线条；鼠标移到接缝任意位置，线条在下一帧出现。 `待人工验收`
2. 线条是细的（8pt 以内），长度贯通整条接缝，两端不超出接缝。 `待人工验收`
3. 按住拖动时线条更亮，并伴随 `splitResize` 容器高亮；松手后按 hover 与否回到半透明或消失。 `待人工验收`
4. 用浮窗压住接缝下半段，鼠标放在上半段时线条仍显形；压满整条接缝时线条不显形，
   点击落到浮窗上。 `待人工验收`
