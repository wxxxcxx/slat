# 布局过程按「上次写了什么」加「窗口现在在哪」双条件跳过重复写入

`LayoutApplier.apply` 被调用的频率远高于几何真正变化的频率：每次对账节拍（0.3s）、每次拖拽把手、每次切 Space 两次。它原本对树里每个叶子无条件执行副作用 —— `proxy.update`（内部 `setFrame` 加三个 subview 重排）、`proxy.orderFront`、`AXPosition` 写入离屏、注册截图目标。在切 Space 时这会表现成代理窗口集体重绘。

决定让每一趟布局先判断"这个窗口还需不需要再写一遍"，条件是两个，缺一不可：

1. **写的内容没变**：把四态归纳成 `LayoutEffect`（`placeRealWindow(frame)` / `snapshotProxy(proxyRect, offscreenRect, targetAspectRatio, bestCaptureSize)` / (ADR-0025 已移除 `iconProxy`)），与上次记录的 effect 比较。不比较整个 `WindowTileState`，因为 State 2 携带的 `containerRect` 从不会被写入。
2. **窗口确实还在原地**：记录只是对过去的主张，只有 Accessibility 能回答现在。停放中的窗口**只比较原点**，因为它的尺寸归后台截图 worker 管；在场窗口比较完整 frame，位置容差 1pt（Accessibility 报告的是已取整的 frame，而 `computeLayout` 产出小数，精确比较永远不会命中）。尺寸这一半后来被放宽到 2pt，见下面的「修订一」。

## 修订一：尺寸容差从 1pt 放宽到 2pt（行为对，裁决原先只落在代码里）

条件 2 原文写"在场窗口比较完整 frame，容差 1pt"，`.scratch/layout-core/spec.md` §9.3 也写死 1pt。这条裁决在 `feature/standin-spaces` 的 03 号里被改了一半而**没有回到这里**，按 `docs/agents/domain.md` 的要求明确摆出来，而不是悄悄覆盖。

- **位置容差仍是 1pt**（`LayoutApplier.frameTolerance`），理由不变：Accessibility 报回来的是已取整的 frame，`computeLayout` 产出小数，精确比较永不命中；1pt 既吸收取整，又小到足以让用户或应用真的挪动过的窗口仍算挪动过。
- **尺寸容差改为 2pt**（`LayoutApplier.sizeTolerance`），取值来自 `WindowWriteTolerance.size`——与 `SystemWindowWriter.place` 的写后校验**是同一个常量**，不是两个恰好同值的字面量。理由：两侧用不同阈值时，差值落在两者之间的窗口会得到相反结论——写入侧认为已到位、不再重试，布局侧认为没到位、每 0.3s 重写一次注定被夹住的尺寸。系统把窗口夹到某个离散宽度不是"窗口被挪走了"，那是它对一次合法写入的答复；把它当漂移就得到永不收敛的布局。03 号的 `## Answer` 记录了这次改动的取舍与实测数值。

修订后条件 2 读作：停放中的窗口只比较原点；在场窗口比较完整 frame，位置 1pt、尺寸 2pt。

## 修订二（已撤销）：连续两趟未确认后停手

> 2026-11-19：本条停手规则已由“修订五”撤销。以下保留为历史决策记录。

"考虑过的方案"第一条否决"只看记录"，理由是"用户或应用把窗口挪走后永远拉不回来"。03 号引入的停手规则在**受限形态**下重新采纳了那个方案，所以它是一处让步，不是条件 1 的补充说明：

`lastApplied == effect` 且 `liveWindowIsInPlace` 判否时，`ManagedWindows` 记一次未确认；连到 `unconfirmedRetryLimit`（2）之后，这条 effect 不再被重写，并报一条 `fault`，直到下面任一退出条件成立：

- **effect 变了**（容器几何或三态选择变化，于是记录不再相等）；
- **记录被清掉**（`forget` / `forgetAppliedEffect` / `pruneCaches` / `discardAllProxies` / `hideAllProxies`）；
- 窗口本身**被忘掉**并离开管理集合。

让步的代价写清楚：连续两趟把窗口挪走的用户或应用，从第三趟起不会被自动拉回。为什么仍可接受：两趟之后仍在原位不成立，说明这次写入是系统在拒绝（而不是用户在拖），继续重写只会每 0.3s 刷一条 error 与一次注定失败的跨进程写入；而这种情形下用户本来就在跟引擎拔河——它拉住窗口时，我们放手比继续较劲更像正确的答复。

被否决的替代方案是"只看记录"的完整形态（即完全不看实时 frame），它仍然被否决，原因不变。这里让步的只是"在连续失败之后不再尝试"，而不是"永不看实时几何"。

## 修订三（已撤销）：停手那一报从 `fault` 降为 `error`

