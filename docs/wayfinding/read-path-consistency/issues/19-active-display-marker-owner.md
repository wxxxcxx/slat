# ActiveDisplayMarker 的单一所有者

Id: 19
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

`ActiveDisplayMarker` 与已结案的 S1（10 号票）同构：多个写入者、两套新鲜度——采样路径、`DisplayChanged` 时**实时**读 `active_display_id()`、以及 reconcile（读不可用时保持现值）。决定唯一所有者与新鲜度口径。

## 现状（第一轮复核 2026-10-06）

- 写入者（复核报告行号）：`systems.rs:184-207`（采样）、`display.rs:100-122`（`DisplayChanged` 实时读 `active_display_id()`）、`native_space.rs:1657-1671`（reconcile，读不可用时保持现值）；清理 `display.rs:75-90`。
- 当前 HEAD grep（2026-10-08，行号请实现前重新核对）：insert `display.rs:119`、`native_space.rs:1741`；remove `display.rs:87`、`native_space.rs:1744`。

## 处理方向

不预设。参照 10 号票的方法：指定唯一所有者 + 明确新鲜度（实时 vs 派生）+ 读不可用保持现值（unknown is not evidence）。

## 边界

- 不改 native capability 与拓扑探测逻辑。
- 不动 `ActiveWorkspaceMarker`（10 已结案）。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：同一显示器在采样/事件/reconcile 三路径下 marker 归属一致；读不可用时保持现值、不产生零 marker 帧。
