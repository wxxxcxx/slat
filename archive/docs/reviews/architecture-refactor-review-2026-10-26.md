# 架构级重构机会复审（2026-10-26）

对象：Spool macOS 窗口管理器源码（`src/`，141,041 行，其中 `src/tests/` 40,162 行）。
基线：`main` HEAD = `69d9ecf`（merge `wxxxcxx/tiled-move-snapback`）。
本次是只读复审：**没有修改任何源码**，没有 commit/merge/push 之外的写操作，只新增本文档。
主工作区 `/Users/W/Workspace/Personal/spool` 的未提交文件 `src/manager/windows.rs` 未被读取为可写目标、未被修改。
真实 service PID 28772 未被操作。

本文档由派发任务 `task_f98a3750f587` 的 worker 撰写，范围为「继续寻找与 logical `WindowItem` 重构同类的机会」：
合并重复形态、把下层细节藏到单一 owner 后面、减少分支和手工同步；不是代码洁癖清单。

测试基线（本 worktree 实测，不是引用旧文档）：

```text
cargo test -p spool         → 1881 passed; 0 failed; 2 ignored; 21.22s
```

## 0. 结论摘要

八个候选按「收益 → 风险 → 迁移成本」排序，三项独立评级见每节末尾。

| # | 候选 | 收益 | 风险 | 迁移成本 | 建议 |
| --- | --- | --- | --- | --- | --- |
| C1 | 合并 `Column` 与 `ColumnState` 为单列类型；height item 状态回到 item | 高 | 中 | 中 | **现在做（切片 1）** |
| C2 | 用 `IntentTicket` 取代 `FrameIntent` 六元组 + `GeometryContext` | 中-高 | 低 | 低 | **现在做** |
| C3 | Tiling 资格单值化：`TilingState` 回到组件，删掉 marker 双向转换 | 中-高 | 中 | 中 | **现在做（切片 1）** |
| C4 | Tabs 命令站点单一解析器（4 处重复前置闸门） | 中 | 低 | 低 | 现在做（最便宜） |
| C5 | Space/会话「此刻能否动作」单一闸门 | 中 | 低-中 | 低 | 下一轮 |
| C6 | Tabs 事务 epoch：selection revision / presentation generation / raise generation 合一 | 中 | 中 | 中 | 暂缓 |
| C7 | 完成 ADR 0001 声明的 frame 兼容层清退 | 中 | 中 | 中 | 暂缓（需先做 C2） |
| C8 | 两个 AppKit bar 共享底层 chrome 原语（**不是**共享 surface） | 低-中 | 低 | 低 | 顺手做 |

**推荐现在做的三个**：C1、C2、C3（C4 可作为 C1 的同批顺带项，因为它是四行级别的机械合并）。
**明确不推荐**：把 `Desired/Presented/Observed` 合成单个组件；把所有 Window marker 合成单个 `WindowLifecycle` 枚举；
给两个 bar 建共享 surface 抽象；重做 `WindowSet`/查询 wire 模型；把测试拆分当独立项目。
理由见第 5、6 节，三条都在「看起来像重复、其实是必要分层」的一侧。

## 1. 判定口径

沿用 [同一数据的多种读取路径](../wayfinding/read-path-consistency/map.md) 的三档，但本文判的是**结构**而非读取路径：

- **真重复（要合并）**：同一事实有两套表示，且没有任何一方是另一方的纯投影；改动一处必须手工改另一处。
- **部分有意（要收口读写口，不动分层）**：分层合理，但两个 owner 各自回答同一个判断问题，未来会漂移。
- **有意分层（不要动）**：平台边界、观测 vs 意图、纯函数 vs 运行时，属设计。

所有行号均以 `69d9ecf` 为准，本人复核过。下文 `marker`（标记组件）、`owner`（唯一写入方）、`intent`（作者意图）、
`observation`（原生观测）等词见文末术语表。

## 2. 八个候选

### C1 合并 `Column` 与 `ColumnState`；height item 状态回到 item

#### 当前具体的重复/同步点

- `src/ecs/layout.rs:963-971` — `LayoutStrip` 用两个并行 `VecDeque` 表示同一批列：
  `columns: VecDeque<Column>` 与 `column_states: VecDeque<ColumnState>`。列的身份同时存在于两处（`Column` 的首 item、
  `ColumnState.id`），只能靠**下标**对齐。
- 手工成对编辑点共 12 处：`:1265-1335`（插入/移动/追加）、`:1486-1494`（tab group 重排）、`:1510-1562`（remove + 条件插回）、
  `:1670-1679`（stack）、`:1759-1768`（unstack）、`:3476`。其中 `:1671`、`:1670`、`:1759` 用
  `.expect("column metadata")` / `.unwrap()` 断言下标仍然成立——这正是「对不齐就 panic」的写法。
- `src/ecs/height_intent.rs:35-45` — `StackItemState { id: StackItemId, weight, intent_revision, members: Vec<Entity>, … }`
  又把 item 的成员、权重、修订号存了一遍，挂在 `ColumnState.height_items`（`src/ecs/layout_intent.rs:49`）里。
  它与 `WindowItem { id: StackItemId, members }`（`src/ecs/layout.rs:717-723`）是同一事实的两份表示。
- `src/ecs/height_intent.rs:473-517` — `sync_height_items()` 每次结构性改动后重算这份副本：先按 `id` 匹配，
  匹配不到再按「共享任一 member」模糊匹配，再不行就 allocate 新 id，最后用 `used` 集合去重。
  `structure_changed()`（`src/ecs/layout.rs:1218-1224`）无条件调用它。
- 生产代码有 71 处读这对并行结构、80 处读 height item（`column_state(`/`column_states()`/`height_state(`/`column_height_items(`，
  分布在 13 个文件；`src/commands/column_width.rs` 20 处、`src/ecs/tabs_runtime.rs` 11 处。

#### 为什么现在是问题

`sync_height_items()` 是一段**模糊匹配的再推导**：它必须存在，因为结构性编辑只保证了 `Column` 正确，
`ColumnState` 由算法补齐。模糊匹配的三个分支意味着「哪个 item 是上一个 item」在边界情况下由启发式决定
（例如同一窗口从 A 列 stack 到 B 列再 split 回来，权重是否继承取决于两次结构编辑之间 `sync` 是否跑过）。
同时 12 处成对编辑里的 `unwrap()/expect()` 说明：任何新增结构性操作都必须记住「两处一起改」。
这正是 logical `WindowItem` 重构刚刚消灭掉的那类耦合（`ColumnKind` 与 `StackItemSet` 的重复），只是楼下还有一层。

