# 04: Reconcile、Startup 与 Restore 使用只读 projection

Status: resolved

Blocked by: 03 - 跨 Space Container 操作与身份定位

Requires: none

Evidence: .scratch/known-spaces-deepening/evidence.json

**需要构建：** member reconcile、布局准备、startup、shutdown 与 restore 通过 KnownSpaces 的只读 projection 和 typed 行为操作访问 Known Space。窗口移除、插入、Space 创建和 Layout Memory 清理不再越过 seam 直接修改内部状态。

- [x] Known Space 读取返回不可变 projection，布局计算、tree payload 与 restore 可读取所需事实但不能修改内部 Tree/Focus/Layout Memory。
- [x] member reconcile 通过行为操作插入、移除和跨 Space 同步窗口。
- [x] startup、retile、shutdown 与 orphan rescue 使用 KnownSpaces 创建 Space、读取成员和清理布局记忆。
- [x] 窗口关闭或离开 Space 时从所有 Known Space 的 Tree、Floating Layer、Focus、`user_floating` 与 Layout Memory 中一致清理。
- [x] 窗口跨 Space 迁移后，源和目标的成员查询与 Layout Memory 都保持正确。
- [x] Manual Reconcile 不清空无关 Known Space 的 Layout Memory。
- [x] 现有 Space lifecycle、启动、恢复与局部对账行为不回归；测试只通过 projection 和行为 outcome 观察结果。

## Answer

### 改了什么，改在哪些文件

`crates/spool-domain/src/known_spaces.rs`（主改动）：

- **补全五类事实的移除语义**。`remove_from_space` 以前清 Tree、Floating Layer、Layout Memory 与 Focus，但把 `user_floating` 留在原地；`forget_window_in_other_spaces` 以前把其它 Space 的 `user_floating` 读出来转交给 keep，却从不清除原 Space 的那一条。现在两个操作都用 `state.user_floating.remove(&window_id)` 一并清除：窗口离开某个 Known Space 时，该 Space 的五类事实都不再点名它。`forget_window_in_other_spaces` 仍然把意图转交给 keep（`was_user_floating |= state.user_floating.remove(&window_id)`）。
- **`reconcile_live_window` 的 `Ignored` 分支补 `layout_memory.forget`**。此前窗口被判定为不再管理（非 Normal layer 或离开屏幕）时会从 Tree / Floating Layer / `user_floating` 摘掉，却在 Layout Memory 里留下过期事实；spec 的 Layout Memory 规则（“窗口移出某个 Known Space 时，在该 Space 中 forget 对应窗口”）要求一并清理。
- **新增三条只读 projection**：`layout_memory_for_space(space) -> Option<&LayoutMemory>`（补齐 `tree_for_space` / `floating_layer_for_space` 的第三项）、`parked_window_ids() -> Vec<WindowId>` 与 `parks_real_window(window_id) -> bool`。后两者是**跨全部 Known Space** 的聚合：任何 Space 的 Layout Memory 记录过“被替身代理停车”的窗口都算本引擎自己的窗口。

`crates/spool-domain/src/engine.rs`：`WindowModel` 与 `EngineState` 各加四条纯转发——`layout_memory_for_space`、`parked_window_ids`、`parks_real_window`，以及 `EngineState::managed_window_ids`（转发现有的 `WindowModel::all_managed_window_ids`）。没有任何一行重新实现判定。

`crates/spool-daemon/src/engine_host/startup.rs`：`rescue()` 的 parked 闭包从 `engine.model().layout_memory().parks_real_window(..)`（只看当前 Space）改为 `engine.parks_real_window(..)`；`graceful_restore()` 的 `managed` / `parked` 改为 `engine.managed_window_ids()` / `engine.parked_window_ids()`。shutdown 只经过 `graceful_restore`，因此这两行同时修好 startup、RPC `rescue` 与 shutdown 三条路径。

`crates/spool-daemon/src/engine_host.rs`：

- `adopt_space_if_needed` 的“这个 Space 是否已经有树”判定从 `engine.model().tree()`（当前 Space 的 facade 读取）换成 `engine.tree_for_space(active_space)`——判定的是被采纳的那个 Space，不再依赖“此刻 current 恰好是它”。
- `reconcile_membership` 的 `managed_before` 从 `model().tree().all_window_ids()` + `model().floating_layer().order()` 换成 `engine.window_ids_for_space(current_space)`；`managed_ids` 与 `retain_managed_standins` 的 `keep` 换成 `engine.managed_window_ids()`。

`crates/spool-daemon/src/engine_host/tests.rs`：新增 4 个 EngineHost 层测试（见下）。`crates/spool-daemon/src/engine_host/reconcile.rs` 未改：它只有调度 glue（`request_reconcile` → `sync_windows`），没有状态读取，Manual Reconcile 的语义全部落在 `sync_visible_spaces` 上。

### 关掉的旁路

