# 选中 Tab 的单一权威

Id: 05
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

「哪个 Tab 是选中的」同时活在 `FocusedMarker`/coordinator 与 `tabs[0]`（由 `move_to_front` 维护）里，五处读取器给出三种规则。决定唯一权威，并说明 marker 与 `tabs[0]` 分歧时的语义。

## 现状（只读核对，基线 `acc4d72`）

- 权威：`FocusedMarker` / `FocusCoordinator` 快照。
- 派生存列顺序：`src/ecs/triggers.rs:505-511`（确认焦点时 `move_to_front`）、`src/ecs/layout.rs:502-519`；`move_to_front` 注释自认「focused tab is tracked by `FocusedMarker`」。
- 读取规则不一：
  - `src/ecs/layout.rs:460-466` `Column::top` 与 `:480-488` `at_or_last`：无条件 `tabs.first()`。
  - `src/ecs/layout.rs:1582-1585` `is_inactive_tab`：`tabs.first() != entity`。
  - `src/ecs/focus/stacking.rs:241-245` `selected_tab`：`tabs.contains(focus)` 否则 `first`。
  - `src/bar/state.rs:124-130` 与 `src/ecs/state.rs:268-272`：`column.top()`。

## 处理方向

不预设。让选中 Tab 只由 marker/coordinator 决定，`Column::top` 等改为查询焦点；决定「未确认 request」期间 `tabs[0]` 与 marker 的分歧如何表达。

## 边界

- 评估 `move_to_front` 的存在理由（native tab 顺序稳定性）后再决定其去留。
- 不改 native tab 的平台顺序本身。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
鉴别力测试：让 marker 与 `tabs[0]` 故意分歧（不运行 `move_to_front`），断言五处读取器仍给同一答案。

## 复核结论（2026-10-06，第一轮四模型）

第一轮只读复核确认本票成立（[汇总](../peer-review-round1.md)）；Muse 指出措辞应为「1 个 focus 偏置 vs N 个 `tabs[0]`」，GLM 补充 `src/ecs/focus.rs` 的 `project_confirmed_focus` 是一条不跑 `move_to_front` 的 marker 写入路径。读取面经全仓普查为**八族两类**（R1–R8；“五处读取器三种规则”为示例枚举，`is_inactive_tab` 的排除门并入规则一）。

## 裁决与实施（2026-10-07，雕琢流程）

三规划并行 → 选优（Borda：方案 C 胜出，均分 60.5/70）→ 两轮质证修订 → 定案，用户确认终版后实施：

1. **唯一权威 = coordinator 的 confirmed focus**；读端口径统一为「`FocusedMarker ∧ ¬WindowUnavailable`、`single()` 读」（即 `Windows::focused()` 语义）。
2. **`tabs[0]` 降级为每组的「选择记忆」**，唯一写入者是 `project_confirmed_focus`（PostUpdate）；记忆同步门收窄为「confirmed 目标相对上次变化」（`Local<Option<Entity>>`），故未确认 request 等「coordinator 变但 confirmed 未变」的执行**不重写记忆、不 bump `structure_revision`**。
3. **单一 resolver** `tab_representative(tabs, focused) = 焦点∈组 ? 焦点 : first`；`Column::top`/`StackItem::top`/`at_or_last`/`is_inactive_tab`/`all_columns`/`right|left_neighbour` 全部改签名，强制调用点显式交出焦点；删除 `stacking::selected_tab` 与无焦点签名版本。
4. **R4 四个写门系统**（commit、observe/settle external geometry、reconcile）以 `src/ecs/params.rs` 新增最小读者 `ConfirmedFocus` 交出焦点（过滤对与 `FocusedWindows` 逐字相等，由恒等测试锁）。
5. **`move_to_front` 保留**为记忆写入原语（非 native 顺序；全仓零平台 tab 序写读写映射）。
6. 用户可裁默认（已报备）：A9 Bar 选择索引 focused-only、highlight 口径不动（票 06 范围）；A10 Stack 列代表仅首 item 偏置；A2 读端带可用性过滤；A4 未确认 request 不前进选中。

## 验收（2026-10-07）

阶段 6 双评审（A 通过 / B 有条件通过）→ 阶段 7 补三条测试腿 → 双 re-review 通过；加固轮四项（AC-8 副作用面收紧、AC-9(e) 覆盖、AC-3 常驻化、风险 9 定性）→ 双复评通过。
门禁：`cargo fmt --all --check`；`cargo clippy -p spool --all-targets -- -D warnings`；`cargo test -p spool` **1427 通过 / 0 失败 / 2 忽略**；`cargo test --workspace` **1427+24+9+99+5 全绿**。

## 遗留（非阻断）

- 风险 9：`project_confirmed_focus` 的 `&mut LayoutStrip` 与 `commit_window_frame` 的 `&LayoutStrip` 在 PostUpdate **无声明排序边**（实测当前 `project` 早于 `commit`，但非稳定契约）；已加行为锁 `commit_gate_answers_are_invariant_under_the_projection_write`；已知例外：`focused=None`/组外焦点时 gate 答案依赖记忆序（AC-3 帧罕见，下次目标变化自愈）。
- 记忆自愈点=confirmed 目标变化；建组/入条/塌缩本身不补偿（收窄门的已知代价，W6 维持不补偿）；若需「组重建即自愈」另立票。
- AC-3 常驻检查用 `include_str!` 源码断言，对行宽重排脆弱（可接受权衡）。
