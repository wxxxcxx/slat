# 03 — 容器装不下时窗口被摆得更大，布局又不收敛

Status: resolved
Blocked by: —

Type: task

## 目标

容器装不下窗口、或系统拒绝/夹住这次写入时，真实窗口不要被摆到比容器更大的尺寸，也不要让布局每 0.3s 重写一次注定失败。

## 背景

原始观察：真机上 Finder 被摆到比容器更宽（**容器 927 / 实际 930**）。

我复核了这个数字的来源，并**修正了自己的判断**：927 不是默认配置下的容器宽度。默认 `padding=20 / gap=20`、可用区 1920×1049 时，螺旋二分只产出这几档宽度：

    2 窗口: 930, 930
    3 窗口: 930, 930, 930
    4 窗口: 930, 930, 455, 455
    5 窗口: 930, 930, 455, 455, 455
    6 窗口: 217, 217, 455, 455, 930, 930

927 只在其他 padding/gap 组合下出现（例如 `padding=20 gap=25`）。所以那次观察要么发生在改过的配置下，要么那个宽度属于当时另一个窗口。**这不影响缺陷本身**——真正的问题不在"927 还是 930"，而在下面两条各自独立的代码路径。

## 两条根因（都用探针实测到确切数值）

### 根因 A：State 2 的目标尺寸用 `maxW`，不是 `min(容器, maxW)`

`Sources/SpoolCore/Layout/TilingEvaluator.swift`（State 2 分支）：

    let targetW = (hasMaxW || underFixedW) ? maxW! : Wc
    let targetH = (hasMaxH || underFixedH) ? maxH! : Hc

`hasMaxW` 分支不危险（它只在 `Wc > maxW` 时为真，目标必小于容器）。危险的是 `underFixedW`：

    let underFixedW = isFixedSizeAxis(min: limits.minWidth, max: limits.maxWidth) && Wc < minW

也就是"固定尺寸窗口（`min == max`）遇到比它窄的容器"。`fixedSizeShrinkSlack = 8` 让 8pt 以内的差距仍走真实窗口而不是代理，于是目标被设成 `maxW`（= 窗口的固定宽度），**必然大于容器**。

探针实测（`min=max=930`、高 494、可用区 1920×1049）：

    容器 915 → proxy            （差 15，超过 slack 8）
    容器 921 → proxy            （差 9）
    容器 923 → 真实窗口，目标 930，溢出 +7.0，每侧 3.5
    容器 925 → 真实窗口，目标 930，溢出 +5.0，每侧 2.5
    容器 927 → 真实窗口，目标 930，溢出 +3.0，每侧 1.5
    容器 929 → 真实窗口，目标 930，溢出 +1.0，每侧 0.5

这与 `fixedSizeShrinkSlack` 的文档注释一致（"worst-case overhang is 4 points per side"），**所以根因 A 不是 bug，是刻意的设计**：固定尺寸窗口装不下时宁可让它探出容器最多 4pt，也不立替身。

本机上确实存在固定尺寸窗口：`#132 Thaw`，`min=max=550`（`SpoolOS.limits(of:)` 实测）。所以这条路径在真机上会发生。

**这条要的是判断，不是修复**：4pt 每侧的探出是接受了的设计。若用户觉得它错，改的是 `fixedSizeShrinkSlack` 或 State 2 的语义——那是重新裁决，不是修 bug。本张不动它，只把结论写下来，并用一条回归测试钉住现状。

### 根因 B：写入"成功了但窗口不服从"时，布局永不收敛

这是真正的缺陷。链条（全部读代码确认）：

1. `SystemWindowWriter.place` 写入后读回尺寸，差 > **2.0** 会让它重试一次，重试的返回值被 `try?` 吞掉。
2. `LayoutApplier.apply` 之后无条件 `recordAppliedEffect(effect, for: winID)` —— 记录的是**请求**的矩形。
3. 下一趟 `needsApply`：`effect == lastApplied`，于是读 `liveFrame`；
4. `liveWindowIsInPlace` 比对**整矩形**，容差 `frameTolerance = 1.0`。

于是：请求 927、系统给 930（差 3.0）→ 超过 1.0 容差 → `inPlace = false` → `needsApply = true` → **0.3s 后再写一次，永远重复**。手工复算：

    容器 927 → 请求 927 → 系统给 930（居中 x=18.5）
      inPlace = false                ⇒ 每 0.3s 重写一次
    容器 930 → 请求 930 → 系统给 930
      inPlace = true                 ⇒ 不再写

