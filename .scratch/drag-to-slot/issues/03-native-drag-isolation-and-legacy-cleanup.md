# 03: 原生拖动隔离与旧 Drop Zone 清理

**需要构建：** 普通原生窗口、内容、文本与标签拖动继续完全归应用和 macOS 所有；旧 ADR-0015 的 Swap Candidate、Drop Zone、原生拖动 arm 与目标窗口反馈路径不再存在，真机证据同时证明新 Slot Drag 与原生拖动两条路径互不干扰。

Blocked by: 01 — 显式 Slot Drag 与内容换位; 02 — 槽位目标反馈与安全取消

Requires: macos-27, accessibility, input-monitoring, chrome, visual-observation
Evidence: .scratch/drag-to-slot/evidence.json

Status: resolved

- [x] 删除 ADR-0015 遗留的 Swap Candidate、固定 Drop Zone、原生窗口移动 arm、stand-in drag arm 与相应目标窗口 overlay 路径；没有其他消费者的旧类型/呈现常量一并删除。
- [x] Spool 不启动 `NSDraggingSession`，不 consume、rewrite 或 replay 原生鼠标事件，也不使用实时全局指针位置补写事件坐标。
- [x] 普通无修饰标题栏拖动保持原生，不启动 Slot Drag、不显示 Slot 目标、不改变 Window Chain/Profile/Focus、不产生 drag Dirty Mark。
- [x] 应用内容拖动、文本选择与 Chrome 标签转移保持原生；Spool 不关闭布局闸门、不激活其他应用，也不把 Chrome 标签转移误记为 Slot Drag（确定性：only the Slot Handle can arm; 真实桌面行为由下方 `RM-INPUT-001` / `RM-VISUAL-004` 承担）。
- [x] Slot Drag 仍只从 Slot Drag Handle 开始；普通原生拖动即使经过其他 Slot，也不会被 arm、提交或取消。
- [x] 删除/改名旧 drag、Drop Zone、probe 与 e2e 测试时同步更新 `.scratch/rust-core-rewrite/test-ledger.toml`，为每项失去的覆盖写出可执行替代 evidence。
- [x] command-flow、real-machine runbook、ADR/GLOSSARY 引用与当前测试入口同步；实现提交、deterministic、contract、E2E、system 与真机 evidence 分层记录，不混写。

## Answer

已按 ADR-0020 关闭 ADR-0015 输入路径，并把 Slot Drag 收窄到 Slot Drag Handle：

- `crates/spool-domain/src/drag.rs` 改名为 `pointer.rs`，只保留 `PointerOrigin` / `PointerEvent`；`DragGesture`、`DragTarget`、`DragSource`、`SharedDragGate`、`drag_target_at`、`centered_drop_zone`、`tiled_window_in_layer_order` 与 `DragSwapPlacement` 全部删除。`InteractionPresenting::present_drag_target` 与 `SystemInteraction` 的 target frame / Drop Zone aura 窗口一并移除。
- `InteractionPresentationSpec` 删除 `window_level`、`corner_radius`、`border_width`、`accent_color` 与 `swap_drop_zone_*` 常量；Slot Drag 目标外观继续只来自 `SlotDragSourcePresentationSpec` / `SlotDragTargetPresentationSpec`。
- `EngineHost::begin_pointer_interaction` 只允许 Split Handle 与该 Slot 的 Slot Handle 拥有指针交互；原生标题栏/内容/文本/标签拖动不再 arm 任何 Spool 手势。原生拖动跨过另一个 Slot 时也不发生 arm、commit 或 cancel。
- `SystemInteraction` 只保留 Slot Drag Handle、Slot Drag feedback 与 Split Handle overlay；没有常驻的 Drop Zone 或目标窗口反馈窗口。
- 生产代码不包含 `NSDraggingSession`、事件 consume/rewrite/replay，也不从实时全局指针位置补写事件坐标（rg 核实）。live pointer 读取只用于 Space 切换焦点抑制与测试输入。
- 旧 `drag.rs` 的 11 个测试逐一映射到可执行替代：详见 `.scratch/rust-core-rewrite/test-ledger.toml` 的 `windowlayerordertests-1`、`modifierdragswaptests-1`、`overlayplacementtests-1`。
- `docs/agents/command-flow.md` 增加原生拖动不 arm/commit/cancel、不启动 `NSDraggingSession`、不由实时指针补坐标的约束；runbook 新增 `RM-INPUT-002`（Slot Drag 真实 daemon 交换与双路径隔离）与 `RM-VISUAL-004`（Chrome 标签转移保持原生）；`performance-profiling.md` 的 Slot Drag 时延 case 指向 `RM-INPUT-002`。

