# slat-daemon 瘦身审计

- 审计基线：`603cd815`（`main`，工作树中仅新增本审计文件，不改代码）
- 审计范围：`crates/slat-daemon/src` 全部 `.rs`；交叉检查 `slat-platform-api`、`slat-platform-macos`、`slat-core`、`slat-engine`
- 行数口径：`find <crate>/src -name '*.rs' | xargs wc -l`；测试文件单列（路径含 `/tests/`、文件名 `tests.rs`、`*_tests.rs`、`action_tests.rs`、`persistent_tests.rs` 等）。任务给出的平台包行数与本次实测有少量时点差异，本表按审计基线实测。
- 证据检索：`rg`、`ast-grep`/结构查询与逐文件阅读；所有结论给出 `文件:行号`。

## 0. 体量与结论摘要

| crate | 生产行数 | 测试行数 | 合计 | 文件数 |
|---|---:|---:|---:|---:|
| `slat-core` | 5,712 | 3,728 | 9,440 | 50 |
| `slat-engine` | 2,209 | 2,237 | 4,446 | 20 |
| `slat-platform-api` | 23,112 | 16,722 | 39,834 | 196 |
| `slat-platform-macos` | 30,558 | 13,242 | 43,800 | 201 |
| `slat-daemon` | **28,566** | **54,138** | **82,704** | **302** |

`slat-daemon` 的 82,704 行中，生产代码只占 28,566 行（132 个文件），54,138 行（170 个文件）是测试。生产代码仍然大量保留旧架构层：

1. **业务决策泄漏**：`engine_host/rules`、`space`、`maximize`、`floating`、`execute`、`interaction`、`world` 仍在决定规则动作、Space 成员/移动、Maximize/Monocle 退出、浮动几何、Slot/Split 手势和 desired 目标（例如 `engine_host/maximize/monocle.rs:39`、`rules/bookkeeping.rs:266`、`space/moves.rs:34`、`interaction/drag.rs:10`、`engine_host/world.rs:196`）。
2. **呈现/替身逻辑泄漏**：daemon 仍持有 `InterruptibleLayoutPresentation`、`FrameAnimationSpec`、`OverlayReveal`、`SlotDragState`/`SplitHandleFollow`、Toast 场景和完整呈现推导（`engine_host.rs:181-346`、`presentation/derivation.rs:22`、`toast.rs:138`、`overlay_reveal/reveal.rs:225`、`standins/controls_actions.rs:105`）。`slat-platform-macos` 已有 `StandInHost`，但 daemon 仍有一层 139 行的 `StandInPresenterBridge` 和 1,025 行 `standins/*` 适配/控制确认逻辑。
3. **接口层承接了旧 domain**：`slat-platform-api` 的 `legacy/` 有 171 个文件、34,910 行（含测试 14,? 行；生产 29,? 行），`legacy/mod.rs:43-196` 把 `LayoutEffect`、`WindowTileState`、`KnownSpaces`、`NativeAnim`、`SplitDividerHover`、Toast 视觉常量等全部重新导出。它名为接口层，实际保留旧业务/呈现实现。
4. **重复定义与重复实现并存**：核心已有 `compute_placement`（`slat-core/src/protocol/layout.rs:34`），API 仍有 `evaluate_window_state`/`WindowTileState`（`legacy/layout/containment.rs:11,52,64`）；API 与 daemon 各有一套 Toast 类型和翻译（`presentation.rs:173,311` vs `legacy/presentation/toast/text.rs:69`/`spec.rs:167`，以及 `toast_api.rs:10,45`）；API 的 `FloatingLayer` 逐方法转发 `CoreFloatingLayer`（`legacy/floating/layer.rs:10-127` vs `slat-core/src/floating.rs:26-122`）。
5. **死代码**：`crates/slat-daemon/src/semantic` 1,978 生产行 + 1,634 测试行，仅 `lib.rs:29-31` 挂载并标注 `#[cfg_attr(not(test), allow(dead_code))]`；`rg -n 'crate::semantic|semantic::' crates/slat-daemon/src --glob '!semantic/**'` 无生产引用。

行数不是目标。下面按职责归类，优先是归位与删重复，不是压行数。

## 1. 模块清单表（生产代码，按职责目录分组）

> 行数合计：28,566 行（132 个生产文件）；测试合计 54,138 行（170 个测试文件，单列于表末）。同一目录按职责拆分时，证据中列出具体文件与符号；子目录中各文件行数见附录 A。

