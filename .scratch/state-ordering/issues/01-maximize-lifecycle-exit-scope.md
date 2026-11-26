# 01: 显示器变化触发的 Maximize 生命周期退出只作用于触发时刻存在的状态

Status: resolved
Blocked by: none
Requires: none

**用户可见结果：** 一次显示器拓扑变化不会再在几分钟后把用户刚按下的 Maximize 静默取消；某个
Space 的退出失败时，它会被重试，而不是被另一个 Space 的成功掩盖。

**依据：** [ADR-0032](../../../docs/adr/0032-newer-facts-win-and-operations-are-not-rolled-back.md)
约束 2、3；审计 V1（`../../../.scratch/state-ordering/audit.md#v1严重迟到的生命周期退出取消用户后来进入的-maximize`）
与 V5。当前 `maximize_exits.displays_changed` 是一个没有作用域、没有失败记录的布尔意图：
`crates/spool-daemon/src/engine_host/reconcile.rs:75` 置位，
`crates/spool-daemon/src/engine_host/reconcile.rs:326` 只在整体成功时清位，
`crates/spool-daemon/src/engine_host.rs:979` 在没有任何 Maximize 时返回 false。

## 要做的

1. 把 `MaximizeExitTriggers` 从 `{ displays_changed: bool }` 改成"触发时刻待退出的 Space 集合
   + 逐 Space 失败记录"。`DisplaysChanged` 时对 `engine.maximizing_spaces()` 取快照；集合为空
   就视为这次拓扑变化没有生命周期工作要做，不保留任何意图。
2. `finish_maximize_lifecycle_exits` 只处理集合里的 Space；每个 Space 成功才移出集合，失败保留并
   报诊断。集合清空后不再产生任何退出。
3. 用户在执行 `DisplaysChanged` **之后**新进入的 Maximize 永远不在集合里，因此不会被退出。
4. `exit_maximize_in_all_spaces` 的返回值改为"这次处理了哪些、还剩哪些"，不要用 `|=` 聚合真假。
   其它调用点（`execute` 的 Toggle、Manual Reconcile）语义保持不变：它们要退出的是"当前所有"。

## 验收

- [x] `DisplaysChanged` 时没有 Maximize → 之后用户按 Maximize，跨过至少两个带 dirty mark 的 tick
      （包含一次 `ApplicationActivated`）后 `engine.maximize_target()` 仍在。
- [x] `DisplaysChanged` 时 Space 7 正在 Maximize → 第一趟退出它；之后的 tick 不再触碰新进入的
      Maximize。
- [x] 两个 Space 同时 Maximize，其中一次 `displays()` 读失败：成功的那个退出，失败的那个保留待办
      并在下一次可读时退出；两次都退出后意图清空。
- [x] 现有的 `display_change_exit_retries_after_the_display_inventory_becomes_readable`
      仍然通过。
- [x] `cargo test -p spool-daemon` 与 `cargo test -p spool-domain` 通过。

## 测试范围

- `crates/spool-daemon/src/engine_host/tests.rs`：新增"变化时无 Maximize"、"部分失败"两条用例；
  修改现有三条 display-change 用例的意图断言（从看私有 bool 改为看公开行为）。
- `crates/spool-domain`：不需要改；`maximizing_spaces()` 已提供所需投影。
- 测试必须断言**时序**（先变化、再进入、再 tick），只断言两个终态不算覆盖。

## 真机项（待人工验收）

- [ ] `RM-DISPLAY-002`（物理拔插显示器后 Maximize 生命周期与恢复）— 待人工验收
- [ ] `RM-SPACE-001`（真实 Space 切换与恢复）— 待人工验收

## Answer

`MaximizeExitTriggers` 不再是单个布尔意图：`pending_spaces` 在 `DisplaysChanged` 时对
`engine.maximizing_spaces()` 取快照，`reported_failures` 记录已诊断过的 Space。

- `exit_maximize_in_space` 返回 `MaximizeExitAttempt`（`Exited` / `NothingToExit` /
  `Deferred(reason)`），区分"已处理"、"本来就没有 Maximize"与"显示事实读不到"。
- `exit_maximize_in_all_spaces` / 新增的 `exit_maximize_in_spaces` 返回逐 Space 的结果表，
  不再用 `|=` 聚合；Toggle 与 Stage Manager 仍按"当前所有"语义调用。
- `finish_maximize_lifecycle_exits` 只处理快照集合：成功的 Space 移出，`Deferred` 的 Space 保留
  待办并报一次 `maximize lifecycle exit deferred` 诊断（同一 Space 每次 episode 只报一次）。
  集合为空时不再保留任何意图，因此用户之后进入的 Maximize 不会被退出。
- 重试入口沿用仓库既有策略（`sync_visible_spaces_with_snapshot` 的注释）：显示清单读失败不在
  reconcile 内部自旋重试，由下一次带 dirty mark 的 tick / 显示与 Space 事件推进；待办集合保证
  失败不会被另一个 Space 的成功清掉。

测试（`crates/spool-daemon/src/engine_host/tests.rs`）：

- 新增 `display_change_without_a_maximize_does_not_cancel_one_entered_later`：先变化、再进入、
  再跨两个带 dirty mark 的 tick（含 `ApplicationActivated`）。
- 新增 `display_change_exit_does_not_touch_a_maximize_entered_after_it`：变化时存在的 Maximize
  被第一趟退出，之后同一 Space 新进入的 Maximize 不再被触碰。
- 新增 `display_change_exit_keeps_a_space_whose_display_read_failed`：两个 Space 同时 Maximize，
  一次 `displays()` 读失败；成功者退出、失败者保留并诊断，下一次可读时退出，之后意图为空。
- 测试夹具新增 `fail_displays_for_reads`（`Cell<usize>`），用一次性读失败模拟部分失败；
  现有三条 display-change 用例本来就只断言公开行为（`maximize_target` / `maximize_for_space`），
  无需改断言。

结果：`cargo test -p spool-daemon` 358 passed，`cargo test -p spool-domain` 226 passed；
`cargo fmt --all` 已运行。真机项未执行，保持 `待人工验收`。

残留（本票范围外、记录供后续裁决）：意图按 Space 而非 Maximize 实例限定。若某个 Space 的退出
因 `displays()` 读失败而保留待办，用户在该 Space 显式退出并重新 Maximize，下一次可读的 tick 仍会
退出这个新状态。按 Space 记录是票面指定的机制（"失败的 Space 保留待办并在下一次可读时退出"），
要区分实例需要 domain 侧给 Maximize 增加代次。
