# Test Surface Deepening 规格（测试迁移账本）

> **历史文档（superseded，2026-11-19）：** 拖动迁移表中的 `ModifierDragSwap` / `cmd+alt` 名称只记录当时的测试迁移；当前行为不读取修饰键，已由 ordinary native drag + fixed Drop Zone 契约替代，见 [ADR 0015](../../docs/adr/0015-native-window-drag-swap-uses-an-explicit-drop-zone.md)。


> **Status:** `resolved`
> **终态（2026-11-13）：** 50/50 个旧 suite 均已获得终态去向；迁移账本守恒 481 条旧声明，测试面冻结为 **250 个 `@Test` 声明 / 44 个 suite**。这是逐契约审计后的观测值，不是 KPI。
> **来源：** 2026-11-13 对当前测试基线、`.scratch/architecture-reset/spec.md` 的 R10 以及维护者“测试用例太多”的判断所做的代码库设计盘点。
> **本轮边界：** 只建立迁移账本和目标**接口**，不修改生产代码，不删除或合并任何测试。账本经维护者确认后，再拆实现 ticket。

## 问题陈述

当前测试数量不是唯一的症状，但它已经暴露出测试面的形状问题：

- `swift test` 执行 **481 条测试 / 52 个 suite**，测试代码约 **13,810 行**，生产 Swift 代码约 **14,842 行**。
- `.scratch/architecture-reset/spec.md:204` 的完成时目标是约 100 条；同一规格又在 `:192` 要求纯函数继续单独测，在 `:174` 要求中途不得删测试。三条放在一起，没有可执行的收敛判据。R10（`:298`）已经记录了这个矛盾，但没有给出决定。
- pre-commit 当前的计数是 **602**：它同时统计 `@Test` 和旧式 `func test...`，所以 481 条实际测试被记成 602。它保护的是文本形状，不是行为覆盖，也阻止测试数量因为 deepening 而正常下降。
- 大多数 suite 是按 ticket 或缺陷批次命名的，例如 `Floating window defect fixes D1-D5`、`Manual reconcile requests a full sync tick`、`Global membership reconciliation`。这使测试历史可读，却使模块当前**接口**不可读。
- 少数测试直接测试测试假实现、内部委派或实现结构。它们会在内部重构时变化，却不是调用方必须知道的事实。

因此，目标不是把数字压到某个 KPI，而是把测试重新收拢到少数深模块的**接口**上。测试数量应当随接口表面收敛，而不是先设一个数字再删行为。

### 基线

- 2026-11-13：`swift test` 为 **481 tests / 52 suites**，约 11.7 秒。
- 第一次基线运行出现 1 个失败，随后连续四次全绿。失败没有被复现，也没有被归因；它是独立的不稳定信号，不构成本轮删除测试的理由。
- pre-commit 文本计数：**602**（481 个 `@Test` + 121 个旧式 `func test...`）。

## 解决方案

为 Spool 建立一组明确的测试面，并把现有 suite 全部映射到这些面：

### 目标接口

| 模块 | 测试面的接口 | 测试责任 |
| --- | --- | --- |
| `SpoolCore` / `TilingCoordinator` | 公开命令、可观察的布局结果、注入的桌面世界 | 布局、对账、Space 生命周期、闸门、窗口动作、恢复、诊断和端口协作 |
| `SpoolCore` / `ContainerTree` | 树操作、焦点导航、布局计算 | 槽位/比例/节点身份、焦点规则、增删换位、方向换位、方向翻转 |
| `SpoolCore` / `TilingEvaluator`、`FloatingGeometry`、`FloatingLayer` | 纯计算接口 | 四态判定、几何命令结果、浮动层顺序与焦点归属 |
| `SpoolCore` / `LayoutScheduler`、`LayoutApplier`、`SyncTick` | 深模块接口或协调器可观察结果 | 脏标记、闸门、执行顺序、跳过与收敛 |
| `SpoolSettings` | `KeyChord`、`KeyBinding`、`LayoutConfig` 的值契约 | 解析、规范化、序列化、匹配、配置值默认 |
| `SpoolLuaConfig` | `LayoutConfig.parseLua`、`LayoutConfig.load`、`ConfigFileOperations.check/reset` | 文件生命周期、整份回退、Lua 沙箱、预算、默认值 |
| `SpoolOS` | `DesktopReading`、`WindowWriting`、`Capture`、`DiagnosticsReporting`、`SessionWindowSetObserving` 及其值类型 | 系统 adapter 的边界契约、可区分的失败模式、模型转换 |
| `SpoolIPC` | `IPCServer` / `IPCClient` / `RPCProtocol` | 真实临时 socket 往返、载荷类型、协议兼容 |
| `SpoolAppCore` | 菜单到 RPC 的命令映射 | 菜单命令的用户可见结果 |
| CLI 用户面 | 命令、帮助、退出码和文档中的当前入口 | 不再把内部函数或旧入口当成用户命令 |

