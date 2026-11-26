# 02: 真机观察跨 Space 替身隐藏/显示与上一帧恢复

**需要构建：** 在真实 macOS 多 Space 会话中验证替身跨 Space 切换不销毁、切回立即显示上一帧、后台截图返回后更新，以及真实窗口消失/还原/关闭平铺时的 dismiss 行为。

Blocked by: 01（保留跨 Space 替身生命周期、上一帧即时显示与无回读收敛）

Requires: macos-27, multi-space, screen-recording, visual-observation

Status: ready-for-human

Type: task

- [ ] 在 Space A 让受限窗口进入 Snapshot Proxy 替身态并确认替身可见（待人工验收）。
- [ ] 切到 Space B，确认 Space A 替身随系统隐藏且不在 Space B 出现；反复抓图周期内不穿透到 Space B（待人工验收）。
- [ ] 切回 Space A，人眼确认替身立即以切走前的上一帧显示（无销毁重建闪烁），随后新截图回来就地替换（待人工验收）。
- [ ] 在真实桌面分别触发真实窗口关闭/最小化、容器放宽还原真实窗口、切到 Floating 及关闭平铺，确认仅在这些时机 dismiss 替身并还原真实窗口（待人工验收）。
- [ ] 保存截图或短录像及运行 run ID、commit、环境 facts 写入 `## Answer` 与 feature evidence（待人工验收）。

## Comments

- 依据 `AGENTS.md` 与 `docs/agents/real-machine-regression.md`，真机测试只在用户显式要求时运行；本票保持 `ready-for-human` 与 `待人工验收` 未勾选状态。

## Answer

### 2026-11-23 真机执行（BLOCKED，multi-space 不可用）

执行 commit `4f644ac25c93bf7f638aba37234b7e0fddac7cf8`（clean worktree），macOS `27.0.1` build `26A434`，arm64。

- Accessibility 与 Screen Recording granted；但活动显示器只有 `1` 个 ordinary Space（`active_ordinary_spaces = 1`），`./scripts/feature-preflight --deep --json` 的 `multi-space`/`active_multi_space` 为 **BLOCKED**。
- `spool tree` 显示 `Space #1`（current，4 个受管窗口）与空的 `Space #3794`；`#3794` 不能作为普通第二 Space 承载“Space A 替身 / Space B 观察”的场景。
- 没有创建或删除用户 Space（会持久改变用户环境，且不在本票授权范围），因此跨 Space 替身生命周期无法执行，记为 `BLOCKED (multi-space unavailable)`。
- 同一环境所有 probe case 还共享 `AX window notification set mismatch ... got {}`；即使有两个 Space，替身截图/`RM-CAPTURE-001` 路径也会先被该前置阻塞。

### 给 owner 的逐步操作清单

前置：在 Mission Control 里再建一个普通 Space（活动显示器上 ordinary Space ≥ 2），并让 Spool daemon 运行。

1. 在 **Space A** 把某个窗口的容器缩到小于其最小尺寸，确认进入 Snapshot Proxy 替身态且替身可见；记录窗口 ID。
2. **切到 Space B**：确认 Space A 的替身随系统隐藏、Space B 不出现该替身；在 B 停留至少两个截图抓取周期（约 3–5 秒），观察是否有替身穿透到 B。
3. **切回 Space A**：人眼确认替身立即显示切走前的上一帧（不销毁重建、不闪空帧），随后后台新截图回来时就地替换；记录替换延迟的观感。
4. 在真实桌面分别触发：真实窗口关闭 / 最小化（`Cmd+M`）/ 容器放宽还原真实窗口 / 切到 Floating / 关闭平铺；确认只在上述时机 dismiss 替身并还原真实窗口，其他操作不误 dismiss。
5. 每步保存截图或短录像，记录当前 Space、窗口 ID、时间；把路径交给 agent 执行对应的 `verify`（本票没有独立 RM case，证据并入替身/`RM-CAPTURE-001` 与人工记录）。
6. 判断标准：不销毁重建、上一帧即时显示、抓图周期内不穿透、dismiss 时机与范围正确。
