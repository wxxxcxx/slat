# Slat

macOS 平铺窗口管理器：每个 Known Space 用 Window Chain + Slot Profile 决定槽位顺序与比例，每趟布局临时重建 Spine Tree；窗口装不下时降级为代理窗口。

## 语言

### 运行进程（Runtime Processes）

**App（菜单栏 App）**：
Slat 的 macOS 菜单栏 UI 进程。负责应用生命周期、展示菜单与状态、拉起 daemon，并通过 **Local IPC** 驱动 daemon；不持有平铺引擎。
_避免_：菜单栏客户端、前端、UI 层（当它们与 daemon 的职责混在一起时）

**Daemon（Slat daemon）**：
长期运行、唯一持有平铺引擎并监听 **Local IPC** 的 Slat 进程。CLI 与 App 都只能通过 IPC 驱动它。
_避免_：服务端、后端（两者都没有说清引擎唯一宿主这一事实）

**Lifecycle Shell（生命周期壳）**：
迁移初期只包含 AppKit 主循环、Local IPC listener、`status`/`quit`、单实例、启动/停止诊断的最小 daemon 骨架，不包含容器树或窗口管理能力。
_避免_：空 daemon、占位服务（两者没有说明它是可逐切片加深的迁移起点）

**Rust Core（Rust 核心）**：
`crates/` 中唯一的非 App production：core、config、ipc、platform-api、engine、platform-macos、daemon、CLI 与 testkit（`slat-domain` 已删除）。`slat` 是唯一 daemon/CLI 可执行入口。
_避免_：Rust backend、迁移实现（两者都暗示旁边还有一套 production）

**Swift App Shell（Swift 菜单栏外壳）**：
只包含 `SlatApp`、`SlatAppCore`、`SlatIPCClient` 与 `SlatAppCoreTests`。它展示菜单和状态、拉起 daemon，并经 Local IPC 发命令；不持有窗口引擎。
_避免_：Swift daemon、备用引擎宿主（两者都会造成第二个窗口所有者）

**Final Cutover（最终切换，已完成）**：
Rust 已成为唯一 daemon/CLI，Swift 非 App production target、IPC server 与 `swift|rust` selector 已删除。仓库不提供运行时 backend 选择或 Swift fallback。
_避免_：灰度双实现、永久 backend selector（两者都保留两套生产能力）

### 核心语义协议（Semantic Core Protocol）

**Semantic Core Protocol（核心语义接口）**：
`slat-core` 暴露的纯状态机双入口协议：`apply_facts(&WorldFacts) -> Vec<Effect>`（世界事实快照入口，天然幂等）与 `handle_command(CoreCommand) -> (CommandOutcome, Vec<Effect>)`（同步命令入口）。原事件入口 `handle_event(CoreEvent)` 已退役，事件枚举归实现包/daemon 内部封装。核心无 IO、无时钟、无重试、无平台测量/三态载体选择、无像素级交互跟踪、无动画中间态、无 `Result` 式平台失败；绑定性 `SizeConstraints` 进 `WindowFacts`，布局可见性 `Effect` 只声明全量目标 `Place { id, frame, slot }`（`frame` 达成位置、`slot` 容器槽位帧）与 `Hide { id }`，不暴露 `Park`/`Unpark`/`Reach`/`clamping`/`axes`/`interactive` 等写入机制细节；全量 diff、三态载体与逐帧替身动画由实现包在接口以下完成。见 ADR-0048、ADR-0049。
_避免_：能力端口（`DesktopReading`/`WindowWriting` 属于旧平台能力级接缝）、核心事件流（`CoreEvent` 为已退役历史口径）、引擎宿主状态机（核心与宿主分层）

**WorldFacts（世界事实快照）**：
由 daemon 语义/身份层（将平台原语快照经 `WindowIdentityRegistry` 翻译为逻辑 ID）向 `slat-core::CoreMachine::apply_facts` 交付的完整自洽世界快照，包含当前全部受管窗口（`windows: Vec<WindowFacts>`，每项带来源标注 `WindowOrigin` 与绑定性 `SizeConstraints`）、焦点及显示器/Space 拓扑（`displays: Vec<DisplaySpaces>`）。slat 自有表面（替身、toast、overlay）在实现包被过滤，不进入 `WorldFacts`；同一份快照重复喂入返回空 `Effect`。见 ADR-0048、ADR-0049。
_避免_：增量事件流、`CoreEvent`（已退役）

**Platform Event Guarantees（平台事实五条保证）**：
daemon/实现包向核心 `apply_facts` 交付 `WorldFacts` 时在接口以下兑现的五条语义契约：身份稳定（`LogicalWindowId` 存续期不变）、事实自洽与自有表面隔离（`WindowFacts` 完整、不含未测量的限制或读取失败但携带绑定性 `SizeConstraints`，slat 自有窗口不进入快照）、最终一致且不回退（不以旧代覆盖已确认事实、重复快照天然幂等）、无回声（常规写入与平台替代载体不回流核心）、时序收敛（Space 切换与跨 Space 移动过渡期不发抖动中间快照）。见 ADR-0048。
_避免_：原始 AX 事件流、事件去抖（去抖只是实现手段，不是语义保证）

### 收敛与平台接缝（Convergence & Platform Seam）

**收敛引擎（Convergence Engine，`slat-engine`）**：
独立 crate，依赖 `slat-core` 与 `slat-platform-api`；持有每 tick 派生的 `DesiredState`、收敛台账、写确认器、动画时间线与插值数学（easing/interpolate）。入口为同帧两段：`observe(now)` 返回平台观察与输入，daemon 编排 core 后以 `converge(now, &desired)` 推进写入/插值/确认/台账。
_避免_：平台适配层、引擎宿主（它不编排 IPC/快捷键，也不含平台呈现载体）

**收敛台账（Convergence Ledger，原 Desired State Ledger）**：
Engine 持有的持久状态：每扇受管窗口已确认的落位帧、停稳结果、收敛预算与稳定偏差记录（按 `PlatformWindow`），以及 200ms 轮询比对。条目在 Write Settlement Confirmer 停稳时更新、由成员变化删除；稳定偏差只结束本轮写确认，不逐 tick 重发 `place`；`Drifted` 仅偏差新出现或变化时触发，Tiled 外部漂移拉回、Floating 接受外部移动。
_避免_：DesiredState（每 tick 派生的输入值）、echo map、frame cache

**DesiredState（期望状态）**：
每 tick 由 daemon 从 core 决策派生并传入 Engine 的输入值，全 `PlatformWindow`：每窗目标 `frame`、`Shown/Hidden`、`Tiled/Floating`、`constrain`、三态 `focus/fullscreen/desktop`（`None` 不强制）以及一次性 `WindowIntent`。它不是持久台账。
_避免_：收敛台账、期望缓存（DesiredState 不保存确认结果）

**Tick Loop（单 tick 调度器）**：
daemon 主线程唯一的调度周期（旧称 Engine Loop）：唯一调度器取 `min(engine.next_deadline(), platform.next_deadline(), 脏? loopHz : None, 200ms idle)` 唤醒，同一 `now` 注入全链路，一帧内完成输入采样、`observe → core → converge` 与 `platform.advance(now)`；所有子系统定时器都是本 tick 的 deadline，无独立定时器。目标频率由 `loopHz` 控制（默认 60，范围 1–120）；不补帧、不积压。
_避免_：Engine Loop、ticker、各子系统独立定时器、每帧强制全量 AX reconcile

**平台原语（Platform Primitives，`slat-platform-api`）**：
只依赖 `slat-core` 的接缝 crate，定义 `Platform` trait（观察分级、`observe_frames` 实际可见帧、单窗原语、Space 操作、`configure_hotkeys`/`InputEvent`、`advance(now)`/`next_deadline()`、能力和权限）与 `Presentation` trait（Slat 自有呈现的语义意图）。无平台业务状态；不持有收敛、编排或自有窗口生命周期。
_避免_：平台适配层、能力端口（旧 `WindowWriting`）

**呈现意图（Presentation）**：
`slat-platform-api` 的语义呈现 trait：toast 边沿触发；backdrop / slot handle / split handles / toast anchor / cursor 每 tick 全量幂等同步（daemon 不留呈现缓存）；stand-in controls 只给配置开关，控件与命中反馈在实现包内部，动作经 `InputEvent` 回报。
_避免_：AppKit 呈现 API、平台视觉常量

**实现包（Platform Implementation，`slat-platform-macos`）**：
原语实现 + 呈现策略的 macOS crate：内部 `primitives/` 与 `presentation/` 单向依赖，拥有替身载体、三态载体选择、StandInHost、截图缓存、stand-in controls、backdrop/overlay/toast 载体、视觉常量与键名→系统键码表；所有内部时间状态机由 `advance(now)` 推进，不自排定时器、不用 QuartzCore 自动动画。
_避免_：平台原语、daemon 适配层

**PlatformWindow（平台窗口句柄）**：
`slat-platform-api` 的不透明句柄（字段私有，只有实现包能构造/解释，内部带 generation 或等价机制）。core 认 `LogicalWindowId`、Engine 认 `PlatformWindow`、daemon 私有 `WindowIdentityRegistry` 是唯一翻译者；映射失效后旧样本/旧原语不得误认复用同一 OS id 的新窗（no-op）。
_避免_：LogicalWindowId、CGWindowID/HWND/XID（不透明，不解析构成）

**SizeConstraints（尺寸约束）**：
`slat-core` 的归一化绑定性尺寸约束 `{ min: Option<Size>, max: Option<Size> }`：`None` 表示无已知界限（未知与无界对 core 计算等价，区别只在平台是否继续测量）。macOS 硬约束如实上报；Linux/Windows 软约束由适配层配置过滤不上报，不进 core。
_避免_：WindowLimits（平台读取/探测/重试概念）、软约束（不进 core）

**达成位置（Placement Outcome）**：
core 依 `SizeConstraints` 与槽位算出的具体 `frame`：max 受限时钳到 max 并居中；min 略大于槽位（`MINIMUM_SIZE_SHRINK_SLACK` 内）取 min 居中 overhang；明显小于 min 或约束未知时等于槽位帧；单轴受限只钳该轴。平台精确执行该 `frame`，真实窗放不下时以替身在 `frame` 呈现，core 不知道替身存在。
_避免_：达成帧、attained_frame（不做虚拟上报；平台只报实际可见帧）

### 布局（Layout）

**Window Chain（窗口链）**：
一个 Known Space 中按槽位顺序排列的平铺窗口列表，是平铺布局的唯一顺序真值；列表项预留未来 container 扩展点。
_避免_：窗口栈、MRU 列表、布局树（它们把显示顺序、历史与几何结构混在一起）

**Slot（槽位）**：
Window Chain 中的位置索引。比例、插入位置和恢复位置都按槽位表达，不绑定窗口身份。
_避免_：层级、容器位置（容易与已删除的可编辑树结构混淆）

**Slot Profile（槽位比例表）**：
每个 Slot 的主轴空间比例；默认 `1/φ`，第 k 项只决定该层分割，新增槽位缺省补 `1/φ`。它跨重启保存，但不保存窗口或链顺序。
_避免_：窗口比例、容器 ratio、布局持久化（都没有说明比例属于槽位）

**Spine Tree（脊柱树）**：
由 Window Chain 与 Slot Profile 在每个布局趟次临时重建的二叉 Split 结构；只用于计算几何，不是可编辑或持久化状态。
_避免_：Container Tree 状态、布局真值（前者容易被误认为仍可手工编辑）

**Focused Share（焦点份额）**：
焦点平铺窗口在**最内层包含它的 Split** 中自己占的空间份额。它是比例快捷键的输入与输出单位，不是独立持久事实：Spine Tree 的第一个子节点直接使用 `Slot Profile[slot]`，第二个子节点（链尾窗口）使用 `1 - Slot Profile[slot]`。
_避免_：窗口比例、槽位比例（后者始终指第一个子节点的份额）

