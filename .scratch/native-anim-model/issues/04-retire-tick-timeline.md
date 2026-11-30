# 04: 收缩——退役 tick 时间线与配置键语义翻转

**需要构建：** 新模型成为唯一动画机制后的删除票：`TransitionScheduler`、`TransitionTimeline` + `ease_out`、60fps tick 推进（`advance`/`AnimationTick`/逐 tick present 契约方法）全部删除；`layoutTransitionDurationMs` 语义钉定为替身 AppKit 动画时长、`windowFrameAnimation` 语义钉定为直写路径系统补间许可（default.toml 注释、`spool config effective`、ADR-0036 管线文案同步）；GLOSSARY Transition Policy 词条同步。全部入口（swap / insert / ratio / Slot Profile / Slot Drag 落点 / Manual Reconcile / DisplayReflow / WindowGone）确认改道完成，关闭动画配置下两路径全部 instant。

**阻塞于：** 01、02、03（扩张期并存的新旧机制在本票统一删除；03 的跟随 seam 删除也在此收口）。

**Status:** ready-for-agent

**Requires:** none

- [ ] `TransitionScheduler` / `TransitionTimeline` / `ease_out` / tick 推进契约删除，`engine_host/transition.rs` 与 `transition_timeline.rs` 相应清空；`cargo test --workspace` 与 `swift test --package-path .` 全绿
- [ ] `advance_transitions` tick 调用点与引擎 loop 的 transition 钩子移除；`AnimationTick`/`is_idle`/`animated_windows` 契约按新实现需要收敛或删除
- [ ] 配置键语义翻转落地：`layoutTransitionDurationMs`（替身 AppKit 动画时长）、`windowFrameAnimation`（直写路径系统补间许可，false → 直写也 instant）——default.toml 注释、validate 范围、`spool config effective` 输出同步
- [ ] 全入口改道确认：矩阵逐项断言（命令/Manual Reconcile/DisplayReflow/WindowGone → 新双路径；Background/Space 切换/启动恢复/浮动 → instant 现状）；`PassOrigin` 入口判定与 #131 `WindowGone` 语义零改动
- [ ] GLOSSARY Transition Policy 词条与本 ADR 对齐；ADR-0041/0042/0040 的修订指针（各 ADR 追加补记指向 ADR-0044）
- [ ] 真机验收（关闭动画配置全入口 instant 抽查）登记为待人工验收（真机项在 05 统一执行）
