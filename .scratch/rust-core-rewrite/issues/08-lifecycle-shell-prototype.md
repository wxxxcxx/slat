# 08 — 原型验证 Rust daemon 生命周期壳

Type: prototype
Status: resolved
Blocked by: 02, 03, 04

## Question

做一个最小、一次性的 Rust 原型，验证首切需要的完整生命周期骨架：

1. Rust 进程在 `.accessory` 模式运行 AppKit 主循环；
2. 独立线程或事件源监听现有 UDS；
3. 实现兼容的 `status` 与 `quit` 请求；
4. 阻止第二个 daemon 占用 socket；
5. Swift `SpoolApp` 能拉起、探测、调用和停止它；
6. schema 生成版本、诊断日志、超时与异常退出路径有可观察证据；首切不改变 wire envelope 来传递协议版本；
7. 无容器树、无窗口管理副作用。

原型要记录可直接沿用的代码/依赖、不可用假设、真机证据和与 Swift 当前行为的差异。


## Answer

**结论：Rust daemon 生命周期壳可行，可以作为首个迁移切片。**

完整结论、源码、生成协议和原始日志见 [`evidence/08-lifecycle-shell/results.md`](../evidence/08-lifecycle-shell/results.md)。

已验证：

- `objc2` + `objc2-app-kit` 进入 `.accessory` + `NSApplication.run()`。
- Rust 独立线程监听 UDS；socket mode 为 `0600`。
- `status` 返回当前兼容字段；`quit` 返回 `{status: "shutting_down", unrestored: 0}`。
- 第二实例被 `flock` 拒绝；`SIGKILL` 留下 stale socket，下一次启动能安全清理并恢复。
- 使用当前 `SpoolIPC`/`SpoolAppCore`/`SpoolApp` 临时副本（唯一差异是隔离 socket 路径）验证：App 自动拉起 daemon、探测、发送 `status`；菜单 Stop Daemon 发送 `quit` 并关闭 socket；Start Daemon 可再次启动；Quit Spool 正常退出。
- 6 秒延迟 server 触发 App 现有 3 秒超时，菜单回落为 `Daemon: not running`。
- fixed typeshare 1.13.4 从 Rust DTO 生成 Swift `Codable, Sendable` 类型；`swiftc -typecheck` 和临时再生成的 drift check 均通过。首切 wire envelope 未增加 protocol-version 字段。
- 原型的日志包含 `start`、`appkit_ready`、`ipc_ready`、`rpc_received`、`rpc_answered`、`stopped` 等结构化阶段。

关键差异：在这个 headless accessory shell 中，仅调用 `NSApplication.stop()` 没有可靠结束主循环。可靠路径是先写回 `quit` 响应，再移除 socket、记录 `stopped`，最后由 listener 清理线程 `exit(0)`；这与当前 Swift daemon 的最终退出策略一致。

原型没有 AX、窗口枚举/写入、容器树、Overlay、截图或配置，因此没有任何窗口管理副作用。`/tmp/spool.sock` 当时被一个无关的长期 Python 进程占用，原型没有触碰它；Swift App 集成测试使用隔离 socket 的源码副本。该证据边界已记录在 `results.md`。

收尾 `swift test`：447 tests / 49 suites 通过。生产代码未修改。