**Ratio Preset（比例预设）**：
`ratioPresets` 配置的一组升序焦点份额，供 `layoutRatioCycle` 访问；严格递增且每项在 `0.1..=0.9`，否则整份配置回退到内置默认。
_避免_：布局预设、Space 预设（它们与焦点份额无关）

**Ratio Step（比例步进）**：
`ratioStep` 配置的焦点份额增减量，供 `layoutRatioGrow` / `layoutRatioShrink` 使用；默认 `0.05`，结果夹在 `0.1..=0.9`。
_避免_：窗口移动步长（那是 Floating Move 的像素步长）

**First Seen Sequence（首次发现序号）**：
daemon 在一次会话中首次观察到某窗口时分配的单调整数；同一轮多个新窗口按它排序，序号相同时保留桌面快照顺序。
_避免_：窗口 ID、MRU 排名（两者不能表达发现顺序）

**Container Tree（容器树）**：
由 Window Chain 与 Slot Profile 临时构建的几何计算结构。它可以保留节点和比例字段供布局使用，但不是用户可编辑状态，也不跨布局趟次作为真相。
_避免_：布局树、窗口树、layout tree

**Container（容器）**：
Slat 管理窗口时的有身份操作单元。首期只有 Floating Container 使用稳定 Container 身份；平铺窗口以 Window Chain 的 Slot 为操作位置，临时 Spine Tree 节点不是容器身份。
_避免_：窗口槽位、Spine 节点（两者只是布局位置或派生结构）

**ContainerID（容器标识）**：
Floating Container 在一次 daemon 会话中的稳定标识。平铺 Spine Tree 的 NodeID 是每趟布局临时生成的几何节点，不能作为跨趟次操作身份；未来若引入链项 container 扩展，再定义其稳定身份。
_避免_：WindowID、Spine NodeID（前者标识系统窗口，后者随重建失效）

**Tiling Container（平铺容器）**：
为未来 container 扩展预留的概念；首期平铺操作对象是 Window Chain 的 Slot，而不是可编辑的容器树节点。
_避免_：Tiling window（窗口不是 container 扩展点）

**Floating Container（浮动容器）**：
恰好包含一个窗口的容器，没有子容器、ratio 或树内 parent，属于 Floating Layer；它不是 Container Tree 节点，也不是第二个 AppKit 窗口。它有独立的 ContainerID，可以聚焦，也可以迁移到其他 Space；跨显示器移动不属于 Floating Container 操作。
_避免_：浮动窗口（当强调可操作容器身份时）

**Focused Container（聚焦容器）**：
历史术语，不应在新布局路径中使用。当前焦点目标由 **Focus Owner** 表达：平铺 WindowID 或浮动 WindowID。
_避免_：焦点窗口、焦点节点（都没有区分平铺域与浮动域）

**Focus Owner（焦点所有者）**：
当前 Known Space 中唯一合法的焦点目标，指向一个平铺 WindowID、一个浮动 WindowID 或 `None`；`None` 时按 **Focus Owner（焦点归属）** 的口径处理——需要焦点的命令不操作，不回退旧值。
_避免_：Focused Container、ContainerID（平铺链不依赖跨趟次稳定容器身份）

**Leaf Container（叶容器）**：
Spine Tree 中直接持有一个窗口的临时叶节点；它不拥有窗口身份或跨趟次布局真值。

**Split Container（分割容器）**：
Spine Tree 中由 Window Chain 与 Slot Profile 临时生成的二叉节点，按深度交替横向或纵向排列。

**Ratio（比例权重）**：
Spine Tree 内部使用的派生比例权重。用户可编辑的源事实是 **Slot Profile**；Spine Tree 的 ratio 由 `profile[k] / (1 - profile[k])` 计算，不独立保存。

**Container Padding（容器 padding）**：
每个容器自己的四边内边距，四边取同一个数值。叶容器的 **Usable Rect** = 容器矩形向内收 Container Padding；相邻两个窗口之间的视觉距离恒为 `2 × Container Padding`。它可以为 0；它不定义分割把手的尺寸或命中区域。配置字段是 `containerPadding`。

**Space Padding（Space 边距）**：
屏幕 / Space 可用区（`visibleFrame`，已排除菜单栏与 Dock）四边向内收缩的距离，四边可分别配置。它是 Space 内区的来源，不是窗口间距；窗口到屏幕边缘的距离是 `Space Padding + Container Padding`。配置字段是 `spacePadding`（旧名 `padding`）。

**Container Rect（容器矩形）**：
布局树算出的矩形。root 容器矩形就是 Space 内区；split 把自己的容器矩形按 `ratios` 密铺给子容器，相邻容器矩形直接相接，不扣间隙。**Backdrop** 与分割把手使用容器矩形。

**Usable Rect / Window Rect（可用区域 / 窗口矩形）**：
叶容器的容器矩形向内收 Container Padding 后得到的矩形。真实窗口的 frame、替身代理矩形、截图目标、Slot Drag 与 Stand-in 的 `interaction_rect` 都使用它。

**Gap（间隙，已弃用）**：
旧模型里相邻窗口之间的完整距离，数值上等于 `2 × Container Padding`。新配置不再读取 `gap`；旧配置里的 `gap` 被忽略。**不得**再用 Gap 描述新几何或写进新配置；查旧文档时把它读作「2 × Container Padding」，换算为 `containerPadding = gap / 2`。

**Maximize（放大）**：
现有快捷键与配置动作名（`maximize`，`Alt+Enter`）触发的单窗口最大化：锁定当前 Space 的实时焦点窗口（受管平铺窗或标准浮窗），把它放大到与该 Space 仅有一个平铺窗口时完全一致的矩形（`visibleFrame` 按四边 `space_padding` 再按 `container_padding` 内缩；受限窗在该目标区域内按 limits 居中），同 Space 其余受管窗口全部临时停车到屏外且不显示替身，非标准窗口保持可见。再次按键、关闭目标、激活同 Space 另一受管窗或新窗加入时退出并按原 `window_chain` 顺序恢复；最大化期间平铺导航与布局编辑为无操作。会话内有效、不持久化。见 ADR-0023。
_避免_：zoom（指浏览器/窗口缩放或旧称）、Native Fullscreen（原生全屏，不是本模式）、单窗布局（暗示第二套布局树）

**Monocle（单窗显示模式，已退役）**：
2026-12-06 至 2026-12-19 的旧 Space 级焦点跟随模式；2026-12-19 Amendment 已把 `Alt+Enter` 改回单窗口 **Maximize** 并移除 `KnownSpaceState.monocle` 标志与 handoff 路径。仅在历史 ADR/提交说明中作为旧称出现。
_避免_：在描述当前行为时使用该词（一律写 Maximize）

**Maximize Return Frame（放大返回 frame）**：
进入 Maximize 时记录的窗口 frame，只用于退出时先覆盖再还原同一窗口；它不是布局真值，也不跨 daemon 会话持久化。
_避免_：maximized frame、restore tree（前者是目标帧，后者会制造第二份布局真值）

**Retile（重排 / 重新平铺）**：
按当前桌面快照重建 Window Chain 的动作。它会破坏已有链顺序；用户手动刷新走 **Manual Reconcile**，不是 Retile。
_避免_：refresh、reconcile（两者可能保留现有 Window Chain）

**Chain Initialization（链初始化）**：
没有既有 Window Chain 时，按桌面快照顺序建立初始链；窗口首次发现序号只在 daemon 会话中用于稳定同一轮插入顺序。

### 布局过程（Layout Pass）

**Layout Effect（一趟布局的写入内容）**：
一趟布局对某个窗口要做的写入，约简成"那些写入读到的值"的集合（摆真实窗口的矩形、替身的矩形与离屏矩形、截图目标比例与最佳截图尺寸）。两个相等的 effect 产生同样的写入，所以记录相等、且实时 frame 仍在位时可以整趟跳过。
_避免_：窗口状态、tile state（那是三态选择，effect 是它的写入投影）

**Layout Commit（布局提交）**：
一个预览条目在写入前的最终落点：Hold（保持）/ Begin（起一条转场时间线）/ Commit（写一次）/ SettleInPlace（原位安放）/ Skip（跳过）五种之一。settled 与 interactive 两个通道各自把自己的行动决策映射成它，再交给同一个落地 sink 执行——报告簿记、begin 腿、写入与 Layout Memory 记账只写一遍，通道差异只剩 CommitPolicy（拒绝是否记账、写入是否刷新 live frame）。
_避免_：说两个 apply 入口是“两份镜像逻辑”（它们是同一落地之上的两个映射器）、往落地 sink 里加通道分支（通道差异走 CommitPolicy 或映射器，不进 sink）

**Unreadable Window Facts（不可读窗口事实）**：
`WindowReading::live_window` 返回 `Err` 的那一类事实缺失：快照还在 warming、被新写入作废，或某个应用的 AX 读取失败。它与「读到了、窗口确实不在」（`Ok(None)`）不同：前者从未被评估，布局趟次只把它记进 `LayoutPassReport.unreadable_windows` 并跳过写入，调用方必须排一次重试；后者交给成员对账处理，重试没有意义。
_避免_：把两者都当成同一个 `WindowUnavailable` 静默跳过（命令会报成功，而几何永不落地）

**Layout Facts Retry（布局事实重试）**：
布局趟次遇到不可读窗口后，Layout Scheduler 以 `LayoutFactsUnreadable` 置脏，下一次 reconcile 走同一套 snapshot 管线重读事实并写入目标几何。它不是新定时器：重试频率由 `prepare_window_snapshot` 的就绪闸门限制，不可读窗口不会让 Tick Loop 每帧全量对账。命令 RPC 在该次写入被推迟时附带 `layout: "deferred"`，模型结果（inserted / applied / swapped）仍如实保留。
_避免_：在命令路径同步等待快照（`ensure_window_snapshot`）、对 `Ok(None)` 无限重试、把推迟说成布局已落地

**Reconcile Facts Retry（对账事实重试）**：
成员对账的窗口清单读取（`WindowReading::windows`）失败——典型是 750ms 快照等待之后仍 `AX window snapshot was invalidated`——时，这一趟不算完成：Layout Scheduler 以 `ReconcileFactsUnreadable` 置脏，下一次 Tick Loop 经 `prepare_window_snapshot` 闸门重读。Manual Reconcile 是显式请求，会先在同一请求内做一次有界重读；仍不可读才返回 `retrying` 并把重试留给下一趟。显示器清单读不到（含「没有显示器报告 current Space」）同样让这一趟不算完成，但不属于本类重试：它由显示器/Space 事件源负责下一次读取，不置 `ReconcileFactsUnreadable`，避免锁屏等稳定状态下自激。两条都只在整趟读完所需事实后才计入完成数。
_避免_：把成员读取失败只记一条 `reconcile read failed` 就继续、报 `ran`、或无限等待快照

**Unconfirmed Retry（未确认重试）**：
当 `lastApplied == effect`，但实时 frame 与 effect 不符或读不到时，布局记录一条 `error`，并在当前 pass 继续重写该 effect。不存在按连续失败次数停手的状态；每个后续 settled layout pass 都会重新核对并重试。effect 变化、记录清理或窗口离开管理集合后，旧重试自然失效。
报 `error` 而不是 `fault`：系统永久夹住了一次写入，它给的是否定答复，我们的记录没错——措辞按"读不到"与"读到了却不符"分开，见 ADR-0006「修订三」。
实时 frame 仍是每次跳过的必要条件，因此 "只看记录" 仍然被否决。代价是永久拒绝同一写入的应用可能让 Slat 随 dirty fact 重复尝试并重复报告；该取舍记录在 ADR-0006「修订五」。
_避免_：放弃窗口、停止重试、Unconfirmed Give-Up（旧版会永久跳过同一 effect）

