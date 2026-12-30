# 收敛引擎抽出 + platform-api 拆分（定稿）

Status: final（设计决策全部已定；基线冒烟方式已选 (a) 授权 agent 真机跑）
完成标准：目标形态落地；`crates/slat-domain` 不存在；`scripts/check-workspace` 与 `EXPECTED_DEPS` 同步。

范围：一票走完目标形态，内部拆 10 个串行 ticket；每个 ticket 独立提交、可回滚、过相关测试。
core 不整包吸收 domain：按模块分类处理（见第 1 节）。`now` 只注入迁移部分（实测 79 处
`Instant::now()`）。固定逻辑步/补步不做，保留 round-based 判定。

## 0. 决策摘要

- 单 tick 驱动全部定时器；定时器清单见 `.scratch/convergence-engine/timer-inventory.md`
  （A 组 daemon、B 组 impl、C 组 IO 超时/采集预算排除，同步等待改 `Pending`/非阻塞）。
- 动画插值进 Engine：替身自有 NSWindow 逐帧 `setFrame`，撤 NSAnimationContext；ADR-0047 修订；
  显式行为变更，真机对比手感；所有时间驱动动画改 tick 逐帧，删除 QuartzCore 自动动画与回调。
- 替身载体、三态判定、StandInHost、截图缓存、stand-in controls（含命中/动作识别）全部进
  `slat-platform-macos`；Engine 只认 `place(phase)/hide/show`，对代理完全无感。
- 单调度器：`next = min(engine.next_deadline(), platform.next_deadline(), 脏? loopHz : None,
  200ms idle)`，同一 `now` 注入全链路；动画帧网格 = `loopHz`（默认 60，可配 120）；
  不用 `CVDisplayLink`。
- `Platform` 增加 `advance(now)` + `next_deadline()`；实现包不得自排定时器/阻塞等待/自读时钟。
- 同帧两段 `observe → core → converge`，不接受一帧滞后。
- **协议变更仅两处（ADR-0048 修订）**：
  1. `WindowFacts` 增加 `constraints: SizeConstraints { min: Option<Size>, max: Option<Size> }`
     （定义在 `slat-core`）；`same_attributes` 纳入 constraints；测量抖动容差过滤；f64 约束的
     Eq 处理在 ticket 02 选定并配测试（见第 2 节）。
  2. `Effect::Place` 增加 `slot` 字段：`Place { id, frame, slot }`；`frame` 是 core 算出的
     达成位置（具体帧），`slot` 是容器槽位帧（供 daemon 的 backdrop/divider/slot drag handle
     几何使用）；Engine 的 desired 只用 `frame`。
- **达成位置由 core 算，平台层不算达成帧**：不做虚拟上报。`evaluate_window_state` 的
  containment 逻辑迁入 core 纯函数（不带 Normal/Centered/SnapshotProxy 枚举与词汇）；macos
  实现包只留替身载体/截图/park；`slat-domain` 的 containment 模块删除。
- 平台层职责收缩：测量并上报绑定性约束、精确执行 `place(frame)`、`frame` 小于真实窗口 min 时
  以替身在 frame 处呈现、`observe_frames` 如实返回实际可见帧。软约束不上报、强制落位（适配层
  配置，类 dwm resizehints），不进 core。
- `FrameSample` 只两字段 `{ window: PlatformWindow, visible_frame: Option<Rect> }`，`visible_frame`
  为实际可见帧（真实窗或替身），无任何呈现状态标记；相等即达成，偏差即漂移/写入失败。
- 身份：core 认 `LogicalWindowId`、Engine/Platform 认 `PlatformWindow`、daemon 是唯一翻译者；
  `DesiredState` 直接带 `PlatformWindow`（无 `IdentityMap`）；`PlatformWindow` 带 generation/
  复用语义。
- `Presentation` trait 收进 `slat-platform-api`，api 只依赖 core。
- `slat-domain` 解散；`slat-engine` 独立 crate（依赖 core + platform-api）；`DesiredState` 住
  `slat-engine`。
- 真机项登记「待人工验收」，不写通过。基线冒烟方式：(a) 授权 agent 开工前真机跑当前 main HEAD
  `44cfa2a9`（含 `41170252` 回声治理）的基线冒烟。

## 1. Crate 结构与 domain 归属

```text
slat-core            协议（WorldFacts/Effect/Command）+ 决策（多数已在 core；只接收 domain
                     分类后真缺失的小件与第 2 节两处协议变更）
slat-config          config 类型
slat-platform-api    依赖 slat-core；Platform + Presentation trait、ports/observation/window facts
slat-engine          依赖 slat-core + slat-platform-api；DesiredState、收敛台账、确认器、
                     动画数学（easing/interpolate）、时间线
slat-platform-macos  原 slat-platform；依赖 slat-core + slat-platform-api + worker protocol + objc；
                     primitives/ + presentation/ 单向依赖；最终不依赖 slat-domain
slat-daemon          依赖 slat-core + slat-config + slat-platform-api + slat-engine + slat-ipc；
                     编排 / IPC / 快捷键分发 / restore / keybinding 分发 / WindowIdentityRegistry
slat-testkit         fake Platform + Presentation，只作 dev-dependency；依赖 core + api
slat                 组合根：装配 slat-platform-macos 注入 slat-daemon
slat-cli / slat-system-probe  随类型迁移更新依赖
```

