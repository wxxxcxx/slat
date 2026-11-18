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
2. 把手沿分隔方向厚 `4pt`，沿边界方向长度为 `min(48pt, boundaryLength * 0.4)`，并在边界上居中。
3. 把手中心始终位于相邻窗口边界的 Gap 中点：
   - `Gap >= 4pt` 时完整落在 Gap 内；
   - `Gap < 4pt` 时可覆盖两侧窗口边缘；
   - `Gap == 0` 时以窗口交界线为中心覆盖两侧窗口各 `2pt`。
4. 只要边界存在且仍可调整，把手始终可见：默认约 `45%` 不透明度，hover 为 `100%`，拖拽期间保持 `100%`。
5. 鼠标进入把手边界后立即显示 `resizeLeftRight` 或 `resizeUpDown` 光标；仍需按住鼠标才能拖动。
6. 光标由把手 view 的 cursor rect 管理，不能只依赖一次性的 `NSCursor.set()`。非激活 daemon 的第一次点击也必须直接进入拖拽。
7. 拖拽过程只做几何预览：更新容器树比例、Split Handle 和焦点气泡，不写任何被管理窗口。mouse-up 时才对该 Space 执行一次交互式布局；只有真实窗口之间的连续比例落地可使用快速写入。任何跨越 proxy 边界的写入都必须走 settled path：normal → proxy 用普通 `park`，proxy → normal/centered 用普通 `place`，由 `AXEnhancedUserInterface` 保证无动画。最终写入产生的 move/resize 回声会被过滤；静默期随回声延长，但硬上限为 mouse-up 后 3 秒，不能把它们变成一次完整读回对账和转圈。
8. 每个 Space 独立保存自己的把手窗口。只更新当前可见 Space 的把手并显示它们；不可见 Space 的窗口保留复用但隐藏。
9. Space 的树清空或某个边界消失时，立即移除该 Space 对应的把手；已不可见的 Space 在下一次可见时对账。
10. 暂停和退出仍隐藏或销毁全部把手。

## 不在范围内

- 不改变容器布局算法、比例计算或 `minContainerSize` 约束。
- 不增加隐形的大热区、像素级试探或写入后重试。
- 不引入父子把手交点优先级；正常最小容器尺寸下，父子药丸条的命中矩形不会相交。

## 验收

- 单测覆盖把手几何、visual/hit bounds 合一、常驻与 hover alpha、cursor rect / first-mouse、方向光标、三子 split 的多个边界、Space 隔离与复用、空树清理、preview 零窗口写入、mouse-up 单次交互式落地、交互快路径与拖拽闸门。
- `swift test` 全绿。
- 真机确认 Gap `0` / 非零、水平 / 垂直、多显示器与 Space 切换下没有错位或残留；鼠标移入两扇 Chrome 之间的把手时系统 cursor 变为水平 resize；连续拖动不再堆积主线程工作，mouse-up 后不出现持续转圈。
