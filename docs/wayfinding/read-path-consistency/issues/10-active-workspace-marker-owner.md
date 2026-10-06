# ActiveWorkspaceMarker 的单一所有者

Id: 10
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

`ActiveWorkspaceMarker` 有五个写入者，其中两处仅凭「该 strip 含有焦点窗口」就打标记，不要求它是当前可见 Space；另一套权威是 `NativeTopology` 派生的可见性。消费者混用两者。决定这个 singleton 的唯一所有者。

## 现状（只读核对，基线 `acc4d72`）

- 写入者：`src/ecs.rs:873`、`src/ecs/triggers.rs:527`、`src/ecs/focus.rs:919`、`src/ecs/native_space.rs:1603`、`src/ecs/workspace.rs:1004`。
- 清理观察者保证至多一个：`src/ecs/workspace.rs:1156-1172`。
- topology 派生读取：`src/ecs/topology.rs:257-267`、`src/ecs/state.rs:78-84`。
- 消费方混用：`src/ecs/state.rs:460-461` 同处产出 `focused`（marker）与 `visible`（topology）。

## 处理方向

不预设。候选：指定唯一所有者（建议 `native_space` reconciler），其余改为请求/派生；或把 marker 降为纯派生视图。需先查清 focus 触发「跨 Space 激活」为何要写 marker。

## 边界

- 保留 focus 触发跨 Space 激活的既有行为（查清后再决定迁移方式）。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：焦点落在非顶层可见 strip 时，marker 与 topology 要么一致，要么分歧被显式表达。