domain 解散归属（ticket 02/03/06/07/09 分摊）：

| domain 内容 | 去向 | ticket |
|---|---|---|
| `DesiredState` | `slat-engine` | 02 |
| containment / `evaluate_window_state` | `slat-core` 纯函数；domain containment 模块删除 | 02 |
| reconcile 调度、动画数学（easing/interpolate） | `slat-engine` | 03 |
| ports / observation / window facts | `slat-platform-api` | 06 |
| presentation / native_anim 呈现状态 / standin / standin_controls / backdrop / overlay / layout_presentation / capture | `slat-platform-macos` | 07 |
| 决策类：逐模块分类——core 已有对应件的删重复件（tree/known_spaces 旧引擎状态、rules 门面等）；适配器去 daemon；真缺失小件（如 floating 分类器）才迁 core | core / daemon / 删除 | 09 |
| restore / keybinding 分发 | `slat-daemon` | 09 |
| config 类型 | `slat-config` | 09 |
| 其余残留 | 删除 `crates/slat-domain` | 09（10 验收） |

- core 验收：`WorldFacts`/`Effect`/`Command` 协议形状与对外语义按第 2 节仅两处变化；其余 diff
  只限清单内模块搬迁/可见性/导出调整，现有核心测试守护等价；不整包吸收 known_spaces/tree。
- `WorldFacts` 仍由 daemon 语义/身份层构造（`WindowIdentityRegistry` 把 `PlatformWindow` 翻成
  `LogicalWindowId`），platform 不出产 `WorldFacts`。
- `PlatformWindow`：api 不透明句柄，字段私有，只有实现包构造/解释；内部带 generation 或等价机制，
  句柄失效后旧样本/旧 `place/hide/show` 不得误认复用了同一 OS id 的新窗（no-op）。
  映射归 daemon 私有 `WindowIdentityRegistry`，不成为跨 crate 公开类型；句柄退休时清映射。

## 2. Core 协议变更与约束/达成位置

### 协议形状

```rust
// slat-core
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SizeConstraints {
    pub min: Option<Size>,
    pub max: Option<Size>,
}

pub struct WindowFacts {
    /* 现有字段 + */
    pub constraints: SizeConstraints, // None = 无已知界限；未知与无界对 core 等价，
                                      // 区别只在平台层是否继续测量，不进 core
}

pub enum Effect {
    Place { id: LogicalWindowId, frame: Rect, slot: Rect },
    Hide { id: LogicalWindowId },
    /* 其余不变 */
}
```

- `WindowFacts::same_attributes` 纳入 `constraints` 比较；约束变化经 `apply_facts` 触发重排。
  测量抖动用容差过滤，不得因约束微变反复发 `Effect`。
- `WindowFacts` 现 derive `Eq`：f64 约束在 ticket 02 选定处理并配测试——推荐改 `PartialEq`
  （移除 `Eq` derive）并在 `same_attributes` 内用容差比较约束；若保留 `Eq` 则量化并配边界测试。
- `Effect::Place.frame` 是 core 算出的达成位置（具体帧）；`slot` 是容器槽位帧，供 daemon 的
  backdrop / divider / slot drag handle 几何使用。Engine 的 desired 只用 `frame`，不用 `slot`。
  `Hide` 等其余 Effect 不变。

### core 计算规则（保留现有 containment 语义，不带三态枚举/词汇）

- 槽位尺寸超过已知 `max`：尺寸钳制到 `max`，在槽位内居中（例：窗口宽度达不到全屏槽位，`frame`
  为居中的具体帧）。
- 槽位略小于 `min`（现有 `MINIMUM_SIZE_SHRINK_SLACK` 内）：`frame` 尺寸取 `min`，居中 overhang。
- 槽位明显小于 `min`：`frame = 槽位帧`。真实窗口放不进时平台以替身在 `frame` 处呈现；选载体是
  平台机制，core 不知道替身存在。
- 约束未知（`None`）：`frame = 槽位帧`；平台测出约束后经 facts 更新触发重排。新窗口的 snapshot
  readiness 闸门应尽量包含约束测量，避免先按槽位落位再跳居中。
- 单轴受限只钳制该轴，另一轴用槽位尺寸，居中只在受限轴。
- core 纯函数实现既 `evaluate_window_state` 计算；`Normal/Centered/SnapshotProxy` 枚举与词汇
  不进 core；macos 实现包只留替身载体/截图/park；domain containment 模块删除。
- core 单测覆盖：max 受限居中、min 大于槽位 `frame = 槽位`、略小于 min 居中 overhang、单轴受限、
  约束未知、约束变化发新 `Place`、约束不变 `apply_facts` 幂等无 `Effect`。

### 约束上报与平台职责

