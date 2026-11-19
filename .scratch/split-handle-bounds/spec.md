# Spool Split Handle Bounds 规格

> **Status:** `resolved`

## 问题陈述

当前分割把手把整个 `Gap` 矩形作为不可见 overlay 窗口：

1. 鼠标只要进入 Gap 就会变成 resize cursor，即使没有进入药丸条。
2. 药丸条默认透明，只有 hover 才可见，不符合常驻提示的要求。
3. `Gap` 同时承担布局间距和把手热区两个概念，`Gap == 0` 时无法表达仍可操作的把手。
4. 一个 split 的所有相邻边界共用一个以 split ID 为键的窗口，三子及以上时只有最后一个 Gap 的位置生效。
5. 把手窗口使用 `.canJoinAllSpaces`，常驻可见后会在切换 Space 时留下错位窗口。

## 解决方案

把 Gap 与 Split Handle 拆成独立概念：

- **Gap** 只决定相邻容器的布局间距，也是 Focus Backdrop 外扩量的来源；允许为 `0`。
- **Split Handle** 覆盖在相邻兄弟容器的边界上，不参与布局计算。
- **Split Handle Bounds** 是药丸条的可见区域，也是唯一的 hover、cursor 与拖拽命中区域；不存在额外的不可见热区。

## 行为

1. 每个 split 容器使用自己的唯一方向。若有 `n` 个子容器，则为 `n-1` 个相邻边界各维护一枚把手。
2. 把手沿分隔方向厚 `8pt`，沿边界方向长度为 `min(64pt, boundaryLength * 0.5)`，并在边界上居中。
3. 把手中心始终位于相邻窗口边界的 Gap 中点：
   - `Gap >= 8pt` 时完整落在 Gap 内；
   - `Gap < 8pt` 时可覆盖两侧窗口边缘；
   - `Gap == 0` 时以窗口交界线为中心覆盖两侧窗口各 `4pt`。
4. 只要边界存在且仍可调整，把手始终可见：默认约 `60%` 不透明度，hover 为 `100%`，拖拽期间保持 `100%`。
5. 鼠标进入把手边界后立即显示 `resizeLeftRight` 或 `resizeUpDown` 光标；仍需按住鼠标才能拖动。
6. 把手是非激活 `NSPanel`，内容药丸 view 必须接受 first mouse。光标由 view 的 cursor rect 管理，不能只依赖一次性的 `NSCursor.set()`。
7. Pointer down/drag/up 使用事件发生时的 `CGEvent.location`，不得在 daemon 消费事件时补读当前鼠标位置。
8. 拖拽过程只做几何预览：更新容器树比例、Split Handle 和焦点气泡，不写任何被管理窗口。mouse-up 使用 `place_interactive` / `park_interactive` 做交互式落地：目标只能由新树、屏幕范围、上一轮 `LayoutMemory` effect 及其缓存的 `WindowLimits` / live frame 推导，不得读取 live window、size limits、等待 AX readback 或执行 settled retry。必须用缓存约束重新评估 Normal / Centered / SnapshotProxy / IconOnly，保证跨过窗口最小/最大尺寸时替身能立即出现，回到约束内时替身能立即销毁。应用拒绝、clamp、移动或关闭窗口时，由后续无关 AX/system event 或 Manual Reconcile 负责最终收敛。
9. 拖拽方向必须跟手：水平分隔向右拖动增大左子容器比例；垂直分隔向下拖动增大上子容器比例。`CGEvent.location` 已是左上原点、Y 向下的引擎坐标，不得再次翻转垂直位移。
10. Spool 自身 settled 或 interactive 布局写入产生的短时 `WindowMoved` / `WindowResized` 是 **Layout Geometry Echo**，不得再次触发 settled reconcile；无关窗口的几何事实仍必须正常置脏。
11. 每个可见 Space 独立保存并同时显示自己的把手窗口；更新一个 Space 不得隐藏另一个可见 Space 的把手。不可见 Space 的窗口保留复用但隐藏。
12. Space 的树清空或某个边界消失时，立即移除该 Space 对应的把手；已不可见的 Space 在下一次可见时对账。
13. 暂停和退出仍隐藏或销毁全部把手。

## 不在范围内

- 不改变容器布局算法、比例计算或 `minContainerSize` 约束。
- 不增加隐形的大热区、像素级试探或写入后重试。
- 不引入父子把手交点优先级；正常最小容器尺寸下，父子药丸条的命中矩形不会相交。

## 验收

- 单测覆盖把手几何、visual/hit bounds 合一、常驻与 hover alpha、cursor rect / first-mouse、方向光标、三子 split 的多个边界、Space 隔离与复用、空树清理、preview 零窗口写入、mouse-up 单次 interactive write、缓存约束驱动的替身出现/销毁、交互几何回声抑制、事件坐标、水平/垂直跟手方向、多可见 Space 同时显示与拖拽闸门。
- 真机连续两次拖动同一个把手时，第二次必须在 500ms 内反映新的 ratio 变化，不能等待 settled reconcile 或出现无法再次命中的窗口。
- `swift test` 全绿。
- 真机确认 Gap `0` / 非零、水平 / 垂直、多显示器与 Space 切换下没有错位或残留；鼠标移入两扇 Chrome 之间的把手时系统 cursor 变为水平 resize；连续拖动不再堆积主线程工作，mouse-up 后不出现持续转圈。
