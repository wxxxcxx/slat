# 07a2: StandInHost/controls 迁入实现包与每 tick 全量状态派生

Status: claimed
Blocked by: 07a1b 写意图保真与后台 Space 预布局接入 Engine
Requires: none

**需要构建：** 在 live 写入已由 Engine 驱动后，把 daemon `standin_host` / `engine_host/standins` 的替身运行宿主与控件命中/动作识别迁入 `slat-platform-macos`，控件动作经 `InputEvent::ControlAction` 回报；daemon 每 tick 全量派生 desired/presentation 状态（无呈现缓存、无事件驱动旁路）；补齐 ToastSpec 配置字段（shadow/stroke/position）从 domain/config 到实现包的语义传递；保留行为与测试身份。

- [ ] daemon 不再持有 StandInHost/stand-in 生命周期与控件命中/动作；动作经 InputEvent 回报。
- [x] 每 tick 全量幂等派生 desired 与 presentation 状态；daemon 无呈现缓存。
- [x] ToastSpec 完整配置语义传递到实现包（shadow/stroke/position 等）。
- [ ] 相关测试迁移并记 ledger；行为与全量测试通过。
- [ ] 真机行为等价（配置 Toast 样式实际呈现、每 tick 全量派生下的替身/浮层/光标/Toast 行为）：待人工验收（未运行真机）。

## Comments

- 2026-12-31 进度（Status 保持 claimed；StandInHost/controls 迁移未完成，已回退半成品迁移）：
  - 已完成（`529524d4` + `69a3c09c`）：
    - ToastSpec 全量语义接缝：`slat_platform_api::ToastSpec` 扩展为完整声明（color/background/background_alpha/corner_radius/padding/shadow/stroke/duration/fade/position/top_inset/edge_inset/stack_gap/font_size_ratio/min_font_size/line_height_ratio/width_ratio/easing），daemon `engine_host::toast_api` 把 config 解析出的 `ToastPresentationSpec` 逐字段映射过接缝，`MacosPresentation` 经 `presentation_host::toast_seam` 原样还原为 domain spec，不再用默认值补齐；测试 `commands::toast_scenes::the_configured_toast_style_reaches_the_presentation_seam` 与 `presentation_host::tests::toast_presentation_carries_the_full_configured_style` 覆盖 duration/position/shadow/stroke 等穿越。
    - 每 tick 全量幂等呈现派生：`EngineHost::on_tick_at` 与 `converge_desired_geometry_at` 在 Engine converge 后调用 `sync_presentation_state(now)`（`engine_host::presentation::derivation`），每 tick 重新派生 known spaces 保留、每显示 Toast 窗口、每个可见 Space 的 Split Handles、当前 Space backdrop + Slot Drag Handle 与指针光标；实现包 `MacosPresentation` 内部对全量值做幂等 diff 后才转发，daemon 不留呈现缓存。`present_backdrop` 改为复用同一 `derive_backdrop_presentation` 入口；`overlay_reveal` 新增 `present_slot_from_current_stack` 让 tick 派生复用本 tick 已刷新的 occluder 快照，不增加 WindowServer 读。desired 继续由每 tick/每次 converge 的 `derive_desired_state` 全量派生。
    - 文件形状：`529524d4` 让 4 个生产文件超过 500 行硬上限，`69a3c09c` 按语义拆分（`engine_host/presentation/derivation.rs`、`engine_host/toast_api.rs`、`presentation_host/toast_seam.rs`，`StandInProxyCarrier` 移入 macos `presentation.rs`），既有测试身份全部保留（macos 391 不变），`scripts/check-file-policy` 通过。
  - 未完成（结构性阻塞，逐条）：
    1. `StandInHost` 运行宿主本体（daemon `standin_host/` 约 2.5k 行 + 测试约 2.7k 行）仍由 daemon 持有：`EngineHost` 字段 `standins: StandInHost` 有约 100 处布局/过渡/交互/Space/帧动画调用；约 38 个 daemon 测试文件直接以 `StandInHost::new(StandInHostPorts{...})`/`for_test`/`with_snapshots` 构造真实宿主并用 `RecordingEngineStandIns` 等假 presenter 断言宿主内部状态（`presented`、`deferred_snapshot_targets`、`parking_suppressed`、Space 重建等）。宿主移入 `slat-platform-macos` 后，daemon（含 dev-dependency）不能依赖实现包（`scripts/check-workspace` 边界），这些测试要么改为经 `Platform`/`Presentation` 声明式假件断言，要么随宿主迁到 macos 并在 daemon 侧用 fake 宿主替身重写；需先定 daemon↔实现包的宿主接缝（trait seam 放 `slat-domain`/`slat-platform-api` 还是彻底消除 `EngineHost.standins`）。
    2. 控件命中/动作（daemon `engine_host/standins/controls*.rs` 约 1.5k 行）仍耦合 `StandInHost::hit_test/presented`、`StandInControlCapabilities` AX 读、z-order guard 与 `ControlGraceWriter`/`WindowWriting` 动作分发；迁入 macos 需要 `MacosPlatform` 直接拥有/共享同一个宿主实例以在 `drain_input` 产出 `InputEvent::ControlAction`，而生产当前有两条 presenter 路径：`MacosAssembly::platform()` 内 `build_platform()` 自建 `StandInProxyCarrier`（默认 spec），daemon `EngineHost` 另持 `assembly.standin_presenter(配置 spec)` 建出的 `StandInHost`。合并为一个由实现包持有的宿主会影响引擎布局 pass 的 `StandInPresenter` 调用与 `Place`/carrier 选择，属于 07a/07b 的载体边界调整，需同期改。
    3. `snapshot_worker`（约 1k 行 + 1.1k 测试）与 `SnapshotCoordinator`、`ResizeCompletion`/`SnapshotWorkerEvent`/`SnapshotRuntime` 仍在 daemon 内部；迁到 macos 需先把 snapshot runtime 接缝类型上提（domain/platform-api）并在 `PlatformAssembly` 增加工厂（当前 worker 依赖 `LoopWake`/desktop/capture/diagnostics 装配）。
  - 尝试过但已回退：上一轮把 `standin_host`、`snapshot_worker` 与 `controls` 文件复制/改 import 进 `slat-platform-macos`（未接线、`slat-domain/src/standin/runtime.rs` 草拟了 `StandInHost` trait、`ControlGrace` 移到 `slat-platform-api`），该半成品在 daemon 删文件后无法编译且造成约 6k 行死代码/未接线测试，已整体回退；本票不保留半成品脚手架。
  - 验证（最终树 `69a3c09c`，`convergence-engine/integration` 已是 HEAD 祖先，无需合并）：`cargo test --workspace` 全绿（log `/tmp/slat-workspace-07a2.log`；daemon 998、domain 452、engine 57、macos 391、api 25、cli 67、probe 96、slat 10/4/1、其余 0-test targets）；`cargo clippy -p slat-daemon -p slat-platform-macos -p slat-platform-api --all-targets` 无 deny 级告警（仅既有 advisory lines/complexity/shadow）；`./scripts/check-workspace`、`./scripts/check-doc-contracts`、`./scripts/check-file-policy`、`./scripts/check-ledger --worktree`、`cargo fmt --all`、`git diff --check` 通过；未删除/改名既有测试。未运行真机测试。
