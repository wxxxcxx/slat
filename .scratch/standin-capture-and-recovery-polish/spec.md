# Retain Last Snapshot on Capture Failure & Trace Silent Stand-In Dismissal (`Item 210`)

## 1. 背景与问题

实测新版 `spool`（`cf4efc79`）在系统切换 Space 期间仍出现替身「先消失、切回后过一会才重新出现」：
1. **截图失败清空成空白**：切 Space 期间 ScreenCaptureKit 偶发 `Failed to start stream`，`standin_host/engine.rs` 的 `capture_failed` 直接调用 `Blank` 清空已显示的有效截图，导致画面变空；
2. **静默 `retire`/`dismiss` 无诊断**：`retain_presented`、`forget_windows_from_other_spaces_and_dismiss` 等路径静默移除替身且不打任何诊断，导致现场难以追踪 window 1751 是何时从 `presented_rects` 消失的；
3. **切回 Space 1 后延迟恢复**：`recover_missing_visible_standins` 与 `space_rebuild` 未在首次 `SpaceChanged` 可见切回时即刻完成恢复（或受限导致多秒延迟）。

## 2. 修复规格

1. **截图失败保留上一次有效截图（不清 `Blank`）**：
   - 在 `crates/spool-daemon/src/standin_host/engine.rs` 的 `capture_failed` 分支：若该替身已呈现在屏（`presented_rects` 有记录）且已有有效截图（或已有呈现内容），**不再调用 `StandInContent::Blank` 清空图片**，改为保留上一次有效截图（仅记录有界诊断日志），等窗口回到可见 Space 或下一次刷新周期后台静默重试截图；仅当该替身从未有过截图时保持当前占位。
2. **静默 `retire`/`dismiss` 路径补齐诊断与根因防呆**：
   - 在 `retain_presented`（`standin_host/engine.rs`）、`forget_windows_from_other_spaces_and_dismiss`（`standins/floating.rs`）及 `reconcile/mod.rs` / `transition/host.rs` 中静默调用 `dismiss`/`retire` 的路径补齐有界 `Notice` 诊断（包含 `window`、`reason`）。
   - 检查 `retain_managed_standins`（`standins/floating.rs:176-185`）与 `forget_windows_from_other_spaces_and_dismiss`：确认切走 Space 1 时不会错误地把非当前 Space（但仍在 `KnownSpaces` 中受管）的常驻替身从 `presented_rects` 中 `retire` 掉！
3. **切回可见 Space 即刻恢复**：
   - 确保 `SpaceChanged` 切回可见 Space 时的首次 reconcile 即刻完成缺失替身检查与恢复，不产生多秒延迟。

## 3. 验证策略
- 确定性测试：
  - 截图失败（`capture_failed`）时已呈现的替身保留上一张截图（不调用 `Blank`）；
  - 切走 Space 1 时 `retain_managed_standins` 不错误 `retire` Space 1 的常驻替身；
  - 静默 `retire`/`dismiss` 路径发出明确诊断；
  - 全量 7 条确定性门禁通过，双向登记 `RM-STANDIN-REAPPEAR-001`（`待人工验收`）。
