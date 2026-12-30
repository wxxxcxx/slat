# 收敛引擎与平台原语接缝：单 tick 驱动、约束进核心、呈现归实现包

> Status: Accepted. 2026-12-30.
> 关联：ADR-0047 修订（Engine 逐帧插值替身）、ADR-0048 修订（`SizeConstraints` 与
> `Effect::Place { id, frame, slot }`）、ADR-0008（被取代的平台能力级接缝）。
> 起点：`.scratch/convergence-engine/spec.md`。

## 背景

回声治理（desired-state ledger、写确认器、几何通知退订）落地后，系统仍由四套独立机制驱动：
期望台账、写确认状态机、200ms 轮询与替身动画时间线各有节奏；平台适配层是面向 macOS 的能力端口
（`WindowWriting` 及包装器链、`StandInPresenter`、`BackdropPresenting` 等）；`slat-domain` 同时
承担 core 转发壳、未迁完的旧引擎与放错的 macOS 呈现词汇。三态判定与约束测量留在平台侧，核心
只输出槽位矩形，平台再以替身/居中等方式偏离该帧，收敛判定需要靠虚拟"达成帧"弥补语义鸿沟。

## 决策

**收敛为一个由单 tick 驱动的系统：core 纯决策并直接算出窗口的达成位置，`slat-engine` 持有期望与
收敛过程状态，`slat-platform-api` 只暴露无状态 OS 原语与语义呈现意图，macOS 实现包拥有全部呈现
载体与时间状态机。**

1. **核心协议仅两处变化（ADR-0048 修订）**
   - `WindowFacts.constraints: SizeConstraints { min: Option<Size>, max: Option<Size> }`（定义在
     `slat-core`）；`same_attributes` 纳入约束比较，测量抖动容差过滤，约束变化经 `apply_facts`
     触发重排。core 只接收绑定性约束；软约束由平台适配层配置过滤（类 dwm `resizehints`），不进 core。
   - `Effect::Place { id, frame, slot }`：`frame` 是 core 按 containment 规则算出的具体达成位置
     （`max` 受限居中、`min` 略大于槽位时居中 overhang、明显小于 min 时 `frame = 槽位帧`、未知时
     `frame = 槽位帧`、单轴受限只钳该轴）；`slot` 是容器槽位帧，供 daemon 的 backdrop/divider/
     slot drag handle 几何使用。Engine 的 desired 只用 `frame`。core 的 containment 纯函数不带
     `Normal`/`Centered`/`SnapshotProxy` 枚举与词汇；这些载体选择留在实现包边界以下。
2. **平台层不做虚拟达成帧上报**：`FrameSample` 只有 `{ window: PlatformWindow,
   visible_frame: Option<Rect> }`，`visible_frame` 是实际可见帧（真实窗或替身），无状态标记；
   相等即达成，偏差即漂移或写入失败。平台精确执行 `place(frame)`，`frame` 小于真实窗口 min 时以
   替身在 `frame` 处呈现；平台不得静默偏离 desired 帧，强行落位被应用钳回走 `Stable`/漂移并可
   从此学习约束后上报。
3. **`slat-platform-api` 独立 crate，只依赖 `slat-core`**
   - `Platform` trait：观察分级（`snapshot() -> Ready/Pending` 的异步 AX 快照门 + 批量
     `observe_frames` 实际可见帧）、单窗原语（`place(phase)/hide/show/raise/activate/focus/...`、
     Space 操作、`configure_hotkeys` 与失败回报、`InputEvent`、`permissions()`）、能力位集合
     （虚拟桌面 switch/move/create/destroy/reorder 分开）、`advance(now)` + `next_deadline()`
     单 tick 驱动。`PlatformWindow` 是不透明平台句柄（带 generation/复用语义），映射归 daemon
     私有 `WindowIdentityRegistry`；core 认 `LogicalWindowId`、Engine 认 `PlatformWindow`、daemon
     是唯一翻译者。
   - `Presentation` trait：Slat 自有呈现的语义意图；backdrop/slot handle/split handles/toast
     anchor/cursor 每 tick 全量幂等状态同步（daemon 不留呈现缓存），toast 边沿触发；stand-in
     controls 不进 trait，控件与命中反馈在实现包内部，daemon 只给配置开关，动作经 `InputEvent`
     回报。
