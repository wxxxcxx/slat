# 02: Engine 命令路径写入 KnownSpaces

Status: resolved

Blocked by: 01 - KnownSpaces 保存完整 per-Space 状态

Requires: none

Evidence: .scratch/known-spaces-deepening/evidence.json

**需要构建：** `EngineState` 继续作为用户命令入口，但 Focus、Floating、Layout、Swap、Toggle 等命令全部通过 KnownSpaces 的行为操作执行。单 Space 内的命令不再经过 `model_mut()` 或可变 Tree/Focus 旁路，现有命令 outcome 与用户可见行为保持不变。

- [x] `EngineState` 不持有第二套 Tree、Floating、Focus 或 Layout Memory 真相。
- [x] Focus、Tiling/Floating 切换、方向 swap、window/container swap 与 orientation 命令通过 KnownSpaces 行为操作完成。
- [x] 命令 outcome 保留现有 `changed`、swap rejection、layout status 与焦点结果语义。
- [x] 需要 active Known Space 的命令在没有 active Space 时返回明确结果，不隐式创建 Space。
- [x] 旧 facade 只能作为适配层供尚未迁移的调用者使用，不能成为 EngineState 命令路径的写入口。
- [x] 行为测试通过 EngineCommand 与只读 projection 验证结果，不直接设置内部 root、focused node 或 Layout Memory。


## Answer

### 改了什么，改在哪些文件

`crates/spool-domain/src/engine.rs`（主改动）：`WindowModel::execute` 被删除，`EngineCommand` 的实现整体搬到 `EngineState::execute`。新的命令入口先用 `let WindowModel { spaces, tiling_enabled, screen_bounds, .. } = &mut self.model;` 显式声明命令路径只取三样东西——`KnownSpaces` 本身、engine 级 tiling 开关、命令不带几何时所需的 `screen_bounds`——再只调用 `KnownSpaces` 的行为操作。`no_space` 的三份空 projection 完全不在命令路径里，命令路径也没有任何一条语句读或写 facade 的 forwarding 方法。`EngineState` 仍然只有一个字段 `model: WindowModel`（扩张期存放状态与旧读取适配器），没有第二套 Tree、Floating、Focus 或 Layout Memory；`WindowModel` 的文档改为明确声明“不是命令入口”，`model()` / `model_mut()` / `WindowModel`、`NoSpaceProjection`、`screen_bounds` 缓存全部保留（属于 ticket 06）。

`crates/spool-daemon/src/engine_host.rs`：删除 `EngineHost::execute` 中 `Toggled { tiling_enabled: false }` 分支里的 `self.engine.model_mut().clear_layout_memory()`。这是全仓库最后一个命令路径上的 `model_mut()` 写入口；它调用的是 `WindowModel::clear_layout_memory -> KnownSpaces::clear_all_layout_memory`，而 `EngineCommand::Toggle` 已经在 `EngineState::execute` 里对同一个函数、同一批 Known Space 完成了清空，删除是纯粹的去重（顺序上紧随其后，被删的调用在任何阶段都不可能看到不同状态）。删除后 `crates/` 的生产代码里 `model_mut()` 出现次数为 0。

`crates/spool-domain/src/known_spaces.rs`：给 `KnownSpaces::focus_owner` 加文档，说明它返回当前 Space **存储的** owner（命令路径报回它刚设置的值），与会做合法化的 `focus_owner_for_space` 不同——把 ticket 01 遗留的“两种 focus 读法”在类型上钉死一处选择。

`crates/spool-domain/src/engine.rs` `mod tests`：新增 4 个行为测试（见下）。

### 命令路径现在使用的行为操作

| 命令 | KnownSpaces 行为操作 | outcome |
| --- | --- | --- |
| `Toggle` | `tiling_enabled` 翻转（engine 级，不属于 Known Space）+ 关闭时 `clear_all_layout_memory()` | `Toggled { tiling_enabled }` |
| `ToggleFloating` | `toggle_floating(screen_bounds)` | `ToggledFloating { layer: Option<WindowClass> }` |
| `Layout(orientation)` | `set_orientation(orientation)` | `Layout { status, orientation }` |
| `Focus { command, floating_entry }` | `focus_command(...)` + `focus_owner()` + `focused_window_id()` | `Focused { command, owner, focused_window, changed }` |
| `Swap(direction)` | `swap_focused(direction)` | `Swapped { outcome }` |
| `SwapWindow(direction)` | `swap_focused_window(direction)` | `Swapped { outcome }` |
| `SwapContainers { a, b }` | `swap_containers(a, b)` | `Swapped { outcome }` |

