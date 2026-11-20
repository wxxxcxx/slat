# Real-machine Regression Runbook

本文件是 Agent 执行 Spool 真机回归的入口。它描述什么时候运行、如何选择 case、每项操作的最小方法、如何保留证据，以及在什么情况下必须交给人类完成观察。

它不是普通 fake/E2E 测试的替代品。普通测试仍按 `AGENTS.md` 的 Verification 顺序执行；本文件只负责 fake 无法证明的真实 macOS 行为。

## 何时读取

修改以下任一区域后，读取本文件并运行受影响 case：

- `spool-platform` 的 AX、CoreGraphics、SkyLight、AppKit、ScreenCaptureKit adapter；
- 窗口写入、readback、约束、四态与 stand-in；
- display、Known Space、Visible Space、Space 切换与跨屏行为；
- 焦点、方向导航、focus backdrop、floating layer；
- 指针、全局热键、拖动换位、split handle 与 overlay；
- Manual Reconcile、自动对账、rescue、graceful restore 或退出生命周期；
- `spool-domain::presentation` 的视觉与 interaction spec；
- App 启动/退出 daemon、staged App 行为或 Local IPC 生命周期。

完整回归运行 `core`。只改文档、Lua 配置解析或纯 domain 逻辑时，可以运行对应普通测试和受影响 case；提交前仍须满足 `AGENTS.md` 的 `./scripts/test-system` 要求。

## 执行契约

`desktop-disruptive` 默认允许 Agent 执行。Agent 可以直接切换 Space、抢焦点、移动指针和操作测试窗口，不需要额外的确认参数。

以下保护始终生效：

- 只使用临时 socket、临时配置、临时日志与测试自有窗口；
- 不修改 `~/.config/spool/init.lua`；
- 不终止非本次 run 拉起的用户 daemon；
- 不修改 TCC、显示器配置或系统设置；
- 每个 case 有超时；
- run 前后执行 probe cleanup；
- 失败、超时或中断后仍检查 helper、临时 bundle、socket 和 lock 残留；
- `human-required` 的视觉或物理结论不能由 Agent 自动记为 `PASS`。

### Execution Class

| Class | 含义 | 默认行为 |
| --- | --- | --- |
| `agent-safe` | 只读系统事实，或只操作临时 fixture | Agent 直接执行 |
| `desktop-disruptive` | 会切换 Space、抢焦点、移动指针、写窗口或操作前台应用 | Agent 默认执行，记录环境并清理 |
| `human-required` | 需要真实物理输入、System Settings、拔插硬件或人眼判断 | Agent 执行 `prepare`，人类操作，Agent 再 `verify` |

### Environment Profile

| Profile | 最低事实 |
| --- | --- |
| `macos-27` | macOS 27 交互式 GUI 会话 |
| `gui-session` | 有可用的 WindowServer、LaunchServices 与 AppKit 会话 |
| `accessibility` | probe 进程自身拥有 Accessibility |
| `screen-recording` | probe 进程自身拥有 Screen Recording |
| `skylight` | 当前系统所需 SkyLight 符号可读 |
| `input-monitoring` | consuming `CGEventTap` 可建立 |
| `multi-space` | 当前显示器至少有两个 managed Space |
| `multi-display` | 至少一块活动显示器和一块副屏 |
| `physical-input` | 人类可使用真实键盘、鼠标与显示器 |
| `textedit` | 可启动并操作 TextEdit fixture |
| `chrome-or-electron` | 可启动并操作 Chromium 或 Electron fixture |
| `fault-fixture` | 可安全构造 orphan 与写失败 fixture |
| `system-settings` | 人类可检查并按需临时修改 TCC/System Settings |
| `performance-tools` | 可采集 CPU、wakeups 与 WindowServer/收敛指标 |
| `chrome` | 可启动并操作带多窗口/多标签页的 Chrome |
| `visual-observation` | 人类可通过截图或人眼判定视觉结果 |

环境不满足时，必需 case 是 `BLOCKED`，不是 `PASS`。可选条件只有在 run manifest 明确记录原因时才允许 `SKIPPED`。

## Agent 流程

### 1. 检查当前状态

```sh
./scripts/real-machine-regression check
./scripts/real-machine-regression preflight --json
```

完成标准：`check` 为 `PASS`，preflight 记录 commit、OS build、架构、Accessibility/Screen Recording 状态、显示器数量、活动 Space 与 Space 数。Accessibility 缺失时自动 case 为 `BLOCKED`；Screen Recording 缺失时 `RM-CAPTURE-001` 为 `BLOCKED`，其他不依赖截图权限的 case 仍可执行。

### 2. 运行自动 case

完整自动回归：

