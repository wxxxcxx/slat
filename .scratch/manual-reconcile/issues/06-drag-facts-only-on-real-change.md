# 06: 拖动期间只保留真实事实置脏，命中后才请求对账

Status: resolved

**需要构建：** 真实窗口拖动开始时只关闭 `dragging` 闸门，不因“发生了一个手势”额外置脏或执行布局；拖动期间的移动、尺寸变化和消失仍作为真实窗口事实置脏，但被闸门挡住。只有武装拖动实际换树后才明确请求一次 Manual Reconcile，窗口消失则立即释放闸门。

**阻塞于：** 02 — 打通 Manual Reconcile 的 CLI/RPC 闭环；05 — 窗口层序进入 Desktop Reading


- [x] 按下开始拖动只关闭 `dragging` 闸门，不换位、不执行布局、不从手势本身新增 `Dirty Mark`。
- [x] 拖动期间不纠正、不换位；真实移动或尺寸变化事实仍正常置脏，但等待期间没有任何布局写入。
- [x] 修饰键只取鼠标按下时刻；拖动中途按下或松开 `cmd+alt` 不改变这次手势是否武装。
- [x] 武装拖动在移动过程中保持树不变；松手命中另一容器时发生一次换树，并只为这次真实换树明确请求一次对账，闸门打开后的下一趟把两个窗口写到互换后的槽位。
- [x] 武装拖动松手未命中时树不变，也不因“未命中的松手”额外请求对账；拖动期间已有的窗口事实仍由下一趟对账把窗口拉回原槽位。
- [x] 正在拖动的窗口消失时立即释放 `dragging` 闸门；后续 Manual Reconcile 返回 `ran`，不会永久卡在 `queued`。
- [x] 替身拖动与真实窗口拖动继续共用闸门语义，但不会互相提前打开或错误结束对方的拖动。
- [x] 协调器层测试覆盖上述状态转移，并同步修正仍描述“每个手势都无条件置脏”的过时测试注释。
- [x] 历史 `cmd+alt` 真机条款已 superseded：ADR 0015 改为普通无修饰原生拖动与固定 Drop Zone；当前 Chrome 标签合并/换位验收由 `native-window-drag-swap/04` 的 `RM-DRAG-001` 承担。
- [x] 开工前与提交前各运行一次 `swift test`，测试声明数不低于 394，且不使用 `--no-verify`。

## Answer

拖动事件不再被当成无条件刷新信号。`mouseDown` / `mouseUp` 只负责开关共用的 `dragging` 闸门；应用激活与 Space 切换保留各自的置脏理由。真实窗口的 `moved` / `resized` 事实仍走观察者置脏，闸门关闭期间下一趟定时检查不会执行，因此没有任何布局写入；松手打开闸门后才处理积欠。

`ModifierDragSwap` 仍只在按下时刻决定是否武装，拖动过程中不换树；只有松手实际交换了两扇窗口时才调用一次 `onNeedsLayout`。未武装或未命中的松手没有树改动，不再额外请求对账；移动事实本身足以让后续对账把窗口拉回原槽位。`DragToSwap` 现在记住替身对应的真实窗口，窗口消失或协调器停止时两个拖动来源都会取消，避免共享闸门永久卡在关闭状态。真窗口与替身同时拖动时，任一方结束都会重新计算另一方是否仍在拖动。

新增协调器层 `DragReconcileTests`，并通过 `ModifierDragSwapTests` 更新命中/未命中的请求语义；同时修正了仍宣称“每个手势无条件置脏”的源码与测试注释。开工基线为 `419 tests / 48 suites / 0 failures`，提交前全量为 `429 tests / 49 suites / 0 failures`。

真机 Chrome 标签/窗口拖动验收未在本 worktree 执行：当前自动化使用 `FakeDesktop` 与合成事件验证协调器状态转移，不能证明真实 Chrome 的标签合并行为或物理鼠标/WindowServer 投递。该项保留为非自动化的证据边界，不以自动化结果冒充实机验证。

## Comments


### 评审修复

规格轴缺陷 1：`ModifierDragSwap.mouseDown` 现在无论是否武装都记录按下时命中的树内窗口；未武装拖动
期间该来源消失时，协调器能据此取消手势并打开共用 `dragging` 闸门。新增协调器层失败测试先复现
`queued` 永久卡住，再验证消失后 Manual Reconcile 返回 `ran`。

通用 `mouseUp` 未改成强制结束 `DragToSwap`：替身拖动由自身的 `dragged` / `dropRequested` 端口完整
驱动，通用鼠标松开只结束真实窗口手势；现有“真实与替身共享闸门但不得提前互开”的测试覆盖了这条
实际路径。没有发现可复现的额外半关闭路径，因此没有扩大修改范围。

遗留真机边界不变：本 worktree 未执行真实 Chrome 标签/窗口拖动与物理 `cmd+alt` 拖放验收；ticket 中
对应复选框继续保持未勾，不以 `FakeDesktop` 和合成事件替代真机证据。

### 真机补漏：替身换位也要求按下时 `cmd+alt`

现场拖动 Zed 时它处于 Blur Snapshot Proxy。普通拖动命中的是 `DragToSwap` 的替身路径，而该路径
原先不读修饰键，松手就换树，造成“没按 `cmd+alt` 也交换”。

现在 `DragToSwap` 使用协调器在 `leftMouseDown` 时记录的修饰键：未武装的替身拖动仍会关闭共用
`dragging` Gate，但不显示换位预览、不换树，也不在松手时额外请求对账；只有按下时带 `cmd+alt`
的替身拖动才会换位。新增协调器层测试分别覆盖 unarmed 不换、armed 仍换。

- 分诊（2026-11-21）：唯一未勾项要求真人用 Chrome 拖动，确认无修饰拖动时 Spool 不打断应用自身的标签合并、`cmd+alt` 只在松手后换位。保持 `ready-for-human`。

### 2026-11-21 supersession closeout

ADR 0015 已明确：`Option` / `cmd+alt` 不再是换位条件，Spool 不消费或重写原生拖动；真实窗口必须在同源 `AXWindowMoved` 与超过 `8pt` 指针位移后才 arm，松手只有在固定 `320×200pt` Drop Zone 内才交换。旧票要求验证的 `cmd+alt` 行为因此不再是当前产品契约，也不能用于判断实现是否完成。

本票已完成的 dragging Gate、真实事实置脏、鼠标消失释放与协调器测试继续有效。真实 Chrome 标签合并、普通无修饰 drag-to-swap、Zone 外 miss 和 no-unhide 的最终人工验收已迁移到 `.scratch/native-window-drag-swap/issues/04-native-drag-real-machine-contract.md` 的 `RM-DRAG-001`，本票不重复记录或冒充该人工结论。
