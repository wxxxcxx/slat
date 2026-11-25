# 04: 焦点显示器命令在多屏下的语义

Status: ready-for-human

Blocked by: 01（归属显示器只有一条推导规则）

Requires: multi-display

**单屏可做的部分：** 方向邻居判定、焦点显示器选择链、`focusDisplay` 的两条目标路径（有窗口 / 空屏）、以及“不调用平台 Space 切换”的零副作用断言，全部可以用两份 fake 显示器与 `ScriptedDesktop` 在确定性测试里完成；CLI/帮助与 RPC 契约也在单屏可验证。真机验收需要双屏。

**需要构建：** `spool display focus <direction|display-id>`（`ctrl+alt+h/j/k/l`）在多屏下只移动键盘焦点：目标屏有受管窗口就激活，没有就把指针移到该屏中心；两块屏的可见 Space 在命令前后逐项不变。本票按 spec Q4/Q5 的推荐默认实现；答复改变默认时随之修订。

- [ ] 方向邻居用显示器矩形的投影重叠 + 最近间隙判定，同距按 `DisplayId` 稳定排序。
- [ ] 焦点显示器选择链固定为：焦点窗口 live Space 的屏 → 上次焦点显示器 → 系统活动屏 → 清单首块，且不用“主屏”替代“活动屏”。
- [ ] 命令不调用平台 Space 切换；命令前后每块屏的 `current_space` 逐项相等（fake 断言）。
- [ ] 目标屏有受管窗口时激活它，并让引擎当前 Space 指向该屏正在显示的 Space。
- [ ] 目标屏没有受管窗口时只移动指针，不把引擎当前 Space 指向一个不接管的 Space（全屏屏的专门判定见 07）。
- [ ] 目标屏 Space 不可读时返回明确失败，不猜一个 Space。
- [ ] 真机 `RM-FOCUS-002` 在双屏上 PASS：方向与精确 `DisplayID` 两条路径都返回 `focused`，实际 AX focus、Space 归属与 daemon `focusedWindowID` 一致。`待人工验收`
- [ ] 双屏不可用时，上一条保持未勾选，并在 `## Answer` 写明 `environment-blocked` 与缺失 profile。

## Answer

（实现与真机验收后填写。）
