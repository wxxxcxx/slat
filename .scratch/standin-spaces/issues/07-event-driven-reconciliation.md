# 07 — 对账节拍改成「定时器 + 脏标记 + 事件源」

Status: ready-for-agent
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

**不订阅 `kAXFocusedWindowChanged`。** 它报的是"这个应用的前台窗口变了"——那是**应用的属性，不是窗口的属性**，塞进 `WindowFactChange` 会让这个枚举说谎。而焦点变化已经有两条源（应用激活、鼠标点击）都会置脏；只在"同一应用内用键盘切窗口"时它才是唯一信息源，那种情况靠 0.3 秒定时器兜底，延迟可接受。

留着注释说明这个决定，免得下一个人"顺手补上"。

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

（待实现者填写）
