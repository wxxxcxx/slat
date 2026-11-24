# Spool 容器 padding 规格（容器矩形、可用区域、气泡底板）

> **Status:** `resolved`（确定性实现与测试已落地；真机项见各 ticket 的 `待人工验收`）

## 问题陈述

现在窗口之间的间距由 `gap` 描述：`gap` 既不是窗口的属性，也不是容器的属性，而是
「兄弟容器之间被扣掉的一段距离」。它和 Space Padding 一样都作用在几何上，但读配置的
人无法从 `gap` 看出「窗口实际能用多大」，也无法解释气泡底板为什么要向窗口外扩
`gap / 2`。底板画的其实是「容器留给窗口之外的那圈空间」，而不是「窗口之间的缝」。

owner 决定把描述改成 **每个容器自己的 padding**：

> 现在窗口之间用 Gap 这种描述的话，我感觉不太好。能不能改成每个窗口容器它有个 Padding？
> 这样的话，绘制那个 backdrop 的语义也更清晰。然后窗口实际可用的区域的话，就是容器的
> 大小减去这个 Padding 的区域。算起来也比较方便。

owner 追加更正：既有的 `padding` 是 **Space Padding**，和这里说的容器 padding
不是一个概念，必须并存。

## 决定

1. 既有 `padding`（四边表）**改名为 `spacePadding`**，语义不变：Space / 屏幕边缘的内边距。
2. 新增 `containerPadding`（单个数值，四边统一）：每个容器自己的内边距。
3. `gap` **弃用**：配置不再读取 `gap`；旧值按 `containerPadding = gap / 2` 换算。
4. 旧配置里的 `padding` 与 `gap` 都不做静默兼容，加载时向 stderr 打迁移警告。
5. `backdropSpread` 不再读取：气泡底板固定填满容器的 padding 带，即
   `containerPadding`，不再有独立的外扩量。

## 三个概念

| 概念 | 配置 | 类型 | 默认 | 作用 |
| --- | --- | --- | --- | --- |
| Space Padding | `spacePadding` | 四边表 `{top,bottom,left,right}` | 6 | 屏幕 / Space `visibleFrame` 向内收缩，得到 Space 内区 |
| Container Padding | `containerPadding` | 单个数值（四边统一） | 6 | 每个容器向内收缩，得到窗口可用区域 |
| Gap（已弃用） | ~~`gap`~~ | 单个数值 | ~~12~~ | 旧模型里相邻窗口的完整距离；换算为 `containerPadding = gap / 2` |

默认值取 6 / 6 是为了让开箱视觉与旧默认 `padding = 12`、`gap = 12` 完全一致
（见「换算」一节）。

## 模型

- **Space 内区**：`visibleFrame` 四边各向内收 `spacePadding`。
  证据：`crates/spool-domain/src/tree.rs:783-790`（`padded()`）。
- **容器矩形（container rect）**：布局树只负责算容器矩形。root 容器矩形就是 Space 内区；
  一个 split 把它自己的容器矩形按 `ratios` 切给子容器，**不再扣除任何间隙**。
  相邻容器矩形的边直接相接。
- **窗口可用区域（usable / window rect）**：叶容器的容器矩形四边各向内收
  `containerPadding`。窗口、替身代理、截图目标、交互命中都使用这个矩形。
- **相邻窗口的视觉距离** = `2 × containerPadding`：相邻容器矩形相接，两边各内收一次。
  这个结论对直接兄弟和跨层兄弟都成立，因为容器矩形在每一层都是密铺的。
- **屏幕边缘到窗口** = `spacePadding + containerPadding`。
- **气泡底板（focus backdrop）**：画在容器的 padding 带里，因此底板矩形 = 聚焦叶容器的
  **容器矩形** = 窗口矩形向外扩 `containerPadding`。圆角 =
  `windowCornerRadius + containerPadding`。
- **分割把手**：中心仍落在相邻容器矩形的公共边上，也就是 `2 × containerPadding`
  窗口缝的中点。把手的可见/命中区域仍只是药丸条本身，不是整条缝。

```
visibleFrame
└─ 内收 spacePadding ──► Space 内区
   └─ 密铺（无 gap）──► 各容器矩形 (container rect)
      └─ 叶容器内收 containerPadding ──► 窗口可用区域 (usable rect)

相邻可用区域之间 = 2 × containerPadding
屏幕边缘到可用区域 = spacePadding + containerPadding
气泡底板 = 叶容器矩形（= 可用区域 + containerPadding）
```

## gap 的真实语义（代码证据）

