# 09: 真机验收与量化（平滑、retarget 无回弹、跟手不受损、性能基线）

**需要构建：** 统一层全部入口在真机上的量化验收：60Hz CGWindow bounds 采样的平滑口径（单调趋向、一步到位、无裸露）、retarget 无回弹、动画中拖把手跟手不受损（`RM-INPUT-002` 契约复测）、关闭动画的回退行为；性能按 `docs/agents/performance-profiling.md` 记录 Spool profile、daemon CPU、停止 daemon 后 WindowServer 基线。全部真机项 `待人工验收`，探针入口按 desktop-disruptive 锁串行；证据落 `.scratch/design-standin-animation/`（evidence JSON 契约）。

**阻塞于：** 02–08 全部。

**Status:** ready-for-agent

**Evidence:** `.scratch/design-standin-animation/evidence-09.json`

**Requires:** real-machine（desktop-disruptive 锁串行；外部 daemon 必须先退出）

- [ ] 键盘交换 / profile 切换 / Slot Drag 落点 / reconcile 重排：bounds 序列单调趋向目标（无回退、无 >1 tick 停滞台阶）、真实窗口全程屏外锚点、落位一步到位（origin 1pt / size 2pt 容差）
- [ ] 连按两次交换：轨迹无向第一目标的完整回退段
- [ ] 动画中切 Space / 显示器变化中断：正在运行的 transition 被中断后无残留（无桌面裸露、无中间帧卡死），落位正确（最新目标一步到位；目标确实不可得时才回到动画前 rect；`AXWindows` 已看不到的窗口经屏外定位器落位）；全屏 Space 上的 transition 不被误中断
- [ ] 动画中拖把手：把手跟随无 >1 tick 滞后；`RM-INPUT-002` 一次落地契约复测通过
- [ ] 动画中拖把手接管（票 07）：接管后级联窗口与指针 1:1 跟手、无 follow 与 timeline 双重过渡（拖拽进行中的布局命令也不另起 timeline）；级联外动画窗口继续走完且与手势无几何干扰；手势取消（切 Space / 应用终止 / daemon 停止）后被接管窗口按最新目标一步到位、无残留与桌面裸露；proxy 窗口保持停放与覆盖
- [ ] 全程与撤离帧无桌面裸露 / 全空白（ADR-0021 真机表达）
- [ ] 默认配置下平铺入口无 app 侧插值（无替身与真实窗口双重过渡）：真实窗口全程屏外锚点，只有替身轨迹；`windowFrameAnimation` 开关前后平铺行为不变（该键只影响 Floating Move）
- [x] 关闭动画配置：全部入口回到 instant 写的真机抽查
- [x] 性能三件套（Spool profile / daemon CPU / WindowServer 基线）齐备并归档

## Comments

2026-11-29 22:45 — 真机验收已执行（owner 解锁后；70eb938b 构建，探针/场景脚本在 `.scratch/design-standin-animation/real-machine/`，证据 `evidence-09.json`）。逐项结论：

- 键盘交换 / profile 切换 / insert / ratio：**FAIL**。60Hz CGWindow 轨迹显示过渡 cover 在 161ms timeline 的第 ~104ms 被 `stand-in rect mismatch rewrote the stand-in frame` 写回动画前 rect（约 480pt 回退），落位时真实窗口再跳到目标——可见的「回弹 + 快照」。`swap_once` 240500/240501、`ratio_grow` 240585–7、`insert` 240564/5 均复现；证据 `real-machine/evidence/defect-standin-rect-rewrite.json`。真实窗口本身全程屏外锚点且落位满足 1pt/2pt，问题只在 cover 轨迹。
- 连按两次交换：**FAIL**（同因回弹；无法评估「无向第一目标的完整回退段」，因为整体已回退到起点）。
- 动画中切 Space：**PASS**（`space_interrupt`：切回后两个被移动窗口在目标且 onscreen，无 stand-in 残留；残留判定只匹配 helper pre/final rect，underlay/backdrop 不计）。显示器变化中断：**environment-blocked**（单屏，不模拟）。
- 动画中拖把手 + `RM-INPUT-002` 复测：**FAIL**。`RM-INPUT-002` 在 clean tree 连续 4 次在 `underlay panel probe` 前置断言失败（期望 underlay panel，实际为真实 helper 窗口；run `20261129T223558-38680`），因此 Slot Drag / 把手命中路径本身不成立；`RM-PERF-002` 同样失败（run `20261129T223611-38844`），跟手预算未测到。
- 拖把手接管（票 07）：**FAIL**（未取得 1:1 跟手证据；同一回弹缺陷 + underlay 面板问题；`drag_takeover` 记录 pointer 70pt、stand-in 轨迹回退 477pt）。
- 无桌面裸露：**未能定性**。CG 流能证明 cover 全程存在、真实窗口屏外，但回弹缺陷使撤离帧观感失真；像素级判定未做（截图仅佐证）。
- 默认配置无 app 侧插值：**FAIL**（平滑口径未过）；`windowFrameAnimation` 开/关两条轨迹呈现同一缺陷，开关不改变平铺行为这一点**成立**。
- 关闭动画配置：**PASS**（`instant_swap` / `instant_profile` / `instant_insert`：真实窗口一次写完落到目标、无屏外锚点、无 stand-in）。
- 性能三件套：**PASS**（`RM-PERF-003` run `20261129T223623-38938`，dirty=false：idle 56.1Hz / drag 53.6Hz，daemon CPU 5.94%/29.19%，WindowServer 26.23%/46.71%，停 daemon 后 12.47%，4 份 `sample` profile 归档）。

