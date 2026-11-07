# i3wm 方向聚焦（focus left/right/up/down）判断逻辑详解

本文档整理 i3wm 在按下方向键（`focus left` / `focus right` / `focus up` / `focus down`）时，**到底按什么规则选出下一个焦点容器**，并对照 Spool 当前实现指出差异。

- 上游代码版本：i3 `next` 分支，commit `8a97b0feaf1aefc1a3a9828c29df8d540344f741`（2026-11-01）。
- 所有行号均指该 commit 下的文件。文中 `src/` 与 `include/` 都是 i3 源码目录，**不是**本仓库的 `Sources/`。

---

## 0. 一句话结论

i3 的方向聚焦**完全不看坐标几何**，而是沿着容器树（Container Tree）逐层向父节点爬升，在**第一个「方向轴与父容器朝向一致、且父容器有多个子节点」的层级**上，取该父容器子节点链表中当前节点的**前一个 / 后一个兄弟节点**；爬到工作区（workspace）还没有结果时，才跨输出（output）找相邻显示器上的工作区，并有四档 `focus_wrapping` 回环策略决定"到边了怎么办"。

这带来三个反直觉但确定的性质：

1. **方向 ≠ 空间方向，而 = 轴 + 前后。** `left` 与 `up` 都被解释成"同轴上的前一个兄弟"（`BEFORE`），`right` 与 `down` 都是"后一个"（`AFTER`）。真正决定语义的是父容器的朝向（orientation）。
2. **同一父容器内只认链表顺序**，谁在"前"谁在"后"由插入位置与后续的 `TAILQ_SWAP`／`tree_flatten` 决定，**与窗口的实际像素位置无关**（把悬浮窗口手动拖到另一边也不会改变方向键行为）。
3. **容器树结构决定可达性。** 如果当前焦点所在的子树里按键方向上没有任何"同朝向父容器"，焦点会一路冒泡到工作区乃至换屏；用户必须靠 `focus parent` 才能走到某些分支上。

---

## 1. 数据结构前提

### 1.1 三个枚举（`include/data.h:56-64`）

```c
typedef enum { D_LEFT, D_RIGHT, D_UP, D_DOWN } direction_t;
typedef enum { NO_ORIENTATION = 0, HORIZ, VERT }   orientation_t;
typedef enum { BEFORE, AFTER }                      position_t;
```

`direction_t` 里 `D_LEFT` 的枚举值是 0，所以 i3 里"方向默认值"经常是 `D_LEFT`（见 `src/commands.c:1296`）。

### 1.2 方向到「轴 + 前后」的转换（`src/util.c:472-494`）

```c
orientation_t orientation_from_direction(direction_t direction) {
    return (direction == D_LEFT || direction == D_RIGHT) ? HORIZ : VERT;
}

position_t position_from_direction(direction_t direction) {
    return (direction == D_LEFT || direction == D_UP) ? BEFORE : AFTER;
}

direction_t direction_from_orientation_position(orientation_t orientation, position_t position) {
    if (orientation == HORIZ) {
        return position == BEFORE ? D_LEFT : D_RIGHT;
    } else {
        return position == BEFORE ? D_UP : D_DOWN;
    }
}
```

`get_tree_next` 一进来就只保留后两个值（`src/tree.c:504-505`）：

```c
const bool previous = position_from_direction(direction) == BEFORE;
const orientation_t orientation = orientation_from_direction(direction);
```

**树内查找阶段只依赖 `previous` 与 `orientation`；原始 `direction` 只在最后的跨屏分支 `get_tree_next_workspace(con, direction)` 里被再次使用（因为选显示器必须知道是左右还是上下）。**

### 1.3 容器的三根链表（`include/data.h:742-746`）

| 字段 | 含义 | 谁在用 |
| :--- | :--- | :--- |
| `nodes_head` | 子节点链表（`TAILQ`），头部是"之前"、尾部是"之后" | 方向聚焦的兄弟查找、`focus next/prev sibling` |
| `focus_head` | 焦点栈（focus stack），最近聚焦的排最前 | `con_descend_focused`、`focus child`、`focus next/prev` 的 workspace 落地 |
| `floating_head` | 悬浮窗口链表，按创建顺序追加 | 悬浮容器之间的左/右切换 |

关键：`nodes_head` 的顺序就是方向键眼里的"左/右"或"上/下"，而它**不是**按坐标排序得来。新窗口由 `_con_attach` 插入，位置是"焦点栈里第一个平铺容器的后面"（`src/con.c:198-205`），没有平铺兄弟时追加到链表尾（`src/con.c:204`）；`tree_move` 的 `TAILQ_SWAP`、`tree_flatten` 的重新挂载也会改写它。**窗口的像素坐标变化不会改写它**，因为坐标是布局算出来的结果，不是输入。

