# 04 — Interaction：把手、Slot Drag、Stand-in 使用正确矩形

Status: resolved
Blocked by: 02
Requires: none

Type: task

## 目标

所有指针交互改用新几何：分割把手以相邻容器矩形的公共边为中心；Slot Drag、
Stand-in 与截图命中使用窗口可用区域。

## 背景

- 分割把手中心 = 左窗右缘 + `gap / 2`，比例分母 = `parent − gap`：
  `crates/spool-domain/src/overlay.rs:74-172`；平台侧把 `gap_rect` 直接当窗口 frame：
  `crates/spool-platform/src/system_interaction.rs:312-313`。
- Slot Drag 目标矩形来自 `compute_layout` 的叶矩形或 `memory.interaction_rect`：
  `crates/spool-domain/src/slot_drag.rs:71-86, 133-137`。
- Stand-in 命中同样读 `interaction_rect`：`crates/spool-daemon/src/engine_host/standin_space.rs:502`。
- `adjust_ratio` 用 `parent_rect` 与 `min_size / total_dimension`：
  `crates/spool-domain/src/tree.rs:730-780`。

## 修复

- `split_handle_placements` 改用 `container_padding`：
  - 把手中心 = 相邻子容器矩形的公共边（等价于 `左可用区域右缘 + containerPadding`）；
  - `SplitHandlePlacement.gap_rect` 改名 `handle_rect`（或保留字段但不再表示 gap，
    推荐改名，平台侧同步）；
  - `parent_rect` = split 的容器矩形；
  - `available_length` = 父容器矩形的主轴长度（密铺后子容器之和等于父容器）。
- `SplitHandleDrag` 的 delta 换算使用新的 `available_length`。
- `adjust_ratio`：比例分母仍用 `parent_rect` 主轴长度；`minContainerSize` 暂按容器矩形
  约束，保持现有 clamp 公式，并在 spec 记录窗口可比 min 小 `2 × containerPadding`。
- Slot Drag / Stand-in / 截图：确认使用窗口可用区域（02 已让 `compute_layout` 叶矩形 =
  可用区域，`interaction_rect` 也来自写入 frame），补断言即可。
- 更新 daemon 诊断字段 `handle_rects` 的命名与含义（若改名）。

## 测试范围

```shell
cargo test -p spool-domain
cargo test -p spool-daemon
cargo test -p spool-platform
```

覆盖：

- `containerPadding = 0 / 6`、水平 / 垂直、两子 / 三子 split 的把手中心与药丸条尺寸。
- 拖动 100pt 后窗口尺寸变化与旧实现一致；ratio 数值按新分母计算。
- Slot Drag 目标命中在窗口可用区域内；窗口之间 `2 × containerPadding` 的缝不命中。
- Stand-in `interaction_rect` 等于替身代理的可用矩形。
- 分割把手在 `containerPadding = 0` 时覆盖接缝两侧各半个药丸条，仍可拖动。

## 真机验收

1. 默认配置下药丸条位置与迁移前一致，hover 光标正常。 `待人工验收`
2. 拖动分割把手时窗口像素响应与旧实现一致，无空洞或错位。 `待人工验收`
3. Slot Drag 的落点在两窗口之间的 padding 带上不误判为某个槽位。 `待人工验收`

## Answer

已实现。分割把手改用 `compute_container_layout`：中心 = 相邻容器矩形公共边，
`parent_rect` = 父容器矩形，`available_length` = 父容器主轴长度；`gap_rect` 重命名为
`handle_rect`。Slot Drag / Stand-in 继续使用写入 frame（现为可用区域），语义不变。
`cargo test -p spool-domain` 192 passed，`cargo test -p spool-daemon` 269 passed，
`cargo test -p spool-platform` 73 + 16 passed。真机项保持 `待人工验收`。
