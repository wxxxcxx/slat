# 排查：在非第一个 Space 的全屏窗口操作时跳回第一个 Space

Status: investigating（第三次尝试；前两轮因推理网关 524 中断，成果未落盘）
Date: 2026-11-23
Branch: `wxxxcxx/spool-space-jump`

## 用户报告

在其他 Space（非第一个 Space）的**全屏窗口**里操作时（例如点菜单），有时会自动跳回**第一个 Space**。

## 已知线索（上一轮遗留，尚未验证）

上一轮读过 / 初步看过、结论未落盘的文件：

- `crates/spool-platform/src/system_standin.rs`（替身窗口 NSWindow、level、collectionBehavior）
- `crates/spool-platform/src/focus_backdrop.rs`
- `crates/spool-platform/src/system_desktop.rs`（`SpaceSwitching`）
- `crates/spool-platform/src/skylight.rs`
- `crates/spool-platform/src/system_window_writer.rs`
- `SpoolApp` 的 AppDelegate

已 grep 过的关键词：`fullScreen`、`collectionBehavior`、`activate`、`CGSSet*`。

**主导假设**：Spool 自己的窗口（替身、焦点遮罩、popover）在某个不活跃的 Space 上
order front / 提升 level / 触发 activate，把 WindowServer 拉回那个 Space。

**待说清的关键问题**：

1. 这条链上到底哪一步会移动当前 Space：
   - `NSWindow.orderFrontRegardless`
   - `collectionBehavior` 的 `canJoinAllSpaces` / `moveToActiveSpace`
   - `NSRunningApplication.activate`
   - CGSSpace 私有 API
2. 为什么只在**全屏窗口**里操作时发生？

## 已有相关 spec（待读）

- `.scratch/space-isolation/spec.md` + issues `01-focus-backdrop-per-space`、`02-focus-backdrop-follows-focused-space-display`
- `.scratch/standin-spaces/spec.md` + issues `01-standin-hidden-from-mission-control`、`11-preserve-stand-ins-across-space-switches`
- `.scratch/floating-layer/spec.md`
- `.scratch/focus-navigation/spec.md`

## 计划 / 待做实验

- [ ] 读上述 spec，确认既有设计对 Space 归属的约定
- [ ] 定位所有窗口创建处的 `collectionBehavior` / `level` / `orderFront*` / `makeKeyAndOrderFront` / `activate`
- [ ] 定位 fullscreen 相关分支（是否对全屏窗口做了特殊处理）
- [ ] 区分两类"跳 Space"：`activate` 引起的系统自动切换 vs CGSSpace 显式切换
- [ ] 确定"只在全屏"的机制解释

## 排除项

（待补）