### 三态渲染（Three-State Rendering）

**Tile State（平铺状态）**：
一个容器最终采用哪一种渲染方式，只有三种：Normal、Centered、Snapshot Proxy。类型为 `WindowTileState`。

**Normal（完美平铺）**：
容器装得下窗口且不超过窗口上限，真实窗口正好占满容器矩形。

**Centered（受限居中）**：
容器大于窗口的 max 约束，真实窗口取上限尺寸并在容器正中央对齐，四周留空。

**Snapshot Proxy（模糊截图代理）**：
容器小于窗口 min 约束，真实窗口离屏停放，原位显示同比例缩放的截图并持续刷新；容器再小也走这一态，不再有纯图标分支（ADR-0025）。

**Overflow Proxy Window（超限代理窗口）**：
为被停放的窗口立在场上的替身窗口，属于 Slat 自己的进程。它是 Snapshot Proxy 的唯一载体。
属实现包内部的替身呈现机制，不进 core。
_避免_：缩略图窗口、镜像窗口、ghost window、预览窗口

**Stand-In Badge（替身徽标）**：
叠在每一个替身窗口截图之上的应用图标，位于替身正中，边长按容器短边的 0.4 定比且不超过 48pt。它标明「这是 Slat 的替身窗口」，与「有没有截图」无关；截图尚未就绪或抓取失败时，替身就是毛玻璃底板加这枚徽标，永远不出现全空白。
属实现包内部的替身呈现机制，不进 core。
_避免_：占位图标、降级图标（两者会把徽标误读成「无截图的替代品」）

**Parking / Offscreen Parking（离屏停放）**：
把真实窗口移到屏幕之外（保留 1px 在屏幕内作为锚点），使它在场上不可见但仍活着、仍可被写入。
属实现包内部的替身呈现机制，不进 core。

**Stand-In Switch（替身切换）**：
真实窗口与 Snapshot Proxy 之间的一次三态切换。进入代理态必须先呈现替身再停放真实窗口；离开代理态必须先成功发起真实窗口 frame 写入再撤销替身。
_避免_：窗口替换、proxy swap（两者没有表达覆盖与撤离的次序）

**Stand-In Space Reconcile（替身 Space 对账）**：
在每趟消费 Dirty Mark 的 reconcile 末尾，把已呈现替身的实际 Space 与 engine 的 `window_space` 真值比较；不一致时优先用 `SLSMoveWindowsToManagedSpace` + 读回直接搬移复用，失败才销毁该替身并标记待重建，等目标 Space 成为 Visible Space 时重新呈现。它只查 Slat 自有替身窗口的事实，不写焦点，也不回读真实窗口几何。
_避免_：把错位替身留在错误 Space；把直接搬移等同于 `CanJoinAllSpaces` 或 `Managed`（单 Space 绑定不变）

**StandInHost（替身宿主）**：
`slat-platform-macos` 实现包内部拥有全部替身生命周期、三态载体选择、截图缓存、surface 绑定与 **Stand-In Space Reconcile** 的具体模块。Engine 只认 `place(phase)/hide/show` 与 `observe_frames`，不解析替身，也不持有 StandInHost。
_避免_：daemon 侧替身宿主、EngineStandIns（已退役的假想单 adapter seam）

**Stand-In Controls（替身控件）**：
画在替身窗口内、映射到真实窗口关闭 / 最小化 / 原生全屏的红黄绿控件。它们默认隐藏，指针进入替身时才淡入；只在显示时占用命中，隐藏时点击回到替身原有的聚焦行为。控件绘制、命中反馈与动作识别完全在实现包内部；daemon 只给配置开关，动作经 `InputEvent` 回报。控件只表达会改变布局资格的动作；zoom 与半屏不提供，因为可写窗口的新 frame 会被下一趟布局覆盖。
_避免_：标题栏按钮、窗口按钮（两者会把替身控件误读成真实窗口的一部分）

**Traffic Lights（红绿灯）**：
macOS 原生窗口左上角的关闭 / 最小化 / 缩放三枚圆形按钮。本仓库只在描述真实窗口或截图内容时使用该词；替身自己的三枚控件一律称 Stand-In Controls。
_避免_：用 Traffic Lights 指代 Slat 的替身控件（会混淆「截图里的像素」与「可点的控件」）

**Control Band（控件遮罩带）**：
替身左上角常驻的模糊 + 渐变遮罩，用来盖住截图里原有的红绿灯，并向内容区渐清。它随截图刷新重新生成模糊副本，不随控件显隐；控件隐藏时它仍然在。
_避免_：磨砂底板、标题栏背景（两者没有说明它是专门遮蔽截图原灯的带）

**Hover Reveal（悬停显形）**：
替身控件默认完全透明，指针进入替身（且替身属于指针所在 Visible Space）时淡入、离开时淡出的规则。隐藏态没有命中矩形；菜单打开时「替身 ∪ 菜单」共同维持显形。
_避免_：自动显示、常显控件（两者都违背 owner 的默认隐藏要求）

**Control Capabilities（控件能力）**：
从真实窗口的 Accessibility 事实推导出的 per-window 能力：关闭 / 最小化 / 全屏各自是否可用、是否 enabled，以及当前是否全屏。能力决定控件显示还是隐藏、置灰还是可点，不表示用户意图。能力在 reconcile 边界探测并缓存，不在 pointer 回调里读 AX。
_避免_：窗口权限、窗口状态（两者混淆了能力探测与用户/系统状态）

**Control Action Grace（控件动作宽限期）**：
控件动作发出后到匹配事实（关窗 / 最小化 / 全屏 / Space 切换）或超时之间，对该真实窗口跳过布局写入的短暂状态。它防止 reconcile 在全屏动画或关闭过程中把窗口重新 park；成员对账与移出 Space 不受影响。成员资格只有一个事实源（引擎侧替身控件状态持有的 pending map）；`ControlGrace` 是共享给替身展示侧与写入侧的活句柄，两侧就同一个 map 询问（`contains`），没有推送副本，也没有同步步骤。
_避免_：重试窗口、动作锁（两者暗示会重发动作或阻塞其他窗口）、grace 集合推送（旧的推送副本方案，已删除）

**Control Menu（控件菜单）**：
悬停绿色控件后出现的小菜单，由 Slat 自有的非激活 borderless `NSPanel` 承载，至少包含「进入全屏」；它随替身 dismiss、Space 切换或指针离开「替身 ∪ 菜单」而关闭。
_避免_：原生绿色菜单、popover（前者是 app 自己的菜单且出现在屏外，后者有激活/Space 包袱）

**Accommodated（放得下）**：
双路径的分流判据（ADR-0044，2026-12-03 Amendment）：目标位置能否容纳该窗口自身的 size limits（容纳性判定），与目标位置此刻被谁占据无关。放得下且当前是真实窗口 → 直写；放不下且当前是真实窗口 → 替身 park 编排；当前已是替身 → 替身继续承载飞行。替身身份含**常驻静态替身**（Snapshot Proxy / presented cover，2026-12-04 Amendment）：常驻替身过同一谓词，容纳性用真实窗口 limits 判**容器/proxy rect**，不是 offscreen rect。
_避免_：相交、目标位置未被占据（几何占据判定，owner 已修正为容纳性口径；相交是交换场景的转写误差，不是判定）、「当前是替身」只指在飞替身（常驻静态替身同属该起点）

**Frame Animation（替身飞行时间线）**：
布局过渡由 Slat 自有的替身窗口承载（ADR-0047 及其 2026-12-30 Amendment，取代 ADR-0046）：Engine 持有时间线（起飞/重定向/打断续飞/端点落地/缓动与透明度数学），每 tick 用注入 `now` 插值中间帧并经 `place(Phase::Moving, frame)` 发给实现包，由实现包对自有替身 NSWindow 逐帧 `setFrame_display`；不再使用 `NSAnimationContext` 或 QuartzCore 回调。时长来自 `layoutTransitionDurationMs`（默认 700ms，0 = 不动画）；真实窗口只在端点做一次瞬时 `Park` 或 `Unpark`，中间帧不经 AX 写入也不再运行 `FrameClock` 调频。到期后引擎落地精确目标；在飞期间新目标从当前替身帧续飞；Slot / Split 拖拽、窗口消失 / 最小化 / 隐藏 / 终止 / 遗忘、tiling 关闭、离开可见 Space、替身控制动作、Maximize 进出均立即停止在飞时间线并按最新目标落位（ADR-0032，不回滚）。
_避免_：逐帧写实窗（ADR-0047 已退役）、NSAnimationContext/CA 自动补间、`FrameClock` / 自适应调频阶梯、`AXEnhancedUserInterface` 当动画开关（本机恒 `-25208`）

**Transition Kind（过渡形态）**：
已退役的历史术语（ADR-0044 / ADR-0046 时代）：曾用 `Instant` / `Animated` 两态区分瞬时写入与直写实窗动画。ADR-0047 将全部布局过渡收归替身飞行（见 **Frame Animation**）后，所有真实窗口写入恒为瞬时落位（单轴只写该轴，双轴按 `size → position → size` 三步落位，park 腿为 `position → size`）；单变体枚举 `TransitionKind` 与 `write_transition_kind` / `maximize_transition` 已从代码库移除。该词条仅保留供历史 ADR 对照。
_避免_：在 `WriteKind::Place` 或 `FrameTransition` 上重新引入只含单变体的过渡枚举、应用/系统自播 tween

**Staged Animated Write（分段动画写入）**：
已退役的写法（ADR-0044 2026-12-06 Amendment）：直写路径上位置与尺寸同时变化的 `Animated` 写入曾拆成两段串行——布局趟先写位置，引擎 loop 观测到原点连续到位后再写尺寸，并重挂 echo 账本与 tween 豁免。ADR-0046 把它整体取代：过渡改由引擎自持时间线逐帧插值（**Frame Animation**），两轴同时变化时每帧按 `size → position → size` 三步写，不再跨 tick 分两段、也不再有待发的尺寸段；原「7 类打断取消待发段」并入 **Frame Animation** 的「打断即停止」。该词条是历史条目，保留供 ADR-0044 时代的文档对照：`staged_animated.rs` 及其测试已随票 02 删除，生产与测试代码里已无引用，残留只在 ADR-0044 的退役 Amendment、历史票档与测试台账里。它只用于识别退役机制的残留引用。
_避免_：把它当成现行写法、在 `Animated` 双轴写入上重新引入跨 tick 分段

**Tween Settle Check（动画结束后的落位核对）**：
已退役的历史机制（ADR-0044 Amendment 6 / ADR-0046）：曾用于直写实窗动画的豁免到期或末帧结束后触发一次落位核对（`LayoutMemory.animation_guards`、`tween_settle.rs`、`DirtyReason::TweenSettleCheck`）。ADR-0047 将布局过渡收归替身飞行（见 **Frame Animation**）后，真实窗口只在飞行端点做一次瞬时落位，不再存在直写动画期间的写守卫或到期核对，相关代码与 `DirtyReason::TweenSettleCheck` 已移除。该词条仅保留供历史 ADR 对照。
_避免_：把现行的合成器回读/对账重试当成 Tween Settle Check、重新引入 `animation_guards`

**Best Capture Size（最佳截图尺寸）**：
按容器宽高比反算出的离屏窗口尺寸，同时满足窗口的 min 约束与容器比例。

**Fixed-Size Shrink Slack（固定尺寸容差）**：
`min == max` 的轴（窗口不可能改变尺寸）额外容忍的 8pt。没有它，拖拽产生的 737.2 / 742.8 这类宽度永远落不到"能显示真实窗口"的区间里。

