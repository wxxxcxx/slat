# 05: Maximize / Monocle 进出收敛至统一入口并实现挤出/缩回屏幕动画

Status: ready-for-agent
Blocked by: 01
Requires: macos-27, gui-session, accessibility, screen-recording, skylight

**需要构建：** 将 Maximize / Monocle 的进入、重排与退出彻底收敛进唯一布局入口（作为 `LayoutMode::Maximize` 与 `LayoutMode::Tiling` 之间的常规布局切换），并实现「挤出屏幕 / 缩回屏幕」的同步过渡动画：进入最大化时，目标窗放大到最大化区域，同 Space 内其他平铺窗口及非 pass-through 普通浮动窗紧贴目标窗边缘按各自相对方位同步挤出屏幕；退出最大化时，目标窗缩回原槽位，其他窗口从各自屏幕外贴边起点紧贴目标窗边缘同步滑回屏幕。同时彻底删除 Maximize 独立手写的落盘管线与后门状态机。

## 期望行为

- **相对方位挤出几何计算（纯域层函数）**：
  - 给定最大化目标窗的原槽位（或原 frame）`target_origin`、最大化目标区 `max_rect`、屏幕可见区 `screen_bounds` 以及某个兄弟窗口（平铺窗或非 pass-through 普通浮动窗）的当前 frame `sibling_rect`：
  - 计算 `sibling_rect` 相对 `target_origin` 的方向（左、右、上、下或对角象限，如右上），生成其紧贴屏幕外的「挤出终点 rect」（完全离开 `screen_bounds` 且方向与目标窗扩张方向一致）。
  - sheet/dialog/panel 等 pass-through 窗口保持 `LeaveVisible`，不参与挤出与 park。
- **进入最大化（经唯一布局入口）**：
  - 目标窗从当前槽位/frame 走替身动画放大至 `max_rect`；
  - 每个需隐藏的兄弟窗（平铺兄弟 + 普通浮动窗）在同一趟布局中同步从各自当前 frame 走替身动画飞向各自的屏幕外挤出终点；
  - 兄弟窗挤出动画到达屏幕外终点后，撤下替身，真实窗口保持 park 在屏幕外（记录挤出方向/还原信息供退出使用）；
  - 目标窗落地后 `unpark` 真实窗口并淡出替身。
- **退出最大化（经唯一布局入口）**：
  - 目标窗从 `max_rect` 走替身动画缩回自身平铺槽位（或原浮动位置）；
  - 每个曾被挤出的兄弟窗从其对应的屏幕外贴边起点生成替身，与目标窗在同一趟布局中同步走替身动画滑回各自平铺槽位或原浮动位置；
  - 落地时放得下的窗口 `unpark` 真实窗口并淡出替身，放不下的保持 `Resident` 替身。
- **架构清理**：
  - 彻底删除 `apply_maximize_layout` / `apply_maximize_exit_placements` 中手写的 cover-and-park 写窗逻辑、`NativeAnim::begin_cover_flight` 后门、`pending_maximize_exit_siblings` 与 `pending_maximize_standin_settle` 状态机。
  - 若最大化期间发生显示器变化、切 Space 或中断退出，统一交由 `LayoutPresentation` 的既定中断/收口语义处理，不留残留替身或孤儿 parked 窗口。

## 不做什么

- 不修改焦点框/最大化边框的视觉样式或边框动画（属独立需求）。
- 不隐藏 sheet/dialog/panel 等 pass-through 窗口。
- 不在本票运行真机测试；真机项标记 `待人工验收`。

## 验收标准

- [ ] 域层新增纯函数计算兄弟窗相对目标窗的挤出屏幕外 rect，单元测试覆盖左、右、上、下、左上/右上/左下/右下 8 个相对方位以及多窗排列场景，确保挤出终点完全在 `screen_bounds` 之外且方向正确。
- [ ] Maximize 进入、重排与退出全部走唯一布局入口与统一 `finish_layout_pass`，`begin_cover_flight`、`pending_maximize_exit_siblings`、`pending_maximize_standin_settle` 已移除。
- [ ] 确定性测试覆盖：
  - 进入最大化时，目标窗与所有平铺兄弟窗、非 pass-through 普通浮动窗在同一 pass 中同步发起替身飞行；兄弟窗飞至屏幕外终点后撤替身并保持 park；pass-through 窗口不动；
  - 退出最大化时，目标窗与所有兄弟窗从屏幕外贴边起点同步飞回各自目标位置，放得下的 `unpark` 并淡出，放不下的保留 `Resident` 替身；
  - 动画中途再次按 Maximize（中断反向切换）或发生 Space 切换/窗口消失时，无残留替身、无孤儿 parked 窗口。
- [ ] `cargo test -p spool-domain` 与 `cargo test -p spool-daemon` 全绿，`cargo fmt --all --check` 通过。
- [ ] 真机验证：进入/退出最大化时，目标窗放大/缩回与其他窗口贴边挤出/缩回屏幕同步顺滑，无闪现或残留替身（`待人工验收`）。
