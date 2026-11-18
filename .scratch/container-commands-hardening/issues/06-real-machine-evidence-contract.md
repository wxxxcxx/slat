# 06: 真机 case 与证据契约收口

**需要构建：** Space/Display 真机 case 的 profile、分类、粒度和文档证据与 runner 及实际验收一致，README 之外的状态与 run ID 在最终 HEAD 收口。

Blocked by: 04 — Uncertain dispatch 安全提交门禁

Requires: macos-27, accessibility, active_multi_space, multi_display, window_space_write, display_move_targets

Status: ready-for-agent

- [ ] RM-SPACE-002 声明 `accessibility` profile，runner 与 runbook 一致。
- [ ] core/conditional 分类由机械检查保证，不只检查 case 名称存在。
- [ ] RM-SPACE-002、RM-DISPLAY-003 的 case 粒度符合维护规则；若按 capability 聚合多个 invariant，则明确修订规则并说明为何仍可独立判定。
- [ ] 撤回未经 hardening spec 授权的全局 floating geometry 语义变化；真实 case 的 1pt 取整容忍留在 probe 的明确证据边界内。
- [ ] 收敛 display probe 中重复的 move/verify 流程。
- [ ] Tickets 01–06、Ticket 05/06 与 runbook 记录最终 HEAD run ID、状态和剩余证据边界。
- [ ] `RM-SPACE-002`、`RM-DISPLAY-003`、test-system 与完整 core suite 在最终代码上 PASS。
