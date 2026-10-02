# pending 几何的累加基准不再借用 DesiredWindowFrame

Id: 02
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [从状态到桌面布局](../map.md)
Blocked by: 01

## Question

01 号票裁决 4 要求把 `RepositionMarker`/`ResizeMarker` 从"写目标"改为"写输入状态"。实施时只做到 4/6：`window_frame::apply_window_frame_requests` 仍写 `DesiredWindowFrame`。原因是 `Windows::moving_frame` 读该字段作为"同一批命令内 pending 几何的累加基准"。本票决定这个基准搬到哪里。

## 现状（只读核对，基线 `a09ed2f`）

1. **`DesiredWindowFrame` 承载两个含义。**
   - Render 的产出：`layout::position_layout_windows` → `apply_frame_changes`（[layout.rs:2084](../../../../src/ecs/layout.rs)）为 strip 的每个成员写它。
   - pending 几何的累加基准：`apply_window_frame_requests`（[window_frame.rs:177](../../../../src/ecs/window_frame.rs)）写它，`moving_frame` 读它。

2. **`moving_frame` 有 13 个消费点，横跨 5 个模块**（[params.rs:497](../../../../src/ecs/params.rs) 定义）：
   `layout.rs:1794/1810/1878`、`scroll.rs:286`、`focus.rs:863/870/937`、`tiled_visibility.rs:61/182`、`commands/targeted.rs:130`。
   它的形状是"desired 优先，否则退回 `Position`/`Bounds`，再叠加本批 marker"：

   ```rust
   let frame = match desired {
       Some(desired) => desired.0,
       None => checked_window_frame(origin.0, size.0)?,
   };
   // 再叠加 reposition / resize
   ```

   所以"目标"与"还没提交的意图"在这个函数里被当成同一个东西读。

3. **marker 适配器也写 `Position`/`Bounds`**（[window_frame.rs:196](../../../../src/ecs/window_frame.rs)），而 `apply_frame_changes` 对 strip 成员只写 `Position`（写目标），**不写 `Bounds`**。两个写入者对同一组字段的覆盖范围不同——这是"一件事两处表达"的具体形态。

4. **浮动路径的重复最明显**：`commands/targeted.rs` 的 Move/Snap/Center/Maximize 对浮动窗口**同时**调用 `floating_geometry::set_floating_frame`（意图）和 `reposition_entity`/`resize_entity`（marker → desired）。代码注释自陈："The effect keeps its pending overlay (two moves in one batch accumulate); the intent records where the window should be."

5. **写在窗口实体上的 marker 生产者**（生产代码，条带自身的位移不计入）：
   `commands/targeted.rs:122/139`（浮动 Move/Snap）、`commands.rs:826`（`apply_column_sizes`，浮动 maximize）、`ecs/triggers.rs:909/910/926/932`（新窗口 grid 布局与浮动尺寸钳制）、`ecs/triggers.rs:1232`、`ecs/workspace.rs:1143`（Space 交接恢复）、`ecs/layout_ops.rs:322/323`（Lua `SetFrame`，已限定浮动）。

6. **实验证据**：删掉适配器里的 `desired` 写入后，恰好 5 个测试变红，全部是浮动/脚本路径：
   `floating_geometry::a_targeted_floating_command_states_the_intent`、
   `layout_ops::script_frame_accepts_negative_origins_and_normalizes_empty_dimensions`、
   `layout_ops::script_invalid_frame_does_not_discard_an_earlier_valid_request`、
   `tiling::shared_move_resize_and_maximize_actions_dispatch_for_floating_windows`、
   `window_state_sync::floating_move_notification_adopts_the_complete_observed_frame`。
   **无一涉及平铺布局目标**——平铺路径确实由 Render 独占（适配器在 `Update` 链中位于 `position_layout_windows` 之前，Render 随后重写每个成员）。
   **失败的具体机制尚未查明**（只确认了"去掉就红"与"限于浮动/脚本"）；实施前应先查清，因为它决定选项 B 是否可行。

## 为什么要做

裁决 1 的意图是"整张桌面的目标"成为单一值，而 `DesiredWindowFrame` 降级为它的下游投影。现在该字段同时是"Render 的产出"和"本批命令的累加基准"，所以它既不是纯粹的下游投影，也无法保证"读它 = 读当前目标"——一个正被 marker 覆盖的窗口，读它得到的是尚未提交的意图。

这不是纯美观问题：`moving_frame` 的 13 个消费点里，`focus.rs` 用它算位置模式的列宽、`scroll.rs` 用它决定滚动吸附、`tiled_visibility.rs` 用它决定停放侧——它们都在读一个可能尚未成为目标的值。今天这些调用点都在同一帧的 marker 之后，所以结果正确；但这个正确性依赖调用顺序，不依赖类型。

## 待裁决

1. **累加基准搬到独立字段（新增 `PendingFrame`）**，只被 marker 路径写，`moving_frame` 改读它；`DesiredWindowFrame` 只剩 Render 的产出。语义最清楚，但 `moving_frame` 要改读来源，13 个消费点需逐一核对。（倾向：是。）
2. **`moving_frame` 改从 `Position`/`Bounds` + marker 叠加计算**，不再读 `DesiredWindowFrame`。改动面最小（适配器已在写这两个字段），但 `apply_frame_changes` 只写 `Position` 不写 `Bounds` 的不对称要先补齐，否则平铺窗口会读到过期尺寸。（倾向：否，除非先查清那 5 个测试的失败机制。）
3. **接受现状**，只把"该字段兼两职"写进 `CONTEXT.md` 的 `Desired Window Frame` 词条与 `window_frame.rs` 的模块文档。（倾向：否，这与 01 票的裁决方向相反。）

## 边界

- 不做：Render/Diff/Present/Write 四层的结构改动（01 票已完成）、`Position`/`Bounds` 整体退役（ADR 0001 已记为临时输入）、浮动几何并入 `DesktopLayout`（属 map 的 Not yet specified）。
- 本票不阻塞 01 票，01 已 resolved 并推送。

## Resolution

（待用户裁决。）