**Clear Tiling Presentation（平铺呈现拆除）**：
tiling 被关闭（用户 Toggle，或 Stage Manager 启用连带禁用 tiling，ADR-0043 §5）后，对全部瞬态呈现层的统一拆除：取消指针交互、清空替身控件与菜单簿记、清 Slot Drag Handle 的 hover 语境与交互呈现、隐藏替身并清空重建队列、最后清空 Backdrop。是全局模式变更，不是 Space 切换：只清各层的状态与形状，常驻窗口（**Resident Handle Window**、替身实例、每块显示器的 **Toast** 窗口）保持驻留（ADR-0028；Toast 窗口的常驻权威是 ADR-0038 的 2026-12-10 Amendment），在途 Toast 图层被清空而 Toast 窗口本身不销毁；恢复 tiling 后由下一趟布局重新填充。
_避免_：teardown all windows（常驻窗口不销毁）、presentation reset（不是重置呈现配置，是拆除 tiling 相关的瞬态层）

### 焦点与视觉（Focus）

**Focus Owner（焦点归属）**：
一次焦点解析的纯结果：焦点在哪一层。取值 `tiling(WindowID)` / `floating(WindowID)` / `none`；平铺焦点不使用跨布局趟次的临时 NodeID。它**不被持久化**，系统里只有两个合法来源：**Focus Changed** 的事件轨迹（供连续消费者），以及一次**实时查询**（供命令开始时的来源解析、状态输出与规则解释）。实时查询出错、读不到或焦点不在受管窗口时，需要焦点的命令**不操作**并留一条有界诊断，绝不回退到任何旧值；状态输出里的焦点字段读失败即为空。
_避免_：focus cache、focus state（两者都暗示内存里有第二份焦点真值）

**Live Focus Truth vs MRU Focus History（焦点真值与 MRU 焦点历史）**：
命令执行时刻的**权威焦点真值**与核心持有的**MRU 焦点历史**严格分离：权威焦点真值归平台层，在命令入口同步刷新并以 `FocusSnapshot` 随 `CoreCommand` 传入核心，读不到或不受管时保持 fail-closed；核心只维护 per-Space 的 MRU 焦点历史（最近聚焦排序），仅用于关窗、切层或切 Space 后的回落目标选择，绝不充当命令来源的缓存焦点。见 ADR-0048。
_避免_：核心缓存焦点、用 MRU 替代 live focus read（前者会因异步通知延迟误操作过期窗口）

**Focus Changed（焦点变化事件）**：
系统焦点切到另一个窗口时产生的一次领域事件，目标是某个窗口或「读不到」。**同一 App 内切窗也产生该事件**——这是它与窗口激活通知的关键差别，也是领域层不必等下一趟对账才发现焦点换了的原因。短窗口内的连续回调合并为最后一个；读不到焦点窗时目标是「读不到」。
_避免_：Window Activation（那是一次显式写入动作，不是事实通知）、focus poll（轮询得到的是实时查询，不是事件轨迹）

**Window Activation（窗口激活）**：
把系统键盘焦点交给一个**真实窗口**的动作。它**不隐含切换 Space**：目标窗口不在 Visible Space 时，方向导航把它当作「找不到窗口」，不激活也不切换；只有显式指定目标的命令（`space switch`、`space move --follow`）才切换 Space。指针路径同样不激活不可见 Space 的替身。激活只抬升目标窗口，不把同一 App 的其他窗口一起带到前台。见 ADR-0026。
_避免_：切 Space、跟随窗口（两者把激活与 Space 变更混为一谈）

**Backdrop（状态底板）**：
表达「Slat 现在认为哪个窗口处于什么状态」的一圈 padding 带与边框。只在状态成立时出现，
不是每个窗口都有的装饰，只有当前聚焦的受管平铺窗口带常驻 **Focused Border**。五个状态
（拖动源、拖动目标——含候选与悬停两种表现、调整比例、最大化、平铺焦点）共用一套几何与颜色配置；
视觉常量（材质、层级、边框宽度、圆角）归 `slat-platform-macos` 实现包的呈现规格（原 `slat-domain::presentation`，今 `slat-platform-api::legacy::presentation`），不进 core。见 ADR-0029、ADR-0038 与 ADR-0049。

**Backdrop State（底板状态）**：
`dragSource` / `dragTarget` / `dragTargetActive` / `splitResize` / `maximized` / `focused`。
一个窗口同时满足多个状态时，按
`dragTargetActive > dragTarget > dragSource > splitResize > maximized > focused`
取最高者，因此一个窗口在任意时刻**至多一块底板面**。直接操纵与最大化压过常驻焦点边框；
所有状态都不成立时该窗口没有底板面。某个状态的两个颜色都被关掉时，优先级**下沉**到下一个适用状态。
拖动三态（`dragSource` / `dragTarget` / `dragTargetActive`）的全部视觉——占位底板、暗色遮罩、
描边与居中 `⇄` 交换胶囊——都由 Floating overlay（窗口之上的 T 层）绘制，padding 带不画任何
拖动状态；`dragTarget` 默认不绘制任何内容。

**Backdrop Surface（底板面）**：
一块由引擎算出的 `(rect, state, corner_radius)`，平台侧映射成一个透明、不接收鼠标事件、
不改变窗口层级的 AppKit 窗口。按稳定 key（`Window(WindowID)`、单例 `SplitResize` 或 Space 级单例 `Focused`）去重，
所以布局趟次重建 Spine Tree 时不会重建窗口；Space 切换时显隐归 macOS，daemon 只在
Known Space 集合收缩或停止时退休窗口。矩形一律取 **Container Rect**（`splitResize` 取
被拖动 Split 的父容器矩形），`maximized` 取最大化目标外扩边框宽度后的矩形并在
BelowNormal Underlay 的 padding ring 内绘制（最大化窗口覆盖其内部，边框与柔和发光留在环里）。

**Focused Border（常驻平铺焦点边框）**：
当前 Space 实时聚焦的受管平铺窗口背后绘制的常驻 Underlay 边框：2pt 柔和亮白细边（White @ 0.65）
加极淡底托（White @ 0.06），无发光。它使用 Space 级单例 `BackdropSurfaceKey::Focused`，同 Space
焦点切换时同一图层以 ~200ms ease-out 平滑移动，首次出现或跨 Space 直接就位。浮窗、非受管窗、
全屏窗或无焦点时隐藏，最大化或拖放进行中让位。旧 `focusRing` 配置已退役，仅按未知键警告。
见 ADR-0029 与 ADR-0038。
**Toast（瞬态提示）**：
绘制在目标显示器上一块**独立常驻跨 Space** 的 `Floating` 透明窗口里、停留后自动淡出的一次性大字文本，只描述「刚发生了什么」的
一个状态：Space 条里的位置（`3 / 4`）、Maximize 与平铺开关、暂停原因、当前 share、窗口层级、显示器名。
每块活跃显示器一个常驻窗口，collection behavior 固定为
`CanJoinAllSpaces | Transient | IgnoresCycle | FullScreenAuxiliary`，整窗无条件点击穿透（`ignoresMouseEvents = true`）：
窗口策略的唯一真相源是领域层 `ToastWindowPresentationSpec`，实际属性由 `ToastWindowFacts` 从 AppKit 显式回读。
无 Toast 时窗口保持 ordered-in 的透明空画板，播放只挂载图层并跑既有 Core Animation；跨屏**全局 latest-wins**——
新提示先把其他显示器在途的那条撤掉，再落在目标显示器 `visibleFrame` 顶部居中。
它**不再属于 Interaction Overlay**、不以 Space 为键、不走 SpaceAffinity、不参与 Input Shape，也不是新的事件源；
触发与 reconcile 解耦：slat 快捷键在派发切换手势前就预发（连按保留最新目标、落地不重复、被拒回退），
系统原生 `SpaceChanged` 在事件入口即发。事件没有真正改变状态时（命令失败或被拒绝）不发。
见 ADR-0038 的 2026-12-10 Amendment 与 ADR-0039。
_避免_：OSD、HUD、通知（通用图形物，暗示常驻、可交互或属于系统通知中心）、Focus Ring（环描述焦点变化，
Toast 描述状态变化）、Overlay Toast（旧模型，指挂在每个 Space 的 Interaction Overlay 上的提示）

**Split Divider（调比分割线）**：
从某个 Known Space 的 Window Chain 与 Slot Profile 派生、铺满相邻两个容器**整条公共边**的拖拽控件，拖动它改变该 Space 中相邻容器的比例。
它不参与容器布局计算，因此不改变 Container Padding 或两侧容器的几何。
长度取整条接缝的 `available_length`，不再是一小段药丸；横向排列的两列之间是一条**竖直**的分割线，纵向堆叠的两行之间是一条**水平**的分割线。
点击热区宽度为 `max(gap, 8pt)` 并居中于接缝，`Container Padding = 0` 时窗口相接，热区仍以接缝为中心覆盖两侧窗口边缘；
画出来的部分比热区细：**导轨线（rail）**是一条居中的细线，Hover `1pt`、Dragging `2pt`，宽度是固定 token，不随 `gap` 变化；线两端各 `15%` 渐隐（`alpha 0 → 1 → 1 → 0`），被浮窗或普通窗口盖住的段不进可达集。
显示分三态：默认 **Idle** 不建任何图层（零像素），鼠标移入**未被任何窗口遮挡**的热区像素时 **Hover** 立即显形（`0ms` 延迟）并显示方向对应的 resize 光标，移出后延迟 `120ms` 回到 Idle；按住拖动期间为 **Dragging**。Hover 与 Dragging 的差别全在 token 上：Hover 导轨 `White @ 0.45`，胶囊为半透明深色底（`Rgba(24, 26, 30, 184)`）加 `White @ 0.35` 细描边；Dragging 导轨为 `Accent @ 0.90` 并带柔和微光（半径 `4pt`、不透明度 `0.45`），胶囊拉长并提亮为 `Accent @ 0.95` 底加 `White @ 0.65` 描边。按下或拖动分隔线**不**再显示 `splitResize` 容器高亮：拖动期间屏幕上只有高亮后的分隔线本身，不给任何窗口加框（`.scratch/split-handle-polish/spec.md` §2.2）。
热区被完全遮挡时不显形、不变光标、点击穿透给上方窗口；只要还有一小段未被遮挡，移入该段就能显形并拖动。
它是所属 Space 的 **Interaction Overlay**（Floating）上的成员（ADR-0045），由两层组成：**导轨线**按**可达段**逐段绘制——每段一个 `CAGradientLayer`，被浮窗或普通窗口盖住的段不进可达集，因此线不会被画在窗口上；**胶囊握把（pill）**是接缝正中的一个 `CALayer`，长 `36pt`（Dragging `48pt`）、粗 `4pt`，只有整段落在某一可达段内时才建层；`Idle` 时**不建任何图层**，也不进 `input_shape`，静止态整窗穿透。它原先住在 Underlay 面板（`BelowNormal`），迁出原因是接缝两端被旁窗的 resize 边缘抢走点击、且画在下面的线会被两侧窗口盖住（ADR-0045 §1）。Space 切换时的显隐由 macOS 通过 collection affinity 完成，daemon 不销毁重建（见 **Resident Handle Window**）。
只有所属 Space 是 Visible Space、对应边界仍可调整、且该 Space 有唯一 owner display 时才**可见**；几何只用 owner display 的 `visibleFrame` 计算，同一 Space 出现在多块显示器数据中时不会得到第二套几何。
光标方向按**拖动轴**而非接缝轴取：`SplitOrientation::Horizontal`（两列并排）用 `HorizontalResize`（左右缩放，窄形），`Vertical`（两行堆叠）用 `VerticalResize`（上下缩放，扁形）。
_避免_：Split Handle、分割把手、药丸（旧名与旧形态，都指那段 64pt 上限的把手）；Space Handle、global overlay（前者把所有权拆成第二个对象，后者抹掉所属 Space）