- core 只接收**绑定性约束**。macOS 硬约束如实上报；Linux/Windows 软约束由平台适配层过滤不上报
  （`constraints` 全 `None`），core 按槽位帧落位、平台强行执行，居中/钳制前置整套跳过；是否尊重
  软约束是适配层配置（类 dwm `resizehints`），不进 core。
- 平台不得静默偏离 desired 帧：忽略约束只能通过不上报实现。强行落位被应用钳回时走 settlement
  `Stable` 与漂移逻辑；适配层可从钳制结果学习约束并在此后上报。
- 平台层职责：测量并上报绑定性约束、精确执行 `place(frame)`、`frame` 小于真实窗口 min 时以
  替身在 `frame` 处呈现、`observe_frames` 如实返回实际可见帧（真实窗或替身）。
- ADR-0048 修订：删除/改写"limits 不进 core"的排除条款，写明约束进 core、三态载体仍在平台
  边界以下。

## 3. Platform trait（api 草稿）

```rust
// slat-platform-api（只依赖 slat-core）

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PlatformWindow(/* opaque；内部 generation + OS id */);

// --- 观察 ---

pub enum SnapshotReadiness { Ready(Snapshot), Pending }
pub fn prepare_snapshot(&mut self);
pub fn snapshot(&mut self) -> SnapshotReadiness;

pub struct Snapshot {
    pub windows: Vec<ObservedWindow>,
    pub focus: Option<PlatformWindow>,
    pub displays: Vec<DisplaySpaces>, // core 类型
    pub permissions: Permissions,
}
pub struct ObservedWindow {
    pub handle: PlatformWindow,
    pub pid: ProcessId,
    pub space: Option<SpaceId>,
    pub bundle_id: Option<String>,
    pub app_name: Option<String>,
    pub title: Option<String>,
    pub subrole: Option<String>,
    pub layer: WindowLayer,
    pub is_standard: bool,
    pub is_resizable: bool,
    pub has_titlebar: bool,
    pub is_minimized: bool,
    pub is_full_screen: bool,
    pub is_hidden: bool,
    pub constraints: SizeConstraints, // 绑定性约束（core 类型）；快照闸门尽量包含约束测量
}

/// 批量几何核对；不等待 AX 快照代次。如实返回实际可见帧（真实窗或替身），
/// 不做虚拟达成帧上报。请求的句柄不在返回列表中 = 消失（只停止写确认，不碰成员关系）。
/// 仅供收敛判定；指针命中与焦点几何不得使用。
pub fn observe_frames(
    &mut self,
    windows: &[PlatformWindow],
) -> Result<Vec<FrameSample>, PlatformError>;

pub struct FrameSample {
    pub window: PlatformWindow,
    /// 实际可见帧（真实窗或替身）；None 永远只表示不可见（Hidden/最小化/异 Space
    /// 在 desired 生成与 facts 层区分），不解释为 Gone。
    pub visible_frame: Option<Rect>,
}

// --- 窗口原语 ---

pub struct PlaceRequest {
    pub frame: Rect,             // core 算出的达成位置；平台精确执行
    pub axes: WriteAxes,
    pub reach: Reach,
    pub constrain: bool,
    pub interactive: bool,
    pub phase: Phase,
    pub pid: Option<ProcessId>,
}
pub enum Phase { Moving, Arrived }
pub enum WriteAxes { Full, PositionOnly, SizeOnly }
pub enum Reach { Visible, OffSpace }

pub fn place(&mut self, window: PlatformWindow, request: PlaceRequest);
pub fn hide(&mut self, window: PlatformWindow); // macOS 内部 park，park frame 实现定
pub fn show(&mut self, window: PlatformWindow, frame: Rect);
pub fn raise(&mut self, window: PlatformWindow);
pub fn activate(&mut self, window: PlatformWindow);
pub fn focus(&mut self, window: PlatformWindow); // 完整焦点移交，保持现 activate 行为
pub fn minimize(&mut self, window: PlatformWindow);
pub fn press_minimize_button(&mut self, window: PlatformWindow);
pub fn enter_fullscreen(&mut self, window: PlatformWindow);
pub fn exit_fullscreen(&mut self, window: PlatformWindow);
pub fn press_fullscreen_button(&mut self, window: PlatformWindow);
pub fn close(&mut self, window: PlatformWindow);
pub fn terminate_application(&mut self, pid: ProcessId);
pub fn warp_pointer(&mut self, point: Point) -> Result<(), PlatformError>;

// --- Space ---

pub enum SwitchMode { Instant, Slide, Custom }
pub fn switch_space(
    &mut self, display: &DisplayId, target: SpaceId, mode: SwitchMode,
    duration_ms: u32, origin: Option<SpaceId>,
) -> SpaceSwitchOutcome;
pub fn create_space(&mut self, display: &DisplayId) -> CreateSpaceOutcome;
pub fn destroy_space(
    &mut self, display: &DisplayId, space: SpaceId, index: usize,
) -> DestroySpaceOutcome;
pub fn move_space(
    &mut self, display: &DisplayId, space: SpaceId, target_index: usize,
) -> MoveSpaceOutcome;
pub enum MoveWindowsOutcome { Dispatched, Unsupported, Failed, Indeterminate }
pub fn move_windows_to_space(
    &mut self, windows: &[PlatformWindow], space: SpaceId,
) -> MoveWindowsOutcome;

// --- 输入与热键 ---

/// 平台无关物理键枚举 + Super/Alt/Ctrl/Shift；键名→系统键码表在 macos 实现包。
pub struct HotkeyChord { pub key: PhysicalKey, pub modifiers: HotkeyModifiers }
pub struct HotkeyBinding {
    pub id: u32,        // daemon 分配的稳定 id；daemon 把 id 映射为命令
    pub chord: HotkeyChord,
    pub consume: bool,  // 资格快照当前是否吞键；资格变化由 daemon 重新 configure
}
pub struct HotkeyConfigureReport { /* 对齐现 HotkeyStartReport：成功/逐条失败，不返回 () */ }
pub fn configure_hotkeys(&mut self, bindings: &[HotkeyBinding]) -> HotkeyConfigureReport;

pub enum InputEvent {
    Hotkey { id: u32 },
    Pointer(/* 平台无关指针事件 */),
    ControlAction(StandInControlAction), // Minimize/Fullscreen/Close（impl 识别控件命中）
}

/// tick 帧采样；事件回调只入队，不直接改状态（唯一例外见热键吞键方案）。
pub fn drain_input(&mut self) -> Vec<InputEvent>;

// --- 单 tick 驱动 ---

/// 每 tick 调一次：推进 impl 内部所有时间状态机（逐帧替身动画、fade、toast 生命周期、
/// overlay affinity、Space 过渡/读回状态机等）。now 由 daemon 注入。
pub fn advance(&mut self, now: Instant);
pub fn next_deadline(&self) -> Option<Instant>;

// --- 能力与权限 ---

pub struct Capabilities {
    pub external_window_management: bool,
    pub hide_is_real: bool,
    pub geometry_write_synchronous: bool,
    pub desktops: DesktopCapabilities,
}
pub struct DesktopCapabilities {
    pub switch: bool, pub move_window: bool, pub create: bool,
    pub destroy: bool, pub reorder: bool,
}
pub enum PermissionState { Granted, Denied, NotDetermined, Unknown }
pub struct Permissions {
    pub accessibility: PermissionState,
    pub screen_recording: PermissionState,
}
pub fn capabilities(&self) -> Capabilities;
pub fn permissions(&mut self) -> Permissions;

pub enum PlatformError { Unsupported, PermissionDenied, TargetGone, Refused(String) }
```

