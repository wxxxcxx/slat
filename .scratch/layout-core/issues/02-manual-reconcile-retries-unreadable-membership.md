# 02: Manual Reconcile 在成员事实不可读时重读并如实报告

Status: resolved
Blocked by: none
Requires: none

**需要构建：** Manual Reconcile 的成员读取在 750ms 快照等待之后仍可能撞上 `AX window snapshot was invalidated`。当前实现把这条错误记一条 `reconcile read failed` 就 `continue`，既不重读也不排重试，而 RPC 仍回答 `ran`；于是窗口保持错误 frame，直到下一次无关的脏事实。本票让手动请求在同一请求内有界地重读快照，仍不可读时置脏并返回 `retrying`，不再把未完成的成员对账报成 `ran`。

## 现象

真机 run `20261124T150259-88073`（RM-RECON-001，提交 `91879ee8` 的构建）：

- `reconcile-first`（`reconcile` RPC）在 `1795503792.766909` 到达；
- `1795503793.524227` 记录 `engine`/`error`：`reconcile read failed`，reason `AX window snapshot was invalidated is unavailable`——距 RPC 到达约 **757ms**，正好落在 `ensure_window_snapshot` 的 750ms 有界等待之后；
- `1795503793.527662` RPC 回答 `success:true`（`status=ran`）；
- 此后到 case 结束没有任何 `engine loop reconcile`，也没有布局写入；
- case 判定 FAIL：window `#185561` 停在 `(614,639) 820x276`，目标是 `(554,609) 900x336`。

链接命令路径已由 [01](01-command-layout-retries-unreadable-facts.md) 修复（`layoutFactsUnreadable` 重试生效），但该重试发生在命令路径的 settled layout，覆盖不到成员读取本身。

## 根因

1. **750ms 的有界等待会超时。** `crates/spool-daemon/src/engine_host.rs:2256` 的 `ensure_window_snapshot()` 在快照持续被写入/系统事件作废时只能等 `INITIAL_SNAPSHOT_WAIT`（750ms）；超时后没有 pin 到任何一代快照，后续读取直接失败。
2. **成员读取失败被吞掉。** `crates/spool-daemon/src/engine_host.rs:2293-2299`（`sync_visible_spaces_with_snapshot`）对 `reconcile_membership` 的 `Err` 只 `report_error("reconcile read failed", ...)` 然后 `continue`：没有重新 `ensure`，没有 `mark_dirty`，该 Space 的 `apply_layout_for` 也被跳过。读取入口在 `crates/spool-daemon/src/engine_host.rs:2454`（`current_managed_live_windows`）与 `:2462`（`all_open` 的 `desktop.windows`），二者都返回同一条 `Unavailable`。
3. **手动请求无条件报 `ran`。** `crates/spool-daemon/src/engine_host/reconcile.rs:226-249` 只要调度器返回 `Ran` 就 `completed_reconciles += 1` 并 `sync_windows()`，完全不看成员对账是否完成，于是 RPC 的 `{"status":"ran"}` 是一句不成立的完成声明。

确定性复核：新增测试 `manual_reconcile_retries_when_membership_facts_are_unreadable` 用 `TestWorld.fail_windows` 让 `windows()` 返回 `Unavailable`。修复前它先证明 `request_reconcile()` 返回 `Ran`，再红在 `scheduler.take_for_tick()` 为空（没有任何重试），与真机签名一致。

## 期望行为

- Manual Reconcile 是显式用户请求：成员事实不可读时，在同一请求内重新走 `ensure_window_snapshot → sync → commit_window_snapshot`，最多再试一次（总预算留在 CLI 3s RPC 超时内）。
- 重读成功：仍返回 `ran`；`completedReconciles` 只增加 1（重读属于同一请求）；不留下多余的自动重试标记。
- 重读仍失败：不增加 `completedReconciles`，以 `DirtyReason::ReconcileFactsUnreadable` 置脏，返回新的 `ManualReconcileOutcome::Retrying` → RPC `status=retrying`，由下一趟 engine loop 经 `prepare_window_snapshot` 闸门重试。`retrying` 是合法结果：RM-RECON-001 的探针接受 `retrying`，并等待随后 engine loop 收敛到目标 frame，不再把它判成失败。
- `spool reconcile` 把 `retrying` 当作有效结果（退出码 0）并明确显示「事实不可读，下一趟 engine loop 重试」。

## 不做什么

- 不改 `spool-platform` 的快照 worker、`ensure_ready` 的 750ms 常量或窗口写入语义；也不改 probe。
- 不把重读做成无限循环，也不引入定时器：放弃时复用 Dirty Mark。
- 不重试「读到了、窗口确实不在」（`Ok(None)`）；那是成员对账的正常输入。
- 不运行真机 probe（由 owner 统一安排）。

## 验收

