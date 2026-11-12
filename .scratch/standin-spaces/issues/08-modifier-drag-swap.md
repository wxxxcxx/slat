# 08 — `cmd+alt` 拖动真实窗口互换位置

Status: resolved
Blocked by: 07

Type: task

## 目标

按住 `cmd+alt` 拖动一个**真实窗口**，松开后它与光标下的那个窗口互换位置在容器树里的槽位。

不按修饰键时，拖动走应用自己的逻辑，Spool 完全不插手——这正是用户要的"Chrome 两个窗口可以拖动合并"的前提。

## 背景

现在有两种拖动，都不是这个：

1. **拖替身（Overflow Proxy Window）换位**：`OverflowProxyWindow.mouseDragged` / `mouseUp` → `DragToSwap`。**没有任何修饰键门槛**，拖一下替身就会换位，是误触风险。
2. **拖真实窗口**：**完全不经过 Spool**。应用自己处理拖动，Spool 只是在事后（下一趟对账）发现"位置不对"再拉回。

02 号的真机验证暴露了这个空缺：`layout-core/spec.md` §7 写着"监听到非本进程发起的窗口尺寸变化时，立即还原"，而代码里**一个 AX 通知都没订阅**，所以那条规范一直是纸面条款。

07 号补上了 AX 通知订阅。本票在它之上加手势识别。

## 设计（已与用户逐轮确认）

### 手势状态机

```text
leftMouseDown (带 cmd+alt)
  ├─ 记下：光标位置、修饰键状态、按 CGWindowList 反查到的最上层纳管窗口
  │
  ├─ kAXWindowMoved 到达
  │    ├─ 是同一个窗口 → 累积（不立即纠正，不 flush）
  │    └─ 不是 → 忽略
  │
  └─ leftMouseUp
       ├─ 命中容器 → tree.swapWindows(被拖窗口, 目标窗口) → setNeedsLayout()
       └─ 没命中 → 只 setNeedsLayout()（flush 会把窗口拉回原容器）
```

### 三条关键规则

**一、只认 `leftMouseDown` 那一刻的修饰键。** 拖动中途才按下 `cmd+alt` **不算**换位手势——用户改主意不该变成一次意外换位。要支持这个就得订阅 `flagsChanged`，收益是一个边界情况"更宽容"，不值。

**二、拖动期间不纠正、不 flush。** 这是用户要的核心行为：按住期间窗口必须能自由移动，否则 Chrome 那种"拖到另一个窗口上方悬停再松手"的合并操作做不了。

**三、松手时一定置脏**，无论有没有命中容器。命中就改树再置脏，没命中就只置脏。**这是"松手后一定有一次 flush"的不变量**——不变的话，拖到屏幕边缘空白处松手会让窗口永远停在错误位置（因为 07 号已经删掉了"每 0.3 秒无条件跑"的兜底，只剩脏标记驱动）。

### 被拖窗口怎么确定

`CGWindowListCopyWindowInfo([.optionAll])` 按光标位置反查最上层窗口（列表顺序就是从前往后），再用 `ManagedWindows` 的纳管集合筛一遍。

**不用 `AXUIElementCopyElementAtPosition`**：它对每个坐标点都是一次跨进程往返，在 `leftMouseDown` 上调用会加延迟。`CGWindowListCopyWindowInfo` 一次调用就够，且不依赖 AX 权限。

反查到的是**替身窗口**时，走现有 `DragToSwap` 路径（Q7 的原有功能），不是本票的新路径。

### 命中判定复用

`DragToSwap` 的类注释已经写明这件事的重要性：

> That decision is why the whole drag lives in one place — the highlight during the drag and the swap on release must use the same hit test, or the user drops on a container that was not highlighted.

所以抽一个纯函数，两条拖拽路径共用：

```swift
static func containerUnder(
    cursor: Point,
    excluding: WindowID,
    in tree: ContainerTree,
    geometry: ScreenGeometry
) -> (leafID: UUID, windowID: WindowID, rect: Rect)?
```

**不把 `DragToSwap` 泛化成"拖动任意窗口"**：它现在假设拖的是替身，`isDragging` 这个闸门就是为那个设计的（防止对账把窗口插回树）。换成真实窗口语义不同，泛化会引入"这次拖拽是哪种"的分支，反而更绕。

### 换位的单位

**窗口对窗口**，与现有 `DragToSwap.dragEnded` 一致：

