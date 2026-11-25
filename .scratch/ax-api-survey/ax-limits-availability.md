# 窗口 limits 在 macOS 27 上的可得性

> 2026-11-25。分支 `wxxxcxx/ax-limits`，基于 main `b0804414`。机器 macOS 27.0.1（26A434），arm64。
> 方法：只读。对五个用户应用读 `AXMinSize` / `AXMaxSize` / `AXIdentifier` 各 10 次，并打印窗口元素
> `AXUIElementCopyAttributeNames` 的成员。没有写、没有移动窗口、没有切 Space、没有重启 daemon。
> 夹具：本目录 `ax_probe_limits.swift`；证据：`results/ax-limits-2026-11-25.json`、
> `results/ax-limits-all-apps-2026-11-25.json`。

## 0. 结论

1. **`AXMinSize` / `AXMaxSize` 在 macOS 27 上对窗口元素普遍不存在，不是某几个 app 的特例。**
   本次 5 个应用、8 个真实 `AXWindow` 元素、每个属性 10 次读，**0 次成功，全部 `-25205`
   （`kAXErrorAttributeUnsupported`）**；这两个属性也不在该元素 `AXUIElementCopyAttributeNames`
   的任何一份 28–29 个名字里。补充的全应用扫描（`spool` 自己的 overlay、Notification Center）
   同样是 `-25205` 且不在 names 里。命中不到 `AXWindow` 的元素（`AXMenuBar` / `AXTextArea`）
   返回 `-25212`（noValue），也不是这两个属性。
2. **结论是「元素类型没有这个属性」，不是「这次读不到」。** 区分证据：`-25205` + 不在
   `AXUIElementCopyAttributeNames`；同一批元素上 `AXPosition` / `AXSize` / `AXTitle` /
   `AXSubrole` 全部正常。所以重试、等新快照、换 Space 都不会让它出现；这些读要么删掉，要么
   **探测一次即记住不支持**。
3. **`AXIdentifier` 的结论相反：它是可用的，只是部分窗口没有值。** Terminal、Telegram、
   Activity Monitor、Ghostty 的窗口 **10/10 成功**并有真实值（例如 Ghostty 的
   `TerminalWindowRestoration`、Terminal 的 `_NS:136`）；`spool` 与 Notification Center 的
   窗口返回 `-25212`（noValue），这是「该窗口没有标识符」的合法答案，不是属性缺失。
   **因此不能把 `AXIdentifier` 缓存成「不可用」**：那样会让 Open/Save 面板检测在所有应用上失效。
   生产代码继续每窗口读它。
4. **可用性是进程级的事实，不是窗口级的事实。** 同一台机器、同一代 macOS，所有被查应用一致；
   没有任何一个窗口给出过非 `-25205` 的结果。因此缓存放在进程级，第一次 `read_facts` 付一次，
   之后所有窗口、所有快照代都不再付。
5. **尺寸限制的真实来源是 SkyLight。** 见 §3；本次改动不改变这条链路。

## 1. 每应用数据

每行是同一个 `AXWindow` 元素上 10 次读的汇总（另有一次 warm-up 不计入）。时间只作量级参考，
本轮完整跑时 daemon 仍在运行。

