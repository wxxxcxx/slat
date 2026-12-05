# Spool Split Divider 规格（调比分割线：全长覆盖、默认透明、hover 显形）

> **Status:** `ready-for-agent`（Ticket 01 已落地在 `spool-domain`；Ticket 02/03 已落地，但载体在 Ticket 04 从 Underlay 迁到 Overlay，见 `docs/adr/0045-split-divider-moves-to-overlay-with-visible-shape.md`）

## 问题陈述

调比分割线（`Split Divider`，旧名 Split Handle）现在被画成接缝正中一小段药丸：
几何来自 `crates/spool-domain/src/overlay.rs` 的 `handle_thumb_max_length = 64.0` 与
`handle_thumb_fraction = 0.5`，也就是「共享边的一半，最多 64pt」。这带来三个问题：

1. **命中率低**：整条接缝上只有中间那一小段能抓。窗口一高（比如 1440pt 的两列），
   用户必须精确找到中间 64pt，接缝的其余部分完全不可拖。
2. **看不出这是控件**：药丸常驻可见，一直在两条窗口之间露一块白，安静态也在抢视线；
   它想表达「这里可以拖」，却既不够大也不够安静。
3. **视觉与语义不一致**：它自称「分割线」，画出来却是把手；用户看到的是接缝本身，
   能拖的却是接缝中间的一小块。

## 解决方案

把控件从「中间一小段药丸」改成「整条接缝上的一根线」：

- **长度**：铺满整条接缝的可用长度（`available_length`），不再有 64pt 上限，也不再取一半。
- **热区**：跨接缝 `max(gap, 8pt)`，居中于接缝。`Container Padding = 0` 时窗口相接，
  热区仍然存在（8pt 下限），只是两侧各盖住窗口 4pt。
- **视觉线宽**：`min(gap.max(4pt), 8pt)`。默认 `Container Padding = 6pt`（窗口间距 12pt）
  时正好 8pt；间距更大时不再变粗，避免变成一块板。
- **三态**：Idle 全透明（`alpha = 0`）、Hover 半透明（`alpha = 0.6`）、
  Dragging 高亮（`alpha = 0.9`）。
- **显现节奏**：进入 **0ms**（指针落在未被遮挡的热区像素上就立即显形），
  退出 **120ms**（离开后延迟隐藏，快速划回不闪烁）。
- **遮挡**：只有未被任何窗口（含浮窗与其他 `Normal` 层窗口）覆盖的热区像素能显形、
  能换光标、能接收点击；完全被遮挡时不显形、不变光标、点击穿透给上方窗口。
  只要还有一小段未遮挡，移入该段就能显形并拖动。

层级：**控件住在 Floating Overlay**（ADR-0045）。最初的裁定是「层级不动、控件留在
Underlay（`BelowNormal(1)`）、由真实窗口自然遮挡」，实测推翻了它：

1. **Underlay 在正常窗口之下，接缝两端归旁窗的 resize 边缘。** 8pt 热区的边缘部分正好落进
   macOS 窗口边缘的抓取带，点击被那个窗口拿走——热区边缘系统性失守。
2. **画在 Underlay 上的线被它分隔的两个窗口盖住。** 窗口贴边时线完全看不见，
   「默认透明、hover 显形」的控件在显形时也看不见，显形就白花了。

因此控件迁到 Overlay，并用 ADR-0043 验证过的两条约束压住「线在窗口之上」的代价：
**显形才画**（`Idle` 不建图层）与**只对可达像素装 input shape**（形状是各成员
`visible_rects` 的并集，静止时为空，整窗穿透）。被判据化的迁移条件、并集规则、
逐段裁剪理由见 `docs/adr/0045-split-divider-moves-to-overlay-with-visible-shape.md`。

## 用户故事

1. 我把两列窗口调成 3:7。接缝有 1400pt 高，我在离顶边 200pt 的地方想把它拉回 5:5——
   现在鼠标一落到接缝上就出现细线，按住就能拖；以前必须先去中间找那一小段白条。
2. 我只想看清窗口内容。鼠标离得远的时候，两条窗口之间什么都没有，只剩 12pt 的空隙；
   以前那里常驻一块白药丸。
3. 我在接缝上放了一个浮窗，盖住下半段。我把鼠标放到上半段未遮挡的部分，分割线照样
   显形、照样能拖；把浮窗拖到整条接缝上之后，鼠标划过接缝不再出现线条，点击也直接落到
   浮窗上——分割线不会抢浮窗的点击。
4. 我按住分割线拖动时，这条线比悬停时更亮，配合整块区域的 `splitResize` 高亮，
   一眼能看出「正在调整比例」。松手后线条回到悬停或隐藏。

## 实现决策

