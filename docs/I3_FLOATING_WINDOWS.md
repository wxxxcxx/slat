# i3wm 浮动窗口管理机制（参考实现）

本文档整理上游 i3wm 如何管理浮动窗口（floating window）与浮动窗口上的导航，作为 Spool 复刻的参照。
第九节给出已定稿的 Spool 浮动窗口规格与设计结论（架构、判定、导航、几何、Z 序与 Backdrop）。

- 上游版本：i3 `next` 分支，commit `8a97b0feaf1aefc1a3a9828c29df8d540344f741`。
- 行号均指该 commit。`src/`、`include/` 是 i3 源码目录，**不是**本仓库的 `Sources/`。
- 方向聚焦在树内的算法见 [`I3_FOCUS_DIRECTION_LOGIC.md`](./I3_FOCUS_DIRECTION_LOGIC.md)；本文只讲浮动窗口相关的部分。

---

## 0. 一句话结论

i3 的浮动窗口**不是"不管理的窗口"**，而是一等公民：

- 每个浮动窗口被包进一个专用的 `CT_FLOATING_CON` 容器，挂在**工作区**下（不只是叶子的兄弟关系），进 `workspace->floating_head` 链表；
- 大小位置由 i3 自己算（初始几何、尺寸约束、居中、越界修正），用户可用 `floating_modifier` + 鼠标拖动/缩放，i3 写回 `Rect`；
- 方向键在浮动窗口之间只做**左/右按 `floating_head` 顺序轮转**，上下键无效；被聚焦时自动提到浮动栈顶；
- 浮动窗口**跨屏拖动会自动改属**到目标显示器上当前可见的工作区（`floating_maybe_reassign_ws`）。

---

## 1. 什么时候一个窗口变成浮动的（`src/manage.c:461-531`）

i3 在映射（map）新窗口时一次性判定 `want_floating`。触发条件（任一成立）：

| 判据 | 源码位置 | 说明 |
| :--- | :--- | :--- |
| `_NET_WM_WINDOW_TYPE` 是 DIALOG / UTILITY / TOOLBAR / NOTIFICATION / SPLASH | `src/manage.c:463-467` | 有这些 atom 就是浮动 |
| `_NET_WM_STATE_MODAL` | `src/manage.c:468` | 模态对话框 |
| `min_width == max_width && min_height == max_height` | `src/manage.c:469-471` | **固定尺寸窗口**（不可调整大小） |
| `_NET_WM_DESKTOP == 0xFFFFFFFF` | `src/manage.c:481-486` | 置为 sticky（跟随所有工作区）并浮动 |
| 有 `transient_for`，或 `leader` 指向另一个已管理窗口 | `src/manage.c:491-497` | 子窗口 / 弹出窗口 |

反例：`dock` 类型**永不**浮动（`src/manage.c:511-513`）。

判定后调用 `floating_enable(nc, automatic=true)`，成功则把 `con->floating` 置为 `FLOATING_AUTO_ON`（`src/manage.c:528-532`）。

### 1.1 四态浮动标志（`include/data.h:786-793`）

```c
enum {
    FLOATING_AUTO_OFF = 0,   /* 应用/规则说它不该浮动 */
    FLOATING_USER_OFF = 1,   /* 用户显式取消浮动 */
    FLOATING_AUTO_ON  = 2,   /* 应用/规则让它浮动 */
    FLOATING_USER_ON  = 3    /* 用户显式让它浮动 */
} floating;
```

**顺序本身就是语义**：判"是否浮动"一律用 `con->floating >= FLOATING_AUTO_ON`（`src/con.c:668-671` 的 `con_is_floating`）。用户的选择（`*_USER_*`）可以覆盖应用的自动判定，之后应用再来通知也改不回去。

---

## 2. 进入浮动：`floating_enable`（`src/floating.c:232-352`）

按顺序做九件事，每一步都有明确的理由：

1. **提前算出焦点栈插入位**（`src/floating.c:252-278`）。
   若该容器当前**不是**焦点，要先在 workspace 的 `focus_head` 里给它预留一个位置：向上找到"工作区的直接子容器" `ancestor`，沿路记录这次是不是一直走焦点栈第一支（`focus_before_parent`）。
   - 走了第一支 → 插在 `TAILQ_PREV(ancestor)` 之后；
   - 否则 → 插在 `TAILQ_NEXT(ancestor)` 之前。
   注释解释了原因：不能直接沿用 `ancestor` 的位置，因为它可能在浮动化之后被销毁（空容器会被关闭）。

2. **从原父容器摘下来**（`src/floating.c:281-282`）：`con_detach(con)` + `con_fix_percent(原父容器)`。

3. **新建包裹容器** `nc`（`src/floating.c:284-296`）：类型 `CT_FLOATING_CON`，父节点直接设为 workspace，**先插进 `ws->floating_head` 头部**。注释说明为什么必须立刻插：否则工作区可能被判为空而被销毁。

4. **把 `nc` 插进 workspace 的 `focus_head`**（`src/floating.c:298-309`）：位置用第 1 步算出的占位符。

5. **空父容器回收**（`src/floating.c:311-321`）：原父容器若无子节点且是 `CT_CON`/`CT_FLOATING_CON`，直接 `tree_close_internal(parent, DONT_KILL_WINDOW)`。

6. **确定初始 `Rect`**（`src/floating.c:329-340`）：优先用原容器的 `geometry`；若为全 0（说明原来是分割容器），则把子节点几何**横向求和、纵向取最大**。

