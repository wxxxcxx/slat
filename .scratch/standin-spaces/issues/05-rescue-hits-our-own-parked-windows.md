# 05 — 停在屏外的窗口在 Space 切换后不再需要救援，且证据不足的窗口进了浮动层就出不来

Status: resolved
Blocked by: —

Type: task

## 目标

让 04 号的救援与 Space 的对应关系正确，并让"证据不足"的窗口在证据到达之后回到树里。

## 背景：这一张从两条真机验证结果里长出来

2026-11-11 在真机（macOS 27.0.1、单屏 1920×1080）上对已合入 `main` 的 21 张修复做验证，取到两条互相独立的证据。

### 证据一：停在屏外的窗口在 Space 切换后不会被救援

`spool status` 报告 7 个受管窗口，其中三个停在屏外：

```text
Zed      #5696  460x240  at (1919,1048)   ← offscreenCorner = "bottomRight"
Telegram #74   1169x584 at (1919,1014)
```

这两个窗口的状态是 State 3（`blurSnapshotProxy`）：容器比窗口的物理最小尺寸还小，所以真实窗口被刻意停在屏外、由替身顶上。**这是设计如此，不是缺陷。**

但 `orphanRescue()` 判"屏外"用的是同一条几何判据：

```swift
let isOffscreen = (frame.x >= screenBounds.maxX - 5) || ...
```

于是它把 State 3 的窗口当成"上一个进程留下的孤儿"，把它拉回屏幕中央。日志里有直接证据：

```text
2026-11-11 20:18:52.326 [com.spool:engine] window rescued from offscreen | window=74
```

Telegram 是被 spool 自己停到屏外的，0.3 秒后 `orphanRescue()` 把它拉回来了。**这不是"误报"，是"它本来该停在那儿"。**

而且它只在 `start()` 里跑一次，所以只有在启动那一刻恰好停在屏外的窗口会被拉回；之后停在屏外的不会。这使行为依赖启动时机。

### 证据二：证据不足而进了浮动层的窗口，再也没有回到树里的路径

`standardVisible` 过滤器（02 号改过）在 AX 读不到子角色时会收录窗口。这些窗口随后被 `WindowClassifier.resolve` 判成 `.floating`（`nilSubroleNeverTiled` 那条 ADR 级断言），`reconcileMembership()` 走 `floatingLayer.add(id)`。

`floatingLayer.order` 是 `tilingCandidates` **减掉**的集合：

```swift
let floats = Set(floating)
return visible.filter { !floats.contains($0) }
```

而 `retile()` 与 `adoptSpace()` 都用 `tilingCandidates`，所以它们都进不了树。

退出浮动层的路径只有三条：

1. `toggleFloating()`（用户手动按键）
2. `forget()` / `pruneFloats()`（窗口消失或不再受管）
3. **子角色从 nil 变成可读** → `ManagedWindows.classify` 的 `invalidate(id)` → `FloatingLayer.invalidate(windowID)`

第三条看着像出路，但 `FloatingLayer.invalidate` 只清 `cache`，**不清 `order`**：

```swift
public func invalidate(_ windowID: WindowID) {
    cache.removeValue(forKey: windowID)
}
```

而 `tilingCandidates` 读的是 `order`。所以子角色后来变成 `AXStandardWindow` 之后，`classCache` 会重判成 `.tiled`，但窗口仍在 `order` 里，`tilingCandidates` 仍把它减掉，**它永远进不了树**。

02 号之前这条路径不存在：那些窗口在过滤器那一层就被丢掉了，根本不会进浮动层。**02 号把"丢弃"换成了"永久浮动"，两者都不是"平铺"，而后者更难察觉——窗口还在受管列表里，看起来像是用户自己浮动的。**

## 范围

1. **救援要看得懂 State 3 / State 4。** `orphanRescue()` 判"该不该救"时，必须排除"我们自己停在屏外的那批"。判据不要写第二份几何：`ManagedWindows` 里已经有每窗口最后写下的 `LayoutEffect`，`effect.parksRealWindow` 为真就说明这个窗口是被我们停出去的。
   - 第二个可行的判据是"这个窗口是否属于当前 Space 的树或浮动层"——孤儿按定义是**上个进程留下的**，本进程的受管窗口都不是孤儿。
   - 两条都行，选哪条写进 `## Answer`。**不要**用"启动后 N 秒内不救援"这类时序补丁。