| 模块路径（`crates/slat-daemon/src/` 下） | 行数 | 分类 | 判定依据（具体函数/类型与引用） |
|---|---:|---|---|
| `lib.rs`、`assembly.rs` | 203 | 组装/调度（应留） | `PlatformAssembly` 组合根 trait、`StandInHostInit`、`LifecycleConfig`、`run` 只做接线（`lib.rs:36-68`、`assembly.rs:49-135`）。 |
| `debug_seam.rs` | 132 | 测试支持（应留） | `system_probe_window_ids`、`system_probe_engine_loop_stall`、`e2e_empty_desktop` 均受 `debug_assertions` 门控。 |
| `engine_loop.rs` | 499 | 组装/调度（应留） | `LoopWake`、`InputSender`、`LoopDemand`、`coalesce_pointer_motion`、`EngineLoopMetrics` 构成单一 tick 调度（`engine_loop.rs:33-235`）。 |
| `engine_host.rs` | 390 | 混合状态枢纽（拆骨架/迁出字段） | `EngineHost` 同时持有 `presentation`/`frame_animation_spec`（205-211）、`slot_drag_lift`（196）、`split_handle_follow`（192）、`overlay_reveal`（240）、`space_toast`（338）、`rule_ledgers`（346）、`parked_rescue`（328）等业务/呈现状态。 |
| `profile_store.rs` | 239 | 组装/持久化（保留或移 config） | `SlotProfileStore` 读取/写入 Space Slot Profile，属于装配期持久化适配，不含布局决策。 |
| `standin_host.rs` | 139 | 呈现/替身（迁 macos 或删除桥接） | `StandInPresenterBridge` 在 `standin_host.rs:24-138` 逐方法转发 `StandInHostPort`，与现有 `StandInPresenter`/`StandInHostPort` 方法集重复；生产别名 `StandInHost` 只是 `Rc<RefCell<Box<dyn StandInHostPort>>>`（`standin_host.rs:10-13`）。 |
| `lifecycle/{accept_loop,boot,event_loop,logging,mod,wiring}.rs` | 1,024 | 组装/调度（应留） | `run`/`run_appkit_accessory`、`wire_daemon`、`install_hotkeys`、`start_engine_loop`、`accept_loop`；`event_loop.rs:112-178` 分发 RPC/Hotkey/WindowFact/Pointer 到单一 tick。 |
| `lifecycle/hotkey_tap.rs` | 106 | 业务决策（应进 core） | `HotkeyTapRetry` 与 `hotkey_consume_decision`（`hotkey_tap.rs:15-105`）编码条件动作 consume 策略；动作资格应由 core/engine 的结果给出，daemon 只转发。 |
| `lifecycle/e2e.rs` | 54 | 测试支持（应留） | `#[cfg(debug_assertions)]` e2e fixture 映射，不是生产策略。 |
| `rpc/{admission,dispatch,mod,parse,payload,space_lifecycle,status}.rs` | 1,118 | 组装/协议入口（应留） | `dispatch_value`、`parse`、`handle_rpc_input`/`status_payload` 只做解析、准入、RPC 路由与状态响应；`space_lifecycle.rs` 是 RPC→EngineCommand 映射。 |
| `identity/mod.rs` | 284 | 组装/身份翻译（应留） | `WindowIdentityRegistry`（`identity/mod.rs:36-47`）是 `LogicalWindowId`/`SurfaceId`/`PlatformWindow` 唯一翻译者，符合架构约定。 |
| `identity/handover.rs` | 190 | 平台机制（应进 macos） | `SpaceHandoverTracker` 注释与实现直接绑定 SkyLight `1325`/`1326` 事件配对（`identity/handover.rs:1-9,40-180`），属于 macOS 平台事件机制。 |
| `hotkey_router/{mod,route}.rs` | 146 | 组装/输入路由（应留） | `request_for_binding`（`route.rs:7-82`）只是 HotkeyCommand→RPCRequest/参数的稳定序列化适配，不做动作决策。 |
| `engine_host/{activation,appeared,candidates,construct,diagnostics,diagnostics_report,identity_access,layout,registry_ports,shutdown,startup,status,tick_schedule}.rs` | 2,357 | 组装/调度（应留；布局调用随迁移替换） | `construct::build_host` 接线；`startup`/`shutdown`/`status`/`registry_ports`/`layout::apply_tiling_layout_for_space`（88-247）是 pass 调度与适配；其中 `layout.rs:162-231` 调 legacy `apply_*`，待 M02/M03 换到新 seam。 |
| `engine_host/e2e.rs` | 236 | 测试支持（应留） | `e2e_fake_desktop`/`e2e_geometry_outcomes` 等受 `debug_assertions` 门控的 fixture。 |
| `engine_host/{execute,floating,fullscreen,window_actions,world,drag_gate,handover}.rs` | 1,864 | 业务决策（应进 core；身份/事件适配留薄层） | `execute::execute_inner`（`execute.rs:41-...`）解释 `EngineCommand`，`floating::move_floating_by_at`（`floating.rs:65-220`）算移动/夹取，`world::derive_desired_state`（`world.rs:196`）投影 desired，`drag_gate::DragGateProducers`（`drag_gate.rs:14-123`）决定手势 gate，`handover::apply_space_handover`（`handover.rs:20-110`）折叠 AX 竞态。 |
| `engine_host/{platform.rs,writers.rs,writers/direct.rs}` | 987 | 平台机制/写入适配（迁 macos 或组装根） | `LivePlatform` 包装 `Box<dyn Platform>`（`platform.rs:39-51`），`HostPlatform` 在 daemon 内实现测试用 `Platform`（`platform.rs:217-...`）；`GracePolicy`/`WriterChain` 在 `writers.rs:75-219` 决定 background/grace/interactive 写入策略，属于平台写入/控制策略。 |
| `engine_host/{presentation.rs,presentation/derivation.rs,toast.rs,toast_api.rs,toast_refusals.rs}` | 1,482 | 呈现/替身（应进 macos；推导可入 core） | `sync_presentation_state` 每 tick 推导 cursor/backdrop/toast（`presentation/derivation.rs:22,51,80`）；`present_space_toast_on_space_changed`/`present_toast`（`toast.rs:138,203`）；`announce_command_result_refusal` 把命令结果映射为 Toast 文案（`toast_refusals.rs:15-160`）；`api_toast_spec` 做 1:1 类型翻译（`toast_api.rs:10-89`）。 |
| `engine_host/overlay_reveal/*.rs` | 1,282 | 呈现/替身（应进 macos） | `OverlayReveal`（`reveal.rs:225-396`）、`DividerMember`/`SlotMember` 的 hover/拖拽/计时（`divider.rs:30-274`、`slot.rs:20-157`、`timing.rs:23-107`）以及 `OccluderSnapshot`（`stack.rs`）是呈现层的显现状态机，不参与 core 布局决策。 |
| `engine_host/standins/*.rs` | 1,025 | 呈现/替身（应进 macos） | `refresh_standin_control_capabilities`、`confirm_pending_control_actions_at`、`expire_standin_control_actions_at`（`controls_actions.rs:16,105,161`）、`dispatch_standin_control`/`control_grace_timeout`/`control_fallback_delay`（`controls_dispatch.rs:15-58`）、`begin/update/finish_standin_control_press`（`controls_press.rs:13-39`）、`refresh_standin_control_visibility`（`controls_visibility.rs:34-49`）仍是 stand-in controls 的确认/回退/可见性逻辑；`control_grace.rs:1-3` 只是对 API 的再导出。 |
| `engine_host/frame_animator/*.rs`、`engine_host/transition/*.rs` | 1,010 | 动画/过渡（迁 engine/macos；保留语义） | `frame_animation_deadline`/`advance_frame_animations`（`frame_animator.rs:35-87`、`advance.rs:12-...`）驱动 `InterruptibleLayoutPresentation` 的飞行/落地；`finish_layout_pass`/`drain_transition_completions`/`cancel_running_transitions`（`transition/host.rs:47-233`）管理过渡完成；与 `slat-engine/src/timeline.rs:87`、`slat-engine/src/animation.rs:15-65` 的通用时间线/缓动职责重叠，但保留现有替身/动画语义。 |
| `engine_host/reconcile/*.rs` | 1,442 | 调度保留 + 业务片段迁 core | `tick_inner`/`on_tick_at`/`ReconcileScheduler` 编排属于单 tick；但 `request_reconcile_inner`（`manual.rs:16-70`）、`finish_parked_rescue`（`manual.rs:89-148`）、`on_system_event_at`（`events.rs`）中的重试/救援/事件策略应按 core 状态机收敛。 |
| `engine_host/space/*.rs` | 3,576 | 业务决策（应进 core；线程/AX 适配进 macos） | `reconcile_membership`（`membership.rs:19-160`）维护链/浮动/规则/事件成员关系，`move_focused_container_to_space`（`moves.rs:34-160`）解析目标并决定移动/follow，`sync_windows`（`sync.rs:50-...`）协调 Space sync，`bg_layout`/`bg_pipeline` 计算背景预布局；仅 `bg_worker.rs:82-158` 的线程/通道是平台/运行时机制。 |
| `engine_host/rules/*.rs` | 2,038 | 业务决策（应进 core） | `apply_window_rules`/`evaluate_rule_for_window`（`bookkeeping.rs:64,266`）、`apply_rule_action`/`defer_rule_action`/`apply_pending_rule_actions`（`action.rs:63,159,228`）、`apply_pending_rule_move`/`commit_rule_move`（`moves.rs:23,377`）仍是规则匹配后的策略和迁移状态；`explain.rs` 的 JSON 组装可留 RPC 适配。 |
| `engine_host/maximize/*.rs` | 897 | 业务决策（应进 core） | `execute_maximize`/`exit_maximize_on_press`/`evaluate_maximize_for_space`/`enter_maximize_for`（`monocle.rs:39,109,142,257`）、`exit_maximize_in_space`（`exit.rs:138`）、`apply_maximize_layout_deferred`/`enqueue_maximize_cover_flights`（`lifecycle.rs:44,116`）决定 Maximize/Monocle 与退出/恢复策略；cover flight 属呈现。 |
| `engine_host/focus/*.rs` | 844 | 业务决策（应进 core；焦点适配薄层保留） | `focus_event`/`focus_owner`/`restore_follow_source`/`adopt_focus_from_live_system_fact`（`current.rs:12,19,47,109`）、`FocusGuard`（`guard.rs`）维护 Focus Owner/回退与焦点显示策略；`focus/display.rs` 的显示器选择也是 policy。 |
| `engine_host/interaction/*.rs` | 1,848 | 业务决策（应进 core）+ 呈现（应进 macos） | `begin_slot_drag_at`/`update_pointer_drag`/`end_pointer_interaction`（`drag.rs:10,200,258`）解析手势/冻结候选/命中；`begin_split_handle_follow`/`update_split_handle_follow`/`settle_split_handle_follow`/`end_split_handle_drag`（`split.rs:61,178,209,268`）管理 ratio/stand-in follow；`lift.rs:133` 与 `interaction/target.rs` 混合封面/目标判定。 |
| `engine_host/desired/*.rs` | 596 | desired 投影移 core/engine；写捕获适配过渡保留 | `derive_desired_state`/`DesiredWindowWrite` 与 `desired/writer.rs:110-224` 的 `EngineWindowWriter` 捕获几何写；`desired/host.rs:50` `submit_desired_writes`、`converge_desired_geometry_at`（162）、`can_short_circuit_geometry_reconcile`（209）做几何差异/收敛快路径。 |
| `engine_host/dump/*.rs` | 580 | 诊断/RPC 适配（应留） | `tree_payload`、`dump_window`、`container_json`（`dump/placement.rs:18-119`）只读序列化诊断输出；迁移 legacy DTO 后改字段来源即可。 |
| `semantic/*.rs`（7 个生产文件） | 1,978 | 删除（死代码/旧架构残留） | `lib.rs:29-31` 标注 `#[cfg_attr(not(test), allow(dead_code))]`；`PlatformEventConverger`（`semantic/converger.rs:44`）、`SemanticTilingPipeline`（`pipeline.rs:34`）、`PlatformEffectExecutor`（`executor.rs:63`）无生产引用（全局 `crate::semantic`/`semantic::` 引用为 0）。 |
| **生产合计** | **28,566** | — | 132 个生产文件。 |
| **测试（170 个文件）** | **54,138** | 测试（单列） | 按目录：`engine_host/tests/space` 5,900、`engine_host/tests` 5,555、`commands` 4,607、`support` 4,493、`transition` 4,441、`maximize` 3,955、`drag` 2,663、`handle` 2,389、`rules` 2,013、`display` 1,796、`semantic` 1,634、`park` 1,585、`hover` 1,491、`control` 1,396、`floating` 1,342、`reconcile` 1,259 等；`semantic` 测试随 M13 处理，其余随被测模块迁移。 |