### 1.4 朝向由 layout 决定（`src/con.c:1620-1643`）

```c
orientation_t con_orientation(Con *con) {
    switch (con->layout) {
        case L_SPLITV:
        case L_STACKED:  /* stacking 容器按竖直朝向处理 */
            return VERT;
        case L_SPLITH:
        case L_TABBED:   /* 注释写的是 vertical，实际返回 HORIZ，见 4.3 */
            return HORIZ;
        ...
    }
}
```

即 **布局模式直接决定方向键如何解释**：

| 父容器 layout | `con_orientation` | `focus left` | `focus up` |
| :--- | :--- | :--- | :--- |
| `splith` | `HORIZ` | 上一个兄弟 | **不处理**（继续上爬） |
| `splitv` | `VERT` | **不处理**（继续上爬） | 上一个兄弟 |
| `stacked` | `VERT` | **不处理** | 上一个兄弟（= 上一个标签页） |
| `tabbed` | `HORIZ` | 上一个兄弟（= 上一个标签页） | **不处理** |

这就是"在 stacked 里用 `focus up/down` 切标签、在 tabbed 里用 `focus left/right` 切标签"的由来 —— 不是特判，而是 `con_orientation` 的副作用。

---

## 2. 主流程：`get_tree_next`（`src/tree.c:503-587`）

这个函数**只做查找，不改焦点**，返回下一个要聚焦的 `Con *`。

```c
static Con *get_tree_next(Con *con, direction_t direction) {
    const bool previous = position_from_direction(direction) == BEFORE;
    const orientation_t orientation = orientation_from_direction(direction);

    Con *first_wrap = NULL;

    if (con->type == CT_WORKSPACE) {
        goto handle_workspace;          /* 焦点停在 workspace 本身：直接去换屏 */
    }

    while (con->type != CT_WORKSPACE) {
        if (con->fullscreen_mode == CF_OUTPUT) { con = con_get_workspace(con); break; }
        else if (con->fullscreen_mode == CF_GLOBAL) { return first_wrap; }

        Con *const parent = con->parent;
        if (con->type == CT_FLOATING_CON) { /* 4.1 */ }

        if (con_num_children(parent) > 1 && con_orientation(parent) == orientation) {
            Con *const next = previous ? TAILQ_PREV(con, nodes_head, nodes)
                                       : TAILQ_NEXT(con, nodes);
            if (next && con_fullscreen_permits_focusing(next)) return next;

            Con *const wrap = previous ? TAILQ_LAST(&(parent->nodes_head), nodes_head)
                                       : TAILQ_FIRST(&(parent->nodes_head));
            switch (config.focus_wrapping) { /* 4.2 */ }
        }

        con = parent;                   /* 本层不合适，往上走一层 */
    }

    assert(con->type == CT_WORKSPACE);
    if (config.focus_wrapping == FOCUS_WRAPPING_WORKSPACE) return first_wrap;

handle_workspace:;
    Con *workspace = get_tree_next_workspace(con, direction);
    return workspace ? workspace : first_wrap;
}
```

逐条拆开：

**① 起点不是 workspace 才进入循环。** 焦点确实可能停在 workspace 容器本身上：`level_up` 允许一直上移到 workspace（`src/tree.c:394-401`：只要父容器是 `CT_CON` 或 `CT_WORKSPACE` 且当前节点还不是 workspace，就继续上移），`testcases/t/308-focus_wrapping.t` 里就靠 `focus parent, focus parent, focus right` 把焦点停在 workspace 再跨屏。此时跳过整棵树内查找，直接走 `handle_workspace` 跨屏逻辑。

**② 每层先判全屏（第 3、4 节）。** 全屏容器会改写"这一层算不算数"。

**③ 命中条件是两个 `&&`：**
- `con_num_children(parent) > 1`（`src/con.c:1071-1080`，只数 `nodes_head`，**不含悬浮窗口**）；
- `con_orientation(parent) == orientation`（父容器朝向与按键轴一致）。

两个条件任一不满足，说明"这个方向上本层没有可比对象"，直接 `con = parent` 上爬一层。**注意：这里没有任何坐标比较，也不判断"有没有窗口在更右边"。**

**④ 命中后先试直系兄弟。** `TAILQ_NEXT` 取后一个、`TAILQ_PREV` 取前一个（`include/queue.h:338-343`）。取到后还要过 `con_fullscreen_permits_focusing(next)` 全屏放行检查，通过才返回。

**⑤ 没有直系兄弟就记下"回环候选" `wrap`**：`previous` 时取链表尾 `TAILQ_LAST`，否则取链表头 `TAILQ_FIRST`。`first_wrap` 只记第一次遇到的（即**最内层 / 最低层**的那个），之后不再覆盖。

