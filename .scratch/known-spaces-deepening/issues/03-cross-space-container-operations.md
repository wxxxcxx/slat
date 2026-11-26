# 03: 跨 Space Container 操作与身份定位

Status: resolved

Blocked by: 02 - Engine 命令路径写入 KnownSpaces

Requires: none

Evidence: .scratch/known-spaces-deepening/evidence.json

**需要构建：** Tiling Container 子树与 Floating Container 可以跨 Known Space 原子迁移。KnownSpaces 统一维护 ContainerID 到 Space 的定位与允许规则；失败时源和目标保持不变，不出现半迁移、幽灵成员或错误焦点。

- [x] KnownSpaces 以窗口身份提供 Container 与其 Known Space 的定位，调用方不再扫描多棵树猜测归属。
- [x] Tiling Container 跨 Space 迁移保留整棵子树、比例、ContainerID 与焦点语义。
- [x] Floating Container 跨 Space 迁移保留窗口身份、浮动状态、顺序/MRU 与焦点记忆。
- [x] 目标 Known Space 不存在时返回明确 rejection；调用方必须显式创建后再迁移。
- [x] 验证与 staging 在 KnownSpaces implementation 内完成；任意失败不改变源或目标状态。
- [x] 跨 Space 操作返回 typed outcome，可区分成功、not found、cross-tree unsupported 与其它 rejection。
- [x] Layout Memory 在迁移后清理源与目标中可能过期的窗口事实。
- [x] 测试通过公开行为 interface 覆盖双向迁移、失败回滚、窗口到 Container/Space 的查询与焦点恢复。

## Answer

### 改了什么，改在哪些文件

`crates/spool-domain/src/known_spaces.rs`（主改动）：

- 新增跨 Space 迁移的 typed outcome：`ContainerSpaceMoveOutcome { Moved, Rejected(reason) }` 与 `ContainerSpaceMoveRejection { SameSpace, UnknownSourceSpace, UnknownTargetSpace, NotFound, CrossTree, IncompatibleSubtree }`。`move_container_to_space` 的返回值从 `bool` 换成 `ContainerSpaceMoveOutcome`，每个 rejection 都由 implementation 自己判定，调用方不再靠布尔值猜原因。
- `move_container_to_space` 现在先做归属校验：`source_space` 未知 → `UnknownSourceSpace`，`target_space` 未知 → `UnknownTargetSpace`（两者都不会创建 Space），同一个 Space → `SameSpace`；Container 不在 `source_space` 里时，扫描 `source_space` 之外的 Known Space 区分“属于别的 Known Space”（`CrossTree`）与“谁都不属于”（`NotFound`）。
- `move_tiling_container` / `move_floating_container` 改成“先 clone 源和目标两份 state，全部步骤成功后再一次性写回”，因此不存在“源已改、目标写失败”的半迁移。Tiling 分支先 `insert_subtree` 到 staged target Tree，失败即 `IncompatibleSubtree`，此时源和目标都还一个字没动；Floating 分支同样只在最后两次 `BTreeMap::insert` 里提交。
- 新增 `KnownSpaces::window_space(window_id) -> Option<SpaceId>`：先看哪个 Space 的 Tree 有该 window 的 leaf，再看哪个 Space 的 Floating Layer 含它。这是“窗口属于哪个 Known Space”的唯一 lookup。Tiling ContainerID 是按 slot 生成的 Spine leaf id，会跨 Space 重复，不能单独定位 Space；需要 Space 范围时必须由窗口（globally unique 的 `WindowId`）解析，`KnownSpaces::window_container_id(window_id)` 同时给出 `(SpaceId, ContainerId)`（RM-SPACE-002 后删除了按 ContainerID 猜 Space 的 `container_space`）。
- `KnownSpaceState::container_window_ids` 下沉成 state 内方法，`KnownSpaces::container_window_ids(space, id)` 委托给它；迁移校验也复用它，所以“能不能搬”和“搬的是哪些窗口”用的是同一份判定。
- `forget_window_in_other_spaces` 补上 `layout_memory.forget(window_id)`：窗口从某个 Known Space 移出时，该 Space 的 Layout Memory 不再留下这个窗口的事实（ticket 01 遗留项）。