## 2. 交叉检查：`slat-platform-api`、`slat-platform-macos` 与重复

### 2.1 `slat-platform-api` 不是纯接口层

- `slat-platform-api` 只有 `slat-core` 依赖（`crates/slat-platform-api/Cargo.toml:10-11`），但 `src/legacy/` 有 **171 个文件、34,910 行（含测试）**；`legacy/mod.rs:43-196` 公开重导出大量旧 domain/presentation API。例如：
  - `legacy/layout/containment.rs:11` 定义 `WindowTileState`（含 `SnapshotProxy`/`offscreen_rect`），`:52,:64` 提供 `evaluate_window_state*`；这是业务放置状态机，而 core 已有纯函数 `compute_placement`（`slat-core/src/protocol/layout.rs:34-78`），且 `WindowTileState` 的 `SnapshotProxy`/park 语汇泄漏到接口层。
  - `legacy/presentation/standin.rs:8-25,82-151` 直接定义 `PresentationMaterial`、`PresentationBlending`、`PresentationWindowLevel`、`StandInControlsPresentationSpec` 等 AppKit 风格视觉常量，经 `legacy/mod.rs:117-142` 导出；这违反“跨 OS 通用词汇、macOS 机制不进 platform-api 接口”。
  - `legacy/presentation/toast/spec.rs:167` 定义 `ToastPresentationSpec`，`legacy/presentation/toast/text.rs:69` 定义旧 `ToastText`；同时非 legacy 的 `presentation.rs:173,311` 已定义语义 `ToastText`/`ToastSpec`，两套词汇并存。
  - `legacy/native_anim/flights.rs:23` 定义 `NativeAnim` 与 `decide_for_pass`（`:39`）、`legacy/layout_presentation/contract.rs:254` 定义 `InstantPresentation`；但 `slat-platform-macos` 已持有 `StandInHost`/呈现实现（`standin_host/host.rs` 等），daemon 也在 `construct.rs:52-57` 直接构造这套 legacy 呈现策略。
  - `legacy/keybinding/parse.rs:8-52` 用命令语义解析 `HotkeyCommand`（参数合法性/缺省/wrap），属于配置/决策解析而非平台端口。
  - `legacy/known_spaces/spaces/lifecycle.rs:12` 定义 `KnownSpaces`，`legacy/known_spaces/state.rs:12-...` 持有 Window Chain/Slot Profile/Floating/LayoutMemory/Maximize；core 已有 `WindowChain`/`SlotProfile`（`slat-core/src/chain/`）与 `space_lifecycle.rs`，旧状态机和纯规则重复。
- 非 legacy 的接口层也混入了实现逻辑：
  - `standin_host.rs:1-389` 有完整 trait + 状态查询；`standin_host_forwarding.rs:9`（275 行）和 `standin_host_forwarding_rc.rs:9`（265 行）再为 `Box<T>`、`Rc<RefCell<T>>` 手写全量转发，光这三处就约 929 行。
  - `control_grace.rs:16-217` 定义有状态的 `ControlGrace`（`Rc<RefCell<BTreeMap<...>>>`、fallback deadline、`insert/remove/set_fallback/mark_fallback_attempted/due_fallbacks/expired`），是实现状态机而非纯类型/端口；目前 daemon 通过 `engine_host/standins/control_grace.rs:1-3` 仅再导出它。
  - `window/limits.rs:34-181` 的 `WindowLimits::to_core_constraints`/`from_off_space_facts`/`merge_fallback` 是约束语义/转换决策；尺寸约束应统一收口 core 的 `SizeConstraints`（`slat-core/src/geometry.rs:33`、`WindowFacts.constraints` `protocol/facts.rs:97`）。

### 2.2 `slat-platform-macos` 已有实现，与 daemon 存在职责重叠

