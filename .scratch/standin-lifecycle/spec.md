# Stand-In Lifecycle 规格

> **Status:** `ready-for-human`（01 实现已完成待收尾，只剩 02 号票的真机人工验收）

> 决策来源：ADR-0021「替身切换采用先覆盖后撤离的即时次序」、ADR-0014「事件路径不得观察自身或阻塞输入」、ADR-0011「引擎拥有 presentation」、`.scratch/standin-spaces/issues/11-preserve-stand-ins-across-space-switches.md`。

## 问题陈述

在 Rust 核心引擎与 `EngineHost` 对账路径中，切换 Space 时存在两类破坏替身生命周期的问题：

1. 非活动 Space 上的窗口在 WindowServer 中 `is_on_screen` 为 `false`，`reconcile_membership` 对所有已初始化 Space 无差别执行 `live.is_layout_writable()` 检查，导致切到 Space B 时把 Space A 的窗口从树中移除并触发 `retain_managed_standins()` 销毁替身；同时 `ManagedStandIns` 未区分当前可见 Space，可能继续在后台对隐藏 Space 抓图并调用 `orderFrontRegardless()`。
2. 切回原 Space 时如果替身被销毁过就只能先重建再等截图；`snapshot_worker::finish_resize` 仍残留 500ms `sleep(10ms)` + `live_window` 回读轮询；把已停放的平铺窗口切到 Floating 或关闭平铺时也缺少先放回真实窗口再撤销替身的收敛路径。

## 解决方案

- **Space 切换不销毁替身**：替身窗口继续通过 `Transient | IgnoresCycle`、非 `CanJoinAllSpaces` 绑定所属 Space，由系统隐藏/显示；`reconcile_membership` 对非当前 Space 保留 `is_on_screen == false` 但仍正常开启且未最小化/全屏/隐藏的窗口（`LiveWindow::is_layout_writable_ignoring_on_screen`）。
- **切回立即显示上一帧并在后台截图后替换**：离开 Space 时 `ManagedStandIns::set_visible_windows` 只暂停后台截图 worker 注册并屏蔽不可见期间的 `Ready` 呈现，保留 `StandInWindow` 与缓存的上一帧截图；切回 Space 时原替身窗口由系统立即显示上一帧，worker 以新 generation 重新注册并在新截图返回后就地替换。
- **收敛 `dismiss` 触发集合**：`dismiss` / `dismiss_all` 只在真实窗口消失（关闭/最小化/隐藏/全屏/跨 Space 移走）、被还原（容器恢复真实窗口或切到 Floating）、或平铺关闭（Toggle off / Stage Manager 暂停 / shutdown）时发生；`retain_managed_standins` 只保留 `tiling_window_ids()`，切到 Floating 或关闭平铺时先发出真实窗口恢复写入再撤销替身。
- **不做回读，幂等收敛**：移除 `snapshot_worker::finish_resize` 的 500ms `live_window` 轮询回读；交互布局恢复写入被拒绝时不提前覆写 `LayoutMemory`，收敛由 dirty 触发的 `LayoutPass` 幂等重复写入完成。

## 票据

- [01 — 保留跨 Space 替身生命周期、上一帧即时显示与无回读收敛](issues/01-preserve-standins-across-spaces.md)
- [02 — 真机观察跨 Space 替身隐藏/显示与上一帧恢复](issues/02-observe-standin-space-lifecycle.md)（`ready-for-human`，待人工验收）
