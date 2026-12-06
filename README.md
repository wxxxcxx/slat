<div align="center">

# Spool

macOS 平铺窗口管理器

</div>

Spool 用每个 Known Space 的 Window Chain + Slot Profile 保存平铺真值：链决定窗口顺序，槽位比例决定屏幕怎么切分；每趟布局从这里临时重建 Spine Tree。窗口自身的尺寸限制只影响渲染方式，不影响槽位几何 —— 装不下的窗口降级为代理。

- **Window Chain 布局**：链式槽位按深度交替横/纵向分割，比例绑在槽位上，swap/insert 后比例留在原地。
- **三态渲染**：Normal / Centered / Snapshot Proxy。装不下就显示同比例缩放的截图，无论容器多小；每个替身都叠一枚居中定比的应用徽标。
- **零闪烁约束读取**：通过 SkyLight 只读接口取窗口的最小/最大尺寸，不靠试探缩放，屏幕不会抖。
- **Window Chain 导航**：方向聚焦只在当前链内解析，另有 prev/next 与首尾命令；四档回环策略默认 `off`。
- **浮动层**：与容器树并列的扁平列表，左右导航、`AXRaise` 倒序抬升的 Z 序、独立于平铺层的焦点归属。
- **每 Space 一条链**：每个 Known Space 独立维护 Window Chain、Slot Profile、浮动层、焦点与对账状态。
- **Manual Reconcile**：执行 `spool action reconcile` 或按 `⌥R`，对所有 Known Space 做内存成员对账，并对全部 Visible Space 完成布局与真实窗口写入，同时保留现有 Window Chain 与 Slot Profile。
- **纯数据配置**：`config.toml`、`config.yaml`、`config.yml`、`config.json` 解析成同一份规范文档，共用同一个校验器；随包默认是 `config.toml`。

## 安装与运行

需要 macOS 27、Swift 6 与 Rust 1.95 工具链，以及辅助功能（Accessibility）权限。

```shell
$ git clone https://github.com/wxxxcxx/spool.git
$ cd spool
$ ./scripts/build
$ .build/product/spool run     # 前台启动唯一的 Rust daemon
$ .build/product/SpoolApp      # 或者启动菜单栏应用（会自动拉起 spool）
```

Rust schema 生成需要固定版本工具：

```shell
$ cargo install typeshare-cli --version 1.13.4 --locked
```

完整验证入口：

```shell
$ ./scripts/check
$ ./scripts/test-fast
$ ./scripts/test-contract
$ ./scripts/test              # fast + contract + Rust lifecycle/App E2E
$ ./scripts/test-system       # 真机 Apple probes
$ ./scripts/real-machine-regression run --suite core --json
```

Agent 执行真机回归、选择单例或处理必须人工观察的 case 时，先读
[`docs/agents/real-machine-regression.md`](docs/agents/real-machine-regression.md)；运行产物写入
`.build/real-machine-regression/`。

首次运行时系统会弹出辅助功能授权对话框。也可以在「系统设置 → 隐私与安全性 → 辅助功能」里手动添加。

> 「显示器有独立的空间」这一项需要开启，Spool 才能按显示器分别跟踪 Space。

## 命令

`spool --help` 的完整输出：

```text
Modern macOS Tiling Window Manager (Rust + i3wm)

Native commands (work without a daemon by default):
  run, status, rescue, config, rules

Daemon actions (need the running daemon):
  spool action <command>

Daemon control (need the running daemon):
  spool daemon <quit|toggle>

Usage: spool [COMMAND]

Commands:
  run      Start the Spool core daemon with Local IPC / RPC server (default)
  status   Check daemon status, system permissions, and managed window constraints
  rescue   Recall every offscreen standard window back to its display
  config   Read or validate the user config file (no daemon needed)
  rules    Inspect the window rules in effect
  action   Interact with the running daemon: window, layout and rule actions
  daemon   Control the running daemon: lifecycle and toggles
  help     Print this message
  version  Print the version

Options:
  -v, --version
          Print the version

  -h, --help
          Print help (see a summary with '-h')

Layers:
  Native commands (run, status, rescue, config, rules) work without a daemon by default.
  `spool action <command>` talks to the running daemon: window, layout and rule actions.
  `spool daemon <quit|toggle>` controls the running daemon.
  Every command that needs the daemon exits 1 with the same diagnostic when it is unreachable.
```

