# 09 — 退出时优雅复原漏掉一半停放窗口，而 `spool quit` 报告成功

Status: ready-for-agent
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

（待实现者填写）
