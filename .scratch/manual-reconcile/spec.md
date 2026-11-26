# Manual Reconcile、窗口层序与拖动手势规格（07/08 返工）

> **历史文档（superseded，2026-11-19）：** 本文中的 `ModifierDragSwap`、按下时 `cmd+alt` 资格与整窗口命中语义仅记录旧实现。当前 Drag to Swap 不要求修饰键，使用普通无修饰拖动、同源窗口移动事实和固定中央 Drop Zone；见 [ADR 0015](../../docs/adr/0015-native-window-drag-swap-uses-an-explicit-drop-zone.md)。


> **Status:** `resolved`
> **来源：** 对 `standin-spaces` 分支 07、08 两张已关闭 ticket 的代码评审，以及评审后由维护者逐题确认的裁决。

## 问题陈述

事件驱动对账减少空转之后，用户还缺一条可靠的恢复路径：

1. **事件漏报会永久漏掉。** 当前定时器只在已有 `Dirty Mark` 时执行；事件没到就不会置脏，所以“每 0.3 秒兜底”并不存在。窗口被外力挪走、应用退出或显示器变化若没有产生事件，Spool 不会自行恢复。
2. **唯一现成的手工入口会破坏布局。** 用户只能执行 `spool retile`，但 `Retile` 会按窗口栈重建 `Container Tree`。用户想修的是漏掉的系统事实，不是让已经调好的排列散掉。
3. **窗口层序读法绕过了系统事实接口。** `cmd+alt` 拖动真实窗口时，协调器直接调用 CoreGraphics 读取层序。这条路径不经过 `Desktop Reading`，因此不能由 `FakeDesktop` 提供事实，也违反了 ADR-0008 对读写入口的约束。
4. **拖动期间的置脏与闸门行为没有被协调器层测试钉住。** `ModifierDragSwap` 自己的测试能证明它不换位，但引擎是否只在正确时机刷新、松手后是否还能被普通对账恢复、窗口消失时是否会释放闸门，缺少端到端断言。
5. **用户仍能看到两套刷新语义。** CLI、RPC、默认 `KeyBinding`、菜单和文档都把 `retile` 暴露成刷新入口；同一件事有两个名字，而其中一个会打散布局。

## 解决方案

把用户手工恢复系统事实的入口统一成一次 **Manual Reconcile**：

- 新增 `spool reconcile` 和默认 `⌥⌘R`。它们请求一趟完整 `Reconcile / Sync Tick`，保留现有 `Container Tree`、槽位与比例。
- 删除面向用户的 `Retile` 命令、RPC、`KeyBinding` action、默认绑定、菜单项和当前文档入口。启动与重新启用仍由内部 `retileAll()` 建树。
- Manual Reconcile 不绕过 `Gate`：可行时立即执行；`Gate` 关闭时保留 `Dirty Mark` 并返回 `queued`；平铺暂停时返回 `disabled`，不执行也不新增脏标记。（2026-11-24 扩展：成员事实不可读时在同一请求内有界重读，仍不可读则返回 `retrying` 并置入重试标记，见 `.scratch/layout-core/issues/02-manual-reconcile-retries-unreadable-membership.md`。）
- 不增加自动低频对账。系统事件仍是 best effort；漏报由用户显式触发 Manual Reconcile。
- 把窗口层序加入 `Desktop Reading`。生产实现仍使用 WindowServer，但引擎只经注入的读数 port 获取事实；测试由 `FakeDesktop` 预设层序。
- 拖动期间不纠正、不换位、不因为“发生了一个手势”额外置脏；拖动产生的真实窗口事实仍走正常置脏路径，但被 `dragging` 闸门挡住，松手后由下一趟对账处理。

## 用户故事

