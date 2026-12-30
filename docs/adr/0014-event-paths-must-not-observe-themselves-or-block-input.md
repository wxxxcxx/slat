# 事件路径不得观察自身，也不得阻塞输入

> Status: Accepted. 2026-11-19.

## Context

真实火焰图和 `sample` 暴露出三个会让 daemon 自我激化、并直接破坏输入延迟的问题：

- AX observer 的初始应用集合包含 Slat daemon 自身。handle、backdrop、stand-in 的透明窗口会持续产生 `AXWindowCreated` / `AXUIElementDestroyed`，又被 daemon 当成用户窗口变化，触发下一轮全量对账。
- AX observer 注册了每个应用的任意 AX 窗口，包括中文输入法候选窗、菜单和浮层。候选窗随每次按键出现/消失时，会产生 `WindowAppeared` / `WindowVanished`，把布局调度器持续置脏。
- `PointerEvent` 只携带事件类型，没有携带事件时刻的坐标。daemon 处理排队事件时重新读取当前鼠标位置，导致 down/drag/up 都可能读到最后一个位置，split handle 的 down 因此无法命中。
- split handle 的 mouse-up 路径调用完整 `apply_layout`，包括逐窗口 AX readback 和重试。它虽然只发生在松手后，却会阻塞主线程，并让下一次拖动的事件排队。

性能判断还必须区分 Slat 与系统其他负载。实测中完全停止 Slat 后，WindowServer 仍可能在约 50% CPU，因此“WindowServer 很高”不能单独证明是 Slat 的回归。

## Decision

### 1. Window observer 的输入范围必须最小化

- `WindowObserving` 不观察 daemon 自身 PID。
- AX fast path 只注册 `AXStandardWindow` 且可缩放的窗口。输入法候选窗、菜单、对话框和其他辅助 AX 窗口不得触发快速路径的 Dirty Mark。
- 非标准窗口仍可由每秒一次的 Session Window Set Observer 作为事实兜底发现；该 observer 只统计普通层且至少 50×50 的窗口，并排除 Slat 自身进程。

### 2. Pointer event 必须保存事件时刻的坐标

`PointerEvent` 的 down、drag、move、up 都携带 `Point`。生产 adapter 从对应 `NSEvent.CGEvent().location` 读取坐标；不得在 daemon 消费事件时调用 `NSEvent.mouseLocation()` 补读当前位置。`CGEvent.location` 已经是左上原点、Y 向下的引擎坐标；Split Handle 的垂直位移不再翻转，向下拖动必须增大上方容器比例。

### 3. Handle 必须在多显示器和非激活 App 下可命中

- handle 使用 nonactivating `NSPanel`，内容视图接受 first mouse。
- 每个可见 Space 的 handle 同时保留；更新一个 Space 不得隐藏另一个可见 Space 的 handle。
- 可见 bounds 就是唯一 hit bounds。当前产品值为厚 `8pt`、最长 `64pt`、默认 `60%` opacity。
- 方向 cursor 由 view 的 cursor rect 管理。

### 4. 交互提交不得走 settled readback 路径

拖动过程只更新 domain ratio、拖拽目标 overlay 和窗口树，不写被管理窗口。split-handle mouse-up 与成功的 drag-to-swap drop 都使用 `WindowWriting::place_interactive` / `park_interactive` 做交互式落地，目标只能由新树、屏幕范围、上一轮 `LayoutMemory` effect 以及最近一次标准 layout 缓存的 `WindowLimits` / live frame 推导；不得读取 live window、size limits、等待 AX readback 或执行重试，也不得把成功 drop 重新变成一次立即执行的 settled reconcile。

交互帧仍必须重新执行三态判断：容器跨过窗口最小尺寸时立即呈现 Snapshot stand-in，回到约束范围内时立即 dismiss 并恢复真实窗口。缓存只消除读取，不消除引擎策略。窗口约束发生变化时由下一次标准 reconcile 更新缓存。

不得为 drag-to-swap 激活目标应用、调用 application unhide 或写入 `AXHidden`。普通原生拖动由应用和 macOS 持有；`Option` 不再是换位修饰键。相关产品边界见 ADR 0015。