### 测试面规则

1. **接口即测试面。** 测试穿过调用方和测试共享的接口；如果需要绕过接口才能测，先检查模块形状，而不是给测试开后门。
2. **替换，而不是叠加。** 一旦某个行为在新接口上有场景测试，旧的浅模块测试就删除，不保留两份“以防万一”的断言。
3. **纯函数只在它是模块接口或高风险计算时单独测。** “纯”不等于“必须有自己的测试文件”。被深模块完全包住的读取助手、字段转换和中间步骤由模块接口场景覆盖。
4. **不测试测试假实现。** `FakeDesktop returns ...`、`FakeCapture ...` 之类只证明假实现按照测试代码工作，不证明生产契约。
5. **不测试实现结构。** `coordinator delegates to ...`、`engine never calls ...` 这类测试要么改成用户可观察结果，要么交给 seam、类型系统、编译依赖或静态检查。
6. **`@Test(arguments:)` 只用于同一契约的多组输入。** 它可以消除样板，但不能把不同行为伪装成一条测试，也不能用来绕过测试数量审查。
7. **删除必须有去向。** 每条被删除的测试必须满足至少一条：已有更深接口的替代场景；它只测假实现/实现结构；它断言的契约已被类型系统保证。没有去向的测试不删。

### 冻结基线与验收口径

不设“约 100 条”或 **270–300 条**的硬指标；后一个早期估算已被总审计结果替代。按 50 行账本逐条完成合并、替换与删除后，冻结基线为 **250 个 `@Test` 声明 / 44 个 suite**，`swift test` 报告 250 条执行测试全绿：

- **250 是审计结果，不是目标或 KPI。** 它由每行的替代场景、保留的深模块接口和明确的删除理由共同推出；没有为了命中数字增加或删除测试。
- 消失的是重复的浅层断言和实现形状测试。
- 保留的是 `TilingCoordinator` 的场景、纯计算的边界、系统 adapter 的失败契约和 IPC 往返。
- 以后的覆盖变化按行为契约审查；不要以恢复 50 行、270–300 或任何历史数量作为验收条件。

## suite 迁移账本

下列 **50/50 行均为 resolved/终态**。状态代码：`K` 保留并重命名/重组；`M` 合并到目标 suite；`R` 由更深接口的替代场景覆盖；`D` 无可保留契约，删除；`X` 移到更合适的模块测试面；组合代码表示跨多个终态面完成迁移。所有计数都是 `@Test` 声明数，不是参数化执行案例数。

`旧文件 / suite` 列以初始提交 `edd8f7a` 保存的 50 行账本为权威；终态 suite 和路径只写在 `终态接口与去向` 与 `终态处理` 列，不能回填到旧文件列。