```sh
./scripts/real-machine-regression run --suite core --json
```

定向诊断：

```sh
./scripts/real-machine-regression run --case RM-AX-001 --json
```

定向 case 会先隐式运行 `RM-ENV-001` preflight；preflight 失败时，请求的 case 写为 `BLOCKED`，不会继续扰动桌面。

`run` 会把原始 stdout/stderr 和证据写到：

```text
.build/real-machine-regression/<run-id>/
├── manifest.json
├── cases.jsonl
├── stdout.log
└── evidence/
```

完成标准：每个选中 case 都有 `PASS / FAIL / BLOCKED / SKIPPED / NOT OBSERVED / UNVERIFIED` 之一；manifest 写出 commit、host、case 状态和 artifact 路径；`RM-CLEANUP-001` 为 `PASS`。

### 3. 处理 human-required case

准备 fixture 和操作说明：

```sh
./scripts/real-machine-regression prepare RM-VISUAL-001 --json
```

Agent 读取返回的 `human-instructions.md`，完成自己能够执行的布置，然后请人类执行物理或视觉操作。收到截图或录像后：

```sh
./scripts/real-machine-regression verify RM-VISUAL-001 \
  --result pass \
  --evidence /absolute/path/to/evidence.png \
  --json
```

完成标准：证据被复制进该 run 的 `evidence/`，manifest 更新为 `PASS/FAIL/BLOCKED`，`PASS` 至少有一份证据。

### 4. 结束本次回归

```sh
./scripts/real-machine-regression cleanup --json
```

完成标准：无残留 probe 进程、临时 bundle、临时 daemon socket 或 run lock；如果曾切换 Space，当前 Space 已恢复；如果曾抢焦点，测试结束后的焦点不再停留在 helper 上。

## 命令参考

```sh
./scripts/real-machine-regression list [--json]
./scripts/real-machine-regression check [--json]
./scripts/real-machine-regression preflight [--json]
./scripts/real-machine-regression run --suite core|full [--json]
./scripts/real-machine-regression run --case <RM-ID> [--json]
./scripts/real-machine-regression prepare <human RM-ID> [--json]
./scripts/real-machine-regression verify <human RM-ID> --result pass|fail|blocked --evidence <path...> [--json]
./scripts/real-machine-regression cleanup [--json]
```

`list --json` 是 case 元数据的机器可读入口。`spool-system-probe --list` 只列 Rust probe 已实现的 case；runner 的 registry 还包含本地 cleanup、human 与尚未实现的 conditional case。

在单屏机器上运行 `full` 会因 `RM-DISPLAY-001` 返回 `BLOCKED`，同时把 unimplemented/human case 保持为 `UNVERIFIED`。这是完整矩阵对当前环境的诚实结果，不是基础设施故障。

## 结果语义

| Result | 含义 | 能否计入通过 |
| --- | --- | --- |
| `PASS` | 该 case 的自动断言或带证据的人类观察已完成 | 是 |
| `FAIL` | 断言失败、超时、崩溃或清理失败 | 否 |
| `BLOCKED` | 必需权限、硬件、Space、应用或 fixture 不可用 | 否 |
| `SKIPPED` | 可选用例因已记录原因未执行 | 否；整体为 `INCOMPLETE` |
| `NOT OBSERVED` | 工具运行了，但没有构造出要观察的条件 | 否；整体为 `INCOMPLETE` |
| `UNVERIFIED` | case 有文档契约，但尚无可靠执行 fixture 或人类证据 | 否；整体为 `INCOMPLETE` |

不得把 `test-system` 的绿色退出码、条件 skip、fake 测试或历史 run 当作当前 commit 的 `PASS`。

## Core Cases

### RM-ENV-001 — System environment and permissions

- Class：agent-safe
- Profile：macos-27、gui-session、accessibility
- Capability：System environment and permissions

- Method：`run --case RM-ENV-001` 或 preflight。
- Pass：probe 进程 Accessibility 已授权；Screen Recording 状态被如实记录；至少一块活动显示器；活动 Space 属于 managed Space 集合；manifest 记录 permissions、host 和 topology。Screen Recording 缺失不会让本 case 假失败，但会让 `RM-CAPTURE-001` 明确 blocked。

### RM-EVT-001 — AppKit event entry and pointer monitors

- Class：desktop-disruptive
- Profile：macos-27、gui-session、accessibility
- Capability：AppKit event entry and pointer monitors

- Method：运行单 case，等待 application activated/hidden/unhidden，并接收 global/local mouse down/up。
- Pass：global 和 local monitor 均安装；global mouse-down 保留 Option；三类 lifecycle event 均出现。

