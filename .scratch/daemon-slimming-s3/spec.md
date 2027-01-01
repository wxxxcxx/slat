# slat-daemon 瘦身：S3 把 platform-api 的纯 domain/状态机迁入 core 与 config

Status: ready-for-agent

## 问题陈述

`slat-platform-api/src/legacy/` 仍持有大量本应属于纯核心与配置层的业务状态机：

- `known_spaces`、`tree`、`floating`、`floating_geometry`、`slot_drag`、`restore/core` 与 `layout` 的纯状态/布局逻辑仍留在接口层；
- `config`、`keybinding` 的类型、默认值与参数解析仍放在接口层；
- 旧三态放置状态机 `WindowTileState`/`evaluate_window_state*` 与 `slat-core::compute_placement` 重复，并把 `SnapshotProxy`/`ParkedRealWindow` 等呈现语义混进放置判断；
- `LayoutMemory` 依赖呈现层的 `LayoutEffect`，无法在不破坏 core 零呈现不变量的前提下直接搬入 core。

S1、S2 已完成并合入 `main`；S4 及以后的呈现、Toast、Overlay、StandIn、时间线、写入策略与 daemon 业务决策迁移不在本规格范围。

## 解决方案

按文件族把纯状态/布局逻辑迁入 `slat-core`，把配置/键位值类型与解析规则迁入 `slat-core`/`slat-config`，接口层只保留端口、必要 DTO 与尚未迁出的呈现适配（S4+ 再归位）。

### 1. 配置与键位（M03）

- `keybinding` 的值类型与纯解析（`HotkeyAction`、`KeyChord`、`KeyChordError`、`HotkeyCommand`、`HotkeyCommandError`、`KeyBinding`、`KeyBindingTable`、`from_parts*`）迁入 `slat-core`。
- `config` 的纯配置值类型、默认值、解析辅助（`LayoutConfig`、`OffscreenCorner`、`BackdropConfig`、`BackdropStateConfig`、`StandInControlsConfig`、`ToastConfig`、`ToastStrokeConfig`、`ToastPosition`、各默认常量以及它们依赖的 `KeyModifiers`、`SpaceSwitchAnimation`、`BackdropColor`/`PresentationColor` 纯值）迁入 `slat-core`。颜色只作为配置值，不引入任何平台/AppKit 类型。
- `slat-config` 继续负责 JSON/TOML/YAML 校验与解析，改为直接消费 `slat-core` 的类型；必要时同步 `scripts/check-workspace` 的依赖/公开面守卫。
- `slat-platform-api::legacy` 删除 config/keybinding 模块及对应导出；daemon、macOS、system probe、CLI 更新为引用 core 类型。

### 2. core 布局状态原语（M01 共享批次）

- 迁入 `tree` 的 `ContainerTree`/`ContainerNode` 与 `chain` 的 `spine_tree`/spine id helpers 到 `slat-core`，使其只依赖 core 值类型与 core `LayoutConfig`。
- 迁入 `floating` 的纯分类器与分类缓存（`WindowClassifier`、`FloatingClassificationCache`、分类事实、`MaximizeWindowDisposition` 纯判断）到 core；依赖 `LiveWindow` 的适配转换留在 API（`LiveWindow` 是 API 端口 DTO）。
- 迁入 `floating_geometry.rs` 全部纯几何规则与测试到 core。
- 把 `LayoutMemory` 迁到 core，但保持 core 零呈现：core 的 `LayoutMemory<E, F>` 只持有泛型的每窗布局记录 `E: LayoutRecord` 与事实负载 `F`，以及 window facts、失配重试、确认与待定落位等纯状态机；`LayoutRecord` 仅暴露几何/可见性语义（`frame`、`visible_rect`、`hides_real_window`、`reanchor_offscreen`），不出现 `SnapshotProxy`/`ParkedRealWindow`/`Proxied`/`Accommodated`/`standin` 等词汇。
- API 为 `LayoutEffect` 实现 `LayoutRecord`，并以 API 扩展 trait 提供呈现专属投影（`has_standin_proxy`、`projected_snapshot_target`、`record_resident_proxy` 等）；`LayoutEffect` 的呈现语义留在 API/后续 S4+ 归位。
- 核心新增纯放置结果 `PlacementOutcome`/`evaluate_placement(container_rect, constraints)`：以现有 `compute_placement` 计算钳制+居中达成帧，返回 `Normal`/`Centered`/`BelowMinimum`（纯几何），不携带三态呈现枚举；容差常量、`rectangles_within_tolerance`、`calculate_offscreen_rect` 等纯几何一并归 core。

