# 07a2c: Snapshot worker 与 runtime 迁入实现包

Status: resolved
Blocked by: 07a2b2 ControlGrace 与控件动作确认/回退链下游收口
Requires: none

**需要构建：** 把 daemon `snapshot_worker`（约 1k 行 + 1.1k 测试）、`SnapshotCoordinator`、`SnapshotRuntime` 与 worker 事件迁入 `slat-platform-macos`；把 snapshot runtime 接缝类型上提到 `slat-platform-api`/domain，`PlatformAssembly` 增加工厂；daemon 不再拥有截图 worker 调度与呈现缓存；保留行为与测试身份。

- [x] snapshot_worker/runtime/coordinator 与测试迁入实现包；daemon 无截图 worker 调度与呈现缓存。
- [x] SnapshotRuntime/SnapshotWake/事件类型在 slat-platform-api；`PlatformAssembly::snapshot_worker` 装配；宿主 `refresh_if_due`/`next_deadline` 仍由 tick 驱动。
- [x] snapshot_worker 测试迁入 macos（refresh/worker/support）；ledger/守卫/全量测试通过；真机项待人工验收。


## Answer

- `snapshot_worker` 生产实现与测试整体迁入 `slat-platform-macos/src/snapshot_worker`（mod/types/refresh/worker/tests）；daemon 删除 `snapshot_worker` 模块。
- `SnapshotWake` 上提 `slat-platform-api`，`ThreadedSnapshotWorker` 通过 `with_wake(Arc<dyn SnapshotWake>)` 唤醒 tick；`PlatformAssembly::snapshot_worker` 由 `crates/slat` 装配，daemon wiring 注入 `DaemonWake` 适配 `LoopWake`；`slat-platform-api` 为 `Arc<dyn DiagnosticsReporting + Send + Sync>` 增加转发 impl。
- `SnapshotCoordinator` 已在 macos 宿主；snapshot 运行时接缝类型在 api，`refresh_if_due`/`next_deadline` 仍由 tick 驱动。
- 守卫/白名单/EXPECTED_PUBLIC_FACADE 同步；`cargo test --workspace` 全绿（`/tmp/ws-07a2c.log`），`check-workspace`、`check-file-policy`、`check-ledger` 通过；未运行真机（待人工验收）。
