# Spool 容器交换、Space 与显示器命令规格

> **Status:** resolved
> **来源：** 2026-11-16/17 关于容器级交换、跨 Space/显示器迁移、Space 切换和 Focus Display 的连续拷问。所有决策均由维护者确认。
> **2026-11-17 re-slice:** 旧的 6 张横向 tickets 已归档到 `issues-archive/v1/`。实现按 7 张纵向 tickets 重新交付；在 tickets 完成前，本 spec 不得回到 `resolved`。

## 问题陈述

Spool 已有 Tiling Container 内的叶子窗口交换、Space 读取/switching port、显示器读取和 Floating Layer，但用户还不能：

1. 交换任意两个互不包含的 Tiling Container，子树不能随容器整体换位。
2. 把 Focused Container 整体移动到另一个 Space。
3. 用命令切换 Focus Display 上的 Space。
4. 把 Focused Container 整体移动到另一块显示器当前显示的 Space。
5. 用命令切换 Focus Display。

现有 `swap` 会下沉到叶子；窗口迁移也无法表达 split 子树。Floating Layer 与 Container Tree 并列，因此移动对象需要统一容器身份，但浮动窗口不能伪装成树节点或参与 swap。

## 核心决策

### 容器模型

- `Container = Tiling Container | Floating Container`。
- Tiling Container 是 `Container Tree` 节点，可以为 Leaf 或 Split；移动/交换时整棵子树随行。
- Floating Container 恰好包含一个窗口，没有子节点、ratio 或树内 parent；属于 Floating Layer，不是 AppKit 窗口。
- `ContainerID` 在一次 daemon 会话内稳定、跨所有 Space 的 Tiling/Floating Container 唯一；容器销毁或 daemon 重启后失效。
- `Focused Container` 是当前焦点命令指向的容器。Focused Container 就是要操作的容器；若其是 split，则操作整棵 split 子树。浮动焦点对应 Floating Container。
- 只读 `tree` RPC/CLI 暴露容器结构、ContainerID、焦点与 Space/Display 归属，供精确引用和诊断。

### 交换

- `swap` 只交换同一 Container Tree 内两个互不包含的 Tiling Container。
- 两者可位于不同深度；交换完整子树，保留双方内部结构、ratio、ContainerID，并保留交换位置上的父 split 与槽位 ratio。
- 方向交换从 Focused Container 本身开始使用现有 i3 `get_tree_next`；目标 Container 不再下沉到叶。
- 祖孙关系、跨树、Floating Container 或 Tiling/Floating 混合交换返回 `unsupported`/`overlappingSubtrees`，不得部分修改树。
- 拖拽交换继续交换真实/替身窗口的叶槽位，不改变为容器级交换。

### 跨 Space / 显示器移动

- 移动对象为整个 Focused Container：Tiling split 的所有叶窗口一起迁移；Floating Container 只迁移自身。
- 目标 Space：
  - 相对目标：`next` / `prev`，按目标 Space 所属显示器的 Space 顺序计算；跳过非普通桌面 Space 并循环。
  - 精确目标：任意系统报告的 `SpaceID`。
  - Space 操作默认作用于 Focus Display。精确 Space 属于其他显示器时，以该 Space 所属显示器为操作显示器。
- 目标显示器：
  - 相对目标：`left` / `right` / `up` / `down`，按显示器矩形的方向邻接解析；投影不重叠不算相邻。
  - 精确目标：稳定 `DisplayID`。
  - 目标 Space 是目标显示器当前可见的 Space。
- 目标 Space 尚无 `ContainerTree` 时立即创建 Known Space 空树并接收迁入子树；不要先切过去。
- Tiling Container 迁入非空树时，替换目标 Focused Container 槽位：创建 `[目标子树, 迁入子树]` 的 50/50 split，orientation 按目标槽位长边决定；目标树不 Retile。
- 目标树为空时，迁入子树成为 root。
- Floating Container 迁入后仍为浮动，不插入目标树。
- 源树移除 Focused Container 后，焦点依次回退到前一个兄弟 Container、父 Container、剩余树首个 Container，最后为 `none`。
- 目标树将被迁入容器的根记为活动子树；只有 `follow = true` 才把当前 Space/Focus Display 切到目标并激活其中窗口。默认不跟随。
- 窗口 membership 已完整迁移后，若 follow 切换或目标窗口激活失败，返回 `movedFollowFailed`；Engine 仍留在源 Space，不伪造 follow 成功。
- 浮动容器跨显示器时按源/目标 `visibleFrame` 映射中心相对位置；几何写入失败返回 `movedGeometryFailed`，不再声称完整成功。
- float 跨显示器时保持相对位置；目标几何取目标显示器 `visibleFrame`。

### Space / Display 切换

