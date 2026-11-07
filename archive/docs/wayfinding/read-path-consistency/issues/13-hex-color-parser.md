# 十六进制颜色解析统一

Id: 13
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

两个同名 `parse_hex_color` 行为不同：一个只接受 6 位且任何错误回退为白色，另一个接受 6 或 8 位（含 alpha）且错误返回 `None`。同一个 `#RRGGBBAA` 字符串对 Bar 合法、对窗口边框被静默当作白色。

## 现状（只读核对，基线 `acc4d72`）

- `src/config.rs:573-586`：仅 6 位；长度不符或非 ASCII 返回 `(1,1,1)`；`from_str_radix` 失败逐通道回退 255。
- `src/bar/preferences.rs:192-208`：6 或 8 位；`trim` + 可选 `#`；失败返回 `None`。

## 处理方向

不预设。一个解析器，统一位数与错误策略；决定是否支持 alpha、错误回退是否统一。

## 边界

- 不改颜色的最终语义（是否含 alpha 由裁决定）。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：同一字符串在两处解析结果一致（含 6 位、8 位、非法输入）。

## 处置（2026-10-08，轻量版雕琢流程）

唯一解析器 `src/util.rs::parse_hex_color(&str) -> Option<(u8,u8,u8,u8)>`（`trim` + 可选 `#`，6/8 位，非 ASCII/长度/非法→None）；`config.rs` 与 `bar/preferences.rs` 删各自实现并消费它。回退由调用方决定：config 边框失败→白（`configured_rgb` 映射 `None→(1,1,1)`，8 位取 RGB）；Bar 失败→fallback（8 位用 alpha）。旧的「逐通道回退 255」半解析删除。

## 验收（2026-10-08）

reviewer-a 通过：唯一实现（`fn parse_hex_color` 仅 util.rs 一处）、回退契约符合、旧半解析清除、无新 `bar→config` 生产依赖边。门禁：fmt；两套 clippy；`cargo test -p spool` **1482 通过 / 0 失败 / 2 忽略**；`cargo test --workspace` **1482+24+9+99+6 全绿**。

## 遗留（非阻断）

- `configured_rgb` 文档注释以偏概全（也服务 `dim_inactive_color`）。
- 跨消费者一致性测试在 `#[cfg(test)]` 内 import `crate::config`（仅测试期 bar→config）。
