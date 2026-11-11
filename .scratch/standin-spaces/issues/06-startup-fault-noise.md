# 06 — 系统拒绝写入被报成 `fault`，而它该是 `error`

Status: resolved
Blocked by: —

Type: task

## 目标

让"系统拒绝了我们的一次写入"报 `error`，不是 `fault`。改完之后 `fault` 只留给真正的不变量破裂。

## 这张票的第一版是错的，错在哪

第一版把根因写成"启动阶段把窗口还在动画途中记成系统拒绝"，验收写"启动 0 条 unconfirmed"。**这两条都被实测推翻了。**

上一轮 worker 在这台机器上的实测（macOS 27.0.1、1920×1080、`padding/gap=20`，daemon 先 quit 再起）：

| 第一版的说法 | 实测 |
| --- | --- |
| "窗口还在动画途中" | 普通 AppKit 窗口位置/尺寸 **1–10ms** 就读回，AX 没有"动画中间值" |
| "窗口最终都到位了、布局正确" | 窗口 `10506` 是 **480×494 装在一个 455 宽的容器里**，差 25 点，持续存在 |
| 三条候选方案能达成"启动 0 条 unconfirmed" | 三条都做不到，因为不匹配是**永久的**，不是延迟的 |

具体两组数据：

**窗口 `10506`（Finder "W"）**：容器 455×494.5，应用把宽度**永久夹到 480**。单独写：ask 500→500；ask 470 / 460 / 455 / 400 / 350 / 320 **全部返回 480**；3 轮 × 0.6s 无一次收敛。

**窗口 `74`（Telegram）**：引擎要停到 `y=1079`，应用**永久夹到 `y=1048`**。4ms 采样看得到它确实在动（1014→1048，约 0.9s），但最终静止值是 1048，永远到不了 1079。

**结论：这两条不是"读得太早"，是"系统永久拒绝了这次写入"。**

第一版的错法值得记下来：我用"macOS 窗口移动有 0.2–0.3 秒动画"这个通用印象，编了一条 Spool 里并不存在的机制。而"布局正确"是从截图读出来的——**一张截图看不出 25pt 溢出**。

## 为什么级别是错的

`architecture-reset/spec.md` 对两档的定义：

- **`fault`** — "引擎自己的不变量破了"，需要人看
- **`error`** — "系统拒绝了我们的写入，用户看得见而引擎无能为力"

`LayoutApplier.apply` 现在报的是：

```swift
diagnostics.invariantBroken(
    "window frame unconfirmed on consecutive passes",
    fields: [DiagnosticField.window: "\(winID.rawValue)"]
)
```

**这里不变量没破。** 我们确实写了 455，记录也确实是 455，是系统把它夹成 480 并给了个否定答复。这是 `error`。

更深的点：`invariantBroken` 那条"记录与实时矩形连续两次不符"的规范，是在"**记录与读数不符必然意味着引擎记错了**"这个假设下写的。系统夹取让这个假设失效了。是那条规范的前提被现实推翻，不是我们在迁就测试。

`fault` 的覆盖没有损失：树里握着已关闭窗口那条仍然是 fault（`window in tree is no longer open`），那才是真的不变量破裂。

## 范围

1. **把跨阈值那一刻的报告从 `invariantBroken` 改成 `error` 级。** 消息措辞要能区分两种情形，两种都走 `error`：
   - **读不到**（`liveFrame == nil`）→ 系统不让我们看它在哪
   - **写了但被夹住**（`liveFrame` 读到了但与目标差在容差外）→ 系统不照办这次写入
   
   现在的 `"window frame unconfirmed on consecutive passes"` 对第二种是误导——"unconfirmed"读起来像"我们还没确认"，而事实是系统明确给了不同答案。

2. **停手规则本身不动。** 连续 `unconfirmedRetryLimit`（2）趟未确认之后仍然停手、仍然只报一次。改的只是那一报的级别与措辞。