**⑥ 全部落空 → 跨输出换屏**（第 5 节），失败再退 `first_wrap`，仍失败返回 `NULL`（`tree_next` 里 `NULL` 就什么都不做，即"按了没反应"）。

### 2.1 一个具体例子

```
workspace (splith)
├── A          (leaf)
└── SPLIT-V    (splitv)
    ├── B      (leaf)
    └── C      (leaf)
```

焦点在 `C`，按 `focus left`（`orientation = HORIZ`）：

1. `C.parent = SPLIT-V`，`con_orientation = VERT ≠ HORIZ` → 不命中，上爬。
2. `con = SPLIT-V`，`parent = workspace`，有 2 个子节点且 `HORIZ == HORIZ` → 命中。
3. `TAILQ_PREV(SPLIT-V)` = `A` → 返回 `A`。焦点从 C 跳到 A。

若焦点在 `A` 按 `focus left`：第 2 步 `TAILQ_PREV(A)` 为空，`wrap = TAILQ_LAST = SPLIT-V`，`first_wrap = SPLIT-V`；继续上爬到 workspace（循环条件 `con->type != CT_WORKSPACE` 使循环结束），`focus_wrapping = ON` 时跨屏查不到，返回 `first_wrap = SPLIT-V`。随后 `tree_next` 会把焦点落到 `con_descend_focused(SPLIT-V)`，即 `SPLIT-V` 的焦点栈顶（B 或 C）。

**注意这里的行为**：`get_tree_next` 返回的是**整个 `SPLIT-V` 分割容器**，`tree_next` 再把它交给 `con_descend_focused` 下沉到该容器 `focus_head` 的队首（即它最近一次聚焦过的那个子窗口），而不是"A 的左边那个窗口"。这就是"方向键按树走"的直接体现 —— 落点是一个**容器**，具体哪个窗口由该容器的焦点栈决定。

### 2.2 与尺寸、间隙、坐标完全无关

唯一的坐标使用出现在跨屏判断 `get_tree_next_workspace`（`src/tree.c:469-495`）里，用容器矩形中心点来判定"当前在哪个显示器"：

```c
// Use the center of the container instead of the left/top edges, to make
// this work with negative gaps. See https://github.com/i3/i3/issues/5293
const uint32_t x = con->rect.x + (con->rect.width / 2);
const uint32_t y = con->rect.y + (con->rect.height / 2);
Output *current_output = get_output_containing(x, y);
```

树内查找一次几何比较都没有。这意味着窗口被拉得大小不一、间距为负、或者容器重叠时，方向键行为完全不变。

---

## 3. 全屏容器如何介入

### 3.1 循环里的两处短路（`src/tree.c:516-525`）

| 当前层容器状态 | 行为 |
| :--- | :--- |
| `fullscreen_mode == CF_OUTPUT`（单显示器全屏） | `con = con_get_workspace(con)` 后 `break`，**丢弃树内结果**，改走 workspace 级（即换屏）查找。注释：方向操作此刻在 workspace 层面进行 |
| `fullscreen_mode == CF_GLOBAL`（全局全屏） | 直接 `return first_wrap`，焦点只允许在全屏容器自己的子树内部移动 |
| `fullscreen_mode == CF_NONE` | 正常参与第 2 节的兄弟查找 |

### 3.2 候选放行检查 `con_fullscreen_permits_focusing`（`src/con.c:2327-2364`）

```c
bool con_fullscreen_permits_focusing(Con *con) {
    if (!focused) return true;
    Con *fs = focused;                              /* 向上找第一个全屏祖先 */
    while (fs && fs->fullscreen_mode == CF_NONE) fs = fs->parent;
    if (fs->type == CT_WORKSPACE) return true;      /* 没有全屏 */
    if (con == fs) return true;                     /* 就是全屏容器本身 */
    if (fs->fullscreen_mode == CF_OUTPUT &&
        con_get_workspace(con) != con_get_workspace(fs)) return true;  /* 别的 workspace 不受影响 */
    return con_has_parent(con, fs);                 /* 否则必须全屏容器的后代 */
}
```

要点：**判据是"目标是否在全屏容器内部"，不是在不在屏幕上。** 因此全屏时方向键只能在内部子树里转，不能跳到被遮住的兄弟。该检查在 `get_tree_next` 里被调用两次（直系兄弟 `next`、回环候选 `wrap`），`focus next sibling` 里也用它（`src/tree.c:638-641`）。

---

## 4. 特殊分支

### 4.1 悬浮窗口：只做左右，且只认 `floating_head`（`src/tree.c:528-546`）

