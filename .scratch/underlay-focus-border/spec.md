# Replace Flashing Focus Ring with Resident Underlay Focus Border (`Item 208`)

## 1. 背景与目标

移除 Floating Overlay 上瞬态闪烁的 `FocusRing`（`FocusRingRegistry` 脉冲光环动画），改为充分利用 BelowNormal **Underlay**，为当前聚焦的**受管平铺窗口**绘制一条克制、常驻的高亮边框，并与最大化态 Underlay 边框从颜色、线宽与发光三个维度明显区分。

## 2. 视觉与行为规格

### 2.1 常驻平铺焦点边框（`BackdropState::Focused`）
- **视觉样式（token 归属 `spool-domain::presentation::backdrop`）**：
  - 边框：`2.0pt` 柔和亮白细边（`PresentationColor::White @ 0.65`），极淡中性底托（`White @ 0.06`），**无外发光**；
  - 对比最大化态（`4.0pt` 强调色粗边 + 柔和发光 + 淡强调色底托），在颜色、线宽、发光三个维度清晰区分。
- **渲染层级与焦点切换平移动画**：
  - 渲染在 BelowNormal(1) Underlay band（`overlay_paint(Focused) == None`），绘制在当前聚焦平铺窗口的容器矩形（container rect）上，绝不遮挡窗口内容或阻挡鼠标交互。
  - **单实例图层 + 切换平移动画**：使用 Space 级单例 key（`BackdropSurfaceKey::Focused`）复用同一 Underlay `CALayer`；当同一 Space 内焦点从一个受管平铺窗口切换到另一个受管平铺窗口时，边框通过平滑 Core Animation 补间动画（如 ease-out ~200ms）从旧窗口位置/尺寸平滑移动到新窗口后面；从无焦点首次出现或跨 Space 切换时直接就位，不从 `(0, 0)` 飞入。
- **显示条件与优先级**：
  - 仅在当前 Space 处于平铺态且**实时焦点**落在当前 Space 的受管平铺窗口（`window_chain` 成员，**不能**用 `view.focus_owner` 的回退入口）时显示；
  - 当焦点切到浮窗、非受管/规则忽略窗、全屏窗或无焦点时立即隐藏；
  - 优先级低于 `DragTargetActive` / `DragTarget` / `DragSource` / `Maximized`（最大化态或拖放态自动让位）。
- **实时刷新时机**：焦点变化（`on_focus_changed`）、布局变更、Space 切换与 reconcile 均通过 `present_backdrop()` 同步更新 Underlay 焦点边框。

### 2.2 移除旧闪烁焦点环（`FocusRing`）
- 彻底移除 Floating Overlay 的瞬态闪烁焦点环绘制与调度（`overlay/focus_ring.rs`、`FocusRingRegistry`、`play_focus_ring`、`presentation/focus_ring.rs` 及相关配置字段）。
- **配置向后兼容**：旧用户配置若仍含 `focusRing` 键，按既有未知配置键策略降级为警告并照常加载（不阻断启动）。
- 更新 `docs/adr/0038*` 及既有「focus paints no backdrop band」测试断言。

## 3. 验证策略
- 确定性测试：验证 `BackdropState::Focused` token 与优先级（低于最大化/拖放）、验证仅对实时聚焦的平铺窗绘制 Underlay 边框（浮窗/非受管窗/无焦点隐藏）、验证旧 `focusRing` 配置键降级警告不报错；全量 7 条确定性门禁通过。
- 双向登记真机验收项 `RM-UNDERLAY-FOCUS-001`（`待人工验收`）。
