# 03: 跨显示器移动的真实 follow 与测试分类

**需要构建：** `moveContainerToDisplay` 的方向和精确 DisplayID 路径都真实工作；`follow` 由实际系统焦点证明，测试分类在文档与 runner 中保持一致。

Blocked by: 01 — 隔离 WindowServer bridge 并保留精确移动结果

Requires: macos-27, accessibility, multi_display, active_multi_space, window_space_write, display_move_targets

Status: ready-for-agent

- [ ] 方向目标根据实际显示器矩形解析，不假定副屏位于右侧。
- [ ] `RM-DISPLAY-003` 同时覆盖方向与精确 DisplayID 的目标、follow 和恢复路径。
- [ ] follow 后真实 AX focused window、目标 Space membership 与 daemon `focusedWindowID` 一致。
- [ ] Floating Container、相对 geometry 和源 Space 恢复继续成立。
- [ ] runbook 与 runner registry 对 `RM-DISPLAY-003` 的 execution class 一致。
- [ ] Ticket 06 的 Answer 记录当前 run ID、自动验证范围与任何剩余人工边界。