`gap` 的语义是「相邻兄弟容器矩形之间的完整距离」，不是每边内缩：

| 事实 | 证据 |
| --- | --- |
| `LayoutConfig` 同时有 `padding: LayoutPadding` 与 `gap: f64` | `crates/spool-domain/src/config.rs:64-77` |
| `LayoutPadding` 是四边表，默认四边 12 | `crates/spool-domain/src/config.rs:5-22` |
| `gap` 默认 12 | `crates/spool-domain/src/config.rs:79-95` |
| Space 内区 = `visibleFrame − padding` | `crates/spool-domain/src/tree.rs:783-790`，用于 `crates/spool-domain/src/tree.rs:452` |
| split 先从父矩形扣掉 `(n−1) × gap`，再按比例切分 | `crates/spool-domain/src/tree.rs:210-221` |
| 每个子容器前进 `extent + gap`，所以相邻容器矩形之间恰好留 `gap` | `crates/spool-domain/src/tree.rs:226-244` |
| 叶容器矩形被直接写成窗口 frame | `crates/spool-domain/src/layout.rs:1057-1080` |
| 窗口四态判定读同一个矩形 | `crates/spool-domain/src/layout.rs:131-218` |
| `interaction_rect` 就等于写入的窗口 frame | `crates/spool-domain/src/layout.rs:379-385` |
| 分割把手中心 = 左窗右边缘 + `gap / 2` | `crates/spool-domain/src/overlay.rs:124-172` |
| 气泡底板 = 容器矩形四边外扩 `backdropSpread` | `crates/spool-domain/src/focus.rs:148-160` |
| `backdropSpread` 默认 `gap / 2` | `crates/spool-config/src/parse.rs:15-20` |
| 默认配置 `padding` 12 与 `gap` 12 | `crates/spool-config/resources/default.lua:5-6` |

结论：`gap` 已经是「窗口之间的距离」（窗口矩形 = 容器矩形），所以
**`containerPadding = gap / 2`**。

## 换算

设旧配置 `spacePadding_old`（原 `padding`）、`gap_old`，屏幕边缘到窗口为
`spacePadding_old`，相邻窗口距离为 `gap_old`。

新模型下：

- 相邻窗口距离 = `2 × containerPadding` → `containerPadding = gap_old / 2`。
- 屏幕边缘到窗口 = `spacePadding_new + containerPadding`。

### 距离与边缘等价（推荐）

令 `spacePadding_new = spacePadding_old − gap_old / 2`。
旧 `padding = 12`、`gap = 12` → **`spacePadding = 6`、`containerPadding = 6`**。

这保证三件事逐像素相同：**窗口间距 = 12**、**屏幕边缘 = 12**、**气泡底板与把手中心**。
以 1470 宽、两窗口横向、50/50 为例：

| | 旧模型 | 新模型（6 / 6） |
| --- | --- | --- |
| 窗口 1 | `[12, 729]` | `[12, 729]` |
| 窗口 2 | `[741, 1458]` | `[741, 1458]` |
| 窗口间距 | 12 | 12 |
| 屏幕边缘 | 12 | 12 |
| 底板（左窗） | `[6, 735]` | `[6, 735]` |
| 把手中心 | 735 | 735 |

**非 50/50 的 split 不能逐像素等价。** 旧模型先把 `(n−1) × gap` 从父矩形扣掉再乘比例；
新模型先按比例切容器矩形，再对每个窗口收固定的 `2 × containerPadding`。两者的比例基数
不同，公共边会移动：

- 两子 split、左子占比 `r`：公共边移动 `gap × (2r − 1)`。
- 默认 Slot Profile 的第一槽 `r ≈ 0.618`、`gap = 12`：公共边约向大的一侧移动 `+2.8pt`。
- `r = 0.5`：移动为 0，完全一致。

窗口间距与屏幕边缘不受影响；只有不等分 split 的内部分界线会移动最多 `gap`。
若必须保持旧分界线，只能放弃「容器矩形密铺」或给每对兄弟单独补偿，两者都违背本模型。

### 只改 gap、不改 Space Padding

若保留 `spacePadding = 12`，只设 `containerPadding = 6`：

- 窗口间距仍是 12，内部接缝不变；
- 屏幕边缘变成 `12 + 6 = 18`，即每个窗口在朝向屏幕边缘的一侧各缩进 6；
- 窗口整体变窄 6（横向）或变矮 6（纵向）。

### 取舍

