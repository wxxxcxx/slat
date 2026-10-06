# 窗口几何真值：写穿缓存与观测投影

Id: 04
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: 03

## Question

`WindowOS.frame` 在底层 setter 上是乐观写入，公开写方法再回读，同时 ECS 另有 `ObservedWindowFrame` 物理观测；命中测试读缓存，overlay/inspection 读观测。决定逻辑消费者应读哪一个，以及底层缓存是否还应对外提供读取。

## 现状（只读核对，基线 `acc4d72`）

- `WindowOS.frame` 字段 `src/manager/windows.rs:377`，访问器 `:1243-1245`；底层 setter 乐观写 `set_ax_position` `:989-991`、`set_ax_size` `:1018`。
- **但公开写方法会回读**：`reposition`/`resize_preserving_origin`/`set_frame` 都经 `observe_geometry_write`（`:1071-1077`）调用 `update_frame`（`:1405-1443`，`:1440` 写回缓存）。漂移窗口在两次轮询之间 / 外部移动，不是缓存永久停在目标。
- `ObservedWindowFrame` `src/ecs.rs:501-508`，由 AX 读回写入。
- 读缓存：`src/ecs/mouse.rs:141,145`（命中测试）、`:398`、`src/ecs/handover.rs:474`、`src/ecs/triggers.rs:2108`、`src/commands.rs:984`。
- 读观测：`src/ecs/systems.rs:1273`、`src/inspection/spool.rs:129`。

## 处理方向

不预设。候选：命中/诊断改读观测投影；或为写穿缓存正名（只作写回执），删除其对外逻辑读取。

## 边界

- 保留写路径的乐观更新（动画与提交需要即时反馈）。
- 不在本票处理 frame 访问器的命名收敛（见 03 号票）。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
鉴别力测试：外部移动窗口后刷新观测，断言命中与诊断随观测更新，而不是停在旧缓存。
