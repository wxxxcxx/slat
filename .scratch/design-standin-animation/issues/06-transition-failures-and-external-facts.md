# 06: 过渡期失败与外部事实（窗口消失 / Space 离开 / 显示器变化的中断落位）

**需要构建：** 动画是意图，不是真值：动画中真实窗口被外部关闭/最小化/隐藏/终止时 timeline 取消、替身由既有 reconcile 收敛路径 dismiss、无残留；动画中切 Space 或显示器变化时，被取消的 transition 按取消时刻最新目标立即落位（ADR-0032 不回滚），目标不可得时恢复动画前 rect 并记诊断；替身 Space 错位照旧走 ADR-0024 销毁重建兜底。全部失败可见（Error/Notice 诊断），不静默、不假成功（工程规则 5）。

**阻塞于：** 02（transition 存在）、05（reconcile 系入口在场，取消路径与其共享收敛代码）。

Status: resolved

Requires: none

Evidence: .scratch/design-standin-animation/evidence-06.json

- [x] 动画中窗口消失：timeline 取消 + 无替身残留 + 无落位写（确定性测试）
- [x] 动画中 Space 切换：手势立即生效（Space 切换路径零额外延迟）；原 Space transition 按最新目标落位或恢复动画前 rect，路径二选一有诊断
- [x] 动画中显示器变化：既有 cancel 语义扩展到 transition（对齐 ADR-0040 取消路径）
- [x] ADR-0024 销毁重建兜底对 transition 替身成立（复用既有路径，无第二套机制）
- [x] 每条失败路径有可过滤诊断；「没做到」不报成成功（工程规则 5 的动画层清单化）

## Answer

**逐条实现事实（2026-11-29，runtime commit `89c29226`）：**

