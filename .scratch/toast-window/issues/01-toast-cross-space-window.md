# 01: 独立跨 Space Toast 窗口与 Overlay 解耦

**需要构建：** 将 Toast 从每个 Known Space 的 Interaction Overlay 彻底迁出，改为由每块活跃显示器各自持有一个常驻、透明、无阴影、整窗无条件点击穿透的 `Floating` 级跨 Space 窗口（`CanJoinAllSpaces | Transient | IgnoresCycle | FullScreenAuxiliary`），支持显示器增删/尺寸变更同步、全局 latest-wins（跨屏新 Toast 立即撤掉旧屏在途 Toast）与全局清理保留常驻窗口；六类既有 Toast 场景全部经新独立窗口展示，配置与视觉动画保持不变。

**阻塞于：** 无（可立即开始）

**状态：** ready-for-agent

- [ ] 领域呈现层扩展 `PresentationCollectionBehavior` 支持 `full_screen_auxiliary`（既有 Overlay / Underlay / Proxy 均保持 `false`），并新增 `ToastWindowPresentationSpec` 作为独立 Toast 窗口层级、collection behavior 与点击穿透策略的唯一来源
- [ ] 平台层实现独立 Toast 窗口与每显示器常驻呈现器，空闲时保持 ordered-in 空画板，支持显示器集合同步、跨屏全局 latest-wins 与全局清理（不销毁常驻窗口），并暴露 `ToastWindowFacts` 显式回读并断言四个 collection behavior 位、窗口层级与点击穿透
- [ ] Interaction Overlay 与 `OverlayPanelFacts` 中彻底拆除 Toast 状态、绘制方法与 `active_toast_count`，相关结构守卫与文件长度护栏保持全绿
- [ ] 引擎交互契约与 daemon Toast 唯一漏斗改以目标显示器（显示器 ID、整屏矩形、可用区矩形）为锚点，六类既有 Toast 场景测试全部迁移通过且 `cargo test --workspace` 与 `./scripts/check` 全绿
