# 菜单栏高度单一来源

Id: 08
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

菜单栏（含 notch）高度有两套来源与两套组合规则：ECS 用私有 API + safe area 且不裁剪，Bar 用 `frame − visibleFrame` + 状态栏厚度并裁剪到 `[18, 64]`。同一块屏可能得到不同的「可用顶部」。

## 现状（只读核对，基线 `acc4d72`）

- ECS：`src/manager.rs:770-771` `SLSGetDisplayMenubarHeight` → `Display.menubar_height`；notch `src/ecs/display.rs:323-327`；合成 `src/manager/display.rs:144-148`（`override.unwrap_or(menubar).max(notch)`，不裁剪）。
- Bar：`src/bar/placement.rs:16-24` `menu_height`（`screen.y + screen.height − visible.y − visible.height` 与 `safe_top` 取大，`clamp(18,64)`，回退 `NSStatusBar` 厚度）；输入 `src/bar/appkit.rs:867-868`。

## 处理方向

不预设。候选：一个来源，两种表示（点值 / 裁剪策略）显式；或让 Bar 读 ECS 的值（需保留 Bar 独立于 ECS 运行的能力）。

## 边界

- 不改 notch 与菜单栏的取舍规则。
- 依赖 D2（02 号票）确定坐标系后再统一数值口径。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：同一屏上布局视口顶部与 Bar 面板顶部一致。
