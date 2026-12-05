# Slot Drag Handle 位置修正（窗口顶边外侧居中 + 窗口内 hover 显形）

> **Status:** `ready-for-agent`（Ticket 01 已落地在 `spool-domain`；Ticket 02 待做）

## 问题陈述

Slot Drag Handle 现在挂在聚焦平铺 Slot 的**右上边缘**：
`crates/spool-domain/src/slot_drag/placement.rs` 的 `handle_rect` 把把手右移半个宽度
（`x = slot_rect.right - width / 2`）、下移 `top_inset = 6pt`
（`y = slot_rect.origin.y + 6`），一半悬在 Slot 右侧的间隙里，一半压在 Slot 自己的内容上。

ADR-0043 §1 已经把把手从 Underlay 搬回 Floating Interaction Overlay，代价允许「盖住窗口
内容的一小块」。搬回之后原来的几何暴露出三个问题：

1. **压住窗口内容**：20×20 的方块有 10pt 落在 Slot 内部，正好压在窗口左上角——
   交通灯（traffic lights）区域附近，既是误点来源，也是视觉噪音。
2. **读不出「这是哪个窗口的把手」**：骑在右边缘的一半在邻居窗口的间隙里，视觉上悬空。
3. **hover 命中区与用户直觉不一致**：进入延迟 80ms 是为了吸收「快速划过」。但把手缩小成
   36×10 的细条后，指针要落在细条上本就需要瞄准，再加一段滞留延迟只会让控件显得迟钝。

## 解决方案

把手改成**贴着 Slot 顶边正上方、水平居中**的一根横向细条：

- **位置**：`x = slot_rect.origin.x + (slot_rect.width - width) / 2`，
  `y = slot_rect.origin.y - height`。底边紧贴 Slot 顶边，**压入 `slot_rect` 的高度为 0px**。
- **尺寸**：`hit_size = (36.0, 10.0)`，点阵 `dot_count = (3, 2)`（3 列 × 2 行）。
  默认布局的顶部间隙是 `space_padding.top + container_padding = 6 + 6 = 12pt`，
  10pt 的细条整个装得下，不碰窗口内容。
- **窄间隙退化**：顶部可用间隙 = `slot_rect.origin.y - ceiling_y`（`ceiling_y` 由调用方传
  Space 顶边，即 `screen_bounds.origin.y`）。间隙不足 10pt 时把高度压到间隙本身，
  底边仍在 Slot 顶边上、顶边停在 `ceiling_y`，**绝不向下压入 Slot**。间隙为 0 时高度为 0
  （无可见、无可点像素）。
- **窄 Slot 钳位**：Slot 比 36pt 窄时把宽度钳到 Slot 宽度并保持居中，不横向溢出到邻居。
- **显现节奏**：`SLOT_DRAG_HANDLE_ENTER_DELAY = 0ms`（指针落在把手上就显形），
  `SLOT_DRAG_HANDLE_EXIT_DELAY` 保持 `150ms`（快速划出不闪烁）。

## 用户故事

1. 我把鼠标移到窗口顶边正上方那道 12pt 间隙里，窗口宽度的正中间立刻出现一条三点两行的
   白色把手，按住就能拖动这个 Slot 换个位置。
2. 我的窗口很矮，顶部只有 4pt 间隙。把手自动变成 4pt 高的细条，还是居中、还是能拖，
   但绝不会盖住我一像素的网页内容。
3. 我把鼠标停在窗口内容上想点链接，把手不会跳出来挡我——它只在上方间隙里那条细条上响应。
4. 我把鼠标从把手上快速划过去，把手 150ms 后才消失，来回划动不会闪。

## 实现决策

1. **几何留在 `spool-domain`，绘制不动**。`handle_rect`、`uncovered_rect`、
   `source_slot_placement` 都是纯数据；`crates/spool-platform` 的 `place_slot_handle`
   只消费 `placement.handle_rect`，本票不改它（视觉核查是 Ticket 02）。
