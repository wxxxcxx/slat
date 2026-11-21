# 普通窗口拖动与显式 Drop Zone 换位

> **Status:** `ready-for-human`（只剩 04 号票的 human-required 真机契约）

## 问题陈述

Spool 当前的换位依赖 `Option` 拖动。这个修饰键不仅与 macOS 原生交互冲突，而且在 `Option`-click 非前台应用窗口时，系统会激活目标应用并隐藏此前的前台应用。用户看到的是：仅仅按住 `Option` 点击窗口、甚至没有完成拖动，前台窗口就会消失。Spool 此前的 application unhide 补救既没有消除根因，还可能改变应用状态，因此不能继续保留。

同时，现有换位只按“指针落在哪个容器”判断，缺少清晰、稳定且可预期的投放范围。用户需要能够像操作原生窗口一样直接拖动标题栏或 stand-in，由 Spool 被动判断这次拖动是否已经实际移动了窗口；只有把窗口拖到目标窗口中央的明确区域并松手时才换位。拖动内容、选择文本、拖动 Chrome 标签或执行其他应用原生鼠标操作时，Spool 不得截获事件、绘制换位反馈、置脏或交换窗口。

## 解决方案

把 Drag to Swap 改成基于普通、无修饰键原生拖动的被动观察机制。

- 用户直接拖动真实窗口标题栏或 stand-in。
- Spool 不消费、不改写、不重放鼠标事件，也不为换位接管窗口移动。
- 真实窗口必须在同一受管源窗口报告窗口移动事实，并且指针离按下点超过 `8pt` 后才成为 armed Swap Candidate。
- stand-in 没有原生窗口移动事实，因此只要求指针位移超过 `8pt`。
- 指针进入另一个 leaf 的 Window Interaction Rect 后，显示该窗口完整外框及其中央 Swap Drop Zone。
- Swap Drop Zone 固定为 `320×200pt`，逐轴 clamp 到 Window Interaction Rect；真实窗口和 stand-in 使用同一规则。
- 指针进入 Drop Zone 后提亮 Drop Zone；只有在该区域内松手才交换两个 leaf 的槽位。
- 在目标窗口内但 Drop Zone 外松手不交换。若真实窗口已经被用户移动，则登记 Manual Reconcile，让窗口回到原 tiling 槽位。
- `Option` 不再是换位修饰键。Spool 不因换位读取、写入或补偿应用的 `AXHidden` 状态。

产品语义保持为：原生拖动由应用和 macOS 持有，Spool 只观察事实；Drop Zone 是唯一允许换位提交的显式投放范围。

## 用户故事

