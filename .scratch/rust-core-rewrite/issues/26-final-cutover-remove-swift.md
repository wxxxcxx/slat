# 26: 最终 Final Cutover 与 Swift 删除

**需要构建：** Spool 最终只保留 Swift 菜单栏 App/AppCore/最小 IPC client 和 Rust 非 App 实现；旧 Swift daemon、CLI、业务库与临时双变体机制全部消失，日常构建和测试入口稳定。

Blocked by: 17, 20, 21, 22, 23, 24, 25

Status: ready-for-human

- [x] Rust 成为唯一 daemon/CLI，临时 `swift|rust` backend selector 被删除。
- [x] Swift targets 只保留 `SpoolApp`、`SpoolAppCore`、`SpoolIPCClient` 与 `SpoolAppCoreTests`；旧 `SpoolIPC` server/手写 DTO、Swift `spool`、`SpoolOS`、`SpoolCore`、`SpoolSettings`、`SpoolLuaConfig`、`CLua` 和 Orca 示例删除。
- [x] `Package.swift` 最低版本为 macOS 27，architecture-reset spec、AGENTS、README、hook 与术语文档同步收敛。
- [x] Cargo DAG、`publish = false`、Swift target 集合和“无 Swift 业务 daemon”检查通过。
- [x] Coverage Ledger 49 suites 全部终态且无 `pending`；Swift 测试只剩 App/client，测试数下降由账本解释。
- [x] `scripts/check`、`test-fast`、`test-contract`、`test-e2e`、`test-system` 全绿。
- [x] 真机 smoke 覆盖布局、焦点、浮动、拖动、Space、Reconcile、Rescue、退出复原与 App 启停。
- [ ] 最终集成 diff 完成双轴评审；合并后不保留运行时 Swift fallback。

> Implementation is complete. The final double-axis review is intentionally left to the integration orchestrator, per the dispatch instructions.