> 2026-11-19：本条描述的报告级别仍保留，其中“停手”行为已由“修订五”撤销。

修订二把停手写成了"并报一条 `fault`"，依据是 `architecture-reset/spec.md` 给 `fault` 的第二个定义："记录与实时矩形连续两次不符"。06 号把这一报降成 `error`，**修订二的文字不改**，留痕。

**为什么改。** 那条 `fault` 的定义是在"记录与读数不符必然意味着引擎记错了"这个前提下写的。系统夹取让这个前提失效了：真机上窗口 `10506` 的容器是 455 宽，应用永不小于 480——单独写 ask 470/460/455/400/350/320 全部返回 480，3 轮 × 0.6s 无一次收敛；窗口 `74` 要停到 `y=1079`，应用永久夹到 `y=1048`。这两种情形下我们写的值是对的、记录也是那个值，是系统**永久拒绝了这次写入并给了否定答复**。按五档语义，那正是 `error`（"系统拒绝了我们的写入，用户看得见而引擎无能为力"），不是 `fault`（"引擎自己的不变量破了"）。原定义错在把两条不同的因果压进了同一个计数器：一是"我们记错了"，二是"系统不照办"。只有前者是不变量破裂。

**措辞也随之分开。** 原先那句 `window frame unconfirmed on consecutive passes` 对第二种情形是误导——"unconfirmed"读起来像"我们还没确认"，而事实是系统明确回了另一个答案。现在两种情形各一句，都走 `error`：

- **读不到**（`liveFrame == nil`）→ `window frame unreadable on consecutive passes`：系统不让我们看它在哪；
- **读到了却与目标差在容差外** → `window frame not as requested on consecutive passes`：系统不照办这次写入。

**改的只是那一报。** 停手规则本身不动：仍然连续 `unconfirmedRetryLimit`（2）趟之后停手、仍然只报一次、退出条件不变。两种情形仍然共用同一个计数器，因为它们的下一步是同一件事（停手），也会在没有停手时同样永不收敛。

**`fault` 的覆盖没有损失。** 树里握着已关闭的窗口（`window in tree is no longer open`）仍然是 `fault`——那一条才是"记录与实时不符意味着引擎记错了"。`DiagnosticsTests` 里两条测试分别钉住两半：那一条仍是 `fault`，且它不是 `error`。

## 修订四（已撤销）：Manual Reconcile 重置停手状态

> 2026-11-19：停手状态已被移除，因此 Manual Reconcile 不再需要特殊重置。

修订二的“停手”只约束自动定时路径。用户显式执行 Manual Reconcile 时，它必须有机会重新核对并修正每一个受管窗口，否则一个曾被系统夹住、后来条件已经恢复的窗口会永远停在错位状态，而命令仍报告 `ran`。

因此 Manual Reconcile 在通过暂停与两道 Gate 检查、确认会立即执行之后，清空所有窗口的未确认连击；`lastAppliedEffects` 不清。下一趟仍逐窗比较 effect 与实时 frame：已经回到位的窗口继续跳过，不在位的窗口重新写一次，再进入正常的连续确认规则。`queued` 与 `disabled` 请求不执行这一步，因为它们没有真正运行对账。

这条修订不改变自动路径的停手阈值与报错频率，只增加一个显式的用户恢复出口。

## 修订五：移除未确认重试上限

真机发现，窗口曾经被暂时 clamp、随后 constraint 已经恢复时，连续失败计数器会让同一 effect 永久跳过；即使后续 dirty fact 触发了 settled reconcile，错误 frame 仍会保持到 effect 变化或用户执行 Manual Reconcile。把恢复责任留给用户或偶然的 effect 变化，代价高于继续尝试。

因此 `lastApplied == effect` 且实时 frame 不匹配时：

- 当前 pass 报告 `window frame unreadable on consecutive passes` 或 `window frame not as requested on consecutive passes`；
- 同一 pass 不跳过该窗口，而是继续执行完整写入；
- 不保存未确认连击，也不存在自动或手动解封状态；
- 每个后续 settled layout pass 都重新读取实时 frame并再次尝试，直到窗口到位、effect 变化、记录被清或窗口离开管理集合。

这保留了“只看记录”被否决的理由：实时 frame 仍是每次跳过的必要条件。代价是，如果应用永久拒绝同一写入且写入本身持续产生 dirty fact，Spool 可能重复尝试并重复报告；这是为了避免一次临时拒绝造成永久错位而接受的取舍。

## 修订六：settled 对账以目标 frame 与实时事实的 diff 为跳过条件

Window Chain 切片要求每趟 settled 对账先计算目标 frame，再逐窗比较实时事实。因此 settled 路径不再以 `lastApplied == effect` 作为跳过的前置条件：只要窗口已经在目标 frame 的容差内，即使这是本会话第一次布局、或几何是从外部恰好回到目标，都跳过写入。`lastApplied` 仍用于 interactive 布局的投影、几何回声策略和区分“首次目标”/“目标变化”/“同一目标未收敛”的报告原因，但不再是 settled diff 的真相。