Slat 自身 settled layout 或 interactive commit 产生的短时 `WindowMoved` / `WindowResized` 是 **Layout Geometry Echo**，must be suppressed before它们进入 Dirty Mark。否则一次布局写入会反向触发下一轮 settled reconcile，重新读 AX 并阻塞主线程，让同一把手或窗口在数秒内无法继续操作。抑制只针对刚由布局路径写入的窗口和短暂时间窗；无关窗口或过期后的几何事实仍正常置脏。（2026-11-25 修订：抑制条件除窗口与时间窗外，还要求 WindowServer frame 与写入的期望 frame 一致，见下方「修订一」。2026-12-30 修订二：几何通知退订，Layout Geometry Echo 与 `EchoLedger` 已退役，见下方「修订二」。）

这是一项有意的延迟优先策略：交互帧优先保证输入跟手，最终一致性由无关事件、Session Window Set Observer 或 Manual Reconcile 保证。

#### 已裁决（已由「修订一」取代，修订一又由「修订二」取代）：回声抑制维持现状，不补延迟验证（2026-11-25）

> 2026-11-25 当日复议：owner 读过 `.scratch/wm-research/window-management-comparison.md` §3.2 后推翻本条裁决，改为按期望 frame 比对。以下保留为历史决策记录，不再是现行规则。

回声的匹配条件只有窗口与事实类型，不比较真实 frame（`LayoutGeometryEcho::absorb`）。因此它也会吞掉「应用没有照办写入」的唯一信号：应用把写入夹到最小/最大尺寸或比例锁定的 frame，或用户在写入后 100ms 内自己挪动窗口时，这些 `WindowMoved` / `WindowResized` 被吸收，不产生 Dirty Mark，布局趟仍把这次写入记为已应用。状态一致性审计把这一点列为 V3（`.scratch/state-ordering/audit.md`），并建议在回声窗结束后对写过的窗口补一次 WindowServer bounds 读回。owner 裁决不补：应用没照办时用户看得见窗口没动，可以再操作一次；下一次用户操作或后续对账会带来新事实并据此纠正，属于 ADR-0032「失败留给下一次用户或程序处理」的合法情形。为这一个罕见失败在每次布局写入后追加一次读回，不值得牺牲这条路径换来的输入延迟。

**残余风险与诊断。** 写入被拒绝后，引擎内部的布局认知（`LayoutMemory` 记录的已应用 frame）可能与真实 frame 不一致，直到下一次事实变化把它标脏。回声事实被 `absorb` 时现在会留下一条 `Info` 诊断 `layout geometry echo absorbed`，字段为窗口、被吸收的事实类型（`fact`）与抑制窗口剩余时间（`suppression_remaining_ms`），同一窗口同一轮抑制最多一条，因此「某个几何事实被当作回声吞掉」可以从日志查出来。这条诊断不比较真实 frame，只证明事实被吸收，所以仍然不能把「写入已记录」当作「写入已落地」；纠正只来自下一次无关事实、Manual Reconcile 或用户再次操作时读回的真实 frame。

**重新考虑的触发条件。** 出现用户报告「窗口停住不动，但 Slat 认为写入成功」的高频案例，或真机证据显示被夹取的 frame 在没有任何后续事实时长期停在错位状态。届时先按 V3 的建议在回声窗结束后做一次 bounds 读回并报诊断，再决定是否置脏。

#### 修订一（已由「修订二」取代）：回声吸收改为「按期望 frame 比对」（2026-11-25）

实现：`e7cf2e43`（`fix: compare layout echoes against the frame the write asked for`）；随后 `02845e1f` 记录了同一条规则的真机证据。本条修订同一天推翻了上面的「已裁决」，原裁决保留在上文，不再有效。

**原裁决是什么。** 回声只看「窗口 + 事实类型 + 100ms 时间窗」：抑制窗内同窗口的 `WindowMoved` / `WindowResized` 一律吸收，不比较真实 frame。当时的理由是额外读回要牺牲输入延迟，而「应用没照办」属于罕见失败，可以留给下一次用户操作或后续对账纠正（ADR-0032）。

