# Slot Drag replaces native drag/drop

> Status: Accepted. 2026-11-22. Supersedes ADR-0015 and the native-drag input model proposed by ADR-0018.

ADR-0017 把平铺布局真值收敛为 Window Chain 与 Slot Profile：Slot 是稳定位置，窗口只是槽位中的内容，交换只改变内容顺序而不改变槽位比例或槽位几何。ADR-0019 又把面向槽位的迁移操作限定在平铺域；Floating Container 没有 Slot，跨显示器只走原生窗口拖动或 Floating Move。两者合起来意味着 ADR-0015 那种“观察普通原生拖动，再以窗口矩形为 Drop Zone”的方案既选错了输入，也选错了目标：普通拖动属于应用和 macOS，而 Spool 真正能交换的是两个 Slot 中的内容。

因此决定用 **Slot Drag** 取代 ADR-0015 的原生拖动/Drop Zone 方案：

- 用户从 Spool 自有的 **Slot Drag Handle** 开始拖动；普通标题栏拖动、内容拖动、文本选择和浏览器标签拖动永远不会 arm 该交互。
- 指针落到另一个平铺 Slot 后松手，只交换源 Slot 与目标 Slot 中的内容；其他链项顺序不变。
- Slot Profile、Slot 边界与所有布局槽位几何保持不变。可见变化是两个窗口内容互换位置，而不是重新切分布局。
- 松手在源 Slot、无目标、Floating Layer 或其他 Known Space 时取消；取消不修改链、不写窗口、不产生 Dirty Mark。
- Spool 不消费、不改写、不重放原生鼠标事件，也不启动 `NSDraggingSession`。原生拖动继续保持应用与 macOS 的所有权。

首期只支持当前 Known Space 内平铺 Slot 之间的内容交换。跨 Space、跨显示器、Floating 与 Tiling 互拖以及插入式移动不在该决策内。

## 考虑过的方案

- **继续观察原生窗口拖动并识别 Drop Zone**：否决。输入属于应用，关闭方式、内容拖动和窗口移动难以可靠区分；失败时还会干扰应用自己的拖动语义。
- **拖到目标槽位后插入并顺移其他内容**：否决。它改变多个链项位置，用户要求的是两个槽位的内容换位。
- **把整个目标窗口当作投放区**：否决。目标应是 Slot，命中范围与视觉提示都应围绕槽位，而不是围绕某个应用窗口。
- **允许拖入 Floating Layer 或跨 Space**：首期否决。Floating Container 没有 Slot，跨 Space 还涉及 membership 与恢复；先把同一布局内的槽位交换做深。

## 后果

- ADR-0015 的 Swap Candidate、固定 Drop Zone、原生窗口移动 arm 条件与目标窗口外框不再是当前产品契约。
- ADR-0018 的“原生拖动到槽位”只保留语义方向；其原生输入部分由本 ADR 取代。
- `Native Window Drag` 与 `Slot Drag` 是两条互不相交的路径；前者继续由应用和 macOS 拥有，后者只从 Spool 自有控件开始。
- presentation、pointer interaction、窗口写入与真实机器回归必须按这个新边界重新实现；不得恢复旧 Drop Zone 或长期保留两套输入。