1. 作为一个 Spool 用户，我想在窗口被外力挪走后执行一次 `spool reconcile`，以便把它拉回原有容器而不用重新排布整个桌面。
2. 作为一个键盘用户，我想按默认的 `⌥⌘R` 触发同一趟 Manual Reconcile，以便不离开当前应用就能恢复布局。
3. 作为一个 Spool 用户，我想让 Manual Reconcile 执行与定时对账完全相同的步骤，以便不需要理解“刷新”和“对账”是两套行为。
4. 作为一个精心调整过比例的 Spool 用户，我想让 Manual Reconcile 保留现有 `Container Tree` 的槽位和比例，以便刷新不会破坏已有布局。
5. 作为一个窗口刚被应用自己移动过的用户，我想让 Manual Reconcile 只修正成员、焦点和几何，以便原有排列继续可预测。
6. 作为一个遇到事件漏报的用户，我想显式请求一趟完整对账，以便系统事件 best effort 的缺口有明确恢复手段。
7. 作为一个不希望 Spool 后台空转的用户，我想让 Spool 继续只在有系统事件时置脏，以便 Manual Reconcile 不会退化成周期性轮询。
8. 作为一个正在执行浮动窗口几何命令的用户，我想让 Manual Reconcile 在 `settling` 闸门关闭时不插入写入，以便一次几何操作不被中途打断。
9. 作为一个正在拖动窗口的用户，我想让 Manual Reconcile 在 `dragging` 闸门关闭时不执行，以便正在拖动的窗口不会被突然拉回。
10. 作为一个在闸门关闭时请求 Manual Reconcile 的用户，我想收到 `queued`，以便知道请求已被接受但还没有执行。
11. 作为一个在闸门关闭时请求 Manual Reconcile 的用户，我想让脏标记保留到闸门打开，以便这次请求不会因为暂时不能执行而丢失。
12. 作为一个连续触发多次请求的用户，我想让闸门关闭期间的多次请求合并成一个脏标记，以便闸门打开后只执行一趟对账。
13. 作为一个在闸门打开后等待恢复的用户，我想让下一趟 0.3 秒定时检查执行那趟欠下的对账，以便 `queued` 最终落地。
14. 作为一个暂停了平铺的用户，我想让 Manual Reconcile 返回 `disabled`，以便我明确知道 Spool 当前不会移动窗口。
15. 作为一个暂停了平铺的用户，我想让 Manual Reconcile 不执行任何布局写入，以便停用语义仍然严格。
16. 作为一个暂停了平铺的用户，我想让 Manual Reconcile 不新增脏标记，以便之后重新启用不会误以为出现了一次待处理的外部变化。
17. 作为一个重新启用平铺的用户，我想让 Spool 内部调用 `retileAll()` 建立初始树，以便启用行为保持现状。
18. 作为一个命令行用户，我想让 `spool reconcile` 在请求成功时返回成功退出码，并显示 `ran`、`queued`、`disabled` 或成员事实不可读时的 `retrying`，以便脚本和人都能区分执行结果。
19. 作为一个命令行用户，我想让 `queued` 和 `disabled` 作为有效结果而不是传输失败，以便重试逻辑不会把正常的闸门状态当成错误。
20. 作为一个热键用户，我想让 `reconcile` 使用和 CLI 相同的调度判据，以便两个入口不会产生不同结果。
21. 作为一个升级 Spool 的用户，我想让 `cmd+alt+r` 继续存在但改绑到 `reconcile`，以便熟悉的快捷键仍然能手工恢复。
22. 作为一个使用 Lua 配置的用户，我想让 `action = "reconcile"` 成为唯一的手工刷新 action，以便配置词汇与领域模型一致。
23. 作为一个仍配置 `action = "retile"` 的用户，我想让配置加载按既有的 all-or-nothing 规则失败并整份回退，以便旧的破坏性语义不会被静默保留。
24. 作为一个命令行用户，我想让 `retile` 不再作为 RPC method 存在，以便发送旧命令时得到明确的 unknown method，而不是执行另一种语义。
25. 作为一个菜单栏用户，我想让原来的 `Retile Desktop` 菜单项变成 `Reconcile` 并发送 `reconcile`，以便菜单不会继续提供破坏布局的操作。
26. 作为一个阅读当前文档的用户，我想让 README 和示例配置只介绍 `spool reconcile` / `⌥⌘R`，以便不会学到已经删除的入口。
27. 作为一个阅读历史 ticket 的维护者，我想让旧记录继续保留 `retile` 字样作为历史证据，以便文档清理不会抹掉过去发生过的事实。
28. 作为一个按住 `cmd+alt` 拖动真实窗口的用户，我想让 Spool 在按住期间不换位，以便仅在松手时才发生交换。
29. 作为一个拖动窗口去触发应用自身合并逻辑的用户，我想让 Spool 在按住期间不纠正窗口位置，以便 Chrome 等应用可以完成拖放合并。
30. 作为一个拖动窗口的用户，我想让 `dragging` 闸门在按下时关闭并在松手、取消或窗口消失时打开，以便对账既不会打断拖动，也不会被永久挡住。
31. 作为一个普通拖动窗口的用户，我想让“手势开始”本身不额外置脏，以便 Spool 不替应用决定一次没有发生布局变化的对账。
32. 作为一个拖动真实窗口的用户，我想让系统报告的移动、尺寸变化或消失事实继续正常置脏，以便松手后的正常对账仍能处理真实变化。
33. 作为一个按下 `cmd+alt` 并成功落在另一个容器上的用户，我想让换树本身明确请求一次对账，以便新槽位会真正写回窗口。
34. 作为一个拖动却没有命中容器的用户，我想让树保持不变，并由松手前已经到达的窗口事实触发下一次对账，以便窗口最终回到自己的容器。
35. 作为一个拖动时恰好有窗口消失的用户，我想让闸门立即释放，以便后续所有 Manual Reconcile 和定时对账都不会被锁死。
36. 作为一个只在拖动开始时按下修饰键的用户，我想让中途再按 `cmd+alt` 不改变手势含义，以便临时改主意不会造成意外换位。
37. 作为一个拖动真实窗口的用户，我想让 Spool 从窗口层序里选择光标下最靠前、且属于当前 `Container Tree` 的窗口，以便覆盖层、普通浮动窗口和无关窗口不会让拖动选错对象。
38. 作为一个拖动 Spool 替身窗口的用户，我想让原有替身拖动仍有自己的闸门路径，以便这次真实窗口拖动改造不会混入替身语义。
39. 作为一个维护系统边界的开发者，我想让窗口层序只通过 `Desktop Reading` 提供给引擎，以便 ADR-0008 的只读事实入口没有例外。
40. 作为一个给协调器写测试的开发者，我想让 `FakeDesktop` 能预设窗口层序，以便最上层纳管窗口的选择不依赖真实 WindowServer。
41. 作为一个维护 CoreGraphics 解析代码的开发者，我想让 `kCGWindowBounds` 到 `Rect` 的转换只有一份，以便枚举和层序读取不会逐渐产生不同结果。
42. 作为一个负责 daemon 入口的维护者，我想把 `NSApplication` `.accessory` 入口改动作为 08 的先决条件单独记录，以便超出原票面的必要改动有明确归属。
43. 作为一个处理 10 号遗留的维护者，我想把 `(1919, 819)` 标成不影响交付的历史残留，以便它不再阻塞本轮窗口恢复工作。
44. 作为一个评审者，我想让测试在协调器公开命令 seam 上验证结果，以便测试不依赖私有脏标记或手势实现细节。
45. 作为一个维护测试基线的开发者，我想让这次返工后的测试声明数不低于 394，以便删除旧入口不会悄悄降低覆盖。