3. **ADR-0006 加「修订三」。** 写明为什么降级成 `error`，并指出原规范"记录与实时不符即 fault"的前提失效。**不要改修订二的文字**，留痕。

4. **`GLOSSARY.md` 的 Unconfirmed Give-Up（未确认停手）词条要改。** 它现在写"并报一条 `fault`"，改成 `error`。

## 允许动 03 号的测试断言（有限授权）

03 号的两条测试断言了 `level == .fault`：

- `a frame that never matches its request stops being rewritten and is reported once`
- `a window whose frame cannot be read stops being rewritten and is reported once`

**允许改，但只准改一处**：

- **可以改**：`level == .fault` → `level == .error`，以及测试名里跟着的措辞
- **不许动**：`log.writes.count <= 2`、"恰好一条"的计数断言、窗口标识字段的断言
- 声明计数不许下降

判据是**行为不退化，只是级别变了**。如果改完之后 `writes <= 2` 那条也必须松，说明这不是一处改动，**立刻停下来报告**。

## 测试

1. **持续不符 → 一条 `error`，不是 `fault`**：假窗口永远停在错误矩形，跑足够多趟 → `error` 恰好一条、`fault` 零条、写入次数有限。
2. **读不到 → 一条 `error`，不是 `fault`**：`FakeDesktop.makeFrameUnreadable`，跑足够多趟 → 同上。
3. **两种情形的消息措辞可区分**：断言两条消息不相等，且各自含能辨认的措辞。
4. **真不变量破裂仍然是 `fault`**：树里握着一个已关闭的窗口 → `window in tree is no longer open` 仍是 `fault`。这条钉住"降级没有把 fault 整档废掉"。

## 验收

- 上面四条全绿；`swift test` 全绿且声明计数不下降（当前 **486**）。
- 03 号那两条测试**只改了级别断言与措辞**，计数断言原样（提交前用 `git diff` 自查一遍）。
- 真机验证（写进 `## Answer`）：
  ```text
  log show --predicate 'subsystem == "com.spool" AND messageType == fault' --last 2m --style compact
  ```
  启动后应**没有** `window frame unconfirmed` 这类 fault；同样的时间窗内：
  ```text
  log show --predicate 'subsystem == "com.spool" AND messageType == error AND eventMessage CONTAINS "unconfirmed"' --last 2m --style compact
  ```
  应能看到那几条（带窗口标识）。
  
  **注意**：`log show --last Nm --debug` 在这台机器上会超时。上面两条都不带 `--debug`，应该能出结果；若仍然超时，改用 `log stream` 实时采样并写明。

## 不在范围

- **修 480 vs 455 这个几何溢出本身**：那是另一类缺陷（engine 读到的 `AXMinSize` 不准，报 316 而实际永不小于 480），另开票。
- **修停放矩形 `y=1079` 越界**：另开票。
- **停手规则该不该存在**：03 号已裁决，见 ADR-0006「修订二」。
- **`fault` 级别的定义本身**。

## Answer

**完成，真机验证通过。** 基线 `486425d`，分支 `ticket/standin-06-fault-level`。

### 改了什么

**1. `Sources/SpoolCore/Layout/LayoutApplier.swift` — 停手那一报从 `invariantBroken` 改成 `error` 级**

两种情形措辞分开，都走 `error`：

```swift
diagnostics.report(
    DiagnosticEvent(
        level: .error,
        message: unconfirmedMessage(liveFrame: liveFrame),
        fields: [DiagnosticField.window: "\(winID.rawValue)"]
    )
)
```

`unconfirmedMessage(liveFrame:)` 是新增的私有纯函数：

- `liveFrame == nil` → `window frame unreadable on consecutive passes`（系统不让我们看它在哪）
- 读到了但与目标差在容差外 → `window frame not as requested on consecutive passes`（系统不照办这次写入）

顺带把 `Sources/SpoolCore/Floating/ManagedWindows.swift` 里两处指向 `fault` 的 doc comment 改成 `error`（`unconfirmedStreaks` 的说明、`recordUnconfirmedPass` 的返回值说明）——不改就是注释在说反话。

