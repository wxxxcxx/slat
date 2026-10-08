# 显示器矩形类型的统一

Id: 20
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

「显示器矩形」在全仓库有多个语义：`Display::screen_area()`（全帧，含菜单栏带）/ `safe_area()`（菜单栏以下）/ `viewport()`（再去边距与 Dock），02 号票已命名。是否把它们统一成一个显式类型（各自命名）以避免「全帧 / 菜单栏以下」继续被混用？

## 现状

- 02 已给 `Display` 三层命名（`screen_area`/`safe_area`/`viewport`），并把 `DisplaySet.frame`（可用区）与新增 `screen_area` 并列。
- native inspection / bar / overlay 仍各自在 CG 与 NSScreen 两个坐标空间持有矩形。
- D2 的遗漏调用点见 21 号票。

## 处理方向

不预设。评估是否引入一个显式类型/命名把「全帧」与「菜单栏以下」分开（或维持现状 + 文档），并给出代价。

## 边界

- 不改数值语义；不动 02 已结案的命名。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试（若引入类型）：同一屏「全帧」与「菜单栏以下」两矩形按命名各取自唯一来源。

## 处置（2026-10-08，评估结案，无代码变更）

评估：02 号票已给 `Display` 三个矩形各一个权威来源与命名（`screen_area` 全帧 / `safe_area` 菜单栏以下 / `viewport` 再去边距+Dock），调用点按语义选取。跨 CG（`manager.rs`）与 Cocoa（`bar`/`overlay`）两个坐标空间引入一个共享「矩形类型」并不能消除空间差异，反而会把两个空间的矩形混入同一类型、增加误用面。结论：**不引入新类型**，维持 02 的三命名与选取规则（02 已记文档）。结案。
