# 08 — `cmd+alt` 拖动真实窗口互换位置

Status: ready-for-agent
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

（待实现者填写）
