# 07a2a2: StandInHost 宿主实现迁入实现包

Status: claimed
Blocked by: 07a2a1 StandInHostPort 接缝扩张
Requires: none

**需要构建：** 在 `StandInHostPort` 接缝稳定后，把 daemon `standin_host/` 运行宿主与测试迁入 `slat-platform-macos` 并实现同一 trait；合并生产两条 presenter 路径让实现包拥有唯一宿主实例；daemon 只经接缝驱动，删除 daemon `standin_host/`；行为与既有测试身份保留（测试迁入实现包或改为接缝语义测试），更新 ledger/守卫。

- [ ] 实现包拥有唯一 StandInHost 实例并实现 StandInHostPort；daemon `standin_host/` 删除。
- [ ] 生产两条 presenter 路径合并；daemon 不依赖实现包。
- [ ] 测试迁移并记 ledger；行为与全量测试通过；真机项登记待人工验收。

## Comments

- 2026-12-31 直接实现前置切片（Status: claimed）：把 `SnapshotRuntime` trait 与 `ResizeCompletion`/`SnapshotWorkerEvent` 语义类型上提到 `slat-platform-api`（新增 `snapshot.rs`，含 `Rc<RefCell<T>>` 转发实现），daemon `snapshot_worker` 与 `standin_host/runtime.rs` 改用 api 类型；测试通过、check-workspace 通过。宿主本体迁移与 daemon `standin_host/` 删除仍未完成。

- 2026-12-31 直接实现进度（Status: claimed）：
  - 把 `standin_host` 运行宿主实现（background/events/host/parking_lease/port/presenter/snapshot_coordinator/space/space_rebuild + test_support）迁入 `slat-platform-macos`，`StandInHost`/`StandInHostPorts` 公开导出并实现 `StandInHostPort`；daemon 生产 `standin_host` 实现文件删除，`standin_host.rs` 只保留语义桥接/接口重导出；生产 daemon 通过 `PlatformAssembly::standin_host(StandInHostInit)` 由 `crates/slat` 装配实现包宿主，`EngineHost` 默认端口在非测试下为 `Box<dyn StandInHostPort>`；`PlatformAssembly`/`macos_assembly`/`wiring` 同步；新增 `bind_control_grace` 泛型抑制接口。
  - 为保留既有测试身份，daemon `standin_host/tests` 暂留 daemon，daemon 增加 **dev-dependency** `slat-platform-macos`（feature `test-support`）并更新 workspace 依赖守卫；macos 宿主测试支持方法（`for_test`/`wire_default_test_ports`/`with_*`/检查钩子）公开并改为无 slat-testkit 本地 noop。
  - 验证：`cargo test --workspace` 全绿（日志 `/tmp/ws-07a2a2c.log`）；`./scripts/check-workspace` 通过；`cargo fmt --all`。尚未完成：把 daemon `standin_host/tests` 迁入实现包并去掉 daemon dev-dependency；合并生产两条 presenter 路径（`MacosPlatform` carrier 与宿主 presenter 目前仍是两个 `SystemStandInPresenter` 实例，不满足「唯一 StandInHost/presenter 实例」验收）；真实实现包集成测试与 ledger 迁移。
- 2026-12-31 继续直接实现（Status 保持 claimed）：
  - 合并生产 presenter 路径：`MacosPlatform` 的 `StandInProxyCarrier` 改为持有共享 `Rc<RefCell<Box<dyn StandInHostPort>>>`，`MacosAssembly::standin_host` 构造唯一宿主实例并返回共享句柄，`PlatformAssembly::platform(standin_host)` 把同一句柄注入 `build_platform`；carrier 的 present/dismiss 直接驱动该宿主的 trait 方法，不再自建第二个 `SystemStandInPresenter`。`slat-platform-api` 为 `Rc<RefCell<T>>` 增加 `StandInHostPort` 转发实现（`presented_all` 收集为 owned iterator）。
  - 清理守卫/告警：macos 公开面与模块守卫同步；移除未使用 import；daemon snapshot_worker 测试专用重导出加 cfg(test)。
  - 验证：`cargo test --workspace` 全绿（日志 `/tmp/ws-07a2a2e.log`）；`./scripts/check-workspace` 通过；`cargo fmt --all`。
  - 仍未完成：daemon `standin_host/tests` 约 2.7k 行既有宿主测试仍在 daemon 经 dev-dependency `slat-platform-macos`(feature test-support) 驱动 macos 宿主，尚未迁入实现包或改写为接缝测试；因此 daemon 仍有实现包的 dev-dependency（生产依赖已去除）。真实实现包集成测试与 test ledger 迁移待做。
- 2026-12-31 继续直接实现：把 daemon `standin_host/tests` 全部 40 项宿主测试迁入 `slat-platform-macos`（`standin_host/tests`），本地化 `test_support_ids` 助手与测试用 `ControlGrace`，替换为 api 的 `SnapshotRuntime`/`ResizeCompletion`/`SnapshotWorkerEvent`；macos dev-dependency 增补 `slat-testkit`；daemon 删除 `standin_host/tests` 目录与测试模块声明。验证：`cargo test -p slat-platform-macos standin_host` 40 passed；`cargo test --workspace` 全绿（`/tmp/ws-07a2a2f.log`）；`./scripts/check-workspace`、`./scripts/check-ledger` 通过。剩余：daemon `engine_host` 测试仍经 dev-dependency `slat-platform-macos`(test-support) 使用真实宿主，未改为接缝 fake（生产依赖已无实现包）。
