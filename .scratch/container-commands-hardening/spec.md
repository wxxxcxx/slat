# WindowSpace bridge 故障隔离与容器迁移证据

> **Status:** ready-for-agent
> **来源：** `.scratch/container-commands/spec.md`、ADR-0013，以及 2026-11-18 双轴代码评审与随后完成的代码库设计。
> **范围：** 只收敛 macOS 27 Window-to-Space bridge 的故障隔离、多窗口子树真机证据和跨显示器 follow 证据；不重新定义容器命令的领域语义。

## 问题陈述

现有生产路径直接在 daemon 地址空间调用私有 WindowServer dispatcher。ABI 检查不能防止 dispatcher 在运行时触发 signal、Objective-C exception 或协议失败；一旦发生，整个 daemon 可能退出。现有真机 case 又只移动单窗口，跨显示器 case 仅凭 daemon 状态声称 follow 成功，无法证明完整能力。

## 核心决策

- 保留 `WindowSpaceMoving` 这个外部 interface；不新增 domain port。
- 私有 bridge 在一个由 Spool 控制的 one-shot child worker 中执行；daemon 只负责监督、membership 读回和 Engine 提交。
- 移动结果为 `Dispatched`、`Unsupported`、`Failed` 或 `Indeterminate`：
  - `Unsupported` 与 `Failed` 只在 dispatch 开始前产生；
  - `Dispatched` 表示 dispatcher 已返回；
  - `Indeterminate` 表示 worker 已开始 dispatch，但随后崩溃、超时或协议截断；
  - `Dispatched` 和 `Indeterminate` 都必须以 membership 读回决定最终用户结果。
- bridge 已开始后不得自动 fallback 到旧 SLS；旧 SLS 只用于调用前确认 bridged 能力不可用的旧系统。
- 整个容器子树的窗口作为一个 Batch 一次提交，不拆成逐窗口重试。
- 真机 follow 必须读回实际系统焦点，不能只相信 daemon 内部状态。

## Tickets

1. **01 — 隔离 WindowServer bridge 并保留精确移动结果。** 无前置；建立 worker seam、四态结果、进程级故障测试和两窗口真机闭环；同一 batch 路径同时覆盖单窗口能力。
2. **02 — 真实迁移 Tiling split 子树到另一个 Space。** 阻塞于 01；证明多窗口 Batch、目标树接纳、源焦点回退和恢复。
3. **03 — 跨显示器移动的真实 follow 与测试分类。** 阻塞于 01；证明方向与精确 DisplayID、实际 follow 焦点、Floating 语义和 runbook 分类一致。
4. **04 — Uncertain dispatch 安全提交门禁。** 无前置；修复 started 后非法协议误分类与源/目标 transient membership 下的过早提交。
5. **05 — Worker 协议边界与 fallback 证据。** 阻塞于 04；收敛进程协议架构边界、module 拆分和 legacy fallback 测试。
6. **06 — 真机 case 与证据契约收口。** 阻塞于 04；统一 profile/分类/粒度、当前 HEAD 证据，并撤回未经授权的全局 geometry 变更。

## 完成定义

全部 ticket 完成后，回到 `.scratch/container-commands/spec.md` 与 Ticket 07 做整体验收：相关 deterministic、contract、E2E、system 与完整 core 真机套件必须通过，最终代码评审不得遗留高/中严重度问题。

## Ticket 01 implementation note

- Ticket 01 已建立 same-executable hidden worker、版本化请求/事件协议、四态结果、硬超时与输出上限；daemon 与 system-probe 入口都在 AppKit/CLI startup 前路由 hidden worker。
- 确定性进程测试使用可注入 child command 覆盖 spawn failure、dispatch 前 unsupported/failed、`started` 后 signal/timeout/stdout truncation/malformed protocol，并断言 supervising process 存活。成功 bridge/legacy 的真实 ObjC/SLS dispatch 不在这些 fake child 测试范围内。
- `RM-SPACE-002` 以两个 split 窗口完成目标 Space 迁移与恢复，同时覆盖多窗口 batch 与单窗口能力；最终 clean-HEAD run ID、窗口 ID 与 duration 以 runbook 的 Current HEAD Evidence 为准。多窗口 split 和跨显示器 follow 分别由 Ticket 02/03 收口。