#### 建议的目标模型

```rust
struct Column {
    id: ColumnId,            // identity that TabsSelectionState keys on
    items: Vec<WindowItem>,  // WindowItem 新增 weight / intent_revision / native_height_constraint
    width: WidthIntent,
    width_revision: u64,
    height_revision: u64,
    height_policy: HeightPolicy,
    scroll_offset_y: i32,
    …                        // configured_width / config_source / constraints / restore_width
}
struct LayoutStrip { columns: VecDeque<Column>, structure_revision: u64, … }
```

`StackItemId` 与 `ColumnId` 仍是稳定 id（`TabsSelectionState` 以 `(strip, ColumnId)` 为键、`TabsOwned.column` 存 `ColumnId`，
所以 id 不能退化成下标）；`sync_height_items` 整体删除，权重与原生高度约束跟着 item 走，结构编辑不再需要搬运。

#### 首个可验证迁移切片

保留 `column_state(index) -> ColumnView<'_>`（对同一个 `Column` 的借用视图，字段只读）与 `column_states()`（迭代同视图），
让 71 处调用点先零改动编译；然后把 `height_items` 换成 `WindowItem` 上的字段，删掉 `sync_height_items`，
跑 `cargo test -p spool -- layout_strip:: height_intent:: column_intent::`。切片完成的判据：
`sync_height_items` 与 `structure_changed` 的调用不再出现，且 `src/ecs/layout.rs` 里不再有 `.expect("column metadata")`。

#### 不能破坏的 invariants

1. `ColumnId` 跨重排、split、unstack 保持稳定（`TabsSelectionState`、`TabsOwned.column`、bar 的 `TabsBarClick.column` 依赖它）。
2. item 身份继承规则不变：原生 tab 重组走 `WindowItem::adopt_identity`，split 走 `fresh_identity`（ADR 0027）。
3. 授权权重在结构编辑中存活（`src/ecs/layout.rs:1400-1405` 的注释即此约束），且 `intent_revision` 只在编辑时推进（ADR 0011）。
4. `structure_revision` 仍是「一次结构变更 = 一次推进」，bar 用它作 generation 栅栏（`src/ecs/tabs_runtime.rs:848`）。

#### 预计测试影响

`src/tests/layout_strip.rs`（51 个测试）、`src/tests/layout_ops.rs`（46）、`src/tests/column_intent.rs`、
`src/tests/height_intent.rs`（1181 行）+ `src/ecs/layout.rs:2095` 与 `src/ecs/height_intent.rs:1132` 的内联测试。
预期是**机械改动**：只要 `column_state()` 视图保留，断言不需要改语义；有风险的只有直接构造 `ColumnState`
的测试（需改构造器）。收益高、风险中、成本中。

---

### C2 用 `IntentTicket` 取代 `FrameIntent` 六元组 + `GeometryContext`

#### 当前具体的重复/同步点

同一句「这次写入绑定的是哪一次作者编辑」被三处表示：

- `src/ecs/reconcile.rs:96` — `type FrameIntent = (ColumnId, u64, u64, u64, u64, i32);`
  （列 id、列宽修订、结构修订、列高修订、item 修订、解析后槽宽）。构造点是一段位置元组字面量
  `src/ecs/reconcile.rs:1655-1666`；比较点是 `field_changed()` 里的 `previous.5 != current.5`
  与 `previous.4 != current.4`（`src/ecs/reconcile.rs:458-465`、`:479-491`）——按**下标**取字段。
- `src/ecs/window_geometry.rs:41-52` — `GeometryContext { column, intent_revision, structure_revision, height_revision,
  height_viewport, height_participants, effective_height, effective_width, configuration_tick, target }`：
  同一个问题，用命名字段写了第二遍（`capture()` 在 `:54-83` 从 strip 重新读这 6 个事实）。
- `src/ecs/tabs_runtime.rs` — 同一思路的第三份，用两个计数器成对比较：
  `TabsPresentationState.{generation, selection_revision}`（`:106-141`）、`TabsRaisePermit.{selection_revision, generation}`
  （`:142-149`）、`TabsOwned.presentation_generation`（`:98-103`）。栅栏点：`:1142`、`:1168-1169`、`:1204-1205`、`:1264-1265`。
- 支撑这些事实的修订号共 7 个：`LayoutStrip.structure_revision`（layout.rs:967）、`ColumnState.intent_revision`
  与 `height_revision`（layout_intent.rs:50,53）、`StackItemState.intent_revision`（height_intent.rs:39）、
  `TabsSelectionState.revision`、`TabsPresentationState.generation`、`TabsRaiseState.generation`（tabs_runtime.rs）。

#### 为什么现在是问题

「写回/对齐是否还属于同一次编辑」是 ADR 0011 的核心判据，当前由**四个消费者各自挑自己的子集**回答：
reconcile 看第 3/4/5 位，window_geometry 看全部 6 个命名字段，tabs 看两个计数器的组合，bar 看 `structure_revision`。
元组的危险是具体的：`FrameIntent` 里两个 `u64` 相邻且同型，交换两位不会有任何编译错误，而后果是
「一次未实现的宽度编辑被当成高度编辑对齐」（ADR 0011 明确禁止的串台）。
`GeometryContext` 与 `FrameIntent` 是同一概念的两次建模，任一方新增维度（例如把 viewport 也纳入）都必须同时改三处消费逻辑。

#### 建议的目标模型

```rust
// 一个值，一个 owner：LayoutStrip 负责给出，其他模块只读。
pub(crate) struct IntentTicket {
    pub column: ColumnId,
    pub structure: u64,
    pub column_width: u64,
    pub column_height: u64,
    pub item: (StackItemId, u64),
    pub width_slot: i32,
    pub height_slot: i32,
}
impl LayoutStrip {
    pub(crate) fn intent_ticket(&self, entity: Entity) -> Option<IntentTicket>;
    pub(crate) fn intent_ticket_is_strictly_newer(prev: IntentTicket, next: IntentTicket) -> bool;
}
```

reconcile 的「这一轮是否绑定了新编辑」变成 `IntentTicket::newer_than` 的**一个命名方法**，
而不是两处下标比较；`GeometryContext` 缩成 `{ ticket: IntentTicket, target: IRect, configuration_tick: u32 }`。

#### 首个可验证迁移切片