### 热键吞键等价机制

现 CGEventTap 回调同步决定吞键或放行（Maximize/全屏/Close/Quit 看引擎资格）。保留同步判定：
tap 回调只读 daemon 发布的**资格快照**（每 binding 的 `consume` 原子快照）决定吞/放行，并把事件
入队；资格由 daemon 在 core 决策后通过 `configure_hotkeys` 更新。回调不改状态、不阻塞。禁止
一律吞键；该等价机制登记真机对比（热键放行/吞键场景）。

### 可见帧契约

- `FrameSample` 只有 `{ window: PlatformWindow, visible_frame: Option<Rect> }`，`visible_frame`
  是实际可见帧（真实窗或替身帧），不带任何呈现状态标记；Engine 对代理完全无感；相等即达成，
  偏差即漂移/写入失败。`None` 只表示不可见（Hidden/最小化/异 Space 在 desired 生成与 facts
  层区分，最小化/异 Space 排除收敛集），不解释为 Gone。
- `place` 声明式幂等：目标与 `phase` 不变时为 no-op，不重启过渡。
- 可见帧运动只来自期望变化与 Engine 插值；实现包自有过渡（Space 切换、落地 unpark）期间
  `observe_frames` 不呈现会触发 Engine 动作的伪偏差。
- 稳定偏差只结束本轮写确认（`WriteOutcome::Stable`），不逐 tick 重发 `place`。
- 请求句柄缺失 = 消失，只停止写确认；台账条目删除只由 core facts/desired 成员变化触发，
  daemon registry 退休映射。
- 防 churn：`Drifted` 只在偏差新出现或变化时触发；`place` 安顿为 Stable 后同一稳定偏差暂停
  再触发，直到 sample 再变、期望变化或 Manual Reconcile。Tiled 外部拖动由 200ms 轮询置脏
  `WindowMoved` 并 reconcile 拉回；Floating 接受外部移动。
- 平台不得静默偏离 desired 帧；`place(frame)` 精确执行；`frame` 小于真实窗口 min 时以替身
  在 `frame` 处呈现。

## 4. Presentation trait（api 草稿）

