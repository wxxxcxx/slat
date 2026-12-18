# Per-Window Maximize (`Alt+Enter`) & Prominent Underlay Border

## 1. 背景与目标

将 `Alt+Enter`（`EngineCommand::Maximize` / `action = "maximize"`）从 Space 级 Monocle 模式改为**针对当前活跃窗口的单窗口最大化模式**（同时支持平铺窗口与浮动窗口），并在最大化窗口与可用区域（`visibleFrame`）之间的 padding 区域通过 Underlay 绘制醒目边框标明最大化状态。

## 2. 行为规格

### 2.1 进入与退出（单窗口绑定）
- **进入最大化（当前 Space 未最大化时按 `Alt+Enter`）**：
  - 实时锁定当前焦点窗口（支持受管平铺窗与标准浮动窗；若处于替身态，先还原真实窗口再最大化；若有最大尺寸限制，在 `visibleFrame` 内居中最大化）。
  - 当前 Space 内其余所有可停车的受管窗口（含其余平铺窗与其余标准浮窗）全部停车到屏外（**不显示它们的替身窗口**）；非标准小窗/sheet/打开保存面板保持可见（沿用 `MaximizeWindowDisposition::LeaveVisible`）。
  - 若当前无合格焦点窗口，返回 `NoFocusedWindow` / `Unsupported`，无副作用。
- **还原最大化（当前 Space 已最大化时再按 `Alt+Enter`）**：
  - 还原当前最大化窗口（平铺窗回原槽位、浮窗回最大化前 `target_return_frame`），同时把全部停车窗口按原 `window_chain` 顺序恢复展示。
- **最大化窗口关闭 / 隐藏**：
  - 退出最大化并按原 `window_chain` 顺序恢复全部停车窗口（**不再**像旧 Monocle 那样保持最大化模式去放大下一个窗口）。

### 2.2 最大化期间的焦点与事件规则
- 焦点切到弹窗/非标准小窗（`NonStandard`）或其他 Space（`OtherSpace`）：保持最大化状态不变。
- 用户激活了当前 Space 中另一个被停车的受管窗口（例如 Cmd+Tab 切到被停车的平铺窗或浮窗），或当前 Space 平铺树新增了窗口：**自动退出最大化**并按原序恢复所有窗口（含新窗）。
- 最大化期间，平铺方向聚焦与交换/调整快捷键（如 `alt+h/j/k/l`、`alt+shift+h/j/k/l`）为**无操作**（不切窗、不重排），直到退出最大化。
- `hotkey_should_consume(Maximize)`：当存在受管焦点窗，或当前 Space 正处于最大化态（`is_maximizing`）时消费按键。
- `Toggle` 关闭平铺、`DisplaysChanged`、Stage Manager 启用时仍退出全部最大化并恢复停车窗口。

### 2.3 Underlay 最大化醒目边框
- 在最大化窗口与显示器 `visibleFrame` 之间的 padding 环区（已有 `maximize_target_rect(visible_frame, ring)` 预留）的 Underlay 上绘制**高辨识度醒目边框**（清晰加粗高亮描边 + 柔和外发光效果，视觉 token 定义在 `spool-domain::presentation`，保留未来升级为流光环动画的清晰边界）。
- 仅在窗口处于最大化态时显示；退出最大化（还原/关闭/自动退出）时立即隐藏。

## 3. 边界与文档
- 更新 `docs/adr/0023-maximize-is-transient-per-space-state.md` 新增 Amendment：记录 2026-12-19 决策将 `Alt+Enter` 从 Space 级 Monocle 改为单窗口最大化（支持浮窗、关闭/还原按原序恢复、Underlay 醒目边框）。
- 不改变 `alt+shift+enter`（原生全屏）语义。
- 在 `docs/agents/real-machine-regression.md` 与 `scripts/real-machine-regression` 双向登记 `RM-WINDOW-MAXIMIZE-001`（标 `待人工验收`）。
