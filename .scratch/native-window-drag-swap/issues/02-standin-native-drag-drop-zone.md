# 02: Stand-in 复用普通拖动与固定 Drop Zone

Status: resolved

**需要构建：** 用户可以像拖动真实窗口一样直接拖动 stand-in，不需要按住 `Option`。stand-in 没有原生窗口移动事实，因此指针位移超过 `8pt` 后即可 arm；它继续使用与真实窗口完全相同的 Window Interaction Rect、固定 `320×200pt` Drop Zone、两级目标反馈和 leaf-window swap。真实窗口与 stand-in 的拖动继续共享 Drag Gate。

**Blocked by:** 01 - Real-window native drag into the fixed Drop Zone

**Requires:** none


- [x] Mouse down 命中 stand-in 时优先以 stand-in 作为拖动源，不要求该真实窗口产生 `AXWindowMoved`。
- [x] Stand-in 只在 pointer movement 严格超过 `8pt` 后 arm；不超过阈值时不显示目标反馈，也不创建换位提交。
- [x] Stand-in 的 Window Interaction Rect 使用最近布局产生的 proxy rect；目标外框与固定 Drop Zone 和真实窗口使用同一 presentation policy。
- [x] 在 stand-in 的 Drop Zone 内松手只交换两个 leaf 的窗槽，并执行一次 interactive layout。
- [x] 在 stand-in 的目标范围外松手不换位；不会错误要求真实窗口执行 Manual Reconcile。
- [x] 真实窗口和 stand-in 的 Drag Gate 只有全部 producer 结束后才重新打开；任一拖动结束不得提前开放另一拖动占用的闸门。
- [x] Domain、daemon 和真实 proxy 场景覆盖 stand-in arm、固定 Drop Zone、共享闸门和成功换位，旧的修饰键 stand-in 契约被替换。

## Answer

Ticket 02 已实现 stand-in 的普通无修饰拖动：pointer movement 严格超过 `8pt` 即 arm，不依赖 `AXWindowMoved`；目标使用 cached proxy rect，复用真实窗口的 Window Interaction Rect、固定 `320×200pt` 逐轴 clamp Drop Zone、完整外框和 active 反馈；只在 Zone 内松手交换 leaf slot，Zone 外 miss 不 swap 且不错误登记真实窗口 Manual Reconcile。Active producer 不可被新的 mouse-down 覆盖，真实/stand-in 共享 Drag Gate。

验证：domain/daemon/platform 定向测试与 workspace 测试通过；最终 `./scripts/test-system` PASS，真实 stand-in proxy 场景确认 `320×200` Drop Zone、pointer-only arm 和成功换位。`RM-INPUT-001` run `20261119T155518-3985` PASS。