先在 `src/ecs/layout.rs` 定义 `IntentTicket` 与 `intent_ticket()`，把 `reconcile.rs` 的 `type FrameIntent`
替换为该类型（元组→命名字段是纯机械改动），把 `field_changed` 的闭包换成
`next.column_width != prev.column_width` / `next.item != prev.item`。行为零变化，编译期即可证明两位不再可交换。
第二片再把 `GeometryContext.capture` 改成复用 `intent_ticket()`，删掉重复的 6 次 strip 读取。

#### 不能破坏的 invariants

1. ADR 0011：只有「绑定到某次编辑」的那一轮可以用改写表达「这次编辑没实现」；纠正、漂移、外部位移都不得改写 width/height。
2. 一个窗口的 round 被丢弃重建（startup defaults、Space 重分配）后，未答复的编辑仍被识别为新编辑
   ——`WindowStateSync.last_bound_intent` 必须继续在 round 之外保存（`src/ecs/reconcile.rs:154-168` 的注释即此约束）。
3. `height_revision` 与 item 的 `intent_revision` 必须**分开**表示：列高编辑不能让无关邻居跟着对齐。

#### 预计测试影响

`src/tests/window_state_sync.rs`（93 个测试，5340 行）里点名依赖此语义的至少 3 个：
`frame_correction_yields_to_new_intent_before_commit`、`window_state_sync_bounds_retries_for_a_constrained_tiled_window`、
`unrelated_unsupported_width_does_not_block_valid_stack_frame_commit`。类型级改动，测试源码不需要改。
收益中-高、风险低、成本低——**性价比最高的一个**。

---

### C3 Tiling 资格单值化：`TilingState` 回到组件，删掉 marker 双向转换

#### 当前具体的重复/同步点

- 权威枚举已存在：`src/tiling_core.rs:90-104` `TilingState { NewWindow, PendingSize, Tiled, FloatingTooLarge(axes),
  FloatingConstraintConflict, FloatingFitRecovered(reason) }`。
- ECS 侧却把它拆成两个 marker + 一个 bool：`Floating`（`src/ecs.rs:568`）、
  `TilingIneligibleFloat { strip, item, reason, axes, diagnostic }`（`src/ecs.rs:570-580`），
  再加 `RetilePending`（`src/ecs.rs`，用于「等原生归属稳定后重试」）。
- `src/ecs/tabs_runtime.rs:1962-1991` `marker_for_state()` 与 `:1993-2003` `state_for_marker()` 是**双向转换**：
  枚举 → marker（丢掉 `NewWindow/PendingSize/Tiled` 三态，只留「不合格」），marker → 枚举（靠 `diagnostic` 字段还原）。
  双向转换本身就是「两套表示」的证据。
- 同一事实又被投影成第三个形态：`src/ecs/layout.rs:3120` `tiling_eligible: !tiling_ineligible`（bool），
  由 `src/ecs/render.rs:373-377` `item_is_eligible()` 消费。
- 第四个判定器：`src/ecs/tabs_runtime.rs:1441-1472` `item_is_tabs_participant()`，用 5 个布尔
  （`visibility.is_some() || floating || fullscreen || parked || ineligible`）+ 原生轴分类重新回答。
- 第五个：`src/ecs/params.rs:300-307` `TrackedWindowState::is_tiled()/is_visible()`（`!floating`、`visibility.is_none() && !parked`）。
- `src/ecs/tabs_runtime.rs:2005-2050` `demote_ineligible_items()` 在降级时**直接把成员从 `LayoutStrip` 里删掉**
  并插入 `Floating` + marker：结构性成员关系有了第二个写入方（另一个是 triggers 的 retile 路径）。

#### 为什么现在是问题

「这个 item 能不能参与平铺」有 5 个答案来源，其中 3 个可以从另外 2 个推导。危险的不是重复本身，而是
**它们不总是同时更新**：`tiling_eligible` 是 render 快照里的 bool，每帧重算；`TilingIneligibleFloat` 是组件，
只在 `tabs_runtime` 诊断/降级时写；`Floating` 又被 17 个文件读写（88 处引用）。
`state_for_marker()` 的存在说明有人需要把 marker 还原成枚举——即消费方已经怀疑组件不再等于枚举。

#### 建议的目标模型

单一组件保存类别，marker 只作为派生查询面（或用 `By<P>` 派生查询替代）：

```rust
#[derive(Component)] struct Tiling { state: TilingState, strip: Option<Entity>, item: Option<StackItemId> }
// 唯一写入方：一处 `apply_tiling_decision(entity, decision)`，同时负责 strip 成员关系 + Floating 兼容位
// 唯一判定读：Windows::participation(entity) -> Participation { Tiled, Floating(reason), Pending, Unknown }
```

第一条切片先只做**读**：把 `render.rs::item_is_eligible`、`tabs_runtime::item_is_tabs_participant`、
`params::TrackedWindowState::is_tiled/is_visible` 三处判定合并成 `Windows::participation()` 一处实现，
并加一条断言测试：三处旧实现与新实现在随机 fixture 上答案一致。第二片再动写入与 `Floating` 兼容位。

#### 不能破坏的 invariants

1. `FloatingFitRecovered` 语义：尺寸重新合格但仍浮动，直到显式 retile（ADR 0024）。
2. `NativeWindowSizeRange::Unknown` 永不降级成「无约束」（`src/ecs.rs:496-510` 注释、ADR 0023）。
3. 降到浮动时 item 的 identity 与权重不丢（`TabsOwned`/`StackItemId` 保持）。
4. 结构成员关系的写入方收敛到「一处」才算完成；在此之前不得增加第三个写入方。

#### 预计测试影响

`src/tests/tiling.rs`（1125 行）、`src/tests/tabs.rs`、`src/ecs/tabs_runtime.rs:3691-3946` 的 marker 断言
（这些断言目前直接检查 `TilingIneligibleFloat` 存在/字段，迁移后应改为检查 `Tiling.state`）、`src/ecs/render.rs:2198`。
收益中-高、风险中（涉及浮动/降级路径）、成本中。

---

### C4 Tabs 命令站点单一解析器（4 处重复前置闸门）

#### 当前具体的重复/同步点

`src/ecs/tabs_runtime.rs` 的四个命令系统各自重复同一段 12-40 行前置闸门：

| 函数 | 起始行 | 闸门内容 |
| --- | --- | --- |
| `command_tabs_step` | `:703` | mode / mission control / initializing / config / active display / active strip / visible space / viewport / `resolve_tabs_column` |
| `command_tabs_select` | `:808` | 同上，但 strip 由 `target.space_id` 反查，另加 `structure_revision != target.generation` 栅栏 |
| `command_tabs_scroll` | `:924` | 与 step 相同 + 阈值校验 + `scroll.clear()` 失败分支 |
| `diagnose_active_tabs_runtime` | `:1503` | 同一批输入的诊断变体（`mission_control`/`initializing` 在 `:1646` 再判一次） |

