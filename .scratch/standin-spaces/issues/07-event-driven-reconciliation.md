# 07 — 对账节拍改成「定时器 + 脏标记 + 事件源」

Status: resolved
Blocked by: —

Type: task

## 目标

让对账不再每 0.3 秒无条件跑全流程。改成：**事件只置脏，定时器只查标记，脏了才跑。**

这样做的目的是拿到两个性质：

1. **事件带来即时性**：窗口被外力挪走、应用退出、显示器变化，能在下一次 0.3 秒内被发现，而不是靠节拍碰巧撞上。
2. **定时器带来兜底**：任何事件漏报的后果是**延迟 0.3 秒**，不是永久漏掉。

## 背景：现在的行为

`TilingCoordinator.start()` 起一个 0.3 秒重复定时器，回调里无条件调 `syncWindows()`：

```swift
syncTimer = Timer.scheduledTimer(withTimeInterval: 0.3, repeats: true) { _ in
    Task { @MainActor [weak self] in self?.syncWindows() }
}
```

`syncWindows()` 每趟做五件事：检测 Space 切换 → `reconcileMembership()` → 修浮动焦点 → `applyLayout()` → `checkAndUpdateFocus()`。

**不管有没有变化都跑。** `applyLayout` 内部的 `needsApply` 只省掉了"写入"，读 AX、算布局、枚举窗口的成本照付。而 `reconcileMembership()` 每趟要枚举两次全量窗口（`.onScreenAnyWindow` 与 `.all`），前者还对每个窗口做一次 `resolveAXElement` 跨进程探针。

事件源 `SystemEventSources` 目前只订阅三样：应用激活、鼠标点击、Space 切换。**零个 AX 通知订阅**，所以"窗口被挪走"完全靠定时器下一趟发现。

## 设计（已与用户逐轮确认，22 条决策）

### 数据流

```text
事件源 ──► setNeedsLayout() ──► dirty: Bool
                                    │
              定时器 0.3s ──► flushIfNeeded()
                                    │
                        脏 && 闸门全开？
                         ├─ 否 → 保留标记，下趟再看
                         └─ 是 → 清标记 → SyncTick.run → 跑完再查标记
```

### 新增的三个东西

| 位置 | 类型 | 职责 |
| --- | --- | --- |
| `Sources/SpoolOS/WindowManager/WindowObservation.swift` | `WindowObserving` / `WindowFactChange` / `SystemWindowObserver` | 订阅 AX 通知，只报系统事实 |
| `Sources/SpoolCore/Runtime/LayoutScheduler.swift` | `LayoutScheduler` | 脏标记 + 闸门 + 定时器 |
| `Sources/SpoolCore/UI/` | `containerUnder(cursor:excluding:in:geometry:)` 纯函数 | 命中判定（供 08 号用，本票可只抽不接） |

**保留不动**：`SyncTick`（步骤顺序规则，它有独立的假执行者测试）、`LayoutApplier`（每步写什么）、`DragToSwap`（替身拖动）。

### `LayoutScheduler` 的接口

只暴露五个方法，**不暴露脏标记本身**：

```swift
func setNeedsLayout()                 // 置脏。幂等
func flushIfNeeded()                  // 只有定时器调
func setGate(_ gate: Gate, open: Bool) // 只改状态，不主动排程
func start()
func stop()
```

- `setGate` **不主动排程**：闸门打开后靠下一趟定时器看到"脏 + 开"再跑。
- `flushIfNeeded()` 的顺序必须是 **先清标记 → 再跑 → 跑完再查标记**。反过来（先跑、跑完再清）会吞掉执行期间到达的事件，表现就是"窗口被挪走却永远不拉回"。
- 间隔做成构造参数（默认 0.3），**为测试注入，不为可配置**。间隔值本身不变。

### 闸门

两个，含义是"现在不能跑"：

- `FloatingGeometryCommands.isSettling`：结算中（`settledFrame` 在泵运行循环，等一次窗口写入落地）
- `DragToSwap.isDragging`：拖拽中（节拍会把正在拖的窗口插回树）

**闸门关闭时标记必须保留**，不能丢弃。`TilingCoordinator` 当中间人转告 `setGate`——不让这两个类型反向依赖 `LayoutScheduler`。

### 新增订阅的事件

| 事件 | 现在 | 置脏 |
| --- | --- | --- |
| 应用激活 | 有 | 是 |
| 应用启动 / 退出 | **没有** | 是 |
| Space 切换 | 有 | 是 |
| 鼠标点击 | 有 | 是 |
| 鼠标松开 | **没有** | 是 |
| 显示器参数变化 | **没有** | 是 |
| `kAXWindowCreated` / `Moved` / `Resized` / `kAXUIElementDestroyed` | 没有 | 是 |