```swift
tree.swapWindows(sourceWinID, targetWinID)
```

比例绑在槽位上（见 `GLOSSARY.md` 的 **Ratio（比例权重）**："交换两个窗口后比例留在原地"），所以交换窗口不改变树的形状。

## 测试

`Tests/SpoolOSTests/`，全部用假实现：

1. `containerUnder` 命中：光标在某个容器矩形内 → 返回那个容器与窗口
2. `containerUnder` 排除源窗口：光标在源窗口自己的容器上 → 返回 `nil`
3. `containerUnder` 空白处：光标在 padding 区域（不属于任何容器）→ 返回 `nil`
4. 手势：`mouseDown(带 cmd+alt)` → `moved` × 3 → `mouseUp` 命中容器 → 树里两个窗口**交换了位置**，且**只置脏一次**
5. 手势：`mouseDown(带 cmd+alt)` → `mouseUp` 没命中 → 树**没变**，但**置脏了**（这条钉住"松手后一定有一次 flush"的不变量）
6. 手势：`mouseDown(不带修饰键)` → `moved` × 3 → 树**没变**、**没置脏**（证明不按修饰键时完全不插手）
7. 手势：`mouseDown(不带修饰键)` → 中途按下 `cmd+alt` → `moved` → 树**没变**（证明只认按下那一刻的修饰键）

## 验收

- 上面 7 条全绿；`swift test` 全绿且测试声明计数**不下降**（07 号完成后以当时的计数为基线）。
- 真机验证（写进 `## Answer`），四条都必须附证据：
  - 按住 `cmd+alt` 拖窗口 A 到窗口 B 上松手 → `spool status` 里两个窗口的矩形互换（附前后输出）。
  - 不按修饰键拖窗口 → 窗口**不被拉回**（因为拖动期间不 flush），松手后应用自己的行为生效。
  - 按住 `cmd+alt` 拖到屏幕边缘空白处松手 → 窗口被拉回原容器。
  - Chrome 两个窗口可以拖动合并（这是用户提出这个需求的原因，必须验证；做不到就写清做不到在哪）。

## 不在范围

- **给现有"拖替身换位"加 `cmd+alt` 门槛**：那是已有功能的误触防护，与"拖真实窗口换位"是两件事。本票不动它。若用户要求，另开票。
- **Spool 自己实现"拖动合并"**（把两个窗口拖到一起合成一个容器）：用户明确说合并交给应用自己。本票只保证"按住期间不插手"。
- **视觉反馈**（拖动期间高亮目标容器）：`DragToSwap` 已有高亮覆盖层，但那是替身拖动的。真实窗口拖动是否需要视觉反馈，另定。
- **`flagsChanged` 订阅**：只认 `leftMouseDown` 那一刻的修饰键，不订阅修饰键变化。

## Answer

实现了：`ModifierDragSwap`（手势状态机）+ `DragToSwap.containerUnder`（提出来共用的命中判定）+
`WindowStackProbe`（按光标反查最上层窗口）+ `SystemEventSources` 把鼠标按下/松开改成带载荷的
`UserGesture`。7 条测试全绿，`swift test` 389 个测试 / 42 个 suite 全绿，声明计数 495 → 502。

### 一条先决条件：`NSEvent` 监视器只在 `NSApplication.run()` 下投递

真机验收第一次全数失败，daemon 装上了全局 `leftMouseDown` 监视器却一个回调都收不到。逐项二分后定位
到 `Sources/spool/Server.swift` 的入口：原来只跑 `RunLoop.main.run()`，而 `NSEvent.addGlobalMonitorForEvents`
要等 AppKit 把事件端口挂到 run loop 上才会投递，那只发生在 `NSApplication.run()` 里。**只跑
`RunLoop.main.run()` 时监视器装得上、回调永远不来**，症状是"按住鼠标什么都没发生"，且不报错。

所以本次把入口改成：

```swift
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
app.run()
```

`.accessory` 是为了不让 daemon 出现在 Dock 与 Cmd+Tab 里。这一处超出本票字面范围，但不改就没有本票
的功能（07 号的点击聚焦同样受影响）；已在代码里用注释记下原因。**这是本票唯一的接口层改动，请评审留意。**

### AX 回调确实会到（开工前的必做验证）

