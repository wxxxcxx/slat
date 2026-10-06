# 选中 Tab 的单一权威

Id: 05
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

「哪个 Tab 是选中的」同时活在 `FocusedMarker`/coordinator 与 `tabs[0]`（由 `move_to_front` 维护）里，五处读取器给出三种规则。决定唯一权威，并说明 marker 与 `tabs[0]` 分歧时的语义。

## 现状（只读核对，基线 `acc4d72`）

- 权威：`FocusedMarker` / `FocusCoordinator` 快照。
- 派生存列顺序：`src/ecs/triggers.rs:505-511`（确认焦点时 `move_to_front`）、`src/ecs/layout.rs:502-519`；`move_to_front` 注释自认「focused tab is tracked by `FocusedMarker`」。
- 读取规则不一：
  - `src/ecs/layout.rs:460-466` `Column::top` 与 `:480-488` `at_or_last`：无条件 `tabs.first()`。
  - `src/ecs/layout.rs:1582-1585` `is_inactive_tab`：`tabs.first() != entity`。
  - `src/ecs/focus/stacking.rs:241-245` `selected_tab`：`tabs.contains(focus)` 否则 `first`。
  - `src/bar/state.rs:124-130` 与 `src/ecs/state.rs:268-272`：`column.top()`。

## 处理方向

不预设。让选中 Tab 只由 marker/coordinator 决定，`Column::top` 等改为查询焦点；决定「未确认 request」期间 `tabs[0]` 与 marker 的分歧如何表达。

## 边界

- 评估 `move_to_front` 的存在理由（native tab 顺序稳定性）后再决定其去留。
- 不改 native tab 的平台顺序本身。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
鉴别力测试：让 marker 与 `tabs[0]` 故意分歧（不运行 `move_to_front`），断言五处读取器仍给同一答案。
