# 交付报告：gap → container padding

## 提交

- `7623a997` `docs(container-padding): define container padding and the gap migration`
- `7d52c344` `feat(config): replace gap with container padding`

## 1. gap 的真实语义（改动前代码证据）

`gap` = **相邻兄弟容器矩形之间的完整距离**，不是每边内缩。今天叶容器矩形直接就是窗口
frame，所以它也是相邻窗口之间的完整距离。

| 事实 | 改动前位置 |
| --- | --- |
| `LayoutConfig` 同时有 `padding: LayoutPadding` 与 `gap: f64` | `crates/spool-domain/src/config.rs:64-77` |
| `padding` 是四边表，默认 12 | `crates/spool-domain/src/config.rs:5-22` |
| `gap` 默认 12、`backdrop_spread` 默认 6 | `crates/spool-domain/src/config.rs:79-95` |
| Space 内区 = `visibleFrame − padding` | `crates/spool-domain/src/tree.rs:783-790`，用于 `:452` |
| split 先从父矩形扣 `(n−1) × gap` 再按比例切 | `crates/spool-domain/src/tree.rs:210-221` |
| 子容器每次前进 `extent + gap` | `crates/spool-domain/src/tree.rs:226-244` |
| 叶容器矩形直接写成窗口 frame | `crates/spool-domain/src/layout.rs:1057-1080` |
| 窗口四态判定读同一矩形 | `crates/spool-domain/src/layout.rs:131-218` |
| `interaction_rect` = 写入的窗口 frame | `crates/spool-domain/src/layout.rs:379-385` |
| 分割把手中心 = 左窗右缘 + `gap / 2` | `crates/spool-domain/src/overlay.rs:124-172` |
| 气泡底板 = 窗口矩形外扩 `backdropSpread` | `crates/spool-domain/src/focus.rs:148-160` |
| parser 读 `gap`，`backdropSpread` 默认 `gap / 2` | `crates/spool-config/src/parse.rs:15-20` |
| 默认配置 `padding` 12 / `gap` 12 | `crates/spool-config/resources/default.lua:5-6` |

其余出现位置：`crates/spool-daemon/src/lib.rs:91`（`configGap`）、
`crates/spool-daemon/src/engine_host/interaction.rs:99`（`gap_rect` 诊断）、
`crates/spool-platform/src/system_interaction.rs:312-313`（把手窗口 frame）、
`crates/spool-domain/src/slot_drag.rs:59,114,133-137`（目标矩形）、
README:100-101、GLOSSARY:92-93/183-184/187/191、`.scratch/layout-core/spec.md`
§2/§4.4/§4.7/§5.1-5.2、ADR-0002:7、`.scratch/split-handle-bounds/spec.md`。

结论：`gap` 已经是「窗口之间的距离」，所以 **`containerPadding = gap / 2`**。

## 2. 换算结论与视觉影响

旧 `padding = 12`、`gap = 12`：

```lua
spacePadding = { top = 6, bottom = 6, left = 6, right = 6 }
containerPadding = 6
```

理由：`containerPadding = gap / 2 = 6`；`spacePadding = 旧 padding − containerPadding
= 6`，这样屏幕边缘 = `spacePadding + containerPadding = 12`。

视觉：

- 窗口间距 12、屏幕边缘 12、气泡底板、分割把手中心全部与迁移前一致。
- 50/50 split 的窗口矩形逐像素一致。
- 不等分 split 的内部分界线会移动 `gap × (2r − 1)`；默认第一槽 `r ≈ 0.618` 时约
  `+2.8pt`。这是「容器矩形密铺 + 每个窗口固定内收」的固有结果，无法用单一 padding
  同时保住旧的分界线。
- 若保留 `spacePadding = 12` 只把 `gap` 换成 `containerPadding = 6`：间距仍是 12，
  但窗口在屏幕边缘一侧各缩进 6（边缘变 18）。

owner 的 `~/.config/spool/init.lua` 改成上面的 `spacePadding = 6` / `containerPadding = 6`，
删掉旧的 `padding`、`gap`、`backdropSpread`。旧字段会被忽略并在 stderr 各打一条迁移警告。

## 3. 实现

- 配置：`space_padding`（四边表）+ `container_padding`（数值）；删除 `gap` 与
  `backdrop_spread`；旧全局忽略并告警。
- 几何：容器矩形按 ratios 密铺 Space 内区；叶窗口 = 容器矩形四边内收
  `containerPadding`；split 节点保留容器矩形供交互使用。
- Backdrop：`bubble_rect` = 叶容器矩形；`window_rect` = 可用区域；圆角
  `windowCornerRadius + containerPadding`。
- Interaction：分割把手中心 = 相邻容器矩形公共边，比例分母 = 父容器主轴长度，
  `gap_rect` 改名 `handle_rect`；Slot Drag / Stand-in / 截图继续使用窗口可用区域。
- 配置缺失：`load_startup` 使用 bundled default，**不创建文件或父目录**；
  `spool config reset` 仍写文件。

确定性测试（本轮实际运行）：

- `cargo test -p spool-domain`：192 passed
- `cargo test -p spool-config`：29 passed
- `cargo test -p spool-daemon`：269 passed
- `cargo test -p spool-platform`：73 + 16 passed
- `cargo test -p spool-testkit`：2 passed
- `cargo test -p spool`：7 passed（含 `config_cli` 3）
- `cargo fmt --all --check`、`git diff --check`：通过
- 未运行全量、护栏与真机套件。

## 4. 文档与票据

新建/修订：

- `.scratch/container-padding/spec.md`
- `docs/adr/0027-container-padding-owns-the-gap.md`
- `GLOSSARY.md`：`Container Padding` / `Space Padding` / `Container Rect` /
  `Usable Rect`，`Gap` 标为弃用；改写 Focus Backdrop、Split Handle、Split Handle Bounds
- `README.md`：配置示例、迁移说明、配置文件可选且不自动创建
- `docs/adr/0002-geometry-follows-tree-never-window-constraints.md`：术语更新
- `.scratch/config-file-optional/spec.md` 与 `issues/01-never-auto-create.md`

票据依赖：

- `01` 配置（无前置）
- `02` 布局几何 ← 01
- `03` Backdrop ← 02
- `04` Interaction ← 02
- `05` 文档/账本 ← 03, 04

全部 deterministic 验收已通过；各票真机项保持 `待人工验收`。测试账本无需改动：没有
删除、合并或改名既有 suite 覆盖。

## 5. 已定决策（owner）

1. **接受不等分 split 约 2.8pt 的分界线偏移。** 维持「容器矩形密铺 + 每窗口固定内收」
   的现模型，不改几何。偏移量为 `gap × (2r − 1)`，默认第一槽 `r ≈ 0.618`、`gap = 12`
   时约 `+2.8pt`；`r = 0.5` 时为 0。
2. **`minContainerSize` 继续约束容器矩形。** 叶子窗口可以比最小尺寸小，正好小
   `2 × containerPadding`（默认 12pt）；这与字段名「容器最小尺寸」一致，不改为约束
   窗口可用区域。

两条决策均已写入 `.scratch/container-padding/spec.md` 的「已定决策」一节。实现层面没有
遗留 TODO：改动文件内没有 `TODO` / `FIXME` / `unimplemented!` / `todo!`，旧字段
`gap` / `padding` / `backdropSpread` 只保留在迁移警告与测试样例中。
