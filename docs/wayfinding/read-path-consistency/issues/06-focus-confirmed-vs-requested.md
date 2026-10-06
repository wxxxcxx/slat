# confirmed 与 requested 焦点的统一口径

Id: 06
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

`Windows::focused()` 只读已确认焦点，coordinator 另有 request-first 视图；命令层混用两者，导致「均衡列宽」与其它布局编辑在焦点切换在途时作用于不同窗口。决定命令层的统一口径。

## 现状（只读核对，基线 `acc4d72`）

- `src/ecs/params.rs:449-451` `focused()`：confirmed，且排除 `WindowUnavailable`；注释要求「读焦点只走这里」。
- coordinator 暴露 `requested_entity()` / `requested_in_space()`（`src/ecs/focus.rs:206-222`），多系统直接用（`src/ecs/focus/stacking.rs:223`、`src/ecs/systems.rs:1378-1389`、`src/ecs/reconcile.rs:1249`、`src/commands/transfer.rs:108`）。
- 命令层不一致：`src/commands/column_width.rs:124-131` 只用 confirmed；`src/commands/layout_edit.rs:58-64`、`src/commands/admission.rs:200-201,624-632` 用 requested-or-confirmed。

## 处理方向

不预设。候选：命令层统一为 requested-or-confirmed；或明确列出必须 confirmed 的操作并记录理由。

## 边界

- 不删 coordinator 的 request-first 语义（bar/overlay 需要，见 `src/bar/state.rs:100-106`）。
- 不改 `Without<WindowUnavailable>` 对 `focused()` 的过滤。

## 复核结论（2026-10-06，四模型）

Muse/GLM：confirmed 与 requested 的混用**多为有意**（`ARCHITECTURE` 明示 pending 拥有命令），真正偏离只有 `column_width.rs:124-131`。GLM 修正引用：`transfer.rs:108` 实为 `confirmed_entity()`；`admission.rs:200-201` 行号已漂移。范围收窄为「`column_width` 纳入 requested-or-confirmed」+ 明确各操作口径。详见[第一轮汇总](../peer-review-round1.md)。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
定向测试：在途焦点切换下，均衡列宽与其它布局编辑作用于同一列。
