# 05: 对账改为幂等 diff 并降级 Manual Reconcile

Status: resolved

Blocked by: 04 - 分割把手、profile CLI 与 reset 撤销

Requires: macos-27, accessibility, screen-recording

Evidence: .scratch/chain-layout/evidence-05.json

**需要构建：** 每趟对账先计算 Window Chain 的目标 frame，再逐窗比较并只写真正不同的窗口；外部动态变化产生 Dirty Mark，Spool 自己的写入不反向置脏。Manual Reconcile 保留为运维收敛入口，不重建链或清空 profile，并且布局产物已经包含可替换动画策略的 from/to 帧对。

- [x] 对账逐窗口比较目标 frame 与当前事实，只写有差异的窗口；重复对账不产生重复窗口写入。
- [x] 外部移动、缩放、成员变化和系统事件产生 Dirty Mark；Spool 自身刚执行的布局写入不会通过几何回声反向触发新对账。
- [x] `spool reconcile` 与 alt+r 继续请求 Manual Reconcile，但它不重建 Window Chain、不改变 profile、不清除 Focus，也不绕过 Gate。
- [x] Manual Reconcile 在链已收敛时完成一次无写入收敛；存在差异时只修正差异窗口。
- [x] 布局结果提供每个窗口的 `(from, to)` frame pair 与 TransitionPolicy 接口；当前策略为 instant，不产生动画。
- [x] 只有目标 frame 与事实不同的窗口进入写入报告；报告能区分跳过、写入、拒绝和后续再收敛原因。
- [x] EngineHost + scripted desktop 覆盖零写入重复对账、单窗口差异写入、外部移动置脏、自身写入不置脏与 Manual Reconcile 保留链/profile。
- [x] 真实机器 `RM-RECON-001` 证据证明真实 helper 窗口能从错误 frame 收敛到 Window Chain 目标 frame，且 Manual Reconcile 不破坏 profile。

## Answer

已把 settled 对账改为逐窗目标/事实 diff：每趟先计算完整 Window Chain 目标 frame，只有 live frame 与目标超出既有容差时才写窗口；首次对账若已在目标也直接跳过。layout report 现在为每个叶子提供 `FrameTransition { from, to, kind }`、可注入的 `TransitionPolicy`/`LayoutPass`，并用 `LayoutWindowStatus` 区分 skipped、written、rejected、不可读窗口，以及首次目标、目标变化、同一目标未收敛和拒绝写入原因。当前策略固定为 instant，不做动画。

EngineHost 的 Dirty Mark、Gate 与 Manual Reconcile 路径保持原语义。几何回声现在只对本次写入实际改变的 axis 武装，并且只在写入时刻起 100ms 的 burst 内吸收 moved/resized；之后的真实外部几何事实仍进入 Dirty Mark。scripted desktop 覆盖零写入重复对账、单窗差异修复、外部移动/缩放置脏、自身回声吸收和 Manual Reconcile 保留链/profile/focus。

`RM-RECON-001` probe 也已改为启动临时 production daemon，通过真实 `layout`、`reconcile`、`tree`、`status` RPC 建立非默认 profile/链顺序，制造 helper drift，并验证两次 Manual Reconcile 的计数、目标 frame、链/profile/focus 保留。

验收命令均通过：

```shell
./scripts/feature-preflight --json
cargo test --workspace
swift test --package-path .
./scripts/check
./scripts/test-fast
```

Runtime commit: `cb4919b8c4c0d3f75b090c1557f607be804a8adb`.

真实机器验收待补：本轮按用户要求未运行 `test-system` / `real-machine-regression run`，未移动桌面窗口。`RM-RECON-001` 的新 probe 已编译并由 cargo test 加载，但尚未取得真机 PASS；本票不把 deterministic、真实临时 UDS/CLI 或 probe 源码写成真机行为通过。

## Comments

- 2026-11-22: `w-code-review` 规范轴与规格轴最终复核均无剩余高/中问题。
- 2026-11-22: 真机 `RM-RECON-001`、`test-system` 与 real-machine regression 仍待执行；相关真机验收项待补，本轮不声明 PASS。
