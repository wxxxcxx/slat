# Session Window Set 每秒轮询一次全会话窗口元数据

> Status: Accepted. Partially supersedes ADR-0010: it replaces “no automatic polling” with a one-second
> Session Window Set fallback. Manual Reconcile remains an explicit full reconciliation request.

## Context

ADR-0010 否决自动轮询的前提是：事件驱动足够覆盖窗口生命周期，为尚未证实常见的漏报持续读取整个 session 不划算。真机研究推翻了这个前提：

- 其他应用红点关闭窗口后，`AXUIElementDestroyedNotification`、焦点/主窗口通知、`NSRunningApplication.isActive` 都可能不报告窗口已经离开。
- WindowServer 可能仍保留该窗口 ID，只是把 `kCGWindowIsOnscreen` 改成 `false`。
- `CGWindowList` 没有公开变更通知；全 session 窗口元数据只能拉取。
- 只查 `.optionOnScreenOnly` 看不到不可见 Space 中仍需从 Known Space 树里清理的窗口。

本机 2026-11-13 在 315 个窗口时的基准：`.optionAll` 约 **4.924 ms / 次**；同一时刻 8 个 on-screen 窗口的 `.optionOnScreenOnly` 约 **0.130 ms / 次**；定向查询 8 个已跟踪 ID 约 **0.058 ms / 次**。一秒一次全会话元数据查询约等于单核 0.5% 的 CPU 上限，不含 WindowServer 唤醒与能耗。

## Decision

`SpoolOS` 提供一个小的 Session Window Set observer port，由生产 adapter 每 **1 秒**读取一次整个用户会话的窗口元数据：

1. 使用 `.optionAll`，不是只查 on-screen；同时排除桌面元素。
2. 排除 Spool 自身进程，以及低于现有 50×50 最小尺寸阈值的辅助窗口。
3. 把每次成功读取压成 `WindowID → isOnScreen` 快照；合法空集合也是成功快照。
4. 快照不变时不回调；出现、消失与 on-screen 变化只在事实差非空时交给 Core。
5. 查询失败时保留上一份有效快照、不回调、不产生空集合，并报告一条可诊断错误；连续失败不刷屏。
6. `TilingCoordinator` 的回调只调用 `LayoutScheduler.setNeedsLayout()`，不直接执行 `Reconcile`。下一次 Engine Loop 在 drain 完本批事实后，于唯一的 Loop Boundary 检查 Dirty Mark；Gate 开放时在该 Loop 内完成 reconcile。目标调度频率由用户配置 `loopHz` 控制，默认 60Hz、合法范围 1–120Hz，不再是独立的 0.3 秒 scheduler 节拍。
7. 现有 AX 窗口事实仍是快速路径；Session Window Set 是漏报兜底，不是替代品。

## Scope

这个裁决只覆盖“窗口是否存在、当前是否在 WindowServer 的 on-screen 集合中”。它不声称知道关闭原因，也不执行 AX 全机活状态扫描、窗口几何读取或写入。窗口从 on-screen 变为 off-screen 可能来自关闭、最小化、隐藏、跨 Space 迁移或应用内部重建；这些语义仍由后续对账根据窗口与 Space 事实判断。

轮询范围是整个用户会话、所有显示器当前可见窗口的并集，不等于某一块屏幕或某一个 Space。一个程序可以存在多个 Visible Space；这层区分由后续 Global Membership Reconcile / Visible Full Reconcile 使用，不由 observer 推断。

每秒轮询不能替代 Manual Reconcile。用户显式请求仍会强制核对系统事实，并保留 `ran` / `queued` / `disabled`（以及成员事实不可读时的 `retrying`，2026-11-24；显示器清单读不到时同样返回 `retrying` 且不计入完成数，2026-11-25）与 Gate 语义。

## Considered alternatives

- **只保留 ADR-0010 的 Manual Reconcile**：否决。微信红点关闭等真实漏报会一直留下空槽，直到用户手动干预。
- **只订阅更多 AX / AppKit / NSWorkspace 事件**：否决。没有覆盖所有应用、macOS 14 可用的公开窗口关闭事件；现场已经证明这些提示会漏报。
- **只轮询 on-screen 窗口**：否决。它便宜，但不可见 Space 中的消失窗口永远不会进入事实差，也无从清理 Known Space 树。
- **让轮询直接执行完整对账**：否决。会绕过 Dirty Mark 合并并制造调度耦合；observer 只报事实，何时执行仍由 Layout Scheduler 决定。
- **周期性 AX 全机扫描**：否决。成本远高于 WindowServer 元数据，且轮询路径不得触发跨进程可访问性读取。

## Consequences

- 空闲 daemon 每秒多一次全会话 `CGWindowListCopyWindowInfo`；成本随窗口总数、WindowServer 唤醒和能耗变化，必须由真机验收持续观察。
- 窗口集合变化最迟约 1 秒置脏，再由下一次 Engine Loop 在 Loop Boundary 吸收并执行；`loopHz` 是调度机会的目标频率，不是硬实时保证，也不承诺固定亚秒级响应。
- 查询失败必须保留旧快照，不能把“读不到”解释成“窗口全关”；否则一次系统查询失败会误删树成员。
- 文档不再承诺漏报只能靠 Manual Reconcile，也不承诺固定 0.3 秒自动发现；用户可见的自动恢复延迟由 1 秒轮询窗口与下一次 Engine Loop 调度机会共同决定，主线程超时时实际频率自然下降且不补帧。