**Split Divider Hot Zone（分割线热区）**：
分割线接收 hover、cursor 与拖动输入的唯一区域，铺满整条接缝且宽 `max(gap, 8pt)`。
它不是窗口间距：`Container Padding` 较小时，热区会覆盖到两侧窗口上；被其他窗口压住的像素不算可交互区域，需要先用遮挡差集裁掉。
_避免_：Split Handle Bounds（旧名，暗示药丸边界而非整条接缝）

**Focus Parent / Focus Child**：
可编辑 Container Tree 时代的历史命令。Window Chain 是唯一平铺真值时，链没有可聚焦的父 split 或子 container；当前配置解析与焦点 RPC 都拒绝这两个名字。焦点气泡只围绕具体 Window Chain 槽位。

**Focus Wrapping（回环策略）**：
方向聚焦走到边界之后的四档行为：`off` 停住、`on` 回环到本层候选、`force` 强制留在当前父容器内、`workspace` 单屏等价于 `on`。

**Focus Other Layer（切换焦点层）**：
在 Window Chain 与 Floating Layer 的焦点之间切换。平铺焦点进入最近使用的浮窗；浮动焦点回到平铺链。

**Toggle Window Layer（切换窗口层）**：
把当前焦点窗口在 Window Chain 与 Floating Layer 之间移动，并保持焦点在该窗口上。

**Manual Focus Cooldown（手动焦点保护期）**：
用户手动转移焦点后的 600ms。期内后台轮询不得把焦点判回旧窗口。

**Focus Stack（焦点栈）**：
每个 split 容器记录的"最近聚焦过的子节点"顺序，用于命中目标后下沉到最活跃的叶容器。

### 浮动层（Floating）

**Floating Layer（浮动层）**：
与容器树并列的扁平窗口列表，窗口在其中没有父子关系、不参与布局。同时维护两个顺序：栈序（自下而上）与 MRU 序。

**Window Class（窗口分类）**：
一个被纳管的窗口属于哪一层：`tiled`、`floating`、或 `ignored`（不纳管）。

**Window Facts（分类事实）**：
分类只依赖的三个值：窗口层号、是否在屏、AX subrole。把它们从活窗口里抽出来，是为了让分类变成纯函数、无需真实窗口即可测试。

**Native Window Drag（原生窗口拖动）**：
由应用和 macOS 自己拥有的普通鼠标拖动，包括窗口移动、内容拖动、文本选择和 Chrome 标签转移。Slat 被动观察，不消费、不改写鼠标事件；它不是 **Slot Drag** 的入口。

**Swap Candidate（换位候选，历史概念）**：
ADR-0015 的历史概念，已由 ADR-0020 废止。普通窗口拖动不会被解释为换位候选，真实拖动与内容拖动都保持应用和 macOS 原生行为。

**Window Interaction Rect（窗口交互范围）**：
用户实际看到并可交互的目标窗口范围。Normal/Centered 使用最新布局 effect 的真实窗口 frame；Snapshot/Icon stand-in 使用 proxy rect。

**Floating Move（浮窗微移）**：
对当前 Floating Container 施加显式像素位移的操作。它只改变真实窗口 frame，并按当前显示器 `visibleFrame` 做安全约束；不修改 Window Chain、Slot Profile、Focus Owner 或 Floating Layer 顺序，也不产生 Dirty Mark。方向键使用配置的固定步长，CLI 可以直接给出 `dx` / `dy`。
_避免_：floating resize、display move（前者改变尺寸，后者改变显示器归属）

**Swap Drop Zone（换位投放区，历史概念）**：
ADR-0015 的历史 UI 契约，已由 ADR-0020 废止。当前交互以 Slot 为目标，不显示以窗口矩形为中心的 Drop Zone。

**Slot Drag（拖到槽位）**：
由 Slat 自有的 **Slot Drag Handle** 发起、以另一个平铺 Slot 为目标的指针交互。松手时只交换源与目标 Slot 中的内容，Slot Profile 与槽位几何不变。按下即把源窗口**浮起**（Slot Drag Lift）：源窗切为 Transition 替身、以 0.95 比例与 `alpha = 0.92` 跟手移动，真实窗停车屏外；原槽位留 `dragSource` **Backdrop State** 淡色空槽占位。目标反馈走 Floating Overlay（方案 A）：`dragTarget`（未被悬停的候选）**不绘制**，指针悬停的那个显示 `dragTargetActive`——柔和暗色遮罩 + 2pt Accent 描边 + 居中 `⇄` 交换胶囊；划过目标**不**把目标窗切为替身（零延迟）。松手后源替身从跟手位置飞向落点并随真窗还原淡出；未命中或取消则飞回原槽位（`.scratch/window-drag-redesign/spec.md`）。
_避免_：原生 drag-to-swap、拖拽移动、Drop Zone、drag-to-insert

**Slot Drag Handle（槽位拖动把手）**：
挂在指针悬停平铺 Slot 上的 Slat 自有控件，是 Slot Drag 的唯一入口。它接收属于自己的按下与拖动，不把普通窗口标题栏或应用内容拖动解释为 Slot Drag。它是所属 Space 的 **Interaction Overlay** 里的一个常驻 layer，placement 随指针悬停的平铺 Slot 变化（不再绑定聚焦 Slot）——一枚悬浮**药丸**：48×14、深色半透明底板（`rgba(24, 26, 30, 0.72)`）+ 0.5pt 细亮边（白 @ 0.25）+ 内部居中的 3×2 极细圆点（Hover 提亮、Pressed 转 Accent），水平居中、底边贴着该 Slot 的顶边、整个落在**其上方的 Top Gap 里**，因此压入 Slot 内容的高度恒为 0；间隙不足 14pt 时高度压缩到间隙本身（默认 12pt 间隙下为 48×12，见 **Top Gap**、`.scratch/window-drag-redesign/spec.md` §2.1）。**Slot Drag 进行中原槽位把手隐藏**，不会僵在浮起替身旁边。可见性由 **Overlay Reveal** 裁决——指针进入把手的 **Visible Difference** 即刻显现（enter delay 0ms），离开过 150ms exit delay 后隐藏；完全被盖住时差集为空，把手保持隐藏（ADR-0043）。

**Top Gap（顶部间隙）**：
Slot 顶边到它所在 Space 顶边之间的空隙，默认 `space_padding.top + container_padding = 6 + 6 = 12pt`。**Slot Drag Handle** 就落在这条空隙里：底边贴 Slot 顶边、水平居中，因此既不压住窗口内容，也不跨到邻居的间隙里。空隙不足把手高度（药丸 14pt）时把手被压缩到空隙本身，上限由调用方传入的 `ceiling_y`（Space 顶边）决定。
_避免_：padding 带（会把 Split Divider 的接缝带混进来）、margin（不是外边距概念）

**Visible Difference（可见差集）**：
Interaction Overlay 上某个可交互成员的命中矩形减去所有 z 序更高的遮挡窗口矩形后剩余的可达像素集合（矩形列表）。差集为空意味着该成员在当前窗口栈下完全被盖住，必须保持隐藏且不进入 **Input Shape**（ADR-0043 §2、ADR-0045 §2）。
_避免_：hit rect（未减遮挡前的原始热区）、clip region（纯绘制裁剪，不等同于可点击区域）

**Overlay Reveal（Overlay 显现裁决）**：
daemon 侧对 **Interaction Overlay** 上两类可交互成员（**Slot Drag Handle** 与 **Split Divider**）的统一显现裁决模块：共享一份 WindowServer 窗口栈遮挡快照、单一脏标记与一次性 unreadable 诊断，分别以各自退出滞后（150ms / 120ms，进入均为 0ms）独立计算两类成员的显现态与 **Visible Difference**（互不覆盖），并在任一拖拽手势期间冻结非拖拽成员。它不持有平台绘制 adapter，只产出声明式结果交由 `EngineHost` 下发（`.scratch/overlay-reveal/spec.md`）。
_避免_：Slot Handle Presenter / Split Divider Presenter（旧单边裁决器）、hover engine（显现节奏只是它的一半）、handle renderer（它不画像素，只裁决 placement）

**Interaction Overlay（交互 overlay）**：
每个 Known Space 一个的常驻 Floating 全屏非激活 panel，承载该 Space 的拖动轮廓、
Slot Drag Handle、Split Divider，以及一个瞬态过渡成员——**Focus Ring** 的焦点环；
**Toast** 已升格为每块显示器一个的独立常驻跨 Space 窗口，不再属于 Overlay 的成员（ADR-0038 的
2026-12-10 Amendment）；
背景带（drag band、
`splitResize`、最大化边框）属于 BelowNormal 的 **Underlay panel**（ADR-0038）；其中 `splitResize` 自 split-handle-polish 起默认不可见（`background = none`、`border = none`），按下分隔线不再发射它，仅保留为可配置状态。ADR-0043 把 Slot
Drag Handle 因系统性遮挡迁回 Overlay，ADR-0045 又因「旁窗 resize 边缘抢点击 + 线被两侧窗口盖住」
把 Split Divider 一并迁上 Overlay，并把豁免规则从单例点名改成三条判据；同一块 Overlay 上的
可交互成员共用一个 `input_shape`，装入的是各成员 `visible_rects` 的并集。
窗口以 Space 为键常驻，`can_join_all_spaces = false`，Space 显隐由 macOS 管理；布局变化只
增删/移动 `CALayer`，拖动不创建窗口。全局暂停（Global Pause）、tiling off 与 Stage Manager 暂停只清空 layer
与输入形状，窗口保持 ordered-in；**Toast** 窗口同属常驻窗口，全局暂停只清空它上面的在途 Toast 图层、
窗口本身不 `orderOut` 不销毁；只有 Known Space 集合收缩或 daemon 停止才销毁 Overlay，Toast 窗口则随显示器移除或 daemon 退出而退休。
见 ADR-0028 的阶段 1 修订与 `.scratch/overlay-composition/spec.md`。

**Input Shape（输入形状）**：
一个交互 panel 的可交互区域，使用窗口局部、左上原点、points、`y` 向下的坐标。Underlay
panel 不装形状，永久穿透（ADR-0045）；Interaction Overlay 的形状是**各显现中成员的并集**——
Slot Drag Handle 显形时的**可见差集**，加上 `Hover`/`Dragging` 的分割线可达像素——无成员显现时
为空（整窗穿透）。
并集/差集之外的像素对 WindowServer 透明，点击落到下面的真实窗口；纯绘制层（拖动轮廓、
最大化边框、**Focus Ring**）永不进入；**Toast** 住在自己的独立窗口上且整窗无条件穿透，不再涉及
Overlay 的 Input Shape。私有 `SLSSetWindowEventShape` 不可用时所有成员 fail
closed（不显现、不装形状、不绘制，因为一条不能接收点击的线仍然会盖住窗口）。
拖动期间形状保持 mouse down 时的
冻结集（ADR-0029，ADR-0043 §4，ADR-0045 §2）。

**Resident Handle Window（常驻把手窗口）**：
Split Divider 与 Slot Drag Handle 的历史生命周期模型，阶段 1 后由 **Interaction Overlay**
承载：实例以 Space 为键常驻，`can_join_all_spaces = false`，Space 显隐由 macOS 管理；
placement 变化只移动 layer/overlay，「取消手势」只清 pointer/Gate/cursor 与该 Space 的拖动状态
**Backdrop Surface**，不 `orderOut`、不销毁。只有 Known Space 集合收缩或 daemon 停止时才销毁。
见 ADR-0028。
_避免_：全局浮层、每次切换重建（前者跨 Space 误显，后者制造切换空白期）

### 空间、屏幕与对账（Space / Display / Reconciliation）

**Space**：
macOS 的虚拟桌面，用 `SpaceID`（包一个 `UInt64`，取自系统报告的 `id64`）标识。每个 Known Space 拥有独立的 Window Chain 与 Slot Profile。**不要**用序号，序号会随增删变化。

