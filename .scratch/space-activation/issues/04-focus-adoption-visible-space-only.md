# 04 — 焦点采纳：忽略不可见 Space 的 AX 焦点

Status: resolved
Blocked by: none
Requires: none

Type: task

## 目标

`check_and_update_focus` 不再把 `engine.current_space` 切到任何显示器上不可见的
Space；AX 焦点落在不可见 Space 的窗口时，当前树保持不变，只记一条诊断。
这是 [spec §4](../spec.md) 与 owner 决策 2 的实现。

## 背景

`check_and_update_focus`（`crates/spool-daemon/src/engine_host.rs:2742-2772`）
在全部 Known Space 里找 AX 焦点窗口，命中后无条件
`engine.switch_space(space)`。它不检查该 Space 是否可见，也没用本趟
`sync_visible_spaces` 已经算出的可见集合。

后果：`engine.current_space` 可以与系统可见 Space 不一致。这会让
`present_focus_backdrop` / `present_current_interaction` 在不可见 Space 上摆气泡与把手，
也会让"当前树"错误地包含别的 Space 的窗口——这会加重 03 那条指针误命中
（但不是它的必要条件；03 的成因是替身命中缺少 Space 守卫）。

## 范围

1. `sync_visible_spaces`（`engine_host.rs:2027-2098`）把本趟的可见集合传给
   `check_and_update_focus`（当前只在 `:2089` 调用一次），避免重复读 `displays()`。
2. `check_and_update_focus` 在设置 `engine.current_space` 前要求目标 Space
   属于可见集合；不可见 → 不变更当前 Space、当前树、焦点归属与 `focus_display_id`。
3. 诊断去重：同一 `(focused_space, current_space)` 组合只记一次；
   在 `EngineHost` 里加一个 last-reported 字段，组合变化才再记。
4. 可见 Space 的现有行为（含 `focus_display_id` 更新、`suppressed_system_focus` 分支）
   保持不变。

## 验收

- [x] 焦点窗口属于不可见 Space → `engine.current_space()` 与本趟可见集合一致。
- [x] 焦点窗口属于不可见 Space 时，气泡/把手不切到该 Space
      （`TestBackdrop` 不收到该 Space 的 placement）。
- [x] 焦点窗口属于可见 Space → 行为与今天一致（含 `focus_display_id`）。
- [x] 连续 tick 命中同一不可见 Space → 诊断只有一条。
- [x] `cargo test -p spool-daemon` 通过。

## 测试

复用 `crates/spool-daemon/src/engine_host/tests.rs` 的 `TestDesktop`
（`focused_window`、`spaces`、`space`、`displays`）与 `TestBackdrop`。

- 用例 1：`focused_window = WindowId(2)`，`spaces[2] = [8]`，
  可见 `space = 7`，窗口 2 在 Space 8 的树里 → 跑一趟 `sync_windows` 后
  `engine.current_space() == Some(7)`。
- 用例 2：`focused_window` 属于 `[7]` → 焦点与 `focus_display_id` 正常更新。
- 用例 3：连续两趟相同不可见焦点 → 诊断计数不增长。
- 反向验证：去掉可见集合判断后用例 1 必须变红（`current_space` 变成 8）。

## 不在范围

- 不改 `SyncStep` 的调度条件。
- 不改 `suppressed_system_focus` 的语义。
- 不改指针路径（03）或命令激活（02）。
- 不做全屏特判。

## Answer

已实现焦点采纳只跟随 Visible Space。`crates/spool-daemon/src/engine_host.rs`：

- `sync_visible_spaces_with_snapshot` 把本趟已算出的 `visible_space_ids`（`BTreeSet`）
  直接传给 `check_and_update_focus`；没有为可见判据重复读 `displays()`。
- `check_and_update_focus(visible_space_ids)`：在 `window_space` 解析出目标 Space
  并确认窗口在该 Space 的 Window Chain 之后、更新 `focus_display_id` / 切 Space /
  `set_focused_window` 之前，要求目标 Space 属于可见集合；不可见时只记一条诊断并
  `present_focus_backdrop()` 后返回。当前 Space、当前树、焦点归属与
  `focus_display_id` 都不变。
- 诊断去重：`EngineHost` 新增 `last_reported_invisible_focus:
  Option<(SpaceId, Option<SpaceId>)>`；`report_invisible_ax_focus` 只在
  `(focused_space, current_space)` 组合变化时记一条 engine category 的 Notice
  （message `AX focus in an invisible Space ignored`，fields `focused_space` /
  `current_space`），不进入每 tick 日志。
- 可见 Space 的既有行为未改：`focus_display_id` 更新、`suppressed_system_focus`
  分支、`SyncStep` 调度与 `window_chain` 归属判定保持原样。

测试（`crates/spool-daemon/src/engine_host/tests.rs`）：

- `TestWorld` 新增 `backdrop_spaces`，`TestBackdrop::present` 现在记录传入的
  Space，用于断言气泡不落到不可见 Space；`backdrop` 仍记录 placement。
- 三个用例：
  1. `ax_focus_in_an_invisible_space_keeps_the_visible_space_and_backdrop`：
     `focused_window = WindowId(2)`、窗口 2 在 Space 8 树里、可见 Space 为 7 →
     一趟 `sync_windows` 后 `current_space == Some(7)`、焦点归属不变、
     `backdrop_spaces` 不含 `Some(8)`。
  2. `ax_focus_in_a_visible_space_still_updates_focus_and_its_display`：
     焦点窗口在可见 Space 7 → 焦点与 `focus_display_id`（`"test"`）正常更新。
  3. `repeated_ax_focus_in_the_same_invisible_space_is_diagnosed_once`：
     连续两趟相同不可见焦点 → 诊断计数保持 1。
- 反向验证：临时把可见集合判断改成 `false && …` 后，
  用例 1 变红，`current_space` 从 `Some(7)` 变成 `Some(8)`；恢复判断后转绿。

执行命令与结果：

- `cargo test -p spool-daemon` → 258 passed, 0 failed（含新增 3 个用例）。
- `cargo check -p spool`（下游）→ Finished，无 warning。
- `cargo fmt -p spool-daemon --check` → 通过。
- 按 owner 指示未运行 `cargo test --workspace`、`swift test --package-path .`、
  `./scripts/check` 与 pre-commit hook；提交使用 `git commit --no-verify`。
- 真机项（用户不再被弹回别的 Space、气泡在人眼下的可见性）不在本票验证范围，
  保持 `05-real-machine-verification.md` 的 `待人工验收`，未写成通过；
  相关真机能力覆盖 `RM-FOCUS-001`。
