# preset_column_widths 空回退统一

Id: 12
Type: task
Label: wayfinder:task
Status: resolved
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

## 处置（2026-10-08，轻量版雕琢流程）

在 `Config` 暴露单一来源 `Config::default_column_width()`（返回默认首项 `0.25`，私有常量 `DEFAULT_COLUMN_WIDTH`）；三处硬编码回退（`layout.rs`、`commands/column_width.rs`、`commands.rs`）改调它，删除 `0.5`。非空列表行为不变。

## 验收（2026-10-08）

reviewer-a 通过：三处 `0.5` 真删（grep 0 命中）、默认首项仍 0.25 且单一来源、非空行为不变、无夹带。门禁：fmt；两套 clippy；`cargo test -p spool` **1480 通过 / 0 失败 / 2 忽略**；`cargo test --workspace` **1480+24+9+99+6 全绿**。

## 遗留（非阻断）

- 新测试仅在 Config 层验证解析式等价，未驱动真实回退点（变异把 `layout.rs`/`commands.rs` 改回 `0.5` 后测试仍绿）；建议后续补一个直调 `tiled_width_ratio` 传空预设的单元测试。
- 票据对 `commands.rs:835-836` 的行号引用有误（实为 floating 路径，非预设回退）。
