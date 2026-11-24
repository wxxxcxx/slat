# 01: 显示器变化触发的 Maximize 生命周期退出只作用于触发时刻存在的状态

Status: ready-for-agent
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

- [ ] `DisplaysChanged` 时没有 Maximize → 之后用户按 Maximize，跨过至少两个带 dirty mark 的 tick
      （包含一次 `ApplicationActivated`）后 `engine.maximize_target()` 仍在。
- [ ] `DisplaysChanged` 时 Space 7 正在 Maximize → 第一趟退出它；之后的 tick 不再触碰新进入的
      Maximize。
- [ ] 两个 Space 同时 Maximize，其中一次 `displays()` 读失败：成功的那个退出，失败的那个保留待办
      并在下一次可读时退出；两次都退出后意图清空。
- [ ] 现有的 `display_change_exit_retries_after_the_display_inventory_becomes_readable`
      仍然通过。
- [ ] `cargo test -p spool-daemon` 与 `cargo test -p spool-domain` 通过。

## 测试范围

- `crates/spool-daemon/src/engine_host/tests.rs`：新增"变化时无 Maximize"、"部分失败"两条用例；
  修改现有三条 display-change 用例的意图断言（从看私有 bool 改为看公开行为）。
- `crates/spool-domain`：不需要改；`maximizing_spaces()` 已提供所需投影。
- 测试必须断言**时序**（先变化、再进入、再 tick），只断言两个终态不算覆盖。

## 真机项（待人工验收）

- [ ] `RM-DISPLAY-002`（物理拔插显示器后 Maximize 生命周期与恢复）— 待人工验收
- [ ] `RM-SPACE-001`（真实 Space 切换与恢复）— 待人工验收