`crates/spool-domain/src/engine.rs`：`WindowModel::move_container_to_space` / `EngineState::move_container_to_space` 换成返回 `ContainerSpaceMoveOutcome`，并新增 `window_space` 与 `window_container_id` 两个纯转发方法（当时另有一个 `container_space` 转发，已于 RM-SPACE-002 删除）。它们依旧只是 delegate，没有任何一行重新实现归属判断或迁移逻辑。

`crates/spool-domain/src/lib.rs`：`pub use known_spaces::{...}` 增加两个新公开类型。

`crates/spool-daemon/src/engine_host.rs`：

- `move_focused_container_to_resolved_space` 不再用 `engine.current_space()` 猜源 Space：当时改用 `engine.container_space(container_id)` 拿到 Container 的 owner；RM-SPACE-002 发现该 id 会跨 Space 重复后，改为用 `engine.window_space(moving_window_id)` 从被移动窗口解析 source Space（与 display move 一致）。`container_window_ids` 用这个 owner 读，不再依赖“焦点在哪个 Space，Container 就在哪个 Space”。
- 平台确认后提交迁移时匹配 typed outcome：只有 `Moved` 继续，`Rejected(rejection)` 报告 `container move commit failed`（reason 里带 rejection 名）并返回 `ContainerMoveOutcome::Failed`，与旧布尔失败路径的用户可见结果一致。
- `check_and_update_focus` 里“遍历所有 initialized Space 的 Tree 找 focused window”的扫描换成 `engine.window_space(focused.id())`；leaf 查找提前到拿到 owner 之后、切 Space 之前，用 `tree_for_space(space).find_leaf(...)`。这样“窗口只浮在别的 Space”时仍然是 backdrop 且不切 Space，与旧行为逐字一致。

`crates/spool-daemon/src/engine_host/tests.rs`：两个既有跨 Space 迁移测试的断言从 `assert!(move_container_to_space(...))` 改成 `assert_eq!(..., ContainerSpaceMoveOutcome::Moved)`，语义未变。

### 新的 typed outcome（逐字来自源码）

```rust
pub enum ContainerSpaceMoveOutcome {
    Moved,
    Rejected(ContainerSpaceMoveRejection),
}

pub enum ContainerSpaceMoveRejection {
    SameSpace,
    UnknownSourceSpace,
    UnknownTargetSpace,
    NotFound,
    CrossTree,
    IncompatibleSubtree,
}
```

- `CrossTree` 是 ticket 要求的 “cross-tree unsupported”：Container 确实存在，但属于与 `source_space` 不同的 Known Space。调用方必须按移动窗口解析出正确的 `source_space`（`window_space` / `window_container_id`）再迁移；不能靠 ContainerID 单独反查 Space。
- `NotFound`：任何 Known Space 都不拥有这个 ContainerID。
- `IncompatibleSubtree` 是“其它 rejection”：目标 Tree 拒收子树（例如目标 Tree 里已经有同 id 的 Container）。
- `UnknownTargetSpace` 是“目标 Space 不存在”的明确 rejection；它绝不创建 Space，`known_spaces()` 不变。

### 迁移后的 Layout Memory 规则（源与目标）

| 场景 | 源 Space | 目标 Space |
| --- | --- | --- |
| Tiling 子树迁移 | 只 `forget` 这棵子树 `all_leaves()` 里的窗口；其余窗口（含 “留下的兄弟”）的事实保留 | 只 `forget` 这棵子树里的窗口（它们在新布局里的旧位置事实作废）；目标原有窗口的事实保留 |
| Floating Container 迁移 | 只 `forget` 这个窗口 | 只 `forget` 这个窗口 |
| `forget_window_in_other_spaces` | 每个非 keep 的 Space 都 `forget` 该窗口（新增） | keep 的 Space 不动 |
| `retile` / `clear_current_layout_memory` | 仍是当前 Space 整袋清理/清空，未改 | — |

ticket 01 的 `source.layout_memory.clear()` + `target.layout_memory.clear()` 被换成 per-window `forget`。目标侧不清整袋是刻意的：ticket 01 的遗留说明要求“源与目标都只 forget 该窗口”，而目标原有窗口的事实会在目标下一次 layout pass 里按新几何重新评估（`insert_subtree` 改变了它们的 rect，`last_applied` 与新 rect 不相等，所以会重写而不是被跳过）。

