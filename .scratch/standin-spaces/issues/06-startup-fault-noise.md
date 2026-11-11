# 06 — 启动阶段把"窗口还在移动"记成"系统拒绝写入"，报出三条噪音 fault

Status: ready-for-agent
Blocked by: —

Type: task

## 目标

让 03 号的停手规则只在"系统真的没照办"时计数，不在"窗口正处在一次合法移动途中"时计数。启动时不应有任何 `fault`。

## 背景：真机验证时发现的

2026-11-11 在 macOS 27.0.1 上对 `main`（`ba54bbb`）做真机验证，`spool run` 之后约 1 秒内，日志里出现三条 fault：

```text
2026-11-11 20:22:32.716 F [com.spool:engine] window frame unconfirmed on consecutive passes | window=10506
2026-11-11 20:22:32.727 F [com.spool:engine] window frame unconfirmed on consecutive passes | window=5696
2026-11-11 20:22:32.760 F [com.spool:engine] window frame unconfirmed on consecutive passes | window=74
2026-11-11 20:22:33.688 F [com.spool:engine] window frame unconfirmed on consecutive passes | window=74
```

同一现象在两次独立启动里都复现（`20:18:53` 与 `20:22:32` 两批）。

窗口最终都到位了：`spool status` 与截图都确认 7 个受管窗口布局正确。所以这不是布局错误，是**诊断噪音**——但它占用了 `fault` 这个最高级别，而 fault 按设计应该只在"不变量破了、需要人看"时出现。启动必出的 fault 会让人学会忽略 fault。

## 根因

`LayoutApplier.apply` 的停手分支：

```swift
if lastApplied == effect, !liveWindowIsInPlace(effect, liveFrame: liveFrame) {
    if managed.unconfirmedStreak(for: winID) >= ManagedWindows.unconfirmedRetryLimit {
        continue
    }
    if managed.recordUnconfirmedPass(winID) {
        diagnostics.invariantBroken("window frame unconfirmed on consecutive passes", ...)
        continue
    }
}
```

启动路径是 `orphanRescue()` → `retileAll()`（第一趟 `applyLayout`）→ 0.3 秒后第一次 tick（第二趟 `applyLayout`）。

第一趟把窗口写到目标矩形，`recordAppliedEffect` 记下 effect。0.3 秒后第二趟读到的是**窗口正在动画途中**的位置（WindowServer 的窗口移动不是瞬时的，macOS 有约 0.2–0.3 秒的动画），与记录不符 → `recordUnconfirmedPass` 返回 `false`（streak 到 1）。再下一趟仍在动 → streak 到 2 → 返回 `true` → 报 fault 并停手。

**两趟都落在动画窗口期里。** 这不是系统拒绝写入，是读得太早。

## 范围

要给"写入后多久之内读回不算数"一个明确的界线。三条候选，选一条写进 `## Answer`：

1. **写入时间戳宽限**：`ManagedWindows` 记下每个窗口最后一次成功写入的时刻，`LayoutApplier` 在"距上次写入不足 N 秒"时不累加未确认连击（既不累加也不清零，直接跳过判断）。N 取 WindowServer 动画时长的上界，实测确定，不要凭猜。
   - 优点：直接对应物理原因。
   - 代价：`ManagedWindows` 多一个按 `WindowID` 索引的时间戳字典，与 R2 提到的两个字典是同一族问题，合并时要一起考虑。
2. **区分两种失败**：`writer.place` 抛错误（系统明确拒绝）走"停手 + fault"；`place` 成功但读回不符走另一条路（继续重试，不计数、不报 fault）。理由是这两种情况的证据强度不同：抛错是系统的否定答复，读回不符可能只是还没落定。
   - 优点：语义上最干净，`fault` 只留给真正的拒绝。
   - 代价：改动 `LayoutApplier` 与 `ManagedWindows` 的接缝，且要确认"读回不符永不收敛"这个 03 号修的原始缺陷不会因此复活——**这是本条的真正风险，必须用测试钉住**。
3. **只在窗口不是"刚出现"时计数**：`reconcileMembership` 知道哪些 ID 是新的，新窗口的第一批 tick 不计数。
   - 优点：改动最小。
   - 代价：只覆盖启动与新建窗口，不覆盖"已有窗口被重新摆放"（切 Space、toggle 之后也会动）。

**推荐 2，但必须同时保留 03 号的两个既有测试**（`a frame that never matches its request stops being rewritten and is reported once` 与 `a window whose frame cannot be read stops being rewritten and is reported once`）。如果 2 让其中任何一条变红，说明它把 03 号修好的缺陷放回来了，改用 1。

## 测试

`Tests/SpoolOSTests/`，全部用假实现：

1. **写入后立刻读回不符，不报 fault**：`FakeDesktop` 让窗口在写入后停在错误的矩形上，但写入时刻与读回时刻之间没有间隔（模拟同一趟）；跑两趟 `applyLayout()` → 没有 `fault`。
   - 注意：这条要能区分"同一趟读回"与"跨 tick 读回"，可能需要给 `FakeDesktop` 加一个可注入的时钟或让 `FakeWindowWriter` 记录写入时刻。先想清楚怎么构造，再动手。
2. **持续不符最终停手并报一次 fault**（03 号的既有行为不能丢）：窗口永远停在错误矩形，跑足够多趟 → `fault` 恰好一条、写入次数有限。
3. **系统明确拒绝时立刻按拒绝处理**：`FakeWindowWriter` 抛错误 → 走 03 号原有的拒绝路径，行为不变。
4. **启动场景的端到端**：`TilingCoordinator.start()` 之后，在假时钟推进两趟 tick 的情况下，没有 `fault` 事件。

## 验收

- 上面四条测试全绿；`swift test` 全绿且测试声明计数不下降（当前 469）。
- 真机验证（写进 `## Answer`）：`spool run` 之后，
  ```text
  log show --predicate 'subsystem == "com.spool"' --last 2m --style compact | grep -c "unconfirmed"
  ```
  **返回 0**（改动前是 3–4）。连续启动三次都应是 0。
- 03 号的两条既有测试仍绿，证明"永不收敛"没有复活。

## 不在范围

- `fault` 的级别定义本身（`architecture-reset/spec.md` 已定）。
- 停手规则该不该存在（03 号已裁决，见 ADR-0006「修订二」）。
- 启动后窗口动画的视觉体验。

## Answer

（待实现者填写）
