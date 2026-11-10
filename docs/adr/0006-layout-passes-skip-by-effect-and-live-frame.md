# 布局过程按「上次写了什么」加「窗口现在在哪」双条件跳过重复写入

`LayoutApplier.apply` 被调用的频率远高于几何真正变化的频率：每次对账节拍（0.3s）、每次拖拽把手、每次切 Space 两次。它原本对树里每个叶子无条件执行副作用 —— `proxy.update`（内部 `setFrame` 加三个 subview 重排）、`proxy.orderFront`、`AXPosition` 写入离屏、注册截图目标。在切 Space 时这会表现成代理窗口集体重绘。

决定让每一趟布局先判断"这个窗口还需不需要再写一遍"，条件是两个，缺一不可：

1. **写的内容没变**：把四态归纳成 `LayoutEffect`（`placeRealWindow(frame)` / `snapshotProxy(proxyRect, offscreenRect, targetAspectRatio, bestCaptureSize)` / `iconProxy(proxyRect, offscreenRect)`），与上次记录的 effect 比较。不比较整个 `WindowTileState`，因为 State 2 携带的 `containerRect` 从不会被写入。
2. **窗口确实还在原地**：记录只是对过去的主张，只有 Accessibility 能回答现在。停放中的窗口**只比较原点**，因为它的尺寸归后台截图 worker 管；在场窗口比较完整 frame，容差 1pt（Accessibility 报告的是已取整的 frame，而 `computeLayout` 产出小数，精确比较永远不会命中）。

## 考虑过的方案

- 只看记录（条件 1）：被否决，用户或应用把窗口挪走后永远拉不回来。
- 只看实时 frame：被否决，每趟都读 Accessibility，那是跨进程往返。
- 用一个 `Bool` 表示"状态变了"：被否决，`LayoutEffect` 的 `init(_ state:)` 是穷尽 switch，将来新增一种 state 漏写会编译失败；`Bool` 不会。

## 后果

`ManagedWindows` 必须为每个窗口保存 `lastAppliedEffect`，并在代理销毁、隐藏、窗口遗忘时**同步清理**。漏清会让"暂停后恢复"跳过已经 `orderOut` 的代理，留下空容器。
