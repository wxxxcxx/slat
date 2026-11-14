# 其他窗口管理器的窗口尺寸约束处理调研

> 调研日期：2026-11-14。只记录 primary source：项目源码、项目自己的 changelog / issue。本文不提出 Spool 实现方案。

## 结论摘要

- 被调研的 macOS 平铺器中，没有一个实现像 Spool 这样主动把 AX min/max 与 WindowServer constraints 合并成完整的四值约束模型。
- yabai、Amethyst、AeroSpace、Paneru 的 tiled layout 都不预先读取 min/max；它们直接写 frame，并以应用真实 frame、邻居重排和后续事件作为反馈。
- Rectangle 是例外：新的 MultiWindow grid tiling 会读 AX `AXMinSize` / `AXMinimumSize`，再通过 request→actual frame 观测学习 clamp；但它没有依赖 AX max，也没有显式 unknown 状态。
- i3 读取 ICCCM `WM_NORMAL_HINTS` 的 min/max/aspect，但 tiled split 的 leaf minimum 是固定 `75×50`；固定尺寸窗口会被转为 floating。
- 未发现任何被调研项目实现了“minWidth/minHeight/maxWidth/maxHeight 各自 unknown / unbounded / finite”的模型。
- 所有处理应用 clamp 较认真的实现都有一个共同点：**请求值不是事实，应用最终返回的 frame 才是事实**；区别只是重试一次、重排邻居、学习 observed minimum，还是直接不管。

## yabai

源码提交：`asmvik/yabai@b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1`

### 不读取 min/max 做 tiled layout

yabai 的布局写入固定走 AX position/size：

- [`src/window_manager.c#L729-L761`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L729-L761)
  - `AX_ENHANCED_UI_WORKAROUND`
  - size → position → size
  - 源码注释明确说这是为了绕开 macOS 的 visible-screen constraints。
- [`src/window.c#L736-L799`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L736-L799)
  - 读取 AX frame；
  - 查询 position/size 是否 settable；
  - 没有读取 `AXMinSize`、`AXMaxSize` 或 SLS constraints。

全仓库源码搜索没有发现 `AXMinSize` / `AXMaxSize` / size hint 读取路径。

### 对不可缩放小窗口的处理

