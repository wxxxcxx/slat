Status: ready-for-agent
Blocked by: none
Requires: window-drag-redesign
Evidence: .scratch/window-drag-redesign/evidence-01.json

# 01 - Window Drag Pill Handle, Lifted Stand-In Follow & Target Overlay

## 目标

按 `.scratch/window-drag-redesign/spec.md` 完成窗口拖动把手重设计、拖动中源窗口浮起替身实时跟手、以及目标槽位方案 A Overlay 柔和压暗 + 强调色细描边 + 居中 `⇄` 交换胶囊（去掉白线），通过全量 7 条确定性门禁。

## 范围

1. **拖动把手**：更新 `SlotDragHandlePresentationSpec`（`presentation/interaction.rs`）与 `slot_grip.rs` 为悬浮磨砂深色半透明药丸 + 细亮边 + 2×3 极细圆点；拖动进行中隐藏原槽位把手。
2. **源窗口浮起替身跟手**：扩展 `interaction/drag.rs`（及 `system_standin` 所需的拖动透明度/层级支持），按下拖起时将源窗口切为 95% 清晰替身（`alpha = 0.92`，真实窗停车并抑制 `ResizeRequest`），拖动中实时 `set_stand_in_frame` 跟手，松手交换或取消时平滑飞向落点并还原。
3. **目标拖入 Overlay（方案 A）**：更新 `presentation/backdrop.rs` 与 `overlay/{window,surface}.rs`，去掉粗白线，`DragSource` 改淡色空槽占位，`DragTarget` 隐藏干扰框，`DragTargetActive` 绘制柔和暗色遮罩 + `2pt Accent` 描边 + 居中 `⇄` 交换胶囊。
4. **测试、文档与全量门禁**：补齐确定性单测，双向登记 `RM-WINDOW-DRAG-001`（`待人工验收`），落盘 `evidence-01.json`，跑通全部 7 条确定性门禁。

## 验收标准

- [ ] 拖动把手为顶部居中磨砂药丸，拖动中隐藏原槽位把手。
- [ ] 拖动中源窗口以 95% 清晰替身实时跟手移动，松手交换/取消平滑落地无闪烁。
- [ ] 粗白线彻底移除；目标槽位显示柔和暗色遮罩 + 强调色细描边 + 居中 `⇄` 胶囊（不切目标窗为替身）。
- [ ] 全量 7 条确定性门禁全绿，`RM-WINDOW-DRAG-001` 双向登记完成。
