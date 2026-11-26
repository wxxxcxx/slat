# 06: 迁移测试、删除旧 facade 并完成回归

Status: resolved

Blocked by: 01 - KnownSpaces 保存完整 per-Space 状态; 02 - Engine 命令路径写入 KnownSpaces; 03 - 跨 Space Container 操作与身份定位; 04 - Reconcile、Startup 与 Restore 使用只读 projection; 05 - Pointer Interaction 与 system probe 收口

Requires: macos-27, accessibility, input-monitoring, screen-recording

Evidence: .scratch/known-spaces-deepening/evidence.json

**需要构建：** 所有测试迁移到 KnownSpaces 的行为 seam 和明确 test-only fixture，确认没有 production 调用者后删除 `WindowModel`、`model()`、`model_mut()` 以及活动状态镜像实现。最终仓库只保留 KnownSpaces 一个 production 写入口，并完成确定性、system 与 real-machine 回归。

- [x] 测试通过 KnownSpaces 行为 interface 构造场景并观察 outcome/只读 projection；不得直接设置 production root、focused node 或 Layout Memory。
- [x] 保留一个明确隔离的 test-only fixture seam 用于导入完整 Known Space 世界。
- [x] 扩张期行为对照测试转为 KnownSpaces 终态测试，不保留对旧 facade 内部字段的重复断言。
- [x] 删除 `WindowModel`、`model()`、`model_mut()`、活动 Space Tree/Floating/Focus 镜像和所有旧写入口。
- [x] 全仓库不存在绕过 KnownSpaces 修改 per-Space 状态的 production 路径。
- [x] Focus、Floating、Space 切换、跨 Space move、Manual Reconcile、Restore、Drag to Swap 与 split handle 的用户可见行为不回归。
- [x] 运行 `cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/test-system` 与 `./scripts/build`。
- [x] 运行相关 core real-machine suite 并保存 evidence；缺少 profile 时记录 BLOCKED，不写成 PASS。

## Answer

### 本 commit 的边界：phase A（CODE-FREEZE）

本 commit 只做「迁移测试 + 删除 facade」，交付一个**干净的冻结代码提交**，供 phase B 在其上跑真机回归并写 `evidence.json`。本 commit **未运行** `./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/test-system` 与 `./scripts/real-machine-regression`，**未写入** `.scratch/known-spaces-deepening/evidence.json`，**未改动** `docs/agents/real-machine-regression.md` 的 `## Current HEAD Evidence`。上面最后三个 checkbox（`test-contract`/`test-e2e`/`test-system` 与真机 suite）留给 phase B。

### 改了什么，改在哪些文件

`crates/spool-domain/src/engine.rs`（主删除）：

- 删除 `WindowModel`：把它的三个字段（`spaces`、`tiling_enabled`、`screen_bounds`）直接搬成 `EngineState` 的私有字段，把它在命令路径之外仍有调用者的方法整体搬到 `EngineState` 的 `impl` 上（清单见下）。
- 删除 `NoSpaceProjection`（三份空 Tree / Floating Layer / Layout Memory）以及只服务于它的三个读取：`tree()`、`layout_memory()`、`floating_layer()`。没有 active Known Space 时不再伪造「空 Space」，调用方用 `current_space_view() -> Option<KnownSpaceView>` 显式处理。
- 删除 `EngineState::model()` / `EngineState::model_mut()`，`EngineState::execute` 从 `let WindowModel { .. } = &mut self.model` 的解构改为直接读写自身字段；命令路径仍然只碰 `KnownSpaces`、engine 级 tiling 开关与 `screen_bounds`。
- 删除 `WindowModel::all_managed_window_ids`（`EngineState::managed_window_ids` 保留并成为唯一名字）与 `WindowModel::contains_window`（其唯一调用点是 domain 测试，改成 `managed_window_ids().contains(&id)`）。
- 模块文档与 `EngineState` 文档改写为「命令入口 + engine 级事实」，明确 per-Space 状态只在 `KnownSpaces` 里。

`crates/spool-domain/src/lib.rs`：`pub use engine::{...}` 去掉 `WindowModel`，没有留下悬空 re-export。

