# ActiveDisplayMarker 的单一所有者

Id: 19
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

`ActiveDisplayMarker` 与已结案的 S1（10 号票）同构：多个写入者、两套新鲜度——采样路径、`DisplayChanged` 时**实时**读 `active_display_id()`、以及 reconcile（读不可用时保持现值）。决定唯一所有者与新鲜度口径。

## 现状（第一轮复核 2026-10-06）

- 写入者（复核报告行号）：`systems.rs:184-207`（采样）、`display.rs:100-122`（`DisplayChanged` 实时读 `active_display_id()`）、`native_space.rs:1657-1671`（reconcile，读不可用时保持现值）；清理 `display.rs:75-90`。
- 当前 HEAD grep（2026-10-08，行号请实现前重新核对）：insert `display.rs:119`、`native_space.rs:1741`；remove `display.rs:87`、`native_space.rs:1744`。

## 处理方向

不预设。参照 10 号票的方法：指定唯一所有者 + 明确新鲜度（实时 vs 派生）+ 读不可用保持现值（unknown is not evidence）。

## 边界

- 不改 native capability 与拓扑探测逻辑。
- 不动 `ActiveWorkspaceMarker`（10 已结案）。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：同一显示器在采样/事件/reconcile 三路径下 marker 归属一致；读不可用时保持现值、不产生零 marker 帧。

## 处置（2026-10-08，雕琢流程）

唯一所有者 = `reconcile_native_spaces` 的观测 pass（含 Startup 链）；新鲜度 = epoch 派生 + keep-on-unknown。删除 `gather_displays` 的 spawn-marker（W-A）与 `display_change_handler` 的实时读/insert（W-B），保留后者无条件 `SpaceChanged` nudge（全局 Spaces 下 `active.display_id` 变化的唯一对外驱动）。`native_space.rs` 的写路径逐字不动（票 10 R1/R2/R3 邻近）。组件 doc 改写为契约（持有者 ⊆ Display、至多一、epoch 已知恰一、读不可用保持、唯一写入者、空集边界）。

## 验收（2026-10-08）

reviewer-a 通过：唯一写入者成立且对 HEAD 直接红（AC-1）；启动即有（AC-2）、DisplayChanged ≤1 帧同帧配对（AC-3）、keep-on-unknown（AC-4）、nudge 不丢 + 放宽面（AC-5，变异删 handler→红）、三路径归属一致（AC-6）、存量原文通过（AC-7）逐条验证。门禁：fmt；两套 clippy；`cargo test -p spool` **1502 通过 / 0 失败 / 2 忽略**；`cargo test --workspace` **1502+24+9+99+6 全绿**。

## 遗留（非阻断）

- AC-1 结构锁字符串面偏窄（只匹配三种形态、只扫 3 文件）；后续可放宽为 `insert(ActiveDisplayMarker` 并扩目录。
- AC-3 的「摘 DisplayChanged 出 invalidators → 红」预期不成立（nudge 的 SpaceChanged 本身是 invalidator，双路径冗余）；≤1 帧行为锁仍有效。
- 「active id 已知但实体缺失」的瞬时 0-holder 为 pre-existing，未处理（另立票）。