**为什么改。** 对照研究（`.scratch/wm-research/window-management-comparison.md` §3.2）后发现，「回声靠时间还是靠证据」是五家实现里的真分歧：i3 用 X sequence、yabai 比对期望 frame（`node->area`）、Rectangle 记上次动作 frame、AeroSpace 看鼠标按键状态；只有 Amethyst 与我们原先一样只靠时间窗。纯时间窗无法区分「我们的写入回显」与「应用把写入夹到别的 frame」或「用户在这 100ms 内自己挪了窗口」，于是把「应用没照办」的唯一信号一起吞掉（状态一致性审计 V3），并让 ADR-0006 修订五/七假设的「后续 settled pass 读回实时 frame」失去触发源。更关键的是，按证据比对**不需要新增 AX 读**：`WindowFactChange` 本身不携带几何，比较时读的是 WindowServer（CGWindow）bounds——合成器真值，不等待 AX 快照代次。原裁决拒绝的是「每次布局写入后对所有写过的窗口追加一次读回」；修订只在抑制窗内、同窗口、预期类型的候选回声事实上读一次，代价窄得多，而且读的正是判断落地本来就该用的那份真值。

**新规则。**

- 每轮抑制记录三元组：窗口、写入代次（`write_generation`，每次 arm 自增）与期望 frame。settled layout 取该窗口本轮 `FrameTransition.to`；Floating Move 取请求写入的 frame。
- 抑制窗内的 `WindowMoved` / `WindowResized` 只有在 WindowServer frame 与期望 frame 满足 `rectangles_within_tolerance`（原点各 1pt、尺寸各 2pt）时才吸收。该容差与 ADR-0006 修订一「窗口是否已到位」的判定共用同一函数，所以「算回声」与「算已到位」不会对同一个 frame 得出相反结论。
- 不一致 → 丢弃该轮抑制、照常置脏，并报 `Notice` 诊断 `layout geometry echo did not match the write`，字段为 `window`、`fact`、`write_generation`、`expected_frame`、`observed_frame`。该轮被丢弃后，同一写入后续的回声事实也按真实变化处理——这是有意的：这次写入没有被照办，同一批事实同样不值得信任。
- 证据缺失或读不到 → **仍吸收**（保守侧）：该轮没有记录期望，或 adapter 无法回答 WindowServer frame 时，宁可多吞一轮回声，也不把「读不到」当成用户挪了窗口。原有 `Info` 行 `layout geometry echo absorbed` 因此新增 `write_generation` 与 `evidence=matched | expectation-missing | unreadable`。当前两条 arm 路径都会记录期望，`expectation-missing` 是为没有期望的轮次与 adapter 保留的守卫。
- 非几何事实（如 `ApplicationActivated`）、过期轮次、以及写入没有预期的那种事实（例如只写了位置却收到 `Resized`）行为不变：仍按真实事实置脏。

**读取代价。** 只有「抑制窗内 + 同窗口 + 预期类型」的几何事实才触发一次 `WindowReading::window_server_frame`（`CGWindow` bounds）：不做 AX 读、不等快照代次，因此不会退回 §4 拒绝的那条阻塞路径。WindowServer 是合成器的真值；AX 会先回显请求值、也可能滞后，判断落地不能用它（见 memory「Restore: WindowServer vs AX」）。

**后果与残余。** 审计 V3 的「唯一信号被吞掉」不再成立：被拒或被夹的写入会在下一次回声时置脏，ADR-0006 修订五/七因此重新有了触发源。仍会被吸收的只剩两类：偏差落在容差内（夹取 ≤2pt，本就在布局允许的漂移内），以及用户恰好在 100ms 内把窗口挪到期望 frame 的容差范围内。两者都不改变「容差之外的真实变化一定置脏」这条边界。

#### 修订二：几何回声机制退役，改由期望状态台账轮询 diff（2026-12-30）

