# 窗口几何真值：写穿缓存与观测投影

Id: 04
Type: task
Label: wayfinder:task
Status: resolved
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

## 聚焦复核（2026-10-06）

计划 7 模型独立复核；**仅 2 份返回完整结论**（Nemotron 3 Ultra、Fledge Alpha），其余 5 个（Muse、Big Pickle、Space Bunny、MiMo、Ling）撞到免费额度限额（`Free usage exceeded`），中途停摆、未返回。

两份均**确认本票**（无证伪），并给出一致修正：

1. **公开写方法会回读**：`observe_geometry_write`（`windows.rs:1071-1077`）无条件调用 `update_frame`（`:1405-1443`，`:1440` 写回缓存）——**写失败也回读**。故「缓存永久停在目标」不成立；缓存与观测的分歧窗口是：动画期、两次轮询 / 外部移动之间、写失败但窗口已移动。与 round-1 对 `W2` 的收窄一致。
2. **票中调用点不完整**：两份独立漏列同一批——`triggers.rs:1494`（准入 `facts.covers`）、`triggers.rs:2108`（列宽初值）、`commands.rs:990-993`（诊断打印），以及多处测试。`mouse.rs`、`handover.rs:474` 两份一致。
3. **一致方向**：逻辑消费者改读观测，写穿缓存只留写路径内部（保留乐观写与写后回读）。

**分歧（待裁决）**：

- `triggers.rs:2108` 列宽初值基准：观测（Fledge）vs 布局意图 `target_frame`（Nemotron）。
- `mouse.rs:398` 交互缩放起始帧回退：观测（Fledge）vs `target_frame` 或观测（Nemotron）。
- `handover.rs:474`：保持缓存可接受（Fledge：播种前已 `update_frame`，此刻缓存≈观测）vs 改观测（Nemotron）。
- 收敛手段：把 `Window::frame()` 收窄到写路径专用，还是保留 trait 方法仅禁止逻辑读取。

## 处理方向

不预设。候选：命中/诊断改读观测投影；或为写穿缓存正名（只作写回执），删除其对外逻辑读取。

## 裁决（2026-10-06，用户）

以现有 2 份复核继续（不等其余 5 个）。方向与逐点基准：

1. **总体**：逻辑消费者改读观测投影；写穿缓存收窄为写路径内部（保留乐观写与写后回读），删除其对外逻辑读取。
2. `triggers.rs:2108` 列宽初值：读**布局意图 `target_frame`**。
3. `mouse.rs:398` 交互缩放起始帧回退：读**观测 `ObservedWindowFrame`**。
4. `handover.rs:474` 候选帧：**保持缓存并加注释**（播种前已 `update_frame`，此刻缓存≈观测）。
5. 其余逻辑读取点（`mouse.rs:141/145` 命中、`triggers.rs:1494` 准入、`commands.rs:990-993` 诊断）一律改读观测。

## 实施（2026-10-06）

1. **收敛手段**：`WindowApi::frame()` 重命名为 `cached_frame()`（trait、`WindowOS`、`MockWindowApi`、全部调用点与测试同步），并在 trait 上文档化「写穿缓存，非逻辑真值」。
2. **ECS 逻辑读取改观测 / 意图**：
   - 命中判定抽成 `ecs/mouse.rs::pointer_unambiguously_inside`，读 `Windows::observed_frame`。
   - `mouse.rs` 交互缩放起始帧读 `ObservedWindowFrame`（`MouseResizeWindows` 查询加 `Option<&ObservedWindowFrame>`）。
   - `triggers.rs` 列宽初值读 `Windows::target_frame`（布局意图）。
   - `commands.rs` 诊断打印读 `ObservedWindowFrame`（查询加字段，用 `PrintStateWindows` 别名；无观测显示 `no-frame`）。
3. **保留原生句柄缓存读取**（非 ECS 逻辑读取）：`handover.rs:474` 与 `triggers.rs:1494`，均加注释说明。
4. **鉴别性回归**：`interaction.rs::hit_test_reads_the_observed_projection_not_the_cache`——观测含指针而缓存不含，断言 `pointer_unambiguously_inside` 为真；把该 helper 改回读缓存则测试失败（已实测）。

## Latent（不在本票修）

`triggers.rs:1494` 的 `facts.covers(window.cached_frame())` 对**新候选**读到的仍是 `IRect::default()`：`WindowOS` 构造（`from_element`/`new_with_config`/`admit`）从不读几何，`frame` 保持默认；`covers` 是 overlap 判定，对零矩形恒为 `false`，故该子句对新候选实际 fail-open（真正起作用的是 `presents`/`lists`）。这是既有行为，属另一问题，已在此记录，不在 04 修。（唯一例外：某显示器 `min.x<0` 且 `min.y<0` 时零矩形会被判为 overlap，此时退化为仅看 `presents`/`minimized`；不影响本结论。）

## 边界

- 保留写路径的乐观更新（动画与提交需要即时反馈）。
- 不在本票处理 frame 访问器的命名收敛（见 03 号票）。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
鉴别力测试：外部移动窗口后刷新观测，断言命中与诊断随观测更新，而不是停在旧缓存。

## 验收

GLM-5.3-Flash 只读复核 **PASS**：重命名完整（`src/` 内无遗留逻辑 `WindowOS::frame()`，其余 `.frame()` 均为 NSScreen/NSWindow/NSView）；四个消费者各按裁决读观测 / `target_frame`；两处原生句柄缓存读取经确认且注释到位；latent 独立复现；回归测试鉴别力成立（helper 改读缓存则失败）。独立复跑门禁全绿（`spool` 1404 通过 / 0 失败 / 2 忽略，`local_ipc` 24、`lua` 9、`shared_types` 99、`inspection` 5）。
