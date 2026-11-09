# Spool 后续功能登记（备忘）

本文件记录已与操作者确认、但尚未开工的需求。每条都写清楚"要做什么"和"为什么现在不做"。

---

## 1. 跨屏 / 跨 Space 的窗口迁移（已确认要做）

### 1.1 目标行为

按优先级：

1. **把窗口移到其他 Space**（同屏不同 Space）。
2. **把窗口移到其他屏幕**（跨显示器；目标屏上落到"当前可见的那个 Space"）。
3. 两者组合：移到"其他屏的其他 Space"。

### 1.2 与 i3 的对应关系

i3 里这三件事分别由不同函数完成，Spool 需要一一对应：

| i3 能力 | i3 实现 | Spool 需要什么 |
| :--- | :--- | :--- |
| 移到另一个 workspace | `con_move_to_workspace`（`src/con.c:1569-1580`）→ `_con_move_to_con`（`src/con.c:1311-1520`） | `workspaceID` 作为一等概念 + 窗口归属迁移 |
| 移到另一个 output（显示器） | `con_move_to_output_name`（`src/con.c:1602-1612`）→ `con_move_to_output`（`src/con.c:1587-1593`） | 显示器枚举 + "目标显示器上当前可见 workspace" 的解析 |
| 按方向移到相邻显示器 | `get_output_next_wrap`（`src/randr.c:225-256`） | 用显示器几何决定相邻关系 |
| 浮动窗口跨屏自动改属 | `floating_maybe_reassign_ws`（`src/floating.c:489-526`） | 浮动窗口矩形变化后重算所属显示器 |

`_con_move_to_con` 里值得照抄的几个细节：

- **移动前先算好"移走之后该聚焦谁"**（`src/con.c:1357-1365`）：`con_descend_focused(source_ws)`，如果它就是要被移走的容器或其后代，改用 `con_next_focused(con)`。
- **跨 output 且是浮动窗口时，要按相对比例搬坐标**（`src/con.c:1388-1396` + `floating_fix_coordinates`），否则窗口会跑到屏幕外。
- **目标 workspace 不可见时不抢焦点**（`src/con.c:1427-1448`）：先记住原焦点，移动后把焦点还原到原 workspace。
- **移动完必须 `tree_flatten` + `ewmh_update_wm_desktop`**（`src/con.c` 尾部）。

### 1.3 平台上必须做的探测（已实测确认可用）

在本机 macOS 上实测（SkyLight 私有符号，`dlopen` + `dlsym` 全部 FOUND）：

| 符号 | 用途 | 实测 |
| :--- | :--- | :--- |
| `SLSMainConnectionID` | 拿主连接 | FOUND |
| `SLSGetActiveSpace` | 当前活动 Space ID | FOUND，返回 `336` |
| `SLSCopySpacesForWindows` | 某窗口所属的 Space 列表 | FOUND |
| `SLSCopyManagedDisplaySpaces` | **每个显示器 → 其所有 Space 及当前 Space** | FOUND，返回结构见下 |
| `SLSMoveWindowsToManagedSpace` | **把窗口移到指定 Space** | FOUND |
| `SLSAddWindowsToSpaces` / `SLSRemoveWindowsFromSpaces` | 增减窗口与 Space 的关联 | FOUND |
| `SLSCopyManagedDisplays` | 显示器列表 | FOUND |
| `SLSManagedDisplayGetCurrentSpace` / `SetCurrentSpace` | 某显示器当前 Space | FOUND |
| `SLSShowSpaces` / `SLSHideSpaces` | 显示/隐藏 Space | FOUND |

`SLSCopyManagedDisplaySpaces` 的实际返回（本机实测，单显示器）：

```text
displays: 1
 display '37D8832A-2D66-02CA-B9F7-8F30A301B230' currentSpace={...ManagedSpaceID = 336; ...}
   space id=1   type=0  (全屏/系统 Space)
   space id=303 type=4  (普通桌面)
   space id=336 type=4  (普通桌面，当前)
```

**关键结论**：`Space` 与 `Display` 的归属关系可以直接从这个字典里读出，**不需要**再靠窗口坐标去猜。这比 i3 的 `get_output_for_con`（沿容器树向上找 `CT_OUTPUT`）更直接，因为 macOS 的 Space 是系统级实体，不属于任何 App 的窗口树。

显示器本身用公开 API 枚举即可（实测本机 1 块内置屏，1470×956）：

```c
CGGetActiveDisplayList(16, ids, &n);
CGDisplayBounds(ids[i]);   /* 全局坐标系，左上原点 */
CGDisplayIsMain(ids[i]);
```