```c
if (con->type == CT_FLOATING_CON) {
    if (orientation != HORIZ) {
        /* up/down does not change floating containers */
        return NULL;                 /* 上下键对悬浮窗口完全无效 */
    }
    Con *next = previous ? TAILQ_PREV(con, floating_head, floating_windows)
                         : TAILQ_NEXT(con, floating_windows);
    if (!next) {                     /* 到边就无条件回环，不看 focus_wrapping */
        next = previous ? TAILQ_LAST(&(parent->floating_head), floating_head)
                        : TAILQ_FIRST(&(parent->floating_head));
    }
    assert(next);
    return next;
}
```

三个硬性事实：

- `focus up` / `focus down` 在悬浮窗口上**永远不生效**，返回 `NULL`。
- 左右切换**按 `floating_head` 链表顺序**，不按屏幕上的左右位置。该链表初始是按创建顺序追加（`src/con.c:163` 的 `TAILQ_INSERT_TAIL`），之后 `tree_next` 为了把目标窗口提到最顶只做**循环旋转**（`src/tree.c:616-627`），不改变相对次序。所以把窗口 A 拖到 B 右边后，从 B 按 `focus left` 仍可能跳到视觉上在右边的 A。
- 悬浮窗口的回环**不受 `focus_wrapping` 约束**，无条件绕回另一端。

对应测试 `testcases/t/135-floating-focus.t:163-193`：三个悬浮窗口按创建顺序 first/second/third，`focus left` 依次 third→second→first→third（回环），`focus right` 反向。

### 4.2 四档 `focus_wrapping`（`include/data.h:168-173`、`src/config_directives.c:467-477`、`src/config.c:229`）

默认值是 `FOCUS_WRAPPING_ON`（`src/config.c:229`）。

| 配置值 | 枚举 | 无直系兄弟时 |
| :--- | :--- | :--- |
| `no` | `FOCUS_WRAPPING_OFF` | 不回环，继续上爬；最后尝试跨屏；都不行就什么都不发生 |
| `yes`（默认） | `FOCUS_WRAPPING_ON` | 记下最低层 `first_wrap`，**先尝试跨屏换显示器**，跨屏失败才回环到 `first_wrap` |
| `force` | `FOCUS_WRAPPING_FORCE` | 立刻返回本层 `wrap`（或无候选则 `NULL`），**绝不跨屏、也绝不继续上爬** |
| `workspace` | `FOCUS_WRAPPING_WORKSPACE` | 记 `first_wrap`，爬到 workspace 后**直接返回 `first_wrap`**，绝不跨屏 |

`force` 分支的用意注释写得很清楚（`src/tree.c:566-573`）：

```c
case FOCUS_WRAPPING_FORCE:
    /* 'force' should always return to ensure focus doesn't leave the parent. */
    if (next) return NULL;  /* 兄弟存在但被全屏挡住 → 真的不动 */
    return con_fullscreen_permits_focusing(wrap) ? wrap : NULL;
```

也就是 `force` 下"焦点永远不离开当前父容器"，用户必须靠 `focus parent` 逐层上移才能跨容器/跨屏。

### 4.3 一个上游注释错误（免踩坑）

`src/con.c:1627-1630`：

```c
case L_SPLITH:
/* tabbed containers behave like they are in vertical orientation */
case L_TABBED:
    return HORIZ;
```

注释说 tabbed 按"竖直"处理，代码返回的是 `HORIZ`。**以代码为准：tabbed 是水平朝向**（`focus left/right` 切标签）。`docs/userguide:274-277` 的官方描述一致："vertical for splitv and stacking, horizontal for splith and tabbed"。

---

## 5. 树内查不到时：跨输出（跨显示器）

### 5.1 `get_tree_next_workspace`（`src/tree.c:469-495`）

```c
if (con_get_fullscreen_con(con, CF_GLOBAL)) return NULL;   /* 全局全屏禁止换屏 */
... 用容器中心点求 current_output ...
Output *next_output = get_output_next(direction, current_output, CLOSEST_OUTPUT);
if (!next_output) return NULL;
GREP_FIRST(workspace, output_get_content(next_output->con), workspace_is_visible(child));
return workspace;   /* 目标显示器上当前可见的那个 workspace */
```

### 5.2 显示器选择规则（`src/randr.c:259-319`）

`get_output_next(direction, current, CLOSEST_OUTPUT)` 的判据：

1. 候选必须在该方向上：`D_RIGHT` 要求 `other->x > cur->x`，`D_LEFT` 要求 `other->x < cur->x`（同理 `D_DOWN`/`D_UP` 比较 `y`）。
2. **必须有投影重叠**：左右方向要求两个显示器在 Y 区间上有交集，上下方向要求 X 区间有交集；完全不重叠的（比如斜对角摆放的显示器）被跳过。
3. 多个候选时取**最近**的（`CLOSEST_OUTPUT`），比的是 `x`（左右）或 `y`（上下）。

`get_output_next_wrap`（`src/randr.c:225-246`）在找不到时反向找**最远**的显示器，用于 `focus output left|right|up|down` 命令（`src/output.c:34-47`），**不是**方向聚焦的路径。

