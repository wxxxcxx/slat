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

（真机执行后填写：run ID、profile 状态、日志摘录、观察结论。）