1. **rescue / shutdown restore 只看当前 Space 的 Layout Memory**。ticket 01 把 Layout Memory 拆成 per-Space 之后，`model().layout_memory()` 只返回当前 Space 的袋子：被别的 Known Space 停车的窗口在 rescue 眼里成了“外来孤儿”，在 shutdown 眼里根本不存在。现在两条路径都读 `KnownSpaces` 的跨 Space 聚合 projection，恢复 ticket 01 之前的语义（旧世界只有一个全局袋子）。
2. **`remove_from_space` / `forget_window_in_other_spaces` 留下 `user_floating`**。漂移清理与首访转交都走这两个操作，因此关闭或离开 Space 的窗口可能在别的 Space 继续以“用户浮动”身份复活。
3. **`Ignored` 分类留下 Layout Memory 事实**。
4. **member reconcile 与 stand-in 保留仍通过 facade 读当前 Space 的 Tree / Floating Layer**：`managed_before`、`managed_ids`、`adopt_space_if_needed` 的树判定、`retain_managed_standins` 现在都走 `EngineState` 的 Known Space projection。生产代码里 `model()` 的剩余调用点全部属于 05/06 的范围（见下）。

### 每个事件的清理规则

| 事件 | 入口 | 失去窗口的 Space | 保留/获得窗口的 Space |
| --- | --- | --- | --- |
| 窗口关闭 | 当前 Space `remove_window` + 每个 Space 各自的漂移清理 `remove_from_space` | Tree、Floating Layer、Focus Owner、`user_floating`、Layout Memory 全部清除 | — |
| 窗口被另一个 Space 接管（首访采纳、`forget_from_other_spaces`） | `forget_window_in_other_spaces(w, keep)` | 五类全部清除 | keep 的成员不动；若窗口原本是用户浮动，`user_floating` 意图转交 keep |
| 从某个 Space 单独移除（macOS Space 归属变化、隐藏/最小化） | `remove_from_space(space, w)` | 五类全部清除 | 其它 Space 完全不变，意图不转交（窗口真正离开了这个 Space） |
| 跨 Space 迁移（用户命令） | `move_container_to_space`（ticket 03 规则） | Tree/Focus 按迁移规则，`user_floating` 与 Layout Memory 随窗口转走 | 目标获得成员与 Focus Owner，目标侧 per-window `forget` 该窗口事实 |
| 窗口不再被管理 | `reconcile_live_window` → `Ignored` | Tree、Floating Layer、`user_floating`、Layout Memory 清除，焦点内部恢复 | — |
| 窗口关闭（跨 Space 兜底） | 漂移清理对 `initialized_spaces()` 逐个 `window_ids_for_space` 比对 | 每个 Space 的五类事实逐个清除 | — |

### 新增测试（只通过 projection 与 typed outcome 观察）

`crates/spool-domain/src/known_spaces.rs`：

- `a_window_that_leaves_other_known_spaces_takes_its_user_floating_intent_with_it`（红→绿）：窗口 70 在 Space 1 浮动、带 `user_floating`、是 Focus Owner；`forget_window_in_other_spaces(70, SpaceId(2))` 之后 Space 1 的 Floating Layer / `user_floating` 都空了、Focus Owner 被合法化，Space 2 收到转交的意图。
- `a_window_that_leaves_other_known_spaces_takes_its_layout_facts_with_it`（守卫）：窗口 1 离开 Space 1 后 Tree、Layout Memory、Focus 都不再点名它，窗口 2 与 Space 2 的事实保留。
- `removing_a_window_from_one_known_space_clears_all_five_facts_there`（红→绿）：`remove_from_space` 清 `user_floating`，且不把意图搬进别的 Space。
- `an_ignored_window_leaves_no_layout_fact_behind`（红→绿）：`reconcile_live_window` 判 `Ignored` 后 Layout Memory 无该窗口事实。
- `parked_windows_are_reported_across_every_known_space`（红→绿，随新 projection 一起红）：两个 Space 各停车一个窗口，current 停在 Space 2 时 `parked_window_ids()` 同时报出两个、`parks_real_window` 对两者为真、对从未停车的窗口为假，并断言当前 Space 的 view 只停车自己那个（证明聚合真的跨 Space）。

`crates/spool-daemon/src/engine_host/tests.rs`：

- `rescue_skips_a_parked_window_that_belongs_to_a_background_known_space`（红→绿）：窗口 1 因最小尺寸超屏被布局停车在 Space 7，随后引擎切到空的 Space 8；`rescue()` 必须 `RescueOutcome::new(1, 1, 0, 0)`、不写窗口 1、不打 “window rescued from offscreen”。
- `graceful_restore_restores_parked_windows_of_every_known_space`（红→绿）：同样的停车窗口在切到 Space 8 之后由 shutdown 的 `graceful_restore()` 拉回可见区域。
- `manual_reconcile_keeps_layout_facts_of_an_unrelated_known_space`（守卫）：Space 7 与 Space 8 各自被布局过；在 Space 7 上 Manual Reconcile 之后 Space 8 的成员与 Layout Memory 都还在，Space 7 自己的事实也还在。
- `a_cross_space_move_keeps_membership_and_layout_facts_straight_on_both_sides`（守卫）：整棵 split 从 Space 7 迁到 Space 8 后，源 Space 成员清空、双方都不再持有该窗口的旧 rect；切到 Space 8 再 Manual Reconcile 后，目标成员不变、目标重新记录该窗口事实、源仍干净。

