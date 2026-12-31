# 07a2c: Snapshot worker 与 runtime 迁入实现包

Status: ready-for-agent
Blocked by: 07a2b2 ControlGrace 与控件动作确认/回退链下游收口
Requires: none

**需要构建：** 把 daemon `snapshot_worker`（约 1k 行 + 1.1k 测试）、`SnapshotCoordinator`、`SnapshotRuntime` 与 worker 事件迁入 `slat-platform-macos`；把 snapshot runtime 接缝类型上提到 `slat-platform-api`/domain，`PlatformAssembly` 增加工厂；daemon 不再拥有截图 worker 调度与呈现缓存；保留行为与测试身份。

- [ ] snapshot_worker/runtime/coordinator 与测试迁入实现包；daemon 无截图 worker 调度与呈现缓存。
- [ ] 接缝类型在 api/domain，PlatformAssembly 可装配；tick 调度仍经 Platform::advance/next_deadline。
- [ ] 相关测试迁移并记 ledger；行为与全量测试通过；真机项登记待人工验收。
