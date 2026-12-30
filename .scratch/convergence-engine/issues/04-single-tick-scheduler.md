# 04: 单 tick 调度器收拢 daemon 定时器

Status: resolved
Blocked by: 03 收敛引擎抽出
Requires: none

**需要构建：** daemon 只保留一个 tick 调度器：取 engine 与 platform 的最近 deadline、有脏时的 loopHz 节拍和 200ms 空闲兜底的最小值唤醒，同一 now 注入全链路。定时器清单 A 组的 daemon 业务状态机（清理、轮询、确认重试、overlay 退场防抖、控件动作期限、会话轮询、浮窗结算、restore 结算、后台 Space 退避与布局、后台快照刷新调度、诊断期限等）全部改成 deadline 查询，不得保留独立定时器或阻塞 sleep 轮询；收敛且无输入时休眠，事件源唤醒下一帧。

- [x] A 组清单逐项打勾；代码中无 dispatch_after/自排周期/sleep 轮询残留（测试与守卫证明）。
- [x] 收敛后静止不写入；注入事件唤醒后下一帧推进；200ms 兜底帧触发一次 advance。
- [x] 阻塞式浮窗结算改为跨帧状态机，由假时间测试覆盖。
- [x] 同一 now 注入 Engine 与 platform，判定逻辑不自读时钟。
- [x] 固定逻辑步/补步不引入，round-based 判定与丢积压语义保留。

## Answer

- 单 tick 调度器：`slat-engine::tick` 提供 `next_tick_deadline` / `next_loop_deadline` 纯函数，按
  `min(engine.next_deadline(), platform.next_deadline(), host.deadline, dirty ? loopHz 帧格 : None,
  200ms idle)` 计算下一次唤醒；`engine_loop.rs` 是唯一 `dispatch_after_to_main` 调用点，dirty 帧格沿用
  `next_loop_deadline` 的丢积压语义（超时立即下一帧，不补步）。
- 休眠/唤醒：`engine_loop::InputSender` + `LoopWake` 让 IPC、热键、AX/系统事件、指针、Stage Manager、
  snapshot worker、后台 Space worker 的结果都唤醒主循环；`LOOP_GENERATION` 使旧定时回调失效，
  收敛且无输入时按 200ms 兜底休眠。
- 同一 now 注入：`EngineHost::on_tick_at(now)` 把同一个 `now` 传给 `Engine::observe/converge`
  （内部 `platform.advance(now)`）以及 tick 内所有 A 组状态机；生产事件入口使用
  `on_window_fact_at` / `on_system_event_at` / `on_pointer_event_at`，测试 wrapper 保留旧签名。
- A 组 deadline 查询：`EngineHost::host_next_deadline(now)` 聚合 A2 retired/vanished TTL、A3 handover
  配对窗、A4 liveness 200ms、A5 appeared 250ms 再确认、A6 overlay reveal 退场 deadline、A7 控件动作
  grace/fallback、A8 session poll 1s、A10 浮窗结算、A12 后台 Space 冷却/settle 重试、A13 snapshot
  refresh、A14 native press 10s 逾期诊断、frame animation 端点；A15 已走 tick，无独立定时器。
- A10 浮窗结算：`move_floating_by_at` / `apply_floating_geometry_at` 写入后做一次非阻塞观测；若帧已
  更新立即返回原有 outcome，未更新则进入 `FloatingSettle` 跨帧状态机并在后续 tick 按注入 `now`
  轮询，`SETTLE_TIMEOUT_MILLIS` 到期丢弃；不再 `thread::sleep` 20ms 轮询。
- A13 snapshot worker：后台线程只做阻塞采集，周期 refresh 由 tick 的 `refresh_if_due(now)` 发送
  `Refresh` 命令，`next_deadline` 暴露给调度器；线程内 `recv_timeout` 自排周期已删除。
- 守卫：`scripts/check-workspace::check_timer_residue` 禁止 A 组 crate 出现 allowlist 外的
  `dispatch_after`、`thread::sleep` 轮询，以及 snapshot worker 的 `recv_timeout` 自排周期；allowlist
  仅含单调度器、debug-only stall/e2e delay 与 C 组有界 IO 等待。
- 假时间测试：`crates/slat-engine/src/tests/tick.rs`（idle 200ms、各 deadline 取最小、dirty 帧格与
  丢积压）；`crates/slat-daemon/src/engine_host/tests/single_tick.rs`（收敛 idle 不写入、注入事件
  唤醒下一帧、200ms 兜底 tick 注入 now 到 `Platform::advance`、A 组 deadline 查询、浮窗跨帧结算与
  超时）。

## Comments

- 范围决策（supervisor 确认）：A11 的 restore 与 container move readback 保持同步命令/关停语义，
  本票不把 RPC/quit 响应跨 tick 延迟；`space/moves.rs` 的 10ms 轮询与 `slat-domain` restore 的
  `RESTORE_SETTLE` 等待是有界同步 IO 读回等待，按 timer-inventory C 组排除并列入
  `scripts/check-workspace` 的 `TIMER_SLEEP_ALLOWLIST`，注释说明原因。
- A9：daemon Toast 为边沿触发、无独立定时器；Toast 驻留/撤场动画与 `CAAnimationDelegate` 回调属于
  B4，留待 ticket 08 的 `Platform::advance(now)` 收拢，本票未触碰 B 组实现包定时器。
- 系统探针的 idle 场景仍按旧 60Hz 常量断言；空闲休眠后其真实机断言需在 ticket 10 真机清单同步
  （本票未运行真机测试）。
