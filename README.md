<div align="center">

# spool

**macOS 平铺窗口管理器**

键盘驱动 · 平铺 / Monocle / 浮动三态 · 逐帧动画

</div>

---

dwm 的思路：窗口管理用键盘，不用鼠标。
`alt` 是 Mod 键，移动焦点、交换位置、切 Space 都在手边的按键上。

动画：spool 逐帧（60Hz）写窗口位置和尺寸，交换、最大化、进出 Monocle
都是一段连续的动画。窗口装不下目标位置时会被移到屏幕外，屏幕上显示
一张它的截图（替身窗口）飞过去，落地后换回真实窗口。

## 工作流程

```mermaid
flowchart LR
    U["⌨️ 快捷键"] --> C["spool CLI"]
    C -->|"Local IPC"| D["spool daemon<br/>（平铺引擎）"]
    D -->|"AX 逐帧写入"| W["真实窗口"]
    D -->|"截图采集"| S["替身窗口"]
    D -->|"落地换回"| W
    W -->|"窗口生命周期 / 焦点事件"| D
```

替身窗口的飞行与交接：

```mermaid
sequenceDiagram
    participant R as 真实窗口
    participant D as daemon 引擎
    participant P as 替身窗口
    Note over R,D: 布局目标装不下真实窗口
    D->>R: park（瞬时移出屏幕外）
    D->>P: 以实时截图登台
    loop 每帧（60Hz）
        D->>P: 逐帧写位置/尺寸
    end
    Note over P,R: 两端同时起、同时落位
    D->>R: 写入目标矩形
    D->>P: 下场（只隐藏，不销毁）
```

## 安装

需要 macOS 与 Rust 工具链，以及**辅助功能**权限（首次运行会弹授权框；
「系统设置 → 隐私与安全性 → 辅助功能」手动添加也行）。
另外请开启「显示器有独立的空间」，spool 才能按显示器分别跟踪 Space。

```shell
git clone https://github.com/wxxxcxx/spool.git
cd spool
./scripts/build
.build/product/spool run
```

## 快捷键

默认热键一览（`⌥` = alt，即 Mod 键，全部可在配置里改）：

| 动作 | 键 |
| --- | --- |
| 焦点移动 | `⌥H` `⌥J` `⌥K` `⌥L` |
| 焦点首/尾 | `⌥Home` / `⌥End` |
| 交换窗口 | `⌥⇧H` `⌥⇧J` `⌥⇧K` `⌥⇧L` |
| **Monocle**（最大化/还原） | `⌥⏎` |
| 平铺 ⇄ 浮动 | `⌥F` |
| 焦点在两层间跳转 | `⌥G` |
| 调整窗口占比 | `⌥=` / `⌥-` / `⌥0`（循环预设） |
| 切换 Space | `⌥[` / `⌥]`，或 `⌥1`..`⌥9` |
| 携窗口切换 Space | `⌥⇧[` / `⌥⇧]`，或 `⌥⇧1`..`⌥⇧9` |
| 焦点跨显示器 | `⌃⌥H` `⌃⌥J` `⌃⌥K` `⌃⌥L` |
| 手动对账 | `⌥R` |
| 退出 spool | `⌃⌥⇧⌘Q` |

## 命令

```text
spool run       启动 daemon（唯一的引擎宿主）
spool status    查看状态、权限、托管窗口
spool rescue    把所有跑到屏幕外的窗口拉回来
spool config    读取 / 校验配置文件
spool rules     查看生效中的窗口规则

spool action    与运行中的 daemon 交互（focus/swap/layout/space/…）
spool daemon    quit 退出 · toggle 暂停/恢复平铺
```

连不上 daemon 的命令一律以退出码 1 结束并给出统一诊断。

## 配置

配置文件是可选的：没有它就跑内置默认值，spool 也不会自动创建。
`config.toml`、`config.yaml`、`config.json` 皆可，解析成同一份结构。

```toml
# 常用项（节选，全部都有默认值）
containerPadding = 6
layoutTransitionAnimation = true
layoutTransitionDurationMs = 700
spaceSwitchAnimation = "system"

keys = [
  { chord = "alt+enter", action = "maximize" },
  { chord = "alt+h", action = "focusLeft" },
]
```

未知配置键只警告、不报错（`spool config check` 可查）；已知键的类型错误才会阻止加载。

## 常见问题

- **窗口没被管理**：检查辅助功能权限；`spool status` 会直接列出当前托管情况。
- **动画看起来是瞬移**：确认 `layoutTransitionAnimation = true` 且时长非 0。
- **多显示器 Space 混乱**：开启「显示器有独立的空间」后 `⌥R` 对账一次。
- **想暂时关掉平铺**：`spool daemon toggle`，随时再切回来。

---

面向开发与贡献的约定见 [`AGENTS.md`](AGENTS.md)，术语表见 [`GLOSSARY.md`](GLOSSARY.md)，设计决策见 [`docs/adr/`](docs/adr/)。