1. **几何放在 domain，绘制留在 platform**。接缝矩形、热区厚度、线宽、遮挡差集与状态机
   都是纯数据，放在 `crates/spool-domain/src/overlay/`；平台只把显式 `PresentationSpec`
   映射成 AppKit 原语，不重新硬编码视觉常量（`AGENTS.md` 的分层约束）。
2. **热区厚度由 `Container Padding` 推出，不读旧的 `gap` 配置**。父容器里两个子容器矩形
   密铺、叶窗口各自内收 `container_padding`，所以相邻窗口的可见距离恒为
   `2 × container_padding`；`seam_gap` 就按这个公式算。
3. **接缝坐标取两个子容器的公共边中点**，而不是任一子容器的边。嵌套 split 时两侧容器
   高度可能不同，公共边是两者的交集，中点才是真正的缝。
4. **状态机是纯函数式的**，每个方法都接收事件时间 `now`，不读 `Instant::now()`。
   这样 0ms / 120ms 的节奏可以单测锁定，不用 sleep。
5. **遮挡差集复用 `visible_rect_difference`**（`crates/spool-domain/src/slot_drag/occlusion.rs`），
   与 Slot Drag Handle 的显形裁决同源，避免两套遮挡语义。
6. **旧的 `handle_thumb_*` 字段已经删除**（Ticket 02 完成）：`crates/spool-platform/src/underlay/plan.rs`
   的 `split_handle_pill_rect` 一并删除，线的矩形与状态全部来自 `SplitHandlePlacement`
   （`handle_rect`、`seam_gap`、`state`）。Ticket 03 只把 `state` 从几何默认的
   `Idle` 覆写成 daemon 的 hover/drag 裁决，平台不再自己推导状态。
   Ticket 04 之后 `crates/spool-platform/src/underlay/plan.rs` 只剩 `UnderlayPlan` 与
   `panel_frame`（纯 band 并集），`HandlePlan` 与 `handle_z` 已删除；线几何在
   `crates/spool-platform/src/overlay/divider.rs`。
7. **光标方向按拖动轴取，不按接缝轴取**。`SplitOrientation::Horizontal` 表示沿宽度切分
   （两列并排），接缝是一条**竖线**，指针要左右移动，所以是 `HorizontalResize`（左右缩放，
   窄形）；`Vertical` 反之。票 #113 的教训是「光标跟拖动轴」而不是「跟接缝的朝向」，
   这条由 `the_cursor_follows_the_drag_axis_not_the_seam_axis` 锁定。
8. **可达段逐段成一个图层**（Ticket 04，ADR-0045 §3）。`visible_rects` 与线几何求交得到的
   每一段一个 `CALayer`，完全被遮挡时不建图层；不用 mask / `CAShapeLayer` 裁剪，
   因为那会引入第二条几何写入路径，而 strip 方案让「画哪里」退化成「几个图层、每个多大」，
   可被确定性测试直接断言。

## 名词

- **Split Divider（调比分割线）**：本控件。见 `GLOSSARY.md`。
- **Hot Zone（热区）**：接收 hover / 光标 / 拖动的区域，铺满整条接缝且宽 `max(gap, 8pt)`。
- **Available Length（可用长度）**：`SplitHandlePlacement.available_length`，横向 split 取父容器
  宽度、纵向 split 取父容器高度；拖动增量按它归一化成比例。

## 拆票计划

1. **Ticket 01（`spool-domain` + 文档/tracker）**：全长几何、三态与 hover 状态机（0ms 进 /
   120ms 出）、遮挡差集与光标方向核实、`GLOSSARY.md` 与 `.scratch/split-divider/` 落盘。
2. **Ticket 02（`spool-platform` Underlay）**：Underlay 画廊改成画全长分割线（不再画药丸），
   并把默认透明 / hover 显形 / drag 高亮三态接上 `SplitDividerPresentationSpec`。
3. **Ticket 03（`spool-daemon` 串联 + 门禁）**：daemon 侧 hover 轮询、遮挡后的光标与显形、
   drag 高亮串联，全量测试与构建门禁。
4. **Ticket 04（载体迁移，ADR-0045）**：Split Divider 从 Underlay 迁到 Floating Overlay，
   与 Slot Drag Handle 共用一块面板与一个并集 `input_shape`；Underlay 回归纯 backdrop band
   并永久穿透；`SplitHandlePlacement.visible_rects` 承载差集结果；探针口径随载体改写。

## 不做

- 不改 `crates/spool-platform` 的绘制与动画（Ticket 02）。
- 不改 `crates/spool-daemon` 的 hover 串联（Ticket 03）。
- ~~不把控件搬到 Overlay~~：**Ticket 04 反转了这条**，理由与判据见 ADR-0045；
  backdrop band 仍留在 Underlay，ADR-0038 §2 对它继续成立。
- 不改 ADR-0044 的拖拽动画路径（拖动中仍然零窗口写、零替身写）。
