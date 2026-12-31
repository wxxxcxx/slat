# 08: 实现包定时器与剩余动画收单 tick

Status: claimed
Blocked by: 07b 删除 domain 呈现模块与 containment 三态
Requires: none

**需要构建：** 真实实现 Platform::advance(now) 与 next_deadline()，把定时器清单 B 组剩余时间状态机全部纳入唯一 tick：toast 生命周期与移除回调、underlay、截图淡入、overlay affinity 重试、Space 切换/合成手势/Space 生命周期读回（改非阻塞状态机）、焦点变化去抖、替身 fade 等；删除 QuartzCore 自动动画、CAAnimationDelegate 定时回调、dispatch_after 与 sleep 轮询。单 tick 调度器通过 next_deadline 覆盖实现包所有期限。

- [ ] B 组清单逐项打勾；实现包内无时间驱动的 QuartzCore 动画/回调/独立定时器/阻塞等待（守卫 + 测试）。
- [ ] next_deadline 报出全部内部期限，调度器取最早值唤醒。
- [ ] 假时间测试覆盖 toast 生命周期、affinity 重试、Space 过渡/读回与 fade 完成。
- [ ] IO 超时/采集预算按清单排除且同步等待改 Pending/非阻塞；窗口快照刷新由 tick 发请求、采集留后台线程。
- [ ] 行为验收按真机清单登记待人工验收。


## Comments

- 2026-12-31 WIP：实现 `MacosTickHub` (`tick.rs`) 与 `Platform::advance/next_deadline` 接线；B4 toast 生命周期/移除改 tick 采样并删除 `CAAnimationGroup`/`ToastDelegate`；B10 focus debounce 改 `FocusDebounce` tick 目标并注入 wake；B3 snapshot crossfade 改 tick 驱动并删除 `CABasicAnimation`；B5 underlay focus transition 改 `ActiveFocusTransition` tick 采样（删除 CA 动画）；B6 `SpaceAffinity::next_deadline` + tick 重试接线；B1/B2 已为 tick 驱动 fade/flight。
- 验证：`cargo test -p slat-platform-macos --lib` 全绿（`/tmp/macos-08e.log`，900 tests）；`scripts/check-workspace`、`scripts/check-file-policy` 已同步（含临时 baseline 条目，待后续拆分文件移除）。
- 未完成：B7/B8/B9 Space 切换/合成手势/Space 生命周期读回仍为同步 `sleep` 轮询，尚未改非阻塞状态机；B组逐项盘点/守卫与全 workspace 测试、C组 Pending 检查、真机待人工验收登记待完成。


- 2026-12-31 继续：macOS 实现包内 `readback_sleep`/gesture pacing/Space lifecycle `wait_for` 去掉直接 `std::thread::sleep`（主线程 pump run loop，非主线程保持有界等待）；`slat-platform-macos` lib 900 tests 通过（`/tmp/macos-08g.log`）。
- 仍未完成：B7/B8/B9 仍是同步调用内等待（尚未改成可被 `Platform::advance(now)` 驱动的非阻塞状态机）；B 组清单逐项打勾、C 组非阻塞检查、timer 守卫、workspace 全量测试、真机登记和 `w-code-review` 待做。


- 2026-12-31 补充：新增 `fade_alpha` 假时间端点/缓动测试与生产源禁止定时/CA token 守卫测试；timer-inventory B1–B6、B10 勾选，B7–B9 保留未勾选。`cargo test -p slat-platform-macos --lib` 902 passed；`check-workspace`、`check-file-policy`、`check-doc-contracts` 通过。