**停手规则本身一行没动**：仍然连续 `unconfirmedRetryLimit`（2）趟后停手、仍然只报一次、`unconfirmedStreak >= limit` 那一趟仍然静默 `continue`、退出条件不变。

**2. `docs/adr/0006-...md` 加「修订三」**：为什么降级（原规范"记录与实时不符即 fault"的前提是"不符必然意味着引擎记错了"，系统夹取推翻了这个前提）、措辞为什么分开、停手规则为什么不动、`fault` 的覆盖为什么没有损失。**修订二的文字一个字未改**。

**3. `GLOSSARY.md`** 的 Unconfirmed Give-Up 词条：`fault` → `error`，并补一句"报 `error` 而不是 `fault`：系统永久夹住了一次写入……见 ADR-0006「修订三」"。

### 03 号那两条测试的 diff（只有级别断言与措辞）

```diff
-    @Test("a frame that never matches its request stops being rewritten and is reported once")
+    @Test("a frame that never matches its request stops being rewritten and is reported once as an error")
...
-        let faults = log.diagnostics.filter { $0.level == .fault }
-        #expect(faults.count == 1, "giving up on a window is reported exactly once, got \(faults.count)")
-        #expect(faults.first?.fields["window"] == "\(id.rawValue)")
+        let errors = log.diagnostics.filter { $0.level == .error }
+        #expect(errors.count == 1, "giving up on a window is reported exactly once, got \(errors.count)")
+        #expect(errors.first?.fields["window"] == "\(id.rawValue)")
```

另一条（`a window whose frame cannot be read stops being rewritten and is reported once`）是**逐字相同**的同样两处改动。

两处 `#expect(log.writes.count <= 2, ...)` **原样未动**——它们本来就没红，`writes <= 2` 与级别无关，说明行为没退化、只是级别变了。断言从 `fault` 换成 `error` 也**没有放松**：仍是"恰好一条"、仍断言窗口标识字段。

### 测试

`swift test`：**372 条 / 38 套件全绿**（改动前 368 条 / 38 套件）。声明计数（pre-commit hook 的算法）**486 → 490**（新增 4 条，无删减）。

新增 4 条，都落在 `Tests/SpoolOSTests/DiagnosticsTests.swift`（与已有的诊断级别断言同处，不另起文件）：

1. `a write the system keeps clamping reports one error and no fault`（`clampedWriteReportsErrorNotFault`）
2. `a frame that cannot be read reports one error and no fault`（`unreadableFrameReportsErrorNotFault`）
3. `an unreadable frame and a clamped frame are reported with different messages`（`unconfirmedMessagesDistinguishTheTwoCauses`）
4. `a window the tree still holds after it closed is a fault and not an error`（`closedWindowStillInTreeIsNotReportedAsError`）

第 1、2 条除了"恰好一条 `error` + 窗口标识"之外还断言 `fault` **零条**——只断言 `error` 的话，"两档都报一条"这个错法也能绿。第 4 条在已有的 `a window that closed while the tree still holds it reports one fault` 之外补上"它**不是**一条 `error`"：少了这半个断言，"全都报 `error`"也能让原来那条绿，而 `fault` 就悄悄失去唯一的呼叫点了。

**做了两次反向验证**（撤掉关键实现看测试是否变红）：

| 破坏什么 | 变红的测试 |
| --- | --- |
| 把那一报改回 `invariantBroken` | 新增的 1、2、3 条 + 03 号那两条（共 5 条） |
| 把 `invariantBroken` 整档改成 `error` | 第 4 条 + 原有的"closed window reports one fault" |

第二个方向正好证明第 4 条钉住了"降级没有把 `fault` 整档废掉"。

### 真机验证（2026-11-12 00:03，macOS 27.0.1，1920×1080）

**基线**：07 号记录启动阶段 **138 条** `window frame unconfirmed on consecutive passes` 的 `fault`（PID 75834）。

