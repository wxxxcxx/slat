# confirmed 与 requested 焦点的统一口径

Id: 06
Type: task
Label: wayfinder:task
Status: resolved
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

## 裁决与实施（2026-10-07，轻量版雕琢流程）

planner-qwen 出 spec → implementer 实现 → reviewer-a 审查（通过）。范围按复核收窄：**只改 `column_width` 的隐式目标列口径**。

- `src/commands/column_width.rs::execute` 新增 `focus: Res<FocusCoordinator>`；隐式目标列（唯一入口 `Balance{reference_column: None}`）改用 `super::command_entity`（＝`Admission::focused_target_in`，requested-or-confirmed + 可用/可见门），与 `layout_edit` 的隐式 Equalize、`resolve_default`、layer 判定同口径。
- `representative(focused)`（reveal 的列代表/选中 Tab）**保持 confirmed**（05 号票权威：未确认 request 不前进选中）。
- 显式 ordinal 与 targeted 臂不动；拒绝字符串保持 `no_focused_window`（无 wire 变更）。
- `docs/ARCHITECTURE.md`「One read path for the focused window」增口径表：命令目标（requested-or-confirmed）、代表/选中（confirmed-only）、per-Space 演示（`requested_in_space ∨ confirmed`）、必须 confirmed 的操作清单。

## 验收（2026-10-07）

reviewer-a 只读复核 **通过**：AC-1…AC-10 逐条；两次突变实验实证鉴别力（隐式列换回 `focused` → 恰 AC-1/2/3/5/6 失败；`representative(focused)` 误改为 `representative(target)` → 恰 AC-3 失败，双向）；门禁全绿。**修正一处文档准确性**（`ARCHITECTURE.md` 口径句原称 `focused_target_in`「可见且 layout 可写」，实为「可用且可见」——`layout_is_writable` 是独立谓词，已改）。
门禁：`cargo fmt --all --check`；`cargo clippy -p spool --all-targets -- -D warnings`（及 `--workspace`）；`cargo test -p spool` **1435 通过 / 0 失败 / 2 忽略**；`cargo test --workspace` **1435+24+9+99+5 全绿**。

## 遗留（非阻断）

- 口径不变量 AC-10 的精确表述应为「`execute` 内 `windows.focused()` 恰一次且只喂 `representative`」（文件内另有测试夹具一处）。
- `src/bar/state.rs:107-108` 的既有注释在口径表落地后易被误读为与命令目标读取同口径——属 bar 文件（本票非目标 4），留后续票顺手澄清。
- 行为变更（有意）：不可见/他 Space 的在途请求目标会使本 Space 隐式 `Balance` **拒绝**而非重定向旧确认窗口（与 Equalize/TargetedWindow 既有教义一致，`src/tests/native_focus.rs:626` 有邻接锁）。
