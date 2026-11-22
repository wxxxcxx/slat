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
