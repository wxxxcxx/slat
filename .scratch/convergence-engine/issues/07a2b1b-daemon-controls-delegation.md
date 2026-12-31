# 07a2b1b: daemon 控件调用切到宿主并产出 ControlAction

Status: ready-for-agent
Blocked by: 07a2b1a 实现包宿主内控件状态、能力读取与显隐/命中
Requires: none

**需要构建：** 把 daemon `EngineHost` 对 `self.controls` 的全部调用（hover/press/drag/finish/refresh/clear/reset/on window fact/visibility）切到 `StandInHostPort` 控件方法；控件动作改由宿主经 `InputEvent::ControlAction { window, action }`（或 `MacosPlatform::drain_input`）回报 daemon；删除 daemon `StandInControlsState`/`controls.rs`/`controls_press.rs`/`controls_visibility.rs` 等旧状态与命中实现，daemon 仅保留 writer 动作、确认/回退与 grace 协作（07a2b2 收口）。

- [ ] daemon 不再持有 `EngineHost.controls` 控件状态；所有控件查询/更新走宿主 trait。
- [ ] 控件动作经 `InputEvent::ControlAction` 到达 daemon，行为与既有测试/既有交互等价。
- [ ] 删除 daemon 旧控件状态/命中/显隐实现；相关测试迁移或精简删除；workspace 守卫/ledger/全量测试通过；真机项登记待人工验收。
