<div align="center">

# Spool

macOS 平铺窗口管理器

</div>

Spool 把窗口放进一棵 i3 风格的容器树：树的形状决定屏幕怎么切分，比例决定每个容器分到多少。窗口自身的尺寸限制只影响它的渲染方式，不影响几何 —— 装不下的窗口降级为代理，网格绝不因此错位。

- **容器树布局**：任意层嵌套的横/纵向分割，比例绑在槽位上，交换窗口后比例留在原地。
- **四态渲染**：Normal / Centered / Snapshot Proxy / Icon-Only Proxy。装不下就显示同比例缩放的截图，太小的容器退化为应用图标。
- **零闪烁约束读取**：通过 SkyLight 只读接口取窗口的最小/最大尺寸，不靠试探缩放，屏幕不会抖。
- **方向聚焦**：照抄 i3 的 `get_tree_next` 树遍历，四档回环策略（`off` / `on` / `force` / `workspace`），默认 `off`。
- **浮动层**：与容器树并列的扁平列表，左右导航、`AXRaise` 倒序抬升的 Z 序、独立于平铺层的焦点归属。
- **每 Space 一棵树**：macOS 接管 Space 的拓扑与可见性，Spool 为每个原生 Space 维护独立的容器树与对账节拍。
- **Manual Reconcile**：执行 `spool reconcile` 或按 `⌥⌘R`，对所有 Known Space 做内存成员对账，并对全部 Visible Space 完成布局与真实窗口写入，同时保留现有容器树与比例。
- **Lua 配置**：`~/.config/spool/init.lua`，字段直接写成全局变量，`keys` 表列出快捷键。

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
run               启动核心守护进程（默认）
status            查看 daemon version/schema、权限、显示器/Space 与受管窗口事实
focus <dir>       left | right | up | down | parent | child | next | prev
focus floating    焦点移入浮动层（最近使用的那一个）
focus tiling      焦点移回平铺层
move <dir>        浮动窗口向指定方向移动 20px
resize <dir>      浮动窗口向指定方向扩展/收缩 20px
reconcile         请求一次 Manual Reconcile，修正系统事实并保留现有布局
toggle            开启 / 暂停平铺管理
toggleFloating    焦点窗口在容器树与浮动层之间切换
rescue            把所有离屏窗口召回屏幕中央
swap <dir>        与指定方向上最近的 Tiling Container 交换完整子树
swap <id1> <id2>  按 ContainerID 交换两个互不包含的 Tiling 子树
tree [--json]     查看 Space、Display、ContainerID、焦点与容器结构
space switch <t>  切换 Focus Display 的 Space：next | prev | <space-id>
space move <t>    把 Focused Container 移到 Space；可选 --follow
display focus <t> 切换 Focus Display：left | right | up | down | <display-id>
display move <t>  把 Focused Container 移到显示器；可选 --follow
layout <orient>   翻转焦点容器的朝向链：horizontal | vertical
quit              优雅终止守护进程（先把停放窗口移回屏幕）
rpc <method> [k:v] 直接发一条 JSON-RPC 请求
config path       打印配置文件路径
config check      求值配置但不碰任何文件
config effective  打印当前生效的配置路径与解析后的快捷键
config reset      备份当前配置并替换为内置默认
config show       打印内置默认配置
```

地址是本地 Unix Domain Socket；`rpc` 是逃生口，也是补命令之前的临时手段。`spool reconcile` 与默认的 `⌥⌘R` 请求同一次 Manual Reconcile。

Manual Reconcile 分两段执行：**Global Membership Reconcile** 遍历全部 Known Space，只修正树、浮动层与缓存成员，不写不可见 Space 的真实窗口；**Visible Full Reconcile** 再对每块显示器当前显示的 Space 计算并写入几何。暂停平铺时不会运行这两段，Session Window Set 轮询也会停止；恢复时先重新建树，再重新启动轮询。

## 配置

配置文件是 `~/.config/spool/init.lua`。全部字段都可以省略，省略的取内置默认；顶层未知字段被忽略，但 `keys` 条目里的未知字段会报错；任何一处的值非法都会让**整份配置**回退到内置默认，并在 stderr 打一行带行号的错误。

```lua
padding = 12
gap = 12
loopHz = 60                        -- target loop cadence, 1-120 integer; default 60
windowCornerRadius = 10
focusWrapping = "off"            -- off | on | force | workspace
offscreenCorner = "bottomRight"  -- bottomLeft | bottomRight | left | right
snapshotRefreshIntervalMs = 500

minContainerSize = { width = 80, height = 80 }
iconOnlyThreshold = { width = 200, height = 150 }

keys = {
  { chord = "alt+r", action = "reconcile" },
  { chord = "alt+h", action = "focusLeft" },
  { chord = "alt+l", action = "focusRight" },
  { chord = "alt+k", action = "focusUp" },
  { chord = "alt+j", action = "focusDown" },
  { chord = "alt+p", action = "focusParent" },
  { chord = "alt+c", action = "focusChild" },
  { chord = "alt+t", action = "toggleTiling" },
  { chord = "alt+f", action = "focusFloating" },
  { chord = "alt+g", action = "focusTiling" },
  { chord = "alt+v", action = "toggleFloating" },
  { chord = "alt+q", action = "quit" },

  -- Swap the focused window with the nearest window in that direction.
  { chord = "alt+shift+h", action = "swapWindow", direction = "left" },
  { chord = "alt+shift+l", action = "swapWindow", direction = "right" },
  { chord = "alt+shift+k", action = "swapWindow", direction = "up" },
  { chord = "alt+shift+j", action = "swapWindow", direction = "down" },
}
```

配置只在启动时读一次，没有热重载：改完要重启守护进程。`spool config check` 是不碰文件的校验入口，`spool config effective` 展示实际生效的快捷键与动作语义，`spool config reset` 是显式出路（会先备份现有文件）。

字段语义与每条规则的理由见：

- 布局、四态、气泡底板、分割把手、拖拽交换：`.scratch/layout-core/spec.md`
- Manual Reconcile、窗口层序与拖动手势：`.scratch/manual-reconcile/spec.md`
- 方向聚焦、焦点栈、回环策略：`.scratch/focus-navigation/spec.md`
- 浮动层的分类、导航、几何命令、Z 序：`.scratch/floating-layer/spec.md`
- 每 Space 独立树、对账、代理窗口、崩溃安全：`.scratch/space-isolation/spec.md`
- 配置的路径、沙箱、回退、CLI 子命令：`.scratch/lua-config/spec.md`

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
├── spool-domain/     纯 Rust 领域模型、容器树、布局、焦点、浮动、对账、恢复
├── spool-config/     Lua 配置与唯一 bundled default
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

Spool 自己的布局模型是 i3 的容器树，不是可滚动条带：窗口挤在一屏里按树形与比例分配，装不下就降级成代理窗口，而不是把画布往右延长。