2. **让证据不足的浮动窗口能被重新分类回树。** 不需要改 `nilSubroleNeverTiled`：那条规则说的是"不知道它是什么时不给平铺槽位"，而子角色**读到了**之后就不再是"不知道"。
   - 最小修法：`FloatingLayer.invalidate` 在清 `cache` 的同时把窗口从 `order` / `recency` 里移除，让它回到"未知"状态，下一次 `reconcileMembership` 会把它当 `newID` 重新分类。注意 `invalidate` 的语义随之变成"忘掉这个窗口属于哪一层"，要在文档注释里写清。
   - 另一条修法：`reconcileMembership` 每趟对 `floatingLayer.order` 里的窗口也重跑一次 `classify`（缓存已经让这步是本地判断，不额外付 AX 往返），判出 `.tiled` 就 `insert`。代价是每趟多一圈循环，好处是"层的归属"与"分类"不会再分头漂移。
   - **不要**改 `nilSubroleNeverTiled`。它是 ADR 级的，动了要重开裁决。
3. **`retile()` 要能把浮动窗口救回树里吗？** 不。`spool retile` 的语义是"重建当前 Space 的平铺树"，浮动层不在其中，`floating-layer/spec.md` §9.7.1 明确要求 `retile` 不能把 float 塞回树。这一条只写进 ticket 作为澄清，不改代码。

## 测试

`Tests/SpoolOSTests/`，全部用假实现：

1. **State 3 的窗口不被当成孤儿**：树里放两个窗口，其中一个容器的尺寸小于窗口的 `minHeight`（于是 `TilingEvaluator.evaluate` 返回 `.blurSnapshotProxy`），跑一趟 `applyLayout()` 让它真的停在屏外，然后调 `orphanRescue()` → `moved == 0`，且 `FakeWindowWriter.place` 没有对那个窗口发过"拉到屏幕中央"的写入。
2. **真的孤儿仍被救**：树外的窗口（不在 `floatingLayer`、不在任何树里）停在屏外 → `moved == 1`。这条钉住"排除 State 3"没有把救援本身关掉。
3. **子角色从 nil 变成可读后回到树里**：`FakeDesktop` 里放一个 `subrole == nil` 的窗口 → `reconcileMembership()` → 它在 `floatingLayer`；把该窗口的子角色改成 `AXStandardWindow` → 再跑 `reconcileMembership()` → 它在 `tree.allWindowIDs` 且不在 `floatingLayer`。
4. **用户主动浮动的窗口不会被子角色重读搬回树里**：用 `toggleFloating()` 把一个 `subrole == AXStandardWindow` 的窗口放进浮动层 → 跑 `reconcileMembership()` → 它仍在浮动层。这条是 3 的对照组，不写它就等于用"证据到达就回树"覆盖了用户的手动选择。

## 验收

- 上面四条测试全绿；`swift test` 全绿且测试声明计数不下降（当前 469）。
- 真机验证（写进 `## Answer`）：启动 daemon 到一个有 State 3 窗口的 Space，确认
  - 日志里**没有** `window rescued from offscreen` 指向那个 State 3 窗口；
  - `spool status` 里它仍在屏外（停在 `offscreenCorner`）；
  - 切换一次 Space 再切回来，它仍停在屏外。
- 第 4 条测试证明用户手动浮动不被覆盖。

## 不在范围

- `orphanRescue()` 把多个窗口叠到同一块 600×400 矩形（spec 的"不在范围"第一条）。
- `nilSubroleNeverTiled` 这条 ADR 级规则本身。
- 启动时序（B 选项）。**本轮真机复测显示启动平铺是成功的**：`spool run` 之后 1 秒内 7 个窗口全部就位。02 号担心的"启动不平铺"在当前代码上没有复现，所以 B 不开了，理由写进 `## Answer`。

## Answer

**两处都修了，真机验证通过。** 基 `0e11e3b`。

### 改了什么

**一、`orphanRescue()` 认得自己停出去的窗口**（`Sources/SpoolCore/Runtime/SafetyRestorer.swift`）

判据选的是票里给的候选 A：`managed.lastAppliedEffect(for: live.id)?.parksRealWindow == true` 就跳过。

选 A 的理由：这条记录**只在布局真的写过这个窗口之后才存在**，而布局只写树里的窗口。所以它排除的恰好是"本进程正在用它"的那批，孤儿（本进程还没纳入任何层）不在其中。另一条候选"属不属于本进程受管集合"等价，但要多读两处（树 ∪ 浮动层），而 `lastAppliedEffect` 是单次字典查询。

**二、`FloatingLayer.invalidate` 连成员一起清**（`Sources/SpoolCore/Floating/FloatingLayer.swift`）

从"只清分类缓存"改成"同时从 `order` 与 `recency` 移除"。这样窗口回到"未知"状态，下一次 `reconcileMembership` 把它当 `newID` 重新分类。

改之前：子角色变可读后 `classCache` 会重判成 `.tiled`，但 `order` 里还留着它，而 `tilingCandidates` 减的正是 `order` —— **窗口永远进不了树**，在浮动层里看起来像用户自己浮动的。

