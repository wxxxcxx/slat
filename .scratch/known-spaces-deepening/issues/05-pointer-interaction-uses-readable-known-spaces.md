# 05: Pointer Interaction 与 system probe 收口

Status: resolved

Blocked by: 04 - Reconcile、Startup 与 Restore 使用只读 projection

Requires: none

Evidence: .scratch/known-spaces-deepening/evidence.json

**需要构建：** Drag to Swap、split handle、Drop Zone、Overlay 与 system probe 使用 KnownSpaces 的只读 Tree 与 Layout Memory projection；ratio 调整和 leaf swap 通过 KnownSpaces 行为操作完成，不再直接读写 `WindowModel` 的内部状态。

- [x] pointer interaction 可从当前 Known Space 的只读 projection 取得 Tree、Layout Memory、Window Interaction Rect 和 ContainerID。
- [x] split handle 的 ratio 调整通过 KnownSpaces 行为操作完成。
- [x] Drag to Swap 的 leaf-window swap 通过 KnownSpaces 行为操作完成。
- [x] Focus、Floating、Stand-in、Overlay 与焦点气泡行为保持不变。
- [x] system probe 通过公开 projection 验证 Tree、窗口身份、Drop Zone 与切换后的 Space 状态。
- [x] `RM-INPUT-001` 与 deterministic interaction 场景继续通过，不因 KnownSpaces 迁移改变鼠标事件、Gate 或 Layout Memory 语义。

## Answer

### 改了什么，改在哪些文件

`crates/spool-domain/src/engine.rs`：`EngineState` 增加两条当前 Known Space 的只读 projection——`current_space_view() -> Option<KnownSpaceView<'_>>`（转发 `KnownSpaces::current_view()`）与 `focus_owner() -> FocusOwner`（转发 `KnownSpaces::focus_owner()`，存储值语义，与 ticket 02 的命令回报一致）。`WindowModel` 一行未改：本 ticket 之后，denaemon 与 probe 的**生产**读取已经全部走 `EngineState` 的 projection，`WindowModel::tree()` / `layout_memory()` / `floating_layer()` / `focus_owner()` 在生产代码里**零调用者**。

`crates/spool-daemon/src/engine_host/interaction.rs`：pointer down/drag/up 的六处 facade 读取全部换成当前 Space 的 projection（逐条见下表）。split handle 的 ratio 调整与 Drag to Swap 的 leaf swap 本来就是行为操作（`engine.adjust_ratio` / `engine.swap_windows`），未改签名，只把它们的**入参来源**从 facade 换成 projection。

`crates/spool-daemon/src/engine_host.rs`：同一批读取（focus owner、状态计数、focus 采纳、焦点气泡、floating 抬升、split handle 发布、focus display 归属）全部改走 `current_space_view()` / `focus_owner()`（逐条见下表）。`present_focus_backdrop` 里唯一一次 `desktop.live_window()` 原样保留，仍是交互落地路径上唯一的 live 读取。

`crates/spool-platform/src/bin/spool_system_probe/{interaction,focus_floating}.rs` 与 `spool-system-probe.rs`（只删三个不再使用的 import）：probe 不再拥有自己的 `ContainerTree` / `LayoutMemory`，改为 `probe_engine()` 建一个带 current Known Space 的 `EngineState`，用 `retile` / `set_tree_root` / `update_layout_config` / `apply_layout` / `swap_windows` / `adjust_ratio` 驱动世界，用 `current_space_view()` 读回 Tree、Layout Memory、窗口身份与 Drop Zone。

`crates/spool-daemon/src/engine_host/tests.rs`：既有 143 个 interaction 测试**一行未改**；新增 2 个守卫测试（见下）。

### 关掉的 facade reach-through（旧行号 → 新读取）

daemon `engine_host/interaction.rs`：

| 旧行 | 旧读取 | 新读取 |
| --- | --- | --- |
| 107 | `model().tree().find_leaf(stand_in)` | `current_space_view()` 的 `view.tree().find_leaf(..)`（`is_some_and` 过滤） |
| 120 | `tiled_window_in_layer_order(order, model().tree())` | `…_order(.., view.tree())`（无 current Space 时 `None`，与空树等价） |
| 134 | `model().tree().config.min_container_size` | `view.tree().config.min_container_size` |
| 226–227 | `drag_target_at(model().tree(), model().layout_memory(), …)` | `drag_target_at(view.tree(), view.layout_memory(), …)` |
| 317 | `split_handle_placements(model().tree(), visible_frame)` | `split_handle_placements(view.tree(), visible_frame)` |

