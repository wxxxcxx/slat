# i3wm 浮动窗口管理机制（参考实现）

本文档整理上游 i3wm 如何管理浮动窗口（floating window）与浮动窗口上的导航，作为 Spool 复刻的参照。
最后一节给出 Spool 现状与必须做的设计取舍。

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

## 9. Spool 现状与必须做的取舍

### 9.1 Spool 今天的做法（对照表）

| 维度 | i3 | Spool 现状 |
| :--- | :--- | :--- |
| 对话框/浮层 | 包进 `CT_FLOATING_CON`，进 `floating_head`，可聚焦可拖动可缩放 | **完全不管**：`isManagedWindow`（`Sources/SpoolCore/TilingCoordinator.swift:815-830`）把 `subrole != AXStandardWindow`、不可调整的小窗口、全屏、最小化统统过滤掉，它们由 WindowServer 自由浮动 |
| 浮动容器链表 | `workspace->floating_head` | 无 |
| 浮动窗口导航 | 左右按链表、上下不响应 | 无（浮动窗口不在树里，方向键够不到） |
| 浮动窗口置顶 | `floating_raise_con` | 无（系统 Z 序自作主张） |
| 浮动窗口改属跨屏 | `floating_maybe_reassign_ws` | 无 |
| Scratchpad | `__i3_scratch` + 三态 | 无 |
| Sticky | `sticky` 标志 + `output_push_sticky_windows` | 无 |

### 9.2 必须做的第一个决定：接管还是登记

macOS 上没有"给别人的窗口加 decoration"这回事。i3 的浮动窗口有自己画的标题栏，所以它能靠"点标题栏拖动"实现移动。Spool 只有两条路：

**A. 登记制（track-only）** — 推荐
- 把符合浮动条件的窗口**纳入容器树的浮动链表**，参与焦点导航、参与 `focus floating/tiling` 的切换、按 `floating_head` 顺序轮转；
- 位置与尺寸**不接管**（用户拖它，Spool 只记录最终 `Rect` 以便跨屏改属）；
- 不做 decoration，不加边框；
- 收益：方向键够得到它、`⌥⌘P`/`⌥⌘C` 语义正确、跨屏改属能做；
- 代价：无法像 i3 那样保证"浮动窗口一定在平铺窗口之上"（macOS Z 序由 App 决定，只能用 `SLSOrderWindow` 抬一次）。

**B. 接管制（takeover）** — 工作量大得多
- 真的给浮动窗口加一层 Spool 自己的标题栏与边框，接管其 `Rect` 写入；
- 收益：视觉与行为最接近 i3；
- 代价：macOS 上非平铺窗口的 `AXPosition`/`AXSize` 写入并不总是被尊重（尤其带 sheet 的 App），且与 App 自己的窗口管理打架；Backdrop/Proxy 的层叠逻辑需要重做。

建议先做 **A**，把"能不能被方向键够到、能不能跨屏改属、能不能切换浮动/平铺"这三件事做对；decoration 留给以后单独评估。

### 9.3 若做 A，最小改动面

1. `ContainerNode` 增加第三种节点或 `ContainerTree` 增加旁挂的 `floatingIDs: [UUID]` + `floatingHead: [UUID]`（顺序即 Z 序与导航顺序）。
2. `isManagedWindow` 放宽：把 `AXDialog`/`AXSystemDialog`、`transient`、固定尺寸窗口**判为浮动并纳入**，而不是丢弃。
3. `getTreeNext` 增加第 4.1 节的分支：当前在浮动链表中时，只处理水平轴，按链表先后，无条件回环。
4. `focusDirection` 命中浮动节点时**不做 `descendFocused` 下沉**（浮动容器只有一个子窗口，下沉是恒等操作，但要走对分支）。
5. `focusParent`/`focusChild` 按 5.3 节跳过/穿透浮动包装层。
6. `TilingCoordinator.syncWindows` 里，浮动窗口的 `Rect` 变化要重新判定它落在哪个 `NSScreen`，变化时把它迁到该屏的树（对应 7 节）。
7. `applyLayout` 必须**跳过**浮动窗口，否则会把用户拖好的位置又平铺回去。

第 7 条是最容易踩的坑：现在 `applyLayout` 对所有树成员一视同仁。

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
