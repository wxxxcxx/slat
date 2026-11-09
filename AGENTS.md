# Agent Instructions: Spool (Swift + i3wm Refactoring)

本文档为参与 Spool 项目的 AI Agent 提供开发规范与架构指引。

> [!IMPORTANT]
> **当前重构状态**：
> 本项目已由早期的 Rust (PaperWM 风格) 全面转向 **Swift 6 + i3wm 容器树风格** 重构。
> - 旧版 Rust 代码与历史文档已全部归档在 [`archive/`](./archive/) 目录中，**请勿修改 `archive/` 下的代码**（仅作历史参考）。
> - 当前核心技术栈为 **Swift Package Manager (`Package.swift`)**，包含核心库 `SpoolKit` 与主程序 `spool`。

---

## 1. 核心设计文档索引（必读）

在编写任何新功能或修改架构前，请务必先阅读以下五份文档（其中第 5 份是开工前的需求登记）：

1. **[`docs/DESIGN_SPEC.md`](docs/DESIGN_SPEC.md)**：**Spool 架构与交互设计规范（核心蓝图）**
   - 包含容器树（i3wm N-ary Container Tree）设计、Padding/Gap 配置、四态窗口渲染机制、超限同比例缩放截图代理窗口（Overflow Proxy Window）、极小尺寸纯图标代理、Gap 悬浮分割把手（Split Handle）、容器树焦点导航 + Gap 半透明背景高亮底板（Focus Backdrop Aura）、禁止手动拉伸边框及拖拽标题栏交换位置等全部核心规则。
   - **用户配置**：全部 `LayoutConfig` 字段可通过 `~/.config/spool/config.json` 覆盖（每个字段均可省略，未知字段忽略，非法值报错并回退整份默认配置）。加载只发生一次，无热重载。`focusWrapping` 默认 `.off`（有意偏离 i3 的 `on`）。
2. **[`docs/WINDOW_CONSTRAINTS.md`](docs/WINDOW_CONSTRAINTS.md)**：**macOS 窗口尺寸限制与零闪烁探测机制**
   - 详述了如何通过 SkyLight 私有只读接口 `SLSWindowIteratorGetConstraints` 实现 0 闪烁、0 抖动的窗口最小/最大尺寸约束获取，以及按轴解耦（Per-Axis Constraints）处理逻辑。
3. **[`docs/I3_FOCUS_DIRECTION_LOGIC.md`](docs/I3_FOCUS_DIRECTION_LOGIC.md)**：**i3wm 方向聚焦（focus left/right/up/down）判断逻辑**
   - 逐行拆解上游 i3 `get_tree_next` / `tree_next` 的"沿树向父节点冒泡 + 兄弟链表首尾回环"算法、`focus_wrapping` 四档策略、全屏与悬浮窗口分支、跨显示器 `get_output_next` 判据；第 9 节记录 Spool 已按该算法重写方向聚焦后的现状与仍未引入的特性（多显示器、浮动窗口、tabbed/stacked）。
4. **[`docs/I3_FLOATING_WINDOWS.md`](docs/I3_FLOATING_WINDOWS.md)**：**i3wm 浮动窗口管理机制**
   - 浮动标志四态、进/出浮动的九步流程、尺寸约束链、浮动窗口上的方向导航（只响应左右、按 `floating_head` 顺序、无条件回环）、聚焦即置顶、拖动/缩放、跨屏自动改属、sticky 与 scratchpad；第 9 节给出已定稿的 Spool 浮动窗口规格（架构三元组、判定、导航、带轮询与防夹取的几何命令、基于 AXRaise 的倒序 Z 序与 Backdrop 规则）。
5. **[`docs/BACKLOG.md`](docs/BACKLOG.md)**：**已确认但未开工的需求登记**
   - 目前登记：跨屏 / 跨 Space 的窗口迁移（含 macOS `SLSCopyManagedDisplaySpaces` / `SLSMoveWindowsToManagedSpace` 的实测结果与实施顺序）、浮动窗口管理复刻。开工前先读对应条目。

---

## 1.1 写重构任务书的规矩：判据必须可追溯

