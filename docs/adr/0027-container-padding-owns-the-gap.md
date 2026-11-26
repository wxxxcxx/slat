# 容器 padding 拥有间隙：容器矩形密铺，窗口可用区域向内收

窗口之间的间距长期由 `gap` 描述。`gap` 不是窗口或容器的属性，而是「布局切分时从父矩形
里扣掉的兄弟间距」，窗口矩形直接等于切分后的容器矩形。于是同一段视觉空白需要两个概念
解释：布局用 `gap`，聚焦气泡底板又用 `backdropSpread = gap / 2` 向窗口外扩。用户看到
的「窗口实际有多大」无法从任何单个配置值读出来。

决定改成 **每个容器自己的 padding**：

- 布局树只计算**容器矩形**。root 容器矩形是 Space 内区（`visibleFrame` 收
  `spacePadding`），split 把自己的容器矩形按 `ratios` 密铺给子容器，不再扣除间隙。
- 每个容器有统一的四边 **`containerPadding`**。叶容器的窗口可用区域（usable rect）=
  容器矩形向内收 `containerPadding`。
- 相邻窗口的视觉距离因此恒为 `2 × containerPadding`；屏幕边缘到窗口为
  `spacePadding + containerPadding`。
- 聚焦气泡底板画在 padding 带里，所以底板矩形 = 聚焦叶容器的容器矩形，不再需要
  `backdropSpread`。
- `gap` 弃用，`containerPadding = gap / 2`。既有 `padding` 改名为 `spacePadding`，
  语义不变。

旧默认 `spacePadding = 12 / gap = 12` 映射到新默认 `spacePadding = 6 /
containerPadding = 6`：窗口间距、屏幕边缘、底板和把手位置一致；50/50 split 的窗口矩形
逐像素一致，不等分 split 的公共边按 `gap × (2r − 1)` 移动（默认第一槽约 `+2.8pt`），
因为旧模型从父矩形先扣 gap 再乘比例，新模型先切容器再固定内收。

## 考虑过的方案

- **把 `gap` 直接改名为 `padding`**：否决。既有 `padding` 已经是 Space Padding
  （四边表，屏幕边缘内距），两者不是同一个概念；直接改名会让用户配置里的两个字段
  互相覆盖，且丢掉四边独立配置的能力。
- **让 `padding = gap`（把 gap 当每边内缩）**：否决。代码证明 `gap` 是相邻容器矩形的
  完整距离（`tree.rs:210-221` 扣 `(n−1) × gap`，`tree.rs:226-244` 前进
  `extent + gap`），不是每边内缩；若取 `padding = gap`，窗口间距会翻倍成 24。
- **保留 `backdropSpread` 独立配置**：否决。底板表示「容器留给窗口之外的空间」，它的
  宽度按定义就是 `containerPadding`；保留第二个旋钮会让底板与 padding 带脱节。
- **在 split 的每一层再内收一次 padding**：否决。那会在嵌套 split 处叠加 padding，
  同一层级的窗口间距不再一致，也无法把旧几何逐像素迁移过来。padding 只在叶容器决定
  窗口可用区域时生效一次。
- **静默忽略旧 `gap` / `padding`**：否决。旧配置会突然变紧或失去自定义值，必须向
  stderr 打迁移提示。

## 后果

- `LayoutConfig` 新增 `space_padding: LayoutPadding` 与 `container_padding: f64`，
  删除 `gap` 与 `backdrop_spread`。旧 `padding` / `gap` / `backdropSpread` 全局被忽略，
  加载时各打一条迁移警告；不做静默兼容。
- 窗口写入、替身代理、截图目标、Slot Drag 命中、Stand-in `interaction_rect` 全部改用
  窗口可用区域；布局树与 Focus Backdrop 使用容器矩形。
- 分割把手中心改为相邻容器矩形的公共边；比例拖动的分母改为父容器矩形的主轴长度，
  像素响应与旧实现一致，但 ratio 数值的定义更直接。
- `minContainerSize` 继续约束容器矩形，因此叶窗口可以比它小
  `2 × containerPadding`；这是本 ADR 接受的语义偏移，若需要按窗口约束再在后续修订。
- 默认间距与屏幕边缘不变（`spacePadding = 6`、`containerPadding = 6`）；不等分 split
  的内部分界线会按比例轻微移动，这是容器密铺模型的固有结果。只把 `gap` 换成
  `containerPadding = 6` 而保持 `spacePadding = 12` 的用户，窗口会在屏幕边缘一侧
  各缩进 6。
- 与 ADR-0002 一致：窗口 min/max 约束仍只参与四态判定，不参与容器几何。
  见 `.scratch/container-padding/spec.md`。