两个容差不一致是这条的一部分：`LayoutApplier` 用 **1.0**，`SystemWindowWriter` 用 **2.0**。差值落在 `(1.0, 2.0]` 时，writer 认为写成功、不重试，applier 认为没到位、每趟重写。

真机日志里能看到这条的另一半形态：AX 读不到窗口时 `liveWindowIsInPlace(nil)` 恒为 `false`，于是**每 0.3s 写一次、每次都 `throw .windowNotFound`、每次都记一条 `error`**。留存的日志证实同一批窗口在 40ms 内被连续重写（`11:53:34.947` 与 `11:53:34.955` 两条 `window=8721`）。

## 范围

1. **收敛判据要接受"系统给的尺寸与请求不同"**。两种做法，二选一并在 `## Answer` 里说明理由：
   - 让 `recordAppliedEffect` 记录**系统实际给的**矩形（布局应用后立刻读回一次），这样下一趟比对必然成立；
   - 或者让 `liveWindowIsInPlace` 在**尺寸**维度上使用 writer 的同一条容差（2.0），而不是更严的 1.0。

   我倾向**第二种**：位置用 1.0（用户拖动与圆角取整都在这个量级），尺寸用 2.0（与 writer 自己的判定对齐）。第一种要每趟多一次 AX 往返，而它想解决的问题正是"读写往返太贵"。

2. **AX 不可解析的窗口不该每趟重写**。`liveWindowIsInPlace(nil)` 返回 `false` 是对的（"读不到不是证据"），但要在**连续 N 次**之后停下来并报一条 `fault`——spec 的 fault 定义原文就包含"记录与实时矩形连续两次不符"。计数器放在 `ManagedWindows`（它已持有 `lastAppliedEffects`），不要塞进 `LayoutApplier`（那是无状态的 free function）。

3. 回归测试：容器 927 / 系统给 930 时，写入停在有限次数之内。准确的说法是"最多写两次、第三趟起停手"：差值落在 `sizeTolerance` 之外时，第一趟之后判"没到位"、第二趟再写一次；连续两趟仍未确认就停手（第三趟不再写）。差值恰好落在容差之内时会先多写一趟再判定到位——收敛判据不是"第二趟不再写"，而是"不再无限重写"。

## 测试

`Tests/SpoolOSTests/`，全部用假实现（`FakeDesktop` 可以让窗口在写入后停在不服从的矩形上）：

1. **尺寸容差的死区**：请求 928×494、假窗口停在 930×494（差正好 2.0，落在 `sizeTolerance` 之内）→ 第二趟 `log.writes` 不再增长（改前会增长，这条先红）。原先这里写的 927/930 差 3.0，超出容差能解决的范围，那条由下面的第 2 条覆盖。
2. **持续不符时停手**：请求 927×494、假窗口停在 930×494（差 3.0，在 `sizeTolerance` 之外）→ 写入次数有限（第一趟写、第二趟再写一次、第三趟起停手），且恰好一条 `.fault` 带窗口标识。
3. **位置仍严格**：请求 x=20、假窗口停在 x=22（差 2.0，超过位置容差 1.0）→ 仍重写一次。这条证明"放宽尺寸不等于放宽位置"。
4. **AX 读不到时停手**：假桌面让 `desktop.window(id)` 返回 `live.frame == nil`，连跑三趟 → 写入次数有限（不是每趟都写），且停手之后 `FakeDiagnostics` 收到一条 `.fault`，字段带窗口标识。
5. **固定尺寸窗口的 State 2 目标不缩水**（回归，不改行为）：`min=max=930`、容器 927 → `TilingEvaluator.evaluate` 仍返回 `.centered` 且目标宽 930。这条钉住根因 A 的现状，防止有人在修 B 时顺手改掉它。

## 验收

- 上面五条断言全绿；`swift test` 全绿且声明计数不下降。
- `## Answer` 里写清：容器 927 在默认配置下不存在（给出实测的宽度档位）、根因 A 是刻意设计不改、根因 B 是本张修的对象、以及选了上面哪种收敛方案与理由。

## 不在范围