### 逐字保留的命令结果语义

- `LayoutCommandStatus`：`set_orientation` 返回 `Some(true)` → `Changed`，`Some(false)`（树里没有可旋转的 split）与 `None`（没有 active Known Space）→ `Unchanged`。没有新增变体，`as_str()` 字符串不变。
- `ToggledFloating.layer`：`Some(Floating)` / `Some(Tiled)` / `None`。`None` 覆盖“没有 active Space”和“浮动焦点已失效并已恢复”两种旧语义。
- `Focused.changed`：`focus_command` 返回的 `Option<bool>` 直接映射，`None` → `false`；`owner` 用 `KnownSpaces::focus_owner()`（存储值，而非合法化值），因此“用户要求聚焦一个还不在 Floating Layer 里的 floating entry”仍原样报回。
- `ContainerSwapOutcome` / `ContainerSwapRejection`：全部由 `KnownSpaces::swap_*` 产出，`Busy` 仍由 `EngineHost` 的 settling 前缀判断给出，`NoFocusedContainer` / `NoNeighbour` / `SameContainer` / `NotFound` / `OverlappingSubtrees` / `CrossTree` / `UnsupportedContainer` 的判定点未移动。
- `EngineCommandResult`、`LayoutCommandStatus`、`ContainerSwapOutcome`、`ContainerSwapRejection` 四个公开 enum 一字未改。

### 没有 active Known Space 时的明确结果

`EngineState::execute` 不会创建 Space，也不会走任何会创建 Space 的操作。没有 active Space 时：`ToggleFloating` → `layer: None`；`Layout` → `status: Unchanged`；`Focus` → `owner: None`、`focused_window: None`、`changed: false`；`Swap`/`SwapWindow` → `Rejected(NoFocusedContainer)`；`SwapContainers` → `Rejected(NotFound)`；`Toggle` 只翻 engine 级开关（关闭时的全局 Layout Memory 清空对空集合是 no-op）。测试同时断言 `initialized_spaces()` 仍为空、`current_space()` 仍为 `None`。

### 仍然经过旧 facade 的调用者（有意留给 03–06）

- daemon 与 system probe 的**读取**：`model().tree()` / `model().tree` 已不复存在（ticket 01 改成方法），现在 `model().tree()`、`model().floating_layer()`、`model().focus_owner()`、`model().all_managed_window_ids()` 仍被 `engine_host.rs`、`engine_host/startup.rs`、`engine_host/interaction.rs` 与 `spool_system_probe/focus_floating.rs` 使用（ticket 04/05）。
- daemon 与 probe 的**单 Space 写入**：`engine.retile` / `insert_dwindle` / `add_floating_window` / `focus_floating_window` / `remove_window` / `reconcile_live_window` / `apply_layout` / `apply_interactive_layout` / `set_tree_root` / `set_focused_node` / `adjust_ratio` / `swap_windows` / `update_layout_config` 仍是 `EngineState -> WindowModel -> KnownSpaces` 的转发（ticket 04/05/06）。
- `model_mut()` 本身：生产代码已无调用者，但方法仍然存在（`crates/spool-daemon/src/engine_host/tests.rs:2140` 的旧 drag 测试还在用）。删除属于 ticket 06。
- `WindowModel::clear_layout_memory` / `EngineState::clear_layout_memory`（全局清空）现在生产代码无调用者，只被上面那条测试使用。ticket 04 做 per-Space 清理时必须用 `KnownSpaces::clear_current_layout_memory`，不要回到全局版本。

### ticket 01 遗留风险的复核