| # | 旧文件 / suite | 旧声明数 | 终态接口与去向 | 终态处理 | 终态声明数 |
| ---: | --- | ---: | --- | --- | ---: |
| 01 | `AppKitEventEntryTests` / daemon enters AppKit as an accessory application | 3 | `SpoolOS` daemon AppKit event entry | K：保留既有 start 注册与 stop 清理，不为测试增加重复启动的生命周期语义 | 3 |
| 02 | `ConfigFileOperationsTests` / spool config file operations | 13 | `ConfigFileOperations.check/reset` 与默认文件/路径 | M：已完成；按 reset 安全顺序、check 三类结果、默认资源与路径收拢为 10 条场景 | 10 |
| 03 | `ContainerTreeTests` / Container Tree & i3 Layout Tests | 33 | `ContainerTree` 树操作与导航/布局 | R：12 条连续操作与不变式场景覆盖 dwindle、insert/remove、focus wrapping、slot/ratio、swap 和 orientation；33 条孤立例子被替代 | 12 |
| 04 | `ContainerUnderTests` / The container under the cursor | 3 | `Coordinator drag gestures / Hit testing` 与 `DragToSwap.containerUnder` | M：并入手势/命中测试组（ticket 09 完成，3 条） | 3 |
| 05 | `DiagnosticsTests` / Engine failures are reported instead of swallowed | 8 | `TilingCoordinator` + `DiagnosticsReporting` | M：并入 `Coordinator layout / Diagnostics`；写入拒绝、窗口消失、跳过级别与 Space 通知保留 | 3 |
| 06 | `DisplaySpaceTests` / Display targeting and Space reads | 5 | `TilingCoordinator` 的显示器目标与 `SystemDesktop` 明确错误契约 | M：并入 `Coordinator Space lifecycle / Display targeting`；两种 active display 参数化，点击与布局共用目标屏，保留 AppKit 翻转和 adapter 的明确 unsupported 契约 | 4 |
| 07 | `DisplayTypeTests` / Display Type Tests | 11 | `SpoolOS` 的 `DisplayID`、`SpaceType`、`DisplayInfo` 值契约 | M：标识、未知值、Codable/描述与显示桥接合成一组，并补 `DisplayInfo` 往返 | 8 |
| 08 | `DragReconcileTests` / Dragging only leaves real window changes dirty | 13 | `TilingCoordinator` 的拖动闸门与窗口事实 | M：并入 `Coordinator drag gestures / Gate and dirty state`；闸门、噪声事件、消失事件三个场景组，落空并入跨拖动来源的修饰键场景（ticket 09 完成，6 条） | 6 |
| 09 | `FloatingDefectTests` / Floating window defect fixes D1-D5 | 14 | `TilingCoordinator` 的浮动动作、分类缓存和焦点回退 | M/R：已改为 `Coordinator floating actions`；焦点 3、层切换 1、re-entrancy 1、重建树 2。分类规则由公共 `WindowClassifier` 契约覆盖，协调器内部 classify seam 不再直测（7 条） | 7 |
| 10 | `FloatingGeometryTests` / Floating geometry | 11 | `FloatingGeometry` 命令结果 | M：移动、缩放、clamp、settle 四组（ticket 05 完成，6 条） | 6 |
| 11 | `FloatingLayerTests` / Floating layer + Focus ownership | 19 | `FloatingLayer` 与 `FocusOwner` | M：层序、缓存、导航、焦点归属四组（ticket 05 完成，10 条） | 10 |
| 12 | `GlobalMembershipReconcileTests` / Global membership reconciliation | 6 | `TilingCoordinator` 的 Known Space 成员迁移 | M：并入 `Coordinator Space lifecycle / Known Space membership`；双树迁移与分类缓存合成一条，其余保留树形、不可见零 I/O、关闭清理和 ownership 离开场景 | 5 |
| 13 | `GracefulRestoreRosterTests` / Graceful restore covers every offscreen managed window | 7 | `TilingCoordinator.gracefulRestore()` 的恢复名单 | M：并入 `Coordinator restore and rescue / Restore results`；跨屏判定、受管成员、无替身与系统夹帧场景保留 | 3 |
| 14 | `GracefulRestoreTests` / Graceful restore verifies where the window actually landed | 5 | `TilingCoordinator.gracefulRestore()` 的落地验证 | M：并入恢复结果组；读回落地、拒绝、未落地诊断与重试场景保留 | 1 |
| 15 | `IPCTests` / Local IPC & RPC Protocol Tests | 9 | `SpoolIPC` 的真实 socket 与协议值 | K/M：保留往返；3 条 ran/queued/disabled 测试合并为 1 条 `allCases` 参数化成功契约；缺失 daemon 改为断言实际发送失败 | 7 |
| 16 | `KeyBindingTests` / Configured key bindings | 27 | `KeyBinding` 值契约、`KeyBindingTable` 匹配、Lua 配置输入 | M/X：11 条 action/JSON/匹配/重复 chord 契约在 `Settings/KeyBindingValueContractTests`；3 条合法、非法、空 keys 表边界已并入 Lua configuration loading，过渡 suite 已删除。删除 manager 的 `bindingTable` 内部状态断言，匹配与空表行为由 `KeyBindingTable` 值接口覆盖；未知 action/chord 不再重复断言。另 3 个 Lua keys 场景已计入第 23 行，不重复计数 | 11 |
| 17 | `KeyChordTests` / KeyChord parsing | 27 | `KeyChord.init(parsing:)`、`description`、错误模式 | M/D：10 条 `Settings/KeyChordValueContractTests` 覆盖别名、全部键族、规范化、相等、Codable 与错误表；删除 OptionSet 位形状测试，因为它是实现细节 | 10 |
| 18 | `LayoutCommandTests` / Layout Command Wiring Tests | 7 | `Command input contract`：orientation words 与共享 RPC wire names | M/X/R：树行为并入 03；词法与 wire 名合并到单一输入契约 | 2 |
| 19 | `LayoutConfigTests` / LayoutConfig JSON decoding & config file loading | 11 | `LayoutConfig` JSON 解码值契约 | M/D：8 条 `Settings/LayoutConfigValueContractTests` 覆盖默认、部分字段、未知字段、枚举/类型错误与往返；3 条文件加载断言删除，已由 `LuaConfigTests` 的缺失文件创建、已有文件加载和语法错误整份回退场景替代，文件生命周期归 ticket 03 | 8 |
| 20 | `LayoutConvergenceTests` / 布局在系统不服从一次写入时收敛 | 5 | `TilingCoordinator` / `LayoutApplier` 的收敛结果 | M：并入 `Coordinator layout / Placement and convergence`，保留容差、拖动拉回、停手与固定尺寸结果 | 5 |
| 21 | `LayoutSchedulerTests` / Layout scheduler flushes only when dirty and ungated | 12 | `LayoutScheduler` 的脏标记、闸门和队列契约 | K/M：保留调度器接口测试，合并 gate 组合（ticket 08 完成，10 条） | 10 |
| 22 | `LayoutSkipTests` / Layout pass skips unchanged windows | 21 | `TilingCoordinator` 的 effect/live-frame 可观察结果 | M/R：并入 `Coordinator layout / Skipped work`；普通、debug 短路、应用改尺寸、parked 四组场景，其余由 effect 相等与收敛场景替代 | 4 |
| 23 | `LuaConfigTests` / Lua configuration loading | 25 | `LayoutConfig.parseLua/load` 与整份回退 | M：已完成；默认/合法输入、字段形状、语法与整份回退、key bindings、沙箱逃逸、预算/递归/中止后可用、文件生命周期收拢为 15 条场景 | 15 |
| 24 | `LuaRuntimeTests` / Lua runtime | 21 | 不作为独立接口；由 `LayoutConfig.parseLua/load` 的行为覆盖 | D/M：文件已删除；外部安全契约移入 #23，文件错误可区分由 #02 覆盖；读取助手、表读取、栈漂移与 state generation 断言无独立调用方契约 | 0 |
| 25 | `ManualReconcileTests` / Manual reconcile requests a full sync tick | 16 | `TilingCoordinator.requestReconcile()` + `LayoutScheduler` | M：立即执行、queued、暂停、树保持、执行中事件五组（ticket 08 完成，9 条） | 9 |
| 26 | `ManualReconcileUserSurfaceTests` / Manual Reconcile user surface | 5 | CLI 当前入口、帮助、退出码和文档 | M/R：README、真实 CLI 帮助、旧命令失败各留 1 条；新增真实临时 Unix socket 到 CLI reconcile 输出/退出码 1 条；默认键位由 Lua 配置契约覆盖，源码术语检查无用户可观察契约而删除 | 4 |
| 27 | `MenuTests` / Menu bar commands | 1 | `SpoolAppCore` 菜单到 RPC 映射 | K | 1 |
| 28 | `ModifierDragSwapTests` / A cmd+alt drag swaps the window under the cursor | 4 | `Coordinator drag gestures / Modifier and drop results` | M：并入拖动/命中场景组（ticket 09 完成，4 条） | 4 |
| 29 | `MultiDisplayRestoreTests` / A window on another display is not offscreen | 3 | `TilingCoordinator` 对全部显示器的屏外判定 | M：并入恢复与 rescue 结果组；副屏窗口不被召回 | 1 |
| 30 | `OverlayPlacementTests` / Overlay redraw is skipped when nothing moved | 5 | `OverlayPlacement` 的几何结果 | M：首次、隐藏、未变、变化四组（ticket 05 完成，3 条） | 3 |
| 31 | `RescueOwnParkedTests` / Orphan rescue leaves our own parked windows alone + A float returns to the tree only when its subrole becomes readable | 4 | `TilingCoordinator.orphanRescue()` 与浮动归属 | M：并入 `Rescue results` / `Floating ownership`；自身 parked、真实孤儿与用户浮动归属保留 | 3 |
| 32 | `RescueTests` / Rescue reports how many windows it moved | 6 | `TilingCoordinator.orphanRescue()` 结果与 rescue CLI 文案 | M/X：屏外/移动/拒绝/不可读留协调器，IPC 载荷交给 IPC 面；保留一条 CLI 成功语义测试 | 2 |
| 33 | `ScreenCaptureTests` / Screen capture goes through a port | 3 | `TilingCoordinator` + `Capture` port | K/M：已改为 `Screen capture stand-in content`；成功、缺权限、权限恢复均经 `CoordinatorScenario`（ticket 10 完成，3 条） | 3 |
| 34 | `SessionWindowSetObserverTests` / Session window set observation | 7 | `SessionWindowSetObserving` + 协调器接线 | M：并入 `Coordinator Space lifecycle / Observation and dirty marks`；事实差、未变化静默、失败保留快照合成一条，poll 生命周期与协调器 pause/resume 各保留一条，脏标记合并单独一条 | 4 |
| 35 | `SpaceIDTests` / SpaceID Tests | 6 | `SpaceID` 的值与 Codable 契约 | M：字面量/相等/哈希/编码合成一组 | 3 |
| 36 | `SpaceSwitchStandInTests` / Switching Spaces discards the previous Space's stand-ins | 2 | `TilingCoordinator` 的 Space 生命周期 | M：并入 `Coordinator Space lifecycle / Space switch stand-ins`；保留先 dismiss 后 present 的顺序，以及窗口消失后不留替身 | 2 |
| 37 | `SpoolOSTests` / SpoolOS Unified Window Model Tests | 7 | `SpoolOS` 模型与明确 adapter 失败；`SpoolSettings` 几何值 | X/M：删除权限、枚举与 facade 无断言自测；几何值移到 `SpoolSettings`，保留 WindowLimits/Window/AX 错误/Capture 失败 | 5 |
| 38 | `StandInPresenterTests` / Stand-in presentation goes through a port | 4 | `TilingCoordinator` + `StandInPresenter` | K/M：已改为 `Stand-in presentation order`；快照、icon-only、先呈现后停车、恰好销毁一次均经 `CoordinatorScenario`（ticket 10 完成，4 条） | 4 |
| 39 | `StandInWindowBehaviorTests` / Stand-in windows stay out of Mission Control | 2 | `SpoolCore` UI 窗口行为 | K：保留 transient / managed 与 Space 隔离的真实窗口属性（ticket 10 完成，2 条） | 2 |
| 40 | `StandardWindowFallbackTests` / Standard window fallback without Accessibility | 6 | `SpoolOS` 窗口过滤 fallback | M：无 AX fallback、可读 subrole 与尺寸 floor 合成一个过滤契约 | 4 |
| 41 | `SwapCommandTests` / Swap Command Wiring Tests | 5 | `Command input contract`：direction words | M/X/R：方向树行为并入 03；词法归单一输入契约 | 1 |
| 42 | `SyncTickTests` / Sync tick lays out without a membership change | 7 | `TilingCoordinator` 的 tick 可观察结果 | R/D：按布局/焦点顺序重组；删除“协调器委派给 SyncTick”的结构测试（ticket 08 完成，4 条） | 4 |
| 43 | `TilingEvaluatorTests` / Four-State Tiling Evaluator Tests | 8 | `TilingEvaluator` 的四态与固定尺寸边界 | K：suite 改为 TilingEvaluator four-state decisions（ticket 05 完成，8 条） | 8 |
| 44 | `VisibleSpaceReconcileTests` / Visible Space full reconciliation | 18 | `TilingCoordinator` 的 Visible Space 生命周期 | M：并入 `Coordinator Space lifecycle / Visible Space membership`；Space 集合与重复 owner 合成一条，焦点两场景合成一条，隐藏/关闭/unmanageable/树形变化收成两条；Manual Reconcile 留给 ticket 08 | 12 |
| 45 | `WindowClassifierTests` / Floating window classification | 9 | `WindowClassifier` 的分类规则 | M：规则表与缓存边界（ticket 05 完成，6 条） | 6 |
| 46 | `WindowFilterTests` / Window filter presets | 8 | `SpoolOS` 窗口过滤 presets | M：preset、on-screen 与 own-process 排除合成一组；删除真实桌面 facade 遍历和 Fake/Core 分类自测 | 3 |
| 47 | `WindowLayerOrderTests` / Window layer order under the pointer | 6 | `TilingCoordinator` 的层序选择 | M/D：并入 `Coordinator layout / Layer selection`；保留 3 条用户可见选择，删除 adapter 直调断言和 Fake 自测 | 3 |
| 48 | `WindowObservationTests` / Window facts mark the layout dirty | 4 | `SpoolOS.WindowObserving` + 协调器脏标记 | M：并入 `Coordinator Space lifecycle / Observation and dirty marks`；保留六种事实置脏、重复合并、失败重试三组，删除枚举 case 文本形状断言 | 3 |
| 49 | `WindowPortsLayoutTests` / Layout runs entirely through injected desktop ports | 4 | `TilingCoordinator` 的端口端到端场景 | R/M：已并入 `Coordinator layout` 的落位、拉回、拒绝与跳过场景；不单列 suite | 0 |
| 50 | `WindowSizeFilterTests` / Window size floor reads CG bounds (D4) | 15 | `SpoolOS` 的 CG/AX 尺寸优先级和过滤器 | M：CG/AX 优先级、未知尺寸与组合过滤合成三组 | 3 |