- `switchSpace` 将 Focus Display 的当前 Space 切换为目标 Space；目标在别的显示器时 Focus Display 随之转移，并聚焦目标 Space 记住的 Focused Container；为空时无窗口焦点。
- `focusDisplay` 改变 Focus Display，不切换 Space。优先激活目标显示器当前 Space 中最新的 managed window；没有可激活窗口时只把指针移入目标显示器。
- Space `next`/`prev` 只遍历普通桌面 Space，跳过 Fullscreen 与未知类型，并循环。
- 精确 Space ID 可以指向系统报告的任何类型 Space，由平台结果决定成功或失败。
- 单显示器上的 display 方向目标返回 `noNeighbour`；单 Space 上的 next/prev 返回目标自身或 `noop`，不得凭空创建 Space。

### 失败与提交

- 窗口到 Space 的移动使用 SIP-on 下运行时探测的 WindowServer private bridge；不允许 SIP-off、SA、Dock 注入或 root helper。
- 平台操作没有完成回执，成功判据是容器全部叶窗口在超时内读回目标 Space。
- 全成功：提交源树摘除和目标树插入，返回 `moved`。
- 全未成功：不修改树，返回 `failed`。
- 部分成功：不执行正常树提交，返回 `partial`，立即置脏并全局成员对账；禁止自动反向迁移。
- Space switch、display focus、tree mutation 和 CLI/RPC 结果都必须如实区分 `noop`、`unsupported`、`failed`、`partial`、`movedFollowFailed`、`movedGeometryFailed` 与成功。

## 命令面

### RPC

新增：

- `tree`
- `switchSpace`
- `moveContainerToSpace`
- `focusDisplay`
- `moveContainerToDisplay`

扩展现有 `swap`。

RPC/Lua 参数必须分开命名，禁止一个 `target` 同时表示 ID 与方向：

```text
switchSpace
  direction = "next" | "prev"
  或 spaceId = "<id>"

moveContainerToSpace
  direction = "next" | "prev" 或 spaceId = "<id>"
  follow = true | false（可选，默认 false）

focusDisplay
  direction = "left" | "right" | "up" | "down"
  或 displayId = "<uuid>"

moveContainerToDisplay
  direction = "left" | "right" | "up" | "down" 或 displayId = "<uuid>"
  follow = true | false（可选，默认 false）

swap
  direction = "left" | "right" | "up" | "down"
  或 containerA = "<container-id>" containerB = "<container-id>"
```

`ContainerID` wire 形式必须无歧义地区分 Tiling 与 Floating；Tiling ID 在跨 Space 移动后保持不变。

### CLI

```text
spool tree [--json]
spool swap <left|right|up|down>
spool swap <container-id-a> <container-id-b>
spool space switch <next|prev|space-id>
spool space move <next|prev|space-id> [--follow]
spool display focus <left|right|up|down|display-id>
spool display move <left|right|up|down|display-id> [--follow]
```

### Lua keys

原有无参数 action 语法保持不变。新 action 可增加语义字段：

```lua
{ chord = "alt+1", action = "switchSpace", spaceId = "368" }
{ chord = "alt+shift+right", action = "moveContainerToDisplay", direction = "right" }
{ chord = "alt+shift+2", action = "moveContainerToSpace", spaceId = "368", follow = true }
```

每个 action 校验必需/禁止字段；`direction`、`spaceId`、`displayId` 互斥。

`swap` 保持容器语义：交换 focus 所在的整个 Tiling Container 子树。`swapWindow` 是窗口语义：先把 focus 下沉到当前窗口 leaf，再把目标方向上的容器下沉到目标窗口 leaf，只交换两个窗口槽位。默认 `alt+shift+h/l/k/j` 使用 `swapWindow`；需要整棵容器交换时使用 CLI/RPC 的 `swap` 或显式容器 ID。

默认键位：

```lua
{ chord = "alt+shift+h", action = "swapWindow", direction = "left" }
{ chord = "alt+shift+l", action = "swapWindow", direction = "right" }
{ chord = "alt+shift+k", action = "swapWindow", direction = "up" }
{ chord = "alt+shift+j", action = "swapWindow", direction = "down" }
{ chord = "alt+cmd+left", action = "switchSpace", direction = "prev" }
{ chord = "alt+cmd+right", action = "switchSpace", direction = "next" }
{ chord = "alt+cmd+shift+left", action = "moveContainerToSpace", direction = "prev" }
{ chord = "alt+cmd+shift+right", action = "moveContainerToSpace", direction = "next" }
{ chord = "ctrl+alt+h", action = "focusDisplay", direction = "left" }
{ chord = "ctrl+alt+l", action = "focusDisplay", direction = "right" }
{ chord = "ctrl+alt+k", action = "focusDisplay", direction = "up" }
{ chord = "ctrl+alt+j", action = "focusDisplay", direction = "down" }
{ chord = "ctrl+alt+shift+h", action = "moveContainerToDisplay", direction = "left" }
{ chord = "ctrl+alt+shift+l", action = "moveContainerToDisplay", direction = "right" }
{ chord = "ctrl+alt+shift+k", action = "moveContainerToDisplay", direction = "up" }
{ chord = "ctrl+alt+shift+j", action = "moveContainerToDisplay", direction = "down" }
```

