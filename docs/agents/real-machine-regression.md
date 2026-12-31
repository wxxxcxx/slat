# Real-machine Regression Runbook

本文件是 Agent 执行 Slat 真机回归的入口。它描述什么时候运行、如何选择 case、每项操作的最小方法、如何保留证据，以及在什么情况下必须交给人类完成观察。

它不是普通 fake/E2E 测试的替代品。普通测试仍按 `AGENTS.md` 的 Verification 顺序执行；本文件只负责 fake 无法证明的真实 macOS 行为。

## 何时读取

修改以下任一区域后，读取本文件并确认受影响 case。真机套件默认不在 agent 流程中自动运行；只有用户显式要求时才运行，票里的真机项保持 `待人工验收`。

- `slat-platform-macos` 的 AX、CoreGraphics、SkyLight、AppKit、ScreenCaptureKit adapter；
- 窗口写入、readback、约束、三态与 stand-in；
- display、Known Space、Visible Space、Space 切换与跨屏行为；
- 焦点、方向导航、focus backdrop、floating layer；
- 指针、全局热键、拖动换位、split handle 与 overlay；
- Manual Reconcile、自动对账、rescue、graceful restore 或退出生命周期；
- `slat-platform-api::legacy::presentation` 的视觉与 interaction spec；
- App 启动/退出 daemon、staged App 行为或 Local IPC 生命周期。

用户显式要求时，完整回归运行 `core`。只改文档、配置解析或纯 domain 逻辑时，运行对应普通测试，并按需选择受影响的真机 case。

## 执行契约

用户显式要求运行真机回归后，`desktop-disruptive` case 默认允许 Agent 执行。Agent 可以直接切换 Space、抢焦点、移动指针和操作测试窗口，不需要额外的确认参数。

以下保护始终生效：

- 只使用临时 socket、临时配置、临时日志与测试自有窗口；
- 不修改 `~/.config/slat/config.toml` 或其它用户配置；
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
| `stage_manager` | 人类可在 System Settings 中切换 Stage Manager，并观察菜单栏、Slat overlays 与窗口写入结果 |
| `performance-tools` | 可采集 CPU、wakeups 与 WindowServer/收敛指标 |
| `chrome` | 可启动并操作带多窗口/多标签页的 Chrome |
| `visual-observation` | 人类可通过截图或人眼判定视觉结果 |

环境不满足时，必需 case 是 `BLOCKED`，不是 `PASS`。可选条件只有在 run manifest 明确记录原因时才允许 `SKIPPED`。

## 前置桌面状态

`core` 里创建 helper 窗口的 case 需要一个可读的 user Space：`AXWindows` 只枚举活动 Space，per-Space AppKit 表面在首次 order-in 时绑定当时最前的 Space（ADR-0024、ADR-0028）。`slat-system-probe` 因此在启动 helper 之前把活动显示器切到**规范 user Space**——该显示器 managed Space 顺序中的第一个 `UserDesktop`——并在 case 结束后切回原 Space。探针发出 `space_preparation` 事件（`status`、`original`、`prepared`、`switched`），runner 把它作为 `spacePreparation` 写进 `cases.jsonl` 与 `manifest.json` 的 case 记录，作为本次 case 实际起跑 Space 的证据。

因此 `core` 的结果不再取决于运行前桌面停在哪个 Space：从 Space 1 与从另一个 user Space 起跑应得到相同的 PASS/FAIL 集合，两次 run 证据里的 `original` 不同是预期的。

- `RM-AX-001` 与 `RM-DESKTOP-001` 只读系统事实，保持 `agent-safe`，不切换 Space；它们的结果本来就不依赖活动 Space。
- 活动显示器没有 user Space、Space 清单不可读、或切换后 current/active readback 不一致时，需要 fixture 的 case 以 `space-prep:` 开头的 reason 记为 `BLOCKED`，不得记 `PASS`。
- 只有一个 user Space 时，`multi-space`/`active_multi_space` 的 core case 为 `BLOCKED` 而不是 `PASS`：`RM-FOCUS-002`、`RM-SPACE-001`、`RM-SPACE-002`、`RM-RULES-001`、`RM-RULES-004`、`RM-RULES-005`、`RM-RULES-006`、`RM-DISPLAY-003`、`RM-DISPLAY-004`。
- 只有一台显示器时，`multi-display` 的 core case 为 `BLOCKED`：`RM-FOCUS-002`、`RM-DISPLAY-001`、`RM-DISPLAY-003`、`RM-DISPLAY-004`。这是环境边界，不是基础设施故障。

## Agent 流程

### 1. 检查当前状态

```sh
./scripts/real-machine-regression check
./scripts/real-machine-regression preflight --json
```

完成标准：`check` 为 `PASS`，preflight 记录 commit、OS build、架构、Accessibility/Screen Recording 状态、显示器数量、活动 Space 与 Space 数，并执行起跑前置检查（见下文）：外部 daemon 占用 socket 时整轮 `BLOCKED`；起始 Space 只记录、不切换——fixture case 自己切到规范 user Space（见“前置桌面状态”），因此 core 结果不依赖起始 Space。Accessibility 缺失时自动 case 为 `BLOCKED`；Screen Recording 缺失时 `RM-CAPTURE-001` 为 `BLOCKED`，其他不依赖截图权限的 case 仍可执行。

### 2. 运行自动 case

完整自动回归：

```sh
./scripts/real-machine-regression run --suite core --json
```

定向诊断：

```sh
./scripts/real-machine-regression run --case RM-AX-001 --json
```

按改动选择 case（默认对比 `main`）：

```sh
./scripts/real-machine-regression run --changed --json
./scripts/real-machine-regression run --changed origin/main --json
./scripts/real-machine-regression run --dry-run --changed --json
```