1. **12 个 `ensure_space` 垫片**（代码里实际是 14 个调用点，分布在 `engine_host.rs`）：没有一处位于 `EngineHost::execute` 或 `EngineState::execute` 的路径上。逐一核对：`switch_space_target`(460)、`focus_display_target`(629)、`move_focused_container_to_resolved_space`(771/800/838)、`restore_follow_source`(875)、`seed_focus_tree_for_e2e`(1057)、`seed_floating_tree_for_e2e`(1078)、`seed_restore_probe_windows`(1110)、`seed_restore_probe_window_in_space`(1126)、`sync_visible_spaces`(1296)、`adopt_space_if_needed`(1387)、`check_and_update_focus`(1781/1826)。它们服务的是 Space 生命周期、display 焦点、跨 Space move、seed 与观测对账，全部属于 03/04/05/06 的收缩范围，命令路径里没有需要搬进来的垫片。唯一相邻的现象是：`Toggle(tiling_enabled: true)` 之后 `EngineHost` 走 `retile_and_apply -> sync_visible_spaces`，而 `sync_visible_spaces` 会 `ensure_space` 它观测到的 macOS Space——这是 startup、tick、display 焦点共用的同一条循环路径（`startup.rs:20`、`engine_host.rs:1241`、`830/838`），不是命令自己建 Space；`EngineState::execute` 本身对 `KnownSpaces` 只做行为操作，没有创建入口。
2. **两种 focus 读法**：命令路径统一用 `KnownSpaces::focus_owner()` / `focused_window_id()`（存储值），与 ticket 01 之前的 `self.focus_owner` / `self.tree.focused_node_id` 语义逐字对应；`focus_owner_for_space`（合法化）只用于跨 Space 读取，新的测试专门依赖这个区分。已在 `KnownSpaces::focus_owner` 上写明。
3. **`retile` 只清当前 Space；`clear_all_layout_memory` 用于 tiling 关闭**：确认。本次改动后生产代码里 `clear_all_layout_memory` 的唯一调用点就是 `EngineState::execute` 的 `Toggle` 关闭分支；Manual Reconcile 走 `request_reconcile -> apply_current_layout -> KnownSpaces::apply_layout`（只写当前 Space），没有全局清理。
4. **`no_space` 空 projection 不是 `Option`**：未动。命令路径完全不读它（新的 `execute` 从 destructuring 里 `..` 掉），ticket 06 删除 facade 时这批读取点仍需改成显式 `Option`。

### 新增测试（全部只走 `EngineCommand` + 只读 projection）

- `commands_that_need_an_active_known_space_report_a_result_and_create_none`：没有任何 Known Space 时依次执行 `ToggleFloating` / `Layout` / `Focus` / `Swap` / `SwapWindow` / `SwapContainers` / `Toggle`，逐条断言上面列出的明确结果，并断言 `initialized_spaces()` 与 `current_space()` 都没变。
- `layout_status_comes_from_the_current_known_space_tree`：两个 Known Space 各自用 `retile` 建树（一个单叶、一个 split），在单叶 Space 里 `Layout` → `Unchanged`，且另一个 Space 的 Tree 不受影响；本 Space 出现 split 后 → `Changed`，再执行一次 → `Unchanged`，split 的 orientation 与 ratios 由 projection 断言。
- `focus_and_floating_commands_run_inside_the_current_known_space`：`Focus Right` 只在当前 Space 里改焦点；`ToggleFloating` 把刚聚焦的窗口移进当前 Space 的 Floating Layer（Tree / Floating Layer / focused window 三个 projection），另一个 Space 的成员与 Focus Owner 用改动前后取值相等来断言不受影响；再 toggle 回来窗口回到 Tree；最后切到另一个 Space，焦点仍是它自己的 `WindowId(9)`。
- `swap_commands_report_known_space_rejections`：用两个 Space 各自 Tree 里的 leaf `NodeId`（只读 projection）构造 `SwapContainers` → `Rejected(CrossTree)`；再用 floating 焦点 → `Swap` / `SwapWindow` → `Rejected(UnsupportedContainer)`。

四个测试都不设置 root、focused node 或 Layout Memory：世界由 `ensure_space` / `switch_space` / `retile` / `add_floating_window` 这些行为操作搭建，观察只经过 `EngineState` 的公开 projection 与命令 outcome。

