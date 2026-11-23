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

## Answer

### 2026-11-23 真机执行（prepare 完成，人工观察未执行）

执行 commit `4f644ac25c93bf7f638aba37234b7e0fddac7cf8`（clean worktree），macOS `27.0.1` build `26A434`，arm64，单显示器（1470×956），Accessibility 与 Screen Recording 均 granted。

自动侧已完成的准备：

- `./scripts/build`：PASS，`.build/product/spool` 与 `SpoolApp` 已 stage。
- 守护进程：`spool status` 显示 `/tmp/spool.sock` 上有一个 daemon（Managed Windows 4）。但它是 18:39 从 `target/debug/spool` 起的既有进程（旧于本轮合并的提交），本次 `.build/product/spool run` 因 lock 被占用**未能启动**。因此人工观察必须在把 daemon 换成当前构建之后进行，否则看到的是旧行为。
- `./scripts/real-machine-regression prepare RM-VISUAL-002 --json`：run `20261123T222420-79539`，manifest `PREPARED`，instructions `.build/real-machine-regression/20261123T222420-79539/human-instructions.md`，evidence dir 同目录 `evidence/`。

未执行：真实 pointer 触发 real→Snapshot Proxy 与反向、`Snapshot(None)` 占位、截图/录像、人眼闪烁与 presentation spec 判断。因此本票**没有**任何 PASS；`visual-observation` 仍为人工项。

### 给 owner 的逐步操作清单

1. 保持 `.build/product/spool run` 运行（或让 App 拉起 daemon），确认 `spool status` 为 active。
2. 准备一个可以在容器边界内外来回调整的 AppKit/Chrome 窗口，让它成为受管平铺 Slot，并记住容器最小尺寸。
3. **real → Snapshot Proxy**：用真实鼠标把容器边界缩到小于窗口最小尺寸，观察窗口切入替身态的那一帧：不得出现桌面空帧、窗口跳动、系统淡入淡出或焦点转移；替身应显示截图并由应用图标徽标叠加（居中、定比、不超过 48pt）。
4. **Snapshot Proxy → real**：把容器边界放大回可容纳真实窗口，观察替身撤销与真实窗口显现：真实窗口必须先显示再撤替身，不得闪桌面或闪回替身。
5. **占位态**：如能稳定构造 `Snapshot(None)`（尚无截图的替身），观察它不显示陈旧图像、不闪烁；无法稳定构造就记录 `BLOCKED` 原因。
6. 输出现象：截屏或 3–10 秒录屏，记录时间、窗口 ID、当前 Space；把文件路径交给 agent 执行
   `./scripts/real-machine-regression verify RM-VISUAL-002 --result pass|fail|blocked --evidence <path> --json`。
7. 判断标准：两个方向都无空帧/跳动/淡入淡出/意外焦点转移；圆角、遮罩、阴影与 `spool-domain::presentation` 既有 spec 一致；替身徽标可见。
