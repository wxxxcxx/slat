# 02 — 聚焦气泡跟随焦点所在显示器的 Space

Status: resolved
Blocked by: —

Type: task

## 目标

当键盘焦点落在副屏窗口时，气泡围绕该窗口所在的可见 Space 渲染，不继续围绕主屏旧焦点；后续对账不能因为主屏的 `currentSpace` 未变而把状态拉回主屏。

## 背景

2026-11-14 真机双屏：主屏显示 Space A，副屏显示 Space B；Chrome 位于 Space B。系统前台和 AX 焦点都已经是 Chrome，但 Spool 只在当前树里查找焦点窗口，因此仍把焦点留在 Space A 的 Finder；气泡也不会围绕 Chrome。

修复前回归测试在 0.08 秒内失败：`focusedWindowID` 为 Space A 的 Finder，而不是被系统聚焦的 Space B Chrome。

## 修复

- `FocusController.checkAndUpdateFocus` 在全部 Known Space 中定位 AX 焦点窗口；命中后把当前树切到该窗口所属 Space。
- `ScreenGeometry.target(for:in:)` 按 `SpaceID` 选择当前显示它的显示器；气泡和点击命中的几何都以该 Space 的显示器为准。
- `WindowModel` 记录活动显示器上次观察到的 `currentSpace`。只有该值真正变化时才触发 Space 切换，避免焦点切到副屏后下一个 tick 又被拉回主屏。
- 目标树首次建立时也使用该 Space 所属显示器的 `visibleFrame`。

## 测试

- 两个显示器分别显示 Space A / B，AX 焦点在 B 的 Chrome；焦点采纳后以及再跑一趟调度仍保持在 Chrome。
- 当前树属于 Space B、活动显示器仍报告 Space A 时，`FocusBackdrop` 使用 Space B 显示器的几何，不落到 Space A。
- `swift test`：311 tests / 54 suites 全绿。

## 真机验收

2026-11-14 重启新 daemon 后，在双屏环境连续 5 次切换 Finder ↔ Chrome，5/5 均为绿。Chrome 因最小尺寸大于容器而处于 stand-in 代理态：真实窗口 `#29606` 被停放，可见 layer-0 代理为 `(746,-519,465,507)`，layer-1 气泡为 `(740,-525,477,519)`，气泡正确包住可见代理。

## Answer

根因是聚焦路径把“当前树”误当成“系统焦点所属树”：它只在当前 Space 查找 AX 焦点窗口，且气泡几何固定取进程的活动显示器。叠加上 `pendingSpaceChange()` 的强制相等比较，即使一次切换成功，下一次 tick 也可能把副屏焦点拉回主屏。修复后焦点树、Space 到显示器的几何，以及活动屏 Space 的变化检测使用同一条多屏焦点语义。
