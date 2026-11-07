# Space 控制可用性读取统一

Id: 11
Type: task
Label: wayfinder:task
Status: resolved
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

## 处置（2026-10-08，轻量版雕琢流程）

唯一谓词 = `SpaceControl::effective`（config ∧ native）。改动：

- `reconcile_native_space_transactions` 两处 follow 门槛（moves 的 `pending.display.is_none()`、follows 的 `pending.visible_display.is_none()`）由 `!config.space_control_enabled()` 改为 `!space_control.allows(SpaceOperation::Focus)`（与 `PendingFollow::submit` 同操作）；hoist 一次 `effective`，守卫不动。
- inspection Session 行不再发 config-only 布尔：`SpaceControl` 作 retained `Resource` 由新系统 `publish_space_control` 每帧发布 effective，`Projection` 读它；capabilities 改为 `{"space_control":{move_windows,focus,create,delete}}`（与快照 `SpaceCapabilities` 同形）。
- 注释（native_space.rs:516-521）改写为可成立断言（报告至多滞后一发布帧）。

## 验收（2026-10-08）

reviewer-a 通过：AC-1/2（门槛鉴别，仅关 native、config 开时 follow 被清/丢；旧实现保留→红）、AC-3（display-transfer follow 守卫）、AC-4（仅关 config 语义不变）、AC-5/6/7（报告=effective 且与快照逐字段相等、retained 资源=当场 effective）逐条验证；6 组变异实证鉴别力。门禁：fmt；两套 clippy；`cargo test -p spool` **1479 通过 / 0 失败 / 2 忽略**；`cargo test --workspace` **1479+24+9+99+6 全绿**。

## 遗留（非阻断）

- 测试仅钉「publish 机制存在」，未钉「每帧刷新」（删 Update 注册后现有测试仍绿）；建议后续补一条「pump 后关 native → 再 pump → 报告转 false」的腿。
- 真机 `native_space_capabilities().focus` 恒 true，故门槛在生产语义 ≡ 旧 config-only（行为无漂移，统一点在 mock / 未来探测变化下生效）。
