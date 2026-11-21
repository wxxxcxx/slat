# Known Spaces 成为 per-Space 状态的唯一 owner

> **Status:** `ready-for-human`（只剩 07 号票的 human-required 验收）

## 问题陈述

Spool 当前把 Known Space 的状态分散在一个浅 facade 与多份并列存储中：活动 Space 的 Container Tree、Floating Layer 与 Focus Owner 有一套字段，非活动 Space 又有各自的映射；切换 Space 时通过 clone、take、put 在两组表示之间搬运。`Layout Memory` 和 `user_floating` 又没有完整跟随 Space 保存。结果是一个用户可见的 Space 切换或 Container 迁移是否正确，取决于多个 module 是否恰好按同一顺序更新所有字段。

维护者需要跨 `EngineState`、`WindowModel`、Container Tree、Floating Layer、Focus 与 Layout Memory 反复跳转，才能回答一个简单问题：这个 Known Space 现在到底拥有哪些窗口、哪棵树、哪个焦点和哪些布局事实。测试为了建立场景直接修改 root、focused node、layout memory 等内部状态，真正的用户行为 seam 反而没有被测试。

这不是单个 bug，而是 module 形状问题：Known Space 的一致性不变量没有唯一 owner。每当新增 Space 生命周期、跨 Space 迁移、浮动转换或布局缓存规则时，改动都会散射到 facade、host、interaction 和大量测试 setup 中。

## 解决方案

把 per-Space 状态深化为单一的 Known Spaces module。

- `KnownSpaces` 拥有当前 Space 与全部 `KnownSpaceState`。
- 每个 `KnownSpaceState` 拥有该 Space 的 Container Tree、Floating Layer、Focus Owner、`user_floating` 与 Layout Memory。
- 不再维护活动 Space 的第二套 tree/layer/focus 镜像。
- 生产调用方只能通过行为操作修改 Known Space，通过不可变 projection 读取。
- 切换 Space、跨 Space 迁移 Container、更新成员或焦点时，所有相关状态由同一个 implementation 原子地维护。
- 删除生产 interface 上的 `WindowModel`、`model()` 与 `model_mut()` 旁路。
- 测试以“准备 Known Space 世界、执行用户可见操作、观察 outcome 与只读 projection”为主 seam。

## 用户故事