7. **把 `con` 挂进 `nc`**（`src/floating.c:342-346`）：`nc->nodes_head` 与 `nc->focus_head` 各插入，`con->parent = nc`，`con->percent = 1.0`，`con->floating = FLOATING_USER_ON`。

8. **按边框与约束修正尺寸**（`src/floating.c:352-370`）：
   - 扣掉 decoration 的 `con_border_style_rect`，加上 X11 border 宽度；
   - 调 `floating_check_size(nc, prefer_height=false)`。

9. **位置兜底与跨屏修正**（`src/floating.c:372-404`）：
   - 若 `(0,0)`（GIMP 色板这类客户端会这样）：有 `leader` 就居中覆盖在 leader 上，否则居中于工作区；
   - 若矩形落在**错误的显示器**上：先用 `floating_fix_coordinates` 按相对比例搬过去，仍不对则居中于工作区。

最后 `render_con(nc)`、必要时 `con_activate(con)`、`floating_set_hint_atom(nc, true)`、发 `"floating"` IPC 事件。

---

## 3. 退出浮动：`floating_disable`（`src/floating.c:419-452`）

```c
Con *tiling_focused = con_descend_tiling_focused(ws);
if (tiling_focused->type == CT_WORKSPACE) {
    /* 工作区里没有平铺窗口：直接作为 workspace 的子节点挂回去 */
    Con *parent = con->parent;
    con_detach(con);
    con->parent = NULL;
    tree_close_internal(parent, DONT_KILL_WINDOW, true);
    con_attach(con, tiling_focused, false);
    con->percent = 0.0;
    con_fix_percent(con->parent);
} else {
    /* 有平铺窗口：插到"最后聚焦的平铺容器"之后 */
    insert_con_into(con, tiling_focused, AFTER);
}
con->floating = FLOATING_USER_OFF;
```

关键点：回到平铺时**贴着最后一个聚焦的平铺容器**，不是回到"原来的位置"（那个位置可能早没了）。

---

## 4. 尺寸与位置约束：`floating_check_size`（`src/floating.c:76-230`）

按顺序施加，每一层都能覆盖前一层：

1. **客户端尺寸提示**（ICCCM）：`min_width`/`base_width` 互为主备，`max_width`/`max_height` 上限。
2. **宽高比**（`min_aspect_ratio` / `max_aspect_ratio`）：仅在全屏之外生效；`prefer_height` 决定优先贴合哪一边。
3. **尺寸增量**（`width_increment` / `height_increment`）：向整数倍对齐。
4. **配置的合理上下限**：
   - `floating_minimum_width/height`，值为 `0` 表示使用内置合理值 **75 × 50**（`src/floating.c:79-80`），值为 `-1` 表示不施加；
   - `floating_maximum_width/height`，`0` 表示"所有显示器尺寸之和"，`-1` 表示不施加。

注意所有运算都先减掉边框矩形、算完再加回来，因为 `render_con()` 是按外框反推的。

---

## 5. 浮动窗口上的导航

### 5.1 方向键：只有左/右，按 `floating_head` 顺序（`src/tree.c:528-546`）

```c
if (con->type == CT_FLOATING_CON) {
    if (orientation != HORIZ) {
        /* up/down does not change floating containers */
        return NULL;
    }
    Con *next = previous ? TAILQ_PREV(con, floating_head, floating_windows)
                         : TAILQ_NEXT(con, floating_windows);
    if (!next) {  /* 到边无条件回环，不看 focus_wrapping */
        next = previous ? TAILQ_LAST(&(parent->floating_head), floating_head)
                        : TAILQ_FIRST(&(parent->floating_head));
    }
    return next;
}
```

三个硬性事实：

- **`focus up` / `focus down` 在浮动窗口上永远返回 `NULL`** —— 不响铃、不移动。**不是**"按位置找上下"，是根本不支持。
- 左右切换**按 `floating_head` 链表顺序**，与屏幕上的实际左右位置**无关**。把窗口拖到另一边不改变链表顺序。
- 回环**无条件生效**，受 `focus_wrapping` 影响的只有平铺分支。

### 5.2 聚焦即置顶（`src/tree.c:616-627` + `src/floating.c:478-482`）

```c
/* tree_next 里：把目标浮动窗口"提到"浮动栈尾，保持其余相对顺序 */
while (TAILQ_LAST(&(parent->floating_head), floating_head) != next) {
    Con *last = TAILQ_LAST(&(parent->floating_head), floating_head);
    TAILQ_REMOVE(&(parent->floating_head), last, floating_windows);
    TAILQ_INSERT_HEAD(&(parent->floating_head), last, floating_windows);
}
```

这是**循环旋转**，不是排序：只有目标挪到最后，其他兄弟的相对次序不变。

`con_activate` → `con_raise` → `floating_raise_con`（`src/floating.c:478-482`）做的是同一件事的简单版（`TAILQ_REMOVE` + `TAILQ_INSERT_TAIL`）。

### 5.3 `focus parent` / `focus child` 跳过浮动容器（`src/tree.c:386-429`）

- `level_up`：若父容器是 `CT_FLOATING_CON`，**直接跳到祖父**（工作区），不停在浮动容器上：
  ```c
  if (focused->parent->type == CT_FLOATING_CON) {
      con_activate(focused->parent->parent);
      return true;
  }
  ```
- `level_down`：焦点栈顶若是 `CT_FLOATING_CON`，**再往下取一层**到实际窗口（`src/tree.c:415-425`）。

原因：`CT_FLOATING_CON` 是纯包装容器，用户不该"聚焦到包装层"。

### 5.4 `focus floating` / `focus tiling` / `focus mode_toggle`（`src/commands.c:1365-1399`）