`crates/spool-daemon/src/engine_host/tests.rs`：105 个 `model()` / `model_mut()` 调用点全部迁移（见下），并新增 test-only fixture（见下）。

### 删除了什么（逐项）

| 被删项 | 原位置 | 为什么可以删 |
| --- | --- | --- |
| `struct WindowModel` | `engine.rs` | 生产调用者 0（ticket 05 已清空）；测试调用者在本 commit 内迁移完 |
| `NoSpaceProjection` | `engine.rs` | 只有 `WindowModel::tree/layout_memory/floating_layer` 读它，三者一起删 |
| `EngineState::model()` / `model_mut()` | `engine.rs` | 唯一可变旁路；删除后 per-Space 状态没有第二条写入口 |
| `WindowModel`/`EngineState::tree()`、`layout_memory()`、`floating_layer()` | `engine.rs` | 生产 0 调用者；语义上就是 `NoSpaceProjection` 的伪装，替换为 `current_space_view()` |
| `WindowModel::all_managed_window_ids` | `engine.rs` | 与 `EngineState::managed_window_ids` 重复，只保留后者 |
| `WindowModel::contains_window` | `engine.rs` | 生产 0 调用者，与 `managed_window_ids` 同义 |
| `pub use engine::{.., WindowModel, ..}` | `lib.rs` | 类型不存在后必须去掉，`spool_domain` 公共面不留悬空项 |

活动 Space Tree/Floating/Focus 镜像在 ticket 01 已经删除（`KnownSpaces` 只有 `config`、`current_space`、`spaces` 三个字段，`KnownSpaceState` 字段全部私有），本 commit 复核后无需再删。

`WindowModel` 仍然独有的东西只剩上面这些；其余全部原样搬到 `EngineState`：`tiling_enabled`、`retile`、`insert_dwindle`、`add_floating_window`、`touch_floating_recency`、`focus_floating_window`、`focused_window_id`、`remove_window`、`reconcile_live_window`、`current_space`、`switch_space`、`ensure_space`、`initialized_spaces`、`tree_for_space`、`floating_layer_for_space`、`layout_memory_for_space`、`parked_window_ids`、`parks_real_window`、`focus_owner_for_space`、`window_ids_for_space`、`contains_window_in_space`、`is_floating_container`、`insert_floating_into_initialized_space`、`forget_from_other_spaces`、`remove_from_space`、`insert_into_initialized_space`、`container_window_ids`、`window_space`、`window_container_id`、`move_container_to_space`、`set_tree_root`、`set_focused_node`、`adjust_ratio`、`swap_windows`、`clear_layout_memory`、`update_layout_config`、`apply_layout`、`apply_interactive_layout`。`current_space_view()` 与 `focus_owner()`（ticket 05 新增）**原样留在 `EngineState` 上**，没有改名或收窄。（`container_space` 一度也搬到 `EngineState`，RM-SPACE-002 因 ContainerID 跨 Space 重复而删除了它，改由 `window_space` / `window_container_id` 按窗口解析。）

`EngineState::clear_layout_memory()` 保留：它是 `EngineCommand::Toggle` 关闭 tiling 时执行的那条 engine 级操作（`KnownSpaces::clear_all_layout_memory`）的显式入口，测试 fixture 用它把「导入一个世界」表达成「这个世界还没有布局事实」。per-Space 清理仍只走 `KnownSpaces::clear_current_layout_memory`，本 commit 没有新增全局清理调用点。

### test-only fixture seam

在 `crates/spool-daemon/src/engine_host/tests.rs` 的 `#[cfg(test)] mod tests` 内新增一节，标题注释写明用途与隔离性：

```rust
/// A complete Known Space world for one scenario.
struct KnownSpaceWorld {
    /// The Known Space to create and activate; `None` keeps the current one.
    space: Option<SpaceId>,
    tree: Option<spool_domain::ContainerNode>,
    /// Focus moves applied in order after the Tree is installed. Each one is a
    /// user focus move, so the Tree's MRU order ends up as the sequence says.
    focus: Vec<WorldFocus>,
    /// Drop the Space's recorded layout facts after the import.
    forget_layout_facts: bool,
}

/// Imports `world` in one call.
fn import_world(engine: &mut EngineState, world: KnownSpaceWorld)
```

