# 06: 移动容器到显示器

**需要构建：** Focused Container 可以迁移到目标显示器当前可见的 Space；Tiling 子树进入目标树，Floating Container 保持浮动并按相对位置搬运。

Blocked by: 02 查看容器树并交换容器；04 切换 Focus Display；05 移动容器到 Space

Requires: multi_display, window_space_write, display_move_targets

Status: ready-for-agent

- [ ] 方向与精确 DisplayID 都解析到目标显示器当前 Space。
- [ ] Tiling 容器进入目标树；Floating Container 进入目标 Floating Layer。
- [ ] Floating 跨屏以源/目标 `visibleFrame` 映射中心相对位置。
- [ ] follow、几何读失败、几何写失败和完整移动分别报告准确结果。
- [ ] `RM-DISPLAY-003` 验证 membership、目标 Floating Layer、follow、geometry 与恢复路径。
