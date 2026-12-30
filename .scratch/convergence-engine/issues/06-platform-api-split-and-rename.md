# 06: platform-api 拆分与实现包改名

Status: resolved
Blocked by: 05 Engine 时间线与插值（fake Platform 验证）
Requires: none

**需要构建：** 把 ports/observation/window facts 类型迁入 slat-platform-api；把 slat-platform 改名为 slat-platform-macos 并实现 Platform 原语（先桥接既有实现），保持替身/park/toast/overlay 与呈现策略在该 crate 内。daemon 去掉对 macos 实现的直接依赖，改由 slat 二进制装配实现；同步全部 Cargo 依赖方、testkit（依赖 core + api）、workspace 守卫（新依赖集、路径白名单、Apple token/unsafe 隔离、实现包内部原语与呈现单向依赖）与测试台账。

- [x] daemon 不再直接依赖实现包，改由组合根装配；api 只依赖 core；macos 实现包最终不依赖 domain（过渡：仍依赖 domain 的呈现/截图/替身模块，ticket 07 吸收后移除）。
- [x] 依赖实现包与引用旧 crate 名的 4 个产品/工具 crate 与 testkit 全部迁移并通过编译。
- [x] check-workspace 的 EXPECTED_DEPS、路径白名单与 Apple 边界守卫同步更新并通过。
- [x] 行为不变，相关 crate 测试与守卫通过。

## Answer

- **api 拆分**：`slat-domain` 的 `ports/`、`observation.rs`、`window/`（facts/filter/limits）定义迁入 `slat-platform-api`；随类型一起迁入的还有 `pointer.rs`、`KeyModifiers`、`SpaceSwitchAnimation`、`StandInControl`/`ControlAvailability`/`StandInControlCapabilities` 与 `HotkeyStartReport`。`slat-domain` 仅保留兼容 re-export 模块（ticket 09 解散时删除）。`observation` 的 `dirty_reason` 映射按分层移入 `slat-engine`（`ObservationDirtyReason` trait，测试迁至 `crates/slat-engine/src/tests/observation.rs`）；`WriteAxes`/`Reach` 复用 api 已有枚举（`WriteAxes` 补 `Default`）。`slat-platform-api` 仍只依赖 `slat-core`。
- **实现包改名 + Platform 桥接**：`crates/slat-platform` 改名为 `crates/slat-platform-macos`（包名 `slat-platform-macos`，crate 标识 `slat_platform_macos`），新增 `MacosPlatform` 实现 `slat_platform_api::Platform`，逐方法桥接既有 `SystemDesktop`/`SystemWindowWriter` 原语（异步 snapshot 闸门与 `advance` 状态机留 ticket 07，行为与旧 `HostPlatform` 一致）。daemon 的 `level_dispatch` 路由移入实现包，由 `build_presenters` 返回 `BackdropPresenting`/`InteractionPresenting` 端口；`SystemEventObserving` 增加 `set_on_handover_event` 默认方法。
- **组合根装配**：`slat-daemon` 新增 `PlatformAssembly`/`MainDispatch`/`ObservationSources`/`UiPresenters` 接缝；`LifecycleConfig`、wiring、单 tick loop、热键与退出信号全部经该接缝注入。`crates/slat/src/macos_assembly.rs` 实现 `PlatformAssembly` 装配 `slat-platform-macos`，`slat-daemon` 的 Cargo 依赖不再包含实现包。
- **依赖方**：`slat-cli`、`slat-system-probe`、`slat` 改用 `slat-platform-macos`；`slat` 增加 `slat-domain`/`slat-platform-api` 直接依赖；`slat-testkit` 改为只依赖 `slat-core` + `slat-platform-api`（不再需要过渡的 `slat-domain`）。`slat-platform-macos` 仍过渡依赖 `slat-domain`（`Capture`、presentation/standin/toast/overlay 规格与旧端口类型），待 ticket 07 吸收呈现模块后移除，符合规格的“最终不依赖 domain”。
- **守卫**：`scripts/check-workspace` 更新 `EXPECTED_DEPS`、`PUBLIC_FILE_ALLOWLIST`、`EXPECTED_PUBLIC_FACADE`、Apple token/`unsafe`/build.rs 路径守卫（`slat-platform-macos`）、worker 边界与 `domain` 依赖检查；新增 `check_platform_implementation_boundary()` 按原语/呈现模块分类强制单向依赖（所有实现包顶层模块必须归类）。`scripts/real-machine-regression` 与 `test-real-machine-preflight.py`、`scripts/test-e2e.py`、`scripts/test-real-machine-doc-contracts.py` 同步新路径与包名；`AGENTS.md` 更新旧包名示例。
- **测试台账**：`.scratch/rust-core-rewrite/test-ledger.toml` 中 `crates/slat-platform/` 路径改为 `crates/slat-platform-macos/`，`window`/`observation` 相关条目改指 `crates/slat-platform-api/src/window/`、`crates/slat-platform-api/src/observation.rs` 与 `crates/slat-engine/src/tests/observation.rs`。
- **验证**：`cargo test --workspace` 全绿（log `/tmp/slat-workspace-test-06.log`；api 24、engine 44、domain 452、daemon 984、macos 380、testkit 3、cli 67、probe 96、slat 15）；`./scripts/check-workspace`、`./scripts/check-doc-contracts`、`./scripts/check`、`cargo fmt --all -- --check`、`git diff --check` 通过。
