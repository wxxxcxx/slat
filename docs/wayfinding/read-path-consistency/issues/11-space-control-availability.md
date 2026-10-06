# Space 控制可用性读取统一

Id: 11
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

生效的 Space 控制可用性（config ∧ native capability）由 `SpaceControl::effective` 给出并发布到 state 快照，但 inspection 只发布 config-only 布尔，另有两处门槛也只用 config-only。注释声称「报告与门槛不会再分歧」，实际未成立。

## 现状（只读核对，基线 `acc4d72`）

- 生效答案：`src/ecs/native_space.rs:527-539`；快照 `src/ecs/state.rs:471-479`；文档声称一致 `src/ecs/native_space.rs:520-521`。
- inspection config-only：`src/inspection/spool.rs:342`。
- 门槛 config-only：`src/ecs/native_space.rs:1251`、`:1464`。

## 处理方向

不预设。让 inspection 与门槛都读 `effective`。

## 边界

- 不改 native capability 的探测逻辑。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
鉴别力测试：native 能力不可用时，报告显示禁用且门槛拒绝。
