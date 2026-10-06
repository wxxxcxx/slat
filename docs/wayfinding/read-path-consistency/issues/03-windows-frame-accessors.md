# Windows 的四个 frame 访问器收敛

Id: 03
Type: task
Label: wayfinder:task
Status: open
Assignee: none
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
