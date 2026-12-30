# 08: 实现包定时器与剩余动画收单 tick

Status: ready-for-agent
Blocked by: 07b 删除 domain 呈现模块与 containment 三态
Requires: none

**需要构建：** 真实实现 Platform::advance(now) 与 next_deadline()，把定时器清单 B 组剩余时间状态机全部纳入唯一 tick：toast 生命周期与移除回调、underlay、截图淡入、overlay affinity 重试、Space 切换/合成手势/Space 生命周期读回（改非阻塞状态机）、焦点变化去抖、替身 fade 等；删除 QuartzCore 自动动画、CAAnimationDelegate 定时回调、dispatch_after 与 sleep 轮询。单 tick 调度器通过 next_deadline 覆盖实现包所有期限。

- [ ] B 组清单逐项打勾；实现包内无时间驱动的 QuartzCore 动画/回调/独立定时器/阻塞等待（守卫 + 测试）。
- [ ] next_deadline 报出全部内部期限，调度器取最早值唤醒。
- [ ] 假时间测试覆盖 toast 生命周期、affinity 重试、Space 过渡/读回与 fade 完成。
- [ ] IO 超时/采集预算按清单排除且同步等待改 Pending/非阻塞；窗口快照刷新由 tick 发请求、采集留后台线程。
- [ ] 行为验收按真机清单登记待人工验收。
