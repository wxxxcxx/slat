# 「窗口可见」两个报告面同名不同义

Id: 22
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

「窗口可见」在两个报告面同名不同义：state 文档（`ecs/state.rs`，复核约 :313-315）的「可见」含 `space_visible` 与 sliver 重叠判定；inspection（`inspection/spool.rs`，复核约 :154）的 `visible` 是 `!hidden && !parked`，几何可见性另放 `on_screen`。同名两义，读者易混。

## 现状

- state 文档的 `visible` 与 inspection 的 `visible` 判据不同；07 号票已把 inspection 的几何归属显式化为 `state.display_id`/`on_screen`。

## 处理方向

不预设。命名区分（如把其一改名）或统一口径；评估对外契约（v3 字段名冻结）与 Lua/CLI 消费者。

## 边界

- 尽量不改 v3/wire 字段名；不动 07 已定的 `on_screen`。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：同一窗口在两个报告面的「可见」口径关系被显式断言（一致或按命名各自成立）。

## 处置（2026-10-08，轻量版雕琢流程）

不改字段名（inspection 的 `visible` 是跨 row 类型与 native 源的过滤键，重命名是高风险的诊断契约变更）。精确文档化两处语义并加断言测试：

- state 文档 `WindowState.visible` = inspection 行的 presence（`not minimized/hidden/parked`）∧ Space 可见 ∧ sliver 重叠（与 `display_id` 同源几何）。
- inspection 窗口行 `state.visible` = `not minimized/hidden/parked`（presence，不依赖几何）；几何在 `state.on_screen`（presence/unavailable 失败→false，无帧或 Space 可见性未知→`not_recorded`）。Space/strip 行 `visible` = 该 Space 是否可见。
- 文档：`QUERY_AND_SUBSCRIBE_FORMAT.md` 与 `NATIVE_INSPECTION.md` 写明同名不同义；字段 doc 同步。

## 验收（2026-10-08）

reviewer-a 通过 → 主审修正文档口径精度（补 `parked` 项与 `on_screen` 短路）。测试 `window_visible_names_are_not_the_same_predicate_across_the_two_surfaces`（恰好 sliver 时 state 假 / inspection 真；hidden 时 inspection 假）有鉴别力。门禁：fmt；两套 clippy；`cargo test -p spool` **1503 通过 / 0 失败 / 2 忽略**。

## 遗留（非阻断）

- 未改名（跨 row/源的过滤键，改名风险高）；若日后要消除同名，应整体设计诊断命名。
