# 比例快捷键作用于焦点窗口与直接邻居的边界

## 背景

布局比例此前只能通过拖动 Split Handle 或 `spool layout profile set <slot> <ratio>` 修改，键盘用户必须先知道槽位编号或精确命中边界。新增三个焦点窗口快捷键（循环预设、步进增加、步进减少）必须先回答一个语义问题：**焦点窗口往往同时挨着两条边界**（与前一个窗口、与后一个窗口），键盘动作应该改哪一条？

## 决策

**改最内层包含焦点、且焦点是其直接子节点的那条 Split**，也就是焦点窗口与它**直接邻居**之间的边界；不是焦点所在子树与父级兄弟之间的边界。

在运行时 Spine Tree 里这条决策有确定的形状：

- Spine Tree 由 Window Chain 从尾到头右倾构建，每个 Split 固定二元，`ratios[0]` 属于第一个（左/上）子节点。
- 焦点在链下标 `f`：
  - `f < len-1` 时它是 slot `f` 的第一个子节点，直接邻居是 `f+1`；
  - `f == len-1` 时它是 slot `len-2` 的第二个子节点，直接邻居是 `len-2`；
  - `len == 1` 时没有相邻 Split。
- 因此全局槽位是 `min(f, len-2)`；`ratioPresets` 与 `ratioStep` 都表示**焦点自己的份额**，写入第二个子节点时取反（`ratio = 1 - share`）。

## 语义

- `layoutRatioCycle`：切到严格大于当前份额的最小预设，越过最后一个则环绕；相等用 `1e-9` 容差。
- `layoutRatioGrow` / `layoutRatioShrink`：份额 `± ratioStep`，夹在 `0.1..=0.9`。
- 浮动焦点、无焦点、单窗口链都是 no-op，返回 `noFocusedTilingWindow` / `noRatioNeighbour` 并记 Notice 诊断；不伪造「成功改变了布局」。
- 写入沿用 `SetSlotProfileRatio` 的既有路径：Slot Profile 是唯一持久事实，命令后立即 settled layout 并持久化；窗口事实不可读时沿用 `LayoutFactsUnreadable` 置脏重试。

## 考虑过的方案

- **改焦点子树与父级兄弟之间的边界**：否决。焦点窗口通常不是父容器的唯一子节点，那条边界的另一侧是一整个子树；用户说的是「与直接邻居之间的线」。
- **总是改前一个邻居的边界**：否决。对非链尾窗口，前一条边界是父级 Split，与「最内层」矛盾；只有链尾窗口才恰好是前一个邻居。
- **把 `ratioPresets` 解释为第一个子节点的份额**：否决。同一组预设会在链尾窗口上产生反向效果；用户的直觉是「焦点窗口占多少」。
- **新增一套独立的布局写入或持久化状态**：否决。Slot Profile 已经是唯一真值，新增状态会产生第二个比例来源。
- **允许任意顺序的预设列表**：暂不采用。当前实现要求严格递增，循环方向固定为升序；若将来需要「任意顺序循环」，放宽配置校验即可，动作语义不变。

## 后果

- `SlotProfileEditOutcome` 增加 `NoFocusedTilingWindow` 与 `NoRatioNeighbour`，命令结果能区分 no-op 原因。
- `LayoutConfig` 增加 `ratio_presets` 与 `ratio_step`；配置解析对空列表、越界、非严格递增、非有限值给出明确错误。
- 三个 hotkey action 经 `Layout` RPC 的 `ratioCycle` / `ratioGrow` / `ratioShrink` operation 到达 daemon，复用既有布局与重试路径。
- 焦点窗口的份额与槽位比例互为补集的关系成为可测试的领域行为，而不是 daemon 内的临时换算。
