# 04 — 载体迁移：Split Divider 从 Underlay 搬到 Floating Overlay

Status: ready-for-human
Blocked by: 01, 02, 03
Requires: none

Type: task

## 目标

把已经能画、能 hover、能拖的 Split Divider（调比分割线）从 **Underlay 面板**搬到
**Floating Overlay**（`crates/spool-platform/src/overlay/`），与 Slot Drag Handle 共用
一块面板与**一个并集 `input_shape`（输入形状）**；Underlay 回归纯 backdrop band 并永久穿透。

## 背景

Ticket 02 把分割线画在 Underlay 面板上（`BeforeNormal(-1)` 层）。两次实测暴露两个必然失败：

1. **点击被旁窗抢**：Underlay 在 `BelowNormal` 层，旁边那条窗口的 macOS resize 边缘比它高，
   接缝上的 mouse-down 先被那条窗口吃掉，分割线因此无法起拖。
2. **拖动时被窗口遮挡**：Underlay 永远在真实窗口下面，拖动中的高亮线会被自己正在调整的窗口盖住。

ADR-0043 §1 的豁免允许「唯一一处仍要指针的成员留在 Underlay」，但这个豁免的前提是
「没有别的层能承载它」。Overlay 能承载，所以豁免不再成立，需要 ADR-0043 §1 的修订，
记录在 `docs/adr/0045-split-divider-moves-to-overlay-with-visible-shape.md`。

## 修复

- **`spool-platform` 的 `OverlayWindow`**（`crates/spool-platform/src/overlay/window.rs`）
  同时管理 `slot_handle` 与 `split_dividers`：
  - `Idle`：不建图层、不画、不进 `input_shape` —— 静止时整块 Overlay 依然零输入、完全穿透。
  - `Hover`（alpha 0.6）/ `Dragging`（alpha 0.9）：按 `visible_rects` 逐段画全长线
    （被浮窗压住的一段不建 strip，因此绝不画在浮窗上）。
  - 合并 `input_shape` = revealed `slot_handle.visible_rects` ∪ `Hover`/`Dragging`
    divider 的 `visible_rects`；为空时 `setIgnoresMouseEvents(true)`，非空时安装并
    `setIgnoresMouseEvents(false)`。安装只有一条路径。
- **`spool-platform` 的 Underlay**：删除分割线绘制与 input shape
  （`crates/spool-platform/src/underlay/panel.rs`、`plan.rs`、`presenter.rs`），
  Underlay 只剩 backdrop band 与 maximized border，`setIgnoresMouseEvents(true)` 永久穿透。
- **`spool-daemon`**：`crates/spool-daemon/src/level_dispatch.rs` 把
  `update_split_handles_for_space` 路由到 Overlay；`crates/spool-daemon/src/engine_host/presentation.rs`
  继续把 `state` 与 `visible_rects` 写好（平台不自行推导状态）。
- **探针**：`crates/spool-platform/src/bin/spool_system_probe/interaction/underlay_contract.rs`
  改成纯 band 口径；新增 `.../split_divider_contract.rs` 断言 Idle 穿透、遮挡处不装形状、
  Hover 装可达像素并赢得 WindowServer hit test、重新 Idle 与 retire 回到穿透。

## 测试范围

```shell
cargo fmt --all --check
cargo test -p spool-domain
cargo test -p spool-platform
cargo test -p spool-daemon
./scripts/check
./scripts/build
```

确定性覆盖（`crates/spool-platform/src/overlay/`）：