`spool action --help` 的完整输出：

```text
Window, layout and rule actions against the running daemon.
Focus, swap, tree, space, display, floating, move, resize, layout,
reconcile, toggleFloating, rules explain|undo, rpc.

Usage: spool action <COMMAND>

Commands:
  focus           Move focus: left | right | up | down | first | last | next | prev, or floating / tiling
  swap            Swap the focused tiling container with its nearest directional neighbour, or two by ID
  tree            Show initialized Spaces, ContainerIDs, focus, and trees
  space           Switch Space or move the focused container to another Space
  display         Focus a Display or move the focused tiled window between displays
  floating        Move the focused floating window by signed pixels
  move            Nudge the focused floating window 20px: left | right | up | down
  resize          Grow/shrink the focused floating window 20px: left | right | up | down
  layout          Swap, insert, set slot ratios, reset or undo a reset of the Window Chain layout
  reconcile       Reconcile system facts without rebuilding the existing layout (default: ⌥⌘R)
  toggleFloating  Toggle the focused window between the Window Chain and Floating Layer
  rules           Show one window's matched rule or undo a rule move (daemon needed)
  rpc             Send a custom JSON-RPC request over the local IPC socket

Options:
  -h, --help
          Print help (see a summary with '-h')
```

`spool daemon --help` 的完整输出：

```text
Daemon lifecycle and control: `quit` terminates it, `toggle` pauses or resumes tiling.

Usage: spool daemon <COMMAND>

Commands:
  quit    Gracefully terminate the running daemon
  toggle  Toggle tiling on/off (enable / pause)

Options:
  -h, --help
          Print help (see a summary with '-h')
```

地址是本地 Unix Domain Socket；`spool action rpc` 是逃生口，也是补命令之前的临时手段。`spool action reconcile` 与默认的 `⌥R` 请求同一次 Manual Reconcile。

`spool status --windows` 是展示完整布局的唯一 CLI 入口；`--json` 保留 RPC `status` 的既有键，并在与 `--windows` 组合时把布局快照放在 `windows` 键下。RPC 方法 `dump` 仍然存在，因为系统探针与 real-machine regression 直接走 Local IPC；只有 CLI 子命令被合并，避免维护两条文本入口。

Manual Reconcile 分两段执行：**Global Membership Reconcile** 遍历全部 Known Space，只修正树、浮动层与缓存成员，不写不可见 Space 的真实窗口；**Visible Full Reconcile** 再对每块显示器当前显示的 Space 计算并写入几何。暂停平铺时不会运行这两段，Session Window Set 轮询也会停止；恢复时先重新建树，再重新启动轮询。

## 配置

配置文件是**可选的**：文件不存在时 daemon 直接使用内置默认运行，并且**永远不会自动创建它**；想自定义就自己创建。配置文件可以是 `~/.config/spool/config.toml`、`config.yaml`、`config.yml` 或 `config.json`，解析后是同一份规范文档。同时存在多个时按 `config.toml` > `config.yaml` > `config.yml` > `config.json` 选一个，并在 stderr 说明哪些被忽略；`spool config path` 打印选中的文件与格式。旧的 `init.lua` 不再参与发现、不再被读取；存在时只打印一次诊断，文件不会被修改。

全部字段都可以省略，省略的取内置默认；顶层未知字段被忽略，但 `keys` 条目里的未知字段会报错；任何一处的值非法都会让**整份配置**回退到内置默认，并在 stderr 打一行带 `file:line:col` 与字段路径的错误。只有显式执行 `spool config reset` 才会写出默认配置文件。

TOML / YAML / JSON 只是同一份文档的写法：TOML 的日期/时间类型、`inf`/`nan`，以及 YAML 的重复键、合并键 `<<`、非字符串 mapping key、未知标签都会被拒绝；YAML 按 1.2 Core schema 解析，`yes`/`no` 仍是字符串，锚点/别名会展开。想看各格式的起点，用 `spool config show --format toml`（或 `yaml` / `json`）把随包默认渲染出来，不会产生第二份运行时默认。