**SpaceTrees（分 Space 树表）**：
`KnownSpaces` 持有的单一 canonical 表示：当前 Space（`current_space: Option<SpaceId>`）加一张 `SpaceID → KnownSpaceState` 映射，每个 `KnownSpaceState` 保存该 Space 的完整引擎状态（Window Chain、Slot Profile、Floating Layer、Focus Owner、`user_floating` 与 Layout Memory）。活动 Space 只是从这张映射中选中的一项，不再有第二套活动 Space 的 chain/profile/layer/focus 镜像，也不保证"活动 Space 的窗口链一定非空"：当前 Space 可以是空 Known Space，也可以暂时没有。见 ADR-0016。

**Known Space（已知 Space）**：
Slat 已经为它建立完整引擎状态的 Space。一个 Known Space 拥有自己的 Window Chain、Slot Profile、Floating Layer、Focus Owner、`user_floating` 集合与 Layout Memory；当前 Space 只是 Known Spaces 中当前选中的一项。未访问过的 Space 不是 Known Space；全局成员对账只遍历 Known Space。
_避免_：Managed Space（会误解为其中所有窗口都受管）、Workspace（与 i3 workspace 和 macOS Space 混淆）、Tracked Space（没有说明 Slat 持有完整状态）

**Visible Space（可见 Space）**：
某块活动显示器当前显示的 Space。多显示器时可能同时存在多个，不等于单一的"当前 Space"，也不等于 On-Screen Window Set。每个 Visible Space 只有一个 owner display，其几何取该屏的 `visibleFrame`；同一 Space 出现在多块屏时，活动显示器优先，否则取显示器列表中的第一块。

**Owned Space（接管 Space）**：
某块显示器**正在显示、且属于普通桌面**的 Space —— 也就是 Slat 在那个位置上真正接管的那一个。它同时是 Visible Space（在显示中）与可纳入布局的普通桌面；原生全屏 Space 是 Visible Space 但不是 Owned Space（Slat 不接管全屏，见多显示器 spec §6）。一块屏的 Owned Space 为空，只表示"这块屏此刻不接管"，其余屏照常对账与平铺。代码入口是 `slat_platform_api::legacy::display::owned_current_space`（单屏）与 `space_is_fullscreen`（按 `SpaceId` 判断）。
_避免_：Managed Space（与 Known Space 的既有反义冲突，会误解为其中所有窗口都受管）、Active Space（那是引擎当前选中的 Known Space，与屏无关）

**Space Switch（Space 切换，`switch_space`）**：
显式把某块显示器切到目标 Space 的操作，用户入口是 `space switch` 命令与 `switchSpace` 热键。它必须走系统真实过渡并回读确认；失败时明确报告，不用部分写入冒充成功。见 ADR-0033。
_避免_：Space 跳转、workspace switch（前者暗示用户没有要求的切换，后者混入 i3 语义）

**Displayed Space Set（显示中的 Space 集合）**：
一块显示器此刻真正被合成的 Space 集合；过渡正确时每块活动显示器只显示一个 Space。它与 `current_space` 指针是两回事：指针可以指向目标，而集合仍同时包含源与目标，表现为两个 Space 的窗口和菜单栏一起显示。窗口快照的 AX 事实只覆盖各活动显示器的这个集合的并集上 on-screen 的窗口。见 ADR-0033、ADR-0034。
_避免_：On-Screen Window Set（那是窗口并集，不是 Space 集合）、当前 Space（只是指针）

**Synthesized Space Transition（合成 Space 过渡）**：
通过合成系统手势事件（默认）或系统 `Ctrl+Fn+←/→` 快捷键事件（配置要求动画）让 macOS 自己完成 Space 切换。它是唯一被接受的切换方式，需要 Accessibility 授权，没有私有 set 降级。见 ADR-0033。
_避免_：直接 set、私有切 Space（前者就是本 ADR 修掉的根因）

**Global Membership Reconcile（全局成员对账）**：
用一次 session-wide 窗口存在性与 Space 归属事实，把每个 Known Space 的树、浮动层、分类缓存与 proxy 注册收敛到一致。它只修改内存成员状态，不执行真实窗口布局写入；不可见 Space 的 `onscreen=false` 不等于关闭。
_避免_：全局重排（它不重建 Window Chain 或 Slot Profile）

**Display（显示器）**：
一块物理或虚拟屏幕，带一个 `DisplayID` 与其拥有的 Space 列表。

**Display Topology（显示器拓扑）**：
某一时刻所有已连接显示器的集合，以及它们各自的全局坐标 frame 与 Space 列表。它是每次读取的 live 事实，不是持久对象：拔插、睡眠唤醒与显示器重排都会改变它，Slat 只重读、不保存。
_避免_：显示器配置（暗示用户设置里那份持久配置）、屏幕布局（与 Space 布局混淆）

**Owner Display（归属显示器）**：
一个 Space 的呈现与几何所属的那块显示器。规则只有一条：正在显示该 Space 的屏；多块屏同时显示时取系统活动屏；都不显示时取显示器清单中第一块列出它的屏。窗口的显示器归属由它的 Space 推导，不单独存储。见 ADR-0035。
_避免_：主显示器（只描述菜单栏归属）、宿主显示器（暗示窗口住在里面）

**Space Strip（Space 条）**：
一块显示器自己那一串有序的 Space。`alt+1..9`、`space switch next/prev` 与切 Space 手势都在所属显示器的 Space 条内解析，不跨屏拼接、不按编号排序。
_避免_：Space 列表（未说明是某块屏的）、全局 Space 顺序（不存在）

**Focus Display（焦点显示器）**：
当前接收显示器级焦点命令、并作为相对 Space 切换默认作用域的显示器。焦点容器有可读显示器归属时以它为准；否则回退到系统报告的 active display。
_避免_：主显示器（它同时描述菜单栏归属，不等同于键盘焦点）

**Container Display Move（容器显示迁移）**：
把当前焦点中的平铺容器移动到目标显示器当前 Space 的显式操作，可按方向或精确 DisplayID 指定目标。它只接受平铺容器；浮窗焦点返回 `requiresTilingContainer`。Floating Container 在显示器之间移动不属于此操作。
_避免_：跨屏浮窗迁移、display drag（前者不再存在，后者是鼠标手势）

**Engine Facts（引擎事实）**：
跨 Known Space 的引擎级事实：tiling 开关、pause 原因、screen bounds。它不是 per-Space 状态——同一组事实覆盖当前全部 Known Space（成员命令入口是 `EngineFacts::execute(&mut KnownSpaces, EngineCommand)`）。它也不是 daemon 的 Gate/Engine Loop 调度事实：那些属于 Layout Scheduler。原 `EngineState` 的 per-Space 部分已并入 `KnownSpaces`（ADR-0016 Update 2026-12-03）。
_避免_：复活 `EngineState` 中间层、把 per-Space 状态塞回 facts、把 facts 说成调度器

**Tick Loop（单 tick 调度器，旧称 Engine Loop）**：
daemon 主线程唯一的调度周期：唯一调度器取 `min(engine.next_deadline(), platform.next_deadline(), 脏? loopHz : None, 200ms idle)` 唤醒，同一 `now` 注入全链路；每帧依次采样输入、`observe → core → converge`、`platform.advance(now)`，在 **Loop Boundary** 检查一次 **Dirty Mark**，Gate 开放时在同一帧内完成 Reconcile / presentation。目标频率由 `loopHz` 控制（默认 60，合法范围 1–120）；不补帧、不积压。
_避免_：Engine Loop（旧称）、ticker、各子系统独立定时器、每帧强制全量 AX reconcile

**Loop Boundary（循环边界）**：
一个 Tick Loop 已吸收完本批输入、尚未执行本帧 reconcile 的唯一边界。Loop Boundary 每帧最多请求一次 Layout Scheduler 的 Dirty Mark；Gate 关闭时标记保留到后续 tick。
_避免_：source callback、AX callback（它们只能提交事实，不能直接执行对账）

**Managed Window（纳管窗口）**：
被某个 Known Space 的 Window Chain 或 Floating Layer 持有、因而受 Slat 布局与生命周期管理的真实窗口。Alt+Enter 只在系统焦点窗口是 Managed Window 时由 Slat 消费，否则键事件下传。

**Reconcile（对账）**：
把"我们认为在管的窗口集合"与"macOS 说存在的窗口集合"对齐一次的过程。它保留现有 Window Chain、Slot Profile、焦点与 Layout Memory，在布局趟次从链和 profile 临时重建 Spine Tree，只修正成员、焦点与几何。
什么时候跑由 **Layout Scheduler（布局调度器）** 决定：AX 窗口事实、系统事件、后台 snapshot 结果或 **Session Window Set Observer** 置脏后，下一次 **Tick Loop** 的 Loop Boundary 检查标记。reconcile 一旦开始，就在该 tick 内完整执行。**Manual Reconcile** 仍是用户显式请求一趟完整对账的入口；**Layout Facts Retry** 与 **Reconcile Facts Retry** 是另外的置脏来源。

**Manual Reconcile（手动对账）**：
用户通过 `slat reconcile` / `⌥⌘R` 请求的一趟完整 Reconcile。它先对全部 Known Space 执行 **Global Membership Reconcile**，再对全部 Visible Space 执行 **Visible Full Reconcile**；不重建 Window Chain 或 Slot Profile，也不绕过 Gate。结果为 `ran` / `queued` / `disabled`；所需事实不可读（成员清单不可读，或显示器清单读不到 / 没有显示器报告 current Space）时它在同一请求内有界重读，仍未读完则返回 `retrying` 且不计入完成数。

**Orphan Rescue（孤儿召回）**：
启动时把上次异常中止遗留在屏幕外的窗口拉回屏幕内。通过 `slat rescue [--standalone]` 触发时：daemon 在运行则由 daemon 执行；daemon 未运行则 CLI 自动回退本地 standalone 救援（跨所有 Space，输出标注 `[standalone]`），`--standalone` 强制走本地。两者都只把离屏窗口拉回所属屏幕的可见区（daemon 模式限可见 Space 的标准窗，standalone 覆盖所有 Space），**不改变 Space 归属**；规则跨 Space 迁移的回滚由 `rules undo` 负责。

**Graceful Restore（优雅复原）**：
正常退出前把所有离屏停放的窗口移回可视区域。

**Layout Scheduler（布局调度器）**：
决定"这个 Tick Loop 该不该跑一趟对账"的唯一地方。持有脏标记、DirtyReason 计数与闸门；AX 快速路径、Session Window Set Observer、系统事件、Manual Reconcile、**Layout Facts Retry** 与 **Reconcile Facts Retry** 都只向它提供输入。它不拥有时钟，也不安排下一次 tick；Tick Loop 在 Loop Boundary 调用它，并在 Gate 开放时取走当前标记。
它只回答"现在该不该跑"，跑什么由对账步骤表决定。
_避免_：定时器、sync timer、ticker、0.3 秒节拍（这些属于旧模型；当前 cadence 由 Tick Loop 的 `loopHz` 决定）

**Dirty Mark（脏标记）**：
"需要再跑一趟对账"这一个布尔事实。多数来源表达"世界变了"；**Layout Facts Retry** 与 **Reconcile Facts Retry** 是例外，它们表达的是"有一笔被推迟的写入或成员对账还没完成"。系统事件与 **Desired State Ledger** 轮询 diff 只置脏；Manual Reconcile 请求立即执行，但仍由 Layout Scheduler 决定能否执行。
幂等：同一条事件重复到达与到达一次等价。
_避免_：needsRedraw、invalidate（两者都暗示界面重绘，这里是窗口集合与几何）