1. 作为 Spool 用户，我想在切换 Space 后恢复原来的 Container Tree 与比例，以便返回时布局保持原样。
2. 作为 Spool 用户，我想在切换 Space 后恢复 Floating Layer 的顺序与 MRU，以便浮动窗口层级不漂移。
3. 作为 Spool 用户，我想在切换 Space 后恢复 Tiling 或 Floating 焦点，以便键盘操作从正确位置继续。
4. 作为 Spool 用户，我想让用户手动浮动的窗口在所属 Known Space 切换后仍保持浮动，以便 `user_floating` 不丢失或串 Space。
5. 作为 Spool 用户，我想让 Layout Memory 跟随 Known Space 保存，以便返回后不会使用另一个 Space 的 effect 或 live-frame 事实。
6. 作为 Spool 用户，我想让一个 Space 的成员变更只清理该 Space 的布局记忆，以便无关 Space 不被无谓重算。
7. 作为 Spool 用户，我想把 Tiling Container 从一个 Known Space 移到另一个 Known Space，以便整棵子树和 ContainerID 保持稳定。
8. 作为 Spool 用户，我想把 Floating Container 移到另一个 Known Space，以便窗口身份、浮动状态和焦点记忆正确迁移。
9. 作为 Spool 用户，我想让跨 Space 迁移失败时不留下半迁移状态，以便源 Space 和目标 Space 都不会出现幽灵窗口。
10. 作为 Spool 用户，我想让目标 Known Space 不存在时明确要求先创建它，以便普通查询不会静默产生空树。
11. 作为 Spool 用户，我想让跨 Space Container 操作返回明确 outcome，以便 CLI、RPC 和测试能区分成功、not found、cross-tree unsupported 与部分失败。
12. 作为 Spool 用户，我想让一个窗口只属于它在 Known Spaces 中的所有合法位置，以便全局成员查询不会漏掉不可见 Space 中的窗口。
13. 作为 Spool 用户，我想让窗口关闭时从所有 Known Spaces 的 Tree、Floating Layer、Focus 和 Layout Memory 中清理，以便不会留下幽灵槽位。
14. 作为 Spool 用户，我想让窗口从一个 Space 迁入另一个 Space 时同时清理源和目标中的旧记忆，以便布局不会使用过期的前后事实。
15. 作为 Spool 用户，我想让 Known Space 的创建成为显式状态转换，以便系统报告的新 Space 不会仅因一次读取就改变引擎状态。
16. 作为 Spool 用户，我想让当前 Space 可以是空 Known Space，也可以暂时没有 active Space，以便启动和生命周期边界有明确状态。
17. 作为 Spool 维护者，我想让 Known Space 只有一份 canonical 表示，以便理解状态时不需要对照活动字段与 per-Space 映射。
18. 作为 Spool 维护者，我想让 Focus Owner 的合法化发生在 Known Space implementation 内部，以便调用方不再手动同步 Focus 与 Tree。
19. 作为 Spool 维护者，我想让 ContainerID 到 Known Space 的定位由同一个 module 提供，以便调用方不再扫描全部树猜测归属。
20. 作为 Spool 维护者，我想让读操作返回不可变 projection，以便布局、tree payload 和测试可以读取状态但不能绕过 seam 修改。
21. 作为 Spool 维护者，我想让全部写操作表达业务行为与 outcome，以便 Space 不变量集中在一处并可由测试穿过公开 interface 验证。
22. 作为 Spool 维护者，我想让 `EngineState` 只作为命令入口/adapter，以便命令语义与状态所有权分开。
23. 作为 Spool 维护者，我想让测试不再调用 `model_mut().tree.set_root()` 之类的内部 setup，以便行为变化不会轻易破坏测试结构。
24. 作为 Spool 维护者，我想保留一个明确的 test-only fixture seam 来一次建立完整 Known Space 世界，以便复杂 EngineHost 场景仍可准备代表性树而不暴露 production 可变 interface。
25. 作为 Spool 维护者，我想以扩张—收缩方式迁移，以便每一步都保持测试绿灯，而不是一次修改所有调用点。
26. 作为 Spool 维护者，我想让旧的 `WindowModel` 与可变 facade 在迁移完成后彻底删除，以便不会保留第二套写入口。
27. 作为 Spool 维护者，我想让 Known Space 的术语与 ADR 保持稳定，以便现有 specs、tickets 和诊断仍能准确导航。
28. 作为 Spool 用户，我想让这次 deepening 不改变 Drag to Swap、split handle、Focus、Floating、Space 切换和 Manual Reconcile 的可见行为，以便架构重构不引入产品回归。

## 实现决策

### 术语与 module

- 保留领域术语 **Known Space**。
- 新的 collection module 名为 **KnownSpaces**。
- 单个 per-Space 状态名为 **KnownSpaceState**。
- `KnownSpaces` 是 Known Space 状态的唯一 owner。
- `KnownSpaceState` 是 Tree、Floating Layer、Focus、`user_floating` 与 Layout Memory 一致性的唯一 implementation 中心。

### Canonical 表示

`KnownSpaces` 使用单一 canonical 表示：

```text
KnownSpaces
  current_space: Option<SpaceId>
  spaces: Map<SpaceId, KnownSpaceState>
```

活动 Space 不再额外复制 tree、floating layer 或 focus。任何“当前”读取都从 `current_space` 对应的 `KnownSpaceState` 投影。

### KnownSpaceState 的持有范围

每个 `KnownSpaceState` 持有：

- Container Tree
- Floating Layer，包括其顺序、MRU、分类缓存与浮动窗口状态
- Focus Owner
- `user_floating` 集合
- Layout Memory

不属于 `KnownSpaceState` 的事实：

- 全局 tiling enabled 开关
- 单次布局/reconcile 使用的 screen bounds
- Visible Space 与 display ownership
- Dirty Mark、Gate 和 Engine Loop cadence

`screen_bounds` 只作为布局或 reconcile 调用的运行期上下文传入；`tiling_enabled` 继续属于 engine/daemon 的全局开关。

### Focus 与 `user_floating`