- **一次调用**：`import_world(&mut host.engine, KnownSpaceWorld::current().tiled(drag_tree()).focused_on_window(WindowId(1)))` 完成 `ensure_space` / `switch_space` / `set_tree_root` / 焦点迁移 / 清空布局事实。`KnownSpaceWorld::current()` 表示「已经 active 的那个 Space」，`in_space(SpaceId(n))` 表示「先创建并切到它」。
- **焦点以序列表达**：`focused_on(container)` / `focused_on_window(window)` / `focused_on_root()` 追加到 `focus` 列表并按序应用。这不是为了省事：`set_focused_node` 同时记录 Tree 的 MRU（`ContainerTree::record_focus`），两个连续焦点移动（先窗口 2 再它的 parent split）是 `focus_display_*` 两个测试真实依赖的用户行为序列；只写最后一个会改变 MRU 事实（本 commit 第一次尝试就是这样红的，已改回显式序列）。
- **其余共同夹具**：`drag_tree()`（Drag to Swap 那两个 leaf 的 Tree 值）、`install_drag_tree(host)`（用 `import_world` 实现）、`current_view(&EngineState) -> KnownSpaceView`（读 primary seam，缺 active Space 即视为夹具坏了）。

为什么它不可能泄漏到 production：这个节整段位于 `crates/spool-daemon/src/engine_host/tests.rs` 里，该文件由 `engine_host.rs` 的 `#[cfg(test)] mod tests;` 引入，production 构建根本不编译它；其中的项全部是私有 `struct`/`enum`/`fn`（没有 `pub`、`pub(crate)`），`scripts/check-workspace` 的 public-item 扫描也不会把它们当成 façade。fixture 自身只调用**已经是公开行为 interface** 的 `EngineState` 方法（`ensure_space`、`switch_space`、`set_tree_root`、`set_focused_node`、`clear_layout_memory`），所以它不需要、也没有为测试打开任何新的 production 入口。

### 105 个调用点的迁移方式

- 76 处 `host.engine.model().tree()...` → `current_view(&host.engine).tree()...`（同一条 `KnownSpaces::current_view` projection；`Option` 由 `current_view` 的 `expect` 显式化）。
- 13 处 `model().focus_owner()` → `EngineState::focus_owner()`（逐字同义：存储值，不合法化）。
- 4 处 `model().floating_layer()` → `current_view(&host.engine).floating_layer()`。
- 1 处 `model().all_managed_window_ids()` → `engine.managed_window_ids()`。
- 1 处 `model().focused_window_id()` → `engine.focused_window_id()`。
- 1 处 `model().layout_memory().parks_real_window(w)` → `engine.parks_real_window(w)`：这是 ticket 04 的**跨全部 Known Space** 聚合 projection，比旧的「当前 Space 的 Layout Memory」更强，不是放宽。
- 1 处 `model_mut().clear_layout_memory()` → fixture 的 `.without_layout_facts()`。
- domain `engine.rs` 测试里 45 处 `engine.model().tree()/floating_layer()` 与 20 处 `model().focus_owner()`、`all_managed_window_ids()`、`contains_window()` 同样迁移；新增本地 `fn view(engine) -> KnownSpaceView` 作为同一投影的读取入口。

没有一处断言被放宽：所有改动要么是同一份数据的同名读取，要么（`parks_real_window`、`managed_window_ids`）覆盖范围变大。旧 `tree()`/`layout_memory()` 的「没有 active Space 就返回空 projection」这条 fallback 随 `NoSpaceProjection` 一起删除；迁移后的每一处读都发生在 active Space 下（143 + 166 个测试全绿即为证据；如果哪处真的读到 `None`，`current_view` 会以 panic 而不是静默空树暴露）。

### 扩张期对照测试的收口

