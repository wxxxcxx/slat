# D2 遗漏的坐标系混用调用点

Id: 21
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

D2（02 号票）修了大部分把 `Display::bounds()`（含菜单栏偏移）当原始 CG 矩形用于命中/求交的调用点，但复核发现三处遗漏：`focus.rs`（warp 鼠标，复核约 :838-843）、`exit_restore.rs`（启动帧匹配，约 :226-231）、`ecs/state.rs`（对外 display frame 直接用 `bounds()`，约 :207）。

## 现状

- 02 已把 `Display` 三层命名；几何命中/求交应用 `screen_area`，布局用 `safe_area`/`viewport`。
- 上述三处（行号请实现前重新核对）仍可能把带菜单栏偏移的矩形与原始坐标混用。

## 处理方向

不预设。逐点核对每处应读哪个矩形层，改用显式命名；保持数值语义与 02 一致。

## 边界

- 不改数值语义（02 已定三层）；不改 warp / 启动帧匹配的行为意图。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：命中/求交用全帧 `screen_area`；启动帧匹配与对外 display frame 用正确矩形层。

## 处置（2026-10-08，核实已由 02 修复，结案，无代码变更）

核实当前 HEAD：`focus.rs:869` 的 warp 求交用 `Display::screen_area`；`exit_restore.rs:228` 用 `screen_area`；`state.rs:197` 的对外 display frame 用 `screen_area`（`safe_area` 另列）。三处遗漏调用点均已由 02 号票改判为正确矩形层。结案。
