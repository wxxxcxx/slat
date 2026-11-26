# 显示器迁移只作用于平铺容器

> Status: Accepted. 2026-11-22. 部分取代 ADR-0012 中 Floating Container 可跨显示器迁移的结论。

跨 Space 与跨显示器移动共享 Container 身份仍然成立，但两种操作不应继续共享目标范围。显示器迁移的目标是一个显示器当前 Space 的布局位置，而 Floating Container 没有 Slot，也没有可重建的布局几何；继续保留一条专用浮窗迁移分支，会重复“移动后跟随 Space、保持相对 frame、失败回滚”这一整套语义，并让同一个方向 chord 在平铺域和浮窗域产生难以解释的不同结果。

决定让 `moveContainerToDisplay` 只接受平铺容器。焦点在 Floating Layer 时，该命令返回 `requiresTilingContainer`，不改变 Space membership、frame、Focus Owner、Window Chain、Slot Profile 或 follow 状态。Floating Container 在显示器之间移动只依靠用户原生鼠标拖动，或反复执行当前显示器内的 Floating Move；Floating Move 的 clamp 不会把窗口带到另一块显示器。

ADR-0012 的统一 ContainerID 与跨层操作身份继续有效；本 ADR 只取代其中“浮窗也能通过 Container 操作跨显示器迁移”的结论，以及由此产生的浮窗相对位置映射与 `movedGeometryFailed` 分支。

## 考虑过的方案

- **保留浮窗跨显示器分支**：否决。它需要显示器间相对几何映射、目标 Space follow 与回滚，和新增的像素微移形成两套浮窗移动语义，且与“按 Focus Domain 分派”冲突。
- **让 `moveContainerToDisplay` 对浮窗静默 no-op**：否决。API 与 CLI 无法区分“没有可迁移目标”和“浮窗本来就不在支持范围”，诊断与测试都只能猜。
- **为浮窗另设新的跨显示器移动命令**：否决。用户已选择鼠标拖动加当前显示器内微移作为跨显示器方式，不再增加第三个移动入口。

## 后果

- 方向和精确 DisplayID 两条 `moveContainerToDisplay` 路径都只接受平铺容器。
- 浮窗专用 frame 转移、相对位置保持、不可读浮窗几何失败路径及其 outcome 被删除。
- 真机显示迁移 case 使用平铺容器 fixture；独立浮窗拒绝 case 验证 `requiresTilingContainer` 且没有任何状态写入。
