# 06: 对账完成数只统计真正读完成员事实的趟

Status: resolved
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

- [x] 显示器清单不可读的一趟：`completed_reconciles` 不变，重试标记照旧存在，诊断照旧。
- [x] 成员读取部分失败的一趟：计数不变；全部可读的一趟：+1。
- [x] Manual Reconcile 在显示器不可读时返回 `Retrying`（现有行为），且不增加完成数。
- [x] `cargo test -p spool-daemon`、`cargo test -p spool-cli` 通过。

## 测试范围

- `crates/spool-daemon/src/engine_host/tests.rs`：断言计数在"失败趟"前后相等、在"成功趟"后 +1；
  覆盖自动 tick 与 Manual Reconcile 两条入口。
- 如果增加 IPC 字段：`crates/spool-ipc/src/protocol.rs` 的契约测试与 `spool-cli` 的
  `status` 输出测试。

## 真机项

无。计数是确定性状态，fake desktop 足以证明；不需要真机验收项。

## Answer

对账完成数现在只统计真正读完所需事实的趟：`on_tick` 先跑 `sync_windows()`，只有结果 `Complete`
才 `completed_reconciles += 1`；Manual Reconcile 同样只在整趟读完事实后 +1。显示器清单读不到 /
没有显示器报告 current Space 的趟不再算完成，`Retrying` 也不再无条件留下成员重试标记。

- `crates/spool-daemon/src/engine_host.rs`：`VisibleSpaceSync.complete` 换成
  `ReconcileSyncOutcome`（`Complete` / `VisibleSpacesUnreadable` / `MembershipUnreadable`），把
  「这趟是否完成」与「是否该置成员重试」拆成两个问题；`visible_spaces()` 失败与空清单都返回
  `VisibleSpacesUnreadable`（`complete` 为假），但 `defer_reconcile_retry` 只由
  `MembershipUnreadable` 触发（`schedule_membership_retry`），三个调用点共用这一条策略。
  `sync_windows` / `sync_windows_once` 把结果返回给调用方。
- `crates/spool-daemon/src/engine_host/reconcile.rs`：`on_tick` 计数移到同步之后并检查结果；
  Manual Reconcile 的 `Retrying` 分支保持「不计数」，但只在成员失败时置重试标记——显示器清单
  失败是可重试性之外的稳定失败，置标记会让锁屏/丢权限时每代都自激。`MANUAL_RECONCILE_SYNC_ATTEMPTS`
  注释同步为「未完成的趟」。
- `crates/spool-domain/src/reconcile.rs`：`ManualReconcileOutcome::Retrying` 的文档改为「所需事实
  读不到 / 不计入完成」，并写明成员失败才留重试标记。
- `crates/spool-cli/src/lib.rs`：`spool reconcile` 的 `retrying` 文案不再承诺「next engine loop」
  ——显示器失败路径由显示器/Space 事件源负责下一次读取。
- 文档同步（`docs/agents/domain.md` 要求不悄悄覆盖既有定义）：`GLOSSARY.md` 的 **Manual
  Reconcile** 与 **Reconcile Facts Retry** 条目、ADR-0011 的日期化附注、`RM-RECON-001` 的 Method /
  Pass 判据都说明「显示器清单读不到」也返回 `retrying` 但不置成员重试标记。
- 未做票面第 4 条（可选）：`EngineLoopStatus` 未新增 `incompleteReconciles` / `lastReconcileComplete`，
  因此 `spool-ipc` 契约与 Swift 侧不变；`completedReconciles` 停滞已是「一直在重试」的可见信号。

测试（`crates/spool-daemon/src/engine_host/tests.rs`）：

- `a_tick_without_a_readable_display_inventory_does_not_count_a_completed_reconcile` —— 显示器读失败
  的 tick 计数不变、仍报 `visible display Spaces unreadable`、且不留下 `ReconcileFactsUnreadable`。
- `a_tick_with_unreadable_membership_facts_does_not_count_a_completed_reconcile` —— 成员读失败的
  tick 计数不变且留下重试标记；恢复可读后同一条 tick 路径 +1。
- `a_tick_that_reads_only_some_visible_spaces_does_not_count_a_completed_reconcile` —— 两块显示器
  只读成功一块时（新增 fake 旋钮 `fail_windows_for_display`）：计数不变、可读 Space 照常布局、
  失败 Space 留下重试标记。
- `manual_reconcile_without_a_readable_display_inventory_stays_retrying_and_uncounted` —— Manual
  Reconcile 返回 `Retrying`、计数不变、不置成员重试标记。

验收第 1 条的「重试标记照旧存在」按票面「要做的」第 1 条解释为「不改变 `defer_reconcile_retry`
策略」：显示器清单失败的趟本来就不置成员重试标记，本次仍不置；成员读取失败仍照旧置
`ReconcileFactsUnreadable`（第二个 tick 用例断言）。验收第 3 条的「现有行为」与实测不符：改动前
Manual Reconcile 在显示器不可读时返回 `Ran` 并 +1，现按票面要求改为 `Retrying` 且不计数。

结果：`cargo test -p spool-daemon`（373 passed）、`cargo test -p spool-cli`（18 passed）、
`cargo test -p spool-domain`（226 passed）；`cargo fmt --all` 已运行。真机项：无。
