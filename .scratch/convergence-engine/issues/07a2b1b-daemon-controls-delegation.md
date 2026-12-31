# 07a2b1b: daemon 控件调用切到宿主并产出 ControlAction

Status: claimed
Blocked by: 07a2b1a 实现包宿主内控件状态、能力读取与显隐/命中
Requires: none

**需要构建：** 把 daemon `EngineHost` 对 `self.controls` 的全部调用（hover/press/drag/finish/refresh/clear/reset/on window fact/visibility）切到 `StandInHostPort` 控件方法；控件动作改由宿主经 `InputEvent::ControlAction { window, action }`（或 `MacosPlatform::drain_input`）回报 daemon；删除 daemon `StandInControlsState`/`controls.rs`/`controls_press.rs`/`controls_visibility.rs` 等旧状态与命中实现，daemon 仅保留 writer 动作、确认/回退与 grace 协作（07a2b2 收口）。

- [ ] daemon 不再持有 `EngineHost.controls` 控件状态；所有控件查询/更新走宿主 trait。
- [ ] 控件动作经 `InputEvent::ControlAction` 到达 daemon，行为与既有测试/既有交互等价。
- [ ] 删除 daemon 旧控件状态/命中/显隐实现；相关测试迁移或精简删除；workspace 守卫/ledger/全量测试通过；真机项登记待人工验收。


## Comments

- 2026-12-31 直接实现进度（Status 保持 claimed）：
  - 已把 daemon `EngineHost.controls` 删除，`controls_press.rs` / `controls_visibility.rs` 改为调用 `StandInHostPort` 控件方法（`update_control_hover`/`begin_control_press`/`finish_control_press`/`present_controls_cluster`/`hide_controls`/`clear_controls`/`reset_controls` 等）；`controls_actions.rs` 仅保留 capability 刷新触发、pending 确认/回退/过期与 grace；`controls_dispatch.rs` 改查宿主 `control_capabilities`；指针/派生光标改用宿主 `controls_pressed`；构造期 `ControlGrace` 独立字段并绑定宿主。
  - 删除 daemon 旧 `StandInControlsState`/控件状态字段与命中/显隐实现；`controls.rs` 只保留 `ControlGraceWriter` 及测试；控件单测仍保留在 daemon 作为行为覆盖，后续可精简。
  - 为兼容 daemon 测试，macos 宿主测试支持新增 `wire_observation_ports`，daemon 测试构造宿主时把 window/display reading 指向 TestDesktop；修正完整测试集 3 处回归。
  - 验证：`cargo test --workspace` 全绿（`/tmp/ws-07a2b1b2.log`）；`./scripts/check-file-policy .`、`./scripts/check-workspace` 通过；`cargo fmt --all`。
  - 仍未完成：控件动作尚未经 `InputEvent::ControlAction` 队列（当前 finish 返回 `(LogicalWindowId, action)` 由 daemon 直接 dispatch，`MacosPlatform::drain_input` 仍空）；`StandInHostPort`/转发实现的控件方法行为测试主要来自既有 daemon 集成测试，未迁移/精简；因此保持 claimed，下一步接 `drain_input` ControlAction 并在 07a2b2 收口 grace/确认链。
