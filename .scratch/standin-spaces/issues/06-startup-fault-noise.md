# 06 — 系统拒绝写入被报成 `fault`，而它该是 `error`

Status: ready-for-agent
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

（待实现者填写）
