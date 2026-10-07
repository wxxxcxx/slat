# ActiveWorkspaceMarker 的单一所有者

Id: 10
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

`ActiveWorkspaceMarker` 有五个写入者，其中两处仅凭「该 strip 含有焦点窗口」就打标记，不要求它是当前可见 Space；另一套权威是 `NativeTopology` 派生的可见性。消费者混用两者。决定这个 singleton 的唯一所有者。

## 现状（只读核对，基线 `acc4d72`）

- 写入者：`src/ecs.rs:873`、`src/ecs/triggers.rs:527`、`src/ecs/focus.rs:919`、`src/ecs/native_space.rs:1603`、`src/ecs/workspace.rs:1004`。
- 清理观察者保证至多一个：`src/ecs/workspace.rs:1156-1172`。
- topology 派生读取：`src/ecs/topology.rs:257-267`、`src/ecs/state.rs:78-84`。
- 消费方混用：`src/ecs/state.rs:460-461` 同处产出 `focused`（marker）与 `visible`（topology）。

## 处理方向

不预设。候选：指定唯一所有者（建议 `native_space` reconciler），其余改为请求/派生；或把 marker 降为纯派生视图。需先查清 focus 触发「跨 Space 激活」为何要写 marker。

## 边界

- 保留 focus 触发跨 Space 激活的既有行为（查清后再决定迁移方式）。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：焦点落在非顶层可见 strip 时，marker 与 topology 要么一致，要么分歧被显式表达。

## 裁决与实施（2026-10-08，雕琢流程）

三规划并行 → 选优（Borda：方案 B 胜出，均分 66.5）→ 两轮质证（H-1 separate Spaces 关投影自毁等）+ 主审收敛；用户确认终版。方案：

- **S1 裁决**：`ActiveWorkspaceMarker` 的唯一所有者 = `native_space::reconcile_native_spaces` 的投影；语义钉死为「活动显示器的可见 Space」；**焦点不再写 marker**（删 W2 `triggers.rs`、W3 `focus.rs`、W5 `workspace.rs`；`active_state_reconciled` 谓词未动）。
- **R1/R2/R3**（`native_space.rs`）：marker 与处理顺序无关的每 epoch 裁决（`marker_expected==None` 不写、保留上次已知）；ChildOf 由活动显示器聚合；spawn 单主张（separate Spaces 关时不再重复 strip / 摘除 marker）。
- **焦点→1 帧重采**：新增 `ActiveDisplayRecheck` + `NativeTopology::resample_active_display`（只重读活动显示器 id），在 `refresh_topology` 心跳早退前消费；跨显示器点击 1 帧内跟随（不再 0 帧猜测）。
- **票 15 并入**：`active.focused_*` 保持「活动 Space 内焦点」作用域语义；改「扫描布尔反推」为「取 `focused_entity` + 行集合成员测试」；焦点在别的 Space 时为 `None`（`spaces[].windows[].focused` 仍标记）。
- 文档：QUERY_AND_SUBSCRIBE_FORMAT（含不变量 `space.focused ⟹ space.visible`）、ARCHITECTURE.md:731、CONTEXT.md 新术语 Active Space。

## 验收（2026-10-08）

阶段 6 双评审（A 通过 / B 有条件通过）→ 阶段 7 修 H-1（AC-2 fixture 心跳对齐致鉴别力失效，priming 20→33 帧）+ M-1/M-2 补断言 → re-review 通过。变异证伪（删 recheck→AC-2 红；去 R1 order-independent→AC-3/AC-8 红）。门禁：fmt；两套 clippy；`cargo test -p spool` **1472 通过 / 0 失败 / 2 忽略**；`cargo test --workspace` **1472+24+9+99+6 全绿**。

## 遗留（非阻断）

- `ActiveDisplayMarker` 的两 insert 写者（display.rs:119 / native_space.rs:1672）未收口——复核 A 项，另立票。
- AC-6(c) 的「旧 W2→红」鉴别声明不成立（W2 越权写同 epoch 被 R1 摘回、15 帧窗口收敛）；鉴别力由 AC-1/AC-5/AC-8 承担。
- cleanup warn 谓词与 R1 的 `marker_expected` 推导略异（仅日志保真度）；`resample` 不重试同 display 上次的 Err（等心跳自愈）。
- 真机激活时延（AC-2 判据 >2 帧 / 体感 >0.5s）未测；超阈按 spec §2.6 升级 PredictedActivation。
- `platform::notify` 一次 SIGABRT flake（与本次 diff 无关，基线亦偶发），留观察。
