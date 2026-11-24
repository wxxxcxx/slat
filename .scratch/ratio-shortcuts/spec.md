# 布局比例快捷键规格（预设循环 + 步进增减）

> **Status:** `resolved`

## 问题陈述

当前调整布局比例只有两条路径：拖动某条边界上的 **Split Handle**，或显式执行 `spool layout profile set <slot> <ratio>`。两条路径都要求用户知道「第几个槽位」或精确命中边界，键盘用户无法在不碰指针的情况下调比例。

用户要的是三个作用于**焦点窗口**的快捷键：

1. **预设循环**：按一次切到下一个预设比例；
2. **步进增加**；
3. **步进减少**。

调节对象是**子级方向**：焦点窗口与它**直接邻居**之间那条分割线，也就是**最内层包含焦点的 Split**，而不是焦点所在容器与容器兄弟之间的线。

## 调研结论（代码证据）

### 1. 运行时 Split 总是二元，比例与子节点一一对应

- `ContainerNode::Split` 在通用层允许 `Vec<ContainerNode>` 与等长 `ratios`（`crates/spool-domain/src/tree.rs:36-41`），`ratios()` 直接返回该向量（`tree.rs:99-104`）。
- 但**运行时布局投影固定是二元的 Spine Tree**：`spine_tree()` 从 Window Chain 最后一个窗口开始，对 `slot = len-2 ..= 0` 逐层包成 `Split { children: [leaf(slot), 其余子树], ratios: profile.tree_weights(slot) }`（`crates/spool-domain/src/chain.rs:173-204`）。父节点永远只有两个子节点。
- `tree_weights(slot)` 返回归一化权重 `[r, 1-r]`，即**第一个（左/上）子节点占 `profile[slot]`**（`chain.rs:166-170`）。
- 多子 Split 只存在于通用 `ContainerNode` 的测试/构造 API，不会出现在 Known Space 的运行时布局里（`KnownSpaceView::spine_tree` 直接调用上面的 `spine_tree`，`crates/spool-domain/src/known_spaces.rs:426-428, 469-471`）。

### 2. 焦点窗口最内层 Split 与槽位索引

Spine Tree 的形状是右倾的：

```
spine([w0, w1, w2, w3])
= Split(depth 0)[ leaf(w0), Split(depth 1)[ leaf(w1), Split(depth 2)[ leaf(w2), leaf(w3) ] ] ]
```

- 焦点窗口在链中下标 `f`：
  - `f < len-1`：焦点是 **slot `f` 这个 Split 的第一个子节点**，最内层包含它的 Split 深度 = `f`，直接邻居 = 右/下侧子树里紧邻的窗口 `f+1`。
  - `f == len-1`（最后一个窗口）：焦点是 **slot `len-2` 这个 Split 的第二个子节点**，直接邻居 = 前一个窗口 `len-2`。
  - `len == 1`：没有 Split，无直接邻居。
- 因此焦点窗口对应的 **Slot Profile 槽位 = `min(f, len-2)`**；`ratio` 永远是**第一个子节点**的份额。若焦点是第二个子节点，焦点份额 = `1 - ratio`。
- Split Handle 的路径给出同一映射：`spine_slot_for_split_id(split_id)` 把 Spine Split 节点还原成槽位深度（`chain.rs:210-219`），`KnownSpaces::adjust_ratio` 只接受槽位 `< chain.len()-1`（`known_spaces.rs:1413-1438`）；`split_handle_placements` 对每个 Split 的相邻子节点对产出把手（`crates/spool-domain/src/overlay.rs:111-199`）。

### 3. `SetSlotProfileRatio` 语义与边界

- `EngineCommand::SetSlotProfileRatio { slot, ratio }`（`crates/spool-domain/src/engine.rs:32-35`）→ `KnownSpaces::set_current_slot_ratio`（`known_spaces.rs:652-673`）。
- `ratio` 必须满足 `0 < ratio < 1` 且有限（`SlotProfile::is_valid_ratio`，`chain.rs:107-110`），否则 `InvalidRatio`。
- `slot` 必须小于 `max(chain.len()-1, profile.ratios().len())`，否则 `InvalidSlot`（`known_spaces.rs:661-668`）。
- 写入成功后 EngineHost 立即执行一趟 settled layout 并持久化 Slot Profile（`crates/spool-daemon/src/engine_host.rs:514-519`）；布局趟次若遇到不可读窗口，会以 `LayoutFactsUnreadable` 置脏并在下一趟 reconcile 重试（`engine_host.rs:2766-2804`）。比例快捷键沿用这条路径，不新增写入机制。

### 4. 现有动作与落点

- 热键：`HotkeyCommand` → `hotkey_router::request_for_binding` → `RPCMethod::Layout` + `operation=…`（`crates/spool-daemon/src/hotkey_router.rs:8-70`）→ `parse_layout_request`（`crates/spool-daemon/src/lib.rs:1122-1155`）→ `EngineCommand`。
- 既有 `operation=profileSet` 需要显式 `slot` 与 `ratio`，**没有**作用于焦点窗口的动作；`EngineCommand::SetSlotProfileRatio` 目前只能从 CLI/RPC 带显式槽位调用。
- 结论：新增三个 hotkey action，复用 `SlotProfileEdited` 结果与既有布局/持久化路径；不新增 CLI 子命令。

## 语义

### 焦点份额（Focused Share）

设焦点窗口对应槽位 `s`，当前槽位比例为 `p[s]`：

- 焦点是第一个子节点（非最后一个窗口）：`share = p[s]`；
- 焦点是第二个子节点（最后一个窗口）：`share = 1 - p[s]`。