### 5.3 落地到目标 workspace 时选谁（`src/tree.c:598-615`）

```c
if (next->type == CT_WORKSPACE) {
    Con *focus = con_descend_focused(next);                 /* 先按焦点栈下降 */
    if (focus->fullscreen_mode == CF_NONE) {
        Con *focus_tiling = con_descend_tiling_focused(next);  /* 再优先平铺窗口 */
        if (focus_tiling != next) focus = focus_tiling;
    }
    workspace_show(next);
    con_activate(focus);
    x_set_warp_to(&(focus->rect));
    return;
}
```

`con_descend_focused`（`src/con.c:1693-1699`）沿 `focus_head` 一直往下走，直到当前 `focused` 或没有子节点 —— 即"目标 workspace 上最近一次聚焦的那条路径"。所以换屏后焦点落在目标屏上次的工作窗口，而不是任意窗口。

---

## 6. 找到之后如何真正改焦点：`tree_next`（`src/tree.c:593-629`）

```c
void tree_next(Con *con, direction_t direction) {
    Con *next = get_tree_next(con, direction);
    if (!next) return;                                    /* 无候选：什么都不做 */

    if (next->type == CT_WORKSPACE) { ...见 5.3... }
    else if (next->type == CT_FLOATING_CON) {
        /* 把目标悬浮窗口"提到"悬浮栈尾部，保持相对顺序不变 */
        Con *parent = next->parent;
        while (TAILQ_LAST(&(parent->floating_head), floating_head) != next) {
            Con *last = TAILQ_LAST(&(parent->floating_head), floating_head);
            TAILQ_REMOVE(&(parent->floating_head), last, floating_windows);
            TAILQ_INSERT_HEAD(&(parent->floating_head), last, floating_windows);
        }
    }

    workspace_show(con_get_workspace(next));
    con_activate(con_descend_focused(next));              /* 目标若是分割容器，下沉到其焦点栈顶 */
}
```

- 目标若是**分割容器**（第 2.1 节的例子会返回 `SPLIT-V`），最终聚焦的是 `con_descend_focused` 结果 —— 焦点栈顶的那个叶子，而不是分割容器本身。
- `con_activate`（`src/con.c:292-295`）= `con_focus` + 悬浮窗口置顶。
- `con_focus`（`src/con.c:250-274`）做两件事：把该节点在**每一层祖先**的 `focus_head` 里挪到队首（递归），并更新全局 `focused` 指针。这就是 `focus_head` 焦点栈的维护点，也是 `focus child` / `focus next` 的依据。
- 鼠标归位：`workspace_show` 内部在跨显示器时 `x_set_warp_to(&next->rect)`（`src/workspace.c:556-560`），`x_set_warp_to`（`src/x.c:1553-1557`）受 `mouse_warping` 控制；真正 warp 发生在 `x_push_changes` 末尾（`src/x.c:1368-1387`），且**只在"指针所在显示器 ≠ 目标显示器"时才移动指针**。因此同一显示器内方向聚焦不会抢走鼠标。

---

## 7. 同一族内的其他命令（别混淆）

| 命令 | 实现 | 判据 |
| :--- | :--- | :--- |
| `focus left/right/up/down` | `cmd_focus_direction`（`src/commands.c:1292-1324`）→ `tree_next` | 第 2 节 |
| `focus next` / `focus prev` | 同上，`auto_direction = true`（`src/commands.c:1299-1317`） | 用当前容器的**父容器 layout** 把 `next/prev` 翻译成具体方向：`HORIZ` → `right/left`，`VERT` → `down/up`（用户手册称之为"an automatic version of `focus left` in the orientation of the parent container"，完整措辞见 `docs/userguide:2438-2443`）；若父容器 `layout == L_DEFAULT`，`con_orientation` 会走到 `assert(false)` |
| `focus next sibling` / `prev sibling` | `get_tree_next_sibling`（`src/tree.c:635-642`） | 只取 `nodes_head` 前后一个，**不做跨层冒泡、不做回环、不做跨屏**，仅过全屏放行检查 |
| `focus parent` | `level_up`（`src/tree.c:386-403`） | 上移一层；父容器是 `CT_FLOATING_CON` 时跳到祖父（workspace）；已经是 workspace 则失败 |
| `focus child` | `level_down`（`src/tree.c:409-429`） | 取**焦点栈** `focus_head` 的第一个，遇 `CT_FLOATING_CON` 再下沉一层；无子节点则失败 |
| `focus floating` / `focus tiling` / `focus mode_toggle` | `cmd_focus_window_mode`（`src/commands.c:1365-1397`） | 遍历 workspace 的 `focus_head`，按类型取第一个 |
| `move left/right/up/down` | `tree_move`（`src/move.c:259-403`） | **规则不同**：用 `con_parent_with_orientation`（`src/con.c:559-581`）找"朝向匹配的祖先"，再 `TAILQ_SWAP` 换兄弟、必要时用 `con_descend_direction` 深入兄弟分支；到边界且父节点就是 workspace 时改走 `move_to_output_directed` 换屏 |