### 焦点语义

- Tiling 迁移后目标 Focus Owner = `Tiling(node_id)`（就是被移动子树的 ContainerID，split 亦是如此），源侧调用 `restore_focus_owner()`：存储 owner 仍合法就保留（例如源焦点在别的浮动窗口上），失效就回退到 Tree 的 focused node。测试里被移走的 `NodeId(4)` 让源焦点落到幸存的窗口。
- Floating 迁移：如果源焦点就是被移走的浮动窗口，走 `recover_floating_focus()`（Floating MRU 优先），与 `remove_window` / `remove_from_space` 的既有恢复顺序一致；否则 `restore_focus_owner()`。目标 Focus Owner = `Floating(window_id)`，`follow` 时 `switch_space` 不会把它洗掉（窗口已在目标层里）。
- `follow=false` 不切 Space；`follow=true` 切到目标，与旧行为一致。

### Floating 迁移保留的东西

- 窗口身份：始终是同一个 `WindowId`，`ContainerId::Floating(window_id)` 不变。
- 浮动状态：源层移除、目标层 `add`（新进目标最上层且成为 MRU 首位）；`user_floating` 意图随窗口转移到目标 Space，所以目标后续 `reconcile_live_window` 仍强制它是 Floating。
- 顺序/MRU：目标原有窗口的相对 order 与 recency 顺序不变，被移动的 Container 追加到 order 末尾、recency 首位；源侧剩余窗口顺序不变。
- 焦点记忆：见上一节。

### 移除的多树扫描 / 仍然保留的扫描

已移除：

- `engine_host.rs` 跨 Space move 用 `current_space()` 猜源（`container_window_ids` 之前那一处）→ 先按 ContainerID 定位（RM-SPACE-002 后改为 `window_space(moving_window_id)`）。
- `engine_host.rs:1809` 附近 `initialized_spaces().into_iter().find(|space| tree_for_space(space)?.find_leaf(...))` 的逐 Tree 扫描 → `window_space(focused.id())`。

仍然保留（不属于“Container 归属猜测”，或属于 04–06 的收缩范围）：

- `engine_host.rs` reconcile 第一段：`for space in initialized_spaces() { if space != current && tree_for_space(space).find_leaf(window_id) }` —— 这是“把窗口从所有其它 Space 里清掉”的漂移清理，需要遍历全部，不是单点归属查询。
- `engine_host.rs` reconcile 末尾与 `tree_payload`：按 Space 枚举读取 projection，本身不是归属猜测。
- `engine_host.rs` 的 `is_floating_container(window_id)`（全局层查询）与 `contains_window_in_space` 仍在 reconcile 中使用，属于 ticket 04/05 的读取收缩。

### 新增 / 加强的测试（全部只走公开行为 interface）

新增 6 个，全部用 `ensure_space` / `switch_space` / `set_tree_root` / `set_focused_node` / `add_floating_window` / `insert_into_space` / `apply_layout` 这些行为操作搭世界，观察只用 `view()` / `current_view()` / `window_container_id()` / `window_space()` / outcome：

- `tiling_container_migration_carries_the_whole_subtree_between_known_spaces`：嵌套 split 子树 `NodeId(4)` 从 Space 1 到 Space 2 再回来；每次断言整棵子树、`NodeId(4)` 自己的 ratios `[0.3, 0.7]`、`window_container_id` 的新归属、目标 Focus Owner、源焦点恢复、`follow=false` 不切 Space。
- `floating_container_migration_keeps_identity_order_and_focus_memory`：浮动窗口 71 双向迁移；断言源/目标两侧的 order、recency、`user_floating`、Focus Owner、不在目标 Tree 里、`window_container_id` 归属，以及 `follow=true` 切 Space 后焦点仍是该浮动窗口。
- `rejected_container_migration_leaves_both_known_spaces_untouched`：`SameSpace` / `UnknownSourceSpace` / `UnknownTargetSpace` / `NotFound`（tiling 与 floating 各一）/ `CrossTree` 六种 rejection；每条之后 `KnownSpaces` 整值相等，且 `known_spaces()` 没多出被点名的未知 Space。
- `a_target_tree_that_refuses_the_subtree_rejects_the_migration`：目标 Tree 已有同 `NodeId(4)` 时 → `IncompatibleSubtree`，两边不变。
- `moving_a_container_forgets_its_layout_facts_in_both_known_spaces`：源 Space 的窗口 1、2 与目标 Space 的窗口 1（早先 transient 成员）、9 都有 layout 事实；迁移窗口 1 的 leaf 后，源侧只 forget 1（2 仍在），目标侧只 forget 1（9 仍在）。
- `window_lookups_identify_the_known_space_that_owns_a_window`：`window_space` 对 tiled、floating、另一个 Space 与未知窗口的返回。