**从旧 `init.lua` 手动迁移**：Lua 前端与一次性命令 `config migrate` 都已移除。Spool 只会对仍存在的 `init.lua` 打印一次诊断，不会读取或改写它；请按下面的 TOML 结构把旧配置里的字段逐项搬到一个新的 `~/.config/spool/config.toml`：

1. 用 `spool config show --format toml > ~/.config/spool/config.toml` 拿到随包默认作为起点（若目标文件已存在，先自己备份）。
2. 把旧 `init.lua` 里的字段逐个搬过去：`keys` 的每条记录写成 `{ chord = "...", action = "..." }`，嵌套表写成 TOML inline table（如 `spacePadding = { top = 6, ... }`）。
3. 算术要写成字面量：Lua 的 `1/3` / `2/3` 在 `ratioPresets` 里变成 `0.3333333333333333` / `0.6666666666666666`；注释用 TOML 自己的 `#`，表复用改成复制数据。Spool 不再解析表达式。
4. 用 `spool config check` 校验语法与字段，再用 `spool config effective` 核对快捷键、动画字段与规则；最后重启 daemon。空列表写 `keys = []`，不要留 `{}`。

迁移依据与历史决定见 [ADR-0037](docs/adr/0037-remove-the-lua-config-front-end.md) 与 [spec](.scratch/drop-lua-config/spec.md)。