派发给 agent 的重构任务里，**每一条约束都要能指向一个具名判据**（经典文献、可观察的代码坏味道特征、或本仓库实测数据）。禁止写「不要太大」「依赖别太多」这类凭感觉的数字。

**为什么**：项目早期曾下发过一条「每个新类型最多 2 个注入的闭包」。这个数字没有出处，而且判错了 —— 一个 391 行、3 个依赖的类型是健康的（三个依赖同属一类且归它所有），而一个 194 行、12 个依赖的类型是不健康的（它什么都不拥有）。**数量不是判据，形态才是。**

**可用的判据来源**：

| 判据 | 出处 | 用来判断什么 |
| :--- | :--- | :--- |
| Extract Class 要连字段一起搬 | Fowler, *Refactoring*, 2nd ed., "Extract Class" 机制 | 新类需要用注入闭包反向读旧类字段 → 那次提炼没做完，应先 Move Field |
| Feature Envy（依恋情结） | Fowler, *Refactoring*, 坏味道章节 | 方法主要操作外界数据而非自有数据 → 应 Move Method，而不是加注入通道 |
| Divergent Change（发散式变化） | Fowler, *Refactoring*, 坏味道章节 | 一个类因为多种不相关的原因被修改 → 职责未分离 |
| Inappropriate Intimacy（过度的亲密关系） | Fowler, *Refactoring*, 坏味道章节 | 两个类互相了解对方内部细节 |
| Middle Man（中间人） | Fowler, *Refactoring*, 坏味道章节 | 类只做转发，没有自己的逻辑 |
| SRP：按职责数衡量类大小 | Martin, *Clean Code* ch.10 / SRP 论文 | 类的大小看职责数量，不看行数或依赖数 |
| Efferent Coupling（传出耦合 Ce） | Chidamber & Kemerer 1994 | 只作为**观察指标**，**没有经典阈值**，不可用来设硬性上限 |

**反面判据（不可作为唯一依据）**：类行数上限、注入依赖数上限、方法数量上限。这些可以提示「值得看一眼」，但不能单独用来否决一个设计。

**每个任务书里的硬性约束，都要在括号里标注它的来源**，例如：

> 新类必须拥有它操作的数据（Fowler, Extract Class 机制：搬方法时字段一起搬）。

---

## 2. 项目结构与模块划分

```text
.
├── Package.swift                 # Swift 6 Package 定义
├── Sources/
│   ├── SpoolKit/                 # macOS 基础基础设施库（无感窗口枚举、移动、缩放、0闪烁约束、IPCClient）
│   │   ├── SpoolKit.swift        # 顶层门面 API (Facade)
│   │   ├── OS/                   # 操作系统与底层系统桥接: AccessibilityBridge, SkyLightBridge, Permissions, RPCProtocol, IPCClient
│   │   ├── Models/               # 领域模型: Window, WindowLimits, Geometry, WindowScreenshot, LayoutConfig
│   │   └── WindowManager/        # 窗口枚举与截图: WindowEnumerator, WindowCapture
│   ├── SpoolCore/                # 窗口管理器核心引擎库 (ContainerTree, TilingEvaluator, Overlays, Worker, IPCServer)
│   │   ├── Tree/                 # i3wm 风格 N-ary 容器树 (ContainerNode, ContainerTree)
│   │   ├── Layout/               # 四态评估计算 (WindowTileState, TilingEvaluator)
│   │   ├── UI/                   # 交互与视觉浮层 (FocusBackdropWindow, OverflowProxyWindow, SplitHandleOverlay, DragToSwapOverlay)
│   │   ├── Worker/               # 后台独立截图巡检 (OffscreenSnapshotWorker)
│   │   ├── TilingCoordinator.swift # 桌面平铺核心调度器
│   │   └── IPCServer.swift       # Unix Domain Socket 本地 IPC 服务端
│   ├── spool/                    # 核心守护进程与命令行交互工具 (CLI & Daemon Server)
│   │   ├── main.swift            # CLI 入口与 LPC/RPC 客户端分发
│   │   ├── Server.swift          # 后台 Daemon 运行服务
│   │   └── Version.swift
│   └── SpoolApp/                 # 独立的 macOS 菜单栏状态栏应用程序 (包装 spool / SpoolCore)
│       ├── main.swift            # NSApplication 启动入口
│       └── AppDelegate.swift     # 状态栏菜单 (Status Item) 与通过 LPC/RPC 驱动守护进程
├── Examples/
│   └── OrcaLimitsExample/        # 窗口尺寸限制无感探测示例
└── Tests/
    └── SpoolKitTests/            # 完整单元测试套件 (窗口模型、容器树、四态、LPC/RPC)
```