- `fixedSizeShrinkSlack` 的 8pt 与 State 2 的溢出语义（根因 A，属重新裁决）。
- Finder 之外的应用单独调参。
- 让 `SystemWindowWriter` 变成异步重试（它现在是同步的，改它要动整条调用链）。

## Answer

提交：`fe579e9`（尺寸容差）、`4c3606e`（停手并报 fault）、`6843ad3`（State 2 回归钉子）。
`swift test` 349 条全绿；声明计数 462 → 467（新增 `LayoutConvergenceTests.swift` 的 5 条）。

### 收敛方案：选了"尺寸维度用写入侧的同一条容差"，并补一条停手规则

范围一给的两条路里选了**第二种**（`liveWindowIsInPlace` 的尺寸维度用 `SystemWindowWriter`
的同一条 2.0，位置仍是 1.0）。第一种"记录系统实际给的矩形"要每趟多一次 AX 往返，而它想解决
的问题正是读写往返太贵；而且它把"系统给的"固化成新的真相来源，下一次系统改主意又得重新记。

具体两处：

1. `LayoutApplier.sizeTolerance = 2.0`，`liveWindowIsInPlace` 的宽高比较用它，`sameOrigin`
   仍用 `frameTolerance = 1.0`。`SystemWindowWriter` 里那个 2.0 加注释指向同一个量。
2. `ManagedWindows` 加连续未确认计数（`unconfirmedStreaks` / `unconfirmedRetryLimit = 2`），
   `LayoutApplier.apply` 在连续两趟没确认到位之后停手并报一条 `fault`。

### 停手：选了"计数封顶 + 只在跨阈值那一刻报一次"

另一种做法是另存一个"已放弃"集合。没选它，因为计数封顶之后 `unconfirmedStreak` 本身就已经
回答了"这个窗口是否已放弃"，而这个集合要多跟 `forget` / `pruneCaches` / `discardAllProxies`
同步一处状态，表达的仍是同一个事实。

`recordUnconfirmedPass` 只在跨到上限的那一趟返回真，调用点据此报一次 fault；之后每趟读到上限，
既不写也不再报。

### 两处与最初设想的偏差

- **停手的条件泛化了。** 笔记原写"`live.frame == nil` 才算读不到"。但本张原文那条
  927/930 的后果不是读不到，而是"读得到、但持续与请求不符"：差 3.0 超出与写入侧对齐的 2.0，
  于是每一趟都判没到位。因此计数条件是"上一趟记下的那条效果仍相同，而
   `liveWindowIsInPlace` 判 false"——读不到与读得到都走这同一个机制。两条测试各走一个入口。
- **本张原文的"容器 927 / 系统给 930 时第二趟不再写"没有按字面实现。** 按 `sizeTolerance
  = 2.0`，差 3.0 不属于容差能解决的量级（3.0 时 `SystemWindowWriter` 自己也会重试，说明系统
  真的拒绝了这次写入），所以本张对它采取的是"两趟之后停手并报 fault"，不是"当作已在位"。
  容差测试改用能精确落在死区里的 928→930（差 2.0）。没有把容差放宽到 3.0：那意味着用户把
  窗口拖偏 3 点之后布局再也不拉回来，是对既有行为的真实回归。

### 顺带确认的两点

- 根因 A（State 2 用 `maxW` 而不是 `min(容器, maxW)`）仍是刻意设计，本张不动，只由
  `6843ad3` 那条回归测试钉住现状（容器 927 → 仍 `.centered`、目标宽 930、每侧探出 1.5）。
- 927 不是默认配置下的容器宽度：默认 `padding=20 / gap=20`、可用区 1920×1049 时螺旋二分
  只产出 930 / 455 / 217 这几档。这不妨碍根因 B：它是"系统不照办写入"这条路径本身的问题，
  哪一档宽度上都会发生。

### 实现中发现的两个坑（都已处理，写在这里免得后人重踩）

- `recordAppliedEffect` 不能顺带清零连击：置放路径（State 1 / 2）每一趟都先 `discardProxy`
  丢记录、再写下同一条记录，在那里清零等于把计数永远抹平。
- `discardProxy` 也不能清零，理由同上（置放路径每趟都走到它，关的是一个本来不存在的替身）。
  清零只有一处：`LayoutApplier` 那一趟确认了窗口在位上时。