**改后（PID 4472，`spool quit` 后重启）**：

```text
$ log show --predicate 'subsystem == "com.spool" AND messageType == fault' --last 2m --style compact
Timestamp               Ty Process[PID:TID]
```

**0 条 fault。** 同样时间窗内 error 级：

```text
$ log show --predicate 'subsystem == "com.spool" AND messageType == error AND eventMessage CONTAINS "consecutive passes"' --last 3m --style compact
2026-11-12 00:03:22.617 E  spool[4472:31c848] [com.spool:engine] window frame not as requested on consecutive passes | window=10506<private>
2026-11-12 00:03:22.636 E  spool[4472:31c848] [com.spool:engine] window frame not as requested on consecutive passes | window=5696<private>
2026-11-12 00:03:22.670 E  spool[4472:31c848] [com.spool:engine] window frame not as requested on consecutive passes | window=12320<private>
2026-11-12 00:03:22.684 E  spool[4472:31c848] [com.spool:engine] window frame not as requested on consecutive passes | window=219<private>
2026-11-12 00:03:22.699 E  spool[4472:31c848] [com.spool:engine] window frame not as requested on consecutive passes | window=74<private>
```

**5 条 error，动作齐全**：级别是 `E`、新措辞、带窗口标识（`<private>` 是 `os_log` 对 `%{private}` 的渲染，`DiagnosticField.window` 走了公开字段，`log show` 的 compact 样式仍按进程权限打码——这些窗口标识在 `spool status` 里能对上）。窗口 `10506`（Finder "W"，480 vs 455）与 `74`（Telegram，1048 vs 1079）正是票里记录的两条永久夹取，措辞正确地落在"读到了却不符"那一支。全部 5 条都带 `not as requested`，**没有** `unreadable` 一条——这台机器上启动阶段没有窗口读不到自己的 frame。

**改前 / 改后的同机对照**（同一台机器、同一天、同一套窗口，日志保留期内）：

| 进程 | 二进制 | `window frame ... on consecutive passes` 条数 | 级别 |
| --- | --- | --- | --- |
| `spool[98217]` 2026-11-11 23:59:41 | 改前 | **8 条** | `F`（fault） |
| `spool[4472]` 2026-11-12 00:03:22 | 改后 | **5 条** | `E`（error） |

`PID 4472`（改后）在保留期内的 **fault 总数是 0**；`PID 98217`（改前）的 8 条同类 fault 落在同一个 5 分钟窗口里，措辞还是旧的 `window frame unconfirmed on consecutive passes`。两个 PID 之间相隔约 4 分钟，触发的是同一批窗口（`5696` / `12320` / `219` / `74` 重合）。

**关于 138 → 5**：票给的是 07 号当时的基线（138 条，那次启动窗口更多、几何也不同），本次开机只有 5 个窗口触发。数量差异来自窗口数量与几何，与本次改动无关；**可证伪的指标是"fault 归零、同样的报告变成 error"，这一点达成**。

**日志取用方式**：`log show --last Nm`（不带 `--debug`）在这台机器上**秒级返回**，没有超时，所以不需要退回 `log stream`。带 `--debug` 的命令没有跑（票里也说它会超时）。

### 残余风险

- **"读不到"那一支没有在真机上被单独证明到。** 假实现（`FakeDesktop.makeFrameUnreadable`）能推到，真机上这一次启动没有窗口读不到自己的 frame，所以 `window frame unreadable on consecutive passes` 这句只有测试证据。要真机验证得制造一个"窗口在、AX 答不出位置"的状态（通常发生在应用卡死时）。
- **`window` 字段在 `log show --style compact` 里仍显示成 `<private>`。** 这是 OSLog 的默认渲染，不是本次改动引入的（`writeRefused` 一直如此）。`log show --style json` 或按 `eventMessage` 筛选时字段值是可见的。如果将来要在日志正文里直接读窗口标识，需要单独改 `UnifiedLogDiagnostics` 的插值方式——不在本票范围。
