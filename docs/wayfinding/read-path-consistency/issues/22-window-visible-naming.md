# 「窗口可见」两个报告面同名不同义

Id: 22
Type: task
Label: wayfinder:task
Status: open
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