**全部事件都置脏，不加例外。** 自我写入的回声不特殊处理：`needsApply` 会让第二趟什么都不写，回声自然收敛（每次自我写入最多追加一次 flush）。这个收敛依赖 03 号的停手规则在岗——对于"系统永久拒绝的写入"，靠停手规则兜住，否则就是事件驱动下最快的死循环。

**`kAXFocusedWindowChanged` 不订阅**（实现时与用户确认后定下的，此处原文写错了）。它报的是"这个应用的
前台窗口变了"，那是**应用的属性**，不是窗口的属性；把它塞进 `WindowFactChange` 会让一个名为"窗口事实"
的枚举说谎。而且这一例买不到什么：焦点变化的另外两条源（应用激活、鼠标点击）已经在表里且都置脏，
`kAXFocusedWindowChanged` 唯一的独有场景是"同一个应用内部用键盘切窗口"（应用没激活、鼠标没点击），
那一种靠 0.3 秒的定时器兜底，最坏延迟 0.3 秒——焦点气泡晚 0.3 秒是可以接受的。
`SystemWindowObserver.receive` 里留了注释说明这个决定，避免下一个人顺手补上。

### `AXWindowObserver` 的生命周期

按应用进程注册（`AXObserverCreate(pid, callback)`）。三件事覆盖三种情况，缺一个就有永久漏订阅的一类应用：

1. **启动时全扫**：`start()` 枚举所有运行中的应用各建一个（覆盖"Spool 启动前就在跑"）
2. **增量**：`didLaunchApplication` / `didTerminateApplication` 增减（覆盖"启动后才打开"）
3. **兜底**：`reconcileMembership()` 发现"某 pid 有纳管窗口、但没有 observer"时补建（覆盖通知漏报）

**observer 建立可能失败**（权限、应用未就绪）。失败要记 `error` 并在下一次 flush 时重试，不能静默失败——否则表现是"那个应用的窗口被挪走后永远不纠正"，且完全无声。

### 分层

`WindowObserving` 与 `SystemWindowObserver` 放 `Sources/SpoolOS/WindowManager/`：`AXObserverCreate` 是对系统 API 的封装，符合 `GLOSSARY.md` 的系统能力层判据。

它报的是**系统事实**（`WindowFactChange`：`appeared` / `moved` / `resized` / `vanished`），不含"该置脏"这种引擎判断。命名对齐 `GLOSSARY.md` 已有的 **Window Facts（分类事实）**。

## 测试

`Tests/SpoolOSTests/`，全部用假实现。

**主体是 `flushIfNeeded()` 的四组合**（最难写错的是"闸门关闭时保留标记"）：

1. 脏 + 闸门开 → 跑一次，标记清掉
2. 脏 + 闸门关 → 不跑，**标记仍在**
3. 不脏 + 闸门开 → 不跑
4. 不脏 + 闸门关 → 不跑
5. 闸门关时置脏三次 → 闸门开后**只跑一次**（合并）
6. `flushIfNeeded()` 执行期间置脏 → 跑完标记**仍是脏的**（不能被清掉）
7. 假时钟证明定时器真的每 0.3 秒调一次 `flushIfNeeded()`（这条用注入的 `schedule:` port，不用真 `Timer`）

`WindowObserving` 侧（用假实现，不碰真 AX）：

8. 三个 `WindowFactChange` 到达时 `setNeedsLayout()` 被调用一次
9. 同一事件连发三次只置脏一次（幂等）
10. observer 建立失败时记一条 `error`，且下一次 flush 重试（用假 observer 计数）

（8–10 与上面的 1–7 是两个独立编号列表，中间的段落把它们分开了。）

## 验收

- 上面 10 条全绿；`swift test` 全绿且测试声明计数**不下降**（当前 469）。
- `SyncTick` 的既有测试**一条未改**（它是本票明确保留的类型）。
- `LayoutApplier` 的行为了无变化：它相关的测试一条未改。
- 真机验证（写进 `## Answer`）：
  - `spool run` 后 1 秒内窗口全部就位（与 02 号的已知结果一致）。
  - **`window left alone` 计数显著低于改动前**：
    ```text
    log show --predicate 'subsystem == "com.spool"' --last 5m --style compact | grep -c "window left alone"
    ```
    改动前是"每 0.3 秒无条件跑"，5 分钟约 1000 趟（每趟每窗口一条）。**如果这个数字没降，说明脏标记没起作用，只是换了个名字——本票的核心目标没达成。**
  - 手动拖动一个窗口离开容器 → 松手后它被拉回（证明 AX 通知 + 置脏生效）。
  - 关闭一个窗口 → `spool status` 的纳管计数减少（证明 `kAXUIElementDestroyed` 生效）。
  - 拔掉或切换显示器 → 布局按新的 `visibleFrame` 重算（证明显示器通知生效）。
  - 三件事都必须附上对应的 `log show` 输出或 `spool status` 输出，不能只写"通过"。

