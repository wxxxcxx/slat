# 01: KnownSpaces 保存完整 per-Space 状态

Status: resolved

Blocked by: none

Requires: none

Evidence: .scratch/known-spaces-deepening/evidence.json

**需要构建：** 引入 `KnownSpaces` 与 `KnownSpaceState`，让每个 Known Space 完整拥有自己的 Container Tree、Floating Layer、Focus Owner、`user_floating` 与 Layout Memory。显式创建和切换 Known Space 后，这五类状态必须完整保存与恢复；旧 facade 可以暂时作为兼容 adapter，但不得继续拥有第二份状态真相。

- [x] `KnownSpaces` 使用单一 canonical 表示保存 `current_space` 与全部 `KnownSpaceState`。
- [x] 每个 `KnownSpaceState` 持有 Tree、Floating Layer、Focus Owner、`user_floating` 与 Layout Memory。
- [x] 活动 Space 不再额外复制 Tree、Floating Layer 或 Focus。
- [x] 只有显式 `ensure_space` 行为可以创建 Known Space；查询、切换和普通成员操作不得静默创建空树。
- [x] 允许没有 active Space；需要 active Space 的操作返回明确 outcome 或不执行。
- [x] 切换 Space 不 clone/take/put 状态，完整恢复 Tree、比例、Floating 顺序/MRU、Focus、`user_floating` 与 Layout Memory。
- [x] Focus Owner 失效时由 KnownSpaces 内部按 Tree 与 Floating Layer 恢复，调用方不再手工同步 focus。
- [x] 旧 facade 在扩张期委托给 KnownSpaces，行为保持兼容且不形成第二份可变状态。
- [x] 测试只通过 KnownSpaces 的公开行为 interface 建立、切换并观察两个 Known Space 的完整状态。

## Answer

### 改了什么，改在哪些文件

`crates/spool-domain/src/known_spaces.rs`（新）：`KnownSpaces` 与 `KnownSpaceState`。`KnownSpaces` 只有三个字段——`config: LayoutConfig`、`current_space: Option<SpaceId>`、`spaces: BTreeMap<SpaceId, KnownSpaceState>`——活动 Space 不再有 tree/layer/focus 镜像。`KnownSpaceState` 持有该 Space 的 `tree`、`floating_layer`、`focus_owner`、`user_floating`、`layout_memory`，字段全部私有；Focus Owner 的合法化（`resolved_focus_owner` / `restore_focus_owner` / `recover_floating_focus` / `synchronize_focus_from_tree`）发生在 module 内部，`switch_space` 自己调用 `restore_focus_owner()`，调用方不再手工同步。creation 只有 `ensure_space` 一个入口；`switch_space` 对未知 Space 返回 `UnknownSpace` 且不改状态；`move_container_to_space` 先 clone 目标树 staging、`insert_subtree` 成功后才 `detach_container`，失败时两边都不变。

`crates/spool-domain/src/engine.rs`：`WindowModel` 被重写为纯 adapter。现在只有四个字段——`spaces: KnownSpaces`、`tiling_enabled: bool`、`screen_bounds: Rect`、`no_space: NoSpaceProjection`（三份空 projection，只在没有 active Space 时供旧读取路径使用，除 `update_layout_config` 传播 config 外从不写入）。全部 per-Space 读走 `spaces.current_view()`，全部写转发到 `KnownSpaces` 行为操作。原有的 `pub tree` / `pub layout_memory` 字段、`space_trees` / `space_floating_layers` / `space_focus_owners` 映射、`user_floating` 全局集合全部删除（`grep -rn "space_trees\|space_floating_layers\|space_focus_owners" crates/` 只剩一个测试函数名）。`EngineState` 仍是纯转发 adapter，公开签名不变（`model()` / `model_mut()` 留给 ticket 02–06 收缩）。

`crates/spool-daemon/src/engine_host.rs`、`engine_host/interaction.rs`、`engine_host/startup.rs`：调用点迁移到只读 projection（`model().tree` → `model().tree()`、`model().layout_memory` → `model().layout_memory()`）与行为操作（`model_mut().tree.adjust_ratio` → `engine.adjust_ratio`、`apply_layout` → `engine.apply_layout`、`model_mut().layout_memory.clear()` → `model_mut().clear_layout_memory()`）。因为 `switch_space` 不再隐式建树，host 中原来“切到某个观测到的 Space 就开始用它的树”的路径新增了 12 个 `ensure_space` 调用点（`engine_host.rs` 内由 2 处增至 14 处：system Space change、restore、reconcile retile、seed probe、drag target、cross-Space move 的 source/target 等），改成先 `ensure_space` 再 `switch_space`，保持旧可见行为不变。

