# Split Divider Redesign, Remove Press Blue Border & Fix Mid-Drag Stand-In Flicker

## 1. 背景与目标

针对调节比例分隔线（Split Handle）的三项体验问题做一次性收口：
1. **分隔线样式重设计（方案 1）**：将现有粗白条改为「两端渐隐导轨线 + 居中极简胶囊握把」，提升视觉质感。
2. **移除按压全窗口蓝色边框**：按下/拖动分隔线时不再绘制覆盖整个 split 父区域的蓝色 `SplitResize` Underlay 边框。
3. **修复拖动停顿（未松手）替身闪烁**：消除按下并拖动停顿时后台快照事件把替身拉回旧位置、或 `ResizeRequest` 提前写真实窗口造成的闪烁；严格保证松手后才还原真实窗口。

## 2. 规格详情

### 2.1 分隔线新视觉（`SplitDividerPresentationSpec` + `overlay/split.rs`）
- **结构**：每个可见分隔线由两层组成（均归属 Floating Overlay，视觉 token 定义在 `spool-domain::presentation::interaction`）：
  1. **两端渐隐导轨线（`CAGradientLayer`）**：沿整条缝隙居中铺设，两端透明渐隐（`alpha: 0 -> 1 -> 1 -> 0`）；
     - `Hover`：线宽 `1.0pt`，柔和浅亮色（如 `White @ 0.45`）；
     - `Dragging`：线宽 `2.0pt`，强调色（`Accent @ 0.90`）+ 柔和微光阴影。
  2. **居中极简胶囊握把（`CALayer`）**：位于缝隙正中，圆角胶囊形状带 `0.5pt` 极细高光描边；
     - `Hover`：约 `4pt × 36pt`（横向分隔线则为 `36pt × 4pt`），半透明深色/中性底 + 柔和亮边；
     - `Dragging`：略微拉长提亮（约 `4pt × 48pt`），强调色高亮。
- `Idle` 状态零图层不变；热区与命中逻辑不变。

### 2.2 移除按压全窗口蓝色边框
- 按下/拖动分隔线时不再向 Underlay 发送 `BackdropState::SplitResize` 蓝色边框（在 `present_backdrop` 中停止生成 `split_resize` surface 或将默认 `SplitResize` 设为不可见），拖动期间屏幕只显示高亮后的分隔线本身，不给窗口加蓝框。

### 2.3 修复拖动停顿（未松手）替身提前消失/闪烁
- **同步 `presented_rects`**：在 split follow 更新替身位置时（`update_split_handle_follow`），同步维护该窗口的最新呈递矩形，确保后台 `snapshot_worker` 投递 `Ready` 事件时按**当前拖动位置**（而非拖动前的陈旧 `original_rect`）刷新截图，绝不把替身拉回起点。
- **拖动全程抑制 `ResizeRequest` 停车写**：从 `begin_split_handle_follow` 开始直至 `end_split_handle_drag` / `cancel_split_handle_drag` 结束，被跟随窗口持续处于 `transition_resize_parking_suppressed` 集合中（不被 `presentation.is_idle()` 提前清空），防止拖动停顿期间后台 `ResizeRequest` 直接写真实窗口。
- **松手才还原**：替身窗口在拖动按住与停顿期间始终保持可见，仅在松开鼠标（`end_split_handle_drag`）或取消手势后才触发落地还原真实窗口。

## 3. 验证策略
- 确定性测试：验证新分隔线 token 与几何布局（Hover/Dragging 导轨线与居中胶囊）、验证按下分隔线不产生 `SplitResize` 蓝框、新增回归测试验证拖动中 `Ready` 与 `ResizeRequest` 不会把替身拉回 `original_rect` 或提前写回真实窗口；全量 7 条确定性门禁通过。
- 双向登记真机验收项 `RM-SPLIT-HANDLE-001`（`待人工验收`）。
