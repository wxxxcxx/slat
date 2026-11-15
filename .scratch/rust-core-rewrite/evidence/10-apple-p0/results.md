> **Scope update (2026-11-15):** The maintainer later removed macOS 14 runtime support from this migration, so the macOS 14 follow-up is out of scope. This document remains the primary source for the current-host P0 evidence.

# Apple P0 真机探针结果

## 结论

**Go（当前 macOS）：Rust 路径通过 P0-A/B/C。**
macOS 14 后续被维护者移出范围；本次 macOS 27.0.1 P0 证据即当前支持范围的运行时证据。

## 环境

- macOS 27.0.1，build 26A434，arm64
- rustc / cargo 1.95.0
- Accessibility：`AXIsProcessTrusted() == true`
- 运行时间：2026-11-15 17:56:38–17:57:03 +08:00

## P0-A：AppKit 主循环与鼠标事件

`p0-a-final.log`

- `.accessory` 设置成功后进入 `NSApplication.run()`。
- local mouse-down / mouse-up：21 / 21。
- global mouse-down / mouse-up：21 / 21。
- 21 次 local mouse-down 均保留 `cmd+alt`。
- 结束后移除 local/global monitor，并终止 helper。

## P0-B：Accessibility

核心探针：`p0-b-core-final.log`；真实 AppKit 对照：`p0-b-external-final.log`。

- AX 权限可用。
- `_AXUIElementGetWindow` 返回的 window ID 与 helper 的 `NSWindow.windowNumber()` 一致。
- AX position：`(900,508) -> (950,220)`，读回一致。
- AX size：`(400,272) -> (520,300)`，读回一致。
- raise / main / focused 均返回 `AXError(0)`。
- helper 观察到 `AXWindowCreated=1`、`AXWindowMoved=1`、`AXWindowResized=1`、`AXUIElementDestroyed=1`。
- 自建 NSWindow 没有产生 Miniaturized/Deminiaturized；真实 TextEdit 文档窗口产生 `mini=1`、`demini=1`、`destroyed=1`，说明 binding 可用，限制属于探针载体而不是 AX API。
- 无响应 helper 的 AXWindows 调用在 255ms 返回 `AXError(-25204, cannotComplete)`，低于 500ms 门槛。

## P0-C：SkyLight 私有 ABI

`p0-c-final.log`

- 10 个当前所需符号全部加载，包括 `SLSOrderWindow`。
- 1 块显示器、4 个 managed Space；active Space `1` 位于 managed 集合中。
- 探针窗口报告的 Space 是 active Space。
- constraints：min `(320,200)`、max `(900,700)`、current `(480,352)`。
- 连续 101 次 constraints 读取完全一致。
- 失败降级代码路径已实现，但当前系统没有缺失符号可触发，因此“缺失符号返回空值”本轮未以真实缺失条件运行。

## 证据边界

1. macOS 14 运行态未测；只能在当前 macOS 27 上签 Go。
2. 自建 helper 的 Miniaturized/Deminiaturized 通知与真实 app 不一样，后续验收必须包含至少一个真实文档窗口。
3. `SLSOrderWindow` 只验证符号存在，没有用它改变其他进程窗口层级；当前生产也不需要该调用。
4. 本目录是 ticket 的一次性 primary source，不得迁入生产 target。