```toml
# Space / 屏幕边缘的内边距；四边可分别配置。
spacePadding = { top = 6, bottom = 6, left = 6, right = 6 }

# 每个容器自己的内边距，四边统一。窗口可用区域 = 容器矩形 − containerPadding；
# 相邻窗口之间的视觉距离 = 2 × containerPadding。
containerPadding = 6

loopHz = 60                        # target loop cadence, 1-120 integer; default 60
windowCornerRadius = 10

# 状态底板：只在焦点、拖动、调整比例、最大化时出现，不是每个窗口常驻的边框。
# 每个状态只配两个颜色；"none" 表示不画这一项。backdrop 侧两个都是 "none"
# 时该状态视为未配置，优先级下沉到下一个适用状态。
# 拖动三态的 border 保留给后续 Floating overlay 阶段绘制，backdrop 不使用。
backdrop = { enabled = true, focus = { background = "none", border = "white" }, dragSource = { background = "none", border = "white" }, dragTarget = { background = "none", border = "accent" }, dragTargetActive = { background = "none", border = "white" }, splitResize = { background = "accent", border = "accent" }, maximized = { background = "none", border = "accent" } }

focusWrapping = "off"            # off | on | force | workspace
offscreenCorner = "bottomRight"  # bottomLeft | bottomRight | left | right
snapshotRefreshIntervalMs = 500

# 比例快捷键：循环预设是「焦点窗口自己的份额」，必须严格递增且在 0.1..0.9。
ratioPresets = [0.2, 0.3333333333333333, 0.382, 0.5, 0.618, 0.6666666666666666, 0.8]
ratioStep = 0.05                 # 步进增减，0 < ratioStep < 1

minContainerSize = { width = 80, height = 80 }

# 设 keys = [] 可完全关闭全局热键。
keys = [
  { chord = "alt+r", action = "reconcile" },

  # Focus within the current Window Chain.
  { chord = "alt+h", action = "focusLeft" },
  { chord = "alt+l", action = "focusRight" },
  { chord = "alt+k", action = "focusUp" },
  { chord = "alt+j", action = "focusDown" },
  { chord = "alt+home", action = "focusFirst" },
  { chord = "alt+end", action = "focusLast" },

  # Toggle the focused window between layers and move focus between layers.
  { chord = "alt+f", action = "toggleWindowLayer" },
  { chord = "alt+g", action = "focusOtherLayer" },
  { chord = "alt+enter", action = "maximize" },

  # 调整焦点窗口与直接邻居之间那条分割线；比例表示焦点窗口自己的份额。
  { chord = "alt+0", action = "layoutRatioCycle" },
  { chord = "alt+equal", action = "layoutRatioGrow" },    # ⌥=
  { chord = "alt+minus", action = "layoutRatioShrink" },  # ⌥-

  # Move a focused floating window one step, or swap its tiling neighbour.
  { chord = "alt+shift+h", action = "swap", direction = "left" },
  { chord = "alt+shift+l", action = "swap", direction = "right" },
  { chord = "alt+shift+k", action = "swap", direction = "up" },
  { chord = "alt+shift+j", action = "swap", direction = "down" },
  { chord = "alt+shift+home", action = "insertFirst" },
  { chord = "alt+shift+end", action = "insertLast" },

  # Switch and move between ordinary desktop Spaces.
  { chord = "alt+[", action = "switchSpace", direction = "prev" },
  { chord = "alt+]", action = "switchSpace", direction = "next" },
  { chord = "alt+shift+[", action = "moveContainerToSpace", direction = "prev" },
  { chord = "alt+shift+]", action = "moveContainerToSpace", direction = "next" },

  { chord = "alt+1", action = "switchSpace", index = 1 },
  { chord = "alt+2", action = "switchSpace", index = 2 },
  { chord = "alt+3", action = "switchSpace", index = 3 },
  { chord = "alt+4", action = "switchSpace", index = 4 },
  { chord = "alt+5", action = "switchSpace", index = 5 },
  { chord = "alt+6", action = "switchSpace", index = 6 },
  { chord = "alt+7", action = "switchSpace", index = 7 },
  { chord = "alt+8", action = "switchSpace", index = 8 },
  { chord = "alt+9", action = "switchSpace", index = 9 },
  { chord = "alt+shift+1", action = "moveContainerToSpace", index = 1 },
  { chord = "alt+shift+2", action = "moveContainerToSpace", index = 2 },
  { chord = "alt+shift+3", action = "moveContainerToSpace", index = 3 },
  { chord = "alt+shift+4", action = "moveContainerToSpace", index = 4 },
  { chord = "alt+shift+5", action = "moveContainerToSpace", index = 5 },
  { chord = "alt+shift+6", action = "moveContainerToSpace", index = 6 },
  { chord = "alt+shift+7", action = "moveContainerToSpace", index = 7 },
  { chord = "alt+shift+8", action = "moveContainerToSpace", index = 8 },
  { chord = "alt+shift+9", action = "moveContainerToSpace", index = 9 },

  # Move keyboard focus between displays.
  { chord = "ctrl+alt+h", action = "focusDisplay", direction = "left" },
  { chord = "ctrl+alt+l", action = "focusDisplay", direction = "right" },
  { chord = "ctrl+alt+k", action = "focusDisplay", direction = "up" },
  { chord = "ctrl+alt+j", action = "focusDisplay", direction = "down" },

  # Move the focused container to another display without following it.
  { chord = "ctrl+alt+shift+h", action = "moveContainerToDisplay", direction = "left" },
  { chord = "ctrl+alt+shift+l", action = "moveContainerToDisplay", direction = "right" },
  { chord = "ctrl+alt+shift+k", action = "moveContainerToDisplay", direction = "up" },
  { chord = "ctrl+alt+shift+j", action = "moveContainerToDisplay", direction = "down" },

  { chord = "ctrl+alt+shift+cmd+q", action = "quit" },
]
```

**`index` 是序号，`spaceId` 是真实 id。** `switchSpace` / `moveContainerToSpace` 的目标
三选一（`direction` / `spaceId` / `index`，同时给多个是配置错误）：

- `index = 2` 表示「切到当前显示器的第 2 个 Space」，1 基，顺序是该显示器自己的 Space
  排列（与 macOS 自带的向左/向右切换 Space 同序，全屏 Space 也算一个）；跨显示器时
  用焦点所在显示器的列表，不会拿别的显示器的序号来套。请求的序号超过该显示器的 Space
  数量时，快捷键明确失败并留诊断（写明「显示器只有 K 个 Space，请求第 N 个」），不会
  夹到最后一个或静默 no-op（ADR-0033）。
- `spaceId = "3987"` 是 macOS 给该 Space 的**真实 id**（本机形如 `1`、`3987`、`3794`），
  不是序号；目标 id 不在任何显示器的 Space 列表里时同样明确失败并记诊断。需要精确指定
  某个 Space 时才用 `spaceId`（`spool status` 会列出 Space 事实）。

### 状态底板（backdrop）

底板画在容器的 padding 带里（矩形 = 该叶容器的 Container Rect，见 `containerPadding`），
只在状态成立时出现：