两个守卫测试在改动前后都为绿（它们是 ticket 01/03 已实现的规则在 EngineHost 层的证据），其余三个 domain 测试与两个 daemon 测试是真正的红→绿。

### 验证

```text
$ cargo test --workspace
test result: ok. 141 passed; 0 failed; ...   spool_daemon      （base 137 → +4）
test result: ok. 165 passed; 0 failed; ...   spool_domain      （base 160 → +5）
test result: ok. ...                         spool、spool_cli、spool_config、spool_ipc、
                                             spool_platform、spool_testkit、spool-window-space-worker-protocol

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

### 有意留给 05-06

- **`model()` 的剩余读取**：`EngineHost::execute` 的 focus owner 回报（245/274）、status 计数与 floating order（405/409/414）、`focused_container_id`（854）、`focus_display`（981-993）、`present_current_interaction` / `check_and_update_focus` / `present_focus_backdrop` / `raise_floating_windows`（1757-1907）以及 `interaction.rs` 的全部读取仍是 facade。它们属于 pointer/focus 读取收缩（05）与 facade 删除（06）。
- **`interaction.rs:227` 仍用当前 Space 的 `layout_memory()`** 给 drag target 找 interaction rect——05。
- **`EngineState::layout_memory_for_space` / `parked_window_ids` / `parks_real_window` / `managed_window_ids` 与它们在 `WindowModel` 上的对应转发**是本 ticket 新增的读取入口；06 删除 facade 时这几个方法要直接搬到 `EngineState`（`WindowModel::all_managed_window_ids` 也可随之改名）。
- **`WindowModel::clear_layout_memory` / `EngineState::clear_layout_memory`（全局清空）** 生产代码无调用点，只剩 `engine_host/tests.rs` 的一个 drag 场景在用；本 ticket 没有新增任何全局清理调用点，`clear_all_layout_memory` 仍只有 `EngineCommand::Toggle` 关闭分支。删除属于 06。
- **`EngineHost` 的 14 个 `ensure_space` 垫片**（02 遗留）未动；本 ticket 只保证 startup/retile/shutdown/rescue/reconcile 的 Space 创建仍唯一经由 `ensure_space`。
- **reconcile 第一段仍只清理其它 Space 的 Tree**：浮动成员允许多个 Space 共存（`user_floating` 是 per-Space 的），改成五类全清会让全局成员清理块在同一轮把浮动窗口重新插到层顶并改变层序/MRU。想让“同一窗口 tiled + 别处 floating”更严格，需要先在 `KnownSpaces` 增加显式的成员同步操作，而不是在 reconcile 里加条件。

### 新的风险（05-06 需要知道）

1. `remove_from_space` 现在清除该 Space 的 `user_floating`。如果用户把某窗口在 Space A 里设为浮动、随后窗口被 macOS 移到别的 Space（漂移清理把 A 侧摘掉），再回到 A 时它会按窗口事实重新分类，而不是沿用旧意图。引擎内的跨 Space 迁移仍保留意图（`forget_window_in_other_spaces` / `move_container_to_space`），这是 spec“窗口移出某个 Known Space 时 forget”的直接后果。若 05/06 想要“离开后再回来仍是浮动”的记忆，应新增显式的迁移语义，而不是让过期意图复活。
2. `parked_window_ids()` / `parks_real_window()` 是**跨全部 Known Space** 的聚合，而 `WindowModel::layout_memory()` 仍是“当前 Space”。06 删除 facade 时不要把这两类读取混为一谈：drag target 需要的当前 Space 事实仍然存在，restore 需要的聚合事实不能退化成单 Space。
3. `Ignored` 分支现在 forget Layout Memory。`orphan_rescue` 枚举用 `standard_visible()`（`on_screen_only = true`），因此离屏窗口本来就不会被 rescue 枚举；`graceful_restore` 枚举 `anywhere_any_window()`，只是不再把一个已不管理的窗口当 parked 尝试（原本也只会 `continue`）。真机若出现“应当被救回的窗口没被救回”，先看这条。
4. `adopt_space_if_needed` 的判定从“当前 Space 的树是否为空”改成“被采纳 Space 的树是否为空”。语义等价（该函数调用前已经把 current 切到 `active_space`），但如果 05/06 再引入“不切 current 就读取某个 Space”路径，这个等价性会失效。
