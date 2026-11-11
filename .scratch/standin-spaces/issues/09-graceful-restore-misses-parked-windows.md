# 09 — 退出时优雅复原漏掉一半停放窗口，而 `spool quit` 报告成功

Status: resolved
Blocked by: —

Type: task

## 目标

`spool quit` 之后，所有被停放在屏幕外的真实窗口都回到屏幕内。做不到的部分必须被报告出来，而不是静默成功。

## 背景：05 号的真机核查发现的

2026-11-11，macOS 27.0.1，1920×1080，`padding=20 gap=20`。

步骤：`spool run` → 8 个受管窗口中 4 个进入 State 3 停在屏外 → `spool quit`。

`spool quit` 输出：

```text
✅ Spool daemon terminated.
```

退出后用 `CGWindowListCopyWindowInfo` 看那 4 个窗口：

| 窗口 | 退出前 | 退出后 | 结果 |
| --- | --- | --- | --- |
| Chrome `#12320` | `(1919,1034)` | `700x500 at (610,306)` | ✓ 回到屏内 |
| Ghostty `#219` | `(1919,1048)` | `700x500 at (610,306)` | ✓ 回到屏内 |
| Zed `#5696` | `(1919,1048)` | `700x500 at (1919,1048)` | ✗ **仍在屏外** |
| Telegram `#74` | `(1919,1048)` | `700x550 at (1919,1014)` | ✗ **仍在屏外** |

**4 个里漏 2 个，而命令报告成功。**

## 两个独立的疑点

### 疑点一：尺寸写进去了，原点没生效

漏掉的那两个窗口，**尺寸都变成了 700×500**——正是 `gracefulRestore()` 的目标尺寸：

```swift
let restoreRect = Rect(
    x: screenBounds.midX - 350,
    y: screenBounds.midY - 250,
    width: 700,
    height: 500
)
```

所以 `writer.place()` 被调用了、部分生效了，但原点停在 `(1919,1048)`。

**为什么 `place()` 把它当成成功**：`SystemWindowWriter.place` 的第 4 步读回校验**只比对尺寸**：

```swift
if let current = AccessibilityBridge.getSizeAttribute(kAXSizeAttribute ...),
   abs(current.width - targetSize.width) > tolerance { ... 重试一次 ... }
```

原点从来没被读回校验过。而第 1 步与第 3 步的 `setPointAttribute` 都用 `try?` 吞掉了错误：

```swift
try? AccessibilityBridge.setPointAttribute(kAXPositionAttribute ...)   // 第 1 步
try? AccessibilityBridge.setPointAttribute(kAXPositionAttribute ...)   // 第 3 步
```

**所以"原点写入失败"这条路完全不产生错误、不产生诊断、也不影响返回值。** 写进了尺寸就算成功。

### 疑点二：`place()` 报告成功但窗口没回来

`SafetyRestorer.place()` 返回值的文档写着：

> 返回成功与否，因为"写入被系统拒绝"与"窗口已经不在"对召回来说是同一件坏事：窗口没回来。

但 `gracefulRestore()` 的调用处是 `place(winID, at: restoreRect)`，**丢掉了返回值**（`@discardableResult` 让它合法）。注释说"`gracefulRestore` 拿它忽略（那条流程没有汇报对象）"——但这正是问题：它是"用户看到窗口没回来，而日志里什么都没有"的唯一来源。

## 范围

1. **先查清原点为什么没写进去。** 两个候选，选哪个要凭证据：
   - (a) `setPointAttribute` 真的被系统拒绝（`try?` 吞掉了）。要验证：给第 1 步与第 3 步加临时诊断，看是否抛错、错误码是什么。
   - (b) 原点写成功了，但之后有别的东西把它挪回去。要验证：写入后立刻读回原点，看是不是 1919。
   - **不要凭猜选**，先取证据。上一轮 06 号就是栽在"按通用印象编造机制"上。
