# 几何过期判定的字段集与有效几何对齐

Id: 09
Type: task
Label: wayfinder:task
Status: resolved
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

## 复核结论与结案（2026-10-06 复核，2026-10-09 结案）

因果链已被证伪：`admission.rs` 的视口判定与布局系统读取的是**同一个 ECS Display 的同一 `menubar_height()`**；`admission.rs` 的 `update_geometry` 仅用于检测 **native** 硬件/系统层漂移，而 override/notch 是本地 ECS 状态，本就不应参与 native 几何漂移比较。

用户 2026-10-09 裁决证伪结案，不保留窄票，本票关闭。
