# 窗口规则解析统一

Id: 14
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

窗口规则解析有两套：通用解析按 priority/name 排序并匹配 title 正则、bundle、role、subrole，还维护 pending/defer；`should_force_track_process` 只按 `bundle_id` 精确相等。按 title/role 匹配的 force-track 规则不会生效。

## 现状（只读核对，基线 `acc4d72`）

- `src/config.rs:206-247` `match_window_rules`。
- `src/config.rs:249-269` `should_force_track_process`：仅 `bundle_id` 精确 + `track == Some(true)`，忽略 priority/title/role/subrole 与 pending。

## 处理方向

不预设。让 force-track 走同一匹配，或把 `track` 作为 `MatchedWindowRules` 的一个字段。

## 边界

- 保留 pending/defer 语义。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：按 title 或 role 匹配的 track 规则生效。