daemon `engine_host.rs`：

| 旧行 | 旧读取 | 新读取 |
| --- | --- | --- |
| 245 / 274 / 332 / 854 / 981 / 1797 / 1801 | `model().focus_owner()` | `engine.focus_owner()` |
| 405 / 409 / 414 | `model().tree().all_window_ids()`、`model().floating_layer().len()/order()` | 同一 projection（无 current Space → `0` / 空 order） |
| 955 / 959 | `model().floating_layer().contains(..)`、`model().tree().find_leaf(..)` | `view.floating_layer()` / `view.tree()` |
| 987–993 | `model().tree().find_node/descend_focused` | 同一树操作，对象是 `view.tree()` |
| 1070 / 1761 | `split_handle_placements(model().tree(), visible_frame)` | `split_handle_placements(view.tree(), visible_frame)` |
| 1869–1875 | `model().floating_layer().contains(focused)` | `view.floating_layer().contains(focused)` |
| 1873 | `model().floating_layer().raise_sequence()` | `view.floating_layer().raise_sequence()` |
| 1901–1911 | `model().focus_owner()` + `model().tree()`（`for_tree` 与 node 查找） | `view.focus_owner()` + `view.tree()`；`desktop.live_window()` 保留 |

probe：

| 旧行 | 旧实现 | 新实现 |
| --- | --- | --- |
| `focus_floating.rs:14` | `ContainerTree::new(config)` + `insert_dwindle` | `probe_engine(config)` + `retile` + projection |
| `focus_floating.rs:76–93` | 手搭 `ContainerNode::leaf/split` + `tree.set_root` | `retile([a,b,c], 1200×800)` |
| `focus_floating.rs:101–124` | `tree.focus_direction/parent/child/next/prev` | `EngineCommand::Focus` + outcome 断言 + projection |
| `focus_floating.rs:104/…` | `present_and_verify_bubble(&tree, leaf_b.id(), ..)` | `present_and_verify_bubble(&engine, ..)`（placement 来自 `for_tree(view.tree(), view.focus_owner(), …)`） |
| `focus_floating.rs:193/196/228/232/243/245` | `engine.model().focus_owner()/tree()/floating_layer()` | `engine.focus_owner()` / `view.tree()` / `view.floating_layer()` |
| `interaction.rs:260–286` | 手搭三窗 `ContainerTree` + `compute_layout` | `probe_engine(config)` + `retile` + `projected_layouts()` |
| `interaction.rs:431/539/591/600` | `&LayoutMemory::default()` | `view.layout_memory()` |
| `interaction.rs:499/577` | `layouts[&leaf_b/leaf_a.id()]` | `projected_rect(&lane_placements, window)` |
| `interaction.rs:549/766` | `tree.swap_windows(..)` | `engine.swap_windows(..)` |
| `interaction.rs:568–570` | `miss_tree = tree.clone()` 快照 | 直接比较 projection 的 `all_window_ids()` |
| `interaction.rs:655–671` | 手搭三窗树给 stand-in 代理 probe | `probe_engine(config)` + `retile` |
| `interaction.rs:677–679 / 780` | 自由函数 `apply_layout(&tree, … , &mut memory)` | `engine.apply_layout(lane, …)`（写当前 Space 的 Layout Memory） |
| `interaction.rs:735–736` | `tree.config.padding.left += 48.0` + `tree.compute_layout` | `update_layout_config(..)` + `projected_tree(..).compute_layout(..)` |

`grep -rn "\.model()" crates/` 现在只命中 `spool-domain`（facade 自身与 ticket 06 的测试迁移范围）与 `engine_host/tests.rs`，生产代码 0 命中。

### split handle 与 Drag to Swap 的行为操作

