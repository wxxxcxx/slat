# 01: Slot Drag Handle 成为按 Space 常驻的窗口

Status: resolved
Blocked by: none
Requires: none

**需要构建：** 用户在 Space A 看到 Slot Drag Handle（蓝色 pill），切到 Space B 再切回 A 时，A 的把手仍然存在并立即可见；Space B 有自己的把手窗口。placement 改变（同一 Space 内焦点换到另一个平铺 Slot）只移动既有窗口，不创建新窗口；当前 Space 没有平铺焦点时该 Space 的把手隐藏但窗口保留。

- [x] `SystemInteraction` 用按 `SpaceId` 的窗口映射持有 Slot Drag Handle，不再使用单个 `Option`。
- [x] `update_slot_drag_handle_for_space(space, Some(placement))` 创建或复用该 Space 的窗口；placement 未变且可见时是幂等 no-op。
- [x] `update_slot_drag_handle_for_space(space, None)` 只 `orderOut` 该 Space 的窗口，不 `take`、不销毁，也不影响其他 Space。
- [x] `EngineHost` 的 Slot Drag Handle presentation 通过新入口按当前 Space 更新；旧的 `update_slot_drag_handle` 保留为兼容入口。
- [x] 确定性测试断言同一 Space 的窗口身份在 placement 变化与 Space 往返后保持不变，且 `None` 记录为 hide 而非 destroy。
- [x] 不改把手尺寸、材质、window level 或 collection behavior 常量。
- [ ] 真机切 Space 观察 pill 立即出现在返回的 Space（待人工验收；本次未执行真机 probe）。

## Answer

实现 `SystemInteraction::slot_drag_handles: BTreeMap<SpaceId, SlotDragHandleWindow>`，把 `update_slot_drag_handle_for_space` 加到 `InteractionPresenting`（默认委托旧方法）。`present_focus_backdrop_impl` 现在按当前 Space 调用新入口：`Some` 复用/移动，`None` 只隐藏该 Space 的窗口。`RecordingInteraction` 记录每个 Space 的模拟窗口身份、hide 与 destroy 事件，测试覆盖 placement 变化与 A→B→A 的身份复用。

### Verification

- `cargo test -p spool-domain`：PASS。
- `cargo test -p spool-platform`：PASS。
- `cargo test -p spool-daemon`：PASS（含新增 handle lifecycle 测试）。
- 真机与全量套件按 owner 指示未运行，不声称真机通过。
