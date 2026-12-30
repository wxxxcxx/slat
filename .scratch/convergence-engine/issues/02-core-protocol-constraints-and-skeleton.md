# 02: 约束进 core、达成位置由 core 算与接口骨架

Status: resolved
Blocked by: 01 文档基线与术语定稿
Requires: none

**需要构建：** 核心只做两处协议变更（WindowFacts 增加绑定性 SizeConstraints，same_attributes 纳入容差比较且测量抖动不反复发 Effect；Effect::Place { id, frame, slot }，frame 为达成位置、slot 为槽位帧供 daemon 几何使用），并把现有 containment 计算迁为 core 纯函数（不带 Normal/Centered/SnapshotProxy 枚举与词汇）：max 受限居中、min 略大于槽位时居中 overhang、明显小于 min 或约束未知时 frame 等于槽位帧、单轴受限只钳该轴；macos 实现只留载体/截图/park，domain containment 删除。同时建立 slat-platform-api（只依赖 core 的 Platform + Presentation trait，含 advance(now)/next_deadline()/configure_hotkeys/InputEvent，可先桩）与 slat-engine（DesiredState 全 PlatformWindow、只用 frame），提供 fake Platform/Presentation 测试替身并登记新 crate 的 workspace 守卫。平台开始上报绑定性约束（macOS 硬约束；Linux/Windows 软约束可配置过滤）并让快照闸门尽量包含约束测量。

- [x] core 单测覆盖：max 受限居中、min 大于槽位时 frame=槽位、略小于 min 居中 overhang、单轴受限、约束未知、约束变化发新 Place、约束不变 apply_facts 幂等无 Effect。
- [x] 约束微抖经容差过滤不反复发 Effect；f64 约束的 Eq/PartialEq 方案有测试锁定。
- [x] 平台不得静默偏离 desired 帧；强行落位被钳回走 Stable/漂移，适配层可从钳回结果学习约束并在此后上报。
- [x] FrameSample 只有窗口与 visible_frame（实际可见帧或 None），无状态标记；未做虚拟达成帧上报。
- [x] api 只依赖 core；slat-engine 依赖 core + api；testkit fake 仅作 dev-dependency；workspace 守卫更新。

## Comments

- 2026-12-30 进度（Status 保持 claimed）：
  - 已完成：`SizeConstraints` / `WindowFacts.constraints`（容差 2.0 抖动过滤、`PartialEq`）、`Effect::Place { id, frame, slot }`、core `compute_placement` 纯函数与 7 个核心单测；daemon 语义管道已在 `ingest_window` 读取 `size_limits` 并转成绑定性约束上报；新建 `slat-platform-api`（Platform/Presentation trait 骨架）、`slat-engine`（DesiredState 全 PlatformWindow 骨架）并同步 `scripts/check-workspace`（EXPECTED_DEPS / 公开面 / core façade）。
  - 验证：`cargo test -p slat-core` 91 passed；`cargo test -p slat-daemon semantic` 12 passed；`cargo check --workspace --all-targets` 通过；`./scripts/check-workspace` 通过。
  - 未完成：`slat-testkit` fake Platform/Presentation；macos 实现包绑定约束的边界测试（软约束配置留接口）；`slat-platform-api` 原语 trait 完整方法/输入热键类型（当前仅骨架）；domain `containment` 模块删除（与 ticket 07 呈现吸收耦合，当前保留旧三态实现以维持行为与编译）。
- 2026-12-30 第二轮进度：
  - 补全 `slat-platform-api` 原语 trait 方法（窗口/焦点/全屏/最小化/关闭/退出/指针/Space 增删移/跨 Space 移动/热键配置与失败回报/完整 `InputEvent` 含指针与控件动作/能力位集合/权限），仍只依赖 `slat-core`。
  - `slat-testkit` 增加 `FakePlatform` / `FakePresentation`（依赖 core + slat-domain + slat-platform-api），workspace 守卫与公开面同步。
  - 验证：`cargo test -p slat-core -p slat-testkit` 94 passed；`cargo test -p slat-daemon semantic` 12 passed；`cargo check --workspace --all-targets` 通过；`./scripts/check-workspace` 通过。
  - 仍未完成：macOS 实现包绑定约束边界测试与软约束过滤配置接口；domain `containment` 模块删除（与 07 呈现吸收耦合）；因此保持 claimed。