```rust
// slat-platform-api 第二个 trait；macos 实现包同时实现 Platform + Presentation
pub trait Presentation {
    // 状态同步：每 tick 传全量当前状态，幂等，impl 内部 diff；daemon 不留呈现缓存
    fn sync_backdrop(&mut self, space: Option<SpaceId>, surfaces: &[BackdropSurface]);
    fn sync_slot_drag_handle(&mut self, space: SpaceId, placement: Option<SlotDragHandlePlacement>);
    fn sync_split_handles(&mut self, space: SpaceId, placements: &[SplitHandlePlacement]);
    fn sync_toast_displays(&mut self, displays: &[ToastDisplayAnchor]);
    fn clear_interaction(&mut self);
    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>);
    fn set_cursor(&mut self, cursor: PointerCursor);

    // 边沿触发：只在 daemon 判断欠一条 Toast 时调用一次
    fn present_toast(
        &mut self, display: &DisplayId, frame: ToastFrame,
        text: &ToastText, spec: &ToastSpec,
    );

    // 替身控件只给配置开关；控件绘制、命中反馈、动作识别都在 impl 内部，
    // 动作经 InputEvent::ControlAction 回报给 daemon。
    fn set_standin_controls_enabled(&mut self, enabled: bool);
}
```

- 语义类型（`BackdropSurface`、`SlotDragHandlePlacement`、`SplitHandlePlacement`、`ToastText`、
  `ToastSpec`、`ToastDisplayAnchor`、`PointerCursor`、`StandInControlAction`）从 domain 迁入 api，
  不含 AppKit 类型；api 只依赖 core。
- Toast/hover/控件淡入淡出等时间推进全部走 `Platform::advance(now)`，无 QuartzCore 回调。

## 5. DesiredState（slat-engine，只认 PlatformWindow）

```rust
pub struct DesiredState {
    pub windows: Vec<DesiredWindow>,
    pub focus: Option<PlatformWindow>,
    pub intents: Vec<WindowIntent>,
}
pub struct DesiredWindow {
    pub id: PlatformWindow,
    pub frame: Rect,                     // core Effect::Place.frame；slot 不进 desired
    pub visibility: DesiredVisibility,   // Shown | Hidden
    pub kind: DesiredWindowKind,         // Tiled | Floating（无 Parked）
    pub constrain: bool,
    pub fullscreen: Option<bool>,
    pub desktop: Option<DesktopTarget>,
}
pub enum DesiredVisibility { Shown, Hidden }
pub enum DesiredWindowKind { Tiled, Floating }
pub enum DesktopTarget { Space(SpaceId) }
pub enum WindowIntent {
    Raise(PlatformWindow),
    Minimize(PlatformWindow),
    Fullscreen { id: PlatformWindow, enter: bool },
    Close(PlatformWindow),
    QuitApp(ProcessId),
    SwitchSpace { display: DisplayId, target: SpaceId },
    MoveToSpace { id: PlatformWindow, space: SpaceId },
    CreateSpace { display: DisplayId },
    DestroySpace { display: DisplayId, space: SpaceId, index: usize },
    MoveSpace { display: DisplayId, space: SpaceId, target_index: usize },
    WarpPointer(Point),
}
```

- daemon 派生 desired 时用私有 `WindowIdentityRegistry` 把 core 的 `LogicalWindowId` 翻译成
  `PlatformWindow` 一次；Engine 全程不见 `LogicalWindowId`。`Effect::Place.slot` 只给 daemon
  的 backdrop/divider/slot drag handle 几何，不传 Engine。
- DesiredState 是每 tick 派生输入；收敛台账（已确认落地/停稳/预算/稳定偏差记录）是 Engine
  持久状态，GLOSSARY 区分二者。
- 每窗预算只在目标实质字段变化时重置；相同期望重复下达不重置。
- `fullscreen/desktop/focus` 为 `None` 不参与 `converged`；外部改变不算漂移。
- 隐藏/最小化/异 Space 在 desired 生成与 facts 层区分：Hidden 用 `visibility`，最小化/异 Space
  排除出收敛集；`observe_frames` 对不可见统一 `visible_frame: None`。

## 6. Engine（slat-engine）

```rust
pub struct Engine<P: Platform> { /* platform, ledger, confirmer, timeline, deadline state */ }

impl<P: Platform> Engine<P> {
    /// 阶段一（与 core 编排同帧）：平台观察（snapshot readiness + 批量可见帧采样）+ 输入帧采样，不写。
    pub fn observe(&mut self, now: Instant) -> ObservationReport;
    /// 阶段二：按 core 产出的期望推进写/插值/确认/台账，并调 platform.advance(now)。
    pub fn converge(&mut self, now: Instant, desired: &DesiredState) -> ConvergenceReport;
    pub fn wake(&mut self, reason: WakeReason);
    pub fn next_deadline(&self) -> Option<Instant>;
}

pub struct ObservationReport {
    pub snapshot: SnapshotReadiness, // daemon 用 registry 翻译成 WorldFacts（含 constraints）
    pub frames: Vec<FrameSample>,    // 待确认/受管句柄的批量实际可见帧
    pub input: Vec<InputEvent>,
}
pub struct ConvergenceReport {
    pub settled: Vec<(PlatformWindow, WriteOutcome)>,
    pub converged: bool,
}
```

daemon 单 tick 顺序（同帧）：