| 应用 | pid | CGWindowID | subrole | AXMinSize | AXMaxSize | AXIdentifier | 属性数 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Terminal | 53953 | 182650 | AXStandardWindow | 0/10 `-25205`，中位 58 µs | 0/10 `-25205`，中位 55 µs | 10/10 `0`，`_NS:136` | 29 |
| Google Chrome | 9523 | — | — | *本次无窗口元素*（见下） | — | — | — |
| Telegram | 1019 | 74 | AXStandardWindow | 0/10 `-25205`，中位 54 µs | 0/10 `-25205`，中位 48 µs | 10/10 `0`，`_NS:6` | 29 |
| Activity Monitor | 1023 | 98 | AXStandardWindow | 0/10 `-25205`，中位 62 µs | 0/10 `-25205`，中位 60 µs | 10/10 `0`，`_NS:6` | 29 |
| Ghostty | 1021 | 183472 | AXStandardWindow | 0/10 `-25205`，中位 60 µs | 0/10 `-25205`，中位 59 µs | 10/10 `0`，`TerminalWindowRestoration` | 29 |
| Ghostty | 1021 | 186123 | AXStandardWindow | 0/10 `-25205`，中位 59 µs | 0/10 `-25205`，中位 46 µs | 10/10 `0`，`TerminalWindowRestoration` | 29 |
| Ghostty | 1021 | 182429 | AXStandardWindow | 0/10 `-25205`，中位 45 µs | 0/10 `-25205`，中位 48 µs | 10/10 `0`，`TerminalWindowRestoration` | 29 |
| spool（overlay） | 76323 | 193327 / 193329 | AXSystemDialog / AXUnknown | 0/10 `-25205` | 0/10 `-25205` | 0/10 `-25212`（不在 names） | 28 |
| Notification Center | 1077 | 62–65 | AXUnknown | 0/10 `-25205` | 0/10 `-25205` | 0/10 `-25212`（不在 names） | 28 |

`AXUIElementCopyAttributeNames` 的成员差异恰好解释了 `AXIdentifier`：有值的应用把
`AXIdentifier` 列进 names（29 个）；没有值的应用不列（28 个），但读它仍得到 `-25212` 而不是
`-25205`。`AXMinSize` / `AXMaxSize` 在**每一个**窗口元素上都不在 names 里，读它们都是 `-25205`。

### 1.1 Chrome 的说明

探测时 Chrome（pid 9523）只剩 4 个高度 30 pt 的 layer-0 CG 窗口，`AXWindows` 返回 0，
`AXFocusedWindow` / `AXMainWindow` 都返回 `-25212`，没有可读的 `AXWindow` 元素，所以本轮没有
Chrome 的 10 次样本。此前的 survey（`results/ax-support-matrix-2026-11-25.json`）在同一台机器上
读到过 Chrome 的 `AXStandardWindow`：`AXMinSize` / `AXMaxSize` 各 1 次都是 `-25205`，
`AXIdentifier` 为 `-25212`，28 个属性名。方向与其他五个应用一致，但这里明确标注证据强度不同。

### 1.2 怎么拿到「不在当前 Space」的窗口元素

`AXWindows` 只枚举当前活动 Space 上 on-screen 的窗口（见 `axwindows-empty-diagnosis.md`）。
Terminal / Telegram / Activity Monitor 的窗口探测时都不在活动 Space，`AXWindows` 返回空；
夹具改用 `AXFocusedWindow` 拿到同一个 `AXUIElement`（`_AXUIElementGetWindow` 解码出与 CG 一致的
WindowID）。这证明即使枚举为空，窗口元素仍然可读，也是本次能覆盖这些应用的原因。

## 2. 改法

`crates/spool-platform/src/accessibility.rs`：

- 新增 `AttributeAvailabilityCache`（`AtomicU8`：Unknown / Available / Unsupported）和
  `AttributeRead`（`Read(Option<T>)` / `Unsupported` / `Failed`）。只有显式
  `kAXErrorAttributeUnsupported` 才缓存成 `Unsupported`；超时、权限失败保持 Unknown，
  下一次读会重试；`kAXErrorNoValue` 记为 `Available`（属性存在，只是没值）。
- `read_facts` 的 `AXMinSize` / `AXMaxSize` 走进程级缓存：第一次付一次真实读，之后
  `read_facts` 不再对这两个属性发起 AX 往返，`*_known` 仍是 `false`。
- `copy_attribute` 拆出保留原始 `AXError` 的 `copy_attribute_with_error`，让缓存能区分
  `-25205` 与 `-25212`。