## 实现决策

### Manual Reconcile 的领域语义

- `Manual Reconcile` 是用户请求的一趟完整 `Reconcile / Sync Tick`。它执行成员对账、浮动焦点修复、布局应用和焦点复查，不调用 `retileAll()`，不按窗口栈重建树。
- 成员变化仍可能增删叶容器，但已有槽位、嵌套形状和比例不能仅因为 Manual Reconcile 而被重新打散。
- “完整对账”包括 `SyncTick` 现有的步骤顺序；Manual Reconcile 不另造缩减版步骤表。
- 不增加自动低频对账。定时器仍然只查 `Dirty Mark`，事件漏报的恢复责任交给用户显式请求。
- Manual Reconcile 的即时性只表示“闸门全开时立刻执行”，不表示每次热键或 CLI 请求都绕过调度器直接调用布局。

### 调度器与结果契约

在协调器的公开命令面上新增一次请求并同步返回结果：

- `ran`：两扇 `Gate` 都开，请求的执行在返回前已经运行一趟完整对账。
- `queued`：至少一扇 `Gate` 关闭；请求不执行，`Dirty Mark` 必须保留，返回后由下一趟定时检查处理。
- `disabled`：平铺处于暂停状态；请求不执行，也不新增 `Dirty Mark`。
- `retrying`（2026-11-24 扩展）：请求已执行，但成员事实在有界重读后仍不可读；请求不新增 `completedReconciles`，而是置 `ReconcileFactsUnreadable` 脏标记，由下一趟 `Engine Loop` 经快照闸门重试。