---

## 3. 核心编码与架构铁律

### 3.1 领域模型纯净性（严禁泄露系统原生类型）
- `SpoolKit` 对外暴露的所有 `public` 接口必须使用封装后的纯 Swift 领域类型：
  - 使用 `Point`、`Size`、`Rect`，严禁在 `public` API 中直接暴露 `CGPoint`、`CGSize`、`CGRect`。
  - 使用 `WindowID`、`ProcessID`、`WindowLayer`，严禁直接暴露 `CGWindowID`、`pid_t`。
  - 统一使用唯一的 `Window` 领域对象，严禁将底层 `AXUIElement` 或 C 指针暴露为 `public`。
  - 底层桥接（如 `AccessibilityBridge`、`SkyLightBridge`）必须保持 `internal`。

### 3.2 零闪烁窗口约束读取
- 获取窗口 `minSize` / `maxSize` 必须走 `SkyLightBridge.queryConstraints` 只读通道，**严禁在获取限制时通过 `AXUIElementSetAttributeValue` 去缩放试探用户窗口**（会导致肉眼可见的窗口抖动）。
- 宽度约束（`minWidth`/`maxWidth`）与高度约束（`minHeight`/`maxHeight`）必须按轴独立判断，正确过滤 `inf` 和 `>= 50000` 的 AppKit 哨兵值。

### 3.3 坐标系约定
- 全局统一使用 **Screen Top-Left（左上角为原点，X 向右递增，Y 向下递增）** 坐标系（与 CoreGraphics / Accessibility 坐标系一致）。
- 若在主程序中使用 `NSWindow`（AppKit 默认左下角原点，Y 向上递增）绘制高亮底板、分割把手或代理窗口，必须在内部视图层做好翻转转换，不要污染领域层的 `Rect`。

### 3.4 构建与测试命令
- 编译项目：`swift build`
- 运行测试：`swift test`
- 运行主程序状态检查：`swift run spool status`
- 运行窗口限制检查示例：`swift run OrcaLimitsExample`

---

## 4. 后台任务的资源边界（2026-11-09 起生效）

派给 agent 的任务书里，凡是会跑长命令、起 daemon、或做真机验证的，**必须显式写清输出边界**。

**为什么**：本项目实测过一次磁盘被写爆 —— 某个 worker 的探测命令把输出重定向到
`/tmp/l5-live.txt`，该文件增长到 **45 GB**，把整机可用空间从 92 GB 压到 116 MB，
导致后续所有写入失败（包括 agent 自己的任务书落盘）。

**硬性要求（写进任务书）**：

1. **禁止无界重定向**：不许写 `cmd > /tmp/x.log` 却不限大小。
   一律加 `| tail -N`、`| head -c <字节>`，或写入后用 `truncate -s <上限>` 截断。
2. **禁止 `tail -f` / 持续追加的日志**：那类写法只会单调增长。
   需要持续观察时，用有限次采样（例如 `for i in $(seq 1 10); do ...; sleep 1; done`）。
3. **探测程序的输出必须有上限**：枚举窗口、打印 AX 属性这类循环，先 `| head -200` 看一眼
   格式对不对，再决定要不要扩大。
4. **真机验证的日志写到固定文件名**，结束时删除。不要留在 `/tmp` 里累积。
5. **任务交付前自己核对一次**：`du -sh /tmp/* 2>/dev/null | sort -rh | head -5`，
   如果有自己产生的大文件，删掉再交付。

**协调者的复核动作**：每轮裁决前跑一次
`df -h /System/Volumes/Data | tail -1`，如果可用空间比上一轮少了 10 GB 以上，先查是谁写的。
