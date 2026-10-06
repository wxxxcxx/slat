# 几何过期判定的字段集与有效几何对齐

Id: 09
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

`update_geometry` 只比较 `bounds` 与 `menubar_height` 两个原始字段，而有效几何 `menubar_height()` 还取决于 `menubar_height_override` 与 `notch_height`。当有效高度经 override/notch 变化而原始字段未变时，会被判为「未过期」，准入可能基于与布局不同的视口。

## 现状（只读核对，基线 `acc4d72`）

- `src/manager/display.rs:116-122` `update_geometry`：只比 `bounds`、`menubar_height`。
- `src/manager/display.rs:144-148` `menubar_height()`：`override.unwrap_or(menubar).max(notch)`。
- 判定消费方：`src/commands/admission.rs:732-733`、`:827-828`（`DisplayGeometryStale`）。

## 处理方向

不预设。让过期判定基于有效几何（含 override/notch），或把这些字段纳入比较。

## 边界

- 不改 override 与 notch 的语义。

## 复核结论（2026-10-06，四模型）→ 建议降级/结案

GLM 证伪了本票的因果链：`admission.rs:745-746` 的 `checked_actual_display_bounds` 与布局的 `actual_display_bounds` 读**同一个 ECS Display 的同一 `menubar_height()`**；`admission.rs:732` 的 `update_geometry` 只用于检测 **native** 漂移，而 override/notch 是本地 ECS 状态，本就不该参与 native 比较。残留仅为「notch 单独变化不触发 staleness」窄缝（通常伴随 `DisplayResized`）。待用户裁决：结案，还是保留窄票。详见[第一轮汇总](../peer-review-round1.md)。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
鉴别力测试：override 或 notch 变化时，admission 判为 `DisplayGeometryStale`。
