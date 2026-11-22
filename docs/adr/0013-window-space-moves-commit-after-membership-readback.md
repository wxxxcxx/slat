# Window-to-Space 移动由一次性 worker 执行且只在 membership 读回后提交引擎状态

> Status: Accepted. 2026-11-22. 部分被 ADR-0019 取代：浮窗显示器迁移与 `movedGeometryFailed` 已删除；`movedFollowFailed` 继续覆盖 Space 与 display move 的 follow 失败。

macOS 的公开 Accessibility API 能改 frame，却不能把第三方窗口改属到另一个 managed Space。可用的 SIP-on 路径是 WindowServer private bridge，它异步执行且没有完成回执；一旦 dispatcher 在当前进程内触发 signal、Objective-C exception 或协议失败，整个 daemon 可能退出。

决定由 `WindowSpaceMoving::move_windows_to_space(&[WindowId], SpaceId)` 保持外部 seam，但具体私有调用只在 Spool 的 same-executable hidden worker 中执行。daemon 负责版本化的一帧请求、完整窗口 ID batch、硬超时、输出上限、kill/reap 和结果分类；Mach-O 解析与 ObjC/SLS dispatch 不得在 daemon 地址空间运行。

私有 worker 的 wire request/reply/event、framing 与 typed event 状态机位于只供内部使用的 `spool-window-space-worker-protocol` crate。`spool-platform` 只消费该协议并实现 capability adapter；其 `window_space_worker` 按进程监督、backend 选择和 Mach-O symbol resolution 拆分，不重新定义 IPC 协议。`scripts/check-workspace` 锁定这一依赖方向与模块集合。

平台移动结果区分 `dispatched`、`unsupported`、`failed` 与 `indeterminate`。worker 在产生任何 dispatch 副作用前完成 capability 与对象准备：bridged symbol、class、initializer 与 ABI 全部可用时选择桥；仅当 symbol/class/initializer 确定缺失且旧 `SLSMoveWindowsToManagedSpace` 可用时才选择 legacy。ABI mismatch 返回 `unsupported`，bridge operation preparation failure 返回 `failed`，二者都不 fallback。backend 选定后，worker 先发出 `started`，此后绝不 fallback。`unsupported` 与 `failed` 只表示 dispatch 开始前没有副作用；`dispatched` 表示 dispatcher 已返回；`indeterminate` 表示 `started` 后发生 signal、超时、输出截断或协议损坏，副作用可能存在。

父进程对 `dispatched` 与 `indeterminate` 都必须执行 membership 读回。只有 batch 中全部窗口都进入目标 Space 才提交源树摘除与目标树接纳。全未命中返回 `failed` 且不修改树；部分命中返回 `partial`，立即置脏执行全局成员对账，不尝试自动反向迁移。全量 membership 移动成功但后续 follow 失败时返回 `movedFollowFailed`；follow 失败会尝试恢复源 Space，Engine 无论平台恢复结果如何都回到源状态并留下诊断。

private dispatcher 是异步入队调用。worker 在 dispatcher 返回后短暂保留 framework、operation 与 WindowServer connection，随后报告 `dispatched` 并退出，避免异步操作随 worker 立即结束而被取消；父进程的硬超时覆盖这段生命周期。

## 考虑过的方案

- **用公开 AX frame 写入跨越显示器边界**：否决。它可以改变坐标，但不改变 Space membership。
- **依赖 SA/Dock 注入或关闭 SIP**：否决。权限和版本成本与 Spool 的 SIP-on 产品边界冲突。
- **继续在 daemon 内直接调用 private dispatcher**：否决。ABI 预检无法隔离运行时 signal、ObjC exception 或进程崩溃。
- **worker 未发 `started` 也按 `indeterminate` 处理**：否决。无法证明 dispatch 已开始；这会把明确的启动或 capability 失败误报为可能的副作用。
- **bridge 已开始后失败再尝试 legacy**：否决。第二次 private dispatch 会在未知副作用上叠加新副作用，无法安全对账。
- **bridge 调用一返回就提交**：否决。异步操作可能在之后失败，用户会看到虚假的成功和错误布局。
- **partial 时自动迁移回源 Space**：否决。第二次异步副作用可能造成更多闪烁，且仍不能提供原子保证。

## 后果

- 平台层的四种结果具有明确副作用边界；用户命令仍以 `unsupported`、`failed`、`partial` 与 `moved` 等 Engine 结果呈现。
- 每次迁移只向 worker 提交一个完整 batch，不按窗口重试。
- 真机验证必须覆盖单窗口 move/restore 的 membership 读回；多窗口 split 子树与跨显示器 follow 分别由后续 ticket 验证。缺少第二块显示器或多个 Space 时只能记录 `BLOCKED`。
- bridged symbol/class/initializer 缺失时，worker 只在 legacy 完整可用时降级；ABI mismatch 在 dispatch 前返回 `unsupported`，不尝试 legacy，也不影响其他命令运行。
- worker 生命周期、signal、timeout 与协议损坏的确定性进程级测试必须证明 supervising process 继续存活。
- legacy fallback 的直接测试只允许由 bridge capability 明确 unavailable 触发；ABI mismatch、bridged preparation failure 和任何 `started` 后的失败都不得进入 legacy。