`crates/spool-daemon/src/engine_host/tests.rs`：只做机械替换，把对活动镜像的读写换成 `set_tree_root` / `set_focused_node` / `engine.adjust_ratio` / `engine.swap_windows` / `model().tree()`；测试语义未改。

`crates/spool-platform/src/bin/spool_system_probe/focus_floating.rs`：probe 改读 `model().tree()` / `model().floating_layer()`。

`crates/spool-domain/src/lib.rs`：导出新 module。`scripts/check-workspace`：public-file allowlist 与 facade 列表加入 `known_spaces`。

本次 close-out 新增/加强的测试（全部在 `known_spaces.rs` 的 `mod tests`，只走公开行为 interface）：

- `switching_between_two_known_spaces_preserves_all_five_facts`（新）：两个 Known Space 各自有不同 Tree/比例、Floating 顺序+MRU、Focus Owner、`user_floating`、Layout Memory；来回切换三轮，每次都用 `current_view()` 与 `view(其他 space)` 两种读取方式断言五类状态完整且不串 Space。
- `member_operations_on_an_unknown_space_do_not_create_it`（新）：`insert_into_space` / `insert_floating_into_space` / `remove_from_space` / `move_container_to_space`（未知目标）/ `container_window_ids` / `window_ids_for_space` / `focus_owner_for_space` / `view` 对未知 Space 全部拒绝，`known_spaces()` 不变，已知 Space 状态不变。
- `writes_that_need_an_active_space_report_no_active_space`（加强）：补上 `set_orientation` → `None`、`apply_layout` / `apply_interactive_layout` → `LayoutPassReport::default()`，证明 layout pass 不会凭空创建 Space。

既有测试继续覆盖其余验收点：`no_known_space_is_active_until_ensure_space_creates_one`（创建 ≠ 切换、`AlreadyKnown`）、`switching_to_an_unknown_space_does_not_create_it`（`UnknownSpace` / `AlreadyCurrent`）、`focus_owner_is_legalized_inside_the_space_that_owns_it`（Tiling 与 Floating 两侧恢复）、`layout_memory_belongs_to_the_space_that_was_laid_out`（另一个 Space 的 retile 不清本 Space 的 memory）、`container_ids_locate_the_known_space_that_owns_them`。

### 新的公开 interface（02–06 直接建立在这上面）

`KnownSpaceState` 是不透明类型：字段全私有，没有公开构造器与方法，只能通过 `KnownSpaces` 行为操作写入、通过 `KnownSpaceView` 读取。

```rust
// crate::known_spaces，经 spool_domain::lib.rs 全部 re-export
pub enum SpaceCreationOutcome { Created, AlreadyKnown }
pub enum KnownSpaceSwitchOutcome { Switched, AlreadyCurrent, UnknownSpace }
pub enum ActiveSpaceOutcome { Applied, NoActiveSpace }
pub struct KnownSpaceState;      // 字段私有，无公开方法
pub struct KnownSpaceView<'a>;   // Debug + Clone + Copy
pub struct KnownSpaces;          // Debug + Clone + PartialEq
```