迁移完成后仓库里**不存在**任何对旧 facade 内部字段的断言：`model()`、`WindowModel`、`NoSpaceProjection` 在 `crates/` 里 0 命中（见下 grep）。原先只能通过 facade 观察的对照断言现在和 KnownSpaces 终态测试读的是同一个 projection，因此不再有第二套断言路径。唯一真正重复的一处随本次迁移删掉：`managed_membership_includes_retained_space_trees_and_floating_windows` 里紧跟 `assert_eq!(engine.managed_window_ids(), vec![1, 2, 3, 8])` 的两条 `contains_window(2)` / `contains_window(8)`（旧的 `WindowModel::contains_window` 与 `all_managed_window_ids` 对同一份 membership 的重复断言）。等式断言严格强于 `contains`，因此这次删除不放宽任何行为；没有删除或改名任何测试函数。

### 迁移账本

`.scratch/rust-core-rewrite/test-ledger.toml` **未改动**，因为本 commit 没有删除或重命名任何 Rust 测试身份：`./scripts/check-ledger --worktree` 的 guard 只对 `rust_tests_at(HEAD) - rust_tests_at(worktree)` 触发的删除/改名要求 replacement evidence，本次集合为空。`./scripts/check`（含 `check-ledger`）与 `./scripts/test-fast`（含 `check-ledger --worktree`）都通过，说明 guard 认可这个结论。测试数量变化：`spool_daemon` 143 → 143，`spool_domain` 166 → 166。

### production 不绕过 KnownSpaces 的证明

```text
$ grep -rn "\.model()\|model_mut()" --include=*.rs crates/          # 空
$ grep -rn "WindowModel\|NoSpaceProjection" --include=*.rs crates/  # 空
$ grep -rn "no_space" --include=*.rs crates/                        # 空
$ grep -rn "&mut ContainerTree\|&mut LayoutMemory\|&mut FloatingLayer\|-> &mut KnownSpaceState" --include=*.rs crates/
crates/spool-domain/src/layout.rs:426:    memory: &mut LayoutMemory,
crates/spool-domain/src/layout.rs:544:    memory: &mut LayoutMemory,
crates/spool-domain/src/layout.rs:877:    fn run(fixture: &mut Fixture, memory: &mut LayoutMemory) -> super::LayoutPassReport {
```

那三处 `&mut LayoutMemory` 是 `layout.rs` 内部自由函数（crate 私有）的形参，只被 `KnownSpaces::apply_layout` / `apply_interactive_layout` 用当前 Space 的袋子调用，不构成旁路。`engine.rs` 里对 `self.spaces` 有 49 处引用，全部是 `KnownSpaces` 的行为操作或只读 projection；`EngineState` 自己只剩 `tiling_enabled` 与 `screen_bounds` 两个 engine 级事实（`screen_bounds` 仍是「最后一次 retile/insert_dwindle/reconcile_live_window 写入」的缓存，与 ticket 02 记录的风险 5 一致，本 ticket 未改变它）。

`scripts/check-workspace` 未改动：`crates/spool-domain/src/engine.rs` 仍在 `PUBLIC_FILE_ALLOWLIST`，`EXPECTED_PUBLIC_FACADE["spool-domain"]` 的 `"pub use engine::{",` 这一行没有变化（只是行内的 `WindowModel` 被去掉），所以 guard 不需要同步修改，`./scripts/check-workspace` 通过即为证据。

### 验证结果（phase A 实跑）

```text
$ cargo test --workspace
test result: ok. 143 passed; 0 failed; ...   spool_daemon      （与 base 相同）
test result: ok. 166 passed; 0 failed; ...   spool_domain      （与 base 相同）
test result: ok.  39 passed; 0 failed; ...   spool_platform
（spool、spool-cli、spool-config、spool-ipc、spool-testkit、spool-window-space-worker-protocol 全部 ok，无失败）

$ ./scripts/check
cargo fmt --all -- --check                       （无输出）
cargo clippy --workspace --all-targets -D warnings（无输出）
workspace checks passed
Generated Swift IPC contract is current.
document contracts passed
real-machine doc contract tests passed
real-machine regression metadata: 26 cases, 18 core, 4 human
desktop test lock passed
feature-preflight deep probe environment passed
14 hook test(s) passed.

$ ./scripts/test-fast
./scripts/check                      → passed
./scripts/check-ledger --worktree    → passed（未触发删除/改名 guard）
cargo test --workspace               → 全绿
swift test --package-path .          → ✔ Test run with 12 tests in 3 suites passed

$ swift test --package-path .
✔ Test run with 12 tests in 3 suites passed

$ ./scripts/build
Build complete! ... Staged Swift App and Rust daemon at .build/product

$ cargo build --workspace
Finished `dev` profile ...（`target/debug/spool-system-probe` 仍可编译）
```