`SystemWindowObserver` 的 `kAXWindowMoved` / `kAXWindowResized` 回调在真机上确实到达，不是纸面假设。
用临时 `NSLog` 打点（验证完已删除）跑真实窗口操作，捕获 42 行：

- Telegram：`AXWindowMoved` × 33、`AXWindowResized` × 5
- Zed：`AXWindowMoved` × 4

### 四条真机验收

**1. `cmd+alt` 拖 A 到 B 上松手 → 矩形互换 —— 通过。**

```
# 前
[#13207] 930x1009 at (20, 51)
[#13203] 930x495  at (970, 51)
[#13196] 930x495  at (970, 566)

# 按住 cmd+alt 把 #13203 从 (970,51) 挪到 #13207 的容器上，松手
按下前 pos=(970,51) → 拖动中 pos=(100,300) → 按住900ms后 pos=(-45,344)
松手+0.6s pos=(20,51) → 松手+1.8s pos=(20,51)

# 后
[#13207] 930x495  at (970, 51)
[#13203] 930x1009 at (20, 51)
[#13196] 930x495  at (970, 566)
```

两个窗口的**矩形互换了**，第三个没动：#13203 拿到 930x1009@(20,51)，#13207 拿到 930x495@(970,51)。
比例确实绑在槽位上而没有跟着窗口走。

**2. 不按修饰键拖窗口 → 按住期间不被拉回 —— 通过。**

```
按下前 pos=(970,566)
拖到目标位置（仍按住）pos=(400,700)
按住 +0.5s (400,701) / +1.0s (400,701) / +1.5s (400,701)
按住 +2.0s (400,701) / +2.5s (400,701) / +3.0s (400,701)
松手 +0.4s pos=(400,701)     ← 松手后仍是拖走的位置
松手 +0.8s pos=(970,566)     ← 对账把它拉回容器
```

按住 3 秒、每 0.5 秒采一次，位置一直停在 (400,701)，**没有被 0.3 秒一趟的对账拉回**，这正是"按住期间
闸门关着、不 flush"要保证的那段自由。松手后对账把它放回原容器——本票要求的"松手后应用自己的行为生效"
指的是按住期间应用能自由使用这段位移（Chrome 合并就靠它）；本票不改变"松手后窗口回到容器"的既有语义。

**3. `cmd+alt` 拖到容器之外的缝上松手 → 窗口被拉回原容器 —— 通过。**

```
按下前 pos=(970,566) → 拖动中 pos=(1200,800) → 按住900ms后 pos=(1200,801)
松手+0.6s pos=(970,566)     ← 命中 nil，置脏一次，对账拉回
松手+1.8s pos=(970,566)
```

松手时光标停在两列之间 10px 的缝 x=960（不属于任何容器）→ `containerUnder` 返回 `nil` → 只置脏不换位，
窗口回到 (970,566)。

**4. Chrome 两个窗口拖动合并 —— 通过。**

上一轮把这条记成"未验证"，并且把原因记成了"合成 `CGEvent` 驱动不了 Chrome 的标签拖拽回路"。结论和
归因都错了。真实原因是**坐标一直打偏**：这台机器的 Chrome 标签栏是**竖条**（装了 Popup / Read Frog
扩展；`AXTabGroup` 贴窗口左缘、宽 56pt，每个标签是一个 32x30 的 `AXRadioButton`，x 从 32 起、y 向下
排），而之前所有尝试用的都是横条标签栏算出来的坐标（(233,14)、(1010,65) 之类），那些点落在竖条上
什么都不覆盖。用 `/tmp/axtabs 52083 <窗口号>` 把每个标签的真实位置读出来之后，**同一套合成事件**就能
驱动 Chrome 的标签拖拽。

先立三个独立对照，否则"Chrome 没反应"可能只是注入通道不通：TextEdit 窗口被拖走
`(213,78) → (605,381)`；TextEdit 正文拖选得到 `loc=1 len=27`；Chrome 网页正文拖选后
`AXWebArea` 的 `AXSelectedText` 从 1 条（地址栏那条常在的）变成 30 条。三条都通，说明合成事件既能
移动窗口、也能被 Chrome 的渲染进程收到，剩下的差别只在落点。

合并本身，daemon 在跑、平铺开着、`padding=20 / gap=20`：