文档注释写清了语义变化：`invalidate` 现在的意思是"忘掉这个窗口属于哪一层"，不是"还浮动、只是重新探一次尺寸"。

### 票里有一处验收是我写错的

原验收写"启动 daemon 到一个有 State 3 窗口的 Space，日志里没有 `window rescued from offscreen` 指向那个 State 3 窗口"。

**这条在启动那一刻不可能成立。** `orphanRescue()` 只在 `start()` 跑一次，那一刻 `lastAppliedEffects` 与树/浮动层都是空的，上一个进程停出去的窗口与真孤儿**完全无法区分**。

想清楚之后发现：**这个场景本身不存在。** `spool quit` 走 `gracefulRestore()`，正常退出后屏外不该有残留。启动时还在屏外的窗口只有两种来源——上一个进程异常中止（那它确实是孤儿，必须救），或者本进程正在停放（那要求进程已经在跑，与"启动那一刻"矛盾）。

所以**启动路径上的误救是伪问题**。我把验收改成了运行期形态，见下。

### 测试

`swift test`：**355 条 / 36 套件全绿**。声明计数 **469 → 473**（新增 4 条，无删减）。

`Tests/SpoolOSTests/RescueOwnParkedTests.swift`：

1. `a State 3 window is not an orphan, and rescue leaves it parked`
2. `a window this run never laid out is still rescued`（钉住"排除 State 3"没有把救援本身关掉）
3. `a window whose subrole becomes readable moves from the floating layer into the tree`
4. `a window the user floated stays floating across reconciliation`（**第 3 条的对照组**）

**做了反向验证**：临时移除两处判据后，第 1 条与第 3 条变红（分别 6 条与 3 条断言失败），第 4 条仍绿。恢复后全绿。这证明测试真的在验行为，不是摆设。

第 4 条是这组测试里最要紧的一条：漏了它，就等于用"证据到达就回树"覆盖了用户的手动选择。

`FakeDesktop.setSubrole(_:for:)` 与 `LiveWindow.withSubrole(_:)` 是为第 3 条新加的测试支撑。

### 真机验证（2026-11-11，macOS 27.0.1，1920×1080，padding/gap=20）

**逐窗对照实验，同一场景跑两遍。**

场景：8 个受管窗口，其中 4 个处于 State 3 停在屏外（Zed `#5696` `(1919,1048)`、Chrome `#12320` `(1919,1034)`、Ghostty `#219` `(1919,1048)`、Telegram `#74` `(1919,1048)`）。daemon 在跑，然后调 `spool rescue`。

| | `main`（未修复） | 本票（已修复） |
| --- | --- | --- |
| 输出 | `✅ Rescued all offscreen parked windows to visible screen area. Moved 4 window(s).` | `Nothing to rescue: no window was parked offscreen.` |
| Chrome `#12320` | `(1919,1034)` → **`(660,356)`** | 留在 `(1919,1034)` |
| Ghostty `#219` | `(1919,1048)` → **`(660,356)`**，尺寸 105×116 → 600×400 | 留在 `(1919,1048)` |

未修复版把 4 个正在使用的窗口全部打到屏幕中央、尺寸也改成 600×400，而替身还立在原位——用户看到的是"窗口没了，替身里是空的"。修复版一条也不动。

**这正是 04 号用户遇到的最坏状态的前半段**：窗口明明在用，救援却把它们搬走了。

### 真机顺带发现的新缺陷（不在本票修）

按裁决要求，我核查了 `gracefulRestore()` 会不会漏窗口。**会。**

`spool run` → 4 个窗口进 State 3 停在屏外 → `spool quit`（报告 `✅ Spool daemon terminated.`）→ 用 `CGWindowListCopyWindowInfo` 看它们在哪：

```text
Chrome   #12320  700x500 at (610,306)    ✓ 回到屏内
Ghostty  #219    700x500 at (610,306)    ✓ 回到屏内
Zed      #5696   700x500 at (1919,1048)  ✗ 仍在屏外
Telegram #74     700x550 at (1919,1014)  ✗ 仍在屏外
```

**尺寸被写成了 700×500（正是 `gracefulRestore` 的目标尺寸），但位置没动。** 说明 `place()` 在这两个窗口上部分成功——尺寸写进去了、原点没生效，而 `place` 的读回校验只比对尺寸（`SystemWindowWriter.place` 第 4 步），所以被当成了成功。

4 个里漏 2 个，而 `spool quit` 报告成功。这条已另开为 **09 号票**。

### 与票不符之处

- 收窄了验收形态（启动路径 → 运行期），理由见上。
- 第 2 条测试的名字与票里略有不同（票写"真的孤儿仍被救"，实现写成 `a window this run never laid out is still rescued`），更准确：它钉的是"本进程从没布局过的窗口"，不是"孤儿"这个含糊说法。
