# 26: 最终 Final Cutover 与 Swift 删除

**需要构建：** Spool 最终只保留 Swift 菜单栏 App/AppCore/最小 IPC client 和 Rust 非 App 实现；旧 Swift daemon、CLI、业务库与临时双变体机制全部消失，日常构建和测试入口稳定。

Blocked by: 17, 20, 21, 22, 23, 24, 25

Status: resolved

- [x] Rust 成为唯一 daemon/CLI，临时 `swift|rust` backend selector 被删除。
- [x] Swift targets 只保留 `SpoolApp`、`SpoolAppCore`、`SpoolIPCClient` 与 `SpoolAppCoreTests`；旧 `SpoolIPC` server/手写 DTO、Swift `spool`、`SpoolOS`、`SpoolCore`、`SpoolSettings`、`SpoolLuaConfig`、`CLua` 和 Orca 示例删除。
- [x] `Package.swift` 最低版本为 macOS 27，architecture-reset spec、AGENTS、README、hook 与术语文档同步收敛。
- [x] Cargo DAG、`publish = false`、Swift target 集合和“无 Swift 业务 daemon”检查通过。
- [x] Coverage Ledger 49 suites 全部终态且无 `pending`；Swift 测试只剩 App/client，测试数下降由账本解释。
- [x] `scripts/check`、`test-fast`、`test-contract`、`test-e2e`、`test-system` 全绿。
- [x] 真机 smoke 覆盖布局、焦点、浮动、拖动、Space、Reconcile、Rescue、退出复原与 App 启停。
- [x] 最终集成 diff 完成双轴评审；合并后不保留运行时 Swift fallback。

> Implementation is complete. The final double-axis review findings were fixed on
> `rust-core-rewrite/review-fixes`; no runtime Swift fallback remains.

## Answer

最终双轴评审的 12 项均已一次性修复并重新验证：

- product presentation specs 归 `spool-domain`，platform 只做 AppKit 映射；机械 guard 阻止视觉 token 回流。
- App 退出只对 App-owned daemon 发送 30 秒 `.quit` IPC，外部 daemon 保持运行；真实 E2E 覆盖两条路径。
- engine/desktop/capture/ipc/diagnostics 使用显式 category；诊断日志写 subsystem 与 category。
- 已知 RPC 方法使用 typed `RPCMethod` 映射，daemon、hotkey 与 CLI 共享 wire vocabulary；`rpc` 仍保留 custom string。
- `engine_host` 拆为 startup/reconcile/interaction/shutdown/diagnostics/tests；system probe 拆为 interaction/hotkeys/restore/focus-floating 模块。
- pointer input 使用独立 `PointerEventObserving`，不再作为 system event 的默认空实现遗赠。
- E2E desktop seam 去重，CLI 未使用的 `verb` 参数删除。
- `spool status` 显示显示器/Space，并同时暴露 `version` 与 `schema = spool-rpc-v1`。
- `spool-testkit` 提供共享 fake ports、scripted desktop 与 parity harness，仅由 daemon 以 dev-dependency 使用。
- quit 响应写失败不再跳过 socket cleanup/stopped/exit；断连进程测试与 E2E 回归覆盖。
- 真机 probe 安全切换到另一个 Space 并恢复原 Space；隐藏边界使用 helper `NSWindow.orderOut/orderFront` 真实验证；单显示器明确输出 `multi_display_restore=skipped`，不声称为通过。

最终验证：Swift 12 tests / 3 suites，Rust workspace 全绿，`check`、`test-fast`、
`test-contract`、`test-e2e`、`test-system`、`build` 与 pre-commit 均通过；ledger 保持
49 suites、0 pending、0 unexplained `coverage_retained = false`。