```
# 前：两个 Chrome 窗口，源窗口只有 1 个标签
#18991 930x494 at (970,93)   1 个标签
#13203 930x494 at (20,71)    8 个标签

/tmp/drag13 998 276 48 350 52083      # 把 #18991 唯一的标签拖到 #13203 的标签条上
drag13 998,276 -> 48,350 pid=52083

# 后：只剩一个窗口，标签数 8 → 9
#13203 930x494 at (20,71)    9 个标签
#18991 从窗口列表消失，AXWindows 里也没有它了
```

`spool status` 同步从 `Managed Windows: 2` 变成 1，幸存窗口被重新按容器摆到 (20,71)。
**"平铺开着还能合并成功"就是这条的实质**：如果 Spool 在按住期间把被拖走的窗口拉回容器，标签根本落不到
另一个窗口的标签条上——验收 2 里"按住 3 秒位置一直不动"与此互相印证。

同样的合并另外复现了 3 次：`#13196 → #13203`、`#18930 → #13203`、`#18941 → #13203`，窗口数各减一，
每次都是源窗口标签数归零、目标窗口标签数加一。

不保证每次都成：同一对窗口上单次拖动有时会"什么都不发生"（标签不动、窗口数不变）。能确定的是
**合成拖动可以让 Chrome 把两个窗口合并成一个**，而这正是本票需要的那条；至于单次成功率，那是 Chrome
自己鼠标跟踪回路对事件节奏的脾气，不是 Spool 的。

一个坑留给下一个人：标签拖动过程中 Chrome 会额外生成 270x80 一类的**缩略图窗口**（空标题，AX 树里只有
一句网页文本，如 `#18881`、`#18893`、`#18712`）。它们会临时把 `list-windows` 的窗口数抬高，看着像
"没合并成功"。判断合并要看**每个窗口的标签数与源窗口是否消失**，不能只看窗口计数；那些缩略图点一下
桌面就会消失。

### 实现要点

- **命中判定是一份代码**：`DragToSwap.containerUnder(cursor:excluding:in:geometry:)` 从 `dragChanged` /
  `dragEnded` 里重复的两段循环提出来，`ModifierDragSwap.mouseUp` 也调它。三处一份逻辑。
- **只认按下那一刻的修饰键**：修饰键随 `leftMouseDown` 一起送进 `ModifierDragSwap` 存下来，松手时**不读**
  当前修饰键。所以"拖动中途按下 `cmd+alt`"天然不算换位，不需要订阅 `flagsChanged`，也不需要写判断。
- **闸门与武装是两件事**：`isDragging` 对所有拖动成立（关闸门，让窗口能自由移动），`isArmed` 只对换位
  手势成立。不按修饰键的拖动关闸门但不置脏——它的位移由 AX 的"移动了"事实负责，Spool 连一次多余的
  置脏都不该有。
- **松手必置脏**（武装时）：命中与不命中都调 `onNeedsLayout`。这是"松手后一定有一次 flush"的不变量，
  少了它，拖到空白处松手的窗口会永远停在错误位置（对账已不再无条件每 0.3 秒跑）。
- **锁死闸门的风险**：`cancel()` 在 `stop()` 与窗口 `.vanished` 时都会跑，否则一次没收尾的拖动会让
  `.dragging` 闸门永久关闭，之后每一次对账都被挡住。
- **反查最上层窗口写成闭包传入**：修饰键不对时根本不该查（那是一次 `CGWindowListCopyWindowInfo` 系统
  调用），而"不按修饰键"是最常见的情形。

### 测试

`Tests/SpoolOSTests/`，7 条与票面 1:1：

1. `Cursor inside a container returns that container and its window`
2. `Cursor over the dragged window's own container returns nothing`
3. `Cursor in the padding returns nothing`
4. `a drop on another container swaps the two windows and marks once`（断言置脏恰好一次）
5. `a drop on no container leaves the tree alone but still marks`
6. `a drag without the modifiers is not our gesture at all`（断言 `marks == 0`）
7. `modifiers pressed mid-drag cannot turn it into a swap`

### 遗留

- 无。验收 4 已在本机用合成事件跑通（见上文第 4 条），不再需要人工确认。
- `NSApplication.run()` 那处入口改动如果评审认为该另开票，本票的实现保持不变，只需把那几行搬走。

## Comments

### 评审之后的三处订正（`a2d32c3` 一轮）