### 1.4 一旦开始做，需要先定的事

1. **Space 的身份**：用 `ManagedSpaceID`（`UInt64`，实测稳定）。不要用序号，序号会随 Space 增删变化。
2. **Spool 的"workspace"概念**：现在只有 `treesBySpace: [UInt64: ContainerTree]`（`TilingCoordinator.swift:14`），没有任何命名/持久化。要支持"移到其他 Space"，至少需要一个 `SpaceID → 名称` 的映射，否则 CLI/IPC 无法指名目标。
3. **"移到其他屏"的目标解析**：是"目标屏当前可见的 Space"（i3 语义，`con_move_to_output`），还是"目标屏上某个指定 Space"？二者都要有，前者是默认。
4. **移动后焦点归属**：i3 的规则是"焦点留在原 workspace"（`src/con.c:1450-1458`）。Spool 要不要一致，需要明确。
5. **隐藏 Space 上的写入是否可行**：i3 可以直接往不可见的 workspace 里塞窗口，因为 X11 窗口一直都在。macOS 上被移到别的 Space 的窗口是否还能被 `AXPosition`/`AXSize` 写入，**未验证**——这是动手前必须先做的最小实验。

### 1.5 现状（为什么现在不做）

- `SpoolCore` 里只有"当前 Space 的树"，跨 Space 的树靠 `treesBySpace` 惰性维护（`TilingCoordinator.swift:14, 19-27`），且**没有**任何把窗口主动搬走的能力。
- `SkyLightBridge` 已经暴露了 `activeSpaceID` / `spacesForWindow` / `isWindow(_:onSpace:)`（`Sources/SpoolKit/OS/SkyLightBridge.swift:36-72`），但**没有**暴露上面 1.3 表里的写入类符号。
- 窗口模型 `Window` 没有 space / display 字段（`Sources/SpoolKit/Models/Window.swift` 全文无 `space`）。

### 1.6 建议的实施顺序

1. 只读层：`SkyLightBridge` 增加 `managedDisplaySpaces()`、`currentSpace(forDisplay:)`、`spaces(forDisplay:)`；`Window` 增加 `spaceIDs`。
2. 显示的抽象：新增 `Display` 领域模型（`DisplayID` + `Rect` + 其所有 `SpaceID` + 当前 `SpaceID`），遵守 AGENTS.md 的"不泄露 `CGRect`/`CGDirectDisplayID`"铁律。
3. 单屏多 Space：`spool move space <id|name>`，只做"把焦点窗口移到另一个 Space 的树里"，暂不动几何。
4. 跨屏：`spool move display <left|right|up|down|name>`，复用 1.2 表里的 `get_output_next_wrap` 逻辑（用显示器矩形判相邻，投影必须重叠）。
5. 最后才做"隐藏 Space 上的几何写入"，并且要先验证 1.4 第 5 条。

---

## 2. 浮动窗口管理（规格已定稿，见 `docs/I3_FLOATING_WINDOWS.md` §9）

需求原话：**需要复刻 i3 管理浮动窗口的行为**；tabbed 与 stacked **不做**。

详细设计与实现规格已定稿，见 [`I3_FLOATING_WINDOWS.md`](./I3_FLOATING_WINDOWS.md) 第 9 节（§9.1–§9.6）。包含扁平 `FloatingLayer` 架构、窗口判定过滤规则、层内与跨层导航语义、带 50ms 轮询与防静默夹取的 move/resize 几何命令、基于 `AXRaise` 的倒序 Z 序管理策略，以及 Backdrop 边界规则。

### 2.1 与本文件第 1 条的交叠点

**浮动窗口跨屏自动改属**（i3 `floating_maybe_reassign_ws`）同时属于两件事：

- 属于浮动窗口管理：窗口被拖出屏幕边界时要改属；
- 属于跨屏迁移：改属的目标是"目标屏当前可见的 Space"。

所以这条应该在第 1 条（跨屏基础能力）完成之后再做，否则要先造一遍同样的目标解析。

---

## 3. 已完成，仅作记录

- **方向聚焦改为 i3 树遍历**（commit `5714920`、`263ac83`）：几何中心算法已整段删除，改为向上冒泡 + 焦点栈 + 四档 `focus_wrapping`。分析文档见 [`I3_FOCUS_DIRECTION_LOGIC.md`](./I3_FOCUS_DIRECTION_LOGIC.md)。
- **明确不做**：tabbed / stacked 布局。

