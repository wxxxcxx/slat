# 02: 多显示器只显示各 owner display 上可调边界的把手

Status: ready-for-agent
Blocked by: 01 — Split Handle 绑定 Visible Space 并中止跨 Space 拖动

**需要构建：** 两块显示器显示不同 Visible Space 时，每块有真实平铺边界的屏只显示自己 Space 的把手；空 Space 或仅有浮窗的屏没有把手。切换一块屏的 Space 不影响另一块屏上仍可见的把手，活动拖动只在所属 Space/display 离开可见集时取消。

- [ ] 每个 Visible Space 只使用唯一 owner display 的 `visibleFrame` 生成一套 Split Handle placements。
- [ ] 只有该 Space 当前存在可调 Split 边界时才显示把手；空 Space、单窗口与仅浮窗的屏均无把手。
- [ ] 两块有平铺边界的屏可同时显示各自把手，切换其中一块的 Space 不隐藏或移动另一块的把手。
- [ ] 同一 Space 同时出现在多个显示器数据中时只生成一套几何。
- [ ] `RM-DISPLAY-005` 在双屏真机验证 on-screen 数量、frame、owner display 坐标、焦点保持与无关拖动不被取消。
- [ ] 缺少 `macos-27`、`accessibility`、`input-monitoring` 或 `multi-display` profile 时结果为 `BLOCKED`，不得勾选真机验收或置为 resolved。

## Answer

（实现后填写。）