2. **`ceiling_y` 由调用方显式传入**，而不是在 `handle_rect` 里猜。`source_slot_placement`
   是私有接缝，它的两个调用方（`SlotDragState::begin`、`SlotDragState::handle_placement`）
   手里都有 `screen_bounds`，直接传 `screen_bounds.origin.y`。这样退化规则可单测，
   也不需要在 domain 里重新推导 padding 链。
3. **`uncovered_rect` 改为裁剪到 Slot 顶边**。Underlay 时代它算的是「超出右边缘的那一条」；
   把手移到上方后整条都在窗口外，但如果传入一个重叠的把手，"未遮挡" 不能谎称那部分属于
   把手。所以语义收成「`handle_rect` 减去 `slot_rect.origin.y` 以下的像素」。
   `click_point` 不变（取 `uncovered_rect` 的中心），因此所有把 `click_point()` 当点击源的
   调用方（daemon 测试、系统探针）无需改语义。
4. **`top_inset` 保留字段但不再参与几何**（Ticket 02 已删除）。Ticket 01 当时
   `crates/spool-platform` 与 `crates/spool-domain::presentation` 的测试还在读它，
   直接删字段会把无关的编译单元一起拖进来；Ticket 02 确认全仓只有
   `crates/spool-domain/src/presentation/tests.rs` 的断言一处还在读，已连同字段、
   `Default` 初始化与 ADR 表述一起删除。`standin_controls` 的 `top_inset` 是替身控制簇
   的字段，与本把手无关，未动。
5. **`grip_padding` 从 4.0 降到 3.0**。10pt 高度装不下「2 × 3pt 点 + 4pt 间距 + 两侧 4pt
   padding」，3.0 是让列方向仍满足 padding、行方向只保证不出界的最大值。
   这是 `spool-domain::presentation` 的常量，平台只是照抄。
6. **0ms 进入不改 daemon 的状态机**。`HandleRevealMachine` 在 `Hidden + inside` 时把
   deadline 设为 `now + 0`，下一次 `advance` 立刻转 `Visible`；`EXIT(150ms) > ENTER(0ms)`
   不变式仍然成立。本票不改 `crates/spool-daemon`。

## 名词

- **Slot Drag Handle（Slot 拖动把手）**：聚焦平铺 Slot 上方的横向六点细条，见 `GLOSSARY.md`。
- **Top Gap（顶部间隙）**：Slot 顶边到 Space 顶边的距离，默认
  `space_padding.top + container_padding = 12pt`。
- **Ceiling（上界）**：把手允许占用的最高 y，由调用方传 `screen_bounds.origin.y`。
- **Narrow-gap degradation（窄间隙退化）**：间隙不足 `hit_size` 高度时压缩高度而不是下压。

## 拆票计划

1. **Ticket 01（`spool-domain` + 文档）**：`handle_rect` 顶部外侧居中、窄间隙退化、
   `hit_size = (36, 10)`、`dot_count = (3, 2)`、`ENTER_DELAY = 0ms`、单测与
   `.scratch/slot-drag-handle-top-center/` 落盘。见 `issues/01-domain-top-center-geometry.md`。
2. **Ticket 02（`spool-daemon` + `spool-platform` + 全量门禁）**：hover 触发区改为
   `slot_rect ∪ visible_rects`、核查 `slot_grip` 的 3×2 横向渲染、系统探针的
   「把手贴住窗口」断言、跑全量门禁。见 `issues/02-hover-region-and-platform.md`。

## 不做

- 不改 Split Divider / Split Handle 的任何几何。
- ~~不把 `top_inset` 从 `SlotDragHandlePresentationSpec` 删除~~ → Ticket 02 已删除（见上「关键取舍」第 4 条）。
- 不重新设计 grip 的三态颜色（rest / hover / pressed 全部保持不变）。
- 不为多显示器、Stage Manager、替身写显式分支：`ceiling_y` 就是 Space 顶边，
  跨屏时它自然来自 `screen_bounds`。
