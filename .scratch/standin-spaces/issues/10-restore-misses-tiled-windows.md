# 10 — 复原漏掉两类窗口：无替身的窗口，以及被 minHeight 挡住的窗口

Status: ready-for-agent
Blocked by: —

Type: task

## 目标

`spool quit` 之后，**屏幕上看得见的每一个受管窗口都在屏内**，而且日志里不出现"没复原"的假阴性。

## 背景：09 号真机验证发现的两条残留

09 号修好了"原点被尺寸写入弹回"这个问题（三次真机验证，所有有替身的窗口原点都到位）。但它留下了两条：

### 残留一：minHeight 大于复原高度的窗口被报 ⚠️，而它其实回到了屏内

```text
window did not come back on screen | reason=target (610,305) 700x500,
  actual (610,306) 700x584  window=74        ← Telegram，minHeight 550
window did not come back on screen | reason=target (610,305) 700x500,
  actual (610,306) 700x600  window=13611     ← DeepSeek，minHeight 600
```

**原点是 `(610,306)`，正确到位。** 失败的是高度：目标 500，实际 584 / 600。

`gracefulRestore()` 的目标矩形写死 `700×500`：

```swift
let restoreRect = Rect(
    x: screenBounds.midX - 350,
    y: screenBounds.midY - 250,
    width: 700,
    height: 500
)
```

而 `place()` 的判据要求**整帧**落在目标上（`windowLanded`）。窗口的 `minHeight` 不允许它缩到 500，所以永远判失败。

**这是假阴性**：用户已经能看见那个窗口了，日志却说它没回来。假阴性的代价是用户不再相信这条诊断。

### 残留二：没有替身的窗口不在复原名单里

```text
第三次 spool quit 前：
  Zed #5696  700x500 at (1919,819)     ← 在屏外
  spool #13904  455x238 at (1445,565)   ← 这三个替身属于别的窗口
  spool #13906   99x109 at (1682,951)
  spool #13905  218x109 at (1682,823)
```

Zed **没有任何替身窗口**，说明它不是停放态（State 3 / 4）。但它停在 `(1919,819)`。

`gracefulRestore()` 遍历的是：

```swift
for winID in managed.proxiedWindowIDs {    // = presentedRects.keys
```

**只有立过替身的窗口才在名单里。** 没有替身的窗口完全不被复原，也不会进 `unrestored` 计数，所以连 ⚠️ 都没有——**静默漏掉**。

这一条比残留一严重：残留一是"报了不该报的"，残留二是"该报的没报"。

## 需要先查清的事

**Zed 为什么会停在 `(1919,819)`？** 这是这张票的前置问题，不要跳过。

已知：
- 它有 `minHeight=240`、`maxHeight=none`，700×500 完全装得下，所以不是 State 3。
- 它不在 `proxiedWindowIDs` 里，所以布局认为它"在位"。
- `(1919,819)` 的 x = `screenBounds.maxX - 1` = 1919，是**停放矩形的 x**，但 y=819 不是停放矩形的 y。

**这个组合（x 是停车 x、y 不是停车 y）说明它曾经被停放、后来部分被写回。** 可能的路径：
- 它曾是 State 3，后来容器变大，布局把它改回 State 1，`discardProxy` 清了 `presentedRects` 但没把窗口移回来
- 或者某次写入部分失败，只改了 y 没改 x

**先查清楚，再决定修法。** 用 `log show` 追溯它的 `stand-in appeared` 与 `did not come back` 记录，或者用一个受控实验（把窗口摆到该位置，看布局怎么写它）。

## 范围

1. **查清 Zed 那条路径**（见上）。
2. **复原名单要覆盖"所有屏幕外的受管窗口"，不只是有替身的那些。** 判据应该是"这个窗口在屏外"，与 `orphanRescue()` 的几何判据同一套。注意不要因此把 05 号修好的一半弄坏——**05 号之后 `orphanRescue()` 会跳过"自己停的窗口"，但复原流程必须救它们**，两者判据不同：
   - 救援（`orphanRescue`）：跳过自己停的
   - 复原（`gracefulRestore`）：**必须包含**自己停的
3. **`windowLanded` 的判据要按"用户看得见"来定，不是"整帧等于目标"。** 一个窗口只要**完全落在 `visibleFrame` 内**就算复原成功，尺寸对不对是布局的事，不是复原的事。
4. **残留一与残留二都要有测试。**

## 测试

`Tests/SpoolOSTests/`，用假实现：

1. **minHeight 挡住目标的窗口算复原成功**：窗口 `minHeight=550`，目标 `700×500` → 实际落成 `700×584` 但原点正确且在屏内 → `gracefulRestore()` 返回 `0`，无 `error` 诊断。
2. **完全在屏内的窗口不产生诊断**：目标落点尺寸不同但位置在 `visibleFrame` 内 → 无诊断。
3. **屏幕外的窗口即使没有替身也被复原**：`FakeDesktop` 里放一个 `(1919,819)` 的窗口、`presentedRects` 为空 → `gracefulRestore()` 把它移回屏内。
4. **真的没回来的窗口仍然被报**（钉住修复没有把报告关掉）：一个不可移动的窗口 → 恰好一条 `error` + `gracefulRestore()` 返回 `1`。

## 验收

- 上面四条全绿；`swift test` 全绿且声明计数不下降（09 号完成后是 491）。
- 真机验证（写进 `## Answer`），**这是本票的核心**：

  ```text
  spool run → 制造多个 State 3 窗口（含 Telegram 这类 minHeight 大的）
            → spool quit
            → 用 CGWindowListCopyWindowInfo 逐个核对
  ```

  要求：**每一个受管窗口都在 `visibleFrame` 内**；`log show` 里没有 `did not come back` 或 `graceful restore incomplete`。**连跑三次都要成立**（09 号的验证显示它有随机性，单次通过不算）。

## 不在范围

- **停车矩形 `y=1079` 越界被夹到 1048**：那是 `calculateOffscreenRect` 的问题，独立缺陷。本票只处理复原侧的判据与名单。**但如果查证发现残留二是它引起的，那就属于本票**——先查清再决定。
- `orphanRescue()` 的判据（05 号已修）。
- 多个窗口叠到同一块矩形（独立设计）。

## Answer

（待实现者填写）