**Convergence Ledger（收敛台账，原 Desired State Ledger）**：
Engine 持有的每扇受管窗口持续状态（按 `PlatformWindow`）：平台确认后的落位帧、停稳结果、收敛预算与稳定偏差记录。条目在 **Write Settlement Confirmer** 停稳时更新、由成员变化删除，自有进程窗口永不进入；稳定偏差只结束本轮写确认、不逐 tick 重发 `place`；`Drifted` 仅偏差新出现或变化时触发，Tiled 外部漂移拉回、Floating 接受外部移动。
_避免_：DesiredState（每 tick 派生输入）、echo map、frame cache

**Write Settlement Confirmer（写入停稳确认器）**：
`slat-engine` 的 Engine 持有的短生命周期、tick 驱动的批量写入确认状态机（不引入 async 运行时、不阻塞 tick 线程）。每次写入完成后按窗口粒度提交（per-window replace），每 tick 以一次批量 `observe_frames` 读推进核对：命中目标立即返回 `Landed(frame)`；仍在写前旧帧不误判停稳（假停稳防护）；离开旧帧后连续两轮读数一致返回 `Clamped(actual)` 或 `Stable(actual)`；预算耗尽返回 `Unstable(actual)`；稳定偏差只结束本轮确认，不逐 tick 重发。
_避免_：平台层确认器、阻塞等待

**平台原语与实现包（Platform Seam）**：
`slat-platform-api` 是只依赖 `slat-core` 的原语接缝（`Platform` + `Presentation` trait、`PlatformWindow`、观察快照/可见帧、`InputEvent`）；`slat-platform-macos` 是实现包（原语实现 + 呈现策略、全部替身/三态/截图/控件/Toast/视觉常量，内部 `primitives` → `presentation` 单向依赖）。daemon 只依赖 api + engine，不依赖实现包；具体实现由 `slat` 二进制装配。
_避免_：slat-domain（已解散）、WindowWriting 能力端口（迁移完成后退役）

**Layout Geometry Echo（布局几何回声）**（历史条目）：
旧架构下 Slat 订阅 `AXWindowMoved` / `AXWindowResized` 时，自身写入引发的短时回声通知。已随几何通知退订与 **Desired State Ledger** 轮询 diff 退出历史。

**EchoLedger（回声台账）**（历史条目）：
旧架构下用于吸收 **Layout Geometry Echo** 的时间窗台账（100 ms burst + 期望 frame 比对 + tween 豁免）。已随 `engine_host/echo/` 删除，由 **Write Settlement Confirmer** 与 **Desired State Ledger** 替代。

**FocusGuard（焦点守卫）**：
daemon 会话内焦点伴随状态的唯一持有者：Focus Owner 的显示器、被抑制的系统焦点、每回合的不可读焦点重试记账（预算与去重）、pointer-Space 拒绝事件（episode 折叠）与不可见 Space 焦点诊断去重。诊断文案与上报仍由 EngineHost 写，台账只管记账与判定。
_避免_：focus cache（这些是回合状态，不是缓存）、focus state machine（不是状态机，是逐回合的记账）

**SpaceSwitchSequencer（Space 切换序列器）**：
daemon 会话内 Space 切换伴随状态的唯一持有者（ADR-0039）：切换传输配置、与回调共享的 override slot、本进程尚未确认的在途切换目标。切换决策与平台写入留在调用方；序列器只存状态。
_避免_：switch queue（slot 是 latest-wins 的单槽，不是队列）、animation state（animation 只是其中一项配置）

**SessionPoll（会话轮询备忘）**：
未观察应用的会话窗口集轮询的备忘：上次轮询时间与上次观察到的窗口集（ADR-0011 定的一秒节奏）。轮询本身——desktop 读与变化后的副作用——留在调用方；它只管节奏与变化检测。
另有一条 200 ms 的存活轮询：`poll_window_liveness_if_due` 对受管窗口做一次 WindowServer 批量读，把被省略的窗口直接驱逐并标脏 `WindowVanished`（ADR-0011 2026-12-06 Amendment）；它只记上次轮询时间，没有观察集要比较，因此不放在本备忘里。
_避免_：session timer（节奏判定在这里，但定时器属于 Tick Loop）、window cache（观察集是变化检测基准，不是缓存）

**Gate（闸门）**：
"此刻不能跑对账"的开关，共两种：结算中（一次窗口写入正在等落地）与交互拖动中（Split Divider 或 Slot Drag）。
闸门关闭时**脏标记必须保留**——Manual Reconcile 也不例外，等闸门打开后由下一趟 Tick Loop 的 Loop Boundary 看到它。
这是"该做的事不会丢失"的唯一保证；丢掉标记的表现是某次变化永久不被处理。

**Local IPC（本地 IPC 套接字）**：
CLI 与菜单栏 app 驱动 daemon 的 Unix domain socket（`/tmp/slat.sock`），载荷是 JSON-RPC 形状的请求与响应。
_避免_：LPC（代码注释里沿用了这个未定义的缩写）

### 验证（Verification）

**Coverage Ledger（覆盖账本）**：
把每个现有测试 suite 的契约、最终 owner、终态去向和替代证据记录下来的机器可读账本。它回答“覆盖去了哪里”，不把测试总数当进度或 KPI。
_避免_：测试数量门槛、coverage KPI（两者都只看数字，不看行为去向）

**Parity Oracle（差分判据，迁移期历史）**：
迁移期曾用独立 Swift daemon 作为行为 oracle，比较退出码、CLI 文本、RPC payload 与生命周期。Final Cutover 后该 oracle 已删除；当前用 Rust 自有行为测试、共享 IPC fixtures、staged App E2E 与真机 probes 证明行为。

**System Probe（真机探针）**：
在真实 macOS 权限与 AppKit/AX/SkyLight 环境中运行的一次性验证程序，用来证明 fake 无法覆盖的平台边界。
_避免_：系统测试桩、fake adapter（它们只能证明适配器契约，不能证明系统行为）

**Real-machine Regression Runbook（真机回归手册）**：
Agent 按环境 profile、稳定 case ID、执行方法、证据与 cleanup 运行真实 macOS 回归的权威流程。
_避免_：人工验收清单、系统测试说明（两者都没有规定可重复执行与证据边界）

**Real-machine Regression Case（真机回归用例）**：
有稳定 `RM-<DOMAIN>-<NNN>` 标识、单一可判定行为、环境 profile、执行等级、操作方法和预期证据的一条回归单元。
_避免_：测试项、检查步骤（两者都暗示可以没有独立结果与证据）

**Environment Profile（环境档位）**：
一条真机 case 所要求的最低系统事实集合，例如 Accessibility、双显示器或多个 managed Space。缺少必需 profile 时结果是 `BLOCKED`，不是 `PASS`。

**Execution Class（执行等级）**：
真机 case 对桌面影响的分级：`agent-safe`、`desktop-disruptive`、`human-required`。前两者默认允许 Agent 执行，第三类必须由人类完成物理输入、System Settings 或人眼判断。

**Evidence Layer（证据层）**：
一个结果来自 deterministic test、staged App E2E、System Probe 还是带证据的人类观察。不同证据层不能互相冒充。

**Regression Run Result（回归结果）**：
单条 case 的 `PASS`、`FAIL`、`BLOCKED`、`SKIPPED`、`NOT OBSERVED` 或 `UNVERIFIED`。只有 `PASS` 可计入通过；后三者表示证据不完整，不能写成通过。
_避免_：测试通过、绿色（两者都会把未观察或证据缺失吞掉）

### 系统能力层（System Capability Layer）

**System Capability Layer / 平台接缝（`slat-platform-api` + `slat-platform-macos`）**：
`slat-platform-api` 是只依赖 `slat-core` 的原语/呈现意图接缝（`Platform`、`Presentation`、`PlatformWindow`、观察与 `InputEvent` 类型）；`slat-platform-macos` 是实现包（原语实现 + 呈现策略、视觉常量、替身/三态/截图/控件/Toast）。AX / CoreGraphics / SkyLight / AppKit / ScreenCaptureKit framework 类型只能留在实现包；私有 WindowSpace worker 的 one-shot wire contract 位于专用 internal `slat-window-space-worker-protocol` crate。
_避免_：SlatOS、基础库、SlatKit、工具库（`SlatOS` 是已删除的 Swift 历史实现）、`slat-domain`

**Platform Adapter（平台 adapter）**：
`slat-platform-macos` 中实现 `Platform`/`Presentation` 的 Apple 平台代码。AX、CG、SkyLight、AppKit、ScreenCaptureKit 等框架类型只能停留在实现包内部，daemon/Engine 只看见 api 的能力、原语与纯值。

**Desktop Reading（桌面读数）**：
`DesktopReading`。回答系统事实的只读 port：窗口、窗口层序、限制、焦点、显示器、Space、指针位置。
不含任何 Slat 判断。

**Layout Memory（布局记忆）**：
`LayoutMemory` 保存每个窗口最近一次标准布局得到的 effect，以及最近一次成功读取的 `WindowLimits` / live frame。交互快路径使用这些缓存重新选择窗口三态，避免 AX 读取，同时不自造第二套布局策略。
_避免_：窗口状态缓存（它只保存布局所需的最近事实，不是 WindowServer 真相源）

**Interactive Preview Traversal（交互预览遍历）**：
`preview_interactive_layout`。与交互式落地共享同一套几何计算的纯遍历：同一棵树、同一份 `LayoutMemory` 缓存约束、同一个三态判断，产出逐窗口 `LayoutEffect` 预览列表；不做任何窗口写入、不做 live 读、不改 memory。写入目标留在调用方——落地走 `WindowWriting`，拖拽预览走替身呈现（ADR-0040）。
_避免_：预览布局（它会让人以为存在第二套布局策略）、替身布局（它只是这条遍历的一个 sink）

**Window Fact Change（窗口事实变化）**：
系统主动报告的一条"某个窗口的事实变了"：出现了、移动了、改变了尺寸、最小化了、从最小化恢复、消失了。
**只报事实，不报意图**——它不说"该重排"，那是引擎的判断。
由 `WindowObserving` 推送，与拉取式的 `DesktopReading` 是同一族的两个方向。AX 快速路径排除 Slat 自身 PID，只跟踪可缩放的 Standard Window；输入法候选窗、菜单与辅助浮层由 **Session Window Set Observer** 兜底。它不保证覆盖所有应用或所有关闭方式。
_避免_：窗口事件、AX 通知（那是实现手段）

**Pointer Event（指针事件）**：
`PointerEvent`。鼠标 down、drag、move、up 的值类型；除来源（global/local）外，每个事件都携带事件发生时刻的 `CGEvent.location`。daemon 消费事件时不得补读当前鼠标位置。
_避免_：当前鼠标位置、鼠标状态（混淆了事件事实与消费时事实）

**On-Screen Window Set（在屏窗口集合）**：
整个用户会话中 `kCGWindowIsOnscreen == true` 的窗口标识并集，覆盖所有显示器和所有 Space 的当前可见结果；不等于单个 Space 的窗口集合，也不说明窗口属于哪块显示器。
_避免_：当前 Space 窗口列表、屏上窗口（容易读成某一块屏）

**Session Window Set Observer（会话窗口集合观察器）**：
`SessionWindowSetObserving`。每 1 秒读取整个用户会话的窗口元数据，只统计普通层、至少 50×50 且不属于 Slat 自身的窗口；把窗口出现、消失和 on-screen 变化以非空事实差推给 Core。快照不变不回调，查询失败保留上一份有效快照并留下诊断。
它只回答窗口存在性与 on-screen 事实，不执行对账；`TilingCoordinator` 收到事实后只置 **Dirty Mark**。
_避免_：窗口关闭事件（不存在这样的通用公开事件）、轮询对账器（那是 Layout Scheduler 的职责）