### 真机验证：收敛已生效（2026-11-11，macOS 27.0.1）

本张的核心断言是"不再无限重写"。真机上取到了这条：

```text
$ log show --predicate 'subsystem == "com.spool" AND eventMessage CONTAINS "write refused"' --last 30m
窗口 window=8548 的写入时刻：
20:33:57.247  20:33:58.013  20:33:59.166  20:34:00.164
```

这四行**不构成"停手规则在第 4 次触发"的证据**，我先前把它读成那样是错的。间隔约 1 秒而不是 0.3 秒，说明这不是同一个目标矩形被连续重写；更可能是两段各两次（启动过程中容器几何还在变，目标一变，连击就清零重来）。

规则本身写的是**连续 2 趟未确认就停手**（`ManagedWindows.unconfirmedRetryLimit = 2`），测试钉的是 `log.writes.count <= 2`。

真正证明停手规则触发的是同一批日志里的三条 `fault`（见下）。这三行 `write refused` 只能支撑一个更弱的结论：**该窗口没有陷入每 0.3 秒一次的重写**。30 分钟内 `write refused` 共 49 条，集中在几次窗口新建与用户操作附近的爆发里，没有形成持续刷屏；出现频率最高的窗口也只写了 7 次。

改动前的形态在留存的旧日志里是另一副样子：同一批窗口在 40ms 内被连续重写（`11:53:34.947` 与 `11:53:34.955` 两条 `window=8721`），并每 0.3s 反复。

**启动阶段的三条 `fault` 需要单独说明。** `spool run` 之后约 1 秒内，有三个窗口各报了一条 `window frame unconfirmed on consecutive passes`（`window=10506` / `5696` / `74`）。成因是启动时 `retileAll()` 与随后的第一次 0.3s tick 连续两趟都在窗口还没落定时读回 frame，于是连击到上限、报 fault 并停手。

这条**不是本张的缺陷**，但它暴露了停手规则的一个粗糙面：**"窗口还在移动"与"系统拒绝了这次写入"走同一个计数器**。启动阶段窗口正在动画中，读回 frame 与记录不符是正常的，不该被记成"系统不照办"。影响是三条噪音 fault（窗口本身最终都到位了，`spool status` 与截图都确认了），不会导致布局错误。

修法方向（不本张做，记在这里）：给"启动后的第一段 tick"或"窗口刚被写入后的一小段"一个宽限期，或者把"读回 frame 失败/不符"与"写入返回错误"分成两个计数器。后者更准，但会改动 `LayoutApplier` 与 `ManagedWindows` 的接缝，属独立一轮。已作为新缺陷写进 06 号。

## Comments

### 2026-11-13：最小尺寸容差推广到可调尺寸轴

真机上 Zed 的容器为 352.5pt、`minWidth = 360pt`，只差 7.5pt 却降级成 Snapshot Proxy，用户看到
“移到容器里但不扩展”。原规则的 8pt 容差只给 `min == max` 的固定尺寸轴；但可调尺寸窗口同样不能
缩到声明的最小值以下，7.5pt 的差异同样只是分割比例/取整造成的近邻值。

现在 `TilingEvaluator.minimumSizeShrinkSlack` 对任何有效最小值生效：容器在
`min - 8 ... min)` 区间时进入 Centered，真实窗口取 `min` 尺寸并居中，每侧最多探出 4pt；低于
`min - 8` 仍进入代理态。固定尺寸轴的既有行为保留，只是与可调尺寸轴共用同一条规则。

### 2026-11-13：Zed 的 AX resize 是异步的

真机把 Zed 与 CC Switch 换位后，布局目标正确为 `717×898`，但 writer 立即读回只看到
`360×443`，随后被 Give-Up 停写。逐步探针显示 Zed 接受 AX 写入，但 position 与 size 的生效是
分阶段的：origin 写入若发生在 size 尚未稳定时，会把旧尺寸带回；单次立即读回只能看到中间尺寸。

`SystemWindowWriter.place` 保留原三步快路径；快路径未确认时，进入有界慢路径：先移动并等待 origin
稳定，再 resize 并等待尺寸稳定，最后钉回 origin。这样正常窗口没有额外延迟，Zed 也能在同一次布局
中收敛到目标 frame。Give-Up 规则本身不变。
