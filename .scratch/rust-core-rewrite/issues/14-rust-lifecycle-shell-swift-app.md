# 14: 打通 Rust 生命周期壳与真实 Swift App

**需要构建：** 真实菜单栏 App 可以拉起、探测、调用和停止一个只含生命周期能力的 Rust daemon；Rust 与 Swift 变体共享单实例保护，协议类型由 Rust schema 生成。

Blocked by: 13

Status: resolved

- [x] Rust daemon 以 `.accessory` + AppKit 主循环运行，独立线程监听 Local IPC，并提供兼容的 `status` 与 `quit`。
- [x] Rust serde DTO 通过固定 typeshare 生成 Swift `Codable, Sendable` client 类型；生成 drift check 通过。
- [x] Swift 与 Rust daemon 共享 instance lock、live-socket 检查和 stale cleanup；第二实例明确失败，SIGKILL 后下一次启动可恢复。
- [x] 真实 SpoolApp 可以自动启动 Rust daemon、发送 `status`、通过菜单 Stop/Start，并在 3 秒超时时显示 not running。
- [x] `quit` 先写回兼容响应，再清理 socket、记录 stopped 并退出 0。
- [x] 该切片没有 AX 窗口管理、容器树、Overlay 或窗口写入副作用。
- [x] 相关 Rust、Swift、协议 fixture、E2E 与 ledger 条目完成。


## Answer

已完成 Rust lifecycle shell 与真实 Swift App 的共享基础。

- `spool-platform` 提供 AppKit `.accessory` 主循环、共享 `flock(LOCK_EX | LOCK_NB)` 与主线程 GCD dispatch；`spool-daemon` 的 UDS listener 只把请求值通过 channel 送入主线程 pump，再写回响应。
- `status` 返回兼容的 daemon/version/tiling/count/focus 字段；`quit` 在响应写出后移除 socket、记录 `stopped` 并 `exit(0)`。SIGKILL 留下的 stale socket 会在下一次无 live listener 时清理。
- Rust serde DTO 仍是唯一协议源；typeshare 1.13.4 生成物现已进入 `SpoolIPC` 编译，手写代码只保留 `RPCValue`、client/socket helper、兼容 initializer 与 lock。
- Swift 与 Rust 变体使用同一 `<socket>.lock`、live-socket probe 和 stale cleanup；第二实例明确非零退出。
- 真实 staged `SpoolApp` 会拉起 sibling Rust `spool run`、请求 `status`，并通过 isolated UDS 验证；AppCore 菜单测试覆盖 Start、Stop（30 秒 quit timeout）和普通 RPC 3 秒超时后显示 not running。
- `scripts/test-e2e` 不再返回 exit 2；它顺序构建 Swift/Rust 变体并执行 lifecycle、shared lock、SIGKILL recovery 与真实 App 拉起测试。`spool-domain` 仅 seed 后续共享的 `Point`/`Size`/`Rect`，未实现后续 ticket 业务。

验证证据：

- 开工前 `swift test --package-path .`：447 tests / 49 suites 通过。
- `./scripts/test-fast`：Rust tests + Swift 451 tests / 51 suites 通过。
- `./scripts/test-contract`：Rust fixture 7 + UDS transport 3，Swift round-trip 与 generated drift 通过。
- `./scripts/test-e2e`：Rust lifecycle、second-instance、quit ordering、SIGKILL stale recovery、Swift/Rust shared lock、真实 SpoolApp auto-launch/status/quit 通过。
- `./scripts/check`：格式、lint、workspace façade/DAG/Apple 边界、typeshare drift、ledger 与 13 个 hook 自测通过。
- `./scripts/test-system`：仍按 ticket 16 边界返回 exit 2；本 ticket 不新增 AX/容器/Overlay/window 写入，因此该层不作为通过证据。

真机边界：自动 E2E 覆盖真实 AppKit accessory 进程、真实 UDS 和 App 自动拉起；菜单 Start/Stop 与 3 秒超时状态转换由 AppCore 的注入式进程/RPC seam 确定验证。未用 AX 自动点击菜单栏，也未把 fake transport 当作 AppKit/TCC 系统 probe。

### Review follow-up

`quit` 响应写失败时不再 `continue` 跳过清理。进程回归测试与 E2E 用 debug-only 响应延迟让客户端在读响应前断开，验证 restore exactly once、socket cleanup、`stopped` 日志和 exit 0 仍全部发生。