### 3. 槽位拖拽（M01）

- `SlotDragState`、`SlotDragContext`、`SlotDragTarget`、`SlotDragWindowRect` 与纯 handle 几何（`source_slot_placement`、`handle_rect`）迁入 core。
- core 不感知 `InteractionPresentationSpec`：拖拽上下文只接收 handle 命中尺寸（`Size`）；API 保留 `SlotDragHandlePlacement` DTO、可见区域/reveal 状态与依赖 `Window`/`ProcessId` 的 `hovered_tiled_window` 适配，以及兼容的 placement 辅助函数。

### 4. 布局放置状态机替换（M01 重点）

- 删除 API `legacy` 中的 `WindowTileState` 与 `evaluate_window_state*` 重复状态机；放置的达成帧统一由 core `evaluate_placement`/`compute_placement` 计算。
- API 布局层保留当前呈现适配（`LayoutEffect` 及 SnapshotProxy/镜外停放的呈现细节，留给 S4+ 移入实现包），但只从 core 放置结果派生，不再复制钳制/居中数学；Maximize exit plan/placement 与布局测试改为围绕 `LayoutEffect`/core 放置结果。
- 不改变现有替身、动画、SnapshotProxy、停放的可见行为；仅移除重复状态机与旧词汇。

### 5. KnownSpaces（M01）

- `KnownSpaces`/`KnownSpaceState`/`KnownSpaceView`、Maximize 状态/结果、Space 查询/迁移/比例/顺序/焦点命令与 live-window reconcile 状态机迁入 `slat-core`。
- `KnownSpaces<E: LayoutRecord, F>` 与其 `LayoutMemory<E, F>` 保持泛型；API 侧以类型别名固定 `LayoutEffect` 与 `WindowLimits`。core 不命名任何呈现类型或端口类型。
- `LiveWindow` 到 core 的接入通过 core 定义的纯事实 trait（如 `ReconcileWindow`/分类事实）完成，API 为 `LiveWindow` 实现该 trait；依赖 `DiagnosticsReporting`/`StandInPresenter`/`WindowReading`/`WindowWriting` 的布局桥接方法留在 API 扩展 trait。
- Maximize 状态中不再保留 `target_was_parked`/`target_was_proxy` 等呈现标记字段；只保存纯 frame/泛型返回记录，由 API 按 `E=LayoutEffect` 解释。core 标识符避免 park/proxy/standin 词汇。

### 6. restore 纯部分（M01）

- 迁入 `restore` 的纯几何（`centered`、`is_offscreen`、`frame_is_visible`、`reanchored_park_frame`）、常量/结果类型（`RescueOutcome`、`RescueSummary`、restore 常量）与 `RestoreGroup`/`group_windows_by_pid` 到 core。
- 依赖端口与线程/等待的 `RestoreService`、`ParallelRestoreService` 与 `restore/core` 的 IO 编排不能进入零 IO 的 core，保留在 API（S4+ / 平台封装阶段再归位）；README 说明这不违反 S3 的纯状态迁移范围。

### 导出与消费者