| 状态 | 何时出现 | 默认 `background` | 默认 `border` | backdrop 是否画边框 |
| --- | --- | --- | --- | --- |
| `focus` | 平铺焦点所在的窗口（常态） | `none`（保留磨砂） | `white`，1pt | 是 |
| `dragSource` | 正在拖动的 Slot 源窗口 | `none` | `white`（给 overlay） | 否 |
| `dragTarget` | 拖动时其它候选目标槽位 | `none` | `accent`（给 overlay） | 否 |
| `dragTargetActive` | 指针当前悬停的目标槽位 | `none` | `white`（给 overlay） | 否 |
| `splitResize` | 按住并拖动 Split Handle 时，被调整的整块区域 | `accent`（12% alpha） | `accent`，1pt | 是 |
| `maximized` | `⌥Enter` 放大的窗口（屏幕可用区边缘） | `none` | `accent`，1pt | 是 |

一个窗口同时满足多个状态时只画一块，优先级
`dragTargetActive > dragTarget > dragSource > splitResize > maximized > focus`。
`maximized` 是几何上的唯一例外：最大化窗口铺满屏幕可用区，会把 padding 带完全盖住，
因此它画在窗口之上、贴着屏幕可用区边缘；其余状态都画在容器 padding 带里。

颜色值只接受字符串：

- `"none"`：不画这一项；
- `"white"` / `"label"` / `"accent"`：语义色，`accent` 跟随系统强调色；
- `"#RRGGBB"` 或 `"#RRGGBBAA"`：sRGB，后者带 alpha。

`background` 是叠在底板材质之上的底色。除 `splitResize` 默认带 12% accent 底色外，
其余状态默认 `"none"`；焦点底板因此只保留原有的磨砂，不额外加色。语义色用在
`background` 上时固定 12% alpha；十六进制按字符串里的 alpha（缺省不透明）。
三个拖动状态的 `border` 保留给后续 Floating overlay（窗口之上的 T 层）阶段读取，
backdrop 不画它们的轮廓；backdrop 只负责 padding 带里的 `background`。
边框宽度与圆角不是配置项：宽度沿用各状态的内置值，圆角统一为容器圆角
（`windowCornerRadius + containerPadding`）。`background` 建议用低 alpha（≤ 0.25）；
浅色桌面下白色边框对比不足时，可以把 `focus.border` 改成 `"#000000"`。

**升级影响。** 焦点底板逐像素不变，不需要改任何配置。旧的 Slot Drag 轮廓窗口已随
`SlotDragFeedback` 退役；这是 Floating overlay 落地前的**过渡状态**：拖动源/目标/悬停
**暂时完全没有轮廓**（只保留你为它们配置的 `background` 底色）。`dragSource` / `dragTarget` /
`dragTargetActive` 的 `border` 值现在就可以写进配置，但只有 overlay 阶段会读取它。

**从 `padding` / `gap` 迁移。** 旧字段不再读取，也不做静默兼容：加载时会在 stderr 打出迁移警告，`padding` 与 `gap` 都会被忽略。迁移方式是：

- 旧 `padding`（Space 边缘内边距）改名为 `spacePadding`；
- 旧 `gap` 换算为 `containerPadding = gap / 2`。

旧默认 `padding = { 12, 12, 12, 12 }`、`gap = 12` 对应新默认 `spacePadding = 6`（四边）、`containerPadding = 6`：窗口间距与屏幕边缘仍是 12，气泡底板和分割把手位置不变；50/50 的窗口矩形逐像素一致，不等分 split 的内部分界线会按 `gap × (2r − 1)` 轻微移动（默认第一槽约 2.8pt）。若只把 `gap` 换成 `containerPadding = 6` 而保留 `spacePadding = 12`，窗口间距仍是 12，但窗口会在朝向屏幕边缘的一侧各缩进 6。

