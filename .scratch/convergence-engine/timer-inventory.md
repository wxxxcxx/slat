# 定时器清单（已确认分类 2026-12-30）

口径：IO/OS 等待超时不算定时器；凡按时间推进业务或呈现状态、自行重排下一次运行的调度都算。
"单 tick 驱动" = 每项改为 `next_deadline()` 吐出的截止时刻，由唯一 tick 调度器取最早值唤醒并在
同一 `now` 上推进；不再有 `dispatch_after`、`thread::sleep` 轮询、QuartzCore 自动动画回调
或后台线程自排周期。

## A. daemon 业务状态机（本票收拢进 Engine/tick deadline）

| # | 项 | 现状位置 | 现状周期/期限 |
|---|---|---|---|
| A1 | Engine Loop 节拍 + 200ms 空闲兜底 | `engine_loop.rs:75,170,189` | loopHz（默认 60）+ `dispatch_after` |
| A2 | vanished surface 遮蔽 / retired 清理 | `reconcile/tick.rs:8,26` | 2s / 5s TTL |
| A3 | Space handover 过期清理 | `identity/handover.rs` | TTL |
| A4 | 窗口存活轮询 | `reconcile/liveness.rs:24` | 200ms |
| A5 | 新窗写入再确认 | `engine_host/appeared.rs:9-10` | 250ms × 2 次 |
| A6 | Overlay reveal 退场防抖 | `engine_host/overlay_reveal/*` | 退场 deadline |
| A7 | 替身控件动作确认 / 回退 / grace 到期 | `engine_host/standins/controls*.rs`, `control_grace.rs` | 800ms / 1.5s / 2s / 4s 等 |
| A8 | Session window set 轮询 | `standins/session_poll.rs:9` | 1s |
| A9 | Toast 驻留与撤场 | daemon toast + `slat-platform/src/toast` | `ToastPresentationSpec::lifetime_seconds` |
| A10 | Floating geometry settle | `engine_host/floating.rs:271-306` | 250ms 超时 / 20ms `thread::sleep`（阻塞式） |
| A11 | Restore / container move settle | `engine_host.rs:344-360`, domain `RESTORE_SETTLE` | 300ms / 2s |
| A12 | 后台 Space 发现/布局退避 | `space/bg_pipeline.rs:20-24`, `bg_settle.rs:14` | 150ms / 1–30s / 60s |
| A13 | 后台 snapshot 刷新调度 | `snapshot_worker/worker.rs:128` | 100ms + refresh_interval |
| A14 | 原生按压逾期诊断 | `reconcile/events.rs:328` | 10s |
| A15 | 缺失窗口事实重试节奏 | `Layout Scheduler` + `prepare_window_snapshot` 闸门 | 已走 tick，无独立定时器（登记确认） |

## B. 平台/呈现 impl 内部（需 `Platform::advance(now)` 或 impl deadline 查询，经唯一 tick 推进）

| # | 项 | 现状位置 | 现状周期/期限 |
|---|---|---|---|
| B1 | 替身飞行帧与透明度 | `daemon/frame_animator.rs`, `slat-platform/src/system_standin/port.rs` | `NSAnimationContext` + 时长 |
| B2 | 替身 fade out | `system_standin/fade.rs` | `NSAnimationContext` + completion |
| B3 | 截图层交叉淡入 | `system_standin/snapshot_buffer.rs` | `CABasicAnimation` opacity |
| B4 | Toast 生命周期动画 + `CAAnimationDelegate` 移除回调 | `toast/style.rs:159,210,244`, `toast/registry.rs:224` | `CAAnimationGroup` 时长 |
| B5 | Underlay 动画 | `underlay/animate.rs:416-425` | `CABasicAnimation` |
| B6 | Overlay affinity 归属重试 | `overlay/affinity.rs:28-35` | 250ms / 500ms / 10s |
| B7 | Space 切换系统过渡等待 | `skylight/switch.rs:13-27` | 16ms 轮询 / 2s / 2ms pump / 100ms |
| B8 | 合成 Space 手势步进 | `skylight/gesture.rs:45-48` | 16ms 步 / 30ms 组间隔 |
| B9 | Space create/destroy/move 读回等待 | `skylight/space_lifecycle/mod.rs:19-20` | 50ms 轮询 / 3s |
| B10 | Focus 变化去抖 | `system_focus_source.rs:64` | `dispatch_after` |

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