### RM-AX-001 — AX and CG window identity plus window facts

- Class：agent-safe
- Profile：macos-27、accessibility
- Capability：AX and CG window identity plus window facts

- Method：启动 AppKit helper，观察 appeared、moved、resized、minimized、restored、vanished，并验证 AX↔CGWindowID。
- Pass：六类 Window Fact Change 全部出现；AX 与 CGWindowID 指向同一 helper 窗口；observer stop 后观察数为零。

### RM-DESKTOP-001 — Desktop reads: windows, constraints, displays, and Spaces

- Class：agent-safe
- Profile：macos-27、accessibility、skylight
- Capability：Desktop reads: windows, constraints, displays, and Spaces

- Method：枚举 on-screen 窗口，读取 helper frame/title/层序/约束，再读取 display visible frame、managed Space、active Space 和窗口 Space membership。
- Pass：helper 出现在枚举和层序中；约束为 320x200 到 900x700；active Space 属于当前显示器且窗口归属一致；pointer location 为有限值。

### RM-WRITE-001 — Geometry writes, readback, clamps, and four-state selection

- Class：desktop-disruptive
- Profile：macos-27、accessibility、skylight
- Capability：Geometry writes, readback, clamps, and four-state selection

- Method：向 helper 写入 Normal 和 Centered frame，请求低于最小尺寸的 frame，再用真实 constraints 评估 Snapshot Proxy 与 Icon-Only。
- Pass：所有 readback 在 domain tolerance 内；系统最小值夹取被观察到；写入不改变 container geometry；两个 proxy 状态被正确选中。

### RM-CAPTURE-001 — ScreenCaptureKit and stand-in lifecycle

- Class：desktop-disruptive
- Profile：macos-27、screen-recording、accessibility、skylight
- Capability：ScreenCaptureKit and stand-in lifecycle

- Method：抓取 helper 窗口，保存 PNG 到 evidence，呈现 production stand-in，读取 AppKit attributes 和 Space membership，然后连续 dismiss 两次。
- Pass：截图非空且像素尺寸非零；stand-in 为 level 0、transient、非 managed、非 all-Spaces；第二次 dismiss 幂等；证据文件保留。

### RM-PERF-002 — Interactive pointer latency

- Class：desktop-disruptive
- Profile：macos-27、accessibility、input-monitoring
- Capability：Interactive pointer latency

- Method：启动临时 daemon，等待 `750ms` 并要求连续三次 `status` RPC 在 `75ms` 内返回；连续拖动同一 split handle 两次。
- Pass：pre-measurement RPC latency 均不超过 `75ms`；第二次 same-handle drag 在 `500ms` 内产生树变化；测量窗口内没有 settled reconcile 造成的可见重排或失联。

### RM-PERF-003 — Engine Loop cadence and overrun diagnostics

- Class：desktop-disruptive
- Profile：macos-27、accessibility、input-monitoring、performance-tools、screen-recording
- Capability：Engine Loop cadence and overrun diagnostics
- Granularity：Idle, real drag, IME-auxiliary filtering, and deterministic overrun injection share one temporary daemon metrics contract; each phase observes the same Engine Loop cadence capability under controlled load and cannot independently prove target-versus-actual scheduling semantics.

- Method：正常 fixture 只写 `keys = {}` 并故意省略 `loopHz`，启动临时 daemon 后读取结构化 `status.engineLoop`，验证 bundled/default 配置路径产生 `targetHz=60`。在空闲状态验证没有 Dirty Mark 时 `completedReconciles` 增量为 0；再用真实标题栏拖动和一个小型非标准辅助窗口模拟输入法候选窗生命周期，分别记录 cadence、frame metrics、`dirtyReasonCounts`、`completedReconciles` 与 CPU。最后用仅 debug build 可读、且显式设置 `loopHz=60` 的 `SPOOL_SYSTEM_PROBE_ENGINE_LOOP_STALL_MS=40` 注入每 Loop 阻塞，验证 `actualHz` 下降、`overrunLoops` 增长、注入后的 `lastFrameMilliseconds` 与 daemon-lifetime `maxFrameMilliseconds` 增长，以及完成数不超过无补帧上限。
- Pass：默认配置路径产生 `targetHz=60`；`actualHz`、`completedLoops`、`overrunLoops`、`lastFrameMilliseconds`、`maxFrameMilliseconds`、`completedReconciles` 与 `dirtyReasonCounts` 均来自结构化 status；空闲 cadence 接近目标且 `completedReconciles` 增量为 0；真实拖动与非标准 IME 辅助窗口期间 Engine Loop 持续运行；这些正常阶段新增 `windowAppeared` 或 `windowVanished` 即 FAIL，重复 appeared/vanished loop 不得写成 PASS；40ms 注入产生可重复 overrun、低于 45Hz 的实际 cadence、至少 35ms 的注入后 last-frame，且没有 catch-up backlog。`maxFrameMilliseconds` 是 daemon 生命周期累计值，证据必须同时记录 before/after 与增长量；启动时已建立的 lifetime high-watermark 可以令 growth 为 0，此时不得把 lifetime max 冒充 scene-local max，场景级 stall 结论由 injected last-frame 与 overrun delta 支撑。所有 profile、CPU 基线、截图与原始输出进入 run evidence。release build 的 debug-only stall seam 行为为 `NOT OBSERVED`，不计作 PASS。
- Evidence boundary：自动 case 只证明 IME 相关窗口过滤的可执行边界；真实第三方中文输入法与候选窗的人眼/输入源行为仍需人工 observation，不能由 synthetic auxiliary fixture 冒充。