**比例快捷键。** `alt+0` / `alt+=` / `alt+-` 调整焦点平铺窗口与它**直接邻居**之间那条分割线：`layoutRatioCycle` 按 `ratioPresets` 升序循环（最后一个之后回到第一个），`layoutRatioGrow` / `layoutRatioShrink` 按 `ratioStep` 增减。配置值与动作都表示**焦点窗口自己的份额**；当焦点是链中最后一个窗口（位于 Split 的第二个子节点）时，写入的槽位比例自动取反。结果夹在 `0.1..=0.9`。焦点在浮动层、没有焦点、或平铺链只有一个窗口时不写任何窗口，daemon 记一条 Notice 诊断。它们和 `spool action layout profile set` 改的是同一份持久化 Slot Profile，因此重启后仍保留。

配置只在启动时读一次，没有热重载：改完要重启守护进程。`spool config check` 是不碰文件的校验入口，`spool config effective` 展示实际生效的快捷键与动作语义，`spool config reset` 是显式出路（会先备份现有文件）。

字段语义与每条规则的理由见：

- 布局、三态、气泡底板、分割把手、拖拽交换：`.scratch/chain-layout/spec.md`
- 底板状态、优先级、颜色配置与迁移：`.scratch/backdrop-states/spec.md`、`docs/adr/0029-backdrop-is-a-state-indicator.md`
- Manual Reconcile、窗口层序与拖动手势：`.scratch/manual-reconcile/spec.md`
- 方向聚焦、焦点栈、回环策略：`.scratch/focus-navigation/spec.md`
- 浮动层的分类、导航、几何命令、Z 序：`.scratch/floating-layer/spec.md`
- 每 Space 独立树、对账、代理窗口、崩溃安全：`.scratch/space-isolation/spec.md`
- 配置的三种数据前端、发现顺序、回退与 CLI 子命令：`.scratch/drop-lua-config/spec.md`（历史四前端决定见 `.scratch/lua-config/spec.md`）

`loopHz` 是 daemon Engine Loop 的目标频率，不是硬实时保证：空闲 Loop 仍会运行以吸收事实并检查 Dirty Mark，但只有 Dirty Mark 存在且 Gate 开放时才执行完整 AX reconcile。主线程被 reconcile 或系统工作阻塞时，实际频率会下降；Spool 不补帧、不拆分 reconcile，也不积压待执行 Loop。修改后需重启 daemon。

## 代码结构

```text
Sources/
├── SpoolApp/         菜单栏应用入口
├── SpoolAppCore/     菜单、daemon 生命周期与 App 状态管理
└── SpoolIPCClient/   typeshare DTO、RPCValue、UDS client（无 server / 无引擎）
Tests/
└── SpoolAppCoreTests/ App 菜单与最小 IPC client 测试

crates/
├── spool-domain/     纯 Rust 领域模型、Window Chain、Slot Profile、布局、焦点、浮动、对账、恢复
├── spool-config/     JSON/TOML/YAML 前端、唯一校验器与 bundled default.toml
├── spool-ipc/        Rust Local IPC 协议、client/server、跨语言 fixtures
├── spool-platform/   AX / CoreGraphics / SkyLight / AppKit / ScreenCaptureKit adapters（执行 domain presentation specs）
├── spool-daemon/     唯一窗口管理 daemon
├── spool-cli/        Rust CLI 用户面
├── spool-testkit/    共享 fake ports、scripted desktop 与 parity harness（仅 dev-dependency）
└── spool/            唯一 daemon/CLI 可执行入口
```

三份外部参考（不是需求，是实现时对照的上游资料）：

- [i3 浮动窗口机制](docs/reference/i3-floating-windows.md)
- [i3 方向聚焦算法](docs/reference/i3-focus-direction-logic.md)
- [macOS 窗口尺寸约束与实测数据](docs/reference/window-constraints.md)

架构裁决的理由见 [`docs/adr/`](docs/adr/)，项目术语见 [`GLOSSARY.md`](GLOSSARY.md)。

## 灵感来源

可滚动平铺这个思路来自 [Niri](https://github.com/YaLTeR/niri) 与 [PaperWM.spoon](https://github.com/mogenson/PaperWM.spoon)；macOS 窗口管理的底层手法（尤其是那些没写进文档的函数）来自阅读 [yabai](https://github.com/koekeishiya/yabai) 的源码。

Spool 自己的布局模型是每 Space 一条 Window Chain，而不是可滚动条带：窗口挤在一屏里按槽位顺序与比例分配，装不下就降级成代理窗口，而不是把画布往右延长。
