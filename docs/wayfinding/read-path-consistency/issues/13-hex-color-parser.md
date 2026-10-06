# 十六进制颜色解析统一

Id: 13
Type: task
Label: wayfinder:task
Status: open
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