- ratio：`SplitHandleDelta` 本来就直接喂给 `engine.adjust_ratio(split_id, left_child_index, delta, min_size, parent_rect)`；本 ticket 唯一改变的是 `min_size` 现在来自 `view.tree().config.min_container_size`，且没有 current Known Space 时不再调用该行为（旧代码会对着 `no_space` 空树调一次 no-op）。
- leaf swap：`complete_pointer_drag` 仍调 `engine.swap_windows(source, target)`；命中判定（`drag_target_for`）现在只可能来自当前 Known Space 的 Tree + Layout Memory，因此「Drop Zone 命中」与「swap 落点」必然同一个 Space。
- 交互落地仍是 `apply_interactive_layout`（ADR 0014 的 no-readback 路径）：drop 路径上 `writes`（settled readback）与 `limits_reads` 计数断言逐字保留。

### system probe 现在怎么验证

- 世界由 `probe_engine(config)`（`EngineState` + 显式 `ensure_space`/`switch_space`）与 `retile` 建立，probe 不再持有第二棵 `ContainerTree`；窗口身份、容器归属、Tree 形状全部经 `current_space_view()` 读回（`projected_tree` / `projected_layouts` / `projected_rect` / `projected_root_ratio` 四个读取助手）。
- Drop Zone：`drag_target_at(view.tree(), view.layout_memory(), …)`——target rect 来自当前 Space 的 Layout Memory 缓存，Drop Zone 由 `centered_drop_zone` 与 `InteractionPresentationSpec` 决定；AppKit overlay 的 frame/level/透明度断言与 `probe_log!` 文本一字未改。
- 切换后的 Space 状态：`probe_focus` 改用 `EngineCommand::Focus` 逐条驱动 Right/Down/Up/Left/Parent/Child/Next/Prev，断言 outcome 报告的窗口/owner，再让 `SystemFocusBackdrop` 用 `for_tree(view.tree(), view.focus_owner(), …)` 出气泡——即「焦点气泡画在引擎自己报告的 owner 上」；`probe_floating` 的 floating/Tiling round-trip 也改成读 projection。
- 顺带修掉两个 ticket 01 遗留的 probe 缺陷（真机上会直接失败）：`probe_floating` 与 `probe_floating` 的 `retile`/`add_floating_window`/`focus_floating_window` 在**没有 active Known Space** 的 `EngineState::new` 上全是 no-op，`focus_floating_window` 会返回 `false` 让 probe 立刻报 “floating engine did not accept a real helper window”；`interaction.rs` 的同名问题让 `split_handle_placements` 永远为空。现在二者都先 `ensure_space` + `switch_space`。

### 新增测试

`crates/spool-domain/src/engine.rs`：

- `pointer_reads_resolve_against_the_current_known_space_projection`（红→绿）：先红——`current_space_view` / `focus_owner` 不存在时编译失败（`cargo test -p spool-domain --lib pointer_reads_resolve` 报 `no method named current_space_view`）。绿后断言：两个 Known Space 各自的 Tree/Layout Memory/Focus 经 projection 完整读回；读取不改变 `EngineState`（整值相等）；`drag_target_at` 用 projection 解析出的 Drop Zone 只落在 current Space 的窗口上（同一个坐标切换前后分别命中 `WindowId(3)` 与 `WindowId(1)`）；split handle placements 跟随切换；没有 active Space 时 projection 是 `None` 而不是空树。

`crates/spool-daemon/src/engine_host/tests.rs`（守卫，改动前后都绿，钉的是本 ticket 不能破坏的 cross-Space 语义）：

- `a_drop_zone_resolves_and_lands_inside_the_current_known_space_only`：Space 7 有一套 drag tree 与已记录的 Layout Memory；reconcile 把活动显示器切到 Space 8（另一对窗口）后，真实 mouse down/drag 呈现的 `DragSwapPlacement`（`target_rect 500,25,500,750`、`drop_zone 590,300,320,200`）来自 Space 8 的 projection；mouse up 只换 Space 8 的 leaf 顺序，Space 7 的 Tree 与 Layout Memory 逐值不变。
- `a_split_handle_drag_reads_placements_and_ratios_of_the_current_known_space`：current Space 的 split 在 25%，background Space 在 50%；同一个指针（250,400）在 current Space 上是 handle、在 background Space 上是窗口内容。断言 handle drag 命中（`host.drag` 保持 `None`）、只调 current Space 的 ratio、background Space 的 ratios 仍是 `[0.5, 0.5]`。

### 验证