- 每个 Known Space 只有一个 Focus Owner。
- 切换 Space 不复制或重建 Focus；直接使用目标 `KnownSpaceState` 的 Focus Owner。
- 目标 Focus 失效时，由 `KnownSpaces` 内部按 Tree 与 Floating Layer 重新恢复，不要求调用方再调用 `synchronize_focus_from_tree()`。
- `user_floating` 是 per-Known-Space 状态，必须随 Space 保存与恢复。
- Floating Layer 的分类缓存随该层的 Space 一起保存。

### Layout Memory

- Layout Memory 是 per-Known-Space 状态。
- 切换 Space 不清空目标 Space 的 Layout Memory。
- 窗口移出某个 Known Space 时，在该 Space 中 forget 对应窗口。
- 窗口跨 Space 移动时，源与目标都清理可能过期的窗口事实。
- retile 当前 Space 只清当前 Space 的 Layout Memory。
- 可见布局变化只影响需要重新计算的 Known Space。
- Manual Reconcile 不清空全部 Known Space 的 memory；失效清理仍由具体行为决定。

### 创建与切换

- 只有显式 `ensure_space` 行为可以创建 Known Space。
- 查询、切换或普通成员操作不得因 miss 而静默创建空树。
- `switch_space` 只改变当前 Space 引用，不 clone/take/put 状态。
- 没有 active Space 是合法状态；依赖当前 Space 的命令返回明确 no-active outcome 或不执行。

### 写入 interface

- 生产代码不暴露可变 Container Tree、Floating Layer、Focus Owner 或 Layout Memory。
- 写入只通过行为操作表达，例如：
  - 创建与切换 Known Space
  - 插入、移除或重新分类窗口
  - 更新 Focus
  - 调节 ratio
  - 交换 Container
  - 跨 Space 移动 Container
  - retile 或清理布局记忆
- 每个可能失败的行为返回明确 outcome；调用方不先取内部状态、修改、再自己补做收尾。
- 跨 Space 迁移在 implementation 内完成验证与 staging；失败时源和目标都保持不变。

### 读取 interface

- 读取返回不可变 projection 或短生命周期的只读 view。
- projection 可暴露 Tree 结构、Floating Layer、Focus、窗口归属、Container 身份与 Layout Memory 摘要。
- 读取结果不得提供通往可变 Tree、Focus 或 Memory 的引用。
- 布局计算、tree payload、status 和测试共享同一类只读事实，不各自复制状态。

### Container identity

- `KnownSpaces` 唯一维护 `ContainerID` 到 Known Space 的定位。
- 调用方不扫描多个 Tree 猜测 Container 属于哪个 Space。
- 跨 Space 是否允许某类操作由 implementation 统一判断并返回 typed rejection。

### EngineState 的角色

- `EngineState` 保留为用户命令入口/adapter，可继续解释 `EngineCommand` 并投影 `EngineCommandResult`。
- `EngineState` 不再暴露 `model()` 或 `model_mut()`。
- `WindowModel` 的 per-Space 状态职责由 `KnownSpaces` 吸收。
- `EngineState` 不持有第二套 Tree、Floating、Focus 或 Layout Memory 真相。

### 测试 seam

- 主 seam 是 `KnownSpaces` 的公开行为 interface。
- 测试按“建立 Known Space 世界 → 执行用户可见行为 → 观察 outcome 与只读 projection”组织。
- 不测私有字段布局，不直接断言 `space_trees`、`focus_owner` 等内部存储。
- 复杂 EngineHost 场景允许通过明确的 test-only fixture seam 一次导入完整 Known Space 世界；该 seam 不进入 production interface。
- 保持现有 Container Tree、Floating Layer、Focus、Layout Memory 的纯 domain 测试作为内部策略证据，但它们不能替代 Known Space 行为测试。

### 迁移策略

采用扩张—收缩：

1. 加入 `KnownSpaces` 与 `KnownSpaceState`，先打通 Known Space 创建/切换与完整状态保存。
2. 迁移 `EngineState` 的用户命令与 Known Space 生命周期调用者。
3. 迁移 `EngineHost`、interaction、restore/reconcile 等读取与写入调用者。
4. 迁移测试到行为 seam，保留 test-only fixture 构造初始世界。
5. 删除 `WindowModel`、`model()`、`model_mut()` 和活动状态镜像实现。

