<div align="center">

# spool

macOS 平铺窗口管理器

</div>

---

## 设计思想

> 这是一个 Vibe Coding 项目：玩 AI 编程的实验场，离实际日用还差很多。能跑，但别拿它替换你的主力窗口管理器。

spool 的设计来自 [dwm](https://dwm.suckless.org/)。

dwm 认为：管理窗口是键盘的工作。焦点移动、交换位置、切换工作区，都通过
一个 Mod 键加一两个键完成，手不用离开主键区，也不用去抓窗口的标题栏。

窗口默认平铺，不留空白。需要时按 `⌥⏎` 把当前焦点窗口最大化到单窗口平铺的可用区域，
其余窗口自动停车并于退出时恢复；个别不适合平铺的窗口扔进浮动层，自己漂着。

spool 把这套思想搬到 macOS 上，用 Rust 实现，并加上了平滑的窗口动画。

## 编译

需要 Rust 工具链。

```shell
git clone https://github.com/wxxxcxx/spool.git
cd spool
./scripts/build
```

首次运行会请求辅助功能权限，在「系统设置 → 隐私与安全性 → 辅助功能」里允许。
另外开启「显示器有独立的空间」，spool 才能按显示器分别跟踪 Space。

## 使用

```shell
.build/product/spool run    # 启动
.build/product/spool status # 状态、权限、托管窗口
spool daemon quit           # 退出
spool daemon toggle         # 暂停/恢复平铺
```

默认快捷键（`⌥` = alt，即 Mod 键，可在配置里改）：

| 动作 | 键 |
| --- | --- |
| 焦点移动 | `⌥H` `⌥J` `⌥K` `⌥L` |
| 交换窗口 | `⌥⇧H` `⌥⇧J` `⌥⇧K` `⌥⇧L` |
| 单窗口最大化（最大化/还原） | `⌥⏎` |
| 切换 macOS 原生全屏 | `⌥⇧⏎` |
| 关闭当前焦点窗口 | `⌥W` |
| 退出前台应用（Finder / Spool 受保护） | `⌥Q` |
| 平铺 ⇄ 浮动 | `⌥F` |
| 调整窗口占比 | `⌥=` `⌥-` `⌥0` |
| 切换 Space | `⌥[` `⌥]`，`⌥1`..`⌥9` |
| 携窗口切 Space | `⌥⇧[` `⌥⇧]`，`⌥⇧1`..`⌥⇧9` |
| 创建 Space | `⌃⌥N` |
| 销毁当前 Space | `⌃⌥⌫` |
| 重排当前 Space | `⌃⌥[` `⌃⌥]` |
| 跨显示器焦点 | `⌃⌥H` `⌃⌥J` `⌃⌥K` `⌃⌥L` |
| 手动对账 | `⌥R` |
| 退出 | `⌃⌥⇧⌘Q` |

配置文件可选（`config.toml` / `config.yaml` / `config.json`），没有就用默认值：

```toml
containerPadding = 6

keys = [
  { chord = "alt+enter", action = "maximize" },
  { chord = "alt+shift+enter", action = "toggleFullscreen" },
  { chord = "alt+w", action = "closeWindow" },
  { chord = "alt+q", action = "quitApp" },
  { chord = "alt+h", action = "focusLeft" },
]
```

---

开发约定见 [AGENTS.md](AGENTS.md)，术语表见 [GLOSSARY.md](GLOSSARY.md)，设计决策见 [docs/adr/](docs/adr/)。
