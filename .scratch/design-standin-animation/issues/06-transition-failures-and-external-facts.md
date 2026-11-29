# 06: 过渡期失败与外部事实（窗口消失 / Space 离开 / 显示器变化的中断落位）

**需要构建：** 动画是意图，不是真值：动画中真实窗口被外部关闭/最小化/隐藏/终止时 timeline 取消、替身由既有 reconcile 收敛路径 dismiss、无残留；动画中切 Space 或显示器变化时，被取消的 transition 按取消时刻最新目标立即落位（ADR-0032 不回滚），目标不可得时恢复动画前 rect 并记诊断；替身 Space 错位照旧走 ADR-0024 销毁重建兜底。全部失败可见（Error/Notice 诊断），不静默、不假成功（工程规则 5）。

**阻塞于：** 02（transition 存在）、05（reconcile 系入口在场，取消路径与其共享收敛代码）。

Status: needs-info

Requires: none

- [ ] 动画中窗口消失：timeline 取消 + 无替身残留 + 无落位写（确定性测试）
- [ ] 动画中 Space 切换：手势立即生效（Space 切换路径零额外延迟）；原 Space transition 按最新目标落位或恢复动画前 rect，路径二选一有诊断
- [ ] 动画中显示器变化：既有 cancel 语义扩展到 transition（对齐 ADR-0040 取消路径）
- [ ] ADR-0024 销毁重建兜底对 transition 替身成立（复用既有路径，无第二套机制）
- [ ] 每条失败路径有可过滤诊断；「没做到」不报成成功（工程规则 5 的动画层清单化）