### 预存 15 个失败：不变证明

```shell
$ cargo test --workspace 2>&1 | grep -E "^    [a-z_]+::" | sort > /tmp/kn02-fails.txt
$ diff /tmp/base-fails.txt /tmp/kn02-fails.txt
$ echo $?
0
```

`diff` 无输出，失败集合仍是 15 条 `engine_host::tests::*` drag/interaction 用例。`./scripts/test-fast` 的失败步骤仍是它内部的 `cargo test --workspace`（`error: test failed, to rerun pass -p spool-daemon --lib`，`test result: FAILED. 121 passed; 15 failed`），其前置的 `./scripts/check` 与 `./scripts/check-ledger --worktree` 通过。用 `cargo test --workspace --no-fail-fast` 证明其余 crate 全部通过：

```text
test result: FAILED. 121 passed; 15 failed; ...   spool_daemon
test result: ok. 154 passed; 0 failed; ...        spool_domain
test result: ok. ...                              spool、spool_cli、spool_config、spool_ipc、spool_platform、spool_testkit、spool-window-space-worker-protocol
```

`swift test --package-path .`：`Test run with 12 tests in 3 suites passed`。

### 有意留给后续 ticket

- 删除 `WindowModel` / `model()` / `model_mut()` / `NoSpaceProjection` / `screen_bounds` 缓存：ticket 06。
- `screen_bounds` 仍由 `retile` / `insert_dwindle` / `reconcile_live_window` 写入、被 `ToggleFloating` 读取（最后写入者获胜）。把它变成显式运行期参数需要改 `EngineCommand`，会触及 RPC/CLI wire，留给 ticket 05/06 的显式决策。
- `WindowModel::clear_layout_memory` 与 `EngineState::clear_layout_memory`（全局清空）生产代码已无调用者，但仍作为 facade 暴露；ticket 04 的 per-Space 清理必须用 `KnownSpaces::clear_current_layout_memory`。
- `EngineHost` 的 14 个 `ensure_space` 垫片（03/04/05/06 的 Space 生命周期收缩）。
- daemon 与 probe 的 facade 读取与单 Space 写入（04/05）。
- `engine_host/tests.rs` 里直接设置 root / focused node / Layout Memory 的旧测试与 15 个预存失败（06）。

### 后续 ticket 需要知道的新风险

1. `EngineState::execute` 现在通过 destructuring 直接取 `WindowModel` 的三个私有字段。ticket 06 删除 facade 时，这三样（`spaces`、`tiling_enabled`、`screen_bounds`）必须直接成为 `EngineState` 的字段，否则命令路径会先被写坏；`no_space` 那三份空 projection 不能跟着搬（命令路径不需要它们，旧读取点要改成 `Option`）。
2. `EngineCommandResult::Focused.owner` 报的是**存储**的 Focus Owner。任何把这里换成合法化读取（`focus_owner_for_space`）的改动都会让“聚焦一个尚未进层的 floating entry”从 `Focused(Floating(w))` 变成回退 owner，属于用户可见回归。
3. `ToggleFloating` 的 `screen_bounds` 仍来自最后一次 `retile` / `insert_dwindle` / `reconcile_live_window`。如果有新的命令路径在写入 bounds 之前触发 `ToggleFloating`，浮动窗口会落到上一次的显示器几何上——这是 ticket 01 风险 5 的原样延续，未在本 ticket 解决。
4. daemon 的 `Toggled { tiling_enabled: false }` 分支现在完全依赖 `EngineState::execute` 来做全局 Layout Memory 清空。任何绕过 `EngineState::execute` 构造出 `EngineCommandResult::Toggled { tiling_enabled: false }` 的新代码路径都不会清空 memory；目前唯一的例外是 `floating_geometry_settling` 的早退分支，它本来就不执行命令。
5. 该早退分支 `floating_geometry_settling` 里 `EngineCommandResult::ToggledFloating { layer: None }` 与“没有 active Space”的 `ToggledFloating { layer: None }` 依然复用同一个值；`EngineHost` 对两者的处理都是 `present_focus_backdrop()`，所以用户可见行为一致，但这两个原因的区分仍然只能靠上下文。
