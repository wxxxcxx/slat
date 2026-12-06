# 03: FocusChanged 领域事件与 Overlay 焦点发光环

**需要构建：** 无论用键盘、鼠标、Cmd+Tab 还是 Space 切换改变焦点，目标窗口（平铺或浮窗）外缘都会出现一圈紧跟系统强调色的柔和发光并淡出；快速连按切窗时多个环各自淡出互不打断；同窗口内部点击不再重复播环；环永远不拦截点击；Overlay 在无手势且所有环淡出后仍为零可见图层、零输入形状，`OverlayPanelFacts` 能报出在途环数量。

**阻塞于：** 00「ADR 与 GLOSSARY 校准」、01「未知配置键全仓降级为警告，并新增 focusRing 配置段」、02「删除 Focus Backdrop 全链路」

**状态：** ready-for-agent

**依据：** `.scratch/focus-truth-monocle/spec.md` §实现决策 D

- [ ] 新增 `SystemEvent::FocusChanged(Option<WindowId>)`：由每个被观察 App 的 `AXFocusedWindowChanged` 与 `NSWorkspaceDidActivateApplicationNotification` 产生；短窗口内多次回调合并为最后一个；读不到焦点窗口时发 `None`；**同一 App 内切窗必须产生该事件**
- [ ] 领域层新增 `FocusRingPresentationSpec`（颜色默认系统强调色、时长默认 `380ms`、外扩 `8pt`、描边、发光半径与不透明度、每 Space 并发上限 8），读取 `focusRing` 配置；平台只做枚举到 AppKit 的映射，不硬编码视觉常量
- [ ] `InteractionPresenting` 新增声明式「播一个环（spec + 窗口矩形 + 圆角）」方法；实现放在 Interaction Overlay 的新文件里（`overlay/window.rs` 已接近 500 行硬限），使用 `CAShapeLayer` + `CABasicAnimation`，completion 自动移除；几何写入走既有唯一漏斗；新文件同步登记 `scripts/check-workspace` 的 Apple token 白名单；每 Space 并发上限 8、超限淘汰最老
- [ ] 环**永不进入** `input_shape`；`OverlayPanelFacts` 新增 `active_focus_ring_count`，`visible_layer_count` 不计入在途环
- [ ] 触发与去重：`FocusChanged(Some(id))` 且 `id` 与上一个焦点事件不同、且 `id` 是受管窗口（平铺或浮窗）、且有对应 Space 面板；`focusRing.enabled == false` 时不播；Space 切换落地后对实时焦点补一次同判定
- [ ] 几何取 `window_server_frame(id)`（平铺与浮窗同一路径，不依赖 AX 快照）；圆角取 `window_corner_radius`
- [ ] 测试：边沿判定（同窗不重复、离开再回来重复、未受管不播、关闭不播、`enabled=false` 不播、上限淘汰）；`panel_facts` 在有 0/1/3 个在途环时 `visible_layer_count == 0` 且 `active_focus_ring_count` 正确；`overlay_decorations` 不含焦点面；新文件通过唯一几何漏斗与文件策略守卫
- [ ] 真机项登记为 `待人工验收`：多环并发观感、浮窗环、跨显示器环、环不拦截点击、同 App 切窗触发、静止态零可见图层
- [ ] `cargo test -p spool-domain -p spool-platform -p spool-daemon` 全绿，`./scripts/check` 绿；未修改 `docs/`、`GLOSSARY.md`（票 00 负责）、`crates/spool-config`（票 01 负责）、`.scratch/focus-truth-monocle/spec.md`
