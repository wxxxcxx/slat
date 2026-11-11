# 布局过程按「上次写了什么」加「窗口现在在哪」双条件跳过重复写入

`LayoutApplier.apply` 被调用的频率远高于几何真正变化的频率：每次对账节拍（0.3s）、每次拖拽把手、每次切 Space 两次。它原本对树里每个叶子无条件执行副作用 —— `proxy.update`（内部 `setFrame` 加三个 subview 重排）、`proxy.orderFront`、`AXPosition` 写入离屏、注册截图目标。在切 Space 时这会表现成代理窗口集体重绘。

决定让每一趟布局先判断"这个窗口还需不需要再写一遍"，条件是两个，缺一不可：

1. **写的内容没变**：把四态归纳成 `LayoutEffect`（`placeRealWindow(frame)` / `snapshotProxy(proxyRect, offscreenRect, targetAspectRatio, bestCaptureSize)` / `iconProxy(proxyRect, offscreenRect)`），与上次记录的 effect 比较。不比较整个 `WindowTileState`，因为 State 2 携带的 `containerRect` 从不会被写入。
2. **窗口确实还在原地**：记录只是对过去的主张，只有 Accessibility 能回答现在。停放中的窗口**只比较原点**，因为它的尺寸归后台截图 worker 管；在场窗口比较完整 frame，位置容差 1pt（Accessibility 报告的是已取整的 frame，而 `computeLayout` 产出小数，精确比较永远不会命中）。尺寸这一半后来被放宽到 2pt，见下面的「修订一」。

## 修订一：尺寸容差从 1pt 放宽到 2pt（行为对，裁决原先只落在代码里）

条件 2 原文写"在场窗口比较完整 frame，容差 1pt"，`.scratch/layout-core/spec.md` §9.3 也写死 1pt。这条裁决在 `feature/standin-spaces` 的 03 号里被改了一半而**没有回到这里**，按 `docs/agents/domain.md` 的要求明确摆出来，而不是悄悄覆盖。

- **位置容差仍是 1pt**（`LayoutApplier.frameTolerance`），理由不变：Accessibility 报回来的是已取整的 frame，`computeLayout` 产出小数，精确比较永不命中；1pt 既吸收取整，又小到足以让用户或应用真的挪动过的窗口仍算挪动过。
- **尺寸容差改为 2pt**（`LayoutApplier.sizeTolerance`），取值来自 `WindowWriteTolerance.size`——与 `SystemWindowWriter.place` 的写后校验**是同一个常量**，不是两个恰好同值的字面量。理由：两侧用不同阈值时，差值落在两者之间的窗口会得到相反结论——写入侧认为已到位、不再重试，布局侧认为没到位、每 0.3s 重写一次注定被夹住的尺寸。系统把窗口夹到某个离散宽度不是"窗口被挪走了"，那是它对一次合法写入的答复；把它当漂移就得到永不收敛的布局。03 号的 `## Answer` 记录了这次改动的取舍与实测数值。

修订后条件 2 读作：停放中的窗口只比较原点；在场窗口比较完整 frame，位置 1pt、尺寸 2pt。

## 修订二：连续两趟未确认后停手（这是对"只看记录"那条否决的让步）

"考虑过的方案"第一条否决"只看记录"，理由是"用户或应用把窗口挪走后永远拉不回来"。03 号引入的停手规则在**受限形态**下重新采纳了那个方案，所以它是一处让步，不是条件 1 的补充说明：

`lastApplied == effect` 且 `liveWindowIsInPlace` 判否时，`ManagedWindows` 记一次未确认；连到 `unconfirmedRetryLimit`（2）之后，这条 effect 不再被重写，并报一条 `fault`，直到下面任一退出条件成立：

- **effect 变了**（容器几何或四态选择变化，于是记录不再相等）；
- **记录被清掉**（`forget` / `forgetAppliedEffect` / `pruneCaches` / `discardAllProxies` / `hideAllProxies`）；
- 窗口本身**被忘掉**并离开管理集合。

让步的代价写清楚：连续两趟把窗口挪走的用户或应用，从第三趟起不会被自动拉回。为什么仍可接受：两趟之后仍在原位不成立，说明这次写入是系统在拒绝（而不是用户在拖），继续重写只会每 0.3s 刷一条 error 与一次注定失败的跨进程写入；而这种情形下用户本来就在跟引擎拔河——它拉住窗口时，我们放手比继续较劲更像正确的答复。

被否决的替代方案是"只看记录"的完整形态（即完全不看实时 frame），它仍然被否决，原因不变。这里让步的只是"在连续失败之后不再尝试"，而不是"永不看实时几何"。

## 考虑过的方案

- 只看记录（条件 1）：被否决，用户或应用把窗口挪走后永远拉不回来。
- 只看实时 frame：被否决，每趟都读 Accessibility，那是跨进程往返。
- 用一个 `Bool` 表示"状态变了"：被否决，`LayoutEffect` 的 `init(_ state:)` 是穷尽 switch，将来新增一种 state 漏写会编译失败；`Bool` 不会。

## 后果

`ManagedWindows` 必须为每个窗口保存 `lastAppliedEffect`，并在代理销毁、隐藏、窗口遗忘时**同步清理**。漏清会让"暂停后恢复"跳过已经 `orderOut` 的代理，留下空容器。