| 验收点 | 测试 |
| --- | --- |
| Idle 不进 shape、不建图层 | `split.rs::an_idle_divider_contributes_no_input_pixels`、`divider.rs::an_idle_divider_owns_no_strip_even_with_reachable_pixels` |
| Hover/Dragging 只装可达像素 | `split.rs::a_revealed_divider_contributes_exactly_its_reachable_pixels`、`divider.rs::a_strip_is_the_line_intersected_with_the_reachable_run` |
| 被浮窗压住的一段不画、不吃点击 | `divider.rs::a_fully_covered_seam_paints_no_strip`、`::a_covered_run_paints_no_line_at_all`、`split.rs::a_revealed_but_fully_covered_divider_adds_no_pixel` |
| 两类成员并集成一个 shape | `split.rs::two_divider_kinds_of_members_union_their_pixels`、`input_shape/tests.rs::a_merged_member_union_installs_and_uninstalls_as_one_shape` |
| Underlay 永久零输入 | `underlay/tests.rs::a_handle_rectangle_never_enlarges_the_panel_frame`、`layers/tests.rs::an_underlay_handle_layer_or_shape_is_a_violation` |

## 真机验收

真机入口是 `./scripts/test-system`（`spool-system-probe`，`ProbeCase::uses_underlay_contract`
会依次跑 `verify_underlay_contract` → `verify_overlay_slot_contract` → `verify_split_divider_contract`）。
以下三项需要人在第二台显示器 / 真实浮窗环境下确认，保持 `待人工验收`：

1. 鼠标划入未被遮挡的接缝 → 分割线 0ms 显形（alpha 0.6），`MouseDown` 命中 Overlay 而不是
   旁窗的 resize 边缘，能起拖。 `待人工验收`
2. 浮窗压住整条接缝 → 不出现线、光标不变、点击落在浮窗上。 `待人工验收`
3. 浮窗压住半条接缝 → 未遮的一半显形且能拖，被遮的一段不画线也不吃点击。 `待人工验收`
4. 拖动中分割线保持 alpha 0.9 且不被正在调整的窗口遮挡。 `待人工验收`
5. 跨显示器时同一条接缝的 `visible_rects` 与另一台显示器上算出的集合一致
   （`crates/spool-daemon/src/engine_host/tests/space.rs` 只锁确定性的一半）。 `待人工验收`

## Answer

见提交 `88f2b76a`（主体）与紧随其后的评审修复提交。要点：

- ADR-0045 落盘，`docs/adr/0043` §1/§4 与 `.scratch/split-divider/spec.md` 同步修订；
  `GLOSSARY.md` 的 Split Divider / Interaction Overlay / Input Shape 三条改为「Overlay 承载、
  按可达段逐段绘制、Idle 不建图层」。
- `OverlayWindow` 接管两类成员；`input_shape` 只在 `install_input_shape()` 一处合并安装，
  `rects.is_empty() || !handles_enabled` 时 `setIgnoresMouseEvents(true)`。
- Underlay 删掉了 `HandlePlan`、`handle_z`、分割线图层与 shape 安装，`handles_enabled()` /
  `input_shape_rects()` 仍保留为「永远 false / 永远空」的能力读数，供探针断言。
- 评审修复：`Idle` 分割线原本会建隐藏图层（`present` 没看 `state`），改为
  `painted_segments()` 只在 `state.is_visible()` 时给段；`layer_frame` 收敛到
  `crates/spool-platform/src/overlay/panel.rs::engine_layer_frame` 一个漏斗；
  失败诊断从「slot handle」改名 `fail_overlay_shape` / "overlay input shape failed"；
  `SystemUnderlay` 删掉已无读者的 `interaction_presentation` 字段及其构造参数。

### 门禁（日志 `/tmp/141-overlay-verify.log`）

| 步骤 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | 0 |
| `cargo test -p spool-domain` | 410 passed |
| `cargo test -p spool-platform` | 351 passed（3 suites） |
| `cargo test -p spool-daemon` | 692 passed |
| `./scripts/check` | 0 |
| `./scripts/build` | 0 |

## Comments

- 真机 5 项全部未勾选：本票按要求没有运行 `./scripts/real-machine-regression` 与
  `./scripts/test-system`。
- `.scratch/rust-core-rewrite/test-ledger.toml` 的 Ticket 02 replacement 条目记录了本次
  删除的 7 个 Underlay 身份、2 处改名、6 个 `divider.rs` 路径迁移与新增的可执行替代。
