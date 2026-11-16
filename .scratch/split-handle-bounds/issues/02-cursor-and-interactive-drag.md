# 02 — 修复把手 cursor 与交互拖拽卡顿

Status: resolved
Blocked by: —

Type: bug

## 症状

- 鼠标进入把手的可见药丸条后，系统 cursor 仍是 arrow，而不是水平/垂直 resize。
- 拖动把手时窗口更新不跟手；mouse-up 后 Spool 主线程仍在执行排队工作，系统 cursor 持续转圈。

## 证据

- 将指针移到两扇 Chrome 之间的把手内，确认把手 hover alpha 已变化，但 lldb 从 Spool 进程读回的 `[NSCursor currentCursor]` 仍是 `arrow`。说明 hover 事件到了，cursor 又被 AppKit 的系统选择覆盖。
- 拖拽期间 `sample` Spool 主线程：约 `1255 / 1430` 个样本位于 `adjustSplitRatio → applyLayout → LayoutApplier → AXUIElementSetAttributeValue/readback`。这不是窗口动画慢，而是每个 mouse-drag 都在主线程跑完整布局与写入稳定化。
- `SplitHandles` 又把每个 ratio callback 包进新的 `Task { @MainActor }`，主线程阻塞时事件任务会排队，mouse-up 后继续消费。

## 修复

- 把手药丸 view 注册 cursor rect，并在方向变化时 invalidate；保留 tracking area cursor 更新作为兜底。
- 把手 view 接受 first mouse，避免非激活 daemon 吞掉第一次按下。
- 新增只供实时拖拽使用的 `placeInteractive` 窗口写入：直接写 origin/size，不做逐事件 readback、慢路径等待或 enhanced-UI 往返。
- mouse-drag 只重排拖拽所在的可见 Space，并先把 Split Handle 移到新边界，再写窗口。
- 移除 ratio callback 的 `Task` 包装。
- 把手 drag state 并入现有 dragging gate；拖拽期间及 mouse-up 后过滤这批窗口自身产生的 move/resize 回声（静默期随回声延长，硬上限 3 秒），避免再次触发完整读回对账。

## 测试

- cursor rect 与 first-mouse 的窗口行为。
- 交互布局使用 `interactivePlace`，普通布局仍使用 `place`。
- 把手拖拽状态关闭/打开 scheduler 的 dragging gate。
- 现有几何、Space 隔离与 322 条行为测试不回退。

## 真机验收

1. 两扇 Chrome 之间：移入把手立即出现水平 resize cursor。
2. 连续拖动 1 秒以上时把手持续跟手，不出现事件队列堆积。
3. mouse-up 后不转圈；最终窗口比例与把手位置收敛。

## Answer

根因有两组：

1. cursor 只在 `mouseEntered` 里调用 `NSCursor.set()`，没有 view cursor rect；后台 overlay 的下一次 cursor arbitration 会恢复 arrow。
2. 每个 drag event 都同步执行完整 `applyLayout()`，包括所有可见 Space、constraint AX 读取和每窗稳定化 readback。共享 `Task @MainActor` 又让事件在主线程阻塞时排队，所以 mouse-up 后继续消费并转圈。

修复：把手改为非激活 `NSPanel`，药丸 view 注册持久 cursor rect 并接受 first mouse；交互拖拽只更新一个 Space，先移把手，再使用缓存的 AX element / constraints 和两笔几何写入完成 `interactivePlace` / `interactivePark`，不做逐事件读回；移除 ratio callback 的 Task；把手拖动并入 dragging gate，并过滤自身产生的 move/resize/on-screen 回声（硬上限 3 秒），避免 mouse-up 后再触发完整读回路径。

真机验证（2026-11-15，两扇 Chrome 之间）：

- 指针进入把手后，从 Spool 进程 lldb 回读 `NSCursor.currentCursor` 为 `resize-left-and-right`。
- 拖拽采样中不再出现每次事件 1 秒级的完整 `applyLayout()`；交互布局只作用于当前 Space。
- mouse-up 后立即采样 2 秒，没有 `TilingCoordinator.applyLayout()` 的完整读回栈，系统转圈来源消失。

自动化验证：`swift test` 为 327 tests / 56 suites 全绿。新增覆盖 cursor rect / first mouse / nonactivating panel、interactive place、interactive park、拖拽回声过滤与 session on-screen 回声过滤。

## Comments

- 2026-11-15：真机仍感觉连续 resize Chrome 不丝滑，因此后续由 03 号票改成“拖动只预览、mouse-up 才 resize 一次”；本票的 cursor 与 readback 根因和修复仍然有效。