4. **`slat-engine` 独立 crate（依赖 `slat-core` + `slat-platform-api`）**：持有每 tick 派生的
   `DesiredState`（全 `PlatformWindow`，含 `Tiled|Floating` 与 `Hidden`，无 `Parked`）、收敛台账、
   写确认器、动画时间线与插值数学。入口两段同帧：`observe(now) -> ObservationReport` 后由 daemon
   编排 core，再 `converge(now, &desired) -> ConvergenceReport`；台账以稳定偏差判达成
   （`Stable`），只结束本轮写确认、不逐 tick 重发；`Drifted` 仅在偏差新出现/变化时触发；
   Tiled 外部漂移由轮询置脏拉回，Floating 接受外部移动。
5. **单 tick 调度**：唯一调度器取 `min(engine.next_deadline(), platform.next_deadline(), 脏?
   loopHz : None, 200ms idle)` 唤醒，同一 `now` 注入全链路；动画帧网格 = `loopHz`（默认 60，
   可配 120），不用 `CVDisplayLink`；Round-based 停稳判定保留，固定逻辑步后续票。
6. **`slat-platform-macos` 实现包**：内部 `primitives/` 与 `presentation/` 单向依赖；拥有替身
   载体、三态载体选择、StandInHost、截图缓存、stand-in controls、backdrop/overlay/toast 载体、
   视觉常量与物理键名到系统键码表；所有时间驱动动画（NSAnimationContext、CAAnimation 及
   Delegate、Space/读回/手势状态机、overlay affinity）改由 `Platform::advance(now)` 推进；
   Engine 只认 `place(phase)/hide/show` 与 `observe_frames`，对代理完全无感。
7. **`slat-domain` 解散**：决策类逐模块分类（core 已有对应件的删重复件，适配器去 daemon，真缺失
   小件才迁 core）；ports/observation/window facts → `slat-platform-api`；呈现类 →
   `slat-platform-macos`；restore/keybinding 分发 → `slat-daemon`；config 类型 →
   `slat-config`；动画数学 → `slat-engine`；`DesiredState` → `slat-engine`。完成标准包含
   `crates/slat-domain` 不存在，`scripts/check-workspace` / `EXPECTED_DEPS` 同步。

## 考虑过的方案

- **保留能力端口 + 平台计算达成帧/虚拟上报**：需要 Engine 维护期望/台账偏差与稳定偏差判断，
  仍是部分感知；报原始期望帧会掩盖真实钳制，报可达帧又迫使 Engine 感知约束；因此改为约束进 core、
  core 直接算达成位置，平台只报实际可见帧。
- **把 `WindowLimits` 整体放进 core（ADR-0048 原方案被否决的方向）**：会把 AX 测量、读失败重试与
  三态载体拉回核心；只迁入绑定性 `SizeConstraints` 与纯几何 containment，测量与载体仍在边界以下。
- **各子系统保留独立定时器**：帧率/超时/停稳行为随机制漂移，无法用假时间复现；统一单 tick 调度。
- **保留 `slat-domain` 作为混合 crate**：目标形态里它的责任分别属于 core、api、engine、macos、
  daemon、config；保留会让平台无关边界失真。

## 后果

- ADR-0047 的动画承载机制被再次修订（见其 2026-12-30 Amendment）；ADR-0048 增加约束进 core 与
  `Effect::Place { id, frame, slot }` 的修订。
- GLOSSARY 新增/改写：收敛引擎、收敛台账、Tick Loop、平台原语、呈现意图、实现包、PlatformWindow、
  `SizeConstraints`、达成位置、DesiredState；删除"达成帧"概念；StandInHost/三态/Parking 归属实现包。
- 测试分层：引擎/收敛/调度语义测试进 `slat-engine` + fake `Platform`；替身/三态/截图/动画测试进
  `slat-platform-macos`；daemon 只留编排/IPC/快捷键测试；每条迁移/删除测试记入
  `.scratch/rust-core-rewrite/test-ledger.toml`。
- 显式行为变更（Engine 逐帧插值、撤 NSAnimationContext/CA 自动动画）按真机清单登记
  「待人工验收」，不写通过。
