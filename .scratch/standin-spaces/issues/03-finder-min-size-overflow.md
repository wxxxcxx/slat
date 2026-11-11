# 03 — 容器装不下时窗口被摆得更大，布局又不收敛

Status: ready-for-agent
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

3. 回归测试：容器 927 / 系统给 930 时，第二趟**不再写**。

## 测试

`Tests/SpoolOSTests/`，全部用假实现（`FakeDesktop` 可以让窗口在写入后停在不服从的矩形上）：

1. **尺寸容差**：请求 927×494、假窗口停在 930×494 → 第二趟 `log.writes` 不再增长（当前会增长，这条先红）。
2. **位置仍严格**：请求 x=20、假窗口停在 x=22（差 2.0，超过位置容差 1.0）→ 仍重写一次。这条证明"放宽尺寸不等于放宽位置"。
3. **AX 读不到时停手**：假桌面让 `desktop.window(id)` 返回 `live.frame == nil`，连跑三趟 → 写入次数有限（不是每趟都写），且停手之后 `FakeDiagnostics` 收到一条 `.fault`，字段带窗口标识。
4. **固定尺寸窗口的 State 2 目标不缩水**（回归，不改行为）：`min=max=930`、容器 927 → `TilingEvaluator.evaluate` 仍返回 `.centered` 且目标宽 930。这条钉住根因 A 的现状，防止有人在修 B 时顺手改掉它。

## 验收

- 上面四条断言全绿；`swift test` 全绿且声明计数不下降。
- `## Answer` 里写清：容器 927 在默认配置下不存在（给出实测的宽度档位）、根因 A 是刻意设计不改、根因 B 是本张修的对象、以及选了上面哪种收敛方案与理由。

## 不在范围

- `fixedSizeShrinkSlack` 的 8pt 与 State 2 的溢出语义（根因 A，属重新裁决）。
- Finder 之外的应用单独调参。
- 让 `SystemWindowWriter` 变成异步重试（它现在是同步的，改它要动整条调用链）。