**原规则被取代。** 上文的 **Layout Geometry Echo** 与 `EchoLedger`、`engine_host/echo/` 全部删除：平台层不再订阅 `AXWindowMoved` / `AXWindowResized`，生产代码不再产生 `WindowFactChange::Moved` / `Resized`（枚举变体只作为测试注入外部事实的 seam 保留），也不再在 daemon 内按时间窗吸收几何通知。`FocusGuard` / `PlatformEventConverger` 的焦点激活回声抑制保留。

**新机制。** 写入的落位不确定性与几何漂移检测都在平台与适配层内部消化：

- **Write Settlement Confirmer（`slat-platform`）**：每次布局、停放、浮动写入完成后按窗口粒度提交（per-window replace，无 async 运行时、无阻塞 tick）。每 tick 用一次批量 `CGWindowList` 读推进：读数命中目标立即 `Landed(frame)`；仍在写前旧帧不误判停稳；离开旧帧后连续两轮读数一致返回 `Clamped(actual)` 或 `Stable(actual)`；20 轮预算耗尽返回 `Unstable(actual)`。
- **Desired State Ledger（`slat-daemon`）**：只在确认写后停稳时更新受管窗口的期望帧、可见性与窗口类别（平铺 / 停放 / 浮动），被新写入取代、永不过期；自有进程窗口永不进入台账。200 ms 存活轮询与 `mouse-up` / 焦点 / 激活 / Space 切换 / 命令执行后的即时唤醒复用 WindowServer `cg_bounds` 批量读，与台账比对（`rectangles_within_tolerance`，原点 1pt、尺寸 2pt）。平铺或停放窗偏离置脏 `DirtyReason::WindowMoved` 并刷新遮挡栈；浮动窗外部拖动接受新位置并更新台账，不触发平铺回拉；待确认写入或逐帧插值中的窗口跳过比对；`Unstable` 窗口挂起直至连续两轮读数一致。

**后果。** 一次布局写入不再产生「写本身就是脏标记来源」的反馈环：只有 WindowServer 观测帧偏离台账记录才置脏，而台账记录的是确认后的实际落位（含 `Clamped`）。ADR-0032 关于回声抑制与「应用没照办」信号张力的段落按此收窄：被钳制或拒绝的写入由停稳确认写入真实落位，不再依赖下一次回声比对发现。

### 5. 性能回归必须先做基线

性能判断至少记录：

- 当前 daemon 各线程的 `sample` / `samply` profile；
- daemon CPU；
- WindowServer CPU；
- 停止 daemon 后的 WindowServer 基线；
- 调度器 DirtyReason 与重复窗口事件计数。

Rust daemon 首选 `samply`；需要 SVG 火焰图时使用 `cargo flamegraph`。具体命令和解释流程见 `docs/agents/performance-profiling.md`。

## Considered alternatives

- **继续观察所有 AX 窗口再由引擎过滤**：否决。Dirty Mark 已经发生，过滤太晚；输入法候选窗仍会造成全量对账。
- **只靠每秒 Session Window Set 取代 AX observer**：否决。会损失 moved/resized/minimized 的快速响应；两类 observer 的职责不同。
- **拖动期间持续写真实窗口**：否决。会放大输入延迟，并让 proxy 边界发生闪烁。
- **mouse-up 改成普通后台任务**：否决。窗口/UI 写入仍需要正确的 AppKit/AX 时序；正确做法是缩短主线程路径，而不是把同一重路径移到不明确的线程。
- **提高 RPC timeout 掩盖阻塞**：否决。输入事件不是 IPC，主线程阻塞仍然存在。

## Consequences

- 非标准 AX 窗口不能触发即时 Dirty Mark；最迟由 Session Window Set Observer 的 1 秒轮询发现。
- `PointerEvent` 是值类型且包含坐标，测试必须显式构造事件位置。
- interactive commit 暂时不证明应用是否接受最终 frame。后续事实变化会触发标准布局，Manual Reconcile 仍是强制收敛入口。
- 性能回归必须提供真实 profile 和系统基线，不能只凭主观“卡/不卡”或单一进程 CPU 下结论。