2. **`place()` 的读回校验要么覆盖原点，要么明确写出它只保证尺寸。** 如果原点确实可能失败，那 `place()` 的返回值现在在撒谎——它说"成功"，而调用方在 `orphanRescue()` 里拿这个数字报告"救回几个"（04 号刚做的）。
3. **`gracefulRestore()` 不能再丢返回值。** 至少：失败的窗口要报诊断（`error` 级），并且 `spool quit` 的输出要能让用户知道"有 N 个窗口没复原"。
   - 注意 `stop()` 是在退出路径上，给 `spool quit` 传数字需要一条回传路径。如果代价太大，最小做法是只报诊断 + 明确的日志，把"有多少个没回来"留给用户查日志。
4. **05 号的修复与本票的关系**：05 号之后 `orphanRescue()` 不再把"自己停的窗口"当孤儿，所以**下一次启动也不会自动修好这些窗口**——它们会停在屏外，直到用户手动处理。这使本票比表面上更重要。

## 测试

`Tests/SpoolOSTests/`，用假实现：

1. **原点写入失败时 `place()` 不返回成功**：`FakeWindowWriter` 让 `place` 只改尺寸、不改原点（模拟只写进一半），断言 `place()` 返回 `false` 或 `SafetyRestorer.place()` 返回 `false`。
   - 这条的前提是范围第 1 条查清了"原点失败能不能被察觉"。如果查证结果是 `setPointAttribute` 会抛错但被 `try?` 吞掉，那测试要覆盖的接缝是"writer 抛错"。
2. **`gracefulRestore()` 对失败的窗口报诊断**：两个停放窗口，一个成功一个失败 → 恰好一条 `error` 级诊断，带失败那个的窗口标识。
3. **全部成功的路径不产生诊断**（避免把正常退出变成噪音）。

## 验收

- 上面三条全绿；`swift test` 全绿且声明计数不下降（05 号完成后是 473）。
- 真机验证（写进 `## Answer`）：`spool run` → 制造 3 个以上 State 3 窗口 → `spool quit` → **每一个都回到屏内**（附 `CGWindowListCopyWindowInfo` 的前后输出）。如果仍有漏的，把是哪些、为什么写进 `## Answer`——**写清"未修好"比假装修好更有价值**。

## 不在范围

- `orphanRescue()` 的判据（05 号已修）。
- 救援/复原时多个窗口叠到同一块矩形（spec 的"不在范围"第一条，是独立设计）。
- `SystemWindowWriter` 的完整稳定化协议重写。本票只处理"原点的成败要不要影响返回值"这一处。

## Answer

**状态：本票要修的两件事都修好了，但票里那句验收（"每一个都回到屏内"）未达成——它依赖的两条残留另开了 10 号票。**

修好的是：原点被尺寸写入弹回（三次真机验证，所有有替身的窗口原点都落在 `(610,306)`），以及退出静默成功（现在会报 `graceful restore incomplete | reason=N`）。

未达成的是：minHeight 挡住目标的窗口被判成假失败（原点已到位、只是高度缩不到 500），以及没有替身的窗口根本不在复原名单里（Zed `#5696` 三次没回来且一条日志都没有）。两条都在 10 号票。

**结论：候选 (b)。** 原点写入**全部成功**（三次 AX 调用都返回 `0`），是**之后**的写入把它挪回去的。
挪它的不是别的进程，正是 `place()` 自己的第 2 步与第 4 步。

### 查证方法

机器状态：macOS 27.0.1、1920×1080（`UI Looks like 1920 x 1080`）、`padding=20 gap=20`。
初始条件：4 个窗口在离屏角 (1919,1048) 一带，正是票里的现场。

**第 1 步：先复现票里的现场。** 用未改动的 `place()` 与临时诊断（`SystemWindowWriter` 里加
`DIAG09`，验证完已移除）跑一次 `spool run` → 制造 4 个 State 3 窗口 → `spool quit`：

```text
退出前：
  Zed      #5696  460x240 at (1919,1048)
  Ghostty  #219   105x116 at (1919,1048)
  Chrome   #12320 939x469 at (1919,1034)
  Telegram #74    500x550 at (1919,1048)

spool quit 之后：
  Zed      #5696  700x500 at (1919,1048)   ✗
  Ghostty  #219   700x500 at (610,306)     ✓
  Chrome   #12320 700x500 at (610,306)     ✓
  Telegram #74    700x550 at (1919,1014)   ✗
```