**审计结果：50/50 行均为终态；旧声明合计 481 条，终态声明合计 250 条，对应实际 250 tests / 44 suites / 250 个 `@Test` 声明。** 250 是每行替代关系完成后的审计结果，不是 KPI；若某个行为无法在目标接口上被覆盖，应恢复契约测试并重新讨论 seam，而不是为了数字删除或增加测试。

### 内部 seam 例外

- `Coordinator floating actions` 的 settlement 闸门测试保留直接设置 `TilingCoordinator.isApplyingFloatingGeometry` 的例外。该属性公开可读、内部可写，生产 RPC busy gate 也读取同一事实；真实 settle 会同步泵主线程 run loop，测试无法在不复制平台时序的情况下停在其中。断言仍只验证公开命令在 busy 时不改变树、浮动层和焦点，不读取内部缓存形状。
- `Coordinator.classify`、`WindowEnumerator` 过滤助手与 `WindowServer` 字典转换不再是测试 seam：分类规则由 `WindowClassifier` 的公共契约覆盖，过滤由 `WindowFilterOptions.admits` 的公共 aspect 覆盖，字典转换由 `Window(windowServerEntry:)` 公共初始化器覆盖。

## 已完成的删除与替换记录

以下条目记录已经落地的删除/替换理由；目标测试已先于删除存在：