- [x] `crates/spool-daemon/src/engine_host.rs`：成员读取失败使 sync 返回 incomplete；`sync_windows` 置 `ReconcileFactsUnreadable`；`sync_windows_once` 不置脏，供手动请求在请求内重试。
- [x] `crates/spool-daemon/src/engine_host/reconcile.rs`：手动请求有界重读（2 次尝试），成功返回 `ran` 且 `completedReconciles` 只加 1；失败返回 `retrying` 并置脏，不增加计数。
- [x] `crates/spool-domain/src/reconcile.rs`：`DirtyReason::ReconcileFactsUnreadable`、`ManualReconcileOutcome::Retrying`（`as_str = "retrying"`）。
- [x] `crates/spool-cli/src/lib.rs`：`retrying` 作为有效结果以退出码 0 显示。
- [x] 回归测试：永久不可读 → `retrying` + 重试标记 + 下趟 tick 写入；第一次不可读、第二次可读 → `ran`、`completedReconciles +1`、写入目标 frame、无残留标记。
- [x] `cargo test -p spool-domain`、`cargo test -p spool-daemon --lib` 通过；`cargo check --workspace` 通过。
- [ ] 待人工验收：重跑 `./scripts/real-machine-regression run --case RM-RECON-001 --json`，确认每次 `reconcile` 返回 `ran` 或 `retrying`；`retrying` 后 ≤2s 内由 engine loop 收敛到目标 frame，且 `tree`/focus/profile 保持；本票不声称真机通过。

## Answer

**复核（w-diagnosing-bugs）。** 真机日志显示失败发生在 `ensure_window_snapshot` 的 750ms 边界之后（RPC 到达 → 错误 757ms），且此后再无 reconcile。确定性回路用 `TestWorld.fail_windows` 复现了同一签名：`request_reconcile()` 报 `Ran`、`take_for_tick()` 为空。假设排序中「成员读取错误被 `continue` 吞掉 + 手动请求不看完成度 + 没有重试」被回路与日志共同证实；探针读取、快照 worker 与命令路径 `layoutFactsUnreadable` 均已被排除。

**修法。**

- `sync_visible_spaces_with_snapshot` 返回 `VisibleSpaceSync { visible, complete }`：首次访问 Space 的窗口集合不可读、`reconcile_membership` 读取失败都会使 `complete = false`；成功的 Space 仍照常执行布局。显示/空间清单本身读不到、或「读到了但没有可见 Space」仍按完成处理并只报诊断——那不是成员事实，重试会随每代快照自激。
- `sync_windows`（自动路径与通用入口）在 incomplete 时经单点 `defer_reconcile_retry()` 置 `ReconcileFactsUnreadable`；新增私有 `sync_windows_once` 不置脏，供手动请求在请求内重试，避免「第一次失败置脏、第二次成功」留下多余的一趟自动 reconcile。`adopt_space_if_needed` 的两个命令路径调用点（切 Space、follow 容器迁移）也在失败时置脏。
- `request_reconcile` 在有界尝试（2 次，每次沿用已有的 ensure/commit 管线）内重读；成功返回 `ran` 并 `completedReconciles += 1`（每请求恰好一次）；失败才置脏并返回 `ManualReconcileOutcome::Retrying`，且**不**增加计数。
- RPC 的 `status` 直接来自 `ManualReconcileOutcome::as_str()`，CLI 新增 `retrying` 分支（退出码 0）。

**测试。** `manual_reconcile_retries_when_membership_facts_are_unreadable`（永久不可读 → `retrying`、`completedReconciles` 不变、重试标记、事实恢复后的 tick 写入）与 `manual_reconcile_rereads_membership_inside_the_request`（第一次失效、第二次可读 → `ran`、`completedReconciles +1`、精确写入目标 frame、无残留标记）。`cargo test -p spool-daemon --lib` 278 passed；`cargo test -p spool-cli` 18 passed；`cargo test -p spool-domain` 193 passed；`cargo check --workspace` 通过。

**代价与残余。** 手动 reconcile 最坏会多阻塞一次有界快照等待；如果快照持续不可读，请求返回 `retrying` 且不计完成，由 engine loop 在下一趟重试，期间窗口保持原 frame。显示/空间清单读取失败仍只报诊断、不排重试（保持原有行为，避免锁屏/权限丢失等稳定状态下自激）；单窗口事实 `Err` 由既有 `LayoutFactsUnreadable` 覆盖。真机行为未验证。

## Comments

- 2026-11-24：由 RM-RECON-001 run `20261124T150259-88073` 的失败落票；与 [01](01-command-layout-retries-unreadable-facts.md) 同属「不可读事实不得静默跳过」这一类，但读取入口不同（成员读取 vs settled layout）。
- 2026-11-24（探针口径）：第四轮真机 run 显示第一次 Manual Reconcile 已重读并纠正 drift，第二次返回 `retrying`。探针此前只接受 `ran`，把合法的延迟收敛判成失败。探针现接受 `ran`/`retrying`，`retrying` 时有界等待后续 engine loop reconcile 并以 live frame 与目标 frame 一致为准；见 `docs/agents/real-machine-regression.md` RM-RECON-001。改动只在 `crates/spool-platform/src/bin/spool_system_probe/reconcile.rs`，未改产品语义；RM-RECON-001 仍需重跑。