诊断输出里，这两个窗口的三步写入**全部**是 `OK`：

```text
DIAG09 window 5696 place target=Rect(x: 610.0, y: 305.5, w: 700.0, h: 500.0) movable=true resizable=true
DIAG09   step1 OK readback=pos=610,305 size=460x240
DIAG09   step3 OK readback=pos=610,565 size=460x240      <- 第3步"成功"，原点却是 565 不是 305
DIAG09 window 74 place target=Rect(x: 610.0, y: 305.5, w: 700.0, h: 550.0) movable=true resizable=true
DIAG09   step1 OK readback=pos=610,305 size=500x550
DIAG09   step3 OK readback=pos=610,305 size=500x550
```

`movable=true` —— 所以不是"位置不可写"，票里那个猜测不成立。

**第 2 步：单变量 T1–T6，分清"写不进"与"被挪回"。** 每次只发一个写入、等 0.7s 让它落地，
再读回原点（关掉 spool daemon，排除引擎自身的干扰）：

```text
T1: 原点写 A(610,305) → 稳定            pos=610,306  460x240
T2: 原点写 B(1919,1048) → 稳定           pos=1919,1048 460x240
T3: 只写尺寸 700x500（不动原点）→ 稳定   pos=1919,1048 700x500   <-- 原点在 B，没被写却也没动
T4: 原点再写 A → 稳定                   pos=610,306  700x500
T5: 只写尺寸 700x550 → 稳定             pos=610,306  700x550     <-- 原点在 A，尺寸变了原点没动
T6: 原点回 B，再写尺寸 700x500 → 稳定    pos=1919,1048 700x500
```

T3 与 T5 是关键：**单独的尺寸写入不动原点**。所以 (a) "原点被拒"不成立，(b) 成立但要更精确——
原点不是被外部挪走的，而是被**同一序列里后一个尺寸写入**挪走的。

**第 3 步：时间线，看它是被哪一步挪走的。** 从停放态 (1919,1048) 起，连发三步（零延迟，
与生产一致），每 10ms 采样一次：

```text
   0ms ---- 发出 setP(610,305)
   0ms 立即 AX(610,306)  CG(1919,1048)      <- AX 立刻报目标值，窗口还在动画路上
   8ms ---- 发出 setS(700x500)
   8ms 立即 AX(1919,1048) 700x500            <- ★ 原点是 1919：尺寸写入把它弹回去了
  13ms ---- 发出 setP(610,305) [step3]
  13ms 立即 AX(610,566)  460x240            <- ★ 第3步"成功"，读回却是 (610,566)
  54ms CG(1752,987)   ... 动画
 263ms CG(610,566) 460x240                   <- 收敛在 566，不是 305
```

**尺寸写入会把原点弹回"缩放前的原点"。** 起点是 (1919,1048)，所以"缩放前"就是 1919；
如果窗口原本在 (610,306) 被缩过，那"缩放前"就是 610。这解释了为什么票里漏掉的两个窗口
原点停在离屏角，而另外两个回来了：它们的停放尺寸与目标尺寸恰好相同，第 2 步是空操作。

**第 4 步：none / bareSize / sizeAndRepin 三组对照，确认第 4 步的重试是最后一脚。**
统一从 (1919,1048) 460×240 复原到 (610,305.5) 700×500：

```text
mode=none        （三步，不重试）              FINAL (610,566) 460x240  exact=false
mode=bareSize    （现状：只补写尺寸）           FINAL (1919,1048) 700x500 exact=false  <-- 回到离屏角
mode=sizeAndRepin（补写尺寸 + 重钉原点）        FINAL (610,566) 460x240  exact=false
```

`bareSize` 就是现状，它把窗口从"屏内但位置不对"推回"整窗留在离屏角"——与票里漏掉的两个
窗口的签名**完全一致**（尺寸 700×500、原点 1919）。

**第 5 步：variants 对照，选定修法。**

```text
variant          FINAL                    onScreen  exact
production       (1919,1048) 700x500      false     false   <-- 现状
rePinOnRetry     (610,566)   460x240      true      false
sizeThenPin      (610,566)   460x240      true      false
verifiedFull     (610,306)   700x500      true      true
verifiedRepin    (610,306)   700x500      true      true
```

