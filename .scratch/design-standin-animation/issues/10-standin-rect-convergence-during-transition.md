# 10: 过渡动画期豁免 cover 的 rect 收敛（#120 修复收口）

**需要构建：** 用户视角：键盘交换 / profile 切换 / reconcile 重排等布局过渡动画进行中，替身 cover 不再被 Space 对账的 rect 收敛中途改写回过渡前 frame——真机 RM 验收里 161ms 时间线约 104ms 处的中途回弹消失。变化只在 rect 分支：动画中的窗口不做 rect 观察；Space 归属照旧对账（票 06 的销毁重建路径保留）。动画期豁免按 spec 要求记一条可过滤诊断，不静默。

**阻塞于：** 无（#120 诊断与修复已完成；票 02–08 已合入 main）。

**Status:** resolved

**Evidence:** `.scratch/design-standin-animation/evidence-10.json`

**Requires:** none

- [x] 动画中的 cover 在 reconcile 时不被 rect 收敛重写（RED 转正：`a_reconcile_mid_transition_does_not_rewrite_the_animating_cover`）
- [x] 豁免是动画作用域而非永久退出：落位后漂移的替身照旧收敛（对照：`a_reconcile_after_landing_converges_a_drifted_standin_again`）
- [x] 豁免不静默：每窗口每动画 episode 一条过滤诊断（`a_reconcile_mid_transition_reports_the_rect_exemption_once_per_episode`）
- [x] 无动画的 instant 路径不变（`animated_windows()` 为空，既有 daemon 套件全绿）

## Answer

**根因（#120）。** `check_standin_rect`（`crates/spool-daemon/src/engine_host/standin_space.rs:320`）把每个 presented 替身的平台 frame（`standin_window_frame`，:351）与 `cached_rebuild_rect`（:346，即 Layout Memory 记住的 interaction rect）比较。布局过渡期间，transition 时间线每个 tick 都 present 移动中的 cover，而 Layout Memory 直到 landing 记录目标前都冻结在过渡前的 frame。park 之后第一次 reconcile 于是看到「移动中的 cover」对「冻结的 interaction rect」的 mismatch，第一层修复把它 `present` 回过渡前 frame——真机 161ms 时间线约 104ms 处的中途回弹即由此产生。

**修复。** `reconcile_standin_spaces` 在 :192 读取一次 `presentation.animated_windows()`，经 `check_standin_space`（:233）传给 `check_standin_rect`；后者对动画中的窗口在 :329 直接返回 `RectObservation::Unreadable`，不做 rect 观察、不写 frame。`rect_deviations` 在 :201 的 retain 里对动画窗口剪枝，落位后收敛从零开始。`animated_windows()` 在无动画时为空集，instant 路径行为不变。

**对诊断建议「整窗跳过」的收窄偏离。** #120 的诊断建议在 reconcile 里整个跳过动画窗口（rect 与 Space 都不对账）。本修复只跳过 **rect 观察**，Space 归属仍走 `check_standin_space` 的完整路径：动画中的 cover 若落在错误的 Space，仍旧进入 `dismiss_misplaced_standin` 的销毁重建兜底。理由：票 06（`06-transition-failures-and-external-facts.md`）明确要求 Space mismatch 的销毁重建路径对 transition cover 生效——错 Space 的 cover 是真实缺陷，整窗跳过会让它一直错位到动画结束；而 rect 的「错位」只是时间线的正常中间态。两者的事实来源不同（Space 来自 WindowServer 成员关系，rect 来自被冻结的 Layout Memory），不能一起豁免。

**豁免可见性（spec.md:48 同类要求）。** spec 对动画期 ResizeRequest 停车抑制要求「抑制记诊断，不静默」。rect 收敛豁免是同类的有意抑制，因此每窗口每动画 episode 发一条 `Notice`：message `stand-in rect convergence exempted during a layout transition`，字段 `windows` + `reason`（与 `layout transition cancelled`、`split handle drag covers cascade windows` 同形）。去重状态 `rect_exemptions_reported`（:126）随动画结束/替身消失剪枝（:211），下一个 episode 重新播报；不会 per-reconcile 刷屏。

**测试（daemon 638→639）。**
- `a_reconcile_mid_transition_does_not_rewrite_the_animating_cover`（`crates/spool-daemon/src/engine_host/tests.rs`，#120 的 RED 复现转正）：swap 后 100ms 处 reconcile，断言零 `present`。
- `a_reconcile_after_landing_converges_a_drifted_standin_again`：落位后把替身 frame 打出容差，断言下一次 reconcile 把它写回落位 rect，证明豁免以动画为界。
- `a_reconcile_mid_transition_reports_the_rect_exemption_once_per_episode`：一次 episode 内两个动画窗口各一条 Notice（`windows` + `reason` 齐全），第二次 reconcile 不重复，landing 不产生豁免 Notice，第二个过渡重新播报。

**命令。** `cargo test -p spool-daemon` 639 passed PASS；`cargo test -p spool-domain` 359 passed PASS；`cargo test -p spool-platform` 325 passed PASS；`./scripts/check` exit 0 PASS；`cargo fmt --all` 干净。

**真机。** 本票全部验收是确定性测试；无新增真机项。真机回归（真机时间线无中途回弹）归票 09 的现有人工验收项，未在本票运行。

## Comments

- 2026-11-29：由 #120 修复分支（f483b91d）的流程收口轮创建。修复与 RED/对照测试已在 f483b91d 合入；本票补齐票面与 evidence，并在 09661a24 加上 spec 要求的动画期豁免诊断与第三条确定性测试。