闸门文本几乎逐字相同（`:723-728` vs `:826-833` vs `:948-955`），差别只有「失败时是否清空 scroll/selection」。
`resolve_tabs_column`（`:530-598`）本身已经是一个好的共享点，缺的是**它上游**那段。

#### 为什么现在是问题

四个闸门必须回答完全相同的问题（哪个 Space、哪个列、是否可动作），但每个都自己拼装 9 个 Query/Res。
任何新增条件（例如「拖动中的 bar 不接受点击」）只加在其中一个，就会出现「step 能用、scroll 不能用」
这类只有真机才发现的漂移。这也是 `mission_control`/`initializing` 在 `src/` 内出现 15 处判定的来源之一（见 C5）。

#### 建议的目标模型

```rust
#[derive(SystemParam)]
pub(crate) struct TabsCommandSite<'w, 's> { … }   // 持有 9 个输入
impl TabsCommandSite<'_, '_> {
    fn resolve(&self, target: TabsCommandTarget) -> Result<ResolvedTabsSite, TabsNoOp>;
    // ResolvedTabsSite { strip_entity, strip, column, viewport, viewport_size, focused }
    // TabsNoOp 承载现有失败分支语义（清空 scroll / 清空 selection / 静默返回）
}
```

四个系统变成「`let site = match site.resolve(..) { Ok(s) => s, Err(noop) => return noop.apply(..) }`」+ 各自的动作。

#### 首个可验证迁移切片

只迁移 `command_tabs_step` 与 `command_tabs_scroll`（两者闸门完全相同），保留另外两处原样，
用现有测试证明行为一致；再迁移 `select`（它有 `space_id` 反查与 generation 栅栏，差异需要显式参数化）。

#### 不能破坏的 invariants

1. `select` 只能作用于「点击命名的那一个 Space」，不得回落到 ActiveDisplay（`:836-841` 注释即此约束）。
2. `select` 的 `structure_revision != target.generation` 栅栏必须保留（bar 画的是旧列集合时必须丢弃）。
3. 失败分支的副作用差异（`scroll.clear()`）必须保留，不能统一成静默返回。

#### 预计测试影响

`src/ecs/tabs_runtime.rs:2148+` 内联测试（约 2800 行，其中 `:2940`、`:3359` 专门测「不满足资格时不动作」）。
预期零语义变化。收益中、风险低、成本低——**最便宜的一个，可与 C1 同批**。

---

### C5 Space/会话「此刻能否动作」单一闸门

#### 当前具体的重复/同步点

同一个问题「Spool 现在能不能对这个 Space/窗口动手」被至少 5 处各自拼装，条件集合互不相同：

| 位置 | 条件集合 |
| --- | --- |
| `src/ecs/focus/stacking.rs:55-67` `TiledStacking::paused()` | initializing, exiting, mission control, fullscreen space, visible space ≠ active strip, user swiping |
| `src/ecs/tiled_visibility.rs:112-121`（`toggle` 的拒绝分支） | initializing, exiting, overview, `topology.is_fullscreen(space)`, `visible_display_for_space != display` |
| `src/ecs/tabs_bar/mod.rs:305-315`（`update_tabs_bars`） | mode Enabled, mission control, initializing, 可见 Space, display 匹配, viewport 有效 |
| `src/ecs/handover.rs:310-318` `blocked()` + `:352-358` | NativeMoveOwner, WindowSpaceReassignmentPending, WindowVisibility, NativeFullscreen, fullscreen space, mission control |
| `src/commands/admission.rs:99-108` `session_is_ready()` + `:172` `session_owns_desktop()` | lifecycle 拒绝原因（唯一已经收口的一处） |

`mission_control.0` 单独出现 15 处、`initializing.is_some()` 与之成对出现的模式在 `systems.rs:1233`、
`tabs_runtime.rs:723/826/948/1078/1646`、`reconcile.rs:1788/1804`、`mouse.rs:44`、`scroll.rs:48` 反复出现。

#### 为什么现在是问题

「一次事件被多个 gate 解释」的具体风险：Mission Control 打开时，`reconcile` 只推迟判定、`stacking` 完全暂停、
`tabs_bar` 直接清空、`tiled_visibility` 拒绝、`tabs` 命令静默返回——五种不同反应，没有单一地方说明
「这是一种状态，它有五个后果」。ADR 0011 的教训正是「同一个 gate 被两处解释，其中一处会忘」。
另外 `session_is_ready()` 已经证明收口是可行的（一处实现、两处调用、拒绝码稳定）。

#### 建议的目标模型

```rust
pub(crate) enum ActReason { Session(LifecycleReason), Overview, Initializing, Exiting, FullscreenSpace,
                            SpaceNotVisible, Swiping, Unavailable }
pub(crate) fn actionability(world: &World, space: Option<WorkspaceId>) -> Result<ActPolicy, ActReason>;
// ActPolicy 明确表达差异：Defer（推迟判定） vs Refuse（拒绝） vs Pause（暂停写）
```

保留三种**后果**的区别（推迟 / 拒绝 / 暂停），但把「条件集合」变成一处；每个调用方选择后果，不选择条件。

#### 首个可验证迁移切片

先把 `TiledStacking::paused()` 与 `tiled_visibility::toggle` 的拒绝分支改成调用同一个 `actionability()`，
断言两者在测试矩阵下答案不变；`tabs_bar` 与 `tabs` 命令随后跟进。`handover::blocked` 暂不迁
——它问的是「身份证据是否仍然有效」，与「能不能动作」不是同一问题（见第 7 节）。

#### 不能破坏的 invariants

1. 拒绝码稳定性：`space_not_writable`、`topology_unresolved` 等已是 CLI 契约（`commands/admission.rs:527-580`）。
2. 「推迟（defer）≠ 拒绝（refuse）」：`reconcile` 的 `postponed` 语义不能被压成拒绝。
3. Mission Control 期间几何写入必须停止（ADR 0020）；Bar 用 `orderOut`、Column Tabs bar 用 `clear` 的差异保留。

#### 预计测试影响

`src/tests/command_admission.rs`、`src/tests/stacking.rs`、`src/ecs/tiled_visibility.rs` 内联测试、
`src/ecs/tabs_bar/tests.rs`。收益中、风险低-中、成本低。