```rust
// 构造 / engine 级配置 / identity
pub fn new(config: LayoutConfig) -> Self
pub fn config(&self) -> &LayoutConfig
pub fn set_config(&mut self, config: LayoutConfig)
pub fn current_space(&self) -> Option<SpaceId>
pub fn known_spaces(&self) -> Vec<SpaceId>

// 创建与切换（唯一创建入口）
pub fn ensure_space(&mut self, space: SpaceId) -> SpaceCreationOutcome
pub fn switch_space(&mut self, space: SpaceId) -> KnownSpaceSwitchOutcome

// 只读 projection
pub fn current_view(&self) -> Option<KnownSpaceView<'_>>
pub fn view(&self, space: SpaceId) -> Option<KnownSpaceView<'_>>
pub fn tree_for_space(&self, space: SpaceId) -> Option<&ContainerTree>
pub fn floating_layer_for_space(&self, space: SpaceId) -> Option<&FloatingLayer>
pub fn focus_owner_for_space(&self, space: SpaceId) -> FocusOwner
pub fn window_ids_for_space(&self, space: SpaceId) -> Vec<WindowId>
pub fn contains_window_in_space(&self, space: SpaceId, window_id: WindowId) -> bool
pub fn managed_window_ids(&self) -> Vec<WindowId>
pub fn contains_window(&self, window_id: WindowId) -> bool
pub fn is_floating_container(&self, window_id: WindowId) -> bool
pub fn window_container_id(&self, window_id: WindowId) -> Option<(SpaceId, ContainerId)>
pub fn container_window_ids(&self, space: SpaceId, container_id: ContainerId) -> Option<Vec<WindowId>>
pub fn focus_owner(&self) -> FocusOwner
pub fn focused_window_id(&self) -> Option<WindowId>

// KnownSpaceView（全部只读借用，不返回可变引用）
pub fn tree(&self) -> &'a ContainerTree
pub fn floating_layer(&self) -> &'a FloatingLayer
pub fn focus_owner(&self) -> FocusOwner
pub fn focused_window_id(&self) -> Option<WindowId>
pub fn layout_memory(&self) -> &'a LayoutMemory
pub fn user_floating(&self) -> &'a BTreeSet<WindowId>
pub fn window_ids(&self) -> Vec<WindowId>
pub fn contains_window(&self, window_id: WindowId) -> bool

// 当前 Space 的写入（无 active Space 时返回 NoActiveSpace 或 None）
pub fn set_tree_root(&mut self, root: Option<ContainerNode>) -> ActiveSpaceOutcome
pub fn set_focused_node(&mut self, node_id: Option<NodeId>) -> ActiveSpaceOutcome
pub fn retile(&mut self, window_ids: &[WindowId], screen_bounds: Rect) -> ActiveSpaceOutcome
pub fn insert_dwindle(&mut self, window_ids: &[WindowId], screen_bounds: Rect) -> ActiveSpaceOutcome
pub fn add_floating_window(&mut self, window_id: WindowId) -> ActiveSpaceOutcome
pub fn reconcile_live_window(&mut self, live: &LiveWindow, screen_bounds: Rect) -> Option<WindowClass>
pub fn touch_floating_recency(&mut self, window_id: WindowId)
pub fn focus_floating_window(&mut self, window_id: WindowId) -> bool
pub fn toggle_floating(&mut self, screen_bounds: Rect) -> Option<WindowClass>
pub fn focus_command(&mut self, command: FocusCommand, floating_entry: Option<WindowId>) -> Option<bool>
pub fn remove_window(&mut self, window_id: WindowId) -> ActiveSpaceOutcome
pub fn set_orientation(&mut self, orientation: SplitOrientation) -> Option<bool>
pub fn adjust_ratio(&mut self, split_id: NodeId, child_index: usize, delta: f64, min_size: Size, parent_rect: Rect) -> ActiveSpaceOutcome
pub fn swap_windows(&mut self, first: WindowId, second: WindowId) -> bool
pub fn swap_focused(&mut self, direction: FocusDirection) -> ContainerSwapOutcome
pub fn swap_focused_window(&mut self, direction: FocusDirection) -> ContainerSwapOutcome
pub fn swap_containers(&mut self, container_a: ContainerId, container_b: ContainerId) -> ContainerSwapOutcome

// 指定 Space 的成员操作（未知 Space 返回 false，不创建）
pub fn forget_window_in_other_spaces(&mut self, window_id: WindowId, keep: SpaceId)
pub fn remove_from_space(&mut self, space: SpaceId, window_id: WindowId) -> bool
pub fn insert_into_space(&mut self, space: SpaceId, window_id: WindowId, screen_bounds: Rect) -> bool
pub fn insert_floating_into_space(&mut self, space: SpaceId, window_id: WindowId) -> bool
pub fn move_container_to_space(&mut self, source_space: SpaceId, target_space: SpaceId, container_id: ContainerId, target_bounds: Rect, follow: bool) -> bool

// Layout Memory
pub fn apply_layout(&mut self, screen_bounds: Rect, desktop: &dyn WindowReading, writer: &dyn WindowWriting, diagnostics: &dyn DiagnosticsReporting, standins: &mut dyn StandInPresenter) -> LayoutPassReport
pub fn apply_interactive_layout(&mut self, screen_bounds: Rect, writer: &dyn WindowWriting, diagnostics: &dyn DiagnosticsReporting, standins: &mut dyn StandInPresenter) -> LayoutPassReport
pub fn clear_current_layout_memory(&mut self) -> ActiveSpaceOutcome
pub fn clear_all_layout_memory(&mut self)
```

（签名逐字来自源码，仅把 rustfmt 的换行合并成单行。RM-SPACE-002 后原来的 `container_space(container_id)` 已删除：Tiling ContainerID 是 slot 级 Spine id，会跨 Space 重复；Container 与其 Space 改由窗口身份定位，即 `window_space(window_id)` / `window_container_id(window_id)`。）

### 预先存在的 15 个失败：证据

这 15 个失败属于 `crates/spool-daemon/src/engine_host/tests.rs` 的 drag/interaction 场景，在本分支 `010fe3c3`（= `main` `02845e1f` 的 `crates/`）上同样失败，与本案无关。核对命令：

```shell
$ cargo test --workspace 2>&1 | grep -E "^    [a-z_]+::" | sort > /tmp/kn01-fails.txt
$ diff /tmp/base-fails.txt /tmp/kn01-fails.txt
$ echo $?
0
```