每一步都必须保持绿灯，避免一次性修改全部调用点。

### 文档决策

- 新增 ADR：**Known Spaces 是 per-Space 状态的唯一 owner，production 不暴露可变 Tree、Focus 或 Layout Memory**。
- 更新 `Known Space` 的术语说明，明确它拥有该 Space 的完整引擎状态，而不只是“曾经创建过一棵树”。
- 不与现有 ADR-0003、0004、0006、0012 冲突：
  - Focus 仍由 Tree walk 决定。
  - Floating Layer 仍与 Tree 并列。
  - Layout Memory 仍只保存布局事实。
  - Tiling/Floating 的统一身份与限制不变。

## 测试决策

### 主行为 seam

`KnownSpaces` 的公开行为 interface 是唯一主 seam。测试应能覆盖：

- Known Space 的显式创建与 no-active 状态
- 切换 Space 后 Tree、比例、Floating Layer、Focus、`user_floating` 与 Layout Memory 的恢复
- 同一 Known Space 内插入、移除、分类、焦点恢复与 Layout Memory 清理
- Tiling Container 的跨 Space 原子迁移
- Floating Container 的跨 Space 原子迁移与焦点恢复
- 跨 Space 迁移失败时源和目标完全不变
- ContainerID 到 Known Space 的统一查询
- 全部 Known Spaces 的受管窗口查询与成员清理
- 读取 projection 不泄漏可变内部状态

测试期望值来自用户可见的 Space 切换、Container 操作和只读状态，不复制 implementation 的字段更新顺序。

### 迁移兼容测试

扩张期间同时运行旧 facade 与新 module 的行为对照，覆盖：

- 当前 Space 的 Tree 与 Floating 结果一致
- per-Space 切换结果一致
- Focus Owner 与恢复结果一致
- 同一 Container 操作产生相同 typed outcome
- Layout Memory 清理范围符合新规则

旧 facade 删除后，这些对照测试转为 KnownSpaces 的终态行为测试，不保留对内部存储的重复断言。

### EngineHost 场景

重新组织现有 Space lifecycle、interaction、reconcile、restore 场景，使其使用 test-only fixture 建立初始世界，再通过用户命令与 KnownSpaces 操作驱动。重点验证：

- Drag to Swap、split handle 与 Space 生命周期组合不回归
- Focus 与 Floating 在 Space 切换后恢复正常
- 跨 Space move 的 platform outcome 与 membership readback 语义不变
- Manual Reconcile 不清空无关 Known Space 的 Layout Memory

### 先例

- `ContainerTree`、Focus 与 Floating Layer 的纯 domain tests 继续作为内部策略证据。
- 现有 `EngineState` 命令结果测试可作为命令 adapter 行为先例。
- 现有 EngineHost Space lifecycle 与跨 Space move 测试可作为端到端 adapter 场景先例。

## 不在范围内

- 修改 Engine Loop、Dirty Mark、Gate 或 Reconcile 调度。
- 拆分 Dirty Scope。
- 修改 Visible Space、display ownership 或 Session Window Set Observer。
- 修改 Tiling/Floating 的分类策略与 Layer 语义。
- 修改 Local IPC、CLI 或 RPC wire schema。
- 修改 Drag to Swap、Drop Zone、split handle、Focus 或 Floating 的用户可见行为。
- Known Space 持久化、磁盘恢复或跨 daemon 生命周期保存。
- 按 display 拆分 Known Space；一个 Known Space 仍可由多块显示器的 Visible Space 映射引用。
- 为性能目标重写 Container Tree 或 Layout Memory 的内部算法。

## 补充说明

现有 `Known Space` 的定义强调“已经创建过 Container Tree”，但这次 deepening 让该概念承担更完整的领域职责：一个 Known Space 是 Spool 为某个 macOS Space 保存的全部引擎状态。这个范围必须在术语与 ADR 中写明，避免未来把 Tree、Floating、Focus 或 Layout Memory 再拆回分散 owner。

这次改动不应变成纯机械地给字段加 private。真正的验收标准是：调用方与测试不再需要知道活动 Space 与历史 Space 的双重表示，也不再需要手工补做 Focus、`user_floating` 或 Layout Memory 的同步。
