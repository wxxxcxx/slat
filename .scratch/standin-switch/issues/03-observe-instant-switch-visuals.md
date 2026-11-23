# 03: 真机观察即时切换无闪烁

**需要构建：** 在真实 macOS 会话中观察容器跨过 Snapshot Proxy 边界，以及从替身恢复真实窗口；确认没有桌面空帧、窗口跳动或可见淡入淡出，并确认替身视觉规格（含叠在截图上的应用图标徽标，ADR-0025）未退化。

Blocked by: 01（先显示真实窗口再撤销替身）, 02（关闭替身窗口的系统动画）

Requires: macos-27, physical-input, visual-observation

Status: ready-for-human

Type: task

- [ ] 使用真实 pointer 与可见 AppKit 窗口触发 real → Snapshot Proxy。
- [ ] 使用真实 pointer 与可见 AppKit 窗口触发 Snapshot Proxy → real。
- [ ] 覆盖无截图的 Snapshot 占位（`Snapshot(None)`，原 Icon-Only Proxy 已按 ADR-0025 删除）；如环境无法稳定触发，记录 BLOCKED 原因而不是 PASS。
- [ ] 保存截图或短录像及运行 run ID、commit、环境事实。
- [ ] 人眼确认两个方向均无桌面空帧、窗口跳动、系统淡入淡出或非预期焦点转移。
- [ ] 人眼确认圆角、遮罩与阴影与既有 presentation spec 一致。
- [ ] 将结果写入 `## Answer` 与 feature evidence；没有观察到的项目必须保持 BLOCKED / UNVERIFIED。

## Comments

- 本票是 human-required，不接受自动测试代替像素与闪烁判断。