写入时反向换算：

- 第一个子节点：`p[s] = target`；
- 第二个子节点：`p[s] = 1 - target`。

例：预设 `0.382`、焦点在右侧（第二个子节点）→ 写入 `0.618`，焦点得到 `0.382`。

### 三个动作

| 动作 | 语义 | 边界 |
| --- | --- | --- |
| `layoutRatioCycle` | 找到严格大于当前 `share` 的最小预设；没有则环绕到第一个预设 | 预设由配置给出，必须在 `[0.1, 0.9]` 内严格递增 |
| `layoutRatioGrow` | `share + ratioStep` | 夹在 `0.1..=0.9` |
| `layoutRatioShrink` | `share - ratioStep` | 夹在 `0.1..=0.9` |

相等判断使用 `1e-9` 容差：当前 `share` 恰好等于某个预设时，循环切到下一个预设；等于最后一个时环绕。到达夹紧边界后动作仍是 no-op 成功（不改变 Slot Profile），不报错。

### no-op 与诊断

以下情况不写 Slot Profile、不写窗口：

| 情况 | outcome |
| --- | --- |
| 没有当前 Known Space | `noActiveSpace` |
| 焦点在 Floating Layer / 没有焦点 | `noFocusedTilingWindow` |
| 平铺链只有一个窗口（没有相邻边界） | `noRatioNeighbour` |
| Stage Manager 暂停 / floating geometry settling | 既有 `Paused` / `busy` 路径 |

daemon 对比例快捷键的上述 no-op 记一条 `com.spool` engine Notice 诊断（`reason`、`action` 字段），RPC 结果同时返回 `outcome`。

## 配置

新增两个顶层字段，均可省略：

```lua
-- 循环预设：焦点窗口自己的份额。必须严格递增，且每项在 0.1..0.9。
ratioPresets = { 0.2, 1/3, 0.382, 0.5, 0.618, 2/3, 0.8 }

-- 步进增减的步长，0 < ratioStep < 1。
ratioStep = 0.05
```

默认键位：

```lua
{ chord = "alt+0", action = "layoutRatioCycle" },
{ chord = "alt+equal", action = "layoutRatioGrow" },
{ chord = "alt+minus", action = "layoutRatioShrink" },
```

`alt+0` / `alt+equal` / `alt+minus` 当前都未被占用（既有 `alt+1..alt+6` 是 Space 切换）。为可读性，`KeyChord` 同时接受 `alt+=` 与 `alt+-` 作为 `equal` / `minus` 的别名。

配置校验规则：

- `ratioPresets` 必须是非空列表，每项是有限数字，`0.1 <= v <= 0.9`，且严格递增；违反任一条都让整份配置回退到内置默认，并给出包含索引/字段名的错误。
- `ratioStep` 必须是有限数字且 `0 < ratioStep < 1`。

> 说明：本规格按实现要求把「非递增」判为配置错误，因此预设的**循环方向固定为升序**；owner 早期提到的「任意列表与顺序」在此收窄为「任意一组升序预设值」。若要支持任意顺序循环，只需放宽这条校验，动作语义不变。

## 边界与非目标

- 不改 `spool-platform` 的窗口写入语义、`place`/`park` 或 collection behavior。
- 不新增 CLI 子命令；`spool layout profile set` 仍是显式槽位入口。
- 不引入新的指针交互；Split Handle 行为不变。
- 不持久化「焦点份额」：唯一持久事实仍是 Slot Profile 的槽位比例。
- 不处理 tiling 关闭/Stage Manager 暂停下的比例调节（沿用既有 `Paused`）。
- 不在本 feature 运行真机 probe；真机项标记 `待人工验收`。

## 验收

- [x] 焦点为非最后窗口时，`share` 直接写入槽位比例；焦点为最后窗口时取反。
- [x] 循环环绕、跳过、严格大于当前 share 的选择规则。
- [x] 步进增减在 `0.1` / `0.9` 夹紧。
- [x] 浮动焦点、无焦点、单窗口链均为 no-op 并返回明确 outcome。
- [x] 预设与步长的配置解析、默认值、非法值错误。
- [x] 三个热键动作经 `Layout` RPC 到达 `EngineCommand`，并沿用既有布局写入与不可读事实重试。
- [x] README、bundled default、GLOSSARY、ADR 同步。
- [ ] 待人工验收：真机按 `alt+0` / `alt+=` / `alt+-`，确认焦点窗口与直接邻居的边界按预设/步长变化，且浮动焦点无写入。

## 真机验证步骤（交给 owner）

1. 构建：`./scripts/build`。
2. 重启 daemon（App 或 `spool run`），确保新默认配置生效（`spool config check` 不需要；若用户配置文件存在但没有新字段，会取内置默认值）。
3. 在一个 Space 放 3 个平铺窗口，聚焦第 1 个窗口：反复按 `alt+0`，观察它与第 2 个窗口之间的边界在 `0.2 → 1/3 → 0.382 → 0.5 → 0.618 → 2/3 → 0.8 → 0.2` 间变化；第 3 个窗口不应改变与第 1 个窗口共享边界的方向。
4. 聚焦最后一个窗口（`alt+end`），按 `alt+0`：它应得到预设份额（例如 0.382），左侧邻居得到 `0.618`。
5. 连续 `alt+=` / `alt+-`：每次 5%，到 90% / 10% 停止。
6. `alt+g` 切到浮动层后按三个键：窗口不动，daemon 日志出现 `layout ratio shortcut has no target`（Notice）。
7. 只留一个平铺窗口再按：同样无写入，outcome 为 `noRatioNeighbour`。
