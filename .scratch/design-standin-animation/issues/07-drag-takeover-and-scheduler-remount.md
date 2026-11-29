# 07: 拖拽接管进行中的过渡（follow/transition 双时钟共存）+ 拖拽路径挂载统一调度器

**需要构建：** 动画进行中用户抓住 Split Handle：被拖 Split 级联集合内的 transition timeline 移交 follow 模式（1:1 跟手，无 tween），手势落点按既有落地收敛；级联外仍在动画的窗口继续走完（Q9 裁决默认）。同一 Space 上 follow 与 transition 两种时钟并存且互不干扰。同时完成唯一的名义迁移：ADR-0040 拖拽替身的呈现调用（cover/follow/withdraw）改挂统一调度器——行为等价重构，票 01-08 全部确定性断言与 `RM-INPUT-002` 契约原样成立。

**阻塞于：** 02（调度器）、03（retarget 语义）；owner Q9 裁决（级联外窗口继续与否）。

**Status:** resolved

**Evidence:** `.scratch/design-standin-animation/evidence-07.json`

- [x] 动画中 MouseDown 把手：级联内窗口 transition → follow 移交，每 tick present 零窗口写（ADR-0040 语义不变）
- [x] 级联外动画窗口继续走完或取消（按 Q9 裁决），与手势无几何干扰
- [x] MouseUp：落位收敛到最新目标；拖拽前未完成的 transition 不重复落位
- [x] 拖拽路径挂载统一调度器：票 01-08 既有测试全绿（行为等价证明），`RM-INPUT-002` 断言不变
- [x] 手势取消路径（Space 离开/应用终止/daemon 停止）对被移交窗口恢复动画前 rect（票 07 修订语义）

## Answer

**逐条实现事实（2026-11-29，runtime commit `3ea5db23`）：**

- **接管经统一呈现契约，不绕过 transition 层**：domain 新增 `FollowTakeover { window_id, origin }` 与 `InterruptibleLayoutPresentation::take_over_for_follow`（默认 `None`）。`TimelineAnim` 把 `TransitionScheduler::take_over` 的摘除结果交回；`InstantPresentation` 只继承默认，`layout_presentation.rs` 未改一字，ADR-0042 决策 3 的结构性关闭与其守卫原样通过。手势不再对「窗口是否在动画」无知：`cover_split_handle_drag_windows` 对级联内每个叶子先向策略要接管，接管成功的窗口从 MouseDown 起只有 follow 一条呈现时钟（scheduler 中已无其 timeline）。
- **接管不重建 cover、不写真实窗口**：被接管窗口的替身已在过渡期呈现，走 ADR-0040 的「已有替身就复用」分支；MouseDown 不重 present、不重复 park。每个 follow tick 仍只 present、零 writer 调用。接管发生时立刻把 transition 抑制集重算为剩余动画窗口，并记一条 `layout transitions handed over to the split handle drag` Notice（工程规则 5）。
- **Q9（级联外继续）**：接管集合 = 被拖 Split 的 `all_leaves()`；级联外 timeline 原样留在 scheduler，引擎 loop tick 继续推进并在自己的目标上落位，落位只写该窗口，不触碰任何 follow cover。三窗口 insert 动画中抓内层 Split 把手的确定性测试同时断言「只接管 {1,2}」「{3} 继续并在自己目标上单独落位」「级联窗口零写入」。
- **MouseUp 收敛到最新目标、不重复落位**：被接管窗口（`takeover_origin.is_some()`）加入 `apply_interactive_layout` 的 `parked` 集合，因此同时进入 `ParkedLandingWriter` 两段式与 `write_through`——交互落地把它们直写到最新布局目标，绝不在 follow cover 上再起一条 timeline（票 04 的 follow 直写语义）。scheduler 里已无其 timeline，整段动画时长内 `advance_transitions_by` 不 present、不落位，故 MouseUp 只有这一次落位。指针未移动就释放同样收敛：两段式写最新目标一次。
- **取消路径（修订语义）**：`cancel_all_pointer_interactions`（Space 离开、应用终止/隐藏、Stage Manager、daemon 停止共用）走 `withdraw_split_handle_drag_standins_after_cancel`；被接管窗口发一次 `place_interactive` 写回**动画前 rect**（transition 首帧覆盖前的那一帧，跨 retarget 保持），随后撤离 cover——不回到过渡中间帧、也不停在拖拽预览帧。写被拒时 cover 保留、Error 诊断，由 reconcile 收敛；恢复动作另记 `layout transitions restored their pre-animation frame after a canceled drag` Notice。落地跳过写（`Skipped(AlreadyAtTarget)`）的防御分支对被接管窗口写最新布局目标（读不到时回退动画前 rect），不会把已停放的窗口留在屏外。
- **名义迁移（行为等价）**：拖拽路径与统一层的两个接触点都改经策略契约——接管经 `take_over_for_follow`，落地经票 04 已有的 `apply_interactive_layout_with_presentation` + `write_through`（被接管窗口现在也在其中）；cover/follow/withdraw 的呈现调用继续写同一个 `StandInPresenter` sink（ADR-0041 §3「两个时钟同一个 sink」），Follow 时钟本身按 ADR-0042 决策 5 不进策略接口。行为等价由票 01-08 既有断言零改动全绿证明；`RM-INPUT-002` 的 `probe interactive layout` 契约（`written`/`begins`）未修改，Slot Drag commit 路径的 `write_through` 集合仍为空、语义不变。
- **测试计数**：domain 357→358（+1：Instant 策略无可移交）；daemon 625→630（+5：调度器接管回执、接管后双时钟不重叠/零写/单次落位、Q9 级联外继续且无几何干扰、取消恢复动画前 rect、无拖动释放单次收敛）；platform 325 不变（未触 platform）。无改名/删除，账本无需更新。`cargo test --workspace` 1494 passed / 23 suites；`./scripts/check` exit 0；`cargo fmt --all` 干净。
- **真机**：本票验收全部为确定性测试；「动画中拖把手接管（跟手无 >1 tick 滞后、无双重过渡、级联外继续）」与「取消后被接管窗口恢复动画前 rect、无残留/裸露」已登记票 09 `待人工验收`，本票未运行任何真机用例。

## Comments

- 2026-11-29：实现完成。接管经呈现策略契约移交（`take_over_for_follow`），MouseUp 经 `write_through` 直写最新目标；Q9 取推荐默认（级联外继续）。真机项归票 09。