1. 作为一个使用多个平铺窗口的用户，我想直接拖动窗口标题栏，而不需要记住修饰键，以便换位操作符合 macOS 原生拖动习惯。
2. 作为一个使用多个平铺窗口的用户，我想直接拖动 stand-in，而不需要按住 `Option`，以便真实窗口和 stand-in 的换位入口一致。
3. 作为一个拖动 Chrome 标签的用户，我想让 Chrome 自己处理拖动和窗口合并，以便 Spool 不打断原生标签转移。
4. 作为一个在应用内拖动内容的用户，我想让内容拖动保持原样，以便 Spool 不把普通 mouse drag 误判成窗口换位。
5. 作为一个选择文本的用户，我想让文本选择保持原样，以便 Spool 不消费按下、拖动或松开事件。
6. 作为一个拖动真实窗口的用户，我想只有源窗口确实开始移动后才看到换位反馈，以便内容拖动不会突然显示 Spool UI。
7. 作为一个只轻微移动鼠标的用户，我想在指针位移不超过 `8pt` 时不触发换位，以便点击和手抖不会成为 Swap Candidate。
8. 作为一个拖动 stand-in 的用户，我想由指针位移独立 arm，以便没有原生 `AXWindowMoved` 的代理窗口仍然可以换位。
9. 作为一个拖动未受管窗口的用户，我想让 Spool 忽略这次拖动，以便非树窗口不会被当作换位源。
10. 作为一个把窗口拖过目标窗口的用户，我想在进入目标 Window Interaction Rect 时看到目标完整外框，以便知道当前目标是哪个 leaf。
11. 作为一个把窗口拖过目标窗口的用户，我想同时看到中央 Drop Zone，以便知道真正可提交换位的位置。
12. 作为一个进入 Drop Zone 的用户，我想让 Drop Zone 明显提亮，以便区分“目标是它”和“现在可以投放”。
13. 作为一个缩小过目标窗口的用户，我想让固定 Drop Zone 按每个轴独立 clamp，以便它始终落在可见交互范围内且不越界。
14. 作为一个使用 stand-in 的用户，我想让 Drop Zone 与真实窗口使用相同尺寸和 clamp 规则，以便窗口降级后交互不会突变。
15. 作为一个在 Drop Zone 内松手的用户，我想只交换两个 leaf window 的槽位，以便容器结构、分割比例和上层容器位置保持不变。
16. 作为一个在目标窗口内但 Drop Zone 外松手的用户，我想保持树不变，以便普通窗口移动不会轻易变成意外换位。
17. 作为一个在 Drop Zone 外松手并已经移动真实窗口的用户，我想让 Spool 随后把窗口收回原 tiling 槽位，以便最终布局重新一致。
18. 作为一个只是拖动内容的用户，我想让这次拖动不产生 Dirty Mark，以便后台不会因每个 mouse drag 重新对账。
19. 作为一个使用输入法的用户，我想让候选窗和输入事件不参与拖动目标或窗口事实，以便打字不被窗口对账阻塞。
20. 作为一个点击后台窗口的用户，我想让 Spool 不隐藏当前前台应用，以便窗口焦点仍由 macOS 和应用原生规则决定。
21. 作为一个不希望应用状态被暗改的用户，我想让 Spool 永不通过 unhide 修复 `AXHidden`，以便产品行为没有不可见补偿。
22. 作为一个使用 `Option` 执行普通操作的用户，我想让 `Option` 不再改变 Drag to Swap，以便该按键只保留它原本的系统或应用语义。
23. 作为一个反复拖动的用户，我想让上一次拖动结束后立即恢复对账闸门，以便下一次拖动不会被卡住。
24. 作为一个拖动源窗口被关闭的用户，我想让 Spool 取消该手势并释放共享闸门，以便不会留下 stuck drag。
25. 作为一个关注性能的用户，我想让 pointer down/drag/up 路径不读取 live AX、不等待 readback、不执行 settled reconcile，以便输入保持跟手。
26. 作为一个观察目标反馈的用户，我想让外框和 Drop Zone 不接收鼠标事件，以便 Spool overlay 不挡住原生拖动。
27. 作为一个使用多显示器或多 Space 的用户，我想让目标解析只接受当前目标显示器和当前 Space 中的树 leaf，以便不会跨 Space 错投。
28. 作为一个使用快捷键交换窗口的用户，我想让快捷键交换继续走原有命令路径，以便普通拖动改动不影响键盘操作。

## 实现决策

### 拖动所有权与事件路径

- Drag to Swap 只观察 `PointerEvent` 和 `AXWindowMoved` 事实，不安装 event tap 来消费或改写鼠标事件。
- Pointer down、drag、up 事件各携带自己的事件坐标；不得在后续 handler 中重新读取一个已经漂移的全局指针位置来代替事件坐标。
- Mouse down 时，stand-in 优先于真实窗口成为拖动源；否则通过当前 WindowServer front-to-back 层序找到第一个属于当前树的真实窗口。
- Mouse down 命中不到树内源窗口时，不创建 DragGesture，也不进入换位流程。
- 本次拖动中不保存或判断修饰键。`Option`、`Command`、`Shift`、`Control` 都不改变换位资格。
- Drag-to-swap 提交不激活目标应用、不修改目标窗口层级焦点、不调用 application unhide，也不读写与换位相关的 `AXHidden`。既有 stand-in 点击路径仍可聚焦/激活源窗口；该行为保持不变。

### Swap Candidate 状态

- DragGesture 至少区分拖动来源、源窗口、按下坐标、指针是否达到阈值、源窗口是否移动。
- `8pt` 是固定的 arm 距离；恰好 `8pt` 不 arm，只有严格大于 `8pt` 才满足距离条件。距离按按下点到最新 pointer point 的欧氏距离计算。
- 真实窗口必须同时满足：指针超过 `8pt`，并且同一源窗口收到可归属于本次拖动的窗口移动事实。
- 其他窗口的移动事实不能让当前手势 arm；输入法候选窗、Spool overlay、浮动辅助窗和其它应用窗口都必须被视为无关事实。
- stand-in 只需指针超过 `8pt`，因为其真实窗口可能停在 offscreen 原位置且不会产生对应的原生窗口拖动。
- 指针移动与窗口移动事实的到达顺序不得决定最终结果。若 mouse-up 与最后一个合格窗口移动事实处于同一短事件批次，Spool 可以延后自己的提交判定，但不得延迟、吞掉或改写原生鼠标事件。

### Window Interaction Rect

- 目标命中使用每个 leaf 最近一次可见布局产生的 Window Interaction Rect，而不是裸 Container Rect。
- Normal 和 Centered 状态使用真实窗口的布局 frame。
- Snapshot Proxy 和 Icon-Only Proxy 使用 stand-in 的 proxy rect。
- 最近布局记录缺失时才允许回退到该 leaf 当前容器矩形。
- 目标必须位于当前目标显示器的 display frame 内，并且属于当前 Space 的树。
- 源 leaf 永远排除在目标之外。