---

### C6 Tabs 事务 epoch：三个计数器合一

#### 当前具体的重复/同步点

Tabs 的「选中 → 呈现 → 请求焦点 → 抬起」是一条事务，但状态分散在 4 个位置、3 个计数器：

- `TabsSelectionState { selections: HashMap<(Entity, ColumnId), StackItemId>, revision }`（`:264-308`）
- `TabsPresentationState { generation, selection_revision, effects_allowed }`（`:106-141`），
  `observe_inputs(selection_revision, effects_allowed)` 把**另一个资源的计数**抄进自己的字段（`:127-136`）
- `TabsRaiseState { permit: Option<TabsRaiseRecord>, pending: Option<TabsFocusRequest>, generation }`（`:173-262`），
  其中 `TabsRaiseRecord` 带 4 阶段 `TabsRaisePhase { Issued, Registered, Submitted }` + `order_repair_attempted`
- `TabsOwned.presentation_generation`（`:98-103`）把 generation 再抄一份到**组件**上

栅栏（staleness）判定因此是成对比较，共 4 处：`:1142`、`:1168-1169`、`:1204-1205`、`:1264-1265`，
每处都是 `permit.owned.presentation_generation == presentation.generation() && permit.selection_revision == selection.revision()`。

#### 为什么现在是问题

一次「用户点了 bar 上第 3 个 icon」的正确性依赖三个计数器与一个组件字段同时成立；`TabsOwned` 里的
`presentation_generation` 是三者中最容易忘更新的一份拷贝（它在 `maintain_tabs_owned` 里重写，`:1142` 处比较）。
`TabsRaisePhase` 已经是显式状态机，说明作者也认为这条链需要阶段——但阶段只在 raise 一侧，selection 与
presentation 仍用计数器表达。

#### 建议的目标模型

```rust
struct TabsTransaction { epoch: u64, phase: TabsPhase, site: (Entity, ColumnId, StackItemId),
                         selection: …, permit: Option<…> }
enum TabsPhase { Selected, Presented, FocusRequested, Raised, Failed(…), Stale }
```

一个资源、一个 epoch、一个阶段；`TabsOwned` 只保留 `(strip, column, item)` 身份与 `epoch`，
staleness 变成一个函数 `TabsTransaction::accepts(&self, owned) -> bool`。

#### 首个可验证迁移切片

先只把 `TabsOwned.presentation_generation` 换成 `TabsOwned.epoch` 并在 `TabsTransaction::accepts` 里集中判定，
四处成对比较改成一次调用；`TabsSelectionState` 的 `HashMap` 保留（它是跨列的 remembered selection，不是事务状态）。

#### 不能破坏的 invariants

1. 点击必须能被「已变更的列集合/选择/incarnation」作废（`:1168-1169`、`:1204-1205`）。
2. 每次抬起前先写 frame 再请求 focus（ADR 0023）；`order_repair_attempted` 保证顺序修复只尝试一次（`:1357-1371`）。
3. remembered selection 在列离开 Tabs 模式后仍然存在（`:264-268` 注释）。

#### 预计测试影响

`src/ecs/tabs_runtime.rs:2675-2806` 直接断言 `revision()` 的测试（约 8 个）需要改写为 epoch 语义；
`:3165` 用 `presentation.generation()` 手工构造 `TabsOwned` 的 fixture 需改。收益中、风险中、成本中。

---

### C7 完成 ADR 0001 声明的 frame 兼容层清退

#### 当前具体的重复/同步点

ADR 0001 明确写下过「There are **temporarily more frame components and adapters** while legacy layout math still uses
`Position` and `Bounds`」。这个「temporary」现在有 4 个可见的代价点：

- `src/ecs/layout.rs:3178-3200` — `apply_frame_changes` 在同一循环里写 `Position`（"compatibility projection of the
  final target"）与 `DesiredWindowFrame`（真正的目标）：**同一个 target 写两遍**，靠注释提醒它们必须一致。
- `src/ecs/params.rs:530-575` — `target_frame()`（优先 `DesiredWindowFrame`，缺失则回落到 `Position`+`Bounds`）与
  `input_frame()`（只看 `Position`+`Bounds`）共用一个 `prefer_target: bool` 的 `frame_with`：
  一个布尔在两种「当前 frame」语义之间切换。这正是 [2026-10-06 读取路径审查](code-read-path-inconsistency-2026-10-06.md)
  的 W1（`Windows` 的四个 frame 访问器）被收口之后又长回来一次：访问器从四个降到两个，回落链本身还在。
- `src/ecs.rs:485-495` — `LayoutPosition` 名字是位置，实际用途是「强制重新投影」：它被 `position_layout_strips`
  与 parking 的 added/removed 观察者 `set_changed()`（`src/ecs/layout.rs:2986-2996`、`src/ecs/tiled_visibility.rs:225-240`），
  值本身只有 `(0,0)`（`src/ecs/triggers.rs:1659`、`src/ecs/tabs_runtime.rs:2456` 直接给默认值）。
- `src/ecs/window_frame.rs` 单个文件里有 12 个 frame 相关组件：`DesiredWindowFrame`、`PresentedWindowFrame`、
  `WindowFrameMotion`、`WindowFrameCorrection`、`DefaultWindowFrame`、`InteractiveWindowFrame`、
  `DisplayTransferFrame`、`DisplayTransferReadback`、`WindowFrameCommitSuspended`、
  `WindowFrameProjectionHold`、`WindowFrameProjectionRevision`、`WindowFrameReprojectionRequested`。

引用密度：`desired.0` 54 处、`position.0` 40 处、`bounds.0` 25 处、`presented.0` 26 处、`observed.0` 24 处。

#### 为什么现在是问题

不是「组件太多」，而是**同一事实有两个可写位置**：`Position` 与 `DesiredWindowFrame` 都表示目标原点，
且 `presented_frames()`（`src/ecs/layout.rs:3131-3158`）在 `PresentedWindowFrame` 缺失时用 `Position`+`Bounds` 顶替。
`LayoutPosition` 的命名会让下一个读者以为它是渲染位置（实际是 dirty 信号）。这两处都会持续产生
「谁该写、写哪一个」的讨论，且 ADR 0001 自己已经把清退写在计划里。

#### 建议的目标模型

分三步，不做「一个组件装下三投影」：

