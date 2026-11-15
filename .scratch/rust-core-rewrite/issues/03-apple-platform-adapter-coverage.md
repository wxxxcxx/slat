# 03 — 确认无 Swift 业务库的 Apple 平台适配路径

Type: research
Status: resolved
Blocked by: —

## Question

Rust daemon 要覆盖当前 `SpoolOS` 与 daemon 所需的 Apple 能力，哪条适配路径风险最低？请逐项核对当前 Swift 使用面，并与稳定的 `objc2`/`accessibility-sys`/Core Foundation/Core Graphics/ScreenCaptureKit bindings 以及旧 Rust 实现比较：

- `NSApplication` `.accessory` 主循环、local/global event monitor；
- Accessibility 窗口枚举、焦点、层级、通知与写入；
- SkyLight 私有函数：窗口约束、Space、层序、窗口排序；
- ScreenCaptureKit 截图、权限与异步 completion；
- AppKit overlay、panel、tracking area、拖拽与鼠标光标；
- Carbon 虚拟键码、全局热键和修饰键。

输出必须列出可直接使用、需要薄 shim、需要自建 binding、当前没有可靠方案的 API，并为高风险项设计最小真机探针。结论必须保持“非 App 生产路径最终不链接 Swift 业务库”的约束。


## Answer

可以走纯 Rust 路径，没有整项“暂无可靠方案”。推荐统一使用 `objc2 0.6.5 / objc2-* 0.3.2` 生态，不引入 Swift bridge：

- AppKit `.accessory`、`NSApplication.run()`、local/global `NSEvent` monitor：`objc2-app-kit` + `block2` 可直接覆盖。
- Accessibility：采用 `objc2-application-services 0.3.2`，优于旧的 `accessibility-sys`；补 `AX*` 字符串常量与 `_AXUIElementGetWindow` 单符号。所有目标设置 messaging timeout（探针目标 0.25s）。
- SkyLight：唯一需自建 binding 的部分。继续使用 `libloading 0.9.1` + `dlsym` 动态加载当前 9 个读符号与 `SLSOrderWindow`，按可选能力 fail-soft；不要直接链接私有框架。层序读取实际来自 `CGWindowListCopyWindowInfo`，不是 SkyLight。
- ScreenCaptureKit：`objc2-screen-capture-kit 0.3.2` + `block2` 可覆盖 `SCShareableContent` 与 `SCScreenshotManager`；PNG 用 `objc2-image-io 0.3.2`。保持后台 worker、2 秒 deadline、权限错误可区分。
- Overlay/tracking/拖拽/光标：`objc2-app-kit` + `objc2-quartz-core`，自定义 NSWindow selector 用 `objc2::define_class!`；无需外部 `.m/.h` shim。
- 全局热键：当前生产实际是 session `CGEventTap`，Carbon 只用 `kVK_*` 常量。继续用 `objc2-core-graphics` 复刻精确匹配、消费事件与 tap re-enable；不切换到 Carbon `RegisterEventHotKey`。

拒绝 `screencapturekit` 与 `carbonhotkey`，因为它们在构建时引入 Swift bridge；`global-hotkey` 只作为后备，会改变当前 CGEventTap 语义。

已在本机 macOS 27 / Rust 1.95 的仓库外临时 crate 中对 AppKit 主循环、事件 monitor、自定义 NSWindow、`NSTrackingArea`、AX observer/属性、CGEventTap/CGWindowList、ScreenCaptureKit completion 与 SkyLight 动态符号完成 `cargo check`。

仍有两个高风险 Gate：

1. SkyLight 私有 ABI 在 macOS 14 与当前系统的可用性、数值稳定性与 fail-soft 行为；
2. Accessibility 对无响应应用的同步调用不会造成不可控阻塞。

必须先通过以下最小真机探针，才能把平台路线视为生产 Go：

- P0-A：`.accessory` + `NSApplication.run()` + local/global mouse-down/up，各至少 20 次，主线程回调，修饰键取 mouse-down，停止后 monitor 移除。
- P0-B：六类 AX 通知、AX↔CGWindowID、读写容差、主 run loop source 生命周期，无响应应用不超过 500ms。
- P0-C：SkyLight 符号逐个 `dlsym`；Space/constraints 与 AX/CG 交叉验证；至少在 macOS 14.x 与当前系统运行；缺失时返回空值而不崩溃。
- P1-D/E：ScreenCaptureKit 权限/迟到回调/连续截图，以及 overlay、tracking、拖拽、光标、CGEventTap 消费与恢复。

Go：P0-A/B/C 在目标系统通过；Go-with-fallback：P1 有明确错误映射；No-Go：SkyLight 无替代且符号缺失，或 AX 同步调用存在不可控长阻塞。

Primary source 证据：当前 `Sources/SpoolOS`/`Sources/SpoolCore` 调用面、`objc2-* 0.3.2` 本地 registry 源码、`74f361f:src/manager/skylight.rs`、`src/platform/input.rs`、`src/overlay.rs`。