### Swap Drop Zone

- Drop Zone 尺寸固定为 `320×200pt`，不从目标窗口面积或比例推导。
- Drop Zone 居中放在 Window Interaction Rect 内。
- 宽度和高度分别 clamp 到目标范围，不能整体缩放，也不能通过单一比例同时压缩两个轴。
- 真实窗口和 stand-in 共用同一尺寸来源和同一计算函数。
- Window Interaction Rect 小于某一轴时，该轴取目标范围大小；另一轴仍保持固定值。

### 目标反馈

- 指针进入目标 Window Interaction Rect 时，显示目标 full-frame outer overlay 和内部 Swap Drop Zone。
- 指针仅在目标范围内、但尚未进入 Drop Zone 时，外框和 Drop Zone 都可见，Drop Zone 使用普通填充。
- 指针进入 Drop Zone 后，Drop Zone 使用更明显的 active 填充；外框保持可见。
- 目标外框本身只提供不遮挡内容的边框，不能使用 full-window material、毛玻璃或模糊遮住 Drop Zone 外的窗口内容；Drop Zone 是唯一允许使用半透明提示填充的区域。
- 指针移动到目标范围外或拖动结束时，立即隐藏两种反馈。
- 外框尺寸必须等于 Window Interaction Rect；stand-in 的外框必须等于 proxy rect。
- overlay 必须忽略鼠标事件，不能遮挡应用窗口，也不能参与 WindowServer 目标选择。
- 外框、Drop Zone 圆角、边框、填充和 active alpha 属于 presentation policy，由显式 presentation spec 提供，AppKit 适配层不得重新硬编码视觉常量。

### 提交与恢复

- 仅当手势已 arm、目标存在且 pointer-up 坐标位于当前目标 Drop Zone 内时，才交换两个 leaf 的 window slot。
- 交换必须是 leaf-window swap，不交换容器 subtree，不改变树形，不改变 split ratio，也不改变其它容器槽位。
- 成功交换后只执行一次 interactive layout 落地，不触发即时 settled reconcile，不等待 AX readback。
- 在目标 Window Interaction Rect 内但 Drop Zone 外松手时不得交换。
- 如果真实 source window 已 arm 且没有被换位，mouse-up 必须登记 Manual Reconcile，让已被原生拖动移走的窗口回到原 tiling 槽位。
- stand-in 的未命中拖动不要求 Manual Reconcile，因为真实窗口不需要从新位置收回。
- 内容拖动不会被 arm，因此不得显示目标反馈、交换窗口或仅因鼠标事件本身产生 Dirty Mark。
- 交互写入产生的窗口移动/尺寸回显仍需作为 Interactive Geometry Echo 抑制；无关窗口的几何事实仍可正常置脏。

### 生命周期与闸门

- 真实拖动和 stand-in 拖动继续共享 Drag Gate；只有所有 active producer 都结束后才能重新打开。
- mouse-up、源窗口消失、应用终止或 Space/display 切换导致手势取消时，必须释放对应 producer 的闸门、隐藏反馈并清除 cursor 状态。
- 同一个鼠标手势不得在 mouse-up 后跨轮次继续产生 swap。
- 新拖动开始时必须能够使用干净的状态，不依赖上一次拖动的窗口移动事实。

### 命令与文档契约

- 快捷键 `swap` 和 `swapWindow` 的语义保持不变；本变更只影响鼠标 Drag to Swap。
- 不新增 RPC command 或改变 tree schema。
- `Drag to Swap`、`Swap Candidate`、`Window Interaction Rect`、`Swap Drop Zone` 使用 GLOSSARY 中的定义。
- ADR 中的实现约束以“普通原生拖动、显式 Drop Zone、无修饰键、无 unhide 补救”为准。
- 所有仍把 `Option` 描述为换位条件的 spec、agent flow、performance contract 和 real-machine case 必须同步更新。

## 测试决策

测试只验证用户可观察行为或稳定的 domain contract，不断言私有字段、AppKit 内部实现或 WindowServer 私有调用细节。

### Domain 拖动策略 seam

使用现有纯拖动与目标几何 seam，覆盖：

- `8pt` 边界：`7.9pt` 与恰好 `8.0pt` 都不 arm，严格大于 `8pt` 且满足来源条件后才 arm。
- 真实窗口只有 pointer movement 不 arm；同一源窗口移动事实到达后 arm。
- 不同源窗口、无关窗口和 Spool 自身窗口的移动事实不能 arm。
- stand-in 只靠 pointer movement arm。
- 内容拖动即使跨越多个窗口也不 arm。
- 目标命中使用 Window Interaction Rect，exclude source，并拒绝当前 display 外坐标。
- `320×200pt` Drop Zone 居中、逐轴 clamp，目标过小时不越界。
- 真实窗口与 stand-in 的 Drop Zone 契约相同。

