# macOS 窗口尺寸约束：零闪烁探测与实测数据

> **本文用途：平台实测参考，不是 Spool 的需求。**
> Spool 要求的行为写在 `.scratch/layout-core/spec.md`（三态判定与 §3.7 固定尺寸容差）。
> 本文的数据是在本机实测得到的，改动这些数字前必须重新测量。

## 1. 为什么需要窗口尺寸约束

平铺窗口管理器必须知道每个窗口的物理尺寸限制：

- **防止布局塌陷。** 若分配给窗口的尺寸小于应用允许的下界，系统或应用框架会硬性拒绝并强制截断，导致周围窗口产生裂缝或重叠。
- **自动浮动判定。** 不可拉伸的窗口（固定弹窗、关于本机）需要被识别出来并排除在平铺网格之外。

传统做法是"试探缩放法"：短时间内把窗口设成 1×1、读回生效尺寸、再复原。它的缺陷很明确 —— **会在屏幕上产生几毫秒肉眼可见的窗口抖动与闪烁**。本仓库因此禁止这种做法。

## 2. 零闪烁只读方案

走 SkyLight 私有迭代器接口，纯只读，不向目标窗口发送任何尺寸或位置变更指令：

```c
CFTypeRef query = SLSWindowQueryWindows(cid, widsArray, count);
CFTypeRef iterator = SLSWindowQueryResultCopyWindows(query);
while (SLSWindowIteratorAdvance(iterator)) {
    CGSize minSize, maxSize, curSize;
    SLSWindowIteratorGetConstraints(iterator, &minSize, &maxSize, &curSize);
}
```

特性：

1. **0 侵入**：全程只读。
2. **0 闪烁**：耗时微秒级，屏幕无任何形变。
3. **真实外框坐标**：直接返回窗口服务器根据应用的内容最小/最大尺寸换算后的**外框**尺寸，已包含标题栏与系统边框。

## 3. 关键发现：按轴解耦与哨兵值

### 3.1 宽高必须独立判定

对**未做限制的轴**，AppKit 会填入 `inf`（无穷大）或 `100000×100000`（哨兵值）。

以 macOS 系统设置为例，原始返回值：

```text
min = (740.0, 470.0), max = (740.0, inf), cur = (740.0, 906.0)
```

- 若把最大尺寸当作一个整体 `Size` 做 `isFinite` 判定，因为高度是 `inf`，整个判定会失效，从而**错误地丢失 `maxWidth = 740` 这个硬性宽度限制**。
- 正确做法：四个值（minW / minH / maxW / maxH）完全解耦，每轴独立过滤 `inf` 与 `>= 50000`。

### 3.2 结合 Accessibility 识别固定尺寸窗口

完全不可缩放的窗口（如"关于本机"），其 Accessibility 的尺寸属性声明为不可写。此时可判定：

```text
minWidth = maxWidth = currentWidth
minHeight = maxHeight = currentHeight
```

## 4. 常见应用实测数据

| 应用 | Bundle ID | 最小尺寸 | 最大尺寸 | 可缩放 | 特征 |
| --- | --- | --- | --- | --- | --- |
| System Settings | `com.apple.systempreferences` | **740 × 470** | **740 × ∞** | 是 | 宽度锁死 740，高度可无限拉长 |
| About This Mac | `com.apple.SystemProfiler` | **280 × 503** | **280 × 503** | **否** | 完全固定 |
| Visual Studio Code | `com.microsoft.VSCode` | **400 × 270** | ∞ × ∞ | 是 | 保证侧边栏与活动栏最小宽度 |
| Google Chrome（主窗口） | `com.google.Chrome` | **500 × 375** | ∞ × ∞ | 是 | 保障标签栏与网页视口 |
| Orca（Electron） | `com.stablyai.orca` | **600 × 400** | ∞ × ∞ | 是 | Web 技术栈，AppKit 拦截过小缩放 |
| Telegram | `ru.keepcoder.Telegram` | **380 × 584** | ∞ × ∞ | 是 | 保证会话列表与对话面板最低显示 |

**这些数字只用来说明约束的形状（单轴固定、完全固定、双轴自由），不是需要硬编码的值。** 实现必须每次向系统查询，不得内置这张表。

## 5. 对布局求解的指导

### 5.1 自动浮动判定的两个条件

满足任一即应归为浮动：
1. 不可缩放（关于本机、保存/警告对话框）。
2. 两个轴的 `min == max`（固定尺寸面板、部分计算器应用）。

**注意：** 实际实现没有采用这种"从尺寸推断"的做法，而是按窗口自己声明的 subrole 判定。这条理由是因为尺寸推断会把大尺寸的无 subrole 窗口误判为标准窗口。见 `.scratch/floating-layer/spec.md` §2。

### 5.2 单轴固定约束的处理

对系统设置这类 `minWidth == maxWidth == 740` 的窗口：
- **水平切分**：该窗口所在列分配固定的 740px，剩余宽度由其他可拉伸窗口平分。
- **垂直切分**：允许正常上下拉伸（`maxHeight` 无限制）。

**注意：** Spool 的定稿设计**不**这样做 —— 容器几何绝不因窗口约束而改变。固定的 740pt 窗口在窄于 740 的容器里走"居中态"或"代理态"，而不是把那一列撑宽。见 `.scratch/layout-core/spec.md` §1.1 与 ADR-0002。

### 5.3 约束投影

若确实需要按约束钳制（本仓库不采用，见上），做法是用限制对象钳制分配尺寸，防止因分配过小导致框架截断而产生视觉缝隙。
