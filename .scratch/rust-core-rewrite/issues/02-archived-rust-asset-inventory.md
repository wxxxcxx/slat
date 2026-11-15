# 02 — 盘点旧 Rust 实现中可复用的资产

Type: research
Status: resolved
Blocked by: —

## Question

提交 `74f361f` 中被删除的 Rust 实现，哪些基础设施可以安全复用于当前 i3 容器树版本，哪些必须拒绝？请按模块盘点：

- AppKit 主循环、`.accessory` 启动、事件监听与运行线程模型；
- Accessibility、CoreGraphics、SkyLight、ScreenCaptureKit 等平台桥；
- Local IPC、JSON 类型、CLI、daemon 生命周期、单实例与退出；
- Lua 嵌入、配置读取、日志与诊断；
- 测试工具、探针和构建脚本。

对每项给出可复用性判断、依赖/许可证风险、与当前 Swift 行为的差距，以及建议的源码/提交引用。不要迁移生产代码，也不要把旧滑动列模型带入结论。


## Answer

先纠正提交关系：`74f361f` 是旧 Rust 的最后一个完整功能快照；`a55d5b5` 把 Rust 树移入 `archive/`；`ff164a4` 才真正删除它。

**优先复用（条件移植）**

- AppKit：沿用“先设置 `.accessory`、再进入 `NSApplication.run()`”的顺序；复用旧 `EventLoopWaker` 的“IPC 后台线程唤醒主线程”模式，但首切先匹配当前 Swift 的 `NSApplication.run()`。
- Accessibility/CoreGraphics：复用 `accessibility-sys`/`objc2-core-graphics` 的类型签名、错误码、AXObserver 主 run loop 生命周期和原生探针经验；值模型与窗口事实必须按当前 `WindowObserving`、`WindowFactChange`、`WindowServerBounds` 重写。
- SkyLight：只参考旧 `74f361f:src/manager/skylight.rs` 中当前需要的读取符号；新实现继续用 `dlopen` + optional function pointer，不直接链接私有框架，并只覆盖当前 `SkyLightBridge.swift` 已用子集。
- Local IPC：优先移植旧 `crates/local_ipc/src/lib.rs` 的 `flock` 单实例、0600/0700、symlink/socket ownership 检查、`getpeereid` 同 UID 校验、bounded deadline 和安全测试矩阵。路径与 JSON wire 必须保持当前契约，不复制旧 postcard/version 7/bootstrap。
- 生命周期/诊断：复用 `RunId` 与 starting/waiting/running/stopping/stopped/setup_failed 的字段思路，输出到当前 OSLog 体系。
- 测试工具：旧 Local IPC 安全测试可改写复用；独立 ObjC/C 原生窗口、AX、Space、坐标、权限探针可继续作为真机验收工具。

**必须拒绝**

- 旧滑动列 `WindowSet`、`LayoutPlan`、旧 Action/Operation 与 `exit_restore`；
- Bevy App/ECS、旧 schedule、旧菜单栏、Bar、Column Tabs、Deck；
- 旧 postcard wire、`PROTOCOL_VERSION = 7`、旧 bootstrap 与旧 `shared_types`；
- 旧资源型 CLI 命令树；
- LuaJIT、`Lua::unsafe_new`、`spool.setup/bind/on/run`、Lua 热重载、loadable module 与 `spool script`；
- 旧 `build.rs` 直接添加 private framework 搜索路径、launchd/Nix/release 工程。

**没有旧资产可复用**：ScreenCaptureKit 在旧 Rust 中只出现在研究文档，没有任何生产实现；必须按当前 `SystemCapture.swift` 的权限、后台执行与 2 秒回调超时行为重新实现。

旧实现依赖图包含 407 个 locked packages 且以 Bevy 为核心；许可证总体低风险，但不能把该依赖图带入新 daemon。当前 Swift 的 447 tests / 49 suites 仍是行为 oracle。

关键源码证据：`74f361f:src/platform.rs`、`src/ecs.rs`、`src/manager/app.rs`、`src/manager/skylight.rs`、`src/lifecycle.rs`、`crates/local_ipc/src/lib.rs`、`src/lua/runtime.rs`、`src/log_store.rs` 与 `examples/native_window_probe/`。
