# 05 — 真机验证：在其他 Space 操作不再被弹回第一个 Space

Status: ready-for-human
Blocked by: 01, 02, 03, 04
Requires: macos-27, accessibility, active_multi_space
Evidence: .scratch/space-activation/evidence.json

Type: task

## 目标

在真实多 Space 桌面上证明：用户报告的场景不再把用户弹回第一个 Space。
确定性测试只能证明不变式与调用顺序，证明不了 macOS 的可见行为。

## 背景

根因与日志证据见
[`.scratch/spool-space/space-jump-investigation.md`](../../spool-space/space-jump-investigation.md)。
本次修复的确定性证据由 01–04 提供；本票只负责"用户可见结果"。

## 环境前提

- Space #1 有至少两个受管平铺窗口，其中至少一个处于替身态
  （容器小到装不下真实窗口）。
- 另一个 Space 跑一个普通 App；**最好**再有一个原生全屏 Space。
- 缺少第二个可见 Space（`active_multi_space`）时结果是 `BLOCKED`，
  不得写成 `PASS`。

## 执行等级

`human-required`：需要人类手动点菜单/按 Spool 焦点键并观察当前 Space。
Agent 不得用 `spool-system-probe` 的运行结果冒充产品验证——
探针会自己 `BringFrontModifier`（2026-11-23 20:19:11 那次跳转已证实是探针造成的）。

## 步骤

1. 确认起点：`spool tree` 显示 Space #1 有受管窗口；`spool status` 显示当前在 #1。
2. 手动切到另一个 Space（或全屏 Space），在该 Space 的 App 窗口里操作。
3. **路径 A**：用状态栏菜单执行一次 Focus Left/Right（或 CLI `spool focus left`）。
   - 预期：目标窗口在 Space #1 时，Spool **明确切到** Space #1 一次；
     不再出现"先跳到 #1、再自己切回来、再被弹走"的 2–10 秒往返。
   - 若目标窗口本来就在当前 Space：留在当前 Space，不发生切换。
4. **路径 B**：回到另一个 Space，在屏幕任意位置点击（包括覆盖过 Space #1 替身矩形的坐标）。
   - 预期：不切换 Space、不激活 #1 的替身。
5. 重复 3–4 各 5 次，记录每次当前 Space 的变化。

## 验收

- [ ] 路径 A：方向导航**从不**切换 Space；目标不在当前 Space 的链内时保持不动（owner 2026-11-23 修订；只有显式指定目标的命令可切换）。
- [ ] 路径 B：点击不再把用户弹到 Space #1。
- [ ] 既有正常行为不回退：在同一 Space 内 Focus 立即生效；替身点击仍能聚焦真实窗口。
- [ ] 结果写入 `Evidence:` 指向的 JSON（profile、命令、run ID、outcome），
      Markdown 只做摘要。
- [ ] 缺少 `active_multi_space` 时记 `BLOCKED` 并说明缺什么。

## 不在范围

- 不在本票重跑全量 `test-system`。
- 不证明 macOS 自身在关闭 Spool 时的行为（那是对照实验，可另开）。

## Answer

### 2026-11-23 真机执行（BLOCKED，依赖未落地 + multi-space 不可用）

执行 commit `4f644ac25c93bf7f638aba37234b7e0fddac7cf8`（clean worktree），macOS `27.0.1` build `26A434`，arm64。

- 代码依赖未满足：`02-command-activation-cross-space-switch`、`03-pointer-standin-visible-space`、`04-focus-adoption-visible-space-only` 的状态仍是 `ready-for-agent`，只有 `01` 与 `06` 是 `resolved`。本票的 `Blocked by: 01, 02, 03, 04` 仍成立。
- 环境依赖未满足：`active_ordinary_spaces = 1`，`./scripts/feature-preflight --deep --json` 的 `active_multi_space` 为 **BLOCKED**，无法构造“另一个 Space 里操作”。
- 因此没有执行路径 A/B，也没有把 `spool-system-probe` 的结果冒充产品验证（探针会自己 `BringFrontModifier`，见本票背景）。
- `multi-display` 与本票无关。

### 给 owner 的 fixture 与步骤（代码 02–04 落地后执行）

前置：活动显示器 ordinary Space ≥ 2（最好再有一个原生全屏 Space）；Space #1 至少两个受管平铺窗口，其中至少一个处于替身态（容器小到装不下真实窗口）；另一个 Space 跑一个普通 App。

1. 起点核对：`spool tree` 显示 Space #1 有受管窗口；`spool status` 显示当前在 #1。
2. 手动切到另一个 Space（或全屏 Space），在该 Space 的 App 窗口里操作。
3. **路径 A**：用菜单执行 Focus Left/Right（或 `spool focus left`）。**方向导航永不应切换 Space**（owner 2026-11-23 修订）：目标在当前 Space 的链内时正常移动焦点；找不到目标时保持不动；**不得**跳回 #1，也不得出现“先跳 #1、再切回、再被弹走”的 2–10 秒往返。只有显式指定目标的命令（`space switch <id>`、`space move --follow`）才允许切换。
4. **路径 B**：回到另一个 Space，在屏幕任意位置点击（包括覆盖过 Space #1 替身矩形的坐标）。不得切换 Space、不得激活 #1 的替身。
5. 路径 A/B 各重复 5 次，逐次记录当前 Space 与 `spool status`。
6. 回归：同一 Space 内 Focus 立即生效；替身点击仍能聚焦真实窗口。
7. 结论写入 `.scratch/space-activation/evidence.json`（需先创建），profile、命令、run ID、outcome 齐全；缺少 `active_multi_space` 时记 `BLOCKED` 并说明缺什么。