- `slat-platform-macos/src/standin_host/` 共 22 个 `.rs`、6,452 行（含测试），其中 `controls.rs`/`controls_refresh.rs` 已实现 StandIn controls 状态、能力刷新、命中、z-order 和可见性（`controls.rs:24-37`；`controls_refresh.rs:14` `refresh_controls_capabilities`、`:120` `on_control_window_fact`、`:138` `hide_controls`）。daemon 的 `engine_host/standins/`（1,025 行）仍保留同一组 control 生命周期入口和确认/回退策略（`controls_actions.rs:16,105,161`；`controls_dispatch.rs:58,168,200`；`controls_press.rs:13-37`；`controls_visibility.rs:19-49`），两边通过 `StandInHostPort` 来回转发，存在可合并的双层职责。
- `slat-platform-macos` 的 `overlay/`（14 文件、3,140 行）已绘制 Overlay/Split Divider 和输入形状；daemon 的 `engine_host/overlay_reveal/`（1,282 行）又持有揭示状态机与命中/计时（`DividerMember`/`SlotMember`/`RevealTiming`）。其中 `legacy/overlay/split_divider.rs:93-154` 还保留了另一套 `SplitDividerHover`（`pointer_moved`/`advance`/`set_dragging`/`reset`），且生产代码无引用（仅在 `legacy/overlay/mod.rs:16` 重导出及自身测试使用），属于重复状态机和残留。
- `slat-platform-macos/src/toast/`（7 文件、1,971 行）已有完整 Toast registry/presenter/style；daemon 的 `engine_host/toast.rs`/`toast_refusals.rs` 仍决定场景、去重 edge、文案和显示目标，`toast_api.rs` 再做旧类型→新类型的逐字段翻译；macOS `presentation_host/toast_seam.rs:8,36` 又反向翻译回旧类型，形成双重翻译链。
- daemon `engine_host/platform.rs:39-51` 的 `LivePlatform` 是 `Box<dyn Platform>` 的薄转发包装（加测试记录），而 macOS 有真正的 `MacosPlatform`（`slat-platform-macos/src/platform.rs:48-153`）；同时 `HostPlatform`（`platform.rs:217-...`）在 daemon 内复制了一套测试平台实现，且 daemon `writers.rs:75-219` 的 `GracePolicy`/background intent 决定写入策略。测试适配可进 `slat-testkit`，生产平台执行留在实现包/组装根。
- `slat-platform-macos/src/platform/carrier.rs:56-148` 的 `PlacementCarrier` 负责 exact placement/stand-in carrier 选择，`macos/platform.rs:153-194` 从 `size_limits` 取 `SizeConstraints`；这是实现包内合法的载体执行，审计**不建议删除或弱化**。需要保持的核心约束是：core 已通过 `compute_placement`（`slat-core/src/protocol/layout.rs:34`）给出达成帧，平台不得静默改帧；当前 `carrier.rs:72-86` 的 declarative no-op 与 `Proxy`/`Real` 选择应继续保留，只把 daemon 侧重复的 legacy 布局状态迁走。

### 2.3 重复/同名实现的具体位置

| 重复项 | 位置 A | 位置 B | 说明 |
|---|---|---|---|
| Toast 文本/规格两套类型 | `slat-platform-api/src/presentation.rs:173` `ToastText`、`:311` `ToastSpec` | `slat-platform-api/src/legacy/presentation/toast/text.rs:69` `ToastText`、`spec.rs:167` `ToastPresentationSpec` | 两套结构字段基本一一对应；`daemon/engine_host/toast_api.rs:10-89` 与 `macos/presentation_host/toast_seam.rs:8-51` 互译。 |
| Floating 顺序表包装 | `slat-platform-api/src/legacy/floating/layer.rs:10-127` `FloatingLayer`（`order` 30、`prune` 59、`raise_sequence` 72 等） | `slat-core/src/floating.rs:26-122` `CoreFloatingLayer`（同名方法 39/70/87） | 旧包装逐方法委托 core，仅额外保存 AX classification cache；保留 cache/分类则移到 core/macos，删除重复委托层。 |
| 窗口放置状态机 | `slat-platform-api/src/legacy/layout/containment.rs:11,52,64` `WindowTileState`/`evaluate_window_state*` | `slat-core/src/protocol/layout.rs:34` `compute_placement` | 旧枚举把 `SnapshotProxy`/park offscreen 状态混进放置判断；新 core 只算达成帧，载体选择归平台实现。 |
| Split Divider hover 状态机 | `slat-platform-api/src/legacy/overlay/split_divider.rs:93-154` `SplitDividerHover` | `slat-daemon/src/engine_host/overlay_reveal/divider.rs:30-66,142-250` + `timing.rs:23-107` | 同一 `pointer_moved/advance/set_dragging/reset` 状态机，API 版本无生产调用方。 |
| StandInHost 转发 | `slat-platform-api/src/standin_host_forwarding.rs:9-...`、`standin_host_forwarding_rc.rs:9-...` | `slat-daemon/src/standin_host.rs:24-138` `StandInPresenterBridge` | 三层都逐方法转发 `StandInHostPort`/`StandInPresenter`，且 `loop`/`present_on_space`/`present_controls` 等方法重复。 |
| daemon 与 macos 的控制能力/可见性入口 | `daemon/engine_host/standins/controls_actions.rs:16` `refresh_standin_control_capabilities`、`controls_visibility.rs:19-49` | `macos/standin_host/controls_refresh.rs:14`、`controls.rs:184-232`、`:303` | daemon 保留动作确认/回退，macos 保留状态/命中/能力；边界需收敛为 macos 内部状态 + daemon 仅接收语义 `ControlAction`。 |

## 3. 迁移清单

> 以下每项均保持现有替身、三态与动画语义，不删除/弱化；只是归位。风险栏标明会否触碰真机基线或动画验收。