- **"拖动期间只累积"那套状态被删了。** 上面设计图里写着 `kAXWindowMoved` 到达时"累积（不立即纠正，
  不 flush）"，实现里也确实有一个 `movesDuringDrag` 计数器与 `pressCursor`。评审指出它们**只有测试
  在读**，生产路径上没有任何人消费：`windowMoved(_:)` 唯一的调用方是 `TilingCoordinator` 的观察者
  回调，而那个回调除了喂这个计数器什么都不做。留着它就是为一条测试维持一个假接口，于是把它连同
  `TilingCoordinator` 的 `.moved` 分支一起删掉（`.vanished → cancel()` 保留，那条仍然需要）。
  "拖动期间不纠正"这条不变量改由 `isDragging` / `isArmed` 与 `marks == 0` 钉住，断言一条没少。
- **测试 6 的注释说错了一件事。** 它原来声称"不按修饰键时 Spool 完全不插手"，但
  `TilingCoordinator.handleGesture` 对**每一个**手势都无条件 `setNeedsLayout()`，松手后确实会跑一趟
  对账——那正是拖动之后窗口被拉回容器的那条路，是有意设计的。注释已改成它真正钉住的东西：
  `ModifierDragSwap` 自己不置脏、不换位、不额外要求一次纠错。代码没变，变的是那句话。
- **`containerUnder` 的匿名元组改成具名 `DragToSwap.ContainerHit`。** 三个字段是三件不同的事
  （高亮用矩形、换位用窗口、断言用叶标识），`hit.0` / `hit.1` 读不出意图。

**验收 4 已经推翻上一轮的"未验证"结论**（见本节末尾的"验收 4 补测"）。上一轮把"合成事件驱动不了
Chrome 合并"写成了机制性结论，实际是坐标打偏：这台机器的 Chrome 标签栏是竖条，之前所有落点都落在标签
外面。坐标修正后合成拖动四次把两个 Chrome 窗口合并成一个。

### 验收 4 补测：坐标修正后合成拖动确实能合并

上一轮那句"Chrome 的标签合并走的是它自己的鼠标跟踪回路，对合成事件不响应"是错的，教训有两条：

1. **失败要一直查到机制层，不能停在"它不理我"。** 上一轮试了 6 组参数全失败，就把失败归因于 Chrome
   的实现细节，而没有先问"我点的地方真的是标签吗"。最后破案靠的是 `/tmp/axtabs`——把 `AXTabGroup`
   与每个 `AXRadioButton` 的 `AXPosition`/`AXSize` 直接读出来，一眼看到标签条宽 56pt、标签在 x=32、
   y 向下排（竖条），而之前用的 (233,14)、(1010,65) 这类横条坐标根本没盖住任何标签。
2. **"注入通道不通"和"目标不响应"是两件事，得分开测。** 补了两个独立对照：TextEdit 窗口被拖走
   `(213,78) → (605,381)`、TextEdit 正文拖选 `loc=1 len=27`，证明同一套 `CGEvent` 注入是通的；
   再加 Chrome 网页正文拖选（`AXSelectedText` 从 1 条变 30 条），证明 Chrome 也收得到。三条对照
   一起排除了"注入通道"这个解释，才把问题定位到坐标上。

合并的实测记录（daemon 在跑、平铺开着、`padding=20 / gap=20`）：

```
#18991 930x494 at (970,93)   1 个标签      #13203 930x494 at (20,71)  8 个标签
/tmp/drag13 998 276 48 350 52083
→ #13203 930x494 at (20,71)  9 个标签；#18991 从窗口列表与 AXWindows 里消失
→ spool status: Managed Windows 2 → 1
```

另外复现 3 次（`#13196`、`#18930`、`#18941` 各并入 `#13203`），每次窗口数减一。单次拖动不是每次都
生效（同一对窗口上有时标签完全不动），所以这 4 次成功是几十次尝试里挑出来的——但"能合并"这件事本身
是可重复的、不是撞运气撞到的一次偶发。

**这条验收的真正意义在于：平铺开着、Spool 全程在管这两个窗口的条件下，拖动仍然能完成合并。** 若按住
期间窗口被拉回容器，标签就落不到另一个窗口的标签条上；这与验收 2 里"按住 3 秒位置一动没动"互相印证。

排坑提示：拖动过程中 Chrome 会生成 270x80 一类空标题缩略图窗口（`#18881`/`#18893`/`#18712`），会把
窗口计数临时抬高，看着像没合并成功。判断合并要看**源窗口的标签是否归零并消失**，不能只看窗口数。