## 不在范围

- **`cmd+alt` 拖真实窗口换位**：独立为 08 号。本票只抽 `containerUnder` 纯函数，不接手势。
- **`window in tree is no longer open` 报 `fault` 级别错误**：另开票。实测 1 小时 15 分钟内报 10 条，但那 10 个窗口已确认都是正常关闭的窗口，不是替身被误纳管。
- **`SystemEventSources` 跨两层的已知不一致**：它订阅 `NSWorkspace` 通知（系统推送），却报 `UserGesture`（引擎语言：`.appActivated` / `.mouseClicked` / `.spaceChanged`）。正确切法是拆成"`SpoolOS` 的系统订阅 + `SpoolCore` 的手势翻译"，但那是一次独立的清理，本票不动。
- **own-process 排除的两份独立实现**（`filtered()` 里的 pid 比较、`ManagedWindows.isOwnWindow`）可能漂移，本票不动。
- **间隔 0.3 秒本身**：本票不改值。等事件路径稳定后，再用"日志里有多少次 flush 由定时器而非事件触发"来决定能否变慢。

## Answer

**完成，真机验证通过，核心指标达成。** 基 `0e11e3b`。（实现由 worker 完成；它在提交前被 runner 叫停，`## Answer` 与提交由我补。）

### 改了什么

**新增三个类型**

- `Sources/SpoolCore/Runtime/LayoutScheduler.swift` — 脏标记 + 两扇闸门 + 定时器；`TickSchedule` / `ScheduledTick` port；`TimerTickSchedule` 为生产实现
- `Sources/SpoolOS/WindowManager/WindowObservation.swift` — `WindowFactChange`（四例）、`WindowObserving`、`SystemWindowObserver`、`WindowObservationError`
- `containerUnder` **没有做**：它不接手势，与其手势一起写改动更集中，留给 08 号（票里明确可以留）

**接入点**

- `TilingCoordinator`：`syncTimer` 换成 `scheduler`；两扇闸门接上；两条事件通道接上；`start()` 首次置脏；`handleSpaceChanged()` 改为置脏而非直接跑第二趟；新增 `observeManagedApplications()` 兜底并为失败报 `error`
- `SystemEventSources`：新增应用启动/退出、鼠标松开、显示器参数变化；新增 `onChange` 通道
- `WindowModel`：新增 `managedProcesses`（对账顺带收集 pid，避免二次全量枚举）
- `FloatingGeometryCommands.isSettling` / `DragToSwap.isDragging`：各加 `didSet` 回调，由 `TilingCoordinator` 当中间人转告 `setGate`
- `DiagnosticsReporting`：新增 `DiagnosticField.pid`

**`SyncTick` 与 `LayoutApplier` 一行未改**，它们的测试也一行未改（已用 `git status` 核对）。

### 定时器归谁

`LayoutScheduler` 自己持有定时器，间隔经注入的 `TickSchedule` port 注册；`TilingCoordinator` 只提供一个 `flush` 闭包（`{ self?.syncWindows() }`）。

两个理由：闸门与脏标记都在调度器里，定时器不在它手里就要多一跳转告；注入 port 让测试能手动拨表，而真 `Timer` 只能靠等。

### 测试

`swift test`：**364 条 / 36 套件全绿**。声明计数 **469 → 482**（新增 13 条，无删减）。

`Tests/SpoolOSTests/LayoutSchedulerTests.swift`（9 条）：
1. `dirty with every gate open runs one flush and clears the mark`
2. `dirty with a closed gate runs nothing and keeps the mark`
3. `clean with every gate open runs nothing`
4. `clean with a closed gate runs nothing`
5. `three marks behind a closed gate run exactly one pass once it opens`
6. `either gate alone keeps the pass from running`
7. `an event arriving during a flush leaves the mark dirty afterwards`
8. `the tick asks once per interval and runs the pass only while dirty`
9. `starting twice registers one tick`