| ID | 从 → 到 | 为什么 | 依赖 | 风险与真机影响 |
|---|---|---|---|---|
| M01 | `slat-platform-api/src/legacy/{layout,known_spaces,slot_drag,tree,restore/core,floating_geometry,floating,layer}` 的纯状态/布局逻辑 → `slat-core` | 接口层不能持有 `KnownSpaces`、`LayoutMemory`、`evaluate_window_state`、`SlotDragState` 等业务状态机；`slat-core` 已有 `WindowChain`/`SlotProfile`/`compute_placement`/`CoreMachine`（`slat-platform-api/src/legacy/layout/containment.rs:11,52,64`；`slat-core/src/protocol/layout.rs:34`）。 | 先完成 core 协议类型（`WindowFacts`/`Effect`/`SizeConstraints`）输出，随后按文件族迁移；与 M02 路径不重叠可并行。 | **高**：影响 layout/RECON/INPUT/RULES/MAXIMIZE 决策；需保留全部旧 deterministic 测试身份或登记 ledger 迁移。 |
| M02 | `slat-platform-api/src/legacy/{presentation,native_anim,standin,overlay,backdrop,layout_presentation}` 与 macOS 风格视觉常量 → `slat-platform-macos`（仅保留通用接口 DTO 在 API） | 消除 `PresentationMaterial`/`PresentationWindowLevel`/`ToastPresentationSpec`/`NativeAnim` 等平台词汇出现在 API 公共 facade（`legacy/presentation/standin.rs:13,87`；`legacy/presentation/toast/spec.rs:167`；`legacy/native_anim/flights.rs:23`；`legacy/mod.rs:117-142`）。 | 与 M01 可并行；M04/M05/M06 依赖本项完成 DTO/策略归位。 | **高（视觉/动画）**：macos 当前有 124 个文件引用 `legacy`，迁移需分文件族；必须保留 `RM-CAPTURE-001`、`RM-PERF-002`、`RM-INPUT-002` 与人工视觉清单。 |
| M03 | `slat-platform-api/src/legacy/{config,keybinding}` 解析/默认值 → `slat-config`/`slat-core`（保留 CLI/API 需要的序列化 DTO） | `HotkeyCommand::from_parts` 参数校验、布局默认值与约束属于配置/命令语义，不是平台接口（`legacy/keybinding/parse.rs:8-52`；`legacy/config.rs:216-274`）。 | 可与 M01/M02 并行（路径独立）。 | **中**：影响 CLI/RPC 参数兼容；以现有 config/keybinding tests 锁定。 |
| M04 | `daemon/engine_host/{presentation.rs,presentation/derivation.rs,toast.rs,toast_api.rs,toast_refusals.rs}` → `slat-platform-macos` 呈现层（场景决策可先入 core） | `sync_presentation_state`、`derive_backdrop_presentation`、`present_toast` 和 Toast 文案映射属于呈现逻辑；daemon 应只把 core 结果交给 `Presentation` 端口（`presentation/derivation.rs:22-80`；`toast.rs:138-219`；`toast_refusals.rs:15-160`）。 | 依赖 M02 的 Toast/backdrop DTO；M05/M06 可在本项完成后消费统一 DTO。 | **高**：backdrop/cursor/Toast/overlay 视觉与 `RM-INPUT-002`、`RM-PERF-002` 以及人工视觉项相关；保留完整状态同步语义。 |
| M05 | `daemon/engine_host/standins/*` + `daemon/standin_host.rs` 的 control/确认/回退/转发 → `slat-platform-macos/standin_host`（daemon 只保留 `ControlAction` 输入路由与 tick 调度） | `StandInHost` 已归实现包；daemon 的 `confirm_pending_control_actions_at`/`control_fallback_delay`/`control_grace_timeout` 和 `StandInPresenterBridge` 继续持有 stand-in 状态与控制策略（`controls_actions.rs:105-185`；`controls_dispatch.rs:15-58`；`standin_host.rs:24-138`）。 | 依赖 M04（统一 Presentation DTO）和 M02；控制状态归 macos 后删除 `standins/control_grace.rs` 再导出。 | **高（替身/输入）**：会触碰 `StandInHost`/controls，必须保留现有替身逻辑；验证 `RM-CAPTURE-001`、`RM-INPUT-002` 与人工 stand-in 视觉项。 |
| M06 | `daemon/engine_host/{frame_animator,transition}` 的飞行/落地/中断状态 → `slat-engine` 的 `FrameTimeline`（或 `slat-platform-macos` 的 stand-in flight）；删除旧 `InterruptibleLayoutPresentation` 路径中的重复时间线 | 单一 tick/time line 已存在于 `slat-engine/src/timeline.rs:87-...`；daemon `frame_animation_deadline`/`advance_frame_animations`（`frame_animator.rs:35-87`）与 `transition/host.rs:47-233` 仍维护另一套过渡状态。保留所有 stand-in/缓动/中断语义（`animation.rs:15-65`）。 | 依赖 M04/M05；与 M10 的 desired/write 路径协调。 | **高（动画/替身）**：会触碰动画时间线、retarget/中断、落地校验；必须跑 `RM-INPUT-002`、`RM-PERF-002` 及人工「替身飞行与打断续飞/替身 fade/Space 切换动画」。 |
| M07 | `daemon/engine_host/space/*` 的成员/移动/规则联动/背景预布局决策 → `slat-core`；`bg_worker.rs` 线程/AX 读/wake 适配 → `slat-platform-macos` 或组装根 | `reconcile_membership`、`move_focused_container_to_space`、`sync_windows` 在 daemon 决定 Space 成员、链迁移和背景预排版（`space/membership.rs:19-160`；`space/moves.rs:34-160`；`space/sync.rs:50-...`）；core 的 `space_lifecycle.rs`/chain 已有纯状态基础。 | 依赖 M01；可与 M08/M09 在 core 侧按文件族并行（daemon `space` 与 `rules/maximize` 需统一调度边界）。 | **高**：`RM-SPACE-002/003` 目前因第二 Space BLOCKED，`RM-RECON-001`/`RM-RESTORE-001`/`RM-WRITE-001` 需回归；后台 Space 预排版人工项留 `待人工验收`。 |
| M08 | `daemon/engine_host/{execute,floating,fullscreen,window_actions,world}` + `rules/*` + `maximize/*` + `focus/*` 的业务决策 → `slat-core`；保留 daemon 的 effect 执行/诊断适配 | 规则评估/动作、Maximize/Monocle、浮动几何、命令结果决策应在 core 状态机；daemon 目前保留大量策略分支（`rules/bookkeeping.rs:266`；`maximize/monocle.rs:39,142`；`floating.rs:65-230`；`focus/current.rs:12-109`；`world.rs:196`）。 | 依赖 M01；规则/Maximize/floating 三块可作为独立子票；与 M07 共享 Space 状态接口，需先定 core `Effect`/`Command` 边界。 | **高**：影响 `RM-WRITE-001`、`RM-RECON-001`、`RM-FOCUS-001`、`RM-INPUT-001` 与人工拖拽/焦点项；规则多 Space case 仍 BLOCKED 但 deterministic 规则测试必须全绿。 |
| M09 | `daemon/engine_host/interaction/*` 的 Slot/Split/指针手势语义 → `slat-core`；`lift.rs`/`split.rs` 的 cover/lift/follow 呈现与 `target` 呈现判定 → `slat-platform-macos` | `begin_slot_drag_at`/`update_pointer_drag`/`end_pointer_interaction` 和 `SplitHandleFollow` 在 daemon 中做手势状态、候选/目标/ratio 策略（`interaction/drag.rs:10-258`；`split.rs:61-301`；`lift.rs:133`），而 lift cover/stand-in 属于呈现层。 | 依赖 M07/M08/M04；手势决策入 core 后 `slot_drag_lift`/`split_handle_follow` 状态从 `EngineHost` 字段移除（`engine_host.rs:189-196`）。 | **高（输入/真机）**：直接关系 `RM-INPUT-001`、`RM-INPUT-002`、`RM-PERF-002` 和人工 Slot/Split Handle 视觉；必须保持现有动画与命中规则。 |
| M10 | `daemon/engine_host/{platform.rs,writers.rs,writers/direct.rs,desired/*}` 的平台实现/写策略与 desired 捕获 → `slat-platform-macos`/`slat-engine`/组装根（daemon 只留 `Platform` 接线与薄诊断） | daemon 不应自带 `HostPlatform`/`LivePlatform` 写入策略和 `GracePolicy` 决策（`platform.rs:39-51,217-...`；`writers.rs:75-219`）；`desired/host.rs:50,162,209` 的写捕获/差异判断应在 engine 收敛链内。 | 依赖 M06/M08/M09；生产 `MacosPlatform` 已存在（`macos/platform.rs:48`），勿再在 daemon 造第二套平台实现。 | **高**：触碰所有几何写入/收敛；以 `RM-WRITE-001`、`RM-RECON-001`、`RM-INPUT-002`、`RM-RESTORE-001` 与全 `engine-writes` deterministic 测试锁定；平台只执行 exact frame，不静默改 desired。 |
| M11 | `daemon/identity/handover.rs` + `daemon/engine_host/handover.rs` 的 SkyLight `1325`/`1326` 配对 → `slat-platform-macos` 平台事件适配；`WindowIdentityRegistry` 留在 daemon | `SpaceHandoverTracker` 直接编码 macOS SkyLight 事件配对窗口和抑制期（`identity/handover.rs:1-16,40-180`）；daemon 应只接收平台已抽象好的表面替换/成员事件，identity registry 继续做唯一 ID 翻译（`identity/mod.rs:36-47`）。 | 依赖 M07（Space 事件/成员接口）；与 M10 可并行。 | **中**：原生 tab/窗口表面替换路径；验证 AX/identity deterministic tests 与 `RM-AX-001`/`RM-INPUT-001`；人工原生 tab 项保留。 |
| M12 | `daemon/engine_host/reconcile/*` 中的手动对账策略、parked rescue、事件重试判定 → `slat-core`；tick/scheduler/RPC 编排留在 daemon | `request_reconcile_inner`、`finish_parked_rescue` 和事件处理在 daemon 做重试/恢复策略（`reconcile/manual.rs:16-148`；`events.rs`；`tick.rs:23-190` 编排部分保留），core 应产出决策而 daemon 只驱动单 tick。 | 依赖 M07/M08；可与 M11 并行。 | **中**：关系 `RM-RECON-001`、`RM-RESTORE-001`、`RM-PERF-003`；保留 200ms idle/target loop 单 tick 语义。 |
| M13 | 删除死 `semantic`、重复 Toast 翻译/旧类型、`SplitDividerHover`、`FloatingLayer` 包装、旧 `WindowTileState` 评价器及 `StandInPresenterBridge` 等 | 清理 M01-M12 完成后的重复定义和死代码（证据见 §4 删除清单）；不删除替身/动画实现，只删除被归位后留下的旧副本。 | 必须在 M01-M12 完成后进行（或按文件族提前清理无引用项）。 | **低-中**：删除前用 `rg` 证明无调用方；涉及测试身份时同步 `.scratch/rust-core-rewrite/test-ledger.toml`。 |