---

## 4. 浮动窗口持焦点时 `layout` 的语义（未决）

### 4.1 现象

`FocusController` 里 `ContainerTree.focusedNodeID` 只跟踪**平铺树内部**的焦点（`Sources/SpoolCore/Focus/FocusController.swift:16`
的注释明确写了这一点）。所以当焦点停在一个浮动窗口上时，`focusedNodeID` 保留的是上一次平铺焦点的节点 ID，
而不是 `nil`。

后果：此刻执行 `spool layout horizontal`，`ContainerTree.setOrientation` 会翻转「上一次平铺焦点」的祖先链 ——
用户看到的是一个他当前没在看的容器被翻转了。

### 4.2 为什么现在不做

三个候选语义各有代价，没有实测数据能判定哪个对：

| 方案 | 行为 | 代价 |
| :--- | :--- | :--- |
| A | 保持现状（翻转上一次平铺焦点） | 用户看不到效果的来源 |
| B | 返回 `noTilingFocus`，什么都不做 | 与 `moveWindow` / `resizeWindow` 的既有 `noFloatingFocus` 对称，但用户可能觉得"命令没反应" |
| C | 先 `focusTiling()` 再翻转 | 副作用太大：`layout` 会改变焦点，违反「布局命令不改焦点」的直觉 |

### 4.3 待定条件

需要先在真实桌面验证：浮动焦点下用户到底期不期待 `layout` 生效。等操作者的「全部功能完成后一次性实测」
（`docs/HANDOVER.md` 第 6 节）那一轮再一起定。

---

## 5. 多屏支持（**卡在硬件**，代码未开工）

队列第 6、7、9 项都属于这一族，全部需要**第二块物理显示器**才能验证。

### 5.1 已实测确认的事实（单屏，`/tmp/report-display-probe.md`）

```
顶层：CFArray，1 个元素（= 显示器数）
显示器字典的 3 个 key：Display Identifier / Current Space / Spaces
本机顶层 Spaces 只有 2 个：id64=1 (type=0, uuid="")、id64=368 (type=4, uuid="1144E751-...")
嵌套（不算顶层 Space）：WallSpace 里 id64=369 type=6；TileSpaces 里 id64=370 type=5
```

**ID 空间已确认统一**：`SLSGetActiveSpace` 返回的值 == `Current Space["id64"]` ==
`SLSCopySpacesForWindows` 返回的 space id。所以 `SpaceID(UInt64)` 能同时用于三条路径。

`Display Identifier` 与 `CGDirectDisplayID` 可双向映射（公开 API）：
`CGDisplayCreateUUIDFromDisplayID(1)` 转出的字符串与 `Display Identifier` **逐字相等**。

### 5.2 未验证的 4 项（**没有多屏就测不出来**）

1. 多屏时顶层 `CFArray` 的**排序规则**（按 `CGMainDisplayID` 优先？按端口顺序？）
2. **副屏默认 Space 的 `uuid`** 是否也为空字符串（本机单屏无法判断）
3. 多屏时 **`SLSGetActiveSpace` 返回哪块屏**的 Space（键盘焦点所在屏？鼠标所在屏？）
4. 屏幕**拔插**时原属该屏的 Spaces 如何迁移 / collapse（plist 里有 `Collapsed Space` 机制）

### 5.3 因此剩下的三项都没做

| 队列序 | 任务 | 为什么没做 |
| :--- | :--- | :--- |
| 6 | `SpaceTrees` 按 Display 分组 | 分组键需要 5.2 第 1 项；不知道排序就无法判断「哪块屏是主屏」 |
| 7 | `adoptSpace` 播种逻辑修复 | 需要 5.2 第 3 项；不知道「活跃 Space 属于哪块屏」就无法正确播种 |
| 9 | 跨屏 / 跨 Space 迁移 | 依赖 6、7 |

**在这些事实未知的情况下实现，只能靠猜。** 而这三项的失败模式都是「抢别的屏的窗口」这类
用户很难自己归因的问题。宁可等硬件。

### 5.4 拿到多屏硬件后该按什么顺序做

1. 先重跑一次 `/tmp/report-display-probe.md` 那份探测，把 5.2 四项填上
2. 再做队列 6（`Display`/`DisplayID` 类型已经合并了，`SpaceTrees` 的 key 改成 `(DisplayID, SpaceID)`）
3. 然后队列 7（`adoptSpace` 只接管属于当前 Display 的窗口）
4. 最后队列 9（跨屏迁移，见本文件第 1 条）
