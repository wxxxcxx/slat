# 03: 收敛引擎抽出

Status: resolved
Blocked by: 02 约束进 core、达成位置由 core 算与接口骨架
Requires: none

**需要构建：** 把期望台账、写入停稳确认器、替身时间线状态机与 domain 的 reconcile 调度/动画数学（easing、interpolate）收进独立 slat-engine。Engine 提供同帧两段入口：observe(now) 返回平台快照就绪度、批量可见帧采样与输入；daemon 用私有身份注册表翻译快照、编排 core 后派生 DesiredState（全 PlatformWindow，只用 frame）；converge(now, &desired) 推进写入、插值、确认、台账并调用 platform.advance(now)。now 由 daemon 注入，迁移模块不得自读时钟；过渡期保留旧窗口写入适配层，用户可见行为不变。

- [x] live `engine_host` 路径消费 `WorldFacts` 的绑定 `SizeConstraints`（含快照闸门约束测量），约束变化经 `apply_facts` 生效。
- [x] Engine 不持有 LogicalWindowId，台账与 settle 报告全程只认 PlatformWindow；daemon 注册表是唯一翻译点，Engine 看不到 core 的逻辑 ID。
- [x] 假时间步进可复现：稳定偏差记 Stable、不逐 tick 重发 place；假停稳防护、目标直接 Landed、预算耗尽 Unstable。
- [x] 迁移模块 now 均为注入参数；同帧 observe→core→converge 顺序成立。
- [x] 迁移的写入确认器与期望台账测试保留原测试身份；reconcile 调度与动画数学测试迁到 engine 侧。
- [x] 行为与改造前一致，相关测试通过。

## Answer

- `slat-engine` 独立持有收敛状态：
  - `write_settlement`（写入停稳确认器，键为 `PlatformWindow`，原 6 个测试名原样迁入）、
  - `ledger`（期望台账与 `ShadowDiffStats`，键为 `PlatformWindow`，原 4 个台账测试名原样迁入）、
  - `reconcile`（`DirtyReason`/`DirtyMark`/`ReconcileScheduler`/`ReconcileGate`/`ManualReconcileOutcome` 及 `PassOrigin`，原 7 个调度测试名原样迁入）、
  - `animation`（`ease_out_cubic`/`interpolate_frame`，原 2 个动画数学测试名原样迁入）、
  - `timeline`（逐帧时间线状态机 `FrameTimeline`：注入 `now`、重定向续飞、端点精确落 frame、`next_deadline`）、
  - `Engine<P: Platform>` 两段入口：`observe(now)` 返回 `ObservationReport`（快照就绪度、待确认句柄的批量可见帧、输入，且不写窗口）；`converge(now, &desired)` 推进写入/插值/确认/台账并调用 `platform.advance(now)`，返回 `ConvergenceReport`。提供 `wake`/`next_deadline`。
- 假时间测试（`crates/slat-engine/src/tests/engine.rs`）：`fake_time_target_match_resolves_landed_on_first_round`、`fake_time_false_settlement_guard_keeps_pending_while_at_before_then_lands`、`fake_time_stable_deviation_settles_stable_without_reissuing_place`、`fake_time_budget_exhaustion_resolves_unstable`、`fake_time_timeline_interpolates_and_lands_exact_target`、`engine_calls_platform_advance_and_wake_marks_state`。
- daemon 侧：`EngineHost` 持有 `Engine<HostPlatform<D, W>>`；`HostPlatform` 是临时 `Platform` 适配器（`place` 委托旧 `WindowWriting`），`WindowWriting` 链保留，行为不变；`now` 由 `on_tick`/`on_tick_at(now)` 注入，同帧顺序为 `observe → core/world-facts → converge`。`WindowIdentityRegistry` 新增 `PlatformWindow` 生成/翻译映射，是 daemon 与 Engine 之间唯一翻译点（Engine 内无 `LogicalWindowId`）。
- live `engine_host` 约束路径：`engine_host/world.rs` 在快照闸门测量活跃窗口的绑定 `size_limits`、构造 `WorldFacts`（含 `constraints`）并调用 `CoreMachine::apply_facts`，父层由 core 的 `Effect::Place.frame` 派生 `DesiredState`；`RegistryReader` 将快照闸门/`apply_facts` 接受的约束提供给 layout 预览并记录本 pass 的 live facts；新增 `live_reconcile_consumes_world_facts_binding_constraints_through_apply_facts` 覆盖初始约束与约束变化经 `apply_facts` 生效。
- 守卫与台账：`scripts/check-workspace` 更新 `EXPECTED_DEPS`（domain→engine 临时依赖、daemon→engine/platform-api）、`PUBLIC_FILE_ALLOWLIST`、`EXPECTED_PUBLIC_FACADE`；`.scratch/rust-core-rewrite/test-ledger.toml` 记录写入确认器/期望台账/reconcile/动画数学测试迁移；`scripts/real-machine-regression` 路径表加入 `crates/slat-engine/`。
- 验证：`cargo test --workspace` 全绿（log `/tmp/slat-workspace-test.log`）；`cargo clippy --workspace --all-targets -- -D warnings ...` 通过；`./scripts/check` 全部通过。
