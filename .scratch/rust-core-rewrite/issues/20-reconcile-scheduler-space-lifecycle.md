# 20: 迁移窗口事实、对账、调度与 Space 生命周期

**需要构建：** Rust daemon 能观察窗口事实，用 Dirty Mark、Gate 与 Layout Scheduler 决定何时对账，并在每个 Space 和多显示器之间维持正确的成员与树生命周期；Manual Reconcile 可端到端工作。

Blocked by: 17

Status: ready-for-agent

- [ ] AX 窗口出现、移动、尺寸、最小化、恢复、消失事实只置脏，不直接决定布局。
- [ ] Scheduler、Dirty Mark、两个 Gate 和 0.3 秒检查节拍保持现有语义；闸门关闭时标记不丢。
- [ ] Manual Reconcile 保留树和比例，只修正成员、焦点与几何，返回 `ran/queued/disabled`。
- [ ] 每 Space 树、当前 Space、活动显示器、Space 切换和应用激活/退出行为完成 parity。
- [ ] 真实 probe 覆盖六类窗口通知、AX↔CGWindowID、Space 与显示器读数。
- [ ] 相关 Reconcile、Scheduler、SyncTick、Space 与 WindowObservation suites 有终态替代。