### RM-INPUT-001 — Global hotkeys, drag swap, split handles, and overlays

- Class：desktop-disruptive
- Profile：macos-27、accessibility、input-monitoring
- Capability：Global hotkeys, drag swap, split handles, and overlays

- Method：验证 exact hotkey 与 downstream event consumption；用 `SessionEventTap` 合成无修饰真实标题栏 mouse down/drag/up，进入目标完整外框和固定 `320×200pt` 中央 Drop Zone 后松手，并反向恢复；拖动 helper 内容区域跨越窗口；在目标外框内、Drop Zone 外松手；另验证 split handle、目标 overlay 的 frame/level/可见性、外框透明度和 Drop Zone inactive/active fill。
- Pass：精确热键只派发一次并被消费，非精确组合仍下传；真实标题栏拖动在目标范围显示不遮挡内容的透明外框与固定 Drop Zone，目标内容在 Zone 外保持清晰且不能出现 full-window material/blur；进入 Zone 后 active fill 提亮，且只在 Zone 内松手时换一次槽位，并在 mouse-up 后 `300ms` 内产生树变化；内容拖动不移动源窗口、不换树、不显示 Spool 目标 UI，deterministic daemon 场景同时证明没有 drag Dirty Mark；Zone 外松手不换树且移动过的真实源窗口被 reconcile 回原槽位；第二次 same-handle drag 在 `500ms` 内产生树变化；split handle 与 overlay 属性符合 specs。

### RM-FOCUS-001 — Focus, focus backdrop, and floating layer

- Class：desktop-disruptive
- Profile：macos-27、accessibility、skylight
- Capability：Focus, focus backdrop, and floating layer

- Method：按已知树执行方向焦点、AX activate/raise，呈现 focus bubble，再执行 floating raise、fallback、move、resize、clamp 与 tree/floating conversion。
- Pass：焦点窗口和 helper 层成员关系符合目标；bubble frame、level、collection behavior、radius、border 符合 presentation spec；AXRaise 被接受，focus fallback 选中存活浮窗，floating 操作 readback 一致。
- Evidence boundary：同 App helper 的 `AXRaise` 返回成功但 WindowServer 前后顺序不会稳定改变；真实可见层级由 `RM-VISUAL-002` 人工观察，不能从本 case 冒充。

### RM-FOCUS-002 — Focus Display cross-display command

- Class：desktop-disruptive
- Profile：macos-27、accessibility、multi-display、multi-space
- Capability：Focus Display cross-display command

- Method：在目标显示器当前 Space 放置 helper window，依次用方向与精确 `DisplayID` 调用真实 daemon 的 `focusDisplay`，读取系统 focused window、其 Space membership 与 daemon status。
- Pass：命令返回 `focused`；实际 focused window 属于目标 Space；daemon `focusedWindowID` 与真实 AX focus 一致；exact ID 路径同样成立。
- Evidence boundary：pointer-only 空显示器路径仍由 deterministic/fake 覆盖；该 case 只在目标 Space 存在可激活 managed window 时验证跨屏激活。缺少双显示器或两个 ordinary Space 时为 `BLOCKED`。

### RM-RECON-001 — Manual Reconcile geometry convergence

- Class：desktop-disruptive
- Profile：macos-27、accessibility、skylight
- Capability：Manual Reconcile geometry convergence

- Method：把 helper 放到与期望容器不同的 frame，请求 Manual Reconcile，再走 production `apply_layout`。
- Pass：Manual Reconcile 返回 `Ran`；layout report 为 0 errors；最终 frame 与目标在 tolerance 内。

### RM-RESTORE-001 — Quit, signal restore, and restore boundaries

- Class：desktop-disruptive
- Profile：macos-27、accessibility、skylight
- Capability：Quit, signal restore, and restore boundaries

