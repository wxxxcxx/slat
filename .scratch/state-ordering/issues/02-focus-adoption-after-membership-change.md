# 02: 成员变化的对账趟仍要用实时焦点事实纠正 Focus Owner

Status: ready-for-agent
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

- [ ] 成员变化趟（`Appeared`）且系统焦点在旧窗口：趟结束时 `engine.focus_owner()` 是旧窗口。
- [ ] 同一场景但系统焦点已在新窗口：趟结束时是新窗口（不是 no-op 失败）。
- [ ] AX 焦点不可读：保留当前 owner，报一次诊断，重试计数与现有 `retry_unreadable_focus`
      行为一致。
- [ ] `WindowVanished` 导致成员变化时同样适用。
- [ ] 现有 `layout_geometry_echoes`、`present_backdrop` 的断言不回归。
- [ ] `cargo test -p spool-daemon`、`cargo test -p spool-domain` 通过。

## 测试范围

- `crates/spool-daemon/src/engine_host/tests.rs`：新增"成员变化 + 实时焦点在旧窗口"与
  "成员变化 + 实时焦点在新窗口"两条；fake desktop 需要能在一次 reconcile 中提供焦点事实
  （`TestDesktop::focused_window` 已可脚本化）。
- `crates/spool-domain/src/reconcile.rs` 的 `SyncStep` 测试要同步更新（`steps(true)` 的契约改变）；
  如果保留 `SyncStep` 抽象，就让它只表达"布局步骤"，焦点检查改为无条件。
- 需要一条"趟结束后没有新的 dirty mark"的断言，证明修的是持久状态而不是碰巧下一趟纠正。

## 真机项（待人工验收）

- [ ] `RM-FOCUS-001`（焦点、焦点气泡、floating layer）— 待人工验收
