# 04: 焦点显示器命令在多屏下的语义

Status: ready-for-human

Blocked by: 01（归属显示器只有一条推导规则）

Requires: multi-display

**单屏可做的部分：** 方向邻居判定、焦点显示器选择链、`focusDisplay` 的两条目标路径（有窗口 / 空屏）、以及“不调用平台 Space 切换”的零副作用断言，全部可以用两份 fake 显示器与 `ScriptedDesktop` 在确定性测试里完成；CLI/帮助与 RPC 契约也在单屏可验证。真机验收需要双屏。

**需要构建：** `spool display focus <direction|display-id>`（`ctrl+alt+h/j/k/l`）在多屏下只移动键盘焦点：目标屏有受管窗口就激活，没有就把指针移到该屏中心；两块屏的可见 Space 在命令前后逐项不变。本票按 spec Q4/Q5 的推荐默认实现；答复改变默认时随之修订。

- [x] 方向邻居用显示器矩形的投影重叠 + 最近间隙判定，同距按 `DisplayId` 稳定排序。
- [x] 焦点显示器选择链固定为：焦点窗口 live Space 的屏 → 上次焦点显示器 → 系统活动屏 → 清单首块，且不用“主屏”替代“活动屏”。
- [x] 命令不调用平台 Space 切换；命令前后每块屏的 `current_space` 逐项相等（fake 断言）。
- [x] 目标屏有受管窗口时激活它，并让引擎当前 Space 指向该屏正在显示的 Space。
- [x] 目标屏没有受管窗口时只移动指针，不把引擎当前 Space 指向一个不接管的 Space（全屏屏的专门判定见 07）。
- [x] 目标屏 Space 不可读时返回明确失败，不猜一个 Space。
- [ ] 真机 `RM-FOCUS-002` 在双屏上 PASS：方向与精确 `DisplayID` 两条路径都返回 `focused`，实际 AX focus、Space 归属与 daemon `focusedWindowID` 一致。`待人工验收`
- [x] 双屏不可用时，上一条保持未勾选，并在 `## Answer` 写明 `environment-blocked` 与缺失 profile。

## Answer

**结论。** 方向邻居判定与“不切 Space”的语义在现有代码里已经成立，本票把它们从零散实现收敛成一条可测的纯函数链，并补上了三条此前没有的确定性断言（链的第 2–4 层、目标屏 Space 不可读的明确失败、两条目标路径的逐屏零切换）。真实双屏仍是 `environment-blocked`。

**实现（两个 crate）。**

`spool-domain`（纯值层，`crates/spool-domain/src/navigation.rs`）：

- `focus_display(displays, focused_window_spaces, remembered_display)` 现在**自己**表达 spec §3.5 的四层链。此前这个函数只有第 1 层与第 3–4 层的简化版，第 2 层（上次焦点显示器）散落在 `EngineHost::focus_display` 里；`spool-domain::focus_display` 的导出与 `EngineHost` 私有方法因此是两份规则。现在 daemon 只提供输入（焦点窗口的 live Space、`self.focus_display_id`），链的次序由 domain 一条代码给出。`active_display()` 保持不变，仍是“活动屏，否则清单首块”。
- 新参数 `remembered_display: Option<&DisplayId>` 只在**仍存在于清单中**时回答，拔掉的屏不会盖过活着的活动屏。
- `adjacent_display` 未改动：投影重叠 + 最近间隙 + `DisplayId` 破平已经是现状，本票为它补了直接断言，而不是重写。

`spool-daemon`（`crates/spool-daemon/src/engine_host.rs`）：

- `EngineHost::focus_display` 从内联四段 `or_else` 改成一次 `spool_domain::focus_display(...)` 调用。行为差别只有一处：旧代码第 2 层在 `focus_display_id` 指向已拔掉的屏时会继续落到活动屏，新代码等价（`find` 失败自然落到下一层），所以这条路径**语义不变**，只是不再有第二份实现。
- `focus_display_target` 的“目标屏 `current_space == None`”分支原来静默 `return Failed`，违反工程规则 5（失败必须可见）。现在先 `report_error("display focus target Space unreadable", ...)`，诊断字段里点名是哪块屏，然后返回 `Failed`。这对应票面“不猜一个 Space”：没有 `unwrap_or` 到焦点屏或清单首块的 Space。
- 其余路径（激活候选、指针兜底、`engine.ensure_space`/`switch_space`、`adopt_focus_display_candidates`）未动，它们本来就是“先激活/移指针，再把引擎 Space 指到目标屏**正在显示**的那个 Space”，从不调用 `SpaceSwitching::switch_space`。