`move` 用 `con_descend_direction`（`src/con.c:1737-1798`）做"往目标方向的最远端下降"，同样**不看像素坐标，只看 layout 朝向和链表首尾**。

---

## 8. 行为速查表（默认 `focus_wrapping yes`，布局 `splith [A, SPLIT-V[B, C]]`）

| 当前焦点 | 按键 | 结果 | 推导 |
| :--- | :--- | :--- | :--- |
| A | `left` | SPLIT-V 的焦点栈顶（B 或 C） | workspace 层 `TAILQ_PREV(A) = NULL` → `first_wrap = TAILQ_LAST = SPLIT-V`；上爬到顶后跨屏无目标，回环到 `first_wrap` |
| A | `right` | SPLIT-V 的焦点栈顶 | workspace 层直系后继兄弟就是 SPLIT-V；返回后 `tree_next` 用 `con_descend_focused` 下沉 |
| A | `up` | 无变化（单显示器）；有上方显示器则跳到那屏的可见 workspace | 每一层朝向都不匹配（workspace 是 `HORIZ`），`first_wrap` 始终为 `NULL`；`focus_wrapping yes` 会继续尝试 `get_tree_next_workspace`，两侧都无目标 → 返回 `NULL` |
| B | `left` | A | SPLIT-V 层 `VERT ≠ HORIZ` 不命中 → 上爬到 workspace 层取 `TAILQ_PREV(SPLIT-V) = A` |
| B | `up` | C | SPLIT-V 层命中但 `TAILQ_PREV(B) = NULL` → `first_wrap = TAILQ_LAST = C`；上爬到 SPLIT-V 的父节点时朝向不匹配（`HORIZ ≠ VERT`），循环结束；跨屏无目标 → 返回 `first_wrap = C`（竖直分割内上下回环） |
| C | `up` | B | SPLIT-V 层命中，`TAILQ_PREV(C) = B` 直接返回 |
| C | `down` | B | SPLIT-V 层命中，`TAILQ_NEXT(C) = NULL` → `first_wrap = TAILQ_FIRST = B`，后续同 B 的 `up` |
| C | `right` | A（单屏）；有右侧显示器则先跨屏到那屏的可见 workspace | SPLIT-V 层 `VERT ≠ HORIZ` 不命中 → 上爬到 workspace 层，`TAILQ_NEXT(SPLIT-V) = NULL` → `first_wrap = TAILQ_FIRST = A`；`get_tree_next_workspace` 单屏返回 `NULL` → 回环到 A |
| 悬浮窗口 N | `up` / `down` | 无变化 | 悬浮分支对非水平轴直接 `return NULL`（`src/tree.c:529-532`） |
| 当前容器或祖先处于 `CF_OUTPUT` 全屏 | 任意方向 | 单屏：通常什么都不发生（`first_wrap` 还是 `NULL`）；有相邻显示器：跨屏 | `src/tree.c:516-520` 把 `con` 直接换成 workspace 后 `break`，树内兄弟查找的结果被丢弃；`get_tree_next_workspace` 单屏返回 `NULL`，兜底 `first_wrap` 通常也是 `NULL` |
| 当前容器或祖先处于 `CF_GLOBAL` 全局全屏 | 任意方向 | 只能在全屏容器自己的子树内移动 | `src/tree.c:521-525` 直接 `return first_wrap`；其余候选还要过 `con_fullscreen_permits_focusing` |
| 任意 | 任意，且 `focus_wrapping no` 已到边 | 无变化 | 不记 `first_wrap`，跨屏无目标 → `NULL` |

上游测试 `testcases/t/308-focus_wrapping.t` 用 `cmp_tree` 把这四档策略和跨屏行为逐条固化，是核对实现的最快参考。

---

## 9. 和 Spool 当前实现的对比

Spool 已全面废弃旧有的几何中心与屏幕坐标判定算法，完全重写为 **i3wm 容器树遍历算法（`get_tree_next` + 焦点栈 `con_descend_focused`）**。

### 9.1 Spool 的实际代码路径

