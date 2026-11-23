# 04 — 焦点采纳：忽略不可见 Space 的 AX 焦点

Status: ready-for-agent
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

- [ ] 焦点窗口属于不可见 Space → `engine.current_space()` 与本趟可见集合一致。
- [ ] 焦点窗口属于不可见 Space 时，气泡/把手不切到该 Space
      （`TestBackdrop` 不收到该 Space 的 placement）。
- [ ] 焦点窗口属于可见 Space → 行为与今天一致（含 `focus_display_id`）。
- [ ] 连续 tick 命中同一不可见 Space → 诊断只有一条。
- [ ] `cargo test -p spool-daemon` 通过。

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

（未实现）