### 删除，不保留独立测试

- `KeyChordTests`：`KeyModifiers is an OptionSet with distinct bits`。位形状是类型实现细节，别名和行为表已经覆盖用户契约。
- `WindowLayerOrderTests`：`the engine never calls WindowServer's layer API directly`。这是架构约束；由 `DesktopReading` seam、代码审查或静态检查保证，不应靠运行时的测试假实现证明。 Ticket 06 已删除。
- `WindowLayerOrderTests`：`FakeDesktop returns the preset layer order`。它在测试假实现本身，不测试生产行为。 Ticket 06 已删除。
- `SyncTickTests`：`the coordinator's tick delegates to SyncTick rather than deciding for itself`。它断言内部委派结构，调用方无法观察。 Ticket 08 已删除。
- `SpoolOSTests`：只有在系统 adapter 无法在当前环境稳定提供事实上，才删除纯 facade 自测；`SystemDesktop().switchSpace`/`SystemCapture` 的明确错误契约按 R5 保留。

### 替换到更深接口

- `LuaRuntimeTests` 的读取助手、表读取、栈漂移、重复读取和大部分字段类型测试：由 `LayoutConfig.parseLua` 和 `ConfigFileOperations.check` 的配置场景替代。只保留沙箱逃逸、预算中止后仍可使用、配置错误可区分三类安全契约。
- `ContainerTreeTests` 的逐条几何/方向例子：改成少量序列和不变式场景。重点保留“槽位和比例绑定到位置而非窗口”“删除后折叠 singleton split”“翻转整条祖先链但保持 child order/ratio/node identity”“focus wrapping 的 `on/off/force` 分歧”。
- `ManualReconcileTests`、`DragReconcileTests`、`VisibleSpaceReconcileTests` 的重复闸门/成员变化场景：统一由 `TilingCoordinator` 的 Space 生命周期和调度场景覆盖；不再因为事件来自“手动、拖动、轮询”而复制同一成员断言。
- `VisibleSpaceReconcileTests` 与 `GlobalMembershipReconcileTests` 的迁移/关闭/隐藏场景：合并为一个 Known Space 成员生命周期 suite。
- `GracefulRestoreRosterTests`、`GracefulRestoreTests`、`MultiDisplayRestoreTests`：合并为一个“恢复结果”suite，保留落地验证、拒绝、屏外判定和名单边界。
- `KeyChordTests` 与 `KeyBindingTests` 的 JSON/Lua 双重输入：值层只在 `SpoolSettings` 测契约，文件层只在 `SpoolLuaConfig` 测加载和整份回退，不在两层都断言同一字段。
- `IPCTests` 中 `CLI treats a ran/queued/disabled reconcile response as success`：用一个参数化契约测试覆盖三种 wire status，成功语义仍由真正的 `RPCResponse` 值驱动。