- Method：用两个临时 daemon 分别执行 quit RPC 与 SIGTERM restore；再验证普通屏外窗口、系统 clamp、最小化与隐藏边界。
- Pass：两个 daemon 各记录一次 restore started/completed；屏外 helper 回到 visible area exactly once；最小化与隐藏窗口不被误移动。

### RM-CLEANUP-001 — Regression cleanup and residue guard

- Class：agent-safe
- Profile：macos-27
- Capability：Regression cleanup and residue guard

- Method：runner 在前后执行 `cleanup-system-probes`，并在每个 probe case 后运行 `--check`。
- Pass：无 orphan helper、临时 bundle、临时 daemon socket 或 run lock；失败会使整体 run 为 `FAIL`。

### RM-SPACE-001 — Real Space switch and restore

- Class：desktop-disruptive
- Profile：macos-27、accessibility、multi-space、skylight
- Capability：Real Space switch and restore

- Method：切换到一个不同的 managed Space，读回 current/active Space，再切回原 Space。
- Pass：目标 Space 成为 current 与 active；原 Space 恢复。单 Space profile 是 `BLOCKED`。

### RM-SPACE-002 — Two-window Container Space move and restore

- Class：desktop-disruptive
- Profile：macos-27、accessibility、multi-space、skylight
- Capability：Two-window Container Space move and restore
- Granularity：Move and restore are two phases of the same reversible capability; the restore phase proves ownership without introducing a second user-visible command or independently actionable behavior.
- Spec basis：`.scratch/container-commands/spec.md` 的“跨 Space / 显示器移动”要求整个子树迁移、membership 完整后提交、目标树 no-Retile 接纳和源焦点回退；恢复阶段复用同一命令，证明本次 case 未遗留用户可见副作用，不是另一个独立能力。

- Method：让真实 daemon 管理一个两窗口 Tiling split 和一个非空目标 Space leaf，聚焦 split 根容器后只发送一次默认 `follow=false` 的 `moveContainerToSpace`；读回两个叶子窗口的 membership、目标与源树结构和 daemon 当前 Space，再切到目标 Space 把同一 split 整体移回并切回源 Space。
- Pass：两个叶子都进入目标 Space 且从源 Space 移除；目标既存 leaf 保持原 ContainerID/WindowID，新父 split 以 50/50 接纳完整 incoming split，且其 ContainerID、orientation、ratio 与两个叶子组成保持不变，证明没有 Retile；完整根移除后源焦点为 `none`，daemon 仍停留源 Space；恢复后两个 membership、源 split 树和目标原 leaf 恢复，最终只观察到一次 forward 与一次 restore 的 `moveContainerToSpace` 请求。单 Space 或 bridge 不可用时是 `BLOCKED`，不是 `PASS`。

### RM-DISPLAY-001 — Multi-display restore ownership

- Class：desktop-disruptive
- Profile：macos-27、multi-display、skylight
- Capability：Multi-display restore ownership

- Method：把 helper 放到副屏 visible frame，执行空 parked set 的 graceful restore。
- Pass：helper 留在副屏；`unrestored = 0`；无 diagnostics。单屏 profile 是 `BLOCKED`。

### RM-DISPLAY-003 — Container move-to-display command

- Class：desktop-disruptive
- Profile：macos-27、accessibility、multi-display、multi-space、skylight
- Capability：Container move-to-display command
- Granularity：Direction and exact DisplayID are two selectors for the same moveContainerToDisplay capability; both move, follow, and restore invariants share one fixture and are not independently actionable.
- Spec basis：`.scratch/container-commands/spec.md` 的“跨 Space / 显示器移动”同时规定方向/精确 DisplayID 选择器、真实 follow、Floating Container 归属和 relative geometry；其“测试决策”明确要求 `RM-DISPLAY-003` 在同一次真机 run 中验证这些不可分割的用户结果。

- Method：通过真实 daemon 把 focused helper 浮窗移动 `moveContainerToDisplay` 到另一块显示器；目标方向从实时显示器矩形解析，恢复方向也重新解析。方向路径完成后，再用精确 `DisplayID` 重复目标与恢复。每次 follow 都读取真实 AX focused window、其 Space membership、daemon `focusedWindowID` 和目标 Space 的 Floating Container/相对 geometry。
- Pass：方向和 exact ID 命令均返回 `moved`；helper 进入目标显示器当前 Space 并恢复到源 Space；每次 follow 后实际 AX focus、目标 Space membership 与 daemon `focusedWindowID` 一致；容器留在目标 Floating Layer 而不是 tiling tree；相对 geometry 保持。缺少第二块显示器或所需普通 Space 时是 `BLOCKED`，不是 `PASS`。
- Execution boundary：本 case 是自动 `desktop-disruptive` probe，允许切换 Space、抢焦点和写测试窗口；它不证明物理热插拔、Mission Control 中的人眼可见性或真实硬件输入，那些仍属于 `RM-DISPLAY-002` / visual cases。
- Geometry boundary：AX 读回可能把 requested frame 取整 1pt，因此 probe 的等待断言显式允许各轴 `<= 1pt`；`FloatingGeometry::rects_equal` 仍保持 domain 的严格 `< 1pt` 语义，不承担 Accessibility 取整容忍。

