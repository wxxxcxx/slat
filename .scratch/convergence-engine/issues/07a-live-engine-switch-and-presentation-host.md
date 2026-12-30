# 07a: live daemon 切换到 Engine<MacosPlatform> 与 Presentation

Status: claimed
Blocked by: 06 platform-api 拆分与实现包改名
Requires: none

**需要构建：** 把 live daemon 的收敛与呈现路径从旧 `EngineHost`/`StandInHost`/`WindowWriting` 链切到 `slat-engine::Engine<MacosPlatform>` 与 `slat-platform-api::Presentation`：Engine 只认 `place(phase)/hide/show`、`observe_frames` 实际可见帧与 `drain_input`，对代理/约束/居中无感；daemon 不再持有呈现缓存与旧替身宿主；stand-in 宿主运行、控件命中与动作识别迁入 `slat-platform-macos`，动作经 `InputEvent` 回报；保留用户可见行为与既有测试身份。

- [ ] live daemon tick 走 `Engine<MacosPlatform>` 同帧 `observe → core → converge`，旧 `write_desired=false` 路径退出生产运行。
- [ ] `Presentation` 每 tick 全量幂等状态同步、toast 边沿触发；daemon 不留呈现缓存；stand-in controls 命中/动作在实现包内部，经 `InputEvent` 回报。
- [ ] daemon `standin_host` / `engine_host/standins` 运行宿主不再拥有替身生命周期；相关测试迁入实现包或 engine 并更新 ledger。
- [x] 真实替身动画继续走 Engine 逐帧插值 + 实现包逐帧 setFrame；无 NSAnimationContext 飞行/淡入补间。
- [ ] 行为与改造前一致；相关测试与 workspace 守卫通过（未完成 domain 呈现模块删除归 07b）。

## Comments

- 2026-12-31 进度（Status 保持 claimed；live 写入切换与替身宿主迁移未完成）：
  - 已完成（本 commit）：组合根与 daemon 之间的 `Platform` 接缝落地——`PlatformAssembly::platform()` 由 `crates/slat` 的 `MacosAssembly` 经 `slat_platform_macos::build_platform()` 注入 `MacosPlatform`；`EngineHost::new_with_platform` 让 live `Engine<LivePlatform>` 的 `observe_frames`/`snapshot`/`drain_input`/`advance`/`next_deadline` 全部转发到注入的 `MacosPlatform`（`LivePlatform` 仍记录注入 `now`，供假时间测试断言）；`EngineHost::new` 降为 `#[cfg(test)]`，仅在测试/探针里保留旧 `HostPlatform` 适配器。
  - 已完成（本 commit）：`Presentation` 接缝贯通生产路径——`UiPresenters` 改为单一 `Box<dyn slat_platform_api::Presentation>`，`MacosAssembly::presenters` 用 `MacosPresentation::new(backdrop, interaction)` 包装实现包的 Underlay/Floating Overlay 端口；`EngineHost` 不再持有 `BackdropPresenting`/`InteractionPresenting` 两个端口，backdrop/split/slot handle/cursor/clear/retain/toast displays/toast 边沿全部改走 `Presentation::sync_*`/`clear_interaction`/`retain_spaces`/`present_toast`；构造时按 `standin_controls.enabled` 调用 `set_standin_controls_enabled`。daemon 侧的呈现 diff 缓存由 `MacosPresentation` 持有。
  - 既有测试：daemon 测试支持新增 `DualPresentation` 适配器，把 `Presentation` 同步转发回原有 `TestBackdrop`/`RecordingInteraction` 记录假件，保留全部既有测试身份与记录断言（未迁移/删除测试，`test-ledger.toml` 无需更新）。新增 `engine_host::platform::tests::live_platform_forwards_to_the_injected_platform_and_records_advance` 覆盖 `LivePlatform` 转发与注入 `now` 记录。
  - 已由 `fbcd7587` 落地并经守卫复核：替身飞行/淡入逐帧 `setFrame` + `slat_engine` 缓动/透明度数学，`system_standin` 无 `NSAnimationContext`/`CAMediaTimingFunction`/`.animator()`（勾选第 4 项）。
  - 结构化阻塞（需后续实现，未伪造完成）：
    1. `write_desired=true` 的 live 写入切换：`engine_host` 的 desired 状态仅由 core 的 `Effect::Place.frame` 派生，尚未覆盖浮动层、Maximize/Monocle、Slot Profile、窗口规则、Space 重建、park/cover/动画写入序列等用户可见语义；现在打开会让 Engine 写入与旧 `WindowWriting` 布局链产生冲突/回归。需先把 legacy 布局 pass 的需求收敛进 core/desired（或迁移整个 reconcile/写路径），删除 `WindowWriting` 包装器链，再把 `write_desired` 置真。
    2. 旧 `write_desired=false` 路径仍在生产运行（`EngineHost::new_with_platform` 里 `engine_config.write_desired=false`）；live `Engine` 目前真实观察但尚不写窗口。切到 `MacosPlatform::observe_frames` 后 off-screen/隐藏窗口返回 `visible_frame: None`，与 legacy confirmer（`submit_desired_writes` 仍以旧写入提交 pending）的停稳语义只在窗口不可见时不同；写入切换时必须按 spec 的可见帧契约一并重做确认逻辑。
    3. `StandInHost` / `engine_host/standins` 运行宿主（约 4.5k 行 daemon 代码）仍依赖 domain 布局/呈现类型与手势/焦点编排，迁入 `slat-platform-macos` 需要先把三态载体选择、park/unpark、控件命中/动作（`StandInControlsState` + `controls_*`）下沉实现包并把动作以 `InputEvent::ControlAction` 经 `drain_input` 回报；本轮只把 `Presentation::set_standin_controls_enabled` 接到构造配置，控件命中/动作仍在 daemon。
    4. `Presentation` 目前从 daemon 的现有计算点按变化同步（而非每 tick 主动全量重算）：`MacosPresentation` 内部按全量值幂等 diff（已有测试），但把 daemon 现有事件驱动的 `present_backdrop`/overlay 状态机改为每 tick 全量派生需要重排 `overlay_reveal`/手势状态与大量既有事件计数断言。
    5. `ToastSpec` 仍是最小语义形状（`duration_ms` + `fade_ms`）：配置里的 `toast.shadow`/`toast.stroke`/`toast.position` 未经 `Presentation` 传给实现包（`MacosPresentation` 用 domain 默认值补齐，默认行为一致，自定义配置会回落到默认视觉），待呈现规格/配置类型迁入 api/macos 时补齐。
  - 验证：`cargo test --workspace` 全绿（log `/tmp/slat-workspace-07a.log`；daemon 985、domain 452、engine 53、api 24、macos 389+smoke、cli 67、probe 96、slat 15/10/4/1）；`cargo clippy -p slat-daemon -p slat --all-targets`（含 gate 级 `-D warnings`）无新增告警；`./scripts/check-workspace`、`./scripts/check-doc-contracts`、`./scripts/check-file-policy`、`cargo fmt --all`、`git diff --check` 通过；未运行真机测试。