遍历 workspace 的 `focus_head`，取第一个类型匹配的容器，`con_activate_unblock(con_descend_focused(current))`。

`mode_toggle` 的判定用 `con_inside_floating(focused)`（`src/con.c:694-712`）—— 注意是**"是否在浮动容器内部"**，不是"自己是不是浮动容器"。

---

## 6. 鼠标：拖动与缩放

### 6.1 拖动标题栏 → `floating_drag_window`（`src/floating.c:594-636`）

- 先 `tree_render()`，让窗口在拖动开始前就置顶；
- 记住初始 `Rect`，`DRAG_REVERT` 时整段回滚（`floating_reposition(con, initial_rect)`）；
- 拖动回调（`src/floating.c:571-592`）逐帧改 `rect`、`render_con`、`x_push_node`，然后**每次移动都调 `floating_maybe_reassign_ws`** 检查是否跨过显示器边界；
- 跨屏时 `x_set_warp_to(NULL)`，避免拖动过程中指针被抢走。

### 6.2 缩放 → `floating_resize_window`（`src/floating.c:697-752`）

- 按抓取的角（`BORDER_LEFT/TOP`）决定增量的正负；
- `proportional` 时按原始宽高比调整；
- 每次改完都过 `floating_check_size`；
- 非右下角抓取时要同时平移 `x`/`y`，保证对角不动。

---

## 7. 跨屏：浮动窗口会自动改属（`src/floating.c:489-526`）

```c
bool floating_maybe_reassign_ws(Con *con) {
    Output *output = get_output_from_rect(con->rect);   /* 用窗口矩形找显示器 */
    if (!output) return false;
    if (con_get_output(con) == output->con) return false;   /* 没跨屏 */

    Con *content = output_get_content(output->con);
    Con *ws = TAILQ_FIRST(&(content->focus_head));      /* 目标屏当前聚焦的工作区 */
    Con *needs_focus = con_descend_focused(con);
    if (!con_inside_focused(needs_focus)) needs_focus = NULL;
    con_move_to_workspace(con, ws, false, true, false);
    if (needs_focus) { workspace_show(ws); con_activate(needs_focus); }
    return true;
}
```

这是 i3 里**唯一**一处"窗口因为几何位置而自动改属工作区"的地方，只对浮动窗口生效。平铺窗口永远不会因为移动而换工作区（它根本不能自由移动）。

`x_set_warp_to` 在拖动路径里被显式置 `NULL`，所以改属不会把鼠标拉走。

---

## 8. Sticky（跨工作区跟随）与 Scratchpad

- **sticky**：`_NET_WM_DESKTOP == 0xFFFFFFFF` 或用户命令设置。`output_push_sticky_windows`（`src/output.c:87-123`）在每次 `workspace_show` 后把 sticky 浮动窗口搬到新可见的工作区，`ignore_focus` 由"它原本是不是焦点"决定。
- **scratchpad**：一个内部工作区 `__i3_scratch`，窗口挪进去即"藏起来"。`scratchpad_state` 三态（`include/data.h:803-810`）：`NONE` / `FRESH`（刚放进去，还没被用户改过大小位置，因此仍可自动居中）/ `CHANGED`（用户动过，不再自动居中）。任何一次拖动或缩放都会把 `FRESH` 打成 `CHANGED`（`src/floating.c:626-629`、`724-727`、`768-770`）。

---

## 9. 定稿规格：Spool 浮动窗口架构设计与实现规范

经过多轮实测验证与技术选型，Spool 浮动窗口机制正式放弃早先的"接管全套装饰层"或"侵入平铺树"方案，定稿为**独立浮动层 + 统一焦点所有权 + Accessibility 精确控制**的轻量健壮架构。实现者应严格对照本规格实现，不得引入未经实测检验的额外抽象。

### 9.1 最终形态

系统核心架构定稿为正交解耦的三元组：

```text
ContainerTree（零改动，纯平铺）
    +
FloatingLayer（扁平 [WindowID] 列表，不进树，无 parent/child）
    +
FocusOwner（单一真相源的枚举：.tiling(UUID) | .floating(WindowID)）
```

#### 架构裁决：为什么不做以下三件事

1. **浮动窗口绝不进入 `ContainerNode`**
   - **依据**：`ContainerNode`（`Sources/SpoolCore/Tree/ContainerNode.swift`）为带关联值的递归枚举（`.leaf` 与 `.split`）。全仓在 `Sources/` 下共有 **35 处**针对 `ContainerNode` 的模式匹配解构（16 处 `case .leaf`、19 处 `case .split`；按文件分布：`ContainerNode.swift` 26 处、`ContainerTree.swift` 7 处、`TilingCoordinator.swift` 2 处）。
   - 若引入第三种枚举值（如 `case .floating`），则核心几何运算纯函数 `computeLayout(in:gap:)`（`ContainerNode.swift:216-278`）必须长出"此节点不算几何 / 不占空间"的例外分支。这直接破坏了 `computeLayout` 必须为树中全部容器计算几何、返回完备 `[UUID: Rect]` 的不可变契约。
2. **浮动链绝不做成平铺树根的特殊子节点**
   - **依据**：实测表明，若将浮动窗口集合包装为一个特殊节点挂在根节点下（例如 `hsplit[平铺A, 浮动组[浮动99]]`），在执行方向键焦点切换时会发生**致命的跨层穿透**——当屏幕上仅存在**唯一的**平铺窗口 A 时，用户按下 `right` 键焦点会强行跳出平铺层落到浮动窗口 99 上。
   - 即使为浮动组指定权重 `ratio = 0` 也无法阻止跨层穿透，因为在焦点树导航算法中，拓扑结构的父子/兄弟可达性与几何布局占位是完全独立的。
   - 同时，i3 自身的树遍历也是绝对不跨层的：在 `src/tree.c:548-557` 中，平铺同级遍历只严格沿 `nodes_head` 链表检索；而在 `src/tree.c:528-546` 中，浮动遍历只沿 `floating_head` 链表检索，两者结构完全隔离。