```text
now = clock.now()
obs = engine.observe(now)                  // platform snapshot + observe_frames + drain_input
facts = registry.translate(obs.snapshot)   // PlatformWindow -> LogicalWindowId（daemon 唯一翻译点）
core.apply_facts(&facts); handle commands / hotkeys / pointer / IPC
desired = build_desired(core, state)       // 每 tick 派生；daemon registry 翻成 PlatformWindow；只用 frame
rep = engine.converge(now, &desired)       // 写/逐帧插值/确认/台账 + platform.advance(now)
next = min(engine.next_deadline(), platform.next_deadline(), dirty? loopHz : None, 200ms idle)
schedule_once_at(next)
```

- Engine 内状态：期望收敛台账（按 `PlatformWindow`）、写确认器（四态/假停稳防护/预算）、
  动画时间线与插值数学（缓动/透明度从 `system_standin/port.rs` 迁入；时长来自配置经 daemon
  传入 Engine 构造参数）、每子系统 deadline 表。
- 写入：Engine 把期望变化转成 `place(Moving, frame)` 序列与端点 `place(Arrived, frame)`；
  impl 决定真实窗/替身载体/Park；Engine 只比较期望 `frame` 与实际可见帧判达成；不读 constraints。
- 稳定偏差：只结束本轮写确认并记 `Stable`；不逐 tick 重发 place；漂移防 churn 与 Tiled/Floating
  规则见第 3 节契约。
- 休眠：`converged` 且无输入 → 只留 200ms 兜底 tick；daemon run loop 保留事件源
  （IPC/热键/AX 结构通知/worker 结果），事件源调用 `wake()` 或由 impl `advance/drain_input`
  投递；不引入独立定时器。

## 7. 实现包边界与单 tick

- `slat-platform-macos` 内部 `primitives/` 与 `presentation/` 单向依赖（presentation 可调
  primitives，反之禁止），`scripts/check-workspace` 加路径守卫。
- 替身载体、三态载体选择、StandInHost、截图缓存、stand-in controls（含命中与动作识别）、
  backdrop/overlay/toast 载体、视觉常量、键名→系统键码表全部在实现包内；最终不依赖
  `slat-domain`。
- 实现包职责：测量并上报绑定性约束（软约束过滤由适配层配置，类 dwm resizehints）；精确执行
  `place(frame)`；`frame` 小于真实窗口 min 时以替身在 `frame` 处呈现；`observe_frames` 如实
  返回实际可见帧；Space/读回/手势等过渡由 `advance(now)` 非阻塞推进。
- Engine 只认 `place(phase)/hide/show`、`observe_frames`（两字段实际可见帧）与 `drain_input`；
  不解析替身、不读 constraints；core 不知道替身存在。
- 删除 `WindowWriting` 及包装器链（`InteractiveWindowWriter`、`ControlGraceWriter`、
  `BackgroundWindowWriter`、`DeferredBgWindowWriter`、`RegistryWriter`）；Park/Unpark 收进
  macos 实现；旧能力端口随 domain 解散迁入 api 或退役（09 定案）。
- 定时器：A 组全部收进 Engine/daemon deadline；B 组全部收进 `Platform::advance(now)` +
  `next_deadline()`；C 组 IO 超时/采集预算排除但同步等待改 `Pending`/非阻塞。

## 8. 文档同步

- 新 ADR：收敛引擎 + platform-api/Presentation 分层、同帧 `observe → core → converge`、
  单 tick 调度、约束进 core / 达成位置由 core 算、替身呈现归实现包、domain 解散与 crate 归属。
- 修订 ADR-0047：替身飞行插值由 Engine 逐帧计算，撤 NSAnimationContext；显式行为变更。
- 修订 ADR-0048：删除/改写 limits 排除条款，写明 `SizeConstraints` 进 core（`WindowFacts`
  增加 constraints、`same_attributes` 容差比较、约束变化触发重排），三态载体仍在平台边界以下；
  `Effect::Place` 增加 slot/frame 语义。
- GLOSSARY 必改：
  - 新增：收敛引擎（slat-engine）、收敛台账（持久状态，对比 DesiredState 每 tick 派生输入）、
    Tick Loop（单 tick 调度器）、平台原语（Platform）、呈现意图（Presentation）、实现包、
    PlatformWindow（生成/失效/复用语义）、`SizeConstraints`、达成位置（core 计算的具体 frame）、
    稳定偏差收敛。
  - 删除/替换：达成帧（attained_frame）词条（不做虚拟上报，FrameSample 只报实际可见帧）。
  - 改写：旧 Engine Loop 与 Layout Scheduler 词条；Frame Animation（Engine 逐帧、无
    NSAnimationContext/CAAnimation 时间驱动）；StandInHost/三态/Parking 归属实现包；
    WorldFacts 出产者（daemon 语义/身份层）；Write Settlement Confirmer 归属 Engine；
    domain 相关描述改为 core/config/api/engine/macos/daemon 归属。
  - 明确 Hidden/最小化/异 Space 在 desired 生成与 facts 层区分，不在 FrameSample 带状态位。
- 更新 AGENTS.md Architecture：移除 `slat-domain::presentation` 拥有视觉常量的说法；
  视觉/呈现归 macos 实现包；daemon 依赖 api + engine，不依赖实现包；crates 清单去掉 slat-domain。

