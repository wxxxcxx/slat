# Window-to-Space 移动只在 membership 读回后提交引擎状态

macOS 的公开 Accessibility API 能改 frame，却不能把第三方窗口改属到另一个 managed Space。可用的 SIP-on 路径是 WindowServer private bridge，它异步执行且没有完成回执。把 bridge 调用返回当成成功会让 Spool 的树和系统实际成员关系分叉。

决定在运行时探测 bridge；一次迁移携带整个容器子树的所有窗口。macOS 27 上 bridged ObjC class 仍存在，但 yabai 依赖的 mangled perform symbol 已无法通过 `dlsym` 获取，因此保留 `SLSMoveWindowsToManagedSpace` 作为旧符号 fallback。只有全部叶窗口都在超时内读回目标 Space 后才提交源树摘除和目标树接纳。全未移动返回 `failed` 且不修改树；部分移动返回 `partial`，立即置脏执行全局成员对账，不尝试自动反向迁移。全量 membership 移动成功但后续 follow 或浮动几何写入失败时，分别返回 `movedFollowFailed` / `movedGeometryFailed`；`partial` 只表示窗口集合本身只移动了一部分。follow 失败会尝试恢复源 Space，Engine 无论平台恢复结果如何都回到源状态并留下诊断。

## 考虑过的方案

- **用公开 AX frame 写入跨越显示器边界**：否决。它可以改变坐标，但不改变 Space membership。
- **依赖 SA/Dock 注入或关闭 SIP**：否决。权限和版本成本与 Spool 的 SIP-on 产品边界冲突。
- **bridge 调用一返回就提交**：否决。异步操作可能在之后失败，用户会看到虚假的成功和错误布局。
- **partial 时自动迁移回源 Space**：否决。第二次异步副作用可能造成更多闪烁，且仍不能提供原子保证。

## 后果

- `unsupported`、`failed`、`partial` 与 `moved` 是四个不同的用户可见结果。
- 真机验证必须覆盖 membership 读回；缺少第二块显示器或多个 Space 时只能记录 `BLOCKED`。
- 平台符号或 ObjC class 变化时功能降级为 Unsupported，不影响其他命令运行。
