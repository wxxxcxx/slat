# 06: 移动容器到显示器

**需要构建：** Focused Container 可以迁移到目标显示器当前可见的 Space；Tiling 子树进入目标树，Floating Container 保持浮动并按相对位置搬运。

Blocked by: 02 查看容器树并交换容器；04 切换 Focus Display；05 移动容器到 Space

Requires: multi_display, window_space_write, display_move_targets

Status: ready-for-agent

- [x] 方向与精确 DisplayID 都解析到目标显示器当前 Space。
- [x] Tiling 容器进入目标树；Floating Container 进入目标 Floating Layer。
- [x] Floating 跨屏以源/目标 `visibleFrame` 映射中心相对位置。
- [x] follow、几何读失败、几何写失败和完整移动分别报告准确结果。
- [x] `RM-DISPLAY-003` 验证 membership、目标 Floating Layer、follow、geometry 与恢复路径。

## Answer

Ticket 03 已把 `RM-DISPLAY-003` 收口为自动 core `desktop-disruptive` probe，并移除 runbook 中错误的 Human-required 分类。probe 现在从实际显示器矩形解析目标方向及反向恢复方向，随后再用精确 DisplayID 完整执行目标、follow 和恢复。

follow 证据不再只读 daemon status：每次移动后同时读取真实 AX focused window、该窗口的 WindowServer Space membership 和 daemon `focusedWindowID`，三者必须一致；目标 Space 的 `tree` payload 还必须显示 focused Floating Container，且该窗口不在 tiling tree。方向与 exact-ID 往返都校验相对 geometry 和源 Space 恢复。

真机 run `20261118T114200-41985` 为 PASS。实际显示器方向为 `down/up`，方向和精确 DisplayID 两条路径均完成 target/follow/restore；真实 AX focus、WindowServer Space membership 与 daemon `focusedWindowID` 一致，目标 Space 保持 Floating Container，相对 geometry 与 cleanup 恢复通过。runbook/runner 均为自动 core `desktop-disruptive`。

证据边界：该 probe 不证明物理热插拔、Mission Control 中人眼可见性或真实硬件输入；这些仍不属于本 case。

Ticket 06 hardening correction：run `20261118T114200-41985` 是上述历史证据，不覆盖后续的 domain tolerance 撤回、probe-local 1pt helper、display cycle 去重及 runner/runbook 合约修订。最终 HEAD 真机状态为 `PENDING_FINAL_ORCHESTRATION_RUN_ID`，不得把该历史 PASS 当作当前完成证据。