## 9. 内部 ticket 拆分（10 票串行）

1. **01 文档基线**：新 ADR、ADR-0047 修订、ADR-0048 修订（约束进 core、Effect::Place slot、
   三态载体边界）、GLOSSARY（DesiredState/收敛台账区分、SizeConstraints、达成位置、删除达成帧
   词条、旧词条改写）、AGENTS 架构条目；`scripts/check` 文档契约保持绿。
2. **02 core 协议变更 + 约束/达成位置 + crate 骨架**：
   - `slat-core` 仅两处协议变更：`SizeConstraints`、`WindowFacts.constraints`、
     `same_attributes` 纳入容差比较、Eq/PartialEq 方案选定并配测试、`Effect::Place { id, frame,
     slot }`；把 `evaluate_window_state` containment 逻辑迁入 core 纯函数（不带
     Normal/Centered/SnapshotProxy 枚举/词汇），删除 domain containment 模块；core 单测覆盖
     第 2 节 7 个场景。
   - 平台上报绑定性约束（macOS 硬约束如实；Linux/Windows 软约束过滤配置留接口/实现）；
     snapshot readiness 闸门尽量包含约束测量；平台不得静默偏离 desired 帧。
   - 新建 `slat-platform-api`（Platform + Presentation trait，`advance(now)/next_deadline()`/
     `configure_hotkeys`/`InputEvent` 定死，可先桩；只依赖 core）与 `slat-engine`
     （`DesiredState` 迁入，全 `PlatformWindow`，只用 frame）；`slat-testkit` fake
     Platform/Presentation（依赖 core + api）；`check-workspace` 记录新 crate `EXPECTED_DEPS`。
3. **03 Engine 抽出 + domain reconcile/动画数学迁移**：`write_settlement`、`engine_host/desired`、
   时间线对象迁 `slat-engine`；带走 domain reconcile 调度与动画数学；`now` 注入；
   `observe`/`converge` 两段；daemon 保留 registry 与旧 `WindowWriting` 适配（实现 api trait）；
   行为不变；测试随模块迁。
4. **04 单 tick 调度器（A 组）**：收拢 A 组定时器（含阻塞 floating settle 改跨帧）、休眠/唤醒、
   200ms 兜底、fake-time 单测；A 组逐项勾销。
5. **05 Engine 时间线与插值（只落 Engine + fake Platform 测试）**：逐帧插值数学/缓动/透明度、
   打断续飞、端点落地由 Engine 时间线算；fake Platform 断言帧序列与假时间可复现；真实路径切换
   留到 07（不经旧 StandInHost 做一次性切换再返工）。
6. **06 api 拆分与改名**：domain ports/observation/window facts 迁 api；`slat-platform` 改名
   `slat-platform-macos` 实现 `Platform`（桥接原语）；daemon 去掉 macos 直依赖；`crates/slat`
   装配；更新 4 个 Cargo 依赖方（`crates/slat`、`slat-cli`、`slat-daemon`、
   `slat-system-probe`）+ `slat-testkit`（改依赖 core+api）+ `check-workspace` 路径/Apple 守卫 +
   test ledger。
7. **07a live daemon 切 Engine<MacosPlatform>+Presentation / 07b domain 呈现与 containment 清理**：domain presentation/native_anim 呈现状态/standin/
   standin_controls/backdrop/overlay/layout_presentation/capture 与 daemon `standin_host`/
   `engine_host/standins` 移入 macos 实现包；实现 `Presentation` trait；Engine 只剩
   place/phase/hide/show；真实替身动画切 Engine 逐帧插值（impl 逐帧 setFrame，撤
   NSAnimationContext；B1/B2）；实现平台职责：精确执行 place(frame)、frame 小于真实 min 时
   替身呈现、实际可见帧 observe_frames（两字段）、可见帧契约（place 幂等、impl 过渡无伪偏差、
   不可见 None、句柄缺失只停确认、稳定偏差 Stable+防 churn、Tiled 外部漂移拉回/Floating 接受、
   约束忽略只靠不上报/钳回学习后上报）；stand-in controls 内部化；domain 呈现模块删除。
8. **08 impl 定时器与剩余动画（B3–B10）**：`Platform::advance(now)`/`next_deadline()` 真实实现；
   toast CA 生命周期/Delegate、underlay CA、snapshot crossfade、overlay affinity、Space 切换/
   合成手势/Space 生命周期读回（非阻塞状态机）、focus debounce 全改 tick；删除 QuartzCore 自动
   动画与回调/dispatch_after/sleep；timer-inventory B 组勾销 + 守卫。
9. **09 domain 解散收尾与旧端口退役**：domain 模块逐项分类——core 已有对应件删重复件
   （tree/known_spaces 旧引擎状态、rules 门面等），适配器去 daemon，真缺失小件（如 floating
   分类器）迁 core；restore/keybinding 分发 → daemon；config 类型 → slat-config；删
   `WindowWriting`/包装器链/旧能力端口；Park/Unpark 收进 impl；测试按第 10 节迁移并逐条记
   `.scratch/rust-core-rewrite/test-ledger.toml`；删除 `crates/slat-domain`；
   `check-workspace`/`EXPECTED_DEPS`/白名单同步。