1. 把 `LayoutPosition` 改名为 `ProjectionInputChanged`（纯改名 + 文档，零行为变化）。
2. 删掉 `input_frame()` 与 `frame_with(prefer_target)`：只留一个 `target_frame()`；需要「作者输入」语义的
   4 处（`window_geometry` 上下文捕获）改为直接读 `intent_ticket()`（依赖 C2 先落地）。
3. 让 `Position`/`Bounds` 成为 `LayoutStrip` 内部输入的唯一投影口：由 `apply_frame_changes` 一次写出
   （现在就是），并删掉 `presented_frames()` 里对它的回落——改用 `WindowFrameProjectionHold` 已有的显式路径。

#### 不能破坏的 invariants

1. 「只有 `PresentedWindowFrame` 能进入正常 macOS 写入」（ADR 0001）——这条是**类型级**保证，不能为了合并而弱化。
2. `Changed<Bounds>` / `Changed<ObservedWindowFrame>` 参与 Bevy 变更检测驱动的调度（`src/ecs/layout.rs:111-121`
   `ResizedWindows`、`:3285+` 的 `position_layout_windows` 参数）。任何把多个投影并进一个组件的做法都会让
   一次观测把所有下游标记为 changed（见第 6 节「不推荐」）。
3. 投影保持（`WindowFrameProjectionHold`）在恢复时必须等一个更新的 render 修订，不得靠清标记「恢复」。

#### 预计测试影响

`src/tests/window_frame_architecture.rs`（专门架构测试）、`src/tests/window_state_sync.rs`（94 处 frame 组件引用）、
`src/ecs/window_frame.rs:1028` 与 `src/ecs/layout.rs` 内联测试。收益中、风险中、成本中；建议在 C2 之后做。

---

### C8 两个 AppKit bar 共享底层 chrome 原语（**不是**共享 surface）

#### 当前具体的重复/同步点

| 原语 | Bar（`src/bar/appkit.rs`） | Column Tabs bar（`src/ecs/tabs_bar/appkit.rs`） |
| --- | --- | --- |
| NSPanel 工厂 | `make_bar_window` `:1251-1275`（borderless+nonactivating, clear, floating, level `NSMainMenuWindowLevel+1`） | `make_panel` `:394-431`（同 styleMask/clear/floating，level `-1`，无阴影） |
| collection behavior | `bar_collection_behavior()` | `panel_collection_behavior()` `:433-443`（`CanJoinAllSpaces`+`Transient`+`FullScreenAuxiliary`+`IgnoresCycle`） |
| 图标缓存 | `BarView::icon` `:626-641`（`HashMap<String, Retained<NSImage>>`，按 bundle id） | `TabsBarView::icon` `:370-390`（同结构，另支持按 pid 回落） |
| 坐标翻转 | `sublayer_rect` `:791-800` + `Rect` 换算 | `screen_y_to_appkit` `:462-465`、`appkit_y` `:467-470`、`union_screen_height` `:472-481` |
| 每屏/每 Space 的 gating | `AppKitSurface::ensure_panel/remove_panel` + `MissionControlActive` → `orderOut` | `update_tabs_bars` 的 mode/overview/initializing 判定 → `clear()` |

#### 为什么现在是问题（以及不是问题）

重复的是**叶子原语**：面板创建参数、图标解析、y 轴翻转、`NSScreen` 联合高度。这些一旦出现 AppKit 怪癖
（例如 `setReleasedWhenClosed(false)` 的保留语义、`NSScreen` 联合高度的多屏算法），必须修两遍。
但**不是** surface 抽象：两者的规划器、输入模型、tooltip、生命周期都不同——
Bar 的 tooltip 是自绘面板（`TooltipState` `:882-968`，300 ms 延迟），Column Tabs bar 用原生
`NSToolTipTag` + `NSViewToolTipOwner`（`:207-243`）；Bar 有拖拽/motion/attention/toolbar，Column Tabs bar 只有
click/scroll；overview 期间 Bar 用 `orderOut` 保留面板（`:864-874`），Column Tabs bar 直接 `clear()` 删面板。
用一层 trait 统一这些，就是把两个不同问题塞进一个接口——正是「为了抽象而抽象」。

#### 建议的目标模型

只抽 `src/platform/chrome.rs`（或 `src/bar/chrome.rs`）里的三个自由函数/类型：

```rust
pub(crate) fn overlay_panel(mtm: MainThreadMarker, view: &NSView, style: PanelStyle) -> Retained<NSPanel>;
pub(crate) struct PanelStyle { level: isize, shadow: bool, interactive: bool, collections: NSWindowCollectionBehavior }
pub(crate) fn top_left_to_appkit(top_y: f64, height: f64) -> f64;   // 内部用 NSScreen 联合高度
pub(crate) struct AppIconCache(HashMap<String, Retained<NSImage>>); // resolve(bundle_id, pid) -> Option<…>
```

保留各自 `PanelRecord`/`ensure_panel`/planner。

#### 首个可验证迁移切片

先把 `AppIconCache` 提出来给两边共用（唯一风险是 Column Tabs bar 的 pid 回落分支），
再迁移 `top_left_to_appkit`（已有测试 `a_single_display_maps_top_left_to_appkit_bottom_left`，`:499-524`，可直接复用）。

#### 不能破坏的 invariants

1. 两个 bar 的窗口 level 差（Bar 在 Column Tabs bar 之上，`:417` 注释「so the two never fight over the same pixels」）。
2. Bar 不允许 `ignoresMouseEvents` 被误设（点击穿透语义），Column Tabs bar 必须接受首击而不激活 Spool
   （`acceptsFirstMouse:` `:163-166`）。
3. overview 期间两者都不可点击（一个靠 `orderOut`，一个靠销毁）。

#### 预计测试影响

`src/bar/appkit.rs:1603+` 内联测试、`src/ecs/tabs_bar/appkit.rs:497-564`（两个 AppKit 声明测试）。
收益低-中、风险低、成本低。

## 3. 特别评估

### A. 把 `Position`/`Bounds` 与 `Desired`/`Presented`/`Observed` 收敛成单一 frame state 是否有价值？

**部分有价值，但答案不是「一个组件」。**

值得做的一半：**同一事实的两个可写位置必须消失**。
`Position` 与 `DesiredWindowFrame` 都表示目标原点，`apply_frame_changes`（`src/ecs/layout.rs:3178-3200`）必须写两遍；
`presented_frames`（`:3131-3158`）在缺 `PresentedWindowFrame` 时用 `Position`+`Bounds` 顶替；
`target_frame`/`input_frame` 用一个布尔切换语义（`src/ecs/params.rs:530-575`）。
这些都应当收敛：一个 `target_frame()` 读取口 + `Position`/`Bounds` 只在 `LayoutStrip` 内部使用。
即 C7。