3. **不做 tabbed / stacked 布局**
   - **依据**：`SplitOrientation`（`Sources/SpoolCore/Tree/ContainerNode.swift:6-17`）只有 `.horizontal` 与 `.vertical` 两个取值，`computeLayout`（`ContainerNode.swift:216-278`）也只实现这两种分支，仓库里不存在 tab 渲染组件。这是操作者明确决定不做的范围，不是待补的缺口。

---

### 9.2 浮动窗口判定规则

当前 `TilingCoordinator.swift:815-830` 中的 `isManagedWindow` 采取了激进的过滤：`guard window.isStandardWindow else { return false }`，并将不可调整尺寸的小窗口全部丢弃。

#### 实测入口缺陷
**实测事实记录**：`SpoolKit.visibleWindows()`（`Sources/SpoolKit/SpoolKit.swift:37-39`）内部调用 `WindowEnumerator.enumerateVisibleWindows()`（`Sources/SpoolKit/WindowManager/WindowEnumerator.swift:63-81`），此处硬编码了 `WindowFilterOptions.standardVisible`，其判定条件包含 `!window.isStandardWindow`（底层校验 Accessibility 属性 `subrole == "AXStandardWindow"`）。
因此，**系统对话框和浮动面板在窗口枚举入口处就已经被物理过滤丢弃了**，并非在协调器策略层决定不管理。必须在 `WindowEnumerator` 中新建包含"在屏上 + 非标准普通窗口"的过滤档位。

#### 分级函数的唯一裁决顺序

**这是规范，不是示意。实现必须与此逐行一致；任何偏差都要在审查中拦下。**

判定分两级。第一级只看不产生跨进程往返的属性（`layer`、`subrole`、`size`、`isOnScreen`、`isMinimized`），第二级才问 AX。

```swift
enum WindowClass {
    case ignored      // 不纳管：既不进平铺也不进浮动
    case tiled        // 进 ContainerTree
    case floating     // 进 FloatingLayer
}

// 第一级：纯本地判定，可每 tick 调用，零 AX 往返。
// 返回 nil 表示"还判断不了，需要第二级问一次 AX"。
func classify(_ w: Window) -> WindowClass? {   // nil = 还判断不了，需要第二级
    // ① 层级：只接受 .normal(= CG layer 0)。
    //    Finder 桌面是 .desktop，菜单是 .mainMenu，dock 是 .dock —— 全部在这里挡掉。
    guard w.layer == .normal else { return .ignored }

    // ② 状态失效
    if w.isMinimized || w.isFullScreen { return .ignored }
    if let app = NSRunningApplication(processIdentifier: w.pid.rawValue), app.isHidden { return .ignored }
    guard w.isOnScreen else { return .ignored }

    // ③ 按 subrole 分流。注意：subrole == nil 与 subrole == "" 视为同一情形，
    //    不得沿用 Window.isStandardWindow 的 fallback（见下方细则第 1 条）。
    switch w.subrole {
    case "AXStandardWindow":
        return nil                    // 候选平铺，需要第二级确认可调整大小
    case "AXDialog", "AXSystemDialog":
        return .floating              // 对话框直接浮动，不需要第二级
    case nil, "":
        return nil                    // 未知 subrole：交给第二级，默认按浮动处理
    default:
        return .floating              // AXUnknown / AXSheet / AXFloatingWindow 等一律浮动
    }
}
```

```swift
// 第二级：只有第一级返回 nil 时才进来，需要一次 AX 往返。
// 结果必须缓存，不得每 tick 重算（见下方"性能红线"）。
func resolve(_ recorded: CachedWindow) -> WindowClass {
    if let settled = classify(recorded.window) { return settled }

    // 走到这里说明 subrole 是 AXStandardWindow 或 nil/空。
    let sizeIsSettable = recorded.isResizableCached   // AXUIElementIsAttributeSettable(kAXSizeAttribute)

    // 硬性规定：subrole 为空一律浮动，无论 AX 怎么说。
    if recorded.window.subrole == "AXStandardWindow", sizeIsSettable {
        return .tiled
    }
    return .floating
}
```

#### 三条必须遵守的细则

1. **`subrole == nil` 一律不得判为 `.tiled`。** 这是硬性规定。理由：`Window.isStandardWindow`（`Sources/SpoolKit/Models/Window.swift:101-107`）在 `subrole == nil` 时会回退到 `layer == .normal && 宽高 > 50`，任何大尺寸的无 subrole 窗口都会因此被判成"标准窗口"。实测确认这个回退会把 Finder 一类窗口误判（`Finder.(nil) std=true`）。**实现时不要调用 `isStandardWindow` 做分类判断**，只调用上面的 `classify`。

2. **`isResizable` 每次调用都是一次跨进程 AX 往返。** `Window.isResizable`（`Window.swift:156-159`）内部走 `resolveAXElement()`（`Window.swift:68-81`）遍历该 App 的全部 AX 窗口做 ID 匹配，最后发一次 `AXUIElementIsAttributeSettable`。它**不是**廉价谓词。
   - **性能红线**：分类结果必须缓存到 `FloatingLayer` / 平铺树的旁挂表里，按 `WindowID` 索引，只在窗口首次出现、`subrole` 变化、或 `AXSize` 可写性变化时重算。
   - **禁止**在 `syncWindows`（每 0.3 秒）里对每个窗口重算。