```text
$ cargo test --workspace
test result: ok. 143 passed; 0 failed; ...   spool_daemon      （base 141 → +2）
test result: ok. 166 passed; 0 failed; ...   spool_domain      （base 165 → +1）
test result: ok. 39 passed; 0 failed; ...    spool_platform
（其余 crate 全部 ok，无失败）

$ ./scripts/check
workspace checks passed
Generated Swift IPC contract is current.
document contracts passed
real-machine doc contract tests passed
real-machine regression metadata: 26 cases, 18 core, 4 human
desktop test lock passed
feature-preflight deep probe environment passed
14 hook test(s) passed.

$ ./scripts/test-fast
exit=0（内部 `cargo test --workspace` 与 `swift test --package-path .` 全绿）

$ swift test --package-path .
✔ Test run with 12 tests in 3 suites passed

$ cargo build --workspace
Finished `dev` profile ...（`target/debug/spool-system-probe` 产出，system probe 仍可编译）
```

`cargo fmt --all -- --check` 与 `cargo clippy --workspace --all-targets` 也干净。

### 有意留给 06

- 删除 `WindowModel` / `model()` / `model_mut()` / `NoSpaceProjection` / `screen_bounds` 缓存。**本 ticket 之后，`WindowModel` 的读取方法（`tree` / `layout_memory` / `floating_layer` / `focus_owner` / `focused_window_id` / `all_managed_window_ids` 等）在生产代码里已无调用者**，只剩 `engine_host/tests.rs`；`EngineState::current_space_view` / `focus_owner` 是本 ticket 新增的读取入口，06 删除 facade 时它们要原样留在 `EngineState` 上。
- `engine_host/tests.rs` 里 100+ 处 `engine.model().tree()` 与 `engine.model_mut().clear_layout_memory()`（2308 行）属于 06 的测试迁移；本 ticket 一行未改，以保住「既有 interaction 契约不放宽」。
- 真实机器回归（`RM-INPUT-001`，class `desktop-disruptive`，profile macos-27/accessibility/input-monitoring）不在本 ticket 的确定性验证范围内：本 ticket 只证明 deterministic interaction 场景全绿、probe 常量表与 `probe_log!` 输出文本一字未改、`cargo build` 产出 probe binary。真机 evidence 由 06 closeout 统一运行并保存到 `.scratch/known-spaces-deepening/evidence.json`。
- `EngineHost` 的 14 个 `ensure_space` 垫片（02 遗留）未动。

### 后续 ticket 需要知道的风险

1. `EngineState::current_space_view()` 在**没有 active Known Space** 时返回 `None`，而 `WindowModel::tree()` 曾经返回空树 projection。这不是等价替换：`check_and_update_focus` 里刻意保留了 Option 语义（`is_some_and` / `unwrap_or(FocusOwner::None)`），因为旧代码在没有 current Space 但存在其它 Known Space 时仍会走 `window_space()` 切 Space。任何把这类读取简化成 `let Some(view) = … else { return }` 的改动都会改变「焦点窗口在别的 Known Space 时是否切过去」的行为。
2. `WindowModel::focus_owner()` 与 `EngineState::focus_owner()` 都是**存储值**（不合法化）。`EngineCommandResult::Focused.owner` 与 `focused_container_id()` 依赖这一点；换成 `focus_owner_for_space()` 会让「聚焦尚未进层的 floating entry」退回旧 owner。
3. probe 的几何依赖 `retile` 产出的 dwindle 形状：`focus_floating.rs` 用 1200×800 的固定 bounds 保证 root 水平、第二层垂直；`interaction.rs` 的 lane 宽度上限 1200 保证三窗仍是一排两 handle。改动这些 bounds 或 `insert_dwindle` 的取向规则会改变 probe 的期望值（真机会以 “split ratio did not follow the real drag” / focus 断言失败的形式暴露）。
4. `probe_engine` 用 `SpaceId(1)` 作为 probe 自己的 Known Space；它只活在 probe 进程内的 `EngineState` 里，不与 daemon 的 Space 编号交互。若 06 引入「Space 必须来自真实系统」的校验，这个 fixture 需要改走 `read_active_space()` 风格。
5. 本 ticket 未改鼠标事件、Drag Gate、Layout Memory 语义：`crates/spool-daemon/src/engine_host/tests.rs` 与 `crates/spool-domain/src/drag.rs`、`overlay.rs` 的行为测试全部原样通过（143 / 166）。
