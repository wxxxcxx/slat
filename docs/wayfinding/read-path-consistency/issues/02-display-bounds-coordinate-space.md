# Display::bounds() 的坐标系归属

Id: 02
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

`Display::bounds()` 的 `min.y` 被加上了 `menubar_height()`（「菜单栏以下」语义），但同一个矩形被拿去和未偏移的原始 AX/CG 坐标比较。决定「显示器矩形」在全仓库指全帧还是菜单栏以下，并让两个语义各自有名字。

## 现状（只读核对，基线 `acc4d72`）

- `src/manager/display.rs:138-142`：`bounds()` 在 `min.y` 加 `menubar_height()`。
- 被当作原始矩形用于：
  - `src/commands/display_navigation.rs:43`、`:54`（排序）、`:96`（`display_at` 对原始指针坐标做点包含）。
  - `src/ecs/state.rs:38`（`window_visibility` 与窗口 frame 求交）。
  - `src/inspection/spool.rs:138`（`on_screen` 求交）。
- 窗口 frame（`ObservedWindowFrame`）与指针坐标来自 AX / CG 绝对坐标，未偏移。

## 处理方向

不预设。先确认真机行为（顶部菜单栏区域内的窗口应归哪块屏），再决定：给「全帧」与「可用区」各一个类型/方法名，命中与交集改用全帧。

## 边界

- 不改 `menubar_height` 的来源（见 08 号票）。
- 不重开 D1 的公式归属（见 01 号票）。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增回归：贴顶窗口与跨屏窗口的归属、`display_at` 点包含与原始 CG 坐标一致。鉴别力：恢复旧的 `bounds()` 偏移时测试应变红。