## Conditional Cases

### RM-APP-001 — Representative real-application lifecycle

- Class：desktop-disruptive
- Profile：macos-27、textedit、chrome-or-electron
- Capability：Representative real-application lifecycle

- Method：对隐藏、恢复、最小化、恢复、红点关闭、完全退出和跨 Space 移动逐项记录前后 `spool status` 与 AX facts。
- Status：当前 `UNVERIFIED`；尚无通用工具时不得手填 `PASS`。

### RM-RESCUE-001 — Orphan Rescue and write-refusal recovery

- Class：desktop-disruptive
- Profile：macos-27、accessibility、fault-fixture
- Capability：Orphan Rescue and write-refusal recovery

- Method：构造屏外 orphan，运行 rescue；再用 Spool 自己 parked 的 helper 重复。
- Status：当前 `UNVERIFIED`；不能用 Restore 用例冒充 Rescue。

### RM-FAIL-001 — Permission denial and platform failure boundaries

- Class：human-required
- Profile：macos-27、system-settings
- Capability：Permission denial and platform failure boundaries

- Method：一次只改变一种权限或故障；记录 capability 结果、日志与恢复流程。
- Status：`human-required` 且当前 `UNVERIFIED`。修改 TCC 前必须有显式人工操作。

### RM-PERF-001 — Idle, change, and scale performance evidence

- Class：desktop-disruptive
- Profile：macos-27、performance-tools
- Capability：Idle, change, and scale performance evidence

- Method：在固定窗口集和工作负载下记录 CPU、wakeups、WindowServer activity、layout p50/p95 与 convergence，至少重复一次。
- Status：当前 `UNVERIFIED`；度量值不等于通过阈值。

## Human-required Cases

### RM-VISUAL-001 — Mission Control stand-in visibility

- Class：human-required
- Profile：macos-27、multi-space、physical-input
- Capability：Mission Control stand-in visibility

- Method：Agent `prepare`，人类按 F3 检查 stand-in 在目标 Space 的可见性，保存截图，Agent `verify`。
- Pass：目标 Space 可见，其他 Space 不可见，证据已附加。

### RM-VISUAL-002 — Physical cursor, animation, flicker, and material

- Class：human-required
- Profile：macos-27、physical-input、visual-observation
- Capability：Physical cursor, animation, flicker, and material

- Method：人类用真实 pointer 经过 split handle，并观察 proxy/restore 与 overlay 视觉；保存截图或短录像。
- Pass：cursor 方向正确；无不预期动画、闪烁或层级错误；最终材质符合 presentation spec。

### RM-DRAG-001 — Physical Chrome drag and tab merge

- Class：human-required
- Profile：macos-27、chrome、physical-input
- Capability：Physical Chrome drag and tab merge

- Method：人类在 macOS 27 的 Chrome profile 中无修饰拖动标签到另一 Chrome 窗口并确认原生合并；再无修饰拖动 Chrome 窗口标题栏到另一受管窗口中央固定 `320×200pt` Drop Zone，观察完整目标外框和 active Drop Zone 后松手；随后在目标外框内、Drop Zone 外重复一次。Agent 在操作前后读取树、窗口与前台应用事实。
- Pass：Chrome 原生标签合并不被 Spool 干扰；只有 Drop Zone 内松手交换一次，Zone 外松手不交换并恢复源槽位；普通点击/拖动不隐藏前台应用，daemon 不执行 unhide 补偿，目标应用未被 Spool 激活，且无 stuck Drag Gate。

### RM-DISPLAY-002 — Physical display plug, unplug, and cross-display focus

- Class：human-required
- Profile：macos-27、multi-display、physical-input
- Capability：Physical display plug, unplug, and cross-display focus

- Method：人类拔插副屏，Agent 在每次变化前后记录 display、Space、window membership、focus 与最终可见性。
- Pass：无窗口滞留屏外；副屏窗口不被错误吸到主屏；replug 后 Space 与焦点可恢复。

## Current HEAD Evidence