- [`src/window_manager.c#L1505-L1511`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window_manager.c#L1505-L1511)
- [`src/window.c#L810-L814`](https://github.com/asmvik/yabai/blob/b2dc8b4c892d74738a6e865d73048ed2dc3c9ed1/src/window.c#L810-L814)

非 resizable 且宽或高 `<= 500` 的窗口直接设为 `WINDOW_FLOAT`。这是固定阈值，不是应用报告的真实 min/max。

### 对账方式

源码中的窗口 frame 写调用没有“等待 readback 后决定是否重试”的循环。布局变化来自 AX/CG 事件后的重新排布。它不针对 app clamp 建立 observed min/max。

## Amethyst

源码提交：`ianyh/Amethyst@3a1a350d20acc0cb13285eca5003c0c1052ac50b`

### 不读取 min/max

Amethyst 的 `Window` 抽象只读 frame、subrole、movable、focused 等；没有 AXMinSize/AXMaxSize 读取接口：

- [`Amethyst/Model/Window.swift#L49-L84`](https://github.com/ianyh/Amethyst/blob/3a1a350d20acc0cb13285eca5003c0c1052ac50b/Amethyst/Model/Window.swift#L49-L84)
- [`Amethyst/Model/Window.swift#L280-L306`](https://github.com/ianyh/Amethyst/blob/3a1a350d20acc0cb13285eca5003c0c1052ac50b/Amethyst/Model/Window.swift#L280-L306)

全仓库源码搜索没有发现 AXMinSize/AXMaxSize。

### 固定尺寸/小窗口

- 可配置 `float-small-windows`，当前 frame 宽高都小于阈值时浮动：
  [`Amethyst/Model/Window.swift#L297-L306`](https://github.com/ianyh/Amethyst/blob/3a1a350d20acc0cb13285eca5003c0c1052ac50b/Amethyst/Model/Window.swift#L297-L306)
- 另有用户配置的 `window-minimum-width/height`，不是应用约束：
  [`Amethyst/Layout/ReflowOperation.swift#L161-L187`](https://github.com/ianyh/Amethyst/blob/3a1a350d20acc0cb13285eca5003c0c1052ac50b/Amethyst/Layout/ReflowOperation.swift#L161-L187)

### 对应用内部约束的反馈

Amethyst 对 focused window 采用“先 resize，再读实际尺寸”的特殊路径：

- [`Amethyst/Layout/ReflowOperation.swift#L207-L235`](https://github.com/ianyh/Amethyst/blob/3a1a350d20acc0cb13285eca5003c0c1052ac50b/Amethyst/Layout/ReflowOperation.swift#L207-L235)
  - 先把 origin 留在当前位置，只设置目标 size；
  - 然后 `window.frame()` 读取应用最终接受的尺寸；
  - 再以 `max(actual, target)` 更新最终尺寸并夹到屏幕内；
  - 最后执行最终 frame。
- 注释明确：有些应用有引擎无法直接读取的内部窗口要求。

frame 比较有 1pt 容差，避免 Terminal 等窗口的微小取整差导致无意义重写：
[`Amethyst/Model/Window.swift#L55-L65`](https://github.com/ianyh/Amethyst/blob/3a1a350d20acc0cb13285eca5003c0c1052ac50b/Amethyst/Model/Window.swift#L55-L65)。

### 对“信息尚不可靠”的处理

Amethyst 为部分窗口事实引入 `Reliable<T>`：

- [`Amethyst/Model/Reliability.swift#L10-L20`](https://github.com/ianyh/Amethyst/blob/3a1a350d20acc0cb13285eca5003c0c1052ac50b/Amethyst/Model/Reliability.swift#L10-L20)
- 窗口刚创建、title 为空时，floating 判定可标记为 `.unreliable(...)`：
  [`Amethyst/Preferences/UserConfiguration.swift#L540-L565`](https://github.com/ianyh/Amethyst/blob/3a1a350d20acc0cb13285eca5003c0c1052ac50b/Amethyst/Preferences/UserConfiguration.swift#L540-L565)
- 非 force 路径遇到 unreliable 会抛 `TrackingError.unreliableFloating`：
  [`Amethyst/Managers/WindowManager.swift#L544-L553`](https://github.com/ianyh/Amethyst/blob/3a1a350d20acc0cb13285eca5003c0c1052ac50b/Amethyst/Managers/WindowManager.swift#L544-L553)
- 随后最多重试 6 次，退避为 `count * count * 100ms`：
  [`Amethyst/Managers/WindowManager.swift#L471-L488`](https://github.com/ianyh/Amethyst/blob/3a1a350d20acc0cb13285eca5003c0c1052ac50b/Amethyst/Managers/WindowManager.swift#L471-L488)

这不是尺寸约束 unknown，但结构与“新窗口信息尚未稳定”很接近：不把 unreliable 当最终答案，有限次数重试。

## Rectangle MultiWindow

源码提交：`rxhanson/Rectangle@875182d2690e4b8fdf485467b31a3233d630581f`

### 读取最小尺寸

Rectangle MultiWindow 读 AX min size：

- [`Rectangle/General/AccessibilityElement.swift#L149-L152`](https://github.com/rxhanson/Rectangle/blob/875182d2690e4b8fdf485467b31a3233d630581f/Rectangle/General/AccessibilityElement.swift#L149-L152)
  - `AXMinSize`
  - fallback `AXMinimumSize`
- [`Rectangle/MultiWindow/MultiWindowManager.swift#L177-L187`](https://github.com/rxhanson/Rectangle/blob/875182d2690e4b8fdf485467b31a3233d630581f/Rectangle/MultiWindow/MultiWindowManager.swift#L177-L187)
  - resizable：minimum = AX min size，maximum = display extent
  - 非 resizable：fixed = 当前 frame size
- 没有看到 AX max 参与 tiled grid；maximum 是屏幕可用范围，不是应用 max。

### 从实际写入结果学习 clamp

- [`Rectangle/MultiWindow/GridTiling.swift#L14-L41`](https://github.com/rxhanson/Rectangle/blob/875182d2690e4b8fdf485467b31a3233d630581f/Rectangle/MultiWindow/GridTiling.swift#L14-L41)
  - `Constraint.fixed`
  - `Constraint.resizable(minimum:maximum)`
  - `observing(achieved:requested:)`：
    - achieved > requested → 抬高 minimum
    - achieved < requested → 降低 maximum
- [`Rectangle/MultiWindow/GridTiling.swift#L183-L230`](https://github.com/rxhanson/Rectangle/blob/875182d2690e4b8fdf485467b31a3233d630581f/Rectangle/MultiWindow/GridTiling.swift#L183-L230)
  - 写入每个目标；
  - 读取实际 frame；
  - 用 actual/requested 修正约束；
  - 重新分配，最多 `4 * windowCount + 1` 次；
  - 注释明确是“learn clamps from actual results and redistribute flexible space”。

这是被调研实现中最接近“动态限制学习”的方案。

### 动画路径的额外反馈

Rectangle 的单窗口动画另有一套：

- 读 min-size hint：
  [`Rectangle/WindowAnimation/WindowAnimationElement.swift#L400-L410`](https://github.com/rxhanson/Rectangle/blob/875182d2690e4b8fdf485467b31a3233d630581f/Rectangle/WindowAnimation/WindowAnimationElement.swift#L400-L410)
- 用 min hint 保证动画初始尺寸不会小于 hint：
  [`Rectangle/WindowAnimation/WindowAnimationPlacement.swift#L92-L101`](https://github.com/rxhanson/Rectangle/blob/875182d2690e4b8fdf485467b31a3233d630581f/Rectangle/WindowAnimation/WindowAnimationPlacement.swift#L92-L101)
- 连续观测 requested/actual，达 3 次且至少 1/30 秒才推断 fixed width/height/aspect：
  [`Rectangle/WindowAnimation/WindowAnimationPlacement.swift#L104-L135`](https://github.com/rxhanson/Rectangle/blob/875182d2690e4b8fdf485467b31a3233d630581f/Rectangle/WindowAnimation/WindowAnimationPlacement.swift#L104-L135)
- settlement 在超时、位置约束、size retry 之间有明确状态机：
  [`Rectangle/WindowAnimation/WindowAnimationSettlement.swift`](https://github.com/rxhanson/Rectangle/blob/875182d2690e4b8fdf485467b31a3233d630581f/Rectangle/WindowAnimation/WindowAnimationSettlement.swift)

## Paneru

源码提交：`karinushka/paneru@1d0bb62b0dd5983c91a1bec5b5e15f649570a866`

### 不读取显式 min/max

源码搜索没有发现 AXMinSize/AXMaxSize 或 SLS window constraints 的卡片式读取。它主要写 AX frame 后重新读实际 frame。

### 用真实结果修正布局

- resize verifier 对比 expected/actual：
  [`src/ecs/triggers.rs#L1719-L1787`](https://github.com/karinushka/paneru/blob/1d0bb62b0dd5983c91a1bec5b5e15f649570a866/src/ecs/triggers.rs#L1719-L1787)
  - actual != expected 时记录 debug；
  - 插入 `AwaitResize` 等待 timeout，避免把慢应用立即判成拒绝；
  - 用 actual size 更新内部 bounds；
  - 如果窗口撞 min-width，尝试扩张同列其它窗口填剩余空间；
  - 明确承认其它窗口也可能有 max constraint 或不可缩放，因此扩张失败也被容忍。
- `AwaitResize` 注释：
  [`src/ecs.rs#L412-L420`](https://github.com/karinushka/paneru/blob/1d0bb62b0dd5983c91a1bec5b5e15f649570a866/src/ecs.rs#L412-L420)

### 部分 resize 重试

- [`src/manager/windows.rs#L261-L278`](https://github.com/karinushka/paneru/blob/1d0bb62b0dd5983c91a1bec5b5e15f649570a866/src/manager/windows.rs#L261-L278)
- [`src/manager/windows.rs#L760-L838`](https://github.com/karinushka/paneru/blob/1d0bb62b0dd5983c91a1bec5b5e15f649570a866/src/manager/windows.rs#L760-L838)

macOS 可能只应用部分 AX width increase；Paneru 判断“第一次确实变大但还没到目标”时，把部分结果向左 staging，再重试，给 WindowServer 足够 offscreen room。Fixed-size app 不能走这个 retry，因为它看起来同样“没到目标”。

## AeroSpace

源码提交：`nikitabobko/AeroSpace@6ed6af62429e8aaec4d3d6516184945e19728fa4`

### 不做 min/max 预读

源码搜索没有发现 AXMinSize/AXMaxSize 或 Workshop constraints 读取。tiled layout 直接计算 rect 并写 AX frame：

- [`Sources/AppBundle/layout/layoutRecursive.swift#L4-L63`](https://github.com/nikitabobko/AeroSpace/blob/6ed6af62429e8aaec4d3d6516184945e19728fa4/Sources/AppBundle/layout/layoutRecursive.swift#L4-L63)
- [`Sources/AppBundle/tree/MacApp.swift#L484-L492`](https://github.com/nikitabobko/AeroSpace/blob/6ed6af62429e8aaec4d3d6516184945e19728fa4/Sources/AppBundle/tree/MacApp.swift#L484-L492)
  - size → position → size
  - `disableAnimations` 临时关闭 enhanced UI

### 调度

每个窗口的 set-frame job 可取消；同一窗口新请求会取消旧 job：

- [`Sources/AppBundle/tree/MacApp.swift#L174-L180`](https://github.com/nikitabobko/AeroSpace/blob/6ed6af62429e8aaec4d3d6516184945e19728fa4/Sources/AppBundle/tree/MacApp.swift#L174-L180)

没有看到 setFrame 后统一 readback、clamp learning 或 min/max retry 状态机。

## i3

源码提交：`i3/i3@8a97b0feaf1aefc1a3a9828c29df8d540344f741`

i3 有明确的 ICCCM size hints：

- [`src/window.c#L257-L365`](https://github.com/i3/i3/blob/8a97b0feaf1aefc1a3a9828c29df8d540344f741/src/window.c#L257-L365)
  - min_width/min_height
  - max_width/max_height
  - resize increments
  - base size
  - min/max aspect ratio
- property change 会更新 `WM_NORMAL_HINTS`：
  [`src/handlers.c#L1352`](https://github.com/i3/i3/blob/8a97b0feaf1aefc1a3a9828c29df8d540344f741/src/handlers.c#L1352)

### 固定尺寸窗口直接浮动

- [`src/manage.c#L461-L473`](https://github.com/i3/i3/blob/8a97b0feaf1aefc1a3a9828c29df8d540344f741/src/manage.c#L461-L473)
  - dialog/utility/modal
  - 或 min==max 的固定尺寸窗口
  - 都直接转为 floating。

### tiled split 不用每个窗口的 min hint

- [`src/con.c#L2248-L2298`](https://github.com/i3/i3/blob/8a97b0feaf1aefc1a3a9828c29df8d540344f741/src/con.c#L2248-L2298)
  - leaf 的 minimum 固定为 `75×50`
  - split 的最小尺寸由子节点最小尺寸求和/取 max
  - 没有把 leaf 的 `window->min_width/min_height` 放进 tile 的 split constraint。

### floating resize 使用 hints

- [`src/floating.c#L78-L128`](https://github.com/i3/i3/blob/8a97b0feaf1aefc1a3a9828c29df8d540344f741/src/floating.c#L78-L128)
  - floating resize 使用 min/base/max width/height。
- aspect ratio 也在 hints 中保存，但 tiled split 的尺寸分配并不按每个窗口 aspect 求解。

## 横向事实对比

| 管理器 | tiled 布局预读 min | tiled 布局预读 max | unknown 语义 | 应用 clamp 后 | 重试模型 |
| --- | --- | --- | --- | --- | --- |
| yabai | 否 | 否 | 无 | 不专门处理 | 事件驱动重排 |
| Amethyst | 否 | 否 | 部分元数据有 `Reliable.unreliable`，但没有尺寸 unknown | focused 窗口写 size 后读实际高度/宽度 | unreliable 最多 6 次指数式退避 |
| Rectangle MultiWindow | 是，AXMinSize/fallback | 否，最多屏幕 extent | 无显式 unknown；缺 min 用 0 | 观测 achieved/requested 修正 min/max | 有界迭代 `4*n+1` |
| Paneru | 否 | 否 | 无 | 以 actual frame 更新 bounds、重排邻居 | timeout + 有界 partial-resize retry |
| AeroSpace | 否 | 否 | 无 | 主要依赖后续事件/直接写 | 同窗口新 job 取消旧 job |
| i3 | 是，WM_NORMAL_HINTS | 是，WM_NORMAL_HINTS | ICCCM flags 区分有/无 hint | fixed-size 直接 floating | X property 更新驱动重新处理 |

## 未被这些源码回答的问题

- 没有任何项目明确处理“min/max 某个字段暂时不可读，随后变为可读”的四值状态机。
- Rectangle 学习的是这次写入观察到的 clamp；源码没有证明它把该学习值持久化到未来独立重排的完整生命周期。
- Paneru、Amethyst、yabai、AeroSpace 的源码没有给出 app 内部动态最小尺寸的正式模型；它们更多依赖实际 frame 结果。
- i3 的 ICCCM hint 是明确协议；macOS AX `AXMinSize/AXMaxSize` 没有同等的“是否提供 hint、是否已稳定”协议保障，因此不能直接把 i3 的“0 表示无限制”思路移植到 macOS。
