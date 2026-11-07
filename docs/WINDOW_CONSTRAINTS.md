# macOS 窗口尺寸限制与无感探测机制

本文档总结了在 macOS 上获取窗口**最小尺寸（Min Size）**与**最大尺寸（Max Size）**的底层技术方案、关键发现、常见应用实测数据，以及在 i3wm 风格平铺窗口管理器中的具体布局策略。

---

## 1. 背景与核心挑战

在构建 macOS 平铺窗口管理器（如 i3wm 风格）时，准确知晓每个窗口的物理尺寸限制至关重要：
- **防止布局塌陷**：平铺树在均分屏幕空间时，若分配给窗口的尺寸小于应用允许的下界，系统或应用框架（AppKit/Electron）会硬性拒绝并强制截断尺寸，导致周围窗口产生裂缝或重叠。
- **自动浮动决策（Auto-Floating）**：很多 macOS 窗口（如固定弹窗、关于本机）不可拉伸，需要自动判定为浮动窗口，而非强行并入平铺网格。

传统方案中常采用“试探缩放法（Resize Probing）”，即短时间内尝试将窗口设为 `1x1` 再读取生效尺寸并复原。这种方案存在严重缺陷：**会导致屏幕上产生几毫秒肉眼可见的窗口抖动与闪烁（Flicker）**，用户体验较差。

---

## 2. 零闪烁（Zero-Flicker）只读提取方案

在 `SpoolKit` 中，我们采用了**纯只读、无闪烁、用户 0 感知**的 WindowServer 约束提取方案：

通过 SkyLight 私有迭代器接口：
```c
CFTypeRef query = SLSWindowQueryWindows(cid, widsArray, count);
CFTypeRef iterator = SLSWindowQueryResultCopyWindows(query);
while (SLSWindowIteratorAdvance(iterator)) {
    CGSize minSize, maxSize, curSize;
    SLSWindowIteratorGetConstraints(iterator, &minSize, &maxSize, &curSize);
}
```

### 方案特性
1. **0 侵入**：全程只读，不向目标窗口发送任何尺寸或位置变更指令。
2. **0 闪烁**：耗时微秒级，屏幕无任何形变与抖动。
3. **真实外框坐标**：直接返回由 WindowServer 根据 AppKit `contentMinSize`/`contentMaxSize` 转换后的外框尺寸（已包含标题栏与系统边框）。

---

## 3. 关键发现：按轴解耦与哨兵值处理

在实际深入排查 `System Settings`（macOS 系统设置）等窗口时，我们获得了以下关键发现：

### 3.1 宽度与高度必须独立判定（Per-Axis Constraints）
底层 `SLSWindowIteratorGetConstraints` 返回的三元组中，对于**未做限制的轴**，AppKit 会填入 `inf`（无穷大）或 `100000x100000`（哨兵值）。

以 **macOS 系统设置（System Settings）** 为例，其原始返回值为：
```text
min = (740.0, 470.0), max = (740.0, inf), cur = (740.0, 906.0)
```
- 如果将 `maxSize` 作为一个整体 `Size` 进行 `isFinite` 判定，因为高度是 `inf`，就会导致整个最大限制判定失效，从而**错误地丢失了 `maxWidth = 740` 这个硬性宽度限制**！
- **正确做法**：将 `minWidth`、`minHeight`、`maxWidth`、`maxHeight` 完全解耦，每一轴独立过滤 `inf` 和 `>= 50000` 的哨兵值。

### 3.2 结合 Accessibility 进行固定尺寸窗口识别
对于完全不可缩放的窗口（如“关于本机”），Accessibility 的 `AXSize` 属性会声明为不可写（`isResizable == false`）。
此时可直接判定其约束为：
$$\text{minWidth} = \text{maxWidth} = \text{currentWidth}$$
$$\text{minHeight} = \text{maxHeight} = \text{currentHeight}$$

---

## 4. 常见应用窗口实测数据

使用 `SpoolKit` 实测当前主流应用的窗口约束数据汇总如下：

| 应用名称 | 进程 / Bundle ID | 最小尺寸限制 (`min`) | 最大尺寸限制 (`max`) | 可缩放性 (`isResizable`) | 窗口特征分析 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **System Settings (系统设置)** | `com.apple.systempreferences` | **`740 x 470`** | **`740 x 无限`** | 是 | **宽度固定锁死在 740**，高度允许垂直无限拉长 |
| **About This Mac (关于本机)** | `com.apple.SystemProfiler` | **`280 x 503`** | **`280 x 503`** | **否** | **完全固定尺寸**，系统禁止缩放 |
| **Visual Studio Code** | `com.microsoft.VSCode` | **`400 x 270`** | 无限 x 无限 | 是 | 编辑器窗口，保证侧边栏与活动栏最小物理宽度 |
| **Google Chrome (主网页窗口)** | `com.google.Chrome` | **`500 x 375`** | 无限 x 无限 | 是 | 保障顶部标签栏与核心网页视口可用性 |
| **Orca (Electron 窗口)** | `com.stablyai.orca` | **`600 x 400`** | 无限 x 无限 | 是 | Web 技术应用，底层 AppKit 拦截过小缩放 |
| **Telegram** | `ru.keepcoder.Telegram` | **`380 x 584`** | 无限 x 无限 | 是 | 保证左侧会话列表与对话面板最低物理显示要求 |

---

## 5. 在 i3wm 平铺管理重构中的应用指导

上述实测发现对后续构建 i3wm 风格的容器树（Container Tree）与布局求解器具有直接指导意义：

### 5.1 自动浮动规则（Auto-Floating Rule）
平铺窗口管理器的核心体验之一是“合理的自动浮动”。满足以下任一条件的窗口应当自动归类为浮动容器（Floating）：
1. **`isResizable == false`**：如“关于本机”、弹出的保存/警告对话框。
2. **`minWidth == maxWidth && minHeight == maxHeight`**：如固定尺寸面板、部分计算器应用。

### 5.2 单轴固定约束的平铺处理（Fixed-Axis Tiling）
如 `System Settings`（`minWidth == maxWidth == 740`）：
- **水平切分（Horizontal Split）**：在水平排列的容器行中，该窗口所在列应当被分配固定的 `740px`，剩余的屏幕宽度再由其他自由拉伸窗口平分。
- **垂直切分（Vertical Split）**：允许正常上下拉伸（因为其 `maxHeight = none`）。

### 5.3 布局求解器的约束投影（Tree Solver Clamp）
在树形布局算法计算分配给各子容器的矩形时，必须通过 `limits.clamp(proposed)` 进行边界校验：
```swift
let finalSize = window.limits.clamp(allocatedSize)
```
防止因分配过小空间导致 AppKit 截断而产生视觉缝隙。