## 4. 删除清单（重复/残留）

| ID | 删除对象 | 两处/多处定义证据 | 处理前提 |
|---|---|---|---|
| D1 | `crates/slat-daemon/src/semantic/` 整个目录（1,978 生产行 + 1,634 测试行） | `crates/slat-daemon/src/lib.rs:29-31` 仅此挂载并允许 `dead_code`；生产引用检索 `rg -n 'crate::semantic|semantic::' crates/slat-daemon/src --glob '!semantic/**'` 为 0；目录内 `semantic/converger.rs:44`、`semantic/pipeline.rs:34`、`semantic/executor.rs:63`。 | 直接删除；若其测试覆盖仍需要，登记到替代的 core/engine tests 与 test-ledger。 |
| D2 | 旧 Toast 类型与双向翻译：`legacy/presentation/toast/text.rs:69`/`spec.rs:167`、`daemon/engine_host/toast_api.rs:10-89`、`macos/presentation_host/toast_seam.rs:8-51`（保留一套 canonical 语义 `ToastText`/`ToastSpec`） | `slat-platform-api/src/presentation.rs:173` `ToastText`、`:311` `ToastSpec` 与 `legacy/presentation/toast/text.rs:69`、`legacy/presentation/toast/spec.rs:167` 并存；`toast_api.rs:10` `api_toast_text`/`:45` `api_toast_spec` 以及 `toast_seam.rs:8` `domain_text`/`:36` `domain_spec` 做 1:1 翻译。 | M02/M04 把 macOS `toast/*` 改用 canonical DTO；之后删除 legacy copy 与两处翻译，保留 toast 视觉实现与动画。 |
| D3 | `SplitDividerHover`（以及 `legacy/overlay/mod.rs:16` 与 `legacy/mod.rs:111` 的导出） | `slat-platform-api/src/legacy/overlay/split_divider.rs:93-154` 的 `SplitDividerHover` 与 daemon `engine_host/overlay_reveal/timing.rs:23-107` + `divider.rs:30-250` 的 `RevealTiming`/`DividerMember` 状态机重复；`rg SplitDividerHover` 生产引用只在 API 自身导出/测试（`legacy/overlay/split_divider.rs:159,234`），无 daemon/macos 调用。 | M04 归位 overlay reveal 后删除；保留 daemon/macos 现有状态机测试并迁移到对应 crate。 |
| D4 | `FloatingLayer` 转发层 `slat-platform-api/src/legacy/floating/layer.rs:10-127`（保留必要的 classification cache 于归位后的 core/macos） | 与 `slat-core/src/floating.rs:26-122` 的 `CoreFloatingLayer` 逐方法重复：`order`（layer.rs:30 / floating.rs:39）、`recency`（34/43）、`prune`（59/70）、`raise_sequence`（72/87）；`legacy/floating/classifier.rs:2` 已经 `pub use slat_core::WindowClass`。 | M01 把 classifier cache 迁到正确层后删除 wrapper，避免同时保留两个 floating 状态。 |
| D5 | 旧放置状态机 `WindowTileState`/`evaluate_window_state*`、`LayoutEffect::SnapshotProxy`/`ParkedRealWindow` 旧副本在 API 中的重复表达（迁移到 core 计算 + macos carrier 后删除） | `slat-platform-api/src/legacy/layout/containment.rs:11,52,64` 与 `slat-core/src/protocol/layout.rs:34` `compute_placement` 重复放置判定；`legacy/layout/effect.rs:12-23,26-60` 又将状态与 `SnapshotProxy`/park 表现混在一起；`legacy/layout/maximize/plan.rs:5,52-87` 与 `known_spaces/types.rs:103-120` 依赖该旧枚举。 | 必须先完成 M01/M02；保留 `slat-platform-macos/src/platform/carrier.rs:56-148` 的合法载体选择与现有 proxy 动画，不删实现包替身。 |
| D6 | `StandInPresenterBridge` 与部分重复的 StandInHost 转发 | `crates/slat-daemon/src/standin_host.rs:24-138`（`impl StandInPresenter for StandInPresenterBridge`）；`slat-platform-api/src/standin_host_forwarding.rs:9-...`（`impl ... for Box<T>`）和 `standin_host_forwarding_rc.rs:9-...`（`for Rc<RefCell<T>>`）；`standin_host.rs:34` 之后的方法与 API `standin_host.rs:93-...`/macOS `standin_host/port_bridge.rs` 同名转发重复。 | M05 把 daemon 调用改为 semantic `InputEvent::ControlAction`/统一 `StandInHostPort` 后删除 bridge；若 `Box` 转发无调用方则删除对应 forwarding 文件，仅保留实际使用的 smart-pointer 转发。 |
| D7 | `daemon/engine_host/standins/control_grace.rs` 3 行再导出路径 | `crates/slat-daemon/src/engine_host/standins/control_grace.rs:1-3` 只是 `pub(crate) use slat_platform_api::{...}`；`engine_host.rs:66` 通过 `standins::ControlGrace` 再导出；canonical `slat-platform-api/src/control_grace.rs:46`。 | 与 D6/M05 一起清理；若 `ControlGrace` 最终移入 host/engine，不保留该 daemon 别名。 |
| D8 | 旧 `NativeAnim`/`InstantPresentation` 与 `FrameAnimationSpec` 重复实现（在 M02/M06 完成后） | `slat-platform-api/src/legacy/native_anim/flights.rs:23` `NativeAnim`、`legacy/layout_presentation/contract.rs:254` `InstantPresentation`、`legacy/presentation/frame_animation.rs:41` `FRAME_ANIMATION_DEFAULT_HZ`，与 `slat-engine/src/animation.rs:15-65`、`slat-engine/src/timeline.rs:87-...` 的时间线/缓动及 macOS stand-in 呈现重叠；daemon `construct.rs:52-57` 仍直接构造 legacy 策略。 | M06 完成引擎/实现包时间线归位后删除旧副本；保留缓动值、retarget/interrupt/落地语义与现有替身实现。 |