`LayoutScheduler` 仍是“什么时候跑”的唯一决定者。Manual Reconcile 只能向它提交请求；协调器不复制闸门判断。闸门全开时请求即使当前不脏也必须执行一次；闸门关闭时重复请求与一次请求等价。

调度器还必须保持现有“执行期间新事件不能丢”的规则：一次 Manual Reconcile 开始后到达的窗口事实会在执行结束后留下新的 `Dirty Mark`，由后续节拍处理，不在当前请求里递归执行。

### CLI、RPC、热键与配置

- 新增 CLI 命令 `spool reconcile`。
- 新增 RPC method `reconcile`；成功响应使用 `status = "ran" | "queued" | "disabled" | "retrying"`。
- 删除 RPC method `retile`。旧客户端发送 `retile` 时走 unknown method，不做兼容别名。
- 删除 `HotkeyAction.retile`，新增 `HotkeyAction.reconcile`；默认 chord 仍是 `cmd+alt+r`。
- 默认 Lua 配置把 `cmd+alt+r` 绑定到 `reconcile`。
- 菜单栏的 `Retile Desktop` 入口改为 Manual Reconcile，并发送 `reconcile`。
- 当前 README、示例配置和当前用户文档不再把 `retile` 描述成刷新入口。历史 spec、ticket 与 Answer 中的旧字样保留，避免改写历史。
- `retileAll()` 不再属于公开用户命令面；它只作为启动、重新启用和内部建树使用。
- 旧配置中的 `action = "retile"` 按现有 all-or-nothing fallback 处理：整份配置非法并回退到 bundled default，不提供静默迁移或兼容 action。

### 服务端闸门路由

Manual Reconcile 必须有机会让协调器返回 `queued`。服务端现有的“浮动几何结算中拒绝大多数请求”预检查不能把 `reconcile` 变成 `busy` 或通用失败；它应让请求进入调度判定。若请求实际到达时闸门仍关闭，响应是无错误的 `queued`。

`disabled` 与 `retrying` 同样是协议层成功响应，不是 RPC failure。CLI 对这些结果都使用成功退出码；它只把传输失败、unknown method 或协议损坏视为失败。

### 窗口层序读取

`Desktop Reading` 增加一条只读能力：给定引擎坐标中的点，返回该点下窗口 ID 的从前到后顺序。

- 生产实现由 `SystemDesktop` 负责；WindowServer 的 `.optionAll` 层序读取留在系统能力层。
- 引擎不得直接调用 `CGWindowListCopyWindowInfo`，也不得从协调器回调里绕过 `DesktopReading`。
- 选择被拖窗口的规则由协调器负责：按返回顺序取第一个属于当前 `Container Tree` 的窗口。Spool 自己的覆盖层、替身和其他非树窗口由成员筛选自然排除。
- `FakeDesktop` 提供可设置的窗口层序事实，测试不启动真实 WindowServer。
- `kCGWindowBounds` 的字典到 `Rect` 转换合并为 `SpoolOS` 内的一处实现，供现有窗口枚举与新的层序读取共同使用。

### 拖动与置脏

- `mouseDown` 关闭 `dragging` 闸门；`mouseUp`、取消或正在拖动的窗口消失时释放闸门。真实窗口拖动与替身拖动继续共用同一个 `Gate`。
- 不再对每个 `UserGesture` 无差别置脏。手势处理必须按自己的真实语义决定是否需要额外请求：
  - 应用激活、Space 切换等确实改变对账输入的路径保留各自的置脏理由。
  - 单纯开始一次拖动不置脏，也不执行布局。
  - 未武装的真实窗口拖动不由 `ModifierDragSwap` 额外置脏；它产生的真实窗口事实仍经 `WindowFactChange` 正常置脏。
  - 武装并发生了换树的松手必须置脏一次，因为布局需要把新槽位写回窗口。
- 拖动期间到达的窗口事实可以置脏，但闸门保证不执行；这不算“额外置脏”。闸门打开后，下一趟定时检查执行积欠的对账。
- 只认 `leftMouseDown` 那一刻的修饰键。拖动中途按下的修饰键不能把未武装手势变成换位。
- 拖动期间不换位。交换只在松手命中另一个容器时发生，并保持窗口对窗口、比例留在槽位的既有语义。
- 协调器层测试是这条规则的主要证据；`ModifierDragSwap` 的既有测试继续覆盖手势自身状态机和命中判定。