**Write Intent（写入意图）**：
`WriteIntent`。一次布局写入的完整描述：目标 frame 加 `WriteKind`——`Park`，或 `Place { transition, reach, clamping, pid, interactive }`。placement 的全部维度（动画、落点可见性、钳制、pid 提示、交互路径）都是 intent 的字段，不再是 port 上的方法变体；交互路径是 interactive pass 的装配点策略，由它重写 `interactive` 字段选定，不是调用方逐点决定。
_避免_：place 变体、park 变体（折叠前的接口形状）、写入参数（它不是散参数，是一个值）

**Window Writer（窗口写入器）**：
`WindowWriting`。以任务为单位的写入 port：唯一的布局写入口 `write(window_id, WriteIntent)` 只发出写入请求就返回，不读回、不重试、不睡眠（ADR-0014 §4）。所以被应用拒绝的写入不在同一趟内被判定，通常要等下一次布局趟次读到真实矩形、发现与记录的 effect 不符（见 Unconfirmed Retry）才被重写；若之后没有脏事实，窗口就可能停在错误位置。交互布局只能依据新树、上一轮 `LayoutMemory` effect 以及缓存的 `WindowLimits` / live frame 计算目标，不得读取 live window 或 size limits；但仍必须重新评估 Normal / Centered / Snapshot Proxy，保证替身随约束边界出现和销毁。`raise`/`activate`/`minimize` 保持独立动作。
停车位几何、离屏角选择、容器降级判定**不在**这里，属引擎策略。

**Stand-In Presenter（替身呈现器）**：
`slat-platform-macos` 实现包内部的替身呈现载体（原 daemon 侧 `StandInPresenter` port 与 `slat-domain` 呈现规格）。`StandIn`/`StandInContent`/载体选择、截图缓存与动画全部在实现包内部；Engine 不解析替身，只认 `place(phase)/hide/show` 与 `observe_frames`。

**Presentation Spec（呈现规格）**：
`slat-platform-macos` 实现包内部 `presentation/` 的纯值规格：材质、blending、effect state、window level、collection behavior、颜色与几何比例。**Backdrop**（五种底板状态）、替身和分割把手共享这一层；实现包负责映射为 AppKit 类型与绘制，不把视觉常量泄漏进 core/api。

**Diagnostics Reporting（诊断报告）**：
`DiagnosticsReporting`。单一方法报告带级别的诊断事件，五档 fault/error/notice/info/debug。
窗口标题与 bundle 标识走私有字段，不进日志正文。JSON/OSLog 事件统一 subsystem `com.slat`，并由实例 category 区分 `engine`、`desktop`、`capture`、`ipc`、`diagnostics`。

**Capture（窗口抓取）**：
`Capture`。取指定窗口一帧。缺屏幕录制权限时返回可区分的错误，而不是空值。

### 事实与新鲜度（Facts and Freshness）

**Live Fact（实时事实）**：
在操作或事件发生的那一刻通过一次同步读取得到的系统事实，例如 `focused_window_now`、
`spaces_of_window`、WindowServer bounds 与 `displays`。它没有缓存层；读取失败是事实缺失，不等于
"没有变化"。_避免_：当前状态、实时值（两者都没说明它只在那一次读取时成立）

**Retained Fact（保留事实）**：
由后台 pass、快照发布或事件通知维护的最后已知事实，例如 `recent_focused_window`、
`latest_window_fact`、`LayoutMemory`、`SpaceAffinity` 的绑定状态与待办的生命周期意图。它可以在
更新一代事实发布前被读取。_避免_：缓存事实、旧状态（前者暗示可随时安全读取，后者暗示已经失效）

**Freshness（新鲜度）**：
判定两个事实中哪一个可以覆盖另一个的依据：**来源**（哪个 reader、哪一层）加**取得时刻**（快照代次、
替身 generation、单调序列号或时间戳）。说不出这两样的事实之间不存在"谁更新"，任何覆盖都是猜测。
来源优先级的已成立先例：窗口尺寸过滤时 CG bounds 优先于 AX frame。_避免_：新旧、时间顺序（两者都
没有说明比较的是取得时刻还是写入时刻）

**Enumeration Gap（枚举缺口）**：
`AXWindows` 成功返回空数组、而 WindowServer 仍报告该应用拥有真实窗口的状态。它表示"这一代没有
枚举到"，不是"应用没有窗口"；成因是该应用的窗口都不在显示中的 Space 上（或已最小化 / 隐藏）。
见 `ca361e3f` 与 ADR-0034。_避免_：读失败（那是错误的 AX 返回，不是成功但为空）

**Window Fact Age（窗口事实代次）**：
一条窗口 AX 事实由哪一代快照读取：`Current` 表示本代重读，`Retained` 表示本代枚举不到、沿用旧代。
CG inventory 来源的字段（存在性、bounds、`is_on_screen`）每代刷新，不适用 AX 事实代次。
见 ADR-0034。_避免_：stale fact（暗示一定错误）、timestamp（快照没有统一时钟）

### 窗口规则（Window Rules）

**Window Rule（窗口规则）**：
一条纯数据的 `match` 加 `action` 声明：在窗口第一次被观察到时决定它的 Space、Slot、浮动资格或是否纳管。它不是脚本片段，不包含函数、闭包或条件表达式。
_避免_：window hook、rule script、for_window 回调（它们暗示可执行代码）

**Rule Match（规则匹配）**：
Window Rule 的纯数据谓词；同一 `match` 内的字段取 AND，多个规则之间按列表顺序取首个命中。
_避免_：rule filter、query（前者容易与窗口过滤混淆，后者暗示持续求值）

**Rule Action（规则动作）**：
Window Rule 命中后要求的一次结果：指定 Space、指定 Slot、强制 Floating、或 Ignore。一个动作原子生效，不与其它命中规则逐字段合并。
_避免_：rule effect、layout patch（前者与 Layout Effect 混淆，后者暗示逐字段覆盖）

**Rule Decision（规则裁决）**：
引擎对某个窗口评估规则后记录的会话内结果：命中的规则序号与动作，或“未命中”，以及该动作的应用状态；另外两个终态是“未收编”（`notAdopted`，规则从未评估）与“已撤销”（`undone`，用户执行了 `rules undo`）。`notAdopted` 有两个原因：窗口在 daemon 启动时已存在且 `adoptExisting=false`；或 `adoptExisting=true` 但该窗口启动时不在任何可见 Space 上——它没有 current AX 事实（ADR-0034），引擎不猜 Space、不用 retained 事实匹配，因此不收编。每个窗口只裁决一次，用户后续操作优先；窗口消失或 daemon 重启后失效。
_避免_：rule match cache、applied rule（前者暗示事实缓存，后者漏掉未命中、延迟与失败）

**Startup Adoption（启动收编）**：
`windowRules.adoptExisting = true` 时，daemon 在首轮可读快照后对**启动时可见**的已存在窗口求值一次规则；`false`（默认）时不收编，重启不会重排桌面。可见的判据是 live `spaces_of_window` 与各屏当前 Space 的交集；非显示 Space 的窗口与启动时最小化在非显示 Space 的窗口都不收编。基线时 membership 读失败的窗口不记录 Decision，之后只有在一次可读 pass 证明它落在可见 Space 上时才收编；读到非可见 membership 则记为 `notAdopted`。收编窗口的移动仍走读回提交、有界重试与用户覆盖保护。
_避免_：startup rules、rescan（前者暗示一套独立规则，后者暗示持续重跑）

**Rule Source（裁决来源）**：
`slat status --windows` 的 `ruleSource` 与 `slat rules explain` 的 `source`：`startup` 表示窗口在 daemon 启动时已存在（无论最终是收编还是 `notAdopted`），`new` 表示窗口在启动后才出现。规则关闭时没有来源可标。它只描述窗口的发现时机，不改变 Decision 的状态机。
_避免_：rule origin（与 Owner Display 的推导术语混淆）

**Rule Undo（规则撤销）**：
`slat rules undo <window-id>`：把被规则移到另一个 Space 的窗口移回它所属显示器的可见 Space，并把该窗口的会话内 Rule Decision 替换为终态 `undone`、清除 class override。它只依赖实时窗口与 Space 事实，因此 daemon 重启后仍然可用；`undone` 在本会话内阻止规则再次评估该窗口。它与 **Orphan Rescue（孤儿召回）** 分工不同：rescue（含 `--standalone`）把各 Space 的离屏窗口拉回所属屏幕的可见区，但不改变 Space 归属，不会把规则移到另一个 Space 的窗口迁回。
_避免_：rescue（那只处理离屏停放）、rule rollback（暗示重放规则的其他动作）

**RuleLedgers（规则台账）**：
daemon 会话内规则状态的唯一持有者：每窗口的 Rule Decision、启动收编基线、pid 首窗口记录与有界的移动重试记账。规则评估、撤销与 dump 都通过它的动词读写，不直接碰集合；新增会话内规则状态意味着扩展这台账，而不是给 daemon 加字段。
_避免_：rule cache（这些是裁决状态，不是可丢弃缓存）、rule store（暗示持久化；台账仅存活于会话内）

**Rule Diagnostics（规则诊断）**：
Applied / Deferred / Failed 每次状态进入各发一条 `com.slat` / `engine` 诊断，带规则序号与 `name`、窗口 id、动作、结果与可读原因。重复 tick 不重复发同一 episode；窗口标题等私有字段不进正文。
_避免_：rule log flood（重复 tick 刷屏）、title in log

### 配置（Configuration）

**config.toml（用户配置）**：
`~/.config/slat/config.toml`。默认的用户配置：一份纯数据文档；`config.yaml` / `config.yml` / `config.json` 是等价的候选。旧的 `init.lua` 不再被读取。
_避免_：the config（暗示只有一份文件；三种数据格式都是受支持的前端）

**Config File Discovery（配置文件发现）**：
在 `~/.config/slat/` 下按 `config.toml` > `config.yaml` > `config.yml` > `config.json` 选择**第一个存在**的文件；其余存在但优先级低的候选只打印诊断并被忽略，多份配置不会合并。`init.lua` 不参与发现，只在存在时打印一次诊断。`slat config path` 打印选中的文件。
_避免_：config merge、config fallback chain（前者暗示合并，后者暗示逐级读取）

**Bundled Default（随包默认）**：
`crates/slat-config/resources/default.toml`。"整份回退"时使用的值，也是 `slat config show` 默认打印的内容；仓库只保留这一份 default，永不自动写入用户目录。

**All-or-Nothing Fallback（整份回退）**：
配置里任何一处非法（语法、类型不符、非法 chord、重复 chord），都放弃整份配置改用内置默认，而不是只忽略出错的那个字段。

**Unknown Config Key（未知配置键）**：
配置文档里存在、但校验器不认识的键。任何层级的未知键都**只产生警告**（键路径 + 来源文件），配置照常加载并生效；已知键的**值与类型**错误仍然报错并整份回退。警告由 `slat config check` 打印（此时退出码仍为 0，只有值错误才非零），daemon 启动时打到 stderr。删除或改名一个配置键因此不需要迁移代码：旧键自然落到这条路径。
_避免_：unknown key error（已经降级为警告）、schema violation（那是值或类型错误，不在本词条范围）

**KeyChord（键位组合）**：
`"cmd+alt+h"` 这样的字符串，解析成修饰键加虚拟键码。

**KeyBinding（键位绑定）**：
一个 KeyChord 加一个 action 名。来自用户配置或随包默认的 `keys` 数组。

**Canonical Config Document（规范配置文档）**：
JSON、TOML、YAML 前端解析后得到的同一个纯数据结构；它是唯一校验器的输入，也是“同一份配置可用任意格式表达”的契约。
_避免_：config schema、raw config（前者是类型定义，后者没有说明已归一）

**Config Front-end（配置前端）**：
把一种文件格式（JSON/TOML/YAML）解析成规范配置文档的适配层；它只负责解析，不做语义校验。
_避免_：config parser、config loader（两者容易被误读为包含校验与回退）