- `AXIdentifier` **不经过**「不可用」缓存；代码注释写明了原因（§0.3）。
- `window_limits_availability()` 暴露进程级结论（域类型 `WindowLimitsAvailability`，
  取值 `Unknown` / `Accessibility` / `WindowServerOnly`）；`SystemDesktop` 通过
  `WindowReading::window_limits_availability` 上报，`EngineHost` 在第一次 reconcile 后写
  **一条** Notice 诊断（`AX window size limits unavailable; WindowServer constraints are the
  only source`），之后不再重复。

### 2.1 现有 fallback 语义（未改变）

这次只改「要不要读」，没有改 limits 的语义。现有行为如下，代码注释与测试都已锁定：

1. `SystemDesktop::size_limits` 先读 SkyLight 的窗口约束；AX 的 limits 只通过
   `WindowLimits::conservative_merge` 合并进来。AX 读不到（`*_known = false`）时**不会覆盖**
   SkyLight 已给的值。
2. SkyLight 也失败时，若 AX 一侧有任何已知维度就返回 AX 结果，否则把 SkyLight 的错误上抛。
3. 上层拿不到 limits 时按 `WindowLimits::unknown()` 处理（`engine_host` 的
   `unwrap_or_else(WindowLimits::unconstrained)` 只用于 Maximize exit 的“先记下的约束”）。
4. `evaluate_window_state_with_frame` 对 **unknown minimum** 用当前 live frame 作为临时投影：
   slot 比窗口小就会进入 `SnapshotProxy`（窗口不会被假设可以缩小）；对 **unknown maximum**
   当作本次 pass 无上界，原快照仍是 unknown，下一次 pass 再试。
5. 因此「本机很多窗口被判为需要降级 / 不可缩放」不是 `AXMinSize` 缺失这一项造成的唯一原因：
   SkyLight 仍会给出真实约束；缺的是 AX 作为第二来源的交叉验证。改后行为不变，只是不再为
   永远失败的两个属性付读取成本，并在日志里留下一次能力说明。

## 3. 复现

```sh
swiftc -O -swift-version 5 .scratch/ax-api-survey/ax_probe_limits.swift -o /tmp/ax-limits/ax_probe_limits

# 五个目标应用（窗口在别的 Space 时走 AXFocusedWindow）
/tmp/ax-limits/ax_probe_limits \
  --out .scratch/ax-api-survey/results/ax-limits-2026-11-25.json \
  Terminal "Google Chrome" Telegram "Activity Monitor" Ghostty

# 所有有 CG 窗口的应用（补充元素类型覆盖）
/tmp/ax-limits/ax_probe_limits --out .scratch/ax-api-survey/results/ax-limits-all-apps-2026-11-25.json
```

`ax_probe_limits` 对每个属性先丢弃一次 warm-up，再采 10 次；同时打印
`AXUIElementCopyAttributeNames`，因此能区分「没有这个属性」与「这次读不到」。

## 4. 确定性测试

- `spool-platform`：
  - `an_unsupported_size_attribute_is_probed_once_per_process`：8 次读取只触发 1 次探测。
  - `a_no_value_answer_keeps_the_attribute_available_for_later_windows`：`-25212` 不会关闭后续读。
  - `an_unreadable_probe_leaves_the_attribute_unknown`：超时后下一次仍会探测。
  - `unreadable_size_facts_leave_limits_unknown_without_panicking`：facts 全空时 limits 保持
    unknown；SkyLight 的值不被抹掉。
  - `window_limits_availability_needs_both_attributes_to_conclude`：只有两个属性都 Unsupported
    才是 SkyLight-only。
- `spool-domain`：`unknown_limits_keep_the_live_frame_projection_and_stay_unbounded` 锁定 §2.1
  的 fallback 语义。
- `spool-daemon`：
  - `a_missing_accessibility_size_limit_source_is_diagnosed_once`：两次 reconcile 只写一条诊断。
  - `an_unprobed_or_answering_accessibility_source_is_not_diagnosed`：Unknown / Accessibility
    不写这条诊断。
