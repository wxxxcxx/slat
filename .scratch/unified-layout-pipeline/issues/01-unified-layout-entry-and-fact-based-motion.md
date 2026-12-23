# 01: 建立唯一布局驱动入口与基于事实的动画决策

Status: ready-for-agent
Blocked by: none
Requires: macos-27, gui-session, accessibility, screen-recording, skylight

**需要构建：** 将 Settled Pass 与 Interactive Pass 收敛为唯一布局驱动入口，彻底废除 `PassOrigin::begins_layout_animation()` 调用方白名单，改为基于窗口布局事实的决策规则：目标槽位未变（漂移纠偏 / `TweenSettleCheck`）走系统 EUI 直接写；目标槽位变化且 Space 可见、窗口有屏幕内起点时走替身动画；不可见 Space 或无起点时走同一管线并在最底层跳过替身直接写终态。同时立即将首次启动接管、重新开启平铺（`Toggle`）、规则移动与撤销（`rules undo`）、窗口进入/恢复/取消隐藏与切 Space/显示器兜底接入该唯一入口。

## 期望行为

- 布局驱动入口统一收敛，内部仅按 `FactSource`（`Live` / `Cached`）与 `SpaceVisibility`（`Visible` / `Hidden`）区分，共享统一的 `LayoutPresentation` 决策、统一 `land()` 落盘以及统一收尾（`finish_layout_pass`、`echo_ledger`、`mark_overlay_stack_dirty`、`present_current_interaction`、`defer_layout_if_unreadable`）。
- 废除 `PassOrigin::begins_layout_animation()` 白名单和成员对账中的 `layout_deferred` 补丁（Item #131 Fix C）：
  - **目标槽位未变**（外部漂移纠偏、`TweenSettleCheck` 落地微调）→ `PresentationDecision::Write`（通过 `WriteIntent::place` 保留系统 EUI 过渡，不创建替身）。
  - **目标槽位变化** → 可见 Space 且有屏幕内起点时走替身动画；不可见 Space 或物理上无屏幕内起点时直接写终态。
- 首次启动接管、重新开启平铺（`Toggle` 关→开）、规则移动与 `rules undo`、窗口恢复（`WindowRestored`）/ 取消隐藏（`ApplicationUnhidden`）在可见 Space 上目标槽位变化时，全部自动走替身动画；已在进行中的动画保持 `Hold` / 重定向语义不变。
- 所有入口统一尊重拖拽零写护栏（Split Handle / Slot Drag 拖拽中推迟）与 Maximize 分流。

## 不做什么

- 不在本票改造 `ToggleFloating` 替身释放动画（留给 Ticket 02）。
- 不在本票删除 `place_appeared_window` 裸写（留给 Ticket 03）。
- 不在本票改造 Split Handle / Slot Drag 释放路径（留给 Ticket 04）。
- 不在本票改造 Maximize 进/出独立管线（留给 Ticket 05）。
- 不在本票改造后台 Space 独立调用点（留给 Ticket 06）。
- 不运行真机测试；真机项标记 `待人工验收`。

## 验收标准

- [ ] 域层与 daemon 层收敛出唯一平铺布局入口，支持 `FactSource` 与 `SpaceVisibility`，原 Settled/Interactive 差异化的收尾（`mark_overlay_stack_dirty`、`defer_layout_if_unreadable`）全部统一。
- [ ] `NativeAnim` 不再依赖 `PassOrigin::begins_layout_animation()` 白名单；新增确定性单元测试覆盖：
  - 目标槽位变化 + 可见 Space + 有屏幕内起点 → 返回 `Begin`（替身动画）；
  - 目标槽位未变（漂移纠偏 / `TweenSettleCheck`）→ 返回 `Write`（保留系统 EUI，不建替身）；
  - 目标槽位变化 + 不可见 Space 或无屏幕内起点 → 返回 `Write`（瞬切终态）。
- [ ] 新增/更新 daemon 确定性测试覆盖：启动接管、重新开启平铺、规则移动/撤销、`WindowRestored`/`ApplicationUnhidden` 均在可见 Space 上触发替身动画，且 `WindowMoved` 漂移纠偏走 EUI 直接写。
- [ ] 成员对账中因白名单引入的 `layout_deferred` 补丁（Item #131 Fix C）已移除，窗口消失与窗口进入对称工作。
- [ ] `cargo test -p spool-domain` 与 `cargo test -p spool-daemon` 全绿，`cargo fmt --all --check` 通过。
- [ ] 真机验证：启动接管、重开平铺、规则撤销与漂移纠偏在真实 macOS 桌面上的替身动画 / EUI 过渡表现正常（`待人工验收`）。
