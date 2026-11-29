# 02: 过渡时间线 + 键盘交换端到端平滑（tracer bullet）

**需要构建：** 用户按 `alt+shift+h/j/k/l` 交换窗口时不再跳变：changed 窗口的替身先呈现并一次 park 离屏停放（ADR-0021 进入次序 + 票 07 语义），替身按配置时长缓动补间到新 frame（引擎 loop tick 推进），结束时两段式落位（屏外改尺寸 → 单次 instant place，票 08 原语）后撤离替身。整条 diff → timeline → presenter → 落位链路第一次端到端贯通。落位被拒时替身保留到 reconcile 收敛（票 04 语义）。含 domain 层插值纯值（`frame_at`、ease-out）与 daemon 层 per-window timeline 调度器（本票只建「新建与播完」，retarget 在 03）。

**阻塞于：** 无（01 已合入 main `ca0c866e`；Q2/Q3/Q8+追加/Q11 已裁决并写入 spec）。

**Status:** ready-for-agent

**Requires:** none

- [x] domain：timeline 插值纯值（`frame_at(0)==from`、`frame_at(duration)==to`、ease-out 单调）确定性测试
- [x] daemon：键盘交换触发 transition——每 changed 窗口先 present 后恰好一次 park；动画期每 tick present 单调趋向目标；结束恰好一次两段式落位、先写后撤
- [x] 落位写被拒：替身保留于目标 rect + 既有 `window write refused` / 保留 Notice 诊断，reconcile 收敛后撤离（票 04 测试形态）
- [x] 动画窗口的 aspect-drift `ResizeRequest` 停车联动被抑制、动画结束恢复，抑制记诊断（ADR-0040 抑制的推广）
- [x] 配置键 `layoutTransitionAnimation` / `layoutTransitionDurationMs` 走 ADR-0036 纯数据管线（默认值按 Q2 裁决）；关闭时键盘交换回到 instant 写
- [ ] 真机验收（keyboard swap 平滑、一步到位、无裸露）按 `docs/agents/real-machine-regression.md` 登记为待人工验收（真机项在 09 统一执行）

实现事实（ticket 02，2026-11-29）：

- domain：`spool-domain/src/transition_timeline.rs`（`TransitionTimeline` + `frame_at` + `ease_out`，端点精确、60Hz 单调、零时长 instant）；`layout.rs` 的 settled 落地拆出 `apply_settled_preview_with_transitions`（`SettledTransitionDirective`：Begin{active} 挑新窗口 present+一次 park、已动画窗口 Hold/重定向）与 `land_transition_window`（两腿 + 先写后撤 + 拒绝保留诊断）；`apply_settled_preview` 原签名保留（委托，票 01 测试不变）。
- daemon：`engine_host/transition.rs` `TransitionScheduler`（per-window timeline、tick 推进、id 序 present、恰好一次 finished）+ `EngineHost::advance_transitions`（on_tick 每边界推进；落位走 domain land；echo arming 手动补）；`apply_layout_for_directed(display, command)` 只有命令路径 Begin 新动画（启动/恢复/reconcile 保持 instant，spec 入口矩阵），运行中的 timeline 对所有 pass Hold/重定向；`standin_host.rs` 抑制集合双所有者（splitHandleDrag / layoutTransition，各自恢复互不覆盖）+ 诊断。
- 配置：`layoutTransitionAnimation`（默认 true）/ `layoutTransitionDurationMs`（默认 200，0–1000）走 spool-config 校验、default.toml、`spool config effective`。
- 确定性测试：domain 8 新增（begin/hold/重定向/关闭 instant/park 拒绝/落位两腿/落位拒绝/hold 跳过）；daemon 4 新增（swap e2e 单调+恰好一次、落位拒绝→reconcile 收敛、关闭 instant、动画中 swap 重定向最新目标）+ standin_host 抑制 1 新增；既有 592 daemon 测试全绿（harness 统一关 transition 开关，注释指向专测）。
- 真机项：待人工验收，在票 09 统一执行。
