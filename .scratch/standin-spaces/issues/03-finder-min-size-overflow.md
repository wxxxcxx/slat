# 03 — Finder 的最小尺寸把窗口撑出容器

Status: needs-info
Blocked by: —

Type: task

## 观察

真机现象：Finder 窗口被摆到了比分配给它的容器更大的尺寸。

我抓到的一次具体状态（`spool status` 与 `CGWindowList` 同时读）：

容器宽度 = 927（窗口所在 Space 上，树算出来的）
Finder 实际宽度 = 930（写入之后系统报告的值）
溢出 3pt。这与 `Sources/SpoolCore/Layout/TilingEvaluator.swift` 里那条 `fixedSizeShrinkSlack` 相关（`shrinkSlack` 在 **只有固定尺寸轴** 时才返回 8.0，否则 0）：

    static func shrinkSlack(min: Double?, max: Double?) -> Double {
        isFixedSizeAxis(min: min, max: max) ? fixedSizeShrinkSlack : 0.0
    }

## 我实测到的两个事实

1. **Finder 的 SkyLight 约束是**：`min=(316,200)`、`max=(inf,inf)`、`current=(930,494)`。
2. **Finder 的 AX 属性读不到**：`AXMinSize` 返回 `nil`、`AXMaxSize` 返回 `nil`，且 `AXWindows` 里那个元素**不是**目标窗口（`_AXUIElementGetWindow` 拿到的 ID 不匹配）——这说明 Finder 的那个窗口在我读的时刻**不在当前活动 Space 上**，AX 对它不可见。

所以引擎当时只有 `minWidth=316, minHeight=200`、`maxWidth=nil, maxHeight=nil` 这一组约束。`isFixedSizeAxis(min:316, max:nil)` 返回 `false`（`max` 是 `nil`），所以 `shrinkSlack` 是 **0**。按 `TilingEvaluator` 的逻辑，容器 927 宽 > `minW` 316，所以它应该走 State 1（Normal），把窗口摆到 927。

**3pt 溢出的来源我还没定位到。** 可能是：
- Finder 拒绝了 927 这个宽度、自己回到了 930（系统夹住到某个离散宽度）；
- 或者 `WindowLimits` 在别处被填成了别的值；
- 或者 `LayoutApplier` 的 `clamp` 路径用了另一个上限。

## 需要的信息（所以这张是 `needs-info`）

要定位，我需要一次**在 Finder 窗口所在 Space 上**的同时读数：

1. `spool status` 的输出（含 Finder 那一行的 `Frame` / `Min` / `Max`）。
2. 同一时刻 Finder 窗口在 `CGWindowList` 里的 `kCGWindowBounds`。
3. 那个容器的矩形（从日志里读：`window left alone | reason=... state=normal window=8548` 那条 `debug` 里没有矩形，需要临时把它加进字段，或直接给出树的形状：容器数量与各自比例）。

或者更省事的办法：**告诉我一个可重复的复现步骤**（比如"打开 Finder，把窗口数量变成 N，按 ⌥⌘R 重排，Finder 所在容器宽度 X，Finder 实际宽度 X+3"）。

## 一旦信息到位，这张 ticket 的范围是

1. 判定是"系统夹住"还是"引擎算错"：
   - 若是系统夹住 → 在 `LayoutApplier.liveWindowIsInPlace` / `needsApply` 的容差里考虑它，或者在四态评估里把"系统实际给不了这个宽度"归到 State 2（Centered）。
   - 若是引擎算错 → 修 `TilingEvaluator.evaluate` 的最小/最大判定。
2. 加一条回归测试：容器宽度略小于窗口当前宽度但大于 `minWidth` 时，期望的落点是**容器宽度**，不是窗口旧宽度。

## 不在范围

- `fixedSizeShrinkSlack` 的 8pt 容差本身（它对 `min == max` 的固定尺寸轴是对的，Finder 不属于这一类）。
- Finder 之外的应用（先只把 Finder 这一例定下来，避免一次改一大片）。
