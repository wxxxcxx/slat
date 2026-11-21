# 01: 真实窗口普通拖动在固定 Drop Zone 内换位

Status: resolved

**需要构建：** 用户无需修饰键即可拖动真实标题栏；只有同一受管源窗口已经产生窗口移动事实且指针位移超过 `8pt` 时，Spool 才把它视为 armed Swap Candidate。指针进入另一个 leaf 的 Window Interaction Rect 后，用户看到完整目标外框和中央 Swap Drop Zone；只有在该区域内松手才交换两个 leaf window 的槽位。`Option` 不再参与换位，Spool 也不通过 application unhide 或 `AXHidden` 写入补偿系统行为。

**Blocked by:** none

**Requires:** none

- [x] Mouse down 命中当前树内真实窗口时创建 Swap Candidate；命中不到树内源窗口时不创建手势，也不进入换位路径。
- [x] 本次鼠标手势不保存或判断修饰键；`Option`、`Command`、`Shift`、`Control` 都不改变换位资格。
- [x] 真实窗口必须同时满足指针离按下点严格超过 `8pt` 和同一源窗口产生窗口移动事实后才 arm；其他窗口的移动事实不能 arm。
- [x] 目标命中使用 leaf 的 Window Interaction Rect、排除源窗口，并限制在当前目标显示器范围内；缺少最近布局记录时才回退到容器矩形。
- [x] Swap Drop Zone 固定为 `320×200pt`，居中且逐轴 clamp 到目标 Window Interaction Rect。
- [x] 指针进入目标范围时显示完整目标外框和 Drop Zone；进入 Drop Zone 后使用 active 填充。两种 overlay 都不接收鼠标事件。
- [x] 仅当手势已 arm 且 pointer-up 位于 Drop Zone 内时交换两个 leaf 的槽位；树形、split ratio 和其他容器槽位不变。
- [x] 成功交换只执行一次 interactive layout，不读取 live AX、不等待 readback，也不立即触发 settled reconcile。
- [x] 换位路径不激活目标应用、不调用 application unhide、不写入 `AXHidden`；旧的 `Option` 换位路径被删除。
- [x] Domain contract、daemon 交互场景和真实 helper 窗口基础 probe 覆盖上述行为，旧 `Option` 换位断言已替换而不是继续保留。


## Answer

Ticket 01 已实现普通无修饰真实窗口拖动：源窗口必须在指针严格超过 `8pt` 且收到同源 `AXWindowMoved` 后 arm；目标使用 Window Interaction Rect，固定名义 `320×200pt` Drop Zone 逐轴 clamp；仅 Zone 内松手交换 leaf slot。目标反馈包含完整外框和 inactive/active Drop Zone，overlay 不接收鼠标事件；成功路径只走一次 interactive layout，不读取 live AX/limits，也不触发 settled reconcile。

验证：`cargo test -p spool-domain drag::tests` 10/10；`cargo test -p spool-daemon engine_host::tests` 107/107；`cargo test -p spool-platform` 39 unit + 10 probe；`cargo test --workspace` PASS；最终 `./scripts/test-system` PASS。真实 `RM-INPUT-001` run `20261119T155518-3985` PASS：首次/反向 native swap 均 `<300ms`，完整 target frame、clamp Drop Zone、active fill、content drag 与 Zone miss reconcile 均通过。
