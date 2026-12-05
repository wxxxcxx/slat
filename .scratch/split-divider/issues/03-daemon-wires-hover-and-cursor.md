# 03 — `spool-daemon`：hover 串联、遮挡后的光标与显形、drag 高亮

Status: claimed
Blocked by: 01, 02
Requires: none

Type: task

## 目标

把 Ticket 01 的状态机真正接进 daemon 的指针处理路径：

- 指针在**未被遮挡**的热区像素内 → 分割线 Hover 并显示方向对应的 resize 光标。
- 指针移出 → 120ms 后回 Idle，光标恢复箭头。
- 按下并拖动 → Dragging 高亮；松开 → 按 hover 与否回 Hover / Idle。
- 热区被完全遮挡 → 不显形、不变光标、点击穿透给上方窗口。

## 背景

Ticket 01 提供了纯状态机（`SplitDividerHover`、`SplitDividerState`）与几何
（`split_handle_placements`、`SplitHandlePlacement::visible_rects` / `reveals_at`），
Ticket 02 提供了三态绘制。daemon 侧现在还只有拖动路径：
`crates/spool-daemon` 处理 `PointerEvent` 时用 `split_handle_at` 判定命中并驱动
`SplitHandleDrag`，但没有「hover 显形」与「遮挡后不显形」的裁决，也没有把
`SplitDividerState` 传给平台。

现有的可直接复用件：`crates/spool-domain/src/slot_drag/occlusion.rs` 的遮挡差集，
以及 Slot Drag Handle 的 `Slot Handle Presenter` 那套「读不到指针就 fail-closed」的做法。

## 修复

- daemon 持有 `SplitDividerHover`，在每次指针移动事件上：
  1. 用 `split_handle_at` 找命中的 placement；
  2. 判断 `reveals_at(point, occluders)`——遮挡列表按 WindowServer hit-test 顺序填入
     （浮窗与普通窗口都算遮挡）；
  3. 把 verdict 喂给 `pointer_moved(inside, now)`，并对所有非命中分割线喂 `false`。
- 每趟 Engine Loop 用 `advance(now)` 推进退出计时；`now` 取自事件时间，不在消费事件时
  再读一次系统时钟（ADR-0014）。
- 鼠标按下时 `set_dragging(true)`，松开时 `set_dragging(false)`；Space 切换、暂停、
  tiling off、placement 消失时 `reset()`。
- 光标：`PointerCursor::for_handle` 的结果只在 `reveals_at` 为真时安装；否则保持箭头。
- 把 `SplitDividerState` 传给平台侧三类状态绘制入口（Ticket 02 的 API）。
- 读不到指针或窗口顺序时 fail-closed：不显形、不装光标、不吞点击，发一条
  `com.spool` / `desktop` category 的诊断。

## 测试范围

```shell
cargo test -p spool-daemon
cargo test -p spool-domain
cargo check --workspace
```

覆盖：

- 指针进入未被遮挡的热区 → 立即 Hover（同一事件）。
- 指针离开 → 119ms 仍 Hover、120ms 回 Idle。
- 指针在热区但被浮窗完全遮住 → 保持 Idle，且不下发光标。
- 热区被遮一半 → 未遮的一半仍能 Hover 与拖动。
- 拖动期间上升沿一次 → Dragging 保持到松开；松开后回到 Idle。
- Space 切换 → `reset`，不把上一 Space 的 hover 状态带到新 Space。
- 读不到指针 → fail-closed 并记一条 `desktop` 诊断（用 spi/testkit fake 驱动）。

## 真机验收

1. 鼠标划过接缝，分割线立刻出现、离开后约 120ms 消失，光标在热区内是左右/上下缩放形。 `待人工验收`
2. 浮窗压住整条接缝时，划过接缝不出现线条、光标不变化、点击落在浮窗上。 `待人工验收`
3. 浮窗压住半条接缝时，未遮的一半仍能显形、能拖；拖动时线条高亮。 `待人工验收`
4. 按住拖动穿越 Space 切换（Cmd+Tab 或切 Space），手势中止且不把状态带到新 Space。 `待人工验收`

## Answer

实现落在 `crates/spool-daemon`，提交 `111f257f`（主体）、`9203fe33`（Space 切换重置）、
`5d848deb`（遮挡处按压测试真的按压）。

- **`SplitDividerPresenter`**（`crates/spool-daemon/src/engine_host/hover/divider.rs`，302 行）：
  每个 divider 一台 `SplitDividerHover`，键是 `(NodeId, left_child_index)`。遮挡列表在 recompute
  触发时重读一次 WindowServer hit-test 顺序（`occludes_below_normal_carrier` 过滤浮窗与普通窗口，
  取 `cg_bounds`），与 Slot Drag Handle 同源。只在裁决真正翻转时才把 `inside` 喂给状态机——
  每个 tick 重喂同一 `false` 会无限顺延 120ms 退出（这是实现过程中真实出现并修掉的失败）。
- **`visible_rects` / `reveals_at`**：`SplitHandlePlacement::reveals_at(point, occluders)` 判断
  某点是否落在未被遮挡的热区像素上；`SplitDividerPresenter::reveals_at` 在栈不可读时一律 `false`
  （fail-closed）。
- **指针路径**（`interaction/mod.rs`）：`MouseMoved` / `MouseDown` / `MouseUp` 都更新裁决；
  `MouseDown` 的顺序是「Slot Drag Handle hover → `begin_pointer_interaction` → Split Divider hover」，
  先让 press 决定落点，被遮挡像素不会 arm。`open` 的 `PointerOrigin::Global`（点击落在上方窗口）
  在 `begin_pointer_interaction` 的 Split Handle 分支就被挡掉（ADR-0038）。
