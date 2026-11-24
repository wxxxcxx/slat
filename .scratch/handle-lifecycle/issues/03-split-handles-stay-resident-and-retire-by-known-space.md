# 03: Split Handle 常驻，按 Known Space 退休

Status: resolved
Blocked by: 02
Requires: none

**需要构建：** Space A 的 Split Handle 在切到 B 时保留窗口（不 `orderOut`），切回 A 立即可见；placement 变化只移动窗口；边界消失、Space 不再 Known 或 daemon 停止时窗口被销毁，不残留不可命中的 overlay。

- [x] `update_split_handles_for_space` 不再先无条件 `orderOut` 该 Space 的全部窗口；未变化的 placement 是幂等 no-op。
- [x] `retain_split_handle_spaces` 的语义改为「销毁不在传入集合里的窗口」，平台实现同时清理 Slot Drag Handle。
- [x] 调用方传入 **Known Space** 集合（`engine.known_spaces()`），不是 Visible Space 集合；切 Space 不销毁任何窗口。
- [x] 传入空 placements 仍删除该 Space 的对应窗口（容器/边界消失路径）。
- [x] `shutdown` 与 Stage Manager 暂停传空集合，销毁全部把手窗口。
- [x] 确定性测试断言切 Space 后没有 destroy 事件，容器消失时收到空 placements，shutdown 触发 destroy。

## Answer

`SystemInteraction::update_split_handles_for_space` 现在只为新增 boundary 建窗口、为既有 boundary 移动窗口、为消失的 boundary 删除窗口，不再做全量 `orderOut`/`orderFront`。`retain_split_handle_spaces` 改为 `BTreeMap::retain` 并同时清理 Slot Drag Handle 映射。`present_visible_space_handles` 与 `refresh_visible_split_handles` 传 `engine.known_spaces()`；`refresh_visible_split_handles` 不再在 `visible.is_empty()` 时清空把手。`shutdown()` 显式传空集合。

### Verification

- `cargo test -p spool-domain`：PASS。
- `cargo test -p spool-platform`：PASS。
- `cargo test -p spool-daemon`：PASS。
- 真机与全量套件按 owner 指示未运行。