### 入口先决条件

daemon 必须以 `NSApplication.shared.run()` 运行并采用 `.accessory` 激活策略，全局与本地 `NSEvent` 监视器才会投递鼠标按下、松开事件。当前分支已经保留这处修复，但它不属于原 08 ticket 的字面范围。后续拆票时单独列为先决条件，08 的返工 ticket 明示依赖它；不要把这几行回退，也不要在 08 里重新解释为手势实现的一部分。

## 测试决策

唯一新增的主测试 seam 是 `TilingCoordinator` 的 Manual Reconcile 请求面。测试通过现有可注入的 `DesktopReading`、`WindowWriting`、`WindowObserving` 和可手动拨动的 `LayoutScheduler` 驱动完整协调器，断言用户能观察到的结果：返回状态、窗口写入、闸门释放、树是否被重建，以及脏请求是否在后续节拍落地。

这是已有装配 seam 上的一次命令扩展，不新建一套测试专用协调器，也不把私有 `isDirty` 暴露成公开 API。`LayoutScheduler` 的状态转移继续在现有调度器测试中逐项验证；协调器测试负责证明它确实接入了完整对账，而不是只计数一个闭包。

好测试只断言外部行为：

- Manual Reconcile 后窗口的实际几何、成员、焦点和树形状。
- 返回的是 `ran`、`queued` 还是 `disabled`。
- 闸门关闭时没有窗口写入；闸门打开并且节拍运行后只有一次对账。
- 真实窗口层序由假读数提供，最终选中的是被拖窗口，而不是测试知道某个私有调用。
- 拖动期间没有位置纠正或换位；窗口事实到达后松手能够恢复正常对账。
- 窗口消失会释放闸门，后续请求仍能执行。

### 协调器与调度器测试

1. 启用且两扇闸门全开时，`requestReconcile()` 立即返回 `ran`，成员对账与布局写入在返回前发生。
2. 手工把一扇受管窗口移出容器后执行 Manual Reconcile，窗口回到原几何，同时根节点、叶节点身份和比例保持。
3. `settling` 闸门关闭时返回 `queued`，没有写入；打开闸门后拨动一次假时钟，只执行一趟。
4. `dragging` 闸门关闭时返回 `queued`，没有写入；打开闸门后拨动一次假时钟，只执行一趟。
5. 两扇闸门同时关闭时返回 `queued`；先打开其中一扇仍不执行，两扇都打开后的下一趟只执行一次。
6. 连续三次 Manual Reconcile 都遇到关闭闸门，打开后仍只执行一趟，证明 `Dirty Mark` 幂等。
7. 平铺暂停时返回 `disabled`，没有读写，也没有留下会在重新启用后执行的欠账。
8. 闸门全开且当前没有脏标记时，Manual Reconcile 仍然执行一次，证明它不是 `flushIfNeeded()` 的伪装调用。
9. 对账执行期间再置脏一次，执行结束后仍有下一趟待处理请求，证明 Manual Reconcile 没有吞掉执行中到达的事实。
10. 窗口外部移动后，先到达一条 `WindowFactChange` 再执行 Manual Reconcile，最终只产生完成该修正所需的写入，不重复刷新。

### 拖动、层序与手势测试

1. `FakeDesktop` 预设“最上层是浮动或非树窗口，第二层是树内窗口”，`cmd+alt` 按下后选择第二层窗口。
2. `FakeDesktop` 预设 Spool 自己的层序项与多个普通窗口，成员筛选保证只选当前树里的窗口。
3. 按下不带 `cmd+alt` 的拖动只关闭闸门，不换位、不从该手势额外置脏。
4. 按下带 `cmd+alt` 的拖动不立即换位；移动到另一个容器上方时树保持不变。
5. 武装拖动松手命中另一容器时发生一次交换，并明确留下一次待处理对账；闸门打开后的下一趟把两个窗口写到互换后的槽位。
6. 武装拖动松手未命中时树不变；若拖动期间已有窗口移动事实，松手后的下一趟把窗口拉回原槽位。
7. 拖动期间窗口移动事实置脏但闸门关闭，等待期间没有任何布局写入。
8. 正在拖动的窗口消失时立刻释放闸门；后续 Manual Reconcile 返回 `ran`，不会永久卡在 `queued`。
9. 拖动中途才按 `cmd+alt` 仍不换位，证明修饰键只取按下时刻。
10. 替身拖动与真实窗口拖动不会互相提前打开共用的 `dragging` 闸门。

