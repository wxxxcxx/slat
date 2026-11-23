# 03: 真机观察错位替身的销毁与重建

**需要构建：** 在两个 Space、一个 Chrome 替身的真机场景里确认：替身贴错 Space 时会被销毁，目标 Space 成为前台时重建一次且只一次；同时确认 collection behavior 仍为非 managed、非 all-Spaces。

**阻塞于：** 01「发现替身贴错 Space 后销毁并在目标 Space 重建」、02「替身矩形不一致的两级收敛」、`standin-unify/01`「替身内容统一为截图」、`standin-unify/02`「替身应用图标徽标」

**Status:** ready-for-agent

**Requires:** macos-27, multi-space, skylight, visual-observation

**Type:** task

- [ ] `RM-CAPTURE-002` 写入 `docs/agents/real-machine-regression.md`：desktop-disruptive，profile 为 `macos-27`、`multi-space`、`skylight`、`visual-observation`；方法覆盖「Space 1 进入代理态 → 切到 Space 2 触发全局退出 maximize → 回 Space 1」。
- [ ] Pass 条件一：Space 2 全程不出现该 Chrome 替身；daemon 日志出现 `standin-space` 的 Notice，字段含 `window`、`expectedSpace`、`actualSpaces`、`standinWindow`、`rebuildCount`、`abandoned`。
- [ ] Pass 条件二：切回 Space 1 后该替身重建一次且只一次；同一次 tick 的重建数量不超过 2，日志 `rebuildCount` 递增一次。
- [ ] Pass 条件三：替身仍为 level 0、transient、非 managed、非 all-Spaces（`RM-CAPTURE-001` 契约不回归）。
- [ ] Pass 条件四：重建路径没有产生真实应用窗口的 frame 写入；`spool tree` 中该窗口仍属于 Space 1 的 Window Chain。
- [ ] 缺少 `multi-space`、`skylight` 或 `visual-observation` 时记录 BLOCKED，不把 deterministic 测试写成 PASS。
- [ ] 证据写入 `.scratch/standin-space/evidence.json`，`Requires` 中每个 profile 显式 PASS；Markdown Answer 只做人类可读摘要。

## Answer

### 2026-11-23 真机执行（BLOCKED，环境与 case 注册均未就绪）

执行 commit `4f644ac25c93bf7f638aba37234b7e0fddac7cf8`（clean worktree），macOS `27.0.1` build `26A434`，arm64。

- `multi-space` **BLOCKED**：活动显示器只有 `1` 个 ordinary Space（`active_ordinary_spaces = 1`），无法构造“Space 1 进入代理态 → 切到 Space 2 → 回 Space 1”。
- 本票第一项要求把 `RM-CAPTURE-002` 写入 runbook/runner，但当前 registry 中没有 `RM-CAPTURE-002`（`./scripts/real-machine-regression list` 只有 `RM-CAPTURE-001`）。这是待实现项，不是本次真机执行能补的。
- 所有 probe case 还共享 `AX window notification set mismatch: expected {appeared,minimized,moved,resized,restored,vanished}, got {}`（core run `20261123T222558-81531`），替身截图路径也不可用。
- 因此没有 run ID 可记录、没有日志摘录可断言；`standin-space` Notice（`window`、`expectedSpace`、`actualSpaces`、`standinWindow`、`rebuildCount`、`abandoned`）未采集。

### 给 owner 的 fixture 与步骤清单

前置：活动显示器 ordinary Space ≥ 2；daemon 以 debug 构建运行（需要 `standin-space` category 的 Notice 日志）；确保 Chrome 在 Space 1 有一个可进入替身态的窗口。

1. 在 Space 1 把 Chrome 容器缩到小于窗口最小尺寸，确认进入代理态（替身可见）。
2. 用 `spool status` / `spool tree` 记录窗口 ID、替身窗口、所属 Space，并打开 `log stream --predicate 'subsystem == "com.spool" AND category == "standin-space"'`。
3. 切到 Space 2，触发一次全局退出 maximize；确认 Space 2 全程不出现该 Chrome 替身。
4. 检查日志 Notice 字段：`window`、`expectedSpace`、`actualSpaces`、`standinWindow`、`rebuildCount`、`abandoned`；确认替身贴错 Space 时被销毁。
5. 切回 Space 1，确认替身重建一次且只一次：同一 tick 的重建数量 ≤ 2，`rebuildCount` 只递增一次。
6. 确认替身仍为 level 0、transient、非 managed、非 all-Spaces（`RM-CAPTURE-001` 契约不回归）。
7. 确认重建路径没有对真实应用窗口写入 frame；`spool tree` 中该窗口仍属于 Space 1 的 Window Chain。
8. 保存日志摘录与截图，把 profile 状态、run ID、结论写入 `.scratch/standin-space/evidence.json`（需先创建）。