`run` 在真正执行任何 case 前先做 preflight：外部 daemon 检查与起始 Space 归一。外部 daemon 存在时**整轮**（包括 `RM-ENV-001`）写为 `BLOCKED`，不会只 warn 后继续跑；Space 切不动也整轮 `BLOCKED`。之后才会隐式运行 `RM-ENV-001`（当它不在选中集合内）；环境 preflight 失败时，请求的 probe/local-cleanup case 写为 `BLOCKED`，不会继续扰动桌面。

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
./scripts/real-machine-regression run --changed [<base-ref>] [--dry-run] [--json]
./scripts/real-machine-regression prepare <human RM-ID> [--json]
./scripts/real-machine-regression verify <human RM-ID> --result pass|fail|blocked --evidence <path...> [--json]
./scripts/real-machine-regression cleanup [--json]
```

`list --json` 是 case 元数据的机器可读入口。`slat-system-probe --list` 只列 Rust probe 已实现的 case；runner 的 registry 还包含本地 cleanup、human 与尚未实现的 conditional case。

在单屏机器上运行 `full` 会因 `RM-DISPLAY-001` 返回 `BLOCKED`，同时把 unimplemented/human case 保持为 `UNVERIFIED`。这是完整矩阵对当前环境的诚实结果，不是基础设施故障。

## 结果语义

| Result | 含义 | 能否计入通过 |
| --- | --- | --- |
| `PASS` | 该 case 的自动断言或带证据的人类观察已完成 | 是 |
| `FAIL` | 断言失败、超时、崩溃或清理失败 | 否 |
| `BLOCKED` | 必需权限、硬件、Space、应用或 fixture 不可用 | 否 |
| `SKIPPED` | 可选用例因已记录原因未执行 | 否；整体为 `INCOMPLETE` |
| `NOT OBSERVED` | 工具运行了，但没有构造出要观察的条件 | 否；整体为 `INCOMPLETE` |
| `UNVERIFIED` | case 有文档契约，但尚无可靠执行 fixture、人类证据，或本次运行中某个唯一来源的事实（如 AX 快照代次）始终没有发布；缺口必须连同原因与缺失事实一起记录 | 否；整体为 `INCOMPLETE` |

不得把 `test-system` 的绿色退出码、条件 skip、fake 测试或历史 run 当作当前 commit 的 `PASS`。

## 起跑前置检查（preflight）

`run` 与 `preflight` 在接触任何 case 之前都执行同一套检查。结果写入每轮 `manifest.json` 的 `preflight` 字段（`run --json` 的 `run_result.preflight` 也带摘要），既有字段保持不变，新增字段如下：

- `preflight.ran`：本轮是否执行过前置检查（固定为 `true`）。
- `preflight.socket`：检查的 socket，默认 `/tmp/slat.sock`，可用 `SLAT_SOCKET_PATH` 覆盖。
- `preflight.externalDaemon`：活跃的外部 daemon（`socket`、`pid`、`processes`、`suggestion`），没有则为 `null`。
- `preflight.space`：起始 Space 证据，含 `before`/`after` 的完整显示器与 Space 拓扑、`startSpace`、`endSpace`、`canonicalSpace`、`casePreparation`、`switched`（runner 恒为 `false`）与 `switchOwner`（`probe`）。
- `preflight.startSpace`：一眼可读的起始 Space `{id, kind}`。
- `preflight.space.canonicalSpace`：探针 fixture case 会切到的规范 user Space（活动显示器 managed 顺序里的第一个 `UserDesktop`），没有则为 `null`。
- `preflight.space.casePreparation`：`{owner: "probe", prepared, required, restoresStartSpace}`；`required` 表示起始 Space 与 `canonicalSpace` 不同，case 开始时探针会切一次。

判定顺序与整轮阻断条件：

1. **外部 daemon**：若配置的 socket 有进程 accept 连接（不是只看文件是否存在），说明有 daemon 不是本次 runner 拉起的。整轮直接 `BLOCKED`，退出码 `3`；每个选中 case 都写 `BLOCKED`，理由带 pid、socket 与 `slat daemon quit` 建议。runner **不会**自动杀别人的 daemon。
2. **起始 Space：只检查与记录，不切换**。读取活动显示器与 Space 清单，记录 `startSpace` 与探针会使用的 `canonicalSpace`。切换 Space 只有一层：探针的 `prepare_probe_space` 在创建 helper 前把 fixture case 移到规范 user Space，并在 case 结束后还原（见“前置桌面状态”）。runner 若也切一次，case 就会切两次、并在两次切换之间暴露中间状态；因此 runner 的 `switched` 恒为 `false`。拓扑完全读不到才整轮 `BLOCKED`（证据无法成立）；没有 user Space 时记录 `canonicalSpace=null`，由 case 的 `space-prep:` 理由记 `BLOCKED`。
3. 外部 daemon 阻断时仍会只读记录 Space 拓扑，但不切换桌面。
4. 只有以上两项通过后，才执行原有的 `RM-ENV-001` 权限/环境 preflight。

验收判据（真机对照时直接照判）：

- **runner 不切**：无论起始 Space 是 user、3987 还是 fullscreen，都判 `preflight.space.switched == false`、`switchOwner == "probe"`、`run_result.preflight.spaceNormalized == false`；`startSpace` 如实记录。
- **case 层该切**：起始 Space 与 `canonicalSpace` 不同（例如 3987→1 或 fullscreen→1）时，fixture case 的记录必须有 `spacePreparation.switched == true`、`prepared == canonicalSpace`、`original == startSpace.id`；read-only 的 `RM-ENV-001`、`RM-AX-001`、`RM-DESKTOP-001` 没有 `spacePreparation`。case 结束后桌面回到起始 Space。
- **不能切时**：`canonicalSpace == null` 或切换 readback 不一致时，fixture case 以 `space-prep:` 开头的 reason 记 `BLOCKED`，绝不记 `PASS`。
- **整轮阻断**：外部 daemon 占用 socket。判退出码 `3`、所有选中 case 为 `BLOCKED`、`preflight.externalDaemon` 带 pid 与 socket、reason 含 `slat daemon quit`，并且 `manifest.json`、`cases.jsonl`、`stdout.log` 与 `preflight` 命令的 `preflight.json` 都已落盘。`BLOCKED` 不允许只留在终端里。

## 按改动选择 case（`--changed`）

`--changed [<base-ref>]`（默认 `main`）用 `git diff --name-only <base>...HEAD` 取本分支的改动，只跑受影响的 case。`--dry-run` 只打印选中的 case 与理由，不构建 probe、不取 run lock、不碰桌面。

- 每个 `RegressionCase` 用显式 `areas` 字段声明覆盖领域；领域词表由 `AREAS` 固定。
- `PATH_AREA_RULES` 是手写的「仓库路径前缀 → 领域」表，按最长前缀匹配；没有文件名子串猜测。`crates/slat-platform-macos/src/window_snapshot.rs` 这类多领域共用模块会显式列出全部消费者领域。
- 未在表里出现的路径视为「领域不明」，映射到**全部**领域：漏跑比多跑危险，宁可多选。
- 明确非 runtime 的目录（`docs/`、`.scratch/`、`fixtures/`、`scripts/` 中未被单独列出的部分等）映射为空领域，不会选中任何 case。
- 选不中任何 case 时打印 `no regression cases cover the changed paths since <base>`，状态 `NO_CASES`，退出码 `2`（什么都没跑，不是 `PASS`）。
- `run --json` 的 `run_result.mode` 为 `changed`，manifest 的 `selection` 记录每个路径命中哪条前缀、哪些领域、以及每个 case 被选中的理由。

## Core Cases

### RM-ENV-001 — System environment and permissions

- Class：agent-safe
- Profile：macos-27、gui-session、accessibility
- Capability：System environment and permissions

- Method：`run --case RM-ENV-001` 或 preflight。
- Pass：probe 进程 Accessibility 已授权；Screen Recording 状态被如实记录；至少一块活动显示器；活动 Space 属于 managed Space 集合；manifest 记录 permissions、host 和 topology。Screen Recording 缺失不会让本 case 假失败，但会让 `RM-CAPTURE-001` 明确 blocked。

### RM-EVT-001 — AppKit event entry and pointer monitors

- Class：desktop-disruptive
- Profile：macos-27、gui-session、accessibility、skylight
- Capability：AppKit event entry and pointer monitors

- Method：运行单 case，等待 application activated/hidden/unhidden，并接收 global/local mouse down/up。断言 launch registration 前先确认 helper 的三个窗口都在当前活动 Space 中（`AXWindows` 只枚举活动 Space，ADR-0034）；不在时记录活动 Space 的类型与每个 helper 窗口的 Space 归属，并以 BLOCKED 结束。
- Pass：global 和 local monitor 均安装；global mouse-down 保留 Option；三类 lifecycle event 均出现。helper 窗口在活动 Space 时，launch registration 必须把三个已存在窗口补发为 appeared；窗口在别的 Space 时整体 BLOCKED 并附 Space 证据，不记 FAIL，也不记 PASS。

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

- Method：枚举 on-screen 窗口（WindowServer 记录直接证明 helper 的 owner pid、normal 层与 on-screen 身份），读取 helper frame/title/层序/约束，再读取 display visible frame、managed Space、active Space 和窗口 Space membership。title 与约束按 helper 的 `(pid, CGWindowID)` 走 live AX/SkyLight 读取（一次应用往返，不等待全量快照代次；本机一次全量 capture 为 1.1–1.9s，且 capture 期间任何窗口通知都会丢弃该代），只对有界重试 3×100ms；仍读不到时记录 `UNVERIFIED` 与缺失事实/原因，不把快照代次未发布当作 case 失败。
- Pass：helper 出现在枚举和层序中且 CG 记录的 owner pid 等于 helper pid；约束为 320x200 到 900x700；active Space 属于当前显示器且窗口归属一致；pointer location 为有限值。title 或约束读不到时，WindowServer/SkyLight 那一半仍然有效，但整体是 `UNVERIFIED`，不是 `PASS`；读到的 title 与 helper marker 不符则是 `FAIL`。

### RM-WRITE-001 — Geometry writes, readback, clamps, and three-state selection

- Class：desktop-disruptive
- Profile：macos-27、accessibility、skylight
- Capability：Geometry writes, readback, clamps, and three-state selection

- Method：向 helper 发出 Normal 和 Centered frame 的写入请求；每次请求后读取真实 frame，若与请求不符则再发一次（充当下一趟布局的重写），并在 2 秒内等待 frame 收敛；随后请求低于最小尺寸的 frame 并等待真实 frame 离开上一状态；再用真实 constraints 评估常规容器与低于旧阈值的小容器，二者都应选出 Snapshot Proxy。
- Pass：两条写入请求都已发出，且在请求或其后一次重写后落入 domain tolerance；低于最小尺寸的请求被系统夹到不小于最小值；写入不改变 container geometry；常规容器与小容器都被选中为 Snapshot Proxy（三态模型下不再有 Icon-Only）。写入本身不等待确认，因此这里判定的是「请求已发出」加「下一趟能观察到不符并重写」，不是同趟内收敛。
- Evidence boundary：frame timeline 的 retarget（动画中再按交换从当前视觉帧续飞、连按两次不跳回起点、三次连按不抖）属人工视觉验收，登记为 `待人工验收`；deterministic 覆盖在 `cargo test -p slat-daemon engine_host::tests::frame_animator`，不以测试冒充真机通过。逐帧动画的六条观感项同样只作人工验收，登记为 `待人工验收`：
  1. 交换/重排/最大化的时长与缓动统一（220ms、ease-out-cubic，不随 App 变）；
  2. 大窗口与慢 App 自动降帧的观感可接受（不卡顿、时长不延长）；
  3. 两窗交换的同步性（两窗同时起步、同时落位，不一个跟一个）；
  4. retarget 从当前视觉位置续飞（见上一条）；
  5. 打断（拖拽/切 Space/关窗）按最新目标落位、不回弹；
  6. `Instant` 协议的真实落位（placement 仍按 `size → position → size`；park 腿按 `position → size`，先移出可见区再改尺寸，Item #164），park/restore/替身落位不出现「position 写成功但没动」，还原已 park 的窗口时也不出现「窗口先可见地缩小并跑到左上角」。
  三类降级（写被拒、尺寸被 limits 钳制、视觉帧读不到）的停止与落位行为由 host 测试覆盖，
  真机上只需确认诊断 JSONL 有一条 `frame animation degraded` 且动画不卡死。

### RM-CAPTURE-001 — ScreenCaptureKit and stand-in lifecycle

- Class：desktop-disruptive
- Profile：macos-27、screen-recording、accessibility、skylight
- Capability：ScreenCaptureKit and stand-in lifecycle

- Method：抓取 helper 窗口，保存 PNG 到 evidence，呈现 production stand-in，读取 AppKit attributes（含徽标 frame、可见性、所解析的 owner pid 与层序）和 Space membership，然后连续 dismiss 两次。徽标图标属于被代理窗口的 owner application：先读 AX 快照，快照被窗口通知 invalidate 时回退到 WindowServer 的 `CGWindowID` owner 记录；每次 run 记录 `standin_icon_diag`（AX 结果、CG pid、解析 pid、`NSRunningApplication` 是否存在、bundle id、icon 是否存在）与 `standin_badge=... owner_pid:...`。
- Pass：截图非空且像素尺寸非零；stand-in 为 level 0、transient、非 managed、非 all-Spaces；替身在三态模型下呈现截图并叠加可见的应用徽标（居中、定比、不超过 48pt），徽标解析到了 owner pid 且该 owner application 提供了图标；第二次 dismiss 幂等；证据文件保留。若 `standin_icon_diag` 显示 `app_present:true icon_present:false`，是 helper 无图标而非解析失败，必须作为独立结论记录，不能改写成 PASS。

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

- Method：正常 fixture 只写 `keys = {}` 并故意省略 `loopHz`，启动临时 daemon 后读取结构化 `status.engineLoop`，验证 bundled/default 配置路径产生 `targetHz=60`。在空闲状态验证没有 Dirty Mark 时 `completedReconciles` 增量为 0；再用真实标题栏拖动和一个小型非标准辅助窗口模拟输入法候选窗生命周期，分别记录 cadence、frame metrics、`dirtyReasonCounts`、`completedReconciles` 与 CPU。最后用仅 debug build 可读、且显式设置 `loopHz=60` 的 `SLAT_SYSTEM_PROBE_ENGINE_LOOP_STALL_MS=40` 注入每 Loop 阻塞，验证 `actualHz` 下降、`overrunLoops` 增长、注入后的 `lastFrameMilliseconds` 与 daemon-lifetime `maxFrameMilliseconds` 增长，以及完成数不超过无补帧上限。
- Pass：默认配置路径产生 `targetHz=60`；`actualHz`、`completedLoops`、`overrunLoops`、`lastFrameMilliseconds`、`maxFrameMilliseconds`、`completedReconciles` 与 `dirtyReasonCounts` 均来自结构化 status；空闲 cadence 要么走 200ms 空闲兜底（约 5Hz，允许 3..=8Hz），要么仍处于未收敛的 60Hz target loop（允许 45..=75Hz），且 `completedReconciles` 增量为 0；真实拖动与非标准 IME 辅助窗口期间 Engine Loop 持续运行；这些正常阶段新增 `windowAppeared` 或 `windowVanished` 即 FAIL，重复 appeared/vanished loop 不得写成 PASS；40ms 注入产生可重复 overrun、低于 45Hz 的实际 cadence、至少 35ms 的注入后 last-frame，且没有 catch-up backlog。`maxFrameMilliseconds` 是 daemon 生命周期累计值，证据必须同时记录 before/after 与增长量；启动时已建立的 lifetime high-watermark 可以令 growth 为 0，此时不得把 lifetime max 冒充 scene-local max，场景级 stall 结论由 injected last-frame 与 overrun delta 支撑。所有 profile、CPU 基线、截图与原始输出进入 run evidence。release build 的 debug-only stall seam 行为为 `NOT OBSERVED`，不计作 PASS。
- Evidence boundary：自动 case 只证明 IME 相关窗口过滤的可执行边界；真实第三方中文输入法与候选窗的人眼/输入源行为仍需人工 observation，不能由 synthetic auxiliary fixture 冒充。

### RM-INPUT-001 — Global hotkeys and native input pass-through

- Class：desktop-disruptive
- Profile：macos-27、accessibility、input-monitoring
- Capability：Global hotkeys and native input pass-through

- Method：验证 exact hotkey 与 downstream event consumption；用 `SessionEventTap` 合成无修饰真实标题栏 mouse down/drag/up，验证普通窗口拖动保持原生且 Window Chain 顺序不变；拖动 helper 内容区域跨越窗口。Slot Drag 只允许从指针所在平铺 Slot 的 Slat 自有 handle 开始（把手跟随指针，不跟随焦点，见 ADR-0043 §2/§5），普通标题栏和内容拖动不得命中该入口。
- Pass：精确热键只派发一次并被消费，非精确组合仍下传；真实标题栏拖动不改变 Window Chain 顺序且不创建 Slot Drag target overlay；内容拖动不改变链、不显示 Slot Drag 目标，也不关闭布局闸门。

### RM-INPUT-002 — Slot Drag real-daemon swap and isolation

- Class：desktop-disruptive
- Profile：macos-27、accessibility、input-monitoring
- Capability：Slot Drag real-daemon swap and isolation
- Granularity：One temporary daemon fixture proves the two isolation directions together: a real handle-originated Slot Drag must swap and lay out exactly once, and a native drag that crosses another Slot must stay unowned. Splitting them would run two fixtures without proving the same daemon input path distinguishes the two gestures.

- Method：用三个 helper window 启动临时 production daemon，先 `layout profileSet` 写入非默认 Slot Profile 并等待链/profile 稳定；把指针移入源 Slot 让它的 36x10 Slot Drag Handle 显现，按住 handle 中心拖到另一个 Slot 中心松手；然后分别从原生标题栏与内容区域开始，拖过一个不同 Slot 后松手。逐项读取 `tree`、`status`、`profiles.json` 与 debug-only daemon 日志。
- Pass：Slot Drag 只交换源/目标 Slot 内容，其他 Window Chain 项、Slot Profile 与槽位几何不变；Focus 仍是被拖动的源 WindowID，daemon 继续保持响应；提交恰好产生一次 interactive layout，且其呈现只涉及源/目标两个窗口——默认动画开时表现为源窗口 write-through `written=1`、目标窗口过渡 `begins=1`，`layoutTransitionAnimation=false` 时表现为 `written=2`（instant 写）；探针从 daemon 加载的配置读取该开关并只接受与之对应的形状，不符即失败。松手后目标处没有残留 overlay。原生标题栏/内容拖动产生零 interactive layout、零 Slot Drag/Split Handle arm，链/profile/focus 不变。缺少 accessibility 或 input-monitoring 时为 `BLOCKED`，不得写成 `PASS`。
- Evidence boundary：本 case 用调试构建的 `probe pointer event` 与 `probe interactive layout` 诊断证明“未 arm”与“恰好一次布局”；替身过渡的平滑观感由 ticket 09 的真机项统一验收，本 case 不替代它，也不覆盖 Chrome 标签转移。

### RM-FOCUS-001 — Focus, focus backdrop, and floating layer

- Class：desktop-disruptive
- Profile：macos-27、accessibility、skylight
- Capability：Focus, focus backdrop, and floating layer

- Method：先把桌面切到规范 user Space 再启动 helper（见“前置桌面状态”）；按已知树执行方向焦点、AX activate/raise，呈现 focus bubble，再执行 floating raise、fallback、move、resize、clamp 与 tree/floating conversion。探针的本地 Engine 使用桌面实际可见的 Space，不能硬编码 SpaceId；backdrop 的 per-Space affinity 只在那个 Space 可见时 order-in。
- Pass：焦点窗口和 helper 层成员关系符合目标；bubble frame、level、collection behavior、radius、border 符合 presentation spec；AXRaise 被接受，focus fallback 选中存活浮窗，floating 操作 readback 一致；从不同起始 Space 运行得到同一结果。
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

- Method：用多个 helper window 启动临时 production daemon，先通过 `layout profileSet` 设置非默认 Slot Profile，再用 `layout insert` 建立非快照默认顺序的 Window Chain；等链/profile 收敛后通过 `tree` 与 `status` 记录顺序、profile 树比例和 Focus Owner。把其中一个 helper 移到错误 frame；单 tick convergence engine 会在下一 tick 自动把 tiled window 拉回目标，因此探针接受“live frame 被采样到离开目标”或“status 的 `windowMoved`/`windowResized` 计数增加”作为 drift 写入已生效，随后以请求前 `completedReconciles` 为基线发送真实 `reconcile` RPC；每次请求接受 `ran` 或 `retrying`，`retrying`（成员事实不可读）时在约 2s 的轮询预算内等待后续 engine loop reconcile 落地，并以 live frame 与目标 frame 一致作为收敛判定；显示器清单本身读不到时 Manual Reconcile 也返回 `retrying`，但那不是可重试的成员失败，按 Evidence boundary 记为 `BLOCKED`。随后发送第二次 `reconcile`，再复查 `tree`/`status`、reconcile 计数与 `retrying` 次数。
- Pass：两次 `reconcile` 都返回 `ran` 或 `retrying`；drift 写入后观察到离开目标的 live frame 或 `windowMoved`/`windowResized` 事实增量（允许自动收敛在请求前完成纠正）；每次请求后以请求前的 `completedReconciles` 为基线至少增加一次完成的对账（`retrying` 时在那之后约 2s 预算内等待后续 reconcile 完成），且 helper 的 live frame 收敛到 Window Chain 目标 frame（探针记录 `retrying` 次数与额外重试趟数）。前后 `tree.spaces` 与 `focusedWindowID` 一致，链顺序保持 `insert` 后的非默认顺序，tree 根 ratio 保持 `profileSet` 的非默认值，证明 Manual Reconcile 没有重建链、把 profile 重置为默认或清除 Focus。只要 live frame 没有到达目标 frame（无论 `completedReconciles` 增加多少），判定就是 FAIL，不得写成 PASS。
- Evidence boundary：缺少 accessibility/skylight 权限、没有可用的 ordinary Space、helper 无法归入同一个 Space 且无法修复、外部 Slat daemon 已占用全局热键或桌面、或前置 fixture 无法建立（设置非默认 profile/链顺序失败、drift 写入既未离开目标 frame 也未产生 WindowMoved/WindowResized 事实）时为 `BLOCKED`，不得写成 `PASS`；`retrying` 本身既不是 FAIL 也不是 BLOCKED。零写入重复对账与 instant from/to 仍由 deterministic EngineHost/domain 覆盖。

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

### RM-ANIM-001 — Persistent proxy swap flights and endpoint switches (ADR-0044, item #138b)

- Class：desktop-disruptive
- Profile：macos-27、accessibility、skylight、visual-observation
- Capability：Persistent stand-in (Snapshot Proxy) swap flights, endpoint identity switches, flight-aware present

- Method：把两个真实窗口 park 成常驻 Snapshot Proxy（unknown-min 或超 min 容器），keyboard swap（alt+shift+h/j/k/l 或 slat RPC swap）交换两个 Slot，再手动 reconcile 或调容器比例让一个容器恢复放得下；60Hz CGWindow bounds 采样 proxy NSWindow，保存帧序列与短录像。
- Pass：放不下支——两个 proxy 各播出一次 AppKit tween（bounds 序列单调趋向新 proxy rect、origin+size 同步插值、时长 ≈ layoutTransitionDurationMs），全程无 proxy 瞬移、无 cover 重现、无桌面裸露，真实窗口全程屏外不可见；放得下支——proxy 飞到容器 rect 后真实窗口两段式落位、cover 一步撤除，端点切换时 proxy 尺寸与真实窗口尺寸一致、无可见跳变；`layoutTransitionAnimation = false` 时同场景全部 instant（抽查）；retarget（动画中再 swap）朝最新目标无回弹。样本与判定写 `proxy-swap-frames.json`；缺 accessibility 或 visual-observation 时记 `BLOCKED`，不得写成 `PASS`。
- Evidence boundary：飞行路由与落地编排由 `cargo test -p slat-daemon engine_host::tests::transition_9` 与 `cargo test -p slat-platform-api legacy::native_anim::persistent_tests` 确定性覆盖；本 case 只验证真实 AppKit tween 的观感与端点无跳变，不以 deterministic 测试冒充真机通过。
- Cleanup：恢复 fixture 窗口、Space 与 daemon 状态，并执行 cleanup check。

### RM-SPACE-001 — Real Space switch and restore

- Class：desktop-disruptive
- Profile：macos-27、accessibility、multi-space、skylight
- Capability：Real Space switch and restore

- Method：切换到一个不同的 managed Space，读回 current/active Space，再切回原 Space。
- Pass：目标 Space 成为 current 与 active；原 Space 恢复。单 Space profile 是 `BLOCKED`。

### RM-SPACE-003 — Space animation modes and intermediate frames

- Class：desktop-disruptive
- Profile：macos-27、accessibility、multi-space、skylight
- Capability：Space animation modes and intermediate frames
- Granularity：All modes and durations share one fixture and one observable transition: the menu-bar frame series, readback and composite verdict must be read together to tell a system transition, a stretched swipe and an instant switch apart; separate daemons per scenario would not prove the same configured-mode boundary.
- Spec basis：`.scratch/space-switch-animation/issues/04-real-machine-three-mode-evidence.md` 与 `.scratch/space-switch-animation/prototype.md`（采样方法、基线与判定边界）；ADR-0033 的两条读回判据。

- Method：每个场景用临时目录里的独立配置与 socket 启一个临时 daemon（`CFFIXED_USER_HOME` 指向 probe 自建目录，不读写用户配置），记 `slat config effective`；采样线程每 ~16 ms 读 layer=24 的 `Window Server` 菜单栏 x、当前 Space id64 与菜单栏 Space 归属；通过 `SystemDesktop::switch_space` 传模式与时长切到另一个 managed Space，覆盖 `system`（默认不写配置）、`stretch` T=120/250/400（正负 delta）、`stretch` T=250/delta=2 三次重复、`instant`。
- Pass：所有场景的 production outcome 为 `Switched`，current/active 都到达目标，落地后无双菜单栏；`system` 与 `stretch` 有连续中间帧，`instant` 没有；`slat config effective` 与观测模式/时长一致；三个 delta=2 重复场景落地耗时不按 delta 翻倍。场景矩阵与原始帧写入 `space-animation-frames.json`；distinctX/帧数/跨度是观测基线，不作为新判据。
- Evidence boundary：显式 `system` 改键场景、自然滚动关闭机器上的 stretch 方向、`1000ms` 时长上界未测，保持 `待人工验收`；只有一个普通 Space、无 Accessibility、Socket 外部 daemon 占用或 Space 清单不可读时为 `BLOCKED`，不以帧数冒充通过。

- Cleanup：通过 Local IPC 退出每个临时 daemon，恢复起跑 Space，确认无 helper/socket 残留。

### RM-SPACE-002 — Window Chain Space move and restore

- Class：desktop-disruptive
- Profile：macos-27、accessibility、multi-space、skylight
- Capability：Window Chain Space move and restore
- Granularity：Move and restore are two phases of the same reversible capability; the restore phase proves ownership without introducing a second user-visible command or independently actionable behavior.
- Spec basis：`.scratch/chain-layout/spec.md` 的“跨 Space / 显示器移动继续以 Window Chain 工作”要求移动后目标链接纳窗口、源链后继接管焦点，并使用同一命令恢复；恢复阶段证明本次 case 未遗留用户可见副作用。

- Method：让真实 daemon 管理一条两窗口 Window Chain 和一个非空目标 Space，聚焦链首窗口后发送一次默认 `follow=false` 的 `moveContainerToSpace`；读回窗口 membership、源/目标链内容和 daemon 当前 Space，再切到目标 Space 把该窗口移回并切回源 Space。
- Pass：链首窗口进入目标 Space 且从源 Space 移除，源链只剩后继并获得焦点，目标保留既有窗口并接纳移动窗口；daemon 默认仍停留源 Space。恢复后两个窗口都回到源 Known Space，目标恢复原成员，最终只观察到一次 forward 与一次 restore 的 `moveContainerToSpace` 请求。单 Space 或 bridge 不可用时是 `BLOCKED`，不是 `PASS`。

### RM-RULES-001 — Window rules place a new window into a Space and slot

- Class：desktop-disruptive
- Profile：macos-27、accessibility、gui-session、multi-space
- Capability：Window rules place a new window into a Space and slot
- Granularity：Success and failure share one rule configuration, daemon and helper fixture; the failure phase is the same target-resolution path with an out-of-range ordinal, so a second daemon startup would duplicate the fixture without proving an independent capability.
- Spec basis：`.scratch/window-rules/spec.md` 的「动作」「动作的应用路径」「失败、重试与降级」要求规则把新窗口落到指定 Space/Slot、读回后才提交、失败时窗口留在原地并留下可读诊断；`space.index` 复用多屏的 Owner Display 推导。

- Method：写一份临时 `config.toml`（`[windowRules] rules = [...]`，TOML inline table），两条规则都按窗口标题匹配：一条 `space = { index = N }, slot = 1`（N 是活动显示器上第一个非当前 user Space 的序号），另一条 `space = { index = 99 }`。用临时 daemon 管理 helper pid（启动后才创建窗口也能纳管），在 daemon 跑完 baseline reconcile 后让 helper 先创建成功窗口、再创建失败窗口；轮询 `dump`/`status` 读 `ruleApplication`、`spaceId`、`slot` 与 `ruleDetail`，并用 `spaces_of_window` 读真实窗口的 live Space 归属和活动 Space。
- Pass：成功窗口最终 `ruleApplication=applied`、`spaceId` 为目标 Space、`slot=0`（1-based slot 1），真实 live membership 只含目标 Space；`follow` 默认 false，活动 Space 不变。失败窗口 `ruleApplication=failed`、`ruleDetail` 含 `out of range`，且真实 live membership 仍含源 Space、不含目标 Space。显示器没有第二个 user Space 时是 `BLOCKED`，不是 `PASS`。
- Evidence boundary：缺少 accessibility、没有至少两个 managed Space、helper 窗口无法创建、外部 daemon 占用 socket/全局热键、或 `dump` 始终读不到窗口时为 `BLOCKED`/`UNVERIFIED`；不得把规则 daemon 的 deterministic 测试当作本 case 的 `PASS`。

### RM-RULES-002 — Window rules ignore a real window

- Class：desktop-disruptive
- Profile：macos-27、accessibility、gui-session
- Capability：Window rules ignore a real window

- Method：写一份临时 `config.toml`：`keys = []`，`[windowRules]` 下规则的 `match` / `action` 写成 inline table，用 `bundleId = "com.example.slat.system.probe"` 与窗口标题匹配并执行 `ignore = true`。用临时 daemon 管理 helper pid，在 baseline reconcile 之后创建一个带该标题的真实 helper 窗口；从 daemon 日志读到 applied 的 ignore 裁决，并轮询 `dump` 确认该窗口从未成为受管行，同时用 live facts 证明窗口仍然存在。
- Pass：daemon 记录该窗口的 `action=ignore`、`result=applied` 裁决；窗口在轮询期间从未出现在 `dump` 的受管窗口里；窗口的 live facts 仍可读（没有消失）。bundle id 读取失败会让规则 unresolved、裁决不出现，从而判为 FAIL。
- Evidence boundary：缺少 accessibility、helper 无法创建窗口、外部 daemon 占用 socket/热键、或 live facts 始终读不到时为 `BLOCKED`/`UNVERIFIED`；不得把 deterministic 测试当作本 case 的 `PASS`。

### RM-RULES-003 — Invalid window rules fall back to the whole default config

- Class：agent-safe
- Profile：macos-27
- Capability：Invalid window rules fall back to the whole default config

- Method：写一份临时 TOML，含一条合法 `ignore` 规则、非默认 `loopHz = 30`，以及第二条带未知字段（`match.typo`）的非法规则；用独立的 socket、daemon 日志与 profile 路径启动临时 daemon，读取 `status` 的 `engineLoop.targetHz` 与启动诊断。
- Pass：daemon 启动并回答 `status`；`targetHz` 是默认 60，证明同一份文档里的 `loopHz=30` 没有生效，合法规则也随整份文档一起被丢弃；启动输出含可读 config error，点名非法字段并说明改用 bundled defaults。daemon 无法启动或 `targetHz=30` 是 `FAIL`。
- Evidence boundary：本 case 不需要真机窗口，也不证明规则开启后的匹配行为；缺少 daemon 二进制时为 `FAIL`，不是 `PASS`。
- Cleanup：通过 Local IPC 退出临时 daemon，删除临时 socket、配置、日志与 profile 文件。

### RM-RULES-004 — Window rules undo returns a rule-moved window

- Class：desktop-disruptive
- Profile：macos-27、accessibility、gui-session、active_multi_space、window_space_write
- Capability：Window rules undo returns a rule-moved window

- Method：写一份临时 `config.toml`（`[windowRules]`），规则按窗口标题匹配，把 helper 窗口以 `space = { index = N }, slot = 1` 移到活动显示器上第一个非当前 user Space（N 是该显示器自己的序号）。用临时 daemon 管理 helper pid，在 baseline reconcile 之后创建窗口，轮询 `dump` 直到 `ruleApplication=applied` 且 `spaceId` 是目标 Space；随后发送 `rulesUndo { windowId }`，用 `spaces_of_window` 读真实窗口的 live Space 归属，并检查 `dump` 行的 `space_id`、`rule` 与 `ruleApplication`，以及活动 Space。
- Pass：规则先把窗口移到目标 Space；`rulesUndo` 返回 `outcome=moved`、`target_space` 等于源可见 Space、`clearedDecision=true`；窗口 live membership 只含源 Space（不含目标 Space），dump 行回到源 Space 且 `ruleApplication=undone`、不再带 `rule`，活动 Space 未改变。显示器没有第二个 user Space 时是 `BLOCKED`，不是 `PASS`。
- Evidence boundary：缺少 accessibility、没有至少两个 managed Space、helper 窗口无法创建、外部 daemon 占用 socket/热键、或 `dump` 始终读不到窗口时为 `BLOCKED`/`UNVERIFIED`；不得把 deterministic 测试当作本 case 的 `PASS`。
- Cleanup：通过 Local IPC 退出临时 daemon，删除临时 socket 与配置，结束 helper app 并执行 probe cleanup。

### RM-RULES-005 — Window rules adopt existing windows and defer unwritable ones

- Class：desktop-disruptive
- Profile：macos-27、accessibility、gui-session、active_multi_space、window_space_write
- Capability：Window rules adopt existing windows and defer unwritable ones
- Granularity：All three startup windows share one adoption pass and one daemon: adoption, the off-Space boundary and the deferred retry are phases of the same Decision lifecycle, so a second daemon startup would duplicate the fixture without proving an independent capability.
- Spec basis：`.scratch/window-rules/spec.md` 的「时机与 Decision 生命周期」「失败、重试与降级」与 ADR-0034 要求 `adoptExisting` 只收编启动时可见的窗口、非显示 Space 的窗口没有 current AX 事实因而不得收编、全屏/最小化/隐藏窗口只匹配并在恢复可写后重试，规则永不退出全屏或唤醒窗口。

- Method：写一份临时 `config.toml`，`[windowRules] adoptExisting = true`，三条按窗口标题匹配的 `space` 规则。在临时 daemon 启动**之前**让 helper 创建三个窗口：一个保持可见、一个由 helper 最小化、一个由 probe 用真实 Space move 送到另一个 user Space；随后用临时 daemon 管理 helper pid 并等 baseline reconcile。轮询 `dump` 读可见窗口的 `ruleApplication`、`spaceId`、`rule_source` 与 live membership；用 `rulesExplain` 读非显示 Space 窗口与最小化窗口的 decision、`source` 与 note；最后由 helper 恢复最小化窗口，等规则落地一次。
- Pass：可见的启动窗口被移到目标 Space，`ruleSource=startup`，live membership 只含目标 Space。非显示 Space 的窗口保持 `notAdopted`、`source=startup`，note 含 ADR-0034 原因，真实 live membership 不变，稍后复查仍是 `notAdopted`。最小化窗口 `deferred`、detail 含 `not writable`、`source=startup`，在 probe 恢复它之前一直保持最小化（daemon 不唤醒）；恢复后只派发一次并落到目标 Space。显示器没有第二个 user Space、helper 无法创建窗口或无法最小化时是 `BLOCKED`，不是 `PASS`。
- Evidence boundary：本 case 用最小化窗口证明不可写延迟与恢复；全屏与隐藏窗口的同样语义由 deterministic daemon 测试证明，不得把 deterministic 测试当作本 case 的 `PASS`。
- Cleanup：通过 Local IPC 退出临时 daemon，删除临时 socket 与配置，结束 helper app 并执行 probe cleanup。

### RM-RULES-006 — Window rules stay disabled across a restart

- Class：desktop-disruptive
- Profile：macos-27、accessibility、gui-session、active_multi_space、window_space_write
- Capability：Window rules stay disabled across a restart

- Method：写一份临时 `config.toml`，`[windowRules] enabled = false`，并保留两条按标题匹配的 `ignore` 规则。启动一个临时 daemon 并在 baseline reconcile 之后创建第一个 helper 窗口；轮询 `dump` 确认它成为受管行，再检查 daemon 日志没有该窗口的规则裁决。随后通过 Local IPC 退出 daemon，用同一份配置重启一个新 daemon，创建第二个 helper 窗口并重复同样的检查。
- Pass：两次运行中，新窗口都成为受管 `dump` 行（若 `ignore` 规则生效则会消失），且各自的 daemon 日志没有对应窗口的规则裁决；真实窗口仍然存在。缺少 accessibility、helper 无法创建窗口、或外部 daemon 占用 socket/热键时为 `BLOCKED`/`UNVERIFIED`，不是 `PASS`。
- Evidence boundary：本 case 只证明开关关闭时新窗口不经过规则；规则开启后的行为由 `RM-RULES-002` 与 deterministic 测试证明。不得把 deterministic 测试当作本 case 的 `PASS`。
- Cleanup：通过 Local IPC 退出两个临时 daemon，删除临时 socket 与配置，结束 helper app 并执行 probe cleanup。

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
- Granularity：Direction and exact DisplayID are two selectors for the same tiled target/follow/restore capability and share one Window Chain fixture.
- Spec basis：`.scratch/floating-move/spec.md` 规定 `moveContainerToDisplay` 的方向与精确 DisplayID 选择器只迁移平铺容器。

- Method：用两个 helper 建立真实平铺 Window Chain 并聚焦首个 helper。目标方向从实时显示器矩形解析，`follow=true` 迁移后读回 AX focus、目标 Space 的独占 membership、daemon `focusedWindowID`、目标 Window Chain 与源 Space 恢复；随后用反向方向恢复。方向路径完成后，再用精确 `DisplayID` 重复目标与恢复。
- Pass：方向和 exact ID 的平铺 target/restore 命令均返回 `moved`；helper 进入目标显示器当前 Space 的目标 Window Chain，并恢复到源 Window Chain 与源 Space；每次 follow 后实际 AX focus、独占 membership 与 daemon `focusedWindowID` 一致。缺少第二块显示器或所需普通 Space 时是 `BLOCKED`，不是 `PASS`。
- Execution boundary：本 case 是自动 `desktop-disruptive` probe，允许切换 Space、抢焦点和写测试窗口；它不证明物理热插拔、Mission Control 中的人眼可见性或真实硬件输入。
- Geometry boundary：平铺目标 frame 由真实 Window Chain 布局决定；本 case 验证链归属与恢复，不把 AX 取整容差冒充浮窗相对 geometry。

### RM-DISPLAY-004 — Floating display move rejection

- Class：desktop-disruptive
- Profile：macos-27、accessibility、multi-display、multi-space、skylight
- Capability：Floating display move rejection
- Granularity：Directional and exact-DisplayID rejection share one Floating Focus fixture because they are selectors for the same command and both must return the same outcome without side effects.
- Spec basis：`.scratch/floating-move/spec.md` 规定 Floating Focus 下方向与精确 DisplayID 两条 `moveContainerToDisplay` 路径均返回 `requiresTilingContainer`，且 Space membership、frame、Focus Owner、Window Chain、Slot Profile 与 follow 状态不变。

- Method：启动真实 daemon 和两个 Window Chain helper，聚焦首个后把它切到 Floating Layer，另一个保留在 Window Chain。记录 frame、Space membership、AX focus、daemon `focusedWindowID`、tree/Focus Owner、display current Space 与 follow-visible 状态；分别发送方向与精确 `DisplayID` 的 `follow=true` 请求并逐项读回。
- Pass：两条请求都返回 `requiresTilingContainer`；frame、Space membership、AX focus、daemon `focusedWindowID`、Focus Owner、Window Chain 与 display current Space/follow-visible 状态均不变。内部 `focus_display_id` 与 Slot Profile 零变化由确定性 EngineHost 测试覆盖；缺少所需环境时是 `BLOCKED`，不是 `PASS`。
- Execution boundary：被拒绝的两条 `moveContainerToDisplay` 请求本身不写窗口或切换 Space；case teardown 会恢复 helper 的源 Space/frame。它不验证浮窗跨显示器相对 geometry，只证明拒绝语义与请求前后的可观察零副作用。

## Conditional Cases

### RM-PROFILE-001 — Split Handle profile edit, reset, undo, and restart persistence

- Class：desktop-disruptive
- Profile：macos-27、accessibility、input-monitoring
- Capability：Split Handle profile edit, reset, undo, and restart persistence
- Granularity：Handle editing, minimum-frame non-writeback, ratio validation, reset/undo invalidation, and restart persistence are ordered phases of one Slot Profile lifecycle using the same temporary daemon/window fixture; each phase sets up the profile fact consumed by the next, so splitting them would not independently prove the profile remains authoritative end to end.
- Spec basis：`.scratch/chain-layout/issues/04-profile-handle-reset-undo.md` 明确要求 domain、EngineHost、CLI contract 与真实 Split Handle probe 在同一切片中覆盖全链缩放、最小尺寸裁剪、非法比例、reset/undo 生命周期与重启持久化。

- Method：通过真实 daemon 连续拖动横向与纵向 Split Handle，读取 Profile Store 与树比例；再拖横向 handle 到可见区边界，使受限窗口达到 AX 最小宽度并确认 profile 不回写；提交越界 ratio 验证零副作用；执行 reset、undoReset、再次 reset 后 profile set，验证快照替换与失效规则；最后重启同一临时 daemon，验证 profile 恢复且内存 undo 快照不恢复。
- Pass：两个 handle 方向都改变 Slot Profile，第二次拖动仍在既有延迟边界内；最小尺寸下实际 frame 满足 AX 最小宽度，而存储 profile 保持 handle 编辑值；非法 ratio 不改变内存、持久化或布局；reset 将当前 Space 的完整 profile 填为默认，undoReset 只恢复一次完整快照，成功 profile set 后旧快照返回 `noResetSnapshot`；重启后 profile 恢复且 undoReset 仍返回 `noResetSnapshot`。
- Evidence boundary：最小尺寸导致的窗口三态/实际 frame 约束仍由 `RM-WRITE-001` 验证；本 case 只证明 profile 不接收该 frame 约束写回，不把 deterministic frame 测试冒充真机通过。

### RM-APP-001 — Representative real-application lifecycle

- Class：desktop-disruptive
- Profile：macos-27、textedit、chrome-or-electron
- Capability：Representative real-application lifecycle

- Method：对隐藏、恢复、最小化、恢复、红点关闭、完全退出和跨 Space 移动逐项记录前后 `slat status` 与 AX facts。
- Status：当前 `UNVERIFIED`；尚无通用工具时不得手填 `PASS`。

### RM-RESCUE-001 — Orphan Rescue and write-refusal recovery

- Class：desktop-disruptive
- Profile：macos-27、accessibility、fault-fixture
- Capability：Orphan Rescue and write-refusal recovery

- Method：构造屏外 orphan，运行 rescue；再用 Slat 自己 parked 的 helper 重复。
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

### RM-VISUAL-003 — Slot Drag source, target, hover, and cancellation feedback

- Class：human-required
- Profile：macos-27、accessibility、input-monitoring、screen-recording、visual-observation
- Capability：Slot Drag source, target, hover, and cancellation feedback

- Method：Agent `prepare` 一个包含聚焦平铺 Slot、至少两个同 Space 有效目标与一个 Floating 窗口的 fixture；人类从 Slot Drag Handle 拖过有效目标、空白/无效区域与 Floating 窗口，再无效松手；保存截图或短录像后由 Agent `verify`。
- Pass：Handle、源 Slot 高亮、所有有效目标的非遮挡轮廓与更强 hover active 状态清晰可见且不遮住槽位内容；Floating/无效区域不显示可投放状态；无效松手清除全部轮廓、恢复普通 cursor，Window Chain、Slot Profile、focus 与槽位几何均不改变。缺少 `visual-observation` 或 input-monitoring 时记录 `BLOCKED`，不得写成 `PASS`。
- Cleanup：移开 pointer，恢复 fixture 窗口、Space 与 daemon 状态，并执行 cleanup check。

### RM-VISUAL-004 — Chrome tab transfer stays native without Slot Drag feedback

- Class：human-required
- Profile：macos-27、chrome、visual-observation
- Capability：Chrome tab transfer stays native without Slot Drag feedback

- Method：Agent `prepare` 至少两个平铺 Slot，并在两个 Chrome window 中打开可转移的标签页；人类把一个 Chrome 标签拖出并放入另一个 Chrome window，过程中经过另一个 Slat Slot；保存截图或短录像后由 Agent `verify`。
- Pass：Chrome 标签按原生 detach/merge 语义完成转移；全程不出现 Slat Slot Drag Handle、源 Slot 高亮、目标轮廓、hover active、ClosedHand cursor 或旧 Drop Zone 外框；松手后无残留反馈，Window Chain、Slot Profile 与 focus 不变。缺少 `chrome` 或 `visual-observation` 时记录 `BLOCKED`，不得写成 `PASS`。
- Cleanup：恢复 Chrome window 与标签页，恢复 fixture 窗口、Space 与 daemon 状态，并执行 cleanup check。

### RM-VISUAL-005 — Toast scenes, replacement, and click pass-through

- Class：human-required
- Profile：macos-27、multi-space、stage_manager、physical-input、visual-observation
- Capability：Toast scenes, replacement, and click pass-through
- Granularity：The six Toast scenes, the latest-wins replacement, the click pass-through and the post-fade empty Overlay are ordered triggers of one transient-hint capability on the same temporary daemon and two-Space fixture; each scene is the same funnel with a different fact, so splitting them would repeat the fixture without isolating any independent setup or recovery.

- Method：Agent `prepare` 一个临时 daemon：两个 user Space，每个 Space 一条两窗口 Window Chain，`toast` 用默认配置；人类依次切换一次 Space、开关 Monocle、关再开平铺、在 System Settings 打开 Stage Manager 触发暂停、循环一次比例预设、把焦点窗口切到 Floating 后再切回；随后快速连按两次 `slat` 快捷键切 Space 制造连替，再用系统原生快捷键或三指手势向另一个 Space 切一次；打开 Mission Control / Exposé 看 Toast 是否自动隐藏；让一个 App 进入原生全屏后切到该全屏 Space；最后在 Toast 停留期间点击它盖住的那个窗口的可见内容。全程保存截图或短录像，Agent 再 `verify`。
- Pass：Space 场景显示的位置/长度是当前 Space 在其所属显示器 Space 条中的位置与长度并与真实落地 Space 一致，Space 条只有一项时不出 `1 / 1`；`MONOCLE ON` / `MONOCLE OFF`、`TILING ON` / `TILING OFF`、`TILING PAUSED` 下带 `Stage Manager` 副行、当前 share（如 `0.5`）、`FLOATING` / `TILING` 逐条与本条动作相符；每条大约停留 0.8s 后在 300ms 内淡出并自删，落点是**目标显示器的独立常驻跨 Space Toast 窗口**顶部居中（`visibleFrame` 顶部、字号随屏高成比例），不在该 Space 的 Interaction Overlay 上；用 `slat` 快捷键切 Space 时系统过渡动画期间就能看到 `3 / 4`，连按只显示最后一条、不排队、不叠字，系统落地到同一目标后不重复弹；系统原生切 Space 时通知一到达即见，不被 AX 快照重采或布局重排拖慢；Mission Control / Exposé 下 Toast 自动隐没、不被摊开成普通窗口，也不出现在窗口循环列表里；原生全屏 App 的 Space 上 Toast 仍出现在全屏内容上方（`FullScreenAuxiliary`）；Toast 可见期间点击落到它下面的真实窗口，焦点与窗口状态不变（整窗无条件穿透）；被拒绝或失败的操作不产生 Toast。切窗与 Monocle 开关相邻发生时应同时看到**焦点环**与 Toast：两者互不覆盖（环仍在焦点窗口外缘、Toast 仍在顶部居中），且任一都不会因为另一条在途而被吞掉；Toast 淡出完毕后 Interaction Overlay 仍为零可见图层、零输入形状；缺少 `multi-space`、`stage_manager` 或 `visual-observation` 时记录 `BLOCKED`，不得写成 `PASS`。
- Evidence boundary：`ToastWindowFacts`（四个 collection behavior 位、`ignores_mouse_events`、`active_toast_count`、`frame`）与「Toast 不再进 `OverlayPanelFacts`」由确定性测试覆盖，本 case 只判人的观感与点击落点；切 Space 过渡中即见、原生全屏 App 上方可见、Mission Control 自动隐藏与跨屏 latest-wins 这四项是真机专属结论，登记为 `待人工验收`；暂停分支需要人类在 System Settings 开关 Stage Manager，Agent 不能代填。
- Cleanup：关闭 Stage Manager 并恢复 System Settings 原状态，把两个 Space 恢复到起跑前的落点与聚焦，通过 Local IPC 退出临时 daemon，并执行 cleanup check。

### RM-VISUAL-006 — Toast lands on the target display

- Class：human-required
- Profile：macos-27、multi-display、physical-input、visual-observation
- Capability：Toast lands on the target display

- Method：Agent `prepare` 一个临时 daemon：两块显示器各显示一个不同 Space；人类用 `slat` 的显示器聚焦命令与一次容器显示迁移，分别在两块屏之间来回切；再让 Agent 在两块屏各自的 Space 上用 `slat` 快捷键切一次 Space、用系统原生快捷键或手势再切一次，最后拔掉副屏再触发一次显示器聚焦；人类观察 Toast 出现的位置。保存截图或短录像，Agent 再 `verify`。
- Pass：显示器聚焦与容器显示迁移的 Toast 显示目标显示器的名字，并且出现在**目标显示器的独立常驻跨 Space Toast 窗口**顶部居中，不在源屏，也不在所属 Space 的 Interaction Overlay 上；Space 切换的 Toast 出现在新 Space 的 owner display 上；跨屏连续触发时前一块屏仍在途的 Toast 立即消失，任一时刻两块屏合起来至多一条最新提示；Toast 可见期间在两块屏上点击都穿透到真实窗口；把副屏拔掉后显示器场景不再产生 Toast（单显示器不发），已移除显示器上的在途 Toast 立即消失、它的常驻窗口被退休（`order_out`），其余显示器的常驻窗口继续驻留；缺少 `multi-display` 或 `visual-observation` 时记录 `BLOCKED`，不得写成 `PASS`。
- Evidence boundary：Toast 的锚定显示器由领域侧事件目标决定，确定性测试只能证明锚点是目标 display 且跨屏 latest-wins 会撤掉其他屏的在途条目；实际落在哪块物理屏、跨屏是否错位、拔掉副屏后的观感必须由人眼确认，登记为 `待人工验收`。
- Cleanup：把两块显示器恢复到原有 Space 与焦点顺序，通过 Local IPC 退出临时 daemon，并执行 cleanup check。

### RM-VISUAL-007 — Monocle handover and focus-follow visuals

- Class：human-required
- Profile：macos-27、accessibility、multi-space、visual-observation
- Capability：Monocle handover and focus-follow visuals

- Method：Agent `prepare` 一个临时 daemon：当前 Space 一条三窗口 Window Chain，旁边另一个 Space 保持平铺；人类用现有最大化快捷键开启 Monocle，然后在平铺窗口之间切换焦点、把焦点切到一个 Floating 窗口与一个非受管窗口、打开一个 sheet 或保存对话框、把焦点窗口关掉、切到另一个 Space 再切回，最后再按一次快捷键关闭。保存截图或短录像，Agent 再 `verify`。
- Pass：开启后当前 Space 只显示焦点窗口（铺满 `visibleFrame`，菜单栏与 Dock 保留），切换焦点时旧窗口退回、新窗口放大，其余窗口停在原位不闪现；焦点落到 Floating 或非受管窗口时先还原普通布局、不放大；sheet 或对话框抢焦点时布局不抖动、Monocle 不退出；每个 Space 各自独立；目标窗口被关掉后自动换到新的焦点窗口或回到普通布局；再按一次快捷键后全部还原、没有窗口停在放大位置上。缺少 `multi-space` 或 `visual-observation` 时记录 `BLOCKED`，不得写成 `PASS`。
- Evidence boundary：Monocle 的目标求值、交接写入集合与退出路径由确定性测试覆盖；交接时的视觉连续性（旧窗口退回、其余窗口不闪现）与 sheet 抢焦点时的稳定性只能人眼判定，Agent 不得据 status 字段记为 `PASS`。
- Cleanup：关闭 Monocle，恢复 fixture 窗口的 tile 布局与 Space，通过 Local IPC 退出临时 daemon，并执行 cleanup check。

### RM-UNDERLAY-FOCUS-001 — Resident Underlay focus border

- Class：human-required
- Profile：macos-27、accessibility、multi-space、visual-observation
- Capability：Resident Underlay focus border
- 状态：待人工验收

- Method：Agent `prepare` 一个临时 daemon：当前 Space 一条两窗口 Window Chain、一个 Floating 窗口与一个非受管窗口；人类在平铺窗口间切换焦点、切到浮窗与非受管窗、打开最大化再退出、拖动窗口进入 Slot Drag、切到另一个 Space 再切回。保存截图或短录像，Agent 再 `verify`。
- Pass：仅实时聚焦的受管平铺窗口背后出现 2pt 柔和亮白细边和极淡底托、无发光，且与最大化 4pt 强调色粗发光边清晰区分；同 Space 内切换焦点时同一图层平滑滑移/缩放到新窗口，首次出现与跨 Space 切换直接就位不从 `(0,0)` 飞入；切到浮窗、非受管窗或无焦点时边框立即隐藏；最大化或拖放进行中自动让位；旧 `focusRing` 配置只产生未知键警告并照常加载。缺少 `multi-space` 或 `visual-observation` 时记录 `BLOCKED`，不得写成 `PASS`。
- Evidence boundary：确定性测试只能证明 `Focused` token、优先级、实时焦点门控与 `BackdropSurfaceKey::Focused` 单例复用/动画分支，实际观感与平滑动效必须人眼确认，登记为 `待人工验收`。
- Cleanup：关闭临时 fixture、还原 Space 与窗口布局，通过 Local IPC 退出临时 daemon，并执行 cleanup check。

### RM-STAGE-001 — Stage Manager global pause and recovery

- Class：human-required
- Profile：macos-27、accessibility、screen-recording、stage_manager、system-settings
- Capability：Stage Manager global pause and recovery

- Method：Agent `prepare` 临时 daemon，并设置非默认 Window Chain、Slot Profile 与 focus；人类在 System Settings 开启 Stage Manager，Agent 记录 status、菜单、tree、reconcile 计数与写入活动；切换舞台窗口后，人类关闭 Stage Manager，Agent 验证一次恢复 reconcile 与链/profile/focus 保留，并保存截图或短录像。
- Pass：暂停时 `tilingEnabled=true`、`effectiveTilingEnabled=false`、`pauseReason=stageManager`，布局命令明确拒绝；替身、Split Handle、拖拽反馈与焦点气泡不可见且无窗口写入；关闭后用户 tiling 仍开启时恰好触发一次 reconcile，Window Chain、Slot Profile 与 focus 保留；菜单栏和菜单面板恢复。profile 不可用时记录 `BLOCKED`，不得写成 `PASS`。
- Granularity：Stage Manager on, paused command/write suppression, visual hiding, off, and the single recovery reconcile are ordered phases of one system-mode transition on the same daemon chain/profile fixture; splitting them would not prove the preserved state or the exactly-once resume behavior.
- Cleanup：恢复 Stage Manager 与 System Settings 原状态，通过 Local IPC 退出临时 daemon，并执行 cleanup check。

### RM-FULLSCREEN-001 — Native fullscreen commands and Alt+Shift+Enter

- Class：human-required
- Profile：macos-27、accessibility、multi-space、physical-input、visual-observation
- Capability：Native fullscreen commands and Alt+Shift+Enter
- Granularity：Enter, exit, toggle, the default chord, and the fullscreen-Space escape path are ordered phases of one system-window capability on the same fixture; splitting them would not prove the same chord enters and leaves a fullscreen Space.
- Spec basis：`.scratch/native-fullscreen/spec.md` §3.1–§3.4。

- Method：Agent `prepare` 一个临时 daemon，配置默认快捷键，准备普通平铺窗、替身/停车窗、浮窗与一个已全屏窗；人类依次对平铺窗执行 `slat action fullscreen enter`、`exit`、`toggle`，再按 `Alt+Shift+Enter` 验证默认切换，分别对替身窗、浮窗与已全屏窗触发进入与退出，在平铺关闭与 Stage Manager 暂停态下按 `Alt+Shift+Enter` 进入并退出全屏 Space，最后对无焦点状态触发一次并观察按键透传；保存截图或短录像，Agent 再 `verify`。
- Pass：`enterFullscreen` 让当前系统焦点窗进入独立 FullscreenApp Space，`exitFullscreen` 退出，`toggleFullscreen` 按实时全屏状态切换；替身/停车窗先 reveal 再进入；已全屏进入返回 `alreadyFullscreen`，未全屏退出返回 `notFullscreen`，无焦点返回 `noFocusedWindow` 且无副作用，不支持全屏返回 `unsupported`；平铺关闭与 Stage Manager 暂停态下命令与 `Alt+Shift+Enter` 均放行并在全屏 Space 内可退出；Monocle 标志不被清除且原生全屏 Space 不进入平铺树、不画焦点环。该项登记为 `待人工验收`，缺少 `multi-space`、`physical-input` 或 `visual-observation` 时记录 `BLOCKED`，不得写成 `PASS`。
- Evidence boundary：六个 outcome、写回退与 reveal-first 由确定性测试覆盖；真实 AX 全屏过渡、全屏 Space 上的按键消费与替身视觉只能由真机/人眼确认，保持 `待人工验收` 且不勾选。
- Cleanup：退出全屏并恢复所有 fixture 窗口、Space 与 daemon 状态，通过 Local IPC 退出临时 daemon，并执行 cleanup check。

### RM-CLOSE-QUIT-001 — Close window and quit application (alt+w / alt+q)

- Class：human-required
- Profile：macos-27、accessibility、physical-input、visual-observation
- Capability：Close window and quit application (alt+w / alt+q)
- Granularity：Closing tiled, stand-in, and fullscreen windows and quitting ordinary, windowless, Finder, and SlatApp targets are ordered phases of one system focus-action capability; splitting them would not prove the same chords and protection rules end to end.
- Spec basis：`.scratch/window-app-close-quit/spec.md` §3.1–§3.3。
- Status：待人工验收（未勾选，未运行）。

- Method：Agent `prepare` 一个临时 daemon，配置默认快捷键，准备平铺窗、替身/停车窗、原生全屏窗，以及普通应用（含无窗口菜单栏应用）、Finder 与 SlatApp 窗口；人类依次对平铺窗、替身窗、全屏窗按 `Alt+W`（或执行 `slat action close-window`），再对普通应用、无窗口应用、Finder、SlatApp 按 `Alt+Q`（或执行 `slat action quit-app`），并在平铺关闭与 Stage Manager 暂停态下重复一次，最后在无焦点窗口、无前台应用时各触发一次并观察按键透传，保存截图或短录像，Agent 再 `verify`。
- Pass：`closeWindow` 通过原生 `AXCloseButton` 关闭实时焦点窗（含替身/停车窗先 reveal、浮窗、规则忽略窗、全屏窗），无焦点返回 `noFocusedWindow` 且按键透传，无关闭按钮或写入失败返回 `unsupported`；`quitApp` 让前台应用优雅退出（无窗口应用也可退出，未保存文档由应用正常弹确认框），无前台应用返回 `noFrontmostApp` 且按键透传，Finder（`com.apple.finder`）、daemon 自身 pid 与 bundle id 含 slat 的 SlatApp 返回 `protected` 且不退出；平铺关闭与 Stage Manager 暂停态下命令与 `Alt+W` / `Alt+Q` 均放行；不合成 `Cmd+W` / `Cmd+Q`。该项登记为 `待人工验收`，缺少 `physical-input` 或 `visual-observation` 时记录 `BLOCKED`，不得写成 `PASS`。
- Evidence boundary：全部 outcome、替身 reveal-first、保护规则、暂停放行与默认键位由确定性测试覆盖；真实 `AXCloseButton` 命中、`NSRunningApplication.terminate()` 的未保存确认框与按键消费只能由真机/人眼确认，保持 `待人工验收` 且不勾选。
- Cleanup：关闭所有 fixture 窗口、恢复正常应用状态，通过 Local IPC 退出临时 daemon，并执行 cleanup check。

### RM-DISPLAY-002 — Physical display plug, unplug, and cross-display focus

- Class：human-required
- Profile：macos-27、multi-display、physical-input
- Capability：Physical display plug, unplug, and cross-display focus

- Method：人类拔插副屏，Agent 在每次变化前后记录 display、Space、window membership、focus 与最终可见性。
- Pass：无窗口滞留屏外；副屏窗口不被错误吸到主屏；replug 后 Slat 不切换任何 Space、不改变焦点、不重排窗口，被重锚的停放窗口保持落点，且没有窗口留在所有屏之外。缺少 `multi-display` 或 `physical-input` 时记录 `BLOCKED`，不得写成 `PASS`。

### RM-DISPLAY-005 — Multi-display owner-screen split handles

- Class：human-required
- Profile：macos-27、accessibility、input-monitoring、multi-display、visual-observation
- Capability：Multi-display owner-screen split handles
- Granularity：Owner-screen geometry, empty/float-only suppression, cross-screen Space-switch isolation, and duplicate-Space geometry share one two-display Visible Space fixture because each observation defines the same user-visible ownership boundary and cannot be independently set up without repeating the multi-display topology.

- Method：Agent `prepare` 一个临时 daemon：每块显示器各有一条两窗口 Window Chain，并分别显示不同 Space；人类观察 on-screen Split Handle 数量，并把每套把手几何对到所属显示器的 `visibleFrame`；随后人类在拖动一块屏的把手时，Agent 切换另一块屏的 Space，确认拖动继续且另一块屏的把手不隐藏、不移动；最后切到同时出现在两块显示器数据中的 Space，确认只呈现一套几何。
- Pass：每块有平铺边界的屏只显示自己 Visible Space 的一套把手，且 frame 落在 owner display 坐标内；空 Space 或仅浮窗的屏没有把手；切换一块屏的 Space 不隐藏、移动或取消另一块屏仍可见的把手与活动拖动；同一 Space 在多块显示器数据中出现时只由活动或首块 owner display 呈现一套几何。缺少 `accessibility`、`input-monitoring`、`multi-display` 或 `visual-observation` 时记录 `BLOCKED`，不得写成 `PASS`。
- Cleanup：释放任何进行中的拖动，通过 Local IPC 退出临时 daemon，恢复两块显示器原 Space，并执行 cleanup check 确认无残留 fixture、socket、helper 或 daemon。

### RM-SPACE-LIFECYCLE-001 — Space creation, destruction, and reorder lifecycle

- Class：human-required
- Profile：macos-27、accessibility、multi-space、physical-input、visual-observation
- Capability：Space creation, destruction, and reorder lifecycle
- Granularity：Create, destroy, reorder, their default chords, Mission Control cleanup, and the desktop guards are ordered phases of one native desktop Space lifecycle fixture; splitting them would repeat the same Space strip setup without proving the shared readback and cleanup boundary.
- Spec basis：`.scratch/space-lifecycle/spec.md` §1–§5。
- Status：待人工验收（未勾选，未运行）。

- Method：Agent `prepare` 一个临时 daemon，使用默认快捷键配置，并在至少有两个普通桌面 Space 的显示器上准备 fixture；人类用 `ctrl+alt+n` 与 `slat action space create` 创建 Space，用 `ctrl+alt+[` / `ctrl+alt+]` 与 `slat action space reorder <prev|next|<index>>` 重排，用 `ctrl+alt+backspace` 与 `slat action space destroy [current|index:<n>|<space-id>]` 销毁，并验证最后一个桌面 Space 与全屏 Space 的拒绝路径；保存截图或短录像，Agent 再 `verify`。
- Pass：`createSpace` 在焦点显示器新建一个普通桌面 Space、返回 `created` 与 `spaceId`，结束后 Mission Control 关闭且无 `ExposeShieldWindow` / Spaces Bar 残留；`destroySpace` 销毁请求的普通桌面 Space、拒绝最后一个桌面 Space 与全屏 Space、返回文档化 outcome 且 Mission Control 关闭；`moveSpace` 在同一显示器内重排当前普通桌面 Space、返回 `moved` 及 `spaceId` 与 1-based `index`，同位置返回 `noChange`，越界返回 `outOfRange`，全屏 Space 返回 `refused`；三项操作全程不移动鼠标指针；`ctrl+alt+n/backspace/[/]` 与 CLI 子命令均可用；缺少 `multi-space`、`physical-input` 或 `visual-observation` 时记录 `BLOCKED`，不得写成 `PASS`。该项登记为 `待人工验收` 且保持未勾选。
- Evidence boundary：全部 outcome、护栏、索引计算、默认 4 条绑定、CLI 解析与 RPC 参数由确定性测试覆盖；真实 Mission Control 弹窗与关闭、AX 节点命中、私有 SPI 读回与指针不动只能由真机确认。
- Cleanup：恢复原 Space 顺序与当前 Space，通过 Local IPC 退出临时 daemon，并执行 cleanup check。

### RM-STANDIN-VISUAL-001 — Stand-in resident chrome, removed blur, and height-resize traffic-light anchoring

- Class：human-required
- Profile：macos-27、accessibility、visual-observation
- Capability：Stand-in resident chrome, removed blur, and height-resize traffic-light anchoring
- Spec basis：`.scratch/standin-visual-distinction/spec.md` §2–§5。
- Status：待人工验收（未勾选，未运行）。

- Method：Agent `prepare` 一个临时 daemon，至少准备一个常驻替身（Resident）与一个小于 `120×60pt` 的小槽位；人类观察常驻替身的清晰原图、轻压暗与右上角 `Preview` 胶囊，并确认 hover 时红绿灯遮罩带仍正常；随后触发一次 swap 或容器缩放使替身处于 Transition 飞行态并改变高度，确认飞行态没有压暗/胶囊、落地后红绿灯与遮罩带仍紧贴顶边、淡出平滑；最后确认小槽位自动隐藏胶囊但保留压暗遮罩，并保存截图或短录像后由 Agent `verify`。
- Pass：Resident 替身显示清晰原图 + 轻压暗 + 右上角 `Preview` 胶囊，且小于 `120×60pt` 时胶囊自动隐藏；Transition 态完全隐藏常驻 chrome，`dismiss_with_fade` 随整窗同步淡出；高度变化后红绿灯与遮罩带保持顶边锚定，hover 遮罩带在 `standinControls.enabled = true` 时正常；不存在整图高斯模糊，旧 `standinControls.blur` 仅告警并照常加载；缺少 `accessibility` 或 `visual-observation` 时记录 `BLOCKED`，不得写成 `PASS`。该项登记为 `待人工验收` 且保持未勾选。
- Evidence boundary：chrome token/布局、Transition 隐藏、红绿灯高度变化回归、旧 `blur` 键降级告警与移除整图模糊由确定性测试覆盖；真实视觉观感、AppKit 补间观感与淡出同步只能由真机人眼确认。
- Cleanup：通过 Local IPC 退出临时 daemon，恢复被移动的窗口与 Space，并执行 cleanup check。

### RM-STANDIN-SPACE-RECOVERY-001 — Resident stand-in survives system Space switch round trip

- Class：human-required
- Profile：macos-27、accessibility、multi-space、physical-input、visual-observation
- Capability：Resident stand-in survives system Space switch round trip
- Spec basis：`.scratch/space-switch-standin-recovery/spec.md` §1–§4。
- Status：待人工验收（未勾选，未运行）。

- Method：Agent `prepare` 一个临时 daemon，在 Space 1 准备至少两个超过槽位最小尺寸的窗口，使其成为常驻替身（`SnapshotProxy`，真实窗已 park，代理窗口在屏）；人类用系统快捷键离开 Space 1 到相邻 Space，再快速切回 Space 1（可重复来回切换并穿插一次 swap/容器缩放），随后观察 Space 1 的槽位并保存截图或短录像，由 Agent `verify`。
- Pass：系统快捷键离开 Space 1 时离开 Space 的常驻替身不主动 `dismiss`/`unregister_snapshot`，切回后代理窗口仍在原目标槽位正常显示，真实窗口保持 park；反复快速切换后每个 `SnapshotProxy` 槽位都不出现静默空洞；单 Space 可见方案保持不变（代理只绑定所属单个 Space，不跨 Space 呈现）；`slat status --windows --json` 对缺失代理不再误报 `onscreen = true`；缺少 `accessibility`、`multi-space` 或 `visual-observation` 时记录 `BLOCKED` 而不是 `PASS`；该项登记为 `待人工验收` 且保持未勾选。
- Evidence boundary：`landing: None` 中断保留替身并贴齐目标 rect、`reconcile_standin_spaces` 对可见 Space 缺失代理的补呈现、非可见 Space 不跨 Space 呈现、`capture_failed` 状态一致与 dump 的 `onscreen` 由确定性测试覆盖；真实 macOS 系统快捷键切 Space 时 AppKit 动画中断与单 Space 原生隐藏/显现只能由真机确认。
- Cleanup：通过 Local IPC 退出临时 daemon，恢复被移动的窗口与 Space，并执行 cleanup check。

### RM-STANDIN-REAPPEAR-001 — Stand-in keeps its last snapshot on capture failure and reappears on the first Space return

- Class：human-required
- Profile：macos-27、accessibility、multi-space、physical-input、visual-observation
- Capability：Stand-in keeps its last snapshot on capture failure and reappears on the first Space return
- Spec basis：`.scratch/standin-capture-and-recovery-polish/spec.md` §1–§3。
- Status：待人工验收（未勾选，未运行）。

- Method：Agent `prepare` 一个临时 daemon，在 Space 1 准备至少一个因最小尺寸成为常驻替身（`SnapshotProxy`）的窗口；人类用系统快捷键离开 Space 1 到相邻 Space，停留片刻让截图流在切换期间可能失败，再切回 Space 1，确认替身始终显示上一张有效截图而非空白占位，并在首次 `SpaceChanged` reconcile 后立即就位；同时观察日志出现有界 `Notice` 诊断（截图失败保留快照、静默 retire/dismiss 带 window 与 reason），保存截图或短录像后由 Agent `verify`。
- Pass：切 Space 期间截图流失败时已呈现的替身保留上一次有效截图、不清成 `Blank`；切走 Space 不误撤其他 Known Space 的常驻替身，spec 点名的静默 `retire`/`dismiss` 路径（`retain_presented`、`forget_windows_from_other_spaces_and_dismiss`；`reconcile/mod.rs` 与 `transition/host.rs` 原有诊断保留）均带 `window` 与 `reason` 的 Notice 诊断可追踪；切回可见 Space 的首次 `SpaceChanged` reconcile 即刻检查并恢复缺失替身，无多秒延迟；单 Space 可见方案保持不变；缺少 `accessibility`、`multi-space` 或 `visual-observation` 时记录 `BLOCKED` 而不是 `PASS`；该项登记为 `待人工验收` 且保持未勾选。
- Evidence boundary：`capture_failed` 保留旧快照、`retain_presented` 与跨 Space 迁移的 Notice 诊断及截图失败 episode 有界上报、切走保留其他 Known Space 替身、切回首次 reconcile 立即补呈现由确定性测试覆盖；真实 ScreenCaptureKit 在系统切 Space 时失败后的画面保留、静默移除追踪与首次切回的实际观感只能由真机确认。
- Cleanup：通过 Local IPC 退出临时 daemon，恢复被移动的窗口与 Space，并执行 cleanup check。

### RM-STANDIN-CLAMP-RETAIN-001 — Resident stand-in retained when real window placement is application-clamped

- Class：human-required
- Profile：macos-27、accessibility、visual-observation
- Capability：Resident stand-in retained when real window placement is application-clamped
- Spec basis：`.scratch/clamped-standin-retention/spec.md` §1–§3。
- Status：待人工验收（未勾选，未运行）。

- Method：Agent `prepare` 一个临时 daemon，在 Space 1 准备一个因最小尺寸被应用 clamp、无法落到目标槽位的窗口并使其停在常驻替身（`SnapshotProxy`）后；人类观察 slat 重复尝试写入真实窗口期间槽位上的常驻替身始终可见，不应出现空槽；随后切到另一个 Space 再切回 Space 1，确认常驻替身已在槽位中原生显示、没有延迟重建的弹出，保存截图或短录像后由 Agent `verify`。
- Pass：被 clamp 的 `PlaceRealWindow` 写入不会撤掉常驻替身，`LayoutMemory` 保持 `SnapshotProxy` 直到读回确认真实窗口真正落位；有界 clamp episode 输出保留替身的 `Notice` 诊断；切回 Space 1 时替身已经就位、无空槽与重建弹出，正常落位的窗口仍照常淡出替身；缺少 `accessibility` 或 `visual-observation` 时记录 `BLOCKED` 而不是 `PASS`；该项登记为 `待人工验收` 且保持未勾选。
- Evidence boundary：clamped 保留替身、正常落位淡出替身、`Notice` 诊断与有界重试由确定性测试覆盖；真实应用 clamp 行为与切 Space 时 AppKit 原生隐藏/显现只能由真机确认。
- Cleanup：通过 Local IPC 退出临时 daemon，恢复被移动的窗口与 Space，并执行 cleanup check。

### RM-STANDIN-SPACE-MOVE-001 — Stand-in direct Space move and zero-flash background creation

- Class：human-required
- Profile：macos-27、accessibility、multi-space、visual-observation
- Capability：Stand-in direct Space move and zero-flash background creation
- Spec basis：`.scratch/background-space-layout/issues/01-standin-direct-space-move.md`；ADR-0024 修订。
- Granularity：Direct Space move and zero-flash background creation share one temporary daemon with two Spaces because both are the same ADR-0024 Space-binding capability observed from one Space transition: the moved stand-in must appear on the target Space while the background creation must never flash the active Space; splitting them would duplicate the two-Space fixture without isolating an independent setup.
- Status：待人工验收（未勾选，未运行）。

- Method：Agent `prepare` 一个临时 daemon，在 Space 1 准备至少一个常驻替身（`SnapshotProxy`）的窗口并触发其跨 Space 移窗（规则或命令均可），同时在 Space 2 触发一个后台 Space 的新建替身；人类观察移窗前后的当前 Space 无该替身在当前 Space 闪现，切到目标 Space 后确认原替身（保留截图/chrome）已直接出现在目标槽位，且 `slat status --windows --json` 与 `standin-space` 诊断可见有界 `Notice`，保存截图或短录像后由 Agent `verify`。
- Pass：跨 Space 移窗复用已上屏替身，不出现 `retire`/空白重建；后台 Space 零闪现新建序列（屏外 + `alpha=0` → `orderFront` → 搬移读回 → `setFrame` → `alpha=1`）不在当前 Space 闪现；搬移失败时自动回退 `retire` + `PendingRebuild` 并可见报错；`managed=false` 与 `can_join_all_spaces=false` 保持不变；缺少 `accessibility`、`multi-space` 或 `visual-observation` 时记录 `BLOCKED` 而不是 `PASS`；该项登记为 `待人工验收` 且保持未勾选。
- Evidence boundary：跨 Space 复用与回退、错位对账先搬后回退、零闪现步骤顺序与失败自清理由确定性测试覆盖；真实 macOS Space 切换下的可见性、无闪现观感与 `SLSMoveWindowsToManagedSpace` 跨全屏/Mission Control 行为只能由真机确认。
- Cleanup：通过 Local IPC 退出临时 daemon，恢复被移动的窗口与 Space，并执行 cleanup check。

### RM-BG-SPACE-LAYOUT-001 — Background UserDesktop Space instant pre-layout and zero-flash narrow stand-ins

- Class：human-required
- Profile：macos-27、accessibility、multi-space、visual-observation
- Capability：Background UserDesktop Space instant pre-layout and zero-flash narrow stand-ins
- Spec basis：`.scratch/background-space-layout/issues/03-bg-space-instant-prelayout.md`。
- Status：待人工验收（未勾选，未运行）。

- Method：Agent `prepare` 一个临时 daemon，显示器至少有两个普通桌面 Space：当前可见的 Space 1 放两个平铺窗口，后台 Space 2 放一个可落位的平铺窗口与一个最小尺寸超过 Space 2 槽位的窄窗口；不切到 Space 2，先在启动预排版后记录 `current_space`、焦点与 Space 2 窗口几何，再触发一次 Space 2 成员变化（关闭或搬走一个 Space 2 窗口）并记录更新后的几何；然后人类用系统快捷键切到 Space 2，确认所有窗口已在目标槽位无切换后跳动（真实窗口与窄窗口的常驻替身均就位），并回顾整个后台预排版期间 Space 1 的焦点、活动过渡、Split Handle 与 Underlay 边框未被扰动；保存截图或短录像后由 Agent `verify`。
- Pass：后台 `UserDesktop` Space 在启动与后台成员变化后以无动画（`Instant`、off-Space 定位）完成预排版，切入 Space 2 时窗口已在目标槽位且零跳动；前台 `current_space()`、焦点、Underlay 焦点边框、Split Handle 与任何前台过渡/拖动均未被触碰或扰动；窄窗口先零闪现 `present_on_space` 建好/搬好替身再 `Park` 真实窗口，`present_on_space` 失败时不 `Park` 真实窗口并登记 `PendingRebuild`；`FullscreenApp` 与非 `UserDesktop` Space 永不预排版；缺少 `accessibility`、`multi-space` 或 `visual-observation` 时记录 `BLOCKED` 而不是 `PASS`；该项登记为 `待人工验收` 且保持未勾选。
- Evidence boundary：无动画 `Instant` + `Reach::OffSpace` 写入、前台 `current_space()`/焦点不变、窄窗 `present_on_space` 先于 `Park` 与失败回退 `PendingRebuild`、`FullscreenApp` 跳过、前台拖动让路及后台成员移除后重新预排由确定性测试覆盖；真实 macOS Space 切换下的零跳动观感、零闪现与前台交互无感知只能由真机确认。
- Cleanup：通过 Local IPC 退出临时 daemon，恢复被移动的窗口与 Space，并执行 cleanup check。

### RM-WINDOW-MAXIMIZE-001 — Per-window maximize Underlay border and lifecycle

- Class：human-required
- Profile：macos-27、accessibility、visual-observation
- Capability：Per-window maximize Underlay border and lifecycle
- Spec basis：`.scratch/window-maximize/spec.md` §2.1、§2.3。
- Status：待人工验收（未勾选，未运行）。

- Method：Agent `prepare` 一个临时 daemon 并准备至少两个 managed 窗口；人类按 `⌥⏎` 让当前焦点窗口（平铺窗与标准浮窗各验证一次）进入单窗口最大化，确认无限制目标的 rect 与该 Space 仅有一个平铺窗口时完全一致，观察其余 managed 窗口全部停车且不显示替身、弹窗/对话框保持可见，并确认 Underlay 贴合最大化目标在 padding 环区显示清晰醒目的强调色粗边框与柔和发光；再次按 `⌥⏎`、关闭最大化窗口、或激活同 Space 另一 managed 窗口时确认边框立即隐藏且窗口按原序恢复，最大化期间点击 padding 环区不会拦截鼠标事件，保存截图或短录像后由 Agent `verify`。
- Pass：最大化进入即显示醒目高亮描边与柔和发光边框，退出/关闭/自动退出立即隐藏；其余受管窗全部停车无替身且弹窗保持可见；再次触发、关闭或激活其他受管窗均按原 `window_chain` 顺序恢复；Underlay 不阻挡点击；缺少 `accessibility` 或 `visual-observation` 时记录 `BLOCKED`，不得写成 `PASS`。该项登记为 `待人工验收` 且保持未勾选。
- Evidence boundary：边框 token、Underlay band 进出生命周期与最大化语义由确定性测试覆盖；真实视觉显眼程度、柔和发光观感、鼠标穿透与多窗口真机恢复只能由真机人眼确认。
- Cleanup：通过 Local IPC 退出临时 daemon，恢复被移动的窗口与 Space，并执行 cleanup check。

### RM-SPLIT-HANDLE-001 — Split Divider rail and grip without the press border, steady through a drag pause

- Class：human-required
- Profile：macos-27、accessibility、physical-input、visual-observation
- Capability：Split Divider rail and grip without the press border, steady through a drag pause
- Spec basis：`.scratch/split-handle-polish/spec.md` §2.1、§2.2、§2.3。
- Status：待人工验收（未勾选，未运行）。

- Method：Agent `prepare` 一个临时 daemon 并在同一 Space 准备两个平铺窗口；人类把指针移到两窗之间的缝上，确认出现一条两端渐隐的细亮导轨线与正中一个深色圆角胶囊握把，屏幕其余部分无任何变化；按下该缝并拖动一小段距离后按住鼠标不动，确认全程任何窗口与 Space 四周都不出现蓝色或强调色边框、导轨线变为带柔和微光的强调色且胶囊拉长，两个窗口替身在此后数秒内保持停在拖动后的位置不回跳；松开鼠标后确认真实窗口立刻落到松手时的缝位、分隔线回到 Hover 或 Idle 外观；重复「按下并停顿」两次确认替身不回跳、不闪烁，保存截图或短录像后由 Agent `verify`。
- Pass：Hover 显示 `1pt` 两端渐隐导轨线与居中深色胶囊握把，Idle 无任何分隔线像素；按下与拖动显示带柔和微光的强调色导轨线与更长的胶囊，全程不出现任何窗口或 Space 边框；按住停顿期间两个替身保持在拖动后位置、不回跳、不写回真实窗口，仅松手后还原；缺少 `accessibility`、`physical-input` 或 `visual-observation` 时记录 `BLOCKED`，不得写成 `PASS`。该项登记为 `待人工验收` 且保持未勾选。
- Evidence boundary：导轨线与胶囊的 token 与几何、Idle 零图层、按下不产生 `SplitResize` 底板、拖动停顿期间 `Ready`/`ResizeRequest` 不拉回替身且不写真实窗口由确定性测试覆盖；导轨渐隐与微光的实际观感、是否出现蓝框、停顿期间的真实闪烁与松手后的真机还原只能由真机人眼确认。
- Cleanup：通过 Local IPC 退出临时 daemon，恢复被移动的窗口与 Space，并执行 cleanup check。

### RM-WINDOW-DRAG-001 — Pill drag handle, lifted stand-in follow and scheme A target overlay

- Class：human-required
- Profile：macos-27、accessibility、physical-input、visual-observation
- Capability：Pill drag handle, lifted stand-in follow and scheme A target overlay
- Spec basis：`.scratch/window-drag-redesign/spec.md` §2.1、§2.2、§2.3。
- Status：待人工验收（未勾选，未运行）。

- Method：Agent `prepare` 一个临时 daemon 并在同一 Space 准备三个平铺窗口；人类把指针移到某个平铺窗口上方的顶部间隙里，确认出现一枚水平居中的深色半透明圆角药丸（细亮边 + 2×3 极细圆点），屏幕其余部分无变化；按下并向另一个窗口拖动，确认原槽位的药丸消失、被按窗口作为一枚略透明、略小于槽位的替身跟手浮起，原槽位留下淡色圆角空槽占位，全程任何窗口周围都不出现粗白线；指针悬停第二个窗口时，仅该窗口蒙上柔和暗色遮罩 + 细强调色描边 + 居中 `⇄` 交换胶囊，第三个窗口无任何描边，遮罩下仍是真实窗口内容而非模糊或空白替身；在第二个窗口上松手，确认两窗交换槽位，浮起替身从松手位置平滑滑入新槽位并让位给真实窗口，无闪烁、无空白帧、无残留替身；再次按下后拖到空桌面或浮窗上松手，确认不交换、替身滑回原槽位、真实窗口回到原位；最后按下并拖一小段后按住不动至少三秒，确认替身保持在指针下、真实窗口不在其后重新出现、占位与遮罩稳定、拖动不会被自行取消；保存截图与录屏。
- Pass：Hover 显示居中深色药丸（细亮边 + 极细圆点），Idle 无任何把手像素；按下并拖动隐藏原把手，95% 浮起替身跟手，原槽位显示淡色空槽占位，任何窗口都不出现粗白线；仅悬停目标显示柔和暗色遮罩 + 细强调色描边 + 交换胶囊，其余候选无描边也无替身；在目标上松手完成交换且替身平滑滑入新槽位无闪烁，未命中则替身滑回原位并还原真实窗口；按住停顿期间替身保持在指针下、不写回真实窗口、拖动保持 armed；缺少 `accessibility`、`physical-input` 或 `visual-observation` 时记录 `BLOCKED`，不得写成 `PASS`。该项登记为 `待人工验收` 且保持未勾选。
- Evidence boundary：药丸的 token 与几何、间隙钳制、拖动中隐藏把手、按下切替身并停车真实窗、拖动期只写替身帧、`ResizeRequest` 被延期、松手交换落地与未命中/取消还原、`DragSource`/`DragTargetActive`/`DragTarget` 的新样式（无粗白线）与交换胶囊由确定性测试覆盖；药丸、浮起透明度、遮罩与描边的实际观感，划过目标的真实零延迟，落地飞行是否无闪烁，以及真实 WindowServer 上停车导致的 off-screen 状态是否会触发 1 秒窗口集合轮询取消拖动，只能由真机人眼确认。
- Cleanup：通过 Local IPC 退出临时 daemon，恢复被移动的窗口与 Space，并执行 cleanup check。

## Current HEAD Evidence

PENDING_FINAL_ORCHESTRATION_RUN_ID

The write-protocol-without-readback checkpoint intentionally precedes the clean real-machine run for this runtime commit. This marker is not a PASS: the section records no contract-satisfying core suite, so `scripts/check-doc-contracts` skips the recorded-evidence contract — the runtime-commit ancestry, the four run IDs, the runbook core totals, the evidence-document contents and the evidence-ticket validation. The cross-document agreement check and the changed-ticket check still run.

Closeout is blocked on hardware, not on the runtime change. The host has one display (`display_count = 1`, built-in `37D8832A-2D66-02CA-B9F7-8F30A301B230`, 4 ordinary Spaces), so `./scripts/feature-preflight --deep --json` reports `multi_display` and `display_move_targets` as `BLOCKED`. Core run `20261120T172502-48706` at `68312ab3d2ac4a05037e89a1430c1e88ea1f9bf8` (`dirty = false`) therefore returned 15 PASS + 3 BLOCKED and suite status `BLOCKED`: `RM-FOCUS-002` (`focusDisplay requires a second display`), `RM-DISPLAY-001` (`multi-display restore requires a second display`) and `RM-DISPLAY-003` (`container display move requires a directionally adjacent second display with a user Space`). The write-protocol cases passed in that run: `RM-WRITE-001` (7.176s), `RM-RECON-001` (7.198s) and `RM-PERF-003` (23.769s, real_drag `49.59Hz` with `lastFrameMilliseconds = 0.2335ms`, lifetime `maxFrameMilliseconds` growth `0.0`).

Standalone runs at the same commit: `RM-SPACE-002` run `20261120T173526-52288` PASS, duration `12.525s`, window IDs `170720,170721`; `RM-DISPLAY-003` run `20261120T173550-52590` BLOCKED with no window IDs. In the core run, `RM-SPACE-002` PASSed in `11.883s` with window IDs `170618,170619` and `RM-DISPLAY-003` was BLOCKED in `6.727s`.

Closing this runtime commit requires reconnecting a second display, re-running `./scripts/real-machine-regression run --suite core --json` plus `./scripts/real-machine-regression run --case RM-SPACE-002 --json`, `./scripts/real-machine-regression run --case RM-DISPLAY-003 --json` and `./scripts/real-machine-regression run --case RM-DISPLAY-004 --json` against the clean runtime commit, and only then replacing this section with a PASS core suite and refreshing the affected `slat-feature-evidence-v1` documents. On the current single-display host, both display-move cases remain `BLOCKED`, not `PASS`. No evidence-only PASS commit was made: no `.scratch/*/evidence.json` was re-pointed at this commit, and `./scripts/check` passes only because this marker short-circuits the evidence contract.

### Runtime code commit 与 evidence-only descendant

- **Runtime code commit** 是 manifest `git.commit` 记录的干净代码提交；代码、测试、脚本与 runbook 契约必须已包含在该 commit 中。
- 真机完成后允许一个或多个 **evidence-only descendant** commit 只记录 manifest 的 run ID、时间、窗口 ID、duration、状态和 Ticket Answer；不得再修改代码、测试、脚本或 runtime 配置。
- 机械契约从 runtime code commit 到 `HEAD` 做内容级比较。允许改动的字段集合由 `scripts/check-doc-contracts` 的 `post_runtime_allowed_changes()` 单点定义，权威清单在 `docs/agents/issue-tracker.md`：Ticket 只允许 `Status`、`Evidence`、验收框、`## Answer` 与 `## Comments`；本 runbook 只允许 `## Current HEAD Evidence`。此外只允许不改变产品 runtime 的契约文档与工具后继，即 `POST_RUNTIME_CONTRACT_PATHS` 里列出的 `AGENTS.md`、`docs/agents/` 下的契约文档、守卫与锁脚本、runner 脚本以及它们的契约测试。Ticket 正文其余部分、spec、capability、其他 Markdown、产品代码或任何 runtime 行为的变化都必须进入新的 runtime code commit 并重跑真机证据。
- `scripts/check-doc-contracts` 只读版本控制里的数据：`## Current HEAD Evidence` 的 runtime commit、四个 run ID、case 与 core duration、窗口 ID，以及 `.scratch/<feature>/evidence.json` 里记录的 run 事实。守卫不读 `.build/real-machine-regression/`，所以一次全新检出与产出它的机器得到同一个结论。每个记录的 run 必须声明 `"dirty": false`；同一 run 出现在多份证据里时字段必须一致；声称当前 runtime commit 的证据还要与本小节的 duration 与窗口 ID 逐项相符。manifest 与 stdout 仍是运行时的原始产物，用于人工复核，但不参与机械判定；不得手工转录历史 run ID 冒充当前证据。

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

`.build/real-machine-regression/` 是运行产物，不作为源码提交，也可能被清理。历史结果可以作为基线；当前回归结论以 `## Current HEAD Evidence` 与证据文档为准，manifest 只在该机器上仍保留时用于人工复核。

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
