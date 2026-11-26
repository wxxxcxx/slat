# 02 — 布局几何：容器矩形密铺，窗口可用区域内收

Status: resolved
Blocked by: 01
Requires: none

Type: task

## 目标

布局树只算容器矩形；叶容器的窗口可用区域 = 容器矩形四边内收 `containerPadding`。
窗口写入、替身代理与截屏目标都使用可用区域。

## 背景

现在是「Space 内区扣掉 `(n−1) × gap` 再按比例切分」，叶矩形直接当窗口 frame：

- `crates/spool-domain/src/tree.rs:210-221`（扣 `total_gaps`）
- `crates/spool-domain/src/tree.rs:226-244`（`cursor += extent + gap`）
- `crates/spool-domain/src/tree.rs:448-453`（`padded(screen)` + `config.gap`）
- `crates/spool-domain/src/layout.rs:1057-1080`（叶矩形写窗口 / proxy）

## 修复

- `ContainerNode::compute_container_layout(bounding_box)`：按 `ratios` 密铺，不再扣 gap；
  记录每个节点的容器矩形。
- `ContainerTree::compute_container_layout(screen_bounds)`：root = `padded(screen)`，
  其中 `padded` 改用 `space_padding`。
- `ContainerTree::compute_layout(screen_bounds)`：叶节点返回
  `container_rect.inset(container_padding)`（四边，宽高 `max(0)`）；split 节点返回容器矩形
  （供分割把手与比例拖动使用）。
- `compute_layout` 的调用点语义保持「叶 = 窗口 frame」，因此
  `crates/spool-domain/src/layout.rs` 的窗口写入、替身代理、截屏比例无需改接口，
  但变量与文档里的 `container_rect` 应改称 `usable_rect`。
- `insert` / `insert_dwindle` 的方向判定继续用叶的可用区域。
- `minContainerSize` 暂继续约束容器矩形；在 spec 中记录「叶窗口可比 min 小
  `2 × containerPadding`」。

## 测试范围

```shell
cargo test -p spool-domain
cargo test -p spool-daemon
```

覆盖：

- 单窗口：`spacePadding = 6`、`containerPadding = 6` 时窗口 = 旧 `padding = 12` 的结果。
- 两窗口横向 / 纵向：窗口间距 = `2 × containerPadding`，屏幕边缘 = `spacePadding + containerPadding`。
- 嵌套 split：跨层相邻窗口间距同样是 `2 × containerPadding`。
- `containerPadding = 0` 时窗口相接。
- `containerPadding` 大于半个容器时可用区域钳到 0，不出现负宽高。
- 替身代理矩形与截图比例使用可用区域。

## 真机验收

1. 旧配置迁移为 `spacePadding = 6 / containerPadding = 6` 后，窗口 frame 与迁移前逐像素一致。 `待人工验收`
2. 两个窗口之间的可见缝、屏幕四边留白与旧布局一致。 `待人工验收`

## Answer

已实现。`compute_container_layout` 让子容器矩形按 ratios 密铺，不再扣 gap；
`compute_layout` 对叶节点返回容器矩形内收 `container_padding` 的可用区域，对 split
节点保留容器矩形。窗口写入、替身代理与截图继续读叶矩形，因此无需改接口。
新增测试覆盖：相邻窗口距离 = `2 × containerPadding`、嵌套 split 同距、
`containerPadding = 0` 相接、过大时钳到 0、容器矩形无重叠密铺。
`cargo test -p spool-domain` 192 passed，`cargo test -p spool-daemon` 269 passed。
真机项保持 `待人工验收`。