### phase B 需要知道的（真机 closeout 前置条件）

1. **冻结 commit**：本 commit 之后 runtime 代码不再改动。phase B 只允许新增 `.scratch/known-spaces-deepening/evidence.json` 与 `docs/agents/real-machine-regression.md` 的 `## Current HEAD Evidence`，不要 rebase/squash 或 amend 本 commit，否则 evidence 会指向另一个 HEAD。
2. **待跑命令**：`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/test-system`、`./scripts/real-machine-regression run --suite core --json`，然后 `./scripts/real-machine-regression prepare|verify` 处理 `human-required` case；`desktop-disruptive` case 默认允许执行。缺少 `macos-27` / `accessibility` / `input-monitoring` / `screen-recording` profile 时按 BLOCKED 记录，不要写成 PASS。
3. **本 commit 没有改动的可见行为**：Focus / Floating / Space 切换 / 跨 Space move / Manual Reconcile / Restore / Drag to Swap / split handle 的 deterministic 覆盖全部原样通过（143 个 `engine_host::tests` 一个不落，包括 ticket 05 新增的两个 pointer guard 测试）。真机关注点与 ticket 02-05 列出的完全相同：`screen_bounds` 最后写入者获胜、`ToggledFloating { layer: None }` 的两个原因复用同一值、`RM-INPUT-001` 的 drag/split-handle 场景。
4. **本 commit 可能影响真机的地方（唯一一处）**：`EngineHost` 里生产代码不再有 `model()` 读取，所有读取改为 `current_space_view()` / `focus_owner()`，这两条 projection 在 ticket 05 已经上线，本 commit 只是删掉旧副本；没有任何 production 调用点换语义。`EngineState::clear_layout_memory()` 的语义仍是「清空全部 Known Space 的布局事实」，没有改成 per-Space。
5. **两处仍是 facade 时代留下的风险，未在本 commit 解决**（都需要改 `EngineCommand`/RPC wire，属于新决策）：`screen_bounds` 缓存与 `ToggledFloating { layer: None }` 的原因复用。

### 新风险

1. 删除 `NoSpaceProjection` 后，任何「在没有 active Known Space 时读 Tree/Layout Memory」的代码路径都会从「静默拿到空树」变成 `None`/panic。目前 deterministic 覆盖全绿，但真机上若出现「startup 之后 current Space 仍为 None 却仍走 pointer/layout 读取」的新情况，表现形式会是 panic 而不是空布局——这是刻意的：空 projection 会掩盖这种状态。
2. `clear_layout_memory()` 仍清全部 Known Space。如果 phase B 或后续 ticket 在某个 Space 上用它做局部清理，会误伤别的 Space；per-Space 场景必须用 `KnownSpaces::clear_current_layout_memory`。
3. fixture 的 `import_world` 是唯一允许写 root/focused node 的地方；后续若再加 EngineHost 场景，必须扩展 `KnownSpaceWorld` 而不是在测试体里直接调用 `set_tree_root`/`set_focused_node`（`grep -rn "set_tree_root\|set_focused_node" crates/spool-daemon/src/engine_host/tests.rs` 只应命中 fixture 内部那两行）。

### 本 commit 的边界：phase B（EVIDENCE CLOSEOUT）

phase B 的全部证据挂在**新的冻结 runtime commit `90c9653e6ff22a42ddcb9a67132368e5e57820bf`**（`fix(probe): make interaction and focus fixtures achievable on real hardware`）上，它是 `80f314e2c002481011e2819d2c5f182c757d25e5` 之上的一个 probe-only runtime commit：没有改产品代码，只修了两个让 core suite 无法通过的 `spool-system-probe` fixture。evidence 见 `.scratch/known-spaces-deepening/evidence.json`，`## Current HEAD Evidence` 已用真实 manifest 替换 pending marker。

#### 为什么需要第二个 runtime commit（这是 phase B 的第一个发现）