这有意修订了本文最初“两个条件缺一不可”的 settled 规则。原否定“只看实时 frame”的依据是旧调度器会高频无差别执行布局；当前 settled reconcile 只在 Dirty Mark 或 Manual Reconcile 时运行，而 split-handle 的 interactive 路径仍只读缓存、不读取实时 frame。把实时 frame 纳入 settled 的唯一写入条件，换来的是 External Move/Resize 的真实收敛和重复对账零写入。

## 修订七：未确认计数只用于诊断，不用于停手

`retryStreak` 保留为诊断字段，用来区分同一目标持续不收敛与目标刚变化；它不会限制重试次数、不会自动解封，也不会改变 Manual Reconcile 行为。窗口到位、目标 effect 改变或窗口离开管理集合时计数器清空。它不是修订二所述的可导致停手的 `unconfirmedRetryLimit` 状态。

## 修订八：无进展的同一对「目标、读回」有界重写，并报一条终态诊断

真机日志里出现了修订七接受、但没有上限的代价：三个窗口在 19.4 s 内写了 163 次并报 163 条 `error`。它们的目标和读回都稳定不变——#74/#98 被系统钳在屏底（目标 `y=1079`，读回 `y=1014/1028`），#182650 被 Terminal 量化到字符网格（`716.8×628.9` → `713×624`）。每次写都产生一条 `AXMoved` 回声，回声按期望 frame 比对为不符，于是置脏，下一趟再写同一个目标：**写本身就是脏标记的来源**。这违反 ADR-0032「重复写入必须有进展或放弃」，也把 `retryStreak` 推到 54 却仍报 `giveUpReason=none`。

现在 settled 与 Maximize 两条读实时 frame 的路径按 **(effect, 读回 frame)** 这一对判断进展：

- 任一变化（目标变了，或应用自己挪动了窗口）→ 新的写，连击从 1 重新开始；「变化」的判据与 `in_place` 一致：停放中的窗口只比原点（尺寸归截图 worker），在场窗口按布局容差（原点 1pt、尺寸 2pt）比整份 frame。差在容差内的抖动是同一个答复，不是进展——否则应用把自己的 frame 量化到网格（Terminal 的 `716.8×628.9` → `713×624`）就会每趟清零连击，上限永远到不了；
- 两者都不变且已连续读到 `CLAMPED_RETRY_LIMIT`（4）次 → 停止重写该窗口，报**一条** `window frame stays clamped after repeated writes`（`giveUpReason=application-clamped`、`retryDecision=stop`、`retryStreak` 饱和在 4），此后每趟静默跳过；
- 读不到（`liveFrame == nil`）**永不**进入这个上限：读取失败是事实缺失，不是「没有变化」（ADR-0032 约束 3），仍按修订七每趟重试。

解除停手有四个入口，都是更新的事实或显式用户动作：目标 effect 变化、读回 frame 变化、窗口被 `forget`/整份 memory 清空、以及 **Manual Reconcile**（`LayoutMemory::rearm_clamped_windows`，恢复修订四要求的显式出口）。Manual Reconcile 被 Gate 挡住而进入 `queued` 时同样 re-arm：它交给下一个 Engine Loop 的那一趟仍然是用户显式发起的，届时该窗口若已不在停手状态就没有第二次机会。

**代价写清楚。** 修订五担心的情形——约束已经恢复、但窗口仍停在旧的被夹 frame，读回不会自己变化——在本修订下不会被自动发现，要等目标变化或用户执行 Manual Reconcile。修订五当时的反驳是「把恢复责任留给用户或偶然的 effect 变化，代价高于继续尝试」；本修订接受这个代价，因为继续尝试的代价已经被实测为每次写都制造一次脏标记、每 0.1 s 一条 error 的自持风暴。窗口逐趟变化（例如应用还在开窗动画中）不属于停手范围：读回每趟都在变，连击每趟清零。

## 考虑过的方案

- 只看记录（条件 1）：被否决，用户或应用把窗口挪走后永远拉不回来。
- 只看实时 frame：被否决，每趟都读 Accessibility，那是跨进程往返。
- 用一个 `Bool` 表示"状态变了"：被否决，`LayoutEffect` 的 `init(_ state:)` 是穷尽 switch，将来新增一种 state 漏写会编译失败；`Bool` 不会。

## 后果

`ManagedWindows` 必须为每个窗口保存 `lastAppliedEffect`，并在代理销毁、隐藏、窗口遗忘时**同步清理**。漏清会让"暂停后恢复"跳过已经 `orderOut` 的代理，留下空容器。