不该做的一半：**不要把三个投影合成一个组件**。
理由是 Bevy 变更检测是调度输入：`Changed<Bounds>` 触发 `ResizedWindows`（`src/ecs/layout.rs:111-121`），
`Changed<ObservedWindowFrame>` 触发 `position_layout_windows` 的参数；一次 AX 读回若同时标记整个
frame 状态为 changed，会让「观测」变成「意图变更」，直接违反 ADR 0001 的核心 invariant
（`ObservedWindowFrame` 只能来自成功读回，不得成为布局输入）。要合并，就必须换成显式的修订号比较，
那是更大、更慢的改动，收益是命名整洁——不值得现在做。

**结论**：有价值，但形式是「一个读口 + 删掉重复写入与隐藏回落」，不是「一个类型装下五个字段」。
优先级：C7 的内容，排在 C2 之后。

### B. 把各类 Window marker 收敛为 `WindowLifecycle`/`PresentationState` 是否有价值？

**一半有，一半有害，需要分开。**

应当合并的（已经证明是同一状态机）：`Floating` + `TilingIneligibleFloat` + `RetilePending` + `TilingState`
——`marker_for_state`/`state_for_marker` 的双向转换（`src/ecs/tabs_runtime.rs:1962-2003`）就是证据。
这是 C3。

不应该合并的：把 `Floating`、`WindowVisibility`、`NativeFullscreen`、`ParkedTile`、`WindowUnavailable`、
`WindowSpaceReassignmentPending`、`WindowDefaultsPending`、`WindowFrameProjectionHold` 合成一个枚举。
理由是它们**互相组合**且必须同时成立：一个窗口可以同时是「浮动 + 在隐藏 Space + 正在被原生移动 + 一次写入被暂停」。
单一枚举要么变成 8 位的位图（那就不是枚举），要么迫使每个组合各有一个变体（组合爆炸）。
现有实现里 `WindowUnavailable { Provisional | Absent }`（`src/ecs/reconcile.rs:751-820`）已经示范了正确形状：
**每个维度内部用枚举表达阶段，维度之间保持正交**。

真正该做的替代品是**一个只读投影**（C5 的一半）：让「能不能动作 / 参不参与布局 / 在不在 bar 上」三个问题
各有一个实现，从这些正交组件读一次，而不是让 5 处各自拼装布尔。`src/ecs/params.rs:280-310` 的
`TrackedWindowState` 已经是这个投影，只是没有被所有 gate 使用。

**结论**：合并「同一个状态机的三个表示」（C3）值得做；合并「正交维度」不推荐。

### C. 两个 AppKit Bars 是否应共享 surface？

**不。共享底层原语，不共享 surface。**

见 C8。判据是三者：输入模型（`BarInput` 拖拽/点击/滚动 vs `TabsBarClick`/`TabsBarScroll`）、
tooltip 机制（自绘 300 ms 面板 vs 原生 `NSToolTipTag`）、生命周期（overview 期间 orderOut vs 销毁）。
这三处若强行统一，会得到一个带 3 个布尔分支的 trait——比现在两个独立实现更难读。
可共享的只有 panel 创建参数、图标缓存、y 轴翻转（约 100 行）。ADR 0008 已经确立了 Bar 自己的 surface seam
（`BarSurface` trait，`src/bar/runtime.rs:179-233`），Column Tabs bar 有自己的 `TabsBarSurface`
（`src/ecs/tabs_bar/mod.rs:113-123`）；**两条 seam 各自成立**，不需要第三条横跨它们的 seam。

### D. 一个未接线的纯模型（不计入 8 个候选，但必须先裁决）

`src/presentation.rs`（4015 行）与 `src/column_tabs.rs`（1437 行）是一个**已设计、未接线**的呈现模型：

- `src/presentation.rs:13-16` — `#![allow(dead_code, reason = "the pure presentation slice is tested before runtime integration")]`。
- `src/column_tabs.rs:301` `derive_column_geometry()` **只有自己的测试调用**（`:754-1433`，全在 `mod tests` 内）；
  真正跑在运行时的 Column Tabs 投影在 `src/ecs/render.rs:379-520` 的 `planned_tabs_columns` + height 投影。
- 已知接入缺口清单写在 [deck-runtime-integration](../research/deck-runtime-integration-2026-10-25.md)，
  包括「ID 域形状不一致：ECS `ColumnId` 是 `u64`，纯模型是 `u32`」（对应
  `src/ecs/layout_intent.rs:10` vs `src/presentation.rs:25`；`StackItemId` 两边都是 `u64` 但仍为两个类型，
  `tabs_runtime.rs` 用 `StackItemId as SelectionItemId` 别名绕开）。

**这是真实的架构风险**：现在任何 Column Tabs 几何/选择规则的改动都有两处实现，只有一处被真机执行；
纯模型一侧的测试会保持绿色，而与运行时的分歧只会在接线时暴露。
但**它不是重构候选，而是产品决策**：要么接线（按 ADR 0023/0024 的计划，成本大），
要么删除（承认 render.rs 的实现是唯一实现）。两者都比「继续两边维护」好。
建议：在下一个 Column Tabs 需求出现前做出裁决，并把结论写进 ADR；在此之前新增两个实现之间的
**一致性测试**（同一 fixture 上比较 `derive_column_geometry` 与 `planned_tabs_columns` 的输出）成本最低。

## 4. 推荐执行顺序

| 顺序 | 项 | 为什么先做 | 完成判据 |
| --- | --- | --- | --- |
| 1 | C1 切片 1 | 唯一「收益高」的结构性合并；直接消灭一段模糊匹配再推导 | `sync_height_items` 消失；`layout_strip::`/`height_intent::`/`column_intent::` 全绿 |
| 2 | C2 | 最低风险的跨模块收口，且 C7 依赖它 | `FrameIntent` 与两处下标比较消失；`cargo test -p spool -- window_state_sync::` 全绿 |
| 3 | C3 切片 1（只做读） | 三处资格判定合一，风险可控 | `item_is_eligible`/`item_is_tabs_participant`/`is_tiled` 只剩一处实现 + 一致性测试 |
| 4 | C4 | 纯机械合并，可与 C1 同批 | 4 处前置闸门变成 1 个 `TabsCommandSite::resolve` |
| 5 | C5 | 中等收益，但要等 C4 把 tabs 一侧的先例做出来 | `actionability()` 被 stacking/tiled_visibility 共用 |
| 6 | C7 | 需要 C2 的类型先落地 | `input_frame` 与 `prefer_target` 消失；`LayoutPosition` 改名 |
| 7 | C6 | 收益中等、风险中等，且与 D 的裁决相关 | `TabsOwned.epoch` 单一栅栏 |
| 8 | C8 | 低收益，可顺手 | 图标缓存与 y 翻转各一份实现 |