### 契约与配置测试

1. `RPCMethod` 只包含 `reconcile`，不再包含 `retile`。
2. `HotkeyAction` 的 raw value 为 `reconcile`，旧的 `retile` 无法解码。
3. bundled default 中 `cmd+alt+r` 解析为 `reconcile`。
4. `KeyBindingTable` 把 `cmd+alt+r` 匹配到 `GlobalHotkeyManager.Action.reconcile`。
5. CLI 的结果解析覆盖 `ran`、`queued`、`disabled`，三者都不被当成失败。
6. 当前 README 和示例配置不再把 `retile` 当作用户刷新命令；历史文档不受这条检查约束。
7. `kCGWindowBounds` 的解析测试同时覆盖窗口枚举与层序读取，证明两条路径使用同一个转换结果。

### 验证顺序与基线

- 本轮自动化基线是 `394 tests / 43 suites / 0 failures`。
- 删除或改写 `retile` 相关测试时必须新增等价覆盖，任何提交都不得让测试声明数低于 394；不得用 `--no-verify` 绕过 pre-commit。

> **2026-11-13 修订（supersedes）：** 上述“不得低于 394”规则保留为本轮历史记录。当前提交门禁已由 [test-surface-deepening ticket 01](../test-surface-deepening/issues/01-replace-test-count-gate.md) 替换：测试声明允许有替代地下降，但同一提交必须更新 `.scratch/test-surface-deepening/spec.md` 迁移账本并记录旧测试、替代接口测试、删除理由与覆盖是否保留；未更新账本会被钩子拒绝。`swift test` 仍须全绿，禁止使用 `--no-verify`。
- 每张实现 ticket 开工前和提交前各运行一次 `swift test`。不要用 `swift build -c release` 代替测试。
- 真机手工验收覆盖自动化无法证明的系统边界：
  - 运行 daemon 后执行 `spool reconcile`，确认窗口几何被修正、排列未被打散。
  - 按 `⌥⌘R`，确认与 CLI 使用同一路径。
  - 按住 `cmd+alt` 拖动真实窗口到另一容器并松手，确认只在松手后换位。
  - 不按修饰键拖动 Chrome 窗口/标签，确认拖动期间 Spool 不打断应用自身的合并。
  - 在真实窗口层序中制造一个覆盖窗口位于目标窗口上方，确认选中的是层序靠下的树内窗口。

## 不在范围内

- 自动低频对账、周期性全量窗口枚举或任何新的自动漏报恢复机制。
- 修复 AX 通知、Workspace 通知或显示器通知本身的漏报。
- 改变 0.3 秒定时间隔。
- 改变 `Reconcile / Sync Tick` 的步骤顺序或 `LayoutApplier` 的写入策略。
- 为 `retile` CLI、RPC 或 Lua action 提供兼容别名或自动迁移。
- 为真实窗口拖动增加新的视觉反馈、目标高亮或容器预览。
- 跨 Space 或跨显示器的窗口迁移。
- 重新实现或回退 `NSApplication` `.accessory` 入口修复；它只作为先决条件被引用。
- 继续追查 10 号 ticket 中 `(1919, 819)` 的历史来源。

## 补充说明

- `docs/adr/0010-missed-window-events-use-manual-reconcile.md` 记录了“事件 best effort、手动恢复、删除用户侧 retile”的裁决；本 spec 是它的实施规格。
- `GLOSSARY.md` 已把 `Retile`、`Manual Reconcile`、`Reconcile / Sync Tick`、`Layout Scheduler`、`Dirty Mark`、`Gate` 与 `Desktop Reading` 的边界写清。实现和测试命名必须沿用这些词。
- `queued` 不是失败，也不是“稍后自动再试一次”的独立任务；它只表示那个幂等的 `Dirty Mark` 已经保留，下一趟正常定时检查会处理。
- `(1919, 819)` 是 10 号 ticket 的历史测量残影，当前无法回放且不影响窗口恢复语义。把它记录为非阻塞残留即可，不纳入本 spec 的交付条件。