同类先例是现有 drag gesture、target geometry 和 `SharedDragGate` 的纯 domain 单测。

### Daemon 交互 seam

使用现有 fake desktop、fake window writer、diagnostic recorder 和 scheduler 场景，覆盖：

- mouse down 在真实树内窗口上创建真实 source gesture；无树内 source 不创建手势。
- source window 移动事实 arm 当前 gesture，并以 early-return 避免拖动过程中的每个 moved fact 触发 settled reconcile。
- Drop Zone 内 mouse-up 只执行一次 leaf swap 和一次 interactive layout。
- 目标外框范围显示后，Drop Zone 外 mouse-up 不 swap，并对已移动真实窗口登记 Manual Reconcile。
- 内容拖动不 swap、不绘制反馈、不置 Manual Reconcile。
- 成功 swap 后立即可以开始下一次拖动，gate 不残留。
- 源窗口消失取消手势并正确释放真实/stand-in 共享 gate。
- 与 `Moved` 和 `MouseUp` 相邻到达的事件顺序有确定性场景；不得依赖偶然的 callback 顺序。

同类先例是现有 engine-host pointer interaction、interactive echo 和 reconcile gate 场景。

### 真机 platform seam

扩展现有 `RM-INPUT-001` 与 `RM-PERF-002`，不另造平行 probe：

- 用无修饰键真实标题栏拖动交换两个 helper 窗口，并反向交换恢复。
- 在 helper 内容区域执行同样 pointer 位移，但不移动窗口，确认树不变、没有换位 UI、没有 Dirty Reconcile。
- 验证进入目标 Window Interaction Rect 后显示完整目标外框和固定 `320×200pt` Drop Zone；进入 Drop Zone 后 active fill 改变。
- 在目标范围内、Drop Zone 外松手，确认不换位且已移动的 source window 被 reconcile 回原槽位。
- `RM-INPUT-001` 连续拖动同一 split handle 两次，第二次 handle 结果须在 mouse-up 后 `500ms` 内可观察；双向 native drag-to-swap 的树变化须在 mouse-up 后 `300ms` 内可观察。
- `RM-PERF-002` 只验证 split-handle latency；其交互前检查继续要求连续三次 `status` RPC 在 `75ms` 内返回，第二次 same-handle drag 须在 `500ms` 内可观察，不独立重复 drag-to-swap。

### 人工真机验收

更新现有 `RM-DRAG-001`，不再使用旧的 `Cmd+Alt`/`Option` 换位步骤：

- 人类在 macOS 27、Chrome profile 下无修饰拖动一个 Chrome 标签到另一个 Chrome 窗口，确认原生合并成功。
- 人类无修饰拖动 Chrome 窗口标题栏到另一个受管窗口中央 Drop Zone，确认只在 Drop Zone 内松手时交换一次。
- 在目标窗口范围但 Drop Zone 外松手，确认不交换。
- 确认前台应用不会因为普通点击或普通拖动被 Spool 隐藏，daemon 不执行 unhide 补偿，且没有 stuck Drag Gate。

Chrome 标签合并不能被 helper 或 fake 自动证明，因此该结论必须保留为 `human-required` 证据，不能由 agent 自动记 `PASS`。

## 不在范围内

- 修改键盘快捷键的默认修饰键，或把本变更扩展到 `swap`/`swapWindow` 命令语义。
- 重新设计 split handle 的拖动、命中或视觉。
- 把目标和投放范围扩大到整个窗口。
- 消费、延迟或重放原生鼠标事件。
- 跨 Space 拖动、跨显示器拖动或自动切换 Space 后继续同一手势。
- 修改 stand-in 截图、圆角、比例拉伸或四状态选择。
- 为 macOS 的 `Option`-click 隐藏行为增加全局开关或私有 API hook。
- 用 application unhide、重激活或 `AXHidden` 写入掩盖任何系统行为。

## 补充说明

根因已经通过真机对照确认：`Option`-click 非前台窗口会激活目标应用并隐藏此前的前台应用；左右窗口并非行为不同，真正规则是“先前的前台应用被隐藏”。公开 macOS 设置没有关闭该行为的开关，所以保留 `Option` 换位就等于保留一个与 Spool 无关的破坏性副作用。

普通拖动方案的关键产品边界是“被动”：应用继续拥有标题栏移动、内容拖动、文本选择、Chrome 标签转移和窗口合并。Spool 只从 pointer facts 与 window facts 判断是否换位，并只在显式 Drop Zone 内提交。

当前工作区中的探索性实现只能作为参考，不能替代本 spec 的行为、event-order、真机与人工验收。