| 层 | 位置 | 行为 |
| :--- | :--- | :--- |
| IPC 分发 | `Sources/spool/Server.swift:129-152` | `focus` 方法接受 `left/right/up/down/parent/child/next/prev`（同时接受 `h/j/k/l/p/c/n` 别名），转调 coordinator |
| 菜单/快捷键 | `Sources/SpoolApp/AppDelegate.swift:89-120`、`163-209` | `⌥⌘H/J/K/L` → `focusLeft/Right/Up/Down`（守护进程在跑时走 IPC `focus`，否则直接调 coordinator），`⌥⌘P` → `focusParent`，`⌥⌘C` → `focusChild` |
| 协调器 | `Sources/SpoolCore/TilingCoordinator.swift:708-761` | 调 `tree.focusDirection(...)` / `tree.focusNext()` / `tree.focusPrev()`，彻底移除 `screenBounds` 参数，然后 `recordManualFocus` → `updateFocusBackdrop` → `focusSystemWindow` |
| 算法本体 | `Sources/SpoolCore/Tree/ContainerTree.swift` | 实现 `getTreeNext`、`descendFocused`、`recordFocus`、`focusDirection`、`focusParent`、`focusChild`、`focusNext`、`focusPrev` |
| 配置模型 | `Sources/SpoolKit/Models/LayoutConfig.swift` | 引入 `FocusWrapping` 枚举（`off`, `on`, `force`, `workspace`），**Spool 默认值为 `.off`**（有意偏离 i3 的 `on`），并支持从 `~/.config/spool/config.json` 加载部分字段 |

### 9.2 算法本体与核心实现（`ContainerTree.swift`）

Spool 的方向导航完全基于树结构，不依赖任何像素坐标与公差判定：

1. **起点判定**：以 `focusedNode`（叶子容器或父级 Split 容器）为起点，**不进行任何首叶预解析**，Split 容器作为其父容器的子节点直接参与兄弟查找。
2. **向上冒泡与兄弟查找**：
   - 方向轴映射：`left`/`right` 映射为 `.horizontal`，`up`/`down` 映射为 `.vertical`。
   - 兄弟位置：`left`/`up` 为前一个（BEFORE），`right`/`down` 为后一个（AFTER）。
   - 层级匹配：向上爬升时，检查 `parent.children.count > 1 && parent.orientation == targetOrientation`。若满足且存在直系兄弟，直接返回该兄弟节点；若不存在则计算该层回环候选 `wrap`。
3. **四档 `focus_wrapping` 策略**：
   - `force`：在首个匹配的父容器层级若无直系兄弟，直接返回本层 `wrap`，焦点绝不脱离该父容器。
   - `on`（默认）/ `workspace`：记录最内层回环候选 `first_wrap`（后续层级不覆盖）；遍历至根节点仍无直系兄弟时返回 `first_wrap`。
   - `off`：边界不回环，遍历至根节点仍无匹配时返回 `nil`，焦点保持不变。
4. **焦点栈维护与下沉（`focus_head` / `descendFocused`）**：
   - `ContainerTree.focusStack: [UUID: [UUID]]` 存储每个 Split 容器的子节点 MRU 焦点历史。
   - 在任何焦点转移时（方向键、`focusParent`、`focusChild`、鼠标点击、新窗口插入、窗口关闭），递归更新祖先链的焦点栈。
   - 方向导航命中目标容器后，若目标为 Split 容器，调用 `descendFocused` 顺着焦点栈下沉至活跃叶子容器，确保焦点永远落在叶子窗口。
   - `focusChild()` 同样通过 `descendFocused` 下沉至焦点栈顶叶子（而非旧实现的子树固定第一个叶子）。
5. **`focus next` / `focus prev`**：
   - 依父容器朝向自动转换方向：水平时 `next`=`right`，`prev`=`left`；垂直时 `next`=`down`，`prev`=`up`，完全遵循 i3 `src/commands.c:1299-1317`。

### 9.3 现状对照清单

| 维度 | i3wm | Spool 当前实现 |
| :--- | :--- | :--- |
| 判定来源 | 树结构（`children` 链表顺序 + 父容器朝向） | **完全一致**：严格按树结构向上爬升遍历 |
| 几何坐标与公差 | 树内查找完全不用坐标，无公差 | **完全一致**：彻底删除 `5px` 公差、`distance` 权重、`abs(dx)` 与 `midX/midY` |
| API 签名 | `tree_next(con, direction)`（无屏幕坐标） | **完全一致**：`focusDirection(_ direction: Direction)`，移除 `screenBounds` 参数 |
| 回环机制 | 四档 `focus_wrapping`（`off`/`on`/`force`/`workspace`），编译默认 `on` | **算法一致，默认值有意不同**：`LayoutConfig.focusWrapping` 提供完整四档策略，**默认 `.off`**（用户要求的到边即停）；可在 `~/.config/spool/config.json` 改回 `"on"` / `"force"` / `"workspace"` |
| 焦点栈 | 每容器 `focus_head` 驱动 `con_descend_focused` / `focus child` | **完全一致**：`focusStack` 动态记录 MRU 焦点栈，`focusChild` 下沉至栈顶叶子 |
| 起点非叶容器 | 停在 Split 上时作为子节点直接参与查找 | **完全一致**：移除了首叶预解析，Split 容器直接参与兄弟查找 |
| `focus next/prev` | 依父容器朝向自动转换为具体方向导航 | **完全一致**：新增 `focusNext()` / `focusPrev()` 及 CLI/IPC 支持 |
| 跨屏跨输出 | `get_output_next` 找物理相邻显示器 | **单屏降级无操作**：Spool 当前为单屏 Space 模型，单屏跨屏搜索为 safe no-op，直接回退到 `first_wrap` |
| 悬浮窗口 | `CT_FLOATING_CON` 独立左右循环 | **未引入**：Spool 为纯平铺平铺窗口模型，macOS 独立对话框由系统浮动管理 |
| Tabbed / Stacked | tabbed 按水平、stacked 按垂直处理 | **未引入**：Spool 仅支持水平与垂直分割（SplitOrientation） |