- Runtime code commit：`cfb47f5ace58d3d3009c9b797ce5a2e2a0799f29`，clean worktree。
- `RM-SPACE-002`：run `20261120T051532-2503`，PASS，duration `11.587s`，window IDs `169829,169830`。
- `RM-DISPLAY-003`：run `20261120T051551-2705`，PASS，duration `14.826s`，window IDs `169851`。
- Full core suite：run `20261120T050959-873`，18/18 PASS。
- Core `RM-SPACE-002`：duration `11.009s`，window IDs `169767,169768`。
- Core `RM-DISPLAY-003`：duration `14.542s`，window IDs `169806`。

Fact sources: `.build/real-machine-regression/20261120T050959-873/`, `.build/real-machine-regression/20261120T051532-2503/`, `.build/real-machine-regression/20261120T051551-2705/`. All three manifests record `git.commit = cfb47f5ace58d3d3009c9b797ce5a2e2a0799f29` and `dirty = false`.

Environment: macOS `27.0.1` (`26A434`), `arm64`, host `orca`; 2 displays, active display `E92F715F-CCDC-44E8-9CFF-F80F7B16005A` with 3 ordinary Spaces (active Space 1), second display `37D8832A-2D66-02CA-B9F7-8F30A301B230` with 2; Accessibility and Screen Recording granted to the probe process; consuming `CGEventTap` established and exact hotkeys consumed (`RM-EVT-001`, `RM-INPUT-001`, `RM-PERF-002`).

Core suite case results (`./scripts/real-machine-regression run --suite core --json`, run `20261120T050959-873`, 259s wall clock):

| Case | Result | Duration | Window IDs |
| --- | --- | --- | --- |
| `RM-ENV-001` | PASS | 0.493s | — |
| `RM-EVT-001` | PASS | 7.559s | — |
| `RM-AX-001` | PASS | 6.513s | — |
| `RM-DESKTOP-001` | PASS | 6.535s | — |
| `RM-WRITE-001` | PASS | 6.558s | — |
| `RM-CAPTURE-001` | PASS | 6.874s | capture of helper window `169549` in run `evidence/` |
| `RM-PERF-002` | PASS | 19.516s | — |
| `RM-PERF-003` | PASS | 28.087s | `169596,169597,169598,169599` |
| `RM-INPUT-001` | PASS | 35.545s | — |
| `RM-FOCUS-001` | PASS | 10.983s | — |
| `RM-FOCUS-002` | PASS | 7.581s | — |
| `RM-RECON-001` | PASS | 6.707s | — |
| `RM-RESTORE-001` | PASS | 71.266s | — |
| `RM-CLEANUP-001` | PASS | 0.193s | — |
| `RM-SPACE-001` | PASS | 8.770s | — |
| `RM-SPACE-002` | PASS | 11.009s | `169767,169768` |
| `RM-DISPLAY-001` | PASS | 7.026s | — |
| `RM-DISPLAY-003` | PASS | 14.542s | `169806` |

Engine Loop metrics for that run (`evidence/engine-loop-diagnostics.json`): `targetHz = 60` through the omitted-`loopHz` default path; idle interval `57.19Hz` with 0 completed reconciles and no window appear/vanish churn; real title-bar drag interval `30.26Hz` with 1 reconcile; synthetic IME-shaped auxiliary window interval `59.25Hz` with 0 reconciles; injected 40ms per-loop stall `15.06Hz` with 53 overruns and a `40.46ms` injected last frame. Release-build stall injection remains `NOT OBSERVED`.

Evidence boundary:

