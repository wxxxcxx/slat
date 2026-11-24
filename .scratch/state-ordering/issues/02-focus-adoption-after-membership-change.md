# 02: 成员变化的对账趟仍要用实时焦点事实纠正 Focus Owner

Status: resolved
Blocked by: none
Requires: none

**用户可见结果：** 后台应用新开窗口、或任意窗口关闭/恢复之后，焦点气泡、Maximize 目标与比例
快捷键仍然指向用户真正在用的窗口，而不是"最后一个被插进链的窗口"。

**依据：** ADR-0032 约束 1；审计 V2。`reconcile_live_windows` 把每个新插入窗口设为 Focus Owner
（`crates/spool-domain/src/known_spaces.rs:304-308`），而成员变化时 `SyncStep::steps(true)` 只返回
`[Layout]`（`crates/spool-domain/src/reconcile.rs:210`），`check_and_update_focus` 被跳过
（`crates/spool-daemon/src/engine_host.rs:2577`）。于是派生判断覆盖了同一趟稍早读到的实时 AX 焦点，
且没有新的 dirty mark 让它自愈。

## 要做的

1. 取消"成员变化就不复查焦点"的短路：布局步骤之后总是运行 `check_and_update_focus`。
2. 如果实测发现新窗口在被系统聚焦前会短暂把焦点拉回旧窗口，可以只在"本趟有实时可读焦点且它属于
   Visible Space"时采纳——**不得**用延迟、定时器或"下一趟再纠正"来掩盖。
3. 不要改动领域侧的插入顺序（新窗口仍插在当前焦点之后）和 `insert_tiling_window_with_restore`
   的 Focus Owner 赋值；本票只保证这一趟结束时实时焦点胜出。

## 验收

- [x] 成员变化趟（`Appeared`）且系统焦点在旧窗口：趟结束时 `engine.focus_owner()` 是旧窗口。
- [x] 同一场景但系统焦点已在新窗口：趟结束时是新窗口（不是 no-op 失败）。
- [x] AX 焦点不可读：保留当前 owner，报一次诊断，重试计数与现有 `retry_unreadable_focus`
      行为一致。
- [x] `WindowVanished` 导致成员变化时同样适用。
- [x] 现有 `layout_geometry_echoes`、`present_backdrop` 的断言不回归。
- [x] `cargo test -p spool-daemon`、`cargo test -p spool-domain` 通过。

## 测试范围

- `crates/spool-daemon/src/engine_host/tests.rs`：新增"成员变化 + 实时焦点在旧窗口"与
  "成员变化 + 实时焦点在新窗口"两条；fake desktop 需要能在一次 reconcile 中提供焦点事实
  （`TestDesktop::focused_window` 已可脚本化）。
- `crates/spool-domain/src/reconcile.rs` 的 `SyncStep` 测试要同步更新（`steps(true)` 的契约改变）；
  如果保留 `SyncStep` 抽象，就让它只表达"布局步骤"，焦点检查改为无条件。
- 需要一条"趟结束后没有新的 dirty mark"的断言，证明修的是持久状态而不是碰巧下一趟纠正。

## 真机项（待人工验收）

- [ ] `RM-FOCUS-001`（焦点、焦点气泡、floating layer）— 待人工验收

## Answer

`check_and_update_focus` 现在在每一趟 reconcile 的布局之后无条件运行；"成员变化就跳过焦点复查"
的短路连同只为此存在的 `SyncStep` 抽象一起删除。

- `crates/spool-daemon/src/engine_host.rs`：`sync_visible_spaces_with_snapshot` 在 Space 恢复
  之后总是调用 `check_and_update_focus`。`reconcile_membership` 不再返回"成员是否变化"的布尔，
  该值此前只用于门控焦点检查；`Ok(())` 表示这一趟的成员读写完成。
- `crates/spool-domain/src/reconcile.rs`：删除 `SyncStep`（`steps(true)` 只返回 `[Layout]` 的
  契约已不存在）及其测试；`spool-domain` 的导出同步更新。
- 领域侧的插入顺序与 `insert_tiling_window_with_restore` 的 Focus Owner 赋值未改：新窗口仍插在
  当前焦点之后并短暂成为 owner，但同一趟末尾读到的焦点事实会把 owner 纠正回来。
- 读不到焦点事实时行为不变：保留当前 owner、`retry_unreadable_focus` 报一次诊断并按
  `FOCUS_READ_RETRY_LIMIT` 有界重试。

测试（`crates/spool-daemon/src/engine_host/tests.rs`，均先红后绿）：

- `membership_change_keeps_the_system_focus_owner_over_the_new_window`：`Appeared` 后系统焦点在
  旧窗口 → owner 保持旧窗口；并断言本趟结束后没有新的 dirty mark（修的是持久状态，不是下一趟
  纠正）。该用例走 `sync_visible_spaces(true)`，覆盖"先布局、后焦点检查"的顺序。
- `membership_change_adopts_system_focus_that_already_moved_to_a_new_window`：一次插入两个新窗口，
  派生 owner 会是最后插入的那个，而系统焦点已在实际聚焦的新窗口上 → 采纳该事实。
- `membership_change_with_unreadable_focus_keeps_the_owner_and_schedules_one_retry`：焦点不可读 →
  保留 owner、诊断只报一次、`focus_read_retries == 1` 且 `FocusUnreadable` 计数为 1。
- `membership_change_after_a_window_vanishes_adopts_the_system_focus`：`WindowVanished` 的派生
  替代者被同一趟读到的焦点事实覆盖。

结果：`cargo test -p spool-daemon` 362 passed，`cargo test -p spool-domain` 225 passed；
`cargo fmt --all` 已运行。`RM-FOCUS-001` 未执行，保持 `待人工验收`。