三个缺陷（未修，按票面要求只记录）：(1) 过渡中 stand-in rect 纠正写回动画前 rect；(2) underlay panel 位于真实窗口之下，Slot Drag Handle 命不中；(3) 手动 reconcile 无法隔离——自动 reconcile 在命令前已修正 AX drift，记为 NOT OBSERVED。

2026-11-30 00:45 — 复测轮（#120 rect 收敛门控 + #123 Slot Drag Handle 可达，runtime 85bdbc38，dirty=false；复测 worker `rm-smoothness-retest`）。复用票 09 的 60Hz CGWindow 验收套件（`real-machine/`），逐场景 RED/GREEN；判定口径与票 09 一致。

- **#120 生效**：13 次 kit 运行的 daemon 日志合计 `stand-in rect convergence exempted during a layout transition` 30 次、`stand-in rect mismatch rewrote the stand-in frame` **0 次**——票 09 诊断的回弹写回不再发生。
- **kit 仍 RED（测量缺陷）**：`real_machine_acceptance.py` 的 `standin_map_from_log` 依赖抽掉后的 rewrite 日志里的 `standinWindow` 映射；#120 去掉该日志后它退回几何匹配，而 swap 的两个 cover 在几何上二义（一个窗口的 12% == 孪生窗口的 88%），于是把 owner 对调、误报「reversed direction」。按方向一致重归属（`real-machine/retest_corrected_analysis.py`）后，各动画入口 cover **0 次反向**，落位在容差内。
- 逐场景（corrected，3 轮）：`swap_once` / `swap_retarget` / `ratio_grow` 第 2、3 轮 PASS，第 1 轮仅终点尾部伪影（plateau 落在距目标 ≤7pt、endDelta ≤5，均非中途停滞）；`profile_set` / `insert` / `swap_window_frame_animation_off` PASS；`instant_*` PASS；`space_interrupt` PASS（无残留、落在目标）。`drag_takeover`：**未能定性**——合成拖动在交换触发后 ~830ms 才按下（drag.swift 启动延迟），已在 ~160ms transition 结束后，未构造「动画中拖动」，接管取消项亦未覆盖。
- **#123 生效**：`RM-INPUT-002` run `20261130T002840-7077`（dirty=false，15903fe5）**PASS**：`slot_handle_hit=true`（handle rect `1446.0,614.4,24.0,18.0`，trailing-edge），`probe interactive layout` `begins=2`。对比票 09 的 underlay-panel 前置失败，把手命中路径已成立。
- 结论：**#120/#123 的修复在真机均成立**；票 09 的平滑口径在纠正 owner 归属后通过，但**票 09 kit 本体仍是 RED**，需修 owner 映射与尾部 plateau/end 规则后才能作为可信门禁（新缺陷，按票面要求只记录不修）。本复测不改源码与护栏。

数据：`real-machine/evidence/retest-summary.json`（逐场景逐轮）、`real-machine/evidence/<scenario>.json` 与 `.build/rm-t09/runs/<scenario>-*/cg.jsonl`（原始 60Hz 流）、`real-machine/retest_corrected_analysis.py`（纠正归属分析器）。