3. **AX 解析失败时按 `.floating` 处理，不要按 `.tiled`。** 现有 `Window.isResizable` 在 `resolveAXElement()` 返回 nil 时 `return true`（`Window.swift:157`），这个默认值对"能不能平铺"是危险的反向默认：AX 不可达的窗口会被判成可调整 → 塞进平铺树 → 之后所有几何写入都失败。分类函数必须显式区分"AX 说可写"和"AX 没回答"，后者归浮动层（浮动层不做几何接管，失败无害）。

---

### 9.3 导航语义规范

导航规则严格对齐 i3wm，同时体现 Spool 扁平架构下的语义裁决：

- **浮动层内左右导航（`focus left / right`）**：
  - 当当前焦点属于浮动窗口时，`focus left` / `focus right` 仅沿 `FloatingLayer.order` 顺序向前或向后循环。
  - 到达首尾边界时**无条件回环（Unconditional Wrapping）**，不受全局 `focus_wrapping` 开关的影响（完全对齐 i3 上游实现 `src/tree.c:528-546`：边界处直接取 `TAILQ_FIRST` 或 `TAILQ_LAST`）。
- **浮动层内上下导航（`focus up / down`）**：
  - 当当前焦点属于浮动窗口时，触发 `focus up` / `focus down` **一律不响应（no-op，静默返回）**。对齐 i3wm 原生行为（`src/tree.c:530-532` 中 `if (orientation != HORIZ) return NULL;`）。浮动层是扁平线性列表，没有二维空间拓扑，绝不根据屏幕坐标猜测上下。
- **方向键绝对不跨层（No Cross-Layer Traversal via Directional Keys）**：
  - 平铺窗口导航严格按平铺容器树的 `nodes_head` 算法走，浮动窗口导航严格按 `order` 走，两者互不可达、无交叉穿透。
- **显式层级切换命令（`focusFloating()` / `focusTiling()`）**：
  - 提供显式切层控制（对齐 i3 的 `focus floating` / `focus tiling`，`src/commands.c:1365-1399`）：
    - `focusFloating()`：若浮动层非空，焦点转移到 `FloatingLayer.order[0]`，即**最近使用（MRU）**的那个浮动窗口。语义与 i3 一致：`cmd_focus_window_mode`（`src/commands.c:1380-1389`）遍历工作区的 `focus_head` 取**第一个**类型匹配的容器，而 `focus_head` 的队首就是 MRU。**不是"列表里的第一个"，也不是"最左边那个"。**
    - `focusTiling()`：若平铺树非空，焦点转移到平铺树当前的 `focusedNodeID`；若它为空则取 `root.allLeaves().first`。语义同样与 i3 `src/commands.c:1380-1389` 对齐（取平铺层 `focus_head` 队首）。
- **跳出浮动层（`focusParent`）**：
  - 焦点在浮动窗口上时，执行 `focusParent` 会**直接跳回平铺树根节点**（`focusOwner = .tiling(tree.root.id)`）。
  - **与 i3 的差异说明**：i3 中浮动窗口外包裹着 `CT_FLOATING_CON` 容器，其 `focus parent` 是跳到祖先工作区 workspace（`src/tree.c:386-429`）；Spool 采用无包装层的扁平 `FloatingLayer`，因此将 `focusParent` 赋予"从浮动层脱离、回到平铺树根"的直接语义。

---

### 9.4 几何命令（move / resize）

为浮动窗口新增的键盘几何移动与缩放命令规范：

#### 一次性增量语义（Atomic Increments）

每次按键读当前 `AXPosition` / `AXSize`，加/减固定步进，写回。连按三次 = 三次独立步进。

**定值（不留选择余地）：**

| 项 | 值 |
| :--- | :--- |
| move 步进 | **20 px**，每次按键在对应轴上 ±20 |
| resize 步进 | **20 px**，每次按键把宽/高 ±20（左上方向为 −20，右下方向为 +20） |
| 坐标系 | **AX 屏幕左上原点**（X 右增、Y 下增），与 `AGENTS.md` §3.3 的坐标系约定一致。`Window.move(to:)` / `Window.resize(to:)` 已经按这个坐标系工作 |
| 基准值 | 每次按键**重新读**当前几何作为基准，不用缓存值。这是"按一下动一下"成立的前提 |

#### 三层严谨判定流程（实测提炼）

macOS Accessibility 属性写入存在静默假成功与异步延迟，必须实施严格的三层检验。

**注意 move 与 resize 探的是两个不同属性，不能混用：**

| 命令 | 必须探的属性 | 依据 |
| :--- | :--- | :--- |
| move | `AXPosition` | 实测有窗口 `AXPosition` 可写但 `AXSize` 不可写（Chrome 细条：pos=✅ size=❌）。若 move 去探 `AXSize`，会把本来能移动的窗口挡掉 |
| resize | `AXSize` | 同上表反向，也存在只能 resize 不能 move 的窗口 |

1. **入口先探对应属性是否可写**：
   - move 探 `AXUIElementIsAttributeSettable(element, kAXPositionAttribute)`；
   - resize 探 `AXUIElementIsAttributeSettable(element, kAXSizeAttribute)`；
   - 不可写则**静默退出**，不发起写入。