### 改了什么

1. **`SystemWindowWriter.place`**：读回校验从"只比尺寸"扩到**整帧**（原点 1 点、尺寸 2 点），
   不符时**整协议重发**而不是只补尺寸；第 1、3 步不再 `try?` 吞掉原点写入的错误。
   新增 `WindowWriteTolerance.origin`，与 `LayoutApplier` 共用同一档容差。
2. **`SafetyRestorer.place`**：成败按**读回来的实际位置**判，不再只信"写入没抛错"；失败的
   窗口报一条 `error` 级诊断（窗口标识 + 目标与实际矩形），`gracefulRestore()` 返回未复原数。
3. **`TilingCoordinator.stop()` / `SpoolServer.stop()`**：把未复原数打到退出输出
   （`⚠️ N window(s) could not be moved back on screen.`）。做成 RPC 载荷要让 `quit` 等复原
   跑完再应答，会牵动信号与热键两个调用方，超出本票范围——按票里"代价大就只报诊断 + 日志"。

### 测试

`Tests/SpoolOSTests/GracefulRestoreTests.swift`，5 条：

- `a write that lands the size but not the origin is reported as unrestored`
- `an unrestored window produces one error diagnostic carrying its identifier`
- `a restore where every window lands produces no diagnostic at all`
- `a refused write counts as unrestored and is reported as a refusal`
- `a window that only lands once the origin write is honoured counts as restored`

`FakeWindowWriter` 增加 `ignoreOrigin(_:)` / `honorOrigin(_:)`：它复现的正是真机上那个"只写进
尺寸、原点不动"的写入，于是"写入侧是否校验原点"这条接缝有了测试能推到。

`swift test`：**373 条测试、39 个 suite 全绿**。声明计数 **486 → 491**（pre-commit hook 通过，
未用 `--no-verify`）。

### 真机验证

**未完成。** 改动只经过单元测试与离线 AX 探针验证，没有在改动后的构建上重跑一次完整的
`spool run` → 4×State 3 → `spool quit` 的端到端对照。这一条是本票的核心验收，必须补齐。

离线探针（同样的 `verifiedRepin` 协议，直接打 AX）在 4 个应用上的结果：

```text
Zed      parked (1919,1048) 460x240 → FINAL (610,306) 700x500 onScreen=true exact=true  (3 次尝试)
Ghostty  parked (1919,1048) 460x240 → FINAL (610,306) 700x500 onScreen=true exact=true  (1 次)
Chrome   #12320 → FINAL (610,306) 700x500 onScreen=true exact=true                       (1 次)
```

`Telegram` 在探针里"停不住"：写到 (1919,1048) 时会被夹到 (1919,1014)，因为它 `minHeight=550`
而停放矩形高 584——**这是独立的停车矩形越界缺陷**，与本票的原点问题无关（16 号票"不在范围"
里提到的那一条）。本票不修它；但它是"下一次真机验证要盯住的一个变量"：Telegram 的原点校验
会因此一直不达标，进而被报成未复原。这比静默成功好，但那声 ⚠️ 的成因是另一个缺陷。

### 遗留

- **真机端到端验证未做**（见上）。
- `Telegram` 类窗口因停车矩形越界会被误报未复原——独立缺陷，不在本票范围。
- 每次复原最多 3 次尝试，每次之间等 0.3s：最坏 ~0.9s/窗口。3 个窗口同时复原时约 2.7s，
  全部落在 0.3s 内是常态。若真机上明显更长，这个常量要按实测调。

### 真机端到端验证（orchestrator 补做，2026-11-12）

worker 交回时**核心验收没做**（它自己在上面写了"未完成"）。我补跑了三次，结果如下。

**改动确实修好了原点的那个问题。** 三次运行里，凡是**有替身**的停放窗口，原点都正确落在 `(610,306)`：

```text
第一次 spool quit 后：
  Zed      #5696  700x500 at (610,306)    ✓
  Ghostty  #219   700x500 at (610,306)    ✓
  Chrome   #12320 700x500 at (610,306)    ✓
  Telegram #74    700x584 at (610,306)    ✓
  DeepSeek #13611 700x600 at (610,306)    ✓
```