### 9.4 仍未引入的 i3 特性及原因

1. **多显示器跨屏聚焦（Multi-Monitor / Cross-Output Hop）**：
   - i3 在遍历至 workspace 根节点后，会通过 `get_tree_next_workspace` 查找相邻物理显示器上的可见工作区。
   - Spool 当前技术栈中，`ContainerTree` 依 macOS Space 独立管理，且主要聚焦于单显示器平铺架构。单显示器环境下跨屏查找天然返回 `nil`，依 i3 规则自动回退至 `first_wrap`。因此目前作为确定性单屏 no-op，未添加多余的多屏探测代码。
2. **悬浮窗口链表（Floating Containers / `floating_head`）**：
   - i3 拥有专属的 `CT_FLOATING_CON` 容器层，支持 `focus floating` 与悬浮窗口左右轮转。
   - Spool 的窗口模型完全基于平铺叶子容器管理，macOS 系统的 Panel、固定小窗口、保存对话框等天然由 WindowServer 浮动在上方，不进入平铺树，因此无需实现 i3 的 `floating_head`。
3. **Tabbed / Stacked 容器布局**：
   - i3 支持将容器设置为标签页或折叠堆叠模式。
   - Spool 目前专注于 i3 风格的 N 叉树水平/垂直二元分割，不包含 tab 渲染组件。代码中已预留注释说明 `con_orientation` 的对应映射关系。

---

## 10. 参考索引（i3 `next` @ 8a97b0f）

| 主题 | 文件:行 |
| :--- | :--- |
| 方向 / 朝向 / 前后枚举 | `include/data.h:56-64` |
| `focus_wrapping_t` 四档枚举 | `include/data.h:168-173` |
| 容器三根链表定义 | `include/data.h:742-746` |
| 方向 ↔ 轴/前后 转换 | `src/util.c:472-494` |
| 方向聚焦命令入口 | `src/commands.c:1292-1324` |
| `next`/`prev` 自动翻译方向 | `src/commands.c:1299-1317` |
| 兄弟聚焦命令 | `src/commands.c:1330-1359` |
| `focus parent/child` 命令 | `src/commands.c:1403-1427` |
| 方向聚焦核心查找 | `src/tree.c:503-587` |
| 跨屏 workspace 查找 | `src/tree.c:469-495` |
| 应用焦点 / 悬浮置顶 / 下沉 | `src/tree.c:593-629` |
| 兄弟查找 | `src/tree.c:635-642` |
| `level_up` / `level_down` | `src/tree.c:386-429` |
| `con_orientation` | `src/con.c:1620-1643` |
| `con_focus` / `con_activate` | `src/con.c:250-295` |
| `con_descend_focused` / `..._tiling_focused` | `src/con.c:1693-1728` |
| `con_descend_direction` | `src/con.c:1737-1798` |
| `con_fullscreen_permits_focusing` | `src/con.c:2327-2364` |
| `con_num_children` | `src/con.c:1071-1080` |
| `con_parent_with_orientation` | `src/con.c:559-581` |
| 显示器几何查找 | `src/randr.c:122-136`、`225-246`、`259-319` |
| `x_set_warp_to` / 实际 warp | `src/x.c:1553-1557`、`1368-1387` |
| `focus_wrapping` 配置解析 / 默认值 | `src/config_directives.c:467-477`、`src/config.c:229` |
| `move` 方向移动（不同规则） | `src/move.c:206-253`、`259-403` |
| 官方用户手册：朝向与 layout | `docs/userguide:271-282` |
| 官方用户手册：`focus_wrapping` | `docs/userguide:1250-1287` |
| 官方用户手册：`focus` 命令族 | `docs/userguide:2435-2486` |
| 上游测试 | `testcases/t/308-focus_wrapping.t`、`testcases/t/135-floating-focus.t`、`testcases/t/307-focus-next-prev.t` |
