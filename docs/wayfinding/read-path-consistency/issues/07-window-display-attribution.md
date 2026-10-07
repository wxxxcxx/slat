# 窗口所属显示器的统一判定

Id: 07
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

「某窗口属于哪块显示器」有四种判定（面积重叠 / 最近视口 / strip 成员 / strip 归属+frame），跨屏或屏外窗口会得到不同归属；inspection 甚至可能在同一行里报出自相矛盾的 `display_id` 与 `on_screen`。决定一个统一入口与显式的成员关系用途。

## 现状（只读核对，基线 `acc4d72`）

- `src/ecs/state.rs:29-45` `window_visibility`：最大面积重叠。
- `src/ecs/exit_restore.rs:70-89` `nearest_viewport`：最大重叠，再按平方间距、id。
- `src/ecs/focus.rs:838-843`：由包含该窗口的 strip 反推屏（成员关系）。
- `src/inspection/spool.rs:130-134`：`display_id` 取 strip 归属，`on_screen` 取 frame 面积。

## 处理方向

不预设。抽一个「frame → 显示器」纯函数；成员关系与几何各保留显式用途并命名。

## 边界

- 不改布局以成员关系为权威（`src/ecs/layout.rs:685` 的注释）。
- 依赖 D2（02 号票）先确定「显示器矩形」的坐标系。

## 复核结论（2026-10-06，四模型）

GLM：`focus.rs:838-843` 的 strip 成员反推是**有意**的布局权威，不应计入待消除项。真正待修的两点：inspection 同一行 `display_id`（strip 归属）与 `on_screen`（frame 面积）双源；「最大面积重叠」算法两份拷贝（`state.rs:29-45` vs `spool.rs:136-147`）。详见[第一轮汇总](../peer-review-round1.md)。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试：跨屏与屏外窗口在各报告面归属一致——同一行的**几何**归属 `state.display_id` 与 `on_screen` 由同一次最大重叠计算得出，不存在 `on_screen==true` 而 `state.display_id` 与 observed 帧不相交的行；**成员**归属 `layout.display_id` 允许与 observed 帧不相交，且必须与几何归属在同一行同时可见（裁决 G-1，2026-10-07）。