在 `80f314e2` 上首次跑 core suite 只有 15/18：`RM-INPUT-001`、`RM-FOCUS-001` 稳定失败，`RM-PERF-003` 在 suite 内以 `real_drag 29.74Hz` 失败。前两个是 `c5eebddf`（ticket 05）改写 probe fixture 时引入的**夹具缺陷，不是产品回归**：

- `RM-INPUT-001`（`crates/spool-platform/src/bin/spool_system_probe/interaction.rs`）：`probe_drag_swap_and_overlays` 把 c5eebddf 之前的等宽三子分割换成了 `engine.retile(&[a, b, c], lane)`。dwindle 把 1200pt lane 切成 572/278/278，而 probe helper 窗口自身最小宽度是 320pt；probe 用非 clamping 的 `writer.place(..., false)` 直接写 frame，278pt 的容器永远读不回（`place drag helper: window did not read back as requested at 648.0,131.0 278.0x560.0`，`./scripts/test-system` 同一条）。同一 case 的 `probe_standin_proxy_drop_zone` 也用 dwindle，下排只有 272pt 高，低于第三个 helper 窗口 550pt 的最小高度，production layout pass 记录一次被拒写入。
- `RM-FOCUS-001`（`focus_floating.rs`）：ticket 05 新增的 `focus_onto_the_parent_split` 在 "parent of the pair" 这一步断言 owner 是 root，但 `FocusCommand::Parent` 只上升一个结构层，从 window_b 上去是 b/c 那个 split；`crates/spool-domain/src/engine.rs` 的 `focus_commands_share_the_engine_entry_and_maintain_one_owner` 早就把这一步钉成 `Tiling(split)`。c5eebddf 之前的 probe 在这里只调用 `tree.focus_parent()` 而不断言。

修复形状（两处都只用公开行为 seam，读取仍走只读 projection，probe 不持有第二棵 ContainerTree）：

- 两处 fixture 都装回**显式等宽三子分割**：`EngineState::set_tree_root(ContainerNode::split(..., Horizontal, 三片叶子, [1/3, 1/3, 1/3]))`，沿用 c5eebddf 之前的 NodeId（21–24 与 31–34）。选三子而不是两子，是因为 Drop Zone 目标、两个 split handle、以及 `[target, source, third]` 的换位顺序都依赖三个子容器；等宽三分在 1200pt lane 上给每个子容器 376pt，高于 helper 的 320pt 最小宽度，stand-in 阶段三个容器等高（560pt），同一套 layout 规则为每个窗口选出同一 proxy 状态。
- `focus_onto_the_parent_split(engine, expected_windows, label)` 改成每个调用点声明"这一步应当落到哪个容器"（root 的 `[window_a, window_b, window_c]` 或 pair 的 `[window_b, window_c]`），断言 owner 覆盖的窗口集合正好等于它。断言没有被删除，也没有重新推导 focus walk。

#### 命令与结果（全部在 `90c9653e`、clean worktree、`dirty = false`）

- `cargo test --workspace` PASS（`spool_daemon` 143 / `spool_domain` 166 / `spool_platform` 39，全绿）
- `swift test --package-path .` PASS（12 tests / 3 suites）
- `./scripts/check` PASS
- `./scripts/test-fast` PASS
- `./scripts/test-contract` PASS
- `./scripts/test-e2e` PASS
- `./scripts/test-system` PASS（`system_probe=passed`，含刚修好的两个 fixture 阶段）
- `./scripts/build` PASS
- `./scripts/cleanup-system-probes --check` PASS（无残留）
- `./scripts/real-machine-regression preflight --json` PASS
- `./scripts/feature-preflight --deep --json` PASS（`blocked = []`）
- `./scripts/real-machine-regression run --suite core --json`：run `20261120T043323-69784`，**18/18 PASS**
- `./scripts/real-machine-regression run --case RM-SPACE-002 --json`：run `20261120T043758-71129`，PASS
- `./scripts/real-machine-regression run --case RM-DISPLAY-003 --json`：run `20261120T043816-71304`，PASS

core suite（run `20261120T043323-69784`）：