`follow = true` 不进入默认绑定。

## 测试决策

- 纯树代数：split 子树深位置交换、内部 ratio/ID 保留、祖孙拒绝、源焦点回退、目标槽位 50/50 接纳、整 root 迁移、空目标树。
- 目标解析：Space next/prev 跳过 Fullscreen/未知并循环；Display 方向要求投影重叠；精确 ID 优先；单目标返回 no-neighbour/noop。
- 配置：新旧 action 解析、字段互斥、缺失/多余字段、默认键位、hotkey 到 RPC 参数一一对应。
- IPC/CLI：方法枚举、fixtures、参数错误、`tree` 输出、退出码和结果文案。
- EngineHost fake：全成功、全失败、partial/readback timeout；不可见目标零布局写入；follow 与 no-follow 的焦点/Space 行为。
- 平台 adapter：same-executable hidden worker 的版本化协议、完整 batch、硬超时、kill/reap、输出上限与 signal/截断分类；SIP-on 下 bridge/legacy capability 预检；Space switch 真机读回；窗口 Space membership 真机读回；单显示器/双显示器边界。
- 真机分层：自动可测项进入 deterministic/e2e；`RM-SPACE-001/002` 与 `RM-DISPLAY-001/003` 属于 core suite，必须运行 `./scripts/real-machine-regression run --suite core --json`。`RM-DISPLAY-003` 通过真实 daemon 验证 Floating Container 的 `moveContainerToDisplay`、follow、目标 Floating Layer 与相对几何。缺少多显示器/多 Space profile 时记 `BLOCKED`，不能写 PASS。

## 不在范围

- Floating↔Floating 或 Tiling↔Floating swap。
- Space 创建、删除、重排或命名。
- Dock/SA/root helper、关闭 SIP。
- 跨重启保存 Container Tree 或 ContainerID。
- 多窗口 Floating Container。
- 跨屏拖拽换位；拖拽仍只做同树叶槽位交换。


## Current checkpoint

- 容器模型、子树交换、Frame 内 Space 树迁移、Floating Layer 按 Space 保存、Focus Display 目标解析和 `tree` payload 已实现。
- RPC 新增 `tree`、`switchSpace`、`moveContainerToSpace`、`focusDisplay`、`moveContainerToDisplay`；`swap` 接受 `direction` 或精确 `containerA/containerB`。
- Lua action 使用独立的 `direction`、`spaceId`、`displayId`、`follow` 字段；bundled default 增加到 28 条绑定。
- Window-to-Space bridge 现在只在一个 same-executable one-shot hidden worker 中运行；daemon/probe 父进程使用版本化一帧协议监督 worker，并在 `Dispatched` 或 `Indeterminate` 后以 membership readback 决定 Engine 提交。bridge 预检不可用时才允许 legacy `SLSMoveWindowsToManagedSpace`；发出 `started` 后不再 fallback。
- 当前机器有两块显示器，Mi Monitor 已成为 main/Focus Display，两块屏各报告 2 个 ordinary Space。真实 `RM-SPACE-001` 在 run `20261117T235837-57486` 为 PASS，完成目标 Space 与恢复原 Space 的 current/active 读回。
- `RM-SPACE-002` 在最终 worker 隔离实现上的 run `20261118T133210-7359` 为 PASS：split helper windows `147832,147833` 从 Space #1 移到 #1397，再恢复到 #1；supervising probe process 完整存活并退出 0。进程级 signal/timeout/pipe-holder/协议测试另行证明 worker 异常不会杀死 supervising process。
- 新增 `RM-FOCUS-002`，在 run `20261118T010151-82999` 为 PASS：真实 daemon 通过方向和精确 DisplayID 跨屏调用 `focusDisplay`，实际 AX focus 属于目标 Space，daemon focused window 与系统焦点一致。


## Review 2 fixes

- `MovedFollowFailed` 时先恢复源 Space；若平台恢复失败，Engine 仍回源并置脏诊断。
- split 作为 Focus Owner 时，`focusDisplay` 激活其 active descendant window。
- 已知 Space 中的 Floating Container 清理/重插保持 Floating Layer，不插入 Container Tree。
- 跨屏 float frame 不可读时在任何 membership 写入前返回 `failed`；frame 写入失败返回 `movedGeometryFailed`。
- paused 状态下 partial 仍执行 Global Membership Reconcile，但不写布局几何。
- `swap` 参数现在必须严格为 `direction` 或成对的 `containerA/containerB`。
- 新增 `RM-DISPLAY-003`，从 core/provider case 移除了无关的通用 Space 搬迁副作用。