- Agent-verified: every automatic `core` case above, the deterministic suites (`cargo test --workspace`, `swift test --package-path .`, `./scripts/check`, `./scripts/test-fast`, `./scripts/test-contract`, `./scripts/test-e2e`), the real system probe (`./scripts/test-system`), and `./scripts/build`. Focus, floating, Space switch, cross-Space move, Manual Reconcile, Restore, Drag to Swap and split handles have no user-visible regression against this runtime commit.
- Human-verified: nothing was certified in this closeout. `human-required` cases (`RM-VISUAL-001`, `RM-VISUAL-002`, `RM-DRAG-001`, `RM-DISPLAY-002`, `RM-FAIL-001`) were not prepared or verified because this ticket requires no physical-input, visual-observation or system-settings profile; an agent may not certify them.
- `RM-FOCUS-001` proves real `AXRaise` acceptance, bubble placement and daemon projection agreement; visible WindowServer stacking and bubble material stay with `RM-VISUAL-002`.
- `RM-PERF-003` real-drag cadence is marginal on this machine: `29.74Hz` in the failing run `20261120T040540-52416` at `80f314e2c002481011e2819d2c5f182c757d25e5` (below the `30..=75Hz` band), `30.26Hz` standalone in `20261120T041417-56157`, `30.31Hz` in the previous core run `20261120T043323-69784` at `90c9653e6ff22a42ddcb9a67132368e5e57820bf`, and `30.26Hz` in the recorded core run. The band and the probe were left unchanged; treat the margin, not a green exit code, as the finding. Idle cadence also differs run to run (`59.04Hz` previously, `57.19Hz` here) without a completed reconcile or window appear/vanish fact, which points at host load rather than engine work.
- Runtime commit `cfb47f5ace58d3d3009c9b797ce5a2e2a0799f29` follows `90c9653e6ff22a42ddcb9a67132368e5e57820bf` and fixes five review findings on the domain seam: reconcile's cross-Space eviction now goes through `KnownSpaces::forget_window_in_other_spaces`, so a window that floats in a background Space is dropped from that Floating Layer as well as its Tree; `KnownSpaces::set_config` makes every already-created Known Space adopt the engine-level `LayoutConfig` instead of only the current one; `set_tree_root` and `EngineState::clear_layout_memory` are declared world-import seams that `scripts/check-workspace` rejects outside `#[cfg(test)]` and the `spool_system_probe` binaries; the five-fact window removal is owned once by `KnownSpaceState::forget_window`, which also legalizes a non-floating stale Focus Owner; and `GLOSSARY` `SpaceTrees` describes ADR-0016's single canonical map. No `spool-system-probe` fixture changed, so the fixtures repaired by `90c9653e` are unchanged here.

### Runtime code commit 与 evidence-only descendant

- **Runtime code commit** 是 manifest `git.commit` 记录的干净代码提交；代码、测试、脚本与 runbook 契约必须已包含在该 commit 中。
- 真机完成后允许一个或多个 **evidence-only descendant** commit 只记录 manifest 的 run ID、时间、窗口 ID、duration、状态和 Ticket Answer；不得再修改代码、测试、脚本或 runtime 配置。
- 机械契约从 runtime code commit 到 `HEAD` 做内容级比较：Ticket 只允许改变 `Status`、验收框状态和 `## Answer`；本 runbook 只允许改变 `## Current HEAD Evidence`。此外只允许 `scripts/check-doc-contracts` 与 `scripts/test-real-machine-doc-contracts.py` 的 contract/test 修复后继，因为它们不改变产品 runtime。Ticket 正文、spec、capability、其他 Markdown、产品代码或其他 test/runtime files 的任何变化都必须进入新的 runtime code commit 并重跑真机证据。
- `scripts/check-doc-contracts` 会读取 `.build/real-machine-regression/` 的实际 manifest/cases/stdout，交叉校验 runtime commit、dirty=false、case 与 core duration、窗口 ID 和三个 run ID；不得手工转录历史 run ID 冒充当前证据。

## Evidence 与报告

一次自动 run 的最低证据：

- git commit 与 dirty 状态；
- macOS version/build、架构；
- 权限、显示器数量、active Space 与 managed Space 数；
- 每个 case 的 command、exit code、duration、status、reason；
- probe stdout/stderr；
- ScreenCaptureKit PNG；
- cleanup check。

一次 human run 的最低证据：

- `human-instructions.md`；
- 人类执行前后的 machine facts；
- 至少一份截图或短录像；
- 执行时间、operator 说明、最终结果。

`.build/real-machine-regression/` 是运行产物，不作为源码提交。历史结果可以作为基线，但只有 manifest 中记录当前 commit、host、profile 和证据的 run 才能用于当前回归结论。

## 维护规则

- 新 case 使用稳定 ID：`RM-<DOMAIN>-<NNN>`。
- 一个 case 只验证一个 user-visible capability；该 capability 可以包含多个不可分割的 invariant。
- 多个 invariant 只有在共享同一 fixture、同一用户动作，且任一项失败都会使该 capability 不能独立判为成立时才可聚合；能独立触发或独立恢复的行为必须拆成不同 case。
- 聚合型 case 必须在 runner 与 runbook 中使用完全相同的 `Granularity` rationale，并写明对应 spec 依据；机械检查会比较 heading、suite、execution class、profile、capability 与 rationale。
- 新 case 必须同时更新 runner registry、本文件与至少一个可执行 evidence path。
- 删除、合并或改名 case 时，说明旧 case 的替代 evidence。
- `human-required` case 必须提供 `prepare` 与 `verify` 流程。
- 结果状态词不得互相替代：`SKIPPED`、`NOT OBSERVED`、`UNVERIFIED` 都不是 `PASS`。
- `./scripts/real-machine-regression check` 必须保持通过。
