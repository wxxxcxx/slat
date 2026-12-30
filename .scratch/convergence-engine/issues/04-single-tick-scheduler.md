# 04: 单 tick 调度器收拢 daemon 定时器

Status: ready-for-agent
Blocked by: 03 收敛引擎抽出
Requires: none

**需要构建：** daemon 只保留一个 tick 调度器：取 engine 与 platform 的最近 deadline、有脏时的 loopHz 节拍和 200ms 空闲兜底的最小值唤醒，同一 now 注入全链路。定时器清单 A 组的 daemon 业务状态机（清理、轮询、确认重试、overlay 退场防抖、控件动作期限、会话轮询、浮窗结算、restore 结算、后台 Space 退避与布局、后台快照刷新调度、诊断期限等）全部改成 deadline 查询，不得保留独立定时器或阻塞 sleep 轮询；收敛且无输入时休眠，事件源唤醒下一帧。

- [ ] A 组清单逐项打勾；代码中无 dispatch_after/自排周期/sleep 轮询残留（测试与守卫证明）。
- [ ] 收敛后静止不写入；注入事件唤醒后下一帧推进；200ms 兜底帧触发一次 advance。
- [ ] 阻塞式浮窗结算改为跨帧状态机，由假时间测试覆盖。
- [ ] 同一 now 注入 Engine 与 platform，判定逻辑不自读时钟。
- [ ] 固定逻辑步/补步不引入，round-based 判定与丢积压语义保留。