### 保留并重命名

- `TilingEvaluatorTests`：四态本来就是独立纯接口，保留 8 条。
- `LayoutSchedulerTests`：调度器是“什么时候跑”的唯一深模块，保留其闸门/脏标记/排空契约。
- `IPCTests`：真实临时 socket 往返保留，不用 mock 替换。
- `StandInWindowBehaviorTests`：它验证真实 AppKit 窗口属性，不是内部状态。
- `MenuTests`：菜单到 RPC 的唯一用户出口，保留。

## 测试文件组织

本阶段不新增 SwiftPM 测试 target，在现有 `SpoolOSTests` 内按模块组织，并由 SwiftPM 自动发现。总审计后的目录为：

```
Tests/SpoolOSTests/
  Coordinator/
  Tree/
  Layout/
  Floating/
  Settings/
  LuaConfig/
  System/
  IPC/
  UI/
  App/
  TestSupport/
```

只建立有测试或共享支持文件的目录；`Floating`、`Layout` 与 `UI` 是相对于通用 Coordinator 场景更准确的模块面，而不是为了凑目录结构。

suite 名以模块和契约命名，不以 ticket 或缺陷批次命名。`@Suite` 名应能回答“出问题时该看哪个模块”，而不是“这次改动来自哪张票”。

## 硬约束替换

