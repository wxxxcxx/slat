# 23: 迁移 Rescue 与 Graceful Restore

**需要构建：** Rust daemon 的 `rescue`、启动孤儿召回和退出前复原行为与现有 Spool 一致；所有可恢复窗口最终位于可见区域，失败以计数和诊断明确报告。

Blocked by: 20, 22

Status: resolved

- [x] `rescue` RPC/CLI 返回正确 restored 与 unrestored 计数，命令行分支完成 parity。
- [x] Rescue 不召回 Spool 自己停放的窗口。
- [x] 正常 `quit` 在写回 RPC 响应之前完成复原；信号退出走同一复原语义且只执行一次。
- [x] 多显示器、不可读 frame、被系统 clamp、隐藏/最小化窗口的恢复边界完成 parity。
- [x] 每次无法恢复的窗口产生 error 诊断，不静默遗漏。
- [x] 相关 Rescue、GracefulRestore、SafetyRestore 与 MultiDisplay suites 有终态替代，真实窗口 probe 通过。

### Review follow-up

隐藏边界不再以 `not_performed` 冒充通过：helper 通过真实 `NSWindow.orderOut/orderFront` 隐藏与恢复，probe 验证 restore 不移动隐藏窗口。单显示器时 `multi_display_restore` 明确输出 `skipped reason:single_display`，交付说明不声称该硬件边界已完成。
