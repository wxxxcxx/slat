# Ticket 02: 替身视觉模式分离（`Transition` / `Resident`）与截屏失败无图占位

- Status: blocked
- Blocked by: 01-eui-park-unpark-only
- Requires: none
- Evidence: none

## 目标

为替身窗口引入显式视觉模式 `StandInMode::{Transition, Resident}`，使过渡期替身以「原样清晰截图、无模糊、无红绿灯、无顶部遮罩带」呈现，常驻替身保留原有样式；并在截屏失败时显式清空图片层、以无图占位态照常呈现替身（不复用过期旧图）。

## 范围

1. `spool-domain::standin`：
   - 定义 `StandInMode { Transition, Resident }`，在 `StandInPresenter` 的呈现接口（或内容/配置参数）中显式传递模式。
   - 在 `StandInContent` 中明确区分「有图（`Snapshot(WindowScreenshot)`）」「保留当前图/等待截图（`Pending` 或显式区分）」与「截屏失败无图占位（`Blank` / 显式清空）」，避免截屏失败时静默复用过期旧帧。
2. `spool-platform::system_standin`：
   - `Transition` 模式：强制使用清晰原图（不模糊）、隐藏 `controls_view`（红绿灯）与 `band_view`（顶部遮罩带），保留圆角/阴影/边框使视觉接近原窗口。
   - `Resident` 模式：保持现有模糊、红绿灯与遮罩带行为。
   - 截屏失败/无图占位：显式清空 `snapshot_view` 图片内容（不显示旧图），仅显示干净的替身窗口背景占位。
   - 严格保持「只 hide 不 retire，仅真实窗口销毁时 retire」。
3. `spool-daemon::standin_host`：
   - 透传并维护每个受管替身当前的 `StandInMode`（支持同一替身在 `Transition <-> Resident` 间平滑切换，不销毁重建窗口）；
   - 截屏请求返回 `PermissionDenied` / `Unavailable` 时记录可见诊断并下发无图占位态（`Blank`），不复用 `last_screenshots` 里的旧图。
4. 确定性单测：
   - 验证 `Transition` 隐藏红绿灯/遮罩带且不模糊、`Resident` 显示红绿灯/遮罩带；
   - 验证 `Transition <-> Resident` 切换只更新样式不 retire 窗口；
   - 验证截屏失败时清空图片、不复用旧截图且记录诊断。

## 不做

- 本票不改变哪些动作走替身动画（留待 Ticket 03 / 04）。
- 不修改 `spool-ipc` 或 `.scratch/standin-animations/spec.md`。

## 验收标准

- [ ] `StandInMode::{Transition, Resident}` 贯穿 `spool-domain` → `spool-daemon` → `spool-platform`。
- [ ] `Transition` 模式下清晰无模糊、无红绿灯、无遮罩带；`Resident` 模式保持既有外观。
- [ ] 截屏失败时清空图片层显示无图占位替身，不复用旧图且诊断可见。
- [ ] `cargo fmt --check`、`cargo test --workspace`、`./scripts/check`、`./scripts/check-workspace`、`./scripts/check-file-policy` 全绿。