确定性验证（最终代码状态）：

```shell
cargo test -p spool-domain -p spool-daemon -p spool-platform   # PASS
swift test --package-path .                                    # PASS (15 tests / 3 suites)
./scripts/check                                                # PASS
./scripts/test-fast                                            # PASS
./scripts/test-contract                                        # PASS
./scripts/test-e2e                                             # PASS
./scripts/build                                                # PASS，.build/product
```

覆盖要点：`crates/spool-daemon/src/engine_host/tests.rs::pointer_gestures_outside_the_slot_drag_handle_remain_unowned` 现在从标题栏与内容区域起拖，在**另一个** Slot 中心松手，断言 `slot_drag.is_none()`、Split Handle 未激活、frame/interactive writes/settled writes/read 数、Window Chain、Slot Profile、Focus 均不变，无 tick、无 `ClosedHand`、无 `slot-feedback:`、未移动 Slot Handle。`crates/spool-platform/src/bin/spool-system-probe.rs` 新增 `RM-INPUT-001` 原生 pass-through 与 `RM-INPUT-002` Slot Drag 隔离 probe（含 daemon overlay 检测单测）。

Runtime commit: `d72ba426`。

## 真机验收（未执行，environment-blocked / UNVERIFIED，不宣称 PASS）

本轮按用户要求没有运行 `spool-system-probe` 二进制、`./scripts/test-system` 或任何 `real-machine-regression` 命令，也没有进行真实桌面交互。`./scripts/feature-preflight --deep --json` 当前为 `display_count: 0`，`accessibility`、`input-monitoring`（`screen_capture`）、`active_multi_space`、`window_space_write` 均 `BLOCKED`，因此以下三项保持未勾选：

- [ ] `RM-INPUT-001` 继续 PASS，严格验证原生标题栏/内容拖动 pass-through 且无旧 Drop Zone UI（`environment-blocked`：accessibility / input-monitoring BLOCKED，真实桌面 probe 已登记未执行）。
- [ ] 新增 `RM-INPUT-002` 在真实生产 daemon 与 helper 窗口上验证 Slot Drag 有效交换、Focus 跟随、Slot Profile 不变和一次 interactive layout；失败或缺少 profile 时不得写成 PASS（`environment-blocked`：accessibility / input-monitoring BLOCKED，真实桌面 probe 已登记未执行）。
- [ ] `RM-VISUAL-004` 由人类在真实 Chrome 标签转移中确认没有 Spool Slot Drag 目标或旧 Drop Zone 反馈（`UNVERIFIED`：chrome / visual-observation 未执行，未执行时保持 `UNVERIFIED`/`BLOCKED`）。

Application 内容拖动、文本选择与 Chrome 标签转移的确定性边界由上面的 EngineHost 测试与 probe 代码覆盖；其真实桌面行为仍由上述 `RM-INPUT-001` / `RM-VISUAL-004` 承担，不在本票写成 PASS。

## Comments

- 本 ticket 是输入边界与旧契约的 closeout；它不实现跨 Space、跨显示器或 Tiling/Floating 互拖。
- `RM-INPUT-002` 与 `RM-VISUAL-004` 仅登记到 runner 与 runbook；真实运行留待具备 accessibility / input-monitoring / chrome / visual-observation 的环境执行。