## 5. 建议 ticket 拆分

> 无依赖可并行；有依赖按箭头顺序执行。所有票遵守：不改弱替身/动画；不引入新抽象层，除非现有 seam 不够（审计未发现必须新增层，主要是把旧层删掉/归位）。验收命令均在仓库根执行；涉及真机变化的票必须以 `./scripts/real-machine-regression run --suite core --json` 的 `FAIL: 0` 为门禁（当前基线为 18 PASS / 0 FAIL / 9 BLOCKED；9 BLOCKED 是单显示器/单 Space 环境限制）。

### 并行组 A（先做，互不依赖）

**S1 — 删除死 `semantic` 模块（D1）**
- 依赖：无
- 内容：删除 `crates/slat-daemon/src/semantic/` 与 `lib.rs:31` 的 `mod semantic`；若测试身份消失，按 `docs/agents/issue-tracker.md` 更新 `.scratch/rust-core-rewrite/test-ledger.toml`，指向替代 core/engine 测试。
- 验收：
  - `test ! -d crates/slat-daemon/src/semantic && echo semantic-removed` → 输出 `semantic-removed`
  - `rg -n '^mod semantic;' crates/slat-daemon/src/lib.rs` → 无输出
  - `cargo test --workspace` → 所有 crate 测试 `test result: ok`，退出 0
  - `./scripts/check-ledger`（或 `./scripts/check`）→ 退出 0

**S2 — 清除 platform-api 内的 macOS 视觉/呈现规格与重复 Toast 类型（D2/D3/D4/D7 的 API 部分）**
- 依赖：无（与 S1 并行）；涉及 `managed legacy` 文件与 S3 的 core 类型需按路径分工，避免同时改 `legacy/mod.rs`
- 内容：将 `StandInPresentationSpec`/`Controls`/`ToastPresentationSpec`/`ToastText`/`BackdropPresentationSpec` 的视觉实现归入 `slat-platform-macos`；API 只保留跨 OS 语义 DTO（`presentation.rs:173,311`）；删 `SplitDividerHover`、`FloatingLayer` 转发层与 `legacy/presentation/standin.rs` 中 Apple 风格常量；迁移/macOS 调用点。
- 验收：
  - `rg -n 'PresentationMaterial|PresentationWindowLevel|StandInPresentationSpec|ToastPresentationSpec' crates/slat-platform-api/src` → 只允许在明确标为平台实现的兼容模块中不再出现（目标：无匹配）
  - `cargo test -p slat-platform-api -p slat-platform-macos` → 全部 `test result: ok`
  - `./scripts/check` → 退出 0
  - `cargo test --workspace` → 退出 0

### 组 B（依赖 S2 的 DTO/策略归位，或先于 daemon 迁移完成 legacy 归位）

**S3 — 把 `platform-api/legacy` 的纯 domain/状态机迁入 `slat-core`（M01 + M03）**
- 依赖：S2 完成 DTO 不重叠文件；可与 S1 并行，但需先锁定 S2 的 `legacy/mod.rs` 导出
- 内容：`legacy/{layout,known_spaces,slot_drag,tree,restore/core,floating_geometry,config,keybinding}` 中纯决策/状态迁 core/config；API 仅留接口与必要 DTO；保留旧测试或迁入 core 并登记 ledger。
- 验收：
  - `rg -n 'pub struct KnownSpaces|pub struct LayoutMemory|pub enum WindowTileState|pub fn evaluate_window_state' crates/slat-platform-api/src/legacy` → 无输出（全部迁出）
  - `rg -n 'pub struct KnownSpaces|pub fn compute_placement|pub struct SlotProfile' crates/slat-core/src` → 至少命中预期 core 类型
  - `cargo test -p slat-core -p slat-engine --lib` → 全部 `test result: ok`
  - `cargo test --workspace` → 退出 0
  - `./scripts/check` → 退出 0

**S4 — daemon 呈现/Toast/Overlay Reveal 归位到 macos（M04，含 D2 翻译/旧 DTO 清理）**
- 依赖：S2；建议先于 S5/S6
- 内容：迁 `presentation.rs`、`presentation/derivation.rs`、`toast*.rs`、`overlay_reveal/*` 到实现包（保留完整状态同步与现有 Toast/overlay 视觉/动画；`toast_api.rs` 若 DTO 统一则删除）。`EngineHost` 只保留调用 `Presentation` 端口的薄入口。
- 验收：
  - `rg -n 'struct OverlayReveal|struct SpaceToastEdge|fn derive_backdrop_presentation|fn present_toast' crates/slat-daemon/src` → 无生产匹配
  - `cargo test -p slat-platform-macos -p slat-daemon --lib` → 全部 `test result: ok`
  - `./scripts/real-machine-regression run --suite core --json` → 解析最终 JSON，`FAIL` 数为 `0`，`RM-PERF-002`/`RM-INPUT-002` 为 `PASS`（9 BLOCKED 可保留）
  - `./scripts/check` → 退出 0

### 组 C（依赖 S4，可按文件族并行）

**S5 — StandInHost controls/确认/回退归位（M05，含 D6/D7）**
- 依赖：S4（统一 semantic presentation/control 端口）
- 内容：`engine_host/standins/{controls_actions,controls_dispatch,controls_press,controls_visibility,floating,session_poll}.rs` 的 host 状态/能力/命中/控制回退迁入 macos host；daemon 只分发 `InputEvent::ControlAction`/tick；删除 `standin_host.rs` bridge 与 `standins/control_grace.rs` 再导出。
- 验收：
  - `rg -n 'fn confirm_pending_control_actions_at|fn control_fallback_delay|fn control_grace_timeout|struct StandInPresenterBridge' crates/slat-daemon/src` → 无生产匹配
  - `cargo test -p slat-platform-macos -p slat-daemon --lib` → 全部 `test result: ok`
  - `./scripts/real-machine-regression run --suite core --json` → `FAIL=0`，`RM-CAPTURE-001`/`RM-INPUT-002` 为 `PASS`
  - `./scripts/check` → 退出 0

**S6 — 飞行/过渡时间线归位到 engine/macos（M06，含 D8）**
- 依赖：S4、S5（先统一 Presentation/StandInHost 端口）
- 内容：把 `frame_animator/*` 与 `transition/*` 的飞行/落地/中断/retarget 状态收敛到 `slat-engine` 的 `FrameTimeline` 或 macos stand-in 实现；删除 API `NativeAnim`/`InstantPresentation` 旧副本与 daemon 第二套时间线；**保留**现有缓动、fade、retarget/interrupt、stand-in 动画。
- 验收：
  - `rg -n 'struct NativeAnim|fn frame_animation_deadline|fn advance_frame_animations' crates/slat-platform-api/src crates/slat-daemon/src` → 无生产匹配（或仅薄适配）
  - `cargo test -p slat-engine -p slat-platform-macos -p slat-daemon --lib` → 全部 `test result: ok`
  - `./scripts/real-machine-regression run --suite core --json` → `FAIL=0`，`RM-INPUT-002`/`RM-PERF-002` 为 `PASS`
  - 人工项 `待人工验收`（替身飞行/打断续飞/fade/Space 切换动画），不得写成通过