当前 `.git/hooks/pre-commit` 的“测试文本数不得下降”已由 ticket 01 替换，源码位于 `.githooks/pre-commit`，由 `scripts/install-pre-commit.sh` 安装到共享 Git 目录：

1. 钩子打印提交前后真实的 `@Test` 声明数；旧式 `func test...` 名称不再参与计数。
2. 任何减少声明的提交必须在**同一提交**更新本文件的 `suite 迁移账本`：旧测试、替代接口测试、删除理由、覆盖是否保留。账本未更新时拒绝提交。
3. 规则允许“有替代的下降”，不是“数量只能上升”；也不允许无说明删除。
4. 不以 `--no-verify` 绕过。迁移完成后可再决定是否增加覆盖矩阵或静态架构检查；不要恢复以文本 `@Test` 数量为唯一输入的硬门。
5. 钩子行为由 `scripts/test-pre-commit.sh` 在临时 Git 仓库中覆盖允许与拒绝两条路径。

## 验收判据

- [x] 50 个含测试的文件都有明确去向，合计与 481 条基线一致。
- [x] 每条 `D` 或 `R` 都有明确的替代行为，或明确说明为何不再属于测试契约。
- [x] 目标 suite 按模块接口命名，不再按 ticket/缺陷批次命名。
- [x] `TilingCoordinator` 的布局、Space 生命周期、闸门、恢复和浮动行为分别有可读的场景组。
- [x] `LuaRuntime` 不再作为独立测试目标，配置安全契约由 `LayoutConfig.parseLua` 覆盖。
- [x] `swift test` 全绿；2026-11-13 review 修正后的冻结基线为 **250 tests / 44 suites / 250 个 `@Test` 声明**，且没有已知行为覆盖缺口。原“约 270–300”估算已失效；250 是审计结果而非 KPI。
- [x] pre-commit 的规则已完成替换，或明确记录一个单独的实现 ticket 和迁移期间的豁免方式。
- [x] 第一次基线出现过一次失败；实施期间再次检查，未复现；最终复跑结果记录在 ticket 14 的 Answer 中，不作为删除测试的替代。