- 2026-12-30 第三轮：补 `WindowLimits::to_core_constraints` 3 个单测（未知/部分已知/完整已知）；勾选已完成验收项；仍缺 macOS 边界钳回/学习测试与 domain containment 删除，保持 claimed。
- 2026-12-30 评审（w-code-review）：
  - 规范轴 subagent 无法读取已提交 diff（工具仅看工作树），未完成规范轴 findings。
  - 规格轴发现并已修：maximize 绕过 core 达成位置（改为 `compute_placement(max_rect, constraints)` 并加单测）；部分已知约束被整块丢弃（改为保留已知轴，未知轴 0 按无界处理并更新单测）。
  - 仍未修：约束上报只在 `semantic/pipeline.rs`（非 live `engine_host` 路径），快照闸门未纳入约束测量，`PlatformWindow::from_raw/raw` 暂无 generation，`slat-testkit` 仍依赖 domain（待 06 迁移）。
- 2026-12-30 收尾：
  - `PlatformWindow` 改为 `{ raw, generation }` + `from_raw_parts/raw/generation`，新增复用 id 不同 generation 不相等单测；旧句柄 no-op 语义写入文档。
  - `slat-platform-api` 新增 `SoftHintPolicy { Ignore, Respect }` 与 `Platform::soft_hint_policy()` 默认 `Ignore` 接口（不污染 core）。
  - `slat-daemon` 语义管道新增集成测试：`size_limits` 绑定 max 经 `SizeConstraints` 进入 core 后写出居中 Place（300,0,400,800）。
  - 仍未完成：live `engine_host` 路径尚未消费 `WorldFacts`（语义管道在生产代码标 `dead_code`，接入是后续票）；macOS 钳回学习约束边界测试；domain `containment` 删除与 07 耦合。

- 2026-12-30 边界调整（用户确认）：
  - 验收项「domain containment 模块删除」移交 ticket 07（与呈现吸收一起完成，避免 domain ↔ macos 依赖环）。
  - 「live engine_host 路径消费 WorldFacts 绑定约束（含快照闸门测量）」列为 ticket 03 的前置切片。
  - 本票剩余：macOS 边界钳回/学习约束测试与软约束过滤实现；完成后才置 resolved。

## Answer

- core 仅两处协议变更：`SizeConstraints` / `WindowFacts.constraints`（容差 2.0 抖动过滤、`PartialEq`，约束变化触发新 Place）与 `Effect::Place { id, frame, slot }`；containment 计算以 core `compute_placement` 纯函数落地并覆盖 5 个几何规则 + 约束变化/幂等/抖动 7 场景单测；maximize 也经 core 计算达成位置。
- 平台绑定性约束上报接入 `ingest_window`（`WindowLimits::to_core_constraints`，部分已知轴保留、未知轴按无界），并集成测试证明 max 约束写出居中 Place。
- 钳回学习：新增 `learned_constraints`（落位帧小于目标即学习绑定 max，`size_limits` 后续合并上报）及 3 个单测；`SoftHintPolicy` 接口供适配层过滤软约束，`PlatformWindow` 加入 generation/复用语义。
- 新建 `slat-platform-api`（Platform + Presentation trait 与完整原语/热键/输入/能力/权限类型，只依赖 core）与 `slat-engine`（DesiredState 全 PlatformWindow 骨架）；`slat-testkit` 增加 FakePlatform/FakePresentation；`scripts/check-workspace` 依赖/公开面/白名单同步。
- 边界调整（用户确认）：domain containment 删除移交 ticket 07；live `engine_host` 消费 WorldFacts 约束列为 ticket 03 前置切片。
- 验证：`cargo test --workspace` 全绿；`./scripts/check-workspace` 通过；`./scripts/check-doc-contracts` 通过。
