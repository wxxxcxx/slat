# 04: 指针拖拽释放（Split Handle / Slot Drag）收敛至统一布局入口

Status: ready-for-agent
Blocked by: 01
Requires: macos-27, gui-session, accessibility, screen-recording, skylight, input-monitoring

**需要构建：** 将 Split Handle 拖拽释放（`settle_split_handle_follow`）与 Slot Drag 释放/取消收敛至唯一布局入口，消除绕开布局管线直接循环调用 `land_transition_window` / `standins.present` / `record_standin_proxy` 的分叉，并清理死代码 `PassOrigin::SplitHandleRelease` 及其过时注释。

## 期望行为

- **Split Handle 释放（提交或取消）**：
  - 拖拽期间仍保持零实窗写入、由替身实时跟随；
  - 释放（或取消恢复原 Slot Profile）时，不再自己循环手写 `accommodates` + `land_transition_window` / `record_standin_proxy`，而是将已跟随的窗口标记进 `write_through`（或等价跟随落位集合），通过唯一布局入口的 `Cached` 模式完成统一落盘、替身/实窗切换、记忆更新与收尾（`echo_ledger`、`mark_overlay_stack_dirty`、`present_current_interaction`）。
- **Slot Drag 释放（交换成功或取消/未命中）**：
  - 交换成功与取消/未命中统一通过唯一布局入口落盘，确保替身收尾、记忆更新与 overlay/backdrop 刷新完全一致。
- 清理已无生产调用方的 `PassOrigin::SplitHandleRelease` 及相关过时注释。

## 不做什么

- 不改变拖拽过程中的实时跟随交互与手势识别逻辑。
- 不改变拖拽期间的零实窗写入护栏（`split_handle_drag.is_active()` / `slot_drag_lift.is_some()`）。
- 不在本票运行真机测试；真机项标记 `待人工验收`。

## 验收标准

- [ ] `settle_split_handle_follow` 与 Slot Drag 释放/取消路径已收敛至唯一布局入口，不再绕开管线手写 `record_standin_proxy` 或独立 `echo_ledger` 记账。
- [ ] `PassOrigin::SplitHandleRelease` 死代码及过时注释已清理。
- [ ] 确定性测试覆盖：
  - Split Handle 拖拽释放后，放得下的窗口落位真实窗口并撤替身、放不下的保持 `Resident` 替身，且 `overlay_stack_dirty` 与 `LayoutMemory` 状态一致；
  - Split Handle 拖拽取消恢复原比例后，窗口正确落回原槽位；
  - Slot Drag 交换成功与取消回归均经统一入口落盘并正确收尾。
- [ ] `cargo test -p spool-domain` 与 `cargo test -p spool-daemon` 全绿，`cargo fmt --all --check` 通过。
- [ ] 真机验证：Split Handle 拖动释放/取消、Slot Drag 交换与取消在真实桌面表现流畅，无闪烁或残影（`待人工验收`）。
