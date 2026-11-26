# 03: 内容拖动与 Zone 外松手安全收敛

Status: resolved

**需要构建：** 用户拖动应用内容、选择文本或把窗口放到目标范围外时，Spool 不把普通鼠标事件误判成换位。内容拖动不显示换位 UI、不交换窗口、也不仅因 pointer facts 置脏；真实窗口已 arm 但 release 位于 Drop Zone 外时，树保持不变，并由 Manual Reconcile 把被原生拖动移走的窗口收回原 tiling 槽位。相邻到达的窗口移动事实与 mouse-up 不得依赖偶然 callback 顺序。

**Blocked by:** 01 - Real-window native drag into the fixed Drop Zone; 02 - Stand-in native drag into the fixed Drop Zone

**Requires:** none


- [x] 在内容区域执行跨越多个窗口的 pointer drag，但源窗口没有窗口移动事实时，不 arm、不显示目标外框或 Drop Zone、不 swap，也不产生 Manual Reconcile。
- [x] 真实窗口在目标 Window Interaction Rect 内、但 Drop Zone 外松手时不交换树；手势结束后登记 Manual Reconcile，并能在可观察时限内把 source window 收回原槽位。
- [x] 指针完全离开目标 Window Interaction Rect 时立即隐藏目标外框和 Drop Zone；再次进入另一个 leaf 时反馈切换到新目标。
- [x] 合格窗口移动事实与 mouse-up 相邻到达的事件顺序有确定性覆盖；Spool 可以延后自己的提交判定，但不得延迟、消费或改写原生鼠标事件。
- [x] 没有符合本次拖动的源窗口移动事实时，即使 mouse-up 位于 Drop Zone 内也不得 swap。
- [x] 源窗口消失、应用终止或手势取消时清除反馈和 cursor，并只释放对应 producer；共享 Drag Gate 不残留。
- [x] 连续完成一次换位后可以立即开始下一次拖动，不依赖固定等待；旧手势的窗口移动事实不能 arm 新拖动。
- [x] Daemon 场景覆盖内容拖动、Zone 外 miss、事件顺序、取消和连续手势；真实 system probe 覆盖内容拖动不移动窗口以及 Zone 外 reconcile。

## Answer

Ticket 03 已修复 pending release 与相邻 `AXWindowMoved` 的竞态：MouseUp 先到时保留该次真实拖动的 release fact，同源 move fact 后到仍可提交 swap 或登记 Manual Reconcile；tick 只做过期清理，不会在相邻事实前误判 miss。应用终止、Space/display 变化和源窗口消失都会取消手势、隐藏反馈、恢复 cursor 并释放对应 Gate。同源 Interactive Geometry Echo 不再 arm 新一轮拖动；迟到 Moved arm 后会立即用保存的事件坐标刷新反馈。内容拖动保持 no UI/no swap/no dirty。

验证：daemon engine-host 107/107；修复前真实 run `20261119T141439-73087` 复现 native drag 不 swap；修复后 `RM-INPUT-001` run `20261119T155518-3985` PASS，包含 content drag、Zone miss reconcile、双向 native swap、stand-in proxy 和 cleanup。
