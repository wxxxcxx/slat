# 同一文件内混用 frame 访问器

Id: 23
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

复核（Muse）指出同一文件内混用不同窗口 frame 访问器：`commands/targeted.rs` 约 :98 用 `requested_frame`、约 :127 用 `moving_frame`；`ecs/triggers.rs` 约 :888 用投影、约 :1494/:2108 用缓存。03/04 号票已把访问器重命名并定语义（`input_frame`/`target_frame`/`observed_frame`/`cached_frame`），此处混用需重新核对每个调用点应读哪个语义。

## 现状

- 03（W1）已收敛 frame 访问器为 `target_frame`（布局意图）/`input_frame`（仅 Position+Bounds）/`observed_frame`（物理观测）；04（W2）把写穿缓存重命名为 `cached_frame` 并收窄为写路径内部。
- 上列复核行号为旧基线，`requested_frame`/`moving_frame` 已不存在；需以当前符号重新定位。

## 处理方向

不预设。逐点核对每个调用点应读的语义（意图 / 输入 / 观测 / 缓存），统一到对应访问器。

## 边界

- 不改 03/04 已定的访问器语义与命名。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：同一文件内同类判断读同一语义的访问器。

## 处置（2026-10-08，核实已由 03/04 修复，结案，无代码变更）

核实当前 HEAD：`commands/targeted.rs:98` 与 `:127` 均已统一为 `input_frame`（03/04 已删 `requested_frame`/`moving_frame`）；`triggers.rs` 中 `observed_frame`（观测诊断）、局部 `target_frame` 变量、`cached_frame()`（:1518 注释说明为写路径内部保留）、`target_frame(source)`（布局意图）各按 03/04 语义使用，无同类混用。结案。
