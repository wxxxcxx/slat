# 14: 打通 Rust 生命周期壳与真实 Swift App

**需要构建：** 真实菜单栏 App 可以拉起、探测、调用和停止一个只含生命周期能力的 Rust daemon；Rust 与 Swift 变体共享单实例保护，协议类型由 Rust schema 生成。

Blocked by: 13

Status: ready-for-agent

- [ ] Rust daemon 以 `.accessory` + AppKit 主循环运行，独立线程监听 Local IPC，并提供兼容的 `status` 与 `quit`。
- [ ] Rust serde DTO 通过固定 typeshare 生成 Swift `Codable, Sendable` client 类型；生成 drift check 通过。
- [ ] Swift 与 Rust daemon 共享 instance lock、live-socket 检查和 stale cleanup；第二实例明确失败，SIGKILL 后下一次启动可恢复。
- [ ] 真实 SpoolApp 可以自动启动 Rust daemon、发送 `status`、通过菜单 Stop/Start，并在 3 秒超时时显示 not running。
- [ ] `quit` 先写回兼容响应，再清理 socket、记录 stopped 并退出 0。
- [ ] 该切片没有 AX 窗口管理、容器树、Overlay 或窗口写入副作用。
- [ ] 相关 Rust、Swift、协议 fixture、E2E 与 ledger 条目完成。
