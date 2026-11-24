# 06: 对账完成数只统计真正读完成员事实的趟

Status: ready-for-agent
Blocked by: none
Requires: none

**用户可见结果：** `spool status` 的 `engineLoop.completedReconciles` 与 `spool reconcile` 的
结果不再把"显示器清单读失败、一个成员都没读到"的趟算成完成；用户能区分"已经收敛"和"一直在重试"。

**依据：** ADR-0032 约束 3（失败必须被如实记录）；审计 V8。`on_tick` 在 `prepare_window_snapshot()`
成功后立刻 `completed_reconciles += 1`，之后才 `sync_windows()`
（`crates/spool-daemon/src/engine_host/reconcile.rs:172`）；显示器清单不可读时
`VisibleSpaceSync { visible: None, complete: true }`（`crates/spool-daemon/src/engine_host.rs:2513`），
Manual Reconcile 据此计数（`crates/spool-daemon/src/engine_host/reconcile.rs:321`）。

## 要做的

1. `visible_spaces()` 读失败 / 没有任何显示器报告 current Space 时，`VisibleSpaceSync::complete`
   必须为 `false`（这仍然是"不可重试的稳定失败"，不改变 `defer_reconcile_retry` 的策略——见
   `engine_host.rs:2513` 注释；完成计数与重试标记是两件事）。
2. `on_tick` 先执行 `sync_windows()`，只在它返回 `complete == true` 时 `completed_reconciles += 1`。
   `sync_windows` 需要把 `complete` 返回给调用方，或在 host 上记一个"上一趟是否完成"。
3. Manual Reconcile 同样只统计完成的趟；`Retrying` 分支保持不变。
4. 可选：在 `EngineLoopStatus` 增加 `incompleteReconciles`（或 `lastReconcileComplete`），
   让 CLI/App 能显示。若增加字段，同步 `spool-ipc` typeshare 契约与 Swift 侧显示。

## 验收

- [ ] 显示器清单不可读的一趟：`completed_reconciles` 不变，重试标记照旧存在，诊断照旧。
- [ ] 成员读取部分失败的一趟：计数不变；全部可读的一趟：+1。
- [ ] Manual Reconcile 在显示器不可读时返回 `Retrying`（现有行为），且不增加完成数。
- [ ] `cargo test -p spool-daemon`、`cargo test -p spool-cli` 通过。

## 测试范围

- `crates/spool-daemon/src/engine_host/tests.rs`：断言计数在"失败趟"前后相等、在"成功趟"后 +1；
  覆盖自动 tick 与 Manual Reconcile 两条入口。
- 如果增加 IPC 字段：`crates/spool-ipc/src/protocol.rs` 的契约测试与 `spool-cli` 的
  `status` 输出测试。

## 真机项

无。计数是确定性状态，fake desktop 足以证明；不需要真机验收项。
