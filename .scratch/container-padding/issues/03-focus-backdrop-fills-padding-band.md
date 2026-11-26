# 03 — Presentation：气泡底板填满 padding 带

Status: resolved
Blocked by: 02
Requires: none

Type: task

## 目标

Focus Backdrop 不再用独立的 `backdropSpread` 外扩，而是直接等于聚焦叶容器的容器矩形，
即窗口可用区域外扩 `containerPadding` 的那圈 padding 带。

## 背景

现在底板 = 窗口矩形四边外扩 `backdropSpread`（默认 `gap / 2`）：
`crates/spool-domain/src/focus.rs:148-160`。`backdropSpread` 在
`crates/spool-config/src/parse.rs:20` 由 `gap / 2` 派生。默认 6 与新的
`containerPadding = 6` 数值相同，因此视觉应保持不变。

## 修复

- `FocusBackdropPlacement::for_tree`：
  - `window_rect`（原 `container_rect` 字段）= 叶的可用区域；
  - `bubble_rect` = 同一叶的容器矩形（`compute_container_layout`）；
  - `corner_radius = window_corner_radius + container_padding`。
- 删除对 `config.backdrop_spread` 的读取（字段已在 01 删除）。
- `crates/spool-platform/src/focus_backdrop.rs` 继续只消费 `bubble_rect`，无需改 AppKit 适配。
- 更新 spec/GLOSSARY 中 `backdropSpread` 的说法（见 05）。

## 测试范围

```shell
cargo test -p spool-domain
cargo test -p spool-daemon
cargo test -p spool-platform
```

覆盖：

- 单窗口 / 两窗口：`bubble_rect = window_rect` 四边各外扩 `containerPadding`。
- 圆角 = `windowCornerRadius + containerPadding`。
- `containerPadding = 0` 时底板与窗口重合。
- 旧默认 12 / 12 迁移到 6 / 6 后，底板矩形与旧 `window + gap/2` 结果一致。

## 真机验收

1. 聚焦气泡底板与窗口之间的四边留白均匀，等于 `containerPadding`。 `待人工验收`
2. 多窗口与嵌套 split 下，底板不越过相邻窗口的可用区域。 `待人工验收`

## Answer

已实现。`FocusBackdropPlacement` 现在同时给出 `window_rect`（可用区域）与
`bubble_rect`（叶容器矩形）；圆角 = `windowCornerRadius + containerPadding`。
`backdrop_spread` 已从配置和 presentation 路径删除。平台侧仍只消费 `bubble_rect`，
无需 AppKit 改动。`cargo test -p spool-domain` 与 `cargo test -p spool-platform` 通过。
真机项保持 `待人工验收`。