`diff` 无输出。`./scripts/test-fast` 的失败步骤就是其内部的 `cargo test --workspace`（`error: test failed, to rerun pass -p spool-daemon --lib`，`test result: FAILED. 121 passed; 15 failed`），`grep` + `diff` 同样无输出。注意 `cargo test --workspace` 在 daemon lib 失败后中止，所以额外用 `cargo test --workspace --no-fail-fast` 证明其余全部通过：

```text
test result: FAILED. 121 passed; 15 failed; ...   spool_daemon
test result: ok. 150 passed; 0 failed; ...        spool_domain
test result: ok. ...                              spool、spool_cli、spool_config、spool_ipc、spool_platform、spool_testkit、spool_window_space_worker_protocol
```

### 有意留给后续 ticket

- `EngineState::model()` / `model_mut()` / `WindowModel` 本身（含 `no_space` 空 projection、`screen_bounds` 缓存）仍在：扩张期 adapter，删除属于 ticket 06。
- `move_container_to_space` 仍返回 `bool` 而不是 typed outcome；失败原因（unknown source/target、container not found、subtree 不相容）没有区分，也没有 `ContainerSwapRejection` 式的 typed rejection。属于 ticket 03。
- 跨 Space 迁移目前对 Layout Memory 的处理偏粗：tiling 迁移 `source.layout_memory.clear()` + `target.layout_memory.clear()`（整袋清空），floating 迁移两边都不清；`forget_window_in_other_spaces` 不做 `layout_memory.forget`。spec 要求的“源与目标都只 forget 该窗口”留给 ticket 03。
- `KnownSpaces` 没有 test-only fixture seam（一次导入完整世界）；当前测试用 `set_tree_root` / `add_floating_window` / `apply_layout` 等公开行为搭世界。EngineHost 级 fixture 留给 ticket 04/06 按需补。
- daemon 侧 12 个新增的“先 `ensure_space` 再 `switch_space`”迁移垫片属于 ticket 02/03 的 Space 生命周期收缩。
- 真实机器回归（`./scripts/real-machine-regression run --suite core --json`）不在本 ticket 的确定性验证范围内，由 closeout 统一安排。

### 后续 ticket 需要知道的风险

1. `switch_space` 现在对未知 Space 返回 `UnknownSpace` 且什么都不做。任何删掉 `ensure_space` 前置调用的迁移都会让切 Space 静默变成 no-op（旧代码会隐式建成空树）。改动 `engine_host.rs` 时必须成对处理。
2. 两种 focus 读法并存：`KnownSpaceView::focus_owner()` 返回**存储的** owner（可能是尚未进层的 floating 窗口），`KnownSpaces::focus_owner_for_space()` 返回**已合法化**的 owner。生产读取请用后者或先 `switch_space`（它会 `restore_focus_owner`），否则会看到过期 owner。
3. `retile` 只清当前 Space 的 Layout Memory；`clear_all_layout_memory` 是 tiling 关闭时的全局清空（`EngineCommand::Toggle` 与 `engine_host.rs` 的 `Toggled` 分支）。Manual Reconcile 若照抄旧的 `layout_memory.clear()` 语义会跨 Space 误清。
4. `WindowModel::tree()` / `floating_layer()` / `layout_memory()` 在无 active Space 时返回 `no_space` 的空 projection 而**不是** `Option`，daemon 里大量 `model().tree()` 依赖这一点。06 删除 facade 时，这些调用点要改成显式 `Option` 处理，不能只换类型。
5. `screen_bounds` 仍是 `WindowModel` 上的单个 `Rect`（`retile` / `insert_dwindle` / `reconcile_live_window` 写入，`toggle_floating` 读取），跨 display/Space 会“最后写入者获胜”。spec 要求它作为运行期上下文显式传入，属于 ticket 02/05。
6. `set_config` 只改当前 Space 的 `tree.config` 与之后新建的 Space；已停在后台的 Space 保留旧 config。与旧的“只有活动树有 config”行为等价，但 ticket 02/04 若引入运行期 config 变更需要显式处理后台 Space。
7. `KnownSpaceState` 的 `user_floating` 是 per-Space；`reconcile_live_window` 用它强制 `WindowClass::Floating`。旧测试 `externally_moved_user_floating_container_stays_floating_in_known_space`（在 `engine_host/tests.rs`）钉的是“仍保持浮动”，语义未被放宽。
8. 15 个预存失败全部位于 drag/interaction 路径。`interaction.rs` 在本案只做了机械迁移（`model().tree` → `model().tree()`、`engine.adjust_ratio`、`engine.swap_windows`），不要让它们的修复与本 ticket 混在一起。