- 边界调整（2026-12-30）：domain containment 模块删除移交 ticket 07；live `engine_host` 消费 `WorldFacts` 绑定约束列为 ticket 03 前置切片。

10. **10 验收**：`cargo test --workspace`、`./scripts/check`、`scripts/test-fast`/
    `test-contract`/`test-e2e`、`scripts/build`；确认 `crates/slat-domain` 不存在；真机清单
    登记待人工验收；evidence 落盘。

## 10. 测试迁移

- 现状事实：`crates/slat-daemon/src/engine_host/tests/` 递归 149 文件、47,853 行。
- 引擎/收敛/调度语义测试 → `slat-engine` + testkit fake `Platform`（测试名保留优先）。
- 替身载体/三态/截图/动画呈现测试 → `slat-platform-macos`。
- daemon 只留编排/IPC/快捷键/restore 分发测试。
- 真实实现包集成测试 → `crates/slat` 装配 crate 或 macos 包内（06 后 daemon 不依赖实现包，
  daemon 内 staged 集成不可行）。
- 每条迁移/删除测试随对应 ticket 更新 test ledger，写可执行替代 evidence。

## 11. 验收（含真机）

1. `./scripts/check` 全绿；`crates/slat-domain` 不存在；`check-workspace`/`EXPECTED_DEPS` 同步；
   test ledger 逐条有去向。
2. core：协议变更仅第 2 节两处（`WindowFacts.constraints`、`Effect::Place { id, frame, slot }`）；
   `WorldFacts`/`Effect`/`Command` 其余形状与对外语义不变；其余 diff 仅限第 1 节分类清单内的
   搬迁/可见性/导出调整（不整包吸收 known_spaces/tree），现有核心测试守护等价。
3. core 单测：max 受限居中、min 大于槽位 `frame = 槽位`、略小于 min 居中 overhang、单轴受限、
   约束未知、约束变化发新 `Place`、约束不变 `apply_facts` 幂等无 `Effect`；约束抖动容差过滤
   无反复 Effect；f64 约束 Eq/PartialEq 方案测试。
4. 平台边界：macOS 硬约束如实上报；软约束适配层过滤配置且不强加于 core；平台不得静默偏离
   desired 帧；强行落位被钳回走 Stable/漂移并可学习约束上报；`observe_frames` 如实返回实际
   可见帧（真实/替身，无状态标记）；`frame` 小于真实 min 时替身呈现。
5. 边界：daemon 不依赖 macos 实现；api 只依赖 core；macos 不依赖 domain；domain 已删。
6. Engine/调度单测（假时间）：收敛可复现、假停稳防护、预算耗尽 Unstable、同帧
   observe→core→converge、休眠/唤醒、200ms 兜底、逐帧插值、打断续飞；可见帧契约测试：
   `place` 同目标同 phase no-op 不重启过渡、实际可见帧相等即达成/偏差即漂移或写失败、impl
   自有 Space 切换/落地无伪偏差、稳定偏差记 Stable 不逐 tick 重发、Drifted 仅偏差新出现/
   变化触发、Stable 后同偏差暂停到 sample 变/期望变/Manual Reconcile、None 不可见不解释 Gone、
   句柄缺失只停确认、最小化/异 Space 排除收敛集、可见帧不被指针命中/焦点几何使用、
   PlatformWindow 失效/复用不误认。
7. 热键：configure_hotkeys 失败可见；资格快照吞键/放行等价于现状，真机对比场景登记。
8. 定时器清单 A/B 逐项打勾；代码无独立定时器/阻塞等待（守卫 + 测试）。
9. 真机冒烟（待人工验收，不写通过）：原 7 项（开窗/关窗/切 Space/Maximize/方向导航/浮动切换/
   拖拽吸附）+ 回声治理冒烟（拖拽吸附延迟/快速连发命令/视频播放/空闲 CPU）+ 动画手感对比
   （替身飞行与打断续飞、替身 fade、toast 生命周期、underlay、overlay affinity、Space 切换）+
   最小化/全屏退出 + 浮动窗拖拽 + 热键吞键/放行 + 约束受限居中/最小尺寸替身/软约束配置行为。
10. 基线前提与切换：当前 main HEAD `44cfa2a9`（含 `41170252` 回声治理）含未冒烟回声治理；
    已选 (a) 授权 agent 开工前真机跑
    基线冒烟（拖拽吸附/快速命令/视频/空闲 CPU）。切换步骤：先退旧 daemon（确认无
    `/slat run` 进程，daemon 不可共存）→ 同一配置文件与桌面状态 → 启动新版。空闲 CPU 测法：
    `docs/agents/performance-profiling.md` / `RM-PERF-003` 口径，同一桌面状态、15s daemon +
    WindowServer CPU、停止 daemon 的 WindowServer 基线、3 次取中位；开工前记基线值，改造后
    同法对比。
11. 不做 monocle、tag、核心预算压缩；固定逻辑步后续票。
