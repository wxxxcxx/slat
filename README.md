<div align="center">

# spool

macOS 平铺窗口管理器

键盘 · 平铺 / Monocle / 浮动 · 动画

</div>

---

## 为什么再做一遍

我用过 dwm。dwm 教会我的事情很简单：管理窗口是键盘的工作。按 `alt+H` 焦点向左，
`alt+shift+L` 交换两个窗口，整个过程手不离开主键区，也不用去找窗口的标题栏去拖。

macOS 上一直没有一个这样的东西。Amethyst 之类离 dwm 的手感差得远，动画更是基本没有。
所以 spool 就做三件事：

**用键盘管窗口。** `alt` 当 Mod 键，和 dwm 的 `mod` 一样。焦点、交换、切 Space、
调比例，全是一两个键的事。

**平铺，但允许例外。** 平铺是默认。按 `alt+enter` 进 Monocle——整个 Space 只留焦点窗口，
和 dwm 的 monocle 一样。某个窗口就是不适合平铺（比如小工具面板）？`alt+F` 扔进浮动层，
它自己漂着，不占网格。

**动画是真的。** 这是最花功夫的部分，值得解释一下。

## 动画是怎么做出来的

先说问题。macOS 没有给窗口管理器提供"把窗口从 A 动画到 B"的接口。你只有两个选择：
要么直接把窗口写到目标位置（瞬移），要么让系统自己慢慢挪（不可控）。

spool 的做法是自己当动画引擎：每秒 60 帧算出窗口当前应该在的位置，一帧一帧写进去。
700 毫秒的动画就是 40 多次写入，交换、最大化、进出 Monocle 都走这一条路。

这里还有一个绕不开的麻烦：有些窗口改不了那么小（比如系统设置有最小尺寸限制），
或者两个窗口交换时位置中途放不下。硬写会得到一个错位的窗口。

spool 的解法是替身窗口（stand-in）：先把真实窗口移出屏幕，然后在屏幕上放一张它的截图，
让这张截图去飞。飞到位了，把真实窗口写在终点上，截图退场。你在屏幕上看到的是
连续的动画，而每个 AX 写入都是合法的落位。

替身窗口只隐藏、不销毁，真实窗口销毁它才销毁。这样它下次登台时截图还在。

```mermaid
sequenceDiagram
    participant R as 真实窗口
    participant D as spool 引擎
    participant P as 替身窗口
    Note over R,D: 目标位置装不下真实窗口
    D->>R: 移到屏幕外
    D->>P: 截图登台
    loop 60Hz
        D->>P: 每帧写位置和尺寸
    end
    D->>R: 写在终点
    D->>P: 隐藏
```

整体结构：

```mermaid
flowchart LR
    K["快捷键"] --> C["spool CLI"]
    C -->|"本地 socket"| D["spool daemon"]
    D -->|"AX 写窗口"| W["真实窗口"]
    D -->|"截图"| S["替身窗口"]
    W -->|"窗口事件"| D
```

daemon 是唯一的引擎宿主，CLI 只是往 socket 发命令。这样菜单栏 App、脚本、
命令行看到的是同一份状态，也不存在两个进程抢着写窗口的问题。

## 安装

需要 Rust 工具链。首次运行会请求辅助功能权限，在「系统设置 → 隐私与安全性 → 辅助功能」
里允许即可。另外把「显示器有独立的空间」打开，spool 才能按显示器分别跟踪 Space。

```shell
git clone https://github.com/wxxxcxx/spool.git
cd spool
./scripts/build
.build/product/spool run
```

## 快捷键

`⌥` = alt，也就是 Mod 键。全部可以在配置里改。

| 动作 | 键 |
| --- | --- |
| 焦点移动 | `⌥H` `⌥J` `⌥K` `⌥L` |
| 焦点首/尾 | `⌥Home` / `⌥End` |
| 交换窗口 | `⌥⇧H` `⌥⇧J` `⌥⇧K` `⌥⇧L` |
| Monocle（最大化/还原） | `⌥⏎` |
| 平铺 ⇄ 浮动 | `⌥F` |
| 焦点在两层之间 | `⌥G` |
| 调整窗口占比 | `⌥=` / `⌥-` / `⌥0` |
| 切换 Space | `⌥[` `⌥]`，`⌥1`..`⌥9` |
| 携窗口切 Space | `⌥⇧[` `⌥⇧]`，`⌥⇧1`..`⌥⇧9` |
| 跨显示器焦点 | `⌃⌥H` `⌃⌥J` `⌃⌥K` `⌃⌥L` |
| 手动对账 | `⌥R` |
| 退出 | `⌃⌥⇧⌘Q` |

## 命令

```text
spool run       启动 daemon
spool status    状态、权限、托管的窗口
spool rescue    把跑到屏幕外的窗口拉回来
spool config    读取 / 校验配置
spool rules     查看窗口规则

spool action    与运行中的 daemon 交互（focus/swap/layout/space/…）
spool daemon    quit 退出，toggle 暂停/恢复平铺
```

连不上 daemon 时命令退出码为 1，并给出同样的诊断信息，方便脚本判断。

## 配置

配置文件可有可无：没有它就用内置默认值，spool 也不会自作主张帮你生成一个。
格式随意——`config.toml`、`config.yaml`、`config.json` 都行，反正最后都解析成同一份结构。

```toml
containerPadding = 6
layoutTransitionAnimation = true
layoutTransitionDurationMs = 700

keys = [
  { chord = "alt+enter", action = "maximize" },
  { chord = "alt+h", action = "focusLeft" },
]
```

写错了键名不致命：spool 只打个警告然后继续加载剩下的配置（`spool config check` 能查）。
只有已知键的类型写错才会拒绝加载。这么做是因为配置里大部分键是风格偏好，
一个拼写错误不该让整个窗口管理器起不来。

## 常见问题

- **窗口没被管理**：看辅助功能权限给了没有；`spool status` 会列出当前托管情况。
- **动画是瞬移**：检查 `layoutTransitionAnimation` 是不是 `true`、时长是不是 0。
- **多显示器 Space 乱了**：开「显示器有独立的空间」，再按 `⌥R` 对账。
- **暂时不想平铺**：`spool daemon toggle`，想用的时候再切回来。

---

开发约定见 [AGENTS.md](AGENTS.md)，术语表见 [GLOSSARY.md](GLOSSARY.md)，设计决策见 [docs/adr/](docs/adr/)。