- 删除 `legacy/mod.rs` 中已迁出模块的对应导出；daemon、macOS、system probe、CLI、config 更新到 core/config 的直接引用。
- 同步 `scripts/check-workspace`（公开面/文件允许表/依赖），`cargo fmt --all`。
- 旧测试随实现迁入 core；路径变化在 `.scratch/rust-core-rewrite/test-ledger.toml` 逐条登记旧→新测试身份，不得静默删除测试。保留既有测试名（仅文件路径变化）以方便 ledger 对照。

## 用户故事

1. 作为架构维护者，我希望 `KnownSpaces`、`LayoutMemory`、`SlotDragState` 与容器树/浮动分类/浮动几何/布局纯几何位于 `slat-core`，以便接口层不再持有业务状态机。
2. 作为架构维护者，我希望 `legacy` 中不再定义 `KnownSpaces`、`LayoutMemory`、`WindowTileState`、`evaluate_window_state`，以便旧放置状态机不再与 core 重复。
3. 作为架构守卫者，我希望 `slat-core` 源码不出现 `SnapshotProxy`/`ParkedRealWindow` 或代理/停放/替身呈现标记，以便 core 保持零呈现。
4. 作为引擎维护者，我希望 core 放置结果用 `compute_placement` 统一计算钳制+居中达成帧，以便平台只执行 place 并如实返回可见帧。
5. 作为配置维护者，我希望 config/keybinding 的默认值与解析规则位于 core/config，接口层只留端口与必要 DTO，以便 CLI/RPC 参数兼容有单一来源。
6. 作为测试维护者，我希望随迁的旧测试继续运行，路径迁移在 ledger 中逐条可追溯，以便不放宽行为覆盖。
7. 作为真机验收者，我希望 S3 保持现有替身、三态与动画语义不变，以便 `core` 真机 suite 仍 `FAIL: 0`。

## 实现决策

- core 约束：零 IO、零时钟、零平台/AppKit、零呈现；不新增 crate 依赖；`check-workspace` 同步更新公开面/allowlist 与依赖。
- `LayoutMemory<E, F>` 仅保存泛型记录与纯状态机；呈现查询放 API 扩展 trait；`LayoutEffect` 暂留 API。
- `KnownSpaces` 使用默认类型参数方便 core 纯测试；API/daemon/probe 在各自模块定义本地别名固定具体类型，不把 `KnownSpaces` 重新从 API 导出。
- 不删弱替身/动画/StandIn 逻辑；SnapshotProxy/ParkedRealWindow 的呈现行为继续由 API 现有路径承担，数值/时序不变。
- restore 只迁纯几何/类型/分组；IO 编排留 API。
- 旧测试保持测试函数名并随文件迁移；所有旧路径→新路径在 test-ledger 中登记。

## 测试决策

- 每个 ticket 先跑受影响 crate 的 lib 测试，合并后跑 `cargo test -p slat-core -p slat-engine --lib`、`cargo test --workspace`、`./scripts/check`（最终主分支）。
- 真机：最终在 `main` 干净工作树执行 `./scripts/real-machine-regression run --suite core --json`，只接受 `FAIL: 0`，保留基线 18 PASS / 0 FAIL / 9 BLOCKED（单显示器/单 Space 限制不得写成 PASS）。
- 验收输出逐条写入最终 ticket Answer。

## 不在范围内

- S4 及之后：daemon 呈现/Toast/Overlay Reveal、StandInHost controls/确认/回退、动画时间线/过渡、平台写入策略/desired 捕获、Space/Rules/Maximize/Floating/Execute/Focus 的业务决策迁移、SkyLight handover、reconcile 策略、最终清理。
- 任何替身/动画逻辑的删除或弱化。
- 新增架构层或 crate；修改 core 零 IO 约束。

## 补充说明

审计依据：`docs/audits/daemon-slimming-audit.md` 的 S3（M01+M03），基线 `main` = `2bad9479`。S3 按文件族拆为多个 ticket，依赖关系见各 ticket；实现后执行 `w-code-review` 双轴评审并修复发现。
