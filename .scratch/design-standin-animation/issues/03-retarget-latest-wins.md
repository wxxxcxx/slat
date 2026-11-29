# 03: retarget 与 latest-wins（动画层的中断语义）

**需要构建：** 动画进行中来新布局变更时，窗口始终朝最新目标过渡：连按交换热键、按住不放（键盘重复）、RPC 连发都不排队、不回弹、不丢命令。active timeline 以当前动画帧为新 from、最新 diff 目标为 to，时长按 Q8 裁决续算；落位永远写最新目标。同窗口同时只有一个 timeline。命令语义本身不变（只有呈现被合并）。

**阻塞于：** 02（timeline 调度器存在）。

**Status:** resolved（2026-11-29 实现轮完成，提交 5a2d413e；Q8 已裁决：转向后时长 = 全时长一半）

- [x] 动画中同窗口新命令：timeline retarget，确定性测试断言落位 rect == 最新目标、无向旧目标的完整回退
- [x] 连按 N 次不同方向：最终落位 == 最后一次命令的布局；命令全部被执行（engine 语义不变，呈现合并）
- [x] 同键重复按：一次动画收敛到同一目标，不产生第二个手势/第二段落位
- [x] retarget 后的 ResizeRequest 抑制与失败可见语义持续成立（不因重定向漏诊断）

实现事实（ticket 03，2026-11-29）：

- 最小路径兑现了票 02 的判断：只动调度器参数。`TransitionScheduler::begin`（`crates/spool-daemon/src/engine_host/transition.rs`）对已在动画的窗口改为 redirect-from-progress：以运行中 timeline 当前帧（调度器按自身时钟现算，调用方传入的陈旧 `from` 被忽略）为新 from、最新目标为 to，时长 = 配置全时长的一半（Q8）；新窗口仍全时长。domain 的 `TransitionDecision::Begin{running:true}` 路径与 `TransitionHold` 不变。
- 确定性测试：调度器 2 处——`retargeting_redirects_from_current_progress_over_half_the_duration`（原 restart 测试改名，断言 retarget 后首帧严格介于转向时刻进度与新目标之间、99ms 未完/100ms 恰好落位、落位 rect == 新目标）与新增 `rapid_retargets_keep_converging_on_the_newest_target`（30 连发 retarget 风暴不回放起点、最后一次 retarget 后 100ms 内收敛到最后目标）；daemon 端 `a_swap_during_an_animation_retargets_to_the_latest_layout` 强化（90ms 未落位/100ms 落位、转向后 present 严格介于进度与新目标、落位 rect == 引擎现算最新布局目标）+ 新增 `rapid_repeated_swaps_execute_every_command_and_land_once_on_the_last_layout`（3 连发 swap 全部返回 Swapped、chain 反映全部命令、恰好 2 begin park + 2 landing leg、落位 == 最后一次命令布局、抑制集合横跨 retarget 保持、落位后清空、替身撤离）。
- 同目标重复命令沿用票 02 Hold 路径（domain `a_held_window_is_left_to_its_running_timeline`），不产生第二段 timeline；落位拒绝→reconcile 收敛路径（票 02 测试）未改动、仍绿。
- 测试改名已按 guard 要求记入 `test-ledger.toml`（`standinpresentertests-1` replacement）；无测试删除。
- 真机项：本票无独立真机项；真机验收在票 09 统一执行（待人工验收）。