**S7 — 清理 daemon 平台写入策略与 desired 捕获（M10）**
- 依赖：S6；可与 S8/S9 路径部分并行（建议先锁定 Platform/Writer seam）
- 内容：`platform.rs`/`writers.rs`/`desired/*` 中 `GracePolicy`/background/desired diff 策略归位到 engine/macos 或组装根；daemon 仅保留 boot/Platform 接线；保留 `MacosPlatform` 的 `PlacementCarrier` 与替身载体执行，不静默偏离 desired 帧。
- 验收：
  - `rg -n 'struct HostPlatform|struct GracePolicy|fn can_short_circuit_geometry_reconcile' crates/slat-daemon/src` → 无生产匹配（测试替身可移入 `slat-testkit`）
  - `cargo test -p slat-engine -p slat-platform-macos -p slat-daemon --lib` → 全部 `test result: ok`
  - `./scripts/real-machine-regression run --suite core --json` → `FAIL=0`，`RM-WRITE-001`/`RM-RECON-001`/`RM-INPUT-002` 为 `PASS`
  - `./scripts/check` → 退出 0

### 组 D（业务决策迁 core；可在 S3 后按模块并行）

**S8 — Space 成员/移动/背景预排版策略迁 core（M07）**
- 依赖：S3；与 S9/S10 可并行（不同 daemon 目录；共享 core 协议改动需串行小批次）
- 验收：
  - `rg -n 'fn reconcile_membership|fn move_focused_container_to_space|fn sync_windows' crates/slat-daemon/src` → 无生产匹配（或仅 thin adapter）
  - `cargo test -p slat-core -p slat-daemon --lib` → 全部 `test result: ok`
  - `./scripts/real-machine-regression run --suite core --json` → `FAIL=0`；`RM-SPACE-002`/`003` 仍 `BLOCKED`（单 Space），不得写 PASS
  - `./scripts/check` → 退出 0

**S9 — Rules / Maximize / Floating / Execute / Focus 决策迁 core（M08）**
- 依赖：S3；可与 S8 并行；需按 core `Effect`/`Command` 边界小票提交
- 内容：规则评估/动作/迁移、Maximize/Monocle、浮动几何、命令执行决策、Focus Owner/回退；daemon 只保留 effect 执行与事件/诊断适配。
- 验收：
  - `rg -n 'fn evaluate_rule_for_window|fn apply_rule_action|fn enter_maximize_for|fn move_floating_by_at|fn execute_inner' crates/slat-daemon/src` → 无生产匹配
  - `cargo test -p slat-core -p slat-daemon --lib` → 全部 `test result: ok`
  - `cargo test --workspace` → 退出 0
  - `./scripts/real-machine-regression run --suite core --json` → `FAIL=0`，`RM-WRITE-001`/`RM-FOCUS-001`/`RM-INPUT-001` 为 `PASS`；规则多 Space 仍记 `BLOCKED`

**S10 — Slot/Split 手势决策迁 core、lift/follow 呈现迁 macos（M09）**
- 依赖：S8、S9、S4；必须在 S4 呈现端口稳定后做
- 验收：
  - `rg -n 'fn begin_slot_drag_at|fn update_pointer_drag|struct SplitHandleFollow|struct SlotDragLift' crates/slat-daemon/src` → 无生产匹配
  - `cargo test -p slat-core -p slat-platform-macos -p slat-daemon --lib` → 全部 `test result: ok`
  - `./scripts/real-machine-regression run --suite core --json` → `FAIL=0`，`RM-INPUT-001`/`RM-INPUT-002`/`RM-RECON-001`/`RM-PERF-002` 为 `PASS`
  - 人工 Slot Drag/Split Handle 视觉项登记 `待人工验收`

### 组 E（收尾，依赖前面全部）

**S11 — SkyLight handover 归位（M11）+ Manual Reconcile/parked rescue 策略归 core（M12）+ 最终清理（M13）**
- 依赖：S8/S9/S10（可拆成 S11a handover、S11b reconcile 两个并行小票；S12 清理必须在最后）
- 验收：
  - `rg -n '1325|1326|SpaceHandoverTracker' crates/slat-daemon/src` → 无生产匹配
  - `rg -n 'struct SemanticTilingPipeline|struct StandInPresenterBridge|struct SplitDividerHover|struct FloatingLayer' crates/slat-daemon/src crates/slat-platform-api/src/legacy` → 无生产匹配
  - `cargo test --workspace` → 全部 `test result: ok`
  - `./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build` → 全部退出 0
  - `./scripts/real-machine-regression run --suite core --json` → `FAIL=0`，`PASS=18`（本机 9 BLOCKED 不写成 PASS）
  - 人工项清单继续 `待人工验收`

## 6. 预估瘦身后各 crate 行数（全部为估算）

估算方法：按迁移清单把生产代码与其测试随职责搬迁；删除死代码/重复实现（D1-D8）；不把行数当作验收指标，测试可能因迁移增加复用测试而上升。当前实测与估算均为 `.rs` 行数。

| crate | 当前生产 | 当前测试 | 当前合计 | 估算生产 | 估算测试 | 估算合计 |
|---|---:|---:|---:|---:|---:|---:|
| `slat-core` | 5,712 | 3,728 | 9,440 | 14,000–18,000 | 10,000–15,000 | **24,000–33,000** |
| `slat-engine` | 2,209 | 2,237 | 4,446 | 2,800–3,800 | 2,800–4,500 | **5,600–8,300** |
| `slat-platform-api` | 23,112 | 16,722 | 39,834 | 3,500–5,500 | 1,500–3,500 | **5,000–9,000** |
| `slat-platform-macos` | 30,558 | 13,242 | 43,800 | 37,000–44,000 | 18,000–25,000 | **55,000–69,000** |
| `slat-daemon` | 28,566 | 54,138 | 82,704 | 9,000–12,000 | 14,000–20,000 | **23,000–32,000** |

说明：
- daemon 的下降主要来自 `semantic` 删除（3,612 总行）、`standins/presentation/overlay/toast` 归位、`space/rules/maximize/interaction/platform` 等业务/平台适配迁出；保留的是启动/接线、RPC、单 tick 调度、身份 registry、薄 effect/写入接线、诊断/dump。
- platform-api 大幅下降是因为 34,910 行的 `legacy/` 被拆到 core/macos/config；API 最终应接近端口/协议/通用呈现语义 DTO 的体量。
- core/macos 上升是职责归位的预期结果，不是目标失败；真正减少的是重复实现、死代码和无 owner 的 legacy 层。
- 估算含测试搬迁的不确定性，特别是 presentation/standin/animation 与 Space/rules 的测试；验收以职责边界与测试行为为准，不以上表数字为准。
