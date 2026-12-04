# 05: reconcile 系入口并入统一层（手动 reconcile / 显示器变化重排）+ 抑制推广收尾

**需要构建：** 非命令触发的布局变化也平滑：手动 reconcile 对可见 Space 的 changed 窗口走 transition；显示器变化（DisplaysChanged）引起幸存显示器上的重排同样过渡（跨屏窗口不动画——替身绑 Space，无 frame 过渡对象）。事件驱动的 reconcile 高频路径必须有 effect-skip 与动画「无变化零成本」的双重防线，事件风暴不产生动画噪声。Q5（reconcile 是否动画）裁决后按裁决执行。

**阻塞于：** 02（机制贯通）、04（changed 集合规模形态验证过）；owner Q5 裁决。

Status: resolved

Requires: none

Evidence: .scratch/design-standin-animation/evidence-05.json

- [x] 手动 reconcile：可见 Space changed 窗口 transition；不可见 Space 零替身动作
- [x] DisplaysChanged 重排：幸存显示器可见 Space 的 changed 窗口 transition；parked rescue、restore 保持 instant（入口矩阵「不动画」行）
- [x] 事件风暴防线：无几何变化的 reconcile 零 present 调用（effect-skip + changed 集合为空的确定性测试）
- [x] ADR-0040 拖拽期的 ResizeRequest 抑制代码路径与统一层的动画窗口抑制合并为一条（若 02 已实现推广，本票验证两者不双份记诊断）
- [ ] 真机项（display change 重排平滑）登记待人工验收（09 执行）

## Answer

**Q5 裁决（owner 已裁）：** 手动 reconcile 的修正要动画——可见 Space 的 changed 窗口统一走 transition；事件驱动的 reconcile（窗口出现/关闭/移动、Space 切换、规则移动）保持入口矩阵的 instant 语义，避免事件风暴产生动画噪声。

**逐条实现事实（2026-11-29）：**

- **PassOrigin 补齐（ADR-0042 的事实数据轴）**：`PassOrigin` 新增 `Reconcile`（Manual Reconcile）与 `DisplayReflow`（显示器变化重排）两个变体，保留 `Command` 与 `Background`（startup / 事件驱动 reconcile / 规则移动 / Space 切换尾 / layer toggle）。新增 `PassOrigin::begins_layout_animation()` 作为 origin→「可否起新动画」的单点纯值；`TimelineAnim::decide` 的 `may_begin` 改用它，运行中的 timeline 仍无论 origin 都 hold/retarget。
- **origin 穿线**：`on_tick` 从 dirty mark 计算 origin（含 `DisplaysChanged` → DisplayReflow，含 `ManualReconcile` → Reconcile，其余 Background），经 `sync_windows(origin)` → `sync_windows_once` → `sync_visible_spaces_with_snapshot_pipeline/_with_snapshot` → `apply_layout_for(display, origin)` 到达呈现策略。`request_reconcile` 直接以 `PassOrigin::Reconcile` 跑其 bounded retry。startup 的 `retile_and_apply`、规则移动、container/slot 的 Space move tail 保持 Background。
- **可见 Space 边界天然成立**：reconcile 只对 Visible Space 调 `apply_layout_for`，不可见 Space 不进入布局趟，故零替身动作；这一点由确定性测试固定。
- **parked rescue / restore 保持 instant**：`finish_parked_rescue` 走 `write_reanchored_park` 的直接 `place_instant`，不经过 `LayoutPresentation`；maximize exit restore 同理。proxy/park effect 在 `transition_decision` 里恒为 `Write`。**〔标注 2026-12-04：「proxy effect 恒为 `Write`」已被 ADR-0044 的 2026-12-04 Amendment（item #138b）取代——常驻 Snapshot Proxy 参与四支谓词，不再短路成 instant 写；本条保留落地时的历史事实，不改写。〕**
- **事件风暴双重防线**：diff 的 effect-skip 让「目标等于记忆 effect」的窗口落到 `SettleInPlace`，不产生 `Write` action；无几何变化的 reconcile 因此零 `present` 调用。确定性测试同时覆盖「收敛后的 Manual Reconcile 零 present」与「ApplicationActivated + DisplaysChanged 连续 8 轮零 present」。
- **抑制合并验证**：`ManagedStandIns` 对同一窗口的 drag 抑制集与 transition 抑制集只做一次判定、发一条诊断（drag reason 优先），结束时两个 owner 独立释放；新增测试断言「同窗双 owner → 一条诊断、一次 Deferred，drag 结束后 transition owner 仍抑制」。
- **测试计数**：domain 353→354（+1 origin 策略）；daemon 606→614（+6 reconcile/display/风暴/rescue 入口测试 +1 `TimelineAnim` origin 单测 +1 双 owner 抑制诊断测试）；platform 325 不变（未触 platform）。除评审收口强化了不可见 Space 测试外，既有测试断言零改动。
- **真机项**：display change 重排平滑按 `docs/agents/real-machine-regression.md` 登记为 `待人工验收`，统一在票 09 执行；本票未运行任何真机。
- **评审收口（2026-11-29）**：ADR-0042 决策 2 的 Q5 例证改为与裁决一致；spec 入口矩阵「规则应用」行按实现改为 `PassOrigin::Background`（规则移动的动画收口延后到后续票）；`a_manual_reconcile_leaves_an_invisible_spaces_window_untouched` 原先被 `ScriptedDesktop` 的 display-Space 过滤挡在布局趟之外（空过），现置 `ignore_display_space_filter` 让窗口真正进入 pass，并在同一测试内用可见 Space 的漂移窗口做动画对照；daemon 计数仍为 614（未新增测试）。
