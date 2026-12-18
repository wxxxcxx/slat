# Window Drag Redesign: Pill Handle, Lifted Stand-In Follow & Target Overlay (Scheme A)

## 1. 背景与目标

重新设计窗口拖动交换（Slot Drag）的视觉与交互手感：
1. **拖动把手重设计**：将裸 3×2 白点改为窗口顶部居中的「悬浮磨砂深色半透明药丸 + 极细亮描边 + 2×3 微圆点」，抓起拖动时隐藏原槽位把手。
2. **拖动中源窗口替身跟手**：按下拖起时将源窗口切为清晰替身（真实窗停车屏外），以约 95% 比例 + 轻透明（0.92）+ 加深阴影实时跟手移动，原槽位留淡色圆角空槽占位。
3. **目标拖入反馈（方案 A，去掉白线）**：去掉 `DragSource`/`DragTargetActive` 的粗白线边框；当拖入目标窗口区域时，通过 Floating Overlay 在目标槽位叠一层「圆角柔和暗色遮罩 + 强调色细描边 + 居中 `⇄` 交换小胶囊」（零延迟、不把目标窗切替身），松手瞬间由既有全替身动画完成交换落地。

## 2. 规格详情

### 2.1 拖动把手（`SlotDragHandlePresentationSpec` + `slot_grip.rs`）
- 移入窗口顶部触发区时显示一枚居中悬浮药丸（如 `48×14pt`，圆角全胶囊），深色半透明底（`rgba(24, 26, 30, 0.72)`）+ `0.5pt` 细亮边（`rgba(255, 255, 255, 0.25)`）+ 内部居中的 2×3 极细圆点（Hover 时提亮）。
- 进入拖动状态（`slot_drag.is_some()`）时隐藏原槽位把手，避免僵在原位。

### 2.2 源窗口浮起替身跟手（`interaction/drag.rs` + `system_standin`）
- `begin_slot_drag_at`：
  - 将源窗口切为 `StandInMode::Transition` 清晰替身（真实窗停车屏外，并纳入 `transition_resize_parking_suppressed` 防止拖动期被后台事件写回）；
  - 记录指针相对源槽位的抓取偏移，将替身以 `0.95` 比例、轻透明 `alpha = 0.92`、浮起层级（高于普通窗口、低于 Overlay 提示或贴合手势层）呈现。
- `update_pointer_drag(point)`：
  - 按当前鼠标位置与抓取偏移实时计算跟手 rect，通过 `set_stand_in_frame`（同步更新 `presented_rects`）实时移动浮起替身。
- `end_pointer_interaction` / `cancel_slot_drag`：
  - 恢复替身正常透明度，若命中目标槽位则触发既有 `swap_windows` + `apply_interactive_layout()`（源替身从当前跟手位置平滑飞向目标槽位，目标窗盖替身飞向源槽位）；若取消或未命中则平滑飞回原槽位并还原真窗。

### 2.3 目标拖入反馈（方案 A，去掉白线）
- `BackdropState::DragSource`：改为极克制的淡色圆角空槽占位底板（如低透明度中性填充 + 极淡细边，去掉 3pt 粗白线）。
- `BackdropState::DragTargetActive`：去掉 4pt 粗白线，改为 Floating Overlay 绘制「圆角柔和暗色遮罩（`rgba(18, 20, 24, 0.28)`）+ 强调色细描边（`2pt Accent @ 0.85`）+ 居中极简 `⇄` 交换小胶囊」。
- `BackdropState::DragTarget`（非当前悬停的其他候选槽位）：不绘制干扰性边框（保持画面干净）。

## 3. 验证策略
- 确定性测试：验证药丸把手 token 与布局、验证 `begin_slot_drag_at` 切替身并停车源窗、验证 `update_pointer_drag` 实时跟手更新替身帧、验证松手交换/取消还原清理、验证 `DragSource`/`DragTargetActive`/`DragTarget` 新视觉样式（无粗白线）；全量 7 条确定性门禁通过。
- 双向登记真机验收项 `RM-WINDOW-DRAG-001`（`待人工验收`）。