## 不在本轮范围

- 生产代码的接口重构。本规格只决定测试迁移，不先改 `TilingCoordinator`、`ContainerTree` 或 Lua adapter 的生产接口。
- 新增 SwiftPM 测试 target。
- 引入 property-based testing 依赖。
- 用测试数量作为发布或质量 KPI。
- 把真实系统 adapter 的行为伪装成自动化可验证事实；真机验证仍单独进行。

## 实现 ticket

1. [01: 替换测试计数硬门](issues/01-replace-test-count-gate.md)
2. [02: 收拢 `SpoolSettings` 的值契约](issues/02-settings-value-contracts.md)
3. [03: 收拢 Lua 配置加载路径](issues/03-lua-config-path.md)
4. [04: 收拢 `ContainerTree` 命令路径](issues/04-container-tree-command-path.md)
5. [05: 收拢纯布局与浮动核心](issues/05-pure-layout-floating-core.md)
6. [06: 建立协调器布局场景与诊断路径](issues/06-coordinator-layout-diagnostics.md)
7. [07: 收拢 Space 生命周期](issues/07-space-lifecycle.md)
8. [08: 收拢 Manual Reconcile 与调度路径](issues/08-manual-reconcile-scheduler.md)
9. [09: 收拢拖动与命中路径](issues/09-drag-gesture-path.md)
10. [10: 收拢浮动动作与 stand-in 呈现](issues/10-floating-standin-path.md)
11. [11: 收拢恢复与 rescue 路径](issues/11-restore-rescue-path.md)
12. [12: 收拢 `SpoolOS` 模型与 adapter 契约](issues/12-spoolos-adapter-contracts.md)
13. [13: 收拢 IPC、CLI 与菜单用户面](issues/13-ipc-cli-menu-surface.md)
14. [14: 迁移总审计与基线冻结](issues/14-migration-audit.md)