加强 1 个既有测试：`member_operations_on_an_unknown_space_do_not_create_it` 里未知目标的迁移从 `assert!(!bool)` 改成断言精确的 `Rejected(UnknownTargetSpace)`。

### 验证

```text
$ cargo test --workspace
test result: ok. 137 passed; 0 failed; ...   spool_daemon
test result: ok. 160 passed; 0 failed; ...   spool_domain
test result: ok. 39 passed; 0 failed; ...    spool_platform
（其余 crate 全部 ok）

$ ./scripts/check
workspace checks passed
Generated Swift IPC contract is current.
document contracts passed
real-machine doc contract tests passed
desktop test lock passed
feature-preflight deep probe environment passed
14 hook test(s) passed.

$ ./scripts/test-fast
exit=0（内部 `cargo test --workspace` 与 `swift test --package-path .` 全绿）

$ swift test --package-path .
✔ Test run with 12 tests in 3 suites passed
```

### 有意留给 04–06

- 删除 `WindowModel` / `model()` / `model_mut()` / `NoSpaceProjection` / `screen_bounds` 缓存：ticket 06。注意 `WindowModel::window_space` / `window_container_id` / `move_container_to_space` 是本 ticket 新增/改签名的转发（另有 `container_space` 已于 RM-SPACE-002 删除），06 删除 facade 时这几项要直接搬到 `EngineState`，否则命令路径与新调用点会断。
- reconcile 里的漂移清理扫描（把窗口从所有其它 Space 摘掉）与 `is_floating_container` 的全局查询：04/05 的读取收缩，本 ticket 未动它们，因为它们是“全量清理”而不是“归属猜测”。
- `EngineHost` 的 `ensure_space` 垫片与 Space 生命周期收缩（03 只把跨 Space move 的源 Space 判定从 `current_space()` 改成按 ContainerID 定位，RM-SPACE-002 又改为按移动窗口解析）：04/05/06。
- `LayoutMemory` 只提供 `forget` / `clear`，没有“目标侧整树作废”的 API；如果后续 ticket 需要更强的失效规则，应先扩 LayoutMemory 的 projection 而不是在 `KnownSpaces` 里重新扫描。

### 后续 ticket 需要知道的风险

1. `move_container_to_space` 现在要求调用方给对 `source_space`，并用 `CrossTree` 拒绝“Container 不在你点名的源里”。任何仍用 `current_space()` 猜源的旧调用点都会开始收到 rejection 而不是 `false`，必须先用移动窗口解析 source Space（`window_space(window_id)` 或 `window_container_id(window_id)`）。
2. `ContainerSpaceMoveOutcome` 与 `navigation::ContainerMoveOutcome` 是两个不同层级：前者是 domain 迁移结果，后者是 EngineHost 的用户可见结果（`Moved` / `Noop` / `Failed` / ...）。EngineHost 只在失败时把 rejection 写进诊断 reason，不新增 wire 值。
3. 目标侧的 per-window `forget` 依赖“目标下一次 layout pass 会因为 rect 变化重写”；如果 ticket 04/05 引入“没有 layout pass 也读 LayoutMemory 做决策”的路径，就必须重新评估目标侧是否需要整树作废。
4. `window_space` 先 Tree 后 Floating Layer：同一个窗口同时在某个 Space 的 Tree 和另一个 Space 的 Floating Layer 时，返回 Tree 的那个。`check_and_update_focus` 依赖这个顺序保持旧的“浮动窗口不触发切 Space”行为，改动顺序会让系统焦点漂移。
5. 迁移不再调用 `target.layout_memory.clear()`，所以目标 Space 若之前用旧几何给别的窗口写过事实，那些事实会留到下一次 layout pass；这是刻意的 per-window 规则，不是遗漏。
