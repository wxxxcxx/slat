# 定时器清单（已确认分类 2026-12-30）

口径：IO/OS 等待超时不算定时器；凡按时间推进业务或呈现状态、自行重排下一次运行的调度都算。
"单 tick 驱动" = 每项改为 `next_deadline()` 吐出的截止时刻，由唯一 tick 调度器取最早值唤醒并在
同一 `now` 上推进；不再有 `dispatch_after`、`thread::sleep` 轮询、QuartzCore 自动动画回调
或后台线程自排周期。

## A. daemon 业务状态机（ticket 04 已收拢进 Engine/tick deadline）

| # | 状态 | 项 | 现状位置 | 现状周期/期限 |
|---|---|---|---|---|
| A1 | [x] | Engine Loop 节拍 + 200ms 空闲兜底 | `engine_loop.rs`（单调度器） | `min(engine, platform, host, dirty?loopHz:None, 200ms)` |
| A2 | [x] | vanished surface 遮蔽 / retired 清理 | `reconcile/mod.rs`, `identity/mod.rs`, `engine_host/tick_schedule.rs` | 2s / 5s TTL deadline 查询 |
| A3 | [x] | Space handover 过期清理 | `identity/handover.rs` | 配对窗 deadline 查询 |
| A4 | [x] | 窗口存活轮询 | `reconcile/liveness.rs`, `tick_schedule.rs` | 200ms deadline 查询 |
| A5 | [x] | 新窗写入再确认 | `engine_host/appeared.rs`, `reconcile/events.rs` | 250ms × 2 次 deadline 查询 |
| A6 | [x] | Overlay reveal 退场防抖 | `engine_host/overlay_reveal/*` | 退场 deadline 查询 |
| A7 | [x] | 替身控件动作确认 / 回退 / grace 到期 | `engine_host/standins/controls*.rs`, `control_grace.rs` | grace/fallback deadline 查询，now 注入 |
| A8 | [x] | Session window set 轮询 | `standins/session_poll.rs`, `standins/floating.rs` | 1s deadline 查询，now 注入 |
| A9 | [x] | Toast 驻留与撤场 | daemon toast（边沿触发）+ `slat-platform/src/toast` | daemon 无定时器；CA 生命周期归 B4/ticket 08 |
| A10 | [x] | Floating geometry settle | `engine_host/floating.rs` | 跨帧状态机 + 250ms deadline；无阻塞 sleep |
| A11 | [x] | Restore / container move settle | `engine_host/space/moves.rs`, domain `RESTORE_SETTLE` | 同步有界 IO 读回等待（C 组排除，guard allowlist，注释说明） |
| A12 | [x] | 后台 Space 发现/布局退避 | `space/bg_pipeline.rs`, `bg_settle.rs`, `tick_schedule.rs` | 150ms / 1–30s / 60s deadline 查询 |
| A13 | [x] | 后台 snapshot 刷新调度 | `snapshot_worker/worker.rs`, `standin_host/runtime.rs` | tick 发起 Refresh + deadline 查询 |
| A14 | [x] | 原生按压逾期诊断 | `reconcile/events.rs`, `tick_schedule.rs` | 10s deadline 查询 |
| A15 | [x] | 缺失窗口事实重试节奏 | `Layout Scheduler` + `prepare_window_snapshot` 闸门 | 已走 tick，无独立定时器（登记确认） |

## B. 平台/呈现 impl 内部（需 `Platform::advance(now)` 或 impl deadline 查询，经唯一 tick 推进）

| # | 状态 | 项 | 现状位置 | 现状周期/期限 |
|---|---|---|---|---|
| B1 | [x] | 替身飞行帧与透明度 | `daemon/frame_animator.rs`, `slat-platform/src/system_standin/port.rs` | `NSAnimationContext` + 时长 |
| B2 | [x] | 替身 fade out | `system_standin/fade.rs` | `NSAnimationContext` + completion |
| B3 | [x] | 截图层交叉淡入 | `system_standin/snapshot_buffer.rs` | `CABasicAnimation` opacity |
| B4 | [x] | Toast 生命周期动画 + `CAAnimationDelegate` 移除回调 | `toast/style.rs:159,210,244`, `toast/registry.rs:224` | `CAAnimationGroup` 时长 |
| B5 | [x] | Underlay 动画 | `underlay/animate.rs:416-425` | `CABasicAnimation` |
| B6 | [x] | Overlay affinity 归属重试 | `overlay/affinity.rs:28-35` | 250ms / 500ms / 10s |
| B7 | [x] | Space 切换系统过渡等待 | `skylight/switch.rs:13-27` | 16ms 轮询 / 2s / 2ms pump / 100ms |
| B8 | [x] | 合成 Space 手势步进 | `skylight/gesture.rs:45-48` | 16ms 步 / 30ms 组间隔 |
| B9 | [x] | Space create/destroy/move 读回等待 | `skylight/space_lifecycle/mod.rs:19-20` | 50ms 轮询 / 3s |
| B10 | [x] | Focus 变化去抖 | `system_focus_source.rs:64` | `dispatch_after` |

## C. 排除（IO / OS 超时 / 采集预算 / 测试脚手架，不排 tick）

- AX 消息超时、远程扫描预算、RPC admission 等待超时、worker 子进程 timeout/linger/
  reader finalization、`window_space_worker` 5ms/20ms 子进程轮询、共享内容缓存 TTL。
- 窗口快照采集预算：初始等待 750ms、pid 预算 250ms、无响应应用冷却 1–60s（属 IO 退避策略；
  但禁止阻塞 tick 线程的同步等待必须改成返回 `Pending` 的方式）。
- 测试/调试 seam 的延时（`debug_seam.rs`）、探针超时。

## 待定分类点

1. B7/B8/B9 现在在平台原语里同步等待/循环，是否全部改成非阻塞状态机由 `advance(now)` 推进（推荐是）。
2. C 中窗口快照采集预算是否保持"IO 退避"排除（推荐是），仅把同步等待改成 `Pending`。
3. A13 后台 snapshot worker 是否改由 tick 发起刷新请求（推荐是，采集仍在后台线程）。


## 08 收敛说明（2026-12-31）

- B7：`settle_after_post*` 以注入的 `now`/等待函子推进 deadline 状态机，生产端口在轮次间用 run-loop turn 服务消费 tap；真机切换行为待人工验收。
- B8：`StretchPacer` 暴露以注入 `now` 推进的步进等待状态，假时间测试覆盖；生产手势发送用 run-loop turn 等待下一组。
- B9：`ReadbackWait` 是纯 deadline 轮询状态机（`Ready/Pending/TimedOut`，假时间测试）；create/destroy/move 适配器在 `Pending` 轮次间服务 run loop，3s 预算不变。
