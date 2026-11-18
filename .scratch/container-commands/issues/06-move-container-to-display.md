# 06: 移动容器到显示器

**需要构建：** Focused Container 可以迁移到目标显示器当前可见的 Space；Tiling 子树进入目标树，Floating Container 保持浮动并按相对位置搬运。

Blocked by: 02 查看容器树并交换容器；04 切换 Focus Display；05 移动容器到 Space

Requires: multi_display, window_space_write, display_move_targets

Status: ready-for-agent

- [x] 方向与精确 DisplayID 都解析到目标显示器当前 Space。
- [x] Tiling 容器进入目标树；Floating Container 进入目标 Floating Layer。
- [x] Floating 跨屏以源/目标 `visibleFrame` 映射中心相对位置。
- [x] follow、几何读失败、几何写失败和完整移动分别报告准确结果。
- [ ] `RM-DISPLAY-003` 验证 membership、目标 Floating Layer、follow、geometry 与恢复路径。

## Answer

Ticket 03 已把 `RM-DISPLAY-003` 收口为自动 core `desktop-disruptive` probe，并移除 runbook 中错误的 Human-required 分类。probe 现在从实际显示器矩形解析目标方向及反向恢复方向，随后再用精确 DisplayID 完整执行目标、follow 和恢复。

follow 证据不再只读 daemon status：每次移动后同时读取真实 AX focused window、该窗口的 WindowServer Space membership 和 daemon `focusedWindowID`，三者必须一致；目标 Space 的 `tree` payload 还必须显示 focused Floating Container，且该窗口不在 tiling tree。方向与 exact-ID 往返都校验相对 geometry 和源 Space 恢复。

当前 run ID：**pending orchestration**。Ticket 03 分支按编排要求没有运行 test-system 或 real-machine-regression，避免与 Ticket 02 并行争用桌面；因此最后一项真机验收保持未勾选，不能用 deterministic/fake 测试替代 PASS。自动验证范围为 runner metadata、文档契约、Rust/system-probe 单测及完整 workspace/check/test-fast/contract/e2e/build；物理热插拔、人眼可见性和真实硬件输入仍不属于本 case。
