# 02: Space 与应用事件只取消手势，不销毁把手 UI

Status: resolved
Blocked by: 01
Requires: none

**需要构建：** 用户在拖动 Split Handle 或 Slot Drag 时切 Space 或隐藏应用，只有手势被取消（pointer 状态、Gate、cursor、target feedback 复位），把手窗口不被 `orderOut`、不被 `take`；切回 Space 时不需要 reconcile 就能看到窗口。

- [x] `cancel_all_pointer_interactions` 不再调用 `update_slot_drag_handle(None)` 或 `retain_split_handle_spaces(&BTreeSet::new())`。
- [x] `SpaceChanged` / `ApplicationHidden` / `DisplaysChanged` 路径只取消所属 Space 的手势并清 feedback/Gate/cursor。
- [x] daemon 停止（`shutdown`）与 Stage Manager 暂停显式退休全部把手窗口；停止路径不再依赖 cancel 顺带销毁。
- [x] 确定性测试断言这些事件之后没有 hide/destroy 事件，`slot_drag` 已清，feedback 已清，Gate 已释放，cursor 回到 Arrow。
- [x] Stage Manager 暂停仍清除全部把手（作为全局暂停模式的显式退休）。

## Answer

`cancel_all_pointer_interactions` 现在只做手势取消：结束 Split Handle drag、清 Slot Drag、释放 Dragging gate、清 Slot Drag feedback、cursor 回 Arrow。窗口退休改由调用方显式触发：`shutdown()` 与 Stage Manager `Enabled(true)` 传入空 Known Space 集合，tiling toggle off 同样显式退休。`RecordingInteraction` 新增 `slot-handle-hide:<space>` 与 `slot-handle-destroy:<space>` 事件，测试覆盖 Space/ApplicationHidden/Display 中断。

### Verification

- `cargo test -p spool-daemon`：PASS。
- 真机与全量套件按 owner 指示未运行。
