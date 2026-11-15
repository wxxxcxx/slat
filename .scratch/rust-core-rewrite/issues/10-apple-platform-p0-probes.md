# 10 — 真机执行 Apple 平台 P0 Go/No-Go 探针

Type: task
Status: resolved
Blocked by: —

## Question

执行 ticket “确认无 Swift 业务库的 Apple 平台适配路径”确定的 P0 探针，给平台迁移路线一个可签字的事实裁决：

- P0-A：Rust `.accessory` + `NSApplication.run()` + local/global mouse-down/up；
- P0-B：AX 权限、六类窗口通知、AX↔CGWindowID、读写验证与无响应应用超时；
- P0-C：SkyLight 当前所需符号、Space/constraints 交叉验证、失败降级与 macOS 14/当前系统覆盖。

需要记录环境（OS build、架构、权限状态）、探针源码/命令、原始输出、通过/失败项，以及 Go / Go-with-fallback / No-Go 结论。探针源码可以是一次性产物，不得迁入生产。P1-D/E 可另开后续 ticket，不阻塞本 P0 裁决。


## Answer

**裁决：当前 macOS 上 Go；产品级无条件 Go 仍待 macOS 14 运行态复验。**

完整证据与可复现的一次性 Rust 探针保存在 [`evidence/10-apple-p0/results.md`](../evidence/10-apple-p0/results.md)，原始日志、`Cargo.toml`、`Cargo.lock`、`run-p0.sh` 与 `src/main.rs` 同目录保存。

环境：macOS 27.0.1 / build 26A434 / arm64；Rust 1.95.0；Accessibility 已授权。

### P0-A

- `.accessory` 设置后进入 `NSApplication.run()`。
- local mouse-down / mouse-up：21 / 21。
- global mouse-down / mouse-up：21 / 21。
- 21 次 local mouse-down 均保留 `cmd+alt`。
- 结束后成功移除 local/global monitor 并清理 helper。

### P0-B

- AX 权限、position/size 写入和读回容差全部通过；position 从 `(900,508)` 写到 `(950,220)`，size 从 `(400,272)` 写到 `(520,300)`，读回一致。
- `_AXUIElementGetWindow` 返回的 ID 与 helper 的 `NSWindow.windowNumber()` 一致。
- `AXRaise`、`AXMain`、`AXFocused` 均成功。
- helper 观察到 Created / Moved / Resized / Destroyed 四类通知。
- 真实 TextEdit 文档窗口观察到 Miniaturized / Deminiaturized / Destroyed；Miniaturized 后 `AXMinimized=true`，deminiaturize 写回后为 `false`。自建无 bundle helper 不产生 mini/demini 通知，因此后续真机验收必须包含真实 app 文档窗口。
- 无响应 helper 的 AXWindows 调用在 255ms 返回 `AXError(-25204, cannotComplete)`，低于 500ms 门槛。

### P0-C

- 当前所需 9 个读取符号和 `SLSOrderWindow` 均可通过 `dlsym` 获取。
- active Space 位于 managed display Space 集合；探针窗口报告同一 active Space。
- constraints 为 min `(320,200)`、max `(900,700)`、current `(480,352)`；连续 101 次读取稳定。
- 缺失符号的 fail-soft 分支已实现，但本机没有缺失符号条件，未以真实故障触发验证。

### 证据边界

- 只在本机 macOS 27 运行；macOS 14 运行态未测，因此新开 ticket “在 macOS 14 复验 Apple P0 兼容门”。
- `SLSOrderWindow` 只验证符号存在，没有改其他进程窗口层级；当前生产路径也不需要该调用。
- 探针是一次性 primary source，不迁入生产 target。
- 开工前与收尾后 `swift test` 均为 447 tests / 49 suites 通过；收尾日志为 `17:57:47`。
