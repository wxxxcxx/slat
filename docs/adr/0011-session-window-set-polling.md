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

## Amendment（2026-12-06：受管窗口存活由 WindowServer 批量读判定）

> 由 Item #137 票 137b 触发。

1 秒一次的全 session 元数据拉取能发现「集合变了」，但一个已关闭的受管窗口仍要等到一次成功的 AX inventory 读才会离开 Known Space 树：`AXUIElementDestroyed` 只让整个 inventory 世代失效，`reconcile_membership` 的差集依赖那次读，快照迟迟不发布时窗口一直留在树里，幸存者也不重铺。

因此增加一条**独立的存活判定**：受管窗口的存活真值是 `WindowServer` 的 CoreGraphics 批量读（`WindowReading::window_server_windows(&[WindowId])`，一次 IPC 覆盖全部 ID，不存在的 ID 被省略而不报错），不是 AX 快照。它与 1 秒的会话窗口集轮询分工不同：后者回答「会话里有哪些窗口」，前者回答「我跟踪的这些窗口还在不在」，因此不共用 cadence，也不改本 ADR 已定的 1 秒。

决定：

1. 引擎每 200 ms（`LIVENESS_POLL_INTERVAL`）对 `KnownSpaces::managed_window_ids()`（平铺 + 浮窗 + 所有已知 Space）做一次批量读。
2. 读结果里缺失的窗口在 `on_tick` 内直接 `KnownSpaces::remove_from_space` 驱逐，**绕过 `prepare_window_snapshot` 门禁**——快照不可读恰恰是这条路径存在的理由。驱逐后 `retain_managed_standins` 清掉它的替身与待发尺寸段，并标脏 `DirtyReason::WindowVanished`，下一次 pass 的起源即 `PassOrigin::WindowGone`，幸存者按常规重铺动画进入空出的槽。
3. 读失败是**缺事实，不是死亡证据**：整批读返回 `Err` 时一个窗口都不驱逐，AX inventory 仍是唯一判据。
4. 不单独接入 `NOTE_EXIT`、`NSWorkspace` 应用退出通知或 `AXUIElementDestroyed` 来触发驱逐：200 ms 批量轮询已统一覆盖单窗关闭与应用整体退出，而 kqueue 的 `NOTE_EXIT` 需要每个 app 一个 fd，换来的亚 200 ms 收益不足以抵消其生命周期管理成本。`AXUIElementDestroyed` 仍按原样标脏，只是不再承担「把窗口从树里拿掉」的职责。
5. 存活判据不改变门禁本身：`prepare_window_snapshot()` 仍决定对账趟是否开跑。但一条快照世代迟迟不发布时，日志里只剩「每趟都延后」的静默，因此同一处门禁连续延后第 1 次与每第 60 次各记一条 `engine loop reconcile / gate` Notice（`snapshot unprepared (n)`），成功进入一趟时计数清零。它是一条诊断，不是新的重试或退避机制。

### 本修订考虑过的方案

- **缩短 AX snapshot 等待或让 `sync_windows` 走阻塞读**：否决。AX 迟滞正是故障根因，阻塞读会把一次通知风暴变成主线程卡顿。
- **把存活判定塞进 1 秒的会话窗口集轮询**：否决。那个 observer 只报事实差、不触碰 Known Space 树，且 1 秒不够快；两者范围与语义都不同。
- **依赖 `NOTE_EXIT` 覆盖应用退出**：否决。只覆盖整体退出，不覆盖单窗关闭，且每 app 一个 fd 的成本换不来明显收益。
