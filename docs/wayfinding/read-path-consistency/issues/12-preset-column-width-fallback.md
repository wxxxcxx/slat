# preset_column_widths 空回退统一

Id: 12
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

默认预设列宽首项是 `0.25`，但空列表的三处回退都硬编码 `0.5`——一个未在任何地方定义的值。空列表时行为与默认不一致。

## 现状（只读核对，基线 `acc4d72`）

- 默认：`src/config.rs:764-766` `default_preset_column_widths()` 首项 `0.25`。
- 回退 `0.5`：`src/ecs/layout.rs:291-297`、`src/commands/column_width.rs:155-157`、`src/commands.rs:835-836`。

## 处理方向

不预设。在 `Config` 暴露 `default_column_width()`；或把回退改成默认首项。

## 边界

- 不改非空列表的行为。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：`preset_column_widths = {}` 时行为与默认一致。