改动前是 4 个漏 2 个（尺寸到了、原点留在离屏角）；改动后原点问题消失。

**但仍然有两个残留问题，都不是原点问题。**

**残留一：minHeight 大于复原高度的窗口被报 ⚠️，但窗口其实回到了屏内。**

```text
window did not come back on screen | reason=target (610,305) 700x500,
  actual (610,306) 700x584  window=74        ← Telegram，minHeight 550
window did not come back on screen | reason=target (610,305) 700x500,
  actual (610,306) 700x600  window=13611     ← DeepSeek，minHeight 600
```

**原点是 `(610,306)`，正确到位了。** 失败的是高度：目标 500，实际 584 / 600，因为窗口的 minHeight 不允许缩到 500。

这是 `windowLanded` 的判据问题：它要求**整帧**落在目标上，而 `gracefulRestore` 的目标高度写死 `500`。窗口回不到 500 高不是"没复原"——用户已经能看见它了。**这是一个假阴性**：报 ⚠️ 会让用户以为窗口没回来，而它回来了。

**残留二：Zed `#5696` 三次都没回来，而且日志里没有它的 `did not come back`。**

它停在 `(1919,819)`，尺寸 700×500，**没有任何替身窗口对应它**：

```text
第三次 spool quit 前：
  Zed #5696  700x500 at (1919,819)
  spool #13904  455x238 at (1445,565)     ← 这三个替身属于别的窗口
  spool #13906   99x109 at (1682,951)
  spool #13905  218x109 at (1682,823)
```

`gracefulRestore()` 遍历的是 `managed.proxiedWindowIDs`，而那是 `presentedRects.keys`——**只有立了替身的窗口才在里面**。Zed 没有替身，所以它**根本不在复原名单里**。

它为什么会停在屏外？它既不是停放态（没有替身），又在屏幕外。这是第三种情形，09 号没有覆盖。已另开 **10 号票**。

### 结论

| 项 | 结果 |
| --- | --- |
| **原点问题（本票的核心）** | **已修好**。三次运行里所有有替身的窗口原点都到位 |
| 静默成功 | **已修好**。有残留时会报 `graceful restore incomplete \| reason=N window(s) stayed offscreen` |
| minHeight 场景的假阴性 | **残留**，属判据问题，10 号票 |
| 无替身窗口留在屏外 | **残留**，属复原名单问题，10 号票 |

**没有做到的是"每一个都回到屏内"。票的验收原文要求这一条，所以这一条是未达成。** 但达成的是本票真正要修的两件事，且都有真机数据支撑。

## Comments

### 评审之后：第 3 条那半个缺口补上了（`a2d32c3` 一轮）

Answer 里"改了什么"的第 3 条写着"做成 RPC 载荷要让 `quit` 等复原跑完再应答……超出本票范围——
按票里'代价大就只报诊断 + 日志'"。评审在规格轴上指出了这个选择的后果：那只让 **daemon 的
stdout** 说出真相，而用户在另一个终端敲 `spool quit` 时看到的仍然是 `✅ Spool daemon terminated.`，
"成功"与事实相反这条原症状只修好了一半。

实际验证下来代价没那么大，已经补完：`IPCClient.handleClient` 是在 `onRPCRequest` **返回之后**才写
套接字的，所以"先复原、把数字放进应答、再退出"是可行的；`quit` 的 RPC 分支现在先跑一次复原
（`SpoolServer.unrestoredBeforeQuit()`，`Sources/spool/Server.swift:50`），`stop()` 复用那个数字而
不是再写一遍窗口（第二次会为同一个窗口多报一条 `error`），命令行按数字分叉打印 ⚠️ 或 ✅。超时从
`IPCClient.call` 的默认 3 秒提到 30 秒（`Sources/spool/main.swift:363`），否则窗口一多会先超时把
daemon 记成"没在跑"。

`unrestored > 0` 那条分支**没有真机证据**：这台机器上没有能把窗口永久卡在屏外的应用。0 那条路径
验证过两次，原始载荷确认键真的在（`{"status":"shutting_down","unrestored":0}`）。