| Case | Status | Duration | Window IDs |
| --- | --- | --- | --- |
| `RM-ENV-001` | PASS | 0.590s | — |
| `RM-EVT-001` | PASS | 7.690s | — |
| `RM-AX-001` | PASS | 6.463s | — |
| `RM-DESKTOP-001` | PASS | 6.603s | — |
| `RM-WRITE-001` | PASS | 6.699s | — |
| `RM-CAPTURE-001` | PASS | 6.890s | 截图在 run evidence |
| `RM-PERF-002` | PASS | 19.564s | — |
| `RM-PERF-003` | PASS | 28.009s | `169162,169163,169164,169165` |
| `RM-INPUT-001` | PASS | 35.458s | — |
| `RM-FOCUS-001` | PASS | 11.000s | — |
| `RM-FOCUS-002` | PASS | 7.593s | — |
| `RM-RECON-001` | PASS | 6.634s | — |
| `RM-RESTORE-001` | PASS | 71.264s | — |
| `RM-CLEANUP-001` | PASS | 0.195s | — |
| `RM-SPACE-001` | PASS | 8.756s | — |
| `RM-SPACE-002` | PASS | 11.090s | `169333,169334` |
| `RM-DISPLAY-001` | PASS | 6.942s | — |
| `RM-DISPLAY-003` | PASS | 14.836s | `169372` |

单 case run 的窗口事实：`RM-SPACE-002` run `20261120T043758-71129` → `169395,169396`（11.559s）；`RM-DISPLAY-003` run `20261120T043816-71304` → `169417`（15.163s）。

#### Profile 矩阵（真实 verdict，没有 BLOCKED）

| Profile | Verdict | 依据 |
| --- | --- | --- |
| `macos-27` | PASS | macOS 27.0.1 build 26A434，arm64，host `orca` |
| `gui-session` | PASS | preflight PASS，WindowServer / AppKit / ScreenCaptureKit probe 全部工作 |
| `accessibility` | PASS | preflight `accessibility: granted` |
| `screen-recording` | PASS | preflight `screen_capture: granted`；`RM-CAPTURE-001` PNG 非空 |
| `input-monitoring` | PASS | `RM-EVT-001` 建立 global/local monitor；`RM-INPUT-001`/`RM-PERF-002` 的 consuming `CGEventTap` 建立且 exact hotkey 被消费 |
| `multi-space` | PASS | 两台显示器分别 3 / 2 个 ordinary Space；`RM-SPACE-001`、`RM-SPACE-002` PASS |
| `multi-display` | PASS | 2 台显示器；`RM-DISPLAY-001`、`RM-DISPLAY-003`、`RM-FOCUS-002` PASS |
| `skylight` | PASS | `RM-DESKTOP-001`、`RM-SPACE-001` PASS |
| `performance-tools` | PASS | `RM-PERF-003` 的 `sample` profile、CPU 与 WindowServer 基线齐全 |

`Requires: macos-27, accessibility, input-monitoring, screen-recording` 四项在 evidence.json 里都是 PASS，因此本 ticket 没有 BLOCKED 项，也没有任何 case 用 BLOCKED 冒充 PASS。

#### RM-PERF-003 的数字（load-sensitive finding，阈值和 probe 都没改）

| run | commit | real_drag interval | 结果 |
| --- | --- | --- | --- |
| `20261120T040540-52416`（core suite） | `80f314e2` | 29.74Hz（低于 30..=75Hz 下限） | FAIL，duration 24.353s |
| `20261120T041417-56157`（单 case） | `80f314e2` | 30.26Hz | PASS，duration 28.591s |
| `20261120T043323-69784`（记录用 core suite） | `90c9653e` | 30.31Hz | PASS，duration 28.009s |

记录 run 的其它阶段：idle 59.04Hz、IME-shaped auxiliary 59.25Hz、40ms 注入 15.14Hz + 53 overruns + 41.08ms injected last frame，`targetHz = 60` 来自省略 `loopHz` 的默认路径，release build 的 stall injection 仍是 `NOT OBSERVED`。0.3Hz 的余量说明 real-drag cadence 在这台机器上对顺序负载敏感，这是需要持续观察的 finding，不是「已经修好」。

#### agent-verified vs human-verified

