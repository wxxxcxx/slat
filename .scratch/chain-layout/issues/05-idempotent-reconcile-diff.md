# 05: 对账改为幂等 diff 并降级 Manual Reconcile

Status: ready-for-agent

Blocked by: 04 - 分割把手、profile CLI 与 reset 撤销

Requires: macos-27, accessibility, screen-recording

**需要构建：** 每趟对账先计算 Window Chain 的目标 frame，再逐窗比较并只写真正不同的窗口；外部动态变化产生 Dirty Mark，Spool 自己的写入不反向置脏。Manual Reconcile 保留为运维收敛入口，不重建链或清空 profile，并且布局产物已经包含可替换动画策略的 from/to 帧对。

- [ ] 对账逐窗口比较目标 frame 与当前事实，只写有差异的窗口；重复对账不产生重复窗口写入。
- [ ] 外部移动、缩放、成员变化和系统事件产生 Dirty Mark；Spool 自身刚执行的布局写入不会通过几何回声反向触发新对账。
- [ ] `spool reconcile` 与 alt+r 继续请求 Manual Reconcile，但它不重建 Window Chain、不改变 profile、不清除 Focus，也不绕过 Gate。
- [ ] Manual Reconcile 在链已收敛时完成一次无写入收敛；存在差异时只修正差异窗口。
- [ ] 布局结果提供每个窗口的 `(from, to)` frame pair 与 TransitionPolicy 接口；当前策略为 instant，不产生动画。
- [ ] 只有目标 frame 与事实不同的窗口进入写入报告；报告能区分跳过、写入、拒绝和后续再收敛原因。
- [ ] EngineHost + scripted desktop 覆盖零写入重复对账、单窗口差异写入、外部移动置脏、自身写入不置脏与 Manual Reconcile 保留链/profile。
- [ ] 真实机器 `RM-RECON-001` 证据证明真实 helper 窗口能从错误 frame 收敛到 Window Chain 目标 frame，且 Manual Reconcile 不破坏 profile。
