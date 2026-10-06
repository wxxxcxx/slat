# Windows 的四个 frame 访问器收敛

Id: 03
Type: task
Label: wayfinder:task
Status: resolved
Assignee: codex
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

`Windows` 提供四个都回答「这个窗口的 frame 是什么」的访问器，其中 `moving_frame` 与 `requested_frame` 只差 `DesiredWindowFrame` 的优先级。决定按语义如何命名收敛、删除哪条兜底链，并给每个现有调用点指定唯一入口。

## 现状（只读核对，基线 `acc4d72`）

`src/ecs/params.rs`：
- `observed_frame` `:481-484`——只读物理观测。
- `frame` `:487-497`——`observed → presented → Position+Bounds` 兜底链，注释自称「非物理事实」。
- `moving_frame` `:499-511`——优先 `DesiredWindowFrame`，否则 `Position+Bounds`，再叠加 `RepositionMarker`/`ResizeMarker`。
- `requested_frame` `:514-520`——`Position+Bounds` + marker，忽略 `Desired`。

调用点分散：`focus.rs:838`、`scroll.rs:82`、`tiled_visibility.rs:61`、`commands/targeted.rs:127` 用 `moving`；`commands/transfer.rs:58`、`commands/targeted.rs:98` 用 `requested`；`commands.rs:318` 等用 `frame`。

## 聚焦复核（2026-10-06，7 模型）

Nemotron 3 Ultra / Muse Spark 1.3 / Big Pickle / Space Bunny / MiMo-V2.6-Flash / Ling 3.1 Flash / Fledge Alpha **七个会话全部返回、全部确认**本票（无证伪）。相对 round-1 的补充：

1. **`moving` 与 `requested` 的差不止一处**：除 base（`Desired` vs `Position+Bounds`）外，`moving_frame` 还有一道 `checked_frame_size(base)?`（`params.rs:506`）——退化 `Desired` 时 `moving → None` 而 `requested → Some`；无 `ResizeMarker` 时 size 来源也不同。（三份独立指出。）
2. **`frame` 的第三级兜底未经 checked**：`IRect::from_corners`（`params.rs:495`）会把负 size 归一化成正矩形，与 moving/requested 的 `None` 语义不同（Big Pickle）。
3. **`moving_frame` 没有 doc comment**（MiMo）：故 round-1「四者各有文档化语义」对 `moving` 不成立；`requested_frame` 的 doc 也没写「忽略 `Desired`」。
4. **调用点规模**：生产 **15 处**（observed 2、frame 6、moving 5、requested 2）+ 测试 7 处；票内「现状」只列了 7 处。漏列：`tiled_visibility.rs:182`、`triggers.rs:888`、`commands.rs:334/340/463/950`、`state.rs:316`、`stacking.rs:133`。
5. **同函数混用**：`commands/targeted.rs` 的 `execute` 里 `Move` 用 `requested_frame`（`:98`）、`Snap` 用 `moving_frame`（`:127`），无注释解释两者为何不同基准。
6. **数据会漂移**（Space Bunny / MiMo / Big Pickle）：动画期 `Desired ≠ observed ≠ Position+Bounds`；观测撤回后（`reconcile.rs:1913`）`observed = None` 而 `frame` 降级；`native_space` 读回采纳只写 `Position/Bounds` 不写 `Desired`。故 W1 原判「真重复」过强，round-1 改判「语义命名收敛」成立。

**收口方向的分歧（待用户裁决）**：
- Big Pickle 主张 `moving`/`requested` 的**合并推迟**到 geometry-projection 的 pending-geometry 票消除「布局意图双编码」之后（`apply_frame_changes` 写 `Position`/`Desired` 但不写 `Bounds`），否则只是把漂移藏进一个函数；`frame` 应保留但显式命名（`current`/`best`），因 6 个调用点确实要「能拿到的最好值」。
- Muse / Space Bunny / Ling / MiMo 主张删 `frame` 兜底链、合并 `moving`/`requested` 为带 base 参数的单一入口；Space Bunny 强调删链是**行为变更**（AX 不可用的窗口会退出导航候选），需先裁决。

## 处理方向

不预设。按语义（physical / target / request）命名，删掉隐式兜底链，产出「每个旧调用点 → 新入口」的对照表。

## 边界

- 不重开 ADR 0001 的三投影。
- 不把既有语义差异（动画采样 vs 布局意图）抹平，只让名字与读取点一致。

## 复核结论（2026-10-06，四模型）

四份复核均确认四个访问器存在且语义重叠。GLM 指出定性应从「真重复」改为「**语义命名收敛**」：四者各有文档化语义（物理/兜底/运动/请求），风险在调用方误选，而非数据可漂移；`moving_frame` 与 `requested_frame` 仅差 `Desired` 优先级仍属重复。详见[第一轮汇总](../peer-review-round1.md)。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
为收敛后的每个访问器加测试；鉴别力：改掉旧兜底链时，断言消费方不再跟着变。

## 调用点对照表（定稿）

| 旧入口 | 新入口 | 调用点 |
| --- | --- | --- |
| `moving_frame` | `target_frame` | `focus.rs`、`scroll.rs`（×2）、`tiled_visibility.rs`（×2）、`tests/window_frame_architecture.rs` |
| `moving_frame`（Snap 分支） | `input_frame` | `commands/targeted.rs`（与 Move 统一） |
| `requested_frame` | `input_frame` | `commands/transfer.rs`、`commands/targeted.rs`（Move）、`tests/command_dispatch.rs` |
| `Windows::frame` | `observed_frame` | `commands.rs`（×6）、`ecs/triggers.rs`、`tests/navigation.rs` |
| 既有 `observed_frame` | 不变 | `ecs/state.rs`、`ecs/focus/stacking.rs` |
| `WindowOS::frame()` | 不变（属 04 号票） | `mouse.rs`、`handover.rs`、`triggers.rs`、`commands.rs:984` |

## Resolution

- 删除 `Windows::frame`（`observed → presented → Position+Bounds` 兜底链）。6 个生产调用点改读 `observed_frame`；行为变更为「AX 观测缺失的窗口退出导航候选 / 浮动弹出」，经用户裁决接受。
- `moving_frame` / `requested_frame` 合并为私有 `frame_with(entity, prefer_target)`，对外为 `target_frame`（优先 `DesiredWindowFrame`）与 `input_frame`（仅 `Position`+`Bounds`）；逐行核对与原实现等价（含 `checked_frame_size` 门）。
- `commands/targeted.rs` 的 `Snap` 与 `Move` 统一以 `input_frame` 为基。
- 新增回归：`tests/window_frame_architecture.rs` 的 `target_frame_prefers_the_derived_target_while_input_frame_reads_authored_inputs`、`observed_frame_is_none_when_the_physical_read_is_absent`。
- 文档同步：`ARCHITECTURE.md` 的 `Windows::moving_frame` → `Windows::target_frame`；`systems.rs` 注释同步。

## 验收

GLM-5.3-Flash 只读复核 **PASS**：确认合并与原实现逐行等价、13 处生产调用点无漏改 / 错基、无残留旧名；独立复跑门禁全绿（`spool` 1403 通过 / 0 失败 / 2 忽略，`local_ipc` 24、`lua` 9、`shared_types` 99、`inspection` 5）。