前三项（C1、C2、C3）是我建议**现在**做的；C4 可以在 C1 的同一次改动里免费带上。

## 5. 明确不推荐（以及理由）

1. **把 `DesiredWindowFrame`/`PresentedWindowFrame`/`ObservedWindowFrame` 合成一个组件。**
   会破坏 Bevy 变更检测的粒度，让一次原生读回把布局标记为 changed，直接违反 ADR 0001
   「观测不得成为意图」。见评估 A。
2. **把 Window 的全部 marker 合成一个 `WindowLifecycle` 枚举。**
   这些维度正交且会同时成立（浮动 + 隐藏 + 原生移动中 + 写入暂停）。见评估 B。
3. **给两个 AppKit bar 抽一个共享 surface trait。**
   输入、tooltip、生命周期都不同；只有约 100 行叶子原语可共享。见评估 C、C8。
4. **重做 `WindowSet`/查询 wire 模型。**
   已验证它是「预测值 + ops + 快照绑定」，执行时逐 op 校验（`src/ecs/layout_ops.rs:26-70`），
   **不是**第二真相源。改它是负收益。
5. **把测试文件拆分当独立项目。**
   `src/tests/window_state_sync.rs`（5340 行/93 测试）与 `src/tests/interaction.rs`（4515 行/77 测试）之大，
   是 C1/C3/C5/C6 耦合的**症状**而不是原因；`reconcile.rs` 已经有 `LifecycleAudit`/`LifecycleAction`/
   `FrameConvergence` 的内部切分。等 C1/C3 落地后，按「lifecycle 审计 / frame 收敛 / observer 健康」再拆，
   会自然缩小。现在单独拆只是移动代码。
6. **把 `StackItemState` 与 `WindowItem` 之外的第三份成员表示继续留着。**
   这条是提醒：C1 完成前不要再增加任何 item 级的并行存储。

## 6. 已验证为「不是问题」的区域（避免重复劳动）

- `src/ecs/present.rs`：纯 spring（临界阻尼、速度保留），不读 `Config`、不知道布局语义——单职责，干净。
- `src/ecs/focus/stacking.rs`：z-order 只有一个策略（`paused` / `tabs_raise_allowed` / `plan` /
  `native_order_matches`），本身就是「单一 owner」的正面例子。需要动的只是它的 `paused()` 条件来源（C5）。
- `src/ecs/handover.rs`：intake → pending → validate/resolve → release 的单向流水线，`Resolution{Ready,Wait,Reject}`
  显式三态，符合 ADR 0013。它的 `blocked()` 问的是**身份证据是否仍有效**，不应并入 C5 的「能否动作」。
- `src/ecs/reconcile.rs` 的 `WindowUnavailable { Provisional, Absent }`：正确形状（阶段 + 单一 epoch）。
- `src/ecs/window_geometry.rs` 的 `PendingGeometry` + 150 ms 静默期：一次手势一次布局提交，符合 ADR 0001。
- `src/commands/admission.rs:99-108` `session_is_ready()`：唯一已经收口的会话闸门，C5 的范本。
- 配置 → 命令 → 诊断的类型链：`ColumnWidth`（wire）到 `WidthIntent`（ECS）的转换只有一处
  （`src/commands/column_width.rs:155-158`）；`TabsRuntimeModeOption` → `TabsRuntimeMode` 有单一 `From`
  （`src/ecs/tabs_runtime.rs:68-79`）。**item 5 的「配置/命令/诊断类型重复」不是当前问题**。
- `LayoutViewport`（`src/ecs/layout.rs:82-90`）：虽然名字像当前视口，实际是「上一次布局用的视口」，
  用于 `display_viewport_changed`（`:619-700`）的变更检测。建议改名（C7 顺带），不是缺陷。

## 7. 未验证与限制

- 本次只做静态阅读 + 一次基线测试运行（`cargo test -p spool`：1881 passed / 0 failed / 2 ignored / 21.22s）。
  **没有**运行真机验收、**没有**运行 `cargo clippy`（因为没有改代码）、**没有**测量任何性能收益。
- 未逐一枚举 12 处 `columns`/`column_states` 成对编辑在**并发/重入**场景下的正确性；C1 说「模糊匹配会漂移」
  是基于代码结构（三分支启发式 + `expect` 断言）的判断，不是已复现 bug 报告。
- 第 3 节 D 的「两处实现会漂移」是结构性判断；未对比两者在真实 fixture 上的输出差异。
- 评级（收益/风险/成本）是工程判断，不是测量值；每节的「首个可验证切片」都设计成可独立回滚。
- 未审 `src/manager/`、`src/platform/`、`src/lua/` 的 FFI 与线程边界（本次题目范围外），也**没有**读取
  主工作区未提交的 `src/manager/windows.rs`。

## 术语表（Glossary）

1. `marker`（标记组件）：Bevy ECS 里不带数据、只靠存在与否表达状态的组件，例如 `Floating`、`ParkedTile`。
2. `owner`（唯一写入方）：某个状态只允许被一个模块写入，其它模块只读；本文用它判断「是否多 owner」。
3. `intent`（作者意图）：用户/配置/命令要求的状态，例如 `WidthIntent`、`DesiredWindowFrame`。
4. `observation`（原生观测）：macOS 实际读回的事实，例如 `ObservedWindowFrame`、`NativeWindowSizeRange`。
5. `projection`（投影）：从状态派生出的、可被覆盖重算的值（`DesiredWindowFrame` 是布局的投影）。
6. `gate`（闸门）：一个在写入/动作之前判断「是否允许」的条件块。
7. `staleness fence`（失效栅栏）：用修订号/世代号比较「这条请求是否还针对当前状态」。
8. `invariant`（不变量）：不能为了重构而放松的行为保证，例如「只有 `PresentedWindowFrame` 能驱动 macOS 写入」。
9. `slice`（切片）：一次可独立验证、可独立回滚的最小迁移步骤。
10. `epoch`/`generation`（世代号）：单调递增计数，用来判断跨帧数据是否过期。
11. `dead_code allow`（死代码豁免）：Rust 允许未使用代码的开关；本文用它指出「已写但未接线」的模块。
