# state 文档 focused_window_id 的重导

Id: 15
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

`active.focused_window_id` 不是直接采用已知的 `focused_entity`，而是在活动 Space 的行集合里扫描布尔标志反推。若焦点窗口被过滤或不在该行集合内，文档会给出 `None`，与全局 confirmed 焦点不一致。

## 现状（只读核对，基线 `acc4d72`）

- 焦点实体：`src/ecs/state.rs:366`。
- 反推：`src/ecs/state.rs:401-407`（`row_windows.iter().find(|w| w.focused)`）。
- 行内布尔：`src/ecs/state.rs:331`（`focused: focused == Some(entity)`）。

## 处理方向

不预设。直接从 `focused_entity` 取；或明确为何必须限制在活动 Space 的可见集合内，并让字段语义与之一致。

## 边界

- 保持文档字段的对外语义（Lua `ws:focused()` 等消费方）。

## 复核结论（2026-10-06，四模型）→ 建议降级/并入 10

GLM：该字段是「**活动 Space 内**焦点窗口」的作用域投影；直接改用全局 `focused_entity` 在「焦点在别的 Space」时反而错。失真只在 10/S1（marker 与拓扑可见性）已分歧或投影过滤掉焦点窗口时发生。待裁决：并入 10 号票，或独立降级。详见[第一轮汇总](../peer-review-round1.md)。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：焦点窗口被过滤或不在活动行集合内时，字段行为有明确断言。

## 处置（2026-10-08）：并入 10 号票并结案

按第一轮复核（GLM）建议并入 [10 号票](10-active-workspace-marker-owner.md)。裁决：`active.focused_*` 保持「活动 Space 内焦点窗口」作用域语义（焦点在别的 Space 时为 `None` 是正确化，非缺陷）；取值路径由「扫描行集合布尔反推」改为「取 `focused_entity` + 行集合成员测试」，成员测试与行构造共用同一判据。文档在 `QUERY_AND_SUBSCRIBE_FORMAT.md` 写明「焦点在别的 Space 时 `active.focused_*` 为 None，`spaces[].windows[].focused` 仍标记」。验收见 10 号票（1472 全绿）。15 结案。