2. **写入后必须读回校验**：
   - `AXUIElementSetAttributeValue` 即使返回 `rc = 0`（`kAXErrorSuccess`），窗口物理尺寸也可能完全未动！
   - **实测证据**：针对 Finder 桌面窗口执行尺寸修改，API 返回 `rc = 0`，请求从 `1470×956` 改为 `1410×896`；后续在 1 秒内执行 20 次密集轮询，窗口尺寸**一次都没有改变**，恒定为 `1470×956`。
3. **三种结局明确分支处理**：
   - **完全未动（静默）**：读回数值与原数值相同，视为系统锁定或只读，静默放弃并恢复状态；
   - **受限夹取（Clamped）**：数值发生变化但未达到目标值（被 App 自身 `minSize`/`maxSize` 截断），将内部记录更新为夹取后的实际生效值；
   - **精确生效（Exact Match）**：读回数值与请求目标值完全一致。

#### 读回必须轮询（异步生效延迟）
- **实测生效延迟在 50ms – 55ms 之间**。写入后若立即同步执行单次读回，会读到旧坐标而误判为写入失败。必须设置一个带超时（如 100ms）的短暂轻量轮询检测实际生效。

#### 静默夹取陷阱（Silent Clamping）
- macOS WindowServer 对尺寸的夹取具有单轴静默性：
  - **实测证据 1**：对 DBX 窗口请求 `(800, 2000)`，返回 `rc = 0`，实际生效为 `(900, 922)`——宽度被自身最小宽度限制截断在 900（完全未动），高度被屏幕工作区夹取在 922；
  - **实测证据 2**：对 DBX 窗口请求 `(5000, 5000)`，返回 `rc = 0`，实际生效为 `(5000, 922)`——宽度生效（允许超屏延伸至 5000），高度被可用高度截断在 922。
  - **铁律**：同一请求中一个轴精确生效、另一个轴被静默夹取，`rc` 依然返回 0。因此绝对不能信任 `rc == 0`，必须以轮询读回的几何数值为准。

#### 窗口能力分级实测表

| 窗口 | `AXPosition` | `AXSize` | 实测结果 |
| :--- | :---: | :---: | :--- |
| TextEdit `AXDialog` | ✅ | ✅ | move 到 `(186, 112)` 精确成功；resize 到 `(646, 548)` 精确成功 |
| Chrome `AXUnknown` 细条 | ✅ | ❌ | （未复现该窗口；通过 `AXUIElementIsAttributeSettable` 预测为不可写） |
| Finder 桌面 | ❌ | ❌ | API 返回 `rc = 0` 但几何完全未变 |

---

### 9.5 Z 序管理（更正历史错误结论）

> [!CAUTION]
> **重要更正声明**：
> **必须明确指出：本文档早先关于"macOS 浮动窗口无法压在平铺窗口之上"的结论是完全错误的！**
> 早先错误的原因在于当时仅仅测试了私有接口 `SLSOrderWindow`。在 macOS 上控制窗口 Z 序的正确做法是调用 Accessibility API 的 **`AXRaise`（`kAXRaiseAction`）**。

#### macOS 窗口分层的物理结构
macOS WindowServer 的窗口栈存在严格的**两层结构**：
- **第 1 层：前台 App 窗口层**：当前活跃的前台应用程序（`NSWorkspace.shared.frontmostApplication`）的所有窗口，整体在所有后台 App 之上；
- **第 2 层：后台 App 窗口层**：所有后台应用程序的窗口，在后台栈内部可以自由调整 Z 序，但**永远无法超越第 1 层的前台 App**。
- **关键概念辨析**：必须严格区分 **前台 App（Frontmost Application）** 与 **焦点窗口（Focused Window）**。焦点窗口必定属于前台 App，但前台 App 可以同时打开多个窗口（其中仅有一个获取当前键盘焦点）。

#### 实测证据（三次独立实验）
1. **跨 App 后台窗口抬升真实生效**：对处于后台的窗口 DBX 执行 `AXRaise`，其在后台栈中的位置从第 5 位跳至第 1 位，API 返回 `rc = 0`，物理层级真实改变；
2. **操作可重复且具有持久性**：交替执行 `raise TextEdit` → `raise DBX` → `raise TextEdit`，每次均能稳定互换二者的上下覆盖顺序；调用后休眠 3 秒再次观察，层叠顺序稳定不变，未被系统自动回退；
3. **同 App 内部精准指定窗口**：TextEdit 同时打开两个窗口，仅对位于后台的那个 TextEdit 窗口执行 `AXRaise`，只有该窗口提升至 index 1，同 App 的另一个窗口依然保持在 index 4。
- **硬边界实测记录**：在前台应用为 "System Settings" 时对后台应用 TextEdit 执行 `AXRaise`，TextEdit 窗口最高提升至 **index 1**（后台窗口最顶层），**绝不可能达到 index 0**（越过当前前台应用窗口）。

#### Spool 实现策略
- 维护 `FloatingLayer.order` 作为用户意图的 Z 序拓扑；
- **倒序抬升机制**：每次焦点变化后，对 `FloatingLayer.order` 列表**倒序**遍历调用 `AXRaise`。因为每次 `AXRaise` 都会将目标窗口插入到最前方（index 1），倒序遍历抬升后，能确保最终视觉呈现出正确的正序层叠关系；
- 统一使用现有的 `Window.raise()` 方法（`Sources/SpoolKit/Models/Window.swift:297-302`，底层执行 `AccessibilityBridge.performAction(kAXRaiseAction as CFString, on: element)`）；
- **坚决弃用 `SkyLightBridge.orderWindow`**：
  - 实测证明 `SkyLightBridge.orderWindow`（`Sources/SpoolKit/OS/SkyLightBridge.swift:177-190`，底层调用 `SLSOrderWindow`）对第三方进程窗口调用一律返回拒绝错误 `rc = 1000`，对自有进程窗口是静默 no-op。
  - 该函数目前在全仓中为**零调用方**，应在文档中明确标注"仅限自有窗口可用（第三方窗口无效）"，并在后续重构中直接废弃。