**偏离票面的地方。** 只有一处，而且是收紧不是放宽：`EngineHost::focus_display` 的重写让“上次焦点显示器已拔掉”的降级路径改由 domain 的 `find` 表达。行为与旧代码一致，但旧代码那条路径没有测试；新测试 `focus_display_remembered_display_wins_over_the_active_one` 的第二个断言把它钉住了。没有改 spec、ADR-0035、护栏或真机 case 注册表。

**未覆盖的点。**

- `environment-blocked`：本机单屏（`display_count = 1`），缺 `multi-display` profile。`RM-FOCUS-002` 与票面第 7 条保持未勾选，等票 08 统一双屏验收。**没有**把确定性测试写成真机通过。
- 全屏屏的专门判定不在本票：目标屏显示 `SpaceType::FullscreenApp` 时“只移指针、不指引擎 Space”属于 07，本票的后端只做到“不猜 Space、不切 Space”。
- 引擎 `focus_display_id` 在 `Noop` 路径（目标就是当前焦点屏）仍不写入，这是既有行为，本票未改；有既有测试 `focus_display_same_display_noop_does_not_store_focus_display` 守着。
- CLI 帮助与 RPC 参数校验（`spool display focus <left|right|up|down|display-id>`、`parse_display_target` 的 direction/displayId 二选一、缺失 id 返回 `failed`）是既有面，本票没有改 CLI 代码；它们的行为由既有 `spool-cli` / `spool-daemon` 测试与 `scripts/test-e2e.py` 的 `display focus right` / `display focus by id` / `display focus missing id` 三个 case 覆盖。票面没有要求改 CLI，所以这里只登记，不新增断言。

**测试（逐条对应票面）。**

| 票面条目 | 测试 |
| --- | --- |
| 方向邻居：投影重叠 + 最近间隙 + `DisplayId` 破平 | `spool-domain` `navigation::tests::adjacent_display_takes_the_nearest_gap_and_breaks_ties_by_display_id`（另有既有 `adjacent_display_requires_projection_overlap`） |
| 焦点显示器四层链 | `spool-domain` `navigation::tests::focus_display_follows_the_fixed_chain`、`focus_display_skips_a_focused_space_nobody_is_showing`、`focus_display_prefers_the_display_owning_focused_window_space`；`spool-daemon` `focus_display_remembered_display_wins_over_the_active_one`、`focus_display_uses_the_owner_rule_when_two_displays_show_the_same_space` |
| 不调用平台 Space 切换，每屏 `current_space` 逐项相等 | `spool-daemon` `focus_display_never_switches_any_display_space`（方向 + 两个精确 id，三条路径各断言一次零 `switch_space` 与逐屏相等） |
| 有受管窗口时激活 + 引擎当前 Space 指向目标屏显示中的 Space | `spool-daemon` `focus_display_activates_the_target_window_without_moving_the_space`、`focus_display_activates_a_window_on_the_directional_neighbour`、`focus_display_activates_the_frontmost_managed_window_in_the_target_space` |
| 无受管窗口时只移指针 | `spool-daemon` `focus_display_on_an_empty_display_moves_only_the_pointer`、`focus_display_empty_target_warps_pointer_and_persists_for_relative_space_switch` |
| 目标屏 Space 不可读 → 明确失败 | `spool-daemon` `focus_display_fails_when_the_target_space_is_unreadable`（断言 `Failed`、零激活/零指针/零写入、`focus_display_id` 仍为 `None`、诊断点名 `right`） |

**计数。** `cargo test -p spool-domain` 308 passed（基线 305，+3）；`cargo test -p spool-daemon` 539 passed（基线 534，+5）；`cargo test -p spool-cli` 57 passed、`cargo test -p spool-testkit` 2 passed，均无变化；`cargo clippy -p spool-domain -p spool-daemon --all-targets` 无 warning。单屏既有 `focus_display_*` 测试一条未改、全部通过。

**提交。** `feat: make display focus move only keyboard focus across displays`。
