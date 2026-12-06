# 01: 死窗口由 WindowServer 批量轮询驱逐，幸存者立即重铺

Status: ready-for-review
Requires: rust-unit

**用户可见结果：** 关掉某个 app 的一个窗口、或直接退出/杀掉 app 后，它残留的窗口在 200 ms 内从布局里消失，其余窗口立刻铺满空出的空间，不再等到某次 AX inventory 读成功才恢复；即使 AX 快照世代一直不发布，也不会出现「空槽 + 死窗口还占着位置」。

**依据：** ADR-0011 修订一（2026-12-06，`docs/adr/0011-session-window-set-polling.md`）。

## 范围（已实现）

1. `crates/spool-daemon/src/engine_host/reconcile/liveness.rs`：`LIVENESS_POLL_INTERVAL = 200ms`、`poll_window_liveness_if_due(now)`、`evict_dead_window`。对 `KnownSpaces::managed_window_ids()` 做一次 `WindowReading::window_server_windows` 批量读（一次 IPC，绕过 AX 世代）；缺失的 id 逐个 `remove_from_space`，然后 `retain_managed_standins()` 并标脏 `DirtyReason::WindowVanished`，一条 `window liveness / count` Notice 诊断。整批读失败时一个窗口都不驱逐。
2. `crates/spool-daemon/src/engine_host/reconcile/tick.rs`：在 `expire_tween_exemptions(now)` 之后、`take_for_tick()` 之前调用该轮询，因此驱逐不等快照门禁；快照门禁连续延后时第 1 次与每第 60 次各报一条 `engine loop reconcile / gate` Notice，成功进 pass 时计数清零。
3. 标脏的 `WindowVanished` 映射 `PassOrigin::WindowGone`，幸存者按常规 `Animated` 重铺，无需新增布局路径。
4. 测试替身补齐批量读：`TestDesktop` 以 `world.windows` 为存活集、减去新增 `world.window_server_dead`，`cg_inventory_readable == false` 时报 `Err`；`ScriptedDesktop` 同理，并新增 `window_server_liveness_readable`（默认 `false`，模型「整批读不可用」），使既有 scripted 测试行为逐字节不变。
5. 确定性测试：`crates/spool-daemon/src/engine_host/tests/liveness.rs` 7 项（cadence 两条：`on_tick` 与直接注入 `now` 的边界；快照 pending 时驱逐并留下 `WindowVanished` mark、恢复后幸存者走 `WindowGone`/`Animated` 重铺、读失败不驱逐、非可见 Space 的死窗同样驱逐、驱逐清掉替身与待发尺寸段）。`spool-testkit` 另有一条 `ScriptedDesktop` 批量读用例。实测 `cargo test -p spool-daemon -p spool-testkit` 736 + 3 全绿、`cargo test -p spool-domain` 450 全绿、`./scripts/check` exit 0。

## 验收标准

- 未到 200 ms 的 tick 不重复读 WindowServer；到期的 tick 驱逐被省略的窗口。
- `snapshot_pending = true` 时窗口仍被驱逐，且 `take_for_tick()` 拿到含 `WindowVanished` 的 mark。
- 快照恢复后只写幸存者、`places.len() == 1`、写为 `Animated`（`WindowGone` 起源）。
- 整批读失败（`cg_inventory_readable = false`）不驱逐、不发 `window liveness` 诊断。
- 非可见 Space 中的死窗同样驱逐，可见 Space 的成员不动。
- 驱逐后死窗的 stand-in 被 dismiss，`pending_animated_size_stages` 为空。
- `cargo test -p spool-domain -p spool-daemon` 与 `cargo test -p spool-testkit` 全绿；`./scripts/check` exit 0；未改 `test-ledger.toml`、未改 `WindowReading::live_windows`、未改 `sync_windows` / `ensure_window_snapshot`。

## 真机验收清单（`待人工验收`，本票不执行真机）

- [ ] `待人工验收`：关掉某个 app 的一个窗口后，其余窗口在 200 ms 内铺满空出的空间，不出现空槽，也不需要切换 Space 或手动对账。
- [ ] `待人工验收`：直接杀掉一个 app 后，它留下的全部窗口在 200 ms 内从布局中清除，幸存窗口铺满。
- [ ] `待人工验收`：CoreGraphics 批量读失败期间（如屏幕录制权限被撤销或 WindowServer 繁忙）不误驱逐任何窗口，恢复后布局与真实窗口一致。