| 方案 | `spacePadding` | `containerPadding` | 窗口间距 | 屏幕边缘 | 视觉 |
| --- | --- | --- | --- | --- | --- |
| A（推荐） | 6 | 6 | 12 | 12 | 间距、边缘、底板、把手一致；不等分 split 的公共边最多移 `gap` |
| B（保留旧 Space Padding 值） | 12 | 6 | 12 | 18 | 窗口四周整体向内缩 6 |
| C（保留旧 Space Padding、强行边缘 12） | 12 | 0 | 0 | 12 | 窗口贴合，失去间距，不推荐 |

若旧 `spacePadding_old < gap_old / 2`，公式会得到负数，必须钳到 0，此时无法完全等价
（屏幕边缘至少是 `containerPadding`）。

## 对既有约定的影响

- **ADR-0002（几何只由树与比例决定）**：仍然成立。新的几何输入是
  「树 + ratios + spacePadding + containerPadding」，窗口 min/max 约束仍不参与几何。
- **ADR-0009（几何值类型与配置相邻）**：`LayoutPadding` 保留，只服务于
  `spacePadding`；`containerPadding` 是 `LayoutConfig` 上的标量。
- **ADR-0017（Window Chain + Slot Profile 拥有平铺布局）**：不变。padding 是布局常量，
  不进入 Slot Profile。
- **ADR-0022（分割把手跟随可见 Space）**：不变；把手几何改用容器矩形边界，不再读 `gap`。
- **ADR-0025（替身总是快照 + 徽标）**：不变；替身代理矩形改用窗口可用区域。
- **`.scratch/layout-core/spec.md`**：历史文档。其中 `padding` / `gap` / `backdropSpread`
  的描述由本规格取代。见 ADR-0027。

## 受影响面

| 位置 | 现状 | 新模型 |
| --- | --- | --- |
| 配置解析 | `padding` 表 + `gap` + `backdropSpread` | `spacePadding` 表 + `containerPadding` 数值 |
| 布局写入 | 叶矩形 = 窗口 frame | 叶容器内收后 = 窗口 frame |
| 替身代理 / 截图比例 | 容器矩形 | 窗口可用区域 |
| 分割把手 | 中心 `左窗右缘 + gap/2`；比例分母 `parent − gap` | 中心 = 相邻容器矩形公共边；比例分母 = 父容器矩形主轴长度 |
| Slot Drag 目标 | `interaction_rect`（写入 frame） | 不变（写入 frame 已是可用区域） |
| Focus Backdrop | 窗口矩形 + `backdropSpread` | 叶容器矩形（窗口 + `containerPadding`） |
| `minContainerSize` | 约束窗口矩形 | 仍约束容器矩形；叶子窗口可再小 `2 × containerPadding` |
| 启动日志 / dump | `configGap` | `configContainerPadding`（并可保留 `configSpacePadding`） |
| README / GLOSSARY / ADR | `gap` 词条 | `Container Padding` 词条，`Gap` 标为弃用 |

## 测试范围

只跑受影响的 crate：

```shell
cargo test -p spool-domain
cargo test -p spool-config
cargo test -p spool-daemon
cargo test -p spool --test config_cli
```

真机项在各 ticket 中标记 `待人工验收`。

## 已定决策

- **接受不等分 split 的分界线偏移。** owner 接受约 `2.8pt`（默认第一槽 `r ≈ 0.618`、
  `gap = 12`）的公共边移动，维持「容器矩形密铺 + 每个窗口固定内收」的现模型，不改几何。
  偏移量为 `gap × (2r − 1)`，`r = 0.5` 时为 0；详见「换算」一节。
- **`minContainerSize` 继续约束容器矩形。** 叶子窗口可以比该值小正好
  `2 × containerPadding`（默认 12pt）；字段名与「容器最小尺寸」的语义一致，不改为
  约束窗口可用区域。
- **`backdropSpread` 删除。** 底板按定义填满 `Container Padding` 带；旧全局按未知字段
  忽略，并打迁移警告。

## 验收

1. 旧 `padding = 12`、`gap = 12` 迁移为 `spacePadding = 6`、`containerPadding = 6`
   后，窗口间距、屏幕边缘、气泡底板、分割把手位置与迁移前一致；50/50 split 的窗口矩形
   逐像素一致，不等分 split 的公共边按 `gap × (2r − 1)` 移动。
2. 旧配置里的 `gap` 和 `padding` 都被忽略，并各打一条迁移警告；没有静默兼容。
3. `containerPadding = 0` 时窗口相接，分割把手仍以接缝为中心可操作。
4. 布局、替身、截屏、Slot Drag、分割把手与 Focus Backdrop 都使用正确的矩形类别。