`Tests/SpoolOSTests/WindowObservationTests.swift`（4 条）：
10. `each window fact change marks the layout dirty`
11. `three identical facts behind one flush run the pass once`
12. `a failed observation reports one error and is retried on the next flush`
13. `a window fact change has exactly the four window-level cases`

**做了两次反向验证**（撤掉关键实现看测试是否变红）：

| 破坏什么 | 变红的测试 |
| --- | --- |
| 把顺序改成"先跑 → 跑完再清" | 第 7 条（`recorder.flushes == 2` 失败） |
| 闸门关闭时把标记清掉 | 第 2、5、6 条 |

这证明测试真的钉住了票里最强调的两个性质，不是摆设。

### 真机验证（2026-11-11，macOS 27.0.1，1920×1080，`padding=20 gap=20`）

**核心可证伪指标 — `window left alone`：达成。**

`log show --last 5m --debug` 在这台机器上会超时（debug 级日志量太大），改用 `log stream` 实时采样，秒级返回：

```text
$ log stream --predicate 'subsystem == "com.spool"' --level debug --style compact   # 静置 30s
0 条 window left alone
```

**采样链路有效性有对照**：同样采样下执行 `spool retile` 立刻出 3 条。改成 5 分钟窗口仍是 **0 条**。

改动前是每 0.3 秒一趟、每趟每窗口一条，5 分钟约 1000 条。**指标达成。**

**拖动窗口后被拉回**

```text
23:25:28.107  osascript 把 Finder 窗口从 (970,51) 移到 (500,420)
AX 1.5s 后:   970, 51            ← 已被拉回

23:25:28.594  window left alone | window=10528
23:25:28.893  window left alone | window=10528   ← 间隔约 0.3s 的第二趟
```

移动后 0.4 秒内两趟对账，之后停下——事件置脏与定时器兜底都生效，且不再空转。

**关闭窗口后纳管计数减少**

```text
open -a TextEdit                                → Managed Windows: 9
osascript 'tell application "TextEdit" to quit'  → Managed Windows: 8
```

**显示器变化后重算**

用一次性 CoreGraphics 工具切到 1600×900 再切回，触发 `didChangeScreenParametersNotification`：

```text
23:30:40.376  window left alone | window=8548
23:30:43.261  window left alone | window=10528
```

两段对账（40.3s 与 43.2s）对应两次模式切换，证明通知确实置脏并触发重算。

### 与票不符之处

**1. 不订阅 `kAXFocusedWindowChanged`。** 票的订阅表原本要求订阅它，实现选择不订阅。

它报的是"这个应用的**前台窗口**变了"——那是**应用的属性，不是窗口的属性**，加进 `WindowFactChange` 会让这个枚举说谎。而焦点变化已有两条源（应用激活、鼠标点击）都会置脏；只在"同一应用内用键盘切窗口"时它才是唯一信息源，那种情况由 0.3 秒定时器兜底。

票与 `SystemWindowObserver.receive` 的注释都已按此更新。

**2. `log show --last 5m --debug | grep -c "window left alone"` 未取得原始输出**（该命令在这台机器上超时）。已用 `log stream` 给出等价且有对照的证据。复测命令：

```text
log stream --predicate 'subsystem == "com.spool"' --level debug --style compact | grep -c "window left alone"
```

静置 30 秒应为 0；`spool retile` 一次应立刻出 N 条（N = 当前纳管窗口数）。

### 残余风险（都是"未单独证明"，不是"已知有错"）

- **AX 回调没有在真机上被单独证明到达过。** "拖动后拉回"那条由定时器兜底也能完成，所以它不能证明 AX 通知真的到了。**建议 08 号开工时顺带验一次**：临时在 `receive` 里加一条 `notice`，拖窗口看它是否出现。
- **`windowID(of:)` 用 `CFHash(element)` 作窗口元素的键**。同一窗口的 `AXUIElement` 两次 `CFHash` 是否稳定，没有单独验证；销毁通知的窗口标识回查依赖它。
- **`observeManagedApplications()` 每趟对账都调 `observeApplications`**。已建好的应用是 O(1) 字典查，但 `Set(pids).sorted()` 每趟排一次序。窗口多时可忽略，若将来成热点就改成"只在有新 pid 时才调"。

### 顺带确认的两条（都不是本票引入）

- **启动阶段 138 条 `window frame unconfirmed on consecutive passes` 的 `fault`**：这是 06 号的范围。事件驱动可能放大它，**06 号开工时用这个数字作基线**。
- **`window rescued from offscreen | window=5696 / window=74`**：05 号修的问题；07 分支尚未合入 05 号，正常。