- **cursor**（`interaction/drag.rs`）：`refresh_pointer_cursor_at` 拖动中直接用
  `split_handle_drag.cursor()`；否则 `idle_pointer_cursor_at` 只在
  `split_divider_presenter.reveals_at(placement, point)` 为真时返回
  `PointerCursor::for_handle`，遮挡处保持 `Arrow`。
- **三态投递**（`presentation.rs`）：`stamp_divider_states` 只对当前 Space 用 presenter 的裁决，
  其他 Space 一律 `Idle`；`Dragging` 由 `set_dragging(true)` 设置，平台侧
  `crates/spool-platform/src/underlay/divider.rs::paint` 映射到 alpha 0.9（Hover 0.6、Idle 0.0）。
- **重置**：Space 切换（presenter 持有 `space` 字段，`pointer_moved` / `tick` 发现不同即清空裁决
  与 last point，并报 `changed` 让调用方重新投递）、tiling off、
  `refresh_visible_split_handles` 的 tiling-off 分支、`cancel_split_handle_drag` 都会 `reset()`。
- **诊断**：栈读失败时每 episode 只报一次 `split divider visibility unreadable`（`desktop` category）。
- **清理**：`occludes_slot_handle` 更名为 `occludes_below_normal_carrier`（4 处调用点同改，
  名字与它真实语义一致）；`.scratch/split-divider/spec.md` 实现决策第 6 条从「字段暂时保留」
  改为「已删除，本票只覆写 `state`」。

### 测试

新增 `crates/spool-daemon/src/engine_host/hover/divider_tests.rs`（7 个单测，352 行）与
`crates/spool-daemon/src/engine_host/tests/hover_3.rs`（6 个 daemon 集成测试，316 行）：

| 验收点 | 测试 |
| --- | --- |
| 未遮挡像素立刻 Hover + 方向光标 | `hover_3::an_uncovered_divider_pixel_hovers_and_takes_the_resize_cursor`、`divider_tests::a_visible_pixel_hovers_immediately_and_a_covered_one_never_does` |
| 被浮窗/普通窗口遮挡处不显形、不变光标、不 arm | `hover_3::a_fully_covered_divider_never_reveals_and_keeps_the_arrow`、`hover_3::a_press_on_a_covered_divider_pixel_arms_nothing` |
| 部分遮挡时未遮挡段仍可用 | `hover_3::only_the_uncovered_segment_of_a_partly_covered_divider_reveals`、`divider_tests::a_partially_covered_divider_reveals_only_on_its_visible_segment` |
| 120ms 退出（119ms 仍 Hover、120ms 回 Idle、期间重入取消） | `divider_tests::the_exit_waits_for_the_delay_and_a_recompute_re_judges_the_last_point` |
| Dragging 高亮并松手恢复 | `hover_3::a_press_on_the_seam_paints_dragging_and_the_release_restores_hover`、`divider_tests::a_drag_outranks_hover_until_the_release_re_judges` |
| 读不到栈 fail-closed 且只报一次 | `hover_3::an_unreadable_stack_hides_every_divider_and_reports_once`、`divider_tests::an_unreadable_stack_fails_closed_and_reports_one_episode` |
| Space 切换丢弃上一 Space 的裁决 | `divider_tests::a_space_switch_drops_the_previous_spaces_verdicts` |

120ms 退出不在 daemon 集成测试里等待真实时间（presenter 的 `now` 来自 `Instant::now()`，没有
注入点），由纯状态机与 presenter 单测在 `start + SPLIT_DIVIDER_EXIT_DELAY` 上锁定。

### 全量门禁（日志 `/tmp/t03-verify.log`）

| 步骤 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | 0 |
| `cargo test --workspace` | 101（682 passed / 1 failed） |
| `swift test --package-path .` | 0 |
| `./scripts/check` | 0 |
| `./scripts/test-fast` | 101（同一失败） |
| `./scripts/test-contract` | 0 |
| `./scripts/test-e2e` | 1（同一失败，见下） |
| `./scripts/build` | 0 |

唯一失败是 **pre-existing**：`crates/spool-daemon/src/engine_host/tests/drag_2.rs:240`
`engine_host::tests::drag_2::slot_drag_does_not_arm_when_occlusion_inventory_is_unreadable`，
`assertion left == right failed: the unreadable window inventory also defers the manual reconcile`，
`left: Queued` / `right: Retrying`。在未修改的基线 worktree（`71833faf`）上同样失败，与本票无关，
未绕过、未改测试。`./scripts/test-e2e` 的唯一失败点就是
`scripts/test-e2e.py:1952` 的 `cargo test -p spool-daemon engine_host::tests` 非零退出，
e2e 其余 22 项（Rust UDS/CLI、staged Swift App 菜单与自动启停、3 秒超时）全部通过。

### 文件长度

`crates/spool-daemon/src/engine_host/interaction/` 在本票中越过 500 行，按护栏拆成
`drag.rs`（445）+ `mod.rs`（452）+ `probe.rs`（93，原 `report_probe_pointer_event`）+
`split.rs`（97，Split Handle 释放/取消/落盘）。`hover/divider.rs` 302 行，测试拆到
`hover/divider_tests.rs`。未改任何基线文件。

## Comments

- 真机验收 4 项全部保持未勾选，标记 `待人工验收`：本机只有一台显示器且本票按要求未跑
  `./scripts/real-machine-regression`。