- **agent 已证明**：上表 18 个 core case、确定性套件、system probe 与 build。Focus / Floating / Space 切换 / 跨 Space move / Manual Reconcile / Restore / Drag to Swap / split handle 在这个 runtime commit 上没有用户可见回归。
- **仍然必须由人证明，本次没有做也没有自我认证**：`RM-VISUAL-001`、`RM-VISUAL-002`、`RM-DRAG-001`、`RM-DISPLAY-002`、`RM-FAIL-001`。本 ticket 的 `Requires` 不含 physical-input / visual-observation / chrome / system-settings，agent 不能替人做物理或视觉结论。
- `RM-FOCUS-001` 只证明 `AXRaise` 被接受、bubble 放置与 daemon projection 一致；WindowServer 真实可见层级与 bubble 材质仍归 `RM-VISUAL-002`。

#### evidence-only descendant

本 closeout 的 evidence commit 只改四个文件：`.scratch/known-spaces-deepening/evidence.json`、本 ticket 的 `Status`/验收框/`## Answer`、`docs/agents/real-machine-regression.md` 的 `## Current HEAD Evidence`，以及 `.scratch/container-commands-hardening/evidence.json`（rolling current-evidence mirror：它被此前已 resolved 的 ticket 通过 `Evidence:` 指向，`scripts/check-doc-contracts` 要求它的 `runtime_commit` 与当前 `## Current HEAD Evidence` 一致；沿用 `02845e1f` 的既有做法，只更新 `runtime_commit`、三个 run ID、per-run duration/window IDs 与 core run 事实）。

#### 仍未解决（新风险，本 ticket 未处理）

1. `screen_bounds` 仍是「最后一次写入者获胜」的 engine 级缓存。
2. `ToggledFloating { layer: None }` 仍用同一个值表达两个原因。
3. `clear_layout_memory()` 仍清全部 Known Space，per-Space 清理必须用 `KnownSpaces::clear_current_layout_memory`。

以上都需要改 `EngineCommand`/RPC wire 或另开 ticket，不在本 ticket 范围内。

#### 复核修复后的 evidence 刷新（runtime commit `cfb47f5ace58d3d3009c9b797ce5a2e2a0799f29`）

`90c9653e` 的 evidence 在 review 之后失效：review 在 domain seam 上提出五个 finding，全部在 `cfb47f5a`（`fix(domain): evict floating windows from background spaces and enforce the world-import seam`）修复，因此 `## Current HEAD Evidence`、`.scratch/known-spaces-deepening/evidence.json` 与 rolling mirror `.scratch/container-commands-hardening/evidence.json` 都已按新的冻结 runtime commit 重新转录。

- 跨 Space 驱逐改为走 `KnownSpaces::forget_window_in_other_spaces`：在后台 Space 里浮动的同一窗口会同时从 Floating Layer 与 Tree 移除，`changed` 仍反映是否真的驱逐了东西。
- `KnownSpaces::set_config` 让每个已存在的 Known Space 都采用 engine 级 `LayoutConfig`，不再只更新当前 Space 而留下过期配置。
- `set_tree_root` 与 `EngineState::clear_layout_memory` 明确为 world-import seam，`scripts/check-workspace` 在 `#[cfg(test)]` 与 `spool_system_probe` 之外调用即失败。
- 五事实窗口移除只由 `KnownSpaceState::forget_window` 实现一次，`WindowClass::Ignored` 因此也会修正非 floating 的过期 Focus Owner。
- `GLOSSARY` 的 `SpaceTrees` 描述 ADR-0016 的单一 canonical map，不再是第二张 active-Space 表。

新 run：core suite `20261120T050959-873`（18/18 PASS，dirty `false`，`git.commit = cfb47f5a`），单 case `RM-SPACE-002` `20261120T051532-2503`、`RM-DISPLAY-003` `20261120T051551-2705`。`cfb47f5a` 没有改动任何 `spool-system-probe` fixture，`90c9653e` 修好的两个夹具原样保留；确定性套件、`./scripts/test-system`、`./scripts/test-e2e`、`./scripts/test-contract`、`./scripts/check` 与 `./scripts/build` 全部 PASS。`human-required` 五个 case 本轮同样没有 prepare/verify，仍不由 agent 认证。