- **中断回执是呈现策略的扩展，不是第二套机制**：`TransitionInterruption { window_id, origin, target }` 与 `InterruptibleLayoutPresentation`（`LayoutPresentation` 的扩展 trait，默认 `interrupt -> None`）放在 `layout.rs`；`InstantPresentation` 只继承 no-op 默认，`LayoutPresentation` 所在模块依旧不含任何 transition 字样，ADR-0042 决策 3 的结构性 off 守卫（`the_instant_presentation_module_carries_no_transition_knowledge`）原样通过、未改一字。`TimelineAnim` 实现该 trait，把调度器的 timeline 摘除并交回「最新目标 + 动画前 rect」。
- **动画前 rect 跨 retarget 保持**：`ActiveTransition` 新增 `origin`，首次 begin 记录、重定向时保留；因此恢复点永远是整段动画开始前的那一帧，而不是某个中间进度帧（`interrupt_hands_back_the_newest_target_and_the_original_frame`）。
- **窗口消失 / 最小化**：`on_window_fact` 的 `Vanished` / `Minimized` 当场摘除 timeline（不再 present、不再落位），替身留给既有 reconcile 收敛路径 dismiss；无 per-window fact 的终止/隐藏由 `retain_managed_standins` 在同一趟 reconcile 里随「不再管理」一起清掉 timeline，避免已被 dismiss 的替身被后续 tick 重新 present（`a_window_that_vanishes_mid_animation_cancels_the_timeline_without_a_landing`、`a_window_minimized_mid_animation_cancels_the_timeline_and_leaves_no_cover`、`an_application_termination_mid_animation_drops_the_timelines_with_the_window`）。
- **Space 切换**：切换事件处理器零写入（测试断言），解析只在 reconcile tick 发生。`sync_visible_spaces_with_snapshot` 在既有 `cancel_pointer_interactions_not_visible` 旁新增 `interrupt_transitions_outside_visible_spaces`：窗口的 Space 离开可见集合即按取消时刻最新目标立即落位（ADR-0032 不回滚）；因为离开的 Space 的窗口不在 `AXWindows` 列表里，两条腿走 off-Space locator（`land_transition_window_off_space`，与可见落位共享同一实现）。落位写被拒时替身保留、交给 reconcile 收敛（票 04 的落位拒绝语义，不回退 restore）；仅当目标确实不可得（窗口已不在任何 Known Space、或显示器不可读）才恢复动画前 rect。三条路径各有可过滤诊断（`layout transition landed at its newest target` / `layout transition landing retained until reconcile converges` / `layout transition restored its pre-animation frame`，均带 `windows` + `reason`）。可见性判定用完整 Visible 集合而非 Owned 子集：全屏 Space 仍然可见，其 transition 不被误中断（`a_fullscreen_space_does_not_interrupt_its_animating_windows`）。可见性读取失败时不做任何中断（不可读不是「Space 离开」的证据）。
- **显示器变化**：同一可见性取消语义覆盖 topology 变化——被拔掉显示器上的 Space 离开可见集合，其 transition 在 reconcile tick 被解析，不越过显示器生命周期；幸存显示器上仍可见的 Space 的动画继续，显示器重排走票 05 的 DisplayReflow retarget（`a_display_change_resolves_transitions_on_the_display_that_left`）。
- **失败可见（工程规则 5）**：落位拒绝（目标存在但写被拒）= 既有 `window write refused` Error + `layout transition landing retained until reconcile converges` Notice，替身保留、交给 reconcile 收敛，**不再回退到 restore**（票 04 的落位拒绝语义，与 landing Notice 互斥；`a_refused_landing_keeps_the_cover_and_lets_reconcile_converge`）。仅当目标确实不可得（窗口已不在任何 Known Space、或显示器不可读）才恢复动画前 rect；恢复写再被拒时补 `transition pre-animation restore refused` Error 与 retained Notice，绝不把「没做到」报成落位成功（`an_unobtainable_target_restores_the_pre_animation_frame`、`an_unobtainable_target_with_a_refused_restore_is_diagnosed`）。所有取消路径同时刷新 ResizeRequest 抑制集。
- **ADR-0024 兜底复用**：transition 替身就是普通 stand-in；Spool 自有窗口 Space 错位时仍由既有 `standin_space` 销毁重建路径处理，事件序列与诊断与任何替身一致，没有 transition 专属的错位机制（`a_transition_cover_walks_the_existing_space_mismatch_path`）。
- **测试计数**：domain 354→357（+3：中断默认契约 1 + off-space 落位 1 + off-space 落位拒绝 1；评审删除了同义反复的字段回显测试，换成对生产代码的真实断言，净计数不变）；daemon 614→625（+11：消失 / 最小化 / 终止 / Space 切换 / 显示器变化 / 目标不可得恢复 / 目标不可得且恢复被拒 / 全屏 Space 不误中断 / 落位拒绝保留 / ADR-0024 / 调度器中断；原恢复拒绝测试按新语义改名为落位拒绝，计数不变）；platform 325 不变（未触 platform）。`cargo test --workspace`、`./scripts/check` exit 0，`cargo fmt --all` 干净。
- **真机**：本票验收项全部为确定性测试；真机平滑与中断观感统一由票 09 登记 `待人工验收`，本票未运行任何真机用例。

## Comments

- 2026-11-29：实现完成。显示器变化采用与 ADR-0040 split-handle drag 相同的可见性取消语义（`cancel_pointer_interactions_not_visible` 的扩展），因此幸存显示器上的 Space 保持动画并走票 05 的 reflow retarget；被移除显示器上的 Space 立即解析。真机项归属票 09。
- 2026-11-29 评审收口：落位写被拒改为票 04 的「替身保留 → reconcile 收敛」，不再回退 restore（与 landing Notice 互斥）；可见性判定改用完整 Visible 集合，全屏 Space 的 transition 不再被误中断；补最小化 / 全屏 / 落位拒绝 / 恢复拒绝四个确定性用例，删除同义反复的字段回显测试。中断验收已在 09 登记为 `待人工验收`。
