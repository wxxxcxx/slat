# A1 执行结果：一个 reveal 请求、一个目标、一次 clamp 写入

- 基线：`main` HEAD = `dd65ea3`（已包含 ADR 0036 简化修复与审计文档）。
- 分支：`wxxxcxx/reveal-unification`，两个 commit：
  1. `Derive every reveal target in one place, and write it through one clamp`（源码与测试）
  2. `Document the one reveal request, target and clamped write`（ADR 0037 与 active docs，含本报告）
- 范围：只做审计 A1（P0）的两片。未动 Tabs、`FocusCoordinator` 焦点语义、Floating/Tiling/Participation、结构成员、`position_mode` 语义、AQ/U。未 push、未 merge、未改 service / Chrome / Space / 配置 / LaunchAgent。主工作区 `src/manager/windows.rs` 未触碰（本报告所在 worktree 与主工作区分离）。
- 最终验证：`cargo test -p spool` → **1992 passed; 0 failed; 2 ignored**（基线 1989 → +3 个测试）；`cargo test --workspace`、`cargo clippy -p spool --all-targets -- -D warnings`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --check`、`git diff --check` 全绿。

术语见文末术语表。

## 1. A1 前后决策点数量

| 维度 | 之前 | 之后 |
| --- | --- | --- |
| 决定 `StripOffset` 取值的点 | 6 个 reveal 系统 + 2 个命令裸写 = **8** | **1** 个目标推导 `scroll::apply_reveal`，8 个调用点只陈述 `RevealRequest` |
| 目标推导公式 | **3**：`published_column_positions`；`LayoutPosition + Position` 夹取；裸 offset | **1**：`published_column_positions` + `RevealMode` |
| viewport 来源 | **4 个调用点 / 3 个公式**：`ActiveDisplay::viewport`、strip 自身 display（layout 两处、scroll 一处）、`topology.attached_display_for_space` | **1** 个公式 `scroll::strip_viewport`（strip 的 `ChildOf` → display） |
| `Commands::set_strip_offset` 调用点（写入次数） | **5**（其中 2 处不 clamp、不读 published） | **1**（`set_strip_offset_clamped` 内部） |
| clamp 入口 | `set_strip_offset_clamped` + 2 处绕过 | `set_strip_offset_clamped` 唯一；手势、reveal、结构 clamp 都走它 |
| 新激活 Space 守卫 | **3** 份逐字相同的 `is_added()` 表达式 | **1** 个谓词 `scroll::strip_activation`（3 个调用点，各自只声明失败后果） |

## 2. 合并与保留的 writer

合并（进入 `apply_reveal`）：

| 调用点 | 之前算的目标 | 现在陈述的请求 |
| --- | --- | --- |
| `autocenter_window_on_focus` | `placement_offset`（published） | `ConfirmedFocus` / `SpaceArrival` + `Position(configured)` |
| `scroll_strip_after_layout_change` | `placement_offset` 或 `clamp_strip_offset` | `StructuralChange` + `Position(configured)`；无焦点时仍是 `clamp_strip_offset` |
| `reshuffle_layout_strip` | `placement_offset` | `StructuralChange` + `Position(configured)`（含 strip 的 y） |
| `ensure_visible_in_strip` | **自算** `LayoutPosition + Position` 夹取 | `EnsureVisible` + `Position(PositionMode::Visible)` |
| `reveal_focused_window` | `placement_offset` | `Command` + `Position(mode 参数 or configured)` |
| `prescroll_follow_target` | `placement_offset`（`autocenter` 的拷贝） | `SpaceFollow` + `Position(configured)` |
| `Operation::Snap` | **裸 offset**（window origin − LayoutPosition） | `Command` + `Anchor { screen_x: clamped window x }` |
| `Operation::Center` | **裸 offset** | `Command` + `Anchor { screen_x: centered window x }` |

保留（不同的**问题**，但仍复用同一写入）：

- 手势 `scroll_strip`：它不是 reveal，而是对 offset 的编辑（事件位移 + 惯性 + 列内滚动判定）。它保留自己的输入数学，只把结果交给 `set_strip_offset_clamped`，与 reveal 共用唯一写入。
- 列内纵向滚动（`scroll_column_into_view`、`ColumnScrolling`、`scroll_offset_y`）：不是 `StripOffset`，本次不动。
- `clamp_strip_offset`：结构变化且无焦点时"只夹取、不选目标"，它调用同一 clamped 写入，保留为独立入口。
- `layout_strip_changed`/`WindowPlacementPending` 的"命令曝光标记拥有摆放"规则不变：结构 pass 仍然在 pending 时让位。

`RevealMode` 只有两种形状，`Snap`/`Center` 是它的两个 anchor，不是两个 writer：

- `Position(mode)`：配置的 position mode 决定落点，含 `Visible` 的最小短差语义（点击与 `EnsureVisibleMarker` 用它；完全可见时不动）。
- `Anchor { screen_x }`：命令点名了"窗口左边缘应落在哪个屏幕 x"，目标是该 x 减列在 published 投影里的 `layout_x`，然后照样 clamp 进配置 mode 的区间。

## 3. 目标在重推导下稳定（本片唯一的 `visible` 行为收窄）

`visible` 是唯一读取"被替换 offset"的 mode。对**宽于 viewport**的列，它有两个同样合法的答案：把左边缘压到视口左边缘，或把右边缘压到视口右边缘。旧代码里两个 pass 在同一帧各写一次：

```text
EnsureVisible  visible  cols=[400, 1536]  current=0     -> -912   （右边缘贴齐）
StructuralChange visible cols=[400, 1536] current=-912  -> -400   （左边缘贴齐）
```

一个意图、两次动画（`column_intent` 的 1.5 倍列宽用例原本以 `-912` 结束，靠写入顺序才稳定）。新规则 `settled_visible_offset`：若列宽大于视口且当前 offset 已把该列某条边压在视口边缘，就保留当前 offset——两者都是"该列能达到的最可见状态"。于是第二个 pass 得到同一个值，写入闸门让它不写。

- 对**能完整放下**的列没有任何变化（完全可见 → 保留当前 offset）。
- 对**不可能放下**的列，只有"从已有一条边贴齐的 offset 继续 reveal"这一种情形不再跳到另一条边；其余情形仍按 `placement_offset` 的答案走。
- 这条规则没有改 `position.rs`（`PositionMode` 语义仍是 ADR 0014 的），只收窄 reveal 的落点选择。

## 4. `RestoringTile` 顺序补丁的评估结论

旧补丁由两半组成：`finish_restore` 排在链尾，以及 `EnsureVisibleMarkers`/`ReshuffleMarkers` 上的 `Without<RestoringTile>`。补丁存在的原因是 `ensure_visible_in_strip` 读 `LayoutPosition`，而恢复期间那是 parking 时代的坐标。

`ensure_visible_in_strip` 现在只读 published 列投影，不再读 `LayoutPosition`，因此：

- 两个 `Without<RestoringTile>` 过滤器**已删除**；
- `finish_restore` 从链尾**移到** `ensure_visible_in_strip` 之后、`position_layout_strips` 之前，注释改为说明"顺序不再是正确性要求"；
- 两种顺序都跑过完整套件（绿），说明该顺序不再是 load-bearing。

## 5. 测试矩阵

| 场景 | 测试 | 结果 |
| --- | --- | --- |
| 短差 reveal 幂等 / 已完整可见不动 | `ecs::scroll::tests::reveal_brings_both_axes_into_view_and_is_idempotent` | 通过 |
| 未发布列不产生临时目标，宽度落地后只写一次 | `reveal_target::a_blocked_focused_column_leaves_the_offset_alone_until_its_width_lands`；`reveal_target::returning_to_a_space_reveals_the_third_column_once` | 通过 |
| 点击 sliver、焦点未确认也 reveal | `click_reveal::clicking_a_tiled_sliver_reveals_its_column_without_confirmed_focus` | 通过 |
| 完全可见的点击不动 | `click_reveal::clicking_a_fully_visible_tiled_window_does_not_move_the_strip` | 通过 |
| 命令 `Snap`/`Center` 在同一 clamp 区间、且按 anchor 落点 | `command_dispatch::center_and_snap_anchor_the_strip_within_its_clamped_range`（断言 `Snap` → 0、`Center` → 312，区间 `-1200..=624`） | 通过 |
| 命令的指针副作用不变 | `command_dispatch::centering_skips_the_pointer_move_while_mission_control_is_open`；`::centering_a_hidden_spaces_window_skips_the_pointer_move` | 通过 |
| Space 激活帧不写 offset、不排队动画 | `reveal_target::an_activation_frame_writes_no_offset_and_queues_no_reposition`；`::a_focus_still_naming_another_space_writes_no_offset_on_the_activation_frame` | 通过 |
| 纯切换不 reveal | `reveal_target::a_pure_space_switch_leaves_the_returning_strip_where_it_was`；`::the_logged_bar_switch_writes_no_offset_at_all`；`::returning_to_a_space_with_the_same_focus_and_layout_moves_nothing` | 通过 |
| 跨 Space 显式点击只 reveal 最终列一次 | `reveal_target::a_click_into_a_hidden_space_reveals_its_column_once_after_activation`；`::a_click_after_the_space_is_active_reveals_once`；`::a_cross_space_explicit_focus_that_confirms_after_the_arrival_reveals_once` | 通过 |
| prescroll follow 与到达 reveal 不产生第二目标 | 新增 `reveal_target::a_cross_space_follow_and_its_arrival_write_one_target`（Hidden Space 3×500pt 列，`FocusWindowInSpace` → 滑动前 prescroll → 切 Space + 焦点确认，offset 变更次数断言为 1） | 通过 |
| 一个超宽列只产生一个目标 | 新增 `column_intent::a_grown_oversized_column_writes_one_target`（90 帧 offset 变更次数断言为 1） | 通过 |
| `visible` 在重推导下稳定（单元） | 新增 `ecs::scroll::tests::a_visible_reveal_keeps_an_oversized_column_edge_flush`；`::a_visible_reveal_of_a_fitting_column_closes_the_shortfall_once` | 通过 |
| `ensure_visible_in_strip` 只走短差、未发布列 abstain | 重写 `layout_strip::ensure_visible_consumes_every_marker_and_moves_only_the_shortfall`；`::ensure_visible_abstains_while_the_column_has_no_published_slot` | 通过 |
| 结构变化 / 焦点变化 / 手动滚动 / 多显示器不回归 | `tests::column_intent::*`、`tests::reveal_target::*`、`tests::scroll*`、`tests::interaction::*`、`tests::display_commands::*`、`tests::command_execution::*`（全量套件） | 通过 |

删除/改写的测试及理由：

- `layout_strip::ensure_visible_continues_after_noop_invalid_or_incomplete_requests` 与 `::ensure_visible_handles_a_wide_global_candidate_with_a_representable_target` 向 `LayoutPosition` 注入合成坐标来驱动旧几何；该输入已不是 target 的来源，两个用例按新契约重写（短差、未发布列）并新增单元测试覆盖"无 representable target 时不写"。
- `command_dispatch::center_and_snap_reach_the_strip_under_mission_control_too` 依赖"命令总是写一次（即使目标等于当前 offset）"；现在写入按值 gate。改为先把 strip 位移，再断言 anchor 与 clamp 区间，保留原意（Mission Control 下仍被接纳）。

## 6. 残余风险

1. **跨帧的两个 pass 仍有理论空间**：本次消除的是"同一帧、同一意图、两个不同目标"。若某命令在同一帧既改结构又留下 `EnsureVisibleMarker`，结构 pass 会因 `WindowPlacementPending` 让位（既有规则）；两者都从同一 published 布局推导，且 `visible` 现在幂等，因此测试未观察到第二目标。但"结构 pass 与 marker 谁先执行"仍取决于 Bevy 的 auto sync point 位置；`apply_reveal` 的幂等性使两种顺序都收敛到同一值，这是当前唯一的保证。
2. **`Anchor` 语义的纵向部分**：`Snap`/`Center` 过去用 `window origin − LayoutPosition` 同时推导 strip 的 y。现在 anchor 只命名 x，y 保持 strip 当前值。对已落定的窗口二者相同；只在窗口框尚未对齐（动画/显示变更中）时有差别，且旧值来自临时的 `LayoutPosition`。未做真机验证。
3. **`visible` 超宽列**：一条边已贴齐时不再跳到另一条边（见 §3）。这是唯一可见的行为收窄，`column_intent` 的 1.5 倍用例仍以 `-912` 结束（与旧行为一致），但没有真机视觉确认。
4. **prescroll 的 viewport 来源**：从 `topology.attached_display_for_space` 改为 strip 的 `ChildOf` 显示。两者在已落定的拓扑下相同；如果某个 Space 正在两个显示之间迁移且 strip 的父级尚未更新，prescroll 会按旧显示取景。测试套件未覆盖该中间态，`display_commands` 的跨显示 follow 用例仍绿。
5. **未做**：真机/可视验证（本次为 worker 范围内的代码与测试）；未统计 live 场景下的目标数；未评估 A2 及之后的审计项。

## 7. 文档

- 新增 `docs/adr/0037-one-reveal-request-one-target-one-writer.md`，并在 `docs/adr/README.md` 索引。
- `docs/ARCHITECTURE.md`：strip offset 段从"两个 writer"改为"请求 + mode + 唯一 clamp 写入"；补充唯一 viewport 来源、目标重推导稳定性、共享的激活谓词。
- `docs/CONTEXT.md`：`Strip Offset` 补写入路径；删除已退役的 `Scroll Into View` 词条，新增 `Reveal Request`、`Reveal Mode`、`Strip Activation`；`Reveal Target` 收窄为"重推导稳定"；`Click Reveal` 改用 `visible` mode 表述。
- `docs/WINDOW_POLICY.md`：列内 reveal 段落改为"横向目标只由 `apply_reveal` 从 published 投影推导、经唯一 clamp 入口写入"。

## 术语表（Glossary）

[1] reveal：把某个窗口所在的列带到可见位置的那次条带移动；不是 `reveal` 命令本身。
[2] StripOffset：一个 Space 的条带停在哪里的唯一状态；与条带的 `Position`（presentation，动画跟随值）不同。
[3] published 列投影（published column projection）：渲染真正发布过的列位置，截断在第一个宽度意图未解析的列；只有它能当目标来源（ADR 0035）。
[4] clamped 写入（`set_strip_offset_clamped`）：把目标 x 夹进 position mode 的 scroll range 后再写；唯一应用区间的地方。
[5] anchor（锚定 reveal）：命令点名"窗口左边缘应落在哪个屏幕 x"，目标是该 x 减列在 published 投影中的 `layout_x`。
[6] pass：一次系统执行（例如结构 pass、焦点 pass、ensure-visible pass）；本报告用它区分"谁在一次 frame 里想写 offset"。
[7] prescroll：跨 Space follow 在原生滑屏尚未结束时先把目标列摆好的那次 reveal。
