# 窗口规则解析统一

Id: 14
Type: task
Label: wayfinder:task
Status: resolved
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

## 处置（2026-10-08，轻量版雕琢流程）

`track` 成为 `MatchedWindowRules` 的字段，由 `match_window_rules` 一并产出；`should_force_track_process` 与 `WindowEvidence::admission` 消费同一解析（删旧 bundle 精确匹配）。为保留 `WINDOW_POLICY.md:20`「明确 bundle」语义，进程级 force-track 仅在**决定 track 的规则陈述了显式 bundle 约束**时生效（新字段 `track_bundle_constrained`；catch-all 的 `track=true` 只作用于窗口准入，不在进程级生效）。pending/defer 语义保留（deferred 规则不入 `params`，不决定 track）。

## 验收（2026-10-08）

reviewer-a 通过 → 阶段 7 修两中（进程级语义扩张收窄 + 补 `should_force_track_bundle` 直调测试；变异放宽到 catch-all → 2 测试红）。门禁：fmt；两套 clippy；`cargo test -p spool` **1490 通过 / 0 失败 / 2 忽略**。

## 遗留（非阻断）

- 含 title/role 约束的 track 规则在进程级因窗口元数据未知而 defer、不 force-track（窗口准入路径仍生效）——领域固有限制。