---

### 9.6 Backdrop 聚焦气泡规则

- **移除过时的隐藏判断**：
  - 彻底移除 `TilingCoordinator.swift:535` 中的「窗口数 ≤ 1 时隐藏」（`if tree.allWindowIDs.count <= 1 { backdropWindow.hide(); return }`）。单平铺窗口场景下同样需要 Backdrop 衬底以保持视觉一致性；
- **保留的遮罩隐藏规则**：
  - 全屏 Space 时隐藏（`isCurrentSpaceFullScreen == true`）；
  - 全屏窗口时隐藏；
- **"Backdrop 只对平铺生效"必须显式实现，不是天然成立的**：
  - `tree.focusedNode` 是从 `focusedNodeID` 派生出来的（`Sources/SpoolCore/Tree/ContainerTree.swift:56-59`：`guard let focusedNodeID else { return nil }; return root?.findNode(by: focusedNodeID)`）。它**不会**因为焦点切到浮动层就自己变成 `nil`——`focusedNodeID` 仍然指着上一个平铺容器。
  - 因此必须显式加一层判断：**焦点归属为 `.floating` 时直接 `backdropWindow.hide()` 并返回**，放在现有 `guard let focusedNode = tree.focusedNode`（`TilingCoordinator.swift:529-532`）**之前**。
  - 换句话说，"焦点在浮动时 `focusedNode` 为 nil"是一个需要靠代码保证的前提，不是一个可以依赖的既有事实。按"天然成立"去实现，会看到气泡停在旧平铺窗口上不动。
- **几何实测澄清：气泡绝不会被屏幕边缘裁切**：
  - 依据 `LayoutConfig.swift:156`，扩散配置为 `backdropSpread = gap / 2.0`。
  - 在默认配置 `padding = 12, gap = 12` 下，扩散宽度 `spread = 6`。
  - 平铺窗口容器分布区间为 `[12, 1458]`，外扩后的气泡绘制区间为 `[6, 1464]`，屏幕物理边界为 `[0, 1470]`，**四周均留有 6px 的安全余量**。
  - 只有在用户自定义了极端配置 `gap > 2 * padding` 时气泡才会贴边。默认及常规配置下绝无屏幕裁切问题。

---

### 9.7 与现有代码的接缝（实现者必读）

这一节列出"改哪里、必须一起改什么、哪些地方碰到了会出事"。**跳过任何一条都会导致可观察的故障**，不是可选优化。

#### 9.7.1 第一个炸弹：`syncWindows` 会把浮动窗口反复插回平铺树

`Sources/SpoolCore/TilingCoordinator.swift:239-260`：

```swift
let currentWindows = SpoolKit.visibleWindows().filter { isManagedWindow($0) }
let currentIDs = Set(currentWindows.map { $0.id })
let managedIDs = Set(tree.allWindowIDs)              // ← 只包含平铺树里的窗口
...
let newIDs = currentIDs.subtracting(managedIDs)      // ← 浮动窗口永远落在这个集合里
for id in newIDs {
    ...
    tree.insert(windowID: id, in: currentScreenBounds)   // ← 每 0.3 秒插回平铺
}
```

`syncTimer` 的周期是 **0.3 秒**（`TilingCoordinator.swift:97`）。一旦枚举放宽到能看见对话框，浮动窗口就会**每 0.3 秒被当作"新窗口"插进平铺树一次**。表现是对话框被反复拉到平铺位置、树里堆出重复节点。

**必须的改法**（三处一起改，缺一不可）：

1. `managedIDs` 改为"平铺窗口 ∪ 浮动窗口"的并集，这样浮动窗口不会被 `subtracting` 挑出来；
2. `newIDs` 的循环里改成 `switch classify(id)` 分流：`.tiled` 走 `tree.insert`，`.floating` 走 `floatingLayer.append`，`.ignored` 直接跳过；
3. 同一段下方的"移除"分支（`TilingCoordinator.swift:262-300`）也要按类别分流，否则浮动窗口关闭时清理不干净。

#### 9.7.2 第二个炸弹：枚举入口看不见对话框

`Sources/SpoolKit/WindowManager/WindowEnumerator.swift:63-81` 的 `enumerateVisibleWindows()` 硬编码 `WindowFilterOptions.standardVisible`（同文件 `:28`），其中 `standardWindowsOnly: true` 会调用 `Window.isStandardWindow`，把 `subrole != "AXStandardWindow"` 的窗口全部丢弃。

**因此放宽过滤是 9.7.1 的前置条件，两者必须在同一个提交里完成**——单独放宽枚举会立刻引爆 9.7.1。

需要的过滤档（新增，不要改动既有 `.all` / `.standardVisible` 的语义）：

```swift
// 在屏上 + 不做 standardWindow 过滤 + 仍有最小尺寸下限（挡掉零尺寸辅助窗口）
public static let onScreenAnyWindow = WindowFilterOptions(
    onScreenOnly: true,
    standardWindowsOnly: false,
    minimumSize: Size(width: 50, height: 50)
)
```

#### 9.7.3 `FocusOwner` 放在哪里

**放在 `TilingCoordinator`，不放在 `ContainerTree`。**

