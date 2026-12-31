# 07a2a1: StandInHostPort 接缝扩张

Status: resolved
Blocked by: 07a1b 写意图保真与后台 Space 预布局接入 Engine
Requires: none

**需要构建：** 在 `slat-platform-api` 定义完整的 `StandInHostPort` 语义接缝（覆盖 daemon 当前对 `StandInHost` 的全部调用：present/dismiss/retire、命中测试、parking/rebuild/快照状态、控件能力与事件缓冲等，按语义收口而非逐方法照搬），并让现有 daemon `StandInHost` 实现该 trait；daemon `EngineHost` 改为只依赖 trait 对象/泛型，不改变任何文件位置、不迁移实现、不改现有行为与测试身份。

- [x] `StandInHostPort` 类型与语义定义在 slat-platform-api，api 仍只依赖 core，daemon 不依赖实现包。
- [x] 现有 daemon `StandInHost` 实现 trait，`EngineHost` 仅经 trait 驱动，行为与既有测试全部不变。
- [x] 既有测试身份保留，新增接缝测试；workspace 守卫/公开面更新并通过。
- [x] 不改文件位置、不迁实现（留给 07a2a2）。


## Comments

- 2026-12-31 07a2a1 实现（Status resolved）：
  - 语义接缝：`slat-platform-api` 新增 `StandInHostPort`（present/dismiss/retire/teardown、命中测试与 presented 查询、parking suppression、snapshot/rebuild 状态与 Space 重排、controls 呈现与事件 drain、帧时间线 follow、背景 Space 会话等），值类型（`StandIn`/`StandInContent`/`StandInMode`/`SnapshotTarget`/`ProxyInventory`/`StandInLanding`/`StandInWrite`/`StandInControlsPresentation`/`PresentedStandIn`/`StandInTeardown`/`ParkingSuppressionOwner`/`SpaceReconcileOutcome`/`StandInSpaceRelocation`/`BackgroundPresentationGate` 与 `RgbaPixels`/`WindowScreenshot`）定义在 api 并由 domain 重导出以保留既有公开面与测试身份；api 仍只依赖 core，daemon 不依赖实现包。
  - 宿主实现：daemon `StandInHost` 通过 `standin_host/port.rs` 实现 `StandInHostPort`（含 `ControlGrace` 经 `StandInPresentationSuppression` 绑定）；`StandInPresenter` 与 `StandInHostPorts` 保留；domain 布局 seam 经 `StandInPresenterBridge` 转调 trait，背景 Space 会话经 `PresenterBackedPort` 转调 presenter；KnownSpaces 经 `KnownSpacesFacts` 适配到 `StandInSpaceFacts`。未移动任何文件、未迁移宿主实现（留给 07a2a2）。
  - EngineHost：`EngineHost<D, W, G, S = StandInHost>` / `EngineUiPorts<S>` / `EngineHostDependencies<D, W, G, S>` 仅以 `S: StandInHostPort` 驱动，所有 impl 块泛型化；默认参数保持既有测试签名与测试身份不变。
  - 测试：既有测试身份全部保留；新增 `slat-platform-api` 接缝测试 2 项（默认 settle 语义、trait object 可装箱）、`slat-daemon` 接缝测试 2 项（自定义 `StandInHostPort` 驱动 `EngineHost`、`StandInHost` 实现 trait）。`cargo test --workspace`（`/tmp/slat-cargo.log`：api 27、domain 452、engine 57、daemon 1000、macos 391 等全绿）；`./scripts/check`（含 check-workspace、check-doc-contracts、check-file-policy、check-ledger）通过；`cargo fmt --all`、`git diff --check` 通过；changed crates clippy 无 deny 级告警（仅既有 advisory）。
  - 残余：StandInHost 宿主与测试迁入实现包归 07a2a2；控件命中/动作迁移 07a2b；snapshot worker 07a2c；domain 呈现清理 07b；B 组定时器 08；未运行真机测试。

## Answer

- `slat-platform-api::StandInHostPort` 覆盖 daemon 当前全部 `StandInHost` 用法（生命周期、命中测试、parking/rebuild/snapshot、controls、Space 重排与背景 Space 会话），配套语义值类型留在 api 并由 domain 重导出；api 仅依赖 core。
- daemon `StandInHost` 实现该 trait，`EngineHost` 改为 `S: StandInHostPort` 泛型驱动（默认 `StandInHost` 保留测试身份）；domain 布局 pass 经 `StandInPresenterBridge` 走 trait；未移动文件、未迁实现。
- 既有测试身份保留，新增 api 2 项 + daemon 2 项接缝测试；`cargo test --workspace`、`./scripts/check`、`cargo fmt --all`、`git diff --check`、changed crates clippy 通过；真机未运行。