理由：`ContainerTree` 的职责是"平铺容器树"，它现在已经有自己的 `focusedNodeID`（`ContainerTree.swift:13-19`）。如果把 `FocusOwner` 放进 `ContainerTree`，那棵树就要同时知道浮动层，等于把 `FloatingLayer` 塞回树里——正是 §9.1 明确否掉的形态。

放在 `TilingCoordinator` 时，两者的职责是：

| 类型 | 负责 | 不管 |
| :--- | :--- | :--- |
| `ContainerTree.focusedNodeID` | 平铺层内部"哪个容器聚焦" | 浮动层、层级归属 |
| `TilingCoordinator.focusOwner` | **唯一的层级归属真相**（`.tiling(UUID)` / `.floating(WindowID)`） | 树内部结构 |

**不变式**：`focusOwner == .tiling(id)` 时 `tree.focusedNodeID == id`；`focusOwner == .floating` 时 `tree.focusedNodeID` 保留上一次的平铺焦点（不主动清空），这样 `focusTiling()` 才能回到原处。

#### 9.7.4 十八处焦点读点怎么处理

全仓有 18 处读 `tree.focusedNode` / `tree.focusedWindowID` / `tree.focusedNodeID`：

| 位置 | 数量 | 处理 |
| :--- | :--- | :--- |
| `Sources/spool/Server.swift:109, 151` | 2 | 改为读 coordinator 的统一访问器，让 IPC 在焦点是浮动窗口时也能正确报出 `focusedWindow` |
| `Sources/SpoolCore/TilingCoordinator.swift` | 16 | 逐个判断语义：**问"平铺焦点"的保持读 `tree`；问"当前焦点"的改读 `focusOwner`** |

必须新增两个语义明确的访问器，禁止各处直接用 `tree.focusedWindowID` 猜：

```swift
// "当前焦点是谁" —— 可能是平铺也可能是浮动
var focusedWindowID: WindowID?      // .tiling → tree 里该容器的 windowID；.floating → 该 WindowID

// "平铺层焦点是谁" —— 只在需要画气泡、算布局时用
var focusedTiledNode: ContainerNode?
```

#### 9.7.5 `applyLayout` 不需要跳过浮动

`applyLayout`（`TilingCoordinator.swift:417-441`）遍历 `tree.allLeaves()`。因为浮动窗口**不在树里**，天然不会被遍历到，**不需要加任何跳过逻辑**。

这一点要明确写下来，否则实现者容易以为"必须加个 if 跳过浮动"，反而在 `applyLayout` 里引入对 `FloatingLayer` 的依赖，破坏 §9.1 的解耦。

#### 9.7.6 分类状态迁移

一个窗口的分类不是永恒的。必须处理以下迁移：

| 迁移 | 触发 | 处理 |
| :--- | :--- | :--- |
| `.tiled → .floating` | 用户显式 `toggleFloating` | 从树里 `remove`，追加到 `FloatingLayer.order` 末尾；若它原来是焦点，焦点转移给 `FloatingLayer` |
| `.floating → .tiled` | 用户显式 `toggleFloating` | 从 `FloatingLayer` 移除，`tree.insert` 到当前平铺焦点旁；焦点转回平铺 |
| 任何 → `.ignored` | 窗口最小化 / 全屏 / 关闭 / App 隐藏 | 从所属层移除；若是焦点则按 `con_next_focused` 语义就近转移 |
| `nil（待定）→ 任一` | 首次出现 / `subrole` 变化 / `AXSize` 可写性变化 | 重算并缓存；这是唯一允许发起 AX 探测的时机 |

**未定义的行为**：`subrole` 在生命周期中途从 `AXStandardWindow` 变成别的值（例如某些 App 把主窗口转成面板）。本规格**不要求**处理这种翻转，实现时按"分类在窗口首次出现时确定，之后只在显式 `toggleFloating` 时改变"处理即可。这属于已知缺口，不是遗漏。

---

## 10. 参考索引（i3 `next` @ 8a97b0f）

| 主题 | 文件:行 |
| :--- | :--- |
| 浮动标志四态 | `include/data.h:786-793` |
| scratchpad 三态 | `include/data.h:803-810` |
| 新窗口浮动判定 | `src/manage.c:461-531` |
| `floating_enable` | `src/floating.c:232-352` |
| `floating_disable` | `src/floating.c:419-452` |
| `toggle_floating_mode` | `src/floating.c:456-476` |
| `floating_raise_con` | `src/floating.c:478-482` |
| `floating_maybe_reassign_ws` | `src/floating.c:489-526` |
| `floating_center` | `src/floating.c:528-535` |
| `floating_move_to_pointer` | `src/floating.c:537-568` |
| 拖动回调 / `floating_drag_window` | `src/floating.c:571-592`、`594-636` |
| 缩放回调 / `floating_resize_window` | `src/floating.c:638-695`、`697-752` |
| `floating_reposition` / `floating_resize` | `src/floating.c:754-780`、`782-813` |
| `floating_fix_coordinates` | `src/floating.c:815-835` |
| `floating_check_size` | `src/floating.c:76-230` |
| 浮动窗口方向导航 | `src/tree.c:528-546` |
| 聚焦即置顶（旋转） | `src/tree.c:616-627` |
| `focus parent/child` 跳过浮动层 | `src/tree.c:386-429` |
| `focus floating/tiling/mode_toggle` | `src/commands.c:1365-1399` |
| `con_is_floating` / `con_inside_floating` | `src/con.c:668-671`、`694-712` |
| sticky 推送 | `src/output.c:87-123` |
| `con_move_to_workspace` / `_con_move_to_con` | `src/con.c:1569-1580`、`1311-1520` |
